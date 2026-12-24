//! The pump's own block (`platform::idle`), with a closure in SDL's place:
//! every case runs on the parked block, and on macOS on the run loop block
//! too (the one iOS uses).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::platform::idle::{Idle, SdlWaitGuard};

/// A wait that must end early: far past what an early return takes on a
/// loaded machine, so "well inside" is `LONG / 2`.
const LONG: Duration = Duration::from_secs(5);

/// A wait that must run to its timeout.
const SHORT: Duration = Duration::from_millis(200);

/// The most pumps a wait with nothing to do may run: one, and a few for
/// the spurious returns a condition variable may have.
const MAX_IDLE_PUMPS: usize = 5;

/// How many wakes the many-wakes case raises.
const MANY: usize = 100;

/// How much before its deadline a block may end: the run loop timer's fire
/// date is a wall clock time, which CoreFoundation converts to its
/// monotonic clock when the date is set, a few microseconds off `Instant`.
const DEADLINE_SLACK: Duration = Duration::from_millis(10);

// The block a case runs on. The parked block returns on a spurious wake of
// its condition variable by design (the wait's loop pumps and blocks
// again), so a lower bound on a single block holds on the run loop block
// only.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Back {
  Parked,
  #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
  RunLoop,
}

// Run `case` on every block this target builds, one at a time on this
// thread.
fn each_block(case: impl Fn(Idle)) {
  each_back(|idle, _| case(idle));
}

// `each_block`, with the block the case runs on.
fn each_back(case: impl Fn(Idle, Back)) {
  case(Idle::parked(), Back::Parked);
  #[cfg(target_os = "macos")]
  case(Idle::run_loop().expect("a run loop block"), Back::RunLoop);
}

// A thread that raises the `wake` level once `LONG` has passed, unless the
// guard is dropped first: a block that never ends fails its case's
// `LONG / 2` bound instead of hanging the test.
struct Watchdog {
  // Dropped to stop the thread.
  stop: Option<mpsc::Sender<()>>,
  thread: Option<std::thread::JoinHandle<()>>,
}

impl Watchdog {
  fn new(idle: &Idle) -> Watchdog {
    let wake = idle.wake_handle();
    let (stop, stopped) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
      if stopped.recv_timeout(LONG) == Err(mpsc::RecvTimeoutError::Timeout) {
        wake.wake();
      }
    });
    Watchdog { stop: Some(stop), thread: Some(thread) }
  }
}

impl Drop for Watchdog {
  fn drop(&mut self) {
    drop(self.stop.take());
    if let Some(thread) = self.thread.take() {
      thread.join().expect("the watchdog thread");
    }
  }
}

#[test]
fn a_wake_before_the_wait_returns_at_once() {
  each_block(|idle| {
    idle.wake_handle().wake();
    let start = Instant::now();
    idle.wait(LONG, || false);
    assert!(start.elapsed() < LONG / 2);
  });
}

#[test]
fn a_wake_from_another_thread_ends_a_long_wait() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    let (pumped, first_pump) = mpsc::channel::<()>();
    let waker = std::thread::spawn(move || {
      first_pump.recv().expect("the first pump");
      wake.wake();
    });
    let start = Instant::now();
    idle.wait(LONG, || {
      pumped.send(()).ok();
      false
    });
    assert!(start.elapsed() < LONG / 2);
    waker.join().expect("the waking thread");
  });
}

#[test]
fn no_wake_returns_at_the_timeout_after_few_pumps() {
  each_block(|idle| {
    let _watchdog = Watchdog::new(&idle);
    let mut pumps = 0;
    let start = Instant::now();
    idle.wait(SHORT, || {
      pumps += 1;
      false
    });
    assert!(start.elapsed() >= SHORT);
    assert!(start.elapsed() < LONG / 2, "the timeout did not end the wait");
    assert!((1..=MAX_IDLE_PUMPS).contains(&pumps), "{pumps} pumps");
  });
}

// One block on its own, not the wait's loop, which would hide an early
// return: with nothing to wake it, it ends at its deadline (not before it
// on the run loop block, see `Back`).
#[test]
fn a_block_with_no_wake_ends_at_its_deadline() {
  each_back(|idle, back| {
    let _watchdog = Watchdog::new(&idle);
    let until = Instant::now() + SHORT;
    idle.block(Some(until));
    let ended = Instant::now();
    if back == Back::RunLoop {
      assert!(
        ended + DEADLINE_SLACK >= until,
        "ended {:?} before the deadline",
        until.saturating_duration_since(ended)
      );
    }
    assert!(ended < until + LONG / 2, "ended {:?} after the deadline", ended.saturating_duration_since(until));
  });
}

