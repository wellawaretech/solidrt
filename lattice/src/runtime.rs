use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use alloy::rendertree::{CoalescedMove, PlatformContext};
use alloy::resample::{Coalesced, SharedResampler};
use alloy::{AlloyEvent, InputState};
use flux::gui::input::InputEvent;
use flux::ExecHandle;

use crate::collections::{Activity, CollectionSchedule, Pressed};
use crate::paced_clock::{Advance, PacedClock};
use crate::policy::RuntimePolicies;

/// Dev-tool clock control, shared between the dev-server connection (any
/// thread) and the frame verb: a time scale (0 pauses frame delivery to JS)
/// and a pending single-step count consumed one per frame signal while
/// paused. Cheap to clone: both fields are `Arc`s. Defaults to scale 1 with
/// no steps, which leaves the frame path byte-for-byte on its normal route -
/// builds without a dev connection never see another value.
#[derive(Clone)]
pub struct ClockControl {
  // f64 bits.
  scale: Arc<AtomicU64>,
  steps: Arc<AtomicU64>,
}

// The writer half is only reachable from the dev connection (go builds); the
// runtime builds still construct and read the control.
#[cfg_attr(not(feature = "go"), allow(dead_code))]
impl ClockControl {
  pub fn new() -> Self {
    Self { scale: Arc::new(AtomicU64::new(1.0f64.to_bits())), steps: Arc::new(AtomicU64::new(0)) }
  }

  pub fn scale(&self) -> f64 {
    f64::from_bits(self.scale.load(Ordering::Relaxed))
  }

  /// Set the time scale; negative input is clamped to 0 (paused).
  pub fn set_scale(&self, scale: f64) {
    self.scale.store(scale.max(0.0).to_bits(), Ordering::Relaxed);
  }

  /// Queue `n` single-step frames, delivered while paused.
  pub fn add_steps(&self, n: u64) {
    self.steps.fetch_add(n, Ordering::Relaxed);
  }

  pub fn pending_steps(&self) -> u64 {
    self.steps.load(Ordering::Relaxed)
  }

  /// Consume one pending step; false when none are queued.
  fn take_step(&self) -> bool {
    self.steps.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok()
  }

  /// Back to normal time: scale 1, pending steps dropped. Applied on
  /// reload/stop so no app starts under a stale pause.
  pub fn reset(&self) {
    self.set_scale(1.0);
    self.steps.store(0, Ordering::Relaxed);
  }
}

/// The engine seam: the verbs the runner's event loop drives a UI runtime
/// with. Runner-owned bookkeeping (pointer positions, window facts, fps) has
/// already been applied when a verb is called; implementations only marshal
/// into their engine. Engine lifecycle (build, eval, reload) is deliberately
/// not part of the contract yet: its shape depends on how the engine's async
/// loop and a verb-driven loop reconcile (see REDESIGN.md), and freezing a
/// guess here would break the contract later.
pub trait UiRuntime {
  /// An alloy event arrived. Frame signals (FrameRendered / Tick) never come
  /// through here; they become `frame` calls. `raw_ms` is the wall reading
  /// at which the event happened (see `EventSender`).
  fn event(&mut self, event: &AlloyEvent, raw_ms: f64);
  /// A frame signal (present or idle tick): run the engine's per-frame work
  /// computing frame `next_frame`. `refreshes` is the display refreshes the
  /// signal covered, as alloy counted them.
  fn frame(&mut self, next_frame: u64, refreshes: u32, times: FrameTimes);
}

/// The instants of one frame signal (see alloy's FrameRendered):
/// `present_at` is when the frame is expected to reach the screen,
/// `reference` the instant its refreshes were counted from, which touch is
/// resampled against, and `grid` where the count places the signal, which
/// the input reading is placed against.
#[derive(Clone, Copy)]
pub struct FrameTimes {
  pub present_at: Instant,
  pub reference: Instant,
  pub grid: Instant,
}

/// An event on its way to the UI loop, with the wall reading (ms on the
/// paced clock's origin) at which it happened.
pub(crate) struct Arrived {
  pub event: AlloyEvent,
  pub raw_ms: f64,
}

