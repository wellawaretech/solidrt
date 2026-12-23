//! Render targets: `ShaderTexture` (an FBO-backed target texture rendered as
//! an ordered list of mesh draws) and the
//! retained layer target. This is where per-target state lives - the draw
//! entries with their VAOs, buffers, params and bindings, the target-owned
//! depth storage, and the clear color.

use glow::HasContext;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use super::buffer::GpuBuffer;
use super::entry::{
  build_vao, check_entry_buffers, merge_record, release_entry_buffers, set_record_array, set_record_scalar, DrawEntry,
  DrawList, EntryBuffers, MeshState,
};
use super::pass::{run_pass, DrawGroup, PassDraw, PassInput, ResolvedDraw};
use super::prev_framebuffer;
use super::program::{release_pipeline, release_program, RenderPipeline, ShaderProgram};
use super::slicing::{SliceGauge, SlicePlan};
use super::storage::{
  attach_cube_face, attach_storage, create_cube_storage, create_depth_texture, create_mesh_storage,
  create_target_texture, make_msaa, DepthAttachment, MeshStorage, Msaa,
};
use crate::gpu::resources::GpuDrawInfo;
use crate::gpu::spec::DepthStorage;
use crate::gpu::texture::TextureFormat;
use crate::gpu::vocab::{
  blend_name, cull_name, merge_bindings, validate_order, BufferLayout, DrawPlacement, DrawRange, ParamValue,
  PipelineDesc, TextureBinding,
};
use crate::gpu::PxRect;

/// A sub-target's place in its parent: a draw target created with
/// `into` renders into a rectangle of `parent`'s storage instead of owning
/// any. `x`/`y` are the tile's top-left origin in the parent, in the
/// parent's image space (row 0 = top, like `srcX`/`srcY` on the texture
/// leaf). That is GL's viewport space unflipped: a target's memory row 0 is
/// its displayed top (see the readback contract), which is exactly why
/// meshes draw with y negated. `label` is the create's debug name (a tile
/// has no texture entry to hold one).
pub struct Region {
  pub parent: u64,
  pub x: i32,
  pub y: i32,
  pub label: Option<String>,
}

/// How one owner draws in a mesh pass (`ShaderTexture::render_groups`): in
/// full, or only inside damage rectangles in its own pixel space (a
/// sub-target's origin at its own top-left corner).
#[derive(Clone, Copy)]
pub enum GroupDraw<'a> {
  Full,
  Rects(&'a [PxRect]),
}

/// The registries a target rebuild resolves its registered pipelines and
/// buffers from: the new ones, rebuilt ahead of the targets (see
/// `ShaderTexture::rebuild`).
pub struct RebuildRegistries<'a> {
  pub pipelines: &'a HashMap<u64, Rc<RenderPipeline>>,
  pub buffers: &'a HashMap<u64, Rc<GpuBuffer>>,
}

/// An FBO-backed target texture rendered by one mesh pass: clear + an
/// ordered list of draws (a fullscreen fragment pass is one draw of the
/// covering triangle over a runtime-vertex program). The target's GL
/// name is also adopted by the renderer (and held in the TextureRegistry); this
/// struct keeps the FBO and draw state so the same texture can be re-rendered
/// with new params. Like GpuTexture it never deletes the target name:
/// the renderer owns it once adopted, and deleting here would double-free.
pub struct ShaderTexture {
  /// The pass: the clear, the draw list, depth and multisample storage.
  mesh: MeshState,
  fbo: glow::Framebuffer,
  target: glow::Texture,
  width: u32,
  height: u32,
  /// Declared sampling for this target's output (how OTHER passes and the
  /// display draw sample it; the target's own inputs carry their own states).
  /// Survives resize; set via `with_sampler` after construction.
  sampler: crate::gpu::SamplerState,
  /// Manual render mode (see `TargetSpec::manual`): the dirty flush never
  /// renders this target, only an explicit RenderTarget command does. Set via
  /// `with_manual` after construction.
  manual: bool,
  /// Cumulative passes rendered into this target and their wall time in
  /// microseconds, recorded by the owner around each render (raster-thread
  /// occupancy, not GPU-side duration; see raster::RasterStats). Survives
  /// resize, dies with the target. Cell because renders take &self.
  passes: Cell<u64>,
  pass_issue_micros: Cell<u64>,
  /// Vertices (indices on an indexed draw) those passes submitted, from
  /// the draw ranges at issue (gl::pass::take_vertices).
  vertices: Cell<u64>,
  /// GPU-side execution time of those passes, microseconds, credited by the
  /// owner as timer queries retire (see PassTimer).
  pass_exec_micros: Cell<u64>,
  /// Cumulative renders of this target (a sub-target: of its rectangle) in
  /// full, renders from damage rectangles, and the pixels those rectangles
  /// covered, recorded by the owner per pass (see raster::targets). Kept
  /// across resize and rebuild like the pass counters.
  full_renders: Cell<u64>,
  damage_renders: Cell<u64>,
  damaged_pixels: Cell<u64>,
  /// Some = a sub-target (see `Region`): `fbo` and `target` are the
  /// parent's names, borrowed for bookkeeping only - never rendered through
  /// here (the parent renders the tile as a group of its own pass) and
  /// never deleted here. `width`/`height` are the tile's size.
  region: Option<Region>,
  /// The color storage's pixel format (`TextureFormat::Rgba8` for every
  /// shader texture and pipeline texture; a draw target's is its own, a
  /// sub-target's its parent's). Survives resize, which reallocates the
  /// target at it.
  format: TextureFormat,
  /// A cube draw target (see `new_cube_draw_target`): `target` is a cube
  /// map name whose faces are rendered one at a time (`render_face`), each
  /// pass with the front-face rule inverted - GL's cube faces are seen
  /// from outside, the x mirror of a 2D target's image, and the app
  /// mirrors its projection to match. `width` == `height` == the face
  /// edge. The name is never renderer-adopted (cube maps are sampler-only),
  /// so the owner deletes it.
  cube: bool,
}

impl ShaderTexture {
  /// The fused create path: an anonymous program (already linked by the
  /// caller: `ShaderProgram::new_fragment` or `new_pipeline`), wrapped in an
  /// anonymous pipeline over `desc`, under a fixed single-entry target. The
  /// program and pipeline die with the target.
  #[allow(clippy::too_many_arguments)]
  pub fn fused(
    gl: &glow::Context,
    program: ShaderProgram,
    width: u32,
    height: u32,
    sampler_bindings: Vec<TextureBinding>,
    desc: PipelineDesc,
    buffers: EntryBuffers,
    draw: DrawRange,
    clear_color: [f32; 4],
    samples: u32,
  ) -> Result<Self, String> {
    let program = Rc::new(program);
    let pipeline = match RenderPipeline::new(program, None, desc) {
      Ok(p) => Rc::new(p),
      Err((program, e)) => {
        release_program(gl, program);
        return Err(e);
      }
    };
    Self::from_pipeline(gl, pipeline, None, width, height, sampler_bindings, buffers, draw, clear_color, samples)
      .map_err(|(pipeline, e)| {
        release_pipeline(gl, pipeline);
        e
      })
  }

