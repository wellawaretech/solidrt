//! Engine-free websocket core.
//!
//! Both halves of the websocket protocol flux exposes, with no fastwebsockets
//! or hyper type crossing the boundary:
//!
//! - Server (the `websocket` option of `flux:http` serve): the upgrade
//!   handshake (`accept_upgrade` -> `Handshake` -> `PendingSocket`), the
//!   outgoing frame queue with backpressure accounting (`SocketSink`), the
//!   per-server pub/sub registry (`Topics`), and the read/write loops
//!   (`run_reader`, `run_writer`) generic over a `WsDispatch` the host
//!   implements.
//! - Client (the web-standard `WebSocket` global): `parse_ws_url` (the
//!   WebSockets Standard's URL steps over `forge::url`), the shared
//!   `ClientSocket` state (the send queue and its `bufferedAmount`, the close
//!   checks), and `run_client`, which drives connect (with a `forge::tls`
//!   handshake for `wss://`), handshake and the frame loop against a
//!   `ClientDispatch`; the host spawns the `ClientWriter` it is handed, which
//!   writes the queue in order, a `Blob` read when its turn comes.
//!
//! It names no scripting-engine types; the marshalling layer (flux
//! `forge_plugins/websocket.rs` and `standards_plugins/websocket.rs`) builds
//! the JS handles and forwards the callbacks.

use fastwebsockets::upgrade::{is_upgrade_request, upgrade, UpgradeFut};
use fastwebsockets::{handshake, Frame, OpCode, Role, WebSocket, WebSocketError, WebSocketRead, WebSocketWrite};
use http_body_util::{BodyExt, Empty};
use hyper::header::{CONNECTION, HOST, UPGRADE};
use hyper::upgrade::Upgraded;
use hyper::Request as HyperRequest;
use hyper_util::rt::TokioIo;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch, Notify};

use crate::blob::Blob;
use crate::http::{next_phase, ConnHold, Phase, ProgressIo, Reply, UpgradeHandle, WireProgress};
use crate::logger::Logger;
use crate::url::{Component, UrlRecord};

/// Web-standard readyState values. A server socket is born OPEN (its handle
/// is only created after the handshake); a client starts CONNECTING while the
/// TCP connect and handshake are in flight.
pub const CONNECTING: u8 = 0;
pub const OPEN: u8 = 1;
pub const CLOSING: u8 = 2;
pub const CLOSED: u8 = 3;

/// The short close bound, shared by the server loops and the client: how
/// long a closing socket's writer may go without writing a byte (a peer that
/// stopped reading) before the connection is dropped, how long the writer
/// gets to write the close echo, and on a stopping server how long the peer
/// gets to answer the close frame, so a dead peer cannot stall the stop.
pub const CLOSE_GRACE: Duration = Duration::from_secs(3);

/// The default of how long a socket waits for the peer's close frame once
/// its own close frame went out (after `close()`), before it drops the
/// connection: a peer still sending what it had queued gets time to reach
/// its close. A stopping server waits `CLOSE_GRACE` instead. Each socket
/// holds its own (`ClientLimits`, `SocketSink::new`).
pub const CLOSE_ANSWER_GRACE: Duration = Duration::from_secs(10);

/// The most a stopping server spends writing a socket's queue and its close
/// frame, in all: a slow reader cannot hold the stop for as long as it keeps
/// taking a few bytes.
pub const STOP_FLUSH_MAX: Duration = Duration::from_secs(3);

/// Bytes of queued-but-unwritten frames above which `send` reports backpressure
/// (-1) and a later `drain` callback is armed. Matches Bun's default.
pub const DEFAULT_BACKPRESSURE_LIMIT: usize = 1024 * 1024;

/// Control frames (ping/pong) carry at most 125 payload bytes (RFC 6455 5.5).
pub const MAX_CONTROL_PAYLOAD: usize = 125;

/// RFC 6455: a close reason must fit in the close frame with its 2-byte code.
const MAX_CLOSE_REASON: usize = 123;

/// The default of the largest message a socket takes in, whole (all its
/// fragments together), and of the largest `Blob` a client socket sends (it
/// is read into memory whole first). A message of exactly this size passes; a
/// larger one fails the connection. The body read cap
/// (`BODY_READ_MAX_BYTES`), so one bound serves both. Each socket holds its
/// own (`ClientLimits`, `PendingSocket::accept`).
pub const MESSAGE_MAX_BYTES: usize = crate::stream::BODY_READ_MAX_BYTES as usize;

/// The default of the most bytes a socket holds queued and not yet written
/// (a client's `bufferedAmount`). A send past it fails the connection, as the
/// WebSockets Standard says for a buffer that is full: a peer that stops
/// reading cannot make the app's sends fill memory. Four messages at the cap.
/// Each socket holds its own (`ClientLimits`, `SocketSink::new`).
pub const SEND_BUFFER_MAX_BYTES: usize = 4 * MESSAGE_MAX_BYTES;

/// The default of how long a client's connect may take, the TCP connect, the
/// TLS handshake and the upgrade together, before it fails: the bound of
/// flux:net's connect and of `tls::HANDSHAKE_TIMEOUT`. Each client socket
/// holds its own (`ClientLimits`).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The close codes of RFC 6455 7.4.1 this module sends or reports.
/// The code that `close()` sends when it is given none: normal closure.
const NORMAL_CLOSURE: u16 = 1000;
/// The server is shutting down.
const GOING_AWAY: u16 = 1001;
/// The peer broke the framing rules (a fragment out of place).
const PROTOCOL_ERROR: u16 = 1002;
/// A close frame without a code.
const NO_STATUS_RECEIVED: u16 = 1005;
/// The connection ended without a closing handshake: reported, never sent.
const ABNORMAL_CLOSURE: u16 = 1006;
/// A text message that is not UTF-8.
const INVALID_PAYLOAD: u16 = 1007;
/// A message over the socket's cap.
const MESSAGE_TOO_BIG: u16 = 1009;

/// The close codes an app may send besides `NORMAL_CLOSURE`: the ones RFC
/// 6455 7.4.2 leaves to libraries and applications.
const APP_CLOSE_CODES: std::ops::RangeInclusive<u16> = 3000..=4999;

/// The frame kinds a host queues on purpose: the two data frames, and the two
/// control frames it may send itself (a ping, an unsolicited pong). Close
/// frames go through `begin_close`/`close`; pong replies to incoming pings are
/// the read loop's own business and never surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
  Text,
  Binary,
  Ping,
  Pong,
}

impl Kind {
  fn opcode(self) -> OpCode {
    match self {
      Kind::Text => OpCode::Text,
      Kind::Binary => OpCode::Binary,
      Kind::Ping => OpCode::Ping,
      Kind::Pong => OpCode::Pong,
    }
  }
}

/// A frame queued for a writer task: messages and closes from the host, plus
/// the read half's obligated sends (a pong reply, the close echo).
pub(crate) enum OutMsg {
  /// A server's frame from the host: its bytes count in the sink's queue.
  Frame(OpCode, Vec<u8>),
  /// A client's message: its bytes count in the socket's `bufferedAmount`
  /// until they are written.
  Message(OpCode, Vec<u8>),
  /// A client's `Blob` message: read when its turn in the queue comes, then
  /// sent as one binary frame; its size counts like a message's.
  Blob(Blob),
  Close(u16, String),
  /// The close echo the read half owes the peer: the close payload it got.
  Echo(Vec<u8>),
  /// A pong is owed: the writer takes its payload from the socket's
  /// `PongSlot`, so at most one waits, whatever number of pings came.
  Pong,
  /// The reader finished: the queue ends here.
  End,
}

/// How the read side ended, for its writer.
#[derive(Debug)]
pub(crate) enum Ending {
  /// The closing handshake ran (the peer's close frame came): the writer
  /// writes what is queued up to `End` (the close echo), within
  /// `CLOSE_GRACE`.
  Clean,
  /// The connection broke, stalled or timed out, or this side failed it (a
  /// full send queue: the peer is not reading): the writer stops at once and
  /// drops what is queued, with no close frame.
  Abort,
  /// The peer broke the protocol (the close code, 1002, 1007 or 1009): the
  /// writer drops what is queued and, when it is between frames, writes a
  /// close frame with the code, bounded by `FAIL_CLOSE_TIMEOUT`. It answers
  /// on the sender whether the frame went out.
  Fail(u16, oneshot::Sender<bool>),
}

/// How long a writer tries to write the close frame of a failed connection
/// (`Ending::Fail`) before it gives up: the peer is misbehaving, so it gets
/// a short bound, not `CLOSE_GRACE`.
pub const FAIL_CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// The pong a socket owes, at most one: a ping that comes while one waits
/// replaces its payload (RFC 6455 5.5.3: answering the most recent ping is
/// enough), so a peer that pings and never reads cannot grow the queue.
#[derive(Default)]
pub(crate) struct PongSlot(RefCell<Option<Vec<u8>>>);

impl PongSlot {
  /// Owe a pong of `payload`; true when none was owed (the caller queues one
  /// `OutMsg::Pong`).
  pub(crate) fn offer(&self, payload: Vec<u8>) -> bool {
    self.0.borrow_mut().replace(payload).is_none()
  }

  /// The payload of the pong owed, if any; owes none after.
  pub(crate) fn take(&self) -> Option<Vec<u8>> {
    self.0.borrow_mut().take()
  }
}

/// Where the read half's obligated sends go: the writer's queue, and the
/// socket's one owed pong.
pub(crate) struct Obligated<'a> {
  pub(crate) tx: &'a mpsc::UnboundedSender<OutMsg>,
  pub(crate) pong: &'a PongSlot,
}

impl Obligated<'_> {
  /// Queue an obligated frame. A writer that is gone (it wrote the close
  /// frame, or failed) sends nothing more: the frame is dropped, and reading
  /// goes on, so the peer's close still arrives.
  fn send(&self, frame: Frame<'_>) -> Result<(), WebSocketError> {
    let opcode = frame.opcode;
    let payload: Vec<u8> = frame.payload.into();
    let _ = match opcode {
      OpCode::Pong => match self.pong.offer(payload) {
        true => self.tx.send(OutMsg::Pong),
        false => Ok(()),
      },
      _ => self.tx.send(OutMsg::Echo(payload)),
    };
    Ok(())
  }
}

// ---- The writer's side of the ending -----------------------------------------

