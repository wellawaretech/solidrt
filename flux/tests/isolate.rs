// flux:isolate as Rust observes it. The AbortSignal-on-calls contract: a
// signal among a call's arguments is consumed as the call's signal (never
// sent), abort stops the waiting without touching the export, a pre-aborted
// signal sends and spawns nothing, and a signal on a stream call is inert.
// Beside it: seeded children, start and load failures (an unknown module, a
// memoryLimit too small to load), teardown, and a child that recurses
// without end rejecting with RangeError instead of aborting. The wider call/stream
// protocol is exercised by flux/examples/isolate.js.
#![cfg(feature = "compile")]

mod common;

use common::{Captured, LogSink};
use flux::{FluxEngine, ModuleCode};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const WORKER: &str = r#"
console.log("worker loaded")
let finished = []
export function echoCount(...args) { return args.length }
export async function slow(ms, tag) {
  await new Promise(r => setTimeout(r, ms))
  finished.push(tag)
  return tag
}
export function finishedTags() { return finished }
export function throwsDom() { throw new DOMException("child dm", "TimeoutError") }
export function throwsValue() { throw { custom: 1 } }
export function throwsUnsendable() { throw Symbol("unsendable") }
export function throwsNamed(name, message) { let e = new Error(message); e.name = name; throw e }
export function throwsRange() { throw new RangeError("child range") }
export function throwsAggregate() { throw new AggregateError([], "child aggregate") }
export function throwsLongStack() { let e = new Error("long"); e.stack = "s".repeat(1000000); throw e }
export async function* counting() {
  try {
    for (let i = 1; ; i++) yield i
  } finally {
    finished.push("gen-ended")
  }
}
"#;

/// Run `code` on an engine that resolves isolate "worker" to WORKER, and
/// return the captured log plus how often the resolver ran (a resolver that
/// never ran means no child was spawned).
async fn run_with_worker(code: &str) -> (Captured, u64) {
  let sink = LogSink::new();
  let spawns = Arc::new(AtomicU64::new(0));
  let counter = spawns.clone();
  let engine = FluxEngine::builder()
    .logger(sink.logger())
    .isolate_resolver(move |id| {
      counter.fetch_add(1, Ordering::Relaxed);
      match id {
        "worker" => Ok(ModuleCode::Source(WORKER.to_string())),
        _ => Err(format!("unknown isolate '{id}'")),
      }
    })
    .build();
  engine.eval_source(code).await;
  (sink.captured(), spawns.load(Ordering::Relaxed))
}

#[tokio::test]
async fn signal_is_consumed_not_sent() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    console.log("count:", await w.echoCount(1, new AbortController().signal, 2))
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("count: 2"), "log: {}", out.log());
}

#[tokio::test]
async fn abort_rejects_with_the_reason_and_the_child_survives() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    let c = new AbortController()
    let reason = new Error("moved on")
    setTimeout(() => c.abort(reason), 10)
    try {
      await w.slow(5000, "abandoned", c.signal)
      console.log("unexpected resolve")
    } catch (e) {
      console.log("aborted:", e === reason)
    }
    console.log("alive:", await w.echoCount() === 0)
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("aborted: true"), "log: {}", out.log());
  assert!(out.log().contains("alive: true"), "log: {}", out.log());
  assert!(!out.log().contains("unexpected resolve"), "log: {}", out.log());
}

#[tokio::test]
async fn the_export_runs_on_and_its_reply_is_dropped() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    let c = new AbortController()
    setTimeout(() => c.abort(), 10)
    try {
      await w.slow(60, "ran-on", c.signal)
    } catch (e) {
      console.log("default reason:", e instanceof Error && e.name === "AbortError")
    }
    await new Promise(r => setTimeout(r, 200))
    console.log("ran on:", (await w.finishedTags()).includes("ran-on"))
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("default reason: true"), "log: {}", out.log());
  assert!(out.log().contains("ran on: true"), "log: {}", out.log());
}

#[tokio::test]
async fn more_than_one_signal_throws() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    try {
      await w.echoCount(new AbortController().signal, new AbortController().signal)
    } catch (e) {
      console.log("two signals:", e instanceof TypeError, e.message)
    }
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("two signals: true a call takes at most one AbortSignal"), "log: {}", out.log());
}

