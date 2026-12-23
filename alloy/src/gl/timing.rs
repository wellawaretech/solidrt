//! GPU-side pass and frame duration via timer queries.
//!
//! The raster thread's wall clock around a pass measures issue cost, not
//! execution: GL is asynchronous, so a pass with a heavy fragment shader and
//! a trivial command stream reads as free. `PassTimer` wraps each pass in a
//! `TIME_ELAPSED` query and harvests the results later, never blocking: a
//! query is read only once the driver reports it available, so the numbers
//! lag the pass by a frame or two, which is fine for cumulative counters.
//!
//! Availability: `GL_EXT_disjoint_timer_query` on GLES (Mesa, Android,
//! ANGLE over D3D11) or core timer queries on desktop GL 3.3+. Without
//! either the timer is inert and the counters it feeds stay absent, so
//! "unsupported" and "idle" stay distinguishable upstream.
//!
//! Trust: support alone is not enough. Some tiled GPUs defer a pass's tile
//! execution until its result is sampled, and the deferred work is then
//! booked to whichever query happens to be open, so the per-pass/per-frame
//! split follows draw order instead of the work and reads as authoritative
//! nonsense (okf/done/gpu-timer-attribution.md). `new` therefore runs
//! `attribution_probe`, which measures this driver's attribution and
//! disables the timer when it is caught lying - a behavioral verdict per
//! device, never a vendor list. Independently, `poll` bounds every result
//! by wall clock: a span cannot have executed longer than the time between
//! its begin and its harvest, so a larger reading is a bad read and is
//! dropped rather than served.
//!
//! The frame: one span, from the frame's first command to the end of its
//! window draw (`begin_frame`, `end_frame`; the overlay that follows is
//! outside). On a single-sample window the
//! caller flushes before the present (`raster/frame.rs`): without a flush,
//! the span's end read one refresh period late on a light frame
//! (okf/notes/gpu-driver-faults.md, "Our finds", the frame span reads the
//! refresh period). What the span reads is GPU time elapsed: when the GPU
//! is saturated it includes about 1 ms (5% on the stack measured) at the
//! first command into another target after the rig draw, which a burst
//! reference without such a command does not contain; the cause is not
//! separated, and a CPU wall from finish to finish reads the same or more,
//! so the frame does take that time. A frame whose span was dropped
//! reports nothing (`FrameFold`).

use glow::HasContext;
use std::collections::VecDeque;
use std::time::Instant;

use super::program::ShaderProgram;

const GPU_DISJOINT_EXT: u32 = 0x8FBB;
/// Queries in flight before new spans go untimed. A frame issues a handful
/// of passes and results retire within a frame or two, so this is headroom,
/// not a budget.
const MAX_PENDING: usize = 64;

/// Attribution probe target edge in pixels; with PROBE_ITERATIONS it sizes
/// the heavy pass to hundreds of microseconds on desktop GPUs and a few
/// milliseconds on low-end mobile - orders of magnitude above the trivial
/// sample pass, negligible against startup.
const PROBE_SIZE: i32 = 256;
/// Sin/cos iterations per fragment of the heavy probe pass (see PROBE_SIZE).
const PROBE_ITERATIONS: u32 = 1024;
/// Probe repetitions; the verdict is the majority, absorbing DVFS clock
/// ramp-up and one-off stalls at startup.
const PROBE_RUNS: u32 = 3;
/// Minimum share of the two-pass total the heavy pass must carry for
/// attribution to count as honest. The heavy pass dwarfs the sample pass by
/// construction, so an honest driver lands near 1.0 and a deferring driver
/// near 0.0; 0.5 splits them with wide margin both ways.
const ATTRIBUTION_MIN_SHARE: f64 = 0.5;

/// What a timed span was: a pass into a target (0 for passes with no
/// retained target, e.g. node shaders), or the frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Timed {
  Pass {
    target: u64,
  },
  /// The frame, from its first command to the end of its window draw. Its
  /// retirement closes the frame.
  Frame,
}

/// One harvested span and its GPU execution time; None when the span was
/// dropped (the wall-clock bound, a disjoint event), so the frame it
/// belongs to reports nothing.
pub(crate) struct PassExec {
  pub what: Timed,
  pub micros: Option<u64>,
}

