//! The platform: SDL, initialized on the host's main thread, with the
//! hints that must precede its subsystems, and the event pump. The host
//! (lattice) builds it before alloy or forge start anything, so the first
//! `SDL_Init` runs on the main thread. `Platform` is not `Send`: it and
//! everything opened from it stay on that thread. A windowless host builds
//! one and never opens a window; with the `window` feature, `open_window`
//! opens the one window a run has (`crate::window`).
//!
//! The pump is a plain function: `wait` blocks on SDL's queue until an
//! event, a wake (`Waker`, from any thread) or the timeout, and returns the
//! drained events translated and timestamped (`crate::event`). A windowless
//! host pumps with `wait_windowless`, which hands out only the window-free
//! events (`translate_app`). The lifecycle transitions that must not wait
//! for the queue come through `on_lifecycle`, synchronously on the pushing
//! thread. The gamepads (window part) open on first use (`gamepads`) and
//! are fed by the pump from then on.

#[cfg(feature = "window")]
mod keymap;
#[cfg(feature = "window")]
mod translate;
pub(crate) mod translate_app;
#[cfg(feature = "window")]
mod watch;

use std::ffi::c_void;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[cfg(feature = "window")]
use crate::gamepad::Gamepads;
use crate::lifecycle::{self, Lifecycle, SuspendHold, Transition};

/// How the platform starts.
pub struct PlatformConfig<'a> {
  /// The Wayland app id (X11 class) every window carries; SDL_APP_ID.
  pub app_id: &'a str,
  /// A headless run: no display and no sound (the offscreen video driver
  /// is asked for at open_window; the dummy audio driver is set here, and
  /// SDL_VIDEO_WAYLAND_SCALE_TO_DISPLAY so a hidden fallback window is 1:1).
  pub headless: bool,
}

/// The platform, initialized once on the host's main thread: SDL and the
/// hints that must precede its subsystems, and the event pump. !Send. A
/// windowless host builds one and never opens a window.
pub struct Platform {
  // Field order is drop order: the pads and the pump go before the event
  // subsystem handle, and SDL itself last.
  /// The polled platform facts (keyboard, power, refresh rate); made on
  /// the first `wait`, which is the first time the window is at hand.
  #[cfg(feature = "window")]
  watch: Option<watch::Watch>,
  /// The pointer-lock coordinate freeze, followed at every `wait`.
  #[cfg(feature = "window")]
  freeze: translate::PointerFreeze,
  /// None until the first `gamepads` call; then the table, or None for
  /// good where a subsystem was unavailable (the open is not retried).
  #[cfg(feature = "window")]
  gamepads: Option<Option<Gamepads>>,
  /// The one event pump SDL allows, which `wait` (or, in a windowless
  /// host, `wait_windowless`) blocks on.
  event_pump: sdl3::EventPump,
  /// Held so the event subsystem (and the wake's registered event type)
  /// stays up for the platform's life.
  _events: sdl3::EventSubsystem,
  /// Wakes a blocked `wait` from any thread (see `Waker`).
  waker: Waker,
  /// SDL's tick base, which its event timestamps count from.
  epoch: Instant,
  /// SDL itself, held for the platform's life; the window part opens the
  /// window and the gamepads from it.
  #[cfg_attr(not(feature = "window"), allow(dead_code))]
  sdl: sdl3::Sdl,
}

/// Payload-less user event a `Waker` pushes onto the SDL queue, so a
/// blocked `wait` returns immediately instead of at its timeout. It carries
/// nothing and translates to nothing: what it announces (a presented frame,
/// a touch sample) travels over the waker's caller's own channel, which the
/// woken loop drains.
struct Wake;

/// Whether `Wake` is registered with SDL in this process (see
/// `Platform::init`).
static WAKE_REGISTERED: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

/// Wakes the pump: pushes a payload-less event onto SDL's queue, so a
/// `wait` blocked on it returns at once instead of at its timeout. Any
/// thread. The waker carries nothing; whatever the wake is for (a
/// presented frame, a vsync, a touch sample) travels over the caller's own
/// channel, which the woken loop drains: send first, then wake.
#[derive(Clone)]
pub struct Waker(Arc<sdl3::event::EventSender>);

impl Waker {
  /// Wake the pump. A failed push (the event subsystem is gone) is
  /// ignored: nothing is waiting any more.
  pub fn wake(&self) {
    self.0.push_custom_event(Wake).ok();
  }
}

