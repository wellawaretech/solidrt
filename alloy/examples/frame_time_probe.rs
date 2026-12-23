//! Desktop frame-time probe: what does a `TIME_ELAPSED` span around the
//! window draw read, and where does a light frame's span pick up the
//! refresh period? (okf/plans/desktop-gpu-frame-time-includes-buffer-wait.md)
//!
//! The probe draws each frame as the raster thread does on a single-sample
//! window: the back buffer's age asked (where EGL lists the extension), a
//! multisampled rig framebuffer drawn, one resolve blit into FBO 0, the
//! swap, a fence after the swap with a flush, a wait on the fence two
//! presents back. The window and the GL surface come from ore, as the
//! raster thread's do (GLES 3.0, swap interval 1).
//!
//! The workload is one covering triangle with the heavy fragment loop of
//! alloy's timer attribution self-test, its iteration count set per load.
//! The reference cost of a load is that draw into the rig inside a
//! `TIME_ELAPSED` query closed by `glFinish` (median of 20), plus the
//! resolve's reference measured the same way into a texture framebuffer
//! (twice for the layer phases, which copy once more). Three loads are set
//! from the references: light (under 1 ms), half (half a period), over
//! (1.3 periods), and for the phases marked so, near (0.9 of a period: a
//! frame that fits).
//!
//! Phases (each: 60 warm-up frames, then 300 measured, at every load; the
//! default run is P, A, A3, DS and G, about two and a half minutes; the
//! others run by name):
//!   P   the product: one span over the rig draw and the resolve into FBO
//!       0, an overlay draw, the flush directly before the swap (also at
//!       near); the phase the verdict is about
//!   A   one span: begin, rig draw, resolve into FBO 0, end (the fault)
//!   A2  A with a glFlush after the rig draw
//!   A3  A with TIMESTAMP marks: S0 before the rig draw, S1 after it, a
//!       scissored one-pixel clear of FBO 0 as the first window command,
//!       S2 after it, the resolve, S3; and Sb before the span's begin, Se
//!       after its end (S2 - S1: the GPU time at the first window command)
//!   B   A, then a glFlush after the span
//!   C   two spans: content (rig draw), window (resolve); no acquire
//!   D1  C with the acquire between the spans: bind FBO 0 only
//!   D2  C with the acquire: a scissored one-pixel clear of FBO 0
//!   D3  C with the acquire: that clear plus a glFlush
//!   CF  C, then a glFlush after the window span
//!   DF  D1, then a glFlush after the window span (the product's rig route)
//!   OF  DF, then an overlay draw into FBO 0 (the flush before it)
//!   OP  D1, the overlay draw, then the glFlush, directly before the swap
//!   L0  a layer route as it was: the rig resolved into a layer and FBO 0
//!       bound again inside the content span, the bind as the acquire, the
//!       layer copied into FBO 0 in the window span, a flush after it
//!   L1  L0 with the layer bound before the content and left bound at the
//!       content span's end (the window shader and patch layer routes now)
//!   LM  L1 with TIMESTAMP marks at each step: begin, rig draw, resolve
//!       into the layer, end and bind FBO 0, the window span
//!   LE  a layer route whose content span ends right after the rig draw,
//!       the resolve into the layer and the bind between the spans
//!   DS  DF with a one-pixel clear of a scratch target (not the window)
//!       after the rig draw, inside the content span, with marks (also at
//!       near): where a saturated GPU adds its time
//! C, D1, D2, D3, CF, DF, LM and LE are the rows that reversed the plan's
//! two-span design (decisions 3 and 4); they stay runnable by name.
//!   G   no query: glFinish, draw, glFinish, the CPU wall between
//! Then a repeat block at the over load: C, D1, CF and DF, interleaved,
//! three rounds, each round a row of its own, so the acquire's effect
//! stands beside its spread.
//!
//! Every row also records the CPU wall of the whole span, of the first FBO
//! 0 command alone and of the swap, the presents per second and its sample
//! count. A row is invalid (no verdict) when the drawable changed during
//! it (the references are then measured again), when an over-load row
//! presents under half the refresh (a hidden window), or when too few
//! frames gave a reading. A light or half row away from the refresh (a
//! hidden window, or a swap that does not block; and a near row) keeps its
//! verdict, marked
//! unpaced. The references are read again at the end; a load whose
//! reference drifted has its lines marked as not standing. A reading is right when, at all
//! three loads, its median is within the larger of 0.5 ms and 15% of the
//! reference, and the light load reads under a quarter of the period.
//!
//! Run (release only; timings from a debug build mean nothing):
//!   cargo run -p alloy --release --example frame_time_probe
//! Phase names as arguments run only those (`-- A A3 G`; `R` is the
//! repeat block); `--fullscreen` asks for desktop (borderless) full screen,
//! not an exclusive mode, and the header prints whether it took effect
//! (the drawable against the display's mode). The window must stay visible, unmoved and unresized,
//! for the whole run; closing it ends the probe.

use glow::HasContext;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

// The probe window's size in logical points: small, the compositor may
// resize it (a tiling one maximizes it) and the probe follows the drawable.
const WINDOW_WIDTH: u32 = 640;
const WINDOW_HEIGHT: u32 = 360;
// Frames presented before anything is measured, so the compositor's first
// configure (a tiling compositor's resize) has landed.
const SETTLE_FRAMES: usize = 60;
// Per phase and load: frames presented unmeasured, then measured.
const WARMUP_FRAMES: usize = 60;
const MEASURED_FRAMES: usize = 300;
// The share of the measured frames that must give a reading for the row
// to get a verdict (the rest dropped by a disjoint event or never
// available).
const MIN_SAMPLE_SHARE: f64 = 0.9;
// How far the presents per second of a light or half load row may lie
// from the refresh rate, as a share of it, before the row is called
// unpaced: a hidden window (SDL waits for an occluded Wayland window) or
// a swap that does not block.
const PACE_TOLERANCE: f64 = 0.1;
// The repeat block's rounds at the over load.
const REPEAT_ROUNDS: usize = 3;
// The smallest difference between two phases' round means the repeat
// block reads as one, beside their round-to-round spread: well above the
// timer's noise, well under the 0.6 to 1.1 ms the acquire moved on the
// desktop first measured.
const EFFECT_FLOOR_MS: f64 = 0.25;
// The share of the refresh under which an over-load row was hidden (an
// occluded Wayland window presents at about a third): the over load itself
// presents at about two thirds.
const OVER_PACE_FLOOR: f64 = 0.5;
// The absolute bound beside REFERENCE_DRIFT_SHARE: a light reference of
// 0.5 ms moves by 0.03 ms on a quiet run.
const REFERENCE_DRIFT_FLOOR_MS: f64 = 0.1;
// How far a load's reference may move between the run's start and its end,
// as a share of it, before the run is called not clean.
const REFERENCE_DRIFT_SHARE: f64 = 0.05;
// The raster thread's present fence depth and wait budget.
const FENCE_DEPTH: usize = 2;
const FENCE_WAIT_NS: i32 = 100_000_000;
// Samples of the rig, the raster thread's window MSAA request.
const RIG_SAMPLES: i32 = 4;
// The overlay draw's edge in pixels: a small window write after the span,
// as the stats overlay or a window tap is.
const OVERLAY_SIZE: i32 = 64;
// Reference measurements: unmeasured repetitions first (clock ramp-up),
// then the median of this many.
const REFERENCE_WARMUP: usize = 10;
const REFERENCE_RUNS: usize = 20;
// The two iteration counts the cost line is fitted through, and the
// ceiling a load's count is clamped to.
const CAL_ITERATIONS_LO: u32 = 16;
const CAL_ITERATIONS_HI: u32 = 256;
const MAX_ITERATIONS: u32 = 1 << 20;
// The light load's target: well under 1 ms of rig plus resolve.
const LIGHT_TARGET_MS: f64 = 0.5;
// The half and over loads' targets, in refresh periods.
const HALF_PERIODS: f64 = 0.5;
const OVER_PERIODS: f64 = 1.3;
// The load just under the period: a frame that fits, where the time a
// saturated GPU adds would show whether it can read as one that does not.
const NEAR_PERIODS: f64 = 0.9;
// The verdict's tolerance: the larger of an absolute and a relative bound
// on the distance from the reference, and the light load's ceiling in
// periods.
const TOLERANCE_MS: f64 = 0.5;
const TOLERANCE_SHARE: f64 = 0.15;
const LIGHT_CEILING_PERIODS: f64 = 0.25;
// The refresh rate assumed when SDL reports none, only to size the loads;
// the printout says it was assumed.
const FALLBACK_REFRESH_HZ: f32 = 60.0;
// How long the end of a phase polls for its last query results after a
// glFinish (a finish does not make every result available on every
// driver: angle finishDoesNotCauseQueriesToBeAvailable), and how often.
const HARVEST_TIMEOUT: Duration = Duration::from_secs(2);
const HARVEST_POLL: Duration = Duration::from_millis(1);
// Percentiles printed beside the median.
const LOW_PERCENTILE: f64 = 0.1;
const HIGH_PERCENTILE: f64 = 0.9;
// GL_GPU_DISJOINT_EXT (EXT_disjoint_timer_query); glow has no constant.
const GPU_DISJOINT_EXT: u32 = 0x8FBB;
// EGL_EXTENSIONS, EGL_DRAW and EGL_BUFFER_AGE_EXT, for the age query
// through EGL's own entry points (resolved through SDL, so no library is
// named here).
const EGL_EXTENSIONS: i32 = 0x3055;
const EGL_DRAW: i32 = 0x3059;
const EGL_BUFFER_AGE_EXT: i32 = 0x313D;
// A marked phase's TIMESTAMP marks per frame (Sb, S0, S1, S2, S3, Se), and
// the steps between them.
const MARKS: usize = 6;
const MARK_STEPS: usize = MARKS - 1;
// The loads by index.
const LIGHT: usize = 0;
const HALF: usize = 1;
const OVER: usize = 2;
const NEAR: usize = 3;
// The loads in the order the tables print them.
const LOAD_ORDER: [usize; 4] = [LIGHT, HALF, NEAR, OVER];