/// One `poll`: the retired spans in issue order, and whether the sweep saw
/// a disjoint event (every span in it then comes back dropped).
pub(crate) struct Harvest {
  pub spans: Vec<PassExec>,
  pub disjoint: bool,
}

/// Which span is open: none, a pass, the frame, or a held frame (a frame
/// span with no query: the frame's GPU time comes from elsewhere, or it
/// cannot be timed). The transitions are pure, so the order is tested
/// without a GL context; each returns the next state and whether a query
/// is issued.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Span {
  Idle,
  Pass,
  Frame,
  Held,
}

impl Span {
  /// A pass begins: timed only with no span open (`TIME_ELAPSED` cannot
  /// nest), so a pass inside the frame span goes untimed.
  pub(crate) fn pass_begins(self, timeable: bool) -> (Span, bool) {
    match self {
      Span::Idle if timeable => (Span::Pass, true),
      other => (other, false),
    }
  }

  /// A pass ends: closes a query only if a pass's begin opened one, so a
  /// pass inside the frame span (or a held frame) closes nothing.
  pub(crate) fn pass_ends(self) -> (Span, bool) {
    match self {
      Span::Pass => (Span::Idle, true),
      other => (other, false),
    }
  }

  /// The frame begins: its span opens when it can be timed, else the frame
  /// is held, so the passes inside go untimed either way.
  pub(crate) fn frame_begins(self, timeable: bool) -> (Span, bool) {
    match self {
      Span::Idle if timeable => (Span::Frame, true),
      Span::Idle => (Span::Held, false),
      other => (other, false),
    }
  }

  /// The frame is held without a query.
  pub(crate) fn held(self) -> Span {
    match self {
      Span::Idle => Span::Held,
      other => other,
    }
  }

  /// The frame ends: its span closes (true), a held frame releases with
  /// nothing to close.
  pub(crate) fn frame_ends(self) -> (Span, bool) {
    match self {
      Span::Frame => (Span::Idle, true),
      Span::Held => (Span::Idle, false),
      other => (other, false),
    }
  }
}

/// A frame's figure, when its span retires.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct FrameExec {
  /// The frame's span: what `frame_exec_micros` counts.
  pub frame_micros: u64,
  /// Plus the passes retired since the last frame: the cadence term.
  pub with_passes_micros: u64,
}

/// The fold of retired spans into frame figures. Spans retire in issue
/// order (one GL queue): a frame's passes, then its own span, which closes
/// the frame.
#[derive(Default)]
pub(crate) struct FrameFold {
  passes: u64,
  spoiled: bool,
}

impl FrameFold {
  pub(crate) fn pass(&mut self, micros: u64) {
    self.passes += micros;
  }

  /// A span of the frame was dropped: the frame reports nothing.
  pub(crate) fn spoil(&mut self) {
    self.spoiled = true;
  }

  /// The frame's span retired: its figure, unless a span of it was
  /// dropped. The next frame starts whole either way.
  pub(crate) fn frame(&mut self, micros: u64) -> Option<FrameExec> {
    let exec = (!self.spoiled).then(|| FrameExec { frame_micros: micros, with_passes_micros: self.passes + micros });
    *self = FrameFold::default();
    exec
  }

  /// A disjoint event was read: what has accumulated goes, and the frame
  /// in progress reports nothing (its spans in flight are voided too,
  /// `PassTimer::poll`).
  pub(crate) fn reset(&mut self) {
    *self = FrameFold { spoiled: true, ..FrameFold::default() };
  }

  /// A harvest begins. While the frame timestamps are `armed` no frame
  /// span is issued, so passes that retired before they armed would wait
  /// here and join the first frame after a later rebind: the fold is
  /// emptied. Otherwise a `disjoint` sweep resets it.
  pub(crate) fn harvest_begins(&mut self, armed: bool, disjoint: bool) {
    if armed {
      *self = FrameFold::default();
    } else if disjoint {
      self.reset();
    }
  }
}

/// One span in flight: its query, what it timed, when it began (the
/// harvest's wall-clock bound) and whether a disjoint event voided it.
#[derive(Clone, Copy)]
pub(crate) struct Pending<Q> {
  pub query: Q,
  pub what: Timed,
  pub begun: Instant,
  pub void: bool,
}

/// The bookkeeping of the spans, apart from the GL calls: the open span,
/// the queries in flight in issue order and the free list. Generic over
/// the query handle so the order is tested with no GL context; `PassTimer`
/// issues the GL calls each step asks for.
pub(crate) struct SpanQueue<Q> {
  span: Span,
  free: Vec<Q>,
  pending: VecDeque<Pending<Q>>,
}

