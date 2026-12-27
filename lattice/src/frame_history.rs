use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use alloy::rendertree::counters::LayoutCounters;
use alloy::{RasterCounters, TargetCounters};

/// Frames kept: ~10 s at 60 Hz. A query summarizes a window of at most this
/// many recent rebuilds; older frames fall off the ring.
const CAPACITY: usize = 600;

/// Longest window a query may ask for, in ms; a longer ask is clamped so the
/// answer never silently covers less than it claims (the ring is bounded).
pub const WINDOW_MAX_MS: f64 = 10_000.0;

/// How far back a stats query looks: a span of wall time, or the last n
/// frames that changed the picture. Records are stamped with wall time, so a
/// time window keeps expiring while the app's clock is paused and frames are
/// stepped by hand; the frame count is the window for that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Window {
  Ms(f64),
  Frames(usize),
}

impl Window {
  /// The ask the ring can honor: a span up to WINDOW_MAX_MS, a count of one
  /// to CAPACITY frames.
  pub fn clamped(self) -> Window {
    match self {
      Window::Ms(ms) => Window::Ms(ms.clamp(0.0, WINDOW_MAX_MS)),
      Window::Frames(n) => Window::Frames(n.clamp(1, CAPACITY)),
    }
  }
}

/// Milliseconds on the client's monotonic clock (process origin). Stamped on
/// every record and reported in the stats payload as `timeMs`, so two
/// samples can be differenced without trusting the caller's wall clock.
pub fn now_ms() -> f64 {
  static ORIGIN: OnceLock<Instant> = OnceLock::new();
  ORIGIN.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// One fully rebuilt frame's JS-thread cost and activity, raw. The EMAs in
/// overlay::Stats give a stable number to watch; these give the frame that
/// hurt. `total_ms` is the JS-thread critical path (render handler + layout +
/// post-layout + paint + hover), the figure a slow frame is judged by.
#[derive(Clone, Default)]
pub struct FrameRecord {
  pub at_ms: f64,
  pub frame: u64,
  /// Refresh period the frame was judged against (ms); `total_ms` beyond it
  /// is a slow frame.
  pub period_ms: f32,
  pub js_ms: f32,
  pub layout_ms: f32,
  pub post_ms: f32,
  pub paint_ms: f32,
  pub hover_ms: f32,
  pub total_ms: f32,
  /// How often the post-layout handlers ran in the frame: once, and again
  /// for each time they changed the layout or an observed size or offset.
  /// 0 for a frame without a rebuild.
  pub post_rounds: u32,
  /// The rounds reached their bound with work left for the next frame.
  pub post_stopped: bool,
  pub counters: LayoutCounters,
  pub nodes_painted: u32,
  /// Backdrop panels re-filtered ahead of a fading ancestor's opacity group
  /// (see rendertree composite PaintStats); with nodes_painted, the paint
  /// activity of the frame, which the latest-frame stats lose on a reuse.
  pub backdrops_prepainted: u32,
  /// The UI-thread wall time of the frame's snapshot rasters (ms, see
  /// PaintStats): what the blocking round trips to the raster thread cost
  /// the frame.
  pub snapshot_raster_ms: f32,
  /// The window area the frame damaged, in logical px^2 (PaintStats): the
  /// paint walk's, or what a reused frame's content writes resolved to.
  pub damage_px: f32,
  /// The raster counters as they stood when the frame was recorded; two
  /// records give a rate over the frames between them.
  pub raster: RasterCounters,
  /// The per-target pass counters as the raster thread had last published
  /// them (a shared snapshot, one Arc clone per record); two records give
  /// each target's passes, time and vertices over the frames between them.
  pub targets: Arc<Vec<TargetCounters>>,
  /// The residency gate's region enters as the frame was recorded
  /// (`Spatial::region_traffic`): cumulative, so two records give the
  /// window's.
  pub region_enters: u64,
  /// The residency gate's region leaves as the frame was recorded, like
  /// `region_enters`: cumulative, so two records give the window's.
  pub region_leaves: u64,
  /// Snapshot captures serviced in the frame's paint (a blocking readback
  /// each): a frame with any is tooling time, kept out of the window's
  /// timing figures and counted in `capture_frames` instead.
  pub captures: u32,
}

/// Summary of the rebuilt frames inside a query window (see `summarize`).
pub struct WindowSummary {
  /// The span the summary reaches back from the query instant (ms): the
  /// asked span for a time window, the oldest record's age for a count.
  pub window_ms: f64,
  /// The count asked for, for a frame-count window.
  pub window_frames: Option<usize>,
  pub frames: usize,
  pub p50_ms: f32,
  pub p95_ms: f32,
  pub max_ms: f32,
  pub slow_frames: usize,
  /// Frames a snapshot capture stalled, left out of the percentiles,
  /// `slow_frames` and `worst` (all of them count when nothing else is
  /// in the window).
  pub capture_frames: usize,
  pub worst: FrameRecord,
  /// Backdrop panels re-filtered under a fading group, summed over the
  /// window: nonzero means a glass fade ran, whichever frame was worst.
  pub backdrops_prepainted: u32,
  /// Texts whose glyph record the paint walk remade, summed over the
  /// window: how often the window's frames remade text (a shaping change,
  /// a new raster scale, an atlas move; a recolor is not one), where the
  /// latest rebuild's `paintOps` shows one frame.
  pub text_rasters: u32,
  /// The most post-layout rounds a frame of the window took, and how many
  /// of its frames stopped at the bound with work left.
  pub post_rounds_max: u32,
  pub post_stopped: usize,
  /// The widest paint walk in the window.
  pub nodes_painted_max: u32,
  /// The UI-thread wall time of the snapshot rasters, summed over the
  /// window's frames (ms). Beside the raster thread's command time over the
  /// same span (`raster_rates.cmd_ms_per_sec`), it says how much of a
  /// raster's cost is the wait and how much the work.
  pub snapshot_raster_ms: f64,
  /// The window area damaged, summed over the window's frames (logical
  /// px^2): over one frame, that frame's damage, where the latest-frame
  /// `damagePx` reads 0 as soon as a skipped frame follows.
  pub damage_px: f64,
  /// Region enters and leaves the residency gate delivered between the
  /// window's first and last record (0 with one record).
  pub region_enters: u64,
  pub region_leaves: u64,
  /// Rates over the window's span, derived from the raster samples of its
  /// first and last record; per-frame figures divide by the frames presented
  /// between them (the frame index), not by rebuilds. None with fewer than
  /// two records.
  pub raster_rates: Option<RasterRates>,
  /// Per target that rendered inside the window, its share of the passes
  /// (see TargetRates); empty with fewer than two records.
  pub target_rates: Vec<TargetRates>,
}

/// One target's passes over a window, per presented frame: which of a
/// scene, its views, a shadow atlas and a probe is the expensive one, in one
/// read instead of an ablation (okf/done/gpu-per-target-pass-attribution.md).
pub struct TargetRates {
  pub id: u64,
  pub label: Option<String>,
  pub passes_per_frame: f32,
  pub issue_ms_per_frame: f32,
  /// None on a context without timer queries.
  pub exec_ms_per_frame: Option<f32>,
  /// Vertices (indices on an indexed draw) submitted per presented frame.
  pub vertices_per_frame: f32,
}

pub struct RasterRates {
  /// Presents missed while a next frame was demanded, over the window: the
  /// direct jank count (a repeated frame that every average hides). A count,
  /// not a rate - one miss is one visible hitch.
  pub missed_presents: u64,
  pub fence_timeouts_per_sec: f32,
  pub passes_per_frame: f32,
  pub pass_issue_ms_per_frame: f32,
  /// None when the client's GL context has no timer queries.
  pub pass_exec_ms_per_frame: Option<f32>,
  pub frame_exec_ms_per_frame: Option<f32>,
  /// The quads the renderer wrote and the instanced draw calls it made per
  /// presented frame, over every draw on the raster thread in the window
  /// (the frame, patches, offscreen rasters).
  pub renderer_instances_per_frame: f32,
  pub renderer_draw_calls_per_frame: f32,
  /// The path meshes the renderer drew and the meshes it tessellated (its
  /// mesh cache's misses) per presented frame, over the same draws: a
  /// retained screen of paths tessellates 0 per frame.
  pub renderer_meshes_per_frame: f32,
  pub renderer_tessellated_per_frame: f32,
  /// The layers the renderer drew offscreen (a group fade, a backdrop, a
  /// blend or a blur), those of them drawn ahead of the frame they
  /// composite into, the render passes the layers took (an atlas shared by
  /// the layers drawn ahead at one nesting level counts one) and the blur
  /// render passes it ran per presented frame.
  pub renderer_layers_per_frame: f32,
  pub renderer_layers_ahead_per_frame: f32,
  pub renderer_layer_passes_per_frame: f32,
  pub renderer_blur_passes_per_frame: f32,
  /// The resolves of the frame the backdrop layers took per presented
  /// frame, one per group of panes captured together: a break of the
  /// frame's render pass each.
  pub renderer_captures_per_frame: f32,
  pub cmd_ms_per_sec: f32,
  /// The window's wall time per presented frame (ms): the span between its
  /// first and last record over the presents between them. The denominator
  /// of the GPU share, not the tick period: presents run behind the demand
  /// gate, ticks do not.
  pub present_ms: f32,
}

impl RasterRates {
  /// GPU busy over the window, percent: the window draw plus the shader
  /// passes per presented frame against the present interval (the HUD's GPU
  /// line, the one figure there that is not JS-thread work; near 100 the
  /// GPU is the bottleneck whatever the phases say). None without the frame
  /// timing source (a context with no timer queries, or one whose driver
  /// failed the attribution self-test).
  pub fn gpu_share_pct(&self) -> Option<f32> {
    let exec = self.frame_exec_ms_per_frame? + self.pass_exec_ms_per_frame.unwrap_or(0.0);
    (self.present_ms > 0.0).then_some(exec / self.present_ms * 100.0)
  }
}

/// Bounded ring of the most recent frames that changed the picture (a tree
/// rebuild, or GPU content presented through a reused display list),
/// written once per such frame by the draw loop and read by the stats
/// query. Cheap on the hot path: one fixed-size push under a lock
/// nobody else contends for.
pub struct FrameHistory {
  ring: VecDeque<FrameRecord>,
}

impl FrameHistory {
  pub fn new() -> Self {
    FrameHistory { ring: VecDeque::with_capacity(CAPACITY) }
  }

  pub fn push(&mut self, record: FrameRecord) {
    if self.ring.len() == CAPACITY {
      self.ring.pop_front();
    }
    self.ring.push_back(record);
  }

  /// What the ring holds, for a query that found nothing in its window:
  /// the record count and the ages (ms before `now_ms`) of the oldest and
  /// the newest record. None for an empty ring.
  pub fn reach(&self, now_ms: f64) -> Option<(usize, f64, f64)> {
    let oldest = self.ring.front()?;
    let newest = self.ring.back()?;
    Some((self.ring.len(), now_ms - oldest.at_ms, now_ms - newest.at_ms))
  }

  /// Summarize the frames inside `window` (clamped, see Window::clamped) as
  /// of `now_ms`. None when no frame falls inside it: an idle app changes
  /// nothing, and "no frames" must read differently from "frames, all
  /// fast".
  pub fn summarize(&self, window: Window, now_ms: f64) -> Option<WindowSummary> {
    let (start, window_ms, window_frames) = match window.clamped() {
      Window::Ms(ms) => (self.ring.partition_point(|r| r.at_ms < now_ms - ms), ms, None),
      Window::Frames(n) => {
        let start = self.ring.len().saturating_sub(n);
        let reach = self.ring.get(start).map_or(0.0, |r| now_ms - r.at_ms);
        (start, reach, Some(n))
      }
    };
    let frames: Vec<&FrameRecord> = self.ring.range(start..).collect();
    if frames.is_empty() {
      return None;
    }
    // The timing figures skip the frames a capture stalled, unless that is
    // every frame in the window.
    let capture_frames = frames.iter().filter(|r| r.captures > 0).count();
    let timed: Vec<&FrameRecord> = if capture_frames == frames.len() {
      frames.clone()
    } else {
      frames.iter().copied().filter(|r| r.captures == 0).collect()
    };
    let mut totals: Vec<f32> = timed.iter().map(|r| r.total_ms).collect();
    totals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pct = |p: f32| totals[((totals.len() - 1) as f32 * p).round() as usize];
    let worst = (*timed
      .iter()
      .max_by(|a, b| a.total_ms.partial_cmp(&b.total_ms).unwrap_or(std::cmp::Ordering::Equal))
      .expect("non-empty window"))
    .clone();
    let slow_frames = timed.iter().filter(|r| r.total_ms > r.period_ms).count();
    let mut target_rates = Vec::new();
    let raster_rates = match (frames.first(), frames.last()) {
      (Some(first), Some(last)) if frames.len() >= 2 && last.at_ms > first.at_ms => {
        let span_s = ((last.at_ms - first.at_ms) / 1000.0) as f32;
        let n = last.frame.saturating_sub(first.frame).max(1) as f32;
        let d = |a: u64, b: u64| b.saturating_sub(a) as f32;
        let exec_per_frame = |a: Option<u64>, b: Option<u64>| match (a, b) {
          (Some(a), Some(b)) => Some(d(a, b) / 1000.0 / n),
          _ => None,
        };
        // Each target the last record knows, against its counters at the
        // first record (zero when it did not exist yet: its counters
        // started there); targets without a pass in the window are left out.
        for t in last.targets.iter() {
          let base = first.targets.iter().find(|b| b.id == t.id);
          let passes = d(base.map_or(0, |b| b.passes), t.passes);
          if passes == 0.0 {
            continue;
          }
          target_rates.push(TargetRates {
            id: t.id,
            label: t.label.clone(),
            passes_per_frame: passes / n,
            issue_ms_per_frame: d(base.map_or(0, |b| b.pass_issue_micros), t.pass_issue_micros) / 1000.0 / n,
            exec_ms_per_frame: exec_per_frame(base.map_or(Some(0), |b| b.pass_exec_micros), t.pass_exec_micros),
            vertices_per_frame: d(base.map_or(0, |b| b.vertices), t.vertices) / n,
          });
        }
        Some(RasterRates {
          missed_presents: last.raster.missed_presents.saturating_sub(first.raster.missed_presents),
          fence_timeouts_per_sec: d(first.raster.fence_timeouts, last.raster.fence_timeouts) / span_s,
          passes_per_frame: d(first.raster.passes, last.raster.passes) / n,
          pass_issue_ms_per_frame: d(first.raster.pass_issue_micros, last.raster.pass_issue_micros) / 1000.0 / n,
          pass_exec_ms_per_frame: exec_per_frame(first.raster.pass_exec_micros, last.raster.pass_exec_micros),
          frame_exec_ms_per_frame: exec_per_frame(first.raster.frame_exec_micros, last.raster.frame_exec_micros),
          renderer_instances_per_frame: d(first.raster.renderer_instances, last.raster.renderer_instances) / n,
          renderer_draw_calls_per_frame: d(first.raster.renderer_draw_calls, last.raster.renderer_draw_calls) / n,
          renderer_meshes_per_frame: d(first.raster.renderer_meshes, last.raster.renderer_meshes) / n,
          renderer_tessellated_per_frame: d(first.raster.renderer_tessellated, last.raster.renderer_tessellated) / n,
          renderer_layers_per_frame: d(first.raster.renderer_layers, last.raster.renderer_layers) / n,
          renderer_layers_ahead_per_frame: d(first.raster.renderer_layers_ahead, last.raster.renderer_layers_ahead) / n,
          renderer_layer_passes_per_frame: d(first.raster.renderer_layer_passes, last.raster.renderer_layer_passes) / n,
          renderer_blur_passes_per_frame: d(first.raster.renderer_blur_passes, last.raster.renderer_blur_passes) / n,
          renderer_captures_per_frame: d(first.raster.renderer_captures, last.raster.renderer_captures) / n,
          cmd_ms_per_sec: d(first.raster.cmd_micros, last.raster.cmd_micros) / 1000.0 / span_s,
          present_ms: span_s * 1000.0 / n,
        })
      }
      _ => None,
    };
    Some(WindowSummary {
      window_ms,
      window_frames,
      frames: frames.len(),
      p50_ms: pct(0.5),
      p95_ms: pct(0.95),
      max_ms: *totals.last().expect("non-empty"),
      slow_frames,
      capture_frames,
      worst,
      backdrops_prepainted: frames.iter().map(|r| r.backdrops_prepainted).sum(),
      text_rasters: frames.iter().map(|r| r.counters.text_rasters).sum(),
      post_rounds_max: frames.iter().map(|r| r.post_rounds).max().unwrap_or(0),
      post_stopped: frames.iter().filter(|r| r.post_stopped).count(),
      nodes_painted_max: frames.iter().map(|r| r.nodes_painted).max().unwrap_or(0),
      snapshot_raster_ms: frames.iter().map(|r| r.snapshot_raster_ms as f64).sum(),
      damage_px: frames.iter().map(|r| r.damage_px as f64).sum(),
      region_enters: frames.last().map_or(0, |l| l.region_enters.saturating_sub(frames[0].region_enters)),
      region_leaves: frames.last().map_or(0, |l| l.region_leaves.saturating_sub(frames[0].region_leaves)),
      raster_rates,
      target_rates,
    })
  }
}
