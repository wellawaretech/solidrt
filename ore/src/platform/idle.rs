//! The pump's own block, where SDL has no real wait (see `Platform`'s
//! block choice): the main run loop on iOS, a parked thread on every other
//! target but Android, whose SDL pump blocks on its own.
//!
//! Two halves. `Idle` is the pump thread's: its `wait` pumps SDL through a
//! closure and blocks between pumps. `Wake` is any thread's: it raises one
//! of two levels and unblocks the wait. Levels, not edges, so no wake is
//! lost between a check and the block, or to SDL's own run of the iOS run
//! loop:
//!
//! - `wake` ("return to the caller"): the wait returns while it is set and
//!   clears it once per call, when the block is over and before the caller
//!   drains anything. A sender sends first and wakes second, so a wake
//!   raised before the clear has its message drained by this call, and one
//!   raised after it keeps the level for the next call.
//! - `pump` ("SDL has work for the pump, or will have in a moment"): taken
//!   at the top of each turn of the wait's loop, before the pump. A taken
//!   level also starts the settle: until an event is found or
//!   `PUMP_SETTLE` has passed, no block runs past that instant, and the
//!   pump runs again at it. The settle is a deadline kept in `Idle`, so it
//!   survives a block that returns early, a return on the `wake` level and
//!   the end of the call.
//!
//! The unblock is level-triggered too: the parked block checks the levels
//! under the lock every raise takes, and a signalled version 0 run loop
//! source stays signalled until the loop performs it.

use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a taken `pump` level keeps the wait pumping: until an event is
/// found or this has passed, no block runs past the instant, and the pump
/// runs again at it. It covers an SDL event pushed from another thread,
/// whose pusher has called the event watchers (which raise the level) and
/// not queued the event yet.
pub(crate) const PUMP_SETTLE: Duration = Duration::from_millis(1);

thread_local! {
  // The address of the `Shared` whose pump thread this is, 0 for none: how
  // `Wake::event_pushed` knows the pushing thread is the pump's. A const
  // cell with no destructor, so it can be read on any thread at any time.
  static PUMP_OF: Cell<usize> = const { Cell::new(0) };
}

// The state both halves hold.
struct Shared {
  // The `wake` level (see the module doc).
  wake: AtomicBool,
  // The `pump` level (see the module doc).
  pump: AtomicBool,
  // Whether the pump thread is inside the block now. Written by the pump
  // thread only, read by `event_pushed` on that thread.
  blocking: AtomicBool,
  // Whether SDL's own wait blocks the pump (the platform's choice,
  // `Wake::set_sdl_waits`): then no block of ours runs, and SDL wakes its
  // wait for an event pushed itself.
  sdl_waits: AtomicBool,
  // The block's signal half: what any thread reaches.
  signal: Signal,
}

impl Shared {
  fn levels_set(&self) -> bool {
    self.wake.load(Ordering::SeqCst) || self.pump.load(Ordering::SeqCst)
  }

  fn address(&self) -> usize {
    self as *const Shared as usize
  }

  fn on_pump_thread(&self) -> bool {
    PUMP_OF.try_with(|of| of.get() == self.address()).unwrap_or(false)
  }
}

/// The half of the pump's block any thread holds: it raises a level and
/// unblocks the wait. Send and Sync.
#[derive(Clone)]
pub(crate) struct Wake(Arc<Shared>);

impl Wake {
  /// Raise the `wake` level and unblock: the wait returns to its caller.
  pub(crate) fn wake(&self) {
    self.0.signal.raise(&self.0.wake);
  }

  /// Raise the `pump` level and unblock: the wait pumps SDL again, at once
  /// and once more at the end of the settle, and goes on.
  pub(crate) fn pump(&self) {
    self.0.signal.raise(&self.0.pump);
  }

  /// Whether the `wake` level is set now.
  #[cfg(feature = "window")]
  pub(crate) fn woken(&self) -> bool {
    self.0.wake.load(Ordering::SeqCst)
  }

  /// Whether SDL's own wait blocks the pump now (see `set_sdl_waits`).
  pub(crate) fn sdl_waits(&self) -> bool {
    self.0.sdl_waits.load(Ordering::SeqCst)
  }