/// The writer's view of how the read side ends: a `Clean` ending starts the
/// `CLOSE_GRACE` the writer gets to reach `End`; after it, `next` gives
/// `Abort`. A read side that went away is an `Abort`.
pub(crate) struct EndWatch {
  rx: Option<oneshot::Receiver<Ending>>,
  deadline: Option<tokio::time::Instant>,
}

impl EndWatch {
  pub(crate) fn new(rx: oneshot::Receiver<Ending>) -> EndWatch {
    EndWatch { rx: Some(rx), deadline: None }
  }

  /// The next thing the read side says; pending while it says nothing.
  /// Cancel-safe.
  async fn next(&mut self) -> Ending {
    if let Some(deadline) = self.deadline {
      tokio::time::sleep_until(deadline).await;
      return Ending::Abort;
    }
    let Some(rx) = self.rx.as_mut() else {
      return std::future::pending().await;
    };
    let ending = rx.await.unwrap_or(Ending::Abort);
    self.rx = None;
    if matches!(ending, Ending::Clean) {
      self.deadline = Some(tokio::time::Instant::now() + CLOSE_GRACE);
    }
    ending
  }
}

/// What a writer's step came to when it was raced against the read side.
enum Guarded<T> {
  Done(T),
  Abort,
  Fail(u16, oneshot::Sender<bool>),
}

/// Run `op` unless the read side ends first (it wins a tie). A `Clean`
/// ending lets `op` go on (within the grace).
async fn guarded<T>(op: impl Future<Output = T>, end: &mut EndWatch) -> Guarded<T> {
  tokio::pin!(op);
  loop {
    tokio::select! {
      biased;
      ending = end.next() => match ending {
        Ending::Clean => {}
        Ending::Abort => return Guarded::Abort,
        Ending::Fail(code, done) => return Guarded::Fail(code, done),
      },
      value = &mut op => return Guarded::Done(value),
    }
  }
}

/// How a frame write raced against the read side came out.
pub(crate) enum Step {
  Written,
  /// The read side ended it mid-frame: the writer stops.
  Stopped,
  Failed(WebSocketError),
}

// ---- The wire under fastwebsockets -------------------------------------------

/// The most bytes a frame header takes: 2, an 8-byte length, a 4-byte mask.
const FRAME_HEAD_MAX: usize = 14;

/// Where `MaskWatch` is in the byte stream.
enum Scan {
  /// In a frame header: the bytes of it so far.
  Head { bytes: [u8; FRAME_HEAD_MAX], have: usize },
  /// In a payload: the bytes of it still to come.
  Payload(u64),
}

/// A read stream that watches the frame headers going by for the mask bit,
/// which fastwebsockets reads but does not expose: RFC 6455 5.1 has a client
/// mask every frame and a server mask none. A frame the other way sets
/// `fault`, which `MessageReader` turns into a protocol error. The bytes pass
/// through unchanged.
pub(crate) struct MaskWatch<R> {
  inner: R,
  /// Whether the peer must mask: true on the server side.
  masked: bool,
  scan: Scan,
  fault: Rc<Cell<bool>>,
}

impl<R> MaskWatch<R> {
  fn new(inner: R, masked: bool, fault: Rc<Cell<bool>>) -> MaskWatch<R> {
    MaskWatch { inner, masked, scan: Scan::Head { bytes: [0; FRAME_HEAD_MAX], have: 0 }, fault }
  }

  /// Follow `data`, the next bytes of the stream.
  fn follow(&mut self, data: &[u8]) {
    /// The length codes of a frame header that announce a 2- or 8-byte
    /// length (RFC 6455 5.2), and the bits of its second byte.
    const LENGTH_16: u8 = 126;
    const LENGTH_64: u8 = 127;
    const LENGTH_BITS: u8 = 0x7F;
    const MASK_BIT: u8 = 0x80;
    const MASK_KEY_BYTES: usize = 4;
    let mut at = 0;
    while at < data.len() {
      match &mut self.scan {
        Scan::Payload(left) => {
          let take = (*left).min((data.len() - at) as u64);
          *left -= take;
          at += take as usize;
          if *left == 0 {
            self.scan = Scan::Head { bytes: [0; FRAME_HEAD_MAX], have: 0 };
          }
        }
        Scan::Head { bytes, have } => {
          bytes[*have] = data[at];
          *have += 1;
          at += 1;
          if *have < 2 {
            continue;
          }
          let code = bytes[1] & LENGTH_BITS;
          let extended = match code {
            LENGTH_16 => 2,
            LENGTH_64 => 8,
            _ => 0,
          };
          let masked = bytes[1] & MASK_BIT != 0;
          if *have < 2 + extended + if masked { MASK_KEY_BYTES } else { 0 } {
            continue;
          }
          let len = match extended {
            2 => u64::from(u16::from_be_bytes([bytes[2], bytes[3]])),
            8 => u64::from_be_bytes(bytes[2..10].try_into().expect("8 bytes of length")),
            _ => u64::from(code),
          };
          if masked != self.masked {
            self.fault.set(true);
          }
          self.scan = if len == 0 { Scan::Head { bytes: [0; FRAME_HEAD_MAX], have: 0 } } else { Scan::Payload(len) };
        }
      }
    }
  }
}

impl<R: AsyncRead + Unpin> AsyncRead for MaskWatch<R> {
  fn poll_read(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
    buf: &mut tokio::io::ReadBuf<'_>,
  ) -> std::task::Poll<std::io::Result<()>> {
    let before = buf.filled().len();
    let polled = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
    if let std::task::Poll::Ready(Ok(())) = polled {
      let this = &mut *self;
      this.follow(&buf.filled()[before..]);
    }
    polled
  }
}

/// A write stream that records when bytes last went out, or a flush
/// completed: the progress a closing socket's stall timer reads
/// (`CloseClock`).
pub(crate) struct ProgressWrite<W> {
  inner: W,
  progress: Rc<Cell<tokio::time::Instant>>,
}

