//! Transport, shared by every player: the clock that maps content time to
//! system time, the audio clock's correction of it, the command channel a
//! player is driven through, the state it publishes back, the policy for
//! releasing a frame against that clock, and the contract of the audio sink
//! a caller provides, and the contract of the frame sink a texture player's
//! decoded pictures go to. Engine-free and sink-agnostic: the plane player
//! feeds the due time to `releaseOutputBufferAtTime`, and the texture player
//! pushes the frame with it to the compositor's latch, both from the one
//! worker in worker.rs (okf/done/video-texture-off-frame-loop.md). Building
//! the anchor inside one player would have the other duplicate it, which is
//! why it lives here.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use super::StreamError;

// How long before its release time a frame is handed to the surface when
// the display's grid is unknown: a fallback (ExoPlayer's 50 ms), see
// RELEASE_LEAD_PERIODS for the rule.
pub const RELEASE_LEAD_NS: i64 = 50_000_000;
// The release lead when the vsync grid is known, in refresh periods. One is
// enough and nothing is gained by more: the compositor's arrival deadline
// for a target vsync is one period minus its own phase offset before that
// vsync (0.94 of a period on the devices measured), so a hand-over one
// period ahead clears it. Handing over earlier is harmless rather than
// better - a transaction whose desired time has not come is queued and
// re-examined at every following compositor wake - which is why 50 ms and
// one period measure the same (okf/notes/android-video-plane-compositing.md).
pub const RELEASE_LEAD_PERIODS: i64 = 1;
// A frame later than this is dropped rather than shown: decode fell behind
// and skipping is how it catches up. One and a half 50 Hz periods.
pub const DROP_LATE_NS: i64 = 30_000_000;
// A frame later than THIS re-anchors the clock instead: the source or the
// decoder stalled (a rebuffer, a slow seek), and playing the backlog as a
// burst of drops would skip content. Continuing from here is what the eye
// wants after a stall.
pub const STALL_REANCHOR_NS: i64 = 250_000_000;
// How far before its vsync a snapped release time lands, in percent of the
// refresh period. The compositor latches a buffer whose desired present
// time is at or before the vsync it composes for, so a time just past a
// vsync slips a whole period; pulling it most of a period back keeps it
// on the intended vsync whatever the phase offsets are (ExoPlayer's 80%).
pub const VSYNC_OFFSET_PERCENT: i64 = 80;
// How far the audio clock may lead or trail the anchor before the anchor
// moves to it. Above the sink position's granularity (a device buffer,
// ~20 ms), below what lip sync notices (audio 45 ms early or 125 ms late).
pub const AUDIO_SYNC_THRESHOLD_US: i64 = 40_000;
// The audio clock error is averaged over about this many frames before it
// is judged, so the sink position's sawtooth (it advances a device buffer
// at a time) never looks like drift.
pub const AUDIO_SYNC_SMOOTHING: i64 = 8;
// The most one correction moves the anchor: half the stall threshold, so a
// frame made late by the move is dropped (the picture catches up to the
// sound through drops) and never mistaken for a stall, which would
// re-anchor behind the sound and start over. A larger lead is closed in
// several moves, one per frame.
pub const AUDIO_SYNC_MAX_SHIFT_US: i64 = STALL_REANCHOR_NS / 2000;
// The buffering thresholds of a file (or an on-demand stream), a source
// that delivers in bursts: see `Thresholds::FILE`.
//
// Buffering starts when the reader's lead over the head falls below this:
// the source is not keeping up, and stopping here (with a little still to
// show) beats stopping on an empty queue. Above the sink's low water plus
// the release lead, so the picture never starves before the rule fires.
pub const STREAM_LOW_WATER_US: i64 = 500_000;
// Buffering ends once the lead has grown back to this: enough that a
// source delivering in bursts does not start and stop every few frames.
pub const STREAM_RESUME_BUFFER_US: i64 = 2_000_000;
// Buffering also starts when the audio queue is empty and the sink holds
// less than this: the sound is about to underrun, which would freeze the
// audio clock (an underrun is padded with silence the sink does not count).
pub const SINK_LOW_WATER_US: i64 = 100_000;
// The buffering thresholds of a live source, one paced by its sender (a
// frame per interval, a stall a real stall): see `Thresholds::live`.
//
// The least a live player plays behind the newest frame, and what a
// `latency` under it is raised to: about five frames at 30 fps, which
// covers one frame of arrival swing (the lead is measured per frame), the
// release lead, and the jitter a Wi-Fi hop adds. The header carries no
// frame rate, so the floor is in time: a source at a low frame rate asks
// for a larger latency.
pub const LIVE_MIN_LATENCY_US: i64 = 150_000;
// Buffering starts, on a live source, when the lead (or the sink's hold)
// falls below this: the release lead, under which the next frame is
// already due. The floor minus this is the hysteresis a live lead must not
// swing across between frames.
pub const LIVE_LOW_WATER_US: i64 = RELEASE_LEAD_NS / 1000;

