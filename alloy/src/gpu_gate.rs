//! The GPU gate: what the raster thread may do with the GPU while the app
//! goes to the background, in the platform's two steps.
//!
//! - At resign-active (WILL_ENTER_BACKGROUND) frames stop (`stop_frames`,
//!   FramesOff): no window draw and no present, which keeps the raster
//!   thread out of a drawable wait once the app is no longer active, and
//!   holds the picture. Every other GPU command still executes: GPU work is
//!   legal until the app has entered the background, and a UI thread
//!   waiting on a GPU reply must get it so the app's suspend handlers can
//!   run.
//! - At DID_ENTER_BACKGROUND the gate closes (`close`, Closing): iOS kills
//!   a process that submits GPU work from the background, and Android's
//!   window surface is gone, where offscreen work buys nothing. The raster
//!   thread drains the work in flight (glFinish) at its next command
//!   boundary and parks (Closed); the main thread waits for that
//!   acknowledgment, bounded, inside the platform's callback. Before it
//!   parks, a batch the UI thread is in the middle of is let finish (the
//!   DID drain, see the raster checkpoint): a paint that sends a blocking
//!   GPU request after the close would otherwise block the UI thread, and
//!   with it every handler, until the foreground.
//! - On the return to the foreground (`open`, Resuming) the held commands
//!   run in order (they are state) and frames stay dropped until the window
//!   surface is rebound (`rebound`), after which the first visible frame is
//!   drawn whole. Nothing is replayed: the channel's order is the replay.
//!
//! ```text
//! Open --stop_frames()--> FramesOff --close()--> Closing --paused()--> Closed
//!  |                          |                     ^                    |
//!  +--------close()-----------|---------------------+                    |
//!  ^                          |                     |                    |
//!  |                        open()                open()               open()
//!  |                          v                     v                    v
//!  +------rebound()------- Resuming <-----------------+------------------+
//!                             |
//!                             +-- stop_frames() / close(): pending; rebound()
//!                                 then goes to FramesOff / Closing
//! ```
//!
//! No frame signal goes to the UI thread while the gate is closing or
//! closed (the main loop drops it, app.rs): the last FramesOff frame's
//! present report waits in the main loop's channel while the main thread is
//! inside the DID callback, and a signal emitted for it after the park would
//! start a UI batch the DID drain never saw, whose GPU request the parked
//! thread would hold. The UI side takes the missing signal as a load-shed
//! frame; signals resume in Resuming. No idle Tick either, for the same
//! reason.
//!
//! No wake of the main loop from the raster thread while frames are off or
//! the gate is closing or closed (`wakes_allowed`). On Android ore's waker
//! pushes an SDL event, SDL holds its watch-list mutex while a watcher
//! runs, and the DID wait runs inside a watcher, so a raster wake there
//! blocks until the wait gives up (the cold-start ack timeout seen on an
//! Android tablet). A wake push that read Open a moment before WILL's
//! `stop_frames` can still be caught by the WILL and DID dispatch (the
//! watch-list mutex is held for the whole dispatch, so a push arriving
//! meanwhile waits on it): the ack then times out, bounded by
//! `GPU_PAUSE_ACK_TIMEOUT` and warned, and the raster thread parks when the
//! callback returns. On iOS the wake pushes no SDL event (ore blocks the
//! pump itself there, and a wake only raises its level), so it cannot
//! block on that mutex; the hold costs nothing there, since the loop drops
//! the frame signal while the gate is not open anyway.
//!
//! The residual, after the full close: a blocking GPU request from the app
//! that is not inside a batch the DID drain waited for (a network callback
//! creating a texture, a suspend handler that creates GPU resources) blocks
//! the UI thread until the foreground. The long-term direction that retires
//! it is non-blocking creates (the ids are allocated on the UI side
//! already).
//!
//! Desktop never closes the gate (no app lifecycle events there), and
//! neither does a stepped run (the lifecycle watch is not installed);
//! only the lifecycle closure in app.rs and the tests drive it. The gate
//! itself has no platform knowledge: it follows the lifecycle facts ore
//! delivers.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How long the main thread waits at DidBackground for the raster thread to
/// acknowledge the pause, and the raster thread's own bound on the DID
/// drain (waiting for the UI thread's batch to end). Both start at the move
/// to Closing (`closing_since`). Below SDL's own wait on
/// Android: the Java side's surface destroy waits about 500 ms for SDL's
/// EGL backup, which comes only after this callback returns, and then
/// destroys the surface anyway. A frame's GPU work is milliseconds.
pub const GPU_PAUSE_ACK_TIMEOUT: Duration = Duration::from_millis(400);