/// `at` as a wall reading in ms on the paced clock's origin. Negative for
/// an instant before the origin.
pub(crate) fn raw_ms(wall_start: tokio::time::Instant, at: Instant) -> f64 {
  let origin = wall_start.into_std();
  match at.checked_duration_since(origin) {
    Some(since) => since.as_secs_f64() * 1000.0,
    None => -(origin.duration_since(at).as_secs_f64() * 1000.0),
  }
}

/// A move's coalesced positions, each with the `timeStamp` that `stamp` gives
/// its time.
fn stamped(coalesced: &[Coalesced], stamp: impl Fn(Instant) -> f64) -> Vec<CoalescedMove> {
  let with_stamp = |c: &Coalesced| CoalescedMove { x: c.x, y: c.y, dx: c.dx, dy: c.dy, time_stamp_ms: stamp(c.at) };
  coalesced.iter().map(with_stamp).collect()
}

/// The sending half of the UI loop's event channel. Every event travels
/// with the wall reading of when it happened, which is what an input
/// event's `timeStamp` is derived from: the loop shares its thread with the
/// engine, so an event waits behind whatever JS is running, and the time it
/// is taken out of the channel is not its time. An input event brings its
/// own (`send_at`: the platform's event time, a touch sample's time);
/// anything else happens when it is sent, on the sender's thread.
#[derive(Clone)]
pub(crate) struct EventSender {
  tx: tokio::sync::mpsc::UnboundedSender<Arrived>,
  wall_start: tokio::time::Instant,
}

impl EventSender {
  pub fn new(tx: tokio::sync::mpsc::UnboundedSender<Arrived>, wall_start: tokio::time::Instant) -> Self {
    Self { tx, wall_start }
  }

  /// Send an event that happens now. Err when the loop is gone.
  pub fn send(&self, event: AlloyEvent) -> Result<(), ()> {
    let raw_ms = self.wall_start.elapsed().as_secs_f64() * 1000.0;
    self.tx.send(Arrived { event, raw_ms }).map_err(|_| ())
  }

  /// Send an event that happened at `at`. Err when the loop is gone.
  pub fn send_at(&self, event: AlloyEvent, at: Instant) -> Result<(), ()> {
    self.tx.send(Arrived { event, raw_ms: raw_ms(self.wall_start, at) }).map_err(|_| ())
  }
}

/// Collapse two frame signals into the newer one carrying both refresh
/// counts. The event loop keeps only the newest signal of a batch (the
/// superseded ones are the catch-up frames a browser skips too), but the
/// display went through every refresh they counted, so the frame that does
/// run advances the app timeline by all of them. Whether the survivor is a
/// present or an idle Tick is the newer signal's own fact. Anything else
/// passed here is a caller bug and is returned unchanged.
pub(crate) fn coalesce_frame_signals(older: AlloyEvent, newer: AlloyEvent) -> AlloyEvent {
  let carried = match older {
    AlloyEvent::FrameRendered { refreshes, .. } | AlloyEvent::Tick { refreshes, .. } => refreshes,
    _ => 0,
  };
  match newer {
    AlloyEvent::FrameRendered { frame, fps, refreshes, present_at, reference, grid } => {
      AlloyEvent::FrameRendered { frame, fps, refreshes: refreshes + carried, present_at, reference, grid }
    }
    AlloyEvent::Tick { frame, fps, refreshes, present_at, reference, grid } => {
      AlloyEvent::Tick { frame, fps, refreshes: refreshes + carried, present_at, reference, grid }
    }
    other => other,
  }
}

