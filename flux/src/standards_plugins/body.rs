// The body of a `Request` or `Response`, as the Fetch standard defines it,
// and the byte-stream glue other plugins share (a native stream as a
// `ReadableStream`, a JS async iterable driven from Rust).
//
// One extraction (`extract_body`, the `BodyInit` union and its default
// `Content-Type`), one body type with a state (`Body`: null, shared bytes, a
// blob, a native stream, a JS stream), and one read cap (`read_limits`, the
// `maxBytes` option of every whole-body reader, default
// `forge::stream::BODY_READ_MAX_BYTES`, with `maxParts` for `formData()`,
// default `forge::multipart::FORM_DATA_MAX_PARTS`). A body is used once a
// reader took it in or its stream was read from or cancelled; a used or
// locked body cannot be read again or cloned. Bytes and a blob stay shared
// until read, so `clone()` copies nothing. A `Blob` or `FormData` body is a
// blob (a form encoded as `multipart/form-data`): sent with a
// `Content-Length`, a file part read from disk only while it is sent.

use rquickjs::{
  atom::PredefinedAtom,
  class::{Trace, Tracer},
  function::{MutFn, This},
  promise::{MaybePromise, Promised},
  ArrayBuffer, Class, Ctx, Function, IntoJs, Object, Value,
};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
#[cfg(feature = "http")]
use tokio::sync::mpsc;

use crate::logger::format_js_error;
#[cfg(feature = "http")]
use crate::logger::Logger;
use crate::pending::{Hold, PendingOps};
use crate::plugins::js_error::JsResult;
use crate::plugins::marshal::{
  attach_async_iterator, buffer_source_bytes, define_field, limit_option, mark_observed, quiet, usv_string, BufferType,
  Step,
};
use crate::standards_plugins::abort::{self, AbortSignal};
use crate::standards_plugins::blob::{throw_blob_error, JsBlob, JsFormData};
use crate::standards_plugins::streams;
use crate::standards_plugins::streams::readable_from;

// Re-exported so the `crate::standards_plugins::body::ByteStream` importers
// (response, request) stay unchanged; the engine-free primitive itself lives
// in `forge::stream`.
pub(crate) use forge::stream::ByteStream;
use forge::stream::{check_declared, Bytes, CappedBuf, Closing};

/// Where a body is.
enum BodyState<'js> {
  /// No body (`body` is `null`).
  Null,
  /// Buffered bytes, not read yet.
  Bytes(Bytes),
  /// A blob (a `Blob` body, an encoded `FormData`), not read yet.
  Blob(forge::blob::Blob),
  /// A native stream (a fetched response, an incoming server request), not
  /// read yet; with the length its message declared, when it declared one.
  /// Made only by fetch and the HTTP server (the `http` feature); the
  /// readers handle it in every build.
  /// A fetched response's carries its request's signal: an abort after the
  /// headers errors the body with the signal's reason.
  #[cfg_attr(not(feature = "http"), allow(dead_code))]
  Incoming { stream: ByteStream, length: Option<u64>, signal: Option<Class<'js, AbortSignal<'js>>> },
  /// A `ReadableStream`: given as the body, or handed out by `.body`.
  Stream(Object<'js>),
  /// Taken in whole by a reader, or moved to another message.
  Consumed,
}

/// The body of a `Request` or `Response`.
pub(crate) struct Body<'js> {
  state: RefCell<BodyState<'js>>,
}

// SAFETY: a body holds values of its own context only.
unsafe impl<'js> rquickjs::JsLifetime<'js> for Body<'js> {
  type Changed<'to> = Body<'to>;
}

impl<'js> Trace<'js> for Body<'js> {
  fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
    match &*self.state.borrow() {
      BodyState::Stream(stream) => stream.trace(tracer),
      BodyState::Incoming { signal: Some(signal), .. } => signal.trace(tracer),
      _ => {}
    }
  }
}

/// A body and the `Content-Type` it implies, from `extract_body`.
pub(crate) struct Extracted<'js> {
  pub body: Body<'js>,
  pub content_type: Option<String>,
}

/// What a server reply sends of a `Response`'s body (`Body::take_for_reply`).
#[cfg(feature = "http")]
pub(crate) enum ReplyBody<'js> {
  Empty,
  Bytes(Bytes),
  Blob(forge::blob::Blob),
  Native(ByteStream),
  Js(Object<'js>),
}

/// The bound of a whole-body read.
pub(crate) struct ReadLimits {
  /// The most bytes the read takes in; `None` is no bound (`Infinity`).
  pub max_bytes: Option<u64>,
  /// The most entries `formData()` makes; `None` is no bound (`Infinity`).
  pub max_parts: Option<usize>,
}

/// The read options of `text`, `json`, `bytes`, `arrayBuffer` and `blob`:
/// `{ maxBytes }`, a positive integer or `Infinity` (the vocabulary of
/// `setHostLimit`); absent, the default `BODY_READ_MAX_BYTES`. `Err` is the
/// message of the `TypeError` the read rejects with.
pub(crate) fn read_limits<'js>(ctx: &Ctx<'js>, options: Option<&Value<'js>>, api: &str) -> Result<ReadLimits, String> {
  limits(ctx, options, api, false)
}

/// The read options of `formData()`: `read_limits` with `maxParts` beside
/// `maxBytes`, in the same vocabulary; absent, `FORM_DATA_MAX_PARTS`.
pub(crate) fn form_read_limits<'js>(
  ctx: &Ctx<'js>,
  options: Option<&Value<'js>>,
  api: &str,
) -> Result<ReadLimits, String> {
  limits(ctx, options, api, true)
}

