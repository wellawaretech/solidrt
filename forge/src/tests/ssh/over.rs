//! Connections that a server makes, and sessions over a stream that is there
//! already.

use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::super::net::host;
use super::channel::{
  all, answers, assert_repeats, many, next, server_with, session_waiting, spawn, until_error, FOREVER, MIB,
};
use super::session::{options, passed, password, password_server, pins, result, session, PASSWORD};
use super::{run, TEST_MAX};
use crate::net::{self, Conn};
use crate::ssh::test_server::TestServer;
use crate::ssh::{
  connect_over, Carrier, ChannelStream, CommandOptions, Exit, Session, SshError, SshErrorCode, SSH_WINDOW_BYTES,
};

/// A listener on loopback and its port.
async fn listener() -> (TcpListener, u16) {
  let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("a listener");
  let port = listener.local_addr().expect("its address").port();
  (listener, port)
}

async fn connect(session: &Session, port: u16) -> ChannelStream {
  session.connect("127.0.0.1", port).expect("an address").await.expect("the server connects")
}

/// A login at `server` over `carrier`.
async fn log_in_over(server: &TestServer, carrier: Carrier) -> Session {
  passed(result(connect_over(carrier, options(vec![password(PASSWORD)], pins(server)))).await)
}

/// A session with `last` through one with `first`, which only the stream
/// under it keeps open.
async fn jump(first: Session, last: &TestServer) -> (ChannelStream, Session) {
  let stream = connect(&first, last.address().port()).await;
  let io = stream.take("connectOver").await.expect("a fresh stream");
  (stream, log_in_over(last, Carrier::Ssh(io)).await)
}

// ---- A connection from the server ---------------------------------------------------

#[test]
fn a_server_connects_to_an_address() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let (listener, port) = listener().await;
    let echo = tokio::spawn(async move {
      let (mut socket, _) = listener.accept().await.expect("a connection");
      let (mut read, mut write) = socket.split();
      tokio::io::copy(&mut read, &mut write).await.expect("the echo");
      write.shutdown().await.expect("the end");
    });
    let stream = connect(&session, port).await;
    let (data, times) = (many(2 * MIB + 1), 4);
    let write = async {
      for _ in 0..times {
        stream.write(data.clone()).await.expect("the write goes through");
      }
      stream.close_write().await.expect("the write side ends");
    };
    tokio::join!(assert_repeats(stream.readable(), &data, times * data.len()), write);
    echo.await.expect("the echo ends");
    let error = stream.write(b"more".to_vec()).await.expect_err("the write side is closed");
    assert_eq!(error.code, SshErrorCode::Refused);
    assert!(error.message.ends_with("the write side of the connection is closed"), "{error}");
  });
}

#[test]
fn a_connection_that_the_server_cannot_make_says_why() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    // Bound and not listening, so nothing else gets the port.
    let closed = tokio::net::TcpSocket::new_v4().expect("a socket");
    closed.bind(([127, 0, 0, 1], 0).into()).expect("a port");
    let port = closed.local_addr().expect("its address").port();
    let refused = async || session.connect("127.0.0.1", port).expect("an address").await.err().expect("a refusal");
    let (one, two) = tokio::join!(refused(), refused());
    for error in [one, two] {
      assert_eq!(error.code, SshErrorCode::Refused);
      let text = format!("refused the connection to 127.0.0.1:{port}: Connect failed");
      assert!(error.message.ends_with(&text), "{error}");
    }
    for (host, port, says) in [("", 22, "empty"), ("a\0b", 22, "NUL"), ("a", 0, "1 to 65535")] {
      let error = session.connect(host, port).err().expect("a wrong value");
      assert!(error.contains(says), "{error}");
    }
    answers(&session).await;
  });
}

