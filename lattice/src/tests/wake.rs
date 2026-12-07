use crate::wake::{self, Delivery, Holder, Wake};

fn wake_of(reason: &str) -> Wake {
  Wake { reason: reason.to_string(), data: vec![("note".to_string(), "hello".to_string())] }
}

// The lease is process-wide: each test holds it for its whole run, which
// also keeps the tests from overlapping.

#[test]
fn no_gui_host_takes_no_wake() {
  let _lease = wake::lease(Holder::Windowless);
  assert!(!wake::gui_active());
  assert_eq!(wake::deliver_under_gui(wake_of("test")), Delivery::NoGuiHost);
  assert!(wake::take_pending_notifications().is_empty());
}

#[test]
fn a_wake_before_the_background_registration_is_held_not_lost() {
  let _lease = wake::lease(Holder::Gui);
  assert!(wake::gui_active());
  // The host holds the lease but has registered nothing yet.
  assert_eq!(wake::deliver_under_gui(wake_of("early")), Delivery::Pending);
  assert!(wake::deliver_under_gui(wake_of("early")).runs_background());
  // Registered with no entry: the held wakes are dropped (logged), and
  // later ones only notify.
  wake::set_gui_background(None);
  assert_eq!(wake::deliver_under_gui(wake_of("later")), Delivery::NoBackground);
  // No engine yet: every notification waits for the first build.
  assert_eq!(wake::take_pending_notifications(), vec![wake_of("early"), wake_of("early"), wake_of("later")]);
  assert!(wake::take_pending_notifications().is_empty());
  wake::end_gui_host();
}

#[test]
fn a_notification_between_engines_waits_for_the_next() {
  let _lease = wake::lease(Holder::Gui);
  wake::set_gui_background(None);
  let engine = flux::FluxEngine::new();
  wake::set_gui_engine(engine.exec_handle());
  // Sent into the live engine: nothing waits.
  assert_eq!(wake::deliver_under_gui(wake_of("live")), Delivery::NoBackground);
  assert!(wake::take_pending_notifications().is_empty());
  // A reload dropped the engine.
  wake::clear_gui_engine();
  assert_eq!(wake::deliver_under_gui(wake_of("reload")), Delivery::NoBackground);
  assert_eq!(wake::take_pending_notifications(), vec![wake_of("reload")]);
  wake::end_gui_host();
}

#[test]
fn an_ended_gui_host_takes_no_wake() {
  let _lease = wake::lease(Holder::Gui);
  wake::set_gui_background(None);
  wake::end_gui_host();
  // Still holding the lease, but ended: the wake goes the windowless way.
  assert!(!wake::gui_active());
  assert_eq!(wake::deliver_under_gui(wake_of("late")), Delivery::NoGuiHost);
}

#[test]
fn the_windowless_stop_holds_until_a_gui_host_takes_the_lease() {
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
  // The activity yielded, then went away before a GUI host took the
  // platform; a windowless run waits for the lease meanwhile.
  let _lease = wake::lease(Holder::Windowless);
  wake::request_windowless_stop();
  assert!(wake::windowless_stopped());
  wake::release_windowless_stop();
  assert!(!wake::windowless_stopped());
}

#[test]
fn a_release_under_a_live_gui_host_changes_nothing() {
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
  {
    let _lease = wake::lease(Holder::Gui);
    assert!(wake::gui_active());
  }
  let _lease = wake::lease(Holder::Windowless);
  assert!(!wake::gui_active());
}