fn limits<'js>(ctx: &Ctx<'js>, options: Option<&Value<'js>>, api: &str, parts: bool) -> Result<ReadLimits, String> {
  let mut limits = ReadLimits {
    max_bytes: Some(forge::stream::BODY_READ_MAX_BYTES),
    max_parts: Some(forge::multipart::FORM_DATA_MAX_PARTS),
  };
  let Some(options) = options.filter(|o| !o.is_undefined() && !o.is_null()) else {
    return Ok(limits);
  };
  let Some(object) = options.as_object() else {
    return Err(format!("{api}: the options must be an object"));
  };
  if let Some(max) = bound(ctx, object, "maxBytes", api)? {
    limits.max_bytes = max;
  }
  if parts {
    if let Some(max) = bound(ctx, object, "maxParts", api)? {
      limits.max_parts = max.map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    }
  }
  Ok(limits)
}

/// The option `key` of a read: `None` when absent, else the bound (`None`
/// for `Infinity`). Anything but a positive integer or `Infinity` is the
/// `TypeError`'s message.
fn bound<'js>(ctx: &Ctx<'js>, options: &Object<'js>, key: &str, api: &str) -> Result<Option<Option<u64>>, String> {
  let value: Value<'js> = options.get(key).map_err(|e| format_js_error(ctx, e))?;
  limit_option(&value, u64::MAX, api, key)
}

/// The message a read over its cap fails with.
fn over_limit(api: &str, max: u64) -> String {
  format!("{api}: the body is larger than maxBytes ({max} bytes)")
}

impl<'js> Body<'js> {
  fn with(state: BodyState<'js>) -> Self {
    Body { state: RefCell::new(state) }
  }

  pub(crate) fn null() -> Self {
    Body::with(BodyState::Null)
  }

  pub(crate) fn bytes(bytes: impl Into<Bytes>) -> Self {
    Body::with(BodyState::Bytes(bytes.into()))
  }

  pub(crate) fn blob(blob: forge::blob::Blob) -> Self {
    Body::with(BodyState::Blob(blob))
  }

  /// A native stream that declared `length` bytes, or did not; with the
  /// signal whose abort errors it (a fetched response's), or none.
  #[cfg(feature = "http")]
  pub(crate) fn incoming(
    stream: ByteStream,
    length: Option<u64>,
    signal: Option<Class<'js, AbortSignal<'js>>>,
  ) -> Self {
    Body::with(BodyState::Incoming { stream, length, signal })
  }

  /// Whether there is no body (`body` is `null`).
  pub(crate) fn is_null(&self) -> bool {
    matches!(&*self.state.borrow(), BodyState::Null)
  }

  /// Whether the body is a `ReadableStream` (given as one, or an async
  /// iterable wrapped as one), not read yet.
  pub(crate) fn is_stream(&self) -> bool {
    matches!(&*self.state.borrow(), BodyState::Stream(_))
  }

  /// The standard's `bodyUsed`: taken in by a reader, moved on, or its
  /// stream read from or cancelled.
  pub(crate) fn used(&self, ctx: &Ctx<'js>) -> rquickjs::Result<bool> {
    let stream = match &*self.state.borrow() {
      BodyState::Consumed => return Ok(true),
      BodyState::Stream(stream) => stream.clone(),
      _ => return Ok(false),
    };
    streams::is_disturbed(ctx, &stream)
  }

  /// Why the body cannot be read, cloned or sent again: used, or its stream
  /// locked by a reader. `None` when it can.
  fn unusable(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Option<&'static str>> {
    if self.used(ctx)? {
      return Ok(Some("the body is already used"));
    }
    let stream = match &*self.state.borrow() {
      BodyState::Stream(stream) => stream.clone(),
      _ => return Ok(None),
    };
    Ok(streams::is_locked(ctx, &stream)?.then_some("the body is locked by a reader"))
  }

  /// `TypeError` naming `api` when the body cannot be read (see `unusable`).
  pub(crate) fn check_usable(&self, ctx: &Ctx<'js>, api: &str) -> rquickjs::Result<()> {
    match self.unusable(ctx)? {
      Some(why) => Err(rquickjs::Exception::throw_type(ctx, &format!("{api}: {why}"))),
      None => Ok(()),
    }
  }

  /// The body as a `ReadableStream` of `Uint8Array` chunks, the same object
  /// on every read (`.body`); `None` without a body. Bytes and a native
  /// stream become a stream here, held from then on; a body a reader took
  /// in whole is a closed stream that reads as used.
  pub(crate) fn stream(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Option<Object<'js>>> {
    let state = std::mem::replace(&mut *self.state.borrow_mut(), BodyState::Consumed);
    let stream = match state {
      BodyState::Null => {
        *self.state.borrow_mut() = BodyState::Null;
        return Ok(None);
      }
      BodyState::Stream(stream) => stream,
      BodyState::Bytes(bytes) => native_readable(ctx, forge::stream::from_bytes(bytes))?,
      BodyState::Blob(blob) => native_readable(ctx, blob.stream())?,
      BodyState::Incoming { stream, signal, .. } => {
        let readable = native_readable(ctx, stream)?;
        if let Some(signal) = signal {
          streams::error_on_abort(ctx, &readable, &signal)?;
        }
        readable
      }
      BodyState::Consumed => streams::consumed(ctx)?,
    };
    *self.state.borrow_mut() = BodyState::Stream(stream.clone());
    Ok(Some(stream))
  }