#[test]
fn a_block_at_a_deadline_already_passed_returns_at_once() {
  each_block(|idle| {
    let _watchdog = Watchdog::new(&idle);
    let start = Instant::now();
    idle.block(Some(start));
    assert!(start.elapsed() < LONG / 2);
  });
}

// A block that a wake ends before its deadline leaves no bound armed: a
// later block with no deadline, which arms nothing itself, runs past the
// first one's deadline until the second wake. The waker raises the first
// wake a while into the first block and the second well past the first
// deadline; a first wake that lands outside the first block only weakens
// the case, it cannot fail it. The parked block has no timer to leave
// armed, and returns early by design (see `Back`): there the case checks
// only that the second wake ends the later block.
#[test]
fn a_block_ended_early_leaves_no_bound_behind() {
  each_back(|idle, back| {
    let _watchdog = Watchdog::new(&idle);
    let wake = idle.wake_handle();
    let (to_waker, at_waker) = mpsc::channel::<()>();
    let (to_main, at_main) = mpsc::channel::<()>();
    let start = Instant::now();
    let first_deadline = start + SHORT;
    let second_wake = first_deadline + SHORT;
    let waker = std::thread::spawn(move || {
      at_waker.recv().expect("the first block");
      std::thread::sleep(SHORT / 2);
      wake.wake();
      to_main.send(()).expect("the first wake raised");
      at_waker.recv().expect("the second block");
      std::thread::sleep(second_wake.saturating_duration_since(Instant::now()));
      wake.wake();
    });
    to_waker.send(()).expect("the waker");
    idle.block(Some(first_deadline));
    at_main.recv().expect("the first wake");
    // Clear the level the first wake raised, then take a signal it left
    // (a wake that landed before the first block ran the loop).
    idle.wait(Duration::ZERO, || false);
    idle.block(Some(Instant::now()));
    to_waker.send(()).expect("the waker");
    idle.block(None);
    let ended = Instant::now();
    waker.join().expect("the waking thread");
    if back == Back::RunLoop {
      assert!(ended >= second_wake, "ended {:?} before the second wake", second_wake.saturating_duration_since(ended));
    }
    assert!(ended < first_deadline + LONG / 2, "the second wake did not end the block");
  });
}

#[test]
fn an_event_on_the_second_pump_returns_then() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    let mut pumps = 0;
    let start = Instant::now();
    idle.wait(LONG, || {
      pumps += 1;
      if pumps == 1 {
        // Something for SDL: the block returns at once, the pump runs again.
        wake.pump();
      }
      pumps == 2
    });
    assert_eq!(pumps, 2);
    assert!(start.elapsed() < LONG / 2);
    // An event found ends the settle.
    assert_eq!(idle.settle_deadline(), None);
  });
}

#[test]
fn many_wakes_give_one_return() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    for _ in 0..MANY {
      wake.wake();
    }
    let start = Instant::now();
    idle.wait(LONG, || false);
    assert!(start.elapsed() < LONG / 2);
    let start = Instant::now();
    idle.wait(SHORT, || false);
    assert!(start.elapsed() >= SHORT);
  });
}

// A wake raised inside the last pump ends that wait: its message was sent
// before it, so the caller's drain after this wait takes it. A wake raised
// after the wait cleared the level (between the return and the caller's
// drain) keeps the level for the next wait.
#[test]
fn a_wake_inside_the_pump_ends_the_wait_and_a_later_one_is_kept() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    let mut pumps = 0;
    let start = Instant::now();
    idle.wait(LONG, || {
      pumps += 1;
      wake.wake();
      false
    });
    assert_eq!(pumps, 1);
    assert!(start.elapsed() < LONG / 2);
    wake.wake();
    let start = Instant::now();
    idle.wait(LONG, || false);
    assert!(start.elapsed() < LONG / 2);
  });
}

