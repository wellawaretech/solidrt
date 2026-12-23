//! Pass execution: one render into a target or the window - a fullscreen
//! fragment draw, or clear + an ordered list of mesh draws - with the
//! exhaustive GL save/restore that keeps the renderer (which shares this context
//! and caches state) working. Every change here needs that save/restore set
//! reviewed.

use glow::HasContext;
use std::time::Instant;

use super::entry::EntryBuffers;
use super::program::RenderPipeline;
use super::program::{ShaderProgram, FLIP_Y_UNIFORM};
use super::slicing::{
  note_bound, note_slices, Bound, Issue, RateMeter, SliceAxis, SliceGauge, SlicePlan, SLICE_WAIT_LIMIT_SECS,
  SLICE_WAIT_STEP_NS, SUBMISSION_BUDGET_MICROS,
};
use super::{prev_buffer, prev_framebuffer, prev_program, prev_sampler, prev_texture, prev_vertex_array};
use crate::gpu::texture::TextureShape;
use crate::gpu::vocab::{
  AttrKind, BlendMode, DrawRange, IndexFormat, ParamValue, PipelineDesc, StepMode, UniformKind, UniformSlot,
};

/// A resolved sampler input for a pass: uniform name, source GL texture, the
/// sampler object carrying the source's declared filter/wrap (None for
/// internal textures - window layers, the MSAA resolve - which keep their
/// texture-object state), and the shape that picks the name's bind target.
pub struct PassInput {
  pub name: String,
  pub texture: glow::Texture,
  pub sampler: Option<glow::Sampler>,
  pub shape: TextureShape,
}

impl PassInput {
  /// A 2D input (every internal texture, and every registered texture of
  /// the 2D shape).
  pub fn d2(name: impl Into<String>, texture: glow::Texture, sampler: Option<glow::Sampler>) -> Self {
    PassInput { name: name.into(), texture, sampler, shape: TextureShape::D2 }
  }

  fn target(&self) -> u32 {
    bind_target(self.shape)
  }
}

/// The GL bind target of a texture shape: every use of a name (creation,
/// upload, mip generation, the pass bind) goes through its shape's target.
pub(crate) fn bind_target(shape: TextureShape) -> u32 {
  match shape {
    TextureShape::D2 => glow::TEXTURE_2D,
    TextureShape::Cube => glow::TEXTURE_CUBE_MAP,
    TextureShape::D3 => glow::TEXTURE_3D,
    TextureShape::D2Array => glow::TEXTURE_2D_ARRAY,
  }
}

/// The `TEXTURE_BINDING_*` query of a shape's target, for the save/restore
/// around any bind on it.
pub(crate) fn binding_query(shape: TextureShape) -> u32 {
  match shape {
    TextureShape::D2 => glow::TEXTURE_BINDING_2D,
    TextureShape::Cube => glow::TEXTURE_BINDING_CUBE_MAP,
    TextureShape::D3 => glow::TEXTURE_BINDING_3D,
    TextureShape::D2Array => glow::TEXTURE_BINDING_2D_ARRAY,
  }
}

/// A texture unit's bindings as found before a pass touched it: the texture
/// name on each of the four targets a pass may bind on and the sampler
/// object, restored when the pass ends.
struct SavedUnit {
  unit: u32,
  texture_2d: i32,
  texture_cube: i32,
  texture_3d: i32,
  texture_2d_array: i32,
  sampler: i32,
}

/// One resolved draw of a mesh pass: the entry's program and draw state plus
/// its resolved sampler inputs, ready for the raster thread to execute in
/// list order.
pub(super) struct ResolvedDraw<'a> {
  pub(super) program: &'a ShaderProgram,
  pub(super) desc: &'a PipelineDesc,
  pub(super) vao: glow::VertexArray,
  /// The entry's buffers, for re-pointing the instance-step layouts when
  /// the draw is issued in instance slices (see `issue_draw`).
  pub(super) buffers: &'a EntryBuffers,
  pub(super) range: DrawRange,
  /// Present = draw indexed (`range` counts indices): the index buffer is
  /// already captured in `vao`, so the format is all the draw call needs.
  pub(super) index: Option<IndexFormat>,
  pub(super) params: &'a [(String, ParamValue)],
  pub(super) inputs: Vec<PassInput>,
  /// The entry's submission-budget memory (gl::slicing).
  pub(super) gauge: &'a SliceGauge,
  /// The entry's label, or its pipeline's, for the slicing log line.
  pub(super) label: Option<&'a str>,
  /// The instance record the instance-step attributes start at, by
  /// attribute offset (ES 3.0 has no base instance; a nonzero first vertex
  /// is avoided too, see okf/notes/gpu-driver-faults.md, angle
  /// disableBaseInstanceVertex and skia fDrawArraysBaseVertexIsBroken): a
  /// run of a host's records between its stand-ins, or a stand-in's host
  /// record. 0 is the VAO as `build_vao` made it. Also angle
  /// shiftInstancedArrayDataWithOffset (Apple, Intel): no first-instance
  /// offset reaches the driver, only the pointers move. A stand-in heavy
  /// enough to be sliced (gl::slicing) is cut on the vertex axis (it draws
  /// one instance): an indexed one (a skeleton) offsets its index range,
  /// an element offset and no base vertex; an unindexed one draws from a
  /// nonzero first vertex, as every sliced unindexed draw does (the open
  /// check "A draw from a nonzero first vertex, on Adreno").
  pub(super) first_instance: u32,
  /// A stand-in's host buffers: its instance-step attributes read the
  /// host's records (at `first_instance`), not buffers of its own.
  pub(super) instance_buffers: Option<&'a EntryBuffers>,
  /// The last run of a host cut by stand-ins: its VAO is pointed back at
  /// record 0 after it, once per host, as `build_vao` made it.
  pub(super) restore_instances: bool,
  /// The pipeline, whose attribute locations the pointing reads.
  pub(super) pipeline: &'a RenderPipeline,
}