impl Platform {
  /// Set the startup hints and initialize SDL. Main thread only; one
  /// platform per process at a time (a later one after the earlier dropped
  /// is fine: a windowless run, then the GUI host). An
  /// SDL that does not start is an `Err`; the caller decides.
  pub fn init(config: PlatformConfig<'_>) -> Result<Platform, String> {
    // Must precede the video subsystem: SDL reads it when it creates a window.
    sdl3::hint::set("SDL_APP_ID", config.app_id);

    // Keep touch and mouse streams separate. Without this, SDL synthesizes
    // mouse events from touches (and vice versa) using SDL_TOUCH_MOUSEID
    // as `which`, which would arrive on the mouse arm of the event
    // translation and be misclassified as PointerType::Mouse with a
    // sentinel pointer_id.
    sdl3::hint::set("SDL_TOUCH_MOUSE_EVENTS", "0");
    sdl3::hint::set("SDL_MOUSE_TOUCH_EVENTS", "0");
    // Image cursors follow the display scale where SDL does that itself
    // (Windows; macOS and Wayland always do). Must precede any cursor creation.
    sdl3::hint::set("SDL_MOUSE_DPI_SCALE_CURSORS", "1");
    if config.headless {
      // For the headless fallback to a hidden window (window::open), force
      // 1:1 pixel mapping so the hidden window is exactly the requested
      // size in physical pixels regardless of display scale.
      sdl3::hint::set("SDL_VIDEO_WAYLAND_SCALE_TO_DISPLAY", "1");
      // No sound either: SDL's dummy audio driver takes the mix at the
      // device rate and drops it, so the mixer runs (positions advance,
      // playbacks end) on a box without a sound card, and a test run plays
      // nothing through the speakers of one that has. Read when the audio
      // subsystem is first initialized (crate::audio), so it is
      // set here, before SDL starts anything.
      sdl3::hint::set("SDL_AUDIO_DRIVER", "dummy");
    }

    let sdl = sdl3::init().map_err(|e| format!("SDL init: {e}"))?;
    // A new platform starts with no transition delivered (the dedupe).
    LAST_TRANSITION.store(0, Ordering::Release);
    // On Android, publish the JavaVM and the application context in
    // ndk-context so JNI-using deps (iroh's network monitoring via
    // flux:p2p) can reach the Android context. A no-op when it is published
    // already (the windowless entry, `android::publish_raw`, or an earlier
    // platform of the process).
    #[cfg(target_os = "android")]
    crate::android::init_context();

    let events = sdl.event().map_err(|e| format!("SDL event subsystem: {e}"))?;
    // The wake's event type, once per process: the sdl3 crate keeps a
    // type's id for the process and refuses a second registration, and SDL
    // never hands an id out twice (its user event counter survives
    // SDL_Quit), so a later platform of the same process (a windowless run,
    // then the GUI host) reuses the first one's.
    {
      let mut registered = WAKE_REGISTERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
      if !*registered {
        events.register_custom_event::<Wake>().map_err(|e| format!("SDL wake event: {e}"))?;
        *registered = true;
      }
    }
    let waker = Waker(Arc::new(events.event_sender()));
    // Android's finger samples arrive beside SDL's queue (see touch.rs); a
    // sample queued while the pump sleeps wakes it.
    #[cfg(target_os = "android")]
    crate::touch::set_waker(waker.clone());
    // Android's display density after a change of the display size arrives
    // the same way (see window/reported_scale.rs).
    #[cfg(all(target_os = "android", feature = "window"))]
    crate::window::set_reported_scale_waker(waker.clone());
    // Android's held redraws arrive the same way (see redraw.rs); set on
    // every platform, where nothing asks, so the loop needs no cfg.
    crate::redraw::set_waker(waker.clone());
    // A facility's availability change made while the pump sleeps wakes it
    // (see availability.rs).
    crate::availability::install_waker(waker.clone());
    // A permission's change made while the pump sleeps wakes it too (see
    // permission.rs).
    crate::permission::install_waker(waker.clone());
    let event_pump = sdl.event_pump().map_err(|e| format!("SDL event pump: {e}"))?;
    let epoch = crate::time::ticks_epoch();

    Ok(Platform {
      #[cfg(feature = "window")]
      watch: None,
      #[cfg(feature = "window")]
      freeze: translate::PointerFreeze::default(),
      #[cfg(feature = "window")]
      gamepads: None,
      event_pump,
      _events: events,
      waker,
      epoch,
      sdl,
    })
  }