/// Drives a flux (QuickJS) engine: events are marshalled onto the JS thread
/// via the engine's ExecHandle. The handle cell is shared with the reload
/// loop, which swaps in each new engine's handle; while no engine is live
/// (startup, mid-reload) both verbs drop their input - it was aimed at an
/// engine that does not exist.
pub struct FluxRuntime {
  exec: Rc<RefCell<Option<ExecHandle>>>,
  // Virtual present counter the stepped clock derives time from,
  // published by frame(). Unused in run mode.
  stepped_frame: Arc<AtomicU64>,
  // Run-mode pacing for the animation timestamps (see paced_clock). None in
  // a stepped run, which uses the deterministic frame/fps clock.
  paced: Option<PacedClock>,
  // Dev-tool pause/step/scale state; permanently scale 1 outside a dev
  // session (and on a stepped run, which has no dev connection).
  clock_control: ClockControl,
  // Wall origin for the paced clock's correction target. tokio's Instant so
  // tokio's test clock can drive it.
  wall_start: tokio::time::Instant,
  // The frame timeline flux's native consumers read. Here it is the input
  // time on a stepped run, which has one clock for everything (frame / fps).
  timeline: flux::Timeline,
  platform: Arc<PlatformContext>,
  // Sampling handle onto the resampler its producers feed (the alloy pump
  // for real input, the dev connection for synthetic input; see alloy's
  // resample.rs for the resampling and the producer-side rule): a
  // producer's moves never arrive as events. frame() drains one resampled
  // move per pointer per frame signal and follows the batch with the
  // "pointerFrame" terminator. The one move that arrives as an event is
  // the resampler's flush ahead of an up. Idle Ticks keep frame
  // signals coming at refresh cadence, so a buffered move is never more
  // than one period from dispatch even when nothing is painting - hover
  // needs no arrival path anymore. Frame pacing also bounds a device
  // delivering moves faster than the engine drains them (a 1000Hz gaming
  // mouse) to one hit test and JS dispatch per pointer per frame, instead
  // of letting its backlog starve frame signals and replay stale positions.
  // Down/up/wheel dispatch on arrival: they are rare, ordering-sensitive,
  // and (for wheel) carry deltas that must not be dropped. A buffered move
  // consequently dispatches after a later-arriving wheel; wheel deliveries
  // are self-contained (own hit test, own coordinates), so nothing observes
  // the order.
  resampler: SharedResampler,
  // Device-fact bookkeeping (the per-frame hover refresh reads last pointer
  // positions): moves surface only as frame()'s samples now, so their
  // positions are recorded there; downs/ups keep updating it from the batch
  // loop on arrival.
  input_state: Arc<InputState>,
  // JS-thread cost of the two per-frame closures (move dispatch, frame
  // work), logged 1/s while input flows. The max column separates a steady
  // dispatch cost from spikes (GC pauses): either can blow the one-period
  // pipeline deadline and slip a frame (see alloy vsync pacing).
  timing: Arc<Mutex<JsTiming>>,
  // The runtime policies in force: the frame verb reads when to collect the
  // app's garbage (collections.rs), with the schedule and what is held down.
  policies: Arc<Mutex<RuntimePolicies>>,
  collections: Arc<Mutex<CollectionSchedule>>,
  pressed: Pressed,
}

#[derive(Default)]
struct JsTiming {
  since: Option<std::time::Instant>,
  moves: u32,
  move_ms: f32,
  move_max: f32,
  frames: u32,
  frame_ms: f32,
  frame_max: f32,
}

impl JsTiming {
  fn record_move(&mut self, ms: f32) {
    self.moves += 1;
    self.move_ms += ms;
    self.move_max = self.move_max.max(ms);
    self.maybe_log();
  }

  fn record_frame(&mut self, ms: f32) {
    self.frames += 1;
    self.frame_ms += ms;
    self.frame_max = self.frame_max.max(ms);
    self.maybe_log();
  }

  fn maybe_log(&mut self) {
    let since = self.since.get_or_insert_with(std::time::Instant::now);
    if since.elapsed().as_secs_f32() < 1.0 {
      return;
    }
    // Idle Ticks keep frame closures running at the refresh cadence, so only
    // input activity makes a second worth reporting.
    if self.moves > 0 {
      log::debug!(
        "[lattice] js: {} moves avg {:.1}ms max {:.1}ms, {} frames avg {:.1}ms max {:.1}ms",
        self.moves,
        self.move_ms / self.moves as f32,
        self.move_max,
        self.frames,
        self.frame_ms / self.frames.max(1) as f32,
        self.frame_max
      );
    }
    *self = JsTiming::default();
  }
}

