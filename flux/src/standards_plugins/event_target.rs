// The DOM Standard's `Event`, `EventTarget` and `CustomEvent` and the HTML
// Standard's `MessageEvent`, `CloseEvent`, `ErrorEvent` and
// `PromiseRejectionEvent`, plus `reportError`, and the global object as an
// `EventTarget`. The classes are plain JS (event_target.js), a per-engine
// source (plugins/js_source.rs) built here and installed as globals. Not
// `events.rs`: that is the bus behind `on(event, cb)` of the flux:* and
// sol:* modules, which keep their shape.
//
// The Rust entry points are the global's events: `dispatch_error` is how
// every uncaught error is reported first (logger.rs), and
// `dispatch_rejection` / `dispatch_rejection_handled` how an unhandled
// rejection is. An event a listener cancelled does not go on to the log
// and the host's `on_uncaught` hook.

use rquickjs::{CatchResultExt, Ctx, Function, Object, Value};

use crate::logger::report_uncaught_value;
use crate::plugins::js_error::dom_exception_constructor;
use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::define_field;

/// The tag of event_target.js's exports, which abort.js and websocket.js
/// take as their deps; stack frames inside the implementation cite
/// `flux:event_target`.
pub(crate) struct EventTargetSource;

impl SourceTag for EventTargetSource {
  const SOURCE: JsSource = include_source!("event_target");
}

/// The interface objects; `reportError` is an operation on the global.
const GLOBALS: &[&str] =
  &["Event", "EventTarget", "CustomEvent", "MessageEvent", "CloseEvent", "ErrorEvent", "PromiseRejectionEvent"];

/// `reportUncaught(value, context)` for the source: a listener's throw and
/// `reportError(value)` are reported as every uncaught error is.
fn report_uncaught_dep<'js>(ctx: Ctx<'js>, value: Value<'js>, context: String) {
  report_uncaught_value(&ctx, value, &context);
}

/// `now()` for `Event.timeStamp`: the frame timeline where a host paces
/// frames (what the input events' stamps are on), elapsed time otherwise.
fn now_dep(ctx: Ctx<'_>) -> f64 {
  crate::standards_plugins::time::timeline_now_ms(&ctx)
}

pub(crate) fn init_event_target(ctx: &Ctx<'_>) {
  let deps = Object::new(ctx.clone()).expect("event_target deps");
  deps
    .set("webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("event_target deps");
  define_field(&deps, "reportUncaught", Function::new(ctx.clone(), report_uncaught_dep))
    .expect("event_target deps report");
  define_field(&deps, "now", Function::new(ctx.clone(), now_dep)).expect("event_target deps now");
  deps
    .set("DOMException", dom_exception_constructor(ctx).expect("the DOMException constructor"))
    .expect("event_target deps");
  let exports = js_source::build(ctx, &EventTargetSource::SOURCE, (deps,)).catch(ctx).expect("build event_target.js");
  js_source::install_globals(ctx, &exports, GLOBALS).catch(ctx).expect("install the event globals");
  js_source::install_operations(ctx, &exports, &["reportError"]).catch(ctx).expect("install reportError");
  js_source::store_internals::<EventTargetSource>(ctx, &exports).catch(ctx).expect("store the event internals");
}

/// The source's exports (the classes and `internals`), for a source that
/// builds on them (abort.js, websocket.js).
pub(crate) fn exports<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  js_source::exports::<EventTargetSource>(ctx)
}

/// Call the internal `name` with `args`; true when it returned true (the
/// event was cancelled). False without the internals (a context still being
/// set up, or one built without them).
fn call_internal<'js, A: rquickjs::function::IntoArgs<'js>>(ctx: &Ctx<'js>, name: &str, args: A) -> bool {
  match js_source::call::<EventTargetSource, bool>(ctx, name, args) {
    Ok(cancelled) => cancelled,
    // The dispatch catches every listener's throw, so this is the engine
    // refusing to run JS (an interrupt, the memory limit) or a context
    // without the source: the error goes on to the host as if nobody
    // listened.
    Err(error) => {
      if error.is_exception() {
        let _ = ctx.catch();
      }
      false
    }
  }
}

/// Fire the cancelable `error` event of an uncaught error on the global
/// (`event.error` is `thrown`, `event.message` is `message`). True when a
/// listener cancelled it: the error is handled, and goes to neither the log
/// nor the host. False without
/// listeners, without the internals (an error during context setup), and
/// while an `error` event is being dispatched (a throw in its listener goes
/// to the host, with no second event).
pub(crate) fn dispatch_error<'js>(ctx: &Ctx<'js>, thrown: &Value<'js>, message: &str) -> bool {
  call_internal(ctx, "fireError", (thrown.clone(), message))
}

/// Fire the cancelable `unhandledrejection` event on the global; true when
/// a listener cancelled it (the rejection is handled).
pub(crate) fn dispatch_rejection<'js>(ctx: &Ctx<'js>, promise: &Value<'js>, reason: &Value<'js>) -> bool {
  call_internal(ctx, "fireRejection", (promise.clone(), reason.clone()))
}

/// Fire `rejectionhandled` on the global: a promise reported as an
/// unhandled rejection got a handler.
pub(crate) fn dispatch_rejection_handled<'js>(ctx: &Ctx<'js>, promise: &Value<'js>, reason: &Value<'js>) {
  call_internal(ctx, "fireRejectionHandled", (promise.clone(), reason.clone()));
}
