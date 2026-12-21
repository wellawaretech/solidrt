// standards_plugins/abort.rs and event_target.rs from Rust: what a JS test
// cannot reach. A dependent signal kept alive only by its abort listener
// survives a collection (only Rust can run the collector), the signals Rust
// callers make (`new_signal`, `any_of`), and the global's rejection events
// as the rejection log fires them.

use std::cell::Cell;
use std::rc::Rc;

use rquickjs::{Class, Context, Ctx, Function, Object, Runtime, Value};

use crate::pending::PendingOps;
use crate::standards_plugins::abort::{any_of, new_signal, on_abort, subscribe, AbortSignal};
use crate::standards_plugins::event_target::{dispatch_rejection, dispatch_rejection_handled};

/// A context with what the event and abort sources need: the logger, the
/// pending ops and timers, the captured `DOMException`, webidl.js.
fn setup() -> (Runtime, Context) {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    ctx.store_userdata(PendingOps::new()).expect("store pending ops");
    crate::logger::store_logger(&ctx, crate::logger::default_logger());
    crate::plugins::js_error::store_dom_exception(&ctx);
    crate::standards_plugins::webidl::init_webidl(&ctx);
    crate::standards_plugins::time::init(&ctx);
    crate::standards_plugins::event_target::init_event_target(&ctx);
    crate::standards_plugins::abort::init_abort(&ctx);
  });
  (rt, context)
}