impl<Q: Copy> SpanQueue<Q> {
  pub(crate) fn new() -> Self {
    SpanQueue { span: Span::Idle, free: Vec::new(), pending: VecDeque::new() }
  }

  /// A query to begin: from the free list, else `make` (None when it
  /// cannot make one).
  fn take(&mut self, make: &mut impl FnMut() -> Option<Q>) -> Option<Q> {
    self.free.pop().or_else(make)
  }

  /// Record that `query` began for `what`, now.
  pub(crate) fn opened(&mut self, query: Q, what: Timed) {
    self.pending.push_back(Pending { query, what, begun: Instant::now(), void: false });
  }

  pub(crate) fn hold(&mut self) {
    self.span = self.span.held();
  }

  /// A pass begins: the query to begin, or None when the pass is not timed
  /// (not `timeable`, a span open, the queue full, no query to be had).
  pub(crate) fn begin_pass(&mut self, timeable: bool, mut make: impl FnMut() -> Option<Q>) -> Option<Q> {
    let (next, issue) = self.span.pass_begins(timeable && self.pending.len() < MAX_PENDING);
    if !issue {
      return None;
    }
    let query = self.take(&mut make)?;
    self.span = next;
    Some(query)
  }

  /// A pass ends: true when its query is to be ended; book it with
  /// `ended` after the end call.
  pub(crate) fn end_pass(&mut self) -> bool {
    let (next, issue) = self.span.pass_ends();
    self.span = next;
    issue
  }

  /// The span just ended is booked to `what`.
  pub(crate) fn ended(&mut self, what: Timed) {
    if let Some(back) = self.pending.back_mut() {
      back.what = what;
    }
  }

  /// The frame begins: the query to begin, or None (the frame is held:
  /// not `timeable`, the queue full, no query to be had).
  pub(crate) fn begin_frame(&mut self, timeable: bool, mut make: impl FnMut() -> Option<Q>) -> Option<Q> {
    let (next, issue) = self.span.frame_begins(timeable && self.pending.len() < MAX_PENDING);
    self.span = next;
    if !issue {
      return None;
    }
    let query = self.take(&mut make);
    if query.is_none() {
      self.span = Span::Held;
    }
    query
  }

  /// The frame ends: true when its span is to be ended.
  pub(crate) fn end_frame(&mut self) -> bool {
    let (next, issue) = self.span.frame_ends();
    self.span = next;
    issue
  }

  pub(crate) fn front(&self) -> Option<Pending<Q>> {
    self.pending.front().copied()
  }

  /// The oldest span retired: off the queue, its query back to the free
  /// list.
  pub(crate) fn retire_front(&mut self) -> Option<Pending<Q>> {
    let front = self.pending.pop_front()?;
    self.free.push(front.query);
    Some(front)
  }

  /// A disjoint event was read: every span still in flight began before
  /// it, so each one retires dropped.
  pub(crate) fn void_pending(&mut self) {
    for pending in &mut self.pending {
      pending.void = true;
    }
  }

  pub(crate) fn is_empty(&self) -> bool {
    self.pending.is_empty()
  }

  /// What each span in flight is booked to, oldest first.
  #[cfg(test)]
  pub(crate) fn booked(&self) -> Vec<Timed> {
    self.pending.iter().map(|p| p.what).collect()
  }

  /// The queries free to reuse.
  #[cfg(test)]
  pub(crate) fn free_count(&self) -> usize {
    self.free.len()
  }
}

pub struct PassTimer {
  supported: bool,
  /// GLES: `GPU_DISJOINT_EXT` must be checked when harvesting; a disjoint
  /// event (clock change, context switch) invalidates every pending result.
  disjoint_ext: bool,
  /// The spans and their queries (see `SpanQueue`).
  queue: SpanQueue<glow::Query>,
}

/// A query object made anew, or None after disabling the timer for good
/// (`supported`).
fn make_query(gl: &glow::Context, supported: &mut bool) -> Option<glow::Query> {
  match unsafe { gl.create_query() } {
    Ok(q) => Some(q),
    Err(e) => {
      log::warn!("[alloy] GPU timer query creation failed: {e}; disabling pass exec timing");
      *supported = false;
      None
    }
  }
}