/// What the buffering rule judges a supply against, one set per playback
/// policy: a file or an on-demand stream, delivered in bursts, holds a
/// deep buffer; a live source, paced by its sender, holds the few frames
/// the latency asks for, since a buffer never grows past what the sender
/// has made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
  /// Buffering starts when the reader's lead falls under this.
  pub low_water_us: i64,
  /// Buffering also starts when the audio queue is empty and the sink
  /// holds less than this.
  pub sink_low_water_us: i64,
  /// Buffering ends once the lead has grown back to this.
  pub resume_us: i64,
}

impl Thresholds {
  /// A file or an on-demand stream.
  pub const FILE: Thresholds = Thresholds {
    low_water_us: STREAM_LOW_WATER_US,
    sink_low_water_us: SINK_LOW_WATER_US,
    resume_us: STREAM_RESUME_BUFFER_US,
  };

  /// A live source played `latency_us` behind its newest frame (at or
  /// above `LIVE_MIN_LATENCY_US`): the latency is the resume buffer, and
  /// the sink's low water is the lead's, since on a live source the sink
  /// holds about the whole lead.
  pub fn live(latency_us: i64) -> Thresholds {
    Thresholds { low_water_us: LIVE_LOW_WATER_US, sink_low_water_us: LIVE_LOW_WATER_US, resume_us: latency_us }
  }
}

/// The system clock frames are scheduled on: CLOCK_MONOTONIC in nanoseconds
/// on unix (Android's `System.nanoTime`, which
/// `releaseOutputBufferAtTime` takes), a process-relative monotonic reading
/// elsewhere (only the differences matter off Android).
pub fn monotonic_ns() -> i64 {
  #[cfg(unix)]
  {
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    ts.tv_sec as i64 * 1_000_000_000 + ts.tv_nsec as i64
  }
  #[cfg(not(unix))]
  {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as i64
  }
}

/// The clock frames are scheduled on, injected at open: the plane's is
/// `monotonic_ns` (what Android's `releaseOutputBufferAtTime` takes), the
/// texture player's is the compositor's own reading, so the due times the
/// worker pushes and the deadlines the compositor's latch compares them
/// against are one clock by construction. `stepped` marks a clock that
/// advances only when its consumer steps it (headless playback): the worker
/// never sleeps against it, never lets audio correct it, and pushes every
/// frame as soon as it is decoded.
pub struct Clock {
  /// The reading frames are scheduled on, in nanoseconds.
  pub now_ns: Box<dyn Fn() -> i64 + Send>,
  /// The clock advances only when its consumer steps it (headless playback).
  pub stepped: bool,
}

impl Clock {
  /// The system clock (`monotonic_ns`), free-running.
  pub fn monotonic() -> Clock {
    Clock { now_ns: Box::new(monotonic_ns), stepped: false }
  }

  pub fn now(&self) -> i64 {
    (self.now_ns)()
  }
}

/// What a caller asks of a player. The worker owning the decoder drains
/// these between frames; `Close` (also sent by dropping the controls) ends
/// the worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
  Play,
  Pause,
  /// Seek to a content time in microseconds.
  Seek(i64),
  Close,
}

