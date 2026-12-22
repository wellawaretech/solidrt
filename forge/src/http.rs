//! Engine-free HTTP server core.
//!
//! The scripting-engine-independent foundation of the `flux:http` server:
//! routing, request and reply plumbing, the connection bounds
//! (`ServeLimits`), and the close (`ServerShared`): graceful first, then
//! what is still open dropped at a deadline, counted. It names no
//! scripting-engine types, and no hyper type crosses
//! its boundary: a request reaches the host as `RequestParts`, the host
//! answers with a `Reply`, and a websocket upgrade travels as an opaque
//! `UpgradeHandle`. Everything that must call back into a script is
//! expressed generically: an async `Fn(RequestParts) -> Reply` for request
//! dispatch, an `FnMut` for spawning connection tasks. The marshalling layer
//! (flux `forge_plugins/serve.rs`) monomorphizes those generics with its
//! engine-bound types and owns every `ctx.spawn`.
//!
//! A connection is plain HTTP/1.1 (`serve_connection`) or HTTPS
//! (`serve_tls_connection`): the handshake runs in the connection's own task,
//! then `h2` by ALPN is served as HTTP/2 and anything else as HTTP/1.1.

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{HeaderMap, HeaderName, HeaderValue};
use hyper::server::conn::{http1, http2};
use hyper::service::{service_fn, Service};
use hyper::upgrade::OnUpgrade;
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsAcceptor;

use crate::logger::Logger;
use crate::stream::{to_byte_stream, ByteStream};
use crate::tls;

// ---- Response bodies -------------------------------------------------------

/// One boxed body type for every serve response, so buffered (`Full`) and
/// streamed (`ChannelBody`) responses share a single hyper body type. Bodies
/// never produce an error, hence `Infallible`.
pub(crate) type ResBody = BoxBody<Bytes, Infallible>;

fn full_body(bytes: Vec<u8>) -> ResBody {
  Full::new(Bytes::from(bytes)).boxed()
}

/// A streamed response body: hyper pulls frames as the producer task sends bytes.
/// The stream ends (EOF) when the sender is dropped (producer finished or errored).
struct ChannelBody {
  rx: mpsc::Receiver<Vec<u8>>,
}

impl Body for ChannelBody {
  type Data = Bytes;
  type Error = Infallible;

  fn poll_frame(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
  ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
    match self.rx.poll_recv(cx) {
      Poll::Ready(Some(bytes)) => Poll::Ready(Some(Ok(Frame::data(Bytes::from(bytes))))),
      Poll::Ready(None) => Poll::Ready(None),
      Poll::Pending => Poll::Pending,
    }
  }
}

/// Build a streamed response body and the sender that feeds it. The producer task
/// sends chunks; dropping the sender ends the body (EOF). Used for responses
/// whose bytes are produced after the handler returns (chunked transfer
/// encoding, no Content-Length).
fn channel_body() -> (mpsc::Sender<Vec<u8>>, ResBody) {
  let (tx, rx) = mpsc::channel::<Vec<u8>>(16);
  (tx, ChannelBody { rx }.boxed())
}

/// A body of a known length read from a byte stream: its size hint is
/// exact, so hyper sends it with a `Content-Length` (a request through
/// reqwest, a server reply), and many servers refuse a chunked upload. The
/// stream is behind a mutex only to make the body `Sync`, as the boxed body
/// types ask; polling reaches it through `&mut`, never through a lock.
pub(crate) struct SizedBody {
  stream: std::sync::Mutex<ByteStream>,
  remaining: u64,
  /// Where a failed read is recorded, for a sender whose transport drops
  /// the body's error (hyper over HTTP/2 only logs it).
  failure: Option<BodyFailure>,
}

/// The read failure of a body, kept for the sender to read after the send
/// failed: the error itself does not survive every transport.
pub(crate) type BodyFailure = std::sync::Arc<std::sync::Mutex<Option<crate::blob::BlobError>>>;

impl SizedBody {
  /// A body of `len` bytes read from `stream`.
  pub(crate) fn new(stream: ByteStream, len: u64) -> SizedBody {
    SizedBody { stream: std::sync::Mutex::new(stream), remaining: len, failure: None }
  }

  /// `new`, recording a failed read in `failure`.
  pub(crate) fn recording(stream: ByteStream, len: u64, failure: BodyFailure) -> SizedBody {
    SizedBody { stream: std::sync::Mutex::new(stream), remaining: len, failure: Some(failure) }
  }
}

impl Body for SizedBody {
  type Data = Bytes;
  type Error = std::io::Error;

  fn poll_frame(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
  ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
    let this = &mut *self;
    let stream = this.stream.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
    match stream.as_mut().poll_next(cx) {
      Poll::Pending => Poll::Pending,
      Poll::Ready(None) => Poll::Ready(None),
      Poll::Ready(Some(Err(e))) => {
        if let Some(failure) = &this.failure {
          *failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(crate::blob::BlobError::of(&e));
        }
        Poll::Ready(Some(Err(e)))
      }
      Poll::Ready(Some(Ok(chunk))) => {
        this.remaining = this.remaining.saturating_sub(chunk.len() as u64);
        Poll::Ready(Some(Ok(Frame::data(chunk))))
      }
    }
  }

  fn is_end_stream(&self) -> bool {
    self.remaining == 0
  }

  fn size_hint(&self) -> hyper::body::SizeHint {
    hyper::body::SizeHint::with_exact(self.remaining)
  }
}

/// A server reply's `SizedBody`: a failed read ends the body short of its
/// length (hyper then closes the connection, so the client sees a cut
/// response, not a whole one), and the failure is logged.
struct ReplySizedBody(SizedBody);

impl Body for ReplySizedBody {
  type Data = Bytes;
  type Error = Infallible;

  fn poll_frame(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
  ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
    match Pin::new(&mut self.0).poll_frame(cx) {
      Poll::Ready(Some(Err(e))) => {
        log::warn!("[forge] serve: the reply body failed: {e}");
        self.0.remaining = 0;
        Poll::Ready(None)
      }
      Poll::Ready(Some(Ok(frame))) => Poll::Ready(Some(Ok(frame))),
      Poll::Ready(None) => Poll::Ready(None),
      Poll::Pending => Poll::Pending,
    }
  }

  fn is_end_stream(&self) -> bool {
    self.0.is_end_stream()
  }

  fn size_hint(&self) -> hyper::body::SizeHint {
    self.0.size_hint()
  }
}

// ---- Header values ----------------------------------------------------------

/// A header value as text, the Fetch standard's way (`header::value_text`):
/// a value that is not ASCII arrives whole, never dropped.
pub(crate) fn header_value_text(value: &HeaderValue) -> String {
  crate::header::value_text(value.as_bytes())
}