  /// Read the whole body, for `text`/`bytes`/`arrayBuffer`/`json`: at most
  /// `limits.max_bytes`, else the read fails, before a byte is read when
  /// the body declared a larger length, and the source is cancelled. The
  /// read holds the engine as work in flight until it ends. A failure is
  /// a `TypeError`, except an abort of a fetched response's signal, which
  /// is its reason.
  pub(crate) fn read_all(&self, ctx: &Ctx<'js>, limits: &ReadLimits, api: &'static str) -> BodyRead<'js> {
    let max = limits.max_bytes;
    let unusable = match self.unusable(ctx) {
      Ok(why) => why,
      Err(e) => return ready(Err(format_js_error(ctx, e))),
    };
    if let Some(why) = unusable {
      return ready(Err(format!("{api}: {why}")));
    }
    let state = std::mem::replace(&mut *self.state.borrow_mut(), BodyState::Consumed);
    match state {
      BodyState::Null => {
        *self.state.borrow_mut() = BodyState::Null;
        ready(Ok(Vec::new()))
      }
      BodyState::Consumed => ready(Err(format!("{api}: the body is already used"))),
      BodyState::Bytes(bytes) => match check_declared(bytes.len() as u64, max) {
        Err(max) => ready(Err(over_limit(api, max))),
        Ok(()) => ready(Ok(bytes.to_vec())),
      },
      BodyState::Blob(blob) => match check_declared(blob.size(), max) {
        Err(max) => ready(Err(over_limit(api, max))),
        Ok(()) => {
          let hold = PendingOps::of(ctx).in_flight("body read");
          Box::pin(async move {
            let read = blob.read().await.map_err(BodyError::Blob);
            drop(hold);
            read
          })
        }
      },
      // A stream that declared no length is bounded as it is read.
      BodyState::Incoming { stream, length, signal } => match check_declared(length.unwrap_or_default(), max) {
        Err(max) => ready(Err(over_limit(api, max))),
        Ok(()) => {
          let hold = PendingOps::of(ctx).in_flight("body read");
          let drain = drain_stream(stream, hold, max, api);
          let Some(signal) = signal else {
            return Box::pin(async move { drain.await.map_err(BodyError::Type) });
          };
          let mut subscription = abort::subscribe(&signal);
          let ctx = ctx.clone();
          Box::pin(async move {
            tokio::pin!(drain);
            tokio::select! {
              biased;
              fired = &mut subscription.rx => match fired {
                Ok(()) => Err(BodyError::Reason(subscription.signal().borrow().reason(ctx.clone()))),
                Err(_) => drain.await.map_err(BodyError::Type),
              },
              read = &mut drain => read.map_err(BodyError::Type),
            }
          })
        }
      },
      BodyState::Stream(stream) => {
        *self.state.borrow_mut() = BodyState::Stream(stream.clone());
        let hold = PendingOps::of(ctx).in_flight("body read");
        let ctx = ctx.clone();
        Box::pin(async move {
          let bytes = drain_async_iterable(&ctx, stream, max, api).await;
          drop(hold);
          bytes
        })
      }
    }
  }

  /// The body of a clone (`clone()`): bytes and a blob shared, a stream
  /// teed (this body keeps one branch, the clone gets the other). A
  /// `TypeError` when the body cannot be read.
  pub(crate) fn tee(&self, ctx: &Ctx<'js>, api: &str) -> rquickjs::Result<Body<'js>> {
    self.check_usable(ctx, api)?;
    match &*self.state.borrow() {
      BodyState::Bytes(bytes) => return Ok(Body::bytes(bytes.clone())),
      BodyState::Blob(blob) => return Ok(Body::blob(blob.clone())),
      _ => {}
    }
    let Some(stream) = self.stream(ctx)? else {
      return Ok(Body::null());
    };
    let (mine, theirs) = streams::tee(ctx, &stream)?;
    *self.state.borrow_mut() = BodyState::Stream(mine);
    Ok(Body::with(BodyState::Stream(theirs)))
  }

  /// Move the body out for another message (`new Request(request)`): this
  /// one reads as used from then on. A `TypeError` when it cannot be read.
  pub(crate) fn transfer(&self, ctx: &Ctx<'js>, api: &str) -> rquickjs::Result<Body<'js>> {
    self.check_usable(ctx, api)?;
    if self.is_null() {
      return Ok(Body::null());
    }
    Ok(Body::with(std::mem::replace(&mut *self.state.borrow_mut(), BodyState::Consumed)))
  }

  /// The body as `fetch` sends it, taken: bytes, a blob (sent with a
  /// `Content-Length`, and sent again on a redirect that keeps the body), a
  /// native stream, or a JS stream pumped from a task. `None` without a
  /// body.
  #[cfg(feature = "http")]
  pub(crate) fn take_request_body(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Option<forge::fetch::RequestBody>> {
    use forge::fetch::RequestBody;
    let state = std::mem::replace(&mut *self.state.borrow_mut(), BodyState::Consumed);
    Ok(match state {
      BodyState::Null => {
        *self.state.borrow_mut() = BodyState::Null;
        None
      }
      BodyState::Consumed => None,
      BodyState::Bytes(bytes) => Some(RequestBody::bytes(bytes)),
      BodyState::Blob(blob) => Some(RequestBody::blob(blob)),
      BodyState::Incoming { stream, .. } => Some(RequestBody::stream(stream)),
      BodyState::Stream(stream) => {
        *self.state.borrow_mut() = BodyState::Stream(stream.clone());
        let logger = crate::logger::CtxLogger::logger(ctx);
        let (tx, body) = forge::fetch::channel_request_body();
        let pump_ctx = ctx.clone();
        ctx.spawn(async move {
          pump_async_iterable(pump_ctx, stream, tx, logger).await;
        });
        Some(body)
      }
    })
  }

  /// What a server reply sends, taken: the bytes, the blob, the native
  /// stream, or the JS stream to relay.
  #[cfg(feature = "http")]
  pub(crate) fn take_for_reply(&self) -> ReplyBody<'js> {
    match std::mem::replace(&mut *self.state.borrow_mut(), BodyState::Consumed) {
      BodyState::Null | BodyState::Consumed => ReplyBody::Empty,
      BodyState::Bytes(bytes) => ReplyBody::Bytes(bytes),
      BodyState::Blob(blob) => ReplyBody::Blob(blob),
      BodyState::Incoming { stream, .. } => ReplyBody::Native(stream),
      BodyState::Stream(stream) => ReplyBody::Js(stream),
    }
  }
}

/// A read that has its outcome already.
pub(crate) fn ready<'js>(outcome: Result<Vec<u8>, String>) -> BodyRead<'js> {
  Box::pin(std::future::ready(outcome.map_err(BodyError::Type)))
}

/// A native byte stream as a `ReadableStream` whose reads hold the engine as
/// work in flight.
fn native_readable<'js>(ctx: &Ctx<'js>, stream: ByteStream) -> rquickjs::Result<Object<'js>> {
  let pending = PendingOps::of(ctx);
  byte_stream_readable(ctx, stream, move || pending.in_flight("body read"))
}

