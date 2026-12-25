//! Engine-free `fetch` core.
//!
//! Sends an HTTP request with reqwest and reads the response into a plain
//! `ResponseData`. Names no scripting-engine types, and no reqwest types cross
//! its boundary either: the client is `Client`, an outgoing body is
//! `RequestBody`. The marshalling layer (flux `standards_plugins/fetch.rs`)
//! decodes the JS request, builds the request body, and turns `ResponseData`
//! into a JS `Response`. Streamed request bodies are fed through
//! `channel_request_body`, whose sender the marshalling layer drives from a
//! JS async-iterable.
//!
//! Redirects are followed here, not by reqwest (its clients are built with
//! no redirect policy): `do_fetch` runs the Fetch standard's redirect steps
//! hop by hop under the request's `RedirectMode`, each hop through the same
//! slot, cooldown and retry as a first request, and reports whether it
//! followed one (`ResponseData::redirected`). Header values cross as
//! Latin-1 text, each byte one code point (`forge::http`).

use bytes::Bytes;
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use crate::cache::Cache;
use crate::stream::{to_byte_stream, ByteStream};

/// The retained parts of an HTTP response: status, resolved url, headers, and a
/// lazily-drained body stream.
pub struct ResponseData {
  pub status: u16,
  pub status_text: String,
  /// The URL of the last hop: the request's own, or where the redirects
  /// led.
  pub url: String,
  pub headers: Vec<(String, String)>,
  pub body: ByteStream,
  /// The body's length when the response states it (`Content-Length`).
  pub body_length: Option<u64>,
  /// The response came over HTTP/2 (false for a disk hit). `HostLimits`
  /// records it per host.
  pub http2: bool,
  /// At least one redirect was followed to get here.
  pub redirected: bool,
}

/// What a fetch does with a redirect response, the Fetch standard's
/// request redirect mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectMode {
  /// Follow it, up to `REDIRECT_MAX` hops.
  Follow,
  /// Fail the fetch with a network error.
  Error,
  /// Answer with the redirect response itself (its status and `Location`
  /// readable): the server runtimes' shape, not the browsers' opaque one.
  Manual,
}

/// The most redirects a fetch follows before it fails: the Fetch
/// standard's count.
pub const REDIRECT_MAX: u32 = 20;

/// An outgoing request: what `do_fetch` and `do_fetch_cached` send.
pub struct FetchRequest {
  pub method: String,
  pub url: String,
  pub headers: Vec<(String, String)>,
  pub body: Option<RequestBody>,
  pub redirect: RedirectMode,
}

/// The HTTP client `fetch` sends through: one per engine, carrying the host's
/// `User-Agent`. Cheap to clone (the reqwest client is a shared handle), so
/// callers clone it into each request future.
#[derive(Clone)]
pub struct Client {
  inner: reqwest::Client,
}

impl Client {
  /// A client on `forge::tls`'s default config: the webpki roots, no client
  /// certificate. It follows no redirect itself: `do_fetch` does, under the
  /// request's `RedirectMode`.
  pub fn new(user_agent: &str) -> Result<Client, String> {
    Client::build(default_reqwest_builder()?, user_agent)
  }

  /// A client on a TLS config of `forge::tls` (extra roots, a client
  /// certificate, a pin).
  pub fn with_tls(user_agent: &str, config: &crate::tls::ClientConfig) -> Result<Client, String> {
    Client::build(reqwest_builder(config), user_agent)
  }

  fn build(builder: reqwest::ClientBuilder, user_agent: &str) -> Result<Client, String> {
    builder
      .user_agent(user_agent)
      .redirect(reqwest::redirect::Policy::none())
      .build()
      .map(|inner| Client { inner })
      .map_err(|e| e.to_string())
  }
}

/// A reqwest client builder on a TLS config of `forge::tls`, where every
/// reqwest client starts: `Client` here and the HTTP sources'
/// (`source::HttpSource`). Nothing outside forge builds one; lattice and
/// flux fetch through `Client`. reqwest builds no TLS config of its own: it
/// is built without a crypto provider (its `rustls-no-provider` feature),
/// and a client that built its own would panic for the lack of one. reqwest
/// sends a preconfigured config as it is, so the ALPN list is set here:
/// HTTP/2 first, then HTTP/1.1.
pub(crate) fn reqwest_builder(config: &crate::tls::ClientConfig) -> reqwest::ClientBuilder {
  let mut config = config.clone();
  config.alpn_protocols = FETCH_ALPN.iter().map(|p| p.to_vec()).collect();
  reqwest::Client::builder().tls_backend_preconfigured(config)
}

/// `reqwest_builder` on `forge::tls`'s default config.
pub(crate) fn default_reqwest_builder() -> Result<reqwest::ClientBuilder, String> {
  let config = crate::tls::client_config(&crate::tls::ClientOptions::default())?;
  Ok(reqwest_builder(&config))
}

/// The protocols a reqwest client offers by ALPN.
const FETCH_ALPN: [&[u8]; 2] = [b"h2", b"http/1.1"];

/// Why a fetch failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
  /// A network error: a transport failure, a refused redirect, a bad
  /// request. The Fetch standard's network error.
  Network(String),
  /// The request's body could not be read while it was sent: a blob over a
  /// file that changed since it was made (`blob::BlobError::NotReadable`).
  NotReadable(String),
}

impl std::fmt::Display for FetchError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      FetchError::Network(message) | FetchError::NotReadable(message) => f.write_str(message),
    }
  }
}

impl std::error::Error for FetchError {}

impl From<String> for FetchError {
  fn from(message: String) -> FetchError {
    FetchError::Network(message)
  }
}