impl FluxRuntime {
  pub fn new(
    exec: Rc<RefCell<Option<ExecHandle>>>,
    stepped_frame: Arc<AtomicU64>,
    paced: Option<PacedClock>,
    clock_control: ClockControl,
    // Raw wall origin for the paced clock: the frame verb feeds ticks from
    // it, and the embedder samples it for the schedule-time timer reading
    // (see lib.rs), so both sides of the timer timeline share one origin.
    wall_start: tokio::time::Instant,
    timeline: flux::Timeline,
    platform: Arc<PlatformContext>,
    resampler: SharedResampler,
    input_state: Arc<InputState>,
    policies: Arc<Mutex<RuntimePolicies>>,
  ) -> Self {
    Self {
      exec,
      stepped_frame,
      paced,
      clock_control,
      wall_start,
      timeline,
      platform,
      resampler,
      input_state,
      timing: Arc::new(Mutex::new(JsTiming::default())),
      policies,
      collections: Arc::new(Mutex::new(CollectionSchedule::default())),
      pressed: Pressed::default(),
    }
  }
}

impl FluxRuntime {
  // The `timeStamp` of an input event that happened at the wall reading
  // `raw_ms` (see the input reading in paced_clock.rs): its own time in run
  // mode, the frame's time when stepped, where no wall time passes between
  // frames.
  fn stamp(&self, raw_ms: f64) -> f64 {
    match &self.paced {
      Some(pc) => pc.input_at_ms(raw_ms),
      None => self.timeline.now_ms(),
    }
  }
}

impl FluxRuntime {
  // The same for an instant.
  fn stamp_at(&self, at: Instant) -> f64 {
    self.stamp(raw_ms(self.wall_start, at))
  }
}

impl UiRuntime for FluxRuntime {
  fn event(&mut self, event: &AlloyEvent, raw_ms: f64) {
    // The pacing clock's refresh rate is this runtime's own bookkeeping (its
    // tick runs inside frame()), tracked whether or not an engine is live.
    if let AlloyEvent::DisplayRefreshRate { hz } = event {
      if let Some(pc) = &self.paced {
        pc.set_hz(*hz);
      }
    }
    self.pressed.note(event);
    let exec = self.exec.borrow();
    let Some(eh) = exec.as_ref() else {
      return;
    };
    // flux marshals the engine-agnostic window / keyboard / device events
    // (including the sticky window facts) directly; pointer events remain
    // because their dispatch is hit-testing, not pure marshalling.
    // Stamped with when the event happened, not with when this loop or the
    // engine got to it.
    let stamp = self.stamp(raw_ms);
    if flux::gui::events::forward(eh, event, stamp) {
      // The window's size has reached the engine: a stepped host waits on
      // it (queued behind the forward, so the size is there when it runs).
      #[cfg(any(feature = "go", feature = "test"))]
      if let AlloyEvent::Resize { size, display_scale, .. } = event {
        let window = (size.width as u32, size.height as u32, *display_scale);
        eh.exec(move |ctx| crate::stepped::window_ready(&ctx, window));
      }
      // The engine's own restore ran in the forward; the runner's overlay
      // state follows it, ahead of the frame the restore requested.
      if matches!(event, AlloyEvent::ContextRestored { .. }) {
        eh.exec(|ctx| crate::plugins::draw::gpu_reset(&ctx));
      }
      return;
    }
    match event {
      // Downs, ups and wheels dispatch on arrival (hit test against the last
      // computed layout, like Flutter): no frame is needed to deliver them.
      // Handlers that mutate state request the next frame through their ffi
      // calls. A producer's moves never arrive here: they are consumed into
      // the resampler at emission, and frame() dispatches one position per
      // pointer per frame signal (see `resampler`).
      AlloyEvent::PointerDown { pointer_id, pointer_type, button, x, y, modifiers } => {
        // The producer re-seeded the resampler history at the contact (a
        // buffered pre-down move collapsed into the down); here the down
        // just dispatches on arrival as always.
        dispatch(
          eh,
          InputEvent::PointerDown {
            pointer_id: *pointer_id,
            pointer_type: *pointer_type,
            button: *button,
            x: *x,
            y: *y,
            modifiers: *modifiers,
          },
          stamp,
        )
      }
      AlloyEvent::PointerUp { pointer_id, pointer_type, button, x, y, modifiers } => {
        // The producer ended the pointer's history, and what no frame had
        // dispatched of it arrived as a move ahead of this up (below); the
        // up carries the final position.
        dispatch(
          eh,
          InputEvent::PointerUp {
            pointer_id: *pointer_id,
            pointer_type: *pointer_type,
            button: *button,
            x: *x,
            y: *y,
            modifiers: *modifiers,
          },
          stamp,
        )
      }
      // A cancel ends the pointer like an up, with nothing flushed ahead of
      // it: its history went with it at the producer.
      AlloyEvent::PointerCancel { pointer_id, pointer_type, x, y, modifiers } => dispatch(
        eh,
        InputEvent::PointerCancel {
          pointer_id: *pointer_id,
          pointer_type: *pointer_type,
          x: *x,
          y: *y,
          modifiers: *modifiers,
        },
        stamp,
      ),
      // The resampler's flush ahead of an up: the pointer's last position
      // and its time, which the lift is read against. A batch of one, so
      // it gets its terminator like a frame's moves.
      AlloyEvent::PointerMove { pointer_id, pointer_type, x, y, rel, modifiers, coalesced } => {
        let (dx, dy) = rel.unwrap_or((0.0, 0.0));
        let event = InputEvent::PointerMove {
          pointer_id: *pointer_id,
          pointer_type: *pointer_type,
          x: *x,
          y: *y,
          dx,
          dy,
          modifiers: *modifiers,
          coalesced: stamped(coalesced, |at| self.stamp_at(at)),
        };
        eh.exec(move |ctx| {
          flux::gui::input::dispatch(&ctx, event, stamp, false);
          flux::gui::input::frame_end(&ctx, stamp);
        });
      }
      AlloyEvent::Wheel { pointer_id, pointer_type, x, y, delta_x, delta_y, modifiers } => dispatch(
        eh,
        InputEvent::Wheel {
          pointer_id: *pointer_id,
          pointer_type: *pointer_type,
          x: *x,
          y: *y,
          delta_x: *delta_x,
          delta_y: *delta_y,
          modifiers: *modifiers,
        },
        stamp,
      ),
      _ => {}
    }
  }