impl ResolvedDraw<'_> {
  /// Whether the draw points its instance attributes away from where its
  /// VAO keeps them (a host run past its first record, a stand-in on its
  /// host's record, or the run that puts the host's pointers back).
  pub(super) fn points_instances(&self) -> bool {
    self.first_instance != 0 || self.instance_buffers.is_some() || self.restore_instances
  }

  /// A copy of the draw, its inputs cloned: a host's runs between its
  /// stand-ins share one resolve.
  pub(super) fn cloned(&self) -> Self {
    ResolvedDraw {
      program: self.program,
      desc: self.desc,
      vao: self.vao,
      buffers: self.buffers,
      range: self.range,
      index: self.index,
      params: self.params,
      inputs: self
        .inputs
        .iter()
        .map(|i| PassInput { name: i.name.clone(), texture: i.texture, sampler: i.sampler, shape: i.shape })
        .collect(),
      gauge: self.gauge,
      label: self.label,
      first_instance: self.first_instance,
      instance_buffers: self.instance_buffers,
      restore_instances: self.restore_instances,
      pipeline: self.pipeline,
    }
  }
}

/// One group of a mesh pass: an ordered run of draws sharing a viewport, a
/// scissor, a clear and the shared params. Rectangles are in viewport
/// pixels, which for a target is image space (row 0 = top). `viewport`
/// None is the pass viewport, Some a sub-target's rectangle; `scissor`
/// None draws unconfined with no wipe of its own (a full render's own
/// entries: the pass-level clear covers them), Some confines the group to
/// the rectangle and wipes it before the draws - `clear` the color when
/// given, `clear_depth` the depth to the far plane. A tile group sets both
/// to the tile; a damage group keeps its owner's viewport and scissors to
/// one damage rectangle, so it draws the same picture cut down. The wipe
/// is a covering-triangle DRAW through the pass's `tile_clear` program
/// (under the group's viewport, cut by the scissor), never a scissored
/// glClear: on a tiled GPU a glClear mid-pass ends the pass and restarts
/// it with a full load/store of the whole surface, which cost more than
/// the passes the tiles were merged to save (measured on an Adreno 610).
/// `iResolution` is the group's viewport size.
pub(super) struct DrawGroup<'a> {
  pub(super) viewport: Option<(i32, i32, u32, u32)>,
  pub(super) scissor: Option<(i32, i32, u32, u32)>,
  /// Whether the group's draws write their submission-budget gauges
  /// (gl::slicing). False for a damage group: its draws run under a
  /// scissor that discards most fragments, so their cost per vertex reads
  /// low, and a gauge measured there would plan the next full render as one
  /// submission that runs far past the budget. Such a group plans from the
  /// gauge and leaves it as it was.
  pub(super) measure: bool,
  pub(super) clear: Option<[f32; 4]>,
  pub(super) clear_depth: bool,
  pub(super) shared: &'a [(String, ParamValue)],
  pub(super) draws: &'a [ResolvedDraw<'a>],
}

/// The tile-clear program's fragment stage (over the fullscreen vertex
/// stage `ShaderProgram::new_fragment` supplies): the clear color, and the
/// far plane into depth. Compiled once per raster thread by the owner.
pub const TILE_CLEAR_FRAGMENT: &str = "uniform vec4 uColor;\nvoid main() { fragColor = uColor; gl_FragDepth = 1.0; }";

thread_local! {
  // Vertices (indices on an indexed draw) the passes on this thread have
  // submitted since the last take, from the draw ranges at issue: the
  // count that says whether a pass is vertex-bound before any timer is
  // read (okf/done/gpu-vertex-fill-attribution.md). A thread-local rather
  // than a return value so every path from a target's render to run_pass
  // keeps its signature; the pass-accounting owner (raster::timed_pass)
  // takes it around each pass.
  static VERTICES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Read and zero the vertices submitted on this thread since the last take.
pub(crate) fn take_vertices() -> u64 {
  VERTICES.with(|c| c.replace(0))
}

/// What a `run_pass` invocation executes.
pub(super) enum PassDraw<'a> {
  /// Attributeless triangles (vertex fetch via gl_VertexID): the window
  /// shader, node shader passes, the copy program.
  /// `clear` first when the geometry is not guaranteed to cover the target.
  /// `blend` composites the draw over the target's existing contents with
  /// premultiplied alpha (the overlay composite) instead of overwriting.
  /// `flip_y` is the runtime vertex stage's orientation (see
  /// `apply_program`): true only for the window shader pass.
  Fullscreen {
    program: &'a ShaderProgram,
    params: &'a [(String, ParamValue)],
    textures: &'a [PassInput],
    vertex_count: i32,
    clear: Option<[f32; 4]>,
    blend: bool,
    flip_y: bool,
  },
  /// A mesh target's pass: the pass-level clear once (`clear` = the color,
  /// absent under loadOp "load" or on a partial render - some tiles, or
  /// some damage rectangles; `clear_depth` = the depth buffer too), then
  /// the groups in order, each group's draw entries
  /// in list order with their own program, uniforms, inputs, VAO, and
  /// pipeline blend/depth state. `depth` says the target owns depth storage
  /// (entries may test against it). Each group's `shared` carries the
  /// target-level params every entry of the group gets, applied before the
  /// entry's own so an entry naming the same uniform overrides the shared
  /// value. `tile_clear` is the program the groups' rectangle wipes draw
  /// with (see `DrawGroup`); None skips those wipes (the owner failed to
  /// compile it, already logged, and renders damage in full instead).
  Draws {
    clear: Option<[f32; 4]>,
    clear_depth: bool,
    depth: bool,
    groups: &'a [DrawGroup<'a>],
    tile_clear: Option<&'a ShaderProgram>,
    /// Invert the front-face rule for every culled entry: a cube draw
    /// target's face pass, whose image is the x mirror of a 2D target's
    /// (GL cube faces are seen from outside), so a pipeline's cull mode
    /// keeps its meaning there.
    invert_winding: bool,
  },
}