/// A failed request: the blob read that stopped the body when the body
/// recorded one (`failure`, which every transport keeps, where the error
/// chain loses it over HTTP/2), else a network error as one message:
/// reqwest's own ("error sending request for url (..)") says nothing of the
/// cause, so the sources follow it, each once (`tls::error_chain_message`,
/// which renders a TLS error of our verifiers).
fn fetch_error(e: &reqwest::Error, failure: Option<&crate::http::BodyFailure>) -> FetchError {
  let recorded = failure.and_then(|failure| failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
  match recorded {
    Some(crate::blob::BlobError::NotReadable(message)) => FetchError::NotReadable(message),
    _ => FetchError::Network(crate::tls::error_chain_message(e)),
  }
}

/// An outgoing request body: buffered bytes (`bytes`), a blob (`blob`), a
/// native byte stream (`stream`), or the streamed side of
/// `channel_request_body`.
pub struct RequestBody(BodyKind);

enum BodyKind {
  Bytes(Bytes),
  Blob(crate::blob::Blob),
  Stream(reqwest::Body),
}

impl RequestBody {
  pub fn bytes(bytes: impl Into<Bytes>) -> RequestBody {
    RequestBody(BodyKind::Bytes(bytes.into()))
  }

  /// A body of a blob's bytes, read as it is sent (a file part from disk)
  /// and sent with a `Content-Length`: many servers refuse a chunked
  /// upload.
  pub fn blob(blob: crate::blob::Blob) -> RequestBody {
    match blob.as_single_bytes() {
      Some(bytes) => RequestBody::bytes(bytes),
      None => RequestBody(BodyKind::Blob(blob)),
    }
  }

  /// A body read from `stream` as it is sent (chunked).
  pub fn stream(stream: ByteStream) -> RequestBody {
    RequestBody(BodyKind::Stream(reqwest::Body::wrap_stream(stream)))
  }

  /// The same body again, for a redirect that sends it once more: buffered
  /// bytes and a blob can be (shared, not copied), a stream cannot.
  pub fn try_clone(&self) -> Option<RequestBody> {
    match &self.0 {
      BodyKind::Bytes(bytes) => Some(RequestBody(BodyKind::Bytes(bytes.clone()))),
      BodyKind::Blob(blob) => Some(RequestBody(BodyKind::Blob(blob.clone()))),
      BodyKind::Stream(_) => None,
    }
  }

  /// The body as reqwest sends it, and where a blob body records a failed
  /// read.
  fn into_reqwest(self) -> (reqwest::Body, Option<crate::http::BodyFailure>) {
    match self.0 {
      BodyKind::Bytes(bytes) => (reqwest::Body::from(bytes), None),
      BodyKind::Blob(blob) => {
        let failure = crate::http::BodyFailure::default();
        let body = crate::http::SizedBody::recording(blob.stream(), blob.size(), failure.clone());
        (reqwest::Body::wrap(body), Some(failure))
      }
      BodyKind::Stream(body) => (body, None),
    }
  }
}

/// Bridges the mpsc receiver fed by the marshalling layer into a `futures`
/// stream so reqwest can send it as a streamed (chunked) request body. The
/// mirror of forge/http's `ChannelBody`, but for `futures::Stream` rather than
/// `hyper::Body`.
struct ChunkStream {
  rx: mpsc::Receiver<Vec<u8>>,
}

impl Stream for ChunkStream {
  type Item = Result<Bytes, io::Error>;

  fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    self.rx.poll_recv(cx).map(|chunk| chunk.map(|c| Ok(Bytes::from(c))))
  }
}

/// Build a streamed request body and the sender that feeds it. The producer
/// (the marshalling layer's pump over a JS async-iterable) sends chunks;
/// dropping the sender ends the body. Mirrors forge/http's `channel_body`.
pub fn channel_request_body() -> (mpsc::Sender<Vec<u8>>, RequestBody) {
  let (tx, rx) = mpsc::channel::<Vec<u8>>(16);
  (tx, RequestBody(BodyKind::Stream(reqwest::Body::wrap_stream(ChunkStream { rx }))))
}

/// Send one HTTP request and read the response into a `ResponseData`, with
/// no per-host limit and no retry: lattice's dev-server proxy, which funnels
/// every host into one, and its asset fetch from the dev server send
/// through this. Everything else sends through `do_fetch`. The `body` may be
/// buffered (`RequestBody::bytes`) or streamed (`channel_request_body`);
/// `None` sends no body.
pub async fn send(
  client: &Client,
  method: &str,
  url: &str,
  headers: Vec<(String, String)>,
  body: Option<RequestBody>,
) -> Result<ResponseData, FetchError> {
  let client = &client.inner;
  let mut req = match method {
    "GET" => client.get(url),
    "POST" => client.post(url),
    "PUT" => client.put(url),
    "DELETE" => client.delete(url),
    "PATCH" => client.patch(url),
    "HEAD" => client.head(url),
    _ => client.request(method.parse().map_err(|_| format!("invalid HTTP method: {method}"))?, url),
  };

  for (key, val) in &headers {
    let name = crate::http::header_name(key)?;
    let value = crate::http::header_value_bytes(val).map_err(|e| format!("{key}: {e}"))?;
    req = req.header(name, value);
  }
  // The codings `decoded` takes off, offered unless the request names its
  // own (`identity` asks for none).
  if header_of(&headers, "accept-encoding").is_none() {
    req = req.header(reqwest::header::ACCEPT_ENCODING, ACCEPT_ENCODING);
  }

  let mut failure = None;
  if let Some(body) = body {
    let (body, recorded) = body.into_reqwest();
    failure = recorded;
    req = req.body(body);
  }

  let resp = req.send().await.map_err(|e| fetch_error(&e, failure.as_ref()))?;
  let status = resp.status();
  let resp_url = resp.url().to_string();
  let resp_headers = crate::http::header_pairs(resp.headers());
  let http2 = resp.version() == reqwest::Version::HTTP_2;
  let stated_length = resp.content_length();
  // Streamed by default: the body is read lazily as JS consumes it (text/bytes/
  // json drain it; response.body iterates it), rather than buffered up front.
  let body: ByteStream = to_byte_stream(resp.bytes_stream());
  // A coded body is decoded as it is read, and its stated length is the
  // coded one, so the length of what is read is unknown.
  let (body, body_length) = match decoding_of(&resp_headers) {
    Decoding::Raw => (body, stated_length),
    decoding => (decoded(body, decoding), None),
  };

  Ok(ResponseData {
    status: status.as_u16(),
    // The canonical reason phrase for the code. reqwest/http does not retain the
    // wire reason phrase, so this is derived from the status (covers all standard
    // codes; empty for non-standard ones).
    status_text: status.canonical_reason().unwrap_or("").to_string(),
    url: resp_url,
    headers: resp_headers,
    body,
    body_length,
    http2,
    redirected: false,
  })
}

