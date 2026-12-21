// The value printer every report of a value goes through: the console
// (console.js), flux:test's failure messages, and the log line of an
// uncaught value that is no Error (logger.rs). Plain JS (inspect.js), a
// per-engine source (plugins/js_source.rs) built here right after
// webidl.js, before any plugin that prints or defines a class; its
// internals stay in context userdata.
//
// The one rule for a class with hidden state (a private field, a native
// getter), which would otherwise print as `{}`: it defines a method under
// `Symbol.for("nodejs.util.inspect.custom")` (webidl.js's `INSPECT`). A JS
// class writes it itself; a native class gets one from `define` (its
// getters) or `define_entries` (its iteration), one line in its `init_*`.

use rquickjs::{Array, CatchResultExt, Ctx, Function, Object, Value};

use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::{define_element, define_field};

/// The tag of inspect.js's exports; stack frames inside the printer cite
/// `flux:inspect`. Its internals: the printer and the two definers.
struct InspectSource;

impl SourceTag for InspectSource {
  const SOURCE: JsSource = include_source!("inspect");
}

/// After `init_webidl`.
pub(crate) fn init_inspect(ctx: &Ctx<'_>) {
  let deps = Object::new(ctx.clone()).expect("inspect deps");
  deps
    .set("webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("inspect deps");
  define_field(&deps, "maxPrototypeChain", crate::plugins::marshal::MAX_PROTOTYPE_CHAIN).expect("inspect deps");
  let exports = js_source::build(ctx, &InspectSource::SOURCE, (deps,)).catch(ctx).expect("build inspect.js");
  js_source::store_internals::<InspectSource>(ctx, &exports).catch(ctx).expect("store the inspect internals");
}

/// The printer, `inspect(value, options?)`, for a source built over it
/// (console.js, flux:test's test.js).
pub(crate) fn function<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
  js_source::internal::<InspectSource>(ctx, "inspect")
}

/// `define(prototype, getters)` itself, for a source whose classes print by
/// their getters (streams.js).
pub(crate) fn definer<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
  js_source::internal::<InspectSource>(ctx, "define")
}

/// `value` as the console prints it; `None` when the context has no printer
/// (it is still being set up) or the engine refused to run it (an
/// interrupt, the memory limit).
pub(crate) fn inspect_value<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Option<String> {
  let printed = function(ctx).and_then(|inspect| inspect.call::<_, String>((value.clone(),)));
  match printed {
    Ok(text) => Some(text),
    Err(error) => {
      if error.is_exception() {
        let _ = ctx.catch();
      }
      None
    }
  }
}

/// Give a class the custom inspect method: it prints the values of
/// `getters`, read through the instance (`Response { status: 200, ... }`),
/// after `check(this)`, the class's brand check.
pub(crate) fn define<'js>(
  ctx: &Ctx<'js>,
  prototype: &Object<'js>,
  getters: &[&str],
  check: Function<'js>,
) -> rquickjs::Result<()> {
  let names = Array::new(ctx.clone())?;
  for (i, name) in getters.iter().enumerate() {
    define_element(&names, i, *name)?;
  }
  js_source::call::<InspectSource, ()>(ctx, "define", (prototype.clone(), names, check))
}

/// Give the iterable native class `C` the custom inspect method: it prints
/// its entries (`Headers { "content-type": "text/plain" }`), after the
/// class's brand check.
pub(crate) fn define_entries<'js, C: rquickjs::class::JsClass<'js>>(
  ctx: &Ctx<'js>,
  prototype: &Object<'js>,
) -> rquickjs::Result<()> {
  let check = crate::plugins::marshal::brand_check::<C>(ctx)?;
  js_source::call::<InspectSource, ()>(ctx, "defineEntries", (prototype.clone(), check))
}

/// `define` for the rquickjs class `C`, in its `init_*`: the class is
/// defined on the global first. The brand check is `C`'s
/// (`marshal::brand_check`): a foreign `this` throws "<C>: Illegal
/// invocation".
pub(crate) fn define_class<'js, C: rquickjs::class::JsClass<'js>>(ctx: &Ctx<'js>, getters: &[&str]) {
  let prototype = rquickjs::Class::<C>::prototype(ctx).ok().flatten().expect("a defined class has a prototype");
  let check = crate::plugins::marshal::brand_check::<C>(ctx).catch(ctx).expect("the brand check");
  define(ctx, &prototype, getters, check).catch(ctx).expect("define the custom inspect method");
}