const VERTEX_SRC: &str = "#version 300 es
out vec2 vUV;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  vUV = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

// The attribution self-test's heavy loop (alloy/src/gl/timing.rs), its
// count a uniform so one program serves every load.
const FRAGMENT_SRC: &str = "#version 300 es
precision highp float;
in vec2 vUV;
uniform int uIterations;
out vec4 fragColor;
void main() {
  float acc = 0.0;
  for (int i = 0; i < uIterations; i++) {
    acc += sin(vUV.x + float(i)) * cos(vUV.y + float(i));
  }
  fragColor = vec4(vec3(acc / float(uIterations) + 0.5), 1.0);
}
";

/// How a phase times the frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spans {
  One,
  Two,
  NoQuery,
}

/// The acquire between the content span and the window span.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Acquire {
  None,
  Bind,
  Clear,
  ClearFlush,
}

/// Whether the content is drawn through a layer, and what is bound when
/// the content span ends: FBO 0 again (a helper's restore), the layer
/// (bound before the content, as `bind_content_target` does), or the
/// content span ended right after the rig draw, with the resolve into the
/// layer and the bind of FBO 0 between the spans.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
  None,
  RestoreWindow,
  Keep,
  EarlyEnd,
}

/// The flush that sends the span's end: none, right after the span, or
/// after the frame's last window command, before the swap.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flush {
  None,
  AfterSpan,
  BeforePresent,
}

#[derive(Clone, Copy)]
struct Phase {
  name: &'static str,
  what: &'static str,
  spans: Spans,
  flush_in_content: bool,
  marks: bool,
  acquire: Acquire,
  layer: Layer,
  flush: Flush,
  overlay: bool,
  // A one-pixel clear of a scratch target after the rig draw, inside the
  // content span: a target switch that is not the window.
  scratch: bool,
  // What each step between two TIMESTAMP marks covers (Sb, S0, S1, S2, S3,
  // Se), for a phase with marks.
  mark_steps: [&'static str; MARK_STEPS],
  // Whether the phase also runs at the load near the period.
  near: bool,
  // Whether a run without phase names runs it; the others run by name.
  default: bool,
}

const NO_MARKS: [&str; MARK_STEPS] = ["", "", "", "", ""];

const fn phase(name: &'static str, what: &'static str, spans: Spans, acquire: Acquire, flush: Flush) -> Phase {
  Phase {
    name,
    what,
    spans,
    flush_in_content: false,
    marks: false,
    acquire,
    layer: Layer::None,
    flush,
    overlay: false,
    scratch: false,
    mark_steps: NO_MARKS,
    near: false,
    default: false,
  }
}

const PHASES: [Phase; 19] = [
  Phase {
    overlay: true,
    near: true,
    default: true,
    ..phase(
      "P",
      "the product: one span, an overlay draw, the flush before the swap",
      Spans::One,
      Acquire::None,
      Flush::BeforePresent,
    )
  },
  Phase {
    default: true,
    ..phase("A", "one span over rig draw and resolve, no flush", Spans::One, Acquire::None, Flush::None)
  },
  Phase {
    flush_in_content: true,
    ..phase("A2", "A, flush after the rig draw", Spans::One, Acquire::None, Flush::None)
  },
  Phase {
    marks: true,
    default: true,
    mark_steps: ["S0-Sb begin", "S1-S0 rig draw", "S2-S1 1px clear of FBO 0", "S3-S2 resolve", "Se-S3 end"],
    ..phase("A3", "A, TIMESTAMP marks around a 1px clear of FBO 0", Spans::One, Acquire::None, Flush::None)
  },
  phase("B", "A, flush after the span", Spans::One, Acquire::None, Flush::AfterSpan),
  phase("C", "content span + window span, no acquire", Spans::Two, Acquire::None, Flush::None),
  phase("D1", "C, acquire = bind FBO 0", Spans::Two, Acquire::Bind, Flush::None),
  phase("D2", "C, acquire = 1px scissored clear", Spans::Two, Acquire::Clear, Flush::None),
  phase("D3", "C, acquire = 1px clear + flush", Spans::Two, Acquire::ClearFlush, Flush::None),
  phase("CF", "C, flush after the window span", Spans::Two, Acquire::None, Flush::AfterSpan),
  phase("DF", "D1, flush after the window span (the product's rig route)", Spans::Two, Acquire::Bind, Flush::AfterSpan),
  Phase { overlay: true, ..phase("OF", "DF, then an overlay draw", Spans::Two, Acquire::Bind, Flush::AfterSpan) },
  Phase {
    overlay: true,
    ..phase(
      "OP",
      "D1, an overlay draw, then the flush before the swap",
      Spans::Two,
      Acquire::Bind,
      Flush::BeforePresent,
    )
  },
  Phase {
    layer: Layer::RestoreWindow,
    ..phase(
      "L0",
      "layer route, FBO 0 bound in the content span, bind, flush",
      Spans::Two,
      Acquire::Bind,
      Flush::AfterSpan,
    )
  },
  Phase {
    layer: Layer::Keep,
    ..phase(
      "L1",
      "layer route, layer bound before the content, bind, flush",
      Spans::Two,
      Acquire::Bind,
      Flush::AfterSpan,
    )
  },
  Phase {
    layer: Layer::Keep,
    marks: true,
    mark_steps: [
      "S0-Sb begin",
      "S1-S0 rig draw",
      "S2-S1 resolve into the layer",
      "S3-S2 end, bind FBO 0",
      "Se-S3 begin, copy into FBO 0, end",
    ],
    ..phase("LM", "L1 with TIMESTAMP marks at each step", Spans::Two, Acquire::Bind, Flush::AfterSpan)
  },
  Phase {
    layer: Layer::EarlyEnd,
    ..phase(
      "LE",
      "layer route, content span ended after the rig draw, the resolve into the layer between the spans",
      Spans::Two,
      Acquire::Bind,
      Flush::AfterSpan,
    )
  },
  Phase {
    scratch: true,
    marks: true,
    near: true,
    default: true,
    mark_steps: [
      "S0-Sb begin",
      "S1-S0 rig draw",
      "S2-S1 1px clear of a scratch target",
      "S3-S2 end, bind FBO 0",
      "Se-S3 begin, resolve into FBO 0, end",
    ],
    ..phase(
      "DS",
      "DF with a 1px clear of a scratch target after the rig draw, marks",
      Spans::Two,
      Acquire::Bind,
      Flush::AfterSpan,
    )
  },
  Phase {
    default: true,
    ..phase("G", "no query: finish, draw, finish (CPU wall)", Spans::NoQuery, Acquire::None, Flush::None)
  },
];

/// The repeat block's phases, interleaved per round.
const REPEATED: [&str; 4] = ["C", "D1", "CF", "DF"];

struct Load {
  name: &'static str,
  iterations: u32,
  rig_ms: f64,
  resolve_ms: f64,
}

impl Load {
  /// The reference of `phase` at this load: the rig plus a resolve, and a
  /// second copy for a layer phase whose spans hold both copies.
  fn reference_ms(&self, phase: &Phase) -> f64 {
    let copies = match phase.layer {
      Layer::None | Layer::EarlyEnd => 1.0,
      Layer::RestoreWindow | Layer::Keep => 2.0,
    };
    self.rig_ms + copies * self.resolve_ms
  }
}

/// One measured frame's queries and CPU walls, until its results retire.
struct FrameRecord {
  // The single span (A, A2, A3, B) or the content span (two-span phases).
  first: Option<glow::Query>,
  // The window span of a two-span phase.
  window: Option<glow::Query>,
  // A3's TIMESTAMP marks Sb, S0..S3, Se.
  marks: Option<[glow::Query; MARKS]>,
  cpu_span_ms: f64,
  cpu_first_ms: f64,
  cpu_swap_ms: f64,
  // G's CPU wall between the finishes.
  wall_ms: Option<f64>,
}

#[derive(Default)]
struct Samples {
  reading: Vec<f64>,
  content: Vec<f64>,
  window: Vec<f64>,
  // The GPU clock between consecutive marks (a marked phase).
  steps: [Vec<f64>; MARK_STEPS],
  cpu_span: Vec<f64>,
  cpu_first: Vec<f64>,
  cpu_swap: Vec<f64>,
  dropped_disjoint: usize,
  presents_per_sec: f64,
  fence_timeouts: usize,
  resized: bool,
  gl_error: u32,
  // The row's own reference (the references in force when it ran).
  reference_ms: f64,
  // Why the row gets no verdict; empty when it does.
  invalid: Vec<String>,
  // A light or half row that did not present at the refresh: its verdict
  // is printed, marked with this.
  unpaced: Option<String>,
}

struct Rig {
  width: i32,
  height: i32,
  samples: i32,
  fbo: glow::Framebuffer,
  color: glow::Renderbuffer,
  depth: glow::Renderbuffer,
  // The resolve reference's target, and the layer of the layer phases.
  ref_tex: glow::Texture,
  ref_fbo: glow::Framebuffer,
  // A one-pixel target that is not the window (phase DS).
  scratch_tex: glow::Texture,
  scratch_fbo: glow::Framebuffer,
}

impl Rig {
  fn new(gl: &glow::Context, width: i32, height: i32, samples: i32) -> Result<Rig, String> {
    unsafe {
      let color = gl.create_renderbuffer()?;
      gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
      gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, glow::RGBA8, width, height);
      let depth = gl.create_renderbuffer()?;
      gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
      gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, glow::DEPTH24_STENCIL8, width, height);
      gl.bind_renderbuffer(glow::RENDERBUFFER, None);
      let fbo = gl.create_framebuffer()?;
      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
      gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
      gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_STENCIL_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
      let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
      let ref_tex = gl.create_texture()?;
      gl.bind_texture(glow::TEXTURE_2D, Some(ref_tex));
      gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, width, height);
      gl.bind_texture(glow::TEXTURE_2D, None);
      let ref_fbo = gl.create_framebuffer()?;
      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(ref_fbo));
      gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(ref_tex), 0);
      let ref_status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
      let scratch_tex = gl.create_texture()?;
      gl.bind_texture(glow::TEXTURE_2D, Some(scratch_tex));
      gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, 1, 1);
      gl.bind_texture(glow::TEXTURE_2D, None);
      let scratch_fbo = gl.create_framebuffer()?;
      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scratch_fbo));
      gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(scratch_tex), 0);
      let scratch_status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
      gl.bind_framebuffer(glow::FRAMEBUFFER, None);
      let rig = Rig { width, height, samples, fbo, color, depth, ref_tex, ref_fbo, scratch_tex, scratch_fbo };
      let complete = glow::FRAMEBUFFER_COMPLETE;
      if status != complete || ref_status != complete || scratch_status != complete {
        rig.delete(gl);
        return Err(format!(
          "rig incomplete: {status:#x}, reference target {ref_status:#x}, scratch target {scratch_status:#x}"
        ));
      }
      Ok(rig)
    }
  }

  fn delete(&self, gl: &glow::Context) {
    unsafe {
      gl.delete_framebuffer(self.fbo);
      gl.delete_framebuffer(self.ref_fbo);
      gl.delete_framebuffer(self.scratch_fbo);
      gl.delete_texture(self.scratch_tex);
      gl.delete_renderbuffer(self.color);
      gl.delete_renderbuffer(self.depth);
      gl.delete_texture(self.ref_tex);
    }
  }
}