/// Send an HTTP request through the per-host limits, following its
/// redirects under `request.redirect` (see `RedirectMode`). Each hop is one
/// `fetch_once`: its own host's slot, cooldown and 429 retry, as a first
/// request has. A redirect response's body is dropped (and its slot freed)
/// before the next hop. `Err` is a network error: a transport failure, a
/// redirect under `RedirectMode::Error`, more than `REDIRECT_MAX` hops, or
/// a hop the standard refuses (see `next_hop`).
pub async fn do_fetch(
  client: &Client,
  limits: &HostLimits,
  slot: bool,
  request: FetchRequest,
) -> Result<ResponseData, FetchError> {
  let FetchRequest { mut method, mut url, mut headers, mut body, redirect } = request;
  let mut hops: u32 = 0;
  loop {
    // Taken before the send consumes the body: what a hop that keeps the
    // body sends again.
    let resend = body.as_ref().and_then(RequestBody::try_clone);
    let has_body = body.is_some();
    let mut resp = fetch_once(client, limits, slot, &method, &url, headers.clone(), body.take()).await?;
    // Any redirect status is refused under "error", with a `Location` or
    // without; "manual" hands it on; "follow" follows one that has one.
    if crate::status::is_redirect(resp.status) && redirect == RedirectMode::Error {
      return Err(
        format!("fetch: {url} answered with a redirect, and the request's redirect mode is \"error\"").into(),
      );
    }
    let location = match crate::status::is_redirect(resp.status) {
      true => header_of(&resp.headers, "location"),
      false => None,
    };
    let Some(location) = location.filter(|_| redirect == RedirectMode::Follow) else {
      resp.redirected = hops > 0;
      return Ok(resp);
    };
    if hops == REDIRECT_MAX {
      return Err(format!("fetch: more than {REDIRECT_MAX} redirects, the last to {location}").into());
    }
    let next = next_hop(&url, &method, &headers, has_body, resend.is_some(), resp.status, &location)?;
    drop(resp);
    hops += 1;
    url = next.url;
    method = next.method;
    headers = next.headers;
    body = if next.keep_body { resend } else { None };
  }
}

/// The `Content-Length` of `headers`, when it is one number.
fn content_length(headers: &[(String, String)]) -> Option<u64> {
  header_of(headers, "content-length").and_then(|value| value.trim().parse().ok())
}

/// The `Accept-Encoding` a request sends when it names none: the codings
/// `decoded` handles.
const ACCEPT_ENCODING: &str = "gzip, deflate, br";

/// A content coding this client decodes (`decoding_of`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentCoding {
  /// `gzip`, or its alias `x-gzip`.
  Gzip,
  /// `deflate`: the zlib format, or raw deflate as the browsers take it.
  Deflate,
  /// `br`: Brotli, RFC 7932.
  Br,
}

/// The most codings a body may list to be decoded: more than any server
/// applies, and each one is a decoder held for the body's life (a Brotli
/// window is up to 16 MiB). A longer list fails the read.
pub const CONTENT_CODINGS_MAX: usize = 4;

/// How a response body is decoded, from its `Content-Encoding`
/// (`decoding_of`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decoding {
  /// No coding, only `identity`, or a coding this client does not know
  /// somewhere in the list: the body is passed on as it came, as Chromium
  /// does.
  Raw,
  /// The codings to take off, in the order the server applied them: the
  /// last one is taken off first.
  Codings(Vec<ContentCoding>),
  /// More than `CONTENT_CODINGS_MAX` codings: the read fails. Holds the
  /// count.
  TooMany(usize),
}

/// How the body of a response with `headers` is decoded: every
/// `Content-Encoding` line joined into one list (a list may be split over
/// several lines, RFC 9110 5.3), its codings matched case-insensitively,
/// `identity` and empty entries skipped.
pub fn decoding_of(headers: &[(String, String)]) -> Decoding {
  let mut codings = Vec::new();
  let lines = headers.iter().filter(|(key, _)| key.eq_ignore_ascii_case("content-encoding"));
  for name in lines.flat_map(|(_, value)| value.split(',')) {
    let coding = match name.trim().to_ascii_lowercase().as_str() {
      "" | "identity" => continue,
      "gzip" | "x-gzip" => ContentCoding::Gzip,
      "deflate" => ContentCoding::Deflate,
      "br" => ContentCoding::Br,
      _ => return Decoding::Raw,
    };
    codings.push(coding);
  }
  match codings.len() {
    0 => Decoding::Raw,
    n if n > CONTENT_CODINGS_MAX => Decoding::TooMany(n),
    _ => Decoding::Codings(codings),
  }
}

/// `body` decoded as `decoding` says while it is read, the Fetch standard's
/// content decoding: one decoder per coding, the one of the coding applied
/// last reading the body and each of the others reading the one before it.
/// Each piece is at most `compression::OUTPUT_CHUNK_BYTES`, so a small body
/// that inflates to a lot never runs ahead of its reader (and a whole-body
/// read stops at its `maxBytes` on the decoded size). As lenient as the
/// browsers (`Codec::lenient_decoder`, `BrotliDecoder`): every member of a
/// multi-member gzip body, raw deflate under `deflate`, bytes after the last
/// member or the end of the br stream ignored. Corrupt or cut-short coded
/// data, and a list over `CONTENT_CODINGS_MAX`, are an error of the stream.
/// An empty body (a `HEAD`, a 204) decodes to nothing.
pub fn decoded(body: ByteStream, decoding: Decoding) -> ByteStream {
  decoded_bounded(body, decoding, CODED_BYTES_WITHOUT_OUTPUT_MAX)
}

