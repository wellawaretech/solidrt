#![cfg(feature = "compile")]

mod common;

use common::{run_source, LogSink};
use flux::rquickjs::{function::MutFn, Ctx, Function, JsLifetime};
use flux::{compile_source, on_shutdown, CtxLogger, FluxEngine, LogLevel, ModuleCode};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

// Engine-level public API: custom plugins, injected userdata, shutdown hooks,
// precompiled bytecode, top-level error reporting, the stack-size limit, the
// interrupt flag, and the memory limit.
// (ExecHandle is exercised in events.rs.)

#[derive(Clone, JsLifetime)]
struct Identity(#[qjs(skip_trace)] String);

fn identity_plugin(ctx: Ctx<'_>) {
  ctx.logger().log("plugin init");
  ctx.store_userdata(Identity("flux".into())).expect("store userdata");
  let whoami = Function::new(
    ctx.clone(),
    MutFn::from(|ctx: Ctx<'_>| -> String { ctx.userdata::<Identity>().expect("identity userdata").0.clone() }),
  )
  .expect("create whoami function");
  ctx.globals().set("whoami", whoami).expect("set whoami");
}

#[tokio::test]
async fn custom_plugin_stores_userdata_and_global() {
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).plugin(identity_plugin).build();
  engine.eval_source(r#"console.log("hello " + whoami())"#).await;
  // The plugin ran (logged "plugin init") and exposed a global that read the
  // userdata it stored.
  assert_eq!(sink.captured().lines_at(LogLevel::Log), vec!["plugin init", "hello flux"]);
}

fn shutdown_plugin(ctx: Ctx<'_>) {
  on_shutdown(&ctx, |logger| logger.log("shutdown ran"));
}

#[tokio::test]
async fn shutdown_hook_runs_after_event_loop() {
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).plugin(shutdown_plugin).build();
  engine.eval_source(r#"console.log("during")"#).await;
  // The hook runs after the loop ends, with a working logger, so it lands last.
  assert_eq!(sink.captured().lines_at(LogLevel::Log), vec!["during", "shutdown ran"]);
}

#[tokio::test]
async fn eval_precompiled_bytecode() {
  let bytecode = compile_source(r#"console.log("from bytecode")"#, "main");
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).build();
  engine.eval(bytecode).await;
  assert_eq!(sink.captured().log(), "from bytecode");
}

#[tokio::test]
async fn top_level_throw_is_reported() {
  let out = run_source(r#"throw new Error("top level boom")"#).await;
  assert!(out.has_error(), "expected a top-level throw to be reported as an error");
}

#[tokio::test]
async fn stack_size_limit_catches_overflow() {
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).stack_size(256 * 1024).build();
  engine
    .eval_source(
      r#"
            console.log("before");
            function r(n) { return r(n + 1); }
            try { r(0); } catch (e) { console.log("overflow caught"); }
            "#,
    )
    .await;
  // Normal code runs under the limit; unbounded recursion overflows and throws
  // a catchable error rather than crashing the process.
  assert_eq!(sink.captured().log(), "before\noverflow caught");
}

// A limit above the cap would reach QuickJS as "no check at all", so the
// builder refuses it where the embedder sets it.
#[test]
#[should_panic(expected = "the largest limit rquickjs passes to QuickJS")]
fn stack_size_above_the_cap_panics() {
  let _ = FluxEngine::builder().stack_size(flux::MAX_JS_STACK_SIZE + 1);
}

#[tokio::test]
async fn interrupt_flag_set_at_start_spares_startup_and_stops_entry() {
  // A flag already set when the engine starts (an isolate killed while it
  // starts): the engine's own startup still completes, and the entry is
  // interrupted at its first check, so a busy loop ends and is reported.
  let sink = LogSink::new();
  let flag = Arc::new(AtomicBool::new(true));
  let engine = FluxEngine::builder().logger(sink.logger()).interrupt_flag(flag).build();
  engine.eval_source("for (;;) {}").await;
  let captured = sink.captured();
  let errors = captured.lines_at(LogLevel::Error);
  assert_eq!(errors.len(), 1, "expected one error, got {errors:?}");
  assert!(errors[0].contains("interrupted"), "expected the interruption, got {errors:?}");
}

// A heap limit far below what the engine's own startup allocates, so any
// allocation after startup fails at once.
const TINY_MEMORY_LIMIT: usize = 64 * 1024;

#[tokio::test]
async fn memory_limit_below_baseline_spares_startup_and_fails_entry() {
  // The limit takes effect once startup is done: the engine starts, and
  // loading the entry fails and is reported. So far below the baseline
  // QuickJS has no room to build its "out of memory" error and throws null
  // instead, so the report names the module load, not the cause.
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).memory_limit(TINY_MEMORY_LIMIT).build();
  engine.eval_source("let a = [1, 2, 3]; console.log(a.length)").await;
  let captured = sink.captured();
  let errors = captured.lines_at(LogLevel::Error);
  assert_eq!(errors.len(), 1, "expected one error, got {errors:?}");
  assert!(errors[0].starts_with("module error: "), "expected the failed module load, got {errors:?}");
  assert!(captured.lines_at(LogLevel::Log).is_empty(), "the entry ran: {:?}", captured.lines_at(LogLevel::Log));
}

#[tokio::test]
async fn a_cut_run_with_a_pending_top_level_await_tears_down() {
  // An embedder that drops the evaluation (a cut background run) while the
  // entry still awaits at its top level: the runtime frees cleanly, which it
  // did not while the completion handler held the module as a Rust capture.
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).interrupt_flag(Arc::new(AtomicBool::new(false))).build();
  let eval = engine.eval_module_or(
    "main".into(),
    ModuleCode::Source("await new Promise(r => setTimeout(r, 60000))".into()),
    |_, _| {},
    |_| {},
  );
  let cut = tokio::time::timeout(std::time::Duration::from_millis(300), eval).await;
  assert!(cut.is_err(), "the entry must still be awaiting when it is cut");
  assert!(!sink.captured().has_error());
}