#[tokio::test]
async fn a_pre_aborted_signal_rejects_without_spawning() {
  let (out, spawns) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    try {
      await w.slow(1000, "never", AbortSignal.abort("early"))
    } catch (e) {
      console.log("pre-aborted:", e === "early")
    }
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("pre-aborted: true"), "log: {}", out.log());
  assert_eq!(spawns, 0, "the resolver ran: a child was spawned for a dead call");
  assert!(!out.log().contains("worker loaded"), "log: {}", out.log());
}

#[tokio::test]
async fn abort_ends_a_stream_like_return() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    let c = new AbortController()
    let items = []
    for await (let x of w.counting(c.signal)) {
      items.push(x)
      if (items.length === 2) c.abort()
    }
    console.log("items:", JSON.stringify(items), "finally ran:", (await w.finishedTags()).includes("gen-ended"))
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("items: [1,2] finally ran: true"), "log: {}", out.log());
}

#[tokio::test]
async fn abort_before_the_answer_ends_a_queued_reader() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    let c = new AbortController()
    let p = w.counting(c.signal)
    let step = p.next()
    c.abort()
    let r = await step
    console.log("early done:", r.done === true)
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("early done: true"), "log: {}", out.log());
  // The call's promise rejects with the reason but is marked observed: an
  // iterating caller never awaits it, so no unhandled rejection may surface.
  assert!(!out.has_error(), "errors: {}", out.errors());
}

// A context seeded by its host (flux:test, for a test) seeds the isolates it
// spawns, each with a seed of its own derived from the parent's: what a
// child draws from Math.random is the same on every run, differs from child
// to child, and takes nothing out of the parent's sequence.
const DRAWER: &str = r#"
export function draw() { return Math.random() }
"#;

/// Run `code` on an engine whose Math.random is seeded with `seed` and that
/// resolves isolate "drawer" to DRAWER; the captured log.
async fn run_seeded(seed: u64, code: &str) -> Captured {
  let sink = LogSink::new();
  let engine = FluxEngine::builder()
    .logger(sink.logger())
    .plugin(move |ctx| flux::seed_random(&ctx, seed).expect("seed Math.random"))
    .isolate_resolver(|id| match id {
      "drawer" => Ok(ModuleCode::Source(DRAWER.to_string())),
      _ => Err(format!("unknown isolate '{id}'")),
    })
    .build();
  engine.eval_source(code).await;
  sink.captured()
}

#[tokio::test]
async fn a_seeded_context_seeds_its_isolates() {
  const SPAWN_TWO: &str = r#"
    import { isolate } from "flux:isolate"
    let a = isolate("drawer")
    let b = isolate("drawer")
    let drawn = [await a.draw(), await a.draw(), await b.draw(), Math.random()]
    a.terminate()
    b.terminate()
    console.log(drawn.join())
    "#;
  let first = run_seeded(1, SPAWN_TWO).await.log();
  let again = run_seeded(1, SPAWN_TWO).await.log();
  let other = run_seeded(2, SPAWN_TWO).await.log();
  let values: Vec<&str> = first.split(',').collect();
  assert_eq!(values.len(), 4, "log: {first}");
  assert_eq!(first, again, "the same seed drew differently on a second run");
  assert_ne!(first, other, "another seed drew the same");
  assert_ne!(values[0], values[2], "two isolates drew the same sequence");
  // The parent's first value is the first of seed 1's own sequence
  // (src/tests/random.rs pins it): spawning took nothing from it.
  assert_eq!(values[3], "0.29404672187536485");
}

// A child that cannot start: the failure is the call's rejection (and a
// stream's first error, and what `exited` settles with), never a throw from
// the call expression, so a caller that maps rejections sees it.

#[tokio::test]
async fn an_unknown_module_rejects_the_call() {
  let (out, spawns) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("nope")
    let call = w.anything()
    console.log("promise:", call instanceof Promise)
    await call.then(() => console.log("unexpected resolve"), e => console.log("rejected:", e instanceof Error, e.message))
    try {
      await w.again()
    } catch (e) {
      console.log("again:", e.message)
    }
    "#,
  )
  .await;
  assert!(out.log().contains("promise: true"), "log: {}", out.log());
  assert!(out.log().contains("rejected: true unknown isolate 'nope'"), "log: {}", out.log());
  assert!(out.log().contains("again: unknown isolate 'nope'"), "log: {}", out.log());
  assert_eq!(spawns, 2, "a failed start is remembered: the resolver was not asked again");
  assert!(out.errors().is_empty(), "errors: {}", out.errors());
}

