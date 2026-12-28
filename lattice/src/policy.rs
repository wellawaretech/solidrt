use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use alloy::rendertree::PlatformContext;
use alloy::{AlloyCommand, CadenceHold, FramePacing, FramePlacement};

use crate::cadence::CadencePolicy;

// The runtime policies lattice owns (okf/design/frame-timing.md, "facts in
// alloy, policy in lattice"): behaviours the runtime picks for the app from
// a device fact or a constant, which the app may override and read back.
// Each is layered (the runtime's default, the app's choice, the environment
// override); lattice applies the value in force where it acts (alloy for
// the frame pacing, the cadence hold and the frame threads' placement, the
// platform for the snapshot raster budget, collections.rs for the garbage
// collection), and the sol:app module (plugins/app.rs) is the write path
// and emits the read path, the sticky `runtimePolicies` event. Core's
// `runtimePolicies` record adds the JS-side members (the touch tuning, the
// text rendering source).

/// The time a frame may spend on snapshot rasters made for density alone
/// (a snapshot boundary whose raster passed the motion bound, came to rest
/// at a new scale, or re-renders for rest) before alloy defers the rest to
/// the next frames, the most stretched first, composited stretched until
/// then (`PlatformContext::set_snapshot_raster_budget`): a quarter of a
/// 60 Hz frame. It tunes the frame that crosses the motion bound or comes to
/// rest: one snapshot raster takes about a millisecond (a tile of rects) to
/// tens (a tile of text) on the JS thread, so a larger budget makes that
/// frame longer, and a smaller one keeps more snapshots stretched for more
/// frames. The runtime's default; the app's `setSnapshotRasterBudget` goes
/// over it.
pub const SNAPSHOT_RASTER_BUDGET: Duration = Duration::from_millis(4);

/// Who chose a runtime policy's value in force.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PolicySource {
  /// The runtime's default: a constant, or one chosen from a device fact.
  Runtime,
  /// The app's setter.
  App,
  /// A `SOLIDRT_*` measurement override.
  Env,
}

impl PolicySource {
  /// The word the `runtimePolicies` event and core use.
  pub fn name(self) -> &'static str {
    match self {
      PolicySource::Runtime => "runtime",
      PolicySource::App => "app",
      PolicySource::Env => "env",
    }
  }
}

/// What a layer write changed about the policy in force: the value, and who
/// holds it. The owner applies the value on `value`, and the
/// `runtimePolicies` event goes out on either.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Changed {
  pub value: bool,
  pub source: bool,
}

impl Changed {
  /// Whether the value in force or its source changed.
  pub fn any(self) -> bool {
    self.value || self.source
  }
}

impl std::ops::BitOr for Changed {
  type Output = Changed;

  fn bitor(self, other: Changed) -> Changed {
    Changed { value: self.value || other.value, source: self.source || other.source }
  }
}

/// A runtime policy in three layers: the runtime's default (a constant, or
/// one chosen from a device fact), the app's choice over it, the
/// environment override over both. `effective()` is the env override, else
/// the app's choice, else the default. Every write answers what it changed
/// about the policy in force, so the owner applies only real changes.
pub struct Layered<T: Copy + PartialEq> {
  default: T,
  app: Option<T>,
  env: Option<T>,
}

impl<T: Copy + PartialEq> Layered<T> {
  pub fn new(default: T) -> Self {
    Layered { default, app: None, env: None }
  }

  /// The value in force.
  pub fn effective(&self) -> T {
    self.env.or(self.app).unwrap_or(self.default)
  }

  /// Who chose the value in force.
  pub fn source(&self) -> PolicySource {
    if self.env.is_some() {
      PolicySource::Env
    } else if self.app.is_some() {
      PolicySource::App
    } else {
      PolicySource::Runtime
    }
  }

  /// The environment override, if set.
  pub fn env(&self) -> Option<T> {
    self.env
  }

  /// The runtime's default. Re-set on every fact change, so only a change
  /// of what is in force counts.
  pub fn set_default(&mut self, value: T) -> Changed {
    self.write(|layers| layers.default = value)
  }

