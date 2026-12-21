use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fastwebsockets::{after_handshake_split, FragmentCollector, Frame, OpCode, Role, WebSocket, WebSocketWrite};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, watch, Notify};
use tokio::task::{spawn_local, LocalSet};

use super::tls::{server_config_of, CA, SELF_SIGNED, SELF_SIGNED_KEY, SELF_SIGNED_PIN, SERVER, SERVER_KEY};
use crate::logger::default_logger;
use crate::tls::{client_config, parse_pin, ClientAuth, ClientConfig, ClientOptions, ServerConfig};
use crate::websocket::*;

#[test]
fn wss_urls_parse_with_their_default_port() {
  let (target, record) = parse_ws_url("wss://example.com/chat?room=1").expect("wss parses");
  assert!(target.tls);
  assert_eq!((target.host.as_str(), target.port, target.path.as_str()), ("example.com", 443, "/chat?room=1"));
  assert_eq!(record.href, "wss://example.com/chat?room=1");
  let (target, record) = parse_ws_url("ws://example.com").expect("ws parses");
  assert!(!target.tls);
  assert_eq!((target.port, target.path.as_str()), (80, "/"));
  assert_eq!((record.href.as_str(), record.origin.as_str()), ("ws://example.com/", "ws://example.com"));
  assert!(target.protocols.is_empty(), "a parsed target offers no subprotocol");
}

#[test]
fn http_urls_map_to_ws_and_the_url_is_serialized() {
  let (target, record) = parse_ws_url("https://Example.COM:8443/a/../b?x").expect("https maps to wss");
  assert!(target.tls);
  assert_eq!((target.host.as_str(), target.port, target.path.as_str()), ("example.com", 8443, "/b?x"));
  assert_eq!(record.href, "wss://example.com:8443/b?x");
  let (target, record) = parse_ws_url("http://127.0.0.1:80/").expect("http maps to ws");
  assert!(!target.tls);
  assert_eq!((target.port, record.href.as_str()), (80, "ws://127.0.0.1/"));
  let (target, _) = parse_ws_url("ws://[::1]:9000/p?").expect("an IPv6 host parses");
  assert_eq!((target.host.as_str(), target.port, target.path.as_str()), ("::1", 9000, "/p?"));
}

#[test]
fn a_bad_scheme_a_fragment_or_no_url_is_refused() {
  for url in ["ftp://example.com/", "file:///tmp/x", "ws://example.com/#", "ws://example.com/#x", "/relative", "ws://"]
  {
    assert!(parse_ws_url(url).is_err(), "{url} is refused");
  }
}

#[test]
fn close_checks_its_code_and_reason_in_every_state() {
  let socket = ClientSocket::new(ClientLimits::default());
  assert_eq!(socket.close(Some(1001), None), Err(CloseError::Code));
  assert_eq!(socket.close(Some(2999), None), Err(CloseError::Code));
  assert_eq!(socket.close(Some(5000), None), Err(CloseError::Code));
  assert_eq!(socket.close(None, Some("x".repeat(124))), Err(CloseError::Reason));
  // A reason is measured in UTF-8 bytes: 62 two-byte characters are 124.
  assert_eq!(socket.close(None, Some("\u{e9}".repeat(62))), Err(CloseError::Reason));
  assert_eq!(socket.close(Some(4999), Some("x".repeat(123))), Ok(()));
  assert_eq!(socket.state(), CLOSING);
  // Closing again is a no-op, but the arguments are still checked.
  assert_eq!(socket.close(Some(1000), None), Ok(()));
  assert_eq!(socket.close(Some(1), None), Err(CloseError::Code));
}

#[test]
fn sends_after_the_close_count_in_the_buffered_amount() {
  let socket = ClientSocket::new(ClientLimits::default());
  socket.send(Kind::Text, b"early".to_vec());
  assert_eq!(socket.buffered_amount(), 0, "a send while connecting is not counted");
  socket.close(None, None).expect("close");
  socket.send(Kind::Binary, vec![0; 3]);
  socket.send_blob(crate::blob::Blob::from_bytes(vec![0; 4]));
  assert_eq!(socket.buffered_amount(), 7);
}

#[test]
fn offered_subprotocols_are_distinct_tokens() {
  let offer = |list: &[&str]| check_protocols(&list.iter().map(|p| p.to_string()).collect::<Vec<_>>());
  assert_eq!(offer(&[]), Ok(()));
  assert_eq!(offer(&["chat", "v2.json", "a+b"]), Ok(()));
  assert_eq!(offer(&[""]), Err("a subprotocol must not be empty".to_string()));
  assert_eq!(offer(&["a b"]), Err("invalid subprotocol: a b".to_string()));
  assert_eq!(offer(&["a,b"]), Err("invalid subprotocol: a,b".to_string()));
  assert_eq!(offer(&["chat", "Chat", "chat"]), Err("duplicate subprotocol: chat".to_string()));
}

/// What a test server answers to the client's subprotocol offer.
#[derive(Clone, Copy)]
enum Pick {
  /// The first protocol offered, or none when none was.
  First,
  /// No `Sec-WebSocket-Protocol` header.
  Nothing,
  /// `UNOFFERED`, whatever the client offered.
  Unoffered,
}

/// The pick of `Pick::Unoffered`: a protocol no test offers.
const UNOFFERED: &str = "unoffered";

/// The ALPN list of the test servers. `h2` comes first, so a client that
/// offered `h2` would land on a protocol it cannot upgrade.
const SERVER_ALPN: [&str; 2] = ["h2", "http/1.1"];

/// A TLS WebSocket server on 127.0.0.1 with the private CA's certificate,
/// echoing text with no subprotocol picked unless one is offered.
async fn wss_echo_server() -> u16 {
  wss_echo_server_over(server_config_of(SERVER, SERVER_KEY, ClientAuth::None, &SERVER_ALPN).config, Pick::First).await
}

/// A TLS WebSocket server on 127.0.0.1 over `config` that echoes text
/// messages: the TLS acceptor in front of a hyper HTTP/1.1 upgrade, whose
/// 101 answers the subprotocol offer as `pick` says.
async fn wss_echo_server_over(config: Arc<ServerConfig>, pick: Pick) -> u16 {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
  let port = listener.local_addr().expect("addr").port();
  let acceptor = tokio_rustls::TlsAcceptor::from(config);
  tokio::spawn(async move {
    while let Ok((tcp, _)) = listener.accept().await {
      let acceptor = acceptor.clone();
      tokio::spawn(async move {
        let Ok(tls) = acceptor.accept(tcp).await else { return };
        assert_eq!(tls.get_ref().1.alpn_protocol(), Some(b"http/1.1".as_slice()), "the client offers http/1.1 only");
        let service = hyper::service::service_fn(move |mut req| async move {
          let offered = req.headers().get("sec-websocket-protocol").and_then(|v| v.to_str().ok());
          let first = offered.and_then(|v| v.split(',').next()).map(|p| p.trim().to_string());
          let (mut response, upgrade) = fastwebsockets::upgrade::upgrade(&mut req).expect("an upgrade request");
          let answer = match pick {
            Pick::First => first,
            Pick::Nothing => None,
            Pick::Unoffered => Some(UNOFFERED.to_string()),
          };
          if let Some(answer) = answer {
            let value = hyper::header::HeaderValue::from_str(&answer).expect("a token header value");
            response.headers_mut().insert("sec-websocket-protocol", value);
          }
          tokio::spawn(async move {
            let mut ws = FragmentCollector::new(upgrade.await.expect("upgraded"));
            while let Ok(frame) = ws.read_frame().await {
              match frame.opcode {
                OpCode::Text => {
                  let echo = fastwebsockets::Frame::text(frame.payload);
                  if ws.write_frame(echo).await.is_err() {
                    return;
                  }
                }
                OpCode::Close => return,
                _ => {}
              }
            }
          });
          Ok::<_, std::convert::Infallible>(response)
        });
        let _ =
          hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls), service).with_upgrades().await;
      });
    }
  });
  port
}