/// `decoded`, failing once more than `coded_max` coded bytes decoded to
/// nothing (`CODED_BYTES_WITHOUT_OUTPUT_MAX` in `decoded`; the tests take a
/// small one).
pub(crate) fn decoded_bounded(body: ByteStream, decoding: Decoding, coded_max: u64) -> ByteStream {
  use crate::compression::{BrotliDecoder, Codec, Format};
  let codings = match decoding {
    Decoding::Raw => return body,
    Decoding::Codings(codings) => codings,
    Decoding::TooMany(count) => {
      let message = format!("the body's content coding: {count} codings, more than {CONTENT_CODINGS_MAX}");
      return Box::pin(FailedStream(Some(io::Error::other(message))));
    }
  };
  // One step count and one count of coded bytes for the whole chain: the
  // outermost stage resets them.
  let steps = Arc::new(AtomicUsize::new(0));
  let coded = Arc::new(AtomicU64::new(0));
  let last = codings.len() - 1;
  codings.iter().rev().enumerate().fold(body, |inner, (at, coding)| {
    let decoder = match coding {
      ContentCoding::Gzip => Decoder::Flate(Codec::lenient_decoder(Format::Gzip)),
      ContentCoding::Deflate => Decoder::Flate(Codec::lenient_decoder(Format::Deflate)),
      ContentCoding::Br => Decoder::Brotli(BrotliDecoder::new()),
    };
    Box::pin(DecodedStream {
      inner: Some(inner),
      decoder,
      input_seen: false,
      input_ended: false,
      finished: false,
      done: false,
      steps: steps.clone(),
      coded: coded.clone(),
      coded_max,
      innermost: at == 0,
      outermost: at == last,
    })
  })
}

/// The most decoder steps one read of a decoded body takes, over every
/// coding of its chain together. A step yields at most
/// `compression::OUTPUT_CHUNK_BYTES`, often nothing (input a later coding
/// skips, a header still arriving); past this many the stream wakes itself
/// and returns `Pending`, so the task reading it lets the others on its
/// thread run (timers, an abort, the read cap) before it goes on.
pub(crate) const DECODE_STEPS_PER_POLL: usize = 16;

/// The most coded bytes a body may take in while its decoding yields
/// nothing: past it the read fails. Coded data can decode to nothing for
/// good (Brotli padding metablocks, empty deflate blocks), and without this
/// bound such a body keeps a core busy for as long as the peer sends. The
/// whole-body read cap, far above what a legitimate body holds before its
/// first decoded byte (a 16 MiB Brotli metadata block, a 128 KiB gzip
/// header).
const CODED_BYTES_WITHOUT_OUTPUT_MAX: u64 = crate::stream::BODY_READ_MAX_BYTES;

/// A stream that fails once with its error, then ends.
struct FailedStream(Option<io::Error>);

impl Stream for FailedStream {
  type Item = Result<Bytes, io::Error>;

  fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    Poll::Ready(self.get_mut().0.take().map(Err))
  }
}

/// The decoder of one content coding: both step alike.
enum Decoder {
  Flate(crate::compression::Codec),
  Brotli(crate::compression::BrotliDecoder),
}

impl Decoder {
  fn pending(&self) -> bool {
    match self {
      Decoder::Flate(codec) => codec.pending(),
      Decoder::Brotli(decoder) => decoder.pending(),
    }
  }

  fn ended(&self) -> bool {
    match self {
      Decoder::Flate(codec) => codec.ended(),
      Decoder::Brotli(decoder) => decoder.ended(),
    }
  }

  fn step(&mut self, step: crate::compression::Step) -> Result<Vec<u8>, String> {
    match self {
      Decoder::Flate(codec) => codec.step(step),
      Decoder::Brotli(decoder) => decoder.step(step),
    }
  }
}

struct DecodedStream {
  /// The coded input: the body, or the stage of the coding applied after
  /// this one. Dropped once this stage is done, so a body whose rest is
  /// ignored is not read on.
  inner: Option<ByteStream>,
  decoder: Decoder,
  /// A byte of coded input arrived.
  input_seen: bool,
  /// The coded input ended.
  input_ended: bool,
  /// `Finish` was stepped.
  finished: bool,
  /// The stream ended, or failed.
  done: bool,
  /// The decoder steps the chain took in this read (`DECODE_STEPS_PER_POLL`).
  steps: Arc<AtomicUsize>,
  /// The coded bytes the innermost stage took since the outermost last
  /// yielded a decoded byte (`CODED_BYTES_WITHOUT_OUTPUT_MAX`).
  coded: Arc<AtomicU64>,
  /// The bound on `coded`.
  coded_max: u64,
  /// The stage that reads the body itself: it counts `coded`.
  innermost: bool,
  /// The stage the reader polls: it starts each read's step count, and
  /// restarts `coded` when it yields.
  outermost: bool,
}

impl DecodedStream {
  /// One decoder step; an error ends the stream.
  fn step(&mut self, step: crate::compression::Step) -> Result<Vec<u8>, io::Error> {
    self.steps.fetch_add(1, Ordering::Relaxed);
    self.decoder.step(step).map_err(|e| {
      self.end();
      io::Error::other(format!("the body's content coding: {e}"))
    })
  }

  /// The stream is done: the input is dropped, unread.
  fn end(&mut self) {
    self.done = true;
    self.inner = None;
  }
}

impl Stream for DecodedStream {
  type Item = Result<Bytes, io::Error>;

  fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    use crate::compression::Step;
    let this = self.get_mut();
    if this.outermost {
      this.steps.store(0, Ordering::Relaxed);
    }
    loop {
      if this.done {
        return Poll::Ready(None);
      }
      // The stream ended for good: what follows is not read.
      if this.decoder.ended() && !this.decoder.pending() {
        this.end();
        return Poll::Ready(None);
      }
      if this.steps.load(Ordering::Relaxed) >= DECODE_STEPS_PER_POLL {
        cx.waker().wake_by_ref();
        return Poll::Pending;
      }
      let step = if this.decoder.pending() {
        Step::Next
      } else if this.finished {
        this.end();
        return Poll::Ready(None);
      } else if this.input_ended {
        this.finished = true;
        if !this.input_seen {
          this.end();
          return Poll::Ready(None);
        }
        Step::Finish
      } else {
        let Some(inner) = this.inner.as_mut() else {
          this.input_ended = true;
          continue;
        };
        match inner.as_mut().poll_next(cx) {
          Poll::Pending => return Poll::Pending,
          Poll::Ready(None) => {
            this.input_ended = true;
            this.inner = None;
            continue;
          }
          Poll::Ready(Some(Err(e))) => {
            this.end();
            return Poll::Ready(Some(Err(e)));
          }
          Poll::Ready(Some(Ok(chunk))) => {
            this.input_seen |= !chunk.is_empty();
            if this.innermost {
              let taken = this.coded.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64;
              if taken > this.coded_max {
                this.end();
                let message = format!("the body's content coding: {taken} coded bytes decoded to nothing");
                return Poll::Ready(Some(Err(io::Error::other(message))));
              }
            }
            Step::Push(chunk.to_vec())
          }
        }
      };
      match this.step(step) {
        Ok(out) if out.is_empty() => continue,
        Ok(out) => {
          if this.outermost {
            this.coded.store(0, Ordering::Relaxed);
          }
          return Poll::Ready(Some(Ok(Bytes::from(out))));
        }
        Err(e) => return Poll::Ready(Some(Err(e))),
      }
    }
  }
}

