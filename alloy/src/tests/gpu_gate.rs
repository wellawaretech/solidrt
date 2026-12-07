//! The GPU gate's state machine (gpu_gate.rs), on gates of their own: the
//! process's gate is the raster thread's, and other tests run beside these.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::gpu_gate::{Gate, GateState, Wake};

// A wait that must time out: long enough to be a real wait, short for
// the suite.
const SHORT_WAIT: Duration = Duration::from_millis(20);
// A wait that must not time out.
const LONG_WAIT: Duration = Duration::from_secs(5);

#[test]
fn full_cycle() {
  let gate = Arc::new(Gate::new());
  assert!(gate.frames_allowed());
  // Resign-active: frames stop, GL goes on.
  gate.stop_frames();
  assert_eq!(gate.state(), GateState::FramesOff);
  assert!(!gate.frames_allowed());
  assert!(gate.gl_allowed());
  // In the background: the close.
  assert!(gate.close());
  assert_eq!(gate.state(), GateState::Closing);
  assert!(!gate.gl_allowed());
  // The raster thread pauses and parks; the main thread sees the pause.
  let raster = {
    let gate = gate.clone();
    std::thread::spawn(move || {
      gate.paused();
      gate.wait_open()
    })
  };
  assert!(gate.wait_closed(LONG_WAIT));
  gate.open();
  assert_eq!(raster.join().expect("raster thread"), Wake::Resumed);
  assert_eq!(gate.state(), GateState::Resuming);
  assert!(gate.gl_allowed());
  assert!(!gate.frames_allowed());
  assert_eq!(gate.rebound(), GateState::Open);
  assert!(gate.frames_allowed());
}

#[test]
fn close_from_open_skips_frames_off() {
  let gate = Gate::new();
  assert!(gate.close());
  assert_eq!(gate.state(), GateState::Closing);
}

#[test]
fn a_resign_active_that_goes_active_again_never_closes() {
  // Control Center: will background, then did foreground with no did
  // background between.
  let gate = Gate::new();
  gate.stop_frames();
  gate.open();
  assert_eq!(gate.state(), GateState::Resuming);
  assert!(gate.wait_closed(SHORT_WAIT), "nothing to wait for");
  assert_eq!(gate.rebound(), GateState::Open);
}

#[test]
fn open_while_closing_needs_no_pause() {
  let gate = Gate::new();
  gate.stop_frames();
  assert!(gate.close());
  gate.open();
  assert_eq!(gate.state(), GateState::Resuming);
  assert!(gate.wait_closed(SHORT_WAIT));
  // The raster thread's late acknowledgment changes nothing.
  gate.paused();
  assert_eq!(gate.state(), GateState::Resuming);
}

#[test]
fn wait_closed_times_out_while_closing() {
  let gate = Gate::new();
  assert!(gate.close());
  assert!(!gate.wait_closed(SHORT_WAIT));
  assert_eq!(gate.state(), GateState::Closing);
}

#[test]
fn a_second_step_does_nothing() {
  let gate = Gate::new();
  gate.stop_frames();
  gate.stop_frames();
  assert_eq!(gate.state(), GateState::FramesOff);
  assert!(gate.close());
  assert!(!gate.close());
  gate.stop_frames();
  assert_eq!(gate.state(), GateState::Closing);
  gate.paused();
  assert!(!gate.close());
  assert_eq!(gate.state(), GateState::Closed);
}

#[test]
fn release_for_stop_wakes_a_parked_waiter() {
  let gate = Arc::new(Gate::new());
  assert!(gate.close());
  gate.paused();
  let raster = {
    let gate = gate.clone();
    std::thread::spawn(move || gate.wait_open())
  };
  gate.release_for_stop();
  assert_eq!(raster.join().expect("raster thread"), Wake::Stopping);
}

