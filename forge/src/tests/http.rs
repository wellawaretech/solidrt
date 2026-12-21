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
  let listener = bind_listener("127.0.0.1", 0).expect("bind");
  let port = listener.local_addr().expect("bound address").port();
  let shared = ServerShared::new();
  let loop_shared = shared.clone();
  spawn_local(async move {
    let exec = LocalExecutor::new(|fut| {
      spawn_local(fut);
    });
    let shutdown_rx = loop_shared.subscribe();
    let on_conn = move |remote, sock| {
      let conn = serve_tls_connection(
        sock,
        config.clone(),
        remote,
        handler.clone(),
        default_logger(),
        loop_shared.subscribe(),
        exec.clone(),
      );
      spawn_local(conn);
    };
    accept_loop(listener, default_logger(), shutdown_rx, on_conn).await;
  });
  (port, shared)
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
    shared.stop();
  })
  .await;
}

#[tokio::test]
async fn http1_round_trip_with_a_private_ca() {
  local(async {
    let (port, shared) = https_server(ca_server(ClientAuth::None), echo_request);
    let opts = ClientOptions { alpn: vec!["http/1.1".to_string()], ..private_ca() };
    let config = client_config(&opts).expect("client config");
    let client =
      reqwest::Client::builder().http1_only().use_preconfigured_tls((*config).clone()).build().expect("reqwest client");
    let resp = client.get(format!("https://127.0.0.1:{port}/x")).send().await.expect("fetch");
    assert_eq!(resp.version(), reqwest::Version::HTTP_11);
    assert_eq!(resp.text().await.expect("body"), format!("GET /x 127.0.0.1:{port}"));
    shared.stop();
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
    shared.stop();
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
    shared.stop();
  })
  .await;
}

#[tokio::test]
async fn a_client_hanging_up_on_a_graceful_shutdown_is_no_error() {
  local(async {
    let listener = bind_listener("127.0.0.1", 0).expect("bind");
    let port = listener.local_addr().expect("bound address").port();
    let shared = ServerShared::new();
    let warnings = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = warnings.clone();
    let logger = Logger::new(Box::new(move |level, msg| {
      if level == LogLevel::Warn {
        sink.lock().unwrap_or_else(PoisonError::into_inner).push(msg.to_string());
      }
    }));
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
      shared.subscribe(),
      exec,
    ));
    let (client, fetched) = fetch.await.expect("fetch task");
    assert!(fetched.expect("fetch").0, "the client agreed h2");
    // The server's closing handshake (GOAWAY and PING, then its TLS
    // close_notify) is still running when the client closes its pooled
    // connection, so the close_notify meets a reset socket: a broken pipe.
    shared.stop();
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
async fn echo_socket(socket: PendingSocket, shutdown_rx: watch::Receiver<bool>) {
  let (read, write) = socket.accept(MESSAGE_MAX_BYTES).await.expect("upgraded");
  let (sink, queue) =
    SocketSink::new(Topics::default(), DEFAULT_BACKPRESSURE_LIMIT, SEND_BUFFER_MAX_BYTES, CLOSE_ANSWER_GRACE);
  let logger = default_logger();
  let writer = run_writer(write, queue, sink.clone(), &Echo, &sink, &logger);
  let reader = run_reader(read, sink.clone(), Rc::new(Notify::new()), shutdown_rx, &Echo, &sink, &logger);
  tokio::join!(writer, reader);
}

#[tokio::test]
async fn a_websocket_upgrades_over_http1_on_the_https_server() {
  local(async {
    // The sockets' own stop signal: the handler exists before the server.
    let sockets = ServerShared::new();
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
    server.stop();
    sockets.stop();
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