type EglGetCurrentDisplay = unsafe extern "system" fn() -> *mut std::ffi::c_void;
type EglGetCurrentSurface = unsafe extern "system" fn(i32) -> *mut std::ffi::c_void;
type EglQuerySurface = unsafe extern "system" fn(*mut std::ffi::c_void, *mut std::ffi::c_void, i32, *mut i32) -> u32;
type EglQueryString = unsafe extern "system" fn(*mut std::ffi::c_void, i32) -> *const std::ffi::c_char;

/// The back buffer's age through EGL, asked before the frame as the raster
/// thread asks it (`DamageTracker::route`), and as it does only where the
/// display lists `EGL_EXT_buffer_age` or `EGL_KHR_partial_update`.
struct BufferAge {
  current_display: EglGetCurrentDisplay,
  current_surface: EglGetCurrentSurface,
  query_surface: EglQuerySurface,
}

/// The buffer age query, or why it is not asked.
fn buffer_age(surface: &ore::gl_surface::GlSurface) -> Result<BufferAge, &'static str> {
  let get = |name: &str| {
    let cname = std::ffi::CString::new(name).expect("EGL proc name contains null byte");
    let p = surface.proc_address(&cname);
    (!p.is_null()).then_some(p)
  };
  let (Some(d), Some(s), Some(q), Some(e)) =
    (get("eglGetCurrentDisplay"), get("eglGetCurrentSurface"), get("eglQuerySurface"), get("eglQueryString"))
  else {
    return Err("no EGL entry points");
  };
  // SAFETY: each pointer is the EGL entry point of that name, resolved by
  // SDL's GL loader, and the types above are their EGL 1.4 signatures.
  let (current_display, current_surface, query_surface, query_string) = unsafe {
    (
      std::mem::transmute::<*const std::ffi::c_void, EglGetCurrentDisplay>(d),
      std::mem::transmute::<*const std::ffi::c_void, EglGetCurrentSurface>(s),
      std::mem::transmute::<*const std::ffi::c_void, EglQuerySurface>(q),
      std::mem::transmute::<*const std::ffi::c_void, EglQueryString>(e),
    )
  };
  // SAFETY: plain EGL calls on the calling thread's current binding; the
  // string EGL returns lives as long as the display.
  let extensions = unsafe {
    let display = current_display();
    if display.is_null() {
      return Err("no current EGL display");
    }
    let s = query_string(display, EGL_EXTENSIONS);
    if s.is_null() {
      return Err("no EGL extension string");
    }
    std::ffi::CStr::from_ptr(s).to_string_lossy().into_owned()
  };
  if !extensions.contains("EGL_EXT_buffer_age") && !extensions.contains("EGL_KHR_partial_update") {
    return Err("neither EGL_EXT_buffer_age nor EGL_KHR_partial_update listed");
  }
  Ok(BufferAge { current_display, current_surface, query_surface })
}

impl BufferAge {
  fn age(&self) -> i32 {
    let mut age = 0;
    // SAFETY: plain EGL calls on the calling thread's current binding.
    unsafe {
      let display = (self.current_display)();
      let surface = (self.current_surface)(EGL_DRAW);
      if display.is_null() || surface.is_null() {
        return 0;
      }
      (self.query_surface)(display, surface, EGL_BUFFER_AGE_EXT, &mut age);
    }
    age
  }
}

struct Probe {
  gl: glow::Context,
  surface: ore::gl_surface::GlSurface,
  platform: ore::platform::Platform,
  window: ore::window::Window,
  program: glow::Program,
  iterations_loc: Option<glow::UniformLocation>,
  rig: Rig,
  buffer_age: Option<BufferAge>,
  disjoint_ext: bool,
  timer: bool,
  timestamps: bool,
  free_queries: Vec<glow::Query>,
  // TIMESTAMP queries apart: a query object keeps the target of its first
  // use, and a begin on another target is GL_INVALID_OPERATION.
  free_marks: Vec<glow::Query>,
  fences: VecDeque<glow::Fence>,
  quit: bool,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
  if sorted.is_empty() {
    return f64::NAN;
  }
  let i = ((sorted.len() - 1) as f64 * p).round() as usize;
  sorted[i.min(sorted.len() - 1)]
}

/// Median, p10, p90 of `v`.
fn stats(v: &[f64]) -> (f64, f64, f64) {
  let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
  s.sort_by(|a, b| a.partial_cmp(b).expect("finite values compare"));
  (percentile(&s, 0.5), percentile(&s, LOW_PERCENTILE), percentile(&s, HIGH_PERCENTILE))
}

fn median(v: &[f64]) -> f64 {
  stats(v).0
}

fn ms_since(t: Instant) -> f64 {
  t.elapsed().as_secs_f64() * 1000.0
}

fn fmt_ms(v: f64) -> String {
  if v.is_finite() {
    format!("{v:.3}")
  } else {
    "-".to_string()
  }
}

impl Probe {
  fn query(&mut self) -> glow::Query {
    match self.free_queries.pop() {
      Some(q) => q,
      None => unsafe { self.gl.create_query() }.expect("glGenQueries failed"),
    }
  }