/// Set one uniform from a param value, dispatching on the reflected slot
/// (element kind + declared array size) through the `v` slice forms, which
/// serve a single value and a flat array with the same call. A component
/// count that does not match the declaration is skipped with a warning
/// (renders run on the raster thread after fire-and-forget commands, so
/// there is no JS call site left to throw at), as is a kind outside the
/// supported set - notably samplers, which are bound via `textures`, not
/// params.
fn apply_uniform(gl: &glow::Context, name: &str, loc: &glow::UniformLocation, slot: UniformSlot, value: &ParamValue) {
  let c = value.components();
  if slot.components() != Some(c.len()) {
    let declared = match slot.kind {
      UniformKind::Other(utype) => format!("type {utype:#x}"),
      _ => slot.glsl_name(),
    };
    log::warn!("[shader] param '{name}' has {} component(s), which does not fit uniform {declared}; skipped", c.len());
    return;
  }
  unsafe {
    match slot.kind {
      UniformKind::Float => gl.uniform_1_f32_slice(Some(loc), c),
      UniformKind::Int | UniformKind::Bool => {
        let ints: Vec<i32> = c.iter().map(|v| *v as i32).collect();
        gl.uniform_1_i32_slice(Some(loc), &ints);
      }
      UniformKind::Vec2 => gl.uniform_2_f32_slice(Some(loc), c),
      UniformKind::Vec3 => gl.uniform_3_f32_slice(Some(loc), c),
      UniformKind::Vec4 => gl.uniform_4_f32_slice(Some(loc), c),
      UniformKind::Mat4 => gl.uniform_matrix_4_f32_slice(Some(loc), false, c),
      // No component count, so the guard above already returned.
      UniformKind::Sampler2D
      | UniformKind::Sampler2DShadow
      | UniformKind::SamplerCube
      | UniformKind::USampler2D
      | UniformKind::Sampler3D
      | UniformKind::Sampler2DArray
      | UniformKind::USampler3D
      | UniformKind::USampler2DArray
      | UniformKind::Inactive
      | UniformKind::Other(_) => {}
    }
  }
}

/// Apply params to the bound program by uniform name; a name the program
/// does not declare is skipped (how a shared param covers only the entries
/// whose program declares it).
fn apply_params(gl: &glow::Context, program: &ShaderProgram, params: &[(String, ParamValue)]) {
  for (name, value) in params {
    if let Some((loc, slot)) = program.uniform(name) {
      apply_uniform(gl, name, loc, *slot, value);
    }
  }
}

/// Bind `program` and fill `iResolution` plus the given params by uniform
/// name. The headers declare iResolution as vec2; a raw source may declare
/// it vec3 (a common convention in ported shaders), which gets the size with
/// z = 1. A program over the runtime vertex stage also gets its orientation
/// uniform, 1 when `flip_y` (the window pass: FBO 0 is y-up) and 0
/// otherwise, written on every pass: it is program state, and one program
/// may serve the window pass and a target pass in the same frame.
fn apply_program(
  gl: &glow::Context,
  program: &ShaderProgram,
  width: u32,
  height: u32,
  params: &[(String, ParamValue)],
  flip_y: bool,
) {
  unsafe {
    gl.use_program(Some(program.program));
    match program.uniform("iResolution") {
      Some((loc, UniformSlot { kind: UniformKind::Vec2, .. })) => {
        gl.uniform_2_f32(Some(loc), width as f32, height as f32)
      }
      Some((loc, UniformSlot { kind: UniformKind::Vec3, .. })) => {
        gl.uniform_3_f32(Some(loc), width as f32, height as f32, 1.0)
      }
      _ => {}
    }
    if program.runtime_vertex() {
      if let Some((loc, _)) = program.uniform(FLIP_Y_UNIFORM) {
        gl.uniform_1_f32(Some(loc), if flip_y { 1.0 } else { 0.0 });
      }
    }
  }
  apply_params(gl, program, params);
}

/// Bind each resolved sampler input to its own texture unit on its shape's
/// target, bind the input's
/// sampler object on that unit (its declared filter/wrap; the bound sampler
/// overrides texture-object parameters, which the renderer rewrites at will on
/// textures it draws), and point the sampler uniform at the unit. The prior
/// texture and sampler binding of each unit is saved into `saved` the FIRST
/// time the pass touches it - draws reuse units from 0 up, so one save per
/// unit covers the whole pass - and the caller restores them all at the end,
/// so the renderer (which assumes its own units) is not left looking at our
/// textures or sampling through our state.
/// Unit-cap backstop: the UI side validates binding counts against the
/// mirrored device limits at the call site, so reaching the cap here means
/// the mirrors diverged. Past the limit the bind itself errors and the draw
/// samples garbage, so drop the input and say which.
fn bind_inputs(
  gl: &glow::Context,
  program: &ShaderProgram,
  inputs: &[PassInput],
  saved: &mut Vec<SavedUnit>,
  max_units: usize,
) {
  unsafe {
    for (unit, input) in inputs.iter().enumerate() {
      let name = &input.name;
      if unit >= max_units {
        log::warn!(
          "[shader] sampler input '{name}' exceeds this device's texture unit limit ({max_units} per pass); skipped"
        );
        continue;
      }
      let Some((loc, _)) = program.uniform(name) else { continue };
      let unit = unit as u32;
      gl.active_texture(glow::TEXTURE0 + unit);
      if !saved.iter().any(|s| s.unit == unit) {
        saved.push(SavedUnit {
          unit,
          texture_2d: gl.get_parameter_i32(glow::TEXTURE_BINDING_2D),
          texture_cube: gl.get_parameter_i32(glow::TEXTURE_BINDING_CUBE_MAP),
          texture_3d: gl.get_parameter_i32(glow::TEXTURE_BINDING_3D),
          texture_2d_array: gl.get_parameter_i32(glow::TEXTURE_BINDING_2D_ARRAY),
          sampler: gl.get_parameter_i32(glow::SAMPLER_BINDING),
        });
      }
      gl.bind_texture(input.target(), Some(input.texture));
      gl.bind_sampler(unit, input.sampler);
      gl.uniform_1_i32(Some(loc), unit as i32);
    }
  }
}

