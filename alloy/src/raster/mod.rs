//! The raster thread: sole owner of the process's GL context and renderer
//! context. The UI (JS) thread builds display lists and value types only; every
//! GL operation arrives here as a `RasterCmd` over one ordered channel, so
//! parameter updates always apply before the frames that sample them. This is
//! the renderer's GLES contract (one context, created and used on exactly one
//! thread) and it is what keeps ANGLE / D3D11 and mobile GLES drivers stable;
//! see okf/done/angle-cross-context-impeller-textures.md.
//!
//! Two calling conventions:
//! - Fire-and-forget (frames, uploads, param writes, destroys): the UI thread
//!   sends and moves on. Invalid-id errors are logged here; the UI side
//!   validates what its own bookkeeping can catch before sending.
//! - Blocking RPC (creates, compiles, readbacks): the command carries a reply
//!   sender and the UI thread blocks on the reply. Rare or load-time ops only.
//!   Their async twins carry a job's completion side instead and return at
//!   once; the result arrives through the job mailbox (raster/jobs.rs).
//!
//! Cross-thread handle lifetime: DisplayList/Texture are refcounted and
//! Send + Sync; a Texture handle dropped on the UI thread defers its GL
//! deletion to this context's reactor, which flushes on the next frame here
//! (verified by examples/xthread_release.rs).

mod buffer_age;
mod cmd;
mod compose;
mod frame;
mod jobs;
mod offscreen;
mod recover;
#[cfg(test)]
pub(crate) use recover::note_guilty_reset;
mod repaint;
mod resources;
mod targets;
pub(crate) mod window_tap;

#[cfg(test)]
pub(crate) use buffer_age::window_patch_refusal;
pub use cmd::{DamageRect, HeadlessPatch, PresentDamage};
pub(crate) use cmd::{ListWrite, RasterCmd};
#[cfg(test)]
pub(crate) use compose::overlay_repair;
use frame::FrameExit;
#[cfg(test)]
pub(crate) use frame::{frame_reset_status, is_context_lost_error};
pub(crate) use repaint::DamageTracker;
pub(crate) use repaint::WindowRoute;
#[cfg(test)]
pub(crate) use repaint::{expand_for_backdrops, patch_layer_fit, stepped_patch, FakeSurface, LayerFit, WindowBuffer};
#[cfg(test)]
pub(crate) use targets::propagation_order;
pub use window_tap::TapSize;

use crate::renderer::prelude::*;
use crate::renderer::{ISize, Renderer};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};

use crate::backend::{FrameOutput, GlBinding};
use crate::gl;
use crate::gl::{
  release_buffer, release_pipeline, release_program, EntryBuffers, GpuBuffer, GpuTexture, PassTimer, RenderPipeline,
  SamplerCache, ShaderProgram, ShaderTexture,
};
use crate::gpu::{BufferIds, DirtySet, GpuLimits, WindowShader};
use crate::gpu::{SamplerState, TextureFormat, TextureShape};
use crate::gpu_gate::{self, GateState, Wake};
use crate::renderer::contract::DrawReport;

/// Counters shared between the raster thread, the frame loop, and the UI
/// thread's Context, one allocation for all of them. Diagnostics (get_stats)
/// read these live through the Context rather than from any frame-latched
/// snapshot, because a latch goes stale exactly when the raster thread wedges
/// and these numbers matter most (see
/// okf/backlog/idle-tick-gpu-backlog-runaway.md). All cumulative except
/// `queue_depth`; consumers diff between queries.
pub struct RasterStats {
  /// Raster commands sent but not yet executed (queued plus the one in
  /// hand): incremented by `RasterSender::send`, decremented by the command
  /// loop as each command finishes. 0 means the raster thread has nothing to
  /// do; the frame loop reads it to gate the idle Tick, since a backlogged
  /// raster thread produces no presents and is otherwise indistinguishable
  /// from a genuinely idle GPU.
  pub(crate) queue_depth: AtomicUsize,
  /// Idle Ticks emitted by the frame loop (app.rs increments). Ticks racing
  /// while `queue_depth` sits nonzero is the idle-tick-runaway signature.
  pub(crate) idle_ticks: AtomicU64,
  /// Present-fence timeouts: frames whose previous present had not retired
  /// within the fence timeout, i.e. the GPU is over budget and pacing was
  /// lost for that frame.
  pub(crate) fence_timeouts: AtomicU64,
  /// Frames whose GPU work has completed, as a count: every frame numbered
  /// below it (the UI frame number a `RasterCmd::Frame` carries) has
  /// retired, since the GL stream completes in order. Published when a
  /// present fence signals (the pacing wait, the video-plane finish), and
  /// after the bounded wait a headless or capture frame does in place of a
  /// present. A fence that times out publishes nothing: the frame is still
  /// on the GPU. What a resource's safe-to-write age is read from (the
  /// resource pool's `retire` in @solidrt/core): a frame in flight samples
  /// the textures and buffers it was drawn with, and writing one of those
  /// before it retires makes a tiled driver drain the queue first.
  pub(crate) retired_frames: AtomicU64,
  /// GL contexts lost and recovered in process (okf/done/gpu-context-loss.md):
  /// a device removal, a driver reset, a forced loss. Each one rebuilt
  /// every GPU resource and asked the app for the content it alone holds.
  pub(crate) context_losses: AtomicU64,
  /// Presents the screen missed while a next frame was demanded: for each
  /// present that follows a demanded one, the display refreshes of the
  /// interval beyond the first (counted by the frame loop from the refresh
  /// count, see `present::RefreshCounting::count`; app.rs adds). The direct
  /// jank count - a repeated frame lands here even when every per-second
  /// average reads clean.
  pub(crate) missed_presents: AtomicU64,
  /// The cadence hold in force: the whole number of display refreshes each
  /// frame interval is held to (1 = no hold), as the frame loop's
  /// controller last set it (see cadence.rs; app.rs writes).
  pub(crate) cadence_hold: AtomicU32,
  /// Frame work time over the last second (see present::SignalRecord's
  /// `work_ms`): mean and worst, microseconds, written once a second by
  /// the frame loop. What the cadence controller's step-down prediction
  /// reads, made visible for a census.
  pub(crate) work_mean_micros: AtomicU32,
  pub(crate) work_max_micros: AtomicU32,
  /// Shader/pipeline target renders executed by `flush_dirty`. Passes
  /// racing ahead of presented frames means redundant target re-renders
  /// (the ~900-passes-per-frame failure this counter exists to catch).
  pub(crate) passes: AtomicU64,
  /// Wall time spent issuing those passes, in microseconds. This is
  /// raster-thread occupancy (command issue plus any driver backpressure),
  /// not GPU-side duration - GL is asynchronous - but occupancy is the
  /// wedge signal: it is what starves presents.
  pub(crate) pass_issue_micros: AtomicU64,
  /// GPU-side execution time of those passes, in microseconds, from timer
  /// queries (gpu::PassTimer); the number `pass_issue_micros` is not. Lags
  /// the pass by a frame or two (results are harvested non-blocking) and
  /// stays at zero with `timer_queries` false.
  pub(crate) pass_exec_micros: AtomicU64,
  /// GPU time elapsed for each presented frame, microseconds: from the
  /// same timer queries, one span from the frame's first command to the
  /// end of its window draw, not the pass flush before it and not the
  /// present; a frame with its span dropped adds nothing (gl/timing.rs,
  /// which says what a saturated GPU adds to it).
  /// Where the frame timestamps are armed, their span instead
  /// (frame_timestamps.rs). Per frame this is the number to hold against
  /// the refresh period.
  pub(crate) frame_exec_micros: AtomicU64,
  /// Quads the renderer wrote across every draw: the window frame,
  /// patches, offscreen rasters (snapshots, the overlay), all renderer work
  /// on this thread, so a per-frame figure is what the frame cost wherever
  /// its quads went; what the per-op cost of the display list became on
  /// the GPU side.
  pub(crate) renderer_instances: AtomicU64,
  /// Instanced draw calls the renderer issued across the same draws, one
  /// per batch: a batch ends at a texture change (anvil's walk.rs), so a
  /// screen of prose is one batch over the atlas.
  pub(crate) renderer_draw_calls: AtomicU64,
  /// Path meshes the renderer drew across the same draws: a path op (a
  /// fill or a stroke) drawn from its tessellated mesh, one per op the
  /// clip kept.
  pub(crate) renderer_meshes: AtomicU64,
  /// Meshes the renderer tessellated across the same draws: the path mesh
  /// cache's misses. A retained screen of paths reads 0 per frame; a
  /// screen that rewrites its paths every frame reads one per path per
  /// frame.
  pub(crate) renderer_tessellated: AtomicU64,
  /// Stencil clip draws the renderer issued across the same draws: a
  /// clip's raise, a difference clip's lower and a restore's reset, each
  /// also one of `renderer_draw_calls`.
  pub(crate) renderer_clips: AtomicU64,
  /// Layers the renderer drew offscreen and composited across the same
  /// draws (a group's opacity); a layer whose alpha folded into its content
  /// is not one. Each composite is also one of `renderer_draw_calls`.
  pub(crate) renderer_layers: AtomicU64,
  /// Of `renderer_layers`, those drawn ahead of the frame they composite
  /// into, so that frame's pass did not break for them (every layer but a
  /// backdrop layer).
  pub(crate) renderer_layers_ahead: AtomicU64,
  /// The render passes those layers took across the same draws: each
  /// atlas the layers drawn ahead at one nesting level share, each layer
  /// in storage of its own and each inline layer (anvil
  /// `DrawReport::layer_passes`).
  pub(crate) renderer_layer_passes: AtomicU64,
  /// Blur render passes the renderer ran for its layers across the same
  /// draws (anvil `DrawReport::blur_passes`): each halving of a large
  /// blur's content and each horizontal and vertical gaussian pass, once
  /// per group of backdrop panes blurred together, and the pass of the
  /// atlas a group's captures are copied into when one is filled; not among
  /// `renderer_draw_calls`.
  pub(crate) renderer_blur_passes: AtomicU64,
  /// The resolves of the frame the renderer's backdrop layers took across
  /// the same draws, one per group of panes captured together: a break of
  /// the frame's render pass each (anvil `DrawReport::captures`).
  pub(crate) renderer_captures: AtomicU64,
  /// Submissions issued beyond one per draw by the submission budget
  /// (gl::slicing): a heavy draw cut into slices so no single submission
  /// runs past the kernel's hang timeout. 0 on a healthy desktop; climbing
  /// on a GPU that needs it (the SM-T500 under a splat cloud).
  pub(crate) draw_slices: AtomicU64,
  /// Raster-thread wall time spent waiting on slice fences, microseconds
  /// (each slice is waited for, which measures it); part of
  /// `pass_issue_micros`, split out so an issue figure that grew because
  /// draws are sliced reads as such.
  pub(crate) slice_wait_micros: AtomicU64,
  /// Whether the raster context supports timer queries; set once by the
  /// raster thread at startup. False means `pass_exec_micros` is meaningless
  /// and reports as absent.
  pub(crate) timer_queries: AtomicBool,
  /// Presents that drew only a damage patch over an aged back buffer
  /// (partial repaint, okf/done/partial-repaint.md), and headless frames
  /// that did over the window target under the patch switch
  /// (`Context::set_patch_headless_window`); the verification signal that
  /// stage 2 is engaging.
  pub(crate) partial_presents: AtomicU64,
  /// Video frames uploaded into a YUV texture at a frame (see yuv.rs); an
  /// unshown texture's parked frames are not, until shown or read back.
  pub(crate) video_latched: AtomicU64,
  /// Video frames a latch skipped: due, but superseded by a newer due frame
  /// before a frame took them, or evicted by a producer pushing against a
  /// full latch (the compositor fell behind the producer). Only a shown
  /// texture counts skips: while unshown, nothing was meant to show any
  /// frame it drops.
  pub(crate) video_skipped: AtomicU64,
  /// Video frames latched for a deadline the draw gate's peek had found
  /// nothing due for: the producer missed its lead, and a cached boundary
  /// over the texture lags one frame.
  pub(crate) video_late: AtomicU64,
  /// Camera frames uploaded into a stream texture at a frame (see
  /// camera/tap.rs).
  pub(crate) camera_uploaded: AtomicU64,
  /// Camera frames the camera thread published that no upload showed: the
  /// seq gaps between consecutive uploads (the raster take fell behind the
  /// camera, or the loop ran below the camera's rate).
  pub(crate) camera_skipped: AtomicU64,
  /// GPU pauses the raster thread acknowledged (the GPU gate closed for a
  /// background, gpu_gate.rs).
  pub(crate) gpu_pauses: AtomicU64,
  /// Commands executed from a hold at resume (queued while the gate was
  /// closed, run once it opened, before the rebind), cumulative.
  pub(crate) gpu_held_commands: AtomicU64,
  /// Async GPU jobs parked to be polled (a compile where the driver
  /// compiles in parallel, a readback), and parked jobs that freed their
  /// result because its reserved id was destroyed meanwhile (raster/jobs.rs),
  /// cumulative. What the GL tests read to know which path a job took
  /// (`Context::test_gpu_job_counts`).
  pub(crate) gpu_jobs_parked: AtomicU64,
  pub(crate) gpu_jobs_freed: AtomicU64,
  /// Wall time spent executing non-Frame raster commands, in microseconds:
  /// texture uploads, readbacks, offscreen rasterizations, compiles, param
  /// writes, and the pass flushes those commands trigger. This is the work
  /// no frame-phase timing sees - the raster thread can be seconds-per-frame
  /// busy here while frameMs reads healthy. Frame commands are excluded
  /// twice over: their phases are already timed (FrameTiming, get_stats
  /// frameMs), and their present blocks on vsync by design, which would read
  /// as busy on a perfectly healthy app.
  pub(crate) cmd_micros: AtomicU64,
  /// The per-target pass counters, published once per presented frame by
  /// the raster thread (RasterState::publish_target_counters) as one
  /// shared snapshot: a reader clones the Arc, never waits on a pass.
  pub(crate) targets: std::sync::Mutex<std::sync::Arc<Vec<TargetCounters>>>,
}

