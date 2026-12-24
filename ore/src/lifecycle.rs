//! The app lifecycle: the background and foreground transitions as the
//! platform pushes them (`Platform::on_lifecycle`), and what the platform
//! grants an app on its way to the background (`SuspendHold`).

#[cfg(target_os = "ios")]
pub(crate) mod ios;

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

/// How long SDLActivity.onDestroy waits for the SDL thread to end before
/// it goes on without it (SDLActivity.java, `mSDLThread.join`).
#[cfg(target_os = "android")]
const ANDROID_DESTROY_JOIN: Duration = Duration::from_millis(1000);

/// How long the platform lets a quitting app run before it goes on without
/// it: what the app's last work and the process end must fit inside. On
/// Android the activity's teardown waits this long for the SDL thread.
/// None where the platform sets no bound (a desktop process ends when it
/// says so); the host then chooses its own.
#[cfg(target_os = "android")]
pub const QUIT_BUDGET: Option<Duration> = Some(ANDROID_DESTROY_JOIN);
#[cfg(not(target_os = "android"))]
pub const QUIT_BUDGET: Option<Duration> = None;

/// A lifecycle transition, delivered synchronously on the thread pushing
/// SDL's app event (`crate::platform::Platform::on_lifecycle`), not through
/// the pump's queue.
///
/// The watch is the one source of the app lifecycle: SDL delivers its app
/// events (TERMINATING, LOW_MEMORY, WILL/DID_ENTER_BACKGROUND,
/// WILL/DID_ENTER_FOREGROUND) to event watchers only, on the pushing
/// thread, and never queues them (SDL_SendAppEvent, every SDL 3.4 we
/// pinned). What does reach the pump at those moments is SDL's own
/// synthesis: WINDOW_MINIMIZED at the background and WINDOW_RESTORED at the
/// foreground, on Android and iOS alike, which the pump does not translate
/// to visibility there (see `crate::platform`'s translation).
///
/// Timely background delivery on Android: with BLOCK_ON_PAUSE the pump
/// blocks right after the background events are sent, so a queued path
/// would let the app learn about backgrounding only at resume
/// (device-observed). The watch runs synchronously on the thread pushing
/// the event - for the background events that is the main thread, inside
/// the blocking wait - so each transition is forwarded the moment it
/// happens. On iOS the transitions come from UIKit's delegate callbacks,
/// on the main thread inside the pump's wait; SDL's scene delegate and its
/// notification observer can both send one, so a repeated transition is
/// dropped here (`dedupe`).
///
/// WILL_ENTER_BACKGROUND is the suspend signal on both mobile platforms
/// (SDL's Android_OnPause sends it right before the DID event; iOS sends it
/// at resign-active, which is also Control Center, the app switcher or a
/// call banner, with the app still on screen). The hold is taken at push
/// time, inside the platform callback, which is the last moment the
/// platform still listens (see SuspendHold).
pub enum Lifecycle {
  /// WILL_ENTER_BACKGROUND: the app is being suspended and may be killed
  /// without further notice. Carries the hold that keeps the platform
  /// running while the app's suspend handlers execute. Never fires on
  /// desktop: a minimized desktop app is not killed.
  WillBackground(SuspendHold),
  /// DID_ENTER_BACKGROUND: the app is no longer on screen.
  DidBackground,
  /// DID_ENTER_FOREGROUND: on Android, SDL has just restarted its audio
  /// devices (Android_OnResume runs the restart right before it sends this
  /// event); on iOS, the app became active again.
  DidForeground,
  /// TERMINATING: iOS's applicationWillTerminate, Android's destroy (sent
  /// beside its queued Quit). Sent to a running app only, never to a
  /// suspended one the system reclaims. The embedder treats it as Quit.
  Terminating,
}

/// The transitions the watch delivers, as the dedupe records them: the last
/// delivered one is kept in an `AtomicU8` (0 for none yet).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Transition {
  WillBackground = 1,
  DidBackground = 2,
  DidForeground = 3,
  Terminating = 4,
}

impl Transition {
  /// The name the log lines use.
  pub(crate) fn name(self) -> &'static str {
    match self {
      Transition::WillBackground => "will background",
      Transition::DidBackground => "did background",
      Transition::DidForeground => "did foreground",
      Transition::Terminating => "terminating",
    }
  }
}

/// Whether `next` is delivered, given the last delivered transition in
/// `last`; records `next` there when it is. Dropped: a WillBackground with
/// no DidForeground since the last WillBackground, a repeated
/// DidBackground, a repeated DidForeground (iOS: SDL's scene delegate and
/// its UIApplication notification observer can both send a transition).
/// Terminating is never dropped.
pub(crate) fn dedupe(last: &AtomicU8, next: Transition) -> bool {
  let previous = last.load(Ordering::Acquire);
  let repeated = match next {
    Transition::WillBackground => {
      previous == Transition::WillBackground as u8 || previous == Transition::DidBackground as u8
    }
    Transition::DidBackground => previous == Transition::DidBackground as u8,
    Transition::DidForeground => previous == Transition::DidForeground as u8,
    Transition::Terminating => false,
  };
  if !repeated {
    last.store(next as u8, Ordering::Release);
  }
  !repeated
}