  /// The app's choice; None hands it back to the default.
  pub fn set_app(&mut self, value: Option<T>) -> Changed {
    self.write(|layers| layers.app = value)
  }

  /// The measurement override, for the process's whole life.
  pub fn set_env(&mut self, value: T) -> Changed {
    self.write(|layers| layers.env = Some(value))
  }

  /// A new engine: the previous app's choice was its own.
  pub fn clear_app(&mut self) -> Changed {
    self.set_app(None)
  }

  fn write(&mut self, change: impl FnOnce(&mut Self)) -> Changed {
    let (value, source) = (self.effective(), self.source());
    change(self);
    Changed { value: self.effective() != value, source: self.source() != source }
  }
}

/// `SOLIDRT_FRAME_PACING` (`vsyncLocked` or `swapPaced`): the measurement
/// override of the frame-pacing policy, over the default and the app's
/// choice, for probes and censuses. Read once, at the UI thread's start,
/// beside `cadence::env_override`; anything else warns and is ignored.
pub fn frame_pacing_env_override() -> Option<FramePacing> {
  let v = std::env::var("SOLIDRT_FRAME_PACING").ok()?;
  let mode = parse_frame_pacing(v.trim());
  if mode.is_none() {
    log::warn!("[sol] SOLIDRT_FRAME_PACING={v}: expected vsyncLocked or swapPaced; ignored");
  }
  mode
}

/// A frame-pacing mode by its JS name (`setFramePacing`, and
/// `frame_pacing_env_override` after a trim); None for anything else.
pub fn parse_frame_pacing(text: &str) -> Option<FramePacing> {
  match text {
    "vsyncLocked" => Some(FramePacing::VsyncLocked),
    "swapPaced" => Some(FramePacing::SwapPaced),
    _ => None,
  }
}

/// The frame-pacing default from the touch fact (okf/design/frame-timing.md
/// D4): touch devices get the latency-first vsync phase-lock
/// (finger-to-glass drag latency), everything else (TV remotes, keyboards,
/// pointers) the fluency-first swap pacing - a saturated buffer queue
/// presents metronomically where the vsync release chain's jitter drops
/// latches (okf/done/frame-pacing-fluency.md).
pub fn default_frame_pacing(touch: bool) -> FramePacing {
  if touch {
    FramePacing::VsyncLocked
  } else {
    FramePacing::SwapPaced
  }
}

/// What the app needs of the device: speed, or a long battery life. The names
/// of the web's `powerPreference`, which there chooses a GPU adapter; here it
/// chooses where the frame threads run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerPreference {
  /// The frame threads stay on the fast cores: a burst of work is done
  /// within its frame.
  HighPerformance,
  /// The OS places them, by their average load: mostly on the slow cores.
  LowPower,
}

/// The runtime's default, on every device: an app is smooth without a word
/// from its author, and one that runs a light animation for hours asks for
/// `LowPower`.
pub const DEFAULT_POWER_PREFERENCE: PowerPreference = PowerPreference::HighPerformance;

impl PowerPreference {
  /// The JS name (`setPowerPreference`, the `runtimePolicies` event).
  pub fn name(self) -> &'static str {
    match self {
      PowerPreference::HighPerformance => "high-performance",
      PowerPreference::LowPower => "low-power",
    }
  }

  /// A preference by its JS name; None for anything else.
  pub fn parse(text: &str) -> Option<Self> {
    [PowerPreference::HighPerformance, PowerPreference::LowPower].into_iter().find(|p| p.name() == text)
  }

  fn placement(self) -> FramePlacement {
    match self {
      PowerPreference::HighPerformance => FramePlacement::FastCores,
      PowerPreference::LowPower => FramePlacement::Os,
    }
  }
}