  fn drain(&mut self) {
    for (event, _) in self.platform.wait(Duration::ZERO, &self.window) {
      if matches!(event, ore::event::PlatformEvent::Quit) {
        self.quit = true;
      }
    }
  }

  /// Follow the drawable: a compositor that resizes the window mid-run
  /// gets a rig of the new size. True when it changed.
  fn follow_size(&mut self) -> bool {
    let (w, h) = self.window.size_in_pixels();
    let (w, h) = (w.max(1) as i32, h.max(1) as i32);
    if (w, h) == (self.rig.width, self.rig.height) {
      return false;
    }
    let samples = self.rig.samples;
    self.rig.delete(&self.gl);
    self.rig = Rig::new(&self.gl, w, h, samples).expect("rig at the new size");
    true
  }

  fn await_fences(&mut self) -> bool {
    let mut timed_out = false;
    while self.fences.len() >= FENCE_DEPTH {
      let fence = self.fences.pop_front().expect("len checked above");
      let status = unsafe { self.gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, FENCE_WAIT_NS) };
      if status == glow::TIMEOUT_EXPIRED {
        // As the raster thread does: back at the head, draw anyway.
        self.fences.push_front(fence);
        timed_out = true;
        break;
      }
      unsafe { self.gl.delete_sync(fence) };
    }
    timed_out
  }

  fn swap_and_fence(&mut self) -> f64 {
    let t = Instant::now();
    if !self.surface.swap() {
      println!("  warning: swap failed: {}", self.surface.error());
    }
    let ms = ms_since(t);
    if let Ok(f) = unsafe { self.gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) } {
      self.fences.push_back(f);
      unsafe { self.gl.flush() };
    }
    ms
  }

  fn rig_draw(&self, iterations: u32) {
    let gl = &self.gl;
    unsafe {
      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.rig.fbo));
      gl.viewport(0, 0, self.rig.width, self.rig.height);
      gl.disable(glow::SCISSOR_TEST);
      gl.clear_color(0.0, 0.0, 0.0, 0.0);
      gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
      gl.use_program(Some(self.program));
      gl.uniform_1_i32(self.iterations_loc.as_ref(), iterations as i32);
      gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }
  }

  /// The resolve blit from the rig into `dst` (None: FBO 0).
  fn resolve(&self, dst: Option<glow::Framebuffer>) {
    let (w, h) = (self.rig.width, self.rig.height);
    unsafe {
      self.gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, dst);
      self.gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.rig.fbo));
      self.gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
    }
  }

  /// The layer (the reference target, a single-sample texture framebuffer
  /// of the drawable's size) copied into FBO 0.
  fn copy_layer(&self) {
    let (w, h) = (self.rig.width, self.rig.height);
    unsafe {
      self.gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
      self.gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.rig.ref_fbo));
      self.gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
    }
  }

  /// A scissored one-pixel clear of FBO 0: a window write the resolve
  /// covers, so nothing of it stays.
  fn pixel_clear(&self) {
    unsafe {
      self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
      self.gl.enable(glow::SCISSOR_TEST);
      self.gl.scissor(0, 0, 1, 1);
      self.gl.clear_color(0.0, 0.0, 0.0, 1.0);
      self.gl.clear(glow::COLOR_BUFFER_BIT);
      self.gl.disable(glow::SCISSOR_TEST);
    }
  }

  /// A one-pixel clear of the scratch target: a switch to a target that
  /// is not the window, with a write.
  fn scratch_clear(&self) {
    unsafe {
      self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.rig.scratch_fbo));
      self.gl.clear_color(0.0, 0.0, 0.0, 1.0);
      self.gl.clear(glow::COLOR_BUFFER_BIT);
    }
  }

  /// A small draw into FBO 0 after the window span, as the stats overlay
  /// or a window tap writes after the frame.
  fn overlay_draw(&self) {
    unsafe {
      self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
      self.gl.viewport(0, 0, OVERLAY_SIZE, OVERLAY_SIZE);
      self.gl.use_program(Some(self.program));
      self.gl.uniform_1_i32(self.iterations_loc.as_ref(), 1);
      self.gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }
  }

  fn mark(&mut self) -> glow::Query {
    let q = match self.free_marks.pop() {
      Some(q) => q,
      None => unsafe { self.gl.create_query() }.expect("glGenQueries failed"),
    };
    unsafe { self.gl.query_counter(q, glow::TIMESTAMP) };
    q
  }

  fn begin_span(&mut self) -> Option<glow::Query> {
    if !self.timer {
      return None;
    }
    let q = self.query();
    unsafe { self.gl.begin_query(glow::TIME_ELAPSED, q) };
    Some(q)
  }

  fn end_span(&self) {
    if self.timer {
      unsafe { self.gl.end_query(glow::TIME_ELAPSED) };
    }
  }

  /// Issue one frame's draw the way `phase` times it.
  fn issue(&mut self, phase: &Phase, iterations: u32) -> FrameRecord {
    let mut rec = FrameRecord {
      first: None,
      window: None,
      marks: None,
      cpu_span_ms: 0.0,
      cpu_first_ms: 0.0,
      cpu_swap_ms: 0.0,
      wall_ms: None,
    };
    let t0 = Instant::now();
    match phase.spans {
      Spans::NoQuery => {
        unsafe { self.gl.finish() };
        let start = Instant::now();
        self.rig_draw(iterations);
        let t = Instant::now();
        self.resolve(None);
        rec.cpu_first_ms = ms_since(t);
        unsafe { self.gl.finish() };
        rec.wall_ms = Some(ms_since(start));
      }
      Spans::Two => {
        let marks = phase.marks && self.timestamps;
        let sb = marks.then(|| self.mark());
        if phase.layer == Layer::Keep || phase.layer == Layer::EarlyEnd {
          // The product binds the layer before the content
          // (`bind_content_target`).
          unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.rig.ref_fbo)) };
        }
        rec.first = self.begin_span();
        let s0 = marks.then(|| self.mark());
        self.rig_draw(iterations);
        let s1 = marks.then(|| self.mark());
        let mut restore_ms = None;
        match phase.layer {
          Layer::None | Layer::EarlyEnd => {}
          Layer::RestoreWindow => {
            self.resolve(Some(self.rig.ref_fbo));
            // A helper's restore of the binding it found: FBO 0, inside
            // the content span.
            let t = Instant::now();
            unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
            restore_ms = Some(ms_since(t));
          }
          Layer::Keep => {
            self.resolve(Some(self.rig.ref_fbo));
            unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.rig.ref_fbo)) };
          }
        }
        if phase.scratch {
          self.scratch_clear();
        }
        let s2 = marks.then(|| self.mark());
        self.end_span();
        if phase.layer == Layer::EarlyEnd {
          self.resolve(Some(self.rig.ref_fbo));
        }
        let t = Instant::now();
        match phase.acquire {
          Acquire::None => {}
          Acquire::Bind => unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, None) },
          Acquire::Clear => self.pixel_clear(),
          Acquire::ClearFlush => {
            self.pixel_clear();
            unsafe { self.gl.flush() };
          }
        }
        let acquire_ms = ms_since(t);
        let s3 = marks.then(|| self.mark());
        rec.window = self.begin_span();
        let t = Instant::now();
        if phase.layer == Layer::None {
          self.resolve(None);
        } else {
          self.copy_layer();
        }
        let window_ms = ms_since(t);
        // The first FBO 0 command: a restore inside the content span, else
        // the acquire where there is one, else the window write.
        rec.cpu_first_ms = restore_ms.unwrap_or(if phase.acquire == Acquire::None { window_ms } else { acquire_ms });
        self.end_span();
        let se = marks.then(|| self.mark());
        if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (sb, s0, s1, s2, s3, se) {
          rec.marks = Some([a, b, c, d, e, f]);
        }
        if phase.flush == Flush::AfterSpan {
          unsafe { self.gl.flush() };
        }
        if phase.overlay {
          self.overlay_draw();
        }
        if phase.flush == Flush::BeforePresent {
          unsafe { self.gl.flush() };
        }
      }
      Spans::One => {
        let marks = phase.marks && self.timestamps;
        let sb = marks.then(|| self.mark());
        rec.first = self.begin_span();
        let s0 = marks.then(|| self.mark());
        self.rig_draw(iterations);
        if phase.flush_in_content {
          unsafe { self.gl.flush() };
        }
        let s1 = marks.then(|| self.mark());
        let t = Instant::now();
        if phase.marks {
          self.pixel_clear();
        } else {
          self.resolve(None);
        }
        rec.cpu_first_ms = ms_since(t);
        let s2 = marks.then(|| self.mark());
        if phase.marks {
          self.resolve(None);
        }
        let s3 = marks.then(|| self.mark());
        self.end_span();
        let se = marks.then(|| self.mark());
        if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (sb, s0, s1, s2, s3, se) {
          rec.marks = Some([a, b, c, d, e, f]);
        }
        if phase.flush == Flush::AfterSpan {
          unsafe { self.gl.flush() };
        }
        if phase.overlay {
          self.overlay_draw();
        }
        if phase.flush == Flush::BeforePresent {
          unsafe { self.gl.flush() };
        }
      }
    }
    rec.cpu_span_ms = ms_since(t0);
    rec
  }

  fn available(&self, q: glow::Query) -> bool {
    let mut available: u64 = 0;
    unsafe {
      self.gl.get_query_parameter_u64_with_offset(q, glow::QUERY_RESULT_AVAILABLE, &mut available as *mut u64 as usize)
    };
    available != 0
  }

  fn result_ns(&self, q: glow::Query) -> u64 {
    let mut v: u64 = 0;
    unsafe { self.gl.get_query_parameter_u64_with_offset(q, glow::QUERY_RESULT, &mut v as *mut u64 as usize) };
    v
  }

  fn record_queries(rec: &FrameRecord) -> Vec<glow::Query> {
    let mut qs: Vec<glow::Query> = rec.first.into_iter().chain(rec.window).collect();
    if let Some(m) = rec.marks {
      qs.extend(m);
    }
    qs
  }

  /// Return a record's queries to their pools.
  fn recycle(&mut self, rec: &FrameRecord) {
    self.free_queries.extend(rec.first.into_iter().chain(rec.window));
    if let Some(m) = rec.marks {
      self.free_marks.extend(m);
    }
  }

  /// Fold every retired record at the front of `pending` into `out`, in
  /// issue order, without blocking. A sweep that sees the disjoint flag
  /// drops what it read.
  fn harvest(&mut self, pending: &mut VecDeque<FrameRecord>, out: &mut Samples) {
    let mut sweep: Vec<FrameRecord> = Vec::new();
    while let Some(rec) = pending.front() {
      if !Self::record_queries(rec).into_iter().all(|q| self.available(q)) {
        break;
      }
      sweep.push(pending.pop_front().expect("front checked above"));
    }
    if sweep.is_empty() {
      return;
    }
    let disjoint = self.disjoint_ext && unsafe { self.gl.get_parameter_i32(GPU_DISJOINT_EXT) } != 0;
    let ns_ms = |ns: u64| ns as f64 / 1.0e6;
    for rec in sweep {
      if disjoint {
        out.dropped_disjoint += 1;
      } else {
        let first = rec.first.map(|q| ns_ms(self.result_ns(q)));
        let window = rec.window.map(|q| ns_ms(self.result_ns(q)));
        match (first, window, rec.wall_ms) {
          (_, _, Some(wall)) => out.reading.push(wall),
          (Some(c), Some(w), _) => {
            out.content.push(c);
            out.window.push(w);
            out.reading.push(c + w);
          }
          (Some(span), None, _) => out.reading.push(span),
          _ => {}
        }
        if let Some(m) = rec.marks {
          let t: Vec<u64> = m.iter().map(|q| self.result_ns(*q)).collect();
          // A counter with no bits reads zeros; such marks prove nothing.
          if t.iter().all(|&x| x > 0) {
            for (k, step) in out.steps.iter_mut().enumerate() {
              step.push(ns_ms(t[k + 1].saturating_sub(t[k])));
            }
            // One span: the rig draw stands for the content.
            if rec.window.is_none() {
              out.content.push(ns_ms(t[2].saturating_sub(t[1])));
            }
          }
        }
        out.cpu_span.push(rec.cpu_span_ms);
        out.cpu_first.push(rec.cpu_first_ms);
        out.cpu_swap.push(rec.cpu_swap_ms);
      }
      self.recycle(&rec);
    }
  }

  fn run_phase(&mut self, phase: &Phase, iterations: u32) -> Samples {
    let mut out = Samples::default();
    if self.disjoint_ext {
      // Reading the flag clears it: a disjoint from before the phase does
      // not void its first sweep.
      unsafe { self.gl.get_parameter_i32(GPU_DISJOINT_EXT) };
    }
    let mut pending: VecDeque<FrameRecord> = VecDeque::new();
    let mut measured_start = Instant::now();
    for frame in 0..WARMUP_FRAMES + MEASURED_FRAMES {
      self.drain();
      if self.quit {
        break;
      }
      if frame == WARMUP_FRAMES {
        measured_start = Instant::now();
      }
      if self.follow_size() {
        out.resized = true;
      }
      if self.await_fences() && frame >= WARMUP_FRAMES {
        out.fence_timeouts += 1;
      }
      if let Some(age) = &self.buffer_age {
        age.age();
      }
      let mut rec = self.issue(phase, iterations);
      rec.cpu_swap_ms = self.swap_and_fence();
      if frame >= WARMUP_FRAMES {
        pending.push_back(rec);
      } else {
        self.recycle(&rec);
      }
      self.harvest(&mut pending, &mut out);
    }
    out.presents_per_sec = MEASURED_FRAMES as f64 / measured_start.elapsed().as_secs_f64();
    unsafe { self.gl.finish() };
    let deadline = Instant::now() + HARVEST_TIMEOUT;
    while !pending.is_empty() && Instant::now() < deadline {
      self.harvest(&mut pending, &mut out);
      if !pending.is_empty() {
        std::thread::sleep(HARVEST_POLL);
      }
    }
    if !pending.is_empty() {
      println!("  warning: {} frames' queries never became available", pending.len());
    }
    out.gl_error = unsafe { self.gl.get_error() };
    out
  }

  /// The reference cost of the rig draw at `iterations` (or of the resolve
  /// into a texture framebuffer): inside a TIME_ELAPSED query closed by a
  /// glFinish, the median of REFERENCE_RUNS; without a timer, the CPU wall
  /// between two finishes.
  fn reference(&mut self, iterations: Option<u32>) -> f64 {
    let mut v = Vec::new();
    for run in 0..REFERENCE_WARMUP + REFERENCE_RUNS {
      unsafe { self.gl.finish() };
      let q = self.begin_span();
      let t = Instant::now();
      match iterations {
        Some(n) => self.rig_draw(n),
        None => self.resolve(Some(self.rig.ref_fbo)),
      }
      self.end_span();
      unsafe { self.gl.finish() };
      let wall = ms_since(t);
      let ms = match q {
        Some(q) => {
          let deadline = Instant::now() + HARVEST_TIMEOUT;
          while !self.available(q) && Instant::now() < deadline {
            std::thread::sleep(HARVEST_POLL);
          }
          let ms = self.result_ns(q) as f64 / 1.0e6;
          self.free_queries.push(q);
          ms
        }
        None => wall,
      };
      if run >= REFERENCE_WARMUP {
        v.push(ms);
      }
    }
    median(&v)
  }

  /// Every load's references, measured again (at the drawable as it is).
  fn measure_references(&mut self, loads: &mut [Load]) {
    for load in loads.iter_mut() {
      load.rig_ms = self.reference(Some(load.iterations));
      load.resolve_ms = self.reference(None);
    }
  }

  /// The iteration count whose rig draw costs `target_ms`, from the line
  /// through two measured counts.
  fn iterations_for(&self, target_ms: f64, lo_ms: f64, hi_ms: f64) -> u32 {
    let slope = (hi_ms - lo_ms) / (CAL_ITERATIONS_HI - CAL_ITERATIONS_LO) as f64;
    if slope <= 0.0 || !slope.is_finite() {
      return CAL_ITERATIONS_LO;
    }
    let n = CAL_ITERATIONS_LO as f64 + (target_ms - lo_ms) / slope;
    n.round().clamp(1.0, MAX_ITERATIONS as f64) as u32
  }

  /// Run `phase` at load `index` and judge whether the row may carry a
  /// verdict. A row the drawable changed under is invalid, and every
  /// load's references are measured again for the rows after it. An over
  /// row presenting under `OVER_PACE_FLOOR` of the refresh was hidden and
  /// is invalid; a light or half row away from the refresh is marked
  /// unpaced (a hidden window, or a swap that does not block) and keeps
  /// its verdict.
  fn row(&mut self, phase: &Phase, loads: &mut [Load], index: usize, hz: f64) -> Samples {
    println!("running {} at {}", phase.name, loads[index].name);
    let mut s = self.run_phase(phase, loads[index].iterations);
    s.reference_ms = loads[index].reference_ms(phase);
    if s.resized {
      s.invalid.push("the drawable changed".to_string());
      self.measure_references(loads);
      println!(
        "  the drawable is now {}x{}: references measured again for the rows after this one",
        self.rig.width, self.rig.height
      );
    }
    let paced = s.presents_per_sec / hz;
    if index == OVER && paced < OVER_PACE_FLOOR {
      s.invalid.push(format!("hidden ({:.1} presents/s at {hz:.2} Hz)", s.presents_per_sec));
    }
    if (index == LIGHT || index == HALF || index == NEAR) && (paced - 1.0).abs() > PACE_TOLERANCE {
      s.unpaced = Some(format!("{:.1} presents/s at {hz:.2} Hz", s.presents_per_sec));
    }
    let min_samples = (MIN_SAMPLE_SHARE * MEASURED_FRAMES as f64).ceil() as usize;
    if s.reading.len() < min_samples {
      s.invalid.push(format!("{} samples, under {min_samples}", s.reading.len()));
    }
    s
  }
}