/// The value of the header `name` (lower case) in `headers`.
fn header_of(headers: &[(String, String)], name: &str) -> Option<String> {
  headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.clone())
}

/// The headers that describe a request body, dropped with the body when a
/// redirect turns the request into a `GET` (the standard's request-body-
/// header names, and the length).
const BODY_HEADERS: [&str; 5] =
  ["content-encoding", "content-language", "content-location", "content-type", "content-length"];

/// The credential headers a hop to another origin drops: the list reqwest
/// dropped when it followed redirects (a superset of the standard's
/// `Authorization`), so no hop sends more than a hop did then.
const CREDENTIAL_HEADERS: [&str; 5] = ["authorization", "cookie", "cookie2", "proxy-authorization", "www-authenticate"];

/// The request a redirect leads to.
#[derive(Debug, PartialEq, Eq)]
pub struct Hop {
  pub url: String,
  pub method: String,
  pub headers: Vec<(String, String)>,
  /// The body goes along (sent again); false when the hop dropped it.
  pub keep_body: bool,
}

/// The Fetch standard's HTTP-redirect steps for one hop: the request at
/// `url` (with `method` and `headers`, and a body when `has_body`, which
/// can be sent again when `resendable`) was answered with redirect
/// `status` to `location`. `Err` is the network error the standard makes
/// of it: a location that is no URL or not `http(s)`, or a body that cannot
/// be sent again where the hop keeps it.
pub fn next_hop(
  url: &str,
  method: &str,
  headers: &[(String, String)],
  has_body: bool,
  resendable: bool,
  status: u16,
  location: &str,
) -> Result<Hop, String> {
  let Some(next) = crate::url::parse(location, Some(url)) else {
    return Err(format!("fetch: the redirect location {location:?} is no URL"));
  };
  if next.protocol != "http:" && next.protocol != "https:" {
    return Err(format!("fetch: a redirect to {} is not followed (http and https only)", next.href));
  }
  // A request URL never carries credentials (`new Request` refuses one), so
  // a redirect does not bring them in.
  if next.has_credentials() {
    return Err("fetch: a redirect to a URL with credentials is not followed".to_string());
  }
  if status != 303 && has_body && !resendable {
    return Err(format!("fetch: a {status} redirect cannot send a streamed body again"));
  }
  let mut method = method.to_string();
  let mut headers = headers.to_vec();
  let mut keep_body = has_body;
  let to_get =
    (matches!(status, 301 | 302) && method == "POST") || (status == 303 && method != "GET" && method != "HEAD");
  if to_get {
    method = "GET".to_string();
    keep_body = false;
    headers.retain(|(name, _)| !BODY_HEADERS.iter().any(|dropped| name.eq_ignore_ascii_case(dropped)));
  }
  let same_origin = crate::url::parse(url, None).is_some_and(|current| current.origin == next.origin);
  if !same_origin {
    headers.retain(|(name, _)| !CREDENTIAL_HEADERS.iter().any(|dropped| name.eq_ignore_ascii_case(dropped)));
  }
  Ok(Hop { url: next.href, method, headers, keep_body })
}

/// Send one HTTP request through the per-host limits: take a slot on the
/// host (see `HostLimits::acquire`), send, and record the response's HTTP
/// version for the host. A 429 puts the host on cooldown (Retry-After when
/// sent, jittered exponential otherwise); a body-less `GET` or `HEAD` then
/// retries up to `RETRY_LIMIT` times, and any other request hands the 429
/// to the caller (a body cannot be replayed, and repeating another method
/// is the caller's decision). The slot rides the response body and frees
/// when the body ends or its consumer drops it. With `slot` false the
/// request takes no slot but still waits out the host's cooldown: the
/// cooldown spares the server, the slot spares the app's other requests.
async fn fetch_once(
  client: &Client,
  limits: &HostLimits,
  slot: bool,
  method: &str,
  url: &str,
  headers: Vec<(String, String)>,
  body: Option<RequestBody>,
) -> Result<ResponseData, FetchError> {
  let host = host_key(url);
  let permit = match &host {
    Some(host) if slot => limits.acquire(host).await,
    Some(host) => {
      limits.cooled(host).await;
      None
    }
    // An unparsable url: skip the limit and let send produce the error.
    None => None,
  };
  let can_retry = body.is_none() && (method == "GET" || method == "HEAD");
  let mut attempt: u32 = 0;
  let mut resp = send(client, method, url, headers.clone(), body).await?;
  loop {
    if let Some(host) = &host {
      limits.record(host, resp.http2);
    }
    if resp.status != 429 {
      break;
    }
    let delay = match retry_after(&resp.headers) {
      // "Come back much later": no host-wide pause, the caller gets the 429.
      Some(after) if after > RETRY_AFTER_MAX => break,
      Some(after) => after,
      None => jittered_backoff(attempt),
    };
    if let Some(host) = &host {
      limits.cooldown(host, delay);
    }
    if !can_retry || attempt == RETRY_LIMIT {
      break;
    }
    // Sleep it out while holding the slot, when this request has one (see
    // `acquire`): the other requests queue behind the cooldown instead of
    // taking over the freed slot.
    tokio::time::sleep(delay).await;
    attempt += 1;
    resp = send(client, method, url, headers.clone(), None).await?;
  }
  if let Some(permit) = permit {
    resp.body = with_permit(resp.body, permit);
  }
  Ok(resp)
}