/// Draw `program` once into the window framebuffer (`window`: None is FBO 0,
/// Some the headless window target) at the window's pixel size: the window
/// shader pass. Attributeless, `vertex_count` vertices as triangles (3 = the
/// covering triangle). The framebuffer is cleared to opaque black first, so
/// a program whose geometry does not cover the window still presents a
/// defined frame. `textures` carries the resolved sampler inputs (the layer
/// as `uSource` first); uniforms fill by name as in every pass. The one pass
/// that flips a runtime-vertex program (FBO 0 is y-up), so its vUV stays
/// top-left over the window.
#[allow(clippy::too_many_arguments)]
pub fn render_program_to_window(
  gl: &glow::Context,
  program: &ShaderProgram,
  window: Option<glow::Framebuffer>,
  width: u32,
  height: u32,
  params: &[(String, ParamValue)],
  textures: &[PassInput],
  vertex_count: i32,
) {
  let draw = PassDraw::Fullscreen {
    program,
    params,
    textures,
    vertex_count,
    clear: Some([0.0, 0.0, 0.0, 1.0]),
    blend: false,
    flip_y: true,
  };
  run_pass(gl, window, (0, 0), width, height, None, draw);
}

/// Composite `program`'s output over the window framebuffer's existing
/// contents (`window` as in `render_program_to_window`) at the viewport
/// rectangle `origin`/`size` (GL bottom-up coordinates), inside `scissor`
/// where one is given: no clear, premultiplied-alpha blending - the stats
/// overlay draw over the finished frame. A rectangle partly outside the
/// window is clipped by the viewport transform.
pub fn composite_program_over_window(
  gl: &glow::Context,
  program: &ShaderProgram,
  window: Option<glow::Framebuffer>,
  origin: (i32, i32),
  size: (u32, u32),
  scissor: Option<(i32, i32, i32, i32)>,
  textures: &[PassInput],
) {
  let draw =
    PassDraw::Fullscreen { program, params: &[], textures, vertex_count: 3, clear: None, blend: true, flip_y: false };
  run_pass(gl, window, origin, size.0, size.1, scissor, draw);
}

/// Replace the window framebuffer's pixels (`window` as in
/// `render_program_to_window`) inside `scissor` with `program`'s output,
/// drawn over the viewport rectangle at `origin` of `size` (all GL
/// bottom-up coordinates): no clear, no blending - the patch layer's copy
/// into the window (`RasterState::draw_window_patch`), which places the
/// whole layer at the patch and keeps the write to the patch. Nothing
/// outside `scissor` is written.
pub fn copy_program_into_window(
  gl: &glow::Context,
  program: &ShaderProgram,
  window: Option<glow::Framebuffer>,
  origin: (i32, i32),
  size: (u32, u32),
  scissor: (i32, i32, i32, i32),
  textures: &[PassInput],
) {
  let draw =
    PassDraw::Fullscreen { program, params: &[], textures, vertex_count: 3, clear: None, blend: false, flip_y: false };
  run_pass(gl, window, origin, size.0, size.1, Some(scissor), draw);
}

/// Run one fullscreen draw of `program` into `fbo` (None = the default
/// framebuffer), no clear: the covering triangle writes every pixel. The
/// in-tile MSAA resolve consumes its resolved texture through this instead of
/// a blit (see `gl::draw::draw_and_resolve` for why a blit is not an option there);
/// node shader passes (shaded snapshot boundaries) run through it with their
/// declared params.
pub fn render_program_to_fbo(
  gl: &glow::Context,
  program: &ShaderProgram,
  fbo: Option<glow::Framebuffer>,
  width: u32,
  height: u32,
  params: &[(String, ParamValue)],
  textures: &[PassInput],
  scissor: Option<(i32, i32, i32, i32)>,
) {
  let draw =
    PassDraw::Fullscreen { program, params, textures, vertex_count: 3, clear: None, blend: false, flip_y: false };
  run_pass(gl, fbo, (0, 0), width, height, scissor, draw);
}

