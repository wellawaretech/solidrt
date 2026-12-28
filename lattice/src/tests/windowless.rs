use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use crate::entry::{WindowlessFlags, COMMAND_LINE_WAKE};
use ore::wake::Fire;

use crate::wake::{self, Holder, Wake};
use crate::windowless_host::{
  pump, run_engine, Pumped, RunStop, WatchEnd, WindowlessOutcome, WindowlessRun, IN_FLIGHT_REPORT_WAIT,
};
use crate::AppSource;

/// The budget of a test run: generous for a debug build on a slow runner
/// (an engine and a runtime are built per run). A run that ends on its own
/// reads `Ended` or `Exited`, which already says it did not wait for this.
const TEST_DEADLINE: Duration = Duration::from_secs(3);

/// A report wait no stalled runner outlasts, for the runs whose end must
/// not wait it out: a watchdog that ends its report wait by the run's end
/// (`WatchEnd::OverInReport`) shows that by structure, where a bound on the
/// run's time would also measure the runner's scheduling.
const TEST_REPORT_WAIT: Duration = Duration::from_secs(20);

fn wake() -> Wake {
  Wake::plain("test".to_string(), vec![("note".to_string(), "hello".to_string())])
}

fn fire(id: &str, at: i64) -> Fire {
  Fire { id: id.to_string(), at, data: format!("{id}-data") }
}

// Run `source` as the background entry for `wake`, with no platform (the
// engine needs none), and time it. `own_platform` as the desktop
// `--windowless` run sets it: its engine takes the wakes of the run.
fn run_with(source: &str, wake: Wake, own_platform: bool) -> (WindowlessOutcome, Duration) {
  run_stopped_by(source, wake, own_platform, Arc::new(RunStop::new()))
}

// `run_with`, under `stop`.
fn run_stopped_by(source: &str, wake: Wake, own_platform: bool, stop: Arc<RunStop>) -> (WindowlessOutcome, Duration) {
  let run = WindowlessRun {
    entry: AppSource::Text(source.to_string()),
    wake,
    deadline: TEST_DEADLINE,
    declared: crate::manifest::Declared::default(),
    args: Vec::new(),
    own_platform,
  };
  let started = Instant::now();
  let outcome = run_engine(&run, None, &|builder| builder, stop);
  (outcome, started.elapsed())
}

fn run(source: &str) -> (WindowlessOutcome, Duration) {
  run_with(source, wake(), false)
}

// A run of `source` going on an engine thread of its own: its stop, a
// channel the entry's global `ready()` sends on (the entry calls it once it
// reached what the test waits for), and the thread, which answers the
// outcome and the instant `run_engine` returned.
struct Going {
  stop: Arc<RunStop>,
  ready: mpsc::Receiver<()>,
  thread: std::thread::JoinHandle<(WindowlessOutcome, Instant)>,
}

fn start(source: &str, stop: RunStop) -> Going {
  let stop = Arc::new(stop);
  let (ready_tx, ready) = mpsc::channel::<()>();
  let run = WindowlessRun {
    entry: AppSource::Text(source.to_string()),
    wake: wake(),
    deadline: TEST_DEADLINE,
    declared: crate::manifest::Declared::default(),
    args: Vec::new(),
    own_platform: false,
  };
  let thread = {
    let stop = stop.clone();
    flux::engine_thread("test-bg", crate::JS_STACK_SIZE, move || {
      let install = move |builder: flux::FluxEngineBuilder| {
        let ready_tx = ready_tx.clone();
        builder.plugin(move |ctx| {
          let ready = flux::rquickjs::Function::new(ctx.clone(), move || {
            let _ = ready_tx.send(());
          })
          .expect("the ready function");
          ctx.globals().set("ready", ready).expect("the ready global");
        })
      };
      let outcome = run_engine(&run, None, &install, stop);
      (outcome, Instant::now())
    })
    .expect("the engine thread")
  };
  Going { stop, ready, thread }
}

impl Going {
  // Wait for the entry's `ready()`, stop the run, and answer its outcome,
  // how long after the stop it ended, and how its watchdog ended.
  fn stop_when_ready(self) -> (WindowlessOutcome, Duration, Option<WatchEnd>) {
    self.ready.recv_timeout(TEST_DEADLINE).expect("the entry called ready()");
    let stopped = Instant::now();
    self.stop.request();
    let (outcome, ended) = self.thread.join().expect("the engine thread");
    (outcome, ended.duration_since(stopped), self.stop.watch_end())
  }
}

// The run's end does not wait out the report wait once the engine has
// reported and ended: the watchdog waits on the run, it does not sleep. So
// its report wait ends by the run's end, not by its time, with a report
// wait no stalled runner outlasts.
#[test]
fn a_run_stopped_while_its_js_is_idle_ends_inside_the_report_wait() {
  let _platform = super::wake::platform_lock();
  let going = start(
    r#"import { on } from "sol:events"; on("wake", () => { setInterval(() => {}, 1000); ready() })"#,
    RunStop::with_report_wait(TEST_REPORT_WAIT),
  );
  let (outcome, took, watch_end) = going.stop_when_ready();
  assert_eq!(outcome, WindowlessOutcome::Stopped);
  assert_eq!(watch_end, Some(WatchEnd::OverInReport), "the run ended {took:?} after its stop");
}