/// Per-host concurrency cap for every `do_fetch`, the browser model for
/// HTTP/1.1: uncoordinated fetch floods (one per mounted image) slow every
/// transfer, open a connection each and get clients rate-limited. Disk hits
/// bypass the limit. A host whose last response came over HTTP/2 skips the
/// cap: its requests share one connection, and the server's stream limit is
/// the cap. A host is capped until its first response says otherwise.
///
/// A slot is an open request to a host, whatever opened it: a media source
/// (`source::HttpSource`) takes one as a fetch does.
///
/// A permit is an async RAII value: waiters are pending futures (nothing
/// blocks), and the permit rides the response body stream so it releases when
/// the body completes or its consumer drops it.
///
/// Concurrency alone does not bound the request *rate* (six fast transfers
/// recycling is still tens of requests per second), so a host also carries a
/// cooldown: a 429 pauses the whole host (see `cooldown`), and `acquire`
/// waits it out before letting a request start.
///
/// The cap is the app's to change (`set_limit`): a default for every host,
/// and an override per host beside it.
///
/// One per app, shared by every engine (the root and its isolates) and every
/// client, so a server sees one app, not one per thread or per client. It is
/// `Send + Sync`: its locks guard plain state and are never held across an
/// await.
pub struct HostLimits {
  hosts: Mutex<Hosts>,
}

/// The default cap and the hosts seen so far. A host's state is made on
/// first sight with the default of that moment.
struct Hosts {
  /// The cap of a host with no override; `None` is unlimited.
  default: Option<usize>,
  map: HashMap<String, Arc<HostState>>,
}

struct HostState {
  slots: Mutex<Slots>,
  cooldown_until: Mutex<Option<Instant>>,
  /// The host's last response came over HTTP/2.
  multiplexed: AtomicBool,
}

/// A host's cap.
struct Slots {
  /// Set by `set_limit` for this host: a new default leaves the host alone.
  overridden: bool,
  /// The slots of a finite cap; `None` while the host is unlimited.
  pool: Option<Arc<Pool>>,
}

/// The slots of a finite cap. A raised cap adds permits at once. A lowered
/// one forgets what is free at once (`forget_permits`) and owes the rest: a
/// permit that comes back to a pool that owes is forgotten by the acquire
/// that takes it, which then waits on. So the slots in use never exceed the
/// new cap once the requests open before the change have ended.
struct Pool {
  semaphore: Arc<Semaphore>,
  ledger: Mutex<Ledger>,
}

struct Ledger {
  cap: usize,
  /// Permits still to forget as they come back.
  owed: usize,
}

impl Pool {
  fn new(cap: usize) -> Arc<Pool> {
    Arc::new(Pool { semaphore: Arc::new(Semaphore::new(cap)), ledger: Mutex::new(Ledger { cap, owed: 0 }) })
  }

  fn ledger(&self) -> std::sync::MutexGuard<'_, Ledger> {
    self.ledger.lock().expect("host slots ledger poisoned")
  }

  fn resize(&self, cap: usize) {
    let mut ledger = self.ledger();
    if cap > ledger.cap {
      let more = cap - ledger.cap;
      let repaid = more.min(ledger.owed);
      ledger.owed -= repaid;
      self.semaphore.add_permits(more - repaid);
    } else {
      let fewer = ledger.cap - cap;
      let forgotten = self.semaphore.forget_permits(fewer);
      ledger.owed += fewer - forgotten;
    }
    ledger.cap = cap;
  }

  /// A permit, once one is free and nothing is owed. `None` when the pool
  /// closed while this waited: its host went unlimited.
  async fn acquire(&self) -> Option<OwnedSemaphorePermit> {
    loop {
      let permit = self.semaphore.clone().acquire_owned().await.ok()?;
      let owes = {
        let mut ledger = self.ledger();
        let owes = ledger.owed > 0;
        if owes {
          ledger.owed -= 1;
        }
        owes
      };
      if !owes {
        return Some(permit);
      }
      permit.forget();
    }
  }
}

impl Slots {
  fn new(limit: Option<usize>) -> Slots {
    Slots { overridden: false, pool: limit.map(Pool::new) }
  }

  fn limit(&self) -> Option<usize> {
    self.pool.as_ref().map(|pool| pool.ledger().cap)
  }

  /// Change the cap. Unlimited closes the pool, which frees its waiters; a
  /// finite cap after unlimited starts a fresh pool, which does not count
  /// the requests already open.
  fn set(&mut self, limit: Option<usize>) {
    self.pool = match (self.pool.take(), limit) {
      (Some(pool), Some(cap)) => {
        pool.resize(cap);
        Some(pool)
      }
      (Some(pool), None) => {
        pool.semaphore.close();
        None
      }
      (None, limit) => limit.map(Pool::new),
    };
  }
}

impl HostState {
  fn new(limit: Option<usize>) -> HostState {
    HostState {
      slots: Mutex::new(Slots::new(limit)),
      cooldown_until: Mutex::new(None),
      multiplexed: AtomicBool::new(false),
    }
  }

  fn slots(&self) -> std::sync::MutexGuard<'_, Slots> {
    self.slots.lock().expect("host slots lock poisoned")
  }

  fn cooldown_until(&self) -> Option<Instant> {
    *self.cooldown_until.lock().expect("host cooldown lock poisoned")
  }

  /// Wait out an active cooldown, however often it is extended meanwhile.
  async fn cooled(&self) {
    loop {
      match self.cooldown_until() {
        Some(until) if until > Instant::now() => tokio::time::sleep_until(until).await,
        _ => return,
      }
    }
  }
}

/// The largest finite per-host cap: the semaphore's own maximum. A caller
/// that takes caps from outside checks against it (`set_limit` clamps).
pub const MAX_HOST_LIMIT: usize = Semaphore::MAX_PERMITS;

/// A cap as the semaphore can hold it: at least one slot (a cap of 0 would
/// stall the host for good), at most `MAX_HOST_LIMIT`.
fn valid_cap(limit: Option<usize>) -> Option<usize> {
  limit.map(|cap| cap.clamp(1, MAX_HOST_LIMIT))
}

