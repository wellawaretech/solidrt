//! Accepts routed by protocol: each protocol given at bind has its own
//! queue from bind on, so concurrent acceptors on different protocols each
//! get the connections dialed with theirs, acceptors on one protocol share
//! its connections, `close` ends every pending and later accept (with or
//! without an accept before it), a protocol the endpoint was not bound with
//! has no acceptor, a dial that never writes does not hold up the next and
//! is closed after the first-stream timeout with a reason its dialer reads
//! (through a `Stream` and a `ConnIo`), outlives the wait without a timeout,
//! a full queue closes one connection, and the HTTP server's p2p
//! accept loop and a plain acceptor share one endpoint. The peers dial each
//! other directly, on tickets that carry every local address, with no relay.

use std::time::Duration;

use crate::p2p::{
  Acceptor, BindOptions, ConnectOptions, Endpoint, Stream, TicketAddresses, TicketOptions, ACCEPT_BACKLOG,
  ACCEPT_NO_STREAM, ACCEPT_QUEUE_FULL,
};
use crate::stream::ByteStream;

const PROTOCOL_A: &str = "forge-test/a";
const PROTOCOL_B: &str = "forge-test/b";
// Not among the server's protocols.
const PROTOCOL_C: &str = "forge-test/c";
// How long a dial or an accept may take on one machine.
const DIAL_WAIT: Duration = Duration::from_secs(10);
// A first-stream timeout short enough for a test to wait it out.
const SHORT_FIRST_STREAM: Duration = Duration::from_secs(1);
// How long a silent dial waits without a first-stream timeout: longer than
// `SHORT_FIRST_STREAM`, so a timeout would have closed it.
const SILENT_WAIT: Duration = Duration::from_millis(1500);

/// Bind with `protocol` and a first-stream timeout.
async fn bind_with_timeout(protocol: &str, first_stream_timeout: Option<Duration>) -> Endpoint {
  let alpns = vec![protocol.as_bytes().to_vec()];
  let options = BindOptions { alpns, first_stream_timeout, ..Default::default() };
  Endpoint::bind(options).await.expect("the endpoint binds")
}

/// The message a connection closed by `reason` reports to its dialer.
fn closed_by_peer(reason: &[u8]) -> String {
  format!("connection lost: closed by peer: {}", String::from_utf8_lossy(reason))
}

pub(super) async fn bind(protocols: &[&str]) -> Endpoint {
  let alpns = protocols.iter().map(|p| p.as_bytes().to_vec()).collect();
  Endpoint::bind(BindOptions { alpns, ..Default::default() }).await.expect("the endpoint binds")
}

fn acceptor(server: &Endpoint, protocol: &str) -> Acceptor {
  server.acceptor(protocol.as_bytes()).expect("a listed protocol")
}

pub(super) async fn direct_ticket(server: &Endpoint) -> String {
  let options = TicketOptions { addresses: TicketAddresses::All, ..Default::default() };
  server.ticket(options).await.expect("a ticket")
}

/// Dial `protocol` and write `bytes` first, so the acceptor sees the stream.
async fn dial(client: &Endpoint, ticket: &str, protocol: &str, bytes: &[u8]) -> Stream {
  let stream = tokio::time::timeout(
    DIAL_WAIT,
    client.connect(ticket.to_string(), protocol.to_string(), ConnectOptions::default()),
  )
  .await
  .expect("a dial in time")
  .expect("the dial lands");
  stream.write(bytes.to_vec()).await.expect("a write");
  stream
}

async fn read_chunk(readable: &mut ByteStream) -> Vec<u8> {
  let next = std::future::poll_fn(|cx| readable.as_mut().poll_next(cx));
  let chunk = tokio::time::timeout(DIAL_WAIT, next).await.expect("a chunk in time");
  chunk.expect("the stream is open").expect("a read").to_vec()
}

/// Await an accept task's stream and read its first bytes.
async fn first_bytes(accept: tokio::task::JoinHandle<Option<Stream>>) -> Vec<u8> {
  let accepted = tokio::time::timeout(DIAL_WAIT, accept).await.expect("an accept in time").expect("the task ran");
  read_chunk(&mut accepted.expect("a stream").readable()).await
}

fn spawn_accept(server: &Endpoint, protocol: &str) -> tokio::task::JoinHandle<Option<Stream>> {
  let acceptor = acceptor(server, protocol);
  tokio::spawn(async move { acceptor.next().await })
}

/// The message a read on `stream` fails with.
async fn read_error(stream: &Stream) -> String {
  let mut readable = stream.readable();
  let next = std::future::poll_fn(|cx| readable.as_mut().poll_next(cx));
  let read = tokio::time::timeout(DIAL_WAIT, next).await.expect("the read ends in time");
  read.expect("the stream ends with an item").expect_err("the read fails").to_string()
}