  /// Record whether SDL's own wait blocks the pump from now on (through
  /// `SdlWaitGuard`, which the platform's `open_window` makes). While it
  /// does, `event_pushed` raises nothing: nobody reads the levels then.
  #[cfg_attr(not(any(feature = "window", test)), allow(dead_code))]
  pub(crate) fn set_sdl_waits(&self, sdl_waits: bool) {
    self.0.sdl_waits.store(sdl_waits, Ordering::SeqCst);
  }

  /// SDL pushed an event (the platform's event watch). Nothing while SDL's
  /// own wait blocks the pump, which wakes itself for the event. Otherwise,
  /// off the pump thread: `pump`. On the pump thread while the block runs (a
  /// callout of the run loop): unblock only, since the same thread queues
  /// the event, if SDL queues it at all, before the block returns. On the
  /// pump thread otherwise: nothing; the next pump finds the event. Takes no
  /// SDL lock and never blocks.
  pub(crate) fn event_pushed(&self) {
    if self.0.sdl_waits.load(Ordering::SeqCst) {
      return;
    }
    if !self.0.on_pump_thread() {
      self.pump();
    } else if self.0.blocking.load(Ordering::SeqCst) {
      self.0.signal.unblock();
    }
  }
}

/// SDL's own wait blocks the pump while this lives (`Wake::sdl_waits`):
/// the platform's `open_window` makes one for a window on a video driver
/// with a wait, and the window holds it, so the flag is clear again once
/// that window is gone.
#[cfg_attr(not(any(feature = "window", test)), allow(dead_code))]
pub(crate) struct SdlWaitGuard(Wake);

#[cfg_attr(not(any(feature = "window", test)), allow(dead_code))]
impl SdlWaitGuard {
  /// Set the flag, for the guard's life.
  pub(crate) fn new(wake: Wake) -> SdlWaitGuard {
    wake.set_sdl_waits(true);
    SdlWaitGuard(wake)
  }
}

impl Drop for SdlWaitGuard {
  // The flag off, then the `pump` level. A waker always sets its level
  // before it reads the flag (`Wake::wake`, under `Waker::wake`), so one
  // that read the flag as true just before the clear has set the `wake`
  // level too, and ore's next block finds it. A call queued through the
  // main-thread bridge (`Waker::pump_queued`) that read the flag as true
  // raised no level, but it was queued before that read, so the first pump
  // of ore's next wait runs it. An event whose push read the flag as true
  // (`event_pushed`) raised no level either, and SDL calls the event
  // watchers before it queues the event, so the event can land after the
  // first pump of the next wait has looked: the `pump` level raised here
  // starts that wait's settle, which pumps again, as `event_pushed` does
  // with the flag clear.
  fn drop(&mut self) {
    self.0.set_sdl_waits(false);
    self.0.pump();
  }
}

/// The half of the pump's block the pump thread holds; not Send, bound to
/// the thread that made it (on iOS, the run loop it blocks in is that
/// thread's).
pub(crate) struct Idle {
  shared: Arc<Shared>,
  // The block's blocking half, bound to this thread.
  block: Block,
  // The end of the settle, if one runs (see the module doc).
  settle_until: Cell<Option<Instant>>,
  _thread: PhantomData<*const ()>,
}

impl Idle {
  /// The block of this target: the run loop on iOS, parked elsewhere. An
  /// `Err` when the run loop source cannot be made.
  pub(crate) fn new() -> Result<Idle, String> {
    #[cfg(target_os = "ios")]
    let idle = Idle::run_loop();
    #[cfg(not(target_os = "ios"))]
    let idle = Ok(Idle::parked());
    idle
  }

  /// A parked block: a condition variable.
  #[cfg(not(target_os = "ios"))]
  pub(crate) fn parked() -> Idle {
    let parked = Arc::new(Parked::default());
    Idle::with(Block::Parked(parked.clone()), Signal::Parked(parked))
  }

  /// A run loop block on this thread's run loop (iOS; also built for the
  /// macOS unit tests).
  #[cfg(any(target_os = "ios", all(target_os = "macos", test)))]
  pub(crate) fn run_loop() -> Result<Idle, String> {
    let (block, signal) = run_loop::RunLoop::new()?;
    Ok(Idle::with(Block::RunLoop(block), Signal::RunLoop(signal)))
  }

