use ore::wake::Fire;

use crate::wake::{self, classify, Delivery, Holder, Trigger, Wake};

fn wake_of(reason: &str) -> Wake {
  Wake::plain(reason.to_string(), vec![("note".to_string(), "hello".to_string())])
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
  list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

// The platform lease and the windowless stop are process-wide: a test that
// touches either one needs exclusive access, and a test that drops the
// lease between steps must not let another test run in the gap. This mutex
// serialises every test that takes a lease or reads the stop flag.
static PLATFORM: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn platform_lock() -> std::sync::MutexGuard<'static, ()> {
  PLATFORM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn no_gui_host_takes_no_wake() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Windowless);
  assert!(!wake::gui_active());
  assert_eq!(wake::deliver(wake_of("test")), Delivery::NoHost);
  assert!(wake::take_pending_notifications().is_empty());
}

#[test]
fn a_wake_before_the_background_registration_is_held_not_lost() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Gui);
  assert!(wake::gui_active());
  // The host holds the lease but has registered nothing yet.
  assert_eq!(wake::deliver(wake_of("early")), Delivery::Pending);
  assert!(wake::deliver(wake_of("early")).runs_background());
  // Registered with no entry: the held wakes are dropped (logged), and
  // later ones only notify.
  wake::set_gui_background(None);
  assert_eq!(wake::deliver(wake_of("later")), Delivery::NoBackground);
  // No engine yet: every notification waits for the first build.
  assert_eq!(wake::take_pending_notifications(), vec![wake_of("early"), wake_of("early"), wake_of("later")]);
  assert!(wake::take_pending_notifications().is_empty());
  wake::end_gui_host();
}

#[test]
fn a_notification_between_engines_waits_for_the_next() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Gui);
  wake::set_gui_background(None);
  let engine = flux::FluxEngine::new();
  wake::set_gui_engine(engine.exec_handle());
  // Sent into the live engine: nothing waits.
  assert_eq!(wake::deliver(wake_of("live")), Delivery::NoBackground);
  assert!(wake::take_pending_notifications().is_empty());
  // A reload dropped the engine.
  wake::clear_gui_engine();
  assert_eq!(wake::deliver(wake_of("reload")), Delivery::NoBackground);
  assert_eq!(wake::take_pending_notifications(), vec![wake_of("reload")]);
  wake::end_gui_host();
}

#[test]
fn an_ended_gui_host_takes_no_wake() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Gui);
  wake::set_gui_background(None);
  wake::end_gui_host();
  // Still holding the lease, but ended: the wake goes the windowless way.
  assert!(!wake::gui_active());
  assert_eq!(wake::deliver(wake_of("late")), Delivery::NoHost);
}

#[test]
fn the_windowless_stop_holds_until_a_gui_host_takes_the_lease() {
  let _platform = platform_lock();
  {
    let _lease = wake::lease(Holder::Windowless);
    wake::request_windowless_stop();
  }
  // A run queued behind the stopped one still sees it.
  {
    let _lease = wake::lease(Holder::Windowless);
    assert!(wake::windowless_stopped());
  }
  let _lease = wake::lease(Holder::Gui);
  assert!(!wake::windowless_stopped());
  wake::end_gui_host();
}

#[test]
fn a_stop_released_without_a_gui_lease_lets_windowless_runs_proceed() {
  let _platform = platform_lock();
  // The activity yielded, then went away before a GUI host took the
  // platform; a windowless run waits for the lease meanwhile.
  let _lease = wake::lease(Holder::Windowless);
  wake::request_windowless_stop();
  assert!(wake::windowless_stopped());
  wake::release_windowless_stop();
  assert!(!wake::windowless_stopped());
}

// The stop wakes the windowless run going through its slot, once per
// request; with the slot emptied (between runs) a request sets the stop
// and wakes nothing.
#[test]
fn a_stop_request_calls_the_stop_wake_once_and_an_empty_slot_wakes_nothing() {
  use std::sync::atomic::{AtomicUsize, Ordering};
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Windowless);
  let calls = std::sync::Arc::new(AtomicUsize::new(0));
  let with_slot = {
    let counted = calls.clone();
    let _slot = wake::on_windowless_stop(std::sync::Arc::new(move || {
      counted.fetch_add(1, Ordering::SeqCst);
    }));
    wake::request_windowless_stop();
    calls.load(Ordering::SeqCst)
  };
  wake::request_windowless_stop();
  let stopped = wake::windowless_stopped();
  // Released before the asserts: a failed one leaves no stop behind.
  wake::release_windowless_stop();
  assert_eq!(with_slot, 1);
  assert_eq!(calls.load(Ordering::SeqCst), 1, "an empty slot woke something");
  assert!(stopped);
}