/// A header value from text, by the one rule of `header::value_bytes`: an
/// error names a code point above U+00FF or a control character.
pub(crate) fn header_value_bytes(text: &str) -> Result<HeaderValue, String> {
  let bytes = crate::header::value_bytes(text)?;
  HeaderValue::from_bytes(&bytes).map_err(|_| format!("the header value {text:?} holds a byte no header may hold"))
}

/// A header name, checked by the one rule of `header::is_token`.
pub(crate) fn header_name(name: &str) -> Result<HeaderName, String> {
  match crate::header::is_token(name) {
    true => HeaderName::from_bytes(name.as_bytes()).map_err(|_| format!("{name:?} is no header name")),
    false => Err(format!("{name:?} is no header name")),
  }
}

/// Every header of `headers` as (name, value) text, values decoded by
/// `header_value_text`, in the map's order.
pub(crate) fn header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
  headers.iter().map(|(name, value)| (name.as_str().to_string(), header_value_text(value))).collect()
}

fn text_response(status: StatusCode, body: &str) -> HyperResponse<ResBody> {
  HyperResponse::builder()
    .status(status)
    .header("Content-Type", "text/plain")
    .body(full_body(body.as_bytes().to_vec()))
    .expect("build response")
}

/// Assemble a hyper response from already-extracted parts and an (already boxed)
/// body. Defaults the Content-Type to text/plain when the headers don't set one.
/// Shared by buffered and streamed responses alike. `Err` names a status
/// or a header no response may carry.
fn build_response(status: u16, headers: &[(String, String)], body: ResBody) -> Result<HyperResponse<ResBody>, String> {
  let status = StatusCode::from_u16(status).map_err(|_| format!("{status} is no HTTP status"))?;
  let mut builder = HyperResponse::builder().status(status);
  let mut has_content_type = false;
  for (k, v) in headers {
    if k.eq_ignore_ascii_case("content-type") {
      has_content_type = true;
    }
    builder = builder.header(header_name(k)?, header_value_bytes(v).map_err(|e| format!("{k}: {e}"))?);
  }
  if !has_content_type {
    builder = builder.header("Content-Type", "text/plain");
  }
  builder.body(body).map_err(|e| e.to_string())
}

/// What a request handler answers with, opaque to the host: a buffered body
/// (`full`, `text`), a streamed one (`streamed`, fed through the returned
/// sender), one of a known length read from a stream (`sized`, or `blob`
/// over a `Blob`), or the 101 of an accepted websocket upgrade
/// (`websocket::Handshake::into_parts`).
pub struct Reply(HyperResponse<ResBody>);

impl Reply {
  /// A plain-text reply; an invalid status code becomes 500.
  pub fn text(status: u16, body: &str) -> Reply {
    Reply(text_response(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), body))
  }

  /// A buffered reply. Content-Type defaults to text/plain when `headers` do
  /// not set one. `Err` names a status or a header no response may carry
  /// (the host decides what to answer then, and says why).
  pub fn full(status: u16, headers: &[(String, String)], body: Vec<u8>) -> Result<Reply, String> {
    build_response(status, headers, full_body(body)).map(Reply)
  }

  /// A streamed reply (chunked transfer encoding): the producer sends chunks
  /// through the sender and drops it to end the body. `Err` as for `full`.
  pub fn streamed(status: u16, headers: &[(String, String)]) -> Result<(mpsc::Sender<Vec<u8>>, Reply), String> {
    let (tx, body) = channel_body();
    build_response(status, headers, body).map(|response| (tx, Reply(response)))
  }

  /// A reply of `len` bytes read from `body` as it is sent, with a
  /// `Content-Length`: a `Blob` (a file on disk, an encoded form) served
  /// without its bytes in memory. A failed read ends the body short, which
  /// closes the connection, and logs a warning. `Err` as for `full`.
  pub fn sized(status: u16, headers: &[(String, String)], body: ByteStream, len: u64) -> Result<Reply, String> {
    build_response(status, headers, ReplySizedBody(SizedBody::new(body, len)).boxed()).map(Reply)
  }

  /// A reply of `blob`'s bytes with a `Content-Length`: one buffer as it is
  /// (`full`), else read as it is sent (`sized`), so a file part is never
  /// in memory whole. `Err` as for `full`.
  pub fn blob(status: u16, headers: &[(String, String)], blob: &crate::blob::Blob) -> Result<Reply, String> {
    match blob.as_single_bytes() {
      Some(bytes) => Reply::full(status, headers, bytes.to_vec()),
      None => Reply::sized(status, headers, blob.stream(), blob.size()),
    }
  }

  /// The response itself, for a test that reads a reply.
  #[cfg(test)]
  pub(crate) fn into_response(self) -> HyperResponse<ResBody> {
    self.0
  }

  pub(crate) fn from_hyper(response: HyperResponse<ResBody>) -> Reply {
    Reply(response)
  }
}

// ---- Requests --------------------------------------------------------------

/// A request's websocket upgrade capability, carried on `RequestParts` for
/// the host to hand back through `websocket::accept_upgrade`. Opaque: it wraps
/// hyper's upgrade handle, its connection's `WireProgress`, and a reference
/// to the connection's hold, which an accepted upgrade takes on so the
/// socket counts as the connection it was.
pub struct UpgradeHandle(OnUpgrade, WireProgress, std::sync::Weak<HoldInner>);

impl UpgradeHandle {
  /// The upgrade, the progress, and the connection's hold when the
  /// connection is still open.
  pub(crate) fn into_inner(self) -> (OnUpgrade, WireProgress, Option<ConnHold>) {
    (self.0, self.1, self.2.upgrade().map(ConnHold))
  }
}

/// When a connection's transport last took bytes, and whether its socket's
/// close is armed: what a closing WebSocket's stall timer reads and sets.
/// Under TLS the layer above sees no write
/// while the TLS buffer drains (its final flush), so the bytes are counted
/// where they leave, beneath TLS (`ProgressIo`). Shared by the connection's
/// stream and its socket, which run on different tasks.
#[derive(Clone)]
pub(crate) struct WireProgress(Arc<WireClock>);

struct WireClock {
  /// That the socket's close is armed: the connection's writes take the
  /// closing bound from then on (`wire::WRITE_MAX_BYTES_CLOSING`).
  close_armed: crate::wire::CloseArmed,
  base: tokio::time::Instant,
  /// Nanoseconds from `base` to the last write that took bytes.
  since: std::sync::atomic::AtomicU64,
  /// Set while the connection waits for a request's first byte (at its
  /// start, and when its last request in flight ended): the next read that
  /// takes bytes starts a request head (`head_start`) and clears it.
  head_armed: std::sync::atomic::AtomicBool,
  /// Nanoseconds from `base` to the first byte of the latest request head.
  head_start: std::sync::atomic::AtomicU64,
  /// Notified when a request head starts.
  head_read: tokio::sync::Notify,
}