  fn with(block: Block, signal: Signal) -> Idle {
    let shared = Arc::new(Shared {
      wake: AtomicBool::new(false),
      pump: AtomicBool::new(false),
      blocking: AtomicBool::new(false),
      sdl_waits: AtomicBool::new(false),
      signal,
    });
    let address = shared.address();
    let _ = PUMP_OF.try_with(|of| of.set(address));
    Idle { shared, block, settle_until: Cell::new(None), _thread: PhantomData }
  }

  /// A handle for any thread.
  pub(crate) fn wake_handle(&self) -> Wake {
    Wake(self.shared.clone())
  }

  /// Pump and block until `pump` reports an event, the `wake` level is set
  /// or `timeout` has passed; then clear the `wake` level. `pump` pumps SDL
  /// once and answers whether SDL has an event. A zero timeout runs one
  /// turn: one pump, no block.
  pub(crate) fn wait(&self, timeout: Duration, mut pump: impl FnMut() -> bool) {
    self.wait_with_block(timeout, &mut pump, |until| self.block(until));
  }

  /// `wait` with the block given: the loop itself, which the unit tests run
  /// with a block that returns early.
  pub(crate) fn wait_with_block(
    &self,
    timeout: Duration,
    pump: &mut impl FnMut() -> bool,
    mut block: impl FnMut(Option<Instant>),
  ) {
    // None: a timeout past what an instant can hold, so no deadline.
    let deadline = Instant::now().checked_add(timeout);
    loop {
      let now = Instant::now();
      // A settle that has passed ends here: this pump is the settle pump.
      if self.settle_until.get().is_some_and(|until| now >= until) {
        self.settle_until.set(None);
      }
      if self.shared.pump.swap(false, Ordering::SeqCst) {
        self.settle_until.set(now.checked_add(PUMP_SETTLE));
      }
      let has_events = pump();
      if has_events {
        self.settle_until.set(None);
      }
      if has_events || self.shared.wake.load(Ordering::SeqCst) {
        break;
      }
      if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        break;
      }
      let until = match (deadline, self.settle_until.get()) {
        (Some(deadline), Some(settle)) => Some(deadline.min(settle)),
        (deadline, settle) => deadline.or(settle),
      };
      block(until);
    }
    self.shared.wake.store(false, Ordering::SeqCst);
  }

  /// Block until `until` (None: no limit), an unblock or, on the run loop,
  /// a handled source; at once while a level is set.
  pub(crate) fn block(&self, until: Option<Instant>) {
    self.shared.blocking.store(true, Ordering::SeqCst);
    self.block.block(until, || self.shared.levels_set());
    self.shared.blocking.store(false, Ordering::SeqCst);
  }

  /// The end of the settle, if one runs.
  #[cfg(test)]
  pub(crate) fn settle_deadline(&self) -> Option<Instant> {
    self.settle_until.get()
  }
}

// The run loop's source and timer leave the loop with the blocking half
// (its drop).
impl Drop for Idle {
  fn drop(&mut self) {
    let address = self.shared.address();
    let _ = PUMP_OF.try_with(|of| {
      if of.get() == address {
        of.set(0);
      }
    });
  }
}

// The two ways to block, each in two halves made together (`Idle::parked`,
// `Idle::run_loop`); no trait, one enum per half. The signal half sits in
// the shared state and only unblocks; the blocking half is the pump
// thread's, in `Idle`.
enum Signal {
  #[cfg(not(target_os = "ios"))]
  Parked(Arc<Parked>),
  #[cfg(any(target_os = "ios", all(target_os = "macos", test)))]
  RunLoop(run_loop::Signal),
}

impl Signal {
  // Set `level`, then unblock.
  fn raise(&self, level: &AtomicBool) {
    match self {
      #[cfg(not(target_os = "ios"))]
      Signal::Parked(parked) => parked.raise(level),
      #[cfg(any(target_os = "ios", all(target_os = "macos", test)))]
      Signal::RunLoop(signal) => {
        level.store(true, Ordering::SeqCst);
        signal.unblock();
      }
    }
  }

  // Unblock with no level set.
  fn unblock(&self) {
    match self {
      #[cfg(not(target_os = "ios"))]
      Signal::Parked(parked) => parked.unblock(),
      #[cfg(any(target_os = "ios", all(target_os = "macos", test)))]
      Signal::RunLoop(signal) => signal.unblock(),
    }
  }
}