  /// A fixed single-entry target over a render pipeline: the pipeline's
  /// vertex and instance layouts are bound to this target's concrete buffers
  /// in a fresh VAO, and the pipeline's depth state gives the target its
  /// private depth storage. On error the pipeline Rc is handed back so the
  /// caller decides its fate (a fused create releases it, a shared pipeline
  /// stays registered).
  #[allow(clippy::too_many_arguments)]
  pub fn from_pipeline(
    gl: &glow::Context,
    pipeline: Rc<RenderPipeline>,
    pipeline_id: Option<u64>,
    width: u32,
    height: u32,
    sampler_bindings: Vec<TextureBinding>,
    buffers: EntryBuffers,
    draw: DrawRange,
    clear_color: [f32; 4],
    samples: u32,
  ) -> Result<Self, (Rc<RenderPipeline>, String)> {
    if let Err(e) = check_entry_buffers(&pipeline.desc, &buffers) {
      return Err((pipeline, e));
    }
    let depth = if pipeline.desc.depth.is_some() { DepthStorage::Buffer } else { DepthStorage::None };
    let storage = match create_mesh_storage(gl, width, height, depth, samples, TextureFormat::Rgba8) {
      Ok(storage) => storage,
      Err(e) => return Err((pipeline, e)),
    };

    unsafe {
      let vao = match build_vao(gl, &pipeline.program, &pipeline.desc, &buffers) {
        Ok(vao) => vao,
        Err(e) => {
          storage.delete(gl);
          return Err((pipeline, e));
        }
      };
      let MeshStorage { target, fbo, depth, msaa } = storage;

      let entry = DrawEntry {
        id: 0,
        pipeline,
        pipeline_id,
        vao,
        buffers,
        draw,
        params: Vec::new(),
        bindings: sampler_bindings,
        gauge: SliceGauge::new(),
        label: None,
        stand_in: None,
        breaks: Vec::new(),
      };
      Ok(ShaderTexture {
        mesh: MeshState {
          entries: DrawList::from_entries(vec![entry]),
          shared_params: Vec::new(),
          shared_bindings: Vec::new(),
          depth,
          msaa,
          clear_color,
          load: false,
          fixed: true,
        },
        fbo,
        target,
        width,
        height,
        sampler: crate::gpu::SamplerState::default(),
        manual: false,
        passes: Cell::new(0),
        vertices: Cell::new(0),
        pass_issue_micros: Cell::new(0),
        pass_exec_micros: Cell::new(0),
        full_renders: Cell::new(0),
        damage_renders: Cell::new(0),
        damaged_pixels: Cell::new(0),
        cube: false,
        region: None,
        format: TextureFormat::Rgba8,
      })
    }
  }

  /// A mesh target with an empty, mutable draw list (`create_draw_target`):
  /// color storage at `format` (color-renderable, checked UI-side) plus
  /// optional target-owned depth storage, rendered as clear + entries in
  /// list order. Entries arrive via `add_entry`; with none the render is the
  /// clear alone.
  pub fn new_draw_target(
    gl: &glow::Context,
    width: u32,
    height: u32,
    depth: DepthStorage,
    clear_color: [f32; 4],
    samples: u32,
    format: TextureFormat,
  ) -> Result<Self, String> {
    let MeshStorage { target, fbo, depth, msaa } = create_mesh_storage(gl, width, height, depth, samples, format)?;
    Ok(ShaderTexture {
      mesh: MeshState {
        entries: DrawList::new(),
        shared_params: Vec::new(),
        shared_bindings: Vec::new(),
        depth,
        msaa,
        clear_color,
        load: false,
        fixed: false,
      },
      fbo,
      target,
      width,
      height,
      sampler: crate::gpu::SamplerState::default(),
      manual: false,
      passes: Cell::new(0),
      vertices: Cell::new(0),
      pass_issue_micros: Cell::new(0),
      pass_exec_micros: Cell::new(0),
      full_renders: Cell::new(0),
      damage_renders: Cell::new(0),
      damaged_pixels: Cell::new(0),
      cube: false,
      region: None,
      format,
    })
  }

  /// A cube draw target: a draw target whose color is a `size` x `size`
  /// cube map, rendered face by face (`render_face`) over one shared depth
  /// renderbuffer. Manual by contract (the owner marks it so): a render
  /// is one face, and the six faces are the app's to sequence. With
  /// `mipmap` the whole chain is allocated: a face render into an explicit
  /// level writes that level, one without regenerates the chain from level
  /// 0 as every content write does.
  pub fn new_cube_draw_target(
    gl: &glow::Context,
    size: u32,
    depth: DepthStorage,
    clear_color: [f32; 4],
    mipmap: bool,
    format: TextureFormat,
  ) -> Result<Self, String> {
    let MeshStorage { target, fbo, depth, msaa } = create_cube_storage(gl, size, depth, mipmap, format)?;
    Ok(ShaderTexture {
      mesh: MeshState {
        entries: DrawList::new(),
        shared_params: Vec::new(),
        shared_bindings: Vec::new(),
        depth,
        msaa,
        clear_color,
        load: false,
        fixed: false,
      },
      fbo,
      target,
      width: size,
      height: size,
      sampler: crate::gpu::SamplerState::default(),
      manual: true,
      passes: Cell::new(0),
      vertices: Cell::new(0),
      pass_issue_micros: Cell::new(0),
      pass_exec_micros: Cell::new(0),
      full_renders: Cell::new(0),
      damage_renders: Cell::new(0),
      damaged_pixels: Cell::new(0),
      cube: true,
      region: None,
      format,
    })
  }

  /// A sub-target: a draw target with an empty, mutable draw list that
  /// renders into the `width` x `height` rectangle at `(x, y)` (top-left
  /// origin) of `parent`'s storage. It shares the parent's depth storage
  /// (entries test against it, and the tile's clear wipes its rectangle of
  /// it) and multisampling (the parent's resolve covers the whole storage),
  /// and allocates nothing of its own: the parent's GL names are copied for
  /// bookkeeping only (see `region`). Errs when the parent is itself a
  /// sub-target.
  pub fn new_sub_target(
    parent: &ShaderTexture,
    parent_id: u64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    clear_color: [f32; 4],
    label: Option<String>,
  ) -> Result<Self, String> {
    if parent.region.is_some() {
      return Err(format!("target {parent_id} is itself a sub-target; tiles do not nest"));
    }
    let parent_mesh = &parent.mesh;
    Ok(ShaderTexture {
      mesh: MeshState {
        entries: DrawList::new(),
        shared_params: Vec::new(),
        shared_bindings: Vec::new(),
        depth: parent_mesh.depth,
        msaa: None,
        clear_color,
        load: false,
        fixed: false,
      },
      fbo: parent.fbo,
      target: parent.target,
      width,
      height,
      sampler: parent.sampler,
      manual: false,
      passes: Cell::new(0),
      vertices: Cell::new(0),
      pass_issue_micros: Cell::new(0),
      pass_exec_micros: Cell::new(0),
      full_renders: Cell::new(0),
      damage_renders: Cell::new(0),
      damaged_pixels: Cell::new(0),
      cube: false,
      region: Some(Region { parent: parent_id, x, y, label }),
      format: parent.format,
    })
  }

  /// The sub-target marker: Some when this target renders into a rectangle
  /// of another's storage.
  pub fn region(&self) -> Option<&Region> {
    self.region.as_ref()
  }

  /// Move and resize a sub-target's rectangle (top-left origin). Errs on a
  /// target that owns its storage - those resize through `resize`.
  pub fn set_region_rect(&mut self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
    let Some(region) = self.region.as_mut() else {
      return Err("target is not a sub-target".to_string());
    };
    region.x = x;
    region.y = y;
    self.width = width;
    self.height = height;
    Ok(())
  }

  /// Set the declared sampling for this target's output (builder-style, right
  /// after construction).
  pub fn with_sampler(mut self, sampler: crate::gpu::SamplerState) -> Self {
    self.sampler = sampler;
    self
  }

  /// Set the render mode (builder-style, right after construction); see the
  /// `manual` field.
  pub fn with_manual(mut self, manual: bool) -> Self {
    self.manual = manual;
    self
  }

  /// Set the color load op (builder-style, right after construction); see
  /// `TargetSpec::load`.
  pub fn with_load(mut self, load: bool) -> Self {
    self.mesh.load = load;
    self
  }

  fn entry0(&self) -> Option<&DrawEntry> {
    self.mesh.entries.first()
  }

  /// The first entry's full draw record (see `GpuDrawInfo`) - the one
  /// accessor behind every "first entry" question the inventory asks of the
  /// fixed single-entry kinds; None on a draw target with no entries. Same
  /// data `draw_infos` reports per entry.
  pub fn entry0_info(&self) -> Option<GpuDrawInfo> {
    self.draw_infos().into_iter().next()
  }

  /// Whether the target draws over its previous contents (loadOp "load").
  pub fn load(&self) -> bool {
    self.mesh.load
  }

  /// The color storage's pixel format (see the field).
  pub fn format(&self) -> TextureFormat {
    self.format
  }

  pub fn sampler(&self) -> crate::gpu::SamplerState {
    self.sampler
  }