impl WireProgress {
  pub(crate) fn new() -> WireProgress {
    let base = tokio::time::Instant::now();
    WireProgress(Arc::new(WireClock {
      close_armed: crate::wire::CloseArmed::default(),
      base,
      since: std::sync::atomic::AtomicU64::new(0),
      head_armed: std::sync::atomic::AtomicBool::new(true),
      head_start: std::sync::atomic::AtomicU64::new(0),
      head_read: tokio::sync::Notify::new(),
    }))
  }

  /// The connection waits for a request's first byte again.
  fn arm_head(&self) {
    self.0.head_armed.store(true, std::sync::atomic::Ordering::Release);
  }

  /// Whether the connection waits for a request's first byte.
  fn head_armed(&self) -> bool {
    self.0.head_armed.load(std::sync::atomic::Ordering::Acquire)
  }

  /// A read took bytes: when the connection waited for a request, a head
  /// starts now.
  fn read_bytes(&self) {
    let armed = &self.0.head_armed;
    if armed.load(std::sync::atomic::Ordering::Relaxed) && armed.swap(false, std::sync::atomic::Ordering::AcqRel) {
      let at = u64::try_from(self.0.base.elapsed().as_nanos()).unwrap_or(u64::MAX);
      self.0.head_start.store(at, std::sync::atomic::Ordering::Release);
      self.0.head_read.notify_one();
    }
  }

  /// Nanoseconds from `base` to the first byte of the latest request head.
  fn head_start(&self) -> u64 {
    self.0.head_start.load(std::sync::atomic::Ordering::Acquire)
  }

  /// The socket's close is armed: its stall timer runs, so its writes take
  /// the finer closing bound.
  pub(crate) fn arm_close(&self) {
    self.0.close_armed.arm();
  }

  fn record(&self) {
    let since = u64::try_from(self.0.base.elapsed().as_nanos()).unwrap_or(u64::MAX);
    self.0.since.fetch_max(since, std::sync::atomic::Ordering::Relaxed);
  }

  /// When the transport last took bytes (when this was made, before any).
  pub(crate) fn last(&self) -> tokio::time::Instant {
    self.0.base + std::time::Duration::from_nanos(self.0.since.load(std::sync::atomic::Ordering::Relaxed))
  }
}

/// A byte stream that records each write that takes bytes in its
/// `WireProgress`, its writes bounded (`wire::BoundedWrite`, by the closing
/// bound once the progress's close is armed), and the read that starts a
/// request head; the rest passes through. It sits beneath TLS, so what it
/// sees are the records.
pub(crate) struct ProgressIo<T> {
  inner: crate::wire::BoundedWrite<T>,
  progress: WireProgress,
}

impl<T> ProgressIo<T> {
  pub(crate) fn new(inner: T, progress: WireProgress) -> ProgressIo<T> {
    let inner = crate::wire::BoundedWrite::armed_by(inner, progress.0.close_armed.clone());
    ProgressIo { inner, progress }
  }

  fn record(&self, written: &Poll<std::io::Result<usize>>) {
    if matches!(written, Poll::Ready(Ok(n)) if *n > 0) {
      self.progress.record();
    }
  }
}

impl<T: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for ProgressIo<T> {
  fn poll_read(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    buf: &mut tokio::io::ReadBuf<'_>,
  ) -> Poll<std::io::Result<()>> {
    let before = buf.filled().len();
    let read = Pin::new(&mut self.inner).poll_read(cx, buf);
    if matches!(read, Poll::Ready(Ok(()))) && buf.filled().len() > before {
      self.progress.read_bytes();
    }
    read
  }
}