enum Block {
  #[cfg(not(target_os = "ios"))]
  Parked(Arc<Parked>),
  #[cfg(any(target_os = "ios", all(target_os = "macos", test)))]
  RunLoop(run_loop::RunLoop),
}

impl Block {
  fn block(&self, until: Option<Instant>, levels_set: impl Fn() -> bool) {
    match self {
      #[cfg(not(target_os = "ios"))]
      Block::Parked(parked) => parked.block(until, levels_set),
      #[cfg(any(target_os = "ios", all(target_os = "macos", test)))]
      Block::RunLoop(run_loop) => {
        if !levels_set() {
          run_loop.block(until);
        }
      }
    }
  }
}

// The parked block: every raise sets its level under the lock and notifies;
// the block checks the levels under the same lock before it waits, so a
// raise is seen either by the check or by the wait.
#[cfg(not(target_os = "ios"))]
#[derive(Default)]
struct Parked {
  lock: std::sync::Mutex<()>,
  unblocked: std::sync::Condvar,
}

#[cfg(not(target_os = "ios"))]
impl Parked {
  fn raise(&self, level: &AtomicBool) {
    let _held = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    level.store(true, Ordering::SeqCst);
    self.unblocked.notify_one();
  }

  fn unblock(&self) {
    let _held = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    self.unblocked.notify_one();
  }

  fn block(&self, until: Option<Instant>, levels_set: impl Fn() -> bool) {
    let held = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if levels_set() {
      return;
    }
    match until {
      None => drop(self.unblocked.wait(held).unwrap_or_else(std::sync::PoisonError::into_inner)),
      Some(until) => {
        let left = until.saturating_duration_since(Instant::now());
        if !left.is_zero() {
          drop(self.unblocked.wait_timeout(held, left).unwrap_or_else(std::sync::PoisonError::into_inner));
        }
      }
    }
  }
}

// The run loop block (iOS): the run loop of the thread that made it, a
// version 0 source on it in the common modes whose perform does nothing (a
// wake must end a block whatever mode SDL's pump last ran), and a run loop
// timer of ore's own, in the common modes too, parked far ahead. The
// unblock signals the source and wakes the loop; the block runs the loop
// in the default mode until a source was handled. A block with a deadline
// sets the timer's fire date to it, and the fire signals the source; the
// run itself has no limit. CoreFoundation bounds a run with a finite
// interval by a dispatch timer of its own on a global queue, made and
// cancelled once per run, which fires or is released on a workqueue
// thread; it makes none for an interval past its timer interval limit.
// The timer is in the common modes by a measurement: read back to back
// in the iOS simulator, a client with the timer in the default mode
// alone made about 7% more context switches at rest than one with it in
// the common modes (okf/notes/pump-wait-findings.md);
// the cause was not found. SDL's UIKit pump runs the same loop in the
// default mode, so it can perform a signal meant for the block: the
// levels, checked before every block, carry what the signal was for.
// Open by design: a callout inside the block that itself runs the loop,
// in the default mode or in another common mode (a nested run from a
// timer, an observer or a block; UIKit's tracking mode), can perform the
// source or take the timer's fire, and the block's run then has no bound
// of its own until another source is handled. Nothing in SDL or ore
// nests such a run, and the same has always held for a wake, whose
// levels are read only before the block. Two halves, each
// holding its own reference on the loop and the source: `Signal`, any
// thread's, which only unblocks, and `RunLoop`, the thread's own, which
// holds the timer, runs the loop and takes the source and the timer off
// it when dropped.
#[cfg(any(target_os = "ios", all(target_os = "macos", test)))]
mod run_loop {
  use std::ffi::c_void;
  use std::ptr::NonNull;
  use std::time::Instant;

  use objc2_core_foundation::{
    kCFRunLoopCommonModes, kCFRunLoopDefaultMode, CFAbsoluteTimeGetCurrent, CFRetained, CFRunLoop, CFRunLoopSource,
    CFRunLoopSourceContext, CFRunLoopTimer, CFRunLoopTimerContext, CFTimeInterval,
  };