/// Extract a body from a `BodyInit` value, as the Fetch standard's "extract a
/// body" does: a string (`text/plain;charset=UTF-8`), a `Blob` (its parts
/// shared, its `type` when it has one), a `BufferSource` (an `ArrayBuffer`
/// of fixed length or a view of one, copied; a view of a
/// `SharedArrayBuffer` and a resizable buffer are a `TypeError`, as Web IDL
/// converts the union), a `FormData` (encoded as `multipart/form-data`
/// with a new boundary, a blob whose file parts are the entries' own), a
/// `URLSearchParams`
/// (`application/x-www-form-urlencoded;charset=UTF-8`), a `ReadableStream`
/// (a `TypeError` when it is used or locked), an async iterable (a flux
/// extension, read through `ReadableStream.from`), and anything else
/// through `ToString` as a string, as Web IDL converts the union's last
/// member (`{}` is "[object Object]"). `null` and `undefined` are no body.
pub(crate) fn extract_body<'js>(ctx: &Ctx<'js>, value: &Value<'js>, api: &str) -> rquickjs::Result<Extracted<'js>> {
  let text = |text: String| Extracted {
    body: Body::bytes(text.into_bytes()),
    content_type: Some(forge::mime::TEXT_PLAIN_UTF8.into()),
  };
  if value.is_null() || value.is_undefined() {
    return Ok(Extracted { body: Body::null(), content_type: None });
  }
  if value.is_string() {
    return Ok(text(usv_string(ctx, value.clone())?));
  }
  if let Some((blob, kind)) = crate::standards_plugins::blob::blob_of(ctx, value)? {
    let content_type = (!kind.is_empty()).then_some(kind);
    return Ok(Extracted { body: Body::blob(blob), content_type });
  }
  if let Some(bytes) = buffer_source_bytes(ctx, value, BufferType::BufferSource, api)? {
    return Ok(Extracted { body: Body::bytes(bytes), content_type: None });
  }
  if let Some(entries) = crate::standards_plugins::blob::form_data_entries(ctx, value)? {
    let boundary = forge::multipart::boundary().map_err(|e| throw_msg(ctx, &format!("{api}: {e}")))?;
    let blob = forge::multipart::encode(&boundary, &entries);
    let content_type = forge::multipart::content_type(&boundary);
    return Ok(Extracted { body: Body::blob(blob), content_type: Some(content_type) });
  }
  if let Some(params) = crate::standards_plugins::url::search_params_text(ctx, value)? {
    return Ok(Extracted {
      body: Body::bytes(params.into_bytes()),
      content_type: Some(forge::multipart::URLENCODED_TYPE.into()),
    });
  }
  if streams::is_readable_stream(ctx, value)? {
    let stream = value.clone().into_object().expect("a ReadableStream is an object");
    let body = Body::with(BodyState::Stream(stream));
    body.check_usable(ctx, api)?;
    return Ok(Extracted { body, content_type: None });
  }
  if is_async_iterable(value)? {
    let iterable = value.clone().into_object().expect("an async iterable is an object");
    return Ok(Extracted { body: Body::with(BodyState::Stream(readable_from(ctx, iterable)?)), content_type: None });
  }
  Ok(text(usv_string(ctx, value.clone())?))
}

/// The bytes of a stream chunk or a socket payload: a string (the UTF-8 of
/// its `USVString`, a lone surrogate as U+FFFD, as a string body) or a
/// buffer of any kind (`BufferType::AnyBuffer`: no Web IDL type governs a
/// chunk here); `null` and `undefined` are no bytes. Anything else is an
/// error naming `api`.
pub(crate) fn chunk_bytes<'js>(value: &Value<'js>, api: &'static str) -> rquickjs::Result<Vec<u8>> {
  if value.is_null() || value.is_undefined() {
    return Ok(Vec::new());
  }
  if value.is_string() {
    return Ok(usv_string(value.ctx(), value.clone())?.into_bytes());
  }
  match buffer_source_bytes(value.ctx(), value, BufferType::AnyBuffer, api)? {
    Some(bytes) => Ok(bytes),
    None => Err(rquickjs::Error::new_from_js_message("value", api, "must be a string or a BufferSource")),
  }
}

/// Read a byte stream to its end, at most `max` bytes
/// (`forge::stream::read_to_end`). `hold` is the read's hold on the engine,
/// kept until the read ends.
async fn drain_stream(stream: ByteStream, hold: Hold, max: Option<u64>, api: &str) -> Result<Vec<u8>, String> {
  let read = forge::stream::read_to_end(stream, max).await;
  drop(hold);
  read.map_err(|error| match error {
    forge::stream::ReadToEndError::TooLarge(max) => over_limit(api, max),
    forge::stream::ReadToEndError::Failed(e) => e.to_string(),
  })
}