/// State a player publishes for its caller to read on any thread: written
/// by the worker as things happen, read without a round trip.
#[derive(Default)]
pub struct Shared {
  position_us: AtomicI64,
  playing: AtomicBool,
  finished: AtomicBool,
  buffering: AtomicBool,
  closed: AtomicBool,
  // The worker has released everything it owned (the codec, the surface,
  // the sink handle) and returned: what a successor that needs the
  // platform's one plane waits for.
  exited: AtomicBool,
  error: Mutex<Option<StreamError>>,
  // Wakes the async watchers (`failed`, `exited`) when the error is set, the
  // player closes or the worker exits.
  changed: tokio::sync::Notify,
}

impl Shared {
  /// Presentation time of the last frame released, in microseconds.
  pub fn position_us(&self) -> i64 {
    self.position_us.load(Ordering::Relaxed)
  }
  pub fn set_position_us(&self, pts_us: i64) {
    self.position_us.store(pts_us, Ordering::Relaxed);
  }
  pub fn playing(&self) -> bool {
    self.playing.load(Ordering::Relaxed)
  }
  pub fn set_playing(&self, playing: bool) {
    self.playing.store(playing, Ordering::Relaxed);
  }
  /// Whether the stream's last frame has been released (a seek clears it).
  pub fn finished(&self) -> bool {
    self.finished.load(Ordering::Relaxed)
  }
  pub fn set_finished(&self, finished: bool) {
    self.finished.store(finished, Ordering::Relaxed);
  }
  /// Playback is held for the source to catch up (see `Buffering`).
  pub fn buffering(&self) -> bool {
    self.buffering.load(Ordering::Relaxed)
  }
  pub fn set_buffering(&self, buffering: bool) {
    self.buffering.store(buffering, Ordering::Relaxed);
  }
  /// The failure that stopped playback, if one did. Sticky: a later seek
  /// may play on, the record stays.
  pub fn error(&self) -> Option<StreamError> {
    self.error.lock().unwrap_or_else(PoisonError::into_inner).clone()
  }
  pub fn set_error(&self, error: StreamError) {
    *self.error.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
    self.changed.notify_waiters();
  }
  pub fn set_closed(&self) {
    self.closed.store(true, Ordering::Relaxed);
    self.changed.notify_waiters();
  }
  /// Whether the worker has returned, everything it owned released.
  pub fn has_exited(&self) -> bool {
    self.exited.load(Ordering::Acquire)
  }
  /// The worker's last act, whatever the exit.
  pub fn set_exited(&self) {
    self.exited.store(true, Ordering::Release);
    self.changed.notify_waiters();
  }
  /// Resolves with the failure once one is set, or with None once the
  /// player closes without one. For the caller's one async watcher.
  pub async fn failed(&self) -> Option<StreamError> {
    loop {
      // Registered before the check, so a change between the check and the
      // await still wakes it (tokio's `notify_waiters` contract).
      let changed = self.changed.notified();
      if let Some(error) = self.error() {
        return Some(error);
      }
      if self.closed.load(Ordering::Relaxed) {
        return None;
      }
      changed.await;
    }
  }
  /// Resolves once the worker has exited (see `set_exited`).
  pub async fn exited(&self) {
    loop {
      let changed = self.changed.notified();
      if self.has_exited() {
        return;
      }
      changed.await;
    }
  }
}

/// The caller's end of a player: commands in, published state out.
pub struct Controls {
  tx: Sender<Command>,
  shared: Arc<Shared>,
}

impl Controls {
  /// A fresh command channel and state pair; the worker takes the receiver
  /// and a clone of the state.
  pub fn new() -> (Controls, Receiver<Command>, Arc<Shared>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let shared = Arc::new(Shared::default());
    (Controls { tx, shared: shared.clone() }, rx, shared)
  }

  pub fn play(&self) {
    self.send(Command::Play);
  }

  pub fn pause(&self) {
    self.send(Command::Pause);
  }

  pub fn seek(&self, target_us: i64) {
    self.send(Command::Seek(target_us));
  }

  pub fn close(&self) {
    self.shared.set_closed();
    self.send(Command::Close);
  }