impl PassTimer {
  pub fn new(gl: &glow::Context) -> Self {
    let ext = gl.supported_extensions();
    let disjoint_ext = ext.contains("GL_EXT_disjoint_timer_query");
    let v = gl.version();
    let desktop_core = !v.is_embedded && (v.major > 3 || (v.major == 3 && v.minor >= 3));
    let mut supported = disjoint_ext || desktop_core || ext.contains("GL_ARB_timer_query");
    if !supported {
      log::info!("[alloy] GPU timer queries unavailable; pass exec time will not be reported");
    } else {
      match attribution_probe(gl, disjoint_ext) {
        Ok(true) => {}
        Ok(false) => {
          supported = false;
          log::info!(
            "[alloy] GPU timer attribution failed its self-test (deferred pass execution is booked to the wrong query); pass exec time will not be reported"
          );
        }
        // No measurement either way; keep the timer rather than punishing a
        // probe failure, but say the numbers are unverified.
        Err(e) => log::warn!("[alloy] GPU timer attribution self-test could not run ({e}); timings are unverified"),
      }
    }
    PassTimer { supported, disjoint_ext, queue: SpanQueue::new() }
  }

  pub fn supported(&self) -> bool {
    self.supported
  }

  fn open(&mut self, gl: &glow::Context, query: glow::Query, what: Timed) {
    unsafe { gl.begin_query(glow::TIME_ELAPSED, query) };
    self.queue.opened(query, what);
  }

  /// Hold a frame span without timing it: until `end_frame`, `begin`
  /// declines (the passes inside go untimed) and `end_frame` issues no GL
  /// call.
  pub fn hold(&mut self) {
    self.queue.hold();
  }

  /// Start timing a pass. Returns false when the pass will not be timed
  /// (unsupported, inside another span, or the pending queue is full);
  /// `end` is then a no-op, so callers pair them unconditionally.
  pub fn begin(&mut self, gl: &glow::Context) -> bool {
    let supported = &mut self.supported;
    let timeable = *supported;
    let Some(query) = self.queue.begin_pass(timeable, || make_query(gl, supported)) else { return false };
    self.open(gl, query, Timed::Frame);
    true
  }

  /// End the pass started by `begin`, attributing it to `what`.
  pub fn end(&mut self, gl: &glow::Context, what: Timed) {
    if self.queue.end_pass() {
      unsafe { gl.end_query(glow::TIME_ELAPSED) };
      self.queue.ended(what);
    }
  }

  /// Open the frame's span. Without the timer, or without room in the
  /// pending queue, the frame is held instead.
  pub fn begin_frame(&mut self, gl: &glow::Context) {
    let supported = &mut self.supported;
    let timeable = *supported;
    if let Some(query) = self.queue.begin_frame(timeable, || make_query(gl, supported)) {
      self.open(gl, query, Timed::Frame);
    }
  }

  /// End the frame's span. Returns true when a query was closed, so the
  /// caller can flush it.
  pub fn end_frame(&mut self, gl: &glow::Context) -> bool {
    if !self.queue.end_frame() {
      return false;
    }
    unsafe { gl.end_query(glow::TIME_ELAPSED) };
    true
  }