// The raiser raises the level once the wait has pumped, and once more when
// the settle pump ran, so a pump follows the settle pump in the same wait
// however late either raise lands; the pump after that ends the wait. No
// bound on when the raiser runs, only the wait's `LONG / 2`.
#[test]
fn a_pump_level_from_another_thread_pumps_twice_and_the_wait_goes_on() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    let (pumped, first_pump) = mpsc::channel::<()>();
    let (settled, settle_pump) = mpsc::channel::<()>();
    let raiser = {
      let wake = wake.clone();
      std::thread::spawn(move || {
        first_pump.recv().expect("the first pump");
        wake.pump();
        // A wait that never reaches its settle pump fails below.
        if settle_pump.recv_timeout(LONG).is_ok() {
          wake.pump();
        }
      })
    };
    // The settle the level started, the settle pump seen, and the pumps
    // after it.
    let mut settle = None;
    let mut settle_pumped = false;
    let mut pumps_after = 0;
    let mut pumps = 0;
    let start = Instant::now();
    idle.wait(LONG, || {
      pumps += 1;
      if pumps == 1 {
        pumped.send(()).ok();
      }
      if settle_pumped {
        pumps_after += 1;
        wake.wake();
      } else if let Some(at) = settle {
        if Instant::now() >= at {
          settle_pumped = true;
          settled.send(()).ok();
        }
      } else {
        // The pump at the level: the settle starts before it.
        settle = idle.settle_deadline();
      }
      false
    });
    raiser.join().expect("the raising thread");
    assert!(start.elapsed() < LONG / 2, "the level did not end the block");
    assert!(settle.is_some(), "the level started a settle");
    assert!(settle_pumped, "no pump at the settle instant");
    assert!(pumps_after >= 1, "the wait ended at the settle pump");
  });
}

#[test]
fn a_pump_level_raised_while_the_pump_runs_pumps_once_more() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    let mut pumps = 0;
    let start = Instant::now();
    idle.wait(LONG, || {
      pumps += 1;
      match pumps {
        1 => wake.pump(),
        // Seen at once; end the wait here.
        _ => wake.wake(),
      }
      false
    });
    assert_eq!(pumps, 2);
    assert!(start.elapsed() < LONG / 2);
  });
}

// The settle pump: a wait whose pump ends it at or after `settle`. Ends
// well inside `LONG` only if a pump runs at the settle instant.
fn wait_for_the_settle_pump(idle: &Idle, settle: Instant) {
  let wake = idle.wake_handle();
  let start = Instant::now();
  idle.wait(LONG, || {
    if Instant::now() >= settle {
      wake.wake();
    }
    false
  });
  assert!(start.elapsed() < LONG / 2, "no pump at the settle instant");
}

#[test]
fn the_settle_survives_a_block_that_returns_early() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    wake.pump();
    let mut settle = None;
    let mut early = true;
    let start = Instant::now();
    idle.wait_with_block(
      LONG,
      &mut || {
        settle = settle.or(idle.settle_deadline());
        if settle.is_some_and(|settle| Instant::now() >= settle) {
          wake.wake();
        }
        false
      },
      |until| {
        // The first block returns at once with no level set (a spurious
        // return, a stale signal); the rest block.
        if !std::mem::take(&mut early) {
          idle.block(until);
        }
      },
    );
    assert!(settle.is_some(), "the pump level started a settle");
    assert!(start.elapsed() < LONG / 2, "no pump at the settle instant");
  });
}

#[test]
fn the_settle_survives_the_end_of_the_wait() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    // A zero timeout: one pump, no block.
    wake.pump();
    idle.wait(Duration::ZERO, || false);
    let settle = idle.settle_deadline().expect("a settle after a zero-timeout wait");
    wait_for_the_settle_pump(&idle, settle);

    // A return on the wake level.
    wake.pump();
    idle.wait(LONG, || {
      wake.wake();
      false
    });
    let settle = idle.settle_deadline().expect("a settle after a return on the wake level");
    wait_for_the_settle_pump(&idle, settle);
  });
}

#[test]
fn an_event_pushed_on_the_pump_thread_outside_the_block_sets_no_level() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    wake.event_pushed();
    idle.wait(Duration::ZERO, || false);
    assert_eq!(idle.settle_deadline(), None, "no pump level");
    let start = Instant::now();
    idle.wait(SHORT, || false);
    assert!(start.elapsed() >= SHORT, "no wake level");

    // From another thread, the same push raises the pump level.
    let other = wake.clone();
    std::thread::spawn(move || other.event_pushed()).join().expect("the pushing thread");
    idle.wait(Duration::ZERO, || false);
    assert!(idle.settle_deadline().is_some(), "a pump level");
  });
}

