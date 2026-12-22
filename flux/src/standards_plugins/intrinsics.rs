// The intrinsics the standards sources call, captured before any app code
// runs (intrinsics.js), with the helpers built only on them: built at
// context setup, beside webidl.js, so a source takes its exports as
// `deps.intrinsics` and an app that replaces a global or a prototype
// method later changes nothing the source does. The Intl sources take it.

use rquickjs::{CatchResultExt, Ctx, Object};

use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};

/// The tag of intrinsics.js's exports; stack frames inside it cite
/// `flux:intrinsics`.
pub(crate) struct IntrinsicsSource;

impl SourceTag for IntrinsicsSource {
  const SOURCE: JsSource = include_source!("intrinsics");
}

/// Capture the intrinsics: at context setup, before any app code.
pub(crate) fn init_intrinsics(ctx: &Ctx<'_>) {
  let exports = js_source::build(ctx, &IntrinsicsSource::SOURCE, ()).catch(ctx).expect("build intrinsics.js");
  js_source::store_exports::<IntrinsicsSource>(ctx, &exports).catch(ctx).expect("store the intrinsics");
}

/// The exports of intrinsics.js, what a source takes as `deps.intrinsics`.
pub(crate) fn exports<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  js_source::exports::<IntrinsicsSource>(ctx)
}
