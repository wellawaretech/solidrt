#![cfg(feature = "compile")]

mod common;

use common::run_source;

// The promise tests are flux/tests/promises.test.ts, run by sol test. What
// stays here is what a test inside the engine cannot observe: under
// flux:test an uncaught rejection fails the test, so whether and when the
// host is told is only visible from here.
//
// The host promise rejection tracker reports a rejection only if it is still
// unhandled once the job queue drains, so a rejection handled a microtask later
// (e.g. `.catch()`) must not be reported. See plugins/rejections.rs.

#[tokio::test]
async fn unhandled_rejection_is_reported() {
  let out = run_source("Promise.reject(new Error('boom-unhandled'))").await;
  assert!(
    out.errors().contains("boom-unhandled"),
    "expected an unhandled rejection to be reported, got errors: {:?}",
    out.errors()
  );
}

#[tokio::test]
async fn handled_rejection_is_not_reported() {
  let out = run_source("Promise.reject(new Error('boom-handled')).catch(() => {})").await;
  assert!(!out.has_error(), "a synchronously-handled rejection should not be reported, got errors: {:?}", out.errors());
}

#[tokio::test]
async fn unhandled_async_throw_is_reported() {
  let out = run_source(
    r#"
            async function f() { throw new Error('boom-async-await') }
            f()
            "#,
  )
  .await;
  assert!(
    out.errors().contains("boom-async-await"),
    "expected an unhandled async rejection to be reported, got errors: {:?}",
    out.errors()
  );
}

#[tokio::test]
async fn handled_async_throw_is_not_reported() {
  let out = run_source(
    r#"
            async function g() { throw new Error('boom-async-caught') }
            g().catch(() => {})
            "#,
  )
  .await;
  assert!(!out.has_error(), "a caught async rejection should not be reported, got errors: {:?}", out.errors());
}

/// Run `code` with a log sink and an `on_uncaught` hook; returns the log and
/// what the hook was told.
async fn run_with_hook(code: &str) -> (common::Captured, Vec<String>) {
  let sink = common::LogSink::new();
  let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
  let hook = told.clone();
  let engine = flux::FluxEngine::builder()
    .logger(sink.logger())
    .on_uncaught(move |msg| hook.lock().expect("hook log poisoned").push(msg.to_string()))
    .build();
  engine.eval_source(code).await;
  let told = told.lock().expect("hook log poisoned").clone();
  (sink.captured(), told)
}

// The global's `error` event comes first: a
// listener that cancels it handles the error, so neither the log nor the
// host's hook hears of it.
#[tokio::test]
async fn cancelled_error_event_reaches_neither_log_nor_host() {
  let (out, told) = run_with_hook(
    r#"
      addEventListener("error", (event) => { console.log("seen:", event.error.message); event.preventDefault() })
      setTimeout(() => { throw new Error("boom-cancelled") }, 0)
    "#,
  )
  .await;
  assert!(out.log().contains("seen: boom-cancelled"), "log: {}", out.log());
  assert!(!out.has_error(), "a cancelled error is not logged: {}", out.errors());
  assert!(told.is_empty(), "a cancelled error does not reach the host: {told:?}");
}

#[tokio::test]
async fn uncancelled_error_event_reaches_log_and_host() {
  let (out, told) = run_with_hook(
    r#"
      addEventListener("error", (event) => console.log("seen:", event.error.message))
      setTimeout(() => { throw new Error("boom-uncancelled") }, 0)
    "#,
  )
  .await;
  assert!(out.log().contains("seen: boom-uncancelled"), "log: {}", out.log());
  assert!(out.errors().contains("boom-uncancelled"), "errors: {}", out.errors());
  assert_eq!(told.len(), 1, "the host is told once: {told:?}");
  assert!(told[0].contains("setTimeout callback") && told[0].contains("boom-uncancelled"), "told: {told:?}");
}

// A throw inside an `error` listener goes to the host: HTML's "in error
// reporting mode", no second event for it.
#[tokio::test]
async fn throw_in_error_listener_reaches_host_without_second_event() {
  let (out, told) = run_with_hook(
    r#"
      let events = 0
      addEventListener("error", (event) => {
        events++
        event.preventDefault()
        if (event.error.message === "first") throw new Error("from-listener")
      })
      setTimeout(() => { throw new Error("first") }, 0)
      setTimeout(() => console.log("events:", events), 10)
    "#,
  )
  .await;
  assert!(out.log().contains("events: 1"), "log: {}", out.log());
  assert_eq!(told.len(), 1, "only the listener's throw reaches the host: {told:?}");
  assert!(told[0].contains("from-listener"), "told: {told:?}");
}