  pub fn playing(&self) -> bool {
    self.shared.playing()
  }

  pub fn buffering(&self) -> bool {
    self.shared.buffering()
  }

  pub fn error(&self) -> Option<StreamError> {
    self.shared.error()
  }

  /// The published state itself, for a watcher that outlives a borrow.
  pub fn shared(&self) -> Arc<Shared> {
    self.shared.clone()
  }

  pub fn position_us(&self) -> i64 {
    self.shared.position_us()
  }

  pub fn finished(&self) -> bool {
    self.shared.finished()
  }

  // A worker that already exited has dropped the receiver; a late command
  // is then a no-op, not an error.
  fn send(&self, cmd: Command) {
    self.tx.send(cmd).ok();
  }
}

/// The content-to-system clock: one anchor pair `(system ns, content us)`
/// set by the first frame after a reset, so a stream starts wherever it
/// starts (never assumed at zero). Reset on play, resume, seek and stall.
#[derive(Debug, Default)]
pub struct Anchor {
  origin: Option<(i64, i64)>,
}

impl Anchor {
  pub fn new() -> Anchor {
    Anchor { origin: None }
  }

  /// Forget the anchor: the next frame is due immediately and anchors the
  /// clock.
  pub fn reset(&mut self) {
    self.origin = None;
  }

  pub fn anchored(&self) -> bool {
    self.origin.is_some()
  }

  /// Anchor so that content time `content_us` is at `now_ns`: what the
  /// first frame after play, a seek or buffering does with the audio
  /// clock's position once the sink consumes, so the picture starts in
  /// step with the sound instead of anchoring on its own first frame and
  /// getting corrected later.
  pub fn set(&mut self, now_ns: i64, content_us: i64) {
    self.origin = Some((now_ns, content_us));
  }

  /// The system time a frame at `pts_us` is due, anchoring on it (at
  /// `now_ns`) when nothing is anchored yet.
  pub fn due_ns(&mut self, pts_us: i64, now_ns: i64) -> i64 {
    let (origin_ns, origin_pts_us) = *self.origin.get_or_insert((now_ns, pts_us));
    origin_ns + (pts_us - origin_pts_us) * 1000
  }

  /// The content time the anchor puts at `now_ns`; None until anchored.
  pub fn content_at(&self, now_ns: i64) -> Option<i64> {
    let (origin_ns, origin_pts_us) = self.origin?;
    Some(origin_pts_us + (now_ns - origin_ns) / 1000)
  }

  /// Move the anchor so content time at any instant reads `delta_us`
  /// later: what the audio clock's correction applies when the sound has
  /// run ahead of (positive) or behind the picture.
  pub fn shift(&mut self, delta_us: i64) {
    if let Some((_, origin_pts_us)) = self.origin.as_mut() {
      *origin_pts_us += delta_us;
    }
  }
}

/// The audio clock's hold on the anchor: the audio track plays at its
/// sink's rate and the anchor at the system clock's, and the two drift by
/// tens of ppm plus whatever offset play or seek started them with. Each
/// released frame reports the audio clock's lead over the anchor; the lead
/// is smoothed, and once it exceeds the threshold the anchor is moved by
/// it, once. Audio never selects frames: with release times snapped to the
/// vsync grid, a slow slope would land as the same one-period step, only
/// later, so a step at the threshold is the whole visible cost, and a rare
/// one. Pure, so it is testable apart from any sink.
#[derive(Debug, Default)]
pub struct AudioSync {
  lead_ema_us: Option<i64>,
}

impl AudioSync {
  pub fn new() -> AudioSync {
    AudioSync { lead_ema_us: None }
  }

  /// Forget the smoothed lead (with the anchor: play, seek, stall).
  pub fn reset(&mut self) {
    self.lead_ema_us = None;
  }