/// The events a client socket reports, as text, and what it does on them:
/// on open it sends `hello`, on the first text it closes.
struct Recorder {
  socket: Rc<ClientSocket>,
  events: RefCell<Vec<String>>,
}

impl ClientDispatch for Recorder {
  fn on_open(&self) {
    self.events.borrow_mut().push("open".to_string());
    self.socket.send(Kind::Text, b"hello".to_vec());
  }
  fn on_text(&self, text: String) {
    self.events.borrow_mut().push(format!("text: {text}"));
    let _ = self.socket.close(None, None);
  }
  fn on_binary(&self, _bytes: Vec<u8>) {}
  fn on_error(&self, message: String) {
    self.events.borrow_mut().push(format!("error: {message}"));
  }
  fn on_close(&self, code: u16, _reason: String, was_clean: bool) {
    self.events.borrow_mut().push(format!("close: {code} {was_clean}"));
  }
}

/// Run a client to `url` with `tls` until its socket closes; its events.
pub(super) async fn run(url: &str, tls: Arc<ClientConfig>) -> Vec<String> {
  run_offering(url, tls, &[]).await.0
}

/// Run a client to `url` with `tls` offering `protocols` until its socket
/// closes; its events and the subprotocol it agreed on.
async fn run_offering(url: &str, tls: Arc<ClientConfig>, protocols: &[&str]) -> (Vec<String>, String) {
  let local = tokio::task::LocalSet::new();
  let (mut target, _) = parse_ws_url(url).expect("url parses");
  target.protocols = protocols.iter().map(|p| p.to_string()).collect();
  let socket = ClientSocket::new(ClientLimits::default());
  let agreed = socket.clone();
  let recorder = Recorder { socket: socket.clone(), events: RefCell::new(Vec::new()) };
  local
    .run_until(async {
      let logger = default_logger();
      let spawn_writer = |writer: ClientWriter| {
        tokio::task::spawn_local(async move { writer.run(&default_logger()).await });
      };
      let done = run_client(socket, target, Some(tls), &recorder, spawn_writer, &logger);
      tokio::time::timeout(Duration::from_secs(5), done).await.expect("the socket closes");
    })
    .await;
  (recorder.events.into_inner(), agreed.protocol())
}

/// A client config that trusts the private CA.
fn private_ca() -> Arc<ClientConfig> {
  client_config(&ClientOptions { ca_certs: vec![CA.to_vec()], ..Default::default() }).expect("client config")
}

#[tokio::test]
async fn wss_echoes_through_a_private_ca() {
  let port = wss_echo_server().await;
  let events = run(&format!("wss://localhost:{port}/echo"), private_ca()).await;
  assert_eq!(events, ["open", "text: hello", "close: 1000 true"]);
}

#[tokio::test]
async fn an_untrusted_wss_server_reports_error_then_close() {
  let port = wss_echo_server().await;
  let tls = client_config(&ClientOptions::default()).expect("client config");
  let events = run(&format!("wss://localhost:{port}/echo"), tls).await;
  assert_eq!(events.len(), 2, "{events:?}");
  assert!(events[0].starts_with("error: connect failed: TLS handshake: invalid peer certificate"), "{events:?}");
  assert_eq!(events[1], "close: 1006 false");
}

#[tokio::test]
async fn wss_echoes_to_a_self_signed_server_through_a_pin() {
  let server = server_config_of(SELF_SIGNED, SELF_SIGNED_KEY, ClientAuth::None, &SERVER_ALPN).config;
  let port = wss_echo_server_over(server, Pick::First).await;
  let pin = parse_pin(SELF_SIGNED_PIN).expect("pin");
  let tls = client_config(&ClientOptions { pin: Some(pin), ..Default::default() }).expect("client config");
  // The pin replaces the name check, so an address the certificate does
  // not name passes.
  let events = run(&format!("wss://127.0.0.1:{port}/echo"), tls).await;
  assert_eq!(events, ["open", "text: hello", "close: 1000 true"]);
}

#[tokio::test]
async fn the_server_picks_one_of_the_offered_subprotocols() {
  let port = wss_echo_server().await;
  let (events, protocol) = run_offering(&format!("wss://localhost:{port}/echo"), private_ca(), &["chat", "json"]).await;
  assert_eq!(events, ["open", "text: hello", "close: 1000 true"]);
  assert_eq!(protocol, "chat");
}

#[tokio::test]
async fn a_server_that_picks_no_subprotocol_agrees_on_none() {
  let server = server_config_of(SERVER, SERVER_KEY, ClientAuth::None, &SERVER_ALPN).config;
  let port = wss_echo_server_over(server, Pick::Nothing).await;
  let (events, protocol) = run_offering(&format!("wss://localhost:{port}/echo"), private_ca(), &["chat"]).await;
  assert_eq!(events, ["open", "text: hello", "close: 1000 true"]);
  assert_eq!(protocol, "");
}

#[tokio::test]
async fn a_pick_that_was_not_offered_fails_the_connection() {
  let server = server_config_of(SERVER, SERVER_KEY, ClientAuth::None, &SERVER_ALPN).config;
  let port = wss_echo_server_over(server, Pick::Unoffered).await;
  let url = format!("wss://localhost:{port}/echo");
  let error = format!("error: connect failed: the server picked a subprotocol that was not offered: {UNOFFERED}");
  let failed = (vec![error, "close: 1006 false".to_string()], String::new());
  assert_eq!(run_offering(&url, private_ca(), &["chat"]).await, failed);
  // A pick when nothing was offered fails as well.
  assert_eq!(run_offering(&url, private_ca(), &[]).await, failed);
}