impl<W> ProgressWrite<W> {
  fn record(&self, written: &std::task::Poll<std::io::Result<usize>>) {
    if matches!(written, std::task::Poll::Ready(Ok(n)) if *n > 0) {
      self.progress.set(tokio::time::Instant::now());
    }
  }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for ProgressWrite<W> {
  fn poll_write(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
    data: &[u8],
  ) -> std::task::Poll<std::io::Result<usize>> {
    let written = std::pin::Pin::new(&mut self.inner).poll_write(cx, data);
    self.record(&written);
    written
  }

  fn poll_write_vectored(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
    bufs: &[std::io::IoSlice<'_>],
  ) -> std::task::Poll<std::io::Result<usize>> {
    let written = std::pin::Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
    self.record(&written);
    written
  }

  fn is_write_vectored(&self) -> bool {
    self.inner.is_write_vectored()
  }

  fn poll_flush(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
  ) -> std::task::Poll<std::io::Result<()>> {
    let flushed = std::pin::Pin::new(&mut self.inner).poll_flush(cx);
    if matches!(flushed, std::task::Poll::Ready(Ok(()))) {
      self.progress.set(tokio::time::Instant::now());
    }
    flushed
  }

  fn poll_shutdown(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
  ) -> std::task::Poll<std::io::Result<()>> {
    std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
  }
}

/// The write half of a socket: frames out, the progress they make, and the
/// signal that the close frame went out (`CloseClock`). A stream may keep a
/// tail of what was written in a buffer of its own (TLS does) until it is
/// flushed: the writer flushes when its queue runs empty and after a close
/// frame, so the tail neither waits for the next frame nor is lost on close.
pub(crate) struct FrameWriter<W> {
  ws: WebSocketWrite<ProgressWrite<W>>,
  close_sent: Rc<Notify>,
  /// A frame was written since the last flush.
  unflushed: bool,
  /// The transport's progress, whose close the writer arms.
  wire: Option<WireProgress>,
}

impl<W: AsyncWrite + Unpin> FrameWriter<W> {
  /// The socket is closing: what is still to write goes out in the closing
  /// bound's steps (`wire::WRITE_MAX_BYTES_CLOSING`) from the next write on,
  /// before the close clock (on the read side) arms it too.
  fn arm_close(&self) {
    if let Some(wire) = &self.wire {
      wire.arm_close();
    }
  }

  /// Write `frame` unless the read side ends it first: mid-frame no close
  /// frame can go out, so a `Fail` is answered "not sent".
  pub(crate) async fn write(&mut self, frame: Frame<'_>, end: &mut EndWatch) -> Step {
    match guarded(self.ws.write_frame(frame), end).await {
      Guarded::Done(Ok(())) => {
        self.unflushed = true;
        Step::Written
      }
      Guarded::Done(Err(e)) => Step::Failed(e),
      Guarded::Abort => Step::Stopped,
      Guarded::Fail(_, done) => {
        let _ = done.send(false);
        Step::Stopped
      }
    }
  }

  /// Flush what the frames written so far left in the stream's buffers,
  /// unless the read side ends it first.
  async fn flush_raced(&mut self, end: &mut EndWatch) -> Guarded<Result<(), WebSocketError>> {
    if !self.unflushed {
      return Guarded::Done(Ok(()));
    }
    let flushed = guarded(self.ws.flush(), end).await;
    if matches!(flushed, Guarded::Done(Ok(()))) {
      self.unflushed = false;
    }
    flushed
  }

  /// Flush between frames: a `Fail` writes its close frame.
  async fn flush(&mut self, end: &mut EndWatch) -> Step {
    match self.flush_raced(end).await {
      Guarded::Done(Ok(())) => Step::Written,
      Guarded::Done(Err(e)) => Step::Failed(e),
      Guarded::Abort => Step::Stopped,
      Guarded::Fail(code, done) => {
        self.fail_close(code, done).await;
        Step::Stopped
      }
    }
  }

  /// Write a close frame, the host's or the echo of the peer's, and flush
  /// it. Nothing is sent after it: a `Fail` meanwhile gets no close frame of
  /// its own.
  async fn write_last(&mut self, frame: Frame<'_>, end: &mut EndWatch) -> Step {
    match self.write(frame, end).await {
      Step::Written => {}
      other => return other,
    }
    match self.flush_raced(end).await {
      Guarded::Done(Ok(())) => Step::Written,
      Guarded::Done(Err(e)) => Step::Failed(e),
      Guarded::Abort => Step::Stopped,
      Guarded::Fail(_, done) => {
        let _ = done.send(false);
        Step::Stopped
      }
    }
  }

  /// Write the close frame the host asked for; the closing socket's grace
  /// for the peer's close starts once it went out (flushed).
  async fn write_close(&mut self, code: u16, reason: &str, end: &mut EndWatch) -> Step {
    let step = self.write_last(Frame::close(code, reason.as_bytes()), end).await;
    if matches!(step, Step::Written) {
      self.close_sent.notify_one();
    }
    step
  }

  /// Fail the connection with `code` between frames: write and flush the
  /// close frame within `FAIL_CLOSE_TIMEOUT`, and say on `done` whether it
  /// went out.
  pub(crate) async fn fail_close(&mut self, code: u16, done: oneshot::Sender<bool>) {
    let ws = &mut self.ws;
    let write = async {
      ws.write_frame(Frame::close(code, &[])).await?;
      ws.flush().await
    };
    let written = tokio::time::timeout(FAIL_CLOSE_TIMEOUT, write).await;
    let _ = done.send(matches!(written, Ok(Ok(()))));
  }

  /// The next message of `rx`, unless the read side ends the queue first.
  /// When the queue is empty the writer flushes before it waits, so what it
  /// wrote does not sit in the stream's buffers until the next message.
  async fn next(&mut self, rx: &mut mpsc::UnboundedReceiver<OutMsg>, end: &mut EndWatch) -> Next {
    if rx.is_empty() {
      match self.flush(end).await {
        Step::Written => {}
        Step::Stopped => return Next::Stop,
        Step::Failed(e) => return Next::Failed(e),
      }
    }
    match guarded(rx.recv(), end).await {
      Guarded::Done(Some(msg)) => Next::Msg(msg),
      Guarded::Done(None) | Guarded::Abort => Next::Stop,
      Guarded::Fail(code, done) => {
        self.fail_close(code, done).await;
        Next::Stop
      }
    }
  }
}

/// What a writer's wait for its next message came to.
pub(crate) enum Next {
  Msg(OutMsg),
  /// The queue ended or the read side ended it: the writer stops.
  Stop,
  /// The flush before the wait failed.
  Failed(WebSocketError),
}

// ---- Reading whole messages --------------------------------------------------

/// One message or control frame from the peer, whole.
pub(crate) enum Incoming {
  Text(String),
  Binary(Vec<u8>),
  Pong(Vec<u8>),
  /// The peer's close frame (already echoed): its payload.
  Close(Vec<u8>),
}

/// Why reading stopped. `code` is the close code of a peer that broke the
/// protocol (the connection is failed with it); `quiet` for a connection
/// that just ended (EOF, a closed writer), which is not worth a warning.
#[derive(Debug)]
pub(crate) struct ReadError {
  pub(crate) message: String,
  pub(crate) code: Option<u16>,
  pub(crate) quiet: bool,
}

impl ReadError {
  fn failed(code: u16, what: &str) -> ReadError {
    ReadError { message: what.to_string(), code: Some(code), quiet: false }
  }

  fn ended(message: String, quiet: bool) -> ReadError {
    ReadError { message, code: None, quiet }
  }
}

/// The message a failed connection reports: what the peer did, the close
/// code, and whether the close frame went out.
fn failure_message(what: &str, code: u16, sent: bool) -> String {
  format!("{what} (close code {code} {})", if sent { "sent" } else { "not sent" })
}

/// Reads whole messages off a read half: the frames of a fragmented message
/// are collected into one buffer, bounded by `max_bytes` (checked before the
/// buffer grows), and a text message is checked for UTF-8 once complete.
/// Control frames between fragments come out on their own; the pings are
/// answered and the close echoed through `Obligated`. A data frame inside a
/// fragmented message, a continuation with none, a frame masked the wrong
/// way (RFC 6455 5.1) and a control frame over `MAX_CONTROL_PAYLOAD` are
/// protocol errors.
pub(crate) struct MessageReader<S> {
  read: WebSocketRead<MaskWatch<S>>,
  /// Set by the `MaskWatch` under `read` for a frame masked the wrong way.
  mask_fault: Rc<Cell<bool>>,
  /// Whether the peer must mask (this is the server side).
  peer_masks: bool,
  /// The largest message taken in; one of exactly this size passes.
  max_bytes: usize,
  /// The opcode and the bytes so far of a fragmented message.
  partial: Option<(OpCode, Vec<u8>)>,
  /// When the writer last wrote, and that it wrote the close frame: what a
  /// closing socket's `CloseClock` reads.
  progress: Rc<Cell<tokio::time::Instant>>,
  close_sent: Rc<Notify>,
  /// When the transport beneath took bytes: under TLS, what the writer's
  /// flushes write.
  wire: Option<WireProgress>,
}

/// The halves of a socket over the upgraded byte stream's `read` and `write`
/// halves, in `role`: the read one taking messages of at most `max_bytes`.
/// `wire` is the progress of the transport beneath, when it is counted.
pub(crate) fn halves<R, W>(
  read: R,
  write: W,
  role: Role,
  max_bytes: usize,
  wire: Option<WireProgress>,
) -> (MessageReader<R>, FrameWriter<W>)
where
  R: AsyncRead + Unpin,
  W: AsyncWrite + Unpin,
{
  let mask_fault = Rc::new(Cell::new(false));
  let peer_masks = role == Role::Server;
  let progress = Rc::new(Cell::new(tokio::time::Instant::now()));
  let close_sent = Rc::new(Notify::new());
  let (mut read, ws) = fastwebsockets::after_handshake_split(
    MaskWatch::new(read, peer_masks, mask_fault.clone()),
    ProgressWrite { inner: write, progress: progress.clone() },
    role,
  );
  // fastwebsockets refuses a frame of `max_message_size` bytes or more.
  read.set_max_message_size(max_bytes.saturating_add(1));
  let reader = MessageReader {
    read,
    mask_fault,
    peer_masks,
    max_bytes,
    partial: None,
    progress,
    close_sent: close_sent.clone(),
    wire: wire.clone(),
  };
  (reader, FrameWriter { ws, close_sent, unflushed: false, wire })
}

impl<S: AsyncRead + Unpin> MessageReader<S> {
  fn too_big(&self) -> ReadError {
    ReadError::failed(MESSAGE_TOO_BIG, &format!("a message larger than {} bytes", self.max_bytes))
  }

  fn protocol_error(what: &str) -> ReadError {
    ReadError::failed(PROTOCOL_ERROR, what)
  }

  /// The protocol error of a frame masked the wrong way, once one came
  /// (`fault`); `peer_masks` on the server side.
  fn mask_error(fault: &Cell<bool>, peer_masks: bool) -> Option<ReadError> {
    if !fault.get() {
      return None;
    }
    Some(Self::protocol_error(match peer_masks {
      true => "a frame from the client without a mask",
      false => "a masked frame from the server",
    }))
  }

  fn read_error(&self, error: WebSocketError) -> ReadError {
    match error {
      WebSocketError::ConnectionClosed | WebSocketError::UnexpectedEOF => ReadError::ended(error.to_string(), true),
      WebSocketError::FrameTooLarge => self.too_big(),
      WebSocketError::InvalidUTF8 => ReadError::failed(INVALID_PAYLOAD, "text that is not UTF-8"),
      WebSocketError::IoError(_) | WebSocketError::SendError(_) => ReadError::ended(error.to_string(), false),
      other => Self::protocol_error(&other.to_string()),
    }
  }

  /// The close timeline of this socket, for its read loop: the peer gets
  /// `answer_grace` to answer the close frame.
  fn close_clock(&self, answer_grace: Duration) -> CloseClock {
    CloseClock {
      progress: self.progress.clone(),
      wire: self.wire.clone(),
      close_sent: self.close_sent.clone(),
      phase: ClosePhase::Open,
      timer: Box::pin(tokio::time::sleep(CLOSE_GRACE)),
      answer_grace,
      stop_deadline: None,
    }
  }

  /// The next whole message or control frame.
  pub(crate) async fn next(&mut self, out: &Obligated<'_>) -> Result<Incoming, ReadError> {
    let mut send = |frame: Frame<'_>| std::future::ready(out.send(frame));
    loop {
      let read = self.read.read_frame(&mut send).await;
      // The mask watch saw the header before fastwebsockets parsed it.
      if let Some(error) = Self::mask_error(&self.mask_fault, self.peer_masks) {
        return Err(error);
      }
      let frame = match read {
        Ok(frame) => frame,
        Err(error) => return Err(self.read_error(error)),
      };
      let (fin, opcode) = (frame.fin, frame.opcode);
      let payload: Vec<u8> = frame.payload.into();
      match opcode {
        OpCode::Pong | OpCode::Close if payload.len() > MAX_CONTROL_PAYLOAD => {
          return Err(Self::protocol_error(&format!("a control frame larger than {MAX_CONTROL_PAYLOAD} bytes")));
        }
        OpCode::Pong => return Ok(Incoming::Pong(payload)),
        OpCode::Close => return Ok(Incoming::Close(payload)),
        // Answered by the read half (auto-pong).
        OpCode::Ping => {}
        OpCode::Text | OpCode::Binary if self.partial.is_some() => {
          return Err(Self::protocol_error("a new message inside a fragmented one"));
        }
        OpCode::Text | OpCode::Binary if fin => return Self::whole(opcode, payload),
        OpCode::Text | OpCode::Binary => self.partial = Some((opcode, payload)),
        OpCode::Continuation => {
          let max_bytes = self.max_bytes;
          let Some((_, buffer)) = self.partial.as_mut() else {
            return Err(Self::protocol_error("a continuation frame with no message to continue"));
          };
          if buffer.len().saturating_add(payload.len()) > max_bytes {
            self.partial = None;
            return Err(self.too_big());
          }
          buffer.extend_from_slice(&payload);
          if fin {
            let (opcode, bytes) = self.partial.take().expect("a fragmented message is being collected");
            return Self::whole(opcode, bytes);
          }
        }
      }
    }
  }

  /// A complete message: a text one must be UTF-8.
  fn whole(opcode: OpCode, bytes: Vec<u8>) -> Result<Incoming, ReadError> {
    match opcode {
      OpCode::Text => String::from_utf8(bytes)
        .map(Incoming::Text)
        .map_err(|_| ReadError::failed(INVALID_PAYLOAD, "text that is not UTF-8")),
      _ => Ok(Incoming::Binary(bytes)),
    }
  }
}

// ---- The close timeline ------------------------------------------------------

enum ClosePhase {
  Open,
  /// close() was called: the writer flushes what was queued before it.
  Flushing,
  /// The close frame went out: the peer's close is awaited.
  Sent,
}

/// The timeline of a closing socket, run by its read loop. After `close()`
/// the writer flushes what was queued before it, then the close frame, for
/// as long as it makes progress: the socket is dropped only after
/// `CLOSE_GRACE` with no byte written, by the writer or (under TLS) by the
/// transport beneath it (a peer that stopped reading). Once the
/// close frame went out, the peer gets the answer grace (`CLOSE_ANSWER_GRACE`
/// by default) to answer it. A stopping server bounds the whole close: the
/// queue and the close frame get `STOP_FLUSH_MAX` in all, the answer
/// `CLOSE_GRACE`.
pub(crate) struct CloseClock {
  progress: Rc<Cell<tokio::time::Instant>>,
  /// The transport's progress beneath the writer, when it is counted.
  wire: Option<WireProgress>,
  close_sent: Rc<Notify>,
  phase: ClosePhase,
  timer: std::pin::Pin<Box<tokio::time::Sleep>>,
  /// How long the peer gets to answer the close frame once it went out.
  answer_grace: Duration,
  /// When a stopping server gives up on writing the queue and the close
  /// frame.
  stop_deadline: Option<tokio::time::Instant>,
}

impl CloseClock {
  /// close() was called: the stall window starts now.
  fn start(&mut self) {
    if !matches!(self.phase, ClosePhase::Open) {
      return;
    }
    // The stall timer reads the transport's progress from here on: a finer
    // grain of writes (`wire::WRITE_MAX_BYTES_CLOSING`).
    if let Some(wire) = &self.wire {
      wire.arm_close();
    }
    let now = tokio::time::Instant::now();
    self.phase = ClosePhase::Flushing;
    self.progress.set(now);
    self.timer.as_mut().reset(now + CLOSE_GRACE);
  }

  /// The server is stopping: the close starts if it had not, and is bounded
  /// from now on, `STOP_FLUSH_MAX` for the queue and the close frame and
  /// `CLOSE_GRACE` for the answer.
  fn stop(&mut self) {
    self.start();
    let now = tokio::time::Instant::now();
    self.stop_deadline = Some(now + STOP_FLUSH_MAX);
    self.answer_grace = CLOSE_GRACE;
    let bound = match self.phase {
      ClosePhase::Sent => now + CLOSE_GRACE,
      _ => now + STOP_FLUSH_MAX,
    };
    if bound < self.timer.deadline() {
      self.timer.as_mut().reset(bound);
    }
  }

  fn closing(&self) -> bool {
    !matches!(self.phase, ClosePhase::Open)
  }

  /// Resolves when the closing socket should be dropped, with why; pending
  /// while it is open. Cancel-safe.
  async fn expired(&mut self) -> &'static str {
    loop {
      match self.phase {
        ClosePhase::Open => std::future::pending::<()>().await,
        ClosePhase::Flushing => tokio::select! {
          _ = self.close_sent.notified() => {
            self.phase = ClosePhase::Sent;
            self.timer.as_mut().reset(tokio::time::Instant::now() + self.answer_grace);
          }
          _ = self.timer.as_mut() => {
            let now = tokio::time::Instant::now();
            if self.stop_deadline.is_some_and(|stop| now >= stop) {
              return "the server stopped before the close frame went out";
            }
            let last = self.wire.as_ref().map_or(self.progress.get(), |wire| wire.last().max(self.progress.get()));
            let stalled = last + CLOSE_GRACE;
            if now >= stalled {
              return "the peer stopped reading before the close frame went out";
            }
            self.timer.as_mut().reset(self.stop_deadline.map_or(stalled, |stop| stop.min(stalled)));
          }
        },
        ClosePhase::Sent => {
          self.timer.as_mut().await;
          return "the peer did not answer the close frame";
        }
      }
    }
  }
}

// ---- Socket halves ---------------------------------------------------------

/// The upgraded connection both sides run on: hyper's post-101 stream, on
/// the server (`PendingSocket::accept`) and the client (`run_client`) alike.
/// Its transport's progress is counted beneath it (`WireProgress`).
type Io = TokioIo<Upgraded>;

/// The read half of an upgraded socket, reading whole messages: what
/// `run_reader` drives. It holds the server connection it was, when it came
/// from one, so the server counts the socket as open until both halves end.
pub struct SocketRead(MessageReader<ReadHalf<Io>>, Option<ConnHold>);

/// The write half of an upgraded socket: what `run_writer` drives. Holds the
/// server connection as `SocketRead` does.
pub struct SocketWrite(FrameWriter<WriteHalf<Io>>, Option<ConnHold>);

/// The halves of `ws` in `role`, the read one taking messages of at most
/// `message_max_bytes`; `wire` is its transport's progress, `hold` the
/// server connection it was.
fn split_socket(
  ws: WebSocket<Io>,
  role: Role,
  message_max_bytes: usize,
  wire: WireProgress,
  hold: Option<ConnHold>,
) -> (SocketRead, SocketWrite) {
  // Nothing was read yet: the upgraded stream holds every byte after the 101.
  let (read, write) = tokio::io::split(ws.into_inner());
  let (reader, writer) = halves(read, write, role, message_max_bytes, Some(wire));
  (SocketRead(reader, hold.clone()), SocketWrite(writer, hold))
}

// ---- Server upgrade --------------------------------------------------------

/// An accepted upgrade: the 101 reply the server sends once the handler
/// returns, and the socket that materializes when hyper releases the
/// connection to it.
pub struct Handshake {
  reply: Reply,
  socket: PendingSocket,
}

impl Handshake {
  pub fn into_parts(self) -> (Reply, PendingSocket) {
    (self.reply, self.socket)
  }
}

/// The socket of an accepted upgrade, ready once hyper hands over the
/// connection (after the 101 went out); it holds the server connection.
pub struct PendingSocket(UpgradeFut, WireProgress, Option<ConnHold>);

impl PendingSocket {
  /// The socket's halves once the connection is handed over; the read half
  /// takes messages of at most `message_max_bytes` (`MESSAGE_MAX_BYTES` by
  /// default).
  pub async fn accept(self, message_max_bytes: usize) -> Result<(SocketRead, SocketWrite), String> {
    let ws = self.0.await.map_err(|e| e.to_string())?;
    Ok(split_socket(ws, Role::Server, message_max_bytes, self.1, self.2))
  }
}

/// Validate a websocket upgrade and produce the 101 reply plus the pending
/// socket. The incoming request was already split into parts by the server
/// core, so a minimal one is rebuilt from the extracted `headers`
/// (fastwebsockets validates `Sec-WebSocket-Key`/`-Version` from it) with
/// the upgrade `handle` re-attached where hyper looks for it. `extra_headers`
/// (from `upgrade(req, { headers })`) are appended to the 101; an invalid one
/// fails the upgrade rather than silently dropping it.
pub fn accept_upgrade(
  headers: &[(String, String)],
  handle: UpgradeHandle,
  extra_headers: &[(String, String)],
) -> Result<Handshake, String> {
  let mut builder = HyperRequest::builder();
  for (k, v) in headers {
    let name = crate::http::header_name(k).map_err(|e| format!("invalid headers: {e}"))?;
    let value = crate::http::header_value_bytes(v).map_err(|e| format!("invalid headers: {k}: {e}"))?;
    builder = builder.header(name, value);
  }
  let mut req = builder.body(()).map_err(|e| format!("invalid headers: {e}"))?;
  if !is_upgrade_request(&req) {
    return Err("not a websocket upgrade request".to_string());
  }
  let (upgrade_handle, wire, hold) = handle.into_inner();
  req.extensions_mut().insert(upgrade_handle);
  let (response, socket) = upgrade(&mut req).map_err(|e| e.to_string())?;
  let mut response = response.map(BodyExt::boxed);
  for (k, v) in extra_headers {
    let name = crate::http::header_name(k).map_err(|e| format!("invalid header name {k}: {e}"))?;
    let value = crate::http::header_value_bytes(v).map_err(|e| format!("invalid header value for {k}: {e}"))?;
    response.headers_mut().append(name, value);
  }
  Ok(Handshake { reply: Reply::from_hyper(response), socket: PendingSocket(socket, wire, hold) })
}

// ---- Server sink and pub/sub -----------------------------------------------

/// The plain-Rust outgoing half of one server socket: the writer queue plus
/// its accounting and pub/sub membership. Shared (`Rc`) between the host's
/// handle, the reader and writer tasks, and the pub/sub topic registry, which
/// must hold sockets without host lifetimes.
///
/// Holding `topics` makes a `topics <-> sink` reference cycle while the socket
/// is subscribed to anything; `unsubscribe_all` (run when the socket closes)
/// breaks it by dropping the registry's `Rc<SocketSink>`, so the close path must
/// always reach it.
pub struct SocketSink {
  id: u64,
  tx: mpsc::UnboundedSender<OutMsg>,
  state: Cell<u8>,
  /// Total payload bytes queued for the writer but not yet written.
  queued: Cell<usize>,
  /// True once a send exceeded `limit`; cleared (and `drain` fired) when the
  /// writer empties the queue.
  backpressured: Cell<bool>,
  limit: usize,
  /// The most bytes queued: a send past it fails the connection
  /// (`SEND_BUFFER_MAX_BYTES` by default).
  send_buffer_max_bytes: usize,
  /// How long the peer may take to answer the close frame once it went out
  /// (`CLOSE_ANSWER_GRACE` by default).
  close_answer_grace: Duration,
  /// The pong owed to the peer, at most one.
  pong: PongSlot,
  /// Why this side failed the connection (a full queue); the read loop ends
  /// with it, woken through `failed`.
  failure: RefCell<Option<String>>,
  failed: Notify,
  /// Tells the writer how the read loop ended (`finish`).
  ended: RefCell<Option<oneshot::Sender<Ending>>>,
  /// The server's pub/sub registry, so the socket can (un)subscribe itself.
  topics: Topics,
  /// The topics this socket joined, so closing can unsubscribe them all.
  subscribed: RefCell<HashSet<String>>,
}

/// The writer task's end of a `SocketSink`'s queue, opaque to the host: it
/// only passes it on to `run_writer`.
pub struct SinkQueue {
  rx: mpsc::UnboundedReceiver<OutMsg>,
  ended: oneshot::Receiver<Ending>,
}

impl SocketSink {
  /// Build a sink and the queue its writer task drains: `limit` is the
  /// backpressure mark, `send_buffer_max_bytes` the hard cap of the queue,
  /// `close_answer_grace` the wait for the peer's close after this side's.
  pub fn new(
    topics: Topics,
    limit: usize,
    send_buffer_max_bytes: usize,
    close_answer_grace: Duration,
  ) -> (Rc<Self>, SinkQueue) {
    let id = topics.next_id();
    let (tx, rx) = mpsc::unbounded_channel();
    let (ended_tx, ended) = oneshot::channel();
    let sink = Rc::new(SocketSink {
      id,
      tx,
      state: Cell::new(OPEN),
      queued: Cell::new(0),
      backpressured: Cell::new(false),
      limit,
      send_buffer_max_bytes,
      close_answer_grace,
      pong: PongSlot::default(),
      failure: RefCell::new(None),
      failed: Notify::new(),
      ended: RefCell::new(Some(ended_tx)),
      topics,
      subscribed: RefCell::new(HashSet::new()),
    });
    (sink, SinkQueue { rx, ended })
  }