  /// Harvest every retired query, in issue order, without blocking. Called
  /// once per raster command; a result not yet available ends the sweep
  /// (later queries cannot be available before earlier ones). A span past
  /// its wall-clock bound comes back dropped. A sweep that reads a disjoint
  /// event drops every span in it and voids every span still in flight
  /// (they began before the read), so those retire dropped too.
  pub(crate) fn poll(&mut self, gl: &glow::Context) -> Harvest {
    let mut out = Vec::new();
    if self.queue.is_empty() {
      return Harvest { spans: out, disjoint: false };
    }
    // Any pending query is in flight; the one still recording is never
    // available, so it simply stops the sweep like any other.
    while let Some(pending) = self.queue.front() {
      let mut available: u64 = 0;
      unsafe {
        gl.get_query_parameter_u64_with_offset(
          pending.query,
          glow::QUERY_RESULT_AVAILABLE,
          &mut available as *mut u64 as usize,
        )
      };
      if available == 0 {
        break;
      }
      let mut nanos: u64 = 0;
      unsafe {
        gl.get_query_parameter_u64_with_offset(pending.query, glow::QUERY_RESULT, &mut nanos as *mut u64 as usize)
      };
      self.queue.retire_front();
      if pending.void {
        out.push(PassExec { what: pending.what, micros: None });
        continue;
      }
      // A span cannot have executed longer than the wall clock between its
      // begin and its harvest; a larger reading is a bad read (stale query,
      // bogus counter) and no configuration may report more GPU time than
      // wall time (okf/done/gpu-timer-attribution.md, symptom 2).
      let micros = nanos / 1000;
      let wall_micros = pending.begun.elapsed().as_micros() as u64;
      if micros > wall_micros {
        log::debug!("[alloy] GPU timer read {micros}us exceeds its {wall_micros}us wall-clock bound; dropped");
        out.push(PassExec { what: pending.what, micros: None });
        continue;
      }
      out.push(PassExec { what: pending.what, micros: Some(micros) });
    }
    let mut disjoint = false;
    if !out.is_empty() && self.disjoint_ext {
      disjoint = unsafe { gl.get_parameter_i32(GPU_DISJOINT_EXT) } != 0;
      if disjoint {
        log::debug!("[alloy] GPU timer disjoint; dropping {} pass timings and the spans in flight", out.len());
        for exec in &mut out {
          exec.micros = None;
        }
        self.queue.void_pending();
      }
    }
    Harvest { spans: out, disjoint }
  }
}

/// Offscreen color target for one probe pass, deleted when the probe ends.
struct ProbeTarget {
  tex: glow::Texture,
  fbo: glow::Framebuffer,
}

fn probe_target(gl: &glow::Context) -> Result<ProbeTarget, String> {
  unsafe {
    let tex = gl.create_texture().map_err(|e| format!("glGenTextures failed: {e}"))?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, PROBE_SIZE, PROBE_SIZE);
    // Single-level storage: NEAREST keeps the texture sampling-complete
    // without mips.
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
    let fbo = match gl.create_framebuffer() {
      Ok(f) => f,
      Err(e) => {
        gl.delete_texture(tex);
        return Err(format!("glGenFramebuffers failed: {e}"));
      }
    };
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
    if status != glow::FRAMEBUFFER_COMPLETE {
      gl.delete_framebuffer(fbo);
      gl.delete_texture(tex);
      return Err(format!("probe framebuffer incomplete: {status:#x}"));
    }
    Ok(ProbeTarget { tex, fbo })
  }
}

fn drop_probe_target(gl: &glow::Context, t: ProbeTarget) {
  unsafe {
    gl.delete_framebuffer(t.fbo);
    gl.delete_texture(t.tex);
  }
}

/// Measure whether this driver books deferred pass execution to the pass's
/// own timer query. Pass A renders a deliberately expensive shader into an
/// offscreen target inside one `TIME_ELAPSED` query; pass B samples that
/// target through a trivial shader inside a second; a `glFinish` closes the
/// run. An honest driver books the heavy work to A's query. A driver that
/// defers tile execution until the result is sampled books it to B's, and
/// A's share of the total collapses - the exact failure that makes the
/// pass/frame split track draw order instead of work. Runs once on the
/// raster thread at startup, before any frame.
///
/// Ok(true): attribution held. Ok(false): caught lying. Err: the probe
/// itself could not run, so nothing was measured either way.
fn attribution_probe(gl: &glow::Context, disjoint_ext: bool) -> Result<bool, String> {
  let heavy_src = format!(
    "void main() {{\n  float acc = 0.0;\n  for (int i = 0; i < {PROBE_ITERATIONS}; i++) {{\n    acc += sin(vUV.x + float(i)) * cos(vUV.y + float(i));\n  }}\n  fragColor = vec4(vec3(acc / float({PROBE_ITERATIONS}) + 0.5), 1.0);\n}}\n"
  );
  // uSrc stays at its GL default, texture unit 0, where the run binds pass
  // A's target.
  let sample_src = "uniform sampler2D uSrc;\nvoid main() { fragColor = texture(uSrc, vUV); }";
  let heavy = ShaderProgram::new_fragment(gl, &heavy_src, true).map_err(|e| format!("heavy probe shader: {e}"))?;
  let sample = match ShaderProgram::new_fragment(gl, sample_src, true) {
    Ok(s) => s,
    Err(e) => {
      heavy.delete(gl);
      return Err(format!("sample probe shader: {e}"));
    }
  };
  let a = match probe_target(gl) {
    Ok(t) => t,
    Err(e) => {
      heavy.delete(gl);
      sample.delete(gl);
      return Err(e);
    }
  };
  let b = match probe_target(gl) {
    Ok(t) => t,
    Err(e) => {
      drop_probe_target(gl, a);
      heavy.delete(gl);
      sample.delete(gl);
      return Err(e);
    }
  };

  let verdict = probe_runs(gl, &heavy, &sample, &a, &b, disjoint_ext);
  unsafe {
    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    gl.bind_texture(glow::TEXTURE_2D, None);
    gl.use_program(None);
  }
  drop_probe_target(gl, a);
  drop_probe_target(gl, b);
  heavy.delete(gl);
  sample.delete(gl);
  verdict
}