  /// Whether the target renders only on an explicit RenderTarget command.
  pub fn manual(&self) -> bool {
    self.manual
  }

  pub fn gl_texture(&self) -> glow::Texture {
    self.target
  }

  /// The target's output size (a sub-target's: its rectangle's).
  pub fn size(&self) -> (u32, u32) {
    (self.width, self.height)
  }

  /// Registry id of the shared program behind the first entry's pipeline;
  /// None for the fused create paths, whose program is anonymous.
  pub fn program_id(&self) -> Option<u64> {
    self.entry0().and_then(|e| e.pipeline.program_id)
  }

  /// Whether this is a draw target: a mesh target whose entry list mutates
  /// via add/remove (vs the fixed single-entry creates).
  pub fn is_draw_list(&self) -> bool {
    !self.mesh.fixed
  }

  /// Whether any draw entry fetches from buffer `id` - as its vertex, index,
  /// or instance buffer: buffer writes re-render the targets this returns
  /// true for.
  ///
  /// A stand-in's buffers are not counted: a write to them damages its host
  /// record's box, which the UI side sends (`RasterCmd::DamageTarget`).
  pub fn reads_buffer(&self, id: u64) -> bool {
    self.mesh.entries.iter().any(|e| e.stand_in.is_none() && e.buffers.reads(id))
  }

  /// The first entry's declared buffer layouts; empty for attributeless
  /// pipelines.
  pub fn buffer_layouts(&self) -> &[BufferLayout] {
    self.entry0().map(|e| e.pipeline.desc.buffers.as_slice()).unwrap_or(&[])
  }

  /// Whether the target owns depth storage.
  pub fn has_depth(&self) -> bool {
    self.mesh.depth.is_some()
  }

  /// The GL name of the target's depth TEXTURE (`DepthStorage::Texture`);
  /// None for renderbuffer depth and depthless targets. What the owner
  /// registers under the depth id, and re-registers after every resize (a
  /// resize allocates a fresh name, see `resize`).
  pub fn depth_texture(&self) -> Option<glow::Texture> {
    match self.mesh.depth {
      Some(DepthAttachment::Texture(tex)) => Some(tex),
      _ => None,
    }
  }

  /// The effective multisample count (1 = single-sample), after clamping
  /// and any fallback at creation.
  pub fn samples(&self) -> u32 {
    self.mesh.msaa.as_ref().map_or(1, |m| m.samples() as u32)
  }

  /// The FBO a mesh pass draws into: the explicit multisample FBO when the
  /// target has one, else the texture's own.
  fn draw_fbo(&self) -> glow::Framebuffer {
    match self.mesh.msaa.as_ref() {
      Some(Msaa::Explicit { fbo, .. }) => *fbo,
      _ => self.fbo,
    }
  }

  /// The tail of every content write (render, overwrite, clear): the MSAA
  /// resolve when the target has one, then the mip regeneration when the id
  /// declares a chain.
  fn resolve(&self, gl: &glow::Context) {
    self.resolve_msaa(gl);
    // The chain serves the NEXT consumer of this target (another pass
    // sampling it minified), so it follows every content write: the
    // automatic regeneration the dirty flush makes possible.
    if self.sampler.mipmap {
      if self.cube {
        super::texture::generate_cube_mipmap(gl, self.target);
      } else {
        super::texture::generate_mipmap(gl, self.target);
      }
    }
  }