  pub fn state(&self) -> u8 {
    self.state.get()
  }

  pub fn is_open(&self) -> bool {
    self.state.get() == OPEN
  }

  /// Queue a frame for the writer, with Bun's send return values: -1 when the
  /// queue exceeds the backpressure limit (frame still queued; `drain` will fire
  /// once it empties), 0 when the socket is no longer open (dropped), otherwise
  /// the number of payload bytes queued. A frame that would take the queue past
  /// `send_buffer_max_bytes` is dropped and fails the connection (0).
  pub fn enqueue(&self, kind: Kind, payload: Vec<u8>) -> i32 {
    if self.state.get() != OPEN {
      return 0;
    }
    let len = payload.len();
    let queued = self.queued.get().saturating_add(len);
    if queued > self.send_buffer_max_bytes {
      self.fail_connection(format!(
        "the send queue is full: {queued} bytes queued, more than {}",
        self.send_buffer_max_bytes
      ));
      return 0;
    }
    if self.tx.send(OutMsg::Frame(kind.opcode(), payload)).is_err() {
      return 0;
    }
    self.queued.set(queued);
    if queued > self.limit {
      self.backpressured.set(true);
      return -1;
    }
    len as i32
  }

  /// Fail the connection from this side: no more sends, and the read loop
  /// drops the connection (close code 1006 to the host).
  fn fail_connection(&self, message: String) {
    self.state.set(CLOSING.max(self.state.get()));
    let mut failure = self.failure.borrow_mut();
    if failure.is_none() {
      *failure = Some(message);
      self.failed.notify_one();
    }
  }

