//! Engine-free networking core.
//!
//! The scripting-engine-independent half of `flux:net`: unprivileged TCP/UDP
//! sockets and local-interface enumeration, built on tokio (plus `socket2` for
//! the bind-time socket options tokio doesn't expose, and `netdev` for interface
//! listing). It names no scripting-engine types; the marshalling layer
//! (`flux/src/forge_plugins/net.rs`) decodes JS args into these calls, wraps
//! `Conn` / `Listener` / `Udp` in the host's stream / async-iterable types, and
//! encodes results back to JS.
//!
//! Why this exists: it gives the app a cross-platform way to look at a network
//! with no external binary (`nmap` / `ip`) - a TCP connect-scan for host/port
//! liveness, a UDP multicast socket for peer beacons, and interface enumeration
//! for subnet detection. To announce and find services an app uses
//! `flux:discovery`. The raw-socket ceiling (no unprivileged ICMP / ARP) is the same as
//! Node and Bun; this is ordinary userland sockets.
//!
//! Reads are pull-based (`Conn::readable` is a `ByteStream` that advances as it
//! is polled) so the caller drives the transport, the same shape as the p2p
//! `Stream`. No background task is needed (writes go straight out under a
//! lock), so the caller spawns nothing.
//!
//! With the `tls` feature a `Conn` also runs over TLS (`connect_tls`,
//! `start_tls`, `listen_tls`, configs from `forge::tls`): each half is then a
//! half of the split TLS stream, and the rest of `Conn` is the same.
//!
//! Every socket type has a `close()` that releases the fd immediately and
//! unblocks its pending await (a read / `accept` / `recv` resolve their
//! end-of-stream value). Without it a pending op would pin the socket - and in
//! flux the whole engine, via the pending-ops hold - until GC, if ever. The
//! mechanism is one level-triggered `CancellationToken` per socket, `select!`ed
//! against the blocking call; for `Conn` it is the shared `stream::Closing`,
//! which also carries an `abort` reason to the reader.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex as SyncMutex};
use std::task::{Context, Poll};
use std::time::Duration;

use socket2::{Domain, Protocol, SockAddr, SockRef, Socket, Type};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::stream::{read_view, ByteStream, Closing, ReadSlot};
#[cfg(feature = "tls")]
use crate::tls;
#[cfg(feature = "tls")]
use tokio_rustls::rustls::pki_types::ServerName;
#[cfg(feature = "tls")]
use tokio_rustls::rustls::HandshakeKind;
#[cfg(feature = "tls")]
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};

/// Read granularity: each read off a `Conn` pulls at most this many bytes.
const READ_CHUNK: usize = 64 * 1024;

/// Largest UDP datagram a single `recv` will return. A beacon is far smaller;
/// this is only the ceiling so a stray jumbo datagram isn't silently truncated.
const UDP_RECV_MAX: usize = 64 * 1024;

// ---- TCP connect-scan -------------------------------------------------------

/// The result of a single TCP `probe` — the host-liveness primitive a connect
/// scan is built from.
///
/// `Closed` is the subtle one: a refused connection (RST) still proves the host
/// is **up**, because something answered. Only `Filtered` (a timeout, or an
/// unreachable / other error) is no evidence of life. So a sweep counts both
/// `Open` and `Closed` as a live host, and only `Filtered` as absent.
///
/// Platform note: Windows retries the SYN for ~2 s before it reports a refusal,
/// so a timeout under that reads a refused port as `Filtered` there. `Open`
/// resolves in well under a millisecond everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liveness {
  Open,
  Closed,
  Filtered,
}

impl Liveness {
  pub fn as_str(self) -> &'static str {
    match self {
      Liveness::Open => "open",
      Liveness::Closed => "closed",
      Liveness::Filtered => "filtered",
    }
  }
}

/// Attempt a TCP connect to `host:port` and report what the outcome says about
/// the host. Infallible by design — every failure mode maps to a `Liveness`, so
/// a sweep never has to special-case errors. `timeout_ms` bounds the wait; a host
/// that neither accepts nor refuses within it is `Filtered`.
pub async fn probe(host: &str, port: u16, timeout_ms: u64) -> Liveness {
  match tokio::time::timeout(Duration::from_millis(timeout_ms), TcpStream::connect((host, port))).await {
    Ok(Ok(_stream)) => Liveness::Open, // connected; the stream is dropped at once
    Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => Liveness::Closed,
    Ok(Err(_)) => Liveness::Filtered, // unreachable / reset / resolve failure: no liveness signal
    Err(_) => Liveness::Filtered,     // timed out
  }
}

// ---- TCP streams ------------------------------------------------------------

#[cfg(feature = "tls")]
type TlsTcp = TlsStream<TcpStream>;

/// The stream of a `Conn` taken apart (`Conn::take`), its halves joined
/// again: for a protocol that runs over it.
pub enum Carrier {
  Tcp(TcpStream),
  #[cfg(feature = "tls")]
  Tls(Box<TlsStream<TcpStream>>),
}