/// Run one pass into `fbo` (None = the default framebuffer) at viewport
/// `origin` + `width` x `height` (origin is (0, 0) for every whole-target
/// pass; only the overlay composite and the patch copy position a
/// sub-rectangle): neutralize
/// every piece of fixed-function state that could clip or blend the output
/// away, execute the draw(s), and restore all of it. The save/restore set
/// must stay exhaustive: the renderer runs full render passes on this same
/// context (the process's only one) and both leaves state behind and caches
/// what it set (see the comments below).
pub(super) fn run_pass(
  gl: &glow::Context,
  fbo: Option<glow::Framebuffer>,
  origin: (i32, i32),
  width: u32,
  height: u32,
  scissor: Option<(i32, i32, i32, i32)>,
  draw: PassDraw,
) {
  unsafe {
    let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
    let prev_program_name = gl.get_parameter_i32(glow::CURRENT_PROGRAM);
    let prev_active = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
    let mut prev_vp = [0i32; 4];
    gl.get_parameter_i32_slice(glow::VIEWPORT, &mut prev_vp);
    let mut prev_scissor_box = [0i32; 4];
    gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut prev_scissor_box);
    let blend = gl.is_enabled(glow::BLEND);
    let depth = gl.is_enabled(glow::DEPTH_TEST);
    let scissor_was_on = gl.is_enabled(glow::SCISSOR_TEST);
    let cull = gl.is_enabled(glow::CULL_FACE);

    gl.bind_framebuffer(glow::FRAMEBUFFER, fbo);
    gl.viewport(origin.0, origin.1, width as i32, height as i32);

    // Fixed-function state that could clip or blend the output away is off
    // for both paths; the mesh draws opt depth testing and blending back in
    // per entry below. This set must be exhaustive: the renderer runs full render
    // passes on this same context (the process's only one) and may have left
    // any of the states below active - e.g. rasterizer discard or a zero
    // sample coverage silently kills every draw while clears still land.
    gl.disable(glow::BLEND);
    gl.disable(glow::DEPTH_TEST);
    gl.disable(glow::SCISSOR_TEST);
    gl.disable(glow::CULL_FACE);
    let stencil = gl.is_enabled(glow::STENCIL_TEST);
    let discard = gl.is_enabled(glow::RASTERIZER_DISCARD);
    let alpha_to_coverage = gl.is_enabled(glow::SAMPLE_ALPHA_TO_COVERAGE);
    let sample_coverage = gl.is_enabled(glow::SAMPLE_COVERAGE);
    let polygon_offset = gl.is_enabled(glow::POLYGON_OFFSET_FILL);
    let mut prev_color_mask = [0i32; 4];
    gl.get_parameter_i32_slice(glow::COLOR_WRITEMASK, &mut prev_color_mask);
    let mut prev_depth_range = [0f32; 2];
    gl.get_parameter_f32_slice(glow::DEPTH_RANGE, &mut prev_depth_range);
    gl.disable(glow::STENCIL_TEST);
    gl.disable(glow::RASTERIZER_DISCARD);
    gl.disable(glow::SAMPLE_ALPHA_TO_COVERAGE);
    gl.disable(glow::SAMPLE_COVERAGE);
    gl.disable(glow::POLYGON_OFFSET_FILL);
    gl.color_mask(true, true, true, true);
    gl.depth_range_f32(0.0, 1.0);

    // A caller-confined pass (the partial-repaint resolve copy, the patch
    // layer's copy): the draw
    // writes only inside `scissor` (GL bottom-up coordinates). Applied after
    // the neutralize above; undone with the box restored below.
    if let Some((sx, sy, sw, sh)) = scissor {
      gl.enable(glow::SCISSOR_TEST);
      gl.scissor(sx, sy, sw, sh);
    }

    // Per-unit texture/sampler bindings saved on first touch, restored once
    // at the end (see bind_inputs).
    let max_units = gl.get_parameter_i32(glow::MAX_TEXTURE_IMAGE_UNITS).max(1) as usize;
    let mut saved_units: Vec<SavedUnit> = Vec::new();
    let mut vertices: u64 = 0;

    match draw {
      PassDraw::Fullscreen { program, params, textures, vertex_count, clear, blend: blended, flip_y } => {
        vertices += vertex_count.max(0) as u64;
        apply_program(gl, program, width, height, params, flip_y);
        bind_inputs(gl, program, textures, &mut saved_units, max_units);
        // The covering triangle writes opaque coverage over the whole target,
        // so a clear only happens when the caller asked for one (geometry not
        // guaranteed to cover). Clear color is renderer-cached state: save
        // and restore it around the clear.
        if let Some([r, g, b, a]) = clear {
          let mut prev_clear = [0f32; 4];
          gl.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut prev_clear);
          gl.clear_color(r, g, b, a);
          gl.clear(glow::COLOR_BUFFER_BIT);
          gl.clear_color(prev_clear[0], prev_clear[1], prev_clear[2], prev_clear[3]);
        }
        if blended {
          // Premultiplied-alpha composite over the target's existing
          // contents. The blend func is renderer-cached state, same as in
          // the mesh arm: save and restore it; the enable toggle is already
          // restored by the outer save.
          let prev_blend_func = [
            gl.get_parameter_i32(glow::BLEND_SRC_RGB) as u32,
            gl.get_parameter_i32(glow::BLEND_DST_RGB) as u32,
            gl.get_parameter_i32(glow::BLEND_SRC_ALPHA) as u32,
            gl.get_parameter_i32(glow::BLEND_DST_ALPHA) as u32,
          ];
          gl.enable(glow::BLEND);
          gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
          gl.draw_arrays(glow::TRIANGLES, 0, vertex_count);
          gl.disable(glow::BLEND);
          gl.blend_func_separate(prev_blend_func[0], prev_blend_func[1], prev_blend_func[2], prev_blend_func[3]);
        } else {
          gl.draw_arrays(glow::TRIANGLES, 0, vertex_count);
        }
      }
      PassDraw::Draws { clear, clear_depth, depth: has_depth, groups, tile_clear, invert_winding } => {
        // Mesh pass: geometry does not cover the target, so clear first -
        // once, at the top; every entry then draws over the shared result.
        // Clear color, depth mask, depth func, clear-depth value, the blend
        // func, the scissor box and the cull face/winding are
        // renderer-cached state: save all of them here and restore after
        // the list. With loadOp "load" (manual targets only) the color
        // buffer keeps its previous contents - the accumulation unlock -
        // while depth stays per-render scratch and clears with every full
        // render. A partial render (only some sub-targets or some damage
        // rectangles redrawn) clears nothing at the pass level: each group
        // wipes its own rectangle with a covering draw and the rest of the
        // storage keeps its pixels.
        let prev_vao = gl.get_parameter_i32(glow::VERTEX_ARRAY_BINDING);
        // The array-buffer binding is renderer-cached state the instance
        // pointing rebinds (`point_instances_at`): read once per pass and
        // restored at its end, and only in a pass that points instances (a
        // host cut by a stand-in), so any other pass issues no extra call.
        let points = groups.iter().any(|g| g.draws.iter().any(ResolvedDraw::points_instances));
        let prev_ab = if points { Some(gl.get_parameter_i32(glow::ARRAY_BUFFER_BINDING)) } else { None };
        let mut prev_clear = [0f32; 4];
        gl.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut prev_clear);
        let prev_depth_mask = gl.get_parameter_i32(glow::DEPTH_WRITEMASK) != 0;
        let prev_depth_func = gl.get_parameter_i32(glow::DEPTH_FUNC) as u32;
        let prev_clear_depth = gl.get_parameter_f32(glow::DEPTH_CLEAR_VALUE);
        let prev_blend_func = [
          gl.get_parameter_i32(glow::BLEND_SRC_RGB) as u32,
          gl.get_parameter_i32(glow::BLEND_DST_RGB) as u32,
          gl.get_parameter_i32(glow::BLEND_SRC_ALPHA) as u32,
          gl.get_parameter_i32(glow::BLEND_DST_ALPHA) as u32,
        ];
        let prev_cull_face = gl.get_parameter_i32(glow::CULL_FACE_MODE) as u32;
        let prev_front_face = gl.get_parameter_i32(glow::FRONT_FACE) as u32;

        // The clear always writes depth (glClear honors the write mask).
        // the renderer's clip-culling passes set their own depth-clear value
        // (0.0) on this context; clearing with that inverts the test and
        // silently discards every fragment. Always clear to the far plane.
        gl.depth_mask(true);
        gl.clear_depth_f32(1.0);
        let clear_bits = |color: Option<[f32; 4]>, depth: bool| -> u32 {
          let color_bit = match color {
            Some([r, g, b, a]) => {
              gl.clear_color(r, g, b, a);
              glow::COLOR_BUFFER_BIT
            }
            None => 0,
          };
          color_bit | if depth { glow::DEPTH_BUFFER_BIT } else { 0 }
        };
        let bits = clear_bits(clear, clear_depth && has_depth);
        if bits != 0 {
          gl.clear(bits);
        }

        for group in groups {
          // The group's viewport (a sub-target's rectangle, or the pass's),
          // then its scissor: the scissor is what confines the wipe and the
          // draws, the viewport transforms them. A group without a scissor
          // runs unconfined and wipes nothing.
          let (gw, gh) = match group.viewport {
            Some((x, y, w, h)) => {
              gl.viewport(x, y, w as i32, h as i32);
              (w, h)
            }
            None => {
              gl.viewport(origin.0, origin.1, width as i32, height as i32);
              (width, height)
            }
          };
          match group.scissor {
            Some((x, y, w, h)) => {
              gl.scissor(x, y, w as i32, h as i32);
              gl.enable(glow::SCISSOR_TEST);
              // The rectangle wipe: a covering triangle writing the clear
              // color (masked off when only depth clears) and the far plane
              // (depth test ALWAYS so every fragment lands; skipped when
              // depth does not clear). A draw, not a glClear - see DrawGroup.
              let clear_depth = group.clear_depth && has_depth;
              if let (Some(program), true) = (tile_clear, group.clear.is_some() || clear_depth) {
                let color = group.clear.unwrap_or([0.0; 4]);
                let params = [("uColor".to_string(), ParamValue::Array(color.to_vec()))];
                apply_program(gl, program, gw, gh, &params, false);
                gl.color_mask(
                  group.clear.is_some(),
                  group.clear.is_some(),
                  group.clear.is_some(),
                  group.clear.is_some(),
                );
                if clear_depth {
                  gl.enable(glow::DEPTH_TEST);
                  gl.depth_func(glow::ALWAYS);
                  gl.depth_mask(true);
                } else {
                  gl.disable(glow::DEPTH_TEST);
                }
                gl.disable(glow::BLEND);
                gl.disable(glow::CULL_FACE);
                gl.bind_vertex_array(None);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.color_mask(true, true, true, true);
                gl.depth_func(glow::LESS);
              }
            }
            None => gl.disable(glow::SCISSOR_TEST),
          }
          for d in group.draws {
            // Shared params first, the entry's own second: an entry naming the
            // same uniform overwrites the shared value (specific beats general).
            apply_program(gl, d.program, gw, gh, group.shared, false);
            apply_params(gl, d.program, d.params);
            bind_inputs(gl, d.program, &d.inputs, &mut saved_units, max_units);
            // Depth test and write per entry: the pipeline's declared depth
            // state, against the target-owned storage.
            match (has_depth, d.desc.depth) {
              (true, Some(state)) => {
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(glow::LESS);
                gl.depth_mask(state.write);
              }
              _ => gl.disable(glow::DEPTH_TEST),
            }
            match d.desc.blend {
              Some(BlendMode::Add) => {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE);
              }
              Some(BlendMode::Multiply) => {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::DST_COLOR, glow::ZERO);
              }
              Some(BlendMode::Alpha) => {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
              }
              None => gl.disable(glow::BLEND),
            }
            // Face culling per entry: winding is pinned (the renderer may have
            // left either behind) to CW - which is counter-clockwise AS
            // DISPLAYED, because the displayed image is the y flip of GL
            // window space. That makes "front" mean what WebGPU's
            // framebuffer-space rule means: counter-clockwise on screen, so
            // standard meshes drawn with the usual y negation cull the
            // intuitive way.
            match d.desc.cull {
              Some(mode) => {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(mode.gl());
                gl.front_face(if invert_winding { glow::CCW } else { glow::CW });
              }
              None => gl.disable(glow::CULL_FACE),
            }
            gl.bind_vertex_array(Some(d.vao));
            let instances = d.range.instance_count.max(0) as u64;
            vertices += d.range.vertex_count.max(0) as u64 * instances;
            // A run of a host's records past its first, or a stand-in on
            // its host's record: the instance pointers start there. A
            // host's run puts its VAO back after; a stand-in's VAO is
            // pointed again at every draw.
            if d.points_instances() {
              point_instances(gl, d, 0);
            }
            issue_draw(gl, d, group.measure);
            if d.restore_instances {
              point_instances_at(gl, d, d.buffers, 0);
            }
          }
        }

        // Re-disable what the entries may have enabled (the outer restore
        // only re-enables) and put the renderer-cached values back.
        gl.disable(glow::BLEND);
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.disable(glow::SCISSOR_TEST);
        gl.scissor(prev_scissor_box[0], prev_scissor_box[1], prev_scissor_box[2], prev_scissor_box[3]);
        gl.blend_func_separate(prev_blend_func[0], prev_blend_func[1], prev_blend_func[2], prev_blend_func[3]);
        gl.cull_face(prev_cull_face);
        gl.front_face(prev_front_face);
        gl.bind_vertex_array(prev_vertex_array(prev_vao));
        if let Some(ab) = prev_ab {
          gl.bind_buffer(glow::ARRAY_BUFFER, prev_buffer(ab));
        }
        gl.clear_color(prev_clear[0], prev_clear[1], prev_clear[2], prev_clear[3]);
        gl.depth_mask(prev_depth_mask);
        gl.depth_func(prev_depth_func);
        gl.clear_depth_f32(prev_clear_depth);
      }
    }

    if scissor.is_some() {
      gl.disable(glow::SCISSOR_TEST);
      gl.scissor(prev_scissor_box[0], prev_scissor_box[1], prev_scissor_box[2], prev_scissor_box[3]);
    }

    // Restore prior GL state for the renderer.
    if stencil {
      gl.enable(glow::STENCIL_TEST);
    }
    if discard {
      gl.enable(glow::RASTERIZER_DISCARD);
    }
    if alpha_to_coverage {
      gl.enable(glow::SAMPLE_ALPHA_TO_COVERAGE);
    }
    if sample_coverage {
      gl.enable(glow::SAMPLE_COVERAGE);
    }
    if polygon_offset {
      gl.enable(glow::POLYGON_OFFSET_FILL);
    }
    gl.color_mask(prev_color_mask[0] != 0, prev_color_mask[1] != 0, prev_color_mask[2] != 0, prev_color_mask[3] != 0);
    gl.depth_range_f32(prev_depth_range[0], prev_depth_range[1]);
    for s in saved_units {
      gl.active_texture(glow::TEXTURE0 + s.unit);
      gl.bind_texture(glow::TEXTURE_2D, prev_texture(s.texture_2d));
      gl.bind_texture(glow::TEXTURE_CUBE_MAP, prev_texture(s.texture_cube));
      gl.bind_texture(glow::TEXTURE_3D, prev_texture(s.texture_3d));
      gl.bind_texture(glow::TEXTURE_2D_ARRAY, prev_texture(s.texture_2d_array));
      gl.bind_sampler(s.unit, prev_sampler(s.sampler));
    }
    gl.active_texture(prev_active as u32);
    gl.use_program(prev_program(prev_program_name));
    gl.bind_framebuffer(glow::FRAMEBUFFER, prev_framebuffer(prev_fbo));
    gl.viewport(prev_vp[0], prev_vp[1], prev_vp[2], prev_vp[3]);
    if blend {
      gl.enable(glow::BLEND);
    }
    if depth {
      gl.enable(glow::DEPTH_TEST);
    }
    if scissor_was_on {
      gl.enable(glow::SCISSOR_TEST);
    }
    if cull {
      gl.enable(glow::CULL_FACE);
    }

    // A latched error here means some part of the pass silently no-opped
    // (e.g. a bad enum on this driver); surface it instead of drawing black.
    let err = gl.get_error();
    if err != glow::NO_ERROR {
      log::warn!("[shader] GL error {err:#x} after shader pass");
    }
    VERTICES.with(|c| c.set(c.get() + vertices));
  }
}