#[test]
fn the_accept_value_is_rfc_6455s() {
  // The example of RFC 6455, 1.3.
  assert_eq!(expected_accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

#[test]
fn a_client_key_is_16_new_random_bytes_in_base64() {
  // 16 bytes in base64: 22 characters and two of padding.
  const KEY_CHARS: usize = 24;
  let (a, b) = (client_key().expect("a key"), client_key().expect("a key"));
  assert_ne!(a, b);
  assert_eq!(a.len(), KEY_CHARS);
  assert!(a.ends_with("==") && !a.ends_with("==="), "{a}");
  assert!(a[..KEY_CHARS - 2].chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/'), "{a}");
}

/// What `accepting_peer` answers in its `Sec-WebSocket-Accept`.
#[derive(Clone, Copy)]
enum Accept {
  /// The value RFC 6455 asks for.
  Right,
  /// A value that proves nothing.
  Wrong,
  /// No header.
  Missing,
  /// The right value, on two header lines.
  Twice,
}

/// A wrong accept value: valid base64 of 20 bytes, not of the key's digest.
const WRONG_ACCEPT: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// A server's close frame with code 1000 and no reason: FIN and opcode 8,
/// two payload bytes, unmasked.
const SERVER_CLOSE_1000: [u8; 4] = [0x88, 0x02, 0x03, 0xe8];

/// A plain peer on 127.0.0.1 that answers one upgrade by hand with a 101
/// whose `Sec-WebSocket-Accept` is as `accept` says, then sends a close
/// frame and hangs up after the client's next bytes.
async fn accepting_peer(accept: Accept) -> u16 {
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
  let port = listener.local_addr().expect("addr").port();
  tokio::spawn(async move {
    let Ok((mut tcp, _)) = listener.accept().await else { return };
    let mut request = Vec::new();
    let mut buf = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
      match tcp.read(&mut buf).await {
        Ok(0) | Err(_) => return,
        Ok(n) => request.extend_from_slice(&buf[..n]),
      }
    }
    let request = String::from_utf8_lossy(&request).to_string();
    let key = request
      .lines()
      .find_map(|line| line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-key")))
      .map(|(_, value)| value.trim().to_string())
      .expect("the client sends a key");
    let accept = match accept {
      Accept::Right => format!("Sec-WebSocket-Accept: {}\r\n", expected_accept(&key)),
      Accept::Wrong => format!("Sec-WebSocket-Accept: {WRONG_ACCEPT}\r\n"),
      Accept::Missing => String::new(),
      Accept::Twice => format!("Sec-WebSocket-Accept: {0}\r\nSec-WebSocket-Accept: {0}\r\n", expected_accept(&key)),
    };
    let head = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n{accept}\r\n");
    let _ = tcp.write_all(head.as_bytes()).await;
    let _ = tcp.write_all(&SERVER_CLOSE_1000).await;
    // The client's close answer (or its hang-up), then the hang-up.
    let _ = tcp.read(&mut buf).await;
  });
  port
}

#[tokio::test]
async fn a_wrong_missing_or_repeated_accept_fails_the_connection() {
  let cases = [
    (Accept::Wrong, "the server's Sec-WebSocket-Accept does not match the key sent"),
    (Accept::Missing, "the server's answer has no Sec-WebSocket-Accept"),
    (Accept::Twice, "the server's answer has more than one Sec-WebSocket-Accept"),
  ];
  for (accept, error) in cases {
    let port = accepting_peer(accept).await;
    let events =
      run_events(&format!("ws://127.0.0.1:{port}/"), ClientLimits::default(), stay, Duration::from_secs(5)).await;
    assert_eq!(events, [format!("error: connect failed: {error}"), "close: 1006 false".to_string()]);
  }
}

#[tokio::test]
async fn the_right_accept_opens() {
  let port = accepting_peer(Accept::Right).await;
  let events =
    run_events(&format!("ws://127.0.0.1:{port}/"), ClientLimits::default(), stay, Duration::from_secs(5)).await;
  assert_eq!(events, ["open", "close: 1000 true"]);
}

// ---- Whole messages: fragments, the cap, the owed pong ----------------------

/// Room in the in-memory pipe of the reader tests: every frame a test writes
/// fits before the reader runs.
const PIPE_BYTES: usize = 4 * 1024 * 1024;

/// The cap of the reader tests: a small one, so a message at and past it is
/// cheap.
const TEST_CAP: usize = 8;

/// A `MessageReader` in `role` over an in-memory pipe, the peer's write half
/// (the other role) and the reader's obligated queue.
fn reader_pair(
  role: Role,
  max_bytes: usize,
) -> (MessageReader<ReadHalf<DuplexStream>>, WebSocketWrite<WriteHalf<DuplexStream>>) {
  let (ours, theirs) = tokio::io::duplex(PIPE_BYTES);
  let (read, write) = tokio::io::split(ours);
  let (reader, _unused) = halves(read, write, role, max_bytes, None);
  let peer_role = if role == Role::Server { Role::Client } else { Role::Server };
  let (peer_read, peer_write) = tokio::io::split(theirs);
  let (_peer_read, peer) = after_handshake_split(peer_read, peer_write, peer_role);
  (reader, peer)
}

/// Write one frame from the peer.
async fn put(peer: &mut WebSocketWrite<WriteHalf<DuplexStream>>, fin: bool, opcode: OpCode, payload: &[u8]) {
  peer.write_frame(Frame::new(fin, opcode, None, payload.to_vec().into())).await.expect("the peer writes");
}

/// What the reader's next read gives, as text: a message, or the error.
async fn next_of(reader: &mut MessageReader<ReadHalf<DuplexStream>>, out: &Obligated<'_>) -> String {
  match reader.next(out).await {
    Ok(Incoming::Text(text)) => format!("text {text}"),
    Ok(Incoming::Binary(bytes)) => format!("binary {bytes:?}"),
    Ok(Incoming::Pong(bytes)) => format!("pong {bytes:?}"),
    Ok(Incoming::Close(payload)) => format!("close {payload:?}"),
    Err(e) => format!("error {} (close code {:?})", e.message, e.code),
  }
}

const ROLES: [Role; 2] = [Role::Server, Role::Client];

/// The reader's role, for a failure message (`Role` has no `Debug`).
fn role_name(role: Role) -> &'static str {
  if role == Role::Server {
    "server"
  } else {
    "client"
  }
}

#[tokio::test]
async fn fragments_are_collected_with_control_frames_between_them() {
  for role in ROLES {
    let (mut reader, mut peer) = reader_pair(role, TEST_CAP);
    let (tx, _rx) = mpsc::unbounded_channel();
    let pong = PongSlot::default();
    let out = Obligated { tx: &tx, pong: &pong };
    // U+00E9 split between two fragments is still UTF-8 once whole.
    put(&mut peer, false, OpCode::Text, b"h\xC3").await;
    put(&mut peer, true, OpCode::Ping, b"p").await;
    put(&mut peer, true, OpCode::Pong, b"q").await;
    put(&mut peer, true, OpCode::Continuation, b"\xA9").await;
    put(&mut peer, false, OpCode::Binary, &[1]).await;
    put(&mut peer, false, OpCode::Continuation, &[2]).await;
    put(&mut peer, true, OpCode::Continuation, &[3]).await;
    assert_eq!(next_of(&mut reader, &out).await, "pong [113]");
    assert_eq!(next_of(&mut reader, &out).await, "text h\u{e9}");
    assert_eq!(next_of(&mut reader, &out).await, "binary [1, 2, 3]");
    assert_eq!(pong.take(), Some(b"p".to_vec()), "the ping between the fragments is owed a pong");
  }
}

/// A binary message of `len` bytes from the peer, in one frame or two.
async fn send_sized(peer: &mut WebSocketWrite<WriteHalf<DuplexStream>>, len: usize, fragmented: bool) {
  let bytes = vec![7u8; len];
  if fragmented {
    put(peer, false, OpCode::Binary, &bytes[..1]).await;
    put(peer, true, OpCode::Continuation, &bytes[1..]).await;
  } else {
    put(peer, true, OpCode::Binary, &bytes).await;
  }
}

#[tokio::test]
async fn a_message_of_exactly_the_cap_passes_and_one_more_byte_fails() {
  for role in ROLES {
    for fragmented in [false, true] {
      let (mut reader, mut peer) = reader_pair(role, TEST_CAP);
      let (tx, _rx) = mpsc::unbounded_channel();
      let pong = PongSlot::default();
      let out = Obligated { tx: &tx, pong: &pong };
      send_sized(&mut peer, TEST_CAP, fragmented).await;
      assert_eq!(next_of(&mut reader, &out).await, format!("binary {:?}", vec![7u8; TEST_CAP]));
      send_sized(&mut peer, TEST_CAP + 1, fragmented).await;
      let refused = next_of(&mut reader, &out).await;
      assert!(
        refused.contains(&format!("larger than {TEST_CAP} bytes (close code Some(1009))")),
        "{}: {refused}",
        role_name(role)
      );
    }
  }
}

#[tokio::test]
async fn a_fragment_out_of_place_is_a_protocol_error() {
  for role in ROLES {
    for frames in [
      vec![(false, OpCode::Text, b"a".to_vec()), (true, OpCode::Text, b"b".to_vec())],
      vec![(true, OpCode::Continuation, b"a".to_vec())],
    ] {
      let (mut reader, mut peer) = reader_pair(role, TEST_CAP);
      let (tx, _rx) = mpsc::unbounded_channel();
      let pong = PongSlot::default();
      let out = Obligated { tx: &tx, pong: &pong };
      for (fin, opcode, payload) in &frames {
        put(&mut peer, *fin, *opcode, payload).await;
      }
      let error = next_of(&mut reader, &out).await;
      assert!(error.ends_with("(close code Some(1002))"), "{}: {error}", role_name(role));
    }
  }
}

#[tokio::test]
async fn fragmented_text_that_is_not_utf8_fails_once_whole() {
  for role in ROLES {
    let (mut reader, mut peer) = reader_pair(role, TEST_CAP);
    let (tx, _rx) = mpsc::unbounded_channel();
    let pong = PongSlot::default();
    let out = Obligated { tx: &tx, pong: &pong };
    put(&mut peer, false, OpCode::Text, b"a\xC3").await;
    put(&mut peer, true, OpCode::Continuation, b"b").await;
    let error = next_of(&mut reader, &out).await;
    assert!(error.ends_with("(close code Some(1007))"), "{}: {error}", role_name(role));
  }
}

#[tokio::test]
async fn a_ping_flood_owes_one_pong_for_the_latest_ping() {
  /// Pings sent while nothing writes the pongs out.
  const PINGS: u32 = 10_000;
  for role in ROLES {
    let (mut reader, mut peer) = reader_pair(role, TEST_CAP);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let pong = PongSlot::default();
    let out = Obligated { tx: &tx, pong: &pong };
    for i in 0..PINGS {
      put(&mut peer, true, OpCode::Ping, &i.to_be_bytes()).await;
    }
    put(&mut peer, true, OpCode::Text, b"done").await;
    assert_eq!(next_of(&mut reader, &out).await, "text done");
    let mut queued = 0;
    while let Ok(msg) = rx.try_recv() {
      assert!(matches!(msg, OutMsg::Pong), "only a pong is owed");
      queued += 1;
    }
    assert_eq!(queued, 1, "{}: one pong waits, whatever number of pings came", role_name(role));
    assert_eq!(pong.take(), Some((PINGS - 1).to_be_bytes().to_vec()), "the pong answers the latest ping");
  }
}

// ---- Fragmenting and stalled peers over TCP ---------------------------------

/// Runs hyper's HTTP/1 client connection task (a `wss`-less test peer).
struct TestExecutor;

impl<Fut> hyper::rt::Executor<Fut> for TestExecutor
where
  Fut: std::future::Future + Send + 'static,
  Fut::Output: Send + 'static,
{
  fn execute(&self, fut: Fut) {
    tokio::task::spawn(fut);
  }
}

/// A plain WebSocket server on 127.0.0.1 written with fastwebsockets alone:
/// each upgraded socket goes to `on_socket`, on its own task.
async fn plain_server<F, Fut>(on_socket: F) -> u16
where
  F: Fn(WebSocket<TokioIo<Upgraded>>) -> Fut + Clone + Send + Sync + 'static,
  Fut: std::future::Future<Output = ()> + Send + 'static,
{
  plain_server_over(None, on_socket).await
}

/// DIAG: `plain_server` with a receive buffer on the listener.
async fn plain_server_over<F, Fut>(receive_buffer: Option<usize>, on_socket: F) -> u16
where
  F: Fn(WebSocket<TokioIo<Upgraded>>) -> Fut + Clone + Send + Sync + 'static,
  Fut: std::future::Future<Output = ()> + Send + 'static,
{
  let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
  if let Some(size) = receive_buffer {
    socket.set_recv_buffer_size(size as u32).expect("a receive buffer size");
  }
  socket.bind(([127, 0, 0, 1], 0).into()).expect("bind");
  let listener = socket.listen(16).expect("listen");
  let port = listener.local_addr().expect("addr").port();
  tokio::spawn(async move {
    while let Ok((tcp, _)) = listener.accept().await {
      tokio::spawn(serve_upgrades(tcp, on_socket.clone()));
    }
  });
  port
}

/// `plain_server` over TLS, with the private CA's certificate.
async fn wss_server<F, Fut>(on_socket: F) -> u16
where
  F: Fn(WebSocket<TokioIo<Upgraded>>) -> Fut + Clone + Send + Sync + 'static,
  Fut: std::future::Future<Output = ()> + Send + 'static,
{
  let config = server_config_of(SERVER, SERVER_KEY, ClientAuth::None, &SERVER_ALPN).config;
  let acceptor = tokio_rustls::TlsAcceptor::from(config);
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
  let port = listener.local_addr().expect("addr").port();
  tokio::spawn(async move {
    while let Ok((tcp, _)) = listener.accept().await {
      let (acceptor, on_socket) = (acceptor.clone(), on_socket.clone());
      tokio::spawn(async move {
        if let Ok(tls) = acceptor.accept(tcp).await {
          serve_upgrades(tls, on_socket).await;
        }
      });
    }
  });
  port
}

/// Serve HTTP/1.1 on `io`, handing each upgraded socket to `on_socket` on a
/// task of its own.
async fn serve_upgrades<I, F, Fut>(io: I, on_socket: F)
where
  I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
  F: Fn(WebSocket<TokioIo<Upgraded>>) -> Fut + Clone + Send + Sync + 'static,
  Fut: std::future::Future<Output = ()> + Send + 'static,
{
  let service = hyper::service::service_fn(move |mut req| {
    let on_socket = on_socket.clone();
    async move {
      let (response, upgrade) = fastwebsockets::upgrade::upgrade(&mut req).expect("an upgrade request");
      tokio::spawn(async move { on_socket(upgrade.await.expect("upgraded")).await });
      Ok::<_, std::convert::Infallible>(response)
    }
  });
  let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(io), service).with_upgrades().await;
}

/// What a test client does when its socket opens.
type OnOpen = fn(&ClientSocket);

/// Nothing.
fn stay(_: &ClientSocket) {}

/// The events of a client socket, as text; `on_open` runs when it opens.
struct Events {
  socket: Rc<ClientSocket>,
  events: RefCell<Vec<String>>,
  on_open: OnOpen,
}

impl ClientDispatch for Events {
  fn on_open(&self) {
    self.events.borrow_mut().push("open".to_string());
    (self.on_open)(&self.socket);
  }
  fn on_text(&self, text: String) {
    self.events.borrow_mut().push(format!("text: {text}"));
  }
  fn on_binary(&self, bytes: Vec<u8>) {
    self.events.borrow_mut().push(format!("binary: {bytes:?}"));
  }
  fn on_error(&self, message: String) {
    self.events.borrow_mut().push(format!("error: {message}"));
  }
  fn on_close(&self, code: u16, _reason: String, was_clean: bool) {
    self.events.borrow_mut().push(format!("close: {code} {was_clean}"));
  }
}

/// Run a client of `limits` to `url` until its socket closes and its writer
/// ends, both within `bound`; its events.
async fn run_events(url: &str, limits: ClientLimits, on_open: OnOpen, bound: Duration) -> Vec<String> {
  run_events_over(url, None, limits, on_open, bound).await
}

/// `run_events` with `tls` for a `wss://` url.
async fn run_events_over(
  url: &str,
  tls: Option<Arc<ClientConfig>>,
  limits: ClientLimits,
  on_open: OnOpen,
  bound: Duration,
) -> Vec<String> {
  let (target, _) = parse_ws_url(url).expect("url parses");
  let socket = ClientSocket::new(limits);
  let events = Events { socket: socket.clone(), events: RefCell::new(Vec::new()), on_open };
  LocalSet::new()
    .run_until(async {
      let writer = Rc::new(RefCell::new(None));
      let spawned = writer.clone();
      let spawn_writer = move |w: ClientWriter| {
        *spawned.borrow_mut() = Some(spawn_local(async move { w.run(&default_logger()).await }));
      };
      let t0 = std::time::Instant::now();
      let done = async {
        run_client(socket, target, tls, &events, spawn_writer, &default_logger()).await;
        eprintln!("DBG client ended {:?} {:?}", t0.elapsed(), events.events.borrow());
        let handle = writer.borrow_mut().take();
        if let Some(handle) = handle {
          handle.await.expect("the writer task");
        }
        eprintln!("DBG client writer ended {:?}", t0.elapsed());
      };
      tokio::time::timeout(bound, done).await.expect("the socket and its writer end in time");
    })
    .await;
  events.events.into_inner()
}

#[tokio::test]
async fn the_client_collects_a_fragmenting_peers_messages() {
  let port = plain_server(|ws| async move {
    let mut ws = ws;
    let frames: [(bool, OpCode, &[u8]); 6] = [
      (false, OpCode::Text, b"hel"),
      (true, OpCode::Ping, b"p"),
      (true, OpCode::Continuation, b"lo"),
      (false, OpCode::Binary, &[1]),
      (false, OpCode::Continuation, &[2]),
      (true, OpCode::Continuation, &[3]),
    ];
    for (fin, opcode, payload) in frames {
      ws.write_frame(Frame::new(fin, opcode, None, payload.to_vec().into())).await.expect("write");
    }
    ws.write_frame(Frame::close(1000, b"")).await.expect("close");
  })
  .await;
  let events =
    run_events(&format!("ws://127.0.0.1:{port}/"), ClientLimits::default(), stay, Duration::from_secs(5)).await;
  assert_eq!(events, ["open", "text: hello", "binary: [1, 2, 3]", "close: 1000 true"]);
}

/// A message size that the loopback socket buffers cannot take in at once,
/// so a writer to a peer that does not read blocks.
const STALL_BYTES: usize = 32 * 1024 * 1024;

/// How long past `CLOSE_GRACE` a stalled socket may take to end.
const END_MARGIN: Duration = Duration::from_secs(57);

/// Send `STALL_BYTES`, then close.
fn stall_then_close(socket: &ClientSocket) {
  socket.send(Kind::Binary, vec![0; STALL_BYTES]);
  let _ = socket.close(None, None);
}

#[tokio::test]
async fn a_client_writer_blocked_on_a_peer_that_does_not_read_ends_with_the_socket() {
  client_stall(None).await;
}

#[tokio::test]
async fn diag_small_buffers_client_writer_blocked() {
  client_stall(Some(SMALL_SOCKET_BUFFER)).await;
}

async fn client_stall(receive_buffer: Option<usize>) {
  // The peer upgrades, then holds the connection and never reads.
  let port = plain_server_over(receive_buffer, |ws| async move {
    let _held = ws;
    std::future::pending::<()>().await
  })
  .await;
  let events =
    run_events(&format!("ws://127.0.0.1:{port}/"), ClientLimits::default(), stall_then_close, CLOSE_GRACE + END_MARGIN)
      .await;
  assert_eq!(events, ["open", "close: 1006 false"]);
}

#[tokio::test]
async fn a_connect_that_never_answers_times_out() {
  /// The connect bound of the test.
  const TIMEOUT: Duration = Duration::from_millis(200);
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
  let port = listener.local_addr().expect("addr").port();
  // Accepts and holds the connection, and never answers the upgrade.
  tokio::spawn(async move {
    let _held = listener.accept().await;
    std::future::pending::<()>().await
  });
  let limits = ClientLimits { connect_timeout: TIMEOUT, ..ClientLimits::default() };
  let events = run_events(&format!("ws://127.0.0.1:{port}/"), limits, stay, Duration::from_secs(5)).await;
  assert_eq!(events, [format!("error: connect failed: timed out after {TIMEOUT:?}"), "close: 1006 false".to_string()]);
}

/// The server side's events, as text.
#[derive(Default)]
struct ServerEvents(RefCell<Vec<String>>);

impl WsDispatch for ServerEvents {
  type Handle = ();
  fn on_text(&self, _: &(), text: String) {
    self.0.borrow_mut().push(format!("text: {text}"));
  }
  fn on_binary(&self, _: &(), bytes: Vec<u8>) {
    self.0.borrow_mut().push(format!("binary: {bytes:?}"));
  }
  fn on_pong(&self, _: &(), _: Vec<u8>) {}
  fn on_drain(&self, _: &()) {}
  fn on_close(&self, _: &(), code: u16, _: String) {
    self.0.borrow_mut().push(format!("close: {code}"));
  }
}

/// Serve one socket with forge's server loops (`run_reader`, `run_writer`),
/// its messages capped at `max_bytes`; `start` runs on its sink first. Its
/// events once both loops ended, within `bound`. `peer` drives the client
/// side (fastwebsockets alone).
async fn serve_one<P, Fut>(
  max_bytes: usize,
  start: impl FnOnce(&Rc<SocketSink>, &Notify),
  bound: Duration,
  peer: P,
) -> Vec<String>
where
  P: FnOnce(WebSocket<TokioIo<Upgraded>>) -> Fut + Send + 'static,
  Fut: std::future::Future<Output = ()> + Send + 'static,
{
  serve_one_over(Serving::default(), max_bytes, start, bound, peer).await
}

/// How `serve_one_over` serves.
#[derive(Clone, Copy, Default)]
struct Serving {
  /// Over TLS (the private CA's certificate, the peer trusting it).
  tls: bool,
  /// The server stops after `start`.
  stop: bool,
  /// The kernel's socket buffers at their smallest (`SMALL_SOCKET_BUFFER`),
  /// so what the socket writes waits in its own buffers, not the kernel's.
  small_buffers: bool,
}

/// The socket buffer size of `Serving::small_buffers`.
const SMALL_SOCKET_BUFFER: usize = 4 * 1024;

/// `serve_one`, served as `serving` says.
async fn serve_one_over<P, Fut>(
  serving: Serving,
  max_bytes: usize,
  start: impl FnOnce(&Rc<SocketSink>, &Notify),
  bound: Duration,
  peer: P,
) -> Vec<String>
where
  P: FnOnce(WebSocket<TokioIo<Upgraded>>) -> Fut + Send + 'static,
  Fut: std::future::Future<Output = ()> + Send + 'static,
{
  let Serving { tls, stop, small_buffers } = serving;
  let server_tls = tls.then(|| server_config_of(SERVER, SERVER_KEY, ClientAuth::None, &SERVER_ALPN).config);
  LocalSet::new()
    .run_until(async move {
      let (socket_tx, mut socket_rx) = mpsc::unbounded_channel();
      let listener = crate::http::bind_listener("127.0.0.1", 0).expect("bind");
      let port = listener.local_addr().expect("addr").port();
      let shared = crate::http::ServerShared::new();
      let loop_shared = shared.clone();
      spawn_local(async move {
        let shutdown_rx = loop_shared.subscribe();
        let on_conn = move |remote, sock: tokio::net::TcpStream| {
          if small_buffers {
            socket2::SockRef::from(&sock).set_send_buffer_size(SMALL_SOCKET_BUFFER).expect("a send buffer size");
          }
          let socket_tx = socket_tx.clone();
          let handler = move |parts: crate::http::RequestParts| {
            let handle = parts.upgrade.expect("an HTTP/1.1 request can upgrade");
            let (reply, socket) = accept_upgrade(&parts.headers, handle, &[]).expect("accept upgrade").into_parts();
            let _ = socket_tx.send(socket);
            async move { reply }
          };
          let shutdown_rx = loop_shared.subscribe();
          match &server_tls {
            Some(config) => {
              let exec = crate::http::LocalExecutor::new(|fut| {
                spawn_local(fut);
              });
              let conn = crate::http::serve_tls_connection(
                sock,
                config.clone(),
                remote,
                handler,
                default_logger(),
                shutdown_rx,
                exec,
              );
              spawn_local(conn);
            }
            None => {
              spawn_local(crate::http::serve_connection(sock, remote, handler, default_logger(), shutdown_rx));
            }
          }
        };
        crate::http::accept_loop(listener, default_logger(), shutdown_rx, on_conn).await;
      });
      let client = tokio::spawn(async move {
        let tcp = tokio::net::TcpSocket::new_v4().expect("a socket");
        if small_buffers {
          tcp.set_recv_buffer_size(SMALL_SOCKET_BUFFER as u32).expect("a receive buffer size");
        }
        let tcp = tcp.connect(([127, 0, 0, 1], port).into()).await.expect("connect");
        let req = hyper::Request::builder()
          .method("GET")
          .uri("/")
          .header("Host", format!("127.0.0.1:{port}"))
          .header("Upgrade", "websocket")
          .header("Connection", "upgrade")
          .header("Sec-WebSocket-Key", fastwebsockets::handshake::generate_key())
          .header("Sec-WebSocket-Version", "13")
          .body(http_body_util::Empty::<bytes::Bytes>::new())
          .expect("request");
        let (ws, _) = match tls {
          true => {
            let config = (*private_ca()).clone();
            let name = crate::tls::server_name("localhost").expect("a server name");
            let stream = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, tcp).await.expect("TLS");
            fastwebsockets::handshake::client(&TestExecutor, req, stream).await
          }
          false => fastwebsockets::handshake::client(&TestExecutor, req, tcp).await,
        }
        .expect("handshake");
        peer(ws).await;
      });
      let pending = socket_rx.recv().await.expect("an upgrade");
      let (read, write) = pending.accept(max_bytes).await.expect("upgraded");
      let (sink, queue) =
        SocketSink::new(Topics::default(), DEFAULT_BACKPRESSURE_LIMIT, SEND_BUFFER_MAX_BYTES, CLOSE_ANSWER_GRACE);
      let close_notify = Rc::new(Notify::new());
      start(&sink, &close_notify);
      let events = ServerEvents::default();
      let logger = default_logger();
      let (stop_tx, stop_rx) = watch::channel(stop);
      let writer = run_writer(write, queue, sink.clone(), &events, &(), &logger);
      let reader = run_reader(read, sink.clone(), close_notify.clone(), stop_rx, &events, &(), &logger);
      let t0 = std::time::Instant::now();
      let writer = async {
        writer.await;
        eprintln!("DBG writer ended {:?}", t0.elapsed())
      };
      let reader = async {
        reader.await;
        eprintln!("DBG reader ended {:?} {:?}", t0.elapsed(), events.0.borrow())
      };
      tokio::time::timeout(bound, async { tokio::join!(writer, reader) }).await.expect("both loops end in time");
      drop(stop_tx);
      shared.stop();
      // A peer that holds the connection forever is cut off.
      let mut client = client;
      let _ = tokio::time::timeout(PEER_END, &mut client).await;
      client.abort();
      events.0.into_inner()
    })
    .await
}