impl Carrier {
  /// The remote peer's address. It fails on a socket that is dead.
  pub fn peer_addr(&self) -> io::Result<SocketAddr> {
    match self {
      Carrier::Tcp(tcp) => tcp.peer_addr(),
      #[cfg(feature = "tls")]
      Carrier::Tls(tls) => tls.get_ref().0.peer_addr(),
    }
  }

  /// Move the socket to the runtime this is called on. A socket belongs to
  /// the runtime that opened it, and makes no progress while that runtime's
  /// thread is busy; a TLS session above it moves along unchanged. The error
  /// is the OS's, and leaves the carrier where it was. Panics outside a
  /// runtime, as tokio's sockets do.
  pub fn rehome(&mut self) -> io::Result<()> {
    match self {
      Carrier::Tcp(tcp) => rehome(tcp),
      #[cfg(feature = "tls")]
      Carrier::Tls(tls) => rehome(tls.get_mut().0),
    }
  }
}

/// Replace `tcp` by the same socket registered with the current runtime. A
/// tokio socket cannot change its runtime, so this is a second descriptor of
/// the socket; the first closes here, which the connection does not notice.
fn rehome(tcp: &mut TcpStream) -> io::Result<()> {
  let twin: std::net::TcpStream = SockRef::from(&*tcp).try_clone()?.into();
  twin.set_nonblocking(true)?; // tokio adopts only nonblocking sockets
  *tcp = TcpStream::from_std(twin)?;
  Ok(())
}

/// The read half of a `Conn`: the TCP half, or a half of a split TLS stream.
enum ReadPart {
  Tcp(OwnedReadHalf),
  #[cfg(feature = "tls")]
  Tls(tokio::io::ReadHalf<TlsTcp>),
}

impl AsyncRead for ReadPart {
  fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
    match self.get_mut() {
      ReadPart::Tcp(r) => Pin::new(r).poll_read(cx, buf),
      #[cfg(feature = "tls")]
      ReadPart::Tls(r) => match Pin::new(r).poll_read(cx, buf) {
        // A peer that closes without close_notify ends the stream, as a
        // TCP close does: most servers skip it.
        Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => Poll::Ready(Ok(())),
        other => other,
      },
    }
  }
}

/// The write half of a `Conn`, the mirror of `ReadPart`. The TCP half's
/// writes are bounded (`wire::BoundedWrite`); a TLS stream bounds its own.
enum WritePart {
  Tcp(crate::wire::BoundedWrite<OwnedWriteHalf>),
  #[cfg(feature = "tls")]
  Tls(tokio::io::WriteHalf<TlsTcp>),
}

impl WritePart {
  /// One attempt, without waiting, to send close_notify ahead of the drop
  /// that ends the connection; a plain TCP half needs none.
  fn try_close_notify(&mut self) {
    #[cfg(feature = "tls")]
    if let WritePart::Tls(w) = self {
      let _ = Pin::new(w).poll_shutdown(&mut Context::from_waker(std::task::Waker::noop()));
    }
  }
}

impl AsyncWrite for WritePart {
  fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
    match self.get_mut() {
      WritePart::Tcp(w) => Pin::new(w).poll_write(cx, buf),
      #[cfg(feature = "tls")]
      WritePart::Tls(w) => Pin::new(w).poll_write(cx, buf),
    }
  }

  fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    match self.get_mut() {
      WritePart::Tcp(w) => Pin::new(w).poll_flush(cx),
      #[cfg(feature = "tls")]
      WritePart::Tls(w) => Pin::new(w).poll_flush(cx),
    }
  }

  // On TLS this sends close_notify, then the TCP FIN.
  fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    match self.get_mut() {
      WritePart::Tcp(w) => Pin::new(w).poll_shutdown(cx),
      #[cfg(feature = "tls")]
      WritePart::Tls(w) => Pin::new(w).poll_shutdown(cx),
    }
  }
}

/// A connected TCP stream: a byte duplex. The read half is read through the
/// `readable()` view (a `ByteStream` that advances only as it is polled);
/// writes go straight out under a lock so concurrent writes serialize instead
/// of racing. The write half is held in an `Option` taken across awaits (no
/// borrow is held across `.await`), the same shape as the p2p `Stream`.
/// `close()` ends both halves gracefully, `abort(reason)` with an error the
/// reader reports; dropping the `Conn` closes the socket. Over TLS the
/// halves are the split TLS stream's, and the negotiated protocol, the
/// peer's key and whether the handshake resumed are read once, after the
/// handshake; a client connection also records the identity of its options
/// (`tls::client_identity`).
pub struct Conn {
  read: ReadSlot<ReadPart>,
  write: Mutex<Option<WritePart>>,
  peer: SocketAddr,
  closing: Closing,
  alpn: Option<String>,
  peer_key: Option<String>,
  resumed: bool,
  #[cfg(feature = "tls")]
  client_identity: Option<tls::ClientIdentity>,
}