/// One draw call over `range` with the entry's topology and index binding.
/// instance_count 1 keeps the plain draw - bit-identical to the
/// non-instanced path (gl_InstanceID reads 0 either way); 0 draws nothing.
/// gl_VertexID includes first_vertex, as in WebGPU (on an indexed draw it
/// reads the index value). An indexed entry's element buffer is VAO state,
/// bound since build_vao; the byte offset positions the range within it.
unsafe fn draw_range(gl: &glow::Context, d: &ResolvedDraw, range: DrawRange) {
  let topology = d.desc.topology.gl();
  match d.index {
    Some(fmt) => {
      let offset = range.first_vertex * fmt.size();
      if range.instance_count == 1 {
        gl.draw_elements(topology, range.vertex_count, fmt.gl(), offset);
      } else {
        gl.draw_elements_instanced(topology, range.vertex_count, fmt.gl(), offset, range.instance_count);
      }
    }
    None => {
      if range.instance_count == 1 {
        gl.draw_arrays(topology, range.first_vertex, range.vertex_count);
      } else {
        gl.draw_arrays_instanced(topology, range.first_vertex, range.vertex_count, range.instance_count);
      }
    }
  }
}

/// Issue one resolved draw under the submission budget (gl::slicing): a
/// draw under the work floor, or whose measured rate fits the budget, is
/// one draw call - the latter followed by a fence (no flush) the owner
/// polls as the run's upper bound; a heavy or unmeasured draw goes out as
/// slices, each flushed and waited for, so no submission is predicted to
/// run past the budget and every slice is measured on the kernel's own
/// clock. The entry's VAO is bound; the instance-step pointers an instance
/// slice re-points are restored to the VAO's own before returning. With
/// `measure` false the draw is planned from the entry's gauge but leaves
/// it as it was (see `DrawGroup::measure`).
unsafe fn issue_draw(gl: &glow::Context, d: &ResolvedDraw, measure: bool) {
  let range = d.range;
  let Some(plan) = SlicePlan::plan(range, d.desc.topology, d.program.reads_instance_id()) else {
    draw_range(gl, d, range);
    return;
  };
  match plan.issue(d.gauge.rate()) {
    Issue::Whole if !measure => draw_range(gl, d, range),
    Issue::Whole => {
      draw_range(gl, d, range);
      let bound = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).ok().map(|fence| Bound {
        fence,
        issued: Instant::now(),
        work: plan.work(),
      });
      let polled = bound.is_some();
      if let Some(stale) = d.gauge.whole(bound) {
        gl.delete_sync(stale.fence);
      }
      if polled {
        note_bound();
      }
    }
    Issue::Sliced => issue_slices(gl, d, plan, range, measure),
  }
}