  /// A waker onto this platform's pump, for any thread.
  pub fn waker(&self) -> Waker {
    self.waker.clone()
  }

  /// Call `f` on every lifecycle transition (see `Lifecycle`), synchronously
  /// on the thread pushing SDL's app event, before the pump sees it. The
  /// suspend hold is taken inside the platform callback, ahead of `f`, and
  /// ore's own lifecycle handling (the audio resume check) runs there too. `f`
  /// must be quick and must not call back into the pump. The watch lives
  /// for the process: it is never removed, and `f` is never dropped.
  ///
  /// This is the only path for the app lifecycle: SDL delivers its app
  /// events to event watchers only and never queues them (see `Lifecycle`).
  /// A transition repeated by the platform is dropped here, once.
  ///
  /// Through `SDL_AddEventWatch` directly: the sdl3 crate's `add_event_watch`
  /// removes its watch when the returned guard drops, which would have the
  /// platform hold a guard per call, and it rebuilds a crate `Event` for
  /// every event pushed on any thread, where this watch needs only the raw
  /// type.
  pub fn on_lifecycle(&self, f: impl Fn(Lifecycle) + Send + Sync + 'static) {
    let callback: Box<Box<dyn Fn(Lifecycle) + Send + Sync>> = Box::new(Box::new(f));
    let userdata = Box::into_raw(callback).cast::<c_void>();
    // SAFETY: `userdata` is a leaked Box that is never freed while the watch
    // is installed (the watch is never removed, so it lives for the
    // process), and `lifecycle_watch` reads it as exactly that type.
    let added = unsafe { sdl3::sys::events::SDL_AddEventWatch(Some(lifecycle_watch), userdata) };
    if !added {
      log::warn!("[ore] lifecycle watch not installed: {}", crate::sdl_error());
      // SAFETY: SDL refused the watch, so nothing else holds the pointer;
      // reclaimed once, as the Box it was made from.
      drop(unsafe { Box::from_raw(userdata.cast::<Box<dyn Fn(Lifecycle) + Send + Sync>>()) });
    }
  }

  /// The gamepads: SDL's gamepad and joystick subsystems open on the first
  /// call (pads already plugged in surface through the Added events SDL
  /// emits on subsystem init, so call this before the first `wait` that
  /// should see them), and the pump feeds the table from then on. None
  /// where SDL has no gamepad support on this platform (warned once, not
  /// retried). Gamepads start with the window part: on Android their init
  /// reads the controller database through the APK assets and aborts
  /// without an activity.
  #[cfg(feature = "window")]
  pub fn gamepads(&mut self) -> Option<&mut Gamepads> {
    let sdl = &self.sdl;
    self.gamepads.get_or_insert_with(|| Gamepads::new(sdl)).as_mut()
  }

  /// Open the run's window (see `crate::window::Display` for the kinds and
  /// the headless chain). Main thread only.
  #[cfg(feature = "window")]
  pub fn open_window(&self, config: crate::window::WindowConfig<'_>) -> Result<crate::window::Window, String> {
    crate::window::open(&self.sdl, config)
  }

  /// The pump without a window: wait on SDL's queue until an event, a wake
  /// or `timeout` (zero: no wait, only the drain), then drain it. Only the
  /// window-free events come out (`translate_app`: quit, the app's
  /// background and foreground transitions, a dropped link), at SDL's event
  /// time, then the queued availability and permission changes, stamped
  /// now; input, window and display events need a window and are dropped
  /// here. Main thread only. Runs queued main-thread callbacks as `wait`
  /// does (SDL runs them inside the wait).
  pub fn wait_windowless(&mut self, timeout: std::time::Duration) -> Vec<(crate::event::PlatformEvent, Instant)> {
    let first_event = if timeout.is_zero() { None } else { self.event_pump.wait_event_timeout_ms(wait_ms(timeout)) };
    let mut events = Vec::new();
    for sdl_event in first_event.into_iter().chain(self.event_pump.poll_iter()) {
      if let Some(e) = translate_app::translate(&sdl_event) {
        events.push((e, crate::time::event_instant(self.epoch, sdl_event.get_timestamp())));
      }
    }
    events.extend(translate_app::drain_facts(Instant::now()));
    events
  }