/// Where the gate stands (see the module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GateState {
  /// GPU work and frames as usual.
  Open = 0,
  /// Resign-active to did-enter-background: frames are dropped, every other
  /// GPU command executes.
  FramesOff = 1,
  /// Closed by the main thread; the raster thread pauses at its next
  /// command boundary (after the DID drain).
  Closing = 2,
  /// The raster thread has drained the GPU and is parked.
  Closed = 3,
  /// Opened again: the held commands run (they are state), frames are
  /// dropped until the window surface is rebound.
  Resuming = 4,
}

impl GateState {
  fn from_u8(value: u8) -> GateState {
    match value {
      1 => GateState::FramesOff,
      2 => GateState::Closing,
      3 => GateState::Closed,
      4 => GateState::Resuming,
      _ => GateState::Open,
    }
  }
}

/// How a parked raster thread was woken (`wait_open`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
  /// The gate opened: execute the held commands.
  Resumed,
  /// The process is stopping (`release_for_stop`): refuse every command
  /// until the stop, issuing no GL.
  Stopping,
}

/// A step that came while Resuming, honoured by the rebind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
  None,
  FramesOff,
  Close,
}

struct Inner {
  state: GateState,
  pending: Pending,
  stopping: bool,
  /// When the gate last moved to Closing: the start of both bounds.
  closing_since: Option<Instant>,
}

/// One gate: the state under a mutex, a condvar for both waits (the
/// raster thread's for the open, the main thread's for the pause), a
/// lock-free mirror of the state for the per-command read, and the UI
/// thread's busy flag the DID drain reads.
pub struct Gate {
  inner: Mutex<Inner>,
  changed: Condvar,
  state: AtomicU8,
  ui_busy: OnceLock<Arc<AtomicBool>>,
}

impl Default for Gate {
  fn default() -> Self {
    Gate::new()
  }
}

impl Gate {
  pub const fn new() -> Self {
    Gate {
      inner: Mutex::new(Inner { state: GateState::Open, pending: Pending::None, stopping: false, closing_since: None }),
      changed: Condvar::new(),
      state: AtomicU8::new(GateState::Open as u8),
      ui_busy: OnceLock::new(),
    }
  }

  fn lock(&self) -> MutexGuard<'_, Inner> {
    self.inner.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn set(&self, inner: &mut Inner, state: GateState) {
    if state == GateState::Closing {
      inner.closing_since = Some(Instant::now());
    }
    inner.state = state;
    self.state.store(state as u8, Ordering::Release);
    self.changed.notify_all();
  }

  /// Main thread, resign-active: Open -> FramesOff. From Resuming the step
  /// is pending until the rebind (a pending close stays). Otherwise
  /// nothing.
  pub fn stop_frames(&self) {
    let mut inner = self.lock();
    match inner.state {
      GateState::Open => self.set(&mut inner, GateState::FramesOff),
      GateState::Resuming if inner.pending == Pending::None => inner.pending = Pending::FramesOff,
      _ => {}
    }
  }

  /// Main thread, in the background: Open or FramesOff -> Closing (true).
  /// From Resuming the close is pending until the rebind (false). From
  /// Closing or Closed nothing (false). The caller nudges the raster thread
  /// either way, so it reaches its checkpoint.
  pub fn close(&self) -> bool {
    let mut inner = self.lock();
    match inner.state {
      GateState::Open | GateState::FramesOff => {
        self.set(&mut inner, GateState::Closing);
        true
      }
      GateState::Resuming => {
        inner.pending = Pending::Close;
        false
      }
      GateState::Closing | GateState::Closed => false,
    }
  }

  /// Raster thread, the GPU drained: Closing -> Closed.
  pub fn paused(&self) {
    let mut inner = self.lock();
    if inner.state == GateState::Closing {
      self.set(&mut inner, GateState::Closed);
    }
  }

  /// Main thread: wait up to `timeout` for the raster thread to pause.
  /// False while still Closing at the timeout; true otherwise (Closed, or
  /// an open came before the pause, or nothing was closed).
  pub fn wait_closed(&self, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut inner = self.lock();
    while inner.state == GateState::Closing {
      let now = Instant::now();
      if now >= deadline {
        return false;
      }
      inner = self.changed.wait_timeout(inner, deadline - now).unwrap_or_else(PoisonError::into_inner).0;
    }
    true
  }

  /// Main thread, back in the foreground: FramesOff, Closing or Closed ->
  /// Resuming, nothing pending. Open and Resuming stay.
  pub fn open(&self) {
    let mut inner = self.lock();
    if matches!(inner.state, GateState::FramesOff | GateState::Closing | GateState::Closed) {
      inner.pending = Pending::None;
      self.set(&mut inner, GateState::Resuming);
    }
  }

  /// Raster thread, the window surface rebound: Resuming -> Open, or to
  /// FramesOff or Closing when that step came meanwhile. The state it left
  /// the gate in.
  pub fn rebound(&self) -> GateState {
    let mut inner = self.lock();
    if inner.state == GateState::Resuming {
      let next = match std::mem::replace(&mut inner.pending, Pending::None) {
        Pending::None => GateState::Open,
        Pending::FramesOff => GateState::FramesOff,
        Pending::Close => GateState::Closing,
      };
      self.set(&mut inner, next);
    }
    inner.state
  }

