use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::entry::{WindowlessFlags, COMMAND_LINE_WAKE};
use crate::wake::Wake;
use crate::windowless_host::{run_engine, WindowlessOutcome, WindowlessRun};
use crate::AppSource;

/// The budget of a test run: generous for a debug build on a slow runner
/// (an engine and a runtime are built per run). A run that ends on its own
/// reads `Ended` or `Exited`, which already says it did not wait for this.
const TEST_DEADLINE: Duration = Duration::from_secs(3);

fn wake() -> Wake {
  Wake { reason: "test".to_string(), data: vec![("note".to_string(), "hello".to_string())] }
}

// Run `source` as the background entry for `wake()`, with no platform (the
// engine needs none), and time it.
fn run(source: &str) -> (WindowlessOutcome, Duration) {
  let run = WindowlessRun {
    entry: AppSource::Text(source.to_string()),
    wake: wake(),
    deadline: TEST_DEADLINE,
    excluded_capabilities: Vec::new(),
    args: Vec::new(),
  };
  let started = Instant::now();
  let outcome = run_engine(&run, None, &|builder| builder, Arc::new(AtomicBool::new(false)));
  (outcome, started.elapsed())
}

#[test]
fn outcomes_map_to_the_command_line_exit_codes() {
  assert_eq!(WindowlessOutcome::Ended.exit_code(), 0);
  assert_eq!(WindowlessOutcome::Exited.exit_code(), 0);
  assert_eq!(WindowlessOutcome::Stopped.exit_code(), 0);
  assert_eq!(WindowlessOutcome::Failed.exit_code(), 1);
  assert_eq!(WindowlessOutcome::Deadline.exit_code(), 3);
}

#[test]
fn a_top_level_wake_handler_ends_the_run_when_its_work_is_done() {
  // The handler's own listener holds nothing once the top level has run.
  let (outcome, _) = run(r#"import { on } from "sol:events"; on("wake", () => { setTimeout(() => {}, 10) })"#);
  assert_eq!(outcome, WindowlessOutcome::Ended);
}

#[test]
fn the_handler_sees_reason_and_data() {
  // exit() only when the shape is right; anything else throws (Failed).
  let (outcome, _) = run(
    r#"
    import { on } from "sol:events"
    import { exit } from "sol:app"
    on("wake", (wake) => {
      let keys = Object.keys(wake).sort().join(",")
      let data = Object.entries(wake.data).map(([k, v]) => `${k}=${v}`).join(",")
      if (keys === "data,reason" && wake.reason === "test" && data === "note=hello") exit()
      else throw new Error(`unexpected wake: ${keys} ${wake.reason} ${data}`)
    })
    "#,
  );
  assert_eq!(outcome, WindowlessOutcome::Exited);
}

#[test]
fn exit_ends_the_run_at_once() {
  let (outcome, _) = run(r#"import { exit } from "sol:app"; setInterval(() => {}, 10); exit()"#);
  assert_eq!(outcome, WindowlessOutcome::Exited);
}

#[test]
fn an_uncaught_error_fails_the_run() {
  let (outcome, _) = run(r#"import { on } from "sol:events"; on("wake", () => { throw new Error("on purpose") })"#);
  assert_eq!(outcome, WindowlessOutcome::Failed);
}

#[test]
fn work_that_never_ends_meets_the_deadline() {
  let (outcome, took) = run(r#"setInterval(() => {}, 10)"#);
  assert_eq!(outcome, WindowlessOutcome::Deadline);
  assert!(took >= TEST_DEADLINE, "the run took {took:?}");
}

#[test]
fn a_late_wake_subscriber_holds_the_run_to_its_deadline() {
  // Subscribed after the top level ran: its listener is a hold again.
  let (outcome, _) = run(r#"import { on } from "sol:events"; setTimeout(() => on("wake", () => {}), 0)"#);
  assert_eq!(outcome, WindowlessOutcome::Deadline);
}

fn args(list: &[&str]) -> std::vec::IntoIter<String> {
  list.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
}

#[test]
fn flags_take_their_values() {
  let mut flags = WindowlessFlags::new();
  let mut rest = args(&["boot", "note=a=b", "2.5"]);
  assert_eq!(flags.take("--windowless", &mut rest), Ok(true));
  assert_eq!(flags.take("--wake", &mut rest), Ok(true));
  assert_eq!(flags.take("--wake-data", &mut rest), Ok(true));
  assert_eq!(flags.take("--deadline", &mut rest), Ok(true));
  assert_eq!(flags.take("app.js", &mut rest), Ok(false));
  assert!(flags.on);
  assert_eq!(flags.deadline, Duration::from_millis(2500));
  // A value may hold "=": the key ends at the first one.
  assert_eq!(flags.wake(), Wake { reason: "boot".to_string(), data: vec![("note".to_string(), "a=b".to_string())] });
}

#[test]
fn wake_data_needs_an_equals_sign() {
  let mut flags = WindowlessFlags::new();
  assert!(flags.take("--wake-data", &mut args(&["note"])).is_err());
  assert!(flags.take("--wake-data", &mut args(&[])).is_err());
}

#[test]
fn the_deadline_must_be_a_positive_number_of_seconds() {
  let mut flags = WindowlessFlags::new();
  for bad in ["0", "-1", "soon", "NaN", "inf"] {
    assert!(flags.take("--deadline", &mut args(&[bad])).is_err(), "{bad} was taken");
  }
  assert!(flags.take("--deadline", &mut args(&[])).is_err());
  assert_eq!(flags.deadline, crate::windowless_host::DEFAULT_DEADLINE);
}

#[test]
fn the_wake_reason_defaults_to_the_command_line() {
  let flags = WindowlessFlags::new();
  assert_eq!(flags.wake(), Wake { reason: COMMAND_LINE_WAKE.to_string(), data: Vec::new() });
}