  /// Observe the audio clock's lead over the anchor at one frame. Some
  /// when the anchor should shift by that much (the caller applies it and
  /// the smoothing restarts; a lead beyond the cap is closed over several
  /// frames).
  pub fn observe(&mut self, lead_us: i64) -> Option<i64> {
    let ema = match self.lead_ema_us {
      Some(ema) => ema + (lead_us - ema) / AUDIO_SYNC_SMOOTHING,
      None => lead_us,
    };
    if ema.abs() > AUDIO_SYNC_THRESHOLD_US {
      self.lead_ema_us = None;
      Some(ema.clamp(-AUDIO_SYNC_MAX_SHIFT_US, AUDIO_SYNC_MAX_SHIFT_US))
    } else {
      self.lead_ema_us = Some(ema);
      None
    }
  }
}

/// What the reader has on hand, as buffering judges it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Supply {
  /// The newest demuxed pts minus the player's head.
  pub lead_us: i64,
  /// The stream has been read to its end.
  pub ended: bool,
  /// The reader stopped on a failure.
  pub failed: bool,
  /// The reader's byte cap binds: no more is coming until the player
  /// consumes.
  pub capped: bool,
  /// The audio side, when the stream plays audio.
  pub audio: Option<AudioSupply>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AudioSupply {
  /// Packets queued for the audio decoder.
  pub queued_packets: usize,
  /// Decoded audio the sink holds ahead of the device.
  pub sink_us: i64,
}

/// The buffering state, keyed on something observable: the reader's lead
/// and the sink's queue (a hardware decoder cannot report that it is
/// drained, so nothing waits for that). Entered while playing when the
/// lead falls under the low water, or the audio queue is empty with the
/// sink about to underrun (both short of the resume buffer, so the two
/// rules never disagree); left once the lead is back at the resume
/// buffer, or when nothing more is coming: the end, a failure, the byte
/// cap. A paused player is not buffering. Pure, like AudioSync.
#[derive(Debug)]
pub struct Buffering {
  active: bool,
  // The policy's thresholds: a file's, or a live reader's (see
  // reader::Live).
  thresholds: Thresholds,
}

impl Buffering {
  pub fn new(thresholds: Thresholds) -> Buffering {
    Buffering { active: false, thresholds }
  }

  pub fn active(&self) -> bool {
    self.active
  }

  /// Judge the supply: Some(true) when buffering starts now, Some(false)
  /// when it ends, None when nothing changes.
  pub fn update(&mut self, playing: bool, supply: &Supply) -> Option<bool> {
    let settled = supply.ended || supply.failed || supply.capped;
    let Thresholds { low_water_us, sink_low_water_us, resume_us } = self.thresholds;
    if self.active {
      if !playing || settled || supply.lead_us >= resume_us {
        self.active = false;
        return Some(false);
      }
      return None;
    }
    if !playing || settled {
      return None;
    }
    let audio_starving = supply.audio.is_some_and(|a| a.queued_packets == 0 && a.sink_us < sink_low_water_us);
    let short = supply.lead_us < low_water_us || (audio_starving && supply.lead_us < resume_us);
    if short {
      self.active = true;
      return Some(true);
    }
    None
  }
}

/// A PCM sink a caller provides for a player's audio: interleaved f32 at
/// the track's rate and channel count, consumed at the sink's own pace.
/// The player pushes ahead up to a lookahead and reads the consumed
/// position back as its audio clock. Implemented by the host (a PCM sink
/// of `audio::mixer`, through flux) and handed to the player, which uses
/// it from its worker thread; the implementation must therefore be safe to
/// drive from that thread while the caller owns the device.
pub trait AudioSink: Send {
  /// Queue samples (a whole number of frames) after what is queued.
  fn push(&mut self, samples: &[f32]) -> Result<(), String>;
  /// Whether the sink was closed by its owner: a push it refuses then ends
  /// the audio as expected, not as a failure.
  fn closed(&self) -> bool {
    false
  }
  /// Microseconds queued and not yet consumed.
  fn queued_us(&self) -> i64;
  /// Microseconds consumed since the sink was created (a cleared queue
  /// counts as consumed).
  fn position_us(&self) -> i64;
  /// Paused, the queue holds and the position freezes.
  fn set_paused(&mut self, paused: bool);
  /// Drop everything queued.
  fn clear(&mut self);
  /// Nothing more will be pushed until a `clear`: the track ended. The sink
  /// plays out what it holds and then sits silent, not starved.
  fn end(&mut self) {}
}