/// A phase's verdict over its rows: invalid (with the reasons) when a row
/// may not carry one, else right or wrong (with the readings off), marked
/// with the rows that were unpaced.
fn verdict(loads: &[Load], rows: &[Option<Samples>], period_ms: f64) -> String {
  // The loads the phase ran at, with their rows.
  let ran: Vec<(usize, &Load, &Samples)> =
    loads.iter().zip(rows).enumerate().filter_map(|(i, (load, s))| s.as_ref().map(|s| (i, load, s))).collect();
  let invalid: Vec<String> = ran
    .iter()
    .filter(|(_, _, s)| !s.invalid.is_empty())
    .map(|(_, load, s)| format!("{}: {}", load.name, s.invalid.join(", ")))
    .collect();
  if !invalid.is_empty() {
    return format!("INVALID ({})", invalid.join("; "));
  }
  let mut notes = Vec::new();
  for (i, load, s) in &ran {
    let m = median(&s.reading);
    let tolerance = TOLERANCE_MS.max(TOLERANCE_SHARE * s.reference_ms);
    let light_high = *i == LIGHT && m >= LIGHT_CEILING_PERIODS * period_ms;
    if !m.is_finite() || (m - s.reference_ms).abs() > tolerance || light_high {
      notes.push(format!("{} reads {} vs {:.3}", load.name, fmt_ms(m), s.reference_ms));
    }
  }
  let unpaced: Vec<String> =
    ran.iter().filter_map(|(_, load, s)| s.unpaced.as_ref().map(|u| format!("{} {u}", load.name))).collect();
  let mark = if unpaced.is_empty() { String::new() } else { format!(" [unpaced: {}]", unpaced.join(", ")) };
  if notes.is_empty() {
    format!("right{mark}")
  } else {
    format!("WRONG: {}{mark}", notes.join(", "))
  }
}