// While SDL's own wait blocks the pump, nobody reads the levels: a push
// from another thread raises none (SDL wakes its wait itself).
#[test]
fn an_event_pushed_while_sdl_waits_sets_no_level() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    wake.set_sdl_waits(true);
    let other = wake.clone();
    std::thread::spawn(move || other.event_pushed()).join().expect("the pushing thread");
    wake.set_sdl_waits(false);
    idle.wait(Duration::ZERO, || false);
    assert_eq!(idle.settle_deadline(), None, "no pump level");
  });
}

// The window holds the guard: SDL's wait blocks the pump while it lives,
// and its drop hands the pump back to ore's block with a settle, for an
// event whose push saw SDL waiting and was queued late.
#[test]
fn the_sdl_wait_guard_holds_the_flag_for_its_life() {
  each_block(|idle| {
    let wake = idle.wake_handle();
    let guard = SdlWaitGuard::new(wake.clone());
    assert!(wake.sdl_waits(), "SDL waits while the guard lives");
    drop(guard);
    assert!(!wake.sdl_waits(), "ore's block once the guard is gone");
    idle.wait(Duration::ZERO, || false);
    assert!(idle.settle_deadline().is_some(), "the drop starts a settle");
  });
}

// SDL's UIKit pump runs the run loop in the default mode, so it can perform
// the signal a raise made; the levels still carry the raise.
#[cfg(target_os = "macos")]
mod run_loop {
  use std::time::{Duration, Instant};

  use objc2_core_foundation::{kCFRunLoopDefaultMode, CFRunLoop};

  use super::{wait_for_the_settle_pump, Watchdog, DEADLINE_SLACK, LONG, SHORT};
  use crate::platform::idle::Idle;

  // One pass of the loop in the default mode, as SDL's UIKit pump runs it.
  fn run_the_loop_once() {
    // SAFETY: a constant of CoreFoundation, set before any code runs.
    let default = unsafe { kCFRunLoopDefaultMode };
    let _ = CFRunLoop::run_in_mode(default, 0.0, true);
  }

  #[test]
  fn a_wake_holds_when_the_pump_takes_the_signal() {
    let idle = Idle::run_loop().expect("a run loop block");
    idle.wake_handle().wake();
    let start = Instant::now();
    idle.wait(LONG, || {
      run_the_loop_once();
      false
    });
    assert!(start.elapsed() < LONG / 2);
  }

  #[test]
  fn a_pump_level_holds_when_the_pump_takes_the_signal() {
    let idle = Idle::run_loop().expect("a run loop block");
    let wake = idle.wake_handle();
    let mut pumps = 0;
    let start = Instant::now();
    idle.wait(LONG, || {
      pumps += 1;
      if pumps == 1 {
        wake.pump();
      }
      // The pump consumes the signal of the raise above.
      run_the_loop_once();
      if pumps == 2 {
        wake.wake();
      }
      false
    });
    assert_eq!(pumps, 2);
    assert!(start.elapsed() < LONG / 2);
    let settle = idle.settle_deadline().expect("a settle");
    wait_for_the_settle_pump(&idle, settle);
  }

  // The shape SDL's pump gives: a block ended early by a wake, then a run
  // of the loop by the pump past that block's deadline. The timer the block
  // set is parked again, so it does not fire in the pump's run and leave a
  // signal that would end the next block at once.
  #[test]
  fn a_parked_timer_leaves_no_signal_in_a_run_of_the_pump() {
    let idle = Idle::run_loop().expect("a run loop block");
    let _watchdog = Watchdog::new(&idle);
    let wake = idle.wake_handle();
    let first_deadline = Instant::now() + SHORT;
    let waker = std::thread::spawn(move || {
      std::thread::sleep(SHORT / 2);
      wake.wake();
    });
    idle.block(Some(first_deadline));
    waker.join().expect("the waking thread");
    // Well past the first deadline, so a timer left at it is due.
    let past = first_deadline + SHORT / 2;
    std::thread::sleep(past.saturating_duration_since(Instant::now()));
    run_the_loop_once();
    // Clear the level the wake raised.
    idle.wait(Duration::ZERO, || false);
    let until = Instant::now() + SHORT;
    idle.block(Some(until));
    let ended = Instant::now();
    assert!(ended + DEADLINE_SLACK >= until, "ended {:?} before the deadline", until.saturating_duration_since(ended));
    assert!(ended < until + LONG / 2, "ended {:?} after the deadline", ended.saturating_duration_since(until));
  }
}