#[test]
fn a_connection_closes_with_its_last_handle() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let (listener, port) = listener().await;
    let accept = async || listener.accept().await.expect("a connection").0;
    let ends = async |mut far: TcpStream| {
      let mut rest = Vec::new();
      // Windows can report the close as a reset.
      let _ = far.read_to_end(&mut rest).await;
    };

    let (stream, far) = tokio::join!(connect(&session, port), accept());
    stream.close();
    let error = stream.write(b"more".to_vec()).await.expect_err("the bytes would be lost");
    assert!(error.message.ends_with("the connection is closed"), "{error}");
    ends(far).await;
    assert!(next(&mut stream.readable()).await.is_none());

    let (stream, mut far) = tokio::join!(connect(&session, port), accept());
    let mut view = stream.readable();
    drop(stream);
    far.write_all(b"still here").await.expect("the view keeps it open");
    assert_eq!(&next(&mut view).await.expect("data").expect("data")[..], b"still here");
    drop(view);
    ends(far).await;

    let (stream, mut far) = tokio::join!(connect(&session, port), accept());
    let mut view = stream.readable();
    far.write_all(b"before").await.expect("data");
    assert_eq!(&next(&mut view).await.expect("data").expect("data")[..], b"before");
    stream.abort("the app gave up".into());
    let error = next(&mut view).await.expect("the reason").expect_err("the reason");
    assert_eq!(error.to_string(), "the app gave up");
    assert!(next(&mut view).await.is_none());
    stream.write(b"more".to_vec()).await.expect_err("the bytes would be lost");
    ends(far).await;

    // One that was taken closes with what took it.
    let (stream, far) = tokio::join!(connect(&session, port), accept());
    drop(stream.take("take").await.expect("a fresh stream"));
    ends(far).await;
    answers(&session).await;
  });
}

/// A connection has no stderr. What a server sends as one is dropped, and
/// nothing waits for it.
#[test]
fn a_connection_keeps_no_stderr() {
  run(async {
    let server = server_with(|options| options.connect_stderr = 4 * MIB);
    let session = session_waiting(&server, FOREVER).await;
    let (listener, port) = listener().await;
    let (stream, far) = tokio::join!(connect(&session, port), listener.accept());
    far.expect("a connection").0.write_all(b"here").await.expect("data");
    let mut view = stream.readable();
    assert_eq!(&next(&mut view).await.expect("data").expect("data")[..], b"here");
    assert_eq!(stream.unread(), (0, 0));
    assert!(next(&mut view).await.is_none());
  });
}

#[test]
fn a_taken_connection_is_spent() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let (listener, port) = listener().await;
    let accept = async || listener.accept().await.expect("a connection").0;

    let (stream, mut far) = tokio::join!(connect(&session, port), accept());
    let mut view = stream.readable();
    far.write_all(b"one").await.expect("data");
    assert_eq!(&next(&mut view).await.expect("data").expect("data")[..], b"one");
    let mut io = stream.take("take").await.expect("a fresh stream");
    assert!(next(&mut view).await.is_none(), "the view ends");
    stream.write(b"x".to_vec()).await.expect_err("the writes fail");
    assert_eq!(stream.take("again").await.err().as_deref(), Some("again: write side is closed"));
    // Neither the end of the old view nor that of the stream takes anything
    // from the new owner.
    drop(view);
    stream.close();
    stream.abort("late".into());
    far.write_all(b"two").await.expect("data");
    let mut two = [0; 3];
    io.read_exact(&mut two).await.expect("data");
    assert_eq!(&two, b"two");
    io.write_all(b"back").await.expect("a write");
    io.shutdown().await.expect("the write side ends");
    let mut back = Vec::new();
    far.read_to_end(&mut back).await.expect("the other side sees the end");
    assert_eq!(back, b"back");
    let error = io.write_all(b"more").await.expect_err("the write side is closed");
    assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);

    // A refused take takes nothing.
    let (stream, mut far) = tokio::join!(connect(&session, port), accept());
    stream.close_write().await.expect("the write side ends");
    assert_eq!(stream.take("take").await.err().as_deref(), Some("take: write side is closed"));
    far.write_all(b"data").await.expect("data");
    assert_eq!(&next(&mut stream.readable()).await.expect("data").expect("data")[..], b"data");

    let (stream, mut far) = tokio::join!(connect(&session, port), accept());
    far.shutdown().await.expect("the other side ends");
    let mut view = stream.readable();
    assert!(next(&mut view).await.is_none());
    let refused = stream.take("take").await.err();
    assert_eq!(refused.as_deref(), Some("take: the connection's read side has ended"));
    stream.write(b"still here".to_vec()).await.expect("the writes go on");
    let mut got = [0; 10];
    far.read_exact(&mut got).await.expect("data");
    assert_eq!(&got, b"still here");

    stream.close();
    assert_eq!(stream.take("take").await.err().as_deref(), Some("take: connection is closed"));
  });
}