/// Why a whole-body read failed: the message of a `TypeError` (the
/// standard's type for a failed read), a blob read's failure (a
/// "NotReadableError" `DOMException` for a file that changed, else a
/// `TypeError`: `throw_blob_error`), or the reason of an aborted signal,
/// rejected with as it is.
pub(crate) enum BodyError<'js> {
  Type(String),
  Blob(forge::blob::BlobError),
  Reason(Value<'js>),
}

/// A read of a whole body, behind `text`/`bytes`/`arrayBuffer`/`json`:
/// `'js`-bound because a JS stream body is drained through the engine.
pub(crate) type BodyRead<'js> = Pin<Box<dyn Future<Output = Result<Vec<u8>, BodyError<'js>>> + 'js>>;

/// A reader's outcome: what it resolves with, or what it rejects with.
pub(crate) struct BodyOutcome<'js, T>(Result<T, BodyError<'js>>);

impl<'js, T: IntoJs<'js>> IntoJs<'js> for BodyOutcome<'js, T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    match self.0 {
      Ok(value) => value.into_js(ctx),
      Err(BodyError::Type(message)) => Err(rquickjs::Exception::throw_type(ctx, &message)),
      Err(BodyError::Blob(error)) => Err(throw_blob_error(ctx, error, rquickjs::Exception::throw_type)),
      Err(BodyError::Reason(reason)) => Err(ctx.throw(reason)),
    }
  }
}

/// A reader's promise.
pub(crate) type BodyFuture<'js, T> = Promised<Pin<Box<dyn Future<Output = BodyOutcome<'js, T>> + 'js>>>;

/// A reader that has failed already (a bad option, a failed brand check):
/// it rejects with a `TypeError` of `message`.
pub(crate) fn failed<'js, T: 'js>(message: String) -> BodyFuture<'js, T> {
  Promised(Box::pin(std::future::ready(BodyOutcome(Err(BodyError::Type(message))))))
}

/// `blob(options?)` of a `Request` or `Response`: the body as a `Blob`
/// whose type is the MIME type of `content_type` (the `Content-Type`
/// header), serialized, or "" without one. Bytes and a blob body are
/// shared, not copied; a stream is read whole, under `maxBytes`.
pub(crate) fn read_blob<'js>(
  ctx: &Ctx<'js>,
  body: &Body<'js>,
  content_type: Option<String>,
  options: Option<&Value<'js>>,
  api: &'static str,
) -> BodyFuture<'js, JsBlob> {
  let limits = match read_limits(ctx, options, api) {
    Ok(limits) => limits,
    Err(message) => return failed(message),
  };
  let kind = content_type.and_then(|value| forge::mime::extract(&value)).map(|mime| mime.serialize());
  let kind = kind.unwrap_or_default();
  let shared = match &*body.state.borrow() {
    BodyState::Bytes(bytes) => Some(forge::blob::Blob::from_bytes(bytes.clone())),
    BodyState::Blob(blob) => Some(blob.clone()),
    _ => None,
  };
  if let Some(blob) = shared {
    let outcome = match (body.unusable(ctx), limits.max_bytes) {
      (Err(e), _) => Err(BodyError::Type(format_js_error(ctx, e))),
      (Ok(Some(why)), _) => Err(BodyError::Type(format!("{api}: {why}"))),
      (Ok(None), max) => match check_declared(blob.size(), max) {
        Err(max) => Err(BodyError::Type(over_limit(api, max))),
        Ok(()) => {
          *body.state.borrow_mut() = BodyState::Consumed;
          Ok(JsBlob(blob, kind))
        }
      },
    };
    return Promised(Box::pin(std::future::ready(BodyOutcome(outcome))));
  }
  let read = body.read_all(ctx, &limits, api);
  Promised(Box::pin(
    async move { BodyOutcome(read.await.map(|bytes| JsBlob(forge::blob::Blob::from_bytes(bytes), kind))) },
  ))
}

/// `formData(options?)` of a `Request` or `Response`: the body read whole
/// under `maxBytes`, then parsed by the MIME type of `content_type`
/// (`forge::multipart::parse_form`); a body that is no form is a
/// `TypeError`. At most `maxParts` entries.
pub(crate) fn read_form_data<'js>(
  ctx: &Ctx<'js>,
  body: &Body<'js>,
  content_type: Option<String>,
  options: Option<&Value<'js>>,
  api: &'static str,
) -> BodyFuture<'js, JsFormData> {
  let limits = match form_read_limits(ctx, options, api) {
    Ok(limits) => limits,
    Err(message) => return failed(message),
  };
  let read = body.read_all(ctx, &limits, api);
  let max_parts = limits.max_parts;
  Promised(Box::pin(async move {
    let parsed = read.await.and_then(|bytes| {
      forge::multipart::parse_form(Bytes::from(bytes), content_type.as_deref(), max_parts)
        .map_err(|e| BodyError::Type(format!("{api}: {e}")))
    });
    BodyOutcome(parsed.map(JsFormData))
  }))
}