/// What a write reports once the connection was closed (not aborted).
const CONN_CLOSED: &str = "connection is closed";

impl Conn {
  fn from_stream(stream: TcpStream) -> Result<Conn, String> {
    let peer = stream.peer_addr().map_err(|e| e.to_string())?;
    let _ = stream.set_nodelay(true);
    let (read, write) = stream.into_split();
    Ok(Conn::from_parts(
      ReadPart::Tcp(read),
      WritePart::Tcp(crate::wire::BoundedWrite::new(write)),
      peer,
      None,
      None,
      false,
    ))
  }

  /// `client_identity` is the client's options identity, `None` on the
  /// server side.
  #[cfg(feature = "tls")]
  fn from_tls(stream: TlsTcp, client_identity: Option<tls::ClientIdentity>) -> Result<Conn, String> {
    let (tcp, state) = stream.get_ref();
    let peer = tcp.peer_addr().map_err(|e| e.to_string())?;
    let alpn = tls::alpn_protocol(state);
    let peer_key = tls::peer_key(state);
    let resumed = state.handshake_kind() == Some(HandshakeKind::Resumed);
    let (read, write) = tokio::io::split(stream);
    let mut conn = Conn::from_parts(ReadPart::Tls(read), WritePart::Tls(write), peer, alpn, peer_key, resumed);
    conn.client_identity = client_identity;
    Ok(conn)
  }

  fn from_parts(
    read: ReadPart,
    write: WritePart,
    peer: SocketAddr,
    alpn: Option<String>,
    peer_key: Option<String>,
    resumed: bool,
  ) -> Conn {
    Conn {
      read: ReadSlot::new(read),
      write: Mutex::new(Some(write)),
      peer,
      closing: Closing::new(),
      alpn,
      peer_key,
      resumed,
      #[cfg(feature = "tls")]
      client_identity: None,
    }
  }

  /// The read half as a `ByteStream`: at most `READ_CHUNK` bytes per chunk,
  /// pulled as the consumer polls, ending at end-of-stream or when the
  /// connection is closed (as an error when aborted). One view per
  /// connection. Dropping it keeps the read half until `close()`, so a
  /// consumer that stops reading can still `start_tls`; on the wire this is
  /// the same, since dropping a read half sends nothing.
  pub fn readable(&self) -> ByteStream {
    read_view(&self.read, &self.closing, READ_CHUNK)
  }

  /// Write all of `bytes`, serialized behind the write lock. Errors once the
  /// write side was ended (`close_write`), the connection closed or aborted,
  /// or when the write fails.
  pub async fn write(&self, bytes: Vec<u8>) -> Result<(), String> {
    let mut guard = self.write.lock().await;
    let Some(w) = guard.as_mut() else {
      return Err(self.write_closed());
    };
    // The flush sends what TLS still holds in its record buffer; on plain
    // TCP it is a no-op.
    let r = tokio::select! {
      r = async {
        w.write_all(&bytes).await?;
        w.flush().await
      } => r.map_err(|e| e.to_string()),
      _ = self.closing.closed() => Err(self.closing.write_error(CONN_CLOSED)),
    };
    if self.closing.is_closed() {
      guard.take(); // close() could not reach the locked write half; drop it here so FIN still goes out
    }
    r
  }

  /// Half-close: flush and shut down the write side (the peer sees FIN, after
  /// close_notify over TLS), keeping the read side open. After it, `write` errors; reads continue until the peer
  /// closes. Idempotent, and a no-op once the connection is closed.
  pub async fn close_write(&self) -> Result<(), String> {
    let mut guard = self.write.lock().await;
    let Some(w) = guard.as_mut() else {
      return Ok(());
    };
    let r = tokio::select! {
      r = w.shutdown() => r.map_err(|e| e.to_string()),
      _ = self.closing.closed() => Err(self.closing.write_error(CONN_CLOSED)),
    };
    guard.take();
    r
  }

  /// Close the connection now: a pending read ends, both halves are dropped
  /// (dropping the write half sends FIN) and the fd is released. Bytes already
  /// handed to the OS still flush. Over TLS, close_notify goes out first if
  /// the socket takes it without waiting. Idempotent.
  pub fn close(&self) {
    self.closing.close();
    self.release();
  }

  /// Close the connection with an error: as `close()`, except that a pending
  /// or later read reports `reason` instead of end-of-stream, and so does a
  /// write in flight. TCP has no abortive half-close, so the peer still sees
  /// FIN. Idempotent (the first end wins).
  pub fn abort(&self, reason: String) {
    self.closing.abort(reason);
    self.release();
  }

  fn release(&self) {
    self.read.close();
    if let Ok(mut guard) = self.write.try_lock() {
      if let Some(mut w) = guard.take() {
        w.try_close_notify();
      }
    } // else a write is in flight; its closed branch drops the half
  }