/// One target's cumulative pass counters, as the raster thread last
/// published them (RasterStats::targets): the figures `GpuPipelineInfo`
/// carries, readable without the raster thread's cooperation so the UI
/// thread's frame records can carry them and attribute a window's passes
/// by label. Id 0 stands for the node shader passes, which no target holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TargetCounters {
  pub id: u64,
  pub label: Option<String>,
  pub passes: u64,
  pub pass_issue_micros: u64,
  /// None on a context without timer queries.
  pub pass_exec_micros: Option<u64>,
  pub vertices: u64,
}

/// A plain-data reading of `RasterStats`, taken at one instant. What
/// diagnostics record and report; every field but `queue` is cumulative, so
/// two readings give a rate over the span between them.
#[derive(Clone, Copy, Debug, Default)]
pub struct RasterCounters {
  /// Raster commands sent but not yet executed (queued plus the one in
  /// hand) at the instant of the reading; 0 means the raster thread is idle.
  pub queue: usize,
  /// Idle Ticks the frame loop has emitted.
  pub idle_ticks: u64,
  /// Present-fence timeouts: frames where the GPU was over budget.
  pub fence_timeouts: u64,
  /// Frames whose GPU work has completed, as a count: every frame numbered
  /// below it has retired (see `RasterStats::retired_frames`).
  pub retired_frames: u64,
  /// GL contexts lost and recovered in process.
  pub context_losses: u64,
  /// Presents missed while a next frame was demanded - the direct jank
  /// count (see `RasterStats::missed_presents`).
  pub missed_presents: u64,
  /// The cadence hold in force, in refreshes per frame (1 = no hold).
  pub cadence_hold: u32,
  /// Frame work time over the last second, ms: mean and worst.
  pub work_mean_ms: f32,
  pub work_max_ms: f32,
  /// Shader/pipeline target passes executed on the raster thread.
  pub passes: u64,
  /// Raster-thread wall time spent issuing those passes, microseconds
  /// (occupancy, not GPU-side duration).
  pub pass_issue_micros: u64,
  /// GPU-side execution time of those passes, microseconds, from timer
  /// queries; None when the context has no timer queries.
  pub pass_exec_micros: Option<u64>,
  /// GPU-side execution time of the window draws, microseconds; None when
  /// the context has no timer queries.
  pub frame_exec_micros: Option<u64>,
  /// Quads the renderer wrote and instanced draw calls it issued, over
  /// every draw on the raster thread (see `RasterStats::renderer_instances`).
  pub renderer_instances: u64,
  pub renderer_draw_calls: u64,
  /// Path meshes the renderer drew and meshes it tessellated (its mesh
  /// cache's misses), over the same draws (see
  /// `RasterStats::renderer_meshes`, `RasterStats::renderer_tessellated`).
  pub renderer_meshes: u64,
  pub renderer_tessellated: u64,
  /// Stencil clip draws the renderer issued over the same draws (see
  /// `RasterStats::renderer_clips`).
  pub renderer_clips: u64,
  /// Layers the renderer drew offscreen over the same draws (see
  /// `RasterStats::renderer_layers`).
  pub renderer_layers: u64,
  /// Of those, the layers drawn ahead (see
  /// `RasterStats::renderer_layers_ahead`).
  pub renderer_layers_ahead: u64,
  /// The render passes the layers took (see
  /// `RasterStats::renderer_layer_passes`).
  pub renderer_layer_passes: u64,
  /// Blur passes the renderer drew over the same draws (see
  /// `RasterStats::renderer_blur_passes`).
  pub renderer_blur_passes: u64,
  /// The backdrop captures over the same draws (see
  /// `RasterStats::renderer_captures`).
  pub renderer_captures: u64,
  /// Submissions issued beyond one per draw by the submission budget, and
  /// the raster-thread time spent waiting on their fences (see
  /// `RasterStats`).
  pub draw_slices: u64,
  pub slice_wait_micros: u64,
  /// Raster-thread wall time spent executing non-Frame commands,
  /// microseconds - the work no frame-phase timing sees.
  pub cmd_micros: u64,
  /// Presents that drew only a damage patch over an aged back buffer
  /// (partial repaint), and headless frames under the patch switch that
  /// did over the window target; stays 0 where buffer age is unavailable.
  pub partial_presents: u64,
  /// Video frames latched, skipped and latched late (see `RasterStats`).
  pub video_latched: u64,
  pub video_skipped: u64,
  pub video_late: u64,
  /// Camera frames uploaded and skipped (see `RasterStats`).
  pub camera_uploaded: u64,
  pub camera_skipped: u64,
  /// GPU pauses acknowledged and commands run from a hold at resume (see
  /// `RasterStats`).
  pub gpu_pauses: u64,
  pub gpu_held_commands: u64,
}

impl RasterStats {
  pub(crate) fn sample(&self) -> RasterCounters {
    RasterCounters {
      queue: self.queue_depth.load(Ordering::Acquire),
      idle_ticks: self.idle_ticks.load(Ordering::Relaxed),
      fence_timeouts: self.fence_timeouts.load(Ordering::Relaxed),
      retired_frames: self.retired_frames.load(Ordering::Acquire),
      context_losses: self.context_losses.load(Ordering::Relaxed),
      missed_presents: self.missed_presents.load(Ordering::Relaxed),
      cadence_hold: self.cadence_hold.load(Ordering::Relaxed),
      work_mean_ms: self.work_mean_micros.load(Ordering::Relaxed) as f32 / 1000.0,
      work_max_ms: self.work_max_micros.load(Ordering::Relaxed) as f32 / 1000.0,
      passes: self.passes.load(Ordering::Relaxed),
      pass_issue_micros: self.pass_issue_micros.load(Ordering::Relaxed),
      pass_exec_micros: self
        .timer_queries
        .load(Ordering::Relaxed)
        .then(|| self.pass_exec_micros.load(Ordering::Relaxed)),
      frame_exec_micros: self
        .timer_queries
        .load(Ordering::Relaxed)
        .then(|| self.frame_exec_micros.load(Ordering::Relaxed)),
      renderer_instances: self.renderer_instances.load(Ordering::Relaxed),
      renderer_draw_calls: self.renderer_draw_calls.load(Ordering::Relaxed),
      renderer_meshes: self.renderer_meshes.load(Ordering::Relaxed),
      renderer_tessellated: self.renderer_tessellated.load(Ordering::Relaxed),
      renderer_clips: self.renderer_clips.load(Ordering::Relaxed),
      renderer_layers: self.renderer_layers.load(Ordering::Relaxed),
      renderer_layers_ahead: self.renderer_layers_ahead.load(Ordering::Relaxed),
      renderer_layer_passes: self.renderer_layer_passes.load(Ordering::Relaxed),
      renderer_blur_passes: self.renderer_blur_passes.load(Ordering::Relaxed),
      renderer_captures: self.renderer_captures.load(Ordering::Relaxed),
      draw_slices: self.draw_slices.load(Ordering::Relaxed),
      slice_wait_micros: self.slice_wait_micros.load(Ordering::Relaxed),
      cmd_micros: self.cmd_micros.load(Ordering::Relaxed),
      partial_presents: self.partial_presents.load(Ordering::Relaxed),
      video_latched: self.video_latched.load(Ordering::Relaxed),
      video_skipped: self.video_skipped.load(Ordering::Relaxed),
      video_late: self.video_late.load(Ordering::Relaxed),
      camera_uploaded: self.camera_uploaded.load(Ordering::Relaxed),
      camera_skipped: self.camera_skipped.load(Ordering::Relaxed),
      gpu_pauses: self.gpu_pauses.load(Ordering::Relaxed),
      gpu_held_commands: self.gpu_held_commands.load(Ordering::Relaxed),
    }
  }

