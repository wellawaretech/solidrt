//! The web-standard `AbortController` / `AbortSignal` globals, as the DOM
//! Standard defines them: `AbortSignal` is an `EventTarget` (`abort`
//! listeners, `onabort`), aborts with an "AbortError" `DOMException` by
//! default, and has `AbortSignal.abort`, `.timeout` and `.any`.
//!
//! The instance is this rquickjs class, so the Rust consumers (fetch,
//! isolate calls, video) take a `Class<AbortSignal>` and react through
//! `on_abort` / `subscribe` here. The behaviour is JS (abort.js, a
//! per-engine source over event_target.js): `AbortController`, the statics,
//! `onabort` and the signal-abort steps, over the natives built here. Rust
//! callers make a signal through the source too (`new_signal`, `any_of`), so
//! every signal is a branded target.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rquickjs::class::{Trace, Tracer};
use rquickjs::{CatchResultExt, Class, Ctx, Exception, Function, JsLifetime, Object, Value};
use tokio::sync::oneshot;

use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::{define_element, define_field, Branded};
use crate::standards_plugins::time::Timers;

/// The tag of abort.js's exports; stack frames inside the implementation
/// cite `flux:abort`. Its internals: `newSignal()`, `any(signals)` and
/// `keepWith(owner, signal)`, what Rust makes and keeps a signal with.
struct AbortSource;

impl SourceTag for AbortSource {
  const SOURCE: JsSource = include_source!("abort");
}

/// One signal's state.
#[derive(Default)]
struct SignalShared<'js> {
  aborted: Cell<bool>,
  /// Set exactly once, when the signal aborts.
  reason: RefCell<Option<Value<'js>>>,
}

/// The native consumers of a signal (fetch, isolate calls, video), run once
/// on abort, each until the `AbortConsumer` that registered it drops. Holds
/// no JS value: the closures capture Rust state only (they can be dropped
/// whenever the signal is collected, far too late for a JS value; see the
/// Persistent trap in flux/CLAUDE.md), so a guard may live anywhere.
#[derive(Default)]
struct Consumers {
  next_id: u64,
  /// By registration, which is the order they run in.
  entries: std::collections::BTreeMap<u64, Box<dyn FnOnce()>>,
}

#[rquickjs::class(rename = "AbortSignal")]
pub(crate) struct AbortSignal<'js> {
  shared: Rc<SignalShared<'js>>,
  consumers: Rc<RefCell<Consumers>>,
}

/// A native consumer registered on a signal (`on_abort`). Dropping it takes
/// the consumer off the signal: the work it stood for is over. Holds no JS
/// value and does not keep the signal alive; `AbortSubscription` does.
#[must_use = "the consumer is taken off the signal when this guard drops"]
pub(crate) struct AbortConsumer {
  consumers: Rc<RefCell<Consumers>>,
  id: u64,
}

impl Drop for AbortConsumer {
  fn drop(&mut self) {
    // Gone already when the signal aborted (the consumers ran).
    self.consumers.borrow_mut().entries.remove(&self.id);
  }
}

/// A receiver that fires once the signal aborts, the signal itself and the
/// consumer: work racing against a signal holds this for as long as it
/// runs, which keeps the signal (a dependent of `AbortSignal.any` too)
/// alive exactly that long.
#[must_use = "the subscription ends when this drops"]
pub(crate) struct AbortSubscription<'js> {
  pub(crate) rx: oneshot::Receiver<()>,
  signal: Class<'js, AbortSignal<'js>>,
  _consumer: Option<AbortConsumer>,
}

impl<'js> AbortSubscription<'js> {
  /// The signal, to read its reason after the receiver fired.
  pub(crate) fn signal(&self) -> &Class<'js, AbortSignal<'js>> {
    &self.signal
  }
}

unsafe impl<'js> JsLifetime<'js> for AbortSignal<'js> {
  type Changed<'to> = AbortSignal<'to>;
}

impl<'js> Trace<'js> for AbortSignal<'js> {
  fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
    if let Some(r) = &*self.shared.reason.borrow() {
      r.trace(tracer);
    }
  }
}