  /// A run of the loop with no limit: CFRunLoopRunInMode runs without a
  /// limit, and makes no timeout timer, for any interval past its timer
  /// interval limit (about 16 years).
  const NO_LIMIT: CFTimeInterval = CFTimeInterval::MAX;

  /// How far ahead the timer is parked between the blocks it bounds, and
  /// its repeat interval: about three years, below CoreFoundation's limit
  /// for a timer's interval. The repeat keeps the timer valid after a fire
  /// (a timer that does not repeat is invalidated by its fire). A fire
  /// while parked is one early return of a block, which means "check
  /// again".
  const PARKED: CFTimeInterval = 1.0e8;

  /// The blocking half, on the thread whose run loop it is. Neither Send
  /// nor Sync: objc2-core-foundation marks none of `CFRunLoop`,
  /// `CFRunLoopSource` and `CFRunLoopTimer` thread safe, so none is a
  /// `CFRetained` of them.
  pub(super) struct RunLoop {
    run_loop: CFRetained<CFRunLoop>,
    source: CFRetained<CFRunLoopSource>,
    // The block's bound: parked far ahead, set to a block's deadline for
    // that block only.
    timer: CFRetained<CFRunLoopTimer>,
  }

  /// The signal half, for any thread: it signals the source and wakes the
  /// loop, nothing else.
  pub(super) struct Signal {
    run_loop: CFRetained<CFRunLoop>,
    source: CFRetained<CFRunLoopSource>,
  }

  // SAFETY: Apple's Threading Programming Guide, "Thread Safety and Run Loop
  // Objects": "The functions in Core Foundation are generally thread-safe
  // and can be called from any thread." This type reaches
  // CFRunLoopSourceSignal and CFRunLoopWakeUp (`unblock`) and nothing else,
  // the pair the page of CFRunLoopSourceSignal gives: "After signaling a
  // version 0 source, you need to call CFRunLoopWakeUp on one of the run
  // loops in which the source is registered to get the source handled
  // immediately." Its drop releases its two references (CFRelease), which
  // is thread safe too. Adding and removing the source, the timer and
  // running the loop are the blocking half's, which is not Send.
  unsafe impl Send for Signal {}
  // SAFETY: as for Send above.
  unsafe impl Sync for Signal {}

  // The source's perform: nothing; the levels carry what a signal is for.
  unsafe extern "C-unwind" fn perform(_info: *mut c_void) {}

  // The timer's fire, on the loop's thread inside a block: signal the
  // source, which the loop performs in its next pass, so the block's run
  // returns (a fire alone does not end it). A run can also return for
  // another source handled in the same pass, with ore's source signalled
  // and not yet performed (CoreFoundation's open source, not its
  // documentation, gives this order); the next run of the loop, ore's or
  // SDL's, then performs it and returns once, which costs one extra turn.
  // It sets no level: the wait reads its deadline again when the block
  // returns.
  unsafe extern "C-unwind" fn fire(_timer: *mut CFRunLoopTimer, info: *mut c_void) {
    // SAFETY: the timer's info is the source, on which the timer holds a
    // reference of its own (`retain_source`) until its release; null once
    // released, and then no fire comes.
    if let Some(source) = unsafe { info.cast::<CFRunLoopSource>().as_ref() } {
      source.signal();
    }
  }

  // The timer context's retain: each call takes one reference on the
  // context's info (the source), and CoreFoundation pairs every call with
  // one of `release_source` (at the timer's creation and invalidation, and
  // around each fire, as CoreFoundation's open source reads; its
  // documentation does not say). The reference taken at creation is the
  // timer's, so the source lives as long as the timer can fire.
  unsafe extern "C-unwind" fn retain_source(info: *const c_void) -> *const c_void {
    match NonNull::new(info.cast_mut().cast::<CFRunLoopSource>()) {
      // SAFETY: the info of the context `RunLoop::new` gives, a source that
      // its `CFRetained` keeps alive during that call.
      Some(source) => CFRetained::into_raw(unsafe { CFRetained::retain(source) }).as_ptr().cast_const().cast(),
      None => info,
    }
  }