// A DOMException is an Error by its prototype, not by its engine class:
// the log and the host get its name, message and stack, as for any Error.
#[tokio::test]
async fn uncaught_dom_exception_is_logged_with_name_message_and_stack() {
  let (out, told) = run_with_hook(
    r#"
      function thrower() { AbortSignal.abort().throwIfAborted() }
      setTimeout(thrower, 0)
      Promise.reject(new DOMException("rejected-dm", "TimeoutError"))
    "#,
  )
  .await;
  let errors = out.lines_at(flux::LogLevel::Error);
  assert_eq!(errors.len(), 2, "errors: {errors:?}");
  let rejection = errors.iter().find(|e| e.contains("rejected-dm")).expect("the rejection is logged");
  assert!(rejection.starts_with("Uncaught (in promise) TimeoutError: rejected-dm\n"), "{rejection}");
  assert!(rejection.contains("    at "), "the rejection's stack: {rejection}");
  let thrown = errors.iter().find(|e| e.contains("setTimeout callback")).expect("the throw is logged");
  assert!(thrown.contains("AbortError: signal is aborted without reason\n"), "{thrown}");
  assert!(thrown.contains("thrower"), "the throw's stack: {thrown}");
  assert!(!errors.iter().any(|e| e.contains("Object(")), "no debug form: {errors:?}");
  let mut told = told;
  let mut logged: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
  told.sort();
  logged.sort();
  assert_eq!(told, logged, "the host is told what the log shows");
}