// The host empties the slot before it drops the platform the wake reaches,
// so the emptying waits for a call in flight: here the call itself has
// another thread empty the slot, and that thread does not finish while the
// call runs. A late finish cannot fail this, only pass it.
#[test]
fn emptying_the_stop_wake_waits_for_a_call_in_flight() {
  use std::sync::mpsc;
  use std::sync::{Arc, Mutex, PoisonError};
  use std::time::Duration;
  // How long the call watches for the emptying to finish; it never does
  // while the call holds the slot.
  const IN_FLIGHT: Duration = Duration::from_millis(100);
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Windowless);
  let slot = Arc::new(Mutex::new(None));
  let finished_in_flight = Arc::new(Mutex::new(None));
  let emptier = Arc::new(Mutex::new(None));
  let wake = {
    let (slot, finished_in_flight, emptier) = (slot.clone(), finished_in_flight.clone(), emptier.clone());
    Arc::new(move || {
      let Some(guard) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
      let (emptied, finished) = mpsc::channel::<()>();
      let thread = std::thread::spawn(move || {
        drop(guard);
        emptied.send(()).ok();
      });
      *finished_in_flight.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(finished.recv_timeout(IN_FLIGHT).is_ok());
      *emptier.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread);
    })
  };
  *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake::on_windowless_stop(wake));
  wake::request_windowless_stop();
  let thread = emptier.lock().unwrap_or_else(PoisonError::into_inner).take();
  thread.expect("the call ran").join().expect("the emptying thread");
  // Released before the asserts: a failed one leaves no stop behind.
  wake::release_windowless_stop();
  let finished = *finished_in_flight.lock().unwrap_or_else(PoisonError::into_inner);
  assert_eq!(finished, Some(false), "the slot was emptied while its wake ran");
}

#[test]
fn a_release_under_a_live_gui_host_changes_nothing() {
  let _platform = platform_lock();
  {
    let _lease = wake::lease(Holder::Gui);
    wake::request_windowless_stop();
    wake::release_windowless_stop();
    assert!(wake::windowless_stopped());
    wake::end_gui_host();
  }
  let _lease = wake::lease(Holder::Windowless);
  wake::release_windowless_stop();
  assert!(!wake::windowless_stopped());
}

#[test]
fn the_lease_holder_clears_on_drop() {
  let _platform = platform_lock();
  {
    let _lease = wake::lease(Holder::Gui);
    assert!(wake::gui_active());
  }
  let _lease = wake::lease(Holder::Windowless);
  assert!(!wake::gui_active());
}

#[test]
fn classify_reads_the_wake_action_its_drain_the_boot_and_the_permission_change() {
  assert_eq!(
    classify(wake::ACTION_WAKE, &pairs(&[("id", "sync"), ("at", "1000"), ("data", "x")])),
    Trigger::Scheduled { id: "sync".to_string(), at: 1000 }
  );
  // No id, an empty id, or an at that is no number: a drain.
  assert_eq!(classify(wake::ACTION_WAKE, &[]), Trigger::Drain);
  assert_eq!(classify(wake::ACTION_WAKE, &pairs(&[("id", ""), ("at", "1000")])), Trigger::Drain);
  assert_eq!(classify(wake::ACTION_WAKE, &pairs(&[("id", "sync"), ("at", "soon")])), Trigger::Drain);
  assert_eq!(classify(wake::ACTION_BOOT, &[]), Trigger::Boot);
  assert_eq!(classify(wake::ACTION_EXACT_WAKE_CHANGED, &[]), Trigger::ExactWakeChanged);
  assert_eq!(classify("test", &pairs(&[("id", "sync"), ("at", "1000")])), Trigger::Plain);
}

