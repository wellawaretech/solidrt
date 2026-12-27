use std::future::{poll_fn, Future};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::io_runtime;
use crate::net::*;
use crate::stream::ByteStream;

/// The next chunk of a read view: `Ok(Some(bytes))`, `Ok(None)` at the end,
/// `Err` for an errored (aborted) duplex.
async fn next_chunk(stream: &mut ByteStream) -> Result<Option<Vec<u8>>, String> {
  match poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
    Some(Ok(chunk)) => Ok(Some(chunk.to_vec())),
    Some(Err(e)) => Err(e.to_string()),
    None => Ok(None),
  }
}

async fn soon<T>(fut: impl std::future::Future<Output = T>) -> T {
  tokio::time::timeout(Duration::from_secs(2), fut).await.expect("within the budget")
}

/// Probe budget wide enough for a loopback refusal on every platform: Windows
/// retries the SYN for ~2 s before reporting the RST, so anything tighter
/// reads a refused port as Filtered there.
const PROBE_BUDGET_MS: u64 = 3000;

#[tokio::test]
async fn probe_open_then_closed() {
  let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
  let port = listener.local_addr().unwrap().port();
  assert_eq!(probe("127.0.0.1", port, PROBE_BUDGET_MS).await, Liveness::Open);
  drop(listener);
  // Nothing listening on a loopback port -> the kernel refuses (RST) -> Closed,
  // which still means "host up". This is the distinction the sweep relies on.
  assert_eq!(probe("127.0.0.1", port, PROBE_BUDGET_MS).await, Liveness::Closed);
}

#[tokio::test]
async fn interfaces_include_loopback() {
  let ifaces = interfaces();
  assert!(ifaces.iter().any(|i| i.loopback), "expected a loopback interface");
  assert!(
    ifaces.iter().any(|i| i.addresses.iter().any(|a| a.ip == "127.0.0.1")),
    "expected 127.0.0.1 on some interface"
  );
}

#[tokio::test]
async fn udp_loopback_roundtrip() {
  let rx = udp_bind(0, true).await.unwrap();
  let port = rx.local_addr().expect("bound address").port();
  let tx = udp_bind(0, true).await.unwrap();
  tx.send(b"ping", "127.0.0.1", port).await.unwrap();
  let (data, _ip, _port) =
    tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap().expect("datagram, not closed");
  assert_eq!(data.as_slice(), b"ping");
}

#[tokio::test]
async fn icmp_echo_loopback() {
  // Reply where unprivileged ICMP is permitted; Unsupported (not a hang or a
  // panic) where ping_group_range excludes us, so CI passes either way.
  let payload = b"solidrt-icmp-test".to_vec();
  match icmp_echo("127.0.0.1", payload.clone(), 2000).await {
    IcmpEcho::Reply { payload: echoed, rtt_ms } => {
      assert_eq!(echoed, payload, "reply echoes the request payload");
      assert!(rtt_ms >= 0.0);
    }
    IcmpEcho::Unsupported => {}
    IcmpEcho::Timeout => panic!("loopback ping neither replied nor reported unsupported"),
  }
}

#[tokio::test]
async fn udp_close_unblocks_pending_recv() {
  let udp = udp_bind(0, false).await.unwrap();
  let (recv, _) = tokio::time::timeout(Duration::from_secs(2), async {
    tokio::join!(udp.recv(), async {
      tokio::time::sleep(Duration::from_millis(50)).await;
      udp.close();
    })
  })
  .await
  .unwrap();
  assert!(matches!(recv, Ok(None)), "pending recv resolves end on close");
  assert!(matches!(udp.recv().await, Ok(None)), "recv after close is end, not a hang");
  assert!(udp.send(b"x", "127.0.0.1", 9).await.is_err(), "send after close errors");
  assert!(udp.local_addr().is_none(), "no address once closed");
}