/// Where a texture presenter's decoded frames go: the compositor that will
/// show them. Implemented by the platform (alloy's YUV latch, through the
/// flux adapter) and driven from the worker thread. `push` never blocks
/// against a live compositor: the sink keeps a bounded queue ordered by
/// due time and evicts what can no longer be shown. Against a stepped clock
/// it blocks instead, since evicting would drop frames the capture has not
/// taken yet (the `Clock` doc).
pub trait FrameSink: Send {
  /// Queue `frame` to be shown at `due_ns` on the worker's clock.
  fn push(&mut self, frame: super::YuvFrame, due_ns: i64);
  /// The pts of the frame the compositor last showed: what `currentTime()`
  /// reports for a texture player (the frame on screen, not the frame last
  /// handed over).
  fn shown_pts_us(&self) -> Option<i64>;
  /// Playback stopped or started: the sink holds or releases the
  /// compositor's standing frame demand.
  fn set_playing(&mut self, playing: bool);
  /// The compositor's refresh period, None when it has none (playback).
  fn period_ns(&self) -> Option<i64>;
  /// The stream ended: nothing more will be pushed until a seek.
  fn end(&mut self);
  /// Forget everything queued (a seek): the frames in flight belong to the
  /// old position, and a re-anchored one would otherwise show behind them.
  fn flush(&mut self);
}

/// The display's vsync grid, for snapping release times onto it: the
/// refresh period and a sampler returning the latest vsync time observed on
/// the release clock (the plane's owner samples the platform's frame
/// callback while a plane is attached). Fresh samples keep the
/// extrapolation to a couple of periods, so a rounded period does not
/// drift; None from the sampler means no vsync seen yet, and release times
/// go through unsnapped.
pub struct VsyncGrid {
  pub period_ns: i64,
  pub sample_ns: Box<dyn Fn() -> Option<i64> + Send>,
}

impl VsyncGrid {
  /// How long before its release time a frame is handed to the surface on
  /// this grid.
  pub fn lead_ns(&self) -> i64 {
    self.period_ns * RELEASE_LEAD_PERIODS
  }

  /// The release time for a frame due at `due_ns`: its closest vsync,
  /// minus the offset.
  pub fn snap(&self, due_ns: i64) -> i64 {
    match (self.sample_ns)() {
      Some(vsync_ns) if self.period_ns > 0 => snap_to_vsync(due_ns, vsync_ns, self.period_ns),
      _ => due_ns,
    }
  }
}

/// `due_ns` moved to the vsync closest to it on the grid through
/// `vsync_ns` with spacing `period_ns`, minus `VSYNC_OFFSET_PERCENT` of a
/// period.
pub fn snap_to_vsync(due_ns: i64, vsync_ns: i64, period_ns: i64) -> i64 {
  let periods = (due_ns - vsync_ns).div_euclid(period_ns);
  let before = vsync_ns + periods * period_ns;
  let after = before + period_ns;
  let closest = if after - due_ns < due_ns - before { after } else { before };
  closest - period_ns * VSYNC_OFFSET_PERCENT / 100
}

/// What to do with a frame, given how early (positive) or late (negative)
/// its due time is in nanoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
  /// Sleep this long, then release at the due time.
  Wait(i64),
  /// Release at the due time now (it is within the lead, or a little late).
  AtTime,
  /// Late enough to drop: decode is behind, skip to catch up.
  Drop,
  /// So late the clock must have stalled: re-anchor on this frame and show
  /// it now.
  Reanchor,
}

/// The release policy (ExoPlayer's shape, one threshold each), with the
/// lead the caller settled on (`lead_ns()` of a grid, else `RELEASE_LEAD_NS`).
pub fn classify(early_ns: i64, lead_ns: i64) -> Release {
  if early_ns > lead_ns {
    Release::Wait(early_ns - lead_ns)
  } else if early_ns >= -DROP_LATE_NS {
    Release::AtTime
  } else if early_ns >= -STALL_REANCHOR_NS {
    Release::Drop
  } else {
    Release::Reanchor
  }
}