  pub(crate) fn new() -> Self {
    RasterStats {
      queue_depth: AtomicUsize::new(0),
      idle_ticks: AtomicU64::new(0),
      fence_timeouts: AtomicU64::new(0),
      retired_frames: AtomicU64::new(0),
      context_losses: AtomicU64::new(0),
      missed_presents: AtomicU64::new(0),
      cadence_hold: AtomicU32::new(1),
      work_mean_micros: AtomicU32::new(0),
      work_max_micros: AtomicU32::new(0),
      passes: AtomicU64::new(0),
      pass_issue_micros: AtomicU64::new(0),
      pass_exec_micros: AtomicU64::new(0),
      frame_exec_micros: AtomicU64::new(0),
      renderer_instances: AtomicU64::new(0),
      renderer_draw_calls: AtomicU64::new(0),
      renderer_meshes: AtomicU64::new(0),
      renderer_tessellated: AtomicU64::new(0),
      renderer_clips: AtomicU64::new(0),
      renderer_layers: AtomicU64::new(0),
      renderer_layers_ahead: AtomicU64::new(0),
      renderer_layer_passes: AtomicU64::new(0),
      renderer_blur_passes: AtomicU64::new(0),
      renderer_captures: AtomicU64::new(0),
      draw_slices: AtomicU64::new(0),
      slice_wait_micros: AtomicU64::new(0),
      timer_queries: AtomicBool::new(false),
      cmd_micros: AtomicU64::new(0),
      partial_presents: AtomicU64::new(0),
      video_latched: AtomicU64::new(0),
      video_skipped: AtomicU64::new(0),
      video_late: AtomicU64::new(0),
      camera_uploaded: AtomicU64::new(0),
      camera_skipped: AtomicU64::new(0),
      gpu_pauses: AtomicU64::new(0),
      gpu_held_commands: AtomicU64::new(0),
      gpu_jobs_parked: AtomicU64::new(0),
      gpu_jobs_freed: AtomicU64::new(0),
      targets: std::sync::Mutex::new(std::sync::Arc::new(Vec::new())),
    }
  }

  /// Sum a renderer draw's report into the cumulative counters (see
  /// `renderer_instances`, `renderer_meshes`, `renderer_tessellated`,
  /// `renderer_clips`, `renderer_layers`, `renderer_layers_ahead`,
  /// `renderer_layer_passes`, `renderer_blur_passes`, `renderer_captures`).
  pub(crate) fn note_draw(&self, report: DrawReport) {
    self.renderer_instances.fetch_add(report.instances as u64, Ordering::Relaxed);
    self.renderer_draw_calls.fetch_add(report.draw_calls as u64, Ordering::Relaxed);
    self.renderer_meshes.fetch_add(report.meshes as u64, Ordering::Relaxed);
    self.renderer_tessellated.fetch_add(report.tessellated as u64, Ordering::Relaxed);
    self.renderer_clips.fetch_add(report.clips as u64, Ordering::Relaxed);
    self.renderer_layers.fetch_add(report.layers as u64, Ordering::Relaxed);
    self.renderer_layers_ahead.fetch_add(report.layers_ahead as u64, Ordering::Relaxed);
    self.renderer_layer_passes.fetch_add(report.layer_passes as u64, Ordering::Relaxed);
    self.renderer_blur_passes.fetch_add(report.blur_passes as u64, Ordering::Relaxed);
    self.renderer_captures.fetch_add(report.captures as u64, Ordering::Relaxed);
  }

  /// The per-target counters as last published (see `targets`).
  pub(crate) fn targets(&self) -> std::sync::Arc<Vec<TargetCounters>> {
    self.targets.lock().expect("target counters lock poisoned").clone()
  }
}

/// A producer's half of the raster command channel, paired with the shared
/// counters for the queue-depth bookkeeping (see `RasterStats::queue_depth`).
/// The UI thread's Context holds one; the platform loop holds a clone for
/// surface-liveness rebinds (see liveness.rs).
#[derive(Clone)]
pub(crate) struct RasterSender {
  tx: mpsc::Sender<RasterCmd>,
  stats: Arc<RasterStats>,
}

impl RasterSender {
  pub(crate) fn new(tx: mpsc::Sender<RasterCmd>, stats: Arc<RasterStats>) -> Self {
    RasterSender { tx, stats }
  }

  /// Increment-before-send so the counter never under-reports: the raster
  /// thread may consume and decrement the instant the command is in the
  /// channel.
  pub(crate) fn send(&self, cmd: RasterCmd) -> Result<(), mpsc::SendError<RasterCmd>> {
    self.stats.queue_depth.fetch_add(1, Ordering::Release);
    let result = self.tx.send(cmd);
    if result.is_err() {
      self.stats.queue_depth.fetch_sub(1, Ordering::Release);
    }
    result
  }
}

// Consecutive failed presents that confirm the GL context is gone for good.
// Two, not more: a demand-driven app may attempt very few presents after the
// loss (observed frozen-window traces stopped at two), so a higher threshold
// can leave a dead window open forever; one tolerated failure covers a
// transient glitch.
const PRESENT_FAILURE_EXIT_THRESHOLD: u32 = 2;

// Upper bound on the present-fence wait (see the `present_fences` field); a
// fence this late means the GPU is stalled and the frame is lost to the
// slow-frame path anyway, so give up and draw.
const PRESENT_FENCE_TIMEOUT_NS: i32 = 100_000_000;

// The fence watchdog's bound (see `RasterState::await_present_fence`): a
// present fence unsignaled this long is a lost context whatever the driver
// says. Above every kernel's own GPU hang timeout (KGSL and Windows TDR
// 2 s, amdgpu 10 s), so where a driver reports the reset its verdict comes
// first and this is the fallback for the drivers that stay silent.
const PRESENT_FENCE_LOSS_SECS: u64 = 10;

// Guilty context resets (the driver attributing the reset to this
// context's own work: a pass that ran past its hang timeout) within
// GUILTY_RESET_WINDOW_SECS before recovery stops and the process ends
// with the cause named: an app that keeps drawing the pass that faults
// would otherwise recover and fault forever (measured on the SM-T500,
// okf/backlog/splat-adreno-gpu-fault.md: a fault every 2.6 s). Three, not
// one: a transient (a thermal event, another process's work misattributed)
// deserves the recovery; a pattern does not.
const GUILTY_RESET_LIMIT: usize = 3;
const GUILTY_RESET_WINDOW_SECS: u64 = 60;

// Undisplayed frames allowed in flight before the draw blocks on the oldest
// fence. Two, not one: the fence covers not just GPU execution but the
// compositor returning the swapped buffer, and on slow-GPU/TV targets that
// present latency runs 4-5 vsyncs - with depth 1 the wait expired at the
// timeout on EVERY frame of a saturated 50 Hz TV (measured ~8-9 timeouts/s
// at 7-8 fps, ~100 of the ~140 ms frame period pure capped wait buying no
// pacing at all). Depth 2 overlaps the next draw with that latency while
// still capping ahead-of-glass depth below the driver queue's 2-3. Cost: on
// fast-GPU desktops (fences signal in ms, fenceTimeouts reads 0) the CPU may
// run one frame further ahead of glass; if that ever shows up in drag
// latency, the fallback is adaptive depth - see
// okf/backlog/adaptive-present-fence-depth.md.
const PRESENT_FENCE_DEPTH: usize = 2;

// The DID drain's poll (gate_checkpoint): how often a closing gate looks
// again at the UI thread's busy flag while no command arrives. Short
// against GPU_PAUSE_ACK_TIMEOUT, which bounds the whole drain.
const DRAIN_POLL: std::time::Duration = std::time::Duration::from_millis(1);