#[tokio::test]
async fn an_unknown_module_ends_a_stream_with_the_error() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("nope")
    try {
      for await (let item of w.counting()) console.log("unexpected item", item)
    } catch (e) {
      console.log("stream:", e instanceof Error, e.message)
    }
    "#,
  )
  .await;
  assert!(out.log().contains("stream: true unknown isolate 'nope'"), "log: {}", out.log());
  assert!(!out.log().contains("unexpected item"), "log: {}", out.log());
  assert!(out.errors().is_empty(), "the call's own rejection went unobserved: {}", out.errors());
}

#[tokio::test]
async fn exited_settles_with_the_start_failure() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("nope")
    console.log("exited:", await w.exited)
    "#,
  )
  .await;
  assert!(out.log().contains("exited: unknown isolate 'nope'"), "log: {}", out.log());
  assert!(out.errors().is_empty(), "errors: {}", out.errors());
}

#[tokio::test]
async fn a_runtime_without_a_resolver_rejects() {
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).build();
  engine
    .eval_source(
      r#"
      import { isolate } from "flux:isolate"
      try {
        await isolate("worker").echoCount()
      } catch (e) {
        console.log("no resolver:", e instanceof Error, e.message)
      }
      "#,
    )
    .await;
  let out = sink.captured();
  assert!(out.log().contains("no resolver: true this runtime cannot spawn isolates"), "log: {}", out.log());
}

// A method pulled off the handle is a native function the trap built; held
// past the engine's end (here in a cycle, which only the runtime's final
// collection reaches), it must not keep the handle object from being
// released ahead of the leak check that ends JS_FreeRuntime, which aborts
// the process. The process surviving the engine's drop is the assertion.
#[tokio::test]
async fn a_detached_method_held_at_teardown_does_not_abort() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    let ring = { call: w.echoCount, stop: w.terminate }
    ring.self = ring
    console.log("count:", await ring.call(1, 2))
    ring.stop()
    "#,
  )
  .await;
  assert!(out.log().contains("count: 2"), "log: {}", out.log());
}

// A heap limit far below the child runtime's own baseline: the child starts
// (the limit takes effect once its startup is done), loading its module
// fails, and the call and `exited` carry that failure instead of a bare
// exit. So far below the baseline QuickJS cannot build its "out of memory"
// error, so the message names the failed module load.
const TINY_MEMORY_LIMIT: usize = 64 * 1024;

#[tokio::test]
async fn a_memory_limit_too_small_to_load_rejects_with_the_failed_load() {
  let (out, _) = run_with_worker(&format!(
    r#"
    import {{ isolate }} from "flux:isolate"
    let w = isolate("worker", {{ memoryLimit: {TINY_MEMORY_LIMIT} }})
    await w.echoCount(1).then(() => console.log("unexpected resolve"), e => console.log("rejected:", e.message))
    console.log("exited:", await w.exited)
    "#
  ))
  .await;
  assert!(out.log().contains("rejected: isolate 'worker' exited: module error: "), "log: {}", out.log());
  assert!(out.log().contains("exited: module error: "), "log: {}", out.log());
  assert!(!out.log().contains("worker loaded"), "the module ran: {}", out.log());
}

// Deep recursion in a child: the child inherits its parent's JS stack limit,
// so the thread it runs on must reserve a native stack above that limit, or
// the recursion overflows the native stack and aborts the process instead of
// throwing a catchable RangeError the call rejects with.
const RECURSER: &str = r#"
export function recurse() { return recurse() }
"#;

/// The parent's JS stack limit, which its child inherits: the largest
/// rquickjs passes to QuickJS, the one the app runtime uses, far above a
/// default thread's native stack. The parent never recurses, so it runs on
/// the test's own thread.
const DEEP_JS_STACK_SIZE: usize = flux::MAX_JS_STACK_SIZE;