// JS that never yields still gets the report wait, then is interrupted,
// and the run ends `Stopped`.
#[test]
fn a_stopped_run_whose_js_never_yields_is_interrupted_after_the_report_wait() {
  let _platform = super::wake::platform_lock();
  let going = start(
    r#"import { on } from "sol:events"; on("wake", () => { setInterval(() => {}, 1000); ready(); for (;;) {} })"#,
    RunStop::new(),
  );
  let (outcome, took, watch_end) = going.stop_when_ready();
  assert_eq!(outcome, WindowlessOutcome::Stopped);
  assert!(took >= IN_FLIGHT_REPORT_WAIT, "the run ended {took:?} after its stop");
  assert_eq!(watch_end, Some(WatchEnd::Interrupted));
}

// A stop that came before the pump started (between the run's start and
// the stop's wake slot: no wake reached the pump) is read before the first
// wait, not after it.
#[test]
fn a_stop_before_the_pump_is_seen_before_its_first_wait() {
  let _platform = super::wake::platform_lock();
  {
    let _lease = wake::lease(Holder::Windowless);
    wake::request_windowless_stop();
  }
  let done = AtomicBool::new(false);
  let stop = RunStop::new();
  let mut stopped_at_first_wait = None;
  let pumped = pump(&done, &stop, |_| {
    stopped_at_first_wait.get_or_insert(stop.requested());
    done.store(true, Ordering::Release);
    Vec::new()
  });
  {
    let _lease = wake::lease(Holder::Windowless);
    wake::release_windowless_stop();
  }
  assert_eq!(pumped, Pumped::Ended);
  assert_eq!(stopped_at_first_wait, Some(true));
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

// The deadline cuts the run, and its end does not wait out the report
// wait: the watchdog's wait has the deadline as its timeout, and the run's
// end wakes it, so its report wait ends by the run's end (as in the idle
// stop above).
#[test]
fn work_that_never_ends_meets_the_deadline() {
  let _platform = super::wake::platform_lock();
  let stop = Arc::new(RunStop::with_report_wait(TEST_REPORT_WAIT));
  let (outcome, took) = run_stopped_by(r#"setInterval(() => {}, 10)"#, wake(), false, stop.clone());
  assert_eq!(outcome, WindowlessOutcome::Deadline);
  assert!(took >= TEST_DEADLINE, "the run took {took:?}");
  assert_eq!(stop.watch_end(), Some(WatchEnd::OverInReport), "the run took {took:?}");
}

#[test]
fn a_late_wake_subscriber_holds_the_run_to_its_deadline() {
  // Subscribed after the top level ran: its listener is a hold again.
  let (outcome, _) = run(r#"import { on } from "sol:events"; setTimeout(() => on("wake", () => {}), 0)"#);
  assert_eq!(outcome, WindowlessOutcome::Deadline);
}

#[test]
fn every_wake_of_the_run_reaches_top_level_listeners_and_the_run_ends() {
  // A plain wake with two fires: its own event first, then one per fire,
  // each with its id, at and data; the entry exits on the third.
  let mut with_fires = wake();
  with_fires.fires = vec![fire("first", 1000), fire("second", 2000)];
  let (outcome, _) = run_with(
    r#"
    import { on } from "sol:events"
    import { exit } from "sol:app"
    let seen = []
    on("wake", (wake) => {
      seen.push(wake.id !== undefined ? `${wake.reason}:${wake.id}@${wake.at}:${wake.data}` : `${wake.reason}:${wake.data.note}`)
      if (seen.length === 3) {
        if (seen.join(",") === "test:hello,schedule:first@1000:first-data,schedule:second@2000:second-data") exit()
        else throw new Error(`unexpected wakes: ${seen.join(",")}`)
      }
    })
    "#,
    with_fires,
    false,
  );
  assert_eq!(outcome, WindowlessOutcome::Exited);
}

#[test]
fn a_scheduled_wake_alone_is_one_event_per_fire() {
  let (outcome, _) = run_with(
    r#"
    import { on } from "sol:events"
    import { exit } from "sol:app"
    let seen = []
    on("wake", (wake) => {
      if (wake.reason !== "schedule") throw new Error(`unexpected reason ${wake.reason}`)
      seen.push(wake.id)
      if (seen.join(",") === "only") exit()
    })
    "#,
    Wake::scheduled(vec![fire("only", 1000)]),
    false,
  );
  assert_eq!(outcome, WindowlessOutcome::Exited);
}

#[test]
fn a_mid_run_fire_reaches_a_late_wake_subscriber() {
  // How often the test fires again until the late subscriber takes one: a
  // fire before the engine is registered finds no host, one before the
  // subscription goes back to the queue.
  const FIRE_EVERY: Duration = Duration::from_millis(20);
  // Its fires go to ore's queue (no schedule open here): no schedule test
  // runs beside it. The platform lock keeps the wake tests (which set and
  // read the windowless engine and the stop flag) from running beside it.
  let _platform = super::wake::platform_lock();
  let _schedule = super::wake::schedule_lock();
  let _lease = wake::lease(Holder::Windowless);
  let done = Arc::new(AtomicBool::new(false));
  let firing = {
    let done = done.clone();
    std::thread::spawn(move || {
      let until = Instant::now() + TEST_DEADLINE;
      let mut reached = false;
      while !done.load(Ordering::Relaxed) && Instant::now() < until {
        reached |= wake::deliver(Wake::scheduled(vec![fire("late", 1000)])) == wake::Delivery::Windowless;
        std::thread::sleep(FIRE_EVERY);
      }
      reached
    })
  };
  let (outcome, _) = run_with(
    r#"
    import { on } from "sol:events"
    import { exit } from "sol:app"
    setTimeout(() => on("wake", (wake) => { if (wake.id === "late") exit() }), 0)
    "#,
    wake(),
    true,
  );
  done.store(true, Ordering::Relaxed);
  assert_eq!(outcome, WindowlessOutcome::Exited);
  assert!(firing.join().expect("the firing thread"), "no fire reached the run's engine");
}

// A run cut before its top level ended (here the deadline, while the top
// level spins) never handed its fires out: they wait in ore again.
#[test]
fn a_run_cut_before_its_top_level_ended_requeues_its_fires() {
  let _platform = super::wake::platform_lock();
  let _schedule = super::wake::TestSchedule::open("cut-run");
  let _lease = wake::lease(Holder::Windowless);
  let (outcome, _) = run_with(
    r#"
    import { on } from "sol:events"
    on("wake", () => { throw new Error("the fire must not be handed out") })
    for (;;) {}
    "#,
    Wake::scheduled(vec![fire("cut", 1000)]),
    false,
  );
  // JS that never yields is interrupted by the watchdog: no failure of
  // the app's, and no top level that ended.
  assert_ne!(outcome, WindowlessOutcome::Failed);
  assert_eq!(ore::wake::take_pending(), vec![fire("cut", 1000)]);
}

// A run that yields to a starting window before its engine (the Android
// activity's stop) leaves its fires in ore's queue, for that window.
#[test]
fn a_run_stopped_before_its_engine_leaves_its_fires_pending() {
  let _platform = super::wake::platform_lock();
  let _schedule = super::wake::TestSchedule::open("stopped-run");
  {
    let _lease = wake::lease(Holder::Windowless);
    wake::request_windowless_stop();
  }
  let run = WindowlessRun {
    entry: AppSource::Text(String::new()),
    wake: Wake::scheduled(vec![fire("yielded", 1000)]),
    deadline: TEST_DEADLINE,
    declared: crate::manifest::Declared::default(),
    args: Vec::new(),
    own_platform: false,
  };
  let spec = crate::storage::StorageSpec { data_root: None, client: None, app_id: None };
  let program = crate::Program {
    modules: crate::Modules::new(),
    fonts: crate::Fonts::none(),
    bsod: "",
    #[cfg(feature = "go")]
    player: "",
  };
  assert_eq!(crate::windowless_host::run(run, spec, program), WindowlessOutcome::Stopped);
  {
    let _lease = wake::lease(Holder::Windowless);
    wake::release_windowless_stop();
  }
  assert_eq!(ore::wake::take_pending(), vec![fire("yielded", 1000)]);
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
  assert_eq!(flags.wake(), Wake::plain("boot".to_string(), vec![("note".to_string(), "a=b".to_string())]));
}

#[test]
fn the_reason_the_scheduled_wakes_reserve_is_a_usage_error() {
  let mut flags = WindowlessFlags::new();
  let refused = flags.take("--wake", &mut args(&["schedule"]));
  assert!(refused.as_ref().is_err_and(|e| e.contains("reserved")), "{refused:?}");
  assert_eq!(flags.reason, None);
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
  assert_eq!(flags.wake(), Wake::plain(COMMAND_LINE_WAKE.to_string(), Vec::new()));
}

// A tap queued as a fire reaches the background entry as the `notify`
// wake, the action as asked.
#[test]
fn a_tap_reaches_the_background_entry_as_a_notify_wake() {
  let tap = Fire { id: format!("{}reminder", ore::notify::WAKE_PREFIX), at: 1000, data: "snooze".to_string() };
  let (outcome, _) = run_with(
    r#"
    import { on } from "sol:events"
    import { exit } from "sol:app"
    on("wake", (wake) => {
      if (wake.reason === "notify" && wake.id === "reminder" && wake.action === "snooze") exit()
      else throw new Error(`unexpected wake ${JSON.stringify(wake)}`)
    })
    "#,
    Wake::scheduled(vec![tap]),
    false,
  );
  assert_eq!(outcome, WindowlessOutcome::Exited);
}