  /// Take the stream out, for a protocol that runs over it (TLS, SSH). The
  /// `Conn` is spent: its view ends (a pending read as end-of-stream) and
  /// its writes fail. Waits for a write in flight to finish first. Fails, and
  /// takes nothing, on a `Conn` that is closed, half-closed, or whose peer
  /// ended its side. `api` names the call in the error.
  pub async fn take(&self, api: &str) -> Result<Carrier, String> {
    let mut write_slot = self.write.lock().await;
    let Some(write) = write_slot.take() else {
      return Err(format!("{api}: {}", self.write_closed()));
    };
    let Some(read) = self.read.take() else {
      *write_slot = Some(write);
      drop(write_slot);
      // A close() while the slot was locked could not drop the half.
      if self.closing.is_closed() {
        self.release();
        return Err(format!("{api}: {}", self.write_closed()));
      }
      return Err(format!("{api}: the connection's read side has ended"));
    };
    // Ends the old view and its writes; the halves are out of their slots
    // already, so nothing is dropped.
    self.closing.close();
    match (read, write) {
      (ReadPart::Tcp(read), WritePart::Tcp(write)) => {
        read.reunite(write.into_inner()).map(Carrier::Tcp).map_err(|e| format!("{api}: {e}"))
      }
      #[cfg(feature = "tls")]
      (ReadPart::Tls(read), WritePart::Tls(write)) => Ok(Carrier::Tls(Box::new(read.unsplit(write)))),
      #[cfg(feature = "tls")]
      _ => Err(format!("{api}: the connection's halves are of two streams")),
    }
  }

  fn write_closed(&self) -> String {
    if self.closing.is_closed() {
      self.closing.write_error(CONN_CLOSED)
    } else {
      "write side is closed".to_string()
    }
  }

  /// The remote peer's address.
  pub fn remote_addr(&self) -> SocketAddr {
    self.peer
  }

  /// The protocol agreed by ALPN; `None` on plain TCP or when none was.
  pub fn alpn_protocol(&self) -> Option<String> {
    self.alpn.clone()
  }

  /// The SHA-256 of the peer's SubjectPublicKeyInfo, lowercase hex; `None`
  /// on plain TCP or without a peer certificate.
  pub fn peer_key(&self) -> Option<String> {
    self.peer_key.clone()
  }

  /// Whether the handshake resumed an earlier session (see
  /// `tls::ClientConfigs`); `false` on plain TCP and after a full
  /// handshake.
  pub fn resumed(&self) -> bool {
    self.resumed
  }

  /// The identity of the client options this TLS connection was made with
  /// (`tls::client_identity`), as its caller recorded it; `None` on plain
  /// TCP, on the server side, and on a client connection made without one.
  #[cfg(feature = "tls")]
  pub fn client_identity(&self) -> Option<tls::ClientIdentity> {
    self.client_identity
  }
}

/// Open a TCP connection to `host:port`, bounded by `timeout_ms`. Unlike `probe`
/// this hands back a live `Conn` for app protocols / banner grabs; a refused or
/// timed-out connect comes back as a plain message string.
pub async fn connect(host: &str, port: u16, timeout_ms: u64) -> Result<Conn, String> {
  Conn::from_stream(tcp_connect(host, port, timeout_ms).await?)
}

async fn tcp_connect(host: &str, port: u16, timeout_ms: u64) -> Result<TcpStream, String> {
  match tokio::time::timeout(Duration::from_millis(timeout_ms), TcpStream::connect((host, port))).await {
    Ok(Ok(s)) => Ok(s),
    Ok(Err(e)) => Err(format!("connect {host}:{port}: {e}")),
    Err(_) => Err(format!("connect {host}:{port} timed out after {timeout_ms}ms")),
  }
}

/// Open a TLS connection to `host:port`: the TCP connect and the handshake
/// as the client, both within `timeout_ms`. `server_name` is what the
/// server is verified as and what goes out as SNI (see `tls::server_name`).
/// `identity` is the identity of the options `config` was built from, which
/// the `Conn` records (`Conn::client_identity`).
#[cfg(feature = "tls")]
pub async fn connect_tls(
  host: &str,
  port: u16,
  timeout_ms: u64,
  config: Arc<tls::ClientConfig>,
  server_name: ServerName<'static>,
  identity: Option<tls::ClientIdentity>,
) -> Result<Conn, String> {
  let start = tokio::time::Instant::now();
  let stream = tcp_connect(host, port, timeout_ms).await?;
  let left = Duration::from_millis(timeout_ms).saturating_sub(start.elapsed());
  match tokio::time::timeout(left, TlsConnector::from(config).connect(server_name, stream)).await {
    Ok(Ok(stream)) => Conn::from_tls(TlsStream::Client(stream), identity),
    Ok(Err(e)) => Err(format!("TLS handshake with {host}:{port}: {}", tls::handshake_error(&e))),
    Err(_) => Err(format!("connect {host}:{port} timed out after {timeout_ms}ms")),
  }
}