#[tokio::test]
async fn the_server_collects_a_fragmenting_peers_messages_up_to_its_cap() {
  let events = serve_one(
    TEST_CAP,
    |_, _| {},
    Duration::from_secs(5),
    |mut ws| async move {
      // Exactly the cap, then one byte more.
      let frames: [(bool, OpCode, &[u8]); 6] = [
        (false, OpCode::Text, b"he"),
        (true, OpCode::Ping, b"p"),
        (true, OpCode::Continuation, b"llo"),
        (false, OpCode::Binary, &[1, 2, 3, 4]),
        (true, OpCode::Continuation, &[5, 6, 7, 8]),
        (false, OpCode::Binary, &[0; TEST_CAP]),
      ];
      for (fin, opcode, payload) in frames {
        ws.write_frame(Frame::new(fin, opcode, None, payload.to_vec().into())).await.expect("write");
      }
      ws.write_frame(Frame::new(true, OpCode::Continuation, None, vec![9].into())).await.expect("write");
      // Hold the connection until the server drops it.
      let _ = ws.read_frame().await;
    },
  )
  .await;
  assert_eq!(events, ["text: hello", "binary: [1, 2, 3, 4, 5, 6, 7, 8]", "close: 1006"]);
}

#[tokio::test]
async fn a_server_writer_blocked_on_a_peer_that_does_not_read_ends_with_the_socket() {
  server_stall(false).await;
}