  /// The read loop ended: end the writer's queue and tell the writer how.
  fn finish(&self, ending: Ending) {
    let _ = self.tx.send(OutMsg::End);
    if let Some(ended) = self.ended.borrow_mut().take() {
      let _ = ended.send(ending);
    }
  }

  /// Begin a graceful close: if not already closing, mark the socket CLOSING and
  /// queue a close frame. Returns true when this call initiated the close (the
  /// caller then arms its close-grace deadline), false if already closing.
  pub fn begin_close(&self, code: u16, reason: String) -> bool {
    if self.state.get() >= CLOSING {
      return false;
    }
    self.state.set(CLOSING);
    let _ = self.tx.send(OutMsg::Close(code, reason));
    true
  }

  /// Mark the socket CLOSING without queueing a frame (the writer's own close
  /// path, where the close frame is written directly). Never lowers the state.
  fn set_closing(&self) {
    self.state.set(CLOSING.max(self.state.get()));
  }

  /// Mark the socket fully CLOSED (the read loop ended).
  fn mark_closed(&self) {
    self.state.set(CLOSED);
  }

  /// Account for `len` bytes just written by the writer; `ok` is whether the
  /// write succeeded. Returns true when the queue has just emptied while
  /// backpressured and open, i.e. the `drain` callback should fire (which also
  /// clears the backpressured flag).
  fn on_written(&self, len: usize, ok: bool) -> bool {
    let left = self.queued.get().saturating_sub(len);
    self.queued.set(left);
    if ok && left == 0 && self.backpressured.get() && self.state.get() == OPEN {
      self.backpressured.set(false);
      true
    } else {
      false
    }
  }

  /// Join a topic so `publish(topic)` reaches this socket. No-op on a closing or
  /// closed socket. Takes `&Rc<Self>` because the registry holds the socket by
  /// `Rc` (without a host lifetime).
  pub fn subscribe(self: &Rc<Self>, topic: &str) {
    if !self.is_open() {
      return;
    }
    self.topics.subscribe(topic, self);
    self.subscribed.borrow_mut().insert(topic.to_string());
  }

  /// Leave a topic. Closing the socket unsubscribes everything automatically.
  pub fn unsubscribe(&self, topic: &str) {
    self.topics.unsubscribe(topic, self.id);
    self.subscribed.borrow_mut().remove(topic);
  }

  pub fn is_subscribed(&self, topic: &str) -> bool {
    self.subscribed.borrow().contains(topic)
  }

  /// Publish a message to every subscriber of `topic` except this socket.
  /// Returns the number of sockets the message was queued to.
  pub fn publish(&self, topic: &str, kind: Kind, payload: Vec<u8>) -> i32 {
    self.topics.publish(topic, kind, payload, Some(self.id))
  }

  /// Drop all topic subscriptions (the socket closed). Breaks the
  /// `topics <-> sink` cycle; see the struct doc.
  fn unsubscribe_all(&self) {
    for topic in self.subscribed.borrow_mut().drain() {
      self.topics.unsubscribe(&topic, self.id);
    }
  }
}

/// The per-server pub/sub registry: topic name -> subscribed sockets by id. All
/// access happens on the host's thread. Sockets are removed by `unsubscribe`
/// and automatically when they close; an entry is dropped with its last
/// subscriber.
#[derive(Clone, Default)]
pub struct Topics {
  inner: Rc<TopicsInner>,
}

#[derive(Default)]
struct TopicsInner {
  map: RefCell<HashMap<String, HashMap<u64, Rc<SocketSink>>>>,
  next_id: Cell<u64>,
}

impl Topics {
  fn next_id(&self) -> u64 {
    let id = self.inner.next_id.get();
    self.inner.next_id.set(id + 1);
    id
  }

  fn subscribe(&self, topic: &str, sink: &Rc<SocketSink>) {
    self.inner.map.borrow_mut().entry(topic.to_string()).or_default().insert(sink.id, sink.clone());
  }

  fn unsubscribe(&self, topic: &str, id: u64) {
    let mut map = self.inner.map.borrow_mut();
    if let Some(subs) = map.get_mut(topic) {
      subs.remove(&id);
      if subs.is_empty() {
        map.remove(topic);
      }
    }
  }

  pub fn subscriber_count(&self, topic: &str) -> usize {
    self.inner.map.borrow().get(topic).map_or(0, HashMap::len)
  }

  /// Publish a message to every subscriber of `topic`, except the `exclude`d
  /// socket (the publisher, for `ws.publish`). Returns the number of sockets
  /// the message was queued to; closed sockets are skipped.
  pub fn publish(&self, topic: &str, kind: Kind, payload: Vec<u8>, exclude: Option<u64>) -> i32 {
    let mut delivered = 0;
    if let Some(subs) = self.inner.map.borrow().get(topic) {
      for (id, sink) in subs {
        if Some(*id) == exclude {
          continue;
        }
        if sink.enqueue(kind, payload.clone()) != 0 {
          delivered += 1;
        }
      }
    }
    delivered
  }
}

/// Extract (code, reason) from a close frame payload: a big-endian u16 followed
/// by an optional UTF-8 reason. An empty payload means no status (1005).
pub fn parse_close(payload: &[u8]) -> (u16, String) {
  if payload.len() >= 2 {
    (u16::from_be_bytes([payload[0], payload[1]]), String::from_utf8_lossy(&payload[2..]).into_owned())
  } else {
    (NO_STATUS_RECEIVED, String::new())
  }
}

// ---- Server loops ----------------------------------------------------------

/// The host-bound half of a server websocket: the in-loop callbacks
/// (`message`/`pong`/`drain`/`close`) the read/write loops fire. A scripting host
/// forwards them to script functions; a pure-Rust host implements them with
/// closures. The `Handle` (the host's per-socket object, e.g. the script's
/// `ServerWebSocket`) is built by the host before the loops start, so its
/// construction is not part of this trait - the loops only pass it back.
pub trait WsDispatch {
  /// The per-socket handle the callbacks receive.
  type Handle;