/// The sliced issue of `issue_draw`: the queue drained first so the first
/// slice's measure is its own, then slices sized by the plan from the rate
/// of the slice before, the instance pointers re-pointed per slice on the
/// instance axis. A wait that runs out (`SLICE_WAIT_LIMIT_SECS`) stops the
/// measuring for this render - the GPU is hung and the present fence
/// watchdog will say so - while the remaining slices still go out. With
/// `measure` false the slices are still sized and waited for, but the
/// gauge keeps its rate (see `DrawGroup::measure`).
unsafe fn issue_slices(gl: &glow::Context, d: &ResolvedDraw, plan: SlicePlan, range: DrawRange, measure: bool) {
  let label = d.label.unwrap_or("unlabelled");
  let mut hung = false;
  let mut wait_micros = submit_and_wait(gl, &mut hung, label);
  let mut at = 0u64;
  let mut prev = None;
  let mut rate = d.gauge.rate();
  let mut meter = RateMeter::default();
  let mut longest = 0u64;
  let mut slices = 0u32;
  while at < plan.units {
    let take = plan.take(at, rate, prev);
    match plan.axis {
      SliceAxis::Instances => {
        point_instances(gl, d, at);
        draw_range(gl, d, DrawRange { instance_count: take as i32, ..range });
      }
      SliceAxis::Vertices => {
        let first_vertex = range.first_vertex + at as i32;
        draw_range(gl, d, DrawRange { first_vertex, vertex_count: take as i32, ..range });
      }
    }
    let micros = if hung { 0 } else { submit_and_wait(gl, &mut hung, label) };
    wait_micros += micros;
    if !hung {
      let work = take * plan.unit_work;
      meter.add(micros, work);
      // The next slice is sized from this one's own rate: the region's
      // density, with the fixed cost of a short slice erring small.
      rate = Some(micros as f64 / work as f64);
      longest = longest.max(micros);
    }
    prev = Some(take);
    at = plan.advance(at, take);
    slices += 1;
  }
  if plan.axis == SliceAxis::Instances {
    point_instances(gl, d, 0);
  }
  if let (false, true, Some(rate)) = (hung, measure, meter.rate()) {
    d.gauge.measured(rate, slices, longest);
    let budget_ms = SUBMISSION_BUDGET_MICROS / 1000;
    if d.gauge.log_once() {
      log::info!(
        "[alloy] draw {label} ({} vertices) issued as {slices} submissions, the slowest {} ms against the {budget_ms} ms budget",
        plan.work(),
        longest / 1000
      );
    } else {
      log::debug!("[alloy] draw {label} issued as {slices} submissions, the slowest {} ms", longest / 1000);
    }
  }
  note_slices(slices.saturating_sub(1) as u64, wait_micros);
}