/// Which side of the handshake `start_tls` takes.
#[cfg(feature = "tls")]
pub enum TlsRole {
  /// The client: `server_name` is what the server is verified as and what
  /// goes out as SNI; `None` verifies the peer's IP address, which suits a
  /// pinned server (the pin skips the name check). `identity` is the
  /// identity of the options `config` was built from, as in `connect_tls`.
  Client {
    config: Arc<tls::ClientConfig>,
    server_name: Option<ServerName<'static>>,
    identity: Option<tls::ClientIdentity>,
  },
  /// The server, for SMTP, IMAP and XMPP `STARTTLS` servers.
  Server(Arc<tls::ServerConfig>),
}

/// Upgrade an open plain `Conn` to TLS in `role`, and return the new
/// `Conn`; the handshake is bounded by `timeout_ms`. The old `Conn` is spent
/// (`Conn::take`), also when the handshake fails. Fails, and leaves the
/// `Conn` as it was, on one that is TLS already, closed, half-closed, or
/// whose peer ended its side.
#[cfg(feature = "tls")]
pub async fn start_tls(conn: &Conn, timeout_ms: u64, role: TlsRole) -> Result<Conn, String> {
  // Checked before the take, so a TLS connection stays usable.
  let tls_already = "startTls: the connection is TLS already";
  if matches!(*conn.write.lock().await, Some(WritePart::Tls(_))) {
    return Err(tls_already.to_string());
  }
  let Carrier::Tcp(stream) = conn.take("startTls").await? else {
    return Err(tls_already.to_string());
  };
  let peer = conn.peer;
  let timeout = Duration::from_millis(timeout_ms);
  let (upgraded, identity) = match role {
    TlsRole::Client { config, server_name, identity } => {
      let server_name = server_name.unwrap_or_else(|| ServerName::IpAddress(peer.ip().into()));
      let handshake = TlsConnector::from(config).connect(server_name, stream);
      (tokio::time::timeout(timeout, handshake).await.map(|r| r.map(TlsStream::Client)), identity)
    }
    TlsRole::Server(config) => {
      let handshake = TlsAcceptor::from(config).accept(stream);
      (tokio::time::timeout(timeout, handshake).await.map(|r| r.map(TlsStream::Server)), None)
    }
  };
  match upgraded {
    Ok(Ok(stream)) => Conn::from_tls(stream, identity),
    Ok(Err(e)) => Err(format!("TLS handshake with {peer}: {}", tls::handshake_error(&e))),
    Err(_) => Err(format!("TLS handshake with {peer} timed out after {timeout_ms}ms")),
  }
}

/// A bound TCP listener. `accept` yields one `Conn` per incoming connection; the
/// marshalling layer turns repeated calls into an async-iterable. `close()`
/// releases the port and resolves a pending `accept` with `Ok(None)`.
pub struct Listener {
  inner: SyncMutex<Option<Arc<TcpListener>>>,
  closed: CancellationToken,
  #[cfg(feature = "tls")]
  tls: Option<TlsAccept>,
}

/// The TLS side of a `listen_tls` listener: the acceptor, the certificate
/// it presents (`set_certificate`), and the handshakes in flight, each a
/// task of its own so a stalled client holds up no other.
#[cfg(feature = "tls")]
struct TlsAccept {
  acceptor: TlsAcceptor,
  cert: tls::ServerCert,
  handshakes: Mutex<tokio::task::JoinSet<Option<Conn>>>,
}

/// Bind a TCP listener to `host:port` (port `0` = OS-assigned).
pub async fn listen(host: &str, port: u16) -> Result<Listener, String> {
  let inner = TcpListener::bind((host, port)).await.map_err(|e| format!("listen {host}:{port}: {e}"))?;
  Ok(Listener {
    inner: SyncMutex::new(Some(Arc::new(inner))),
    closed: CancellationToken::new(),
    #[cfg(feature = "tls")]
    tls: None,
  })
}

/// Bind a TLS listener to `host:port`: `accept` yields the connections whose
/// handshake as the server finished. A handshake that fails or takes longer
/// than `tls::HANDSHAKE_TIMEOUT` drops its connection and never reaches `accept`.
#[cfg(feature = "tls")]
pub async fn listen_tls(host: &str, port: u16, server: tls::ServerTls) -> Result<Listener, String> {
  let mut listener = listen(host, port).await?;
  listener.tls = Some(TlsAccept {
    acceptor: TlsAcceptor::from(server.config),
    cert: server.cert,
    handshakes: Mutex::new(tokio::task::JoinSet::new()),
  });
  Ok(listener)
}

impl Listener {
  /// Accept the next incoming connection; `Ok(None)` once closed. The pending
  /// accept holds its own `Arc` of the socket, so `close()` both unblocks it and
  /// releases the fd as soon as this future settles.
  pub async fn accept(&self) -> Result<Option<Conn>, String> {
    let Some(listener) = self.inner.lock().expect("net listener lock").clone() else {
      return Ok(None);
    };
    #[cfg(feature = "tls")]
    if let Some(tls) = &self.tls {
      return self.accept_tls(&listener, tls).await;
    }
    tokio::select! {
      r = listener.accept() => match r {
        Ok((stream, _peer)) => Conn::from_stream(stream).map(Some),
        Err(e) => Err(e.to_string()),
      },
      _ = self.closed.cancelled() => Ok(None),
    }
  }