  /// The stop (threads::stop_raster): a parked raster thread wakes into the
  /// drain that refuses every command until the stop.
  pub fn release_for_stop(&self) {
    let mut inner = self.lock();
    inner.stopping = true;
    self.changed.notify_all();
  }

  /// Raster thread, paused: block until the gate opens or the stop.
  pub fn wait_open(&self) -> Wake {
    let mut inner = self.lock();
    while inner.state == GateState::Closed && !inner.stopping {
      inner = self.changed.wait(inner).unwrap_or_else(PoisonError::into_inner);
    }
    if inner.stopping {
      Wake::Stopping
    } else {
      Wake::Resumed
    }
  }

  /// When the gate last moved to Closing; None before the first close.
  pub fn closing_since(&self) -> Option<Instant> {
    self.lock().closing_since
  }

  /// The UI thread's busy flag (`AlloyCommand::SetUiBusyFlag`): set while
  /// the UI thread executes a batch. Registered once per process (one UI
  /// thread); a later registration is ignored.
  pub fn set_ui_busy_flag(&self, flag: Arc<AtomicBool>) {
    if self.ui_busy.set(flag).is_err() {
      log::debug!("[alloy] GPU gate: the UI busy flag is registered already");
    }
  }

  /// Whether the UI thread is inside a batch; false before the flag is
  /// registered.
  pub fn ui_busy(&self) -> bool {
    self.ui_busy.get().is_some_and(|b| b.load(Ordering::Acquire))
  }

  pub fn state(&self) -> GateState {
    GateState::from_u8(self.state.load(Ordering::Acquire))
  }

  /// Whether a frame may draw and present: Open.
  pub fn frames_allowed(&self) -> bool {
    self.state() == GateState::Open
  }

  /// Whether the raster thread may wake the main loop: Open and Resuming.
  /// Not in FramesOff, Closing or Closed: on Android ore's waker pushes an
  /// SDL event, SDL holds its watch-list mutex while a watcher runs and
  /// takes it on every push, and `wait_closed` runs inside the DID watcher,
  /// so a raster wake then blocks on that mutex until the wait gives up (the
  /// cold-start ack timeout an Android tablet showed). On iOS the wake
  /// pushes no SDL event and cannot block there; the same hold applies, at
  /// no cost. The loop drops a frame signal while the gate is not open
  /// anyway (app.rs), and in Resuming the pump is awake again. The desktops
  /// never close the gate.
  pub fn wakes_allowed(&self) -> bool {
    matches!(self.state(), GateState::Open | GateState::Resuming)
  }

  /// Whether the raster thread may issue GL: Open, FramesOff or Resuming.
  pub fn gl_allowed(&self) -> bool {
    matches!(self.state(), GateState::Open | GateState::FramesOff | GateState::Resuming)
  }
}

/// The process's gate: one raster thread, one window.
static GATE: Gate = Gate::new();

/// See `Gate::stop_frames`.
pub fn stop_frames() {
  GATE.stop_frames()
}

/// See `Gate::close`.
pub fn close() -> bool {
  GATE.close()
}

/// See `Gate::paused`.
pub fn paused() {
  GATE.paused()
}

/// See `Gate::wait_closed`.
pub fn wait_closed(timeout: Duration) -> bool {
  GATE.wait_closed(timeout)
}

/// See `Gate::open`.
pub fn open() {
  GATE.open()
}

/// See `Gate::rebound`.
pub fn rebound() -> GateState {
  GATE.rebound()
}

/// See `Gate::release_for_stop`.
pub fn release_for_stop() {
  GATE.release_for_stop()
}

/// See `Gate::wait_open`.
pub fn wait_open() -> Wake {
  GATE.wait_open()
}

/// See `Gate::set_ui_busy_flag`.
pub fn set_ui_busy_flag(flag: Arc<AtomicBool>) {
  GATE.set_ui_busy_flag(flag)
}

/// See `Gate::closing_since`.
pub fn closing_since() -> Option<Instant> {
  GATE.closing_since()
}

/// See `Gate::ui_busy`.
pub fn ui_busy() -> bool {
  GATE.ui_busy()
}

/// See `Gate::state`.
pub fn state() -> GateState {
  GATE.state()
}

/// See `Gate::frames_allowed`.
pub fn frames_allowed() -> bool {
  GATE.frames_allowed()
}

/// See `Gate::wakes_allowed`.
pub fn wakes_allowed() -> bool {
  GATE.wakes_allowed()
}

/// See `Gate::gl_allowed`.
pub fn gl_allowed() -> bool {
  GATE.gl_allowed()
}