impl<T: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for ProgressIo<T> {
  fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
    let written = Pin::new(&mut self.inner).poll_write(cx, data);
    self.record(&written);
    written
  }

  fn poll_write_vectored(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    bufs: &[std::io::IoSlice<'_>],
  ) -> Poll<std::io::Result<usize>> {
    let written = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
    self.record(&written);
    written
  }

  fn is_write_vectored(&self) -> bool {
    self.inner.is_write_vectored()
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
    Pin::new(&mut self.inner).poll_flush(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
    Pin::new(&mut self.inner).poll_shutdown(cx)
  }
}

/// An incoming request as the host sees it. The `body` is the request stream,
/// read incrementally by the handler rather than buffered up front, so large
/// uploads stay constant-memory; a handler that never reads it just drops the
/// unread stream.
pub struct RequestParts {
  pub method: String,
  pub url: String,
  pub headers: Vec<(String, String)>,
  pub body: ByteStream,
  /// The body's length when the request states it (a `Content-Length`, or
  /// no body at all: `Some(0)`); `None` for a body of unknown length.
  pub body_length: Option<u64>,
  /// Present on every HTTP/1 request hyper can upgrade; consumed by the
  /// host's `server.upgrade(req)`.
  pub upgrade: Option<UpgradeHandle>,
  /// The connection's peer, for `server.requestIP(req)` and `ws.remoteAddress`.
  pub remote: Option<Remote>,
  /// The client certificate's key in the `peerKey` form (`tls::peer_key`),
  /// for `server.peerKey(req)`. `None` without a client certificate or on a
  /// plain connection.
  pub peer_key: Option<String>,
}

impl RequestParts {
  fn from_hyper(
    mut req: HyperRequest<Incoming>,
    remote: Option<Remote>,
    peer_key: Option<String>,
    wire: &WireProgress,
    hold: &std::sync::Weak<HoldInner>,
  ) -> RequestParts {
    let method = req.method().as_str().to_string();
    // HTTP/2 carries the target as `:scheme`, `:authority` and `:path`, which
    // hyper joins into an absolute URI and sends no `Host` header; the host
    // sees what HTTP/1.1 sends, the origin form (`/x?y`) plus a `Host`, so
    // routes and handlers read the same either way.
    let url = match (req.version(), req.uri().path_and_query()) {
      (hyper::Version::HTTP_2, Some(path)) => path.to_string(),
      _ => req.uri().to_string(),
    };
    let mut headers = header_pairs(req.headers());
    if req.version() == hyper::Version::HTTP_2 && !headers.iter().any(|(name, _)| name == "host") {
      if let Some(authority) = req.uri().authority() {
        headers.insert(0, ("host".to_string(), authority.to_string()));
      }
    }
    let upgrade =
      req.extensions_mut().remove::<OnUpgrade>().map(|upgrade| UpgradeHandle(upgrade, wire.clone(), hold.clone()));
    let body_length = req.body().size_hint().exact();
    let body = to_byte_stream(req.into_body().into_data_stream());
    RequestParts { method, url, headers, body, body_length, upgrade, remote, peer_key }
  }
}

// ---- Routing ---------------------------------------------------------------

/// One `/`-delimited segment of a route pattern.
enum Segment {
  Literal(String),
  Param(String),
  Wildcard,
}

/// Split a pattern like `/users/:id/*` into segments and compute its match tier
/// (0 = exact, 1 = has a `:param`, 2 = has a `*`).
fn parse_pattern(pattern: &str) -> (Vec<Segment>, u8) {
  let mut segments = Vec::new();
  let mut tier = 0u8;
  for part in pattern.split('/').filter(|s| !s.is_empty()) {
    if part == "*" {
      segments.push(Segment::Wildcard);
      tier = 2;
    } else if let Some(name) = part.strip_prefix(':') {
      segments.push(Segment::Param(name.to_string()));
      tier = tier.max(1);
    } else {
      segments.push(Segment::Literal(part.to_string()));
    }
  }
  (segments, tier)
}

/// Match request path segments against a pattern, capturing `:param` values. A
/// trailing `*` matches the remaining segments (including none).
fn match_segments(segments: &[Segment], path: &[&str]) -> Option<Vec<(String, String)>> {
  let mut params = Vec::new();
  let mut i = 0;
  for seg in segments {
    match seg {
      Segment::Wildcard => return Some(params),
      Segment::Literal(lit) => {
        if path.get(i) != Some(&lit.as_str()) {
          return None;
        }
        i += 1;
      }
      Segment::Param(name) => {
        // Decode per-segment so an encoded %2F stays inside the value rather
        // than acting as a path separator. Lossy: invalid UTF-8 won't reject.
        let value = percent_decode_str(path.get(i)?).decode_utf8_lossy().into_owned();
        params.push((name.clone(), value));
        i += 1;
      }
    }
  }
  // Without a wildcard the path must be fully consumed (no extra segments).
  (i == path.len()).then_some(params)
}

/// A registered route: its compiled pattern, a match `tier` (0 = exact, 1 = has a
/// `:param`, 2 = has a `*`), and the handler payload to run. Generic over the
/// handler type `H` so the engine-free router carries whatever the marshalling
/// layer needs (a script function, a static snapshot, a per-method table).
pub struct Route<H> {
  segments: Vec<Segment>,
  tier: u8,
  pub handler: H,
}

impl<H> Route<H> {
  /// Compile `pattern` and pair it with its handler payload.
  pub fn new(pattern: &str, handler: H) -> Self {
    let (segments, tier) = parse_pattern(pattern);
    Route { segments, tier, handler }
  }
}

/// A compiled route table. Routes are pre-sorted by `tier` so exact patterns beat
/// `:param` patterns beat `*`; within a tier, registration order is kept.
pub struct RouteTable<H> {
  routes: Vec<Route<H>>,
}

impl<H> RouteTable<H> {
  /// Build a table from routes, sorting by tier. A stable sort keeps registration
  /// order within each tier.
  pub fn from_routes(mut routes: Vec<Route<H>>) -> Self {
    routes.sort_by_key(|r| r.tier);
    RouteTable { routes }
  }

  /// Return the first matching route's handler and its captured path params.
  pub fn lookup(&self, path: &str) -> Option<(&H, Vec<(String, String)>)> {
    let path_segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    for route in &self.routes {
      if let Some(params) = match_segments(&route.segments, &path_segs) {
        return Some((&route.handler, params));
      }
    }
    None
  }
}

// ---- Server lifecycle ------------------------------------------------------

/// The default of how long a closing server waits for its open connections
/// to end by themselves before it drops them (`ServerShared::close`): above
/// the `STOP_FLUSH_MAX` plus `CLOSE_GRACE` a stopping WebSocket gets.
pub const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// The default of how long a connection may take to send a request's headers
/// (`ServeLimits::headers_timeout`): hyper's own default.
pub const HEADERS_TIMEOUT: Duration = Duration::from_secs(30);

/// The default of how long a connection may stay open with no request in
/// flight before the server closes it (`ServeLimits::keep_alive_timeout`):
/// Bun's idle bound; Node has 5 s.
pub const KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest bound kept as a bound: a longer one (a close's drain, a
/// connection bound) is no bound, as `None` is, since no clock reaches its
/// end. About 136 years, far inside what a deadline can hold.
pub const BOUND_MAX: Duration = Duration::from_secs(u32::MAX as u64);

/// `bound`, or `None` when it is past `BOUND_MAX`.
fn kept(bound: Option<Duration>) -> Option<Duration> {
  bound.filter(|bound| *bound <= BOUND_MAX)
}

/// `at + bound`, or `None` (no deadline) when no clock reaches it.
fn deadline_after(at: tokio::time::Instant, bound: Duration) -> Option<tokio::time::Instant> {
  kept(Some(bound)).and_then(|bound| at.checked_add(bound))
}

/// The bounds a server puts on each connection. `None` is no bound, and so is
/// a bound past `BOUND_MAX`.
#[derive(Clone, Copy, Debug)]
pub struct ServeLimits {
  /// How long an HTTP/1 request's head (its request line and headers) may
  /// take, from its first byte: past it the connection is dropped, with a
  /// warning. HTTP/2 frames its headers itself and is bounded by
  /// `keep_alive_timeout` alone. A head whose first bytes came while the
  /// previous request was still in flight (pipelined) is not bounded by it:
  /// hyper holds those bytes unread, the request stops counting as in
  /// flight once its response is queued (hyper dropped the body: its last
  /// frame handed on, not yet all sent), so the connection counts as idle
  /// from then and `keep_alive_timeout` bounds it, and
  /// with no keep-alive bound only a close's drain does. Browsers and most
  /// clients do not pipeline HTTP/1.1.
  pub headers_timeout: Option<Duration>,
  /// How long a connection may go with no request in flight and no byte of
  /// a next one (none received yet, or every response sent) before it is
  /// closed gracefully, with no log line. A request in flight is never cut
  /// by it, however long its handler or its body takes. An upgraded
  /// WebSocket keeps its own bounds.
  pub keep_alive_timeout: Option<Duration>,
}

impl Default for ServeLimits {
  fn default() -> Self {
    ServeLimits { headers_timeout: Some(HEADERS_TIMEOUT), keep_alive_timeout: Some(KEEP_ALIVE_TIMEOUT) }
  }
}

/// Where a server is in its life. Ordered: it only ever moves forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
  /// Accepting and serving.
  Running,
  /// Closed: no new connection is accepted, and each open one is asked to
  /// end (a request in flight finishes; a WebSocket gets a 1001 close).
  Draining,
  /// The drain bound passed: every connection still open is cut now.
  Dropping,
}

/// What a server still has open: its listeners (an accept loop each) and its
/// connections.
#[derive(Clone, Copy, Default)]
struct Open {
  listeners: usize,
  connections: usize,
}

/// The lifecycle a server handle, its accept loops and each of its
/// connections share: the phase, broadcast to every subscriber, the count of
/// what is open, and the drain deadline of a close. Held in an `Arc` so the
/// accept loops and the connections keep it alive independent of any
/// handle's lifetime: dropping the handle leaves the server running.
pub struct ServerShared {
  phase: watch::Sender<Phase>,
  open: watch::Sender<Open>,
  /// When a closing server drops what is still open; `None` before the
  /// close and for a close without a bound.
  deadline: watch::Sender<Option<tokio::time::Instant>>,
  limits: ServeLimits,
}

impl ServerShared {
  pub fn new(limits: ServeLimits) -> Arc<Self> {
    let limits = ServeLimits {
      headers_timeout: kept(limits.headers_timeout),
      keep_alive_timeout: kept(limits.keep_alive_timeout),
    };
    Arc::new(ServerShared {
      phase: watch::channel(Phase::Running).0,
      open: watch::channel(Open::default()).0,
      deadline: watch::channel(None).0,
      limits,
    })
  }

  /// The server's phase, as a receiver that sees every change: what an
  /// upgraded socket's loops watch (`websocket::run_reader`).
  pub fn subscribe(&self) -> watch::Receiver<Phase> {
    self.phase.subscribe()
  }

  /// The bounds each connection of this server gets.
  pub fn limits(&self) -> ServeLimits {
    self.limits
  }

  /// Count one accepted connection, open until the returned `Connection`
  /// and every part of it (an upgraded socket's halves) are dropped.
  pub fn connection(self: &Arc<Self>) -> Connection {
    self.open.send_modify(|open| open.connections += 1);
    Connection {
      hold: ConnHold(Arc::new(HoldInner { shared: self.clone() })),
      phase: self.subscribe(),
      limits: self.limits,
    }
  }

  /// Count one listener, open until the returned guard is dropped.
  fn listening(self: &Arc<Self>) -> ListenerHold {
    self.open.send_modify(|open| open.listeners += 1);
    ListenerHold(self.clone())
  }

  /// Close the server: stop accepting, ask every open connection to end, and
  /// drop what is still open `timeout` from now (`None`, or past
  /// `BOUND_MAX`: never; zero: at once). The first call returns the drain to drive: it resolves once the
  /// listeners and every connection are gone, with how many connections the
  /// bound had to drop. A later call returns `None` and only pulls the
  /// deadline in, when its own is earlier.
  pub fn close(self: &Arc<Self>, timeout: Option<Duration>) -> Option<impl Future<Output = usize> + 'static> {
    let deadline = timeout.and_then(|timeout| deadline_after(tokio::time::Instant::now(), timeout));
    let first = self.phase.send_if_modified(|phase| match phase {
      Phase::Running => {
        *phase = Phase::Draining;
        true
      }
      _ => false,
    });
    if !first {
      self.deadline.send_if_modified(|current| match (deadline, *current) {
        (Some(new), Some(old)) if new >= old => false,
        (Some(new), _) => {
          *current = Some(new);
          true
        }
        (None, _) => false,
      });
      return None;
    }
    self.deadline.send_replace(deadline);
    Some(self.clone().drain())
  }

  /// The drain of a close: wait until nothing is open, or until the deadline,
  /// whichever comes first; at the deadline, drop what is open and wait for
  /// it to go. How many connections were dropped.
  async fn drain(self: Arc<Self>) -> usize {
    let mut open = self.open.subscribe();
    let mut deadline = self.deadline.subscribe();
    let nothing_open = |open: &Open| open.listeners == 0 && open.connections == 0;
    loop {
      let at = *deadline.borrow_and_update();
      let expired = async {
        match at {
          Some(at) => tokio::time::sleep_until(at).await,
          None => std::future::pending().await,
        }
      };
      tokio::select! {
        _ = open.wait_for(nothing_open) => return 0,
        _ = expired => break,
        // A later close pulled the deadline in: wait for the new one.
        _ = deadline.changed() => {}
      }
    }
    let dropped = self.open.borrow().connections;
    self.phase.send_replace(Phase::Dropping);
    let _ = open.wait_for(nothing_open).await;
    dropped
  }
}