/// A part that was taken is under way only while somebody polls: after a
/// flush the other side has all of it.
#[test]
fn a_flush_of_a_taken_connection_sends_what_waits() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let (listener, port) = listener().await;
    let accept = async || listener.accept().await.expect("a connection").0;
    let (stream, mut far) = tokio::join!(connect(&session, port), accept());
    let mut io = stream.take("take").await.expect("a fresh stream");
    let part = many(MIB);
    let mut taken = 0;
    // Nobody reads, so in the end a part waits.
    while let Poll::Ready(written) = poll_fn(|cx| Poll::Ready(Pin::new(&mut io).poll_write(cx, &part))).await {
      taken += written.expect("a write");
    }
    let mut got = vec![0; taken];
    let (flushed, read) = tokio::join!(io.flush(), far.read_exact(&mut got));
    flushed.expect("the flush ends");
    read.expect("all of it arrives");
  });
}

/// A write that waits for window ends with the channel, and with the session.
#[test]
fn a_write_to_a_taken_connection_ends_with_the_session() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let (listener, port) = listener().await;
    let accept = async || listener.accept().await.expect("a connection").0;
    let (stream, _far) = tokio::join!(connect(&session, port), accept());
    let mut io = stream.take("take").await.expect("a fresh stream");
    let write = tokio::spawn(async move {
      let part = many(MIB);
      // Nobody reads it, so it fills the window and every buffer behind it.
      loop {
        if let Err(error) = io.write_all(&part).await {
          return error;
        }
      }
    });
    let window = SSH_WINDOW_BYTES as usize;
    server.until(|record| record.received > window).await;
    session.close();
    let error = SshError::from_stream(write.await.expect("the task"));
    assert_eq!(error.code, SshErrorCode::Disconnected);
  });
}

// ---- A jump --------------------------------------------------------------------------

#[test]
fn a_jump_runs_a_command_on_the_second_server() {
  run(async {
    let (first, last) = (password_server(), password_server());
    // The session with the first server has no other handle.
    let (stream, over) = jump(session(&first).await, &last).await;
    assert_eq!(over.info().remote_address, None);
    answers(&over).await;
    let command = CommandOptions { stdin: Some(many(4 * MIB)), ..Default::default() };
    let done = over.command("cat; exit 5", command).expect("a command").output().await.expect("it runs");
    assert!(done.stdout == many(4 * MIB), "the same bytes come back");
    assert_eq!(done.exit, Exit { code: Some(5), signal: None });
    assert_eq!(first.record().commands, Vec::<String>::new());

    // One that nobody reads holds the first session as little as the second.
    let held = spawn(&over, &format!("out {}; exit 0", 16 * MIB)).await;
    answers(&over).await;
    assert_repeats(held.stdout(), &crate::ssh::test_program::pattern(251), 16 * MIB).await;
    drop(held);

    over.close();
    assert_eq!(over.closed().await, None);
    last.until(|record| record.open == 0).await;
    // The stream is still held, and is no reason to keep the channel. russh's
    // server reports no close here: the far server ended first.
    while stream.take("take").await.err().as_deref() != Some("take: connection is closed") {
      tokio::task::yield_now().await;
    }
    assert_eq!(first.record().open, 1);
    drop(stream);
    first.until(|record| record.open == 0).await;
  });
}

#[test]
fn the_end_of_the_first_session_ends_the_second() {
  run(async {
    let (first, last) = (password_server(), password_server());
    let below = session(&first).await;
    let stream = connect(&below, last.address().port()).await;
    let over = log_in_over(&last, Carrier::Ssh(stream.take("connectOver").await.expect("a fresh stream"))).await;
    let child = spawn(&over, "hang").await;
    below.close();
    let error = over.closed().await.expect("a reason");
    assert_eq!(error.code, SshErrorCode::Disconnected);
    assert_eq!(child.status().await.expect_err("no exit").code, SshErrorCode::Disconnected);
    until_error(child.stdout()).await;
    last.until(|record| record.open == 0).await;
  });
}

/// A login that fails closes what it ran over.
#[test]
fn a_failed_login_over_a_connection_closes_it() {
  run(async {
    let (first, last) = (password_server(), password_server());
    let below = session(&first).await;
    let stream = connect(&below, last.address().port()).await;
    let io = stream.take("connectOver").await.expect("a fresh stream");
    let options = options(vec![password("wrong")], pins(&last));
    let error = result(connect_over(Carrier::Ssh(io), options)).await.err().expect("a wrong password");
    assert_eq!(error.code, SshErrorCode::Auth);
    assert!(error.message.contains(&last.address().to_string()), "{error}");
    last.until(|record| record.open == 0).await;
    first.until(|record| record.closed == 1).await;
    answers(&below).await;
  });
}