/// The measurement loop of `attribution_probe`: PROBE_RUNS repetitions of
/// heavy-pass-into-A, sample-A-into-B, finish, read both queries. Owns only
/// the two query objects; the caller owns everything else and restores GL
/// state afterwards.
fn probe_runs(
  gl: &glow::Context,
  heavy: &ShaderProgram,
  sample: &ShaderProgram,
  a: &ProbeTarget,
  b: &ProbeTarget,
  disjoint_ext: bool,
) -> Result<bool, String> {
  let mut honest = 0u32;
  let mut broken = 0u32;
  unsafe {
    let qa = gl.create_query().map_err(|e| format!("glGenQueries failed: {e}"))?;
    let qb = match gl.create_query() {
      Ok(q) => q,
      Err(e) => {
        gl.delete_query(qa);
        return Err(format!("glGenQueries failed: {e}"));
      }
    };
    // Reading the disjoint flag clears it, so a disjoint left over from
    // context setup does not void the first run.
    if disjoint_ext {
      gl.get_parameter_i32(GPU_DISJOINT_EXT);
    }
    gl.disable(glow::SCISSOR_TEST);
    gl.disable(glow::DEPTH_TEST);
    gl.disable(glow::BLEND);
    gl.disable(glow::CULL_FACE);
    gl.viewport(0, 0, PROBE_SIZE, PROBE_SIZE);
    gl.bind_vertex_array(None);
    for run in 0..PROBE_RUNS {
      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(a.fbo));
      gl.use_program(Some(heavy.program));
      gl.begin_query(glow::TIME_ELAPSED, qa);
      gl.draw_arrays(glow::TRIANGLES, 0, 3);
      gl.end_query(glow::TIME_ELAPSED);

      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(b.fbo));
      gl.use_program(Some(sample.program));
      gl.active_texture(glow::TEXTURE0);
      gl.bind_texture(glow::TEXTURE_2D, Some(a.tex));
      gl.bind_sampler(0, None);
      gl.begin_query(glow::TIME_ELAPSED, qb);
      gl.draw_arrays(glow::TRIANGLES, 0, 3);
      gl.end_query(glow::TIME_ELAPSED);

      // The finish makes both results available and keeps a lying driver's
      // deferral inside this run.
      gl.finish();

      if disjoint_ext && gl.get_parameter_i32(GPU_DISJOINT_EXT) != 0 {
        log::debug!("[alloy] attribution probe run {run} hit a disjoint event; discarded");
        continue;
      }
      let mut heavy_nanos: u64 = 0;
      gl.get_query_parameter_u64_with_offset(qa, glow::QUERY_RESULT, &mut heavy_nanos as *mut u64 as usize);
      let mut sample_nanos: u64 = 0;
      gl.get_query_parameter_u64_with_offset(qb, glow::QUERY_RESULT, &mut sample_nanos as *mut u64 as usize);
      let total = heavy_nanos + sample_nanos;
      // A zero total means the queries cannot see the heavy pass at all:
      // a broken vote, not a discard.
      let share = if total > 0 { heavy_nanos as f64 / total as f64 } else { 0.0 };
      log::debug!(
        "[alloy] attribution probe run {run}: heavy {heavy_nanos}ns, sample {sample_nanos}ns, share {share:.2}"
      );
      if share >= ATTRIBUTION_MIN_SHARE {
        honest += 1;
      } else {
        broken += 1;
      }
    }
    gl.delete_query(qa);
    gl.delete_query(qb);
  }
  if honest + broken == 0 {
    return Err("every probe run hit a disjoint event".to_string());
  }
  Ok(honest > broken)
}