/// The raster side of one YUV output (see yuv.rs): its latch, its two
/// plane sets (uniform name, plane id, byte offset in a packed frame) and
/// which set the conversion target samples now.
pub(crate) struct YuvLatchEntry {
  pub(crate) latch: Arc<crate::yuv::YuvLatchShared>,
  pub(crate) sets: [Vec<(&'static str, u64, usize)>; 2],
  pub(crate) front: usize,
  pub(crate) frame_size: usize,
}

/// The raster side of one camera stream texture: its tap and the seq of
/// the frame the texture holds.
pub(crate) struct CameraTapEntry {
  pub(crate) tap: crate::camera::FrameTap,
  pub(crate) uploaded_seq: u64,
}

pub(crate) struct RasterState {
  gl: glow::Context,
  renderer: Renderer,
  // The context binding this thread draws through: bind/rebind, present,
  // proc-address (see backend::GlBinding).
  binding: Box<dyn GlBinding>,
  // The context's reset status and the forced-loss hook (see gl/robustness.rs).
  robustness: gl::Robustness,
  // Set by LoseContext where the driver has no forced-loss hook: the next
  // drawn frame reports the context lost (status Unknown) and recovers,
  // without a reset. The recovery path is then testable on every driver.
  simulated_loss: bool,
  // A reset status read outside the frame guard (an async readback's
  // finish), kept for the next frame's guard to act on: KHR_robustness
  // reports a reset once, and ANGLE answers afresh at every query, so the
  // frame's own query may find no reset (`frame::frame_reset_status`).
  pending_reset: Option<gl::ResetStatus>,
  // The GPU device behind the context, asked why it went away when a loss
  // is reported (see ore's gl_surface/device_loss.rs).
  device: ore::gl_surface::DeviceProbe,
  // Set by a context recovery, cleared by the UI thread's Resync: while
  // set, frames and handle-carrying commands are refused, since what they
  // carry belongs to the dead context (okf/done/gpu-context-loss.md).
  awaiting_resync: bool,
  // Texture ids registered through AdoptTexture (a snapshot boundary's
  // rasterization, renderer-owned on the UI side): a recovery drops them,
  // the paint walk re-publishes them after its next rasterization.
  adopted_snapshots: HashSet<u64>,
  // Physical framebuffer size (see backend::pack_size), published by the main
  // thread on resize and read when wrapping FBO 0.
  surface_size: Arc<AtomicU64>,
  // The four shared GL sampler objects alloy's passes bind per sampled input
  // (see SamplerCache for why texture-object state cannot carry this).
  samplers: SamplerCache,
  /// Timer queries around every pass (see gpu::PassTimer); harvested at the
  /// top of each raster command into `stats.pass_exec_micros` and the
  /// per-target counters.
  pass_timer: PassTimer,
  // The device ceilings, queried once at startup and served to the UI thread
  // over the Limits RPC (Context caches the reply for call-site validation).
  limits: GpuLimits,
  // Retained FBOs and scratch storage for every rig rasterization: the
  // window frame itself plus offscreen rasters (snapshot boundaries, node
  // captures), grown to the largest allocation requested. Retained because
  // a per-call allocate/release cycle is exactly what ANGLE/D3D11 handles
  // poorly (see the OffscreenRig doc in gl/rig.rs).
  offscreen_rig: gl::OffscreenRig,
  // Size of the last drawn frame, so geometry transitions are logged exactly
  // once. Diagnostic only (resize-race visibility).
  last_size: ISize,
  // What becomes of a drawn frame (see FrameSink).
  sink: FrameSink,
  // The headless window: the framebuffer a headless frame is resolved into,
  // read back from and composited over, at the published surface size,
  // reallocated when that size changes (see `window_framebuffer`). None for
  // a window, whose framebuffer is FBO 0; None headless until the first
  // frame or readback.
  window_target: Option<LayerTarget>,
  // The layer a patch-layer frame draws its patch into
  // (`draw_window_patch`), its patch in the bottom-left corner. Grown to
  // hold every patch it meets, so patches that alternate between sizes
  // reuse one layer, and allocated again at the patch's size once it has
  // been far larger than the patch for a run of frames
  // (`repaint::patch_layer_fit`, which `patch_layer_oversized` counts
  // for); gone with the context on a loss, like every layer here.
  patch_layer: Option<LayerTarget>,
  patch_layer_oversized: u32,
  // Consecutive failed presents; a short streak confirms context loss.
  present_failures: u32,
  // Instant of the last slow-frame warning, for the 1/s rate limit.
  slow_frame_log: Option<std::time::Instant>,
  // GPU execution time of the most recently retired frame - its span plus
  // the passes issued ahead of it - sent with each present notification
  // for the frame work time the cadence hold reads; None without timer
  // queries. `frame_fold` gathers the retired passes until the frame's
  // span retires.
  last_frame_gpu_micros: Option<u64>,
  frame_fold: gl::FrameFold,
  // The frame's GPU time from the window surface's frame timestamps where
  // the platform records them (Android); armed, it replaces the frame's
  // timer query as the source of `last_frame_gpu_micros` and
  // `frame_exec_micros` (see frame_timestamps.rs for why).
  frame_timestamps: crate::frame_timestamps::FrameTimestamps,
  // Instant of the last fence-timeout/-failure warning, same rate limit.
  fence_wait_log: Option<std::time::Instant>,
  // Instant of the last "GL error latched before the frame" warning, same
  // rate limit (see RasterState::frame).
  gl_error_log: Option<std::time::Instant>,
  // Shared live counters (see RasterStats): this thread decrements the queue
  // depth per executed command and accumulates fence timeouts and pass
  // count/time; get_stats reads them through the Context.
  stats: Arc<RasterStats>,
  // Once-per-second frame phase trace (see FrameTiming).
  timing: FrameTiming,
  // The UI-side frame-request latch, sampled (never consumed) at present
  // time to tell a demanded gap from an idle one (`demand_at_present`, sent
  // with each present notification); None until the embedder registers it
  // (SetDemandLatch), and miss accounting stays off without it.
  demand_latch: Option<Arc<AtomicBool>>,
  // Fences signaled as each present's GPU work completes, awaited before a
  // draw once PRESENT_FENCE_DEPTH are outstanding. Vsync alone lets the CPU
  // swap several frames ahead of what is on glass (Android's BufferQueue
  // runs 2-3 deep, desktop driver queues similarly), and that queue depth is
  // direct input-to-photon latency; the fences cap undisplayed frames in
  // flight below the driver's own depth. Empty in capture mode, which never
  // presents. Each fence carries the number of the UI frame it follows, what
  // `RasterStats::retired_frames` is published from when it signals.
  // Each entry: the UI frame number, the fence, and when it was queued (the
  // fence watchdog's clock, see `await_present_fence`).
  present_fences: std::collections::VecDeque<(u64, glow::Fence, std::time::Instant)>,
  // When the driver attributed a context reset to this context's own work,
  // over the last GUILTY_RESET_WINDOW_SECS (see recover.rs, GUILTY_RESET_LIMIT).
  guilty_resets: std::collections::VecDeque<std::time::Instant>,
  // Targets whose draw entries left a bound fence to poll (gl::slicing: a
  // one-slice render's upper bound), polled at the top of each raster
  // command like the timer queries and dropped once every bound is read.
  slice_bounds: HashSet<u64>,
  // Pixel-unpack buffers per-frame uploads stage through (see UploadStaging).
  staging: gl::UploadStaging,
  // GL-side view of every registered texture (id -> name + dims), for sampler
  // resolution, re-uploads, and readbacks. Mirrors the UI side's registry
  // through the command stream.
  textures: HashMap<u64, GpuTexture>,
  // YUV outputs with a latch (see yuv.rs): the frame due at each Frame is
  // taken here, uploaded into the back plane set and the target rebound.
  yuv_latches: HashMap<u64, YuvLatchEntry>,
  // Camera stream textures with a tap (see camera/tap.rs): the newest frame
  // is uploaded here at each Frame.
  camera_taps: HashMap<u64, CameraTapEntry>,
  // Window taps (see window_tap.rs): each drawn frame is read back into
  // them, asynchronously, and completed at the next frame.
  window_taps: HashMap<u64, window_tap::WindowTapEntry>,
  // The async jobs issued and not yet finished (see jobs.rs): polled at
  // frame start and on the bounded wait between commands.
  jobs: jobs::GpuJobs,
  // Compiled shader targets keyed by the texture id their output is
  // registered under.
  shaders: HashMap<u64, ShaderTexture>,
  // The node shader passes' cumulative counters (see TargetCounters, id
  // 0): they render through scratch framebuffers, not a target in
  // `shaders`, so their row is kept here.
  node_shader_passes: u64,
  node_shader_issue_micros: u64,
  node_shader_exec_micros: u64,
  node_shader_vertices: u64,
  // Draw target id -> its sub-targets in creation order (the group order of
  // its pass). A sub-target is in `shaders` (every per-target command
  // routes to it unchanged) but never in `textures`: it has no texture of
  // its own, the parent's is what everything samples.
  regions: HashMap<u64, Vec<u64>>,
  // Draw targets with a depth texture: target id -> the depth's registry
  // id (its GL name lives in `textures` like any other), and the reverse
  // for the flush graph, where a binding to a depth id is an edge to the
  // target that renders it.
  target_depths: HashMap<u64, u64>,
  depth_owners: HashMap<u64, u64>,
  // Shared shader/pipeline programs in their own id space. Pipelines and
  // targets hold their program by Rc, so removal here only deletes the GL
  // program once no user is left (see gpu::release_program).
  programs: HashMap<u64, Rc<ShaderProgram>>,
  // Paint shaders (`RasterCmd::CreatePaintShader`) in their own id space:
  // the source and label a recovery links again from, and the renderer's
  // handle. Removal drops this handle only; a retained recording that drew
  // the shader holds its own, and the program goes with the last one.
  paint_shaders: HashMap<u64, PaintShaderRecord>,
  // Shared render pipelines (program + draw state) in their own id space.
  // Targets hold their pipeline by Rc, like programs.
  render_pipelines: HashMap<u64, Rc<RenderPipeline>>,
  // Raw compiled stages in their own id space, inputs to LinkProgram. The GL
  // shader object is deleted on DestroyStage; linked programs are unaffected.
  stages: HashMap<u64, crate::gl::CompiledStage>,
  // Vertex buffers pipelines draw from, in their own id space. Targets hold
  // their buffer by Rc, like programs and pipelines, so removal here only
  // deletes the GL buffer once no target draws from it (see
  // gpu::release_buffer).
  buffers: HashMap<u64, Rc<GpuBuffer>>,
  // The declared window shader, with its retained layer texture. None = the
  // frame resolves straight to FBO 0 (the free path).
  window_shader: Option<WindowShaderState>,
  // The installed overlay, composited over every frame after the
  // window shader pass (never part of the app's display list, so a window
  // shader cannot warp it and the frame never samples it).
  overlay: Option<OverlayState>,
  // The shared fullscreen copy program behind CopyTexture (fragColor =
  // texture(uSrc, vUV)), compiled on first use and kept for the thread's
  // life. Rc because ShaderProgram release goes through release_program.
  copy_program: Option<Rc<ShaderProgram>>,
  // The tile-clear program (see pass::DrawGroup), compiled on first use by
  // a flush with sub-targets or rectangle dirt.
  tile_clear_program: Option<Rc<ShaderProgram>>,
  // Texture ids whose content changed (or, for shader targets, whose own
  // params/bindings/geometry changed) since the last dirty flush, each in
  // full or, for a draw list's own write, inside rectangles (see dirt.rs).
  // Writes only mark; flush_dirty renders the affected shader targets in
  // dependency order at the points pixels become observable (a drawn frame,
  // an offscreen rasterization, a readback). This is what makes target
  // chains propagate, and it renders each target at most once per flush no
  // matter how many writes landed.
  dirty: DirtySet,
  // The debug switch (`RasterCmd::SetForceFullRenders`): while on, every
  // owner (target or sub-target) that has dirt renders in full, whatever
  // rectangles that dirt holds; a clean tile in a partial pass stays clean.
  force_full_renders: bool,
  // The test switch (`RasterCmd::SetPatchHeadlessWindow`): while not
  // `Off`, a headless frame is routed like a windowed one over the window
  // target, a back buffer of age 1 while `window_target_held`, its patch
  // through the rig or the patch layer as the switch says.
  patch_headless_window: HeadlessPatch,
  // Whether the headless window target holds the last drawn frame whole:
  // false while fresh (allocated, cleared) and after a frame that did not
  // draw, so a patch never lands on pixels that are not the last frame's.
  // A window shader or an overlay change folds its own repair into the
  // damage (compose.rs), for this target and a window's aged buffers alike.
  window_target_held: bool,
  // Sampled content may have changed since the last layer resolve: set by
  // every command except Frame/SetWindowShader (and by any non-clean Frame),
  // cleared by a resolve. While set, a clean-tree frame may not skip its
  // resolve. Starts true (nothing resolved yet).
  content_dirty: bool,
  // Shaded frames that skipped the tree raster and ran only the pass over
  // the retained layer (the clean-tree fast path). Reported in
  // GpuWindowShaderInfo for verification.
  pass_only_frames: u64,
  // Partial repaint (okf/done/partial-repaint.md stage 2): pending damage,
  // the presented-frame damage ring, and the buffer-age query, owned as one
  // protocol (see repaint.rs).
  damage: DamageTracker,
  tx: mpsc::Sender<FrameOutput>,
  // Wakes the main thread's event wait after a present; None headless,
  // where nothing is presented.
  wake: Option<Arc<dyn Fn() + Send + Sync>>,
  // The GPU gate's bookkeeping (gpu_gate.rs): when the last pause began,
  // the commands run and the frames dropped since its wake (the resumed
  // line), and the stop's drain, in which every command is refused without
  // GL until the stop.
  gpu_paused_at: Option<std::time::Instant>,
  gpu_held: u64,
  gpu_frames_dropped: u64,
  draining: bool,
  // The DID drain's bound (gate_checkpoint): set while a closing gate waits
  // for the UI thread's batch to end.
  drain_until: Option<std::time::Instant>,
  // What this thread did last, for the pause's debug line (pause_gpu): the
  // activity (a command kind, or a frame's phase), when it started and when
  // it ended. Kept as plain values, a few stores per command.
  activity: &'static str,
  activity_started: std::time::Instant,
  activity_ended: Option<std::time::Instant>,
}

/// The active window shader: the declared spec, the program it resolved to
/// (held by Rc so DestroyProgram cannot pull it out from under the pass), and
/// the retained layer target the frame resolves into. The layer is allocated
/// by the first shaded frame, reallocated on window resize, and freed when
/// the shader is cleared; it is never adopted by the renderer and has no
/// registry id - it exists only as the source of the shader pass.
struct WindowShaderState {
  spec: WindowShader,
  program: Rc<ShaderProgram>,
  layer: Option<LayerTarget>,
  /// The `uPrevious` history layer (spec.previous): holds the last resolved
  /// frame, rotated with `layer` before each resolve. Same ownership rules as
  /// `layer`; freed when `previous` is withdrawn or the shader clears.
  prev_layer: Option<LayerTarget>,
}

/// A linked paint shader as the raster thread keeps it: the fragment
/// source as the app gave it and the create's label (what a context
/// recovery links again from, and what the resource inventory lists), and
/// the renderer's handle.
struct PaintShaderRecord {
  source: String,
  label: Option<String>,
  // Held, never read: the raster side's own share of the program, which
  // the record's removal gives up.
  #[allow(dead_code)]
  handle: crate::renderer::PaintShader,
}

struct LayerTarget {
  tex: glow::Texture,
  fbo: glow::Framebuffer,
  width: u32,
  height: u32,
}

/// The installed overlay: the declaration from the UI thread plus the
/// small retained layer its display list is rasterized into. The layer is
/// redrawn only when the declaration changes (`stale`), so the per-frame
/// cost is one blended copy draw; same ownership rules as the window
/// shader's layer.
struct OverlayState {
  decl: crate::context::Overlay,
  layer: Option<LayerTarget>,
  stale: bool,
}

/// Reply to an RPC; a dead requester (UI thread shutting down) is not an error.
fn reply<T>(tx: mpsc::Sender<T>, value: T) {
  tx.send(value).ok();
}

/// Get (compiling on first use) the shared fullscreen copy program
/// (`fragColor = texture(uSrc, vUV)`), used by CopyTexture and the stats
/// overlay composite. A free function over the slot so callers holding other
/// field borrows can reach it.
fn ensure_copy_program(gl: &glow::Context, slot: &mut Option<Rc<ShaderProgram>>) -> Result<Rc<ShaderProgram>, String> {
  if slot.is_none() {
    let program = ShaderProgram::new_fragment(
      gl,
      "uniform sampler2D uSrc;\nvoid main() { fragColor = texture(uSrc, vUV); }",
      true,
    )?;
    *slot = Some(Rc::new(program));
  }
  Ok(slot.as_ref().expect("copy program just ensured").clone())
}

/// Rolling once-per-second trace of the interactive frame's native phases
/// (drag latency diagnostics): average prep (the frame's start to the fence
/// wait: video latch, offscreen pass flush), fence wait, draw, and present
/// (swap block) times, plus the worst present, and the frame timestamps'
/// tail where they are armed. Logs only in seconds where frames were drawn,
/// so an idle app stays silent. A present averaging near a full refresh
/// period means swaps block on a saturated present queue.
struct FrameTiming {
  since: std::time::Instant,
  prep: f32,
  wait: f32,
  draw: f32,
  present: f32,
  present_max: f32,
  frames: u32,
}

impl FrameTiming {
  fn new() -> Self {
    FrameTiming {
      since: std::time::Instant::now(),
      prep: 0.0,
      wait: 0.0,
      draw: 0.0,
      present: 0.0,
      present_max: 0.0,
      frames: 0,
    }
  }

  fn record(&mut self, prep_ms: f32, wait_ms: f32, draw_ms: f32, present_ms: f32, tail: impl FnOnce() -> String) {
    self.prep += prep_ms;
    self.wait += wait_ms;
    self.draw += draw_ms;
    self.present += present_ms;
    self.present_max = self.present_max.max(present_ms);
    self.frames += 1;
    if self.since.elapsed().as_secs_f32() >= 1.0 {
      let n = self.frames as f32;
      log::debug!(
        "[alloy] raster: {} frames/s, prep {:.1}ms, wait {:.1}ms, draw {:.1}ms, present {:.1}ms (max {:.1}ms){}",
        self.frames,
        self.prep / n,
        self.wait / n,
        self.draw / n,
        self.present / n,
        self.present_max,
        tail()
      );
      *self = FrameTiming::new();
    }
  }
}

/// What becomes of a frame the raster thread has drawn, fixed by the app's
/// mode. The headless sink's contract: every submitted frame is drawn, in
/// order, and none is superseded; nothing is swapped, and video waits for
/// the frame that is due.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameSink {
  /// Interactive: presented to the window.
  Window,
  /// Stepped: left in the headless window target (a framebuffer this thread
  /// owns at the published surface size; the EGL surface only keeps the
  /// context current). Whoever wants pixels asks for them
  /// (`RasterCmd::ReadWindow`, a node capture).
  Discard,
}

impl FrameSink {
  pub(crate) fn headless(self) -> bool {
    self != FrameSink::Window
  }
}

impl RasterState {
  #[allow(clippy::too_many_arguments)]
  pub(crate) fn new(
    gl: glow::Context,
    renderer: Renderer,
    binding: Box<dyn GlBinding>,
    surface_size: Arc<AtomicU64>,
    sink: FrameSink,
    stats: Arc<RasterStats>,
    tx: mpsc::Sender<FrameOutput>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
  ) -> Self {
    let limits = crate::gl::query_limits(&gl);
    let samplers = SamplerCache::new(&gl, limits.max_anisotropy);
    // The process's first comparison-sampled draw, spent here on purpose
    // (see warm_compare_sampler).
    gl::warm_compare_sampler(&gl, &samplers);
    if limits.max_anisotropy > 1 {
      log::info!("[alloy] anisotropic filtering up to {}x (EXT_texture_filter_anisotropic)", limits.max_anisotropy);
    } else {
      log::info!("[alloy] anisotropic filtering unavailable (no EXT_texture_filter_anisotropic)");
    }
    let pass_timer = PassTimer::new(&gl);
    stats.timer_queries.store(pass_timer.supported(), Ordering::Relaxed);
    let robustness = gl::Robustness::load(&gl, &*binding);
    let device = binding.device_probe();
    let pack_readback = unsafe {
      use glow::HasContext;
      gl::pack_readback_works(&gl.get_parameter_string(glow::VENDOR), &gl.get_parameter_string(glow::RENDERER))
    };
    if !pack_readback {
      log::info!("[alloy] async readbacks read inline: pack buffers read back wrong on this driver");
    }
    RasterState {
      gl,
      renderer,
      binding,
      robustness,
      device,
      simulated_loss: false,
      pending_reset: None,
      awaiting_resync: false,
      adopted_snapshots: HashSet::new(),
      surface_size,
      samplers,
      pass_timer,
      limits,
      offscreen_rig: gl::OffscreenRig::new(),
      last_size: ISize::new(0, 0),
      sink,
      window_target: None,
      patch_layer: None,
      patch_layer_oversized: 0,
      present_failures: 0,
      slow_frame_log: None,
      last_frame_gpu_micros: None,
      frame_fold: gl::FrameFold::default(),
      frame_timestamps: crate::frame_timestamps::FrameTimestamps::new(),
      fence_wait_log: None,
      gl_error_log: None,
      stats,
      timing: FrameTiming::new(),
      demand_latch: None,
      present_fences: std::collections::VecDeque::new(),
      guilty_resets: std::collections::VecDeque::new(),
      slice_bounds: HashSet::new(),
      staging: gl::UploadStaging::new(),
      textures: HashMap::new(),
      yuv_latches: HashMap::new(),
      camera_taps: HashMap::new(),
      window_taps: HashMap::new(),
      jobs: jobs::GpuJobs::new(pack_readback),
      shaders: HashMap::new(),
      node_shader_passes: 0,
      node_shader_issue_micros: 0,
      node_shader_exec_micros: 0,
      node_shader_vertices: 0,
      target_depths: HashMap::new(),
      depth_owners: HashMap::new(),
      programs: HashMap::new(),
      paint_shaders: HashMap::new(),
      render_pipelines: HashMap::new(),
      stages: HashMap::new(),
      buffers: HashMap::new(),
      dirty: DirtySet::new(),
      force_full_renders: false,
      patch_headless_window: HeadlessPatch::Off,
      window_target_held: false,
      regions: HashMap::new(),
      window_shader: None,
      overlay: None,
      copy_program: None,
      tile_clear_program: None,
      content_dirty: true,
      pass_only_frames: 0,
      damage: DamageTracker::new(),
      tx,
      wake,
      gpu_paused_at: None,
      gpu_held: 0,
      gpu_frames_dropped: 0,
      draining: false,
      drain_until: None,
      activity: "idle",
      activity_started: std::time::Instant::now(),
      activity_ended: None,
    }
  }