  /// The TLS `accept`: takes in TCP connections and starts their handshakes
  /// while it waits for the first handshake to finish. The handshakes run
  /// on their own, so they advance between two `accept`s too.
  #[cfg(feature = "tls")]
  async fn accept_tls(&self, listener: &TcpListener, tls: &TlsAccept) -> Result<Option<Conn>, String> {
    let mut handshakes = tls.handshakes.lock().await;
    loop {
      tokio::select! {
        r = listener.accept() => {
          let (stream, _peer) = r.map_err(|e| e.to_string())?;
          let _ = stream.set_nodelay(true);
          let acceptor = tls.acceptor.clone();
          handshakes.spawn(async move {
            match tokio::time::timeout(tls::HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
              Ok(Ok(stream)) => Conn::from_tls(TlsStream::Server(stream), None).ok(),
              _ => None,
            }
          });
        }
        Some(done) = handshakes.join_next() => {
          if let Ok(Some(conn)) = done {
            return Ok(Some(conn));
          }
        }
        _ = self.closed.cancelled() => {
          handshakes.abort_all();
          return Ok(None);
        }
      }
    }
  }

  /// Close the listener: release the port and unblock a pending `accept`.
  /// Handshakes in flight are dropped. Idempotent.
  pub fn close(&self) {
    self.closed.cancel();
    self.inner.lock().expect("net listener lock").take();
    #[cfg(feature = "tls")]
    if let Some(tls) = &self.tls {
      // A pending accept holds the lock; it aborts them itself as it ends.
      if let Ok(mut handshakes) = tls.handshakes.try_lock() {
        handshakes.abort_all();
      }
    }
  }

  /// Present `cert` and `key` (PEM) from the next handshake on
  /// (`tls::ServerCert::set`); the connections accepted before keep theirs.
  /// An error for a bad pair, which leaves the current one in place, and
  /// for a plain listener (`listen`, every listener of a build without TLS).
  pub fn set_certificate(&self, cert: &[u8], key: &[u8]) -> Result<(), String> {
    #[cfg(feature = "tls")]
    if let Some(tls) = &self.tls {
      return tls.cert.set(cert, key);
    }
    let _ = (cert, key);
    Err("a plain TCP listener has no certificate (listen, not listenTls)".to_string())
  }

  /// The bound local address (with the OS-assigned port when `0` was requested).
  /// `None` once closed.
  pub fn local_addr(&self) -> Option<SocketAddr> {
    self.inner.lock().expect("net listener lock").as_ref().and_then(|l| l.local_addr().ok())
  }
}

// ---- UDP / multicast --------------------------------------------------------

/// A bound UDP socket with the multicast / broadcast knobs the peer beacon needs.
/// Bound through `socket2` so `SO_REUSEADDR` / `SO_REUSEPORT` can be set before
/// bind (tokio's `UdpSocket::bind` can't), letting several listeners share the
/// beacon port and a restart re-bind immediately.
pub struct Udp {
  inner: SyncMutex<Option<Arc<UdpSocket>>>,
  closed: CancellationToken,
}

/// Bind a UDP socket to `0.0.0.0:port` (port `0` = OS-assigned). `reuse` sets
/// `SO_REUSEADDR` (and `SO_REUSEPORT` on Unix) so multiple sockets can bind the
/// same multicast port.
pub async fn udp_bind(port: u16, reuse: bool) -> Result<Udp, String> {
  let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).map_err(|e| e.to_string())?;
  if reuse {
    socket.set_reuse_address(true).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    socket.set_reuse_port(true).map_err(|e| e.to_string())?;
  }
  let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
  socket.bind(&SockAddr::from(addr)).map_err(|e| format!("udp bind :{port}: {e}"))?;
  socket.set_nonblocking(true).map_err(|e| e.to_string())?; // tokio adopts only nonblocking sockets
  let std_socket: std::net::UdpSocket = socket.into();
  let inner = UdpSocket::from_std(std_socket).map_err(|e| e.to_string())?;
  Ok(Udp { inner: SyncMutex::new(Some(Arc::new(inner))), closed: CancellationToken::new() })
}

impl Udp {
  /// The live socket, or an error once closed. For the sync setters and `send`.
  fn socket(&self) -> Result<Arc<UdpSocket>, String> {
    self.inner.lock().expect("net udp lock").clone().ok_or_else(|| "socket is closed".to_string())
  }

  /// Send a datagram to `host:port` — a multicast group, a broadcast address, or a
  /// unicast peer. Returns the number of bytes sent.
  pub async fn send(&self, data: &[u8], host: &str, port: u16) -> Result<usize, String> {
    self.socket()?.send_to(data, (host, port)).await.map_err(|e| e.to_string())
  }