#[test]
fn a_scheduled_wake_is_its_fires_alone() {
  let fires = vec![
    Fire { id: "first".to_string(), at: 1000, data: "one".to_string() },
    Fire { id: "second".to_string(), at: 2000, data: "two".to_string() },
  ];
  let wake = Wake::scheduled(fires.clone());
  assert_eq!(wake.reason, wake::SCHEDULE_REASON);
  assert_eq!(wake.reason, "schedule");
  assert!(wake.data.is_empty());
  assert_eq!(wake.fires, fires);
}

#[test]
fn the_windowless_engine_takes_a_wake_when_no_gui_host_runs() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Windowless);
  let engine = flux::FluxEngine::new();
  wake::set_windowless_engine(engine.exec_handle());
  assert_eq!(wake::deliver(wake_of("during")), Delivery::Windowless);
  assert!(wake::deliver(wake_of("during")).runs_background());
  wake::clear_windowless_engine();
  assert_eq!(wake::deliver(wake_of("after")), Delivery::NoHost);
}

// The process schedule is one for the test binary: a test that opens one,
// or that hands fires to ore's queue, holds this for its whole run. Taken
// before the platform lease (a windowless run takes the lease itself).
static SCHEDULE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn schedule_lock() -> std::sync::MutexGuard<'static, ()> {
  SCHEDULE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A process schedule in a temp dir of its own, holding `schedule_lock`:
/// opened empty, closed and removed again when dropped, so the test
/// binary's other tests run with no schedule open and no dir is left
/// behind. Declared before the platform lease.
pub(crate) struct TestSchedule {
  dir: std::path::PathBuf,
  _lock: std::sync::MutexGuard<'static, ()>,
}

impl TestSchedule {
  pub(crate) fn open(name: &str) -> TestSchedule {
    let lock = schedule_lock();
    let dir = std::env::temp_dir().join(format!("lattice-wake-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp dir");
    ore::wake::open(&dir).expect("the schedule opens");
    ore::wake::take_pending();
    TestSchedule { dir, _lock: lock }
  }
}

impl Drop for TestSchedule {
  fn drop(&mut self) {
    ore::wake::close();
    let _ = std::fs::remove_dir_all(&self.dir);
  }
}

fn fire(id: &str) -> Fire {
  Fire { id: id.to_string(), at: 1000, data: String::new() }
}

// A fire queued into an engine that ends before it runs the closure goes
// back to ore's queue: the exec queue drops the closure with its engine.
#[test]
fn a_fire_queued_into_an_ended_engine_waits_again() {
  let _platform = platform_lock();
  let _schedule = TestSchedule::open("ended-engine");
  let _lease = wake::lease(Holder::Windowless);
  let engine = flux::FluxEngine::new();
  wake::set_windowless_engine(engine.exec_handle());
  drop(engine);
  assert_eq!(wake::deliver(Wake::scheduled(vec![fire("dropped")])), Delivery::Windowless);
  wake::clear_windowless_engine();
  assert_eq!(ore::wake::take_pending(), vec![fire("dropped")]);
}

// Under a GUI host with no background entry, a fire sent into an engine a
// reload ended waits in `pending` for the next engine.
#[test]
fn a_fire_sent_into_a_reloaded_gui_engine_waits_for_the_next() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Gui);
  wake::set_gui_background(None);
  let engine = flux::FluxEngine::new();
  wake::set_gui_engine(engine.exec_handle());
  drop(engine);
  assert_eq!(wake::deliver(Wake::scheduled(vec![fire("reload")])), Delivery::NoBackground);
  assert_eq!(wake::take_pending_notifications(), vec![Wake::scheduled(vec![fire("reload")])]);
  wake::end_gui_host();
}

// The GUI host's end hands the fires no engine got back to ore, once each:
// a wake held for the first engine build, and one also queued for a run
// that never started.
#[test]
fn the_gui_host_end_requeues_the_fires_no_engine_got() {
  let _platform = platform_lock();
  {
    let _schedule = TestSchedule::open("gui-end-pending");
    let _lease = wake::lease(Holder::Gui);
    wake::set_gui_background(None);
    assert_eq!(wake::deliver(Wake::scheduled(vec![fire("missed")])), Delivery::NoBackground);
    wake::end_gui_host();
    assert_eq!(ore::wake::take_pending(), vec![fire("missed")]);
  }
  let _schedule = TestSchedule::open("gui-end-queued");
  let _lease = wake::lease(Holder::Gui);
  // Before the registration: queued for the run and held for the engine.
  assert_eq!(wake::deliver(Wake::scheduled(vec![fire("early")])), Delivery::Pending);
  wake::end_gui_host();
  assert_eq!(ore::wake::take_pending(), vec![fire("early")]);
}