#[test]
fn stop_frames_during_resuming_lands_in_frames_off_at_the_rebind() {
  let gate = Gate::new();
  gate.stop_frames();
  gate.open();
  // A resign-active before the rebind completed: the rebind still runs
  // under Resuming, and frames stay off after it.
  gate.stop_frames();
  assert_eq!(gate.state(), GateState::Resuming);
  assert_eq!(gate.rebound(), GateState::FramesOff);
  assert!(gate.gl_allowed());
  assert!(!gate.frames_allowed());
  // And the close that follows from there.
  assert!(gate.close());
  assert_eq!(gate.state(), GateState::Closing);
}

#[test]
fn close_during_resuming_closes_at_the_rebind() {
  let gate = Gate::new();
  assert!(gate.close());
  gate.paused();
  gate.open();
  // A background before the rebind completed: the rebind (GL) still runs
  // under Resuming, and the pause follows it.
  gate.stop_frames();
  assert!(!gate.close());
  // A pending close is not lowered to frames-off by a later resign-active.
  gate.stop_frames();
  assert_eq!(gate.state(), GateState::Resuming);
  assert_eq!(gate.rebound(), GateState::Closing);
  assert!(!gate.gl_allowed());
  // And that close is a whole cycle again.
  gate.paused();
  gate.open();
  assert_eq!(gate.rebound(), GateState::Open);
}

// Why the nudge at did-background is unconditional: a close that came while
// Resuming leaves the gate Closing at the rebind, and nothing but a command
// (the nudge, or the rebind arm's own checkpoint) brings the raster thread
// to its pause; left idle, the main thread's wait times out.
#[test]
fn close_during_resuming_then_idle_is_never_acknowledged() {
  let gate = Gate::new();
  assert!(gate.close());
  gate.paused();
  gate.open();
  assert!(!gate.close());
  assert_eq!(gate.rebound(), GateState::Closing);
  assert!(!gate.wait_closed(SHORT_WAIT));
}

#[test]
fn wait_closed_after_release_for_stop_returns() {
  let gate = Arc::new(Gate::new());
  gate.release_for_stop();
  assert!(gate.close());
  // A raster thread that pauses on its way to the stop's drain.
  let raster = {
    let gate = gate.clone();
    std::thread::spawn(move || {
      gate.paused();
      gate.wait_open()
    })
  };
  assert!(gate.wait_closed(LONG_WAIT), "the main thread's wait does not hang");
  assert_eq!(raster.join().expect("raster thread"), Wake::Stopping);
}

#[test]
fn rebound_while_open_stays_open() {
  let gate = Gate::new();
  assert_eq!(gate.rebound(), GateState::Open);
  gate.open();
  assert_eq!(gate.state(), GateState::Open);
}

#[test]
fn the_busy_flag_reads_through() {
  let gate = Gate::new();
  assert!(!gate.ui_busy(), "no flag registered reads as idle");
  let flag = Arc::new(AtomicBool::new(true));
  gate.set_ui_busy_flag(flag.clone());
  assert!(gate.ui_busy());
  flag.store(false, Ordering::Release);
  assert!(!gate.ui_busy());
}

#[test]
fn the_move_to_closing_is_stamped() {
  let gate = Gate::new();
  assert!(gate.closing_since().is_none(), "never closed");
  gate.stop_frames();
  assert!(gate.closing_since().is_none(), "frames off is no close");
  let before = std::time::Instant::now();
  assert!(gate.close());
  let stamped = gate.closing_since().expect("a close is stamped");
  assert!(stamped >= before);
}

#[test]
fn wakes_are_allowed_only_while_open_or_resuming() {
  let gate = Gate::new();
  assert!(gate.wakes_allowed(), "Open");
  gate.stop_frames();
  assert!(!gate.wakes_allowed(), "FramesOff");
  assert!(gate.close());
  assert!(!gate.wakes_allowed(), "Closing");
  gate.paused();
  assert!(!gate.wakes_allowed(), "Closed");
  gate.open();
  assert!(gate.wakes_allowed(), "Resuming");
  assert_eq!(gate.rebound(), GateState::Open);
  assert!(gate.wakes_allowed(), "Open again");
}