  /// The thread loop: block for the next command, drain everything queued
  /// behind it, execute in order. In interactive mode only the newest queued
  /// Frame draws (superseded frames drop); the commands between frames still
  /// apply in order, so state is never sampled out of sequence. Exits when the
  /// UI thread drops its sender or the main loop stops receiving frames.
  /// The GPU gate's checkpoint (gpu_gate.rs), at the top of every command
  /// (`in_hand`) and on the DID drain's poll (None). Under a closing gate
  /// (the DID drain):
  /// - a Frame in hand: pause now, holding it;
  /// - the GpuPause nudge, or nothing in hand: pause when the UI thread is
  ///   not inside a batch, or once the drain's bound has passed; otherwise
  ///   start (or go on with) the drain, in which the commands that arrive
  ///   execute (the batch's requests: GPU work is still legal inside the
  ///   platform callback the main thread holds open);
  /// - any other command: execute it.
  ///
  /// A pause drains the GPU (`pause_gpu`), acknowledges, and parks until
  /// the gate opens (the held commands then run in order) or the process
  /// stops (every command refused, no GL).
  fn gate_checkpoint(&mut self, in_hand: Option<&RasterCmd>) {
    if self.draining {
      return;
    }
    // Closed is reached only from here; met at the top of a command it is
    // treated like Closing.
    if !matches!(gpu_gate::state(), GateState::Closing | GateState::Closed) {
      self.drain_until = None;
      return;
    }
    let pause = match in_hand {
      Some(RasterCmd::Frame { .. }) => true,
      Some(RasterCmd::GpuPause) | None => {
        // The bound starts where the main thread's wait does, at the move
        // to Closing, not when this thread reaches the nudge.
        let now = std::time::Instant::now();
        let since = gpu_gate::closing_since().unwrap_or(now);
        let busy = gpu_gate::ui_busy();
        if busy && self.drain_until.is_none() {
          log::debug!("[alloy] GPU pause waits for the UI thread's batch");
        }
        let until = *self.drain_until.get_or_insert(since + gpu_gate::GPU_PAUSE_ACK_TIMEOUT);
        if busy && now >= until {
          log::debug!("[alloy] GPU pause: the UI thread's batch outlasted the drain's bound");
        }
        !busy || now >= until
      }
      Some(_) => false,
    };
    if !pause {
      return;
    }
    self.drain_until = None;
    self.pause_gpu();
    gpu_gate::paused();
    match gpu_gate::wait_open() {
      Wake::Resumed => {
        log::debug!("[alloy] GPU gate open; running the held commands");
      }
      Wake::Stopping => {
        log::debug!("[alloy] GPU gate released for the stop; refusing the held commands");
        self.draining = true;
      }
    }
  }