#[tokio::test]
async fn diag_small_buffers_server_writer_blocked() {
  server_stall(true).await;
}

async fn server_stall(small_buffers: bool) {
  let start = |sink: &Rc<SocketSink>, close_notify: &Notify| {
    sink.enqueue(Kind::Binary, vec![0; STALL_BYTES]);
    sink.begin_close(1000, String::new());
    close_notify.notify_one();
  };
  // The peer upgrades, then holds the connection and never reads.
  let serving = Serving { small_buffers, ..Serving::default() };
  let events = serve_one_over(serving, MESSAGE_MAX_BYTES, start, CLOSE_GRACE + END_MARGIN, |ws| async move {
    let _held = ws;
    std::future::pending::<()>().await
  })
  .await;
  assert_eq!(events, ["close: 1006"]);
}

#[test]
fn a_server_send_past_its_queue_cap_fails_the_connection() {
  let (sink, _queue) = SocketSink::new(Topics::default(), TEST_CAP, TEST_CAP, CLOSE_ANSWER_GRACE);
  assert_eq!(sink.enqueue(Kind::Binary, vec![0; TEST_CAP]), TEST_CAP as i32);
  assert_eq!(sink.enqueue(Kind::Binary, vec![0; 1]), 0, "the frame is dropped");
  assert_eq!(sink.state(), CLOSING, "the connection is failing");
  assert_eq!(sink.enqueue(Kind::Text, b"later".to_vec()), 0);
}