  /// After a pass on an `Msaa::Explicit` target: blit the multisampled color
  /// into the texture (the resolve), then drop the samples - they are dead
  /// once resolved, and the invalidate keeps tilers from writing them back.
  /// A no-op for the other flavors. Restores the framebuffer bindings.
  fn resolve_msaa(&self, gl: &glow::Context) {
    let Some(Msaa::Explicit { fbo: msaa_fbo, .. }) = self.mesh.msaa.as_ref() else {
      return;
    };
    unsafe {
      let prev_read = gl.get_parameter_i32(glow::READ_FRAMEBUFFER_BINDING);
      let prev_draw = gl.get_parameter_i32(glow::DRAW_FRAMEBUFFER_BINDING);
      let scissor = gl.is_enabled(glow::SCISSOR_TEST);
      let (w, h) = (self.width as i32, self.height as i32);
      // The blit honours the scissor, which the renderer may have left enabled.
      gl.disable(glow::SCISSOR_TEST);
      gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(*msaa_fbo));
      gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.fbo));
      gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
      if crate::gl::supports_invalidate(gl) {
        let attachments: &[u32] = if self.has_depth() {
          &[glow::COLOR_ATTACHMENT0, glow::DEPTH_ATTACHMENT]
        } else {
          &[glow::COLOR_ATTACHMENT0]
        };
        gl.invalidate_framebuffer(glow::READ_FRAMEBUFFER, attachments);
      }
      if scissor {
        gl.enable(glow::SCISSOR_TEST);
      }
      gl.bind_framebuffer(glow::READ_FRAMEBUFFER, prev_framebuffer(prev_read));
      gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, prev_framebuffer(prev_draw));
    }
  }

  /// Set the first entry's draw range (resolved and validated UI-side, see
  /// `Context::set_draw`): the single-draw targets' setDraw.
  pub fn set_draw(&mut self, range: DrawRange) -> Result<(), String> {
    match self.mesh.entries.first_mut() {
      Some(entry) => {
        entry.draw = range;
        Ok(())
      }
      None => Err("target has no draw entries".to_string()),
    }
  }

  /// Swap an entry's buffers (validated UI-side, backstopped here; `draw`
  /// None = entry 0, the single-draw kinds' one entry): the VAO is rebuilt
  /// against the new buffers - a VAO captures its buffers at build time, so
  /// a swap is a rebuild - and the replaced buffers released (deleted when
  /// this was their last use). The entry's draw range is untouched; the UI
  /// side has already checked it against the new buffers.
  pub fn set_entry_buffers(
    &mut self,
    gl: &glow::Context,
    draw: Option<u64>,
    buffers: EntryBuffers,
  ) -> Result<(), String> {
    let entry = match draw {
      Some(id) => self.entry_mut(id)?,
      None => self.mesh.entries.first_mut().ok_or_else(|| "target has no draw entries".to_string())?,
    };
    check_entry_buffers(&entry.pipeline.desc, &buffers)?;
    let vao = build_vao(gl, &entry.pipeline.program, &entry.pipeline.desc, &buffers)?;
    unsafe {
      gl.delete_vertex_array(entry.vao);
      if let Some(bound) = entry.gauge.take_bound() {
        gl.delete_sync(bound.fence);
      }
    };
    entry.vao = vao;
    let previous = std::mem::replace(&mut entry.buffers, buffers);
    release_entry_buffers(gl, previous);
    if let Some(host) = draw {
      self.follow_host_buffers(gl, host)?;
    }
    Ok(())
  }

  /// A host's stand-ins take its new instance-step buffers (they draw on
  /// the host's records, re-pointed at every draw, so this only lets the
  /// replaced buffers go): each stand-in's VAO is rebuilt against them.
  fn follow_host_buffers(&mut self, gl: &glow::Context, host: u64) -> Result<(), String> {
    let mesh = &mut self.mesh;
    if !mesh.entries.has_stand_ins() {
      return Ok(());
    }
    let Some(h) = mesh.entries.get(host) else { return Ok(()) };
    let host_buffers: Vec<(usize, std::rc::Rc<super::buffer::GpuBuffer>, u64)> = h
      .pipeline
      .desc
      .buffers
      .iter()
      .zip(h.buffers.buffers.iter())
      .enumerate()
      .filter(|(_, (layout, _))| layout.step == crate::gpu::StepMode::Instance)
      .map(|(i, (_, (buffer, id)))| (i, buffer.clone(), *id))
      .collect();
    let stand_ins: Vec<u64> = mesh.entries.iter().filter(|e| e.stand_in == Some(host)).map(|e| e.id).collect();
    for id in stand_ins {
      let Some(entry) = mesh.entries.get_mut(id) else { continue };
      let mut buffers = EntryBuffers {
        buffers: entry.buffers.buffers.clone(),
        index: entry.buffers.index.as_ref().map(|(b, i, f)| (b.clone(), *i, *f)),
      };
      for (i, buffer, bid) in &host_buffers {
        if let Some(slot) = buffers.buffers.get_mut(*i) {
          *slot = (buffer.clone(), *bid);
        }
      }
      let vao = build_vao(gl, &entry.pipeline.program, &entry.pipeline.desc, &buffers)?;
      unsafe { gl.delete_vertex_array(entry.vao) };
      entry.vao = vao;
      let previous = std::mem::replace(&mut entry.buffers, buffers);
      release_entry_buffers(gl, previous);
    }
    Ok(())
  }

  /// Set where a host's stand-ins draw (`RasterCmd::SetStandIns`): the
  /// sorted (position, stand-in) breaks of its drawn order.
  /// Whether entry `id` is a stand-in: its writes carry the dirt of its
  /// host record (`RasterCmd::DamageTarget`), never a full render.
  pub fn is_stand_in(&self, id: u64) -> bool {
    self.mesh.entries.get(id).is_some_and(|e| e.stand_in.is_some())
  }

  pub fn set_entry_breaks(&mut self, host: u64, breaks: Vec<(u32, u64)>) -> Result<(), String> {
    self.entry_mut(host)?.breaks = breaks;
    Ok(())
  }

  /// Add a draw entry to a draw target's list (see `DrawEntry`; validated
  /// UI-side, backstopped here): appended - drawing last in list order - or
  /// inserted immediately before entry `before` when given.
  #[allow(clippy::too_many_arguments)]
  pub fn add_entry(
    &mut self,
    gl: &glow::Context,
    id: u64,
    pipeline: Rc<RenderPipeline>,
    pipeline_id: Option<u64>,
    buffers: EntryBuffers,
    draw: DrawRange,
    params: Vec<(String, ParamValue)>,
    bindings: Vec<TextureBinding>,
    label: Option<String>,
    before: Option<u64>,
    stand_in: Option<u64>,
  ) -> Result<(), String> {
    let mesh = &mut self.mesh;
    if mesh.fixed {
      return Err("target's draw list is fixed (created single-draw)".to_string());
    }
    if let Some(host) = stand_in {
      match mesh.entries.get(host) {
        Some(h) if h.stand_in.is_none() => {}
        Some(_) => return Err(format!("draw {host} is itself a stand-in")),
        None => return Err(format!("draw {host} (the stand-in's host) not found")),
      }
    }
    if pipeline.desc.depth.is_some() && mesh.depth.is_none() {
      return Err(
        "pipeline tests depth but the target has no depth buffer (create the draw target with depth: true)".to_string(),
      );
    }
    check_entry_buffers(&pipeline.desc, &buffers)?;
    let position = match before {
      Some(before_id) => {
        Some(mesh.entries.position(before_id).ok_or_else(|| format!("draw {before_id} (before) not found"))?)
      }
      None => None,
    };
    let vao = build_vao(gl, &pipeline.program, &pipeline.desc, &buffers)?;
    let entry = DrawEntry {
      id,
      pipeline,
      pipeline_id,
      vao,
      buffers,
      draw,
      params,
      bindings,
      label,
      gauge: SliceGauge::new(),
      stand_in,
      breaks: Vec::new(),
    };
    match position {
      Some(pos) => mesh.entries.insert(pos, entry),
      None => mesh.entries.push(entry),
    }
    Ok(())
  }

  /// Reorder the draw list to `order`, which must be a full permutation of
  /// the current entry ids (validated UI-side, backstopped here): every
  /// entry named exactly once. List order is draw order.
  pub fn set_entry_order(&mut self, order: &[u64]) -> Result<(), String> {
    let mesh = &mut self.mesh;
    if mesh.fixed {
      return Err("target's draw list is fixed (created single-draw)".to_string());
    }
    validate_order(order, mesh.entries.ordered_ids())?;
    mesh.entries.reorder(order);
    Ok(())
  }

  /// Remove a draw entry by id, releasing its VAO and its uses of the
  /// pipeline and buffer (deleted only when nothing else holds them).
  pub fn remove_entry(&mut self, gl: &glow::Context, id: u64) -> Result<(), String> {
    let mesh = &mut self.mesh;
    if mesh.fixed {
      return Err("target's draw list is fixed (created single-draw)".to_string());
    }
    let entry = mesh.entries.remove(id).ok_or_else(|| format!("draw {id} not found"))?;
    unsafe {
      gl.delete_vertex_array(entry.vao);
      if let Some(bound) = entry.gauge.take_bound() {
        gl.delete_sync(bound.fence);
      }
    };
    release_pipeline(gl, entry.pipeline);
    release_entry_buffers(gl, entry.buffers);
    Ok(())
  }

  fn entry_mut(&mut self, id: u64) -> Result<&mut DrawEntry, String> {
    let mesh = &mut self.mesh;
    mesh.entries.get_mut(id).ok_or_else(|| format!("draw {id} not found"))
  }

  /// Fold a params update into one entry's record by name (validated UI-side
  /// against the entry's program).
  pub fn merge_entry_params(&mut self, id: u64, params: &[(String, ParamValue)]) -> Result<(), String> {
    merge_record(&mut self.entry_mut(id)?.params, params);
    Ok(())
  }

  /// Add `delta` to the translation column of the mat4 param `name` on
  /// each listed entry (the spatial core's render-origin shift, see
  /// `RasterCmd::ShiftDrawParams`): one lookup per listed entry, so a
  /// target of thousands shifts in the time one params update takes. An
  /// entry no longer in the list, or without that mat4, is skipped: the
  /// core learns of a gone entry at its next real write.
  pub fn shift_entry_params(&mut self, draws: &[u64], name: &str, delta: [f32; 3]) -> Result<(), String> {
    let mesh = &mut self.mesh;
    for &draw in draws {
      let Some(entry) = mesh.entries.get_mut(draw) else { continue };
      if let Some((_, ParamValue::Array(m))) = entry.params.iter_mut().find(|(n, _)| n == name) {
        if m.len() == 16 {
          m[12] += delta[0];
          m[13] += delta[1];
          m[14] += delta[2];
        }
      }
    }
    Ok(())
  }

  /// Fold a spatial flush's placements into the listed entries' records
  /// (see `RasterCmd::PlaceDraws`): each present field into its fixed
  /// uniform, in place, one lookup per placement. An entry the list does
  /// not hold warns and is skipped: the UI side checked each against its
  /// mirror, so the only way here is an entry whose add failed on this
  /// thread, which already warned.
  pub fn place_entries(&mut self, placements: &[DrawPlacement]) -> Result<(), String> {
    let mesh = &mut self.mesh;
    for p in placements {
      let Some(entry) = mesh.entries.get_mut(p.draw) else {
        log::warn!("[alloy] draw placement skipped: draw {} not found", p.draw);
        continue;
      };
      if let Some(m) = &p.model {
        set_record_array(&mut entry.params, DrawPlacement::MODEL, m);
      }
      if let Some(m) = &p.normal {
        set_record_array(&mut entry.params, DrawPlacement::NORMAL, m);
      }
      if let Some(f) = &p.fade {
        set_record_array(&mut entry.params, DrawPlacement::FADE, f);
      }
      if let Some(side) = p.side {
        set_record_scalar(&mut entry.params, DrawPlacement::CLAMP_SIDE, side);
      }
    }
    Ok(())
  }

  /// Fold a params update into a draw target's shared record (see
  /// `MeshState::shared_params`; validated UI-side against the union of the
  /// entries' programs). The fixed single-draw kinds error: their target-level
  /// params are entry 0's, written via `merge_params`.
  pub fn merge_shared_params(&mut self, params: &[(String, ParamValue)]) -> Result<(), String> {
    let mesh = &mut self.mesh;
    if mesh.fixed {
      return Err("target's draw list is fixed (created single-draw)".to_string());
    }
    merge_record(&mut mesh.shared_params, params);
    Ok(())
  }

  /// A draw target's current shared params (empty for every other kind), for
  /// resource introspection.
  pub fn shared_params(&self) -> &[(String, ParamValue)] {
    &self.mesh.shared_params
  }

  /// Fold a sampler-binding update into a draw target's shared record (see
  /// `MeshState::shared_bindings`; validated UI-side - names, sources, unit
  /// budget, cycles). Bindings not named keep their current source. Same
  /// gating as `merge_shared_params`.
  pub fn merge_shared_bindings(&mut self, updates: &[TextureBinding]) -> Result<(), String> {
    let mesh = &mut self.mesh;
    if mesh.fixed {
      return Err("target's draw list is fixed (created single-draw)".to_string());
    }
    merge_bindings(&mut mesh.shared_bindings, updates);
    Ok(())
  }

  /// A draw target's current shared sampler bindings (empty for every other
  /// kind), for resource introspection.
  pub fn shared_bindings(&self) -> &[TextureBinding] {
    &self.mesh.shared_bindings
  }

  /// Set one entry's draw range (resolved and validated UI-side).
  pub fn set_entry_draw(&mut self, id: u64, range: DrawRange) -> Result<(), String> {
    self.entry_mut(id)?.draw = range;
    Ok(())
  }

  /// Rebind one entry's sampler2D inputs by uniform name; bindings not named
  /// keep their current source. Names are validated against the entry's
  /// program before anything changes.
  pub fn set_entry_bindings(&mut self, id: u64, updates: &[TextureBinding]) -> Result<(), String> {
    let entry = self.entry_mut(id)?;
    for b in updates {
      if !entry.pipeline.program.accepts_uniform(&b.name) {
        return Err(format!("no active uniform named '{}'", b.name));
      }
    }
    merge_bindings(&mut entry.bindings, updates);
    Ok(())
  }

  /// A copy of the first entry's current uniform values, for the flat
  /// resource introspection fields.
  pub fn last_params(&self) -> Vec<(String, ParamValue)> {
    self.mesh.entries.first().map(|e| e.params.clone()).unwrap_or_default()
  }

  /// Record one executed pass into this target (see the `passes` field).
  pub fn record_pass(&self, micros: u64, vertices: u64) {
    self.passes.set(self.passes.get() + 1);
    self.pass_issue_micros.set(self.pass_issue_micros.get() + micros);
    self.vertices.set(self.vertices.get() + vertices);
  }

  /// Credit GPU-side execution time for a retired pass into this target.
  pub fn record_exec(&self, micros: u64) {
    self.pass_exec_micros.set(self.pass_exec_micros.get() + micros);
  }

  /// (cumulative passes, issue microseconds, GPU execution microseconds,
  /// vertices submitted) rendered into this target, for resource
  /// introspection and the per-target stats.
  pub fn pass_stats(&self) -> (u64, u64, u64, u64) {
    (self.passes.get(), self.pass_issue_micros.get(), self.pass_exec_micros.get(), self.vertices.get())
  }

  /// Whether one of this target's own entries holds a draw the submission
  /// budget plans but has never measured (`SlicePlan::unmeasured`). A
  /// damage render of such a target would probe that draw with blocking
  /// slices on every render without measuring it, so the owner renders
  /// it in full once, which measures it.
  pub fn has_unmeasured_planned_draw(&self) -> bool {
    self.mesh.entries.iter().any(|e| {
      SlicePlan::unmeasured(e.draw, e.pipeline.desc.topology, e.pipeline.program.reads_instance_id(), e.gauge.rate())
    })
  }

  /// Record one render of this target in full (see `full_renders`).
  pub fn record_full_render(&self) {
    self.full_renders.set(self.full_renders.get() + 1);
  }

  /// Record one render from damage rectangles covering `pixels`.
  pub fn record_damage_render(&self, pixels: u64) {
    self.damage_renders.set(self.damage_renders.get() + 1);
    self.damaged_pixels.set(self.damaged_pixels.get() + pixels);
  }

  /// (cumulative full renders, damage renders, damaged pixels), for
  /// resource introspection.
  pub fn render_stats(&self) -> (u64, u64, u64) {
    (self.full_renders.get(), self.damage_renders.get(), self.damaged_pixels.get())
  }

  /// Recreate the render target at a new size - and, with `samples`, over
  /// new multisample storage at that count (1 = none) - keeping the
  /// compiled programs, FBO, entries, and draw state; the caller re-renders
  /// afterwards. The old target texture is NOT deleted here: the renderer owns
  /// its GL name via the adopted Texture handle (see register_shader_target),
  /// which dies with the UI side's last reference once the registry entry
  /// is replaced. On error the old target is left attached and the shader
  /// stays usable at its previous size and sample count. A count the driver
  /// refuses falls back to single-sample with a warning, the create's rule.
  pub fn reshape(&mut self, gl: &glow::Context, width: u32, height: u32, samples: Option<u32>) -> Result<(), String> {
    if self.region.is_some() {
      return Err("sub-targets resize through set_region_rect".to_string());
    }
    // The current multisample storage, borrowed: the names stay the mesh's
    // until a successful reshape at a new count retires them.
    let borrow = |m: &Msaa| match m {
      Msaa::InTile { fns, samples } => Msaa::InTile { fns, samples: *samples },
      Msaa::Explicit { fbo, color, samples } => Msaa::Explicit { fbo: *fbo, color: *color, samples: *samples },
    };
    let old_depth = self.mesh.depth;
    if samples.is_some_and(|s| s >= 2) && matches!(old_depth, Some(DepthAttachment::Texture(_))) {
      // Gated UI-side; backstopped here like the create.
      return Err("a depth texture cannot be multisampled (samples must be 1 with depth \"texture\")".to_string());
    }
    unsafe {
      let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
      let target = create_target_texture(gl, width, height, self.format)?;
      // Color, depth and multisample storage must all match or the FBO goes
      // incomplete; on failure size everything back to the old target so the
      // shader keeps rendering at its previous size. The storage view borrows
      // this target's GL names (no ownership: nothing is deleted through it).
      // A depth texture follows the color target's rule: a fresh name at the
      // new size (the old one is renderer-owned once adopted, so it is
      // neither respecified nor deleted here). Renderbuffer depth is resized
      // in place by attach_storage.
      let depth = match old_depth {
        Some(DepthAttachment::Texture(_)) => match create_depth_texture(gl, width, height) {
          Ok(tex) => Some(DepthAttachment::Texture(tex)),
          Err(e) => {
            gl.delete_texture(target);
            return Err(e);
          }
        },
        other => other,
      };
      let delete_new = |gl: &glow::Context| {
        gl.delete_texture(target);
        if let (Some(DepthAttachment::Texture(tex)), true) = (depth, depth != old_depth) {
          gl.delete_texture(tex);
        }
      };
      // Fresh multisample names at the new count, or the current storage.
      let msaa = match samples {
        Some(s) => match make_msaa(gl, s) {
          Ok(msaa) => msaa,
          Err(e) => {
            delete_new(gl);
            return Err(e);
          }
        },
        None => self.mesh.msaa.as_ref().map(borrow),
      };
      let mut storage = MeshStorage { target, fbo: self.fbo, depth, msaa };
      let mut result = attach_storage(gl, &storage, width, height, self.format);
      if let (Err(e), Some(_)) = (&result, samples) {
        if let Some(fresh) = storage.msaa.take() {
          log::warn!("[shader] {}x multisampling unavailable ({e}); target renders single-sample", fresh.samples());
          fresh.delete(gl);
          result = attach_storage(gl, &storage, width, height, self.format);
        }
      }
      if let Err(e) = &result {
        if samples.is_some() {
          // The rollback re-attaches the storage the mesh still owns.
          storage.msaa = self.mesh.msaa.as_ref().map(borrow);
        }
        storage.target = self.target;
        storage.depth = old_depth;
        if let Err(rollback) = attach_storage(gl, &storage, self.width, self.height, self.format) {
          log::error!("[shader] resize rollback failed ({rollback}) after: {e}");
        }
      }
      let result = result.map_err(|e| format!("shader framebuffer incomplete after resize: {e}"));
      gl.bind_framebuffer(glow::FRAMEBUFFER, prev_framebuffer(prev_fbo));
      if let Err(e) = result {
        delete_new(gl);
        return Err(e);
      }
      self.target = target;
      self.width = width;
      self.height = height;
      let m = &mut self.mesh;
      m.depth = depth;
      if samples.is_some() {
        // The new count took: the old explicit names are no longer
        // attached anywhere.
        if let Some(old) = m.msaa.take() {
          old.delete(gl);
        }
        m.msaa = storage.msaa;
      }
      Ok(())
    }
  }

  /// Change the declared sampling of this target's output in place (see
  /// `Context::set_texture_sampling`).
  pub fn set_sampler(&mut self, sampler: crate::gpu::SamplerState) {
    self.sampler = sampler;
  }

  /// Release GL resources owned by this target (FBO, depth renderbuffer, and
  /// every entry's VAO), and drop its uses of pipelines, programs, and vertex
  /// buffers - which delete the underlying GL objects only when nothing else
  /// (a registry, another target) still holds them. The target texture is NOT
  /// deleted here, and neither is a depth texture: the renderer owns both via
  /// the adopted Texture handles in the TextureRegistry, and those handles
  /// are responsible for deletion (a registration that never adopted the
  /// depth texture deletes it itself, see the raster owner).
  pub fn destroy(self, gl: &glow::Context) {
    let tile = self.region.is_some();
    let mesh = self.mesh;
    for entry in mesh.entries.into_entries() {
      unsafe {
        gl.delete_vertex_array(entry.vao);
        if let Some(bound) = entry.gauge.take_bound() {
          gl.delete_sync(bound.fence);
        }
      };
      release_pipeline(gl, entry.pipeline);
      release_entry_buffers(gl, entry.buffers);
    }
    // A sub-target's storage names are the parent's (see `region`).
    if tile {
      return;
    }
    if let Some(DepthAttachment::Buffer(rb)) = mesh.depth {
      unsafe { gl.delete_renderbuffer(rb) };
    }
    if let Some(Msaa::Explicit { fbo, color, .. }) = mesh.msaa {
      unsafe {
        gl.delete_framebuffer(fbo);
        gl.delete_renderbuffer(color);
      }
    }
    unsafe { gl.delete_framebuffer(self.fbo) };
  }

  /// The same target over fresh storage on the current context, content
  /// undefined: the context-loss rebuild (okf/done/gpu-context-loss.md).
  /// Every retained fact carries over - size, format, sampling, modes,
  /// clear color, depth storage kind, sample count, the draw list with each
  /// entry's pipeline, buffers, range, params and bindings, the pass
  /// counters - and the GL objects are made again: storage, VAOs, and the
  /// anonymous programs the fused creates linked (relinked from their
  /// sources); registered pipelines and buffers resolve to the rebuilt
  /// registries. A sub-target rebuilds over its rebuilt parent instead
  /// (`rebuild_sub`).
  pub fn rebuild(&self, gl: &glow::Context, registries: &RebuildRegistries) -> Result<ShaderTexture, String> {
    if self.region.is_some() {
      return Err("a sub-target rebuilds over its parent".to_string());
    }
    let (width, height, format) = (self.width, self.height, self.format);
    let mesh = &self.mesh;
    let depth = match mesh.depth {
      None => DepthStorage::None,
      Some(DepthAttachment::Buffer(_)) => DepthStorage::Buffer,
      Some(DepthAttachment::Texture(_)) => DepthStorage::Texture,
    };
    let storage = if self.cube {
      create_cube_storage(gl, width, depth, self.sampler.mipmap, format)?
    } else {
      create_mesh_storage(gl, width, height, depth, self.samples(), format)?
    };
    let entries = match self.rebuild_entries(gl, mesh, registries) {
      Ok(entries) => entries,
      Err(e) => {
        unsafe { storage.delete(gl) };
        return Err(e);
      }
    };
    let MeshStorage { target, fbo, depth, msaa } = storage;
    let rebuilt_mesh = MeshState {
      entries: DrawList::from_entries(entries),
      shared_params: mesh.shared_params.clone(),
      shared_bindings: mesh.shared_bindings.clone(),
      depth,
      msaa,
      clear_color: mesh.clear_color,
      load: mesh.load,
      fixed: mesh.fixed,
    };
    Ok(self.rebuilt(rebuilt_mesh, target, fbo))
  }

  /// `rebuild` for a sub-target: over the rebuilt `parent` (the storage it
  /// renders into), with its rectangle, modes and draw list carried over.
  pub fn rebuild_sub(
    &self,
    gl: &glow::Context,
    parent: &ShaderTexture,
    registries: &RebuildRegistries,
  ) -> Result<ShaderTexture, String> {
    let Some(region) = &self.region else {
      return Err("target is not a sub-target".to_string());
    };
    let mesh = &self.mesh;
    let mut sub = ShaderTexture::new_sub_target(
      parent,
      region.parent,
      region.x,
      region.y,
      self.width,
      self.height,
      mesh.clear_color,
      region.label.clone(),
    )?;
    let entries = self.rebuild_entries(gl, mesh, registries)?;
    let built = &mut sub.mesh;
    built.entries = DrawList::from_entries(entries);
    built.shared_params = mesh.shared_params.clone();
    built.shared_bindings = mesh.shared_bindings.clone();
    built.load = mesh.load;
    built.fixed = mesh.fixed;
    sub.sampler = self.sampler;
    sub.manual = self.manual;
    sub.passes.set(self.passes.get());
    sub.vertices.set(self.vertices.get());
    sub.pass_issue_micros.set(self.pass_issue_micros.get());
    sub.pass_exec_micros.set(self.pass_exec_micros.get());
    sub.full_renders.set(self.full_renders.get());
    sub.damage_renders.set(self.damage_renders.get());
    sub.damaged_pixels.set(self.damaged_pixels.get());
    Ok(sub)
  }

  /// This target's retained facts around a rebuilt pass and storage.
  fn rebuilt(&self, mesh: MeshState, target: glow::Texture, fbo: glow::Framebuffer) -> ShaderTexture {
    ShaderTexture {
      mesh,
      fbo,
      target,
      width: self.width,
      height: self.height,
      sampler: self.sampler,
      manual: self.manual,
      passes: Cell::new(self.passes.get()),
      vertices: Cell::new(self.vertices.get()),
      pass_issue_micros: Cell::new(self.pass_issue_micros.get()),
      pass_exec_micros: Cell::new(self.pass_exec_micros.get()),
      full_renders: Cell::new(self.full_renders.get()),
      damage_renders: Cell::new(self.damage_renders.get()),
      damaged_pixels: Cell::new(self.damaged_pixels.get()),
      cube: self.cube,
      region: None,
      format: self.format,
    }
  }

  /// `mesh`'s draw list built again on the current context: a registered
  /// pipeline or buffer is the rebuilt registry's, a fused pipeline is
  /// relinked, and every entry gets a fresh VAO. On a failure the entries
  /// built so far are released.
  fn rebuild_entries(
    &self,
    gl: &glow::Context,
    mesh: &MeshState,
    registries: &RebuildRegistries,
  ) -> Result<Vec<DrawEntry>, String> {
    let mut entries: Vec<DrawEntry> = Vec::with_capacity(mesh.entries.len());
    let lookup = |id: u64| registries.buffers.get(&id).cloned().ok_or_else(|| format!("buffer {id} not found"));
    for entry in mesh.entries.iter() {
      let built = (|| -> Result<DrawEntry, String> {
        let pipeline = match entry.pipeline_id {
          Some(id) => registries.pipelines.get(&id).cloned().ok_or_else(|| format!("pipeline {id} not found"))?,
          None => Rc::new(entry.pipeline.relink(gl)?),
        };
        let mut buffers = EntryBuffers::default();
        for (_, id) in &entry.buffers.buffers {
          buffers.buffers.push((lookup(*id)?, *id));
        }
        if let Some((_, id, format)) = &entry.buffers.index {
          buffers.index = Some((lookup(*id)?, *id, *format));
        }
        let vao = build_vao(gl, &pipeline.program, &pipeline.desc, &buffers)?;
        Ok(DrawEntry {
          id: entry.id,
          pipeline,
          pipeline_id: entry.pipeline_id,
          vao,
          buffers,
          draw: entry.draw,
          params: entry.params.clone(),
          bindings: entry.bindings.clone(),
          label: entry.label.clone(),
          gauge: SliceGauge::new(),
          stand_in: entry.stand_in,
          breaks: entry.breaks.clone(),
        })
      })();
      match built {
        Ok(entry) => entries.push(entry),
        Err(e) => {
          for entry in entries {
            unsafe {
              gl.delete_vertex_array(entry.vao);
              if let Some(bound) = entry.gauge.take_bound() {
                gl.delete_sync(bound.fence);
              }
            };
            release_pipeline(gl, entry.pipeline);
            release_entry_buffers(gl, entry.buffers);
          }
          return Err(e);
        }
      }
    }
    Ok(entries)
  }

  /// The active uniforms of this target's program (entry 0 - the fused
  /// creates are single-entry by construction), for the create replies that
  /// seed the UI-side validation mirror.
  pub fn uniform_table(&self) -> crate::gpu::vocab::UniformTable {
    self.mesh.entries.first().map(|e| e.pipeline.program.uniform_table()).unwrap_or_default()
  }

  /// The sampler2D inputs of the first entry, as (uniform name, source
  /// texture id): the flat introspection view and the create-time
  /// validation input.
  pub fn sampler_bindings(&self) -> &[TextureBinding] {
    self.mesh.entries.first().map(|e| e.bindings.as_slice()).unwrap_or(&[])
  }

  /// Every source texture id any pass of this target samples: the union
  /// over all draw entries plus the shared bindings.
  /// What the flush graph and the propagation walk read as this target's
  /// incoming edges. A shared binding counts even while no entry's program
  /// declares its name - conservative (at worst an extra re-render), and it
  /// matches the UI-side sampler-graph mirror.
  ///
  /// A stand-in's own bindings are not among them: a change of what it
  /// samples (a skeleton's palette) damages its host record's box, which
  /// the UI side sends (`RasterCmd::DamageTarget`), never the whole target.
  pub fn binding_sources(&self) -> Vec<u64> {
    let mesh = &self.mesh;
    mesh
      .entries
      .iter()
      .filter(|e| e.stand_in.is_none())
      .flat_map(|e| e.bindings.iter().map(|b| b.id))
      .chain(mesh.shared_bindings.iter().map(|b| b.id))
      .collect()
  }

  /// Per-entry introspection for the resource inventory's `draws` list.
  pub fn draw_infos(&self) -> Vec<GpuDrawInfo> {
    self
      .mesh
      .entries
      .iter()
      .map(|e| GpuDrawInfo {
        id: e.id,
        pipeline_id: e.pipeline_id,
        buffer_ids: e.buffers.ids(),
        index_buffer_id: e.buffers.index.as_ref().map(|(_, iid, _)| *iid),
        index_format: e.buffers.index.as_ref().map(|(_, _, fmt)| fmt.name()),
        topology: e.pipeline.desc.topology.name(),
        blend: blend_name(e.pipeline.desc.blend),
        cull: cull_name(e.pipeline.desc.cull),
        depth_write: e.pipeline.desc.depth.map_or(true, |d| d.write),
        first_vertex: e.draw.first_vertex,
        vertex_count: e.draw.vertex_count,
        instance_count: e.draw.instance_count,
        list: None,
        params: e.params.clone(),
        textures: e.bindings.clone(),
        label: e.label.clone(),
        slices: e.gauge.last_render().0,
        submission_micros: e.gauge.last_render().1,
      })
      .collect()
  }

  /// Forget one entry's submission-budget measurement (see
  /// `SliceGauge::reset`): the engine's order registry says the entry's
  /// instances just went from the sentinel seed (all culled) to a real
  /// order, so the probe that measured the seed stands for nothing.
  pub fn reset_draw_gauge(&self, gl: &glow::Context, draw: u64) {
    if let Some(e) = self.mesh.entries.get(draw) {
      if let Some(bound) = e.gauge.reset() {
        unsafe { gl.delete_sync(bound.fence) };
      }
    }
  }

  /// Poll the bound fences the entries' one-slice renders left (see
  /// gl::slicing): a signaled fence's age is the draw's upper bound, read
  /// into the entry's gauge and the fence deleted. Answers whether any
  /// bound is still pending, so the owner keeps polling this target.
  pub fn poll_slice_bounds(&self, gl: &glow::Context) -> bool {
    let mut pending = false;
    for e in self.mesh.entries.iter() {
      let Some(bound) = e.gauge.bound() else { continue };
      let signaled = unsafe { gl.get_sync_status(bound.fence) } == glow::SIGNALED;
      if signaled {
        e.gauge.take_bound();
        unsafe { gl.delete_sync(bound.fence) };
        e.gauge.bound_read(bound.issued.elapsed().as_micros() as u64, bound.work);
      } else {
        pending = true;
      }
    }
    pending
  }

  /// Rebind the first entry's sampler2D inputs by uniform name (the
  /// single-draw update path); bindings not named keep their
  /// current source, and a name without an existing binding is added (a
  /// declared sampler left unbound at creation). Every name is validated
  /// against the program's active uniforms before anything changes, so a
  /// failed call leaves all bindings intact. The caller re-renders afterwards.
  pub fn set_sampler_bindings(&mut self, updates: &[TextureBinding]) -> Result<(), String> {
    {
      let program = match self.mesh.entries.first() {
        Some(e) => &e.pipeline.program,
        None => return Err("target has no draw entries".to_string()),
      };
      for b in updates {
        if !program.accepts_uniform(&b.name) {
          return Err(format!("no active uniform named '{}'", b.name));
        }
      }
    }
    let bindings = &mut self.mesh.entries.first_mut().expect("entry checked above").bindings;
    merge_bindings(bindings, updates);
    Ok(())
  }

  /// Fold a params update into the first entry's record by name (the
  /// single-draw update path). Uniforms are program state in GL,
  /// so rendering once with the merged record is equivalent to rendering
  /// after each partial params list; the owner defers that render to its
  /// dirty flush.
  pub fn merge_params(&mut self, params: &[(String, ParamValue)]) {
    if let Some(entry) = self.mesh.entries.first_mut() {
      merge_record(&mut entry.params, params);
    }
  }

  /// Render the target's pass into its texture: clear + the ordered entry
  /// list. `resolve` maps a binding list
  /// to live GL textures + sampler objects (the owner holds the registries).
  /// See `run_pass` for the GL state contract; Context::submit's per-frame
  /// fence orders the work ahead of the render thread sampling the target
  /// from its shared GL context, so no glFinish is needed here.
  pub fn render(&self, gl: &glow::Context, resolve: &dyn Fn(&[TextureBinding], &ShaderProgram) -> Vec<PassInput>) {
    self.render_groups(gl, resolve, GroupDraw::Full, &[], None)
  }

  /// Render one face (GL order: +X, -X, +Y, -Y, +Z, -Z) of a cube draw
  /// target: attach it as the FBO's color, then the mesh pass as `render`
  /// runs it (its own entries over the whole face, winding inverted). The
  /// depth renderbuffer is shared, cleared per face by the pass. With a
  /// `level` the pass covers that mip level of the face at the level's
  /// edge and writes nothing else - one link of a chain the app renders
  /// itself (a prefiltered environment); without one, the face's level 0,
  /// followed by the chain regeneration a mipmapped target owes every
  /// content write. (Validated UI-side: a level exists on a mipmapped
  /// target only.)
  pub fn render_face(
    &self,
    gl: &glow::Context,
    resolve: &dyn Fn(&[TextureBinding], &ShaderProgram) -> Vec<PassInput>,
    face: u32,
    level: Option<u32>,
  ) {
    if !self.cube {
      log::warn!("[alloy] render_face on a 2D target ignored");
      return;
    }
    let lvl = level.unwrap_or(0);
    unsafe {
      let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
      attach_cube_face(gl, self.target, face, lvl);
      gl.bind_framebuffer(glow::FRAMEBUFFER, super::prev_framebuffer(prev_fbo));
    }
    let edge = crate::gpu::texture::mip_size(self.width, lvl);
    self.pass_groups(gl, resolve, GroupDraw::Full, &[], None, edge, edge);
    if level.is_none() {
      self.resolve(gl);
    }
  }

  /// Render a mesh target's pass with its sub-targets as groups (see
  /// `DrawGroup`). With `own` Full: the pass-level clear, the target's own
  /// entries over the whole storage, then every tile in `tiles` (each given
  /// as Full). Otherwise a partial render with no pass-level clear: one
  /// group of the target's own entries per rectangle of `own` (the pass
  /// viewport, scissored to the rectangle and wiped first), then each tile
  /// in `tiles` - Full over its whole rectangle, Rects as one group per
  /// rectangle (the tile's viewport, scissored to the rectangle moved into
  /// the parent's space and wiped first) - and nothing else touched: every
  /// other pixel keeps what it held. One pass either way. `tiles` are this
  /// target's sub-targets (`region().parent` = this target); the owner
  /// picks which and how. The rectangle wipes draw with `tile_clear`; an
  /// owner without it renders damage in full instead.
  pub fn render_groups(
    &self,
    gl: &glow::Context,
    resolve: &dyn Fn(&[TextureBinding], &ShaderProgram) -> Vec<PassInput>,
    own: GroupDraw,
    tiles: &[(&ShaderTexture, GroupDraw)],
    tile_clear: Option<&ShaderProgram>,
  ) {
    self.pass_groups(gl, resolve, own, tiles, tile_clear, self.width, self.height);
    self.resolve(gl);
  }

  /// The pass of `render_groups` over a `width` x `height` viewport (the
  /// storage's size, or one mip level's edge for a cube face render into
  /// a level), without the content-write tail: the caller resolves.
  #[allow(clippy::too_many_arguments)]
  fn pass_groups(
    &self,
    gl: &glow::Context,
    resolve: &dyn Fn(&[TextureBinding], &ShaderProgram) -> Vec<PassInput>,
    own: GroupDraw,
    tiles: &[(&ShaderTexture, GroupDraw)],
    tile_clear: Option<&ShaderProgram>,
    width: u32,
    height: u32,
  ) {
    let mesh = &self.mesh;
    let (full, own_rects) = match own {
      GroupDraw::Full => (true, &[][..]),
      GroupDraw::Rects(rects) => (false, rects),
    };
    let own_draws: Vec<ResolvedDraw> =
      if full || !own_rects.is_empty() { mesh.resolved_draws(resolve) } else { Vec::new() };
    let tile_draws: Vec<Vec<ResolvedDraw>> = tiles.iter().map(|(t, _)| t.mesh.resolved_draws(resolve)).collect();
    let mut groups: Vec<DrawGroup> = Vec::with_capacity(tiles.len() + own_rects.len() + 1);
    if full {
      groups.push(DrawGroup {
        viewport: None,
        scissor: None,
        measure: true,
        clear: None,
        clear_depth: false,
        shared: &mesh.shared_params,
        draws: &own_draws,
      });
    }
    // A damage group is the same picture cut down: the pass viewport (so
    // `iResolution` stays the target's size), the scissor to the
    // rectangle, wiped to the target's clear color and the far plane.
    for r in own_rects {
      groups.push(DrawGroup {
        viewport: None,
        scissor: Some((r.x, r.y, r.w, r.h)),
        measure: false,
        clear: Some(mesh.clear_color),
        clear_depth: true,
        shared: &mesh.shared_params,
        draws: &own_draws,
      });
    }
    for ((tile, draw), draws) in tiles.iter().zip(tile_draws.iter()) {
      let Some(region) = tile.region() else { continue };
      let tile_mesh = &tile.mesh;
      // Image space is viewport space here (row 0 = top, see `Region`): no
      // flip.
      let rect = (region.x, region.y, tile.width, tile.height);
      match draw {
        GroupDraw::Full => {
          // In a full render of a parent with no entries of its own the
          // pass-level clear already wiped the rectangle (depth included),
          // so the tile only re-clears when its color differs from the
          // parent's; otherwise (a partial render, or own entries that may
          // have painted and depth-written the rectangle) the tile wipes
          // both.
          let covered = full && own_draws.is_empty();
          let same_color = mesh.clear_color == tile_mesh.clear_color;
          groups.push(DrawGroup {
            viewport: Some(rect),
            scissor: Some(rect),
            measure: true,
            clear: (!covered || !same_color).then_some(tile_mesh.clear_color),
            clear_depth: !covered,
            shared: &tile_mesh.shared_params,
            draws,
          });
        }
        // The tile's own picture cut down: its viewport, the scissor to
        // each rectangle moved from the tile's space into the parent's.
        GroupDraw::Rects(rects) => {
          for r in rects.iter() {
            let moved = r.translated(region.x, region.y);
            groups.push(DrawGroup {
              viewport: Some(rect),
              scissor: Some((moved.x, moved.y, moved.w, moved.h)),
              measure: false,
              clear: Some(tile_mesh.clear_color),
              clear_depth: true,
              shared: &tile_mesh.shared_params,
              draws,
            });
          }
        }
      }
    }
    let draw = PassDraw::Draws {
      clear: (full && !mesh.load).then_some(mesh.clear_color),
      clear_depth: full,
      depth: mesh.depth.is_some(),
      groups: &groups,
      tile_clear,
      invert_winding: self.cube,
    };
    run_pass(gl, Some(self.draw_fbo()), (0, 0), width, height, None, draw);
  }

  /// Draw the resolved inputs over this target's full contents via `program`
  /// (the shared copy program), no clear - the covering triangle writes every
  /// pixel: the copyTexture write. A sampling draw, never a blit (see
  /// `gl::draw::draw_and_resolve` for why blits are not an option on this stack).
  pub fn overwrite_with(&self, gl: &glow::Context, program: &ShaderProgram, textures: &[PassInput]) {
    super::pass::render_program_to_fbo(gl, program, Some(self.fbo), self.width, self.height, &[], textures, None);
    self.resolve(gl);
  }

  /// Clear the target to its clear color (and its depth buffer, when
  /// attached) without running any program: the defined initial contents of a
  /// manual target, whose pass may be non-idempotent and therefore must not
  /// run outside an explicit render. Creation and resize would otherwise
  /// leave undefined storage. Scissor, color/depth masks, clear values and
  /// the FBO binding are renderer-cached state on this shared context: force,
  /// clear, and put everything back (same contract as `run_pass`).
  pub fn clear(&self, gl: &glow::Context) {
    let [r, g, b, a] = self.mesh.clear_color;
    unsafe {
      let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
      let scissor = gl.is_enabled(glow::SCISSOR_TEST);
      let mut prev_mask = [0i32; 4];
      gl.get_parameter_i32_slice(glow::COLOR_WRITEMASK, &mut prev_mask);
      let mut prev_clear = [0f32; 4];
      gl.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut prev_clear);

      gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.draw_fbo()));
      gl.disable(glow::SCISSOR_TEST);
      gl.color_mask(true, true, true, true);
      gl.clear_color(r, g, b, a);
      // A cube target clears every face (each attached in turn; a chain
      // regenerates from them in the resolve below); a 2D target its one
      // image.
      let faces = if self.cube { crate::gpu::texture::CUBE_FACES as u32 } else { 1 };
      for face in 0..faces {
        if self.cube {
          attach_cube_face(gl, self.target, face, 0);
        }
        if self.mesh.depth.is_some() {
          let prev_depth_mask = gl.get_parameter_i32(glow::DEPTH_WRITEMASK) != 0;
          let prev_clear_depth = gl.get_parameter_f32(glow::DEPTH_CLEAR_VALUE);
          gl.depth_mask(true);
          // Always the far plane; the renderer's clip passes leave 0.0 behind (see
          // run_pass).
          gl.clear_depth_f32(1.0);
          gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
          gl.depth_mask(prev_depth_mask);
          gl.clear_depth_f32(prev_clear_depth);
        } else {
          gl.clear(glow::COLOR_BUFFER_BIT);
        }
      }

      gl.clear_color(prev_clear[0], prev_clear[1], prev_clear[2], prev_clear[3]);
      gl.color_mask(prev_mask[0] != 0, prev_mask[1] != 0, prev_mask[2] != 0, prev_mask[3] != 0);
      if scissor {
        gl.enable(glow::SCISSOR_TEST);
      }
      gl.bind_framebuffer(glow::FRAMEBUFFER, prev_framebuffer(prev_fbo));
    }
    self.resolve(gl);
  }
}
