//! The HTTPS server of `forge::http`, built from its pieces the way flux:http's
//! `serve` builds it: `bind_listener`, `ServerShared`, `accept_loop`, and a
//! `serve_tls_connection` task per socket, all on a `LocalSet` with
//! `spawn_local`, the HTTP/2 streams spawned through a `LocalExecutor`.

use std::future::{poll_fn, Future};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{watch, Notify};
use tokio::task::{spawn_local, LocalSet};

use super::tls::{server_config_of, CA, CLIENT, CLIENT_KEY, CLIENT_PIN, SERVER, SERVER_KEY};
use super::websocket::run;
use crate::fetch::{send, Client};
use crate::http::*;
use crate::logger::{default_logger, LogLevel, Logger};
use crate::stream::ByteStream;
use crate::tls::{client_config, ClientAuth, ClientOptions, ServerConfig};
use crate::websocket::{
  accept_upgrade, run_reader, run_writer, Kind, PendingSocket, SocketSink, Topics, WsDispatch, CLOSE_ANSWER_GRACE,
  DEFAULT_BACKPRESSURE_LIMIT, MESSAGE_MAX_BYTES, SEND_BUFFER_MAX_BYTES,
};

/// The protocols the server accepts by ALPN, as flux:http's `serve` does.
const SERVE_ALPN: [&str; 2] = ["h2", "http/1.1"];

/// How long a round trip may take beside a stalled client: well under the
/// handshake limit, so a handshake that waited on the stalled one fails it.
const STALL_BUDGET: Duration = Duration::from_secs(2);

/// How long a stopped connection may take to finish its closing handshake.
const CLOSE_BUDGET: Duration = Duration::from_secs(2);

/// Start an HTTPS server on 127.0.0.1 over `config`, answering with
/// `handler`; its port and its shutdown signal. Must run on a `LocalSet`.
fn https_server<H, Fut>(config: Arc<ServerConfig>, handler: H) -> (u16, Arc<ServerShared>)
where
  H: Fn(RequestParts) -> Fut + Clone + 'static,
  Fut: Future<Output = Reply> + 'static,
{
  https_server_with(ServeLimits::default(), config, handler)
}

/// `https_server` with `limits` on its connections.
fn https_server_with<H, Fut>(limits: ServeLimits, config: Arc<ServerConfig>, handler: H) -> (u16, Arc<ServerShared>)
where
  H: Fn(RequestParts) -> Fut + Clone + 'static,
  Fut: Future<Output = Reply> + 'static,
{
  https_server_logged(limits, config, handler, default_logger())
}

/// `https_server_with`, its connections logging to `logger`.
fn https_server_logged<H, Fut>(
  limits: ServeLimits,
  config: Arc<ServerConfig>,
  handler: H,
  logger: Logger,
) -> (u16, Arc<ServerShared>)
where
  H: Fn(RequestParts) -> Fut + Clone + 'static,
  Fut: Future<Output = Reply> + 'static,
{
  let listener = bind_listener("127.0.0.1", 0).expect("bind");
  let port = listener.local_addr().expect("bound address").port();
  let shared = ServerShared::new(limits);
  let loop_shared = shared.clone();
  spawn_local(async move {
    let exec = LocalExecutor::new(|fut| {
      spawn_local(fut);
    });
    let conn_logger = logger.clone();
    let on_conn = move |remote, sock, life| {
      let conn =
        serve_tls_connection(sock, config.clone(), remote, handler.clone(), conn_logger.clone(), life, exec.clone());
      spawn_local(conn);
    };
    accept_loop(listener, logger, loop_shared, on_conn).await;
  });
  (port, shared)
}

/// Close `shared` with no bound, for a test that is done with its server.
fn stop(shared: &Arc<ServerShared>) {
  let _ = shared.close(None);
}

/// Answers every request with its method, url and `Host` header: over h2
/// the server synthesizes the header from `:authority`, so both protocols
/// read the same.
async fn echo_request(parts: RequestParts) -> Reply {
  let host = parts.headers.iter().find(|(name, _)| name == "host").map(|(_, v)| v.as_str()).unwrap_or("-");
  Reply::text(200, &format!("{} {} {host}", parts.method, parts.url))
}

/// Answers every request with the client certificate's key, empty without one.
async fn echo_peer_key(parts: RequestParts) -> Reply {
  Reply::text(200, parts.peer_key.as_deref().unwrap_or(""))
}

fn ca_server(client_auth: ClientAuth) -> Arc<ServerConfig> {
  server_config_of(SERVER, SERVER_KEY, client_auth, &SERVE_ALPN).config
}