impl HostLimits {
  pub fn new(max_per_host: usize) -> Self {
    Self { hosts: Mutex::new(Hosts { default: valid_cap(Some(max_per_host)), map: HashMap::new() }) }
  }

  fn hosts(&self) -> std::sync::MutexGuard<'_, Hosts> {
    self.hosts.lock().expect("host limits lock poisoned")
  }

  /// The state of `host`, cloned out of the map: the map lock is released
  /// before the caller awaits anything.
  fn state(&self, host: &str) -> Arc<HostState> {
    let mut hosts = self.hosts();
    let default = hosts.default;
    hosts.map.entry(host.to_string()).or_insert_with(|| Arc::new(HostState::new(default))).clone()
  }

  /// The cap of `host` (a `host_key`), or the default without one. `None`
  /// is unlimited. A host not seen yet reads the default.
  pub fn limit(&self, host: Option<&str>) -> Option<usize> {
    let hosts = self.hosts();
    match host.and_then(|host| hosts.map.get(host)) {
      Some(state) => state.slots().limit(),
      None => hosts.default,
    }
  }

  /// Set the cap of `host` (a `host_key`), an override that a later default
  /// leaves alone; or, without a host, the default: the cap of every host
  /// with no override, seen so far or later. `None` is unlimited: `acquire`
  /// takes no slot on such a host, as on an HTTP/2 one, and its waiters go
  /// at once. A raised cap frees waiters at once. A lowered cap takes effect
  /// as slots free up: requests already open keep theirs, and new ones wait
  /// until the open ones are within the new cap. A finite cap on a host that
  /// was unlimited starts afresh: the requests open since do not count. A
  /// cap of 0 is taken as 1.
  pub fn set_limit(&self, host: Option<&str>, limit: Option<usize>) {
    let limit = valid_cap(limit);
    let mut hosts = self.hosts();
    match host {
      Some(host) => {
        let default = hosts.default;
        let state = hosts.map.entry(host.to_string()).or_insert_with(|| Arc::new(HostState::new(default)));
        let mut slots = state.slots();
        slots.overridden = true;
        slots.set(limit);
      }
      None => {
        hosts.default = limit;
        for state in hosts.map.values() {
          let mut slots = state.slots();
          if !slots.overridden {
            slots.set(limit);
          }
        }
      }
    }
  }

  /// Wait for a slot on `host`, then for any active cooldown. The returned
  /// permit frees the slot on drop; an HTTP/2 or unlimited host takes no
  /// slot (`None`) but still waits out the cooldown. The permit is held
  /// through the cooldown sleep on purpose: a 429'd host drains to idle and
  /// stays paused, instead of freed slots re-flooding it the moment their
  /// transfers finish.
  pub async fn acquire(&self, host: &str) -> Option<OwnedSemaphorePermit> {
    let state = self.state(host);
    let pool = match state.multiplexed.load(Ordering::Relaxed) {
      true => None,
      false => state.slots().pool.clone(),
    };
    let permit = match pool {
      Some(pool) => pool.acquire().await,
      None => None,
    };
    state.cooled().await;
    permit
  }

  /// Wait out any active cooldown on `host` without taking a slot: a request
  /// that opted out of the cap still spares a server that asked for a pause.
  pub async fn cooled(&self, host: &str) {
    self.state(host).cooled().await;
  }

  /// Record the HTTP version of a response from `host`. The last response
  /// wins: a host that moves back to HTTP/1.1 is capped from its next
  /// request on. A burst that starts before the first response records
  /// HTTP/2 is capped once more, which is harmless.
  pub fn record(&self, host: &str, http2: bool) {
    self.state(host).multiplexed.store(http2, Ordering::Relaxed);
  }

  /// Pause new requests to `host` for `delay`. Extends, never shortens, an
  /// active cooldown: concurrent 429s each report a delay and the furthest
  /// one wins.
  pub fn cooldown(&self, host: &str, delay: Duration) {
    let state = self.state(host);
    let until = Instant::now() + delay;
    let mut current = state.cooldown_until.lock().expect("host cooldown lock poisoned");
    if current.is_none_or(|current| until > current) {
      *current = Some(until);
    }
  }
}

/// The per-host key: host plus effective port, so `http://x` and `https://x`
/// count as the same endpoint family only when their ports match. `None`
/// for a value that is no URL with a host.
pub fn host_key(url: &str) -> Option<String> {
  let parsed = reqwest::Url::parse(url).ok()?;
  let host = parsed.host_str()?;
  match parsed.port_or_known_default() {
    Some(port) => Some(format!("{host}:{port}")),
    None => Some(host.to_string()),
  }
}

/// The per-host key an app names: a URL (its `host_key`), or a
/// `host:port` key itself, its host normalized as a URL's is (lowercased).
/// A key names its port, since a bare host could be either scheme's.
/// `None` for anything else.
pub fn parse_host_key(value: &str) -> Option<String> {
  if value.contains("://") {
    return host_key(value);
  }
  let (_, port) = value.rsplit_once(':')?;
  let port: u16 = port.parse().ok()?;
  let parsed = reqwest::Url::parse(&format!("http://{value}")).ok()?;
  // Nothing beside the host and port: "user@host:80" or "host:80/x" is no key.
  let bare = parsed.username().is_empty()
    && parsed.password().is_none()
    && parsed.path() == "/"
    && parsed.query().is_none()
    && parsed.fragment().is_none();
  match bare {
    true => Some(format!("{}:{port}", parsed.host_str()?)),
    false => None,
  }
}

/// `body` holding `permit` for as long as it lives: the slot frees when the
/// body ends or its consumer drops it.
pub fn with_permit(body: ByteStream, permit: OwnedSemaphorePermit) -> ByteStream {
  Box::pin(LimitedStream { inner: body, _permit: permit })
}

/// Carries the host permit for the lifetime of the response body.
struct LimitedStream {
  inner: ByteStream,
  _permit: OwnedSemaphorePermit,
}

impl Stream for LimitedStream {
  type Item = Result<Bytes, io::Error>;

  fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    self.get_mut().inner.as_mut().poll_next(cx)
  }
}