  /// The pump: wait on SDL's queue until an event, a wake or `timeout`
  /// (zero: no wait, only the drain), then drain it, each event translated
  /// and with the instant it happened. Main thread only. In order:
  ///
  /// 1. SDL's events as drained. A display mode change also re-queries the
  ///    refresh rate (a DisplayRefreshRate on change, stamped now); the
  ///    gamepads, once opened, see every event; the rest translate to at
  ///    most one event each, at SDL's event time. While the pointer is
  ///    locked, a mouse event carries the lock point (SDL does not freeze
  ///    x/y in relative mode; see the freeze in translate.rs), read from
  ///    the window's lock at the start of the call.
  /// 2. On Android, the touch side channel's samples, each at its own time.
  /// 3. The polled platform facts' transitions (screen keyboard, hardware
  ///    keyboard, power, the refresh rate safety net) and the queued
  ///    availability changes, stamped now.
  ///
  /// Behind the `window` feature because translation reads the window's
  /// scale, size and safe area live, per event; the window-free part of the
  /// translation (`translate_app`) is shared with `wait_windowless`.
  #[cfg(feature = "window")]
  pub fn wait(
    &mut self,
    timeout: std::time::Duration,
    window: &crate::window::Window,
  ) -> Vec<(crate::event::PlatformEvent, Instant)> {
    let watch = self.watch.get_or_insert_with(|| watch::Watch::new(window));
    self.freeze.follow(window.pointer_locked());
    let first_event = if timeout.is_zero() { None } else { self.event_pump.wait_event_timeout_ms(wait_ms(timeout)) };

    let mut events = Vec::new();
    for sdl_event in first_event.into_iter().chain(self.event_pump.poll_iter()) {
      if let sdl3::event::Event::Display { display_event, .. } = &sdl_event {
        use sdl3::event::DisplayEvent;
        if matches!(display_event, DisplayEvent::CurrentModeChanged | DisplayEvent::DesktopModeChanged) {
          if let Some(e) = watch.check_refresh(window) {
            events.push((e, Instant::now()));
          }
        }
      }
      if display_facts_may_change(&sdl_event) {
        events.extend(watch.check_display(window).into_iter().map(|e| (e, Instant::now())));
      }
      if let Some(Some(g)) = self.gamepads.as_mut() {
        g.handle_event(&sdl_event);
      }
      let at = crate::time::event_instant(self.epoch, sdl_event.get_timestamp());
      if let Some(mut e) = translate::translate(sdl_event, window) {
        self.freeze.apply(&mut e);
        events.push((e, at));
      }
    }
    // Android's finger samples arrive beside SDL's queue, each with its
    // own time (see touch.rs).
    #[cfg(target_os = "android")]
    for sample in crate::touch::drain() {
      events.push((translate::translate_touch(&sample, window), sample.at));
    }
    let now = Instant::now();
    events.extend(watch.poll(window).into_iter().map(|e| (e, now)));
    events
  }
}

// SDL waits in whole milliseconds; round up so a sub-millisecond remainder
// does not degrade into a spin on zero-length waits.
fn wait_ms(timeout: std::time::Duration) -> u32 {
  timeout.as_millis() as u32 + (!timeout.as_micros().is_multiple_of(1000)) as u32
}

// The last transition the lifecycle watch delivered (`lifecycle::dedupe`),
// reset by `Platform::init`.
static LAST_TRANSITION: AtomicU8 = AtomicU8::new(0);