#[tokio::test]
async fn deep_recursion_in_an_isolate_rejects_instead_of_aborting() {
  let sink = LogSink::new();
  let engine = FluxEngine::builder()
    .logger(sink.logger())
    .stack_size(DEEP_JS_STACK_SIZE)
    .isolate_resolver(|id| match id {
      "recurser" => Ok(ModuleCode::Source(RECURSER.to_string())),
      _ => Err(format!("unknown isolate '{id}'")),
    })
    .build();
  engine
    .eval_source(
      r#"
      import { isolate } from "flux:isolate"
      let w = isolate("recurser")
      await w.recurse().then(() => console.log("unexpected resolve"), e => console.log("rejected:", e.message))
      w.terminate()
      "#,
    )
    .await;
  let out = sink.captured();
  assert!(out.log().contains("rejected: Maximum call stack size exceeded"), "log: {}", out.log());
}

// A DOMException thrown in the child is a DOMException on the parent, with
// its name and message; an unsendable throw arrives as its text.
#[tokio::test]
async fn a_dom_exception_crosses_as_a_dom_exception() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    try { await w.throwsDom() } catch (e) {
      console.log("dom:", e instanceof DOMException, e instanceof Error, e.name, e.message, e.code)
    }
    try { await w.throwsValue() } catch (e) { console.log("value:", JSON.stringify(e)) }
    try { await w.throwsUnsendable() } catch (e) { console.log("unsendable:", e instanceof Error, e.message) }
    w.terminate()
    "#,
  )
  .await;
  let log = out.log();
  assert!(log.contains("dom: true true TimeoutError child dm 23"), "log: {log}");
  assert!(log.contains(r#"value: {"custom":1}"#), "log: {log}");
  assert!(log.contains("unsendable: true Symbol(unsendable)"), "log: {log}");
  assert!(!log.contains("Object("), "no debug form: {log}");
}

// A child's error is rebuilt from the ECMAScript error constructors as the
// parent's context set them up, never from a global the child names: an
// error named "WebSocket" constructs nothing, and a replaced RangeError
// global is not used. The name, the message and the stack cross cut to a
// bound.
#[tokio::test]
async fn a_child_error_name_reaches_no_global() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    let Range = RangeError
    globalThis.WebSocket = class { constructor() { console.log("constructed WebSocket") } }
    globalThis.RangeError = class { constructor() { console.log("constructed RangeError") } }
    try { await w.throwsNamed("WebSocket", "ws://127.0.0.1:1/") } catch (e) {
      console.log("named:", e instanceof Error, e.constructor === Error, e.name, e.message)
    }
    try { await w.throwsRange() } catch (e) { console.log("range:", e instanceof Range, e.message) }
    try { await w.throwsAggregate() } catch (e) {
      console.log("aggregate:", e instanceof AggregateError, e.message, e.errors.length)
    }
    try { await w.throwsNamed("N".repeat(100000), "m".repeat(1000000)) } catch (e) {
      console.log("cut:", e.name.length, e.message.length)
    }
    try { await w.throwsLongStack() } catch (e) { console.log("stack cut:", e.stack.length) }
    w.terminate()
    "#,
  )
  .await;
  let log = out.log();
  assert!(!log.contains("constructed"), "a global was constructed: {log}");
  assert!(log.contains("named: true true WebSocket ws://127.0.0.1:1/"), "log: {log}");
  assert!(log.contains("range: true child range"), "log: {log}");
  assert!(log.contains("aggregate: true child aggregate 0"), "log: {log}");
  assert!(log.contains("cut: 256 65536"), "log: {log}");
  assert!(log.contains("stack cut: 65536"), "log: {log}");
}

// A dependent signal nothing but the call holds still aborts the call: the
// call's wait holds it.
#[tokio::test]
async fn a_call_holds_its_dependent_signal() {
  let (out, _) = run_with_worker(
    r#"
    import { isolate } from "flux:isolate"
    let w = isolate("worker")
    let c = new AbortController()
    let p = w.slow(2000, "held", AbortSignal.any([c.signal]))
    ;(() => { let a = []; for (let i = 0; i < 300000; i++) a.push({ a }) })()
    setTimeout(() => c.abort(new Error("stop")), 20)
    try { await p } catch (e) { console.log("aborted with", e.message) }
    w.terminate()
    "#,
  )
  .await;
  assert!(out.log().contains("aborted with stop"), "log: {}", out.log());
}
