//! The desktop arm: no OS scheduler, one timer thread (`ore-wake`) for
//! the process. It sleeps until the schedule's earliest `at` (parked with
//! no record), is woken early by every arm and disarm, and when a record is
//! due runs `fire_due_now` (the fires, the re-armed repeats, the file, the
//! sink). A timer is exact, so every arm answers exact.

use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use super::ScheduledWake;

/// The timer's wake: `changed` is set by an arm or a disarm, so a change
/// made while the thread reads the schedule is not slept through.
struct Timer {
  changed: Mutex<bool>,
  wake: Condvar,
}

static TIMER: OnceLock<Timer> = OnceLock::new();

/// The timer, its thread started at the first call.
fn timer() -> &'static Timer {
  let mut started = false;
  let timer = TIMER.get_or_init(|| {
    started = true;
    Timer { changed: Mutex::new(false), wake: Condvar::new() }
  });
  if started {
    let spawned = std::thread::Builder::new().name("ore-wake".to_string()).spawn(run);
    if let Err(e) = spawned {
      log::error!("[ore] The wake timer could not start: {e}");
    }
  }
  timer
}

/// Arm `wake`: the timer re-reads the schedule. Always exact.
pub(super) fn arm(_wake: &ScheduledWake) -> Result<bool, String> {
  kick();
  Ok(true)
}

/// Disarm `wake`: the timer re-reads the schedule.
pub(super) fn disarm(_wake: &ScheduledWake) {
  kick();
}

fn kick() {
  let timer = timer();
  *timer.changed.lock().unwrap_or_else(PoisonError::into_inner) = true;
  timer.wake.notify_all();
}

/// The timer thread: wait for the earliest `at` or a change, then fire
/// what is due.
fn run() {
  let timer = timer();
  loop {
    let next = super::next_due();
    let mut changed = timer.changed.lock().unwrap_or_else(PoisonError::into_inner);
    if !*changed {
      changed = match next {
        None => timer.wake.wait_while(changed, |changed| !*changed).unwrap_or_else(PoisonError::into_inner),
        Some(at) => {
          let wait = u64::try_from(at.saturating_sub(super::now_ms())).unwrap_or(0);
          timer
            .wake
            .wait_timeout_while(changed, Duration::from_millis(wait), |changed| !*changed)
            .unwrap_or_else(PoisonError::into_inner)
            .0
        }
      };
    }
    *changed = false;
    drop(changed);
    super::fire_due_now();
  }
}