// The lifecycle watch's SDL callback (see `Platform::on_lifecycle`): runs on
// whatever thread pushes an event, for every event pushed, so it matches the
// raw type and touches nothing else. A repeated transition is dropped
// (`lifecycle::dedupe`) before the hold is taken. Never unwinds into SDL: a
// panic in the caller's closure is caught and logged.
unsafe extern "C" fn lifecycle_watch(userdata: *mut c_void, event: *mut sdl3::sys::events::SDL_Event) -> bool {
  use sdl3::sys::events::{
    SDL_EVENT_DID_ENTER_BACKGROUND, SDL_EVENT_DID_ENTER_FOREGROUND, SDL_EVENT_TERMINATING,
    SDL_EVENT_WILL_ENTER_BACKGROUND,
  };
  // SAFETY: SDL passes the event it is pushing, valid for the call; every
  // variant of the union starts with the type word.
  let event_type = unsafe { (*event).r#type };
  let transition = if event_type == SDL_EVENT_WILL_ENTER_BACKGROUND.0 {
    Transition::WillBackground
  } else if event_type == SDL_EVENT_DID_ENTER_BACKGROUND.0 {
    Transition::DidBackground
  } else if event_type == SDL_EVENT_DID_ENTER_FOREGROUND.0 {
    Transition::DidForeground
  } else if event_type == SDL_EVENT_TERMINATING.0 {
    Transition::Terminating
  } else {
    return true;
  };
  if !lifecycle::dedupe(&LAST_TRANSITION, transition) {
    log::debug!("[ore] lifecycle: repeated {} dropped", transition.name());
    return true;
  }
  log::info!("[ore] lifecycle: {}", transition.name());
  let lifecycle = match transition {
    Transition::WillBackground => Lifecycle::WillBackground(SuspendHold::take()),
    Transition::DidBackground => {
      // The budget UIKit granted, readable now that the app is in the
      // background (observability only).
      #[cfg(target_os = "ios")]
      lifecycle::ios::log_background_budget();
      Lifecycle::DidBackground
    }
    Transition::DidForeground => Lifecycle::DidForeground,
    Transition::Terminating => Lifecycle::Terminating,
  };
  // SAFETY: `userdata` is the Box leaked in `on_lifecycle`, never freed
  // while the watch is installed, and only read here (the closure is Sync).
  let f = unsafe { &*userdata.cast::<Box<dyn Fn(Lifecycle) + Send + Sync>>() };
  // ore's own hooks first: the cancel of a playing haptic effect
  // (crate::haptics), the permission states read again on return to the
  // foreground (crate::permission) and the foreground fact of quiet
  // notifications (crate::notify).
  if std::panic::catch_unwind(AssertUnwindSafe(|| crate::haptics::on_lifecycle(&lifecycle))).is_err() {
    log::error!("[ore] the haptics lifecycle hook panicked");
  }
  if std::panic::catch_unwind(AssertUnwindSafe(|| crate::permission::on_lifecycle(&lifecycle))).is_err() {
    log::error!("[ore] the permission lifecycle hook panicked");
  }
  if std::panic::catch_unwind(AssertUnwindSafe(|| crate::notify::on_lifecycle(&lifecycle))).is_err() {
    log::error!("[ore] the notify lifecycle hook panicked");
  }
  if std::panic::catch_unwind(AssertUnwindSafe(|| f(lifecycle))).is_err() {
    log::error!("[ore] the lifecycle callback panicked");
  }
  // An event watch's answer is ignored by SDL; the event is kept.
  true
}

// The link in a drop payload, if it is one: a URI scheme per RFC 3986
// (a letter, then letters, digits, `+`, `-` or `.`, then `:`) at least two
// characters long, so a Windows drive path (`C:\...`) is not mistaken for a
// scheme. Paths (`/...`) and bare names have no scheme and return None.
pub(crate) fn link_from_drop(payload: &str) -> Option<String> {
  let colon = payload.find(':')?;
  let scheme = &payload[..colon];
  let mut chars = scheme.chars();
  let first_is_letter = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
  let rest_valid = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
  if scheme.len() >= 2 && first_is_letter && rest_valid {
    Some(payload.to_string())
  } else {
    None
  }
}

// The SDL events after which the display facts (the touch tuning, the
// density) may differ: the window on another display or at another scale,
// a display's scale or mode changed, a display added or removed (the Linux
// density reads the one display there is). The sdl3 crate has no variant
// for the window's display-scale event: it arrives as Unknown, recovered by
// raw type id, as in translate.rs. On Wayland that scale is the surface's
// preferred scale, which can change apart from the output's events.
#[cfg(feature = "window")]
fn display_facts_may_change(e: &sdl3::event::Event) -> bool {
  use sdl3::event::{DisplayEvent, Event, WindowEvent};
  match e {
    Event::Display { display_event, .. } => matches!(
      display_event,
      DisplayEvent::Added
        | DisplayEvent::Removed
        | DisplayEvent::CurrentModeChanged
        | DisplayEvent::DesktopModeChanged
        | DisplayEvent::ContentScaleChanged
    ),
    Event::Window { win_event: WindowEvent::DisplayChanged(_), .. } => true,
    Event::Unknown { type_, .. } => *type_ == sdl3::sys::events::SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED.0,
    _ => false,
  }
}