/// A table of rows, each with its label (a phase, or a phase and a repeat
/// round), its own reference and its marks line where it has marks.
fn print_table(title: &str, rows: &[(String, &Phase, &Samples)]) {
  println!();
  println!("{title}");
  println!(
    "  {:<6} {:>8} {:>23} {:>4} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>7} {:>5}",
    "row",
    "ref",
    "reading med [p10 p90]",
    "n",
    "content",
    "window",
    "S2-S1",
    "cpuSpan",
    "cpuFBO0",
    "cpuSwap",
    "pres/s",
    "fenceTO",
    "disj"
  );
  for (label, phase, s) in rows {
    let (m, lo, hi) = stats(&s.reading);
    let reading = if m.is_finite() { format!("{m:.3} [{lo:.3} {hi:.3}]") } else { "-".to_string() };
    println!(
      "  {:<6} {:>8.3} {:>23} {:>4} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8.1} {:>7} {:>5}",
      label,
      s.reference_ms,
      reading,
      s.reading.len(),
      fmt_ms(median(&s.content)),
      fmt_ms(median(&s.window)),
      fmt_ms(median(&s.steps[2])),
      fmt_ms(median(&s.cpu_span)),
      fmt_ms(median(&s.cpu_first)),
      fmt_ms(median(&s.cpu_swap)),
      s.presents_per_sec,
      s.fence_timeouts,
      s.dropped_disjoint
    );
    if !s.steps[0].is_empty() {
      let steps: Vec<String> =
        phase.mark_steps.iter().zip(&s.steps).map(|(what, v)| format!("{what} {}", fmt_ms(median(v)))).collect();
      println!("      marks: {}", steps.join(", "));
    }
    if let Some(u) = &s.unpaced {
      println!("      unpaced: {u}");
    }
    if !s.invalid.is_empty() || s.gl_error != glow::NO_ERROR {
      println!("      INVALID: {}; GL error {:#x}", s.invalid.join(", "), s.gl_error);
    }
  }
}

/// The medians of a valid row (reading, content span, window span), or
/// None for an invalid row.
fn row_medians(s: &Samples) -> Option<(f64, f64, f64)> {
  s.invalid.is_empty().then(|| (median(&s.reading), median(&s.content), median(&s.window)))
}

/// Mean and spread (largest less smallest) of the valid round medians.
fn mean_spread(v: &[f64]) -> Option<(f64, f64)> {
  let v: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
  if v.len() < 2 {
    return None;
  }
  let mean = v.iter().sum::<f64>() / v.len() as f64;
  let lo = v.iter().copied().fold(f64::INFINITY, f64::min);
  let hi = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
  Some((mean, hi - lo))
}

/// One comparison line over the rounds of `a` and `b`: the difference
/// `a - b` of their means is read when it is larger than the round-to-round
/// spread of either and than `EFFECT_FLOOR_MS`. `above` says what `a` above
/// `b` means; the other sign is named as such.
fn compare(label: &str, a: (&str, &[f64]), b: (&str, &[f64]), above: &str, otherwise: &str) -> String {
  let rounds = |v: &[f64]| v.iter().map(|x| fmt_ms(*x)).collect::<Vec<_>>().join(" ");
  let (Some((ma, sa)), Some((mb, sb))) = (mean_spread(a.1), mean_spread(b.1)) else {
    return format!("{label}: not decided (fewer than two valid rounds of {} or {})", a.0, b.0);
  };
  let diff = ma - mb;
  let bound = sa.max(sb).max(EFFECT_FLOOR_MS);
  let verdict = if diff > bound {
    format!("{} above {} by {diff:.3} ms, over the bound {bound:.3}: {above}", a.0, b.0)
  } else if -diff > bound {
    format!("{} above {} by {:.3} ms, over the bound {bound:.3}: the other sign; {otherwise}", b.0, a.0, -diff)
  } else {
    format!(
      "difference {diff:.3} ms within the bound {bound:.3} (the spread, at least {EFFECT_FLOOR_MS} ms): {otherwise}"
    )
  };
  format!(
    "{label}: {} {ma:.3} (rounds {}, spread {sa:.3}) against {} {mb:.3} (rounds {}, spread {sb:.3}); {verdict}",
    a.0,
    rounds(a.1),
    b.0,
    rounds(b.1)
  )
}

fn compile(gl: &glow::Context) -> Result<glow::Program, String> {
  unsafe {
    let program = gl.create_program()?;
    let mut shaders = Vec::new();
    for (kind, src) in [(glow::VERTEX_SHADER, VERTEX_SRC), (glow::FRAGMENT_SHADER, FRAGMENT_SRC)] {
      let s = gl.create_shader(kind)?;
      gl.shader_source(s, src);
      gl.compile_shader(s);
      if !gl.get_shader_compile_status(s) {
        return Err(gl.get_shader_info_log(s));
      }
      gl.attach_shader(program, s);
      shaders.push(s);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
      return Err(gl.get_program_info_log(program));
    }
    for s in shaders {
      gl.detach_shader(program, s);
      gl.delete_shader(s);
    }
    Ok(program)
  }
}

/// Whether a TIMESTAMP query answers a nonzero value with no GL error (the
/// counter bits are not readable through glow, so this is behaviour).
fn timestamp_answers(gl: &glow::Context) -> bool {
  unsafe {
    while gl.get_error() != glow::NO_ERROR {}
    let Ok(q) = gl.create_query() else { return false };
    gl.query_counter(q, glow::TIMESTAMP);
    gl.finish();
    let deadline = Instant::now() + HARVEST_TIMEOUT;
    let mut available: u64 = 0;
    while available == 0 && Instant::now() < deadline {
      gl.get_query_parameter_u64_with_offset(q, glow::QUERY_RESULT_AVAILABLE, &mut available as *mut u64 as usize);
      if available == 0 {
        std::thread::sleep(HARVEST_POLL);
      }
    }
    let mut v: u64 = 0;
    if available != 0 {
      gl.get_query_parameter_u64_with_offset(q, glow::QUERY_RESULT, &mut v as *mut u64 as usize);
    }
    let error = gl.get_error();
    gl.delete_query(q);
    v > 0 && error == glow::NO_ERROR
  }
}

fn clock() -> String {
  // Seconds since the Unix epoch: the run's own stamp, to line up with
  // the desktop's log of who drew when.
  let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
  format!("unix {secs}")
}