  /// Receive one datagram, returning its bytes and the sender's `ip` and `port`;
  /// `Ok(None)` once closed. The pending recv holds its own `Arc` of the socket,
  /// so `close()` both unblocks it and releases the fd as soon as this future
  /// settles.
  pub async fn recv(&self) -> Result<Option<(Vec<u8>, String, u16)>, String> {
    let Some(sock) = self.inner.lock().expect("net udp lock").clone() else {
      return Ok(None);
    };
    let mut buf = vec![0u8; UDP_RECV_MAX];
    let (n, from) = tokio::select! {
      r = sock.recv_from(&mut buf) => r.map_err(|e| e.to_string())?,
      _ = self.closed.cancelled() => return Ok(None),
    };
    buf.truncate(n);
    Ok(Some((buf, from.ip().to_string(), from.port())))
  }

  /// Close the socket: release the fd (and its bound port) and unblock a pending
  /// `recv`. Idempotent.
  pub fn close(&self) {
    self.closed.cancel();
    self.inner.lock().expect("net udp lock").take();
  }

  /// Allow sending to the broadcast address (`SO_BROADCAST`).
  pub fn set_broadcast(&self, on: bool) -> Result<(), String> {
    self.socket()?.set_broadcast(on).map_err(|e| e.to_string())
  }

  /// TTL for outgoing multicast (`1` keeps it on the local link).
  pub fn set_multicast_ttl(&self, ttl: u32) -> Result<(), String> {
    self.socket()?.set_multicast_ttl_v4(ttl).map_err(|e| e.to_string())
  }

  /// Whether multicast this socket sends loops back to sockets on this host.
  pub fn set_multicast_loop(&self, on: bool) -> Result<(), String> {
    self.socket()?.set_multicast_loop_v4(on).map_err(|e| e.to_string())
  }

  /// Join multicast `group` on the interface with address `iface` (`0.0.0.0` lets
  /// the OS choose). Required to receive that group's datagrams.
  pub fn join_multicast(&self, group: Ipv4Addr, iface: Ipv4Addr) -> Result<(), String> {
    self.socket()?.join_multicast_v4(group, iface).map_err(|e| e.to_string())
  }

  /// Leave a multicast group previously joined with `join_multicast`.
  pub fn leave_multicast(&self, group: Ipv4Addr, iface: Ipv4Addr) -> Result<(), String> {
    self.socket()?.leave_multicast_v4(group, iface).map_err(|e| e.to_string())
  }

  /// The bound local address (with the OS-assigned port when `0` was requested).
  /// `None` once closed.
  pub fn local_addr(&self) -> Option<SocketAddr> {
    self.inner.lock().expect("net udp lock").as_ref().and_then(|s| s.local_addr().ok())
  }
}

// ---- ICMP echo ----------------------------------------------------------------

/// The outcome of an `icmp_echo` — infallible by design, like `probe`.
///
/// `Timeout` covers every "no evidence" case (no reply, unreachable, resolve
/// failure); `Unsupported` means this platform/configuration has no unprivileged
/// ICMP socket (Linux with `net.ipv4.ping_group_range` excluding us, Windows),
/// so the caller can distinguish "host silent" from "cannot ask".
pub enum IcmpEcho {
  Reply { payload: Vec<u8>, rtt_ms: f64 },
  Timeout,
  Unsupported,
}

/// Ping `host` once: send an ICMP echo request carrying `payload` and wait up to
/// `timeout_ms` for the matching reply. A purpose-built probe over an
/// unprivileged ICMP socket (`SOCK_DGRAM`, `IPPROTO_ICMP`) — no packet crafting
/// is exposed, matching `probe`'s "infallible outcome" philosophy. IPv4 only,
/// like the rest of this module.
pub async fn icmp_echo(host: &str, payload: Vec<u8>, timeout_ms: u64) -> IcmpEcho {
  let Ok(addrs) = tokio::net::lookup_host((host, 0)).await else {
    return IcmpEcho::Timeout;
  };
  let Some(addr) = addrs.into_iter().find(|a| a.is_ipv4()) else {
    return IcmpEcho::Timeout;
  };
  // The socket API is blocking (socket2; tokio has no ICMP type), so the
  // send/recv loop runs on the blocking pool.
  tokio::task::spawn_blocking(move || blocking_echo(addr, payload, timeout_ms)).await.unwrap_or(IcmpEcho::Timeout)
}