/// Disk-cache policy for `do_fetch_cached`. The uncached default is the
/// caller using plain `do_fetch` instead.
#[derive(Clone, Copy, PartialEq)]
pub enum CacheMode {
  /// Serve from disk if present, otherwise fetch and store. No freshness
  /// model: the entry lives until evicted.
  ForceCache,
  /// Fetch fresh and overwrite the stored entry.
  Reload,
}

/// The response snapshot stored as an entry's metadata blob (the body follows
/// it in the entry file). `url` is the resolved url, which can differ from
/// the request url the entry is keyed by (redirects).
#[derive(Serialize, Deserialize)]
struct CacheMeta {
  status: u16,
  status_text: String,
  url: String,
  headers: Vec<(String, String)>,
  /// Redirects were followed to the stored response (absent in an entry
  /// written before this field: none).
  #[serde(default)]
  redirected: bool,
  /// The content decoding the stored body went through
  /// (`CACHE_DECODING`; 0: written before this field). An entry whose body
  /// may still be coded in a coding `decoded` now takes off is not served
  /// (`is_current`), and the network answer overwrites it.
  #[serde(default)]
  decoding: u32,
}

impl CacheMeta {
  /// Whether the entry holds its body as this build stores it: decoded by
  /// `CACHE_DECODING`, or written before the field by a build that stored
  /// every body as it came, where this build passes it on raw too.
  fn is_current(&self) -> bool {
    match self.decoding {
      CACHE_DECODING => true,
      0 => decoding_of(&self.headers) == Decoding::Raw,
      _ => false,
    }
  }
}

/// The content decoding of the bodies this build stores: raised whenever
/// `decoded` takes off a coding it did not before (1: gzip, deflate and br,
/// in a list).
const CACHE_DECODING: u32 = 1;

/// What browsing tooling reads from a fetch-cache entry's meta blob: the
/// (resolved) url and the essence of the response's MIME type (lower case,
/// parameters like `; charset=...` dropped; none when it is no MIME type).
pub struct CachedMeta {
  pub url: String,
  pub content_type: Option<String>,
}

/// Decode a scanned fetch-cache entry's meta blob (see `cache::scan`). None
/// for a blob some other consumer wrote.
pub fn cached_meta(meta: &[u8]) -> Option<CachedMeta> {
  let m = serde_json::from_slice::<CacheMeta>(meta).ok()?;
  let content_type = m
    .headers
    .iter()
    .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
    .and_then(|(_, value)| crate::mime::extract(value))
    .map(|mime| mime.essence().to_string());
  Some(CachedMeta { url: m.url, content_type })
}

/// Bounded retries after a 429'd request (4 attempts total).
const RETRY_LIMIT: u32 = 3;

/// First-attempt backoff ceiling when the 429 carries no Retry-After; doubles
/// per attempt (full jitter: the delay is uniform in [0, ceiling]).
const BACKOFF_BASE: Duration = Duration::from_millis(500);

/// A Retry-After beyond this means "come back much later", not "brief pause":
/// give up and hand the 429 to the caller instead of sitting on a long sleep.
const RETRY_AFTER_MAX: Duration = Duration::from_secs(60);

/// The Retry-After header as a delay. Only the delta-seconds form is parsed;
/// the HTTP-date form degrades to the jittered backoff like an absent header.
fn retry_after(headers: &[(String, String)]) -> Option<Duration> {
  let (_, value) = headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))?;
  value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// Full-jitter exponential backoff: uniform in [0, base * 2^attempt], so
/// parallel lanes that 429'd together do not retry in lockstep.
fn jittered_backoff(attempt: u32) -> Duration {
  Duration::from_millis(fastrand::u64(0..=(BACKOFF_BASE.as_millis() as u64) << attempt))
}

/// `do_fetch` with an explicit disk-cache policy. Only GET requests with 2xx
/// responses are cached, keyed by the request url; anything else degrades to
/// a plain `do_fetch`. Stored bodies write through as the consumer drains the
/// response and commit only on clean completion (see `Cache::store`). A disk
/// hit takes no slot on the per-host limit; a miss goes through `do_fetch`
/// with its limit (taking a slot unless `slot` is false), its 429 retry and
/// its redirects, and stores the final response under the request url.
pub async fn do_fetch_cached(
  client: &Client,
  limits: &HostLimits,
  slot: bool,
  request: FetchRequest,
  cache: Rc<Cache>,
  mode: CacheMode,
) -> Result<ResponseData, FetchError> {
  if request.method != "GET" {
    return do_fetch(client, limits, slot, request).await;
  }
  let url = request.url.clone();
  let url = url.as_str();
  if mode == CacheMode::ForceCache {
    if let Some((meta, cached_body)) = cache.lookup(url).await {
      // A meta blob that does not parse is a corrupt or foreign entry, and
      // one of another decoding may hold coded bytes: both fall through to
      // the network, which overwrites them.
      if let Some(m) = serde_json::from_slice::<CacheMeta>(&meta).ok().filter(CacheMeta::is_current) {
        return Ok(ResponseData {
          status: m.status,
          status_text: m.status_text,
          url: m.url,
          // A coded entry was stored decoded: its stated length is not the
          // body's.
          body_length: match decoding_of(&m.headers) {
            Decoding::Raw => content_length(&m.headers),
            _ => None,
          },
          headers: m.headers,
          body: cached_body,
          http2: false,
          redirected: m.redirected,
        });
      }
    }
  }
  let resp = do_fetch(client, limits, slot, request).await?;
  if !crate::status::is_ok(resp.status) {
    return Ok(resp);
  }
  let ResponseData {
    status,
    status_text,
    url: resolved_url,
    headers: resp_headers,
    body: resp_body,
    body_length,
    http2,
    redirected,
  } = resp;
  let meta = CacheMeta {
    status,
    status_text: status_text.clone(),
    url: resolved_url.clone(),
    headers: resp_headers.clone(),
    redirected,
    decoding: CACHE_DECODING,
  };
  let meta = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
  let body = cache.store(url, meta, resp_body);
  Ok(ResponseData {
    status,
    status_text,
    url: resolved_url,
    headers: resp_headers,
    body,
    body_length,
    http2,
    redirected,
  })
}