fn main() {
  // Main thread only, as the host's own init and window open are.
  let platform =
    ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "frame-time-probe", headless: false })
      .expect("failed to initialize the platform");
  // `--fullscreen` runs the window full screen; the other arguments name
  // the phases to run (the default set without any), `R` the repeat block.
  let args: Vec<String> = std::env::args().skip(1).collect();
  let fullscreen = args.iter().any(|a| a == "--fullscreen");
  let only: Vec<String> = args.into_iter().filter(|a| !a.starts_with("--")).collect();
  let mut window = platform
    .open_window(ore::window::WindowConfig {
      title: "frame time probe",
      width: WINDOW_WIDTH,
      height: WINDOW_HEIGHT,
      display: ore::window::Display::Interactive,
      backbuffer_samples: 0,
    })
    .expect("window");
  // Desktop (borderless) full screen: ore asks SDL for no exclusive mode.
  // Whether it took effect is read after the settle frames.
  let refused = if fullscreen { window.set_fullscreen(true).err() } else { None };
  // The surface comes released; this thread draws, so bind it here.
  let surface = window.create_gl_surface().expect("gl surface");
  if !surface.make_current() {
    panic!("make current failed: {}", surface.error());
  }
  if !surface.set_swap_interval() {
    println!("warning: set swap interval failed: {}", surface.error());
  }
  let gl = unsafe {
    glow::Context::from_loader_function(|name| {
      let cname = std::ffi::CString::new(name).expect("GL proc name contains null byte");
      surface.proc_address(&cname)
    })
  };
  let ext = gl.supported_extensions();
  let disjoint_ext = ext.contains("GL_EXT_disjoint_timer_query");
  let v = gl.version();
  let desktop_core = !v.is_embedded && (v.major > 3 || (v.major == 3 && v.minor >= 3));
  let timer = disjoint_ext || desktop_core || ext.contains("GL_ARB_timer_query");
  let timestamps = timer && timestamp_answers(&gl);
  let reported_hz = window.refresh_rate();
  let hz = reported_hz.unwrap_or(FALLBACK_REFRESH_HZ) as f64;
  let period_ms = 1000.0 / hz;
  let age = buffer_age(&surface);
  let max_samples = unsafe { gl.get_parameter_i32(glow::MAX_SAMPLES) };
  let samples = RIG_SAMPLES.min(max_samples).max(1);

  println!("frame_time_probe, started {}", clock());
  unsafe {
    println!("GL_VENDOR:    {}", gl.get_parameter_string(glow::VENDOR));
    println!("GL_RENDERER:  {}", gl.get_parameter_string(glow::RENDERER));
    println!("GL_VERSION:   {}", gl.get_parameter_string(glow::VERSION));
  }
  println!("video driver: {}", window.video_driver());
  println!(
    "session:      XDG_SESSION_TYPE={}, OS {}",
    std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unset".to_string()),
    std::env::consts::OS
  );
  println!(
    "timer:        GL_EXT_disjoint_timer_query {}, timer queries {}, TIMESTAMP answers {}",
    if disjoint_ext { "listed" } else { "not listed" },
    if timer { "on" } else { "off" },
    if timestamps { "yes" } else { "no" }
  );
  match reported_hz {
    Some(hz) => println!("refresh:      {hz:.2} Hz, period {period_ms:.3} ms"),
    None => println!("refresh:      not reported; {FALLBACK_REFRESH_HZ} Hz assumed, period {period_ms:.3} ms"),
  }
  match &age {
    Ok(_) => println!("buffer age:   asked each frame (the extension is listed)"),
    Err(why) => println!("buffer age:   not asked: {why}"),
  }

  let mut probe = Probe {
    rig: Rig::new(&gl, 1, 1, samples).expect("rig"),
    program: compile(&gl).expect("probe program"),
    iterations_loc: None,
    gl,
    surface,
    platform,
    window,
    buffer_age: age.ok(),
    disjoint_ext,
    timer,
    timestamps,
    free_queries: Vec::new(),
    free_marks: Vec::new(),
    fences: VecDeque::new(),
    quit: false,
  };
  probe.iterations_loc = unsafe { probe.gl.get_uniform_location(probe.program, "uIterations") };

  // Let the compositor settle the window's size before anything is sized
  // from it.
  for _ in 0..SETTLE_FRAMES {
    probe.drain();
    probe.follow_size();
    probe.await_fences();
    probe.rig_draw(1);
    probe.resolve(None);
    probe.swap_and_fence();
  }
  probe.follow_size();
  let drawable = (probe.rig.width, probe.rig.height);
  println!("drawable:     {}x{}, rig {}x MSAA", drawable.0, drawable.1, probe.rig.samples);
  // Full screen is in effect when the drawable is the display's mode.
  let display = probe.window.display_size_in_pixels();
  let display_text = display.map_or("not reported".to_string(), |(w, h)| format!("{w}x{h}"));
  let in_effect = fullscreen && refused.is_none() && display == Some((drawable.0 as u32, drawable.1 as u32));
  match (fullscreen, &refused) {
    (false, _) => println!("mode:         windowed (display {display_text})"),
    (true, Some(e)) => println!("mode:         windowed: full screen refused ({e})"),
    (true, None) if in_effect => {
      println!("mode:         desktop (borderless) full screen in effect: drawable = display {display_text}")
    }
    (true, None) => println!(
      "mode:         full screen requested, not applied: drawable {}x{}, display {display_text}",
      drawable.0, drawable.1
    ),
  }

  // The loads, from the cost line through two counts.
  let lo = probe.reference(Some(CAL_ITERATIONS_LO));
  let hi = probe.reference(Some(CAL_ITERATIONS_HI));
  let resolve_ms = probe.reference(None);
  println!(
    "calibration:  rig {CAL_ITERATIONS_LO} it {lo:.3} ms, {CAL_ITERATIONS_HI} it {hi:.3} ms, resolve {resolve_ms:.3} ms{}",
    if timer { "" } else { " (CPU wall: no timer)" }
  );
  let targets = [
    ("light", LIGHT_TARGET_MS),
    ("half", HALF_PERIODS * period_ms),
    ("over", OVER_PERIODS * period_ms),
    ("near", NEAR_PERIODS * period_ms),
  ];
  let mut loads: Vec<Load> = targets
    .iter()
    .map(|&(name, target)| Load {
      name,
      iterations: probe.iterations_for((target - resolve_ms).max(0.0), lo, hi),
      rig_ms: 0.0,
      resolve_ms: 0.0,
    })
    .collect();
  probe.measure_references(&mut loads);
  let start_refs: Vec<f64> = loads.iter().map(|l| l.rig_ms + l.resolve_ms).collect();
  for load in &loads {
    println!(
      "references:   {} ({} iterations): rig {:.3} + resolve {:.3} ms",
      load.name, load.iterations, load.rig_ms, load.resolve_ms
    );
  }

  let wanted =
    |p: &Phase| if only.is_empty() { p.default } else { only.iter().any(|a| a.eq_ignore_ascii_case(p.name)) };
  let phases: Vec<&Phase> = PHASES.iter().filter(|p| wanted(p) && (timer || p.spans == Spans::NoQuery)).collect();
  // Per phase, a row per load (None at the near load for a phase that
  // does not run there).
  let mut results: Vec<(&Phase, Vec<Option<Samples>>)> = Vec::new();
  for phase in phases {
    let mut rows: Vec<Option<Samples>> = (0..loads.len()).map(|_| None).collect();
    for index in LOAD_ORDER {
      if index == NEAR && !phase.near {
        continue;
      }
      rows[index] = Some(probe.row(phase, &mut loads, index, hz));
      if probe.quit {
        println!("aborted: the window was closed");
        return;
      }
    }
    results.push((phase, rows));
  }

  // The repeat block: the acquire's phases at the over load, interleaved,
  // so the effect and the spread are read in one run. Every round is a
  // row of its own.
  let mut repeats: Vec<(&Phase, usize, Samples)> = Vec::new();
  if timer && only.iter().any(|a| a.eq_ignore_ascii_case("R")) {
    for round in 0..REPEAT_ROUNDS {
      for name in REPEATED {
        let phase = PHASES.iter().find(|p| p.name == name).expect("a phase of PHASES");
        println!("repeat round {} of {REPEAT_ROUNDS}: {name} at over", round + 1);
        let s = probe.row(phase, &mut loads, OVER, hz);
        repeats.push((phase, round + 1, s));
        if probe.quit {
          println!("aborted: the window was closed");
          return;
        }
      }
    }
  }

  // The references again, at the end: a drift between start and end
  // means the GPU's clock or another client moved the run's ground truth,
  // and the lines at that load do not stand.
  let end_drawable = (probe.rig.width, probe.rig.height);
  let mut end_loads: Vec<Load> =
    loads.iter().map(|l| Load { name: l.name, iterations: l.iterations, rig_ms: 0.0, resolve_ms: 0.0 }).collect();
  probe.measure_references(&mut end_loads);
  let drifted: Vec<bool> = end_loads
    .iter()
    .zip(&start_refs)
    .map(|(end, start)| {
      let change = end.rig_ms + end.resolve_ms - start;
      change.abs() > (REFERENCE_DRIFT_SHARE * start).max(REFERENCE_DRIFT_FLOOR_MS)
    })
    .collect();

  println!();
  println!("phases:");
  for phase in PHASES.iter().filter(|p| results.iter().any(|(r, _)| r.name == p.name) || REPEATED.contains(&p.name)) {
    println!("  {:<3} {}", phase.name, phase.what);
  }
  for i in LOAD_ORDER {
    let load = &loads[i];
    let rows: Vec<(String, &Phase, &Samples)> =
      results.iter().filter_map(|(p, r)| r[i].as_ref().map(|s| (p.name.to_string(), *p, s))).collect();
    if rows.is_empty() {
      continue;
    }
    let title = format!(
      "load {} ({} iterations), period {:.3} ms; ref is each row's reference (references as measured before it)",
      load.name, load.iterations, period_ms
    );
    print_table(&title, &rows);
  }
  if !repeats.is_empty() {
    let rows: Vec<(String, &Phase, &Samples)> =
      repeats.iter().map(|(p, round, s)| (format!("{}r{round}", p.name), *p, s)).collect();
    print_table("repeat block, over load (row: phase and round)", &rows);
  }

  println!();
  println!(
    "verdicts (right: within max({TOLERANCE_MS} ms, {:.0}%) of the row's reference at every load, light under {:.3} ms):",
    TOLERANCE_SHARE * 100.0,
    LIGHT_CEILING_PERIODS * period_ms
  );
  // The product phase's verdict is the one the probe is about.
  for (phase, rows) in
    results.iter().filter(|(p, _)| p.name == "P").chain(results.iter().filter(|(p, _)| p.name != "P"))
  {
    let label = if phase.name == "P" { "P (the product)" } else { phase.name };
    println!("  {label:<3} {}", verdict(&loads, rows, period_ms));
  }

  // The comparisons the decisions read, from valid rows only; a line at a
  // load whose reference drifted, or from an unpaced row, says so.
  let find =
    |name: &str, index: usize| results.iter().find(|(p, _)| p.name == name).and_then(|(_, rows)| rows[index].as_ref());
  let ran = |name: &str| results.iter().any(|(p, _)| p.name == name);
  let tags = |index: usize, rows: &[Option<&Samples>]| {
    let mut tags = Vec::new();
    if drifted[index] {
      tags.push(format!("the {} reference drifted", loads[index].name));
    }
    if rows.iter().flatten().any(|s| s.unpaced.is_some()) {
      tags.push("from an unpaced row".to_string());
    }
    if tags.is_empty() {
      String::new()
    } else {
      format!(" [{}]", tags.join("; "))
    }
  };
  let pair = |label: &str, a: &str, b: &str, index: usize| {
    if !ran(a) || !ran(b) {
      return;
    }
    let (ra, rb) = (find(a, index), find(b, index));
    // A phase that does not run at this load has no line here.
    if ra.is_none() || rb.is_none() {
      return;
    }
    match (ra.and_then(row_medians), rb.and_then(row_medians)) {
      (Some(x), Some(y)) => println!(
        "  {label}: {a} {} (window {}) against {b} {} (window {}), difference {} ms{}",
        fmt_ms(x.0),
        fmt_ms(x.2),
        fmt_ms(y.0),
        fmt_ms(y.2),
        fmt_ms(x.0 - y.0),
        tags(index, &[ra, rb])
      ),
      _ => println!("  {label}: not read ({a} or {b} invalid)"),
    }
  };
  println!();
  println!("comparisons (one run; between runs, compare these lines):");
  for index in LOAD_ORDER {
    pair(&format!("the flush, {}", loads[index].name), "A", "P", index);
  }
  for index in LOAD_ORDER {
    pair(&format!("the product against the CPU wall, {}", loads[index].name), "P", "G", index);
  }
  // The time a saturated GPU adds at the first command into another target
  // after the rig draw: DS's scratch clear, A3's clear of FBO 0. The split
  // of decisions 3 and 4 would come back on a stack where A3's reads large
  // while DS's stays near zero (the time tied to the window, not to the
  // switch).
  let step = |name: &str, index: usize| find(name, index).map_or("-".to_string(), |s| fmt_ms(median(&s.steps[2])));
  if ran("DS") || ran("A3") {
    let at: Vec<String> =
      LOAD_ORDER.iter().map(|&i| format!("{} DS {} A3 {}", loads[i].name, step("DS", i), step("A3", i))).collect();
    println!(
      "  the first command into another target after the rig draw (S2-S1; DS a scratch target, A3 FBO 0): {}",
      at.join(", ")
    );
  }
  pair("flush, light", "D1", "DF", LIGHT);
  pair("flush, half", "D1", "DF", HALF);
  pair("acquire without the flush, over", "C", "D1", OVER);
  pair("acquire with the flush, over", "CF", "DF", OVER);
  pair("acquire form, over", "D2", "D1", OVER);
  pair("acquire form, over", "D3", "D1", OVER);
  for index in [LIGHT, HALF, OVER] {
    pair(&format!("flush placement, {}", loads[index].name), "OF", "OP", index);
  }
  let spans = |name: &str| match find(name, OVER).and_then(row_medians) {
    Some((r, c, w)) => format!("{name} {} = content {} + window {}", fmt_ms(r), fmt_ms(c), fmt_ms(w)),
    None => format!("{name} not read"),
  };
  if ["L0", "L1", "LE"].iter().any(|n| ran(n)) {
    println!(
      "  layer routes, over: {}; {}; {}; rig route {}; scratch switch {}{}",
      spans("L0"),
      spans("L1"),
      spans("LE"),
      spans("DF"),
      spans("DS"),
      tags(OVER, &[])
    );
  }
  if !repeats.is_empty() {
    let rounds = |name: &str| -> Vec<f64> {
      repeats
        .iter()
        .filter(|(p, _, _)| p.name == name)
        .map(|(_, _, s)| row_medians(s).map_or(f64::NAN, |m| m.0))
        .collect()
    };
    let (c, d1, cf, df) = (rounds("C"), rounds("D1"), rounds("CF"), rounds("DF"));
    println!(
      "  {}{}",
      compare(
        "acquire at the over load, without the flush",
        ("C", &c),
        ("D1", &d1),
        "the bind lowers the reading",
        "the bind lowers nothing"
      ),
      tags(OVER, &[])
    );
    println!(
      "  {}{}",
      compare(
        "acquire at the over load, as shipped",
        ("CF", &cf),
        ("DF", &df),
        "the bind lowers the reading: it ships",
        "it does not ship (decision 7)"
      ),
      tags(OVER, &[])
    );
  }

  println!();
  for ((end, start), drift) in end_loads.iter().zip(&start_refs).zip(&drifted) {
    let end_ms = end.rig_ms + end.resolve_ms;
    println!(
      "references, {}: {start:.3} ms at the start, {end_ms:.3} ms at the end ({:+.1}%){}",
      end.name,
      (end_ms - start) / start * 100.0,
      if *drift { ": DRIFTED, the lines at this load do not stand" } else { "" }
    );
  }
  let mut faults = Vec::new();
  if end_drawable != drawable {
    faults.push(format!(
      "the drawable changed ({}x{} at the start, {}x{} at the end)",
      drawable.0, drawable.1, end_drawable.0, end_drawable.1
    ));
  }
  let all_rows = results.iter().flat_map(|(_, rows)| rows.iter().flatten()).chain(repeats.iter().map(|(_, _, s)| s));
  let invalid_rows = all_rows.filter(|s| !s.invalid.is_empty()).count();
  if invalid_rows > 0 {
    faults.push(format!("{invalid_rows} rows invalid (see INVALID above)"));
  }
  let drifted_at: Vec<&str> = loads.iter().zip(&drifted).filter(|(_, d)| **d).map(|(l, _)| l.name).collect();
  if !drifted_at.is_empty() {
    faults.push(format!("the reference drifted at {}", drifted_at.join(", ")));
  }
  let stand: Vec<&str> = loads.iter().zip(&drifted).filter(|(_, d)| !**d).map(|(l, _)| l.name).collect();
  if fullscreen && !in_effect {
    println!("full screen: not in effect (see the mode line); this run decides nothing about full screen");
  }
  if faults.is_empty() {
    println!("run: clean, ended {}", clock());
  } else {
    println!(
      "run: NOT CLEAN ({}); the lines at {} stand where no row of theirs is INVALID; ended {}",
      faults.join("; "),
      if stand.is_empty() { "no load".to_string() } else { stand.join(", ") },
      clock()
    );
  }

  probe.rig.delete(&probe.gl);
  for q in probe.free_queries.drain(..).chain(probe.free_marks.drain(..)) {
    unsafe { probe.gl.delete_query(q) };
  }
  for f in probe.fences.drain(..) {
    unsafe { probe.gl.delete_sync(f) };
  }
  unsafe { probe.gl.delete_program(probe.program) };
  println!("done");
}