fn private_ca() -> ClientOptions {
  ClientOptions { ca_certs: vec![CA.to_vec()], ..Default::default() }
}

/// A fetch client (offering `h2` and `http/1.1`) over `opts`.
fn fetch_client(opts: &ClientOptions) -> Client {
  Client::with_tls("forge-test", &client_config(opts).expect("client config")).expect("fetch client")
}

async fn body_text(mut body: ByteStream) -> String {
  let mut bytes = Vec::new();
  while let Some(chunk) = poll_fn(|cx| body.as_mut().poll_next(cx)).await {
    bytes.extend_from_slice(&chunk.expect("body chunk"));
  }
  String::from_utf8(bytes).expect("utf-8 body")
}

/// GET `url` through `client`: whether it came over HTTP/2, and the body.
async fn get(client: &Client, url: &str) -> Result<(bool, String), String> {
  let resp = send(client, "GET", url, vec![], None).await.map_err(|e| e.to_string())?;
  assert_eq!(resp.status, 200);
  Ok((resp.http2, body_text(resp.body).await))
}

async fn local<F: Future>(fut: F) -> F::Output {
  LocalSet::new().run_until(fut).await
}

#[tokio::test]
async fn h2_round_trip_with_a_private_ca() {
  local(async {
    let (port, shared) = https_server(ca_server(ClientAuth::None), echo_request);
    let (http2, body) =
      get(&fetch_client(&private_ca()), &format!("https://127.0.0.1:{port}/x?y=1")).await.expect("fetch");
    assert!(http2, "the client agreed h2");
    assert_eq!(body, format!("GET /x?y=1 127.0.0.1:{port}"));
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn http1_round_trip_with_a_private_ca() {
  local(async {
    let (port, shared) = https_server(ca_server(ClientAuth::None), echo_request);
    let opts = ClientOptions { alpn: vec!["http/1.1".to_string()], ..private_ca() };
    let config = client_config(&opts).expect("client config");
    let client = reqwest::Client::builder()
      .http1_only()
      .tls_backend_preconfigured((*config).clone())
      .build()
      .expect("reqwest client");
    let resp = client.get(format!("https://127.0.0.1:{port}/x")).send().await.expect("fetch");
    assert_eq!(resp.version(), reqwest::Version::HTTP_11);
    assert_eq!(resp.text().await.expect("body"), format!("GET /x 127.0.0.1:{port}"));
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn any_client_cert_reports_the_peer_key() {
  local(async {
    let (port, shared) = https_server(ca_server(ClientAuth::AnyKey), echo_peer_key);
    let url = format!("https://127.0.0.1:{port}/");
    let with_cert = ClientOptions { cert: Some(CLIENT.to_vec()), key: Some(CLIENT_KEY.to_vec()), ..private_ca() };
    let (http2, body) = get(&fetch_client(&with_cert), &url).await.expect("fetch with a client certificate");
    assert!(http2);
    assert_eq!(body, CLIENT_PIN);
    // `AnyKey` requires a certificate: rustls refuses the handshake of a
    // client without one (over TLS 1.3 the client hears of it on its first
    // read), so the request fails rather than reaching the handler.
    assert!(get(&fetch_client(&private_ca()), &url).await.is_err(), "the server refuses a client without one");
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn a_stalled_client_does_not_hold_up_the_next_handshake() {
  local(async {
    let (port, shared) = https_server(ca_server(ClientAuth::None), echo_request);
    // Connects and never sends its ClientHello.
    let _stalled = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("raw connect");
    let url = format!("https://127.0.0.1:{port}/");
    let client = fetch_client(&private_ca());
    let round_trip = tokio::time::timeout(STALL_BUDGET, get(&client, &url));
    let (_, body) = round_trip.await.expect("within the budget").expect("fetch");
    assert_eq!(body, format!("GET / 127.0.0.1:{port}"));
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn a_client_hanging_up_on_a_graceful_shutdown_is_no_error() {
  local(async {
    let listener = bind_listener("127.0.0.1", 0).expect("bind");
    let port = listener.local_addr().expect("bound address").port();
    let shared = ServerShared::new(ServeLimits::default());
    let warnings = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = warnings.clone();
    let logger = Logger::new(move |level, _, msg| {
      if level == LogLevel::Warn {
        sink.lock().unwrap_or_else(PoisonError::into_inner).push(msg.to_string());
      }
    });
    let client = fetch_client(&private_ca());
    let url = format!("https://127.0.0.1:{port}/");
    let fetch = spawn_local(async move {
      let fetched = get(&client, &url).await;
      (client, fetched)
    });
    let (sock, _) = listener.accept().await.expect("accept");
    let exec = LocalExecutor::new(|fut| {
      spawn_local(fut);
    });
    let conn = spawn_local(serve_tls_connection(
      sock,
      ca_server(ClientAuth::None),
      None,
      echo_request,
      logger,
      shared.connection(),
      exec,
    ));
    let (client, fetched) = fetch.await.expect("fetch task");
    assert!(fetched.expect("fetch").0, "the client agreed h2");
    // The server's closing handshake (GOAWAY and PING, then its TLS
    // close_notify) is still running when the client closes its pooled
    // connection, so the close_notify meets a reset socket: a broken pipe.
    stop(&shared);
    drop(client);
    tokio::time::timeout(CLOSE_BUDGET, conn).await.expect("the connection closes").expect("connection task");
    assert_eq!(*warnings.lock().unwrap_or_else(PoisonError::into_inner), Vec::<String>::new());
  })
  .await;
}

/// Echoes every text message back on its socket.
struct Echo;

impl WsDispatch for Echo {
  type Handle = Rc<SocketSink>;

  fn on_text(&self, sink: &Rc<SocketSink>, text: String) {
    sink.enqueue(Kind::Text, text.into_bytes());
  }
  fn on_binary(&self, _sink: &Rc<SocketSink>, _bytes: Vec<u8>) {}
  fn on_pong(&self, _sink: &Rc<SocketSink>, _bytes: Vec<u8>) {}
  fn on_drain(&self, _sink: &Rc<SocketSink>) {}
  fn on_close(&self, _sink: &Rc<SocketSink>, _code: u16, _reason: String) {}
}

/// Run an accepted upgrade's socket with `Echo`, as the host's socket tasks do.
async fn echo_socket(socket: PendingSocket, phase: watch::Receiver<Phase>) {
  let (read, write) = socket.accept(MESSAGE_MAX_BYTES).await.expect("upgraded");
  let (sink, queue) =
    SocketSink::new(Topics::default(), DEFAULT_BACKPRESSURE_LIMIT, SEND_BUFFER_MAX_BYTES, CLOSE_ANSWER_GRACE);
  let logger = default_logger();
  let writer = run_writer(write, queue, sink.clone(), &Echo, &sink, &logger);
  let reader = run_reader(read, sink.clone(), Rc::new(Notify::new()), phase, &Echo, &sink, &logger);
  tokio::join!(writer, reader);
}

#[tokio::test]
async fn a_websocket_upgrades_over_http1_on_the_https_server() {
  local(async {
    // The sockets' own stop signal: the handler exists before the server.
    let sockets = ServerShared::new(ServeLimits::default());
    let upgrade_sockets = sockets.clone();
    let upgrade = move |parts: RequestParts| {
      let sockets = upgrade_sockets.clone();
      async move {
        let handle = parts.upgrade.expect("an HTTP/1.1 request can upgrade");
        let (reply, socket) = accept_upgrade(&parts.headers, handle, &[]).expect("accept upgrade").into_parts();
        spawn_local(echo_socket(socket, sockets.subscribe()));
        reply
      }
    };
    let (port, server) = https_server(ca_server(ClientAuth::None), upgrade);
    // The client offers `http/1.1` only; the server would prefer `h2`.
    let tls = client_config(&private_ca()).expect("client config");
    let events = run(&format!("wss://localhost:{port}/echo"), tls).await;
    assert_eq!(events, ["open", "text: hello", "close: 1000 true"]);
    stop(&server);
    stop(&sockets);
  })
  .await;
}

// Header values cross as Latin-1, each byte one code point (the Fetch
// standard's isomorphic decode and encode): nothing outside ASCII is lost.
#[test]
fn header_values_are_latin1_both_ways() {
  let value = header_value_bytes("caf\u{E9} \u{FF}").expect("Latin-1 fits");
  assert_eq!(value.as_bytes(), b"caf\xE9 \xFF");
  assert_eq!(header_value_text(&value), "caf\u{E9} \u{FF}");
  let err = header_value_bytes("\u{20AC}").expect_err("above U+00FF");
  assert!(err.contains("U+20AC"), "{err}");
  assert!(header_value_bytes("a\r\nb").is_err());
  assert!(header_value_bytes("a\0b").is_err());
  assert!(header_name("x-ok").is_ok());
  assert!(header_name("x bad").is_err());
}

// A reply's status and headers follow the one header rule; a bad one is the
// host's to report, not a silent 500.
#[test]
fn a_reply_with_a_bad_header_or_status_is_an_error() {
  let bad_value = Reply::full(200, &[("x-a".to_string(), "a\u{1}b".to_string())], Vec::new());
  assert!(bad_value.err().is_some_and(|e| e.contains("x-a")));
  assert!(Reply::full(200, &[("bad name".to_string(), "v".to_string())], Vec::new()).is_err());
  assert!(Reply::full(1000, &[], Vec::new()).is_err());
  assert!(Reply::streamed(200, &[("x-ok".to_string(), "caf\u{E9}".to_string())]).is_ok());
}

#[test]
fn the_header_rule_is_one_for_names_methods_and_values() {
  use crate::header::{is_token, value_bytes, value_text};
  assert!(is_token("x-ok") && is_token("PATCH") && !is_token("") && !is_token("a b") && !is_token("caf\u{E9}"));
  assert_eq!(value_bytes("a\tb"), Ok(b"a\tb".to_vec()));
  assert!(value_bytes("a\u{7F}").is_err());
  assert_eq!(value_text(&[0xE9]), "\u{E9}");
}

// A blob reply carries the blob's bytes whether it is one buffer or parts
// read as they are sent; a bad status is the host's to report.
#[tokio::test]
async fn a_blob_reply_sends_the_blob() {
  use crate::blob::Blob;
  use http_body_util::BodyExt;
  let one = Blob::from_bytes(b"abc".to_vec());
  let parts = Blob::concat([Blob::from_bytes(b"ab".to_vec()), Blob::from_bytes(b"cd".to_vec())]);
  for (blob, expected) in [(one, &b"abc"[..]), (parts, &b"abcd"[..])] {
    let reply = Reply::blob(200, &[], &blob).expect("a reply");
    let body = reply.into_response().into_body().collect().await.expect("the body").to_bytes();
    assert_eq!(&body[..], expected);
  }
  assert!(Reply::blob(1000, &[], &Blob::default()).is_err());
}

// ---- Bounds and the close ----------------------------------------------------

/// The bound the lifetime tests give a server: short, so a test that waits
/// for one stays quick.
const SHORT_BOUND: Duration = Duration::from_millis(200);

/// How long past a bound an end may come and still count as the bound's:
/// loopback and a timer are late by milliseconds, not by this much.
const BOUND_SLACK: Duration = Duration::from_millis(1500);

/// How much longer than the keep-alive bound a silent handler takes: well
/// past it, so a bound that cut a request in flight would show.
const SILENT_HANDLER_FACTOR: u32 = 3;

/// A bound no test reaches.
const NEVER: Duration = Duration::from_secs(3600);

/// Start a plain HTTP server on 127.0.0.1 with `limits`, answering with
/// `handler`; its port and its lifecycle. Must run on a `LocalSet`.
fn http_server<H, Fut>(limits: ServeLimits, handler: H) -> (u16, Arc<ServerShared>)
where
  H: Fn(RequestParts) -> Fut + Clone + 'static,
  Fut: Future<Output = Reply> + 'static,
{
  http_server_logged(limits, handler, default_logger())
}

/// `http_server`, its connections logging to `logger`. The accept loop is
/// called before it is spawned, as flux's `serve` does, so the listener
/// counts as open at once.
fn http_server_logged<H, Fut>(limits: ServeLimits, handler: H, logger: Logger) -> (u16, Arc<ServerShared>)
where
  H: Fn(RequestParts) -> Fut + Clone + 'static,
  Fut: Future<Output = Reply> + 'static,
{
  let listener = bind_listener("127.0.0.1", 0).expect("bind");
  let port = listener.local_addr().expect("bound address").port();
  let shared = ServerShared::new(limits);
  let conn_logger = logger.clone();
  let on_conn = move |remote, sock, life| {
    spawn_local(serve_connection(sock, remote, handler.clone(), conn_logger.clone(), life));
  };
  spawn_local(accept_loop(listener, logger, shared.clone(), on_conn));
  (port, shared)
}

/// A logger that keeps its warnings, and them.
fn warnings() -> (Logger, Arc<Mutex<Vec<String>>>) {
  let kept = Arc::new(Mutex::new(Vec::<String>::new()));
  let sink = kept.clone();
  let logger = Logger::new(move |level, _, msg| {
    if level == LogLevel::Warn {
      sink.lock().unwrap_or_else(PoisonError::into_inner).push(msg.to_string());
    }
  });
  (logger, kept)
}

fn warned(kept: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
  kept.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Answers "up" at once.
async fn up(_: RequestParts) -> Reply {
  Reply::text(200, "up")
}

/// Answers "late" after `SHORT_BOUND * SILENT_HANDLER_FACTOR`.
async fn late(_: RequestParts) -> Reply {
  tokio::time::sleep(SHORT_BOUND * SILENT_HANDLER_FACTOR).await;
  Reply::text(200, "late")
}

/// A raw connection to `port` that sent `head`: half a request (a stalled
/// peer), or a whole one.
async fn raw_peer(port: u16, head: &str) -> tokio::net::TcpStream {
  use tokio::io::AsyncWriteExt;
  let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
  stream.write_all(head.as_bytes()).await.expect("send the head");
  stream
}

/// Read `stream` until the server ends it, within `budget`: what it got, or
/// `None` when the server still held it open.
async fn read_to_end(stream: &mut tokio::net::TcpStream, budget: Duration) -> Option<String> {
  use tokio::io::AsyncReadExt;
  let mut bytes = Vec::new();
  match tokio::time::timeout(budget, stream.read_to_end(&mut bytes)).await {
    Ok(_) => Some(String::from_utf8_lossy(&bytes).into_owned()),
    Err(_) => None,
  }
}

const HALF_A_HEAD: &str = "GET / HTTP/1.1\r\nHost: x\r\n";
const WHOLE_REQUEST: &str = "GET / HTTP/1.1\r\nHost: x\r\n\r\n";

#[tokio::test]
async fn half_a_header_block_is_closed_at_the_header_bound() {
  local(async {
    let limits = ServeLimits { headers_timeout: Some(SHORT_BOUND), keep_alive_timeout: Some(NEVER) };
    let (logger, kept) = warnings();
    let (port, shared) = http_server_logged(limits, up, logger);
    let started = tokio::time::Instant::now();
    let mut stalled = raw_peer(port, HALF_A_HEAD).await;
    let got = read_to_end(&mut stalled, SHORT_BOUND + BOUND_SLACK).await;
    assert!(got.is_some(), "the server closed the stalled connection");
    assert!(started.elapsed() >= SHORT_BOUND, "not before the bound");
    let said = warned(&kept);
    assert!(said.iter().any(|w| w.contains("did not arrive whole within 200 ms")), "{said:?}");
    // A whole request inside the bound is served.
    let mut whole = raw_peer(port, "GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
    let answer = read_to_end(&mut whole, BOUND_SLACK).await.expect("an answer");
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("up"), "{answer}");
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn an_idle_connection_is_closed_at_the_keep_alive_bound_but_a_request_in_flight_is_not() {
  local(async {
    let limits = ServeLimits { headers_timeout: Some(NEVER), keep_alive_timeout: Some(SHORT_BOUND) };
    let (logger, kept) = warnings();
    let (port, shared) = http_server_logged(limits, late, logger);
    let silent = SHORT_BOUND * SILENT_HANDLER_FACTOR;
    // The handler stays silent for three bounds, and is still answered; then
    // the connection idles out.
    let started = tokio::time::Instant::now();
    let mut peer = raw_peer(port, WHOLE_REQUEST).await;
    let got = read_to_end(&mut peer, silent + SHORT_BOUND + BOUND_SLACK).await.expect("the server ends it");
    assert!(got.starts_with("HTTP/1.1 200") && got.ends_with("late"), "{got}");
    assert!(started.elapsed() >= silent + SHORT_BOUND, "idle for the bound after the answer");
    // A connection that never sends a request is idle from its start.
    let mut idle = raw_peer(port, "").await;
    assert_eq!(read_to_end(&mut idle, SHORT_BOUND + BOUND_SLACK).await.as_deref(), Some(""));
    // An idle close is the normal end of a connection: nothing is logged.
    assert_eq!(warned(&kept), Vec::<String>::new());
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn the_header_bound_counts_from_a_heads_first_byte_and_never_cuts_an_idle_connection() {
  local(async {
    // No keep-alive bound: an idle connection stays, however short the
    // header bound.
    let limits = ServeLimits { headers_timeout: Some(SHORT_BOUND), keep_alive_timeout: None };
    let (logger, kept) = warnings();
    let (port, shared) = http_server_logged(limits, up, logger);
    let idle_for = SHORT_BOUND * SILENT_HANDLER_FACTOR;
    let mut fresh = raw_peer(port, "").await;
    let mut served = raw_peer(port, WHOLE_REQUEST).await;
    assert_eq!(read_to_end(&mut fresh, idle_for).await, None, "a connection that sent nothing stays");
    assert_eq!(read_to_end(&mut served, idle_for).await, None, "an idle kept-alive connection stays");
    // Its next request, after the long idle, is served.
    {
      use tokio::io::AsyncWriteExt;
      served.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.expect("send");
    }
    let answer = read_to_end(&mut served, BOUND_SLACK).await.expect("answered");
    assert!(answer.ends_with("up"), "{answer}");
    assert_eq!(warned(&kept), Vec::<String>::new());
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn a_stalled_pipelined_head_is_bounded_by_the_keep_alive_bound() {
  local(async {
    // A head whose first bytes came in with the previous request, which is
    // still in flight: hyper holds them unread, so the connection is idle
    // once the response is queued, and the keep-alive bound closes it then,
    // gracefully and with no log line. The header bound does not see it.
    let limits = ServeLimits { headers_timeout: Some(NEVER), keep_alive_timeout: Some(SHORT_BOUND) };
    let (logger, kept) = warnings();
    let (port, shared) = http_server_logged(limits, up, logger);
    let started = tokio::time::Instant::now();
    let mut peer = raw_peer(port, &format!("{WHOLE_REQUEST}{HALF_A_HEAD}")).await;
    let got = read_to_end(&mut peer, SHORT_BOUND + BOUND_SLACK).await.expect("the server ends it");
    assert!(got.ends_with("up"), "the response comes first: {got}");
    assert!(started.elapsed() >= SHORT_BOUND, "not before the bound");
    assert_eq!(warned(&kept), Vec::<String>::new());
    stop(&shared);
  })
  .await;
}

/// The size of the large response of the pipelining test: far past what
/// the socket buffers hold, so its send waits on the reader.
const LARGE_BODY_BYTES: usize = 16 * 1024 * 1024;

/// How long the pipelining test's client waits before it sends the rest of
/// its second head, and before it starts to read.
const SECOND_HEAD_DELAY: Duration = Duration::from_millis(50);
const READ_DELAY: Duration = Duration::from_secs(1);

#[tokio::test]
async fn a_large_response_to_a_pipelining_client_that_reads_late_is_delivered_whole() {
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  local(async {
    // The header bound is far shorter than the time the first response
    // takes to send: a head that waits behind it must not cut it.
    let limits = ServeLimits { headers_timeout: Some(SHORT_BOUND), keep_alive_timeout: Some(NEVER) };
    let large = |parts: RequestParts| async move {
      match parts.url.as_str() {
        "/a" => Reply::full(200, &[], vec![b'x'; LARGE_BODY_BYTES]).expect("a reply"),
        _ => Reply::text(200, "b"),
      }
    };
    let (logger, kept) = warnings();
    let (port, shared) = http_server_logged(limits, large, logger);
    let mut peer = raw_peer(port, "GET /a HTTP/1.1\r\nHost: x\r\n\r\nGET /b HTTP/1.1\r\nHo").await;
    tokio::time::sleep(SECOND_HEAD_DELAY).await;
    peer.write_all(b"st: x\r\nConnection: close\r\n\r\n").await.expect("the rest of /b");
    tokio::time::sleep(READ_DELAY).await;
    let mut bytes = Vec::new();
    let read = tokio::time::timeout(BOUND_SLACK * SILENT_HANDLER_FACTOR, peer.read_to_end(&mut bytes)).await;
    assert!(matches!(read, Ok(Ok(_))), "read to the end: {read:?}");
    let body_start = bytes.windows(4).position(|w| w == b"\r\n\r\n").expect("a head") + 4;
    let xs = bytes[body_start..].iter().take_while(|b| **b == b'x').count();
    assert_eq!(xs, LARGE_BODY_BYTES, "the first response whole");
    assert!(bytes.ends_with(b"\r\n\r\nb"), "then the second one");
    assert_eq!(warned(&kept), Vec::<String>::new());
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn half_a_head_over_tls_is_cut_at_the_header_bound() {
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  local(async {
    // HTTP/1.1 over TLS: the bytes are counted beneath TLS, and the clock
    // waits for a request from the handshake's end, so the handshake opens
    // no head and an idle connection is not cut.
    let limits = ServeLimits { headers_timeout: Some(SHORT_BOUND), keep_alive_timeout: None };
    let (logger, kept) = warnings();
    let (port, shared) = https_server_logged(limits, ca_server(ClientAuth::None), up, logger);
    let opts = ClientOptions { alpn: vec!["http/1.1".to_string()], ..private_ca() };
    let config = client_config(&opts).expect("client config");
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    let name = crate::tls::server_name("localhost").expect("a server name");
    let mut tls = tokio_rustls::TlsConnector::from(config).connect(name, tcp).await.expect("TLS");
    // Idle after the handshake for longer than the bound: not cut.
    tokio::time::sleep(SHORT_BOUND * SILENT_HANDLER_FACTOR).await;
    let started = tokio::time::Instant::now();
    tls.write_all(HALF_A_HEAD.as_bytes()).await.expect("half a head");
    let mut bytes = Vec::new();
    let read = tokio::time::timeout(SHORT_BOUND + BOUND_SLACK, tls.read_to_end(&mut bytes)).await;
    assert!(read.is_ok(), "the server ended the connection");
    assert!(started.elapsed() >= SHORT_BOUND, "not before the bound");
    let said = warned(&kept);
    assert!(said.iter().any(|w| w.contains("did not arrive whole")), "{said:?}");
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn an_idle_connection_after_a_body_is_not_cut_by_the_header_bound() {
  local(async {
    let limits = ServeLimits { headers_timeout: Some(SHORT_BOUND), keep_alive_timeout: None };
    let (logger, kept) = warnings();
    let (port, shared) = http_server_logged(limits, up, logger);
    let idle_for = SHORT_BOUND * SILENT_HANDLER_FACTOR;
    for request in [
      "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nhello",
      "POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
    ] {
      let mut peer = raw_peer(port, request).await;
      assert_eq!(read_to_end(&mut peer, idle_for).await, None, "kept after its answer: {request}");
    }
    assert_eq!(warned(&kept), Vec::<String>::new());
    stop(&shared);
  })
  .await;
}

#[tokio::test]
async fn a_bound_past_bound_max_is_no_bound() {
  local(async {
    // Past what a deadline holds: no bound, as `None`, not a panic.
    let past = Duration::from_secs(u64::MAX / 2);
    for huge in [Duration::MAX, past] {
      let limits = ServeLimits { headers_timeout: Some(huge), keep_alive_timeout: Some(huge) };
      let (port, shared) = http_server(limits, up);
      assert_eq!(shared.limits().headers_timeout, None);
      assert_eq!(shared.limits().keep_alive_timeout, None);
      let mut whole = raw_peer(port, "GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
      let answer = read_to_end(&mut whole, BOUND_SLACK).await.expect("an answer");
      assert!(answer.ends_with("up"), "{answer}");
      let _stalled = raw_peer(port, HALF_A_HEAD).await;
      tokio::time::sleep(SHORT_BOUND / 2).await;
      let drain = spawn_local(shared.close(Some(huge)).expect("the first close drains"));
      tokio::time::sleep(SHORT_BOUND).await;
      assert!(!drain.is_finished(), "no deadline: the stalled peer is waited for");
      assert!(shared.close(Some(Duration::ZERO)).is_none());
      let dropped = tokio::time::timeout(BOUND_SLACK, drain).await.expect("dropped at zero").expect("drain task");
      assert_eq!(dropped, 1);
    }
  })
  .await;
}

#[tokio::test]
async fn close_with_nothing_open_resolves_at_once_with_none_dropped() {
  local(async {
    // Closed before the accept loop ever ran: the drain still waits for the
    // listener, so once it resolves the port is closed.
    let (port, shared) = http_server(ServeLimits::default(), up);
    let drain = shared.close(Some(NEVER)).expect("the first close drains");
    let dropped = tokio::time::timeout(BOUND_SLACK, drain).await.expect("at once");
    assert_eq!(dropped, 0);
    // A blocking connect, with no yield to the accept loop in between: it
    // reaches a listener only if one is still bound.
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err(), "the listener is gone");
  })
  .await;
}

#[tokio::test]
async fn close_lets_a_request_in_flight_finish() {
  local(async {
    let (port, shared) = http_server(ServeLimits::default(), late);
    let mut peer = raw_peer(port, WHOLE_REQUEST).await;
    // Let the request reach the handler.
    tokio::time::sleep(SHORT_BOUND).await;
    let drain = spawn_local(shared.close(Some(NEVER)).expect("the first close drains"));
    let got = read_to_end(&mut peer, SHORT_BOUND * SILENT_HANDLER_FACTOR + BOUND_SLACK).await.expect("answered");
    assert!(got.ends_with("late"), "{got}");
    let dropped = tokio::time::timeout(BOUND_SLACK, drain).await.expect("the drain ends").expect("drain task");
    assert_eq!(dropped, 0);
  })
  .await;
}

#[tokio::test]
async fn close_drops_a_stalled_peer_at_its_deadline() {
  local(async {
    let (port, shared) = http_server(ServeLimits::default(), up);
    let mut stalled = raw_peer(port, HALF_A_HEAD).await;
    // The connection is accepted and counted before the close.
    tokio::time::sleep(SHORT_BOUND / 2).await;
    let started = tokio::time::Instant::now();
    let drain = shared.close(Some(SHORT_BOUND)).expect("the first close drains");
    let dropped = tokio::time::timeout(SHORT_BOUND + BOUND_SLACK, drain).await.expect("ends at the deadline");
    assert_eq!(dropped, 1);
    assert!(started.elapsed() >= SHORT_BOUND, "not before the deadline");
    assert!(read_to_end(&mut stalled, BOUND_SLACK).await.is_some(), "the peer sees the cut");
  })
  .await;
}

#[tokio::test]
async fn a_close_at_zero_drops_at_once_and_a_later_shorter_close_wins() {
  local(async {
    let (port, shared) = http_server(ServeLimits::default(), up);
    let _stalled = raw_peer(port, HALF_A_HEAD).await;
    tokio::time::sleep(SHORT_BOUND / 2).await;
    let drain = shared.close(None).expect("the first close drains");
    assert!(shared.close(Some(NEVER)).is_none(), "a later close only moves the deadline");
    assert!(shared.close(Some(Duration::ZERO)).is_none());
    let dropped = tokio::time::timeout(BOUND_SLACK, drain).await.expect("the zero deadline wins");
    assert_eq!(dropped, 1);
  })
  .await;
}

#[tokio::test]
async fn an_open_websocket_and_an_h2_connection_count_and_end_inside_the_bound() {
  local(async {
    // An h2 connection stays open in the client's pool after its request.
    let (port, server) = https_server(ca_server(ClientAuth::None), echo_request);
    let client = fetch_client(&private_ca());
    let (http2, _) = get(&client, &format!("https://127.0.0.1:{port}/")).await.expect("fetch");
    assert!(http2);
    let drain = server.close(Some(BOUND_SLACK)).expect("the first close drains");
    // The pooled connection ends on the server's GOAWAY, not at the bound.
    let dropped = tokio::time::timeout(BOUND_SLACK, drain).await.expect("ends inside the bound");
    assert_eq!(dropped, 0);

    // A WebSocket whose peer never answers the close: the bound cuts it. The
    // socket follows the phase of the server it came from, which exists only
    // after the handler does.
    let phase_of: Rc<std::cell::RefCell<Option<Arc<ServerShared>>>> = Rc::default();
    let handler_phase = phase_of.clone();
    let upgrade = move |parts: RequestParts| {
      let phase = handler_phase.borrow().as_ref().expect("the server is up").subscribe();
      async move {
        let handle = parts.upgrade.expect("an HTTP/1.1 request can upgrade");
        let (reply, socket) = accept_upgrade(&parts.headers, handle, &[]).expect("accept upgrade").into_parts();
        spawn_local(echo_socket(socket, phase));
        reply
      }
    };
    let (port, server) = http_server(ServeLimits::default(), upgrade);
    *phase_of.borrow_mut() = Some(server.clone());
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    let req = hyper::Request::builder()
      .uri("/")
      .header("Host", format!("127.0.0.1:{port}"))
      .header("Upgrade", "websocket")
      .header("Connection", "upgrade")
      .header("Sec-WebSocket-Key", fastwebsockets::handshake::generate_key())
      .header("Sec-WebSocket-Version", "13")
      .body(http_body_util::Empty::<bytes::Bytes>::new())
      .expect("request");
    // Upgraded, and then never read from or answered.
    let (_ws, _) =
      fastwebsockets::handshake::client(&super::websocket::TestExecutor, req, stream).await.expect("upgrade");
    tokio::time::sleep(SHORT_BOUND / 2).await;
    let started = tokio::time::Instant::now();
    let drain = server.close(Some(SHORT_BOUND)).expect("the first close drains");
    let dropped = tokio::time::timeout(SHORT_BOUND + BOUND_SLACK, drain).await.expect("ends at the bound");
    assert_eq!(dropped, 1, "the upgraded socket counts as the connection it was");
    assert!(started.elapsed() >= SHORT_BOUND);
  })
  .await;
}