#[tokio::test]
async fn listener_close_unblocks_pending_accept() {
  let listener = listen("127.0.0.1", 0).await.unwrap();
  let (accept, _) = tokio::time::timeout(Duration::from_secs(2), async {
    tokio::join!(listener.accept(), async {
      tokio::time::sleep(Duration::from_millis(50)).await;
      listener.close();
    })
  })
  .await
  .unwrap();
  assert!(matches!(accept, Ok(None)), "pending accept resolves end on close");
  assert!(matches!(listener.accept().await, Ok(None)), "accept after close is end, not a hang");
  assert!(listener.local_addr().is_none(), "no address once closed");
}

#[tokio::test]
async fn close_write_signals_eof_but_keeps_reading() {
  let listener = listen("127.0.0.1", 0).await.unwrap();
  let port = listener.local_addr().expect("bound address").port();
  let (client, server) = tokio::join!(connect("127.0.0.1", port, 1000), listener.accept());
  let client = client.unwrap();
  let server = server.unwrap().expect("accepted conn");
  let mut from_client = server.readable();
  let mut from_server = client.readable();

  // The netcat-style exchange: write the request, signal end-of-request with FIN.
  client.write(b"request".to_vec()).await.unwrap();
  client.close_write().await.unwrap();

  let chunk = soon(next_chunk(&mut from_client)).await.unwrap().expect("request bytes");
  assert_eq!(chunk.as_slice(), b"request");
  let eof = soon(next_chunk(&mut from_client)).await;
  assert!(matches!(eof, Ok(None)), "server sees EOF after the client's closeWrite");

  // The read side stayed open: the answer still comes through.
  server.write(b"response".to_vec()).await.unwrap();
  let resp = soon(next_chunk(&mut from_server)).await.unwrap().expect("response bytes");
  assert_eq!(resp.as_slice(), b"response");

  assert!(client.write(b"x".to_vec()).await.is_err(), "write after closeWrite errors");
  assert!(client.close_write().await.is_ok(), "closeWrite is idempotent");
}

#[tokio::test]
async fn conn_close_unblocks_pending_read_and_fins_peer() {
  let listener = listen("127.0.0.1", 0).await.unwrap();
  let port = listener.local_addr().expect("bound address").port();
  let (client, server) = tokio::join!(connect("127.0.0.1", port, 1000), listener.accept());
  let client = client.unwrap();
  let server = server.unwrap().expect("accepted conn");
  let mut from_server = client.readable();
  let mut from_client = server.readable();

  let (read, _) = soon(async {
    tokio::join!(next_chunk(&mut from_server), async {
      tokio::time::sleep(Duration::from_millis(50)).await;
      client.close();
    })
  })
  .await;
  assert!(matches!(read, Ok(None)), "pending read resolves end on close");

  // close() drops the write half, so the FIN reaches the peer now, not at GC.
  let peer_read = soon(next_chunk(&mut from_client)).await;
  assert!(matches!(peer_read, Ok(None)), "peer sees EOF right after close");
  assert!(client.write(b"x".to_vec()).await.is_err(), "write after close errors");
}

#[tokio::test]
async fn conn_abort_errors_the_pending_read_with_the_reason() {
  let listener = listen("127.0.0.1", 0).await.unwrap();
  let port = listener.local_addr().expect("bound address").port();
  let (client, server) = tokio::join!(connect("127.0.0.1", port, 1000), listener.accept());
  let client = client.unwrap();
  let _server = server.unwrap().expect("accepted conn");
  let mut from_server = client.readable();

  let (read, _) = soon(async {
    tokio::join!(next_chunk(&mut from_server), async {
      tokio::time::sleep(Duration::from_millis(50)).await;
      client.abort("upstream broke".to_string());
    })
  })
  .await;
  assert_eq!(read, Err("upstream broke".to_string()), "pending read reports the abort reason");
  assert!(matches!(next_chunk(&mut from_server).await, Ok(None)), "then the view is done");
  assert_eq!(client.write(b"x".to_vec()).await, Err("upstream broke".to_string()), "a write reports it too");
}