#[tokio::test]
async fn two_protocols_each_get_their_own_connection() {
  let server = bind(&[PROTOCOL_A, PROTOCOL_B]).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  let accept_a = spawn_accept(&server, PROTOCOL_A);
  let accept_b = spawn_accept(&server, PROTOCOL_B);
  let _dial_b = dial(&client, &ticket, PROTOCOL_B, PROTOCOL_B.as_bytes()).await;
  let _dial_a = dial(&client, &ticket, PROTOCOL_A, PROTOCOL_A.as_bytes()).await;
  assert_eq!(first_bytes(accept_b).await, PROTOCOL_B.as_bytes());
  assert_eq!(first_bytes(accept_a).await, PROTOCOL_A.as_bytes());
  server.close().await;
  client.close().await;
}

#[tokio::test]
async fn two_accepts_on_one_protocol_share_its_connections() {
  let server = bind(&[PROTOCOL_A]).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  let first = spawn_accept(&server, PROTOCOL_A);
  let second = spawn_accept(&server, PROTOCOL_A);
  let _one = dial(&client, &ticket, PROTOCOL_A, b"one").await;
  let _two = dial(&client, &ticket, PROTOCOL_A, b"two").await;
  let mut got = vec![first_bytes(first).await, first_bytes(second).await];
  got.sort();
  assert_eq!(got, vec![b"one".to_vec(), b"two".to_vec()]);
  server.close().await;
  client.close().await;
}

#[tokio::test]
async fn close_ends_every_pending_accept() {
  let server = bind(&[PROTOCOL_A, PROTOCOL_B]).await;
  let pending =
    [spawn_accept(&server, PROTOCOL_A), spawn_accept(&server, PROTOCOL_A), spawn_accept(&server, PROTOCOL_B)];
  // Let the accepts wait on their queues.
  tokio::task::yield_now().await;
  server.close().await;
  for accept in pending {
    let ended = tokio::time::timeout(DIAL_WAIT, accept).await.expect("the accept ends").expect("the task ran");
    assert!(ended.is_none(), "a pending accept ends with None");
  }
  assert!(acceptor(&server, PROTOCOL_A).next().await.is_none(), "an accept after close is None");
}

#[tokio::test]
async fn close_with_no_accept_ever_ends_the_queues() {
  let server = bind(&[PROTOCOL_A]).await;
  let waiting = acceptor(&server, PROTOCOL_A);
  server.close().await;
  let next = tokio::time::timeout(DIAL_WAIT, waiting.next()).await.expect("in time");
  assert!(next.is_none(), "an acceptor of a closed endpoint ends");
}

#[tokio::test]
async fn a_full_queue_closes_one_connection() {
  let server = bind(&[PROTOCOL_A]).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  // Nothing accepts yet: the dials wait in the queue from bind on, and the
  // one that finds it full is closed. Which one is up to the network.
  let mut dials = Vec::new();
  let mut reads = tokio::task::JoinSet::new();
  for i in 0..=ACCEPT_BACKLOG {
    let payload = format!("dial-{i}").into_bytes();
    let stream = dial(&client, &ticket, PROTOCOL_A, &payload).await;
    let mut readable = stream.readable();
    reads.spawn(async move { (payload, std::future::poll_fn(|cx| readable.as_mut().poll_next(cx)).await) });
    dials.push(stream);
  }
  let first = tokio::time::timeout(DIAL_WAIT, reads.join_next()).await.expect("a dial is closed in time");
  let (closed, read) = first.expect("a read task").expect("the read task ran");
  let error = read.expect("the stream ends with an item").expect_err("the read fails").to_string();
  assert!(error.starts_with(&closed_by_peer(ACCEPT_QUEUE_FULL)), "{error}");
  // The queue kept the others.
  let waiting = acceptor(&server, PROTOCOL_A);
  let mut got = Vec::new();
  for _ in 0..ACCEPT_BACKLOG {
    let stream = tokio::time::timeout(DIAL_WAIT, waiting.next()).await.expect("in time").expect("a queued stream");
    got.push(read_chunk(&mut stream.readable()).await);
  }
  let mut want: Vec<Vec<u8>> =
    (0..=ACCEPT_BACKLOG).map(|i| format!("dial-{i}").into_bytes()).filter(|p| *p != closed).collect();
  got.sort();
  want.sort();
  assert_eq!(got, want);
  reads.abort_all();
  server.close().await;
  client.close().await;
}

#[tokio::test]
async fn a_silent_dial_is_closed_after_the_first_stream_timeout() {
  let server = bind_with_timeout(PROTOCOL_A, Some(SHORT_FIRST_STREAM)).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  let accept = spawn_accept(&server, PROTOCOL_A);
  let silent =
    tokio::time::timeout(DIAL_WAIT, client.connect(ticket, PROTOCOL_A.to_string(), ConnectOptions::default()))
      .await
      .expect("a dial in time")
      .expect("the dial lands");
  let error = read_error(&silent).await;
  assert!(error.starts_with(&closed_by_peer(ACCEPT_NO_STREAM)), "{error}");
  assert!(!accept.is_finished(), "the accept never saw it");
  server.close().await;
  client.close().await;
}