pub(crate) fn collect_text(read: BodyRead<'_>) -> BodyFuture<'_, String> {
  Promised(Box::pin(async move { BodyOutcome(read.await.map(|bytes| forge::encoding::utf8_decode(&bytes))) }))
}

pub(crate) fn collect_bytes(read: BodyRead<'_>) -> BodyFuture<'_, JsBytes> {
  Promised(Box::pin(async move { BodyOutcome(read.await.map(JsBytes)) }))
}

pub(crate) fn collect_array_buffer(read: BodyRead<'_>) -> BodyFuture<'_, JsArrayBuffer> {
  Promised(Box::pin(async move { BodyOutcome(read.await.map(JsArrayBuffer)) }))
}

pub(crate) fn collect_json(read: BodyRead<'_>) -> BodyFuture<'_, JsonValue> {
  Promised(Box::pin(
    async move { BodyOutcome(read.await.map(|bytes| JsonValue(forge::encoding::utf8_decode(&bytes)))) },
  ))
}

/// Return type of the iterator's `next()`: a promise resolving to one step.
type IterStepFuture = Promised<Pin<Box<dyn Future<Output = StreamStep>>>>;

/// How a failed read of a native byte stream reaches JS: throws it, and
/// answers the error to return to the engine.
pub(crate) type ThrowRead = fn(&Ctx<'_>, &std::io::Error) -> rquickjs::Error;

/// A failed read is a `TypeError`, or a "NotReadableError" `DOMException` for
/// a blob over a file that changed: what a whole-body read of the same stream
/// gives.
fn throw_read(ctx: &Ctx<'_>, error: &std::io::Error) -> rquickjs::Error {
  throw_blob_error(ctx, forge::blob::BlobError::of(error), rquickjs::Exception::throw_type)
}

/// One step of a native byte stream as JS reads it.
struct StreamStep(Result<Step<JsBytes>, std::io::Error>, ThrowRead);

impl<'js> IntoJs<'js> for StreamStep {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    match self.0 {
      Ok(step) => step.into_js(ctx),
      Err(error) => Err((self.1)(ctx, &error)),
    }
  }
}

/// A `ReadableStream` over a native byte stream: `byte_stream_iterable`
/// wrapped by `ReadableStream.from`, so the stream pulls one chunk per read
/// and cancelling it drops the native stream, ending a read in flight. What
/// `.body`, a child's `stdout`/`stderr` and the `readable` of a socket or
/// p2p stream hand to JS.
pub(crate) fn byte_stream_readable<'js>(
  ctx: &Ctx<'js>,
  stream: ByteStream,
  hold: impl Fn() -> Hold + 'static,
) -> rquickjs::Result<Object<'js>> {
  byte_stream_readable_with(ctx, stream, hold, throw_read)
}

/// `byte_stream_readable` for a stream whose errors have a class of their
/// own: `throw` makes them.
pub(crate) fn byte_stream_readable_with<'js>(
  ctx: &Ctx<'js>,
  stream: ByteStream,
  hold: impl Fn() -> Hold + 'static,
  throw: ThrowRead,
) -> rquickjs::Result<Object<'js>> {
  let iter = byte_stream_iterable(ctx, stream, hold, throw)?;
  readable_from(ctx, iter)
}

/// Build a Rust-backed JS async-iterator over a network byte stream, the
/// underlying source of `byte_stream_readable`. Each `next()` pulls one chunk
/// (a Uint8Array) from `stream`, resolving `{ value, done }`; `return()` drops
/// the stream and ends a `next()` in flight, so a consumer that stops early
/// (a `break`, a stream cancel) releases the socket or pipe behind it now,
/// not at GC and not when the peer next speaks; and
/// `[Symbol.asyncIterator]()` returns the object itself. The structural dual
/// of `drive_async_iterable` (JS-produces -> Rust-consumes): here Rust
/// produces and JS consumes. Pull-based, so the network only advances as JS
/// pulls; `hold` is taken for each read and released when it lands, so an
/// abandoned iterator holds nothing. The caller decides its class: a
/// response body is work in flight, a running child's output or an open
/// socket's input is standing. A failed read rejects with what `throw` makes
/// of it.
fn byte_stream_iterable<'js>(
  ctx: &Ctx<'js>,
  stream: ByteStream,
  hold: impl Fn() -> Hold + 'static,
  throw: ThrowRead,
) -> rquickjs::Result<Object<'js>> {
  let cell = Rc::new(RefCell::new(Some(stream)));
  // Ended by `return()`: a `next()` in flight at that moment ends now and
  // drops the stream instead of putting it back.
  let ended = Closing::new();
  let iter = Object::new(ctx.clone())?;

  let next_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let cell = cell.clone();
      let ended = ended.clone();
      move |_ctx: Ctx<'_>| -> rquickjs::Result<IterStepFuture> {
        let cell = cell.clone();
        let ended = ended.clone();
        let hold = hold();
        Ok(Promised(Box::pin(async move {
          // Take the stream out so no RefCell borrow is held across the await. A
          // concurrent (un-awaited) next() finding it gone just reports done.
          let Some(mut stream) = cell.borrow_mut().take() else {
            return StreamStep(Ok(Step(None)), throw);
          };
          let item = tokio::select! {
            item = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)) => item,
            _ = ended.closed() => None,
          };
          drop(hold);
          let step = match item {
            Some(Ok(chunk)) => {
              if !ended.is_closed() {
                *cell.borrow_mut() = Some(stream);
              }
              Ok(Step(Some(JsBytes(chunk.to_vec()))))
            }
            Some(Err(e)) => Err(e),
            None => Ok(Step(None)),
          };
          StreamStep(step, throw)
        })))
      }
    }),
  )?;
  define_field(&iter, "next", next_fn)?;

  let return_fn = Function::new(
    ctx.clone(),
    MutFn::from(move |_ctx: Ctx<'_>| -> rquickjs::Result<Step<JsBytes>> {
      ended.close();
      cell.borrow_mut().take();
      Ok(Step(None))
    }),
  )?;
  define_field(&iter, "return", return_fn)?;
  attach_async_iterator(ctx, &iter)?;

  Ok(iter)
}

/// True if `val` is an async-iterable (has a `Symbol.asyncIterator` method), e.g.
/// the object an `async function*` generator returns. Primitives (strings, null,
/// numbers) are not objects, so they are false without a property read.
pub(crate) fn is_async_iterable<'js>(val: &Value<'js>) -> rquickjs::Result<bool> {
  let Some(obj) = val.as_object() else {
    return Ok(false);
  };
  let method: Value<'js> = obj.get(PredefinedAtom::SymbolAsyncIterator)?;
  Ok(method.is_function())
}