// ---- Over a connection of the host ------------------------------------------------------

/// A session over a `Conn` of the host goes on while nothing runs on the
/// host's thread.
fn assert_answers_while_the_host_is_blocked(server: &TestServer, connect: impl Future<Output = Result<Conn, String>>) {
  let host = host();
  let session = host.block_on(async {
    let conn = connect.await.expect("a connection");
    let carrier = conn.take("connectOver").await.expect("a fresh connection");
    tokio::time::timeout(TEST_MAX, log_in_over(server, Carrier::Net(carrier))).await.expect("the login ends")
  });
  // The host's runtime is there, and nobody runs it.
  run(async {
    assert_eq!(session.info().remote_address, None);
    answers(&session).await;
    let child = spawn(&session, &format!("out {}; exit 0", 4 * MIB)).await;
    assert_eq!(all(child.stdout()).await.len(), 4 * MIB);
    session.close();
    server.until(|record| record.open == 0).await;
  });
  drop(host);
}

#[test]
fn a_session_over_a_connection_answers_while_the_host_is_blocked() {
  let server = password_server();
  let port = server.address().port();
  assert_answers_while_the_host_is_blocked(&server, net::connect("127.0.0.1", port, 10_000));
}

#[cfg(feature = "tls")]
mod tls {
  use tokio::io::AsyncRead;

  use super::super::super::tls::{private_ca_client, server_config_of, CONNECT_MS, SERVER, SERVER_KEY};
  use super::*;
  use crate::net::Listener;
  use crate::tls::{client_config, server_name, ClientAuth};

  /// Forwards one connection to `target`, on a thread and a runtime of its own.
  fn front(listen: impl Future<Output = Result<Listener, String>> + Send + 'static, target: u16) -> u16 {
    let (sender, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
      host().block_on(async {
        let listener = listen.await.expect("a listener");
        sender.send(listener.local_addr().expect("its address").port()).expect("the test waits for it");
        let Ok(Some(conn)) = listener.accept().await else { return };
        match conn.take("front").await.expect("a fresh connection") {
          net::Carrier::Tcp(stream) => forward(stream, target).await,
          net::Carrier::Tls(stream) => forward(*stream, target).await,
        }
      });
    });
    port.recv().expect("the front is up")
  }

  pub(super) async fn forward(mut stream: impl AsyncRead + AsyncWrite + Unpin, target: u16) {
    let mut socket = TcpStream::connect(("127.0.0.1", target)).await.expect("the server");
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut socket).await;
  }

  #[test]
  fn a_session_over_tls_answers_while_the_host_is_blocked() {
    let server = password_server();
    let config = server_config_of(SERVER, SERVER_KEY, ClientAuth::None, &[]);
    let port = front(net::listen_tls("127.0.0.1", 0, config), server.address().port());
    let config = client_config(&private_ca_client()).expect("a client config");
    let name = server_name("localhost").expect("a name");
    assert_answers_while_the_host_is_blocked(
      &server,
      net::connect_tls("127.0.0.1", port, CONNECT_MS, config, name, None),
    );
  }
}

/// A peer that takes nothing more: the session ends with its keepalive.
#[test]
fn a_connection_whose_peer_stops_ends_the_session() {
  run(async {
    let server = server_with(|options| options.window = 16 * MIB as u32);
    let (listener, port) = listener().await;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let target = server.address().port();
    let relay = tokio::spawn(async move {
      let (mut near, _) = listener.accept().await.expect("a connection");
      let mut far = TcpStream::connect(("127.0.0.1", target)).await.expect("the server");
      tokio::select! {
        _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
        _ = stopped => {}
      }
      (near, far)
    });
    let conn = net::connect("127.0.0.1", port, 10_000).await.expect("a connection");
    let carrier = Carrier::Net(conn.take("connectOver").await.expect("a fresh connection"));
    let mut options = options(vec![password(PASSWORD)], pins(&server));
    options.keep_alive = Some(crate::ssh::KeepAlive::new(Duration::from_secs(4), 1).expect("a keepalive"));
    let session = passed(result(connect_over(carrier, options)).await);
    let child = spawn(&session, "hang").await;
    stop.send(()).expect("the relay runs");
    let _sockets = relay.await.expect("the relay stops");
    let write = tokio::spawn(child.write(many(8 * MIB)));
    assert_eq!(session.closed().await.expect("a reason").code, SshErrorCode::Disconnected);
    let _ = write.await.expect("the write ends");
    assert_eq!(child.status().await.expect_err("no exit").code, SshErrorCode::Disconnected);
  });
}