#[tokio::test]
async fn a_silent_io_dial_reads_the_reason_it_was_closed() {
  use tokio::io::AsyncReadExt;

  let server = bind_with_timeout(PROTOCOL_A, Some(SHORT_FIRST_STREAM)).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  let mut silent =
    tokio::time::timeout(DIAL_WAIT, client.connect_io(ticket, PROTOCOL_A.to_string(), ConnectOptions::default()))
      .await
      .expect("a dial in time")
      .expect("the dial lands");
  let mut buf = [0u8; 1];
  let read = tokio::time::timeout(DIAL_WAIT, silent.read(&mut buf)).await.expect("the read ends in time");
  let error = read.expect_err("the read fails").to_string();
  assert!(error.starts_with(&closed_by_peer(ACCEPT_NO_STREAM)), "{error}");
  server.close().await;
  client.close().await;
}

#[tokio::test]
async fn without_a_first_stream_timeout_a_silent_dial_stays() {
  let server = bind_with_timeout(PROTOCOL_A, None).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  let accept = spawn_accept(&server, PROTOCOL_A);
  let silent =
    tokio::time::timeout(DIAL_WAIT, client.connect(ticket, PROTOCOL_A.to_string(), ConnectOptions::default()))
      .await
      .expect("a dial in time")
      .expect("the dial lands");
  tokio::time::sleep(SILENT_WAIT).await;
  silent.write(b"late".to_vec()).await.expect("a write after the wait");
  assert_eq!(first_bytes(accept).await, b"late");
  server.close().await;
  client.close().await;
}

#[tokio::test]
async fn an_unlisted_protocol_has_no_acceptor() {
  let server = bind(&[PROTOCOL_A]).await;
  assert!(server.acceptor(PROTOCOL_C.as_bytes()).is_none());
  assert!(server.acceptor(PROTOCOL_A.as_bytes()).is_some());
  server.close().await;
  let bare = bind(&[]).await;
  assert!(bare.acceptor(PROTOCOL_A.as_bytes()).is_none(), "an endpoint without protocols accepts none");
  bare.close().await;
}

#[tokio::test]
async fn a_silent_dial_does_not_hold_up_the_next() {
  let server = bind(&[PROTOCOL_A]).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  let accept = spawn_accept(&server, PROTOCOL_A);
  // Connected, but never writes: its stream never reaches the server.
  let _silent =
    tokio::time::timeout(DIAL_WAIT, client.connect(ticket.clone(), PROTOCOL_A.to_string(), ConnectOptions::default()))
      .await
      .expect("a dial in time")
      .expect("the dial lands");
  let _speaking = dial(&client, &ticket, PROTOCOL_A, b"speaks").await;
  assert_eq!(first_bytes(accept).await, b"speaks");
  server.close().await;
  client.close().await;
}

#[cfg(feature = "http")]
#[tokio::test]
async fn serve_and_accept_share_an_endpoint() {
  use tokio::io::AsyncReadExt;

  use crate::http::{accept_loop_p2p, Remote, ServeLimits, ServerShared};

  const PROTOCOL_HTTP: &str = "forge-test/http";
  let server = bind(&[PROTOCOL_HTTP, PROTOCOL_A]).await;
  let client = bind(&[]).await;
  let ticket = direct_ticket(&server).await;
  let (conns_tx, mut conns) = tokio::sync::mpsc::unbounded_channel();
  let shared = ServerShared::new(ServeLimits::default());
  let serving =
    tokio::spawn(accept_loop_p2p(acceptor(&server, PROTOCOL_HTTP), shared.clone(), move |remote: Remote, io, _| {
      let _ = conns_tx.send((remote, io));
    }));
  let accept = spawn_accept(&server, PROTOCOL_A);
  let _dial_http = dial(&client, &ticket, PROTOCOL_HTTP, b"http").await;
  let _dial_a = dial(&client, &ticket, PROTOCOL_A, b"plain").await;
  let (remote, mut io) =
    tokio::time::timeout(DIAL_WAIT, conns.recv()).await.expect("a served connection in time").expect("one");
  assert!(matches!(remote, Remote::Peer(_)), "a p2p remote");
  let mut head = [0u8; 4];
  tokio::time::timeout(DIAL_WAIT, io.read_exact(&mut head)).await.expect("a read in time").expect("the bytes");
  assert_eq!(&head, b"http");
  assert_eq!(first_bytes(accept).await, b"plain");
  let _ = shared.close(None);
  tokio::time::timeout(DIAL_WAIT, serving).await.expect("the loop stops").expect("the task ran");
  server.close().await;
  client.close().await;
}