/// A count of one accept loop on its server, released on drop.
struct ListenerHold(Arc<ServerShared>);

impl Drop for ListenerHold {
  fn drop(&mut self) {
    self.0.open.send_modify(|open| open.listeners -= 1);
  }
}

/// One open connection of a server, counted from its accept to its end, an
/// upgraded socket's included: its hold is shared by every part of it. It
/// carries the server's phase and the connection's bounds.
pub struct Connection {
  hold: ConnHold,
  phase: watch::Receiver<Phase>,
  limits: ServeLimits,
}

/// A part of an open connection: the connection stays counted until every
/// part is dropped.
#[derive(Clone)]
pub(crate) struct ConnHold(Arc<HoldInner>);

struct HoldInner {
  shared: Arc<ServerShared>,
}

impl Drop for HoldInner {
  fn drop(&mut self) {
    self.shared.open.send_modify(|open| open.connections -= 1);
  }
}

impl ConnHold {
  /// A reference that does not keep the connection counted, for a request
  /// that may hand the connection on (`UpgradeHandle`).
  fn downgrade(&self) -> std::sync::Weak<HoldInner> {
    Arc::downgrade(&self.0)
  }
}

/// Resolve once the server is closing (`Phase::Draining` or later). A dropped
/// sender also resolves it: nothing can signal a close anymore, so treat it
/// as one.
pub async fn wait_for_stop(rx: &mut watch::Receiver<Phase>) {
  let _ = rx.wait_for(|&phase| phase >= Phase::Draining).await;
}

/// Resolve once the server drops its connections (`Phase::Dropping`). Never
/// with a dropped sender: nothing can drop them anymore.
pub async fn wait_for_drop(rx: &mut watch::Receiver<Phase>) {
  if rx.wait_for(|&phase| phase == Phase::Dropping).await.is_err() {
    std::future::pending::<()>().await;
  }
}

/// The phase after `seen`, once the server reaches it. A dropped sender is a
/// close (`Phase::Draining`) when none was seen yet, else never resolves.
pub async fn next_phase(rx: &mut watch::Receiver<Phase>, seen: Phase) -> Phase {
  match rx.wait_for(|&phase| phase > seen).await {
    Ok(phase) => *phase,
    Err(_) if seen < Phase::Draining => Phase::Draining,
    Err(_) => std::future::pending().await,
  }
}

