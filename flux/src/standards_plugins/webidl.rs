// Web IDL's JavaScript binding as the per-engine sources share it: the
// shaping of an interface, the brand check, the argument count check and the
// argument conversions (webidl.js), built first, before any source that
// takes it. Every source gets its exports in its deps as `webidl`; a native
// class reads %IteratorPrototype% from them too.

use rquickjs::{CatchResultExt, Ctx, Function, JsLifetime, Object, Persistent};

use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};

/// The tag of webidl.js's exports; stack frames inside it cite
/// `flux:webidl`.
pub(crate) struct WebIdlSource;

impl SourceTag for WebIdlSource {
  const SOURCE: JsSource = include_source!("webidl");
}

/// First of the per-engine sources: every other one takes its exports.
pub(crate) fn init_webidl(ctx: &Ctx<'_>) {
  let exports = js_source::build(ctx, &WebIdlSource::SOURCE, ()).catch(ctx).expect("build webidl.js");
  js_source::store_exports::<WebIdlSource>(ctx, &exports).catch(ctx).expect("store the webidl exports");
  let bytes: Function = exports.get("bufferBytes").catch(ctx).expect("webidl.js bufferBytes");
  ctx.store_userdata(BufferBytesFn(Persistent::save(ctx, bytes))).expect("store webidl.js bufferBytes");
}

/// webidl.js's `bufferBytes`, kept apart from the exports: the native
/// buffer conversions (marshal.rs `buffer_source_bytes`) call it on every
/// body, message and decode.
#[derive(JsLifetime)]
struct BufferBytesFn(#[qjs(skip_trace)] Persistent<Function<'static>>);

/// webidl.js's `bufferBytes` (a value converted to a buffer type).
pub(crate) fn buffer_bytes_fn<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
  // The guard is dropped before the function runs.
  let Some(bytes) = ctx.userdata::<BufferBytesFn>().map(|stored| stored.0.clone()) else {
    return Err(rquickjs::Exception::throw_message(ctx, "flux:webidl: not initialized"));
  };
  bytes.restore(ctx)
}

/// The exports of webidl.js, what a source takes as `deps.webidl`.
pub(crate) fn exports<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  js_source::exports::<WebIdlSource>(ctx)
}

/// %IteratorPrototype%, as webidl.js captured it: what a native class's
/// iterator prototype inherits from.
pub(crate) fn iterator_prototype<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  exports(ctx)?.get("ITERATOR_PROTOTYPE")
}