// The headroom of the heap tests, and the garbage one turn of their script
// leaves: a quarter of it.
const HEADROOM: usize = 4 * 1024 * 1024;
const TURN_BYTES: usize = HEADROOM / 4;

fn heap_plugin(ctx: Ctx<'_>) {
  let globals = ctx.globals();
  let grown = Function::new(ctx.clone(), |ctx: Ctx<'_>| flux::heap::grown(&ctx) as f64).expect("create grown");
  globals.set("grown", grown).expect("set grown");
  let set_headroom =
    Function::new(ctx.clone(), |ctx: Ctx<'_>, bytes: f64| flux::heap::set_headroom(&ctx, bytes as usize))
      .expect("create setHeadroom");
  globals.set("setHeadroom", set_headroom).expect("set setHeadroom");
}

// Runs `code` with `leave()`, which drops a cycle of TURN_BYTES, `turn()`,
// which gives the engine's loop a turn, and the count of the collections.
async fn run_heap(builder: flux::FluxEngineBuilder, code: &str) -> Vec<String> {
  let sink = LogSink::new();
  let engine = builder.logger(sink.logger()).plugin(heap_plugin).build();
  let code = format!(
    r#"import {{ memoryUsage, collectGarbage }} from "flux:process"
    let count = () => memoryUsage().collections.count
    let turn = () => new Promise(done => setTimeout(done, 1))
    let leave = () => {{ let c = {{}}; c.self = c; c.bytes = new ArrayBuffer({TURN_BYTES}) }}
    {code}"#
  );
  engine.eval_source(&code).await;
  let captured = sink.captured();
  assert!(!captured.has_error(), "{}", captured.errors());
  captured.lines_at(LogLevel::Log).into_iter().map(str::to_string).collect()
}

// Six quarters of the headroom, each in a turn of its own.
const GROW_PAST_THE_HEADROOM: &str = r#"
  collectGarbage()
  let before = count()
  for (let i = 0; i < 6; i++) { leave(); await turn() }
  console.log(count() - before)
"#;

#[tokio::test]
async fn an_engine_with_a_headroom_leaves_the_collection_to_its_host() {
  let code = format!("{GROW_PAST_THE_HEADROOM} console.log(grown() > {HEADROOM})");
  assert_eq!(run_heap(FluxEngine::builder().heap_headroom(HEADROOM), &code).await, ["0", "true"]);
}

#[tokio::test]
async fn an_engine_without_a_headroom_keeps_its_own_rule() {
  let ran = run_heap(FluxEngine::builder(), GROW_PAST_THE_HEADROOM).await;
  assert!(ran[0].parse::<u32>().expect("a count") > 0, "{ran:?}");
}

#[tokio::test]
async fn a_memory_limit_keeps_the_engines_rule() {
  // Far over the limit in total: each cycle is collected as the next comes.
  let code = "for (let i = 0; i < 20; i++) { leave(); await turn() } console.log(count() > 0)";
  let builder = FluxEngine::builder().heap_headroom(usize::MAX).memory_limit(2 * HEADROOM);
  assert_eq!(run_heap(builder, code).await, ["true"]);
}

#[tokio::test]
async fn a_host_that_never_collects_meets_the_engines_threshold() {
  let code = "collectGarbage(); let before = count()
    for (let i = 0; i < 12; i++) { leave(); await turn() }
    console.log(count() - before, memoryUsage().collections.last.cause)";
  assert_eq!(run_heap(FluxEngine::builder().heap_headroom(HEADROOM), code).await, ["1 engine"]);
}

#[tokio::test]
async fn a_new_headroom_moves_the_engines_threshold() {
  let code = format!(
    "collectGarbage(); let before = count(); setHeadroom({TURN_BYTES}); await turn()
    for (let i = 0; i < 6; i++) {{ leave(); await turn() }}
    console.log(count() > before)"
  );
  assert_eq!(run_heap(FluxEngine::builder().heap_headroom(usize::MAX), &code).await, ["true"]);
}