/// `SOLIDRT_POWER_PREFERENCE` (`high-performance` or `low-power`): the
/// measurement override of the power preference, over the default and the
/// app's choice. Read once, beside `frame_pacing_env_override`; anything
/// else warns and is ignored.
pub fn power_preference_env_override() -> Option<PowerPreference> {
  let v = std::env::var("SOLIDRT_POWER_PREFERENCE").ok()?;
  let preference = PowerPreference::parse(v.trim());
  if preference.is_none() {
    log::warn!("[sol] SOLIDRT_POWER_PREFERENCE={v}: expected high-performance or low-power; ignored");
  }
  preference
}

/// When the runtime collects the app's garbage (collections.rs).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GarbageCollection {
  /// Collect when the app is at rest and its heap has grown.
  pub at_rest: bool,
  /// Bytes the heap may grow after a collection before one runs between two
  /// frames; None is no bound.
  pub headroom: Option<usize>,
}

impl GarbageCollection {
  /// The headroom as flux takes it (`heap::set_headroom`).
  pub fn headroom_bytes(self) -> usize {
    self.headroom.unwrap_or(usize::MAX)
  }
}

/// The runtime's default. The headroom tunes the pause of an app that never
/// rests: a larger one makes it rarer and longer, and the heap larger. On an
/// SM-T500 tablet a fling of a long list leaves 1.7 MB of garbage, and 32 MB
/// of it take about 170 ms to collect
/// (okf/done/garbage-collection-pauses-a-fling.md).
pub const DEFAULT_GARBAGE_COLLECTION: GarbageCollection =
  GarbageCollection { at_rest: true, headroom: Some(32 * 1024 * 1024) };

/// The values in force of the native policies and who chose each: what
/// the `runtimePolicies` event carries.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PolicySnapshot {
  pub frame_pacing: (FramePacing, PolicySource),
  pub cadence_hold: (CadenceHold, PolicySource),
  /// None is no budget.
  pub snapshot_raster_budget: (Option<Duration>, PolicySource),
  pub power_preference: (PowerPreference, PolicySource),
  /// What the power preference came to on this machine.
  pub frame_placement: FramePlacement,
  pub garbage_collection: (GarbageCollection, PolicySource),
}

/// Lattice's native runtime policies, one owner: the layers of each, the
/// application of every value in force (alloy for the frame pacing, the
/// cadence hold and the frame threads' placement, the platform for the
/// snapshot raster budget; the frame loop reads the garbage-collection
/// policy itself), and the snapshot the `runtimePolicies` event carries. Shared by the
/// input-device arm, the engine loop and every engine's sol:app.
pub struct RuntimePolicies {
  /// The cadence hold, with its own sender and its controller reset.
  pub cadence: CadencePolicy,
  /// Starts at alloy's own starting mode (`FrameRelease::new`), so the
  /// first default sends nothing when it agrees.
  pacing: Layered<FramePacing>,
  /// None is no budget (alloy's None, JS's Infinity).
  budget: Layered<Option<Duration>>,
  power: Layered<PowerPreference>,
  collection: Layered<GarbageCollection>,
  alloy_cmd_tx: Sender<AlloyCommand>,
  platform: Arc<PlatformContext>,
}

impl RuntimePolicies {
  /// The layers at the runtime's defaults; the defaults of the budget and
  /// the power preference apply at once (alloy holds no budget, and leaves
  /// its threads to the OS, until told).
  pub fn new(alloy_cmd_tx: Sender<AlloyCommand>, platform: Arc<PlatformContext>) -> Self {
    let policies = RuntimePolicies {
      cadence: CadencePolicy::new(alloy_cmd_tx.clone()),
      pacing: Layered::new(FramePacing::VsyncLocked),
      budget: Layered::new(Some(SNAPSHOT_RASTER_BUDGET)),
      power: Layered::new(DEFAULT_POWER_PREFERENCE),
      collection: Layered::new(DEFAULT_GARBAGE_COLLECTION),
      alloy_cmd_tx,
      platform,
    };
    policies.apply_budget();
    policies.apply_power();
    policies
  }