// ---- Over a p2p stream --------------------------------------------------------------------

#[cfg(feature = "p2p")]
mod p2p {
  use super::super::super::p2p_accept::{bind, direct_ticket};
  use super::tls::forward;
  use super::*;
  use crate::p2p::{ConnectOptions, Endpoint, Stream};

  const PROTOCOL: &str = "forge-test/ssh";

  async fn dial(far: &Endpoint, near: &Endpoint) -> Stream {
    let ticket = direct_ticket(far).await;
    near.connect(ticket, PROTOCOL.into(), ConnectOptions::default()).await.expect("the dial lands")
  }

  #[test]
  fn a_command_runs_over_a_p2p_stream() {
    run(async {
      let server = password_server();
      let (far, near) = (bind(&[PROTOCOL]).await, bind(&[]).await);
      let acceptor = far.acceptor(PROTOCOL.as_bytes()).expect("a listed protocol");
      let target = server.address().port();
      let front = tokio::spawn(async move {
        let (_, io) = acceptor.next_io().await.expect("a connection");
        forward(io, target).await;
      });
      let stream = dial(&far, &near).await;
      let io = stream.take_io("connectOver").await.expect("a fresh stream");
      let peer = far.id();
      let session = log_in_over(&server, Carrier::P2p(io)).await;
      assert_eq!(session.info().remote_address, None);
      answers(&session).await;
      let command = CommandOptions { stdin: Some(many(2 * MIB)), ..Default::default() };
      let done = session.command("cat", command).expect("a command").output().await.expect("it runs");
      assert!(done.stdout == many(2 * MIB), "the same bytes come back");
      let refused = spawn(&session, "hang").await;
      server.disconnect("Going down");
      let error = refused.status().await.expect_err("no exit");
      assert!(error.message.contains(&peer), "{error}");
      front.await.expect("the front ends");
      far.close().await;
      near.close().await;
    });
  }

  #[test]
  fn a_taken_stream_is_spent() {
    run(async {
      let (far, near) = (bind(&[PROTOCOL]).await, bind(&[]).await);
      let acceptor = far.acceptor(PROTOCOL.as_bytes()).expect("a listed protocol");
      let stream = dial(&far, &near).await;
      let mut view = stream.readable();
      let mut io = stream.take_io("take").await.expect("a fresh stream");
      assert!(next(&mut view).await.is_none(), "the view ends");
      drop(view);
      assert_eq!(stream.write(b"x".to_vec()).await, Err("stream is closed".to_string()));
      assert_eq!(stream.take_io("again").await.err().as_deref(), Some("again: stream is closed"));
      drop(stream);
      io.write_all(b"up").await.expect("a write");
      let accepted = acceptor.next().await.expect("a stream");
      // Its drop would stop the peer's writes.
      let mut view = accepted.readable();
      assert_eq!(&next(&mut view).await.expect("data").expect("data")[..], b"up");
      accepted.write(b"down".to_vec()).await.expect("a write");
      let mut down = [0; 4];
      io.read_exact(&mut down).await.expect("data");
      assert_eq!(&down, b"down");

      // A refused take takes nothing.
      accepted.finish().await.expect("the write side ends");
      let refused = accepted.take_io("take").await.err();
      assert_eq!(refused.as_deref(), Some("take: send half is finished"));
      io.write_all(b"more").await.expect("a write");
      assert_eq!(&next(&mut view).await.expect("data").expect("data")[..], b"more");

      let stream = dial(&far, &near).await;
      drop(stream.readable());
      let refused = stream.take_io("take").await.err();
      assert_eq!(refused.as_deref(), Some("take: the stream's read side has ended"));
      stream.write(b"still here".to_vec()).await.expect("the writes go on");
      let accepted = acceptor.next().await.expect("a stream");
      assert_eq!(&next(&mut accepted.readable()).await.expect("data").expect("data")[..], b"still here");
      far.close().await;
      near.close().await;
    });
  }
}