/// What a platform grants an app on its way to the background (see
/// SuspendHold): one assertion, begun once and ended exactly once.
pub(crate) trait BackgroundTask: Send + Sync {
  /// Begin the assertion; None when the platform refused (logged by the
  /// caller). `on_expire` is called by the platform, on its own thread,
  /// when the budget ends before `end`: the implementation must end the
  /// assertion itself first.
  fn begin(&self, on_expire: Box<dyn Fn() + Send + Sync>) -> Option<TaskId>;
  /// End the assertion `id`. Called at most once per id, from any thread.
  fn end(&self, id: TaskId);
}

/// A platform assertion's identifier.
pub(crate) struct TaskId(pub(crate) usize);

/// The task of a platform that does not freeze a backgrounded process
/// (Android) or never backgrounds one (desktop): nothing to begin or end.
#[cfg(not(target_os = "ios"))]
struct NoTask;

#[cfg(not(target_os = "ios"))]
impl BackgroundTask for NoTask {
  fn begin(&self, _on_expire: Box<dyn Fn() + Send + Sync>) -> Option<TaskId> {
    Some(TaskId(0))
  }

  fn end(&self, _id: TaskId) {}
}

/// The platform's background task: a UIKit background task assertion on
/// iOS, nothing elsewhere.
pub(crate) fn platform_task() -> Arc<dyn BackgroundTask> {
  #[cfg(target_os = "ios")]
  return Arc::new(ios::UiKitTask);
  #[cfg(not(target_os = "ios"))]
  Arc::new(NoTask)
}

/// Held while the app's suspend handlers run: the platform's permission to
/// keep executing after it has asked the app to background. Taken at push
/// time of WILL_ENTER_BACKGROUND (the last moment the platform still
/// listens), carried with the suspend event, and released when the last
/// clone drops - the embedder drops it once the handlers finished or their
/// deadline passed.
///
/// iOS is the platform that needs it: a UIApplication background task
/// assertion, begun in the delegate callback, keeps every thread running
/// for the system's budget (about 30 s) instead of freezing the process
/// moments after the callback returns. It is begun at resign-active, where
/// UIKit allows it while the app is still active, so a Control Center pull
/// also begins one, ended as soon as the handlers answer. The assertion is
/// ended exactly once: by the last clone's drop, or by the platform's
/// expiration handler when the budget ends first (`expired`), whichever
/// comes first. The budget itself cannot be read at take time: UIKit
/// reports it only once the app is in the background. Android does not
/// freeze a backgrounded task's process, so the hold has nothing to do
/// there, and desktop never suspends.
#[derive(Clone)]
pub struct SuspendHold {
  inner: Arc<HoldInner>,
}

/// Why a hold's assertion ended.
#[derive(Clone, Copy)]
enum End {
  /// The last clone dropped.
  Released,
  /// The platform's budget ended first.
  Expired,
}

struct HoldInner {
  task: Arc<dyn BackgroundTask>,
  /// The assertion, until it is ended; taken by whichever end comes first.
  id: Mutex<Option<TaskId>>,
  expired: AtomicBool,
  began: Instant,
  /// Whether the task is a real platform assertion (iOS), which the log
  /// lines report at info; elsewhere they are debug.
  asserts: bool,
}

impl HoldInner {
  // The one way the assertion ends: whichever of the drop and the
  // expiration handler comes first takes the id; the other finds None.
  fn end(&self, reason: End) {
    let Some(id) = self.id.lock().unwrap_or_else(PoisonError::into_inner).take() else {
      return;
    };
    self.task.end(id);
    let ms = self.began.elapsed().as_millis();
    match reason {
      End::Released if self.asserts => log::info!("[ore] suspend hold released after {ms} ms"),
      End::Released => log::debug!("[ore] suspend hold released after {ms} ms"),
      End::Expired => log::warn!("[ore] suspend hold expired by the platform after {ms} ms"),
    }
  }
}

impl Drop for HoldInner {
  fn drop(&mut self) {
    self.end(End::Released);
  }
}

impl SuspendHold {
  /// Take the platform's hold (see SuspendHold); on iOS, on the main thread.
  pub fn take() -> Self {
    Self::take_task(platform_task(), cfg!(target_os = "ios"))
  }

  /// Take a hold on `task` (the tests' seam).
  #[cfg(test)]
  pub(crate) fn take_with(task: Arc<dyn BackgroundTask>) -> Self {
    Self::take_task(task, true)
  }

  fn take_task(task: Arc<dyn BackgroundTask>, asserts: bool) -> Self {
    let inner = Arc::new_cyclic(|weak: &Weak<HoldInner>| {
      let weak = weak.clone();
      let id = task.begin(Box::new(move || {
        if let Some(inner) = weak.upgrade() {
          inner.expired.store(true, Ordering::Release);
          inner.end(End::Expired);
        }
      }));
      match &id {
        Some(TaskId(n)) if asserts => log::info!("[ore] suspend hold begun (background task {n})"),
        Some(_) => log::debug!("[ore] suspend hold begun (no platform assertion)"),
        None => log::warn!(
          "[ore] suspend hold: the platform granted no background task; the suspend handlers run at the platform's mercy"
        ),
      }
      HoldInner { task, id: Mutex::new(id), expired: AtomicBool::new(false), began: Instant::now(), asserts }
    });
    Self { inner }
  }

  /// Whether the platform's background budget ended before the hold was
  /// released: the process is frozen moments later. Never on Android or
  /// desktop.
  pub fn expired(&self) -> bool {
    self.inner.expired.load(Ordering::Acquire)
  }

  /// How long ago the hold was taken.
  pub fn age(&self) -> Duration {
    self.inner.began.elapsed()
  }
}