// ---- Masks and control frames --------------------------------------------------

#[tokio::test]
async fn a_frame_masked_the_wrong_way_is_a_protocol_error() {
  // A client that does not mask, to the server side.
  let (mut reader, mut peer) = reader_pair(Role::Server, TEST_CAP);
  peer.set_auto_apply_mask(false);
  let (tx, _rx) = mpsc::unbounded_channel();
  let pong = PongSlot::default();
  let out = Obligated { tx: &tx, pong: &pong };
  put(&mut peer, true, OpCode::Text, b"plain").await;
  assert_eq!(next_of(&mut reader, &out).await, "error a frame from the client without a mask (close code Some(1002))");
  // A server that masks, to the client side.
  let (mut reader, mut peer) = reader_pair(Role::Client, TEST_CAP);
  let masked = Frame::new(true, OpCode::Text, Some([1, 2, 3, 4]), b"hidden".to_vec().into());
  peer.write_frame(masked).await.expect("the peer writes");
  assert_eq!(next_of(&mut reader, &out).await, "error a masked frame from the server (close code Some(1002))");
}

#[tokio::test]
async fn a_pong_or_close_over_125_bytes_is_a_protocol_error() {
  /// A control payload one byte past the limit.
  const OVER: usize = MAX_CONTROL_PAYLOAD + 1;
  for role in ROLES {
    for opcode in [OpCode::Pong, OpCode::Close] {
      // A cap well over a control frame: the control limit is what refuses it.
      let (mut reader, mut peer) = reader_pair(role, MESSAGE_MAX_BYTES);
      let (tx, _rx) = mpsc::unbounded_channel();
      let pong = PongSlot::default();
      let out = Obligated { tx: &tx, pong: &pong };
      // A close payload is a code (1000) and a reason.
      let mut payload = vec![b'a'; OVER];
      payload[..2].copy_from_slice(&1000u16.to_be_bytes());
      put(&mut peer, true, opcode, &payload).await;
      let error = next_of(&mut reader, &out).await;
      assert_eq!(
        error,
        format!("error a control frame larger than {MAX_CONTROL_PAYLOAD} bytes (close code Some(1002))"),
        "{}",
        role_name(role)
      );
    }
  }
}

// ---- Failure close frames ------------------------------------------------------

#[tokio::test]
async fn a_failure_mid_frame_sends_no_close_frame_and_says_so() {
  /// Room in the pipe: far less than the frame, which then blocks.
  const SMALL_PIPE: usize = 1024;
  let (ours, _theirs) = tokio::io::duplex(SMALL_PIPE);
  let (read, write) = tokio::io::split(ours);
  let (_reader, mut writer) = halves(read, write, Role::Server, TEST_CAP, None);
  let (end_tx, end_rx) = tokio::sync::oneshot::channel();
  let mut end = EndWatch::new(end_rx);
  let (done, sent) = tokio::sync::oneshot::channel();
  let fail = async move {
    tokio::time::sleep(Duration::from_millis(50)).await;
    end_tx.send(Ending::Fail(1002, done)).expect("the writer listens");
    sent.await.expect("the writer answers")
  };
  let (step, sent) = tokio::join!(writer.write(Frame::binary(vec![0; SMALL_PIPE * 4].into()), &mut end), fail);
  assert!(matches!(step, Step::Stopped));
  assert!(!sent, "mid-frame, no close frame can go out");
}

