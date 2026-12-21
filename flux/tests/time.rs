#![cfg(feature = "compile")]

mod common;

use common::run_source;

// The timer and microtask tests are flux/tests/time.test.ts, run by sol
// test. What stays here is what a test inside the engine cannot observe:
// under flux:test an uncaught error fails the test, so the report itself is
// only visible to the host.

// A throw in a queueMicrotask callback is reported as the callback's, and
// the microtask after it still runs.
#[tokio::test]
async fn queue_microtask_throw_is_reported_and_the_next_runs() {
  let out =
    run_source(r#"queueMicrotask(() => { throw new Error("boom") }); queueMicrotask(() => console.log("next ran"))"#)
      .await;
  let errors = out.errors();
  assert!(errors.contains("queueMicrotask callback") && errors.contains("Error: boom"), "errors: {errors}");
  assert!(out.log().contains("next ran"), "log: {}", out.log());
}

// AbortSignal.timeout does not hold the engine: the work a timeout bounds
// does. With nothing else pending, the program ends long before the
// timeout is due.
#[tokio::test]
async fn pending_abort_timeout_does_not_keep_the_engine() {
  /// Far longer than the run may take: the engine must end without it.
  const TIMEOUT_MS: u64 = 600_000;
  /// What the run may take, at most, in a debug build.
  const RUN_BOUND: std::time::Duration = std::time::Duration::from_secs(20);
  let code = format!(r#"AbortSignal.timeout({TIMEOUT_MS}); console.log("registered")"#);
  let out = tokio::time::timeout(RUN_BOUND, run_source(&code)).await.expect("the engine ended");
  assert!(out.log().contains("registered"), "log: {}", out.log());
}

// It still fires while something else holds the engine.
#[tokio::test]
async fn abort_timeout_fires_while_the_engine_runs() {
  let out = run_source(
    r#"
      let signal = AbortSignal.timeout(5)
      signal.onabort = () => console.log("aborted:", signal.reason.name)
      setTimeout(() => {}, 100)
    "#,
  )
  .await;
  assert!(out.log().contains("aborted: TimeoutError"), "log: {}", out.log());
}

// An interval that clears itself from its own callback is not called again,
// even when its ticks come due at once (the loop was blocked past several
// periods).
#[tokio::test]
async fn an_interval_cleared_in_its_callback_is_not_called_again() {
  let out = run_source(
    r#"
      let calls = 0
      let id = setInterval(() => {
        calls++
        if (calls === 1) {
          let until = Date.now() + 30
          while (Date.now() < until) {}
        }
        if (calls === 2) clearInterval(id)
      }, 1)
      setTimeout(() => console.log("calls:", calls), 60)
    "#,
  )
  .await;
  assert!(out.log().contains("calls: 2"), "log: {}", out.log());
}

// Missed periods collapse: a callback that blocks past many periods is
// followed by one call, not a burst of the missed ones.
#[tokio::test]
async fn missed_interval_periods_collapse() {
  let out = run_source(
    r#"
      let calls = 0
      let id = setInterval(() => {
        calls++
        if (calls === 1) {
          let until = Date.now() + 50
          while (Date.now() < until) {}
          setTimeout(() => { clearInterval(id); console.log("calls:", calls) }, 0)
        }
      }, 5)
    "#,
  )
  .await;
  assert!(out.log().contains("calls: 1") || out.log().contains("calls: 2"), "log: {}", out.log());
}

// A wall-clock interval with a period of 0 (omitted, 0, NaN, Infinity, a
// string that is no number) runs, and the engine does not abort.
#[tokio::test]
async fn an_interval_with_a_zero_period_runs() {
  let out = run_source(
    r#"
      for (let period of [undefined, 0, NaN, Infinity, "abc", -5]) {
        let calls = 0
        let id = setInterval(() => { if (++calls === 2) { clearInterval(id); console.log("ran", String(period)) } }, period)
      }
    "#,
  )
  .await;
  for period in ["undefined", "0", "NaN", "Infinity", "abc", "-5"] {
    assert!(out.log().contains(&format!("ran {period}")), "{period}: {}", out.log());
  }
}