  /// Record what this thread started doing at `at` (see `activity`).
  pub(super) fn note_activity(&mut self, what: &'static str, at: std::time::Instant) {
    self.activity = what;
    self.activity_started = at;
    self.activity_ended = None;
  }

  /// The resume, at the rebind that opens the gate for frames: one line
  /// with what the pause held (the held count reaches the counters as each
  /// command runs).
  fn note_resumed(&mut self) {
    let held = std::mem::take(&mut self.gpu_held);
    let dropped = std::mem::take(&mut self.gpu_frames_dropped);
    let paused_for = self.gpu_paused_at.take().map_or(0.0, |at| at.elapsed().as_secs_f32());
    log::info!(
      "[alloy] GPU resumed after {paused_for:.1} s: {held} held commands run, {dropped} frames dropped during resume"
    );
  }

  /// The thread's stop (RasterCmd::Stop, see threads::stop_raster): every
  /// command queued ahead has executed, so nothing is drawing. Answer, then
  /// park for the rest of the process with the context still current. The
  /// GL state is leaked, not dropped: the process ends right after, and
  /// tearing down the renderer and every GL object would be more driver
  /// calls for nothing. Never releases the context and never returns: the
  /// driver faults later if it does (stop_raster has the measurement).
  fn stop(self, reply: mpsc::Sender<()>) -> ! {
    self.stats.queue_depth.fetch_sub(1, Ordering::Release);
    std::mem::forget(self);
    reply.send(()).ok();
    loop {
      std::thread::park();
    }
  }

