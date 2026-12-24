//! The suspend hold on iOS: a UIKit background task assertion
//! (`beginBackgroundTaskWithExpirationHandler:`), begun on the main thread
//! inside the lifecycle watch and ended through the main-thread bridge, so
//! every UIKit call stays on the main thread as the binding's typing asks.

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_ui_kit::{UIApplication, UIBackgroundTaskInvalid};

use super::{BackgroundTask, TaskId};

/// The widest budget the background budget line reports as a number: the
/// simulator (and an app that is not yet in the background) reports an
/// effectively unlimited remainder, which the line shows as such.
const BUDGET_LOG_CAP_SECS: f64 = 3600.0;

/// UIKit's background task (see SuspendHold).
pub(crate) struct UiKitTask;

// The invalid task identifier UIKit answers a refused begin with.
fn invalid_task() -> usize {
  // SAFETY: a constant UIKit exports, read only.
  unsafe { UIBackgroundTaskInvalid }
}

impl BackgroundTask for UiKitTask {
  fn begin(&self, on_expire: Box<dyn Fn() + Send + Sync>) -> Option<TaskId> {
    // The watch runs on the main thread on iOS (UIKit's delegate callbacks);
    // anywhere else UIKit is not reached and the begin is refused.
    let mtm = MainThreadMarker::new()?;
    let app = UIApplication::sharedApplication(mtm);
    // UIKit calls the handler on the main thread when the budget ends; it
    // ends the assertion itself, through the hold (`on_expire`).
    let handler = RcBlock::new(move || on_expire());
    let id = app.beginBackgroundTaskWithExpirationHandler(Some(&handler));
    (id != invalid_task()).then_some(TaskId(id))
  }

  // The hop is SDL_RunOnMainThread. From another thread it queues the call
  // under SDL's callback lock, which the main thread holds only briefly
  // (to take the list), and wakes the pump through ore (`Waker::pump_queued`);
  // it pushes no event and waits for nothing. The call runs in the main
  // thread's next pump, so while the main thread is inside a lifecycle
  // watcher (the DID watcher waits for the raster thread's pause there) the
  // end runs after that watcher returns, bounded by its wait, which gives
  // up after alloy's acknowledgment timeout. Harmless: the end only comes
  // later.
  fn end(&self, id: TaskId) {
    let id = id.0;
    crate::main_thread::run(move |on_main| match on_main {
      Ok(()) => match MainThreadMarker::new() {
        Some(mtm) => UIApplication::sharedApplication(mtm).endBackgroundTask(id),
        None => log::warn!("[ore] suspend hold: background task {id} not ended off the main thread"),
      },
      Err(e) => log::warn!("[ore] suspend hold: background task {id} not ended: {e}"),
    });
  }
}

/// Log the background budget UIKit granted; meaningful once the app is in
/// the background (DID_ENTER_BACKGROUND), on the main thread.
pub(crate) fn log_background_budget() {
  let Some(mtm) = MainThreadMarker::new() else {
    return;
  };
  let remaining = UIApplication::sharedApplication(mtm).backgroundTimeRemaining();
  if remaining > BUDGET_LOG_CAP_SECS {
    log::info!("[ore] background budget: unlimited (over {BUDGET_LOG_CAP_SECS} s)");
  } else {
    log::info!("[ore] background budget: {remaining:.1} s");
  }
}
