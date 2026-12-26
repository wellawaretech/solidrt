// The WHATWG Streams subset: `ReadableStream`, `WritableStream` and
// `TransformStream`, plus `TextDecoderStream` and `TextEncoderStream`, and
// the Compression Streams API's `CompressionStream` and
// `DecompressionStream`. The classes are plain JS (streams.js: promise and
// queue plumbing, short there and miserable in rquickjs), a per-engine source
// (plugins/js_source.rs) built here and installed as globals; the compression
// streams are built over the native `DeflateCodec` (compression.rs) the
// source is handed in its deps.
// `readable_from` is what the body and subprocess plugins wrap a native
// byte source with (okf/done/web-streams.md); `writable_to` is the dual for
// a native byte sink (a socket's write half, a child's stdin), what the
// duplexes of flux:net, flux:p2p and flux:subprocess hand out as `writable`
// (okf/done/flux-duplex-streams.md). The source's internals (a brand check,
// the disturbed and locked flags, `tee`) stay in context userdata for the
// body of a `Request` or `Response` over a stream (body.rs).

use std::future::Future;
use std::pin::Pin;

use rquickjs::function::{Constructor, MutFn, This};
use rquickjs::promise::Promised;
use rquickjs::{CatchResultExt, Coerced, Ctx, Exception, FromJs, Function, Object, Value};

use crate::pending::PendingOps;
use crate::plugins::js_error::ThrowJs;
use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::{define_field, quiet, with_hold, OptArg};
use crate::standards_plugins::body::chunk_bytes;

/// The tag of streams.js's exports; stack frames inside the implementation
/// cite `flux:streams`. Its internals: the brand check, the disturbed and
/// locked flags, `tee`, `errorOnAbort` and `consumed`.
struct StreamsSource;

impl SourceTag for StreamsSource {
  const SOURCE: JsSource = include_source!("streams");
}

const GLOBALS: &[&str] = &[
  "ReadableStream",
  "WritableStream",
  "TransformStream",
  "TextDecoderStream",
  "TextEncoderStream",
  "CompressionStream",
  "DecompressionStream",
];

pub(crate) fn init_streams(ctx: &Ctx<'_>) {
  let deps = Object::new(ctx.clone()).expect("streams deps");
  define_field(&deps, "DeflateCodec", crate::standards_plugins::compression::constructor(ctx))
    .expect("streams deps codec");
  deps
    .set("defineInspect", crate::standards_plugins::inspect::definer(ctx).expect("the inspect definer"))
    .expect("streams deps");
  deps
    .set("webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("streams deps");
  let exports = js_source::build(ctx, &StreamsSource::SOURCE, (deps,)).catch(ctx).expect("build streams.js");
  js_source::install_globals(ctx, &exports, GLOBALS).catch(ctx).expect("install the streams globals");
  js_source::store_internals::<StreamsSource>(ctx, &exports).catch(ctx).expect("store the streams internals");
}

/// Whether `value` is a `ReadableStream` of this context (by its brand, so
/// a look-alike object is not one).
pub(crate) fn is_readable_stream<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> rquickjs::Result<bool> {
  js_source::call::<StreamsSource, _>(ctx, "isReadableStream", (value.clone(),))
}

/// Whether `stream` was read from or cancelled: the standard's disturbed
/// flag, what a body over it reads as used.
pub(crate) fn is_disturbed<'js>(ctx: &Ctx<'js>, stream: &Object<'js>) -> rquickjs::Result<bool> {
  js_source::call::<StreamsSource, _>(ctx, "isDisturbed", (stream.clone(),))
}

/// Whether `stream` has a reader.
pub(crate) fn is_locked<'js>(ctx: &Ctx<'js>, stream: &Object<'js>) -> rquickjs::Result<bool> {
  js_source::call::<StreamsSource, _>(ctx, "isLocked", (stream.clone(),))
}

/// `stream.tee()`, by the source's own method: the two branches.
pub(crate) fn tee<'js>(ctx: &Ctx<'js>, stream: &Object<'js>) -> rquickjs::Result<(Object<'js>, Object<'js>)> {
  let branches: Vec<Object<'js>> = js_source::call::<StreamsSource, _>(ctx, "tee", (stream.clone(),))?;
  let mut branches = branches.into_iter();
  match (branches.next(), branches.next()) {
    (Some(a), Some(b)) => Ok((a, b)),
    _ => Err(Exception::throw_internal(ctx, "streams: tee gave no two branches")),
  }
}