fn with_ctx(f: impl FnOnce(&Ctx<'_>)) {
  let (_rt, context) = setup();
  context.with(|ctx| f(&ctx));
}

// The collector runs between two entries into the context, as it does
// between two tasks of the engine loop.
#[test]
fn a_dependent_kept_only_by_its_listener_survives_a_collection() {
  let (rt, context) = setup();
  context.with(|ctx| {
    ctx
      .eval::<(), _>(
        r#"
          globalThis.fired = false
          globalThis.controller = new AbortController()
          AbortSignal.any([controller.signal]).addEventListener("abort", () => { fired = true })
        "#,
      )
      .expect("set up the dependent");
  });
  rt.run_gc();
  context.with(|ctx| {
    ctx.eval::<(), _>("controller.abort()").expect("abort the source");
    let fired: bool = ctx.eval("fired").expect("read fired");
    assert!(fired, "the dependent's listener ran after a collection");
  });
}

#[test]
fn a_dependent_without_listeners_is_not_kept() {
  let (rt, context) = setup();
  context.with(|ctx| {
    ctx
      .eval::<(), _>(
        r#"
          globalThis.controller = new AbortController()
          globalThis.ref = new WeakRef(AbortSignal.any([controller.signal]))
        "#,
      )
      .expect("set up the dependent");
  });
  rt.run_gc();
  context.with(|ctx| {
    let collected: bool = ctx.eval("ref.deref() === undefined").expect("read the ref");
    assert!(collected, "a dependent no one listens to goes with the collection");
  });
}

/// How many dependents the retention tests make: enough that a leak of
/// each shows, few enough for a debug build.
const DEPENDENTS: usize = 50;

// A native consumer keeps its signal alive while its work runs (it holds
// the subscription), and lets it go when the work ends: no dependent stays
// behind a long-lived source once the fetch (here: the subscription) is over.
#[test]
fn a_subscription_keeps_its_signal_while_held_and_no_longer() {
  with_ctx(|ctx| {
    ctx
      .eval::<(), _>("globalThis.long = new AbortController(); globalThis.ended = []; globalThis.running = []")
      .expect("set up");
    let source: Class<AbortSignal> = ctx.eval("long.signal").expect("the long signal");
    let remember: Function = ctx.eval("(list, d) => { globalThis[list].push(new WeakRef(d)) }").expect("remember");
    let mut held = Vec::new();
    for _ in 0..DEPENDENTS {
      let ended = any_of(ctx, std::slice::from_ref(&source)).expect("a dependent");
      remember.call::<_, ()>(("ended", ended.clone())).expect("remember ended");
      drop(subscribe(&ended));
      let running = any_of(ctx, std::slice::from_ref(&source)).expect("a dependent");
      remember.call::<_, ()>(("running", running.clone())).expect("remember running");
      held.push(subscribe(&running));
    }
    ctx.run_gc();
    let ended: usize = ctx.eval("ended.filter((r) => r.deref() === undefined).length").expect("count ended");
    assert_eq!(ended, DEPENDENTS, "every dependent whose work ended is collected");
    let running: usize = ctx.eval("running.filter((r) => r.deref() !== undefined).length").expect("count running");
    assert_eq!(running, DEPENDENTS, "every dependent whose work runs is alive");
    ctx.eval::<(), _>("long.abort()").expect("abort the source");
    let fired = held.iter_mut().map(|subscription| subscription.rx.try_recv().is_ok()).filter(|fired| *fired).count();
    assert_eq!(fired, DEPENDENTS, "every running consumer sees the abort");
  });
}

// A consumer whose work lives as long as a JS object (an isolate stream's
// iterator) has that object keep the signal: a dependent nothing else holds
// still reaches the consumer.
#[test]
fn an_owner_keeps_the_signal_of_its_consumer() {
  let (rt, context) = setup();
  let consumed = Rc::new(Cell::new(false));
  let flag = consumed.clone();
  let consumer = context.with(|ctx| {
    let source: Class<AbortSignal> =
      ctx.eval("globalThis.controller = new AbortController(); controller.signal").expect("a controller's signal");
    let owner: Object = ctx.eval("globalThis.owner = {}").expect("the owner");
    let dependent = any_of(&ctx, &[source]).expect("a dependent signal");
    on_abort(&ctx, &dependent, &owner, move || flag.set(true)).expect("register")
  });
  rt.run_gc();
  context.with(|ctx| {
    ctx.eval::<(), _>("controller.abort()").expect("abort the source");
  });
  assert!(consumed.get(), "the consumer of a dependent its owner keeps ran");
  drop(consumer);
}

// A dependent given as the `signal` of a target that is then collected is
// not kept by its source: the listener's algorithm leaves with the target.
#[test]
fn a_dependent_signal_of_a_collected_target_is_not_kept() {
  let (rt, context) = setup();
  context.with(|ctx| {
    ctx
      .eval::<(), _>(format!(
        r#"
          globalThis.long = new AbortController()
          globalThis.refs = []
          for (let i = 0; i < {DEPENDENTS}; i++) {{
            let d = AbortSignal.any([long.signal])
            refs.push(new WeakRef(d))
            new EventTarget().addEventListener("x", () => {{}}, {{ signal: d }})
          }}
        "#
      ))
      .expect("set up");
  });
  // Collect the targets, run the registry's callbacks, collect the
  // dependents they let go.
  rt.run_gc();
  context.with(|ctx| ctx.drain_jobs().expect("run the finalizers"));
  rt.run_gc();
  context.with(|ctx| {
    let collected: usize = ctx.eval("refs.filter((r) => r.deref() === undefined).length").expect("count");
    assert_eq!(collected, DEPENDENTS, "every dependent of a collected target is collected");
  });
}

// The `signal` option reaches its listener weakly: a long-lived signal does
// not keep a target, or what its listener holds, alive.
#[test]
fn a_listener_signal_does_not_keep_its_target() {
  let (rt, context) = setup();
  context.with(|ctx| {
    ctx
      .eval::<(), _>(
        r#"
          globalThis.controller = new AbortController()
          globalThis.ref = (() => {
            let target = new EventTarget()
            target.addEventListener("x", () => target, { signal: controller.signal })
            return new WeakRef(target)
          })()
        "#,
      )
      .expect("set up the target");
  });
  rt.run_gc();
  context.with(|ctx| {
    let collected: bool = ctx.eval("ref.deref() === undefined").expect("read the ref");
    assert!(collected, "the target goes with the collection while its signal lives");
    ctx.eval::<(), _>("controller.abort()").expect("abort after the target is gone");
  });
}

#[test]
fn the_signals_rust_makes_are_targets() {
  with_ctx(|ctx| {
    let fresh = new_signal(ctx).expect("a new signal");
    ctx.globals().set("fresh", fresh).expect("set fresh");
    let is_target: bool = ctx.eval("fresh instanceof EventTarget && !fresh.aborted").expect("check fresh");
    assert!(is_target, "new_signal makes a target, not aborted");

    let source: Class<AbortSignal> =
      ctx.eval("globalThis.controller = new AbortController(); controller.signal").expect("a controller's signal");
    let fresh: Class<AbortSignal> = ctx.eval("fresh").expect("read fresh");
    let dependent = any_of(ctx, &[source, fresh]).expect("a dependent signal");
    let consumed = Rc::new(Cell::new(false));
    let flag = consumed.clone();
    let owner = Object::new(ctx.clone()).expect("an owner");
    let _consumer = on_abort(ctx, &dependent, &owner, move || flag.set(true)).expect("register");
    ctx.globals().set("dependent", dependent).expect("set dependent");
    let reason: String = ctx
      .eval(
        r#"
          let seen = "none"
          dependent.addEventListener("abort", () => { seen = dependent.reason })
          controller.abort("why")
          seen
        "#,
      )
      .expect("abort the source");
    assert_eq!(reason, "why");
    assert!(consumed.get(), "the native consumer of the dependent ran");
  });
}

#[test]
fn rejection_events_fire_on_the_global() {
  with_ctx(|ctx| {
    ctx
      .eval::<(), _>(
        r#"
          globalThis.seen = []
          addEventListener("unhandledrejection", (event) => {
            seen.push(`${event.type}:${event.reason}:${event.cancelable}`)
            if (event.reason === "handled") event.preventDefault()
          })
          onrejectionhandled = (event) => { seen.push(`${event.type}:${event.reason}`) }
          globalThis.promise = Promise.resolve()
        "#,
      )
      .expect("listen");
    let promise: Value = ctx.eval("promise").expect("read the promise");
    let handled = Value::from_string(rquickjs::String::from_str(ctx.clone(), "handled").expect("a string"));
    let other = Value::from_string(rquickjs::String::from_str(ctx.clone(), "other").expect("a string"));
    assert!(dispatch_rejection(ctx, &promise, &handled), "a cancelled event reads as handled");
    assert!(!dispatch_rejection(ctx, &promise, &other), "an uncancelled one does not");
    dispatch_rejection_handled(ctx, &promise, &other);
    let seen: String = ctx.eval("seen.join(',')").expect("read seen");
    assert_eq!(seen, "unhandledrejection:handled:true,unhandledrejection:other:true,rejectionhandled:other");
  });
}