#[tokio::test]
async fn dropping_the_read_view_keeps_the_half_and_keeps_writing() {
  let listener = listen("127.0.0.1", 0).await.unwrap();
  let port = listener.local_addr().expect("bound address").port();
  let (client, server) = tokio::join!(connect("127.0.0.1", port, 1000), listener.accept());
  let client = client.unwrap();
  let server = server.unwrap().expect("accepted conn");
  let mut from_client = server.readable();

  drop(client.readable());
  // The write half is untouched by the view going away.
  client.write(b"still writing".to_vec()).await.unwrap();
  let chunk = soon(next_chunk(&mut from_client)).await.unwrap().expect("bytes");
  assert_eq!(chunk.as_slice(), b"still writing");
  // The read half stays with the connection (startTls needs it), so a new
  // view reads on.
  server.write(b"still reading".to_vec()).await.unwrap();
  let chunk = soon(next_chunk(&mut client.readable())).await.unwrap().expect("bytes");
  assert_eq!(chunk.as_slice(), b"still reading");
  // close() releases it: a new view ends at once.
  client.close();
  assert!(matches!(soon(next_chunk(&mut client.readable())).await, Ok(None)));
}

// ---- a Conn taken apart -----------------------------------------------------

/// A plain connection over loopback: the client's end and the server's.
async fn pair() -> (Conn, Conn) {
  let listener = listen("127.0.0.1", 0).await.expect("listen");
  let port = listener.local_addr().expect("bound address").port();
  let (client, server) = tokio::join!(connect("127.0.0.1", port, 1000), listener.accept());
  (client.expect("connect"), server.expect("accept").expect("accepted conn"))
}

#[tokio::test]
async fn take_gives_the_stream_and_spends_the_conn() {
  let (client, server) = pair().await;
  let mut view = client.readable();
  // The app's read is still pending when the stream is taken.
  let (pending, taken) = soon(async { tokio::join!(next_chunk(&mut view), client.take("take")) }).await;
  assert_eq!(pending, Ok(None));
  let Ok(Carrier::Tcp(mut stream)) = taken else { panic!("a plain connection gives its TCP stream") };
  assert_eq!(client.write(b"x".to_vec()).await, Err("connection is closed".to_string()));
  assert_eq!(client.take("again").await.err().as_deref(), Some("again: connection is closed"));

  stream.write_all(b"up").await.expect("write");
  assert_eq!(soon(next_chunk(&mut server.readable())).await, Ok(Some(b"up".to_vec())));
  server.write(b"down".to_vec()).await.expect("answer");
  let mut answer = [0u8; 4];
  soon(stream.read_exact(&mut answer)).await.expect("read");
  assert_eq!(&answer, b"down");
}

#[tokio::test]
async fn take_waits_for_a_write_in_flight() {
  /// More than the socket buffers of both ends hold, so the write is still
  /// in flight when the take starts.
  const BYTES: usize = 32 * 1024 * 1024;
  let (client, server) = pair().await;
  let mut from_client = server.readable();
  let drained = async {
    let mut got = 0;
    while got < BYTES {
      got += soon(next_chunk(&mut from_client)).await.expect("read").expect("the write goes on").len();
    }
    got
  };
  let (written, taken, got) = tokio::join!(client.write(vec![7u8; BYTES]), client.take("take"), drained);
  assert_eq!(written, Ok(()));
  assert!(taken.is_ok());
  assert_eq!(got, BYTES);
}

#[tokio::test]
async fn a_refused_take_takes_nothing() {
  // Half-closed: the reads go on.
  let (client, server) = pair().await;
  client.close_write().await.expect("half-close");
  assert_eq!(client.take("take").await.err().as_deref(), Some("take: write side is closed"));
  server.write(b"answer".to_vec()).await.expect("answer");
  assert_eq!(soon(next_chunk(&mut client.readable())).await, Ok(Some(b"answer".to_vec())));

  // The peer ended its side: the writes go on.
  let (client, server) = pair().await;
  server.close_write().await.expect("half-close");
  assert_eq!(soon(next_chunk(&mut client.readable())).await, Ok(None));
  let refused = client.take("take").await.err();
  assert_eq!(refused.as_deref(), Some("take: the connection's read side has ended"));
  client.write(b"still here".to_vec()).await.expect("write");
  assert_eq!(soon(next_chunk(&mut server.readable())).await, Ok(Some(b"still here".to_vec())));
}