/// Submit everything issued so far as one submission and wait for it to
/// retire: a fence, a flush, and the wait in steps up to the limit. Answers
/// the wall time of the wait, which for a slice issued right before is the
/// slice's run on the kernel's clock. Past the limit (or on a failed wait,
/// a lost context) `hung` is set and nothing is waited for again.
unsafe fn submit_and_wait(gl: &glow::Context, hung: &mut bool, label: &str) -> u64 {
  let started = Instant::now();
  let Ok(fence) = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) else {
    gl.flush();
    return 0;
  };
  gl.flush();
  loop {
    match gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, SLICE_WAIT_STEP_NS) {
      glow::ALREADY_SIGNALED | glow::CONDITION_SATISFIED => break,
      glow::TIMEOUT_EXPIRED if started.elapsed().as_secs() < SLICE_WAIT_LIMIT_SECS => continue,
      glow::TIMEOUT_EXPIRED => {
        log::warn!("[alloy] draw {label}: a slice did not complete within {SLICE_WAIT_LIMIT_SECS} s; the GPU is hung");
        *hung = true;
        break;
      }
      status => {
        log::warn!("[alloy] draw {label}: the slice fence wait failed (status {status:#x})");
        *hung = true;
        break;
      }
    }
  }
  gl.delete_sync(fence);
  started.elapsed().as_micros() as u64
}

/// Point the draw's instance-step attribute pointers at instance record
/// `first` past its own start (`ResolvedDraw::first_instance`), in its
/// instance buffers (a stand-in's are its host's): ES 3.0 has no base
/// instance, so an instance slice starts where the pointers say.
unsafe fn point_instances(gl: &glow::Context, d: &ResolvedDraw, first: u64) {
  point_instances_at(gl, d, d.instance_buffers.unwrap_or(d.buffers), d.first_instance as u64 + first);
}

/// Point the draw's instance-step attribute pointers at instance record
/// `first` of `buffers`. Pointer state lives in the bound VAO (the
/// entry's); `first` 0 over the entry's own buffers is the VAO as
/// build_vao made it. The locations are the pipeline's, looked up once;
/// the array-buffer binding is left for the pass to restore (`run_pass`).
unsafe fn point_instances_at(gl: &glow::Context, d: &ResolvedDraw, buffers: &EntryBuffers, first: u64) {
  let locations = d.pipeline.locations(gl);
  for ((layout, (buffer, _)), locs) in d.desc.buffers.iter().zip(buffers.buffers.iter()).zip(locations) {
    if layout.step != StepMode::Instance {
      continue;
    }
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer.vbo));
    let base = first as i32 * layout.stride;
    for (attr, loc) in layout.attributes.iter().zip(locs) {
      let Some(loc) = *loc else { continue };
      let fmt = attr.format;
      if fmt.kind() == AttrKind::Float {
        gl.vertex_attrib_pointer_f32(
          loc,
          fmt.components(),
          fmt.gl_type(),
          fmt.normalized(),
          layout.stride,
          base + attr.offset,
        );
      } else {
        gl.vertex_attrib_pointer_i32(loc, fmt.components(), fmt.gl_type(), layout.stride, base + attr.offset);
      }
    }
  }
}