/// Error `stream` with `signal`'s reason once it aborts (now, when it has),
/// and cancel its source, which drops a native stream behind it: the body
/// of a fetched response whose request was aborted after the headers.
pub(crate) fn error_on_abort<'js>(
  ctx: &Ctx<'js>,
  stream: &Object<'js>,
  signal: &rquickjs::Class<'js, crate::standards_plugins::abort::AbortSignal<'js>>,
) -> rquickjs::Result<()> {
  js_source::call::<StreamsSource, _>(ctx, "errorOnAbort", (stream.clone(), signal.clone()))
}

/// A closed stream that reads as used: the `.body` of a body that a reader
/// took in whole.
pub(crate) fn consumed<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  js_source::call::<StreamsSource, _>(ctx, "consumed", ())
}

/// `iterable` as a `ReadableStream`: itself when it already is one, else
/// `ReadableStream.from(iterable)`, which pulls one item per read and
/// returns the iterator when the stream is cancelled.
pub(crate) fn readable_from<'js>(ctx: &Ctx<'js>, iterable: Object<'js>) -> rquickjs::Result<Object<'js>> {
  let class: Object<'js> = ctx.globals().get("ReadableStream")?;
  if iterable.is_instance_of(&class) {
    return Ok(iterable);
  }
  let from: Function<'js> = class.get("from")?;
  from.call((This(class), iterable))
}

/// One step of a native sink: a write, a close or an abort, done when it
/// resolves. Not `Send`: it runs on the JS executor behind the promise the
/// sink method returns. An error rejects as `E` says (`ThrowJs`).
pub(crate) type SinkFuture<E = String> = Pin<Box<dyn Future<Output = Result<(), E>>>>;

/// A `WritableStream` over a native byte sink. Its `write(chunk)` decodes a
/// string or `Uint8Array` chunk (anything else errors the stream, naming
/// `api`) and awaits `write`, so the stream's queue paces a fast producer by
/// the sink's own backpressure; `close()` awaits `close` after the writes so
/// far; `abort(reason)` awaits `abort` with the reason's text. Each step
/// holds the engine as work in flight of `kind`. The closures capture Rust
/// state only (the closure-capture trap in flux/CLAUDE.md).
pub(crate) fn writable_to<'js, E: ThrowJs + 'static>(
  ctx: &Ctx<'js>,
  api: &'static str,
  kind: &'static str,
  write: impl Fn(Vec<u8>) -> SinkFuture<E> + 'static,
  close: impl Fn() -> SinkFuture<E> + 'static,
  abort: impl Fn(String) -> SinkFuture<E> + 'static,
) -> rquickjs::Result<Object<'js>> {
  let sink = Object::new(ctx.clone())?;
  define_field(
    &sink,
    "write",
    Function::new(
      ctx.clone(),
      MutFn::from(move |ctx: Ctx<'_>, chunk: Value<'_>| -> rquickjs::Result<Promised<_>> {
        let bytes = chunk_bytes(&chunk, api)?;
        Ok(with_hold(PendingOps::of(&ctx).in_flight(kind), write(bytes)))
      }),
    )?,
  )?;
  define_field(
    &sink,
    "close",
    Function::new(
      ctx.clone(),
      MutFn::from(move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        Ok(with_hold(PendingOps::of(&ctx).in_flight(kind), close()))
      }),
    )?,
  )?;
  define_field(
    &sink,
    "abort",
    Function::new(
      ctx.clone(),
      MutFn::from(move |ctx: Ctx<'_>, reason: OptArg<Value<'_>>| -> rquickjs::Result<Promised<_>> {
        let reason = reason_text(reason.0);
        Ok(with_hold(PendingOps::of(&ctx).in_flight(kind), abort(reason)))
      }),
    )?,
  )?;
  let class: Constructor<'js> = ctx.globals().get("WritableStream")?;
  class.construct((sink,))
}

/// What an abort with no reason reports.
const NO_REASON: &str = "aborted";

/// An abort reason as text: an `Error`'s message, else the value coerced to
/// a string, else `NO_REASON`.
fn reason_text<'js>(reason: Option<Value<'js>>) -> String {
  let Some(reason) = reason else {
    return NO_REASON.to_string();
  };
  let ctx = reason.ctx().clone();
  if let Some(obj) = reason.as_object() {
    if let Some(Some(message)) = quiet(&ctx, obj.get::<_, Option<Coerced<String>>>("message")) {
      return message.0;
    }
  }
  quiet(&ctx, Coerced::<String>::from_js(&ctx, reason)).map(|s| s.0).unwrap_or_else(|| NO_REASON.to_string())
}