  pub(crate) fn run(mut self, rx: mpsc::Receiver<RasterCmd>) {
    'outer: loop {
      // A window tap readback in flight is completed at the next frame; when
      // no frame follows (the window went idle) the wait is bounded so the
      // frame still reaches the tap within a refresh period. A parked async
      // job is polled on the same bounded wait.
      // The DID drain (gate_checkpoint): while the UI thread finishes its
      // batch under a closing gate, the wait is a short poll, so the pause
      // follows the batch's end without a command to carry it.
      let first = if !self.draining && self.drain_until.is_some() {
        match rx.recv_timeout(DRAIN_POLL) {
          Ok(cmd) => cmd,
          Err(mpsc::RecvTimeoutError::Timeout) => {
            self.gate_checkpoint(None);
            continue;
          }
          Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
      } else if !self.draining && (self.window_tap_pending() || self.jobs.pollable()) {
        match rx.recv_timeout(Self::pending_wait()) {
          Ok(cmd) => cmd,
          Err(mpsc::RecvTimeoutError::Timeout) => {
            // No GL while the gate is not open for it; a closing gate's
            // nudge is on its way and the pause completes the taps. A
            // parked job is polled again once the gate opens.
            if gpu_gate::gl_allowed() {
              self.complete_window_taps();
              self.poll_gpu_jobs();
            }
            continue;
          }
          Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
      } else {
        match rx.recv() {
          Ok(cmd) => cmd,
          Err(_) => break,
        }
      };
      let batch: Vec<RasterCmd> = std::iter::once(first).chain(rx.try_iter()).collect();
      let last_frame =
        if self.sink.headless() { None } else { batch.iter().rposition(|cmd| matches!(cmd, RasterCmd::Frame { .. })) };
      for (i, cmd) in batch.into_iter().enumerate() {
        // The GPU gate's checkpoint: a closing gate pauses here, between
        // commands, and the command in hand waits with the rest of the
        // queue until the gate opens.
        self.gate_checkpoint(Some(&cmd));
        // Only this thread moves the gate into Closed, so past the
        // checkpoint the gate is open for GL (Open, Resuming) or the main
        // thread closed it since (Closing: work in flight before the
        // acknowledgment, which the next checkpoint drains).
        debug_assert!(self.draining || gpu_gate::state() != GateState::Closed);
        // The stop's drain (gpu_gate::release_for_stop): no GL on the way
        // out. Every command is refused until the stop, which stops; the
        // limits are answered from this thread's cache.
        if self.draining {
          match cmd {
            RasterCmd::Stop { reply: tx } => {
              drop(rx);
              self.stop(tx);
            }
            RasterCmd::Limits { reply: tx } => reply(tx, self.limits),
            other => other.refuse("the raster thread is stopping"),
          }
          self.stats.queue_depth.fetch_sub(1, Ordering::Release);
          continue;
        }
        if gpu_gate::state() == GateState::Resuming
          && !matches!(cmd, RasterCmd::Frame { .. } | RasterCmd::RebindWindowSurface | RasterCmd::GpuPause)
        {
          self.gpu_held += 1;
          self.stats.gpu_held_commands.fetch_add(1, Ordering::Relaxed);
        }
        if cmd.invalidates_resolved_content() {
          self.content_dirty = true;
        }
        // A recovered context awaiting the UI thread's resync refuses what
        // was made for the dead one (see RasterCmd::carries_handles); a
        // refused frame keeps its damage for the frame that follows.
        if self.awaiting_resync && cmd.carries_handles() {
          if let RasterCmd::Frame { damage, .. } = &cmd {
            self.damage.fold(*damage);
          }
          cmd.refuse("GPU context restored; awaiting the frame producer's resync");
          self.stats.queue_depth.fetch_sub(1, Ordering::Release);
          continue;
        }
        // Frames are excluded from cmd_micros (see RasterStats); everything
        // else the loop executes is otherwise invisible to timing.
        let timed = !matches!(cmd, RasterCmd::Frame { .. });
        let cmd_start = std::time::Instant::now();
        self.note_activity(
          match cmd {
            RasterCmd::Frame { .. } => "frame",
            RasterCmd::GpuPause => "the pause nudge",
            RasterCmd::RebindWindowSurface => "the window surface rebind",
            _ => "a command",
          },
          cmd_start,
        );
        self.harvest_pass_timings();
        self.poll_slice_bounds();
        match cmd {
          RasterCmd::Frame { dl, tree_clean, damage, backdrops, present_at, frame } => {
            // A load-shed frame that was not clean still changed the tree:
            // the frame that draws in its place must not skip the resolve.
            if !tree_clean {
              self.content_dirty = true;
            }
            // A shed frame's damage folds into the frame that draws in its
            // place, so its changes still reach the screen; its backdrop
            // panes do not: the drawing frame's tree is the newer, and its
            // panes widen the whole patch (`DamageTracker::route`).
            self.damage.fold(damage);
            if self.sink.headless() || Some(i) == last_frame {
              let mut result = self.frame(dl, &backdrops, present_at, frame);
              if result.is_ok() && std::mem::take(&mut self.simulated_loss) {
                result = Err(FrameExit::ContextLost {
                  detail: "simulated loss (no reset)".to_string(),
                  status: gl::ResetStatus::Unknown,
                });
              }
              match result {
                Ok(()) => {}
                Err(FrameExit::MainGone) => break 'outer,
                // The context is gone: rebuild everything behind the same
                // ids on a fresh one (recover.rs), or end the process the
                // way a confirmed loss always did when that is impossible.
                Err(FrameExit::ContextLost { detail, status }) => {
                  self = match self.recover(detail, status) {
                    Ok(state) => state,
                    Err(e) => {
                      log::error!("[alloy] GPU context lost and not recoverable: {e}; exiting");
                      std::process::exit(1);
                    }
                  };
                }
              }
            }
          }
          RasterCmd::Resync => {
            self.awaiting_resync = false;
          }
          RasterCmd::LoseContext { reply: tx } => {
            let forced = self.robustness.lose_context();
            if forced {
              log::warn!("[alloy] GPU context loss forced (GL_CHROMIUM_lose_context)");
            } else {
              log::warn!("[alloy] GPU context loss simulated (no GL_CHROMIUM_lose_context on this driver)");
              self.simulated_loss = true;
            }
            reply(tx, forced);
          }
          RasterCmd::SetDemandLatch { latch } => {
            self.demand_latch = Some(latch);
          }
          RasterCmd::RebindWindowSurface => {
            // Event-driven (return-to-visible): the window is back, and a
            // failure recorded against the surface that died with the
            // background (a frame in flight at pause) is stale evidence;
            // reset so the exit threshold cannot misfire across a
            // background/resume. The rebind is GL, run while Resuming; the
            // gate then opens for frames (gpu_gate.rs), so frames queued
            // from here on draw again.
            if self.rebind_window_surface() {
              self.present_failures = 0;
            }
            if gpu_gate::state() == GateState::Resuming {
              let next = gpu_gate::rebound();
              self.note_resumed();
              // A close that came while Resuming lands here: the thread may
              // go idle after the rebind, so it is not left for a command
              // that may never come.
              if next == GateState::Closing {
                self.gate_checkpoint(None);
              }
            }
          }
          RasterCmd::GpuPause => {}
          RasterCmd::CreateTexture { id, width, height, pixels, sampler, format, label, reply: tx } => {
            reply(tx, self.create_texture(id, width, height, &pixels, sampler, format, label));
          }
          RasterCmd::CreateCubeTexture { id, size, faces, sampler, format, label, reply: tx } => {
            reply(tx, self.create_cube_texture(id, size, &faces, sampler, format, label));
          }
          RasterCmd::UpdateTexture { id, pixels } => {
            if let Err(e) = self.update_texture(id, &pixels) {
              log::warn!("[alloy] texture update failed: {e}");
            }
          }
          RasterCmd::UpdateTextureRects { id, rects } => {
            if let Err(e) = self.update_texture_rects(id, &rects) {
              log::warn!("[alloy] texture rect update failed: {e}");
            }
          }
          RasterCmd::CreateVolumeTexture {
            id,
            shape,
            width,
            height,
            depth,
            pixels,
            sampler,
            format,
            label,
            reply: tx,
          } => {
            reply(tx, self.create_volume_texture(id, shape, width, height, depth, &pixels, sampler, format, label));
          }
          RasterCmd::UpdateTextureBox { id, box_ } => {
            if let Err(e) = self.update_texture_box(id, &box_) {
              log::warn!("[alloy] texture box update failed: {e}");
            }
          }
          RasterCmd::AttachCameraTap { id, tap, uploaded_seq } => {
            self.camera_taps.insert(id, CameraTapEntry { tap, uploaded_seq });
          }
          RasterCmd::AttachWindowTap { id, tap, rect, size, reply: tx } => {
            reply(tx, self.attach_window_tap(id, tap, rect, size));
          }
          RasterCmd::SetWindowTapRect { id, rect } => {
            self.set_window_tap_rect(id, rect);
          }
          RasterCmd::DetachWindowTap { id } => {
            self.detach_window_tap(id);
          }
          RasterCmd::AttachYuvLatch { id, latch, sets, frame_size } => {
            self.yuv_latches.insert(id, YuvLatchEntry { latch, sets, front: 0, frame_size });
          }
          RasterCmd::CreateShaderTexture {
            id,
            width,
            height,
            fragment_src,
            header,
            params,
            textures,
            sampler,
            label,
            reply: tx,
          } => {
            reply(
              tx,
              self.create_shader_texture(id, width, height, &fragment_src, header, &params, textures, sampler, label),
            );
          }
          RasterCmd::CreatePipelineTexture { id, spec, reply: tx } => {
            reply(tx, self.create_pipeline_texture(id, spec));
          }
          RasterCmd::CreateShaderTextureAsync {
            id,
            width,
            height,
            fragment_src,
            header,
            params,
            textures,
            sampler,
            label,
            done,
          } => {
            let target = targets::FusedTarget::Fragment { width, height, params, textures, sampler, label };
            self.create_shader_texture_async(id, &fragment_src, header, target, done);
          }
          RasterCmd::CreatePipelineTextureAsync { id, spec, done } => {
            self.create_pipeline_texture_async(id, spec, done);
          }
          RasterCmd::CompileStage { id, stage, source, header, reply: tx } => {
            let result = crate::gl::compile_stage(&self.gl, stage, &source, header).map(|shader| {
              self.stages.insert(id, shader);
            });
            reply(tx, result);
          }
          RasterCmd::LinkProgram { id, vertex, fragment, label, reply: tx } => {
            reply(tx, self.link_program(id, vertex, fragment, label));
          }
          RasterCmd::CompileFragmentProgram { id, source, header, label, reply: tx } => {
            reply(tx, self.compile_fragment_program(id, &source, header, label));
          }
          RasterCmd::CompileStageAsync { id, stage, source, header, done } => {
            self.compile_stage_async(id, stage, &source, header, done);
          }
          RasterCmd::LinkProgramAsync { id, vertex, fragment, label, done } => {
            self.link_program_async(id, vertex, fragment, label, done);
          }
          RasterCmd::CompileFragmentProgramAsync { id, source, header, label, done } => {
            self.compile_fragment_program_async(id, &source, header, label, done);
          }
          RasterCmd::SetGpuJobMode { mode } => {
            self.jobs.mode = mode;
          }
          RasterCmd::DestroyStage { id } => match self.stages.remove(&id) {
            Some(stage) => crate::gl::delete_stage(&self.gl, stage.shader),
            None => {
              self.jobs.mark(crate::gpu::jobs::JobSpace::Stage, id);
            }
          },
          RasterCmd::CreateRenderPipeline { id, program, desc, label, reply: tx } => {
            reply(tx, self.create_render_pipeline(id, program, desc, label));
          }
          RasterCmd::DestroyRenderPipeline { id } => {
            if let Some(pipeline) = self.render_pipelines.remove(&id) {
              release_pipeline(&self.gl, pipeline);
            }
          }
          RasterCmd::CreateShaderTarget { id, spec, entry, reply: tx } => {
            reply(tx, self.create_shader_target(id, spec, entry));
          }
          RasterCmd::CreateDrawTarget { id, depth_id, spec, depth, format, reply: tx } => {
            reply(tx, self.create_draw_target(id, depth_id, spec, depth, format));
          }
          RasterCmd::CreateCubeDrawTarget { id, size, spec, depth, format, reply: tx } => {
            reply(tx, self.create_cube_draw_target(id, size, spec, depth, format));
          }
          RasterCmd::CreateSubTarget { id, parent, x, y, spec, reply: tx } => {
            reply(tx, self.create_sub_target(id, parent, x, y, spec));
          }
          RasterCmd::SetTargetRect { id, x, y, width, height } => {
            let parent = self.shaders.get(&id).and_then(|s| s.region().map(|r| r.parent));
            match (self.shaders.get_mut(&id), parent) {
              (Some(shader), Some(parent)) => {
                if let Err(e) = shader.set_region_rect(x, y, width, height) {
                  log::warn!("[alloy] set target rect failed: {e}");
                }
                self.dirty.insert(parent);
              }
              _ => log::warn!("[alloy] set target rect failed: target {id} is not a sub-target"),
            }
          }
          RasterCmd::AddDraw { target, draw, entry, before } => {
            if let Err(e) = self.add_draw(target, draw, entry, before) {
              log::warn!("[alloy] add draw failed: {e}");
            }
          }
          RasterCmd::SetStandIns { target, host, breaks, dirt } => {
            self.stand_in_write(target, "stand-in breaks", |_, shader| shader.set_entry_breaks(host, breaks));
            self.damage_target(target, dirt);
          }
          RasterCmd::DamageTarget { target, dirt } => self.damage_target(target, dirt),
          RasterCmd::SetDrawOrder { target, order } => {
            self.entry_write(target, "draw reorder", |_, shader| shader.set_entry_order(&order));
          }
          RasterCmd::RemoveDraw { target, draw } => {
            self.entry_write(target, "draw removal", |gl, shader| shader.remove_entry(gl, draw));
          }
          RasterCmd::UpdateDrawParams { target, draw, params } => {
            self.draw_write(target, draw, "draw params update", |_, shader| shader.merge_entry_params(draw, &params));
          }
          RasterCmd::PlaceDraws { target, placements } => {
            self.entry_write(target, "draw placement", |_, shader| shader.place_entries(&placements));
          }
          RasterCmd::ShiftDrawParams { target, draws, name, delta } => {
            self.entry_write(target, "draw origin shift", |_, shader| shader.shift_entry_params(&draws, &name, delta));
          }
          RasterCmd::UpdateTargetParams { target, params } => {
            self.entry_write(target, "target params update", |_, shader| shader.merge_shared_params(&params));
          }
          RasterCmd::UpdateTargetTextures { target, textures } => {
            self.entry_write(target, "target texture rebind", |_, shader| shader.merge_shared_bindings(&textures));
          }
          RasterCmd::UpdateDrawTextures { target, draw, textures } => {
            self
              .draw_write(target, draw, "draw texture rebind", |_, shader| shader.set_entry_bindings(draw, &textures));
          }
          RasterCmd::SetDrawRange { target, draw, range } => {
            self.draw_write(target, draw, "draw range update", |_, shader| shader.set_entry_draw(draw, range));
          }
          RasterCmd::SetDrawBuffers { target, draw, ids } => {
            let buffers = resolve_entry_buffers(&self.buffers, ids);
            match draw {
              Some(d) => self
                .draw_write(target, d, "draw buffer swap", |gl, shader| shader.set_entry_buffers(gl, draw, buffers?)),
              None => {
                self.entry_write(target, "draw buffer swap", |gl, shader| shader.set_entry_buffers(gl, draw, buffers?))
              }
            }
          }
          RasterCmd::DestroyProgram { id } => match self.programs.remove(&id) {
            Some(program) => release_program(&self.gl, program),
            None => {
              self.jobs.mark(crate::gpu::jobs::JobSpace::Program, id);
            }
          },
          RasterCmd::CreatePaintShader { id, source, label, reply: tx } => {
            reply(tx, self.create_paint_shader(id, source, label));
          }
          RasterCmd::CreatePaintShaderAsync { id, source, label, done } => {
            self.create_paint_shader_async(id, source, label, done);
          }
          RasterCmd::DestroyPaintShader { id } => {
            if self.paint_shaders.remove(&id).is_none() {
              self.jobs.mark(crate::gpu::jobs::JobSpace::PaintShader, id);
            }
          }
          RasterCmd::SetWindowShader { shader } => {
            self.set_window_shader(shader);
          }
          RasterCmd::SetOverlay { overlay } => {
            self.set_overlay(overlay);
          }
          RasterCmd::UpdateShaderParams { id, params } => {
            self.entry_write(id, "shader params update", |_, shader| {
              shader.merge_params(&params);
              Ok(())
            });
          }
          RasterCmd::UpdateShaderTextures { id, textures } => {
            self.entry_write(id, "shader texture rebind", |_, shader| shader.set_sampler_bindings(&textures));
          }
          RasterCmd::ResizeShaderTexture { id, width, height, samples, reply: tx } => {
            reply(tx, self.resize_shader_texture(id, width, height, samples));
          }
          RasterCmd::SetTextureSampling { id, sampler } => {
            if let Err(e) = self.set_texture_sampling(id, sampler) {
              log::warn!("[alloy] texture sampling change failed: {e}");
            }
          }
          RasterCmd::SetDraw { id, range } => {
            self.entry_write(id, "draw update", |_, shader| shader.set_draw(range));
          }
          RasterCmd::RenderTarget { id, face, level } => {
            self.render_target_now(id, face, level);
          }
          RasterCmd::ShowVideo { shown } => {
            self.show_video(&shown);
          }
          RasterCmd::CopyTexture { src, dst } => {
            // Observes src's pixels, so flush first (the same rule as
            // RenderTarget); the copy itself then seeds dst into the dirty
            // set inside the helper. A copy of an unshown video output
            // takes its parked frame, its current one: upload it first.
            self.latch_held_video(src);
            self.flush_dirty();
            if let Err(e) = self.copy_texture(src, dst) {
              log::warn!("[alloy] texture copy failed: {e}");
            }
          }
          RasterCmd::AdoptTexture { id, texture, width, height } => {
            let label = Some("snapshot".to_string());
            self.adopted_snapshots.insert(id);
            self.textures.insert(
              id,
              GpuTexture {
                gl_texture: texture.gl_name(),
                width,
                height,
                depth: 1,
                shape: TextureShape::D2,
                sampler: SamplerState::default(),
                format: TextureFormat::Rgba8,
                label,
              },
            );
            self.dirty.insert(id);
          }
          RasterCmd::DestroyTexture { id } => {
            self.release_texture(id);
            self.dirty.remove(&id);
            // The depth texture goes with its target (its name is
            // renderer-owned like the color, so removal is bookkeeping).
            if let Some(depth_id) = self.target_depths.remove(&id) {
              self.textures.remove(&depth_id);
              self.depth_owners.remove(&depth_id);
            }
            // A parent takes its sub-targets with it; a sub-target leaves
            // its parent's group list and dirties the parent, whose next
            // full render clears the rectangle it drew.
            for tile in self.regions.remove(&id).unwrap_or_default() {
              self.dirty.remove(&tile);
              if let Some(shader) = self.shaders.remove(&tile) {
                shader.destroy(&self.gl);
              }
            }
            if let Some(shader) = self.shaders.remove(&id) {
              if let Some(region) = shader.region() {
                if let Some(tiles) = self.regions.get_mut(&region.parent) {
                  tiles.retain(|t| *t != id);
                }
                self.dirty.insert(region.parent);
              }
              shader.destroy(&self.gl);
            }
          }
          RasterCmd::CreateBuffer { id, data, label, reply: tx } => {
            reply(
              tx,
              GpuBuffer::new(&self.gl, &data, label).map(|buffer| {
                self.buffers.insert(id, Rc::new(buffer));
              }),
            );
          }
          RasterCmd::WriteBuffer { id, data, byte_offset } => {
            if let Err(e) = self.write_buffer(id, &data, byte_offset) {
              log::warn!("[alloy] buffer write failed: {e}");
            }
          }
          RasterCmd::WriteBufferLease { id, block, len, recycle } => {
            // The block is exclusively owned here (it moved across the
            // channel), so slicing it is sound. Recycle even on failure -
            // the pool, not this arm, decides a block's fate; a dead UI
            // side just drops it (send failing is shutdown, not an error).
            if let Err(e) = self.write_buffer(id, &block[..len], 0) {
              log::warn!("[alloy] buffer write failed: {e}");
            }
            let _ = recycle.send((id, block));
          }
          RasterCmd::WriteDrawList { target, draw, writes, range, dirt } => {
            self.write_draw_list(target, draw, writes, range, dirt);
          }
          RasterCmd::SetForceFullRenders { on } => {
            self.force_full_renders = on;
          }
          RasterCmd::SetPatchHeadlessWindow { patch } => {
            self.patch_headless_window = patch;
          }
          RasterCmd::ResetDrawGauge { target, draw } => {
            if let Some(shader) = self.shaders.get(&target) {
              shader.reset_draw_gauge(&self.gl, draw);
            }
          }
          RasterCmd::ReadBuffer { id, byte_offset, len, reply: tx } => {
            let result = self
              .buffers
              .get(&id)
              .ok_or_else(|| format!("buffer {id} not found"))
              .and_then(|buffer| buffer.read(&self.gl, byte_offset, len));
            reply(tx, result);
          }
          RasterCmd::DestroyBuffer { id } => {
            if let Some(buffer) = self.buffers.remove(&id) {
              release_buffer(&self.gl, buffer);
            }
          }
          RasterCmd::RasterizeDl { dl, width, height, aa, reply: tx } => {
            self.flush_dirty();
            reply(tx, self.rasterize(&dl, width, height, aa));
          }
          RasterCmd::RasterizeDlInto { dl, texture, width, height, aa, reply: tx } => {
            self.flush_dirty();
            reply(tx, self.rasterize_into(&dl, &texture, width, height, aa));
          }
          RasterCmd::RasterizeDlShaded { dl, width, height, aa, shader, source, output, history, reply: tx } => {
            self.flush_dirty();
            reply(tx, self.rasterize_shaded(&dl, width, height, aa, &shader, source, output, history));
          }
          RasterCmd::RerunNodeShader { shader, source, output, history, width, height } => {
            // Observes its declared registry bindings (and the boundary's
            // retained source), so fresh inputs first - the same
            // pixel-observer rule as RenderTarget. Fire-and-forget: there is
            // no JS call site left, so a failure only warns and the boundary
            // keeps compositing the output's previous pixels.
            self.flush_dirty();
            if let Err(e) = self.node_shader_pass(&shader, &source, Some(output), history.as_ref(), width, height) {
              log::warn!("[alloy] node shader re-run failed: {e}");
            }
          }
          RasterCmd::RasterizeReadback { dl, width, height, reply: tx } => {
            self.flush_dirty();
            // Node captures carry no boundary prop, so they stay at full AA.
            let result = self.rasterize(&dl, width, height, true).and_then(|texture| {
              let size = ISize::new(width as i64, height as i64);
              gl::read_texture_pixels(&self.gl, &texture, size)
              // The intermediate texture drops here, on the context thread;
              // the renderer frees its GL name.
            });
            reply(tx, result);
          }
          RasterCmd::TestDrawInStorage { dl, target, storage, base, aa, reply: tx } => {
            self.flush_dirty();
            let target = ISize::new(target.0 as i64, target.1 as i64);
            let storage = (storage.0 as i32, storage.1 as i32);
            let result = gl::draw_in_storage(&self.gl, &mut self.renderer, &dl, target, storage, base, aa);
            let result = result.map(|(pixels, report)| {
              self.stats.note_draw(report);
              pixels
            });
            reply(tx, result);
          }
          RasterCmd::ReadTexture { texture, width, height, reply: tx } => {
            // A read of an unshown video output takes its parked frame, its
            // current one: upload it first. Anything sampling the output is
            // shown already, so no other read needs it.
            if let Some(id) = self.yuv_output_of(&texture) {
              self.latch_held_video(id);
            }
            self.flush_dirty();
            let size = ISize::new(width as i64, height as i64);
            reply(tx, gl::read_texture_pixels(&self.gl, &texture, size));
          }
          RasterCmd::ReadTextureAsync { texture, width, height, done } => {
            self.read_texture_async(texture, width, height, done);
          }
          RasterCmd::ReadWindow { reply: tx } => {
            let (width, height) = crate::backend::unpack_size(self.surface_size.load(Ordering::Acquire));
            let size = ISize::new(width as i64, height as i64);
            let result = if width == 0 || height == 0 {
              Err("the window has no surface to read".to_string())
            } else {
              self
                .window_framebuffer(size)
                .map(|window| (width, height, gl::flip_rows(gl::read_window_pixels(&self.gl, window, size), size)))
            };
            reply(tx, result);
          }
          RasterCmd::Resources { reply: tx } => {
            reply(tx, self.resources());
          }
          RasterCmd::Limits { reply: tx } => {
            reply(tx, self.limits);
          }
          RasterCmd::Stop { reply: tx } => {
            // The channel closes first, so a blocking command sent after
            // the stop fails instead of waiting on a parked thread.
            drop(rx);
            self.stop(tx);
          }
        }
        // The command is done (a load-shed one counts: it was consumed); the
        // frame-error exit above skips this, but the thread is gone then
        // anyway.
        if timed {
          self.stats.cmd_micros.fetch_add(cmd_start.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
        self.activity_ended = Some(std::time::Instant::now());
        self.stats.queue_depth.fetch_sub(1, Ordering::Release);
      }
    }
  }
}

/// Resolve an entry's buffer ids (layouts and index) against the buffer
/// registry: the Rc clones the entry keeps for its VAO's lifetime.
/// The draw range itself arrives already resolved and bounds-checked from
/// the UI thread (`resolve_draw_range`), which owns the stride/size mirrors;
/// a miss here means those mirrors diverged.
fn resolve_entry_buffers(buffers: &HashMap<u64, Rc<GpuBuffer>>, ids: BufferIds) -> Result<EntryBuffers, String> {
  let lookup = |id: u64, role: &str| -> Result<Rc<GpuBuffer>, String> {
    buffers.get(&id).cloned().ok_or_else(|| format!("{role} {id} not found"))
  };
  let mut buffers = Vec::new();
  for id in ids.bound() {
    buffers.push((lookup(id, "buffer")?, id));
  }
  let index = match ids.index {
    Some((id, format)) => Some((lookup(id, "index buffer")?, id, format)),
    None => None,
  };
  Ok(EntryBuffers { buffers, index })
}

/// The seam tests/context_loss.rs drives the recovery through: the registry
/// writes the command loop makes inline (a buffer, a compiled stage), and
/// reads of the state the rebuild leaves behind.
#[cfg(test)]
impl RasterState {
  pub(crate) fn test_create_buffer(&mut self, id: u64, data: &[u8], label: Option<String>) -> Result<(), String> {
    let buffer = GpuBuffer::new(&self.gl, data, label)?;
    self.buffers.insert(id, Rc::new(buffer));
    Ok(())
  }

  pub(crate) fn test_compile_stage(
    &mut self,
    id: u64,
    stage: crate::gpu::ShaderStage,
    source: &str,
  ) -> Result<(), String> {
    let compiled = gl::compile_stage(&self.gl, stage, source, true)?;
    self.stages.insert(id, compiled);
    Ok(())
  }

  pub(crate) fn awaiting_resync(&self) -> bool {
    self.awaiting_resync
  }

  pub(crate) fn is_dirty(&self, id: u64) -> bool {
    self.dirty.contains(&id)
  }

  pub(crate) fn texture_name(&self, id: u64) -> Option<glow::Texture> {
    self.textures.get(&id).map(|t| t.gl_texture)
  }

  pub(crate) fn buffer_name(&self, id: u64) -> Option<glow::Buffer> {
    self.buffers.get(&id).map(|b| b.vbo)
  }
}