/// Drive a JS async-iterable body chunk by chunk, handing the bytes of each
/// non-empty chunk (a string or a `BufferSource`) to `sink`, until the
/// iterator is done or `sink` returns false (the consumer is gone). When the
/// drive stops before the end the iterator's `return()` is called, so a
/// `ReadableStream` behind it is cancelled rather than left locked. `Err`
/// carries the message of a throw, a rejection, or a chunk of the wrong
/// type.
///
/// Touches JS values, so it runs on the QuickJS executor (a `ctx.spawn` task
/// or a `Promised` future). Its callers are the HTTP bodies and flux:video.
#[cfg(any(feature = "http", all(feature = "gui", feature = "video")))]
pub(crate) async fn drive_async_iterable<'js>(
  ctx: &Ctx<'js>,
  iterable: Object<'js>,
  sink: impl AsyncFnMut(Vec<u8>) -> bool,
) -> Result<(), String> {
  drive_async_iterable_values(ctx, iterable, sink).await.map_err(|error| error.message(ctx))
}

/// Why a drive of an async iterable stopped before its end.
pub(crate) enum DriveError<'js> {
  /// The iterable threw or rejected with `value` (`lead` says where, for
  /// `drive_async_iterable`'s message).
  Thrown {
    #[cfg_attr(not(any(feature = "http", all(feature = "gui", feature = "video"))), allow(dead_code))]
    lead: &'static str,
    value: Value<'js>,
  },
  /// Anything else (a chunk of the wrong type): a message.
  Message(String),
}

impl<'js> DriveError<'js> {
  /// The error as text: the thrown value described after its lead.
  #[cfg(any(feature = "http", all(feature = "gui", feature = "video")))]
  fn message(self, ctx: &Ctx<'js>) -> String {
    match self {
      DriveError::Thrown { lead, value } => format!("{lead}: {}", crate::logger::format_thrown(ctx, &value)),
      DriveError::Message(message) => message,
    }
  }

  /// A failed engine call: the thrown value when it is a JS exception.
  fn from_call(ctx: &Ctx<'js>, lead: &'static str, error: rquickjs::Error) -> Self {
    match error.is_exception() {
      true => DriveError::Thrown { lead, value: ctx.catch() },
      false => DriveError::Message(format!("{lead}: {error}")),
    }
  }
}

/// `drive_async_iterable` that keeps what the iterable threw or rejected
/// with as the value itself: what a body read rejects with (a stream's own
/// error, an abort's reason), as the Fetch standard does.
pub(crate) async fn drive_async_iterable_values<'js>(
  ctx: &Ctx<'js>,
  iterable: Object<'js>,
  mut sink: impl AsyncFnMut(Vec<u8>) -> bool,
) -> Result<(), DriveError<'js>> {
  let get_iter: Function<'js> = iterable
    .get(PredefinedAtom::SymbolAsyncIterator)
    .map_err(|e| DriveError::from_call(ctx, "body is not async-iterable", e))?;
  let iter: Object<'js> =
    get_iter.call((This(iterable),)).map_err(|e| DriveError::from_call(ctx, "could not get async iterator", e))?;
  let next: Function<'js> = iter.get("next").map_err(|e| DriveError::from_call(ctx, "iterator has no next()", e))?;

  loop {
    let step: Value<'js> =
      next.call((This(iter.clone()),)).map_err(|e| DriveError::from_call(ctx, "iterator next() threw", e))?;
    mark_observed(&step);
    let result = MaybePromise::from_value(step)
      .into_future::<Value<'js>>()
      .await
      .map_err(|e| DriveError::from_call(ctx, "iterator rejected", e))?;
    let Some(obj) = result.into_object() else {
      return Err(DriveError::Message("iterator result was not an object".to_string()));
    };
    let done: Value<'js> = obj.get("done").map_err(|e| DriveError::from_call(ctx, "could not read done", e))?;
    if done.as_bool().unwrap_or(true) {
      return Ok(());
    }
    let value: Value<'js> =
      obj.get("value").map_err(|e| DriveError::from_call(ctx, "could not read chunk value", e))?;
    let chunk = match chunk_bytes(&value, "stream chunk") {
      Ok(b) => b,
      Err(e) => {
        return_iterator(ctx, &iter);
        return Err(DriveError::Message(format!("chunk must be a string or a BufferSource: {e}")));
      }
    };
    if chunk.is_empty() {
      continue;
    }
    if !sink(chunk).await {
      return_iterator(ctx, &iter);
      return Ok(());
    }
  }
}

/// Call the iterator's `return()`, if it has one, for a drive that stops
/// before the end. Its outcome is nobody's to observe: a rejection is
/// marked handled, and a throw (of the `return` getter or of the call) is
/// taken off the context.
fn return_iterator<'js>(ctx: &Ctx<'js>, iter: &Object<'js>) {
  let Some(Some(ret)) = quiet(ctx, iter.get::<_, Option<Function<'js>>>("return")) else {
    return;
  };
  if let Some(result) = quiet(ctx, ret.call::<_, Value<'js>>((This(iter.clone()),))) {
    mark_observed(&result);
  }
}

/// Drive a JS async-iterable body into `tx`, chunk by chunk, until the
/// iterator is done, an error occurs, or the consumer drops the receiver.
/// What the HTTP server's streamed responses and a streamed fetch request
/// body run under `ctx.spawn`; an error is logged, since no caller is left
/// to receive it.
#[cfg(feature = "http")]
pub(crate) async fn pump_async_iterable<'js>(
  ctx: Ctx<'js>,
  iterable: Object<'js>,
  tx: mpsc::Sender<Vec<u8>>,
  logger: Logger,
) {
  // A send error means the consumer is gone (e.g. the connection closed).
  let drive = drive_async_iterable(&ctx, iterable, async |chunk| tx.send(chunk).await.is_ok());
  if let Err(message) = drive.await {
    logger.warn(&format!("[flux] stream: {message}"));
  }
}