/// The half a refused take puts back does not outlive a `close()` that found
/// its slot locked: the peer sees the end while the `Conn` is still held.
#[test]
fn a_close_during_a_refused_take_ends_the_connection() {
  /// The two calls meet in a window of some instructions, so they are tried
  /// often, the close a little later each time.
  const ROUNDS: usize = 1000;
  const MAX_DELAY_SPINS: usize = 200;
  let host = host();
  for round in 0..ROUNDS {
    let (client, server) = host.block_on(async {
      let (client, server) = pair().await;
      server.close_write().await.expect("half-close");
      assert_eq!(soon(next_chunk(&mut client.readable())).await, Ok(None));
      (client, server)
    });
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
      scope.spawn(|| {
        start.wait();
        for _ in 0..round % MAX_DELAY_SPINS {
          std::hint::spin_loop();
        }
        client.close();
      });
      start.wait();
      assert!(host.block_on(client.take("take")).is_err());
    });
    let end = host.block_on(async { soon(next_chunk(&mut server.readable())).await });
    assert_eq!(end, Ok(None), "round {round}");
    drop(client);
  }
}

/// An echo server on a thread and runtime of its own, for one connection to
/// the listener `listen` binds; the port it is on.
pub(super) fn echo_server(listen: impl Future<Output = Result<Listener, String>> + Send + 'static) -> u16 {
  let (tx, rx) = std::sync::mpsc::channel();
  std::thread::spawn(move || {
    host().block_on(async {
      let listener = listen.await.expect("listen");
      tx.send(listener.local_addr().expect("bound address").port()).expect("report the port");
      let Ok(Some(conn)) = listener.accept().await else { return };
      let mut incoming = conn.readable();
      while let Ok(Some(chunk)) = next_chunk(&mut incoming).await {
        if conn.write(chunk).await.is_err() {
          break;
        }
      }
    });
  });
  rx.recv().expect("the echo server is up")
}

/// A runtime as the `flux` binary, an isolate and the windowless host have
/// it: nothing on it runs while its thread is busy.
pub(super) fn host() -> tokio::runtime::Runtime {
  tokio::runtime::Builder::new_current_thread().enable_all().build().expect("build the host's runtime")
}

/// Open a connection to an echo server on a `host`, move its stream to the
/// I/O runtime, and use it there while the host's thread is blocked.
pub(super) fn assert_runs_while_the_host_is_blocked(connect: impl Future<Output = Result<Conn, String>>) {
  /// Wide enough for a loaded machine; a stream that is still the host's
  /// makes no progress at all.
  const BUDGET: Duration = Duration::from_secs(5);
  let host = host();
  let mut carrier = host.block_on(async {
    let conn = connect.await.expect("connect");
    // Used here first, so the socket is known to the host's runtime.
    conn.write(b"host".to_vec()).await.expect("write");
    assert_eq!(soon(next_chunk(&mut conn.readable())).await, Ok(Some(b"host".to_vec())));
    conn.take("take").await.expect("take")
  });
  let (tx, rx) = std::sync::mpsc::channel();
  io_runtime::handle().spawn(async move {
    carrier.rehome().expect("rehome");
    match carrier {
      Carrier::Tcp(stream) => round_trips(stream).await,
      #[cfg(feature = "tls")]
      Carrier::Tls(stream) => round_trips(*stream).await,
    }
    let _ = tx.send(());
  });
  rx.recv_timeout(BUDGET).expect("the round trips end while the host's thread is blocked");
  drop(host);
}

/// A server that speaks once and first, as SSH's do, on a thread and
/// runtime of its own, for one connection to the listener `listen` binds.
pub(super) struct BannerServer {
  pub(super) port: u16,
  go: std::sync::mpsc::Sender<()>,
  sent: std::sync::mpsc::Receiver<()>,
}

