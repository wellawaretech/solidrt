//! The main-thread bridge: the one way to run a main-thread-only call
//! (`SDL_OpenURL`, the clipboard, the dialogs) from any thread.
//!
//! It is `SDL_RunOnMainThread`. On the main thread, or while SDL has no
//! event loop (headless flux never starts one), the call runs at once.
//! From another thread it is queued for the main thread's event pump, which
//! runs it in its next pump, inside the wait: where SDL's wait blocks the
//! pump, SDL wakes it (the video driver's wakeup with a window, a lifecycle
//! wake on Android); where ore blocks it (`crate::platform`), the bridge
//! asks the platform's waker to pump at once (`Waker::pump_queued`), and the
//! wait goes on after the call. A queued call returns at once; the outcome
//! travels through what the callback captures.
//!
//! A call still queued when SDL quits never runs: what it captured is
//! leaked, not dropped, so a responder in it never answers.
//!
//! In this crate's unit tests the call runs at once on the calling thread:
//! the test binary has no pump to run a queued call, and SDL counts as the
//! main thread whichever test thread first initialized it, so a bridged
//! call from any other test would queue forever.

#[cfg(not(test))]
use std::ffi::c_void;
use std::sync::{Mutex, PoisonError};

#[cfg(not(test))]
use sdl3::sys::init::{SDL_IsMainThread, SDL_RunOnMainThread};

use crate::platform::Waker;

// The pump's waker, stored by `Platform::init`.
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);

/// Store the pump's waker, so a call queued from another thread pumps it
/// at once. Called by `Platform::init`.
pub(crate) fn set_waker(waker: Waker) {
  *WAKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(waker);
}

/// Run `f` on the main thread, exactly once: with `Ok(())` on the main
/// thread, or with `Err` and SDL's reason at once on the calling thread
/// when SDL could not queue it. `f` must not panic: it runs under SDL's
/// C frames, where a panic aborts.
pub fn run<F: FnOnce(Result<(), String>) + Send + 'static>(f: F) {
  #[cfg(test)]
  f(Ok(()));
  #[cfg(not(test))]
  run_through_sdl(f);
}

#[cfg(not(test))]
fn run_through_sdl<F: FnOnce(Result<(), String>) + Send + 'static>(f: F) {
  // SAFETY: a query of SDL's main thread id, with no pointers.
  let off_main = !unsafe { SDL_IsMainThread() };
  let userdata = Box::into_raw(Box::new(f)).cast::<c_void>();
  // SAFETY: `trampoline::<F>` matches the callback signature and takes
  // back the box `userdata` owns. SDL calls it at most once per call, and
  // only when it returns true (at once, or queued).
  if unsafe { SDL_RunOnMainThread(Some(trampoline::<F>), userdata, false) } {
    if off_main {
      // Cloned out, so the pump is not told under this lock.
      let waker = WAKER.lock().unwrap_or_else(PoisonError::into_inner).clone();
      if let Some(waker) = waker {
        waker.pump_queued();
      }
    }
    return;
  }
  let error = crate::sdl_error();
  // SAFETY: SDL refused the call, so the trampoline never runs and the
  // box is still ours to take back.
  let f = unsafe { Box::from_raw(userdata.cast::<F>()) };
  f(Err(error));
}

#[cfg(not(test))]
unsafe extern "C" fn trampoline<F: FnOnce(Result<(), String>)>(userdata: *mut c_void) {
  // SAFETY: `userdata` is the box `run` leaked for this call, and SDL
  // runs each call once.
  let f = unsafe { Box::from_raw(userdata.cast::<F>()) };
  f(Ok(()));
}