impl<'js> AbortSignal<'js> {
  /// Whether the signal aborted (the `aborted` attribute).
  pub fn aborted(&self) -> bool {
    self.shared.aborted.get()
  }

  /// The abort reason; `undefined` until aborted (the `reason` attribute).
  pub fn reason(&self, ctx: Ctx<'js>) -> Value<'js> {
    self.shared.reason.borrow().clone().unwrap_or_else(|| Value::new_undefined(ctx))
  }

  /// Register a native consumer; None when the signal had aborted, and `f`
  /// ran.
  fn push_consumer(&self, f: impl FnOnce() + 'static) -> Option<AbortConsumer> {
    if self.shared.aborted.get() {
      f();
      return None;
    }
    let mut consumers = self.consumers.borrow_mut();
    let id = consumers.next_id;
    consumers.next_id += 1;
    consumers.entries.insert(id, Box::new(f));
    Some(AbortConsumer { consumers: self.consumers.clone(), id })
  }

  /// Flip to aborted with `reason` and run the native consumers; false when
  /// the signal had already aborted. The abort event is abort.js's.
  fn mark_aborted(&self, reason: Value<'js>) -> bool {
    if self.shared.aborted.get() {
      return false;
    }
    self.shared.aborted.set(true);
    *self.shared.reason.borrow_mut() = Some(reason);
    // Taken first: a consumer registering another (`push_consumer` runs it
    // immediately now) or dropping a guard must not hit the RefCell
    // reentrantly.
    let consumers = std::mem::take(&mut self.consumers.borrow_mut().entries);
    for f in consumers.into_values() {
      f();
    }
    true
  }
}

#[rquickjs::methods]
impl<'js> AbortSignal<'js> {
  /// `new AbortSignal()` is not a thing on the web either: signals come from
  /// a controller or the statics.
  #[qjs(constructor)]
  pub fn new(ctx: Ctx<'js>) -> rquickjs::Result<Self> {
    Err(Exception::throw_type(&ctx, "Illegal constructor"))
  }

  // Web IDL attributes and operations: enumerable and configurable.
  #[qjs(get, enumerable, configurable, rename = "aborted")]
  pub fn aborted_attribute(this: Branded<'js, Self>) -> bool {
    let aborted = this.borrow().aborted();
    aborted
  }

  /// The abort reason; `undefined` until aborted.
  #[qjs(get, enumerable, configurable, rename = "reason")]
  pub fn reason_attribute(this: Branded<'js, Self>, ctx: Ctx<'js>) -> Value<'js> {
    let reason = this.borrow().reason(ctx);
    reason
  }

  /// Throw `reason` if the signal is aborted; no-op otherwise.
  #[qjs(rename = "throwIfAborted", enumerable, configurable, writable)]
  pub fn throw_if_aborted(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<()> {
    let reason = this.borrow().shared.reason.borrow().clone();
    match reason {
      Some(r) => Err(ctx.throw(r)),
      None => Ok(()),
    }
  }
}

/// Run `f` once `signal` aborts, unless the returned guard dropped first;
/// immediately when it already has (and then there is no guard). `f` must
/// capture no JS values (see `Consumers`). For a native consumer that reacts
/// to the abort without parking a task on the signal. The signal must stay
/// alive for as long as the consumer does: `owner` keeps it (a JS object the
/// consumer's work lives as long as, such as an isolate stream's iterator).
pub(crate) fn on_abort<'js>(
  ctx: &Ctx<'js>,
  signal: &Class<'js, AbortSignal<'js>>,
  owner: &Object<'js>,
  f: impl FnOnce() + 'static,
) -> rquickjs::Result<Option<AbortConsumer>> {
  js_source::call::<AbortSource, ()>(ctx, "keepWith", (owner.clone(), signal.clone()))?;
  Ok(signal.borrow().push_consumer(f))
}