  // The timer context's release: each call drops one reference that
  // `retain_source` took, and CoreFoundation pairs them (see there). After
  // the release that matches the creation, when the timer is invalidated
  // (the drop of `RunLoop`) or freed, no fire comes.
  unsafe extern "C-unwind" fn release_source(info: *const c_void) {
    if let Some(source) = NonNull::new(info.cast_mut().cast::<CFRunLoopSource>()) {
      // SAFETY: a reference `retain_source` took, which this call is
      // paired with.
      drop(unsafe { CFRetained::from_raw(source) });
    }
  }

  impl RunLoop {
    /// The two halves, with the source and the timer added to this
    /// thread's run loop.
    pub(super) fn new() -> Result<(RunLoop, Signal), String> {
      let run_loop = CFRunLoop::current().ok_or("the thread has no run loop")?;
      let mut context = CFRunLoopSourceContext {
        version: 0,
        info: std::ptr::null_mut(),
        retain: None,
        release: None,
        copyDescription: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: Some(perform),
      };
      // SAFETY: `context` is a valid version 0 context for the call (CF
      // copies it); its info is null and its only callback does nothing;
      // `None` is the default allocator.
      let source = unsafe { CFRunLoopSource::new(None, 0, &mut context) }.ok_or("the run loop source")?;
      let mut timer_context = CFRunLoopTimerContext {
        version: 0,
        info: CFRetained::as_ptr(&source).as_ptr().cast(),
        retain: Some(retain_source),
        release: Some(release_source),
        copyDescription: None,
      };
      // SAFETY: `timer_context` is a valid context for the call (CF copies
      // it and retains its info through `retain_source`); its info is the
      // source, alive here, and its callbacks touch only that source; `None`
      // is the default allocator.
      let timer = unsafe {
        CFRunLoopTimer::new(None, CFAbsoluteTimeGetCurrent() + PARKED, PARKED, 0, 0, Some(fire), &mut timer_context)
      }
      .ok_or("the run loop timer")?;
      // SAFETY: a constant of CoreFoundation, set before any code runs.
      let common = unsafe { kCFRunLoopCommonModes };
      // Both in the common modes (see the module comment).
      run_loop.add_source(Some(&*source), common);
      run_loop.add_timer(Some(&*timer), common);
      let signal = Signal { run_loop: run_loop.clone(), source: source.clone() };
      Ok((RunLoop { run_loop, source, timer }, signal))
    }

    // Run the loop in the default mode until a source was handled, the
    // timer's fire at `until` among them; every result means "check
    // again". A deadline already passed runs one pass that does not wait.
    pub(super) fn block(&self, until: Option<Instant>) {
      // SAFETY: a constant of CoreFoundation, set before any code runs.
      let default = unsafe { kCFRunLoopDefaultMode };
      let Some(until) = until else {
        let _ = CFRunLoop::run_in_mode(default, NO_LIMIT, true);
        return;
      };
      let left = until.saturating_duration_since(Instant::now());
      if left.is_zero() {
        let _ = CFRunLoop::run_in_mode(default, 0.0, true);
        return;
      }
      // The fire date is wall time because the API takes it. CoreFoundation
      // converts it to its monotonic clock when it is set (its open source
      // reads so; its documentation does not say), so only a step of the
      // wall clock between the read here and that conversion can move the
      // fire. That costs one early return (the wait above checks its own
      // monotonic deadline again) or a late one, until the next wake.
      self.timer.set_next_fire_date(CFAbsoluteTimeGetCurrent() + left.as_secs_f64());
      let _ = CFRunLoop::run_in_mode(default, NO_LIMIT, true);
      // Parked again: a block that returned before the fire leaves no timer
      // that would end a later block early.
      self.timer.set_next_fire_date(CFAbsoluteTimeGetCurrent() + PARKED);
    }
  }

  // Off the loop, on its own thread (the pump thread's drop of `Idle`).
  impl Drop for RunLoop {
    fn drop(&mut self) {
      // SAFETY: a constant of CoreFoundation, set before any code runs.
      let common = unsafe { kCFRunLoopCommonModes };
      self.run_loop.remove_source(Some(&*self.source), common);
      self.run_loop.remove_timer(Some(&*self.timer), common);
      // No fire after this, and the timer's reference on the source goes
      // (`release_source`).
      self.timer.invalidate();
    }
  }

  impl Signal {
    pub(super) fn unblock(&self) {
      self.source.signal();
      self.run_loop.wake_up();
    }
  }
}