fn blocking_echo(addr: SocketAddr, payload: Vec<u8>, timeout_ms: u64) -> IcmpEcho {
  use std::io::Read;
  use std::time::Instant;

  let Ok(mut socket) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4)) else {
    return IcmpEcho::Unsupported;
  };
  const SEQ: u16 = 1; // one request per socket; correlation is seq + payload
  let packet = build_echo_request(SEQ, &payload);
  let start = Instant::now();
  let deadline = start + Duration::from_millis(timeout_ms);
  if socket.send_to(&packet, &SockAddr::from(addr)).is_err() {
    return IcmpEcho::Timeout; // unreachable etc.: no liveness evidence, like probe
  }
  let mut buf = vec![0u8; UDP_RECV_MAX];
  loop {
    let now = Instant::now();
    if now >= deadline {
      return IcmpEcho::Timeout;
    }
    if socket.set_read_timeout(Some(deadline - now)).is_err() {
      return IcmpEcho::Timeout;
    }
    let n = match socket.read(&mut buf) {
      Ok(n) => n,
      Err(_) => return IcmpEcho::Timeout, // read timeout, or an ICMP error surfaced
    };
    match parse_echo_reply(&buf[..n]) {
      // Compare payloads too: the kernel rewrites the id on Linux ping sockets,
      // so seq + payload is the correlation that works on every platform.
      Some((SEQ, reply)) if reply == payload.as_slice() => {
        let rtt_ms = start.elapsed().as_secs_f64() * 1000.0;
        return IcmpEcho::Reply { payload: reply.to_vec(), rtt_ms };
      }
      _ => continue, // a stray datagram (someone else's reply); keep waiting
    }
  }
}

/// Build an ICMP echo request (type 8): header + `payload`. The id field is left
/// 0 — Linux ping sockets overwrite it with the socket's own id anyway.
fn build_echo_request(seq: u16, payload: &[u8]) -> Vec<u8> {
  let mut pkt = vec![0u8; 8 + payload.len()];
  pkt[0] = 8; // echo request, code 0
  pkt[6..8].copy_from_slice(&seq.to_be_bytes());
  pkt[8..].copy_from_slice(payload);
  let sum = inet_checksum(&pkt);
  pkt[2..4].copy_from_slice(&sum.to_be_bytes());
  pkt
}

/// Parse an ICMP echo reply (type 0), returning `(seq, payload)`. Handles the
/// platform quirk that BSD/macOS delivers the IPv4 header in front of the ICMP
/// message on DGRAM ICMP sockets while Linux does not (an ICMP type is < 64, so
/// the 0x4_ version nibble of an IPv4 header is unambiguous).
fn parse_echo_reply(buf: &[u8]) -> Option<(u16, &[u8])> {
  let icmp = if buf.first().map(|b| b >> 4) == Some(4) {
    let ihl = usize::from(buf[0] & 0x0f) * 4;
    buf.get(ihl..)?
  } else {
    buf
  };
  if icmp.len() < 8 || icmp[0] != 0 {
    return None;
  }
  Some((u16::from_be_bytes([icmp[6], icmp[7]]), &icmp[8..]))
}

/// The Internet checksum (RFC 1071): one's-complement sum of 16-bit words.
fn inet_checksum(data: &[u8]) -> u16 {
  let mut sum = 0u32;
  let mut words = data.chunks_exact(2);
  for w in &mut words {
    sum += u32::from(u16::from_be_bytes([w[0], w[1]]));
  }
  if let [last] = words.remainder() {
    sum += u32::from(*last) << 8;
  }
  while sum >> 16 != 0 {
    sum = (sum & 0xffff) + (sum >> 16);
  }
  !(sum as u16)
}

// ---- Interface enumeration --------------------------------------------------

/// One address bound to an interface.
pub struct InterfaceAddress {
  pub ip: String,
  pub prefix: u8,
  /// `"v4"` or `"v6"`.
  pub family: &'static str,
}

/// A local network interface — the cross-platform replacement for parsing
/// `ip addr` to find the subnet to scan. Pick the first non-`loopback`, `up`
/// interface with a private IPv4 address and derive the CIDR from `ip` / `prefix`.
pub struct NetInterface {
  pub name: String,
  pub mac: Option<String>,
  pub up: bool,
  /// Holds the default route: the interface other hosts on the LAN reach.
  pub default: bool,
  pub loopback: bool,
  pub multicast: bool,
  pub addresses: Vec<InterfaceAddress>,
}

/// Enumerate local interfaces and their addresses (via `netdev`, which reads the
/// OS directly — no subprocess). Cross-platform incl. Android, where `/proc/net`
/// is restricted to apps but the netlink path `netdev` uses still works.
pub fn interfaces() -> Vec<NetInterface> {
  netdev::get_interfaces()
    .into_iter()
    .map(|iface| {
      let mut addrs = Vec::with_capacity(iface.ipv4.len() + iface.ipv6.len());
      for net in &iface.ipv4 {
        addrs.push(InterfaceAddress { ip: net.addr().to_string(), prefix: net.prefix_len(), family: "v4" });
      }
      for net in &iface.ipv6 {
        addrs.push(InterfaceAddress { ip: net.addr().to_string(), prefix: net.prefix_len(), family: "v6" });
      }
      NetInterface {
        name: iface.name.clone(),
        mac: iface.mac_addr.as_ref().map(|m| m.to_string()),
        up: iface.is_up(),
        default: iface.default,
        loopback: iface.is_loopback(),
        multicast: iface.is_multicast(),
        addresses: addrs,
      }
    })
    .collect()
}