  fn on_text(&self, handle: &Self::Handle, text: String);
  fn on_binary(&self, handle: &Self::Handle, bytes: Vec<u8>);
  fn on_pong(&self, handle: &Self::Handle, bytes: Vec<u8>);
  fn on_drain(&self, handle: &Self::Handle);
  fn on_close(&self, handle: &Self::Handle, code: u16, reason: String);
}

/// Drive the read half until the peer closes, errors, or the server drops
/// it. A closing server (`phase`) starts a 1001 close within the stop's
/// bounds; a server that drops its connections ends the socket at once, as
/// a dead peer does (1006 to the host). Owns the close timeline (`CloseClock`) and forwards the read half's
/// obligated sends (the pong owed, the close echo) to the writer; whole
/// messages go to `dispatch`. On exit it ends the writer: `Ending::Clean`
/// after the peer's close frame, `Ending::Fail` when the peer broke the
/// protocol (and waits to learn whether the close frame went out),
/// `Ending::Abort` otherwise. Then it drops topic subscriptions and fires
/// `on_close`. Engine-free: generic over `WsDispatch`.
pub async fn run_reader<D>(
  read_half: SocketRead,
  sink: Rc<SocketSink>,
  close_notify: Rc<Notify>,
  mut phase: watch::Receiver<Phase>,
  dispatch: &D,
  handle: &D::Handle,
  logger: &Logger,
) where
  D: WsDispatch,
{
  // The hold keeps the server connection counted until the loop ends.
  let SocketRead(mut reader, _hold) = read_half;
  let mut clock = reader.close_clock(sink.close_answer_grace);
  let obligated = Obligated { tx: &sink.tx, pong: &sink.pong };
  let mut seen = *phase.borrow_and_update();
  if seen >= Phase::Draining {
    let _ = sink.begin_close(GOING_AWAY, String::new());
    clock.stop();
  }

  // (code, reason) reported to the close callback.
  let mut close_info = (ABNORMAL_CLOSURE, String::new());
  let mut clean = false;
  let mut failure: Option<(u16, String)> = None;
  // The read future is pinned and kept alive across select iterations so
  // that an event branch (phase change, close, failure) never drops it
  // mid-frame: fastwebsockets' read_frame is not cancel-safe.
  'read: loop {
    let read = reader.next(&obligated);
    tokio::pin!(read);
    let incoming = loop {
      tokio::select! {
        result = &mut read => break result,
        // The server is closing: a socket that was already closing gets the
        // stop's bounds too. Past the server's drain bound it drops the socket.
        next = next_phase(&mut phase, seen), if seen < Phase::Dropping => {
          if seen < Phase::Draining {
            let _ = sink.begin_close(GOING_AWAY, String::new());
            clock.stop();
          }
          seen = next;
          if seen == Phase::Dropping {
            break 'read;
          }
        }
        // ws.close() was called from the host: the close timeline starts.
        _ = close_notify.notified(), if !clock.closing() => clock.start(),
        why = clock.expired() => {
          logger.warn(&format!("[flux] websocket close timed out ({why}); dropping connection"));
          break 'read;
        }
        // This side failed the connection (`SocketSink::enqueue`): drop it.
        _ = sink.failed.notified() => {
          if let Some(message) = sink.failure.borrow_mut().take() {
            logger.warn(&format!("[flux] websocket failed: {message}"));
          }
          break 'read;
        }
      }
    };
    match incoming {
      Ok(Incoming::Text(text)) => dispatch.on_text(handle, text),
      Ok(Incoming::Binary(bytes)) => dispatch.on_binary(handle, bytes),
      Ok(Incoming::Pong(bytes)) => dispatch.on_pong(handle, bytes),
      Ok(Incoming::Close(payload)) => {
        close_info = parse_close(&payload);
        clean = true;
        break;
      }
      Err(ReadError { message, code: Some(code), .. }) => {
        failure = Some((code, message));
        break;
      }
      Err(e) => {
        if !e.quiet {
          logger.warn(&format!("[flux] websocket read error: {}", e.message));
        }
        break;
      }
    }
  }

  sink.mark_closed();
  match failure {
    Some((code, what)) => {
      let (done, sent) = oneshot::channel();
      sink.finish(Ending::Fail(code, done));
      let sent = sent.await.unwrap_or(false);
      logger.warn(&format!("[flux] websocket read error: {}", failure_message(&what, code, sent)));
    }
    None => sink.finish(if clean { Ending::Clean } else { Ending::Abort }),
  }
  sink.unsubscribe_all();
  let (code, reason) = close_info;
  dispatch.on_close(handle, code, reason);
}

/// Drain the writer queue, writing frames to the socket (flushed when the
/// queue runs empty) and accounting the queued bytes, until the reader ends
/// the queue. Raced against the read
/// side (`EndWatch`): an abort stops it at once, a failure between frames
/// writes the failure's close frame. Fires `on_drain` when a backpressured
/// queue empties. Engine-free: generic over `WsDispatch`.
pub async fn run_writer<D>(
  write_half: SocketWrite,
  queue: SinkQueue,
  sink: Rc<SocketSink>,
  dispatch: &D,
  handle: &D::Handle,
  logger: &Logger,
) where
  D: WsDispatch,
{
  let SocketWrite(mut writer, _hold) = write_half;
  let SinkQueue { mut rx, ended } = queue;
  let mut end = EndWatch::new(ended);
  loop {
    let msg = match writer.next(&mut rx, &mut end).await {
      Next::Msg(msg) => msg,
      Next::Stop => return,
      Next::Failed(e) => return logger.warn(&format!("[flux] websocket write error: {e}")),
    };
    if sink.state() >= CLOSING {
      writer.arm_close();
    }
    let step = match msg {
      OutMsg::Frame(opcode, payload) => {
        let len = payload.len();
        let step = writer.write(Frame::new(true, opcode, None, payload.into()), &mut end).await;
        if sink.on_written(len, matches!(step, Step::Written)) {
          dispatch.on_drain(handle);
        }
        step
      }
      OutMsg::Pong => match sink.pong.take() {
        Some(payload) => writer.write(Frame::pong(payload.into()), &mut end).await,
        None => Step::Written,
      },
      // After a close frame nothing more may be sent.
      OutMsg::Echo(payload) => {
        sink.set_closing();
        let _ = writer.write_last(Frame::close_raw(payload.into()), &mut end).await;
        return;
      }
      OutMsg::Close(code, reason) => {
        sink.set_closing();
        let _ = writer.write_close(code, &reason, &mut end).await;
        return;
      }
      OutMsg::End => return,
      OutMsg::Message(..) | OutMsg::Blob(_) => Step::Written,
    };
    match step {
      Step::Written => {}
      Step::Stopped => return,
      Step::Failed(e) => {
        logger.warn(&format!("[flux] websocket write error: {e}"));
        return;
      }
    }
  }
}

// ---- Client ----------------------------------------------------------------

/// A parsed `ws://` or `wss://` target: what `run_client` dials.
pub struct WsTarget {
  pub host: String,
  pub port: u16,
  /// Path and query, always starting with `/`.
  pub path: String,
  /// A `wss://` target: the connection runs over TLS.
  pub tls: bool,
  /// The subprotocols to offer, in preference order (`check_protocols`
  /// vets them); empty offers none. `parse_ws_url` leaves it empty.
  pub protocols: Vec<String>,
}

/// The default ports of `ws://` and `wss://`.
const WS_PORT: u16 = 80;
const WSS_PORT: u16 = 443;

/// The one protocol a `wss://` connection offers by ALPN. A server that
/// picked `h2` would expect the upgrade as an RFC 8441 extended CONNECT,
/// which this client does not speak.
const WSS_ALPN: &[u8] = b"http/1.1";

/// The handshake header that offers subprotocols and carries the server's
/// pick (RFC 6455 4.1, 4.2.2).
const PROTOCOL_HEADER: &str = "Sec-WebSocket-Protocol";

/// The handshake header that carries the server's proof that it read the
/// client's key (RFC 6455 4.1, 4.2.2).
const ACCEPT_HEADER: &str = "Sec-WebSocket-Accept";

/// What RFC 6455 appends to the client's key before the server hashes it
/// (4.2.2, step 5.4).
const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The `Sec-WebSocket-Accept` a server answers `key` with (RFC 6455 4.2.2):
/// the base64 of the SHA-1 of the key and `ACCEPT_GUID`.
pub(crate) fn expected_accept(key: &str) -> String {
  base64(&crate::crypto::Hash::Sha1.digest(format!("{key}{ACCEPT_GUID}").as_bytes()))
}

/// The random bytes of a client's `Sec-WebSocket-Key` (RFC 6455 4.1).
const KEY_BYTES: usize = 16;

/// A new `Sec-WebSocket-Key`: `KEY_BYTES` from the OS random source, in
/// base64. `Err` when the source fails, which fails the connection.
pub(crate) fn client_key() -> Result<String, String> {
  let mut bytes = [0u8; KEY_BYTES];
  crate::random::fill(&mut bytes).map_err(|e| format!("the Sec-WebSocket-Key: {e}"))?;
  Ok(base64(&bytes))
}

/// The client's check of the server's `Sec-WebSocket-Accept` (RFC 6455 4.1,
/// the fourth check on the server's answer): one value, exactly
/// `expected_accept(key)`. A missing, repeated or other value fails the
/// connection.
fn check_accept(key: &str, headers: &hyper::HeaderMap) -> Result<(), String> {
  let values: Vec<&[u8]> = headers.get_all(ACCEPT_HEADER).iter().map(|v| v.as_bytes()).collect();
  match values.as_slice() {
    [] => Err(format!("the server's answer has no {ACCEPT_HEADER}")),
    [value] if *value == expected_accept(key).as_bytes() => Ok(()),
    [_] => Err(format!("the server's {ACCEPT_HEADER} does not match the key sent")),
    _ => Err(format!("the server's answer has more than one {ACCEPT_HEADER}")),
  }
}

/// `bytes` in base64 with padding (RFC 4648, 4, the standard alphabet):
/// the encoding of the handshake's key and accept values.
fn base64(bytes: &[u8]) -> String {
  use base64::Engine;
  base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Vet the subprotocols a client offers: each a non-empty token, none
/// twice (case-sensitive). `Err` is the message to surface.
pub fn check_protocols(protocols: &[String]) -> Result<(), String> {
  for (i, protocol) in protocols.iter().enumerate() {
    if protocol.is_empty() {
      return Err("a subprotocol must not be empty".to_string());
    }
    // A subprotocol name is a token, by the one rule (`forge::header`).
    if !crate::header::is_token(protocol) {
      return Err(format!("invalid subprotocol: {protocol}"));
    }
    if protocols[..i].contains(protocol) {
      return Err(format!("duplicate subprotocol: {protocol}"));
    }
  }
  Ok(())
}

/// The subprotocol the handshake agreed on, from the server's answer: `""`
/// when it picked none, the pick when it is one of the `offered`. Anything
/// else (a pick not offered, several picks) fails the connection.
fn agreed_protocol(offered: &[String], headers: &hyper::HeaderMap) -> Result<String, String> {
  let picks: Vec<String> =
    headers.get_all(PROTOCOL_HEADER).iter().map(|v| String::from_utf8_lossy(v.as_bytes()).trim().to_string()).collect();
  match picks.as_slice() {
    [] => Ok(String::new()),
    [pick] if offered.contains(pick) => Ok(pick.clone()),
    [_] => Err(format!("the server picked a subprotocol that was not offered: {}", picks.join(", "))),
    _ => Err(format!("the server picked more than one subprotocol: {}", picks.join(", "))),
  }
}

/// Parse the URL of a client socket as the WebSockets Standard's constructor
/// does: the URL parser of `forge::url` (no base URL: a relative one fails),
/// `http:` and `https:` mapped to `ws:` and `wss:`, any other scheme and a
/// fragment (an empty one too) refused. Returns the target to dial and the
/// URL's record (its `href` is what the socket's `url` reads back, its
/// `origin` what a message names). `Err` is the message of the one failure
/// kind, the caller's "SyntaxError". Credentials in the URL are not sent.
pub fn parse_ws_url(url: &str) -> Result<(WsTarget, UrlRecord), String> {
  let Some(mut record) = crate::url::parse(url, None) else {
    return Err(format!("invalid URL: {url}"));
  };
  let mapped = match record.protocol.as_str() {
    "ws:" | "wss:" => None,
    "http:" => Some("ws"),
    "https:" => Some("wss"),
    other => return Err(format!("the URL's scheme must be ws, wss, http or https, not {other}")),
  };
  if let Some(scheme) = mapped {
    // http to ws keeps a special scheme special: the setter takes it.
    record = crate::url::set(&record.href, Component::Protocol, scheme)
      .ok_or_else(|| format!("invalid URL after the scheme change: {url}"))?;
  }
  // The serialization has a `#` exactly when the fragment is not null: a
  // `#` anywhere else is percent-encoded. `hash` is "" for an empty one.
  if record.href.contains('#') {
    return Err(format!("a WebSocket URL must not have a fragment: {url}"));
  }
  let tls = record.protocol == "wss:";
  // A bracketed IPv6 host loses its brackets for the dial.
  let host = record.hostname.trim_start_matches('[').trim_end_matches(']').to_string();
  if host.is_empty() {
    return Err(format!("the URL has no host: {url}"));
  }
  let port = match record.port.as_str() {
    "" if tls => WSS_PORT,
    "" => WS_PORT,
    port => port.parse::<u16>().map_err(|_| format!("invalid port in the URL: {url}"))?,
  };
  // The resource name: the path, and the query when it is not null (an
  // empty one keeps its `?`, which `search` drops).
  let mut path = format!("{}{}", record.pathname, record.search);
  if record.search.is_empty() && record.href.ends_with('?') {
    path.push('?');
  }
  Ok((WsTarget { host, port, path, tls, protocols: Vec::new() }, record))
}

/// Why `ClientSocket::close` refused its arguments; the WebSockets Standard
/// names an exception for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseError {
  /// The code is neither 1000 nor in 3000..=4999: "InvalidAccessError".
  Code,
  /// The reason is longer than 123 bytes of UTF-8: "SyntaxError".
  Reason,
}