// HTML reports a module's own exception: a top-level throw and a rejected
// top-level await fire the global's `error` event first, and a cancelled
// one goes no further.
#[tokio::test]
async fn module_top_level_throw_fires_error_first() {
  let (out, told) = run_with_hook(
    r#"
      addEventListener("error", (event) => { console.log("seen:", event.message); event.preventDefault() })
      throw new Error("top-level")
    "#,
  )
  .await;
  assert!(out.log().contains("seen: Uncaught Error: top-level"), "log: {}", out.log());
  assert!(!out.has_error(), "a cancelled module error is not logged: {}", out.errors());
  assert!(told.is_empty(), "nor told to the host: {told:?}");

  let (out, told) = run_with_hook(
    r#"
      addEventListener("error", (event) => { console.log("seen:", event.message); event.preventDefault() })
      await new Promise((_, reject) => setTimeout(() => reject(new RangeError("awaited")), 0))
    "#,
  )
  .await;
  assert!(out.log().contains("seen: Uncaught RangeError: awaited"), "log: {}", out.log());
  assert!(!out.has_error(), "a cancelled top-level await rejection is not logged: {}", out.errors());
  assert!(told.is_empty(), "nor told to the host: {told:?}");

  let (out, told) = run_with_hook(r#"throw new Error("top-level-uncancelled")"#).await;
  assert_eq!(out.lines_at(flux::LogLevel::Error).len(), 1, "logged once: {}", out.errors());
  assert_eq!(told.len(), 1, "told once: {told:?}");
}

// A failed job (a FinalizationRegistry callback that throws: the engine
// runs it as a job) is an uncaught error like any other: the `error` event
// first, then the log and the host.
#[tokio::test]
async fn a_failed_job_fires_error_first() {
  const FINALIZER: &str = r#"
    let fr = new FinalizationRegistry((tag) => { throw new DOMException("from finalizer " + tag, "AbortError") })
    ;(() => { fr.register({}, "a") })()
    setTimeout(() => console.log("end"), 20)
  "#;
  let (out, told) = run_with_hook(FINALIZER).await;
  let errors = out.lines_at(flux::LogLevel::Error);
  assert_eq!(errors.len(), 1, "errors: {errors:?}");
  assert!(errors[0].starts_with("job error: AbortError: from finalizer a"), "{}", errors[0]);
  assert_eq!(told.len(), 1, "told: {told:?}");

  let cancelled = format!(
    r#"addEventListener("error", (e) => {{ console.log("seen:", e.message); e.preventDefault() }})
    {FINALIZER}"#
  );
  let (out, told) = run_with_hook(&cancelled).await;
  assert!(out.log().contains("seen: Uncaught AbortError: from finalizer a"), "log: {}", out.log());
  assert!(!out.has_error(), "a cancelled job error is not logged: {}", out.errors());
  assert!(told.is_empty(), "nor told: {told:?}");
}

// A getter that reports an error while the error holding it is described
// does not fan out: the nested report describes the object by its type and
// reads none of its properties.
#[tokio::test]
async fn a_report_from_a_getter_does_not_fan_out() {
  /// Reports the run may produce at most: the outer one and one nested per
  /// property read.
  const MAX_REPORTS: usize = 8;
  let (out, told) = run_with_hook(
    r#"
      let n = 0
      let o = { get name() { n++; reportError(o); return "R" } }
      reportError(o)
      console.log("getter runs", n)
    "#,
  )
  .await;
  assert!(out.log().contains("getter runs 1"), "log: {}", out.log());
  let errors = out.lines_at(flux::LogLevel::Error);
  assert!(errors.len() <= MAX_REPORTS, "bounded: {errors:?}");
  assert!(errors.iter().any(|e| e.contains("reportError: [object]")), "the nested one is shallow: {errors:?}");
  assert!(errors.iter().any(|e| e.contains("reportError: R")), "the outer one is whole: {errors:?}");
  assert_eq!(told.len(), errors.len());
}

// A thrown function or class is shown as its source, as the browsers do.
#[tokio::test]
async fn a_thrown_function_is_its_source() {
  let (out, _) = run_with_hook(
    r#"
      addEventListener("error", (e) => { console.log("seen:", e.message); e.preventDefault() })
      setTimeout(() => { throw function foo() { return 1 } }, 0)
      setTimeout(() => { throw class Bar {} }, 1)
    "#,
  )
  .await;
  assert!(out.log().contains("seen: Uncaught function foo() { return 1 }"), "log: {}", out.log());
  assert!(out.log().contains("seen: Uncaught class Bar {}"), "log: {}", out.log());
}

// A rejection is reported at the first point the job queue is dry after it,
// whatever else stands: here between the ticks of an interval, not when the
// interval ends.
#[tokio::test]
async fn rejection_is_reported_while_an_interval_stands() {
  let out = run_source(
    r#"
      let ticks = 0
      let id = setInterval(() => console.log("tick", ++ticks), 5)
      setTimeout(() => Promise.reject(new Error("during-interval")), 10)
      setTimeout(() => { clearInterval(id); console.log("last") }, 100)
    "#,
  )
  .await;
  let ordered = out.ordered();
  let error = ordered.iter().position(|(_, m)| m.contains("during-interval")).expect("the rejection is reported");
  let last = ordered.iter().position(|(_, m)| *m == "last").expect("the interval ends");
  assert!(error < last, "reported before the interval ends: {ordered:?}");
  let tick_after = ordered[error..].iter().any(|(level, m)| *level == flux::LogLevel::Log && m.starts_with("tick"));
  assert!(tick_after, "ticks go on after the report: {ordered:?}");
}

#[cfg(feature = "http")]
#[tokio::test]
async fn rejection_is_reported_while_a_server_stands() {
  let out = run_source(
    r#"
      import { serve } from "flux:http"
      let server = serve({ port: 0, fetch: () => "up" })
      setTimeout(() => Promise.reject(new Error("during-server")), 10)
      setTimeout(() => { console.log("closing"); server.close() }, 150)
    "#,
  )
  .await;
  let ordered = out.ordered();
  let error = ordered.iter().position(|(_, m)| m.contains("during-server")).expect("the rejection is reported");
  let closing = ordered.iter().position(|(_, m)| *m == "closing").expect("the server closes");
  assert!(error < closing, "reported while the server stands: {ordered:?}");
}

#[tokio::test]
async fn rejections_are_reported_in_order() {
  let out = run_source("Promise.reject(1); Promise.reject(new Error('two')); Promise.reject({ code: 3 })").await;
  assert_eq!(
    out.lines_at(flux::LogLevel::Error).iter().map(|e| e.lines().next().unwrap_or("")).collect::<Vec<_>>(),
    vec!["Uncaught (in promise) 1", "Uncaught (in promise) Error: two", "Uncaught (in promise) { code: 3 }"]
  );
}

#[tokio::test]
async fn a_rejection_handled_in_the_same_checkpoint_is_not_reported() {
  let out = run_source(
    r#"
      setTimeout(() => {
        let p = Promise.reject(new Error("late-handled"))
        queueMicrotask(() => queueMicrotask(() => p.catch(() => console.log("handled"))))
      }, 0)
    "#,
  )
  .await;
  assert!(out.log().contains("handled"), "log: {}", out.log());
  assert!(!out.has_error(), "handled in the same checkpoint: {}", out.errors());
}

// The log holds the promise until its report: a promise nothing references
// any more is still reported, whatever is allocated after it.
#[tokio::test]
async fn a_collected_promise_is_still_reported() {
  let out = run_source(
    r#"
      ;(() => { Promise.reject(new Error("kept")) })()
      for (let i = 0; i < 20000; i++) Promise.reject(i).catch(() => {})
    "#,
  )
  .await;
  assert_eq!(out.lines_at(flux::LogLevel::Error).len(), 1, "errors: {}", out.errors());
  assert!(out.errors().contains("kept"), "errors: {}", out.errors());
}

#[tokio::test]
async fn on_uncaught_sees_it_before_the_engine_ends() {
  /// How long the script keeps the engine running after the rejection.
  const STANDING_MS: u64 = 400;
  let start = std::time::Instant::now();
  let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
  let hook = seen.clone();
  let engine = flux::FluxEngine::builder()
    .logger(common::LogSink::new().logger())
    .on_uncaught(move |_| {
      hook.lock().expect("hook state poisoned").get_or_insert(start.elapsed());
    })
    .build();
  engine
    .eval_source(&format!(
      "setTimeout(() => {{}}, {STANDING_MS}); setTimeout(() => Promise.reject(new Error('early')), 5)"
    ))
    .await;
  let ended = start.elapsed();
  let seen = seen.lock().expect("hook state poisoned").expect("the hook was told");
  assert!(seen + std::time::Duration::from_millis(STANDING_MS / 2) < ended, "told at {seen:?}, ended at {ended:?}");
}

#[tokio::test]
async fn a_cancelled_unhandledrejection_is_not_reported() {
  let (out, told) = run_with_hook(
    r#"
      addEventListener("unhandledrejection", (event) => {
        console.log("seen:", event.reason.message, event.promise instanceof Promise)
        event.preventDefault()
      })
      Promise.reject(new Error("cancelled-rejection"))
    "#,
  )
  .await;
  assert!(out.log().contains("seen: cancelled-rejection true"), "log: {}", out.log());
  assert!(!out.has_error(), "not logged: {}", out.errors());
  assert!(told.is_empty(), "not told: {told:?}");
}

#[tokio::test]
async fn an_uncancelled_unhandledrejection_is_reported() {
  let (out, told) = run_with_hook(
    r#"
      addEventListener("unhandledrejection", (event) => console.log("seen:", event.reason.message))
      Promise.reject(new Error("uncancelled-rejection"))
    "#,
  )
  .await;
  assert!(out.log().contains("seen: uncancelled-rejection"), "log: {}", out.log());
  assert!(out.errors().contains("Uncaught (in promise) Error: uncancelled-rejection"), "{}", out.errors());
  assert_eq!(told.len(), 1, "told once: {told:?}");
}

// The last checkpoint runs listeners too: work one of them queues still
// runs before the engine ends.
#[tokio::test]
async fn work_a_rejection_listener_queues_at_the_end_still_runs() {
  let out = run_source(
    r#"
      addEventListener("unhandledrejection", (event) => {
        event.preventDefault()
        Promise.resolve().then(() => console.log("after the listener"))
      })
      setTimeout(() => Promise.reject(new Error("last")), 0)
    "#,
  )
  .await;
  assert!(out.log().contains("after the listener"), "log: {}", out.log());
  assert!(!out.has_error(), "cancelled: {}", out.errors());
}

// A listener that rejects again on every event does not starve the loop:
// after a checkpoint that fired an event the runtime gets a turn, so a
// timer still fires.
#[tokio::test]
async fn a_listener_that_rejects_again_does_not_starve_the_timers() {
  /// What the run may take, at most, in a debug build.
  const RUN_BOUND: std::time::Duration = std::time::Duration::from_secs(20);
  let run = run_source(
    r#"
      let listener = (event) => { event.preventDefault(); Promise.reject(new Error("again")) }
      addEventListener("unhandledrejection", listener)
      Promise.reject(new Error("first"))
      setTimeout(() => { removeEventListener("unhandledrejection", listener); console.log("timer fired") }, 50)
    "#,
  );
  let out = tokio::time::timeout(RUN_BOUND, run).await.expect("the engine ended");
  assert!(out.log().contains("timer fired"), "log: {}", out.log());
}

// A failed entry module forgets only the engine's own duplicate of its
// throw: the app's rejection with the same value is still reported.
#[tokio::test]
async fn the_modules_throw_does_not_hide_an_apps_rejection_of_the_same_value() {
  let out = run_source("Promise.reject(1); throw 1").await;
  let errors = out.lines_at(flux::LogLevel::Error);
  assert_eq!(errors.len(), 2, "errors: {errors:?}");
  assert!(errors.iter().any(|e| *e == "Uncaught (in promise) 1"), "errors: {errors:?}");

  let out = run_source("let shared = new Error('shared'); Promise.reject(shared); throw shared").await;
  let errors = out.lines_at(flux::LogLevel::Error);
  assert_eq!(errors.len(), 2, "errors: {errors:?}");
  assert!(errors.iter().any(|e| e.starts_with("Uncaught (in promise) Error: shared")), "errors: {errors:?}");
}