/// A receiver that fires once `signal` aborts; immediately when it already
/// has. For a native consumer racing work against the signal: the work
/// holds the subscription while it runs (the signal stays alive that long),
/// and drops it at its end (the consumer is gone). The reason is read from
/// the signal after the fire.
pub(crate) fn subscribe<'js>(signal: &Class<'js, AbortSignal<'js>>) -> AbortSubscription<'js> {
  let (tx, rx) = oneshot::channel();
  let consumer = signal.borrow().push_consumer(move || {
    let _ = tx.send(());
  });
  // None when already aborted: the receiver has its value, and no consumer
  // waits.
  AbortSubscription { rx, signal: signal.clone(), _consumer: consumer }
}

/// `create()` for the source: a fresh native signal.
fn create<'js>(ctx: Ctx<'js>) -> rquickjs::Result<Class<'js, AbortSignal<'js>>> {
  Class::instance(ctx, AbortSignal { shared: Rc::default(), consumers: Rc::default() })
}

/// `markAborted(signal, reason)` for the source.
fn mark_aborted<'js>(signal: Class<'js, AbortSignal<'js>>, reason: Value<'js>) -> bool {
  signal.borrow().mark_aborted(reason)
}

/// `setUnheldTimeout(fn, ms)` for the source: `fn` on the timer queue after
/// `ms`, with no hold on the engine (`Timers::set_timeout_unheld`).
fn set_unheld_timeout<'js>(ctx: Ctx<'js>, callback: Function<'js>, ms: f64) -> rquickjs::Result<()> {
  let Some(timers) = ctx.userdata::<Timers>().map(|timers| timers.clone()) else {
    return Err(Exception::throw_message(&ctx, "AbortSignal.timeout: the timers are not initialized"));
  };
  // abort.js validated `ms` as an unsigned long long, so the cast keeps it.
  timers.set_timeout_unheld(&ctx, callback, ms as u64)
}

/// A new signal, not aborted, as `new AbortController().signal` is.
pub(crate) fn new_signal<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Class<'js, AbortSignal<'js>>> {
  js_source::call::<AbortSource, _>(ctx, "newSignal", ())
}

/// A signal that aborts when the first of `signals` does, as
/// `AbortSignal.any(signals)`.
pub(crate) fn any_of<'js>(
  ctx: &Ctx<'js>,
  signals: &[Class<'js, AbortSignal<'js>>],
) -> rquickjs::Result<Class<'js, AbortSignal<'js>>> {
  let inputs = rquickjs::Array::new(ctx.clone())?;
  for (i, signal) in signals.iter().enumerate() {
    define_element(&inputs, i, signal.clone())?;
  }
  js_source::call::<AbortSource, _>(ctx, "any", (inputs,))
}

/// After `init_event_target`: the class, then abort.js over it.
pub(crate) fn init_abort(ctx: &Ctx<'_>) {
  js_source::define_class::<AbortSignal>(ctx).expect("define AbortSignal class");
  let deps = Object::new(ctx.clone()).expect("abort deps");
  define_field(&deps, "create", Function::new(ctx.clone(), create)).expect("abort deps create");
  define_field(&deps, "markAborted", Function::new(ctx.clone(), mark_aborted)).expect("abort deps markAborted");
  define_field(&deps, "setUnheldTimeout", Function::new(ctx.clone(), set_unheld_timeout))
    .expect("abort deps setUnheldTimeout");
  deps
    .set("AbortSignal", ctx.globals().get::<_, Value>("AbortSignal").expect("the AbortSignal class"))
    .expect("abort deps class");
  define_field(&deps, "webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("abort deps");
  deps
    .set("events", crate::standards_plugins::event_target::exports(ctx).expect("the event exports"))
    .expect("abort deps");
  deps
    .set(
      "DOMException",
      crate::plugins::js_error::dom_exception_constructor(ctx).expect("the DOMException constructor"),
    )
    .expect("abort deps DOMException");
  let exports = js_source::build(ctx, &AbortSource::SOURCE, (deps,)).catch(ctx).expect("build abort.js");
  js_source::install_globals(ctx, &exports, &["AbortController"]).catch(ctx).expect("install AbortController");
  js_source::store_internals::<AbortSource>(ctx, &exports).catch(ctx).expect("store the abort internals");
}