const BANNER: &[u8] = b"SSH-2.0-test\r\n";

impl BannerServer {
  pub(super) fn start(listen: impl Future<Output = Result<Listener, String>> + Send + 'static) -> BannerServer {
    let (port_tx, port_rx) = std::sync::mpsc::channel();
    let (go, on_go) = std::sync::mpsc::channel();
    let (on_sent, sent) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
      host().block_on(async {
        let listener = listen.await.expect("listen");
        port_tx.send(listener.local_addr().expect("bound address").port()).expect("report the port");
        let Ok(Some(conn)) = listener.accept().await else { return };
        on_go.recv().expect("the client is connected");
        conn.write(BANNER.to_vec()).await.expect("write the banner");
        on_sent.send(()).expect("report the banner");
        // Nothing more, and the connection open, until the client is gone.
        let _ = next_chunk(&mut conn.readable()).await;
      });
    });
    BannerServer { port: port_rx.recv().expect("the banner server is up"), go, sent }
  }

  /// Send the banner, and wait until it is on its way.
  fn speak(&self) {
    self.go.send(()).expect("the server waits for the word");
    self.sent.recv().expect("the banner is sent");
  }
}

/// Open a connection to `server` on a `host`, let the banner come in
/// unread, and only then move the stream: the I/O runtime has to find bytes
/// that no new event of the socket announces.
pub(super) fn assert_a_banner_survives_the_move(
  server: BannerServer,
  connect: impl Future<Output = Result<Conn, String>>,
) {
  /// Wide enough for a loaded machine.
  const BUDGET: Duration = Duration::from_secs(5);
  let host = host();
  let conn = host.block_on(connect).expect("connect");
  server.speak();
  let mut carrier = host.block_on(async {
    let mut carrier = conn.take("take").await.expect("take");
    let socket = match &mut carrier {
      Carrier::Tcp(stream) => stream,
      #[cfg(feature = "tls")]
      Carrier::Tls(stream) => stream.get_mut().0,
    };
    // Looked at and left there: it is in the socket now.
    soon(socket.peek(&mut [0u8])).await.expect("the banner comes in");
    carrier
  });
  let (tx, rx) = std::sync::mpsc::channel();
  io_runtime::handle().spawn(async move {
    carrier.rehome().expect("rehome");
    let mut banner = [0u8; BANNER.len()];
    let read = match &mut carrier {
      Carrier::Tcp(stream) => stream.read_exact(&mut banner).await,
      #[cfg(feature = "tls")]
      Carrier::Tls(stream) => stream.read_exact(&mut banner).await,
    };
    let _ = tx.send(read.map(|_| banner).map_err(|e| e.to_string()));
  });
  let read = rx.recv_timeout(BUDGET).expect("the banner is read while the host's thread is blocked");
  assert_eq!(read.as_ref().map(|banner| &banner[..]), Ok(BANNER));
  drop(host);
}

async fn round_trips(mut stream: impl AsyncRead + AsyncWrite + Unpin) {
  /// Enough that every one but the first waits for a new event of the socket.
  const ROUND_TRIPS: u8 = 50;
  for round in 0..ROUND_TRIPS {
    stream.write_all(&[round]).await.expect("write");
    stream.flush().await.expect("flush");
    let mut echoed = [0u8];
    stream.read_exact(&mut echoed).await.expect("read");
    assert_eq!(echoed, [round]);
  }
}

#[test]
fn a_moved_plain_stream_runs_while_the_host_is_blocked() {
  let port = echo_server(listen("127.0.0.1", 0));
  assert_runs_while_the_host_is_blocked(connect("127.0.0.1", port, 1000));
}

#[test]
fn a_banner_in_a_plain_stream_survives_the_move() {
  let server = BannerServer::start(listen("127.0.0.1", 0));
  let port = server.port;
  assert_a_banner_survives_the_move(server, connect("127.0.0.1", port, 1000));
}