#[tokio::test]
async fn a_failure_between_frames_sends_its_close_code() {
  let (ours, theirs) = tokio::io::duplex(PIPE_BYTES);
  let (read, write) = tokio::io::split(ours);
  let (_reader, mut writer) = halves(read, write, Role::Server, TEST_CAP, None);
  let (done, sent) = tokio::sync::oneshot::channel();
  writer.fail_close(1007, done).await;
  assert!(sent.await.expect("the writer answers"));
  let mut peer = WebSocket::after_handshake(theirs, Role::Client);
  let frame = peer.read_frame().await.expect("a frame");
  assert_eq!((frame.opcode, &frame.payload[..]), (OpCode::Close, &1007u16.to_be_bytes()[..]));
}

/// What a test peer saw, shared with the test.
type Seen = Arc<std::sync::Mutex<Vec<String>>>;

/// How long a test peer may take to note what it saw after the socket
/// under test ended.
const PEER_END: Duration = Duration::from_secs(2);

/// What the peer saw, once it noted `count` lines (it runs on a task of its
/// own, which may lag the socket under test), within `PEER_END`.
async fn seen_lines(seen: &Seen, count: usize) -> Vec<String> {
  /// How often the lines are looked at.
  const LOOK_EVERY: Duration = Duration::from_millis(10);
  let lines = || seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
  let _ = tokio::time::timeout(PEER_END, async {
    while lines().len() < count {
      tokio::time::sleep(LOOK_EVERY).await;
    }
  })
  .await;
  lines()
}

fn push(seen: &Seen, line: String) {
  seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
}

/// Read frames from `ws` until a close frame (or an error), noting each
/// close frame's code and the binary bytes and texts before it.
async fn read_to_close<S>(ws: &mut WebSocket<S>, seen: &Seen)
where
  S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
  let mut bytes = 0usize;
  while let Ok(frame) = ws.read_frame().await {
    match frame.opcode {
      OpCode::Binary => bytes += frame.payload.len(),
      OpCode::Text => push(seen, format!("text {}", String::from_utf8_lossy(&frame.payload))),
      OpCode::Close => {
        let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
        push(seen, format!("binary bytes {bytes}, close {code}"));
        return;
      }
      _ => {}
    }
  }
  push(seen, "ended without a close frame".to_string());
}

#[tokio::test]
async fn a_client_fails_a_protocol_error_with_a_close_frame_and_says_so() {
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let port = plain_server(move |mut ws| {
    let seen = peer_seen.clone();
    async move {
      ws.write_frame(Frame::new(true, OpCode::Continuation, None, b"x".to_vec().into())).await.expect("write");
      read_to_close(&mut ws, &seen).await;
    }
  })
  .await;
  let events =
    run_events(&format!("ws://127.0.0.1:{port}/"), ClientLimits::default(), stay, Duration::from_secs(5)).await;
  assert_eq!(
    events,
    ["open", "error: a continuation frame with no message to continue (close code 1002 sent)", "close: 1006 false"]
  );
  assert_eq!(seen_lines(&seen, 1).await, ["binary bytes 0, close 1002"]);
}

#[tokio::test]
async fn an_oversized_close_gets_the_failure_close_not_an_echo() {
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let port = plain_server(move |mut ws| {
    let seen = peer_seen.clone();
    async move {
      let reason = vec![b'a'; MAX_CONTROL_PAYLOAD];
      ws.write_frame(Frame::close(1000, &reason)).await.expect("write");
      read_to_close(&mut ws, &seen).await;
    }
  })
  .await;
  let events =
    run_events(&format!("ws://127.0.0.1:{port}/"), ClientLimits::default(), stay, Duration::from_secs(5)).await;
  assert_eq!(
    events[1],
    format!("error: a control frame larger than {MAX_CONTROL_PAYLOAD} bytes (close code 1002 sent)")
  );
  assert_eq!(seen_lines(&seen, 1).await, ["binary bytes 0, close 1002"], "one close frame, the failure's");
}

#[tokio::test]
async fn a_server_fails_a_protocol_error_with_a_close_frame() {
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let events = serve_one(
    TEST_CAP,
    |_, _| {},
    Duration::from_secs(5),
    move |mut ws| async move {
      ws.write_frame(Frame::new(true, OpCode::Continuation, None, b"x".to_vec().into())).await.expect("write");
      read_to_close(&mut ws, &peer_seen).await;
    },
  )
  .await;
  assert_eq!(events, ["close: 1006"]);
  assert_eq!(seen_lines(&seen, 1).await, ["binary bytes 0, close 1002"]);
}

// ---- Closing: flush to a slow reader, then the close frame -------------------------

/// The slow reader's pace: at most this many bytes per read, one read per
/// `SLOW_TICK` (8 MiB/s).
const SLOW_CHUNK: usize = 128 * 1024;
const SLOW_TICK: Duration = Duration::from_millis(16);

/// What is queued before `close()` for the slow reader: well over what it
/// reads in `CLOSE_GRACE`.
const SLOW_MESSAGES: usize = 32;
const SLOW_MESSAGE_BYTES: usize = 1024 * 1024;

/// A stream whose reads take at most `SLOW_CHUNK` bytes per `SLOW_TICK`: a
/// peer that reads slowly. Writes pass through.
struct Throttled<S> {
  inner: S,
  pause: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
  chunk: usize,
  tick: Duration,
}

impl<S> Throttled<S> {
  fn new(inner: S) -> Throttled<S> {
    Throttled::at(inner, SLOW_CHUNK, SLOW_TICK)
  }

  /// A reader of at most `chunk` bytes per `tick`.
  fn at(inner: S, chunk: usize, tick: Duration) -> Throttled<S> {
    Throttled { inner, pause: None, chunk, tick }
  }
}

impl<S: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for Throttled<S> {
  fn poll_read(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
    buf: &mut tokio::io::ReadBuf<'_>,
  ) -> std::task::Poll<std::io::Result<()>> {
    if let Some(pause) = self.pause.as_mut() {
      std::task::ready!(std::future::Future::poll(pause.as_mut(), cx));
      self.pause = None;
    }
    let mut chunk = vec![0; buf.remaining().min(self.chunk)];
    let mut limited = tokio::io::ReadBuf::new(&mut chunk);
    std::task::ready!(std::pin::Pin::new(&mut self.inner).poll_read(cx, &mut limited))?;
    if !limited.filled().is_empty() {
      buf.put_slice(limited.filled());
      self.pause = Some(Box::pin(tokio::time::sleep(self.tick)));
    }
    std::task::Poll::Ready(Ok(()))
  }
}

impl<S: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for Throttled<S> {
  fn poll_write(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
    data: &[u8],
  ) -> std::task::Poll<std::io::Result<usize>> {
    std::pin::Pin::new(&mut self.inner).poll_write(cx, data)
  }
  fn poll_flush(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
  ) -> std::task::Poll<std::io::Result<()>> {
    std::pin::Pin::new(&mut self.inner).poll_flush(cx)
  }
  fn poll_shutdown(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
  ) -> std::task::Poll<std::io::Result<()>> {
    std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
  }
}

/// What a socket queues before `close()` for the slow reader.
fn burst_then_close(socket: &ClientSocket) {
  for _ in 0..SLOW_MESSAGES {
    socket.send(Kind::Binary, vec![0; SLOW_MESSAGE_BYTES]);
  }
  socket.send(Kind::Text, b"last".to_vec());
  let _ = socket.close(None, None);
}

/// The bound of a slow-reader test: the reader's own pace and then some.
const SLOW_BOUND: Duration = Duration::from_secs(20);