/// The count of requests in flight on one connection: up when the service is
/// called, down when the response's body is dropped (sent, or the
/// connection gone). Over HTTP/2, the open streams. It also keeps when the
/// count last fell to zero, so the keep-alive wait arms one timer and
/// re-arms it only when it fires, not per request. Over HTTP/1 it holds the
/// connection's `WireProgress`, whose head watch it arms when the count
/// falls to zero: the connection then waits for its next request.
#[derive(Clone)]
struct InFlight(Arc<InFlightInner>);

struct InFlightInner {
  count: std::sync::atomic::AtomicUsize,
  /// Nanoseconds from `base` to when the last request ended: when the count
  /// last fell to zero, while it is zero.
  idle_since: std::sync::atomic::AtomicU64,
  base: tokio::time::Instant,
  /// Notified when the count falls to zero.
  idle: tokio::sync::Notify,
  /// The HTTP/1 connection's head watch.
  head: Option<WireProgress>,
}

/// One request in flight, ended on drop.
struct InFlightGuard(InFlight);

impl Drop for InFlightGuard {
  fn drop(&mut self) {
    let inner = &(self.0).0;
    // Stored before the count falls, so whoever sees the count at zero sees
    // when it fell.
    let since = u64::try_from(inner.base.elapsed().as_nanos()).unwrap_or(u64::MAX);
    inner.idle_since.fetch_max(since, std::sync::atomic::Ordering::AcqRel);
    if inner.count.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) == 1 {
      if let Some(head) = &inner.head {
        head.arm_head();
      }
      inner.idle.notify_waiters();
    }
  }
}

impl InFlight {
  fn new(head: Option<WireProgress>) -> InFlight {
    InFlight(Arc::new(InFlightInner {
      count: std::sync::atomic::AtomicUsize::new(0),
      idle_since: std::sync::atomic::AtomicU64::new(0),
      base: tokio::time::Instant::now(),
      idle: tokio::sync::Notify::new(),
      head,
    }))
  }

  fn enter(&self) -> InFlightGuard {
    self.0.count.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    InFlightGuard(self.clone())
  }

  fn count(&self) -> usize {
    self.0.count.load(std::sync::atomic::Ordering::Acquire)
  }

  /// When the count last fell to zero (the connection's start before any).
  fn idle_since(&self) -> tokio::time::Instant {
    self.0.base + Duration::from_nanos(self.0.idle_since.load(std::sync::atomic::Ordering::Acquire))
  }

  /// Whether the connection is idle: no request in flight, and no byte of a
  /// next one read.
  fn idle(&self) -> bool {
    self.count() == 0 && self.0.head.as_ref().is_none_or(WireProgress::head_armed)
  }

  /// Resolve once the connection has been idle for `bound` (`None`: never).
  async fn idle_for(&self, bound: Option<Duration>) {
    let Some(bound) = bound else {
      return std::future::pending().await;
    };
    let Some(first) = deadline_after(self.idle_since(), bound) else {
      return std::future::pending().await;
    };
    let timer = tokio::time::sleep_until(first);
    tokio::pin!(timer);
    loop {
      let idle = self.0.idle.notified();
      tokio::pin!(idle);
      idle.as_mut().enable();
      if !self.idle() {
        // A request is in flight, or its head arrives (bounded by the
        // header bound): wait for the count to fall to zero.
        idle.await;
        continue;
      }
      let Some(deadline) = deadline_after(self.idle_since(), bound) else {
        return std::future::pending().await;
      };
      if tokio::time::Instant::now() >= deadline {
        return;
      }
      // Idle since `idle_since`, as far as is known: wake at its bound and
      // look again (a request may have come and gone meanwhile).
      if timer.deadline() != deadline {
        timer.as_mut().reset(deadline);
      }
      timer.as_mut().await;
    }
  }

  /// Resolve when a request head that started (its first byte read while
  /// the connection waited for a request) has not become a request within
  /// `bound` (`None`: never). HTTP/1 only: pending without a head watch.
  async fn head_overdue(&self, bound: Option<Duration>) {
    let (Some(bound), Some(head)) = (bound, self.0.head.as_ref()) else {
      return std::future::pending().await;
    };
    loop {
      head.0.head_read.notified().await;
      // Time the latest head; a newer one that starts meanwhile is timed
      // from its own first byte.
      loop {
        let start = head.head_start();
        let Some(deadline) = deadline_after(head.0.base + Duration::from_nanos(start), bound) else {
          break;
        };
        tokio::time::sleep_until(deadline).await;
        if head.head_armed() || self.count() > 0 {
          // The head became a request (in flight, or done already).
          break;
        }
        if head.head_start() == start {
          return;
        }
      }
    }
  }
}

/// A response body that holds its request's place in flight until it is
/// dropped.
struct CountedBody {
  inner: ResBody,
  _in_flight: InFlightGuard,
}

impl Body for CountedBody {
  type Data = Bytes;
  type Error = Infallible;

  fn poll_frame(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
  ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
    Pin::new(&mut self.inner).poll_frame(cx)
  }

  fn is_end_stream(&self) -> bool {
    self.inner.is_end_stream()
  }

  fn size_hint(&self) -> hyper::body::SizeHint {
    self.inner.size_hint()
  }
}

/// Bind a non-blocking TCP listener for the HTTP server, registered with tokio.
/// Returns a descriptive message on failure for the caller to surface.
pub fn bind_listener(hostname: &str, port: u16) -> Result<TcpListener, String> {
  let addr = format!("{hostname}:{port}");
  let listener = std::net::TcpListener::bind(&addr).map_err(|e| format!("serve: failed to bind {addr}: {e}"))?;
  listener.set_nonblocking(true).map_err(|e| format!("serve: failed to configure listener on {addr}: {e}"))?;
  TcpListener::from_std(listener).map_err(|e| format!("serve: failed to register listener on {addr}: {e}"))
}

/// The peer on the other side of an accepted connection: a TCP peer address, or
/// a p2p peer's endpoint id. Carried onto requests and upgraded sockets so the
/// marshalling layer can expose it (`server.requestIP`, `ws.remoteAddress`).
#[derive(Clone)]
pub enum Remote {
  Ip(std::net::SocketAddr),
  Peer(String),
}

/// Spawns hyper's per-stream HTTP/2 tasks through the host's spawner,
/// which runs them on the host's (single-threaded) executor; hyper's
/// `Executor` has no `Send` bound, and the host's request futures are not
/// `Send`. Generic over the lifetime `'a` of what it spawns: a host's
/// spawner may take futures that borrow from it (a script engine's spawn
/// takes futures bound to the engine's lifetime), so it is not tied to
/// `'static`.
#[derive(Clone)]
pub struct LocalExecutor<'a>(Rc<dyn Fn(LocalTask<'a>) + 'a>);