impl std::fmt::Display for CloseError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      CloseError::Code => write!(
        f,
        "the close code must be {NORMAL_CLOSURE} or in the range {}-{}",
        APP_CLOSE_CODES.start(),
        APP_CLOSE_CODES.end()
      ),
      CloseError::Reason => write!(f, "the close reason must be {MAX_CLOSE_REASON} bytes or fewer"),
    }
  }
}

impl std::error::Error for CloseError {}

/// State shared between the host's client handle, `run_client` and the
/// `ClientWriter`: the readyState, the agreed subprotocol, the writer queue
/// (present once the handshake completes) and the bytes queued in it, and
/// the close and failure signals.
/// The bounds of one client socket. The defaults are the named constants;
/// each is a field so that a host can take it as an option.
#[derive(Clone, Copy, Debug)]
pub struct ClientLimits {
  /// The largest message taken in, and the largest `Blob` sent.
  pub message_max_bytes: usize,
  /// The most bytes queued and not yet written (`bufferedAmount`).
  pub send_buffer_max_bytes: usize,
  /// How long the connect, the TLS handshake and the upgrade may take.
  pub connect_timeout: Duration,
  /// How long the peer may take to answer the close frame once it went out.
  pub close_answer_grace: Duration,
}

impl Default for ClientLimits {
  fn default() -> ClientLimits {
    ClientLimits {
      message_max_bytes: MESSAGE_MAX_BYTES,
      send_buffer_max_bytes: SEND_BUFFER_MAX_BYTES,
      connect_timeout: CONNECT_TIMEOUT,
      close_answer_grace: CLOSE_ANSWER_GRACE,
    }
  }
}

pub struct ClientSocket {
  limits: ClientLimits,
  state: Cell<u8>,
  /// The subprotocol the server picked; `""` until open and for none.
  protocol: RefCell<String>,
  tx: RefCell<Option<mpsc::UnboundedSender<OutMsg>>>,
  /// The standard's `bufferedAmount`: the bytes of the messages sent and not
  /// yet written. A send after the close started counts and is dropped, as
  /// the standard says, so it never comes down again.
  buffered: Cell<usize>,
  /// Wakes the connection task when `close()` starts a close: during CONNECTING
  /// it aborts the attempt, after that it arms the close-grace deadline
  /// (`notify_one` stores a permit, so no race with a task not yet waiting).
  closing: Notify,
  /// Why the connection is failed from this side (a full send buffer, a
  /// `Blob` too large or unreadable): the connection task ends with it as
  /// the error. Woken through `failed`.
  failure: RefCell<Option<String>>,
  failed: Notify,
  /// The pong owed to the peer, at most one.
  pong: PongSlot,
}

impl ClientSocket {
  pub fn new(limits: ClientLimits) -> Rc<ClientSocket> {
    Rc::new(ClientSocket {
      limits,
      state: Cell::new(CONNECTING),
      protocol: RefCell::new(String::new()),
      tx: RefCell::new(None),
      buffered: Cell::new(0),
      closing: Notify::new(),
      failure: RefCell::new(None),
      failed: Notify::new(),
      pong: PongSlot::default(),
    })
  }

  /// The standard's `bufferedAmount`: bytes sent and not yet written.
  pub fn buffered_amount(&self) -> usize {
    self.buffered.get()
  }

  pub fn state(&self) -> u8 {
    self.state.get()
  }

  /// The subprotocol the server picked: `""` until the socket opens, and
  /// when it picked none.
  pub fn protocol(&self) -> String {
    self.protocol.borrow().clone()
  }

  /// Fail a socket that never opened: mark it CLOSED and report `error`
  /// with `message`, then an unclean 1006 `close`. The path of a failed
  /// connect, and of a host that cannot start one.
  pub fn fail<D: ClientDispatch>(&self, dispatch: &D, message: String) {
    self.state.set(CLOSED);
    dispatch.on_error(message);
    dispatch.on_close(ABNORMAL_CLOSURE, String::new(), false);
  }

  /// Queue a message (`Kind::Text` or `Kind::Binary`). Only an OPEN socket
  /// sends; after the close started the message is dropped and its bytes
  /// still count in `buffered_amount`, as the standard says. A send while
  /// CONNECTING is dropped uncounted (the host throws before it).
  pub fn send(&self, kind: Kind, payload: Vec<u8>) {
    self.queue(payload.len(), || OutMsg::Message(kind.opcode(), payload));
  }

  /// Queue `blob` as one binary message, in order with the other sends: the
  /// writer reads it when its turn comes. Counted like `send`. A blob larger
  /// than the message cap (`ClientLimits::message_max_bytes`) fails the
  /// connection; one of exactly the cap is sent.
  pub fn send_blob(&self, blob: Blob) {
    let size = usize::try_from(blob.size()).unwrap_or(usize::MAX);
    let max = self.limits.message_max_bytes;
    if size > max && self.state.get() == OPEN {
      self.buffered.set(self.buffered.get().saturating_add(size));
      self.fail_connection(format!("a Blob of {size} bytes is larger than the message cap of {max} bytes"));
      return;
    }
    self.queue(size, || OutMsg::Blob(blob));
  }

  /// Count `len` bytes and queue the message `make` builds when the socket is
  /// open. A queue past `ClientLimits::send_buffer_max_bytes` fails the
  /// connection.
  fn queue(&self, len: usize, make: impl FnOnce() -> OutMsg) {
    let state = self.state.get();
    if state == CONNECTING {
      return;
    }
    let buffered = self.buffered.get().saturating_add(len);
    self.buffered.set(buffered);
    if state != OPEN {
      return;
    }
    let max = self.limits.send_buffer_max_bytes;
    if buffered > max {
      self.fail_connection(format!("the send buffer is full: {buffered} bytes queued, more than {max}"));
      return;
    }
    if let Some(tx) = &*self.tx.borrow() {
      let _ = tx.send(make());
    }
  }

  /// `len` bytes of a message were written: they leave `buffered_amount`.
  fn written(&self, len: usize) {
    self.buffered.set(self.buffered.get().saturating_sub(len));
  }

  /// Fail the connection from this side (RFC 6455 7.1.7): no more sends, and
  /// the connection task drops the connection and reports `message` as the
  /// error, then an unclean 1006 close. No-op on a socket that is not open
  /// or closing.
  fn fail_connection(&self, message: String) {
    if !matches!(self.state.get(), OPEN | CLOSING) {
      return;
    }
    self.state.set(CLOSING);
    let mut failure = self.failure.borrow_mut();
    if failure.is_none() {
      *failure = Some(message);
      self.failed.notify_one();
    }
  }

  /// Start the closing handshake (default code 1000). During CONNECTING this
  /// fails the attempt (`error`, then an unclean 1006 close); on a
  /// closing or closed socket it is a no-op. `Err` for a code or a reason the
  /// standard refuses, checked in every state.
  pub fn close(&self, code: Option<u16>, reason: Option<String>) -> Result<(), CloseError> {
    if let Some(c) = code {
      if c != NORMAL_CLOSURE && !APP_CLOSE_CODES.contains(&c) {
        return Err(CloseError::Code);
      }
    }
    let reason = reason.unwrap_or_default();
    if reason.len() > MAX_CLOSE_REASON {
      return Err(CloseError::Reason);
    }
    let state = self.state.get();
    if state >= CLOSING {
      return Ok(());
    }
    self.state.set(CLOSING);
    if state == OPEN {
      if let Some(tx) = &*self.tx.borrow() {
        let _ = tx.send(OutMsg::Close(code.unwrap_or(NORMAL_CLOSURE), reason));
      }
    }
    self.closing.notify_one();
    Ok(())
  }
}

/// The host-bound half of a client socket: the web-standard events, in the
/// order the standard prescribes (`error` before `close` on a failure).
pub trait ClientDispatch {
  fn on_open(&self);
  fn on_text(&self, text: String);
  fn on_binary(&self, bytes: Vec<u8>);
  fn on_error(&self, message: String);
  fn on_close(&self, code: u16, reason: String, was_clean: bool);
}

/// The client's writer task, handed to the host by `run_client` once the
/// handshake completes (spawning is host-specific). The client's mirror of
/// the server's `run_writer`: it lowers the socket's `bufferedAmount` as
/// messages are written, and has no drain callback.
pub struct ClientWriter {
  ws: SocketWrite,
  rx: mpsc::UnboundedReceiver<OutMsg>,
  socket: Rc<ClientSocket>,
  /// How the connection task ended: the writer stops with it (`EndWatch`).
  ended: oneshot::Receiver<Ending>,
}