/// Read a JS async-iterable body to its end, concatenating the chunks, at
/// most `max` bytes (the iterator is returned, which cancels a stream
/// behind it, when it yields more). A stream that errors rejects the read
/// with its own error (an abort's reason among them).
async fn drain_async_iterable<'js>(
  ctx: &Ctx<'js>,
  iterable: Object<'js>,
  max: Option<u64>,
  api: &str,
) -> Result<Vec<u8>, BodyError<'js>> {
  let mut buf = CappedBuf::new(max);
  let over = Cell::new(None);
  let drive = drive_async_iterable_values(ctx, iterable, async |chunk| match buf.push(&chunk) {
    Ok(()) => true,
    Err(max) => {
      over.set(Some(max));
      false
    }
  })
  .await;
  match drive {
    Err(DriveError::Thrown { value, .. }) => return Err(BodyError::Reason(value)),
    Err(DriveError::Message(message)) => return Err(BodyError::Type(message)),
    Ok(()) => {}
  }
  match over.get() {
    Some(max) => Err(BodyError::Type(over_limit(api, max))),
    None => Ok(buf.into_vec()),
  }
}

pub struct JsBytes(pub Vec<u8>);

impl<'js> IntoJs<'js> for JsBytes {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    crate::plugins::value::bytes_into_js(ctx, self.0)
  }
}

/// Body bytes surfaced to JS as an `ArrayBuffer` (the standard `arrayBuffer()`
/// result), where `JsBytes` surfaces them as a `Uint8Array`.
pub struct JsArrayBuffer(pub Vec<u8>);

impl<'js> IntoJs<'js> for JsArrayBuffer {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    ArrayBuffer::new(ctx.clone(), self.0).map(|ab| ab.into_value())
  }
}

pub struct JsonValue(pub String);

impl<'js> IntoJs<'js> for JsonValue {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    ctx.json_parse(self.0)
  }
}

pub(crate) fn throw_consumed(ctx: &Ctx<'_>) -> rquickjs::Error {
  throw_msg(ctx, "Body already consumed")
}

pub(crate) fn throw_msg(ctx: &Ctx<'_>, msg: &str) -> rquickjs::Error {
  // At the memory limit even the message may not fit: then the failed
  // allocation's own error is the throw.
  match rquickjs::String::from_str(ctx.clone(), msg) {
    Ok(message) => ctx.throw(message.into()),
    Err(e) => e,
  }
}

/// Attach text(), bytes(), arrayBuffer() and json() methods to obj, for a
/// body that is no `Request` or `Response` (a `file()` reference).
///
/// fetch_bytes is invoked lazily on each method call to obtain the body bytes.
/// Its error is a plain message string, surfaced to JS as a clean `Error`.
/// Text is decoded as UTF-8 (a BOM removed, U+FFFD for an invalid sequence),
/// as a body's is. If consume_once is true, calling any of the methods more
/// than once throws "Body already consumed". If false, methods can be called
/// repeatedly (file-like semantics).
pub fn attach_body<'js, F, Fut>(
  ctx: &Ctx<'js>,
  obj: &Object<'js>,
  fetch_bytes: F,
  consume_once: bool,
) -> rquickjs::Result<()>
where
  F: Fn() -> Fut + Clone + 'static,
  Fut: Future<Output = Result<Vec<u8>, String>> + 'static,
{
  let consumed = Rc::new(Cell::new(false));

  let text_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let consumed = consumed.clone();
      let fetch_bytes = fetch_bytes.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        if consume_once && consumed.get() {
          return Err(throw_consumed(&ctx));
        }
        consumed.set(true);
        // Started here, not in the promise's future: what it holds is held
        // from the call on.
        let fetch = fetch_bytes();
        Ok(Promised(async move { JsResult(fetch.await.map(|bytes| forge::encoding::utf8_decode(&bytes))) }))
      }
    }),
  )?;

  let bytes_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let consumed = consumed.clone();
      let fetch_bytes = fetch_bytes.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        if consume_once && consumed.get() {
          return Err(throw_consumed(&ctx));
        }
        consumed.set(true);
        // Started here, not in the promise's future: what it holds is held
        // from the call on.
        let fetch = fetch_bytes();
        Ok(Promised(async move { JsResult(fetch.await.map(JsBytes)) }))
      }
    }),
  )?;

  let array_buffer_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let consumed = consumed.clone();
      let fetch_bytes = fetch_bytes.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        if consume_once && consumed.get() {
          return Err(throw_consumed(&ctx));
        }
        consumed.set(true);
        // Started here, not in the promise's future: what it holds is held
        // from the call on.
        let fetch = fetch_bytes();
        Ok(Promised(async move { JsResult(fetch.await.map(JsArrayBuffer)) }))
      }
    }),
  )?;

  let json_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let consumed = consumed.clone();
      let fetch_bytes = fetch_bytes.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        if consume_once && consumed.get() {
          return Err(throw_consumed(&ctx));
        }
        consumed.set(true);
        // Started here, not in the promise's future: what it holds is held
        // from the call on.
        let fetch = fetch_bytes();
        Ok(Promised(async move { JsResult(fetch.await.map(|bytes| JsonValue(forge::encoding::utf8_decode(&bytes)))) }))
      }
    }),
  )?;

  define_field(obj, "text", text_fn)?;
  define_field(obj, "bytes", bytes_fn)?;
  define_field(obj, "arrayBuffer", array_buffer_fn)?;
  define_field(obj, "json", json_fn)?;

  Ok(())
}