// The window's engine takes wakes once its entry's top level ran: a wake
// and its fires that came before reach the top-level subscribers then,
// not into an engine whose entry had not subscribed yet.
#[test]
fn a_wake_before_the_window_entry_ran_reaches_its_top_level_subscribers() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Gui);
  wake::set_gui_background(None);
  // Before the first engine: held in `pending`.
  assert_eq!(wake::deliver(Wake::scheduled(vec![fire("early")])), Delivery::NoBackground);
  let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
  let engine = {
    let lines = lines.clone();
    flux::FluxEngine::builder()
      .module("sol:events", crate::plugins::events::SolEventsModule)
      .logger(move |_, _, message| {
        lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(message.to_string())
      })
      .build()
  };
  let exec = engine.exec_handle();
  let entry = r#"
    import { on } from "sol:events"
    let off = on("wake", (wake) => { off(); console.log(`wake ${wake.reason} ${wake.id} ${wake.at} ${wake.data}`) })
  "#;
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
  let local = tokio::task::LocalSet::new();
  runtime.block_on(local.run_until(engine.eval_module_or(
    flux::ENTRY_MODULE.to_string(),
    flux::ModuleCode::Source(entry.to_string()),
    move |ctx, _| wake::gui_engine_ready(&ctx, exec),
    |_| {},
  )));
  let lines = lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
  assert_eq!(lines, vec!["wake schedule early 1000 ".to_string()]);
  assert!(wake::take_pending_notifications().is_empty());
  wake::end_gui_host();
}

// "schedule" is the scheduled wakes' reason: a trigger may not carry it,
// and a plain wake always has its own event whatever its reason.
#[test]
fn the_schedule_reason_is_reserved_and_a_plain_wake_keeps_its_own_event() {
  assert!(wake::check_reason("schedule").is_err());
  assert!(wake::check_reason("test").is_ok());
  assert!(!Wake::plain("anything".to_string(), Vec::new()).fires_only);
  assert!(Wake::scheduled(vec![fire("only")]).fires_only);
}

// A tap on a notification is the NOTIFY action with the id and the action
// id as extras; the body has no action, and a tap without an id drains.
#[test]
fn classify_reads_the_notify_action_into_a_tap() {
  assert_eq!(
    classify(wake::ACTION_NOTIFY, &pairs(&[("id", "reminder"), ("action", "snooze")])),
    Trigger::Notify { id: "reminder".to_string(), action: Some("snooze".to_string()) }
  );
  assert_eq!(
    classify(wake::ACTION_NOTIFY, &pairs(&[("id", "reminder"), ("full-screen", "true")])),
    Trigger::Notify { id: "reminder".to_string(), action: None }
  );
  assert_eq!(
    classify(wake::ACTION_NOTIFY, &pairs(&[("id", "reminder"), ("action", "")])),
    Trigger::Notify { id: "reminder".to_string(), action: None }
  );
  assert_eq!(classify(wake::ACTION_NOTIFY, &[]), Trigger::Drain);
  assert_eq!(classify(wake::ACTION_NOTIFY, &pairs(&[("id", "")])), Trigger::Drain);
}

// "notify" is the notification taps' reason: no trigger may carry it.
#[test]
fn check_reason_refuses_notify_too() {
  let refused = wake::check_reason("notify").expect_err("notify is reserved");
  assert!(refused.contains("\"schedule\"") && refused.contains("\"notify\""), "{refused}");
}