/// A task `LocalExecutor` hands to the host's spawner.
pub type LocalTask<'a> = Pin<Box<dyn Future<Output = ()> + 'a>>;

impl<'a> LocalExecutor<'a> {
  pub fn new(spawn: impl Fn(LocalTask<'a>) + 'a) -> Self {
    LocalExecutor(Rc::new(spawn))
  }
}

impl<'a, Fut: Future<Output = ()> + 'a> hyper::rt::Executor<Fut> for LocalExecutor<'a> {
  fn execute(&self, fut: Fut) {
    (self.0)(Box::pin(fut))
  }
}

/// The HTTP version a connection is served with.
pub enum Protocol {
  Http1,
  Http2,
}

impl Protocol {
  /// The protocol of an agreed ALPN: `h2` is HTTP/2; `http/1.1`, or no
  /// ALPN at all, is HTTP/1.1.
  pub fn from_alpn(alpn: Option<&str>) -> Protocol {
    match alpn {
      Some("h2") => Protocol::Http2,
      _ => Protocol::Http1,
    }
  }
}

/// The hyper service both protocols serve: each request becomes
/// `RequestParts` (with the connection's `remote` and `peer_key`) for the
/// host's `handler`, and counts in `in_flight` until its response's body is
/// dropped.
fn service<H, Fut>(
  handler: H,
  remote: Option<Remote>,
  peer_key: Option<String>,
  wire: WireProgress,
  hold: std::sync::Weak<HoldInner>,
  in_flight: InFlight,
) -> impl Service<
  HyperRequest<Incoming>,
  Response = HyperResponse<CountedBody>,
  Error = Infallible,
  Future = impl Future<Output = Result<HyperResponse<CountedBody>, Infallible>>,
>
where
  H: Fn(RequestParts) -> Fut,
  Fut: Future<Output = Reply>,
{
  service_fn(move |req: HyperRequest<Incoming>| {
    let guard = in_flight.enter();
    let reply = handler(RequestParts::from_hyper(req, remote.clone(), peer_key.clone(), &wire, &hold));
    async move { Ok::<_, Infallible>(reply.await.0.map(|inner| CountedBody { inner, _in_flight: guard })) }
  })
}

/// Whether a connection error is the peer having hung up: an I/O error,
/// anywhere in the chain, that says the other side closed or reset the
/// connection. A server that asked the connection to close expects this.
fn peer_hung_up(e: &hyper::Error) -> bool {
  let mut source = std::error::Error::source(e);
  while let Some(err) = source {
    if let Some(io) = err.downcast_ref::<std::io::Error>() {
      return matches!(
        io.kind(),
        std::io::ErrorKind::BrokenPipe
          | std::io::ErrorKind::ConnectionReset
          | std::io::ErrorKind::ConnectionAborted
          | std::io::ErrorKind::NotConnected
          | std::io::ErrorKind::UnexpectedEof
      );
    }
    source = err.source();
  }
  false
}

/// Run a hyper connection `conn` to its end. When the server closes, or when
/// the connection was idle for the keep-alive bound, `graceful` asks the
/// connection to end: a request in flight finishes first, and an idle
/// connection closes at once, with no report. When the server then drops its
/// connections, the connection is cut where it stands. A request head that
/// did not arrive whole within the header bound of its first byte cuts the
/// connection, with a report. Closing is a handshake with the peer (an
/// HTTP/2 GOAWAY and PING, the TLS close_notify), and a peer that hangs up
/// before it ends has done what the server asked: its reset or broken pipe
/// ends the connection without a report. Every other error, and any error
/// before the ask, is reported.
async fn drive<C>(conn: C, graceful: impl FnOnce(Pin<&mut C>), logger: Logger, life: Connection, in_flight: InFlight)
where
  C: Future<Output = Result<(), hyper::Error>>,
{
  // The connection counts as open until this returns (or longer, through an
  // upgraded socket's own hold).
  let Connection { hold: _hold, mut phase, limits } = life;
  let head_overdue = || {
    let bound = limits.headers_timeout.unwrap_or_default();
    format!("[flux] serve connection error: a request's head did not arrive whole within {} ms", bound.as_millis())
  };
  tokio::pin!(conn);
  tokio::select! {
    res = conn.as_mut() => {
      if let Err(e) = res {
        logger.warn(&format!("[flux] serve connection error: {e}"));
      }
      return;
    }
    _ = wait_for_stop(&mut phase) => {}
    _ = in_flight.idle_for(limits.keep_alive_timeout) => {}
    _ = in_flight.head_overdue(limits.headers_timeout) => return logger.warn(&head_overdue()),
  }
  graceful(conn.as_mut());
  tokio::select! {
    res = conn.as_mut() => match res {
      Err(e) if !peer_hung_up(&e) => logger.warn(&format!("[flux] serve connection error: {e}")),
      _ => {}
    },
    _ = wait_for_drop(&mut phase) => {}
    _ = in_flight.head_overdue(limits.headers_timeout) => logger.warn(&head_overdue()),
  }
}

/// An HTTP/1 connection builder. Its header bound is ours (`drive`, from a
/// head's first byte), not hyper's, which counts from when the connection
/// starts to wait and so would also cut an idle connection.
fn http1_builder() -> http1::Builder {
  let mut builder = http1::Builder::new();
  builder.header_read_timeout(None);
  builder
}

/// Serve one accepted connection: run HTTP/1 with websocket upgrades, within
/// the bounds of `life` (`drive`). Generic over the request `handler` so the
/// engine-free core never names the host's (script-bound) types, and over the
/// `io` so any byte duplex serves (an accepted TCP socket, a p2p
/// connection's `ConnIo`). `remote` rides onto every request the connection
/// carries. Plain HTTP is HTTP/1.1 only (no h2c).
pub async fn serve_connection<I, H, Fut>(io: I, remote: Option<Remote>, handler: H, logger: Logger, life: Connection)
where
  I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
  H: Fn(RequestParts) -> Fut,
  Fut: Future<Output = Reply>,
{
  let wire = WireProgress::new();
  let in_flight = InFlight::new(Some(wire.clone()));
  let service = service(handler, remote, None, wire.clone(), life.hold.downgrade(), in_flight.clone());
  // with_upgrades keeps the connection alive past a 101 response so hyper can
  // hand the raw stream to the websocket tasks.
  let conn = http1_builder().serve_connection(TokioIo::new(ProgressIo::new(io, wire)), service).with_upgrades();
  drive(conn, |conn| conn.graceful_shutdown(), logger, life, in_flight).await;
}