  /// The frame-pacing default from the touch fact, re-set on every
  /// input-device event.
  pub fn set_frame_pacing_default(&mut self, touch: bool) -> Changed {
    let changed = self.pacing.set_default(default_frame_pacing(touch));
    self.apply_pacing(changed)
  }

  /// The app's frame-pacing mode; None hands it back. Under the
  /// environment override it waits.
  pub fn set_frame_pacing_app(&mut self, mode: Option<FramePacing>) -> Changed {
    if let (Some(env), Some(mode)) = (self.pacing.env(), mode) {
      log::info!("[sol] frame pacing: the app's {mode:?} waits under the override {env:?}");
    }
    let changed = self.pacing.set_app(mode);
    self.apply_pacing(changed)
  }

  /// The frame-pacing measurement override, for the process's whole life.
  pub fn set_frame_pacing_env(&mut self, mode: FramePacing) -> Changed {
    let changed = self.pacing.set_env(mode);
    self.apply_pacing(changed)
  }

  /// The app's snapshot raster budget. The outer Option is the app's layer:
  /// None hands the choice back to `SNAPSHOT_RASTER_BUDGET`. The inner one
  /// is alloy's budget: `Some(None)` is no budget.
  pub fn set_snapshot_raster_budget_app(&mut self, budget: Option<Option<Duration>>) -> Changed {
    let changed = self.budget.set_app(budget);
    if changed.value {
      self.apply_budget();
    }
    changed
  }

  /// The app's power preference; None hands it back. Under the environment
  /// override it waits.
  pub fn set_power_preference_app(&mut self, preference: Option<PowerPreference>) -> Changed {
    if let (Some(env), Some(preference)) = (self.power.env(), preference) {
      log::info!("[sol] power preference: the app's {preference:?} waits under the override {env:?}");
    }
    let changed = self.power.set_app(preference);
    if changed.value {
      self.apply_power();
    }
    changed
  }

  /// The power preference's measurement override, for the process's whole
  /// life.
  pub fn set_power_preference_env(&mut self, preference: PowerPreference) -> Changed {
    let changed = self.power.set_env(preference);
    if changed.value {
      self.apply_power();
    }
    changed
  }

  /// When the app's garbage is collected; None hands the choice back. The
  /// frame loop reads the value in force (`garbage_collection`), and the
  /// caller tells its engine the headroom.
  pub fn set_garbage_collection_app(&mut self, collection: Option<GarbageCollection>) -> Changed {
    self.collection.set_app(collection)
  }

  /// The garbage-collection policy in force.
  pub fn garbage_collection(&self) -> GarbageCollection {
    self.collection.effective()
  }

  /// A new engine: every app layer goes back to the runtime's default. The
  /// cadence hold's always applies (a new app starts unheld).
  pub fn clear_app(&mut self) -> Changed {
    let pacing = self.pacing.clear_app();
    let pacing = self.apply_pacing(pacing);
    let budget = self.set_snapshot_raster_budget_app(None);
    let power = self.set_power_preference_app(None);
    let collection = self.set_garbage_collection_app(None);
    pacing | budget | power | collection | self.cadence.set_app(None)
  }

  /// The values in force and their sources.
  pub fn snapshot(&self) -> PolicySnapshot {
    PolicySnapshot {
      frame_pacing: (self.pacing.effective(), self.pacing.source()),
      cadence_hold: (self.cadence.effective(), self.cadence.source()),
      snapshot_raster_budget: (self.budget.effective(), self.budget.source()),
      power_preference: (self.power.effective(), self.power.source()),
      frame_placement: alloy::frame_placement(),
      garbage_collection: (self.collection.effective(), self.collection.source()),
    }
  }

  fn apply_pacing(&self, changed: Changed) -> Changed {
    if changed.value {
      self.alloy_cmd_tx.send(AlloyCommand::SetFramePacing(self.pacing.effective())).ok();
    }
    changed
  }

  fn apply_budget(&self) {
    self.platform.set_snapshot_raster_budget(self.budget.effective());
  }

  fn apply_power(&self) {
    alloy::place_frame_threads(self.power.effective().placement());
  }
}