impl ClientWriter {
  /// Drain the queue onto the socket, in order (flushed when it runs
  /// empty): a `Blob` is read when its turn comes, and the messages after it
  /// wait. After `close()` the queue
  /// is flushed, then the close frame goes out. Raced against the
  /// connection task (`EndWatch`): an abort stops it at once, a failure
  /// between frames writes the failure's close frame. A `Blob` that cannot
  /// be read fails the connection.
  pub async fn run(self, logger: &Logger) {
    let ClientWriter { ws, mut rx, socket, ended } = self;
    let mut writer = ws.0;
    let mut end = EndWatch::new(ended);
    loop {
      let msg = match writer.next(&mut rx, &mut end).await {
        Next::Msg(msg) => msg,
        Next::Stop => return,
        Next::Failed(e) => return logger.warn(&format!("[flux] websocket write error: {e}")),
      };
      if socket.state() >= CLOSING {
        writer.arm_close();
      }
      let step = match msg {
        OutMsg::Message(opcode, payload) => {
          let len = payload.len();
          let step = writer.write(Frame::new(true, opcode, None, payload.into()), &mut end).await;
          if matches!(step, Step::Written) {
            socket.written(len);
          }
          step
        }
        OutMsg::Blob(blob) => match guarded(blob.read(), &mut end).await {
          Guarded::Done(Ok(bytes)) => {
            let len = bytes.len();
            let step = writer.write(Frame::new(true, OpCode::Binary, None, bytes.into()), &mut end).await;
            if matches!(step, Step::Written) {
              socket.written(len);
            }
            step
          }
          Guarded::Done(Err(e)) => {
            socket.fail_connection(format!("could not read a Blob to send: {e}"));
            Step::Stopped
          }
          Guarded::Abort => Step::Stopped,
          Guarded::Fail(code, done) => return writer.fail_close(code, done).await,
        },
        OutMsg::Pong => match socket.pong.take() {
          Some(payload) => writer.write(Frame::pong(payload.into()), &mut end).await,
          None => Step::Written,
        },
        // After a close frame nothing more may be sent.
        OutMsg::Echo(payload) => {
          let _ = writer.write_last(Frame::close_raw(payload.into()), &mut end).await;
          return;
        }
        OutMsg::Close(code, reason) => {
          let _ = writer.write_close(code, &reason, &mut end).await;
          return;
        }
        OutMsg::End => return,
        OutMsg::Frame(..) => Step::Written,
      };
      match step {
        Step::Written => {}
        Step::Stopped => return,
        Step::Failed(e) => {
          logger.warn(&format!("[flux] websocket write error: {e}"));
          return;
        }
      }
    }
  }
}

/// Ties hyper's client connection task to the tokio runtime (the future is
/// Send, so this works on both current-thread and multi-thread runtimes).
struct SpawnExecutor;

impl<Fut> hyper::rt::Executor<Fut> for SpawnExecutor
where
  Fut: Future + Send + 'static,
  Fut::Output: Send + 'static,
{
  fn execute(&self, fut: Fut) {
    tokio::task::spawn(fut);
  }
}

/// Connect, handshake, then drive the socket until it closes: the client-side
/// mirror of the server's `run_reader`. `socket` carries the state the host's
/// handle reads and writes; `spawn_writer` receives the writer task once the
/// socket is OPEN. Events go to `dispatch`; a failed connect (or TLS
/// handshake, or a server answer whose `Sec-WebSocket-Accept` does not
/// prove it read the key) reports `error` then an unclean `close`. `tls`
/// is the config a `wss://` target connects with (its ALPN is set here, to
/// `http/1.1` only); a `ws://` target ignores it. The target's `protocols`
/// are offered, and the server's pick becomes `ClientSocket::protocol`.
pub async fn run_client<D, S>(
  socket: Rc<ClientSocket>,
  target: WsTarget,
  tls: Option<Arc<crate::tls::ClientConfig>>,
  dispatch: &D,
  spawn_writer: S,
  logger: &Logger,
) where
  D: ClientDispatch,
  S: FnOnce(ClientWriter),
{
  let WsTarget { host, port, path, tls: secure, protocols } = target;
  let limits = socket.limits;
  // IPv6 hosts get their brackets back for the Host header.
  let authority = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
  // The bytes the connection (TLS, under wss) hands the socket count as its
  // progress.
  let wire = WireProgress::new();
  let stream_wire = wire.clone();
  let connect = async {
    let key = client_key()?;
    let stream = TcpStream::connect((host.as_str(), port)).await.map_err(|e| e.to_string())?;
    let stream = ProgressIo::new(stream, stream_wire.clone());
    let mut builder = HyperRequest::builder()
      .method("GET")
      .uri(&path)
      .header(HOST, &authority)
      .header(UPGRADE, "websocket")
      .header(CONNECTION, "upgrade")
      .header("Sec-WebSocket-Key", key.as_str())
      .header("Sec-WebSocket-Version", "13");
    if !protocols.is_empty() {
      builder = builder.header(PROTOCOL_HEADER, protocols.join(", "));
    }
    let req = builder.body(Empty::<bytes::Bytes>::new()).map_err(|e| e.to_string())?;
    let handshake = if secure {
      let Some(tls) = tls else {
        return Err("wss:// needs a TLS config".to_string());
      };
      let mut config = (*tls).clone();
      config.alpn_protocols = vec![WSS_ALPN.to_vec()];
      let name = crate::tls::server_name(&host)?;
      let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, stream)
        .await
        .map_err(|e| format!("TLS handshake: {}", crate::tls::handshake_error(&e)))?;
      handshake::client(&SpawnExecutor, req, stream).await
    } else {
      handshake::client(&SpawnExecutor, req, stream).await
    };
    let (ws, response) = handshake.map_err(|e| e.to_string())?;
    // A check that fails drops `ws` here, which closes the connection.
    check_accept(&key, response.headers())?;
    let protocol = agreed_protocol(&protocols, response.headers())?;
    Ok((ws, protocol))
  };
  // The connect, the TLS handshake and the upgrade together are bounded.
  let connect = async {
    match tokio::time::timeout(limits.connect_timeout, connect).await {
      Ok(res) => res,
      Err(_) => Err(format!("timed out after {:?}", limits.connect_timeout)),
    }
  };
  tokio::pin!(connect);

  let ws = tokio::select! {
    // close() wins a tie with a connect that completes in the same poll:
    // `open` never fires after close().
    biased;
    _ = socket.closing.notified() => {
      socket.fail(dispatch, "closed before the connection was made".to_string());
      return;
    }
    res = &mut connect => match res {
      Ok((ws, protocol)) => {
        *socket.protocol.borrow_mut() = protocol;
        ws
      }
      Err(e) => {
        logger.warn(&format!("[flux] websocket connect failed: {e}"));
        socket.fail(dispatch, format!("connect failed: {e}"));
        return;
      }
    },
  };

  let (read_half, write_half) = split_socket(ws, Role::Client, limits.message_max_bytes, wire, None);
  // A client socket is no server's connection: it has no hold.
  let SocketRead(mut reader, _) = read_half;
  let mut clock = reader.close_clock(limits.close_answer_grace);
  let (tx, rx) = mpsc::unbounded_channel::<OutMsg>();
  let (ended_tx, ended) = oneshot::channel();
  *socket.tx.borrow_mut() = Some(tx.clone());
  socket.state.set(OPEN);
  spawn_writer(ClientWriter { ws: write_half, rx, socket: socket.clone(), ended });
  dispatch.on_open();

  let obligated = Obligated { tx: &tx, pong: &socket.pong };
  // (code, reason) reported to the close event; wasClean stays false unless the
  // peer completes the closing handshake with a close frame.
  let mut close_info = (ABNORMAL_CLOSURE, String::new());
  let mut was_clean = false;
  let mut read_error: Option<String> = None;
  let mut failure: Option<(u16, String)> = None;
  // The read future is pinned and kept alive across select iterations so
  // that an event branch (close, failure) never drops it mid-frame:
  // fastwebsockets' read_frame is not cancel-safe.
  'read: loop {
    let read = reader.next(&obligated);
    tokio::pin!(read);
    let incoming = loop {
      tokio::select! {
        result = &mut read => break result,
        // close() was called from the host: the close timeline starts.
        _ = socket.closing.notified(), if !clock.closing() => clock.start(),
        why = clock.expired() => {
          logger.warn(&format!("[flux] websocket close timed out ({why}); dropping connection"));
          break 'read;
        }
        // This side failed the connection (`fail_connection`): drop it.
        _ = socket.failed.notified() => {
          let f = socket.failure.borrow_mut().take();
          if let Some(message) = &f {
            logger.warn(&format!("[flux] websocket failed: {message}"));
          }
          read_error = f;
          break 'read;
        }
      }
    };
    match incoming {
      // A message is delivered only while OPEN: none after close().
      Ok(Incoming::Text(text)) if socket.state() == OPEN => dispatch.on_text(text),
      Ok(Incoming::Binary(bytes)) if socket.state() == OPEN => dispatch.on_binary(bytes),
      Ok(Incoming::Text(_) | Incoming::Binary(_) | Incoming::Pong(_)) => {}
      Ok(Incoming::Close(payload)) => {
        close_info = parse_close(&payload);
        was_clean = true;
        break;
      }
      Err(ReadError { message, code: Some(code), .. }) => {
        failure = Some((code, message));
        break;
      }
      Err(e) => {
        if !e.quiet {
          logger.warn(&format!("[flux] websocket read error: {}", e.message));
        }
        read_error = Some(e.message);
        break;
      }
    }
  }

  socket.state.set(CLOSED);
  let _ = tx.send(OutMsg::End);
  socket.tx.borrow_mut().take();
  match failure {
    Some((code, what)) => {
      let (done, sent) = oneshot::channel();
      let _ = ended_tx.send(Ending::Fail(code, done));
      let sent = sent.await.unwrap_or(false);
      let message = failure_message(&what, code, sent);
      logger.warn(&format!("[flux] websocket read error: {message}"));
      read_error = Some(message);
    }
    None => {
      let _ = ended_tx.send(if was_clean { Ending::Clean } else { Ending::Abort });
    }
  }
  if let Some(e) = read_error {
    dispatch.on_error(e);
  }
  let (code, reason) = close_info;
  dispatch.on_close(code, reason, was_clean);
}