// A fire whose id has the notify prefix is the `notify` event: the id
// without the prefix, the data as the action, null for the body.
#[test]
fn a_prefixed_fire_is_emitted_as_the_notify_event() {
  let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
  let engine = {
    let lines = lines.clone();
    flux::FluxEngine::builder()
      .module("sol:events", crate::plugins::events::SolEventsModule)
      .logger(move |_, _, message| {
        lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(message.to_string())
      })
      .build()
  };
  let entry = r#"
    import { on } from "sol:events"
    let seen = 0
    let off = on("wake", (wake) => {
      if (++seen === 2) off()
      console.log(`${wake.reason} ${wake.id} ${wake.action === null ? "null" : wake.action} ${"at" in wake}`)
    })
  "#;
  let fires = vec![
    Fire { id: format!("{}reminder", ore::notify::WAKE_PREFIX), at: 1000, data: "snooze".to_string() },
    Fire { id: format!("{}reminder", ore::notify::WAKE_PREFIX), at: 1000, data: String::new() },
  ];
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
  let local = tokio::task::LocalSet::new();
  runtime.block_on(local.run_until(engine.eval_module_or(
    flux::ENTRY_MODULE.to_string(),
    flux::ModuleCode::Source(entry.to_string()),
    move |ctx, _| wake::emit_fires(&ctx, &fires),
    |_| {},
  )));
  let lines = lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
  assert_eq!(lines, vec!["notify reminder snooze false".to_string(), "notify reminder null false".to_string()]);
}

// A log line names a wake by what it carries: a tap as a tap, never as
// the "schedule" wake that carries it.
#[test]
fn a_wake_is_logged_by_what_it_carries() {
  let tap =
    |action: &str| Fire { id: format!("{}reminder", ore::notify::WAKE_PREFIX), at: 1000, data: action.to_string() };
  assert_eq!(Wake::scheduled(vec![tap("snooze")]).to_string(), r#"notification tap "reminder" (action "snooze")"#);
  assert_eq!(Wake::scheduled(vec![tap("")]).to_string(), r#"notification tap "reminder" (body)"#);
  assert_eq!(
    Wake::scheduled(vec![fire("morning"), tap("")]).to_string(),
    r#"scheduled wake "morning", notification tap "reminder" (body)"#
  );
  assert_eq!(wake_of("boot").to_string(), r#"wake "boot""#);
  assert_eq!(
    Wake { fires: vec![fire("morning")], ..wake_of("boot") }.to_string(),
    r#"wake "boot", scheduled wake "morning""#
  );
}

// A wake held for an engine whose entry's top level has not run yet says
// so once in that engine's log (the one the dev server reads), and still
// reaches its listeners once the top level has run.
#[test]
fn a_wake_held_for_a_starting_engine_says_so_in_its_log() {
  let _platform = platform_lock();
  let _lease = wake::lease(Holder::Gui);
  wake::set_gui_background(None);
  let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
  let engine = {
    let lines = lines.clone();
    flux::FluxEngine::builder()
      .module("sol:events", crate::plugins::events::SolEventsModule)
      .logger(move |level, _, message| {
        lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((level, message.to_string()))
      })
      .build()
  };
  let exec = engine.exec_handle();
  wake::gui_engine_starting(exec.clone());
  let tap = Fire { id: format!("{}reminder", ore::notify::WAKE_PREFIX), at: 1000, data: "snooze".to_string() };
  assert_eq!(wake::deliver(Wake::scheduled(vec![tap])), Delivery::NoBackground);
  let entry = r#"
    import { on } from "sol:events"
    let off = on("wake", (wake) => { off(); console.log(`wake ${wake.reason} ${wake.id} ${wake.action}`) })
  "#;
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
  let local = tokio::task::LocalSet::new();
  runtime.block_on(local.run_until(engine.eval_module_or(
    flux::ENTRY_MODULE.to_string(),
    flux::ModuleCode::Source(entry.to_string()),
    move |ctx, _| wake::gui_engine_ready(&ctx, exec),
    |_| {},
  )));
  let lines = lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
  let held: Vec<_> = lines.iter().filter(|(_, line)| line.starts_with("A wake waits")).collect();
  assert_eq!(held.len(), 1, "{lines:?}");
  assert_eq!(held[0].0, flux::LogLevel::Warn);
  assert!(held[0].1.contains(r#"notification tap "reminder" (action "snooze")"#), "{}", held[0].1);
  assert!(lines.iter().any(|(_, line)| line == "wake notify reminder snooze"), "{lines:?}");
  assert!(wake::take_pending_notifications().is_empty());
  wake::end_gui_host();
}