  /// Run the per-frame JS work for one frame signal (FrameRendered or idle
  /// Tick): publish the frame index, advance the paced clock, dispatch the
  /// sampled moves, then drive flux's frame protocol (`frame::advance`, then
  /// `frame::deliver` unless the clock is paused).
  /// `next_frame` is the present index the frame being computed would get.
  fn frame(&mut self, next_frame: u64, refreshes: u32, times: FrameTimes) {
    let FrameTimes { present_at, reference, grid } = times;
    let exec = self.exec.borrow();
    let Some(eh) = exec.as_ref() else {
      return;
    };
    // The histories are the current engine's: the engine swap restarted
    // them before this engine existed (ui_thread's engine build).
    // Sampled at frame-signal time: the alloy loop feeds the vsync's input
    // into the resampler before emitting the signal, so this frame's touch
    // samples are already in the history. Touch is resampled against the
    // signal's reference instant; a stepped run has no such instant and takes
    // each pointer's newest sample.
    let resample_frame =
      self.paced.as_ref().map(|pc| (reference, std::time::Duration::from_secs_f64(pc.period_ms() / 1000.0)));
    let moves = self.resampler.sample(resample_frame);
    // Pointer-fact bookkeeping from the sampled positions (raw moves never
    // leave their producers); the per-frame hover refresh reads these.
    for m in &moves {
      self.input_state.set_pointer_pos((m.pointer_type, m.pointer_id), m.x, m.y);
      self.input_state.set_modifiers(m.modifiers);
    }
    let stepped_frame = self.stepped_frame.clone();
    let paced = self.paced.clone();
    // The presentation model's period; None on a stepped run, which has no
    // presentation model.
    let paced_period_ms = self.paced.as_ref().map(|p| p.period_ms());
    // The refresh period a frame's cost is judged against (frame history):
    // the presentation model's in run mode, the stepped rate when stepped.
    let judge_period_ms =
      paced_period_ms.map(|p| p as f32).unwrap_or_else(|| 1000.0 / self.platform.fps().max(1) as f32);
    let clock_control = self.clock_control.clone();
    let wall_start = self.wall_start;
    let platform = self.platform.clone();
    let timing = self.timing.clone();
    let idle_exec = eh.clone();
    let policies = self.policies.clone();
    let collections = self.collections.clone();
    let pressed = self.pressed.any();
    eh.exec(move |ctx| {
      // Publish the present being computed before reading the clock, so in
      // a stepped run the clock reports this frame's virtual time.
      stepped_frame.store(next_frame, Ordering::Relaxed);
      // Dev-tool clock control: at scale 0 frame delivery to JS is gated (a
      // true pause: onFrame, rAF and the reactive flush all hang off the
      // render event), except that each queued step lets exactly one frame
      // through at one full period. Everything above and below this gate -
      // touch dispatch, cameras, capture settling, the draw path - keeps
      // running, so the compositor and the capture tools stay alive while
      // app time stands still.
      let scale = clock_control.scale();
      let deliver = scale != 0.0 || clock_control.take_step();
      // rAF and the render event march on the frame timeline (which
      // flux::Timeline also reports): the paced clock in run mode, advancing
      // by the display refreshes alloy counted for this signal, the
      // frame-derived virtual clock when stepped. The virtual timers march on
      // the paced clock's wall-anchored timer reading instead - same
      // pause/step/scale policy, deadlines wall-accurate whatever the frames
      // do (see paced_clock). Input events are stamped with its input
      // reading. When stepped all three are the deterministic frame clock.
      // performance.now() is on NONE of them - that stays real elapsed time.
      // Render event carries seconds; JS scales to ms. The clock ticks ahead
      // of the moves below, so their stamps are placed against this
      // frame's grid instant.
      let (ts, timer_ts, input_ts) = match &paced {
        Some(pc) => {
          let raw = wall_start.elapsed().as_secs_f64() * 1000.0;
          let advance = if !deliver {
            Advance::Paused
          } else if scale == 0.0 {
            Advance::Step
          } else {
            Advance::Run(scale)
          };
          pc.tick(raw, raw_ms(wall_start, grid), refreshes, advance);
          (pc.now_ms(), pc.timer_now_ms(), pc.input_frame_ms())
        }
        None => {
          let t = flux::timeline_now_ms(&ctx);
          (t, t, t)
        }
      };
      // Resampled moves run ahead of the frame work so the frame consumes
      // the state they dirty; timed as moves, not frame cost. Each is
      // stamped with the time of the position it carries (the frame's time
      // when stepped), and the batch's terminator with the latest of them.
      let has_moves = !moves.is_empty();
      let mut batch_ts = f64::NEG_INFINITY;
      for m in moves {
        let start = std::time::Instant::now();
        let stamp = |at: Instant| match &paced {
          Some(pc) => pc.input_at_ms(raw_ms(wall_start, at)),
          None => input_ts,
        };
        let move_ts = stamp(m.at);
        batch_ts = batch_ts.max(move_ts);
        flux::gui::input::dispatch(
          &ctx,
          InputEvent::PointerMove {
            pointer_id: m.pointer_id,
            pointer_type: m.pointer_type,
            x: m.x,
            y: m.y,
            dx: m.dx,
            dy: m.dy,
            modifiers: m.modifiers,
            coalesced: stamped(&m.coalesced, stamp),
          },
          move_ts,
          m.predicted,
        );
        timing.lock().expect("js timing lock poisoned").record_move(start.elapsed().as_secs_f32() * 1000.0);
      }
      if has_moves {
        // The batch terminator: all of this frame's moves have dispatched,
        // so recognizers measure now. It
        // fires even if every move was interest-gated away (harmless), and
        // ahead of the deliver gate below so a paused clock still pairs
        // moves with their terminator.
        flux::gui::input::frame_end(&ctx, batch_ts);
      }
      let start = std::time::Instant::now();
      // Stamp the frame for draw() on every path, the paused one included
      // (its demand gate latches video against the same deadline); the JS
      // start instant is added below, on delivery.
      crate::frame::RENDER_FRAME.with(|c| {
        c.set(crate::frame::RenderFrame {
          start: None,
          frame: next_frame,
          period_ms: judge_period_ms,
          present_at,
          input_ms: input_ts,
        })
      });
      // The pre-delivery half of flux's frame protocol: both animation
      // clocks stamped with this frame's app time (so property writes during
      // the flush start their tracks at ts, the draw path's advance reads the
      // same stamp, and pause/scale/step semantics ride in with it), the clip
      // players advanced ahead of the frame's JS, the devices ticked. It
      // latches the frame request for what changed content.
      flux::gui::frame::advance(&ctx, ts);
      if !deliver {
        // Paused: skip rAF and the render event so app time stops, but run
        // the draw path directly - its demand gate decides whether anything
        // needs painting (a queued snapshot capture, a camera frame, a
        // timer-driven tree change), and skips for free otherwise.
        crate::plugins::draw::render_now(&ctx);
        return;
      }
      if scale == 0.0 {
        // A stepped frame must present even when the app requests nothing,
        // so the step is visible to a following snapshot.
        platform.request_frame();
      }
      // The start instant measures the frame's JS (timers, rAF, onFrame +
      // flush) without any timing call crossing into JS (see
      // frame::RenderFrame).
      crate::frame::RENDER_FRAME.with(|c| {
        let stamped = c.get();
        c.set(crate::frame::RenderFrame { start: Some(std::time::Instant::now()), ..stamped })
      });
      // The delivery half: timers on the timer reading (one task-queue turn
      // per frame, see flux virtual time), then rAF and the render event on
      // ts, so the frame consumes the state the callbacks dirtied.
      flux::gui::frame::deliver(&ctx, next_frame, ts, timer_ts);
      // No render handler drew the frame (nothing mounted yet, so no window
      // listens for "render"; draw() consumes the start stamp): run the
      // draw path directly, as the paused path does, so its demand gate
      // consumes the frame's request. Left set, an app with no window would
      // demand frames forever and never come to rest.
      if crate::frame::RENDER_FRAME.with(|c| c.get().start.is_some()) {
        crate::plugins::draw::render_now(&ctx);
      }
      timing.lock().expect("js timing lock poisoned").record_frame(start.elapsed().as_secs_f32() * 1000.0);
      // A frame a test asked for has run: its promise settles.
      #[cfg(feature = "test")]
      crate::plugins::test::frame_done(&ctx);
      // And whoever waits for the next frame to have run (a settle, the
      // render host) looks again.
      #[cfg(any(feature = "go", feature = "test"))]
      crate::settle::frame_ran(&ctx);
      // The frame is on its way: the moment a collection costs the least.
      let app = Activity {
        busy: pressed || flux::gui::frame::demanded(&ctx),
        grown: flux::heap::grown(&ctx),
        live: paced.is_some(),
      };
      let policy = policies.lock().expect("runtime policies lock poisoned").garbage_collection();
      let due =
        collections.lock().expect("collection schedule lock poisoned").due(std::time::Instant::now(), app, policy);
      if let Some(cause) = due {
        flux::heap::collect(&ctx, cause);
      }
      // The idle period after the frame, in an exec of its own so the
      // frame's microtask checkpoint runs first: until the present deadline
      // in run mode (the next signal comes with the present), the full
      // budget when stepped (nothing is due until the host steps). Only
      // queued when an idle callback waits.
      if flux::idle_due(&ctx) {
        let until = paced.as_ref().map(|_| present_at);
        idle_exec.exec(move |ctx| flux::gui::frame::idle(&ctx, until));
      }
    });
  }
}

// Queue a pointer event for hit-test dispatch on the JS thread (see
// flux::gui::input::dispatch).
fn dispatch(eh: &ExecHandle, event: InputEvent, time_stamp_ms: f64) {
  eh.exec(move |ctx| flux::gui::input::dispatch(&ctx, event, time_stamp_ms, false));
}