#[cfg(feature = "p2p")]
/// Serve one p2p connection (`serve_connection` over its first bi-stream),
/// then hold the QUIC connection until the peer closes it: dropping it on
/// the heels of the final write would discard the unacknowledged tail
/// (`ConnIo::closed`). The connection counts as open until then, and a server
/// that drops its connections stops holding it.
pub async fn serve_p2p_connection<H, Fut>(
  io: crate::p2p::ConnIo,
  remote: Remote,
  handler: H,
  logger: Logger,
  life: Connection,
) where
  H: Fn(RequestParts) -> Fut,
  Fut: Future<Output = Reply>,
{
  let closed = io.closed();
  let hold = life.hold.clone();
  let mut phase = life.phase.clone();
  serve_connection(io, Some(remote), handler, logger, life).await;
  tokio::select! {
    _ = closed => {}
    _ = wait_for_drop(&mut phase) => {}
  }
  drop(hold);
}

/// Serve one accepted TCP connection over TLS. The handshake runs here, in
/// the connection's own task, bounded by `tls::HANDSHAKE_TIMEOUT`, so a
/// stalled client holds up no other connection; a failed or timed out
/// handshake is logged and drops the connection. Then the protocol agreed by
/// ALPN decides: `h2` is served by hyper's HTTP/2 server, its streams spawned
/// through `exec`; `http/1.1` (or no ALPN) as `serve_connection` does, with
/// websocket upgrades. The upgrade is HTTP/1.1 only (no RFC 8441 extended
/// CONNECT), so a browser opens its WebSocket on a separate HTTP/1.1
/// connection. Both run within the bounds of `life` (`drive`); a close during
/// the handshake drops the connection. The client certificate's key, if
/// any, rides onto every request as `peer_key`.
pub async fn serve_tls_connection<'a, H, Fut>(
  stream: TcpStream,
  config: Arc<tls::ServerConfig>,
  remote: Option<Remote>,
  handler: H,
  logger: Logger,
  mut life: Connection,
  exec: LocalExecutor<'a>,
) where
  H: Fn(RequestParts) -> Fut + 'a,
  Fut: Future<Output = Reply> + 'a,
{
  // The bytes TLS hands the socket count as the connection's progress.
  let wire = WireProgress::new();
  let accept = TlsAcceptor::from(config).accept(ProgressIo::new(stream, wire.clone()));
  // A close during the handshake drops the connection: nothing was served
  // on it yet, and a server that closed answers no new request.
  let handshake = tokio::select! {
    r = tokio::time::timeout(tls::HANDSHAKE_TIMEOUT, accept) => r,
    _ = wait_for_stop(&mut life.phase) => return,
  };
  let stream = match handshake {
    Ok(Ok(stream)) => stream,
    failed => {
      let reason = match failed {
        Ok(Err(e)) => tls::handshake_error(&e),
        _ => format!("timed out after {:?}", tls::HANDSHAKE_TIMEOUT),
      };
      let peer = match &remote {
        Some(Remote::Ip(addr)) => addr.to_string(),
        Some(Remote::Peer(id)) => id.clone(),
        None => "an unknown peer".to_string(),
      };
      logger.warn(&format!("[flux] serve TLS handshake with {peer}: {reason}"));
      return;
    }
  };
  let (_, session) = stream.get_ref();
  let protocol = Protocol::from_alpn(tls::alpn_protocol(session).as_deref());
  // The handshake's reads were no request: the connection waits for one now.
  wire.arm_head();
  let head = matches!(protocol, Protocol::Http1).then(|| wire.clone());
  let in_flight = InFlight::new(head);
  let service = service(handler, remote, tls::peer_key(session), wire, life.hold.downgrade(), in_flight.clone());
  let io = TokioIo::new(stream);
  match protocol {
    Protocol::Http2 => {
      let conn = http2::Builder::new(exec).serve_connection(io, service);
      drive(conn, |conn| conn.graceful_shutdown(), logger, life, in_flight).await;
    }
    Protocol::Http1 => {
      let conn = http1_builder().serve_connection(io, service).with_upgrades();
      drive(conn, |conn| conn.graceful_shutdown(), logger, life, in_flight).await;
    }
  }
}

/// Accept connections until the server closes, handing each accepted socket,
/// its peer and its `Connection` (counted on `shared` from here on) to
/// `on_conn`, which the marshalling layer uses to spawn a connection task.
/// Owns the accept/close `select!` and accept-error logging; the spawn
/// itself stays with the caller so the engine-free core never spawns
/// engine-bound tasks. The listener counts as open on `shared` from this
/// call (not the loop's first poll, so a close right after `serve` waits
/// for it) until the loop returns.
pub fn accept_loop<F>(
  listener: TcpListener,
  logger: Logger,
  shared: Arc<ServerShared>,
  mut on_conn: F,
) -> impl Future<Output = ()>
where
  F: FnMut(Option<Remote>, TcpStream, Connection),
{
  let listening = shared.listening();
  let mut phase = shared.subscribe();
  async move {
    let _listening = listening;
    loop {
      tokio::select! {
        accepted = listener.accept() => {
          match accepted {
            Ok((sock, _)) => {
              let remote = sock.peer_addr().ok().map(Remote::Ip);
              on_conn(remote, sock, shared.connection())
            }
            Err(e) => logger.warn(&format!("[flux] serve accept error: {e}")),
          }
        }
        _ = wait_for_stop(&mut phase) => break,
      }
    }
  }
}

#[cfg(feature = "p2p")]
/// The p2p sibling of `accept_loop`: accept the incoming connections of one
/// protocol of an endpoint (its `acceptor`) until the server closes (or the
/// endpoint does), handing each connection's first bi-stream to `on_conn` as
/// a byte duplex plus the remote peer and its `Connection`. One QUIC
/// connection carries one HTTP connection, mirroring how the dev tunnel
/// client dials (lattice/src/go/tunnel.rs). The close only stops accepting;
/// the endpoint stays open for its owner. Counted as a listener from this
/// call, as `accept_loop` is.
pub fn accept_loop_p2p<F>(
  acceptor: crate::p2p::Acceptor,
  shared: Arc<ServerShared>,
  mut on_conn: F,
) -> impl Future<Output = ()>
where
  F: FnMut(Remote, crate::p2p::ConnIo, Connection),
{
  let listening = shared.listening();
  let mut phase = shared.subscribe();
  async move {
    let _listening = listening;
    loop {
      tokio::select! {
        accepted = acceptor.next_io() => {
          match accepted {
            Some((remote, io)) => on_conn(Remote::Peer(remote), io, shared.connection()),
            None => break,
          }
        }
        _ = wait_for_stop(&mut phase) => break,
      }
    }
  }
}