#[tokio::test]
async fn a_client_close_flushes_to_a_slow_reader_then_closes_cleanly() {
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let port = plain_server(move |ws| {
    let seen = peer_seen.clone();
    async move {
      let mut ws = WebSocket::after_handshake(Throttled::new(ws.into_inner()), Role::Server);
      read_to_close(&mut ws, &seen).await;
    }
  })
  .await;
  let events =
    run_events(&format!("ws://127.0.0.1:{port}/"), ClientLimits::default(), burst_then_close, SLOW_BOUND).await;
  assert_eq!(events, ["open", "close: 1000 true"]);
  assert_eq!(
    seen_lines(&seen, 2).await,
    ["text last".to_string(), format!("binary bytes {}, close 1000", SLOW_MESSAGES * SLOW_MESSAGE_BYTES)]
  );
}

#[tokio::test]
async fn a_server_close_flushes_to_a_slow_reader_then_closes_cleanly() {
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let start = |sink: &Rc<SocketSink>, close_notify: &Notify| {
    for _ in 0..SLOW_MESSAGES {
      sink.enqueue(Kind::Binary, vec![0; SLOW_MESSAGE_BYTES]);
    }
    sink.enqueue(Kind::Text, b"last".to_vec());
    sink.begin_close(1000, String::new());
    close_notify.notify_one();
  };
  let events = serve_one(MESSAGE_MAX_BYTES, start, SLOW_BOUND, move |ws| async move {
    let mut ws = WebSocket::after_handshake(Throttled::new(ws.into_inner()), Role::Client);
    read_to_close(&mut ws, &peer_seen).await;
  })
  .await;
  assert_eq!(events, ["close: 1000"]);
  assert_eq!(
    seen_lines(&seen, 2).await,
    ["text last".to_string(), format!("binary bytes {}, close 1000", SLOW_MESSAGES * SLOW_MESSAGE_BYTES)]
  );
}

// Over TLS the stream keeps a tail of what was written in its own buffer
// until it is flushed: the queue's last bytes and the close frame reach the
// slow reader only through the writer's flushes.

#[tokio::test]
async fn a_wss_client_close_flushes_to_a_slow_reader_then_closes_cleanly() {
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let port = wss_server(move |ws| {
    let seen = peer_seen.clone();
    async move {
      let mut ws = WebSocket::after_handshake(Throttled::new(ws.into_inner()), Role::Server);
      read_to_close(&mut ws, &seen).await;
    }
  })
  .await;
  let url = format!("wss://localhost:{port}/");
  let events = run_events_over(&url, Some(private_ca()), ClientLimits::default(), burst_then_close, SLOW_BOUND).await;
  assert_eq!(events, ["open", "close: 1000 true"]);
  assert_eq!(
    seen_lines(&seen, 2).await,
    ["text last".to_string(), format!("binary bytes {}, close 1000", SLOW_MESSAGES * SLOW_MESSAGE_BYTES)]
  );
}

#[tokio::test]
async fn a_wss_server_close_flushes_to_a_slow_reader_then_closes_cleanly() {
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let start = |sink: &Rc<SocketSink>, close_notify: &Notify| {
    for _ in 0..SLOW_MESSAGES {
      sink.enqueue(Kind::Binary, vec![0; SLOW_MESSAGE_BYTES]);
    }
    sink.enqueue(Kind::Text, b"last".to_vec());
    sink.begin_close(1000, String::new());
    close_notify.notify_one();
  };
  let events = serve_one_over(
    Serving { tls: true, ..Serving::default() },
    MESSAGE_MAX_BYTES,
    start,
    SLOW_BOUND,
    move |ws| async move {
      let mut ws = WebSocket::after_handshake(Throttled::new(ws.into_inner()), Role::Client);
      read_to_close(&mut ws, &peer_seen).await;
    },
  )
  .await;
  assert_eq!(events, ["close: 1000"]);
  assert_eq!(
    seen_lines(&seen, 2).await,
    ["text last".to_string(), format!("binary bytes {}, close 1000", SLOW_MESSAGES * SLOW_MESSAGE_BYTES)]
  );
}

// Over TLS the last bytes before the close wait in the TLS layer's buffer,
// and only the final flush writes them: a reader that takes them slower than
// that buffer per `CLOSE_GRACE` still counts as reading, by the bytes the
// connection hands the kernel.
#[tokio::test]
async fn a_wss_close_counts_the_final_flush_to_a_very_slow_reader_as_progress() {
  /// The reader's pace: `TRICKLE_CHUNK` bytes per `TRICKLE_TICK`, 16 KiB/s,
  /// below the TLS buffer per `CLOSE_GRACE`.
  const TRICKLE_CHUNK: usize = 1024;
  const TRICKLE_TICK: Duration = Duration::from_millis(62);
  /// What is queued: more than the kernel and TLS buffers hold.
  const TRICKLE_BYTES: usize = 128 * 1024;
  /// The reader's time for all of it, and then some.
  const TRICKLE_BOUND: Duration = Duration::from_secs(30);
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let start = |sink: &Rc<SocketSink>, close_notify: &Notify| {
    sink.enqueue(Kind::Binary, vec![0; TRICKLE_BYTES]);
    sink.begin_close(1000, String::new());
    close_notify.notify_one();
  };
  let serving = Serving { tls: true, small_buffers: true, ..Serving::default() };
  let events = serve_one_over(serving, MESSAGE_MAX_BYTES, start, TRICKLE_BOUND, move |ws| async move {
    let mut ws = WebSocket::after_handshake(Throttled::at(ws.into_inner(), TRICKLE_CHUNK, TRICKLE_TICK), Role::Client);
    read_to_close(&mut ws, &peer_seen).await;
  })
  .await;
  assert_eq!(events, ["close: 1000"]);
  assert_eq!(seen_lines(&seen, 1).await, [format!("binary bytes {TRICKLE_BYTES}, close 1000")]);
}

#[tokio::test]
async fn a_stopping_server_bounds_the_close_of_a_slow_reader() {
  /// More than the slow reader takes in `STOP_FLUSH_MAX`.
  const STOP_MESSAGES: usize = 2 * SLOW_MESSAGES;
  let seen = Seen::default();
  let peer_seen = seen.clone();
  let start = |sink: &Rc<SocketSink>, close_notify: &Notify| {
    for _ in 0..STOP_MESSAGES {
      sink.enqueue(Kind::Binary, vec![0; SLOW_MESSAGE_BYTES]);
    }
    sink.begin_close(1000, String::new());
    close_notify.notify_one();
  };
  // The socket was closing already when the server stopped: the stop's
  // bound holds for it too.
  let bound = STOP_FLUSH_MAX + END_MARGIN;
  let events = serve_one_over(
    Serving { stop: true, ..Serving::default() },
    MESSAGE_MAX_BYTES,
    start,
    bound,
    move |ws| async move {
      let mut ws = WebSocket::after_handshake(Throttled::new(ws.into_inner()), Role::Client);
      read_to_close(&mut ws, &peer_seen).await;
    },
  )
  .await;
  assert_eq!(events, ["close: 1006"]);
  assert_eq!(seen_lines(&seen, 1).await, ["ended without a close frame"]);
}

#[tokio::test]
async fn close_before_the_connect_completes_never_opens() {
  let port = plain_server(|ws| async move {
    let _held = ws;
    std::future::pending::<()>().await
  })
  .await;
  let (target, _) = parse_ws_url(&format!("ws://127.0.0.1:{port}/")).expect("url parses");
  let socket = ClientSocket::new(ClientLimits::default());
  socket.close(None, None).expect("close");
  let events = Events { socket: socket.clone(), events: RefCell::new(Vec::new()), on_open: stay };
  LocalSet::new()
    .run_until(async {
      let logger = default_logger();
      let done = run_client(socket, target, None, &events, |_| {}, &logger);
      tokio::time::timeout(Duration::from_secs(5), done).await.expect("the socket ends");
    })
    .await;
  assert_eq!(events.events.into_inner(), ["error: closed before the connection was made", "close: 1006 false"]);
}
