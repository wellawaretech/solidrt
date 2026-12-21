// Web IDL's JavaScript binding as the per-engine sources share it: the
// shaping of an interface, the brand check, the argument count check and the
// argument conversions (webidl.js), built first, before any source that
// takes it. Every source gets its exports in its deps as `webidl`; a native
// class reads %IteratorPrototype% from them too.

use rquickjs::{CatchResultExt, Ctx, Object};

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
