//! The plain resource registries and their inventory: pixel textures and
//! uploads, vertex buffer writes, program links and render pipelines, the
//! retired-timer harvest, and the Resources RPC's full inventory.

use std::sync::atomic::Ordering;

use crate::renderer::prelude::*;
use crate::renderer::{ISize, PaintShader, Texture, UniformInfo};

use super::{PaintShaderRecord, RasterState};
use crate::gl::{GpuTexture, PendingProgram, RenderPipeline, ShaderProgram, Timed};
use crate::gpu::{
  AttributeTable, BufferLayout, GpuBufferInfo, GpuBufferLayoutInfo, GpuPaintShaderInfo, GpuPipelineInfo,
  GpuProgramInfo, GpuRegionInfo, GpuRenderPipelineInfo, GpuResources, GpuTextureInfo, GpuWindowShaderInfo,
  PipelineDesc, SamplerState, TextureBox, TextureFormat, TextureRect, TextureShape, UniformKind, UniformSlot,
  UniformTable,
};
use std::rc::Rc;

impl RasterState {
  pub(crate) fn create_texture(
    &mut self,
    id: u64,
    width: u32,
    height: u32,
    pixels: &[u8],
    sampler: SamplerState,
    format: TextureFormat,
    label: Option<String>,
  ) -> Result<Texture, String> {
    let size = ISize::new(width as i64, height as i64);
    // Compressed storage is allocated from its blocks (the whole chain at
    // once); plain storage is allocated empty and filled by the upload path.
    let mut gpu = if format.is_compressed() {
      GpuTexture::new_compressed(&self.gl, size, pixels, sampler, format)?
    } else {
      let gpu = GpuTexture::new(&self.gl, size, sampler, format);
      // An empty create allocates only: a camera's stream texture, which
      // its tap fills at the next Frame before anything draws it, or a
      // mutable texture created without a seed, which its owner fills in
      // bands through the upload path.
      if !pixels.is_empty() {
        gpu.upload(&self.gl, pixels, size);
      }
      gpu
    };
    // A replace-at-id with no new label is an id-stable resize: labels are
    // create-time state and follow the id through it.
    gpu.label = label.or_else(|| self.textures.get(&id).and_then(|old| old.label.clone()));
    let handle = self.renderer.adopt_texture(gpu.gl_texture, size);
    let replaced = self.textures.insert(id, gpu).is_some();
    // Replacing at an existing id (an id-stable resize): same contract as
    // UpdateTexture - shaders sampling this id re-render at the next
    // flush so they pick up the new texture without a params change.
    if replaced {
      self.dirty.insert(id);
    }
    Ok(handle)
  }

  /// A cube map from six faces (see `GpuTexture::new_cube`), registered
  /// without a renderer adoption: the name stays this thread's to delete.
  pub(super) fn create_cube_texture(
    &mut self,
    id: u64,
    size: u32,
    faces: &[Vec<u8>],
    sampler: SamplerState,
    format: TextureFormat,
    label: Option<String>,
  ) -> Result<(), String> {
    let mut gpu = GpuTexture::new_cube(&self.gl, size, faces, sampler, format)?;
    gpu.label = label;
    self.release_texture(id);
    self.textures.insert(id, gpu);
    Ok(())
  }

  /// A volume (see `GpuTexture::new_volume`), registered without an
  /// renderer adoption like a cube map: the name stays this thread's to
  /// delete.
  #[allow(clippy::too_many_arguments)]
  pub(super) fn create_volume_texture(
    &mut self,
    id: u64,
    shape: TextureShape,
    width: u32,
    height: u32,
    depth: u32,
    pixels: &[u8],
    sampler: SamplerState,
    format: TextureFormat,
    label: Option<String>,
  ) -> Result<(), String> {
    let mut gpu = GpuTexture::new_volume(&self.gl, shape, width, height, depth, pixels, sampler, format)?;
    gpu.label = label;
    self.release_texture(id);
    self.textures.insert(id, gpu);
    Ok(())
  }

  /// Forget texture `id`, deleting its GL name when the name is ours (any
  /// non-2D shape - cube map, 3D, array; every 2D name is renderer-owned
  /// and dies with its adopted handle). The one removal doorway for the
  /// texture map.
  pub(super) fn release_texture(&mut self, id: u64) {
    self.adopted_snapshots.remove(&id);
    self.yuv_latches.remove(&id);
    self.camera_taps.remove(&id);
    if let Some(gpu) = self.textures.remove(&id) {
      if gpu.shape != TextureShape::D2 {
        unsafe { glow::HasContext::delete_texture(&self.gl, gpu.gl_texture) };
      }
    }
  }

  /// Apply a validated sampling change (see `Context::set_texture_sampling`)
  /// to the id's texture, and to its target record when the id renders:
  /// what a pass resolves at bind and what the inventory reports. The
  /// id's dependents re-render, since a filter change changes what they
  /// sample.
  pub(super) fn set_texture_sampling(&mut self, id: u64, sampler: SamplerState) -> Result<(), String> {
    let gpu = self.textures.get_mut(&id).ok_or_else(|| format!("texture {id} not found"))?;
    gpu.set_sampler(&self.gl, sampler);
    if let Some(shader) = self.shaders.get_mut(&id) {
      shader.set_sampler(sampler);
    }
    self.dirty.insert(id);
    Ok(())
  }

  pub(super) fn update_texture(&mut self, id: u64, pixels: &[u8]) -> Result<(), String> {
    // Destructured so the texture lookup and the staging buffers are
    // borrowed as the separate fields they are.
    let Self { gl, staging, textures, dirty, .. } = self;
    let gpu = textures.get(&id).ok_or_else(|| format!("texture {id} not found"))?;
    let expected = gpu.format.byte_len(gpu.width, gpu.height) * gpu.depth as usize;
    if pixels.len() != expected {
      return Err(format!(
        "texture {} update is {} bytes, expected {expected} ({})",
        describe(id, &gpu.label),
        pixels.len(),
        gpu.format.name()
      ));
    }
    let size = ISize::new(gpu.width as i64, gpu.height as i64);
    // Through a pixel-unpack buffer, so the driver's copy out of client
    // memory (13.4 ms per MB on the Philips TV, on the raster thread)
    // becomes our own memcpy plus an upload the GPU services itself
    // (4.5 + 0.5 ms per MB there).
    match staging.stage(gl, pixels) {
      Some(()) => {
        gpu.upload_staged(gl, size);
        staging.unbind(gl);
      }
      None => gpu.upload(gl, pixels, size),
    }
    // Shader targets sampling this texture re-render at the next flush, so
    // data-texture changes are visible without a params change.
    dirty.insert(id);
    Ok(())
  }

  /// Upload `rects` into a texture, each from client memory into its own
  /// place in level 0, and regenerate the mip chain once after the lot. The
  /// UI side validated bounds and sizes; this rejects what it cannot
  /// upload so a mismatch is a warning, never a GL error.
  pub(super) fn update_texture_rects(&mut self, id: u64, rects: &[TextureRect]) -> Result<(), String> {
    let Self { gl, textures, dirty, .. } = self;
    let gpu = textures.get(&id).ok_or_else(|| format!("texture {id} not found"))?;
    for rect in rects {
      let inside = rect.x.checked_add(rect.width).is_some_and(|right| right <= gpu.width)
        && rect.y.checked_add(rect.height).is_some_and(|bottom| bottom <= gpu.height);
      if !inside {
        return Err(format!(
          "texture {} rect {}x{} at ({}, {}) is outside its {}x{}",
          describe(id, &gpu.label),
          rect.width,
          rect.height,
          rect.x,
          rect.y,
          gpu.width,
          gpu.height
        ));
      }
      let expected = gpu.format.byte_len(rect.width, rect.height);
      if rect.pixels.len() != expected {
        return Err(format!(
          "texture {} rect update is {} bytes, expected {expected} ({})",
          describe(id, &gpu.label),
          rect.pixels.len(),
          gpu.format.name()
        ));
      }
      gpu.upload_rect(gl, &rect.pixels, rect.x, rect.y, rect.width, rect.height);
    }
    gpu.regenerate_mipmaps(gl);
    dirty.insert(id);
    Ok(())
  }

  /// Upload one box into a volume, from client memory into its place in
  /// level 0, and regenerate the mip chain after it. The UI side validated
  /// bounds and size; this rejects what it cannot upload so a mismatch is
  /// a warning, never a GL error.
  pub(super) fn update_texture_box(&mut self, id: u64, b: &TextureBox) -> Result<(), String> {
    let Self { gl, textures, dirty, .. } = self;
    let gpu = textures.get(&id).ok_or_else(|| format!("texture {id} not found"))?;
    if !gpu.shape.is_volume() {
      return Err(format!(
        "texture {} is {}: a box is a volume upload",
        describe(id, &gpu.label),
        gpu.shape.describe()
      ));
    }
    let inside = b.x.checked_add(b.width).is_some_and(|right| right <= gpu.width)
      && b.y.checked_add(b.height).is_some_and(|bottom| bottom <= gpu.height)
      && b.z.checked_add(b.depth).is_some_and(|back| back <= gpu.depth);
    if !inside {
      return Err(format!(
        "texture {} box {}x{}x{} at ({}, {}, {}) is outside its {}x{}x{}",
        describe(id, &gpu.label),
        b.width,
        b.height,
        b.depth,
        b.x,
        b.y,
        b.z,
        gpu.width,
        gpu.height,
        gpu.depth
      ));
    }
    let expected = gpu.format.byte_len(b.width, b.height) * b.depth as usize;
    if b.pixels.len() != expected {
      return Err(format!(
        "texture {} box update is {} bytes, expected {expected} ({})",
        describe(id, &gpu.label),
        b.pixels.len(),
        gpu.format.name()
      ));
    }
    gpu.upload_box(gl, &b.pixels, b.x, b.y, b.z, b.width, b.height, b.depth);
    gpu.regenerate_mipmaps(gl);
    dirty.insert(id);
    Ok(())
  }

  /// Link two compiled stages from the stage registry into a registered
  /// program, replying with the reflected uniform and attribute tables for
  /// the UI-side validation mirror. The UI side validated the ids and stage kinds against
  /// its mirror; a miss here means the mirrors diverged.
  pub(crate) fn link_program(
    &mut self,
    id: u64,
    vertex: u64,
    fragment: u64,
    label: Option<String>,
  ) -> Result<(UniformTable, AttributeTable), String> {
    let pending = self.begin_link_program(vertex, fragment)?;
    self.finish_program(id, label, pending)
  }

  /// The issuing half of `link_program`: the two stages from the registry,
  /// linked with nothing read back.
  pub(super) fn begin_link_program(&self, vertex: u64, fragment: u64) -> Result<PendingProgram, String> {
    let vs = self.stages.get(&vertex).ok_or_else(|| format!("shader {vertex} not found"))?;
    let fs = self.stages.get(&fragment).ok_or_else(|| format!("shader {fragment} not found"))?;
    ShaderProgram::begin_from_stages(&self.gl, vs, fs)
  }

  /// The reading half of a registered program's create (`link_program`, an
  /// async link or fragment program): the link's outcome, registered as
  /// program `id`, replying with its uniform and attribute tables.
  pub(super) fn finish_program(
    &mut self,
    id: u64,
    label: Option<String>,
    pending: PendingProgram,
  ) -> Result<(UniformTable, AttributeTable), String> {
    let program = ShaderProgram::finish(&self.gl, pending)?.with_label(label);
    let tables = (program.uniform_table(), program.attribute_table());
    self.programs.insert(id, Rc::new(program));
    Ok(tables)
  }

  /// Compile `source` under the fragment contract (`header` as the call
  /// states), link it with the runtime vertex stage and register it as
  /// program `id`, replying with its uniform table (its attribute table is
  /// empty: the vertex stage reads gl_VertexID).
  pub(crate) fn compile_fragment_program(
    &mut self,
    id: u64,
    source: &str,
    header: bool,
    label: Option<String>,
  ) -> Result<UniformTable, String> {
    let program = ShaderProgram::new_fragment(&self.gl, source, header)?.with_label(label);
    let table = program.uniform_table();
    self.programs.insert(id, Rc::new(program));
    Ok(table)
  }

  /// Link `source` as paint shader `id` on the renderer, keeping the
  /// record a recovery links again from, and reply with the handle and the
  /// uniform table the UI side validates params and inputs against
  /// (`paint_uniform_table`).
  pub(crate) fn create_paint_shader(
    &mut self,
    id: u64,
    source: String,
    label: Option<String>,
  ) -> Result<(PaintShader, UniformTable), String> {
    let handle = self.renderer.create_paint_shader(&source)?;
    Ok(self.register_paint_shader(id, source, label, handle))
  }

  /// Register a linked paint shader as `id` (`create_paint_shader`, an
  /// async create's finish): the record a recovery links again from, and
  /// the handle with the uniform table the UI side validates against.
  pub(super) fn register_paint_shader(
    &mut self,
    id: u64,
    source: String,
    label: Option<String>,
    handle: PaintShader,
  ) -> (PaintShader, UniformTable) {
    let uniforms = paint_uniform_table(handle.uniforms(), &source);
    self.paint_shaders.insert(id, PaintShaderRecord { source, label, handle: handle.clone() });
    (handle, uniforms)
  }

  /// Pair a registered program with draw state under pipeline id `id`.
  pub(super) fn create_render_pipeline(
    &mut self,
    id: u64,
    program_id: u64,
    desc: PipelineDesc,
    label: Option<String>,
  ) -> Result<(), String> {
    let program = self.programs.get(&program_id).ok_or_else(|| format!("program {program_id} not found"))?.clone();
    let pipeline = RenderPipeline::new(program, Some(program_id), desc).map_err(|(_, e)| e)?.with_label(label);
    self.render_pipelines.insert(id, Rc::new(pipeline));
    Ok(())
  }

  /// Poll the bound fences one-slice renders left on the targets listed in
  /// `slice_bounds` (see gl::slicing and `ShaderTexture::poll_slice_bounds`);
  /// a target gone before its bound signaled drops out of the list with it.
  pub(super) fn poll_slice_bounds(&mut self) {
    if self.slice_bounds.is_empty() {
      return;
    }
    let gl = &self.gl;
    let shaders = &self.shaders;
    let regions = &self.regions;
    // A pass is accounted to its target, whose groups draw the tiles' own
    // entries too (a view atlas, a 3d scene's panels), so the tiles are
    // polled with their parent.
    self.slice_bounds.retain(|id| {
      let tiles = regions.get(id).map(|t| t.as_slice()).unwrap_or(&[]);
      std::iter::once(id)
        .chain(tiles.iter())
        .filter_map(|t| shaders.get(t))
        .fold(false, |pending, shader| shader.poll_slice_bounds(gl) || pending)
    });
  }

  /// Drain retired timer queries into the cumulative GPU-side counters
  /// (see gpu::PassTimer). A target destroyed before its result retired is
  /// simply not credited; the total still is. A frame's figure is its one
  /// span (`FrameFold`); a frame with a span dropped reports none.
  pub(super) fn harvest_pass_timings(&mut self) {
    let harvest = self.pass_timer.poll(&self.gl);
    // With the frame timestamps armed the frame's GPU time comes from
    // them: no frame span is issued, and the fold has no frame to close.
    let armed = self.frame_timestamps.armed();
    self.frame_fold.harvest_begins(armed, harvest.disjoint);
    for exec in harvest.spans {
      match (exec.what, exec.micros) {
        (Timed::Pass { target }, Some(micros)) => {
          self.stats.pass_exec_micros.fetch_add(micros, Ordering::Relaxed);
          if let Some(shader) = self.shaders.get(&target) {
            shader.record_exec(micros);
          } else if target == 0 {
            // Node shader passes time under the id no target holds.
            self.node_shader_exec_micros += micros;
          }
          // Passes retire in issue order ahead of the window draw they
          // precede (one GL queue), so what has accumulated when a frame's
          // span retires is that frame's pass work: a 3d scene
          // renders as a pass and is most of such a frame's GPU time.
          if !armed {
            self.frame_fold.pass(micros);
          }
        }
        (Timed::Pass { .. }, None) if !armed => self.frame_fold.spoil(),
        (Timed::Pass { .. }, None) => {}
        // A frame span issued before the timestamps armed (the first frame
        // after a bind) retires into nothing: its reading is the one the
        // timestamps replace.
        (Timed::Frame, _) if armed => {}
        (Timed::Frame, micros) => {
          if micros.is_none() {
            self.frame_fold.spoil();
          }
          if let Some(frame) = self.frame_fold.frame(micros.unwrap_or(0)) {
            self.stats.frame_exec_micros.fetch_add(frame.frame_micros, Ordering::Relaxed);
            self.last_frame_gpu_micros = Some(frame.with_passes_micros);
          }
        }
      }
    }
  }

  pub(super) fn write_buffer(&mut self, id: u64, data: &[u8], byte_offset: usize) -> Result<(), String> {
    self.write_buffer_bytes(id, data, byte_offset)?;
    // Every pipeline drawing from this buffer re-renders in full at the next
    // flush, so geometry-only changes reach the screen even when no new
    // params arrive. (Marked by target id: buffer ids are their own space.)
    // Manual targets pick the new geometry up at their next explicit render.
    let drawing: Vec<u64> =
      self.shaders.iter().filter(|(_, s)| !s.manual() && s.reads_buffer(id)).map(|(tid, _)| *tid).collect();
    self.dirty.extend(drawing);
    Ok(())
  }

  /// The GL half of `write_buffer`, dirtying nothing: what a draw list's
  /// write into its own buffers uses (`write_draw_list`), whose dirt the
  /// list declares itself.
  pub(super) fn write_buffer_bytes(&self, id: u64, data: &[u8], byte_offset: usize) -> Result<(), String> {
    let buffer = self.buffers.get(&id).ok_or_else(|| format!("buffer {id} not found"))?;
    buffer.write(&self.gl, data, byte_offset).map_err(|e| format!("buffer {}: {e}", describe(id, &buffer.label)))
  }

  /// `7 (bloom-h)` when texture id 7 carries a label, else `7`: how raster
  /// messages name a texture - the id stays the cross-reference key, the
  /// label the human name.
  pub(super) fn texture_desc(&self, id: u64) -> String {
    describe(id, &self.textures.get(&id).and_then(|t| t.label.clone()))
  }

  /// Inventory the GPU resources this thread tracks: registered textures,
  /// vertex buffers, and shader/pipeline targets with their bookkeeping.
  /// Sorted by id for stable output.
  pub(crate) fn resources(&self) -> GpuResources {
    let mut textures: Vec<GpuTextureInfo> = self
      .textures
      .iter()
      .map(|(id, gpu)| GpuTextureInfo {
        id: Some(*id),
        node: None,
        width: gpu.width,
        height: gpu.height,
        depth: gpu.depth,
        target: self.shaders.contains_key(id),
        format: gpu.format.name(),
        shape: gpu.shape.name(),
        sampler: gpu.sampler,
        byte_length: gpu.shape.storage_byte_len(gpu.format, gpu.width, gpu.height, gpu.depth, gpu.sampler.mipmap),
        label: gpu.label.clone(),
      })
      .collect();
    textures.sort_by_key(|t| t.id);

    let mut buffers: Vec<GpuBufferInfo> = self
      .buffers
      .iter()
      .map(|(id, b)| GpuBufferInfo { id: *id, byte_length: b.size, label: b.label.clone() })
      .collect();
    buffers.sort_by_key(|b| b.id);

    let mut pipelines: Vec<GpuPipelineInfo> = self
      .shaders
      .iter()
      .map(|(texture_id, shader)| {
        let (passes, pass_issue_micros, pass_exec_micros, vertices) = shader.pass_stats();
        let (full_renders, damage_renders, damaged_pixels) = shader.render_stats();
        // A draw target reports its entries in the `draws` list; the flat
        // single-pass fields stay for the fixed kinds, where they describe
        // the one pass - read off its first (only) entry's record.
        let flat = !shader.is_draw_list();
        let entry0 = if flat { shader.entry0_info() } else { None };
        let (width, height) = shader.size();
        let region = shader.region().map(|r| GpuRegionInfo { parent: r.parent, x: r.x, y: r.y, width, height });
        GpuPipelineInfo {
          texture_id: *texture_id,
          label: self
            .textures
            .get(texture_id)
            .and_then(|t| t.label.clone())
            .or_else(|| shader.region().and_then(|r| r.label.clone())),
          region,
          kind: if shader.is_draw_list() { "draws" } else { "pipeline" },
          program_id: if flat { shader.program_id() } else { None },
          pipeline_id: entry0.as_ref().and_then(|e| e.pipeline_id),
          buffer_ids: entry0.as_ref().map(|e| e.buffer_ids.clone()).unwrap_or_default(),
          index_buffer_id: entry0.as_ref().and_then(|e| e.index_buffer_id),
          index_format: entry0.as_ref().and_then(|e| e.index_format),
          topology: entry0.as_ref().map(|e| e.topology),
          draw_count: entry0.as_ref().map(|e| e.vertex_count),
          first_vertex: entry0.as_ref().map(|e| e.first_vertex),
          instance_count: entry0.as_ref().map(|e| e.instance_count),
          depth: shader.has_depth(),
          samples: shader.samples(),
          depth_write: entry0.as_ref().map(|e| e.depth_write),
          blend: entry0.as_ref().map(|e| e.blend),
          cull: entry0.as_ref().map(|e| e.cull),
          buffers: if flat { layout_infos(shader.buffer_layouts()) } else { Vec::new() },
          // For a draw target the flat textures/params fields carry its
          // shared (target-level) bindings and params; the per-entry ones
          // live in `draws`.
          textures: if flat { shader.sampler_bindings().to_vec() } else { shader.shared_bindings().to_vec() },
          params: if flat { shader.last_params() } else { shader.shared_params().to_vec() },
          draws: if flat { Vec::new() } else { shader.draw_infos() },
          list: None,
          manual: shader.manual(),
          load: shader.load(),
          passes,
          pass_issue_micros,
          pass_exec_micros,
          vertices,
          full_renders,
          damage_renders,
          damaged_pixels,
        }
      })
      .collect();
    pipelines.sort_by_key(|p| p.texture_id);

    let mut render_pipelines: Vec<GpuRenderPipelineInfo> = self
      .render_pipelines
      .iter()
      .map(|(id, pipeline)| {
        let desc = pipeline.desc();
        GpuRenderPipelineInfo {
          id: *id,
          program_id: pipeline.program_id().unwrap_or(0),
          label: pipeline.label().map(str::to_string),
          topology: desc.topology.name(),
          blend: crate::gpu::blend_name(desc.blend),
          cull: crate::gpu::cull_name(desc.cull),
          depth: desc.depth.is_some(),
          depth_write: desc.depth.map_or(true, |d| d.write),
          buffers: layout_infos(&desc.buffers),
        }
      })
      .collect();
    render_pipelines.sort_by_key(|p| p.id);

    let mut programs: Vec<GpuProgramInfo> =
      self.programs.iter().map(|(id, p)| GpuProgramInfo { id: *id, label: p.label().map(str::to_string) }).collect();
    programs.sort_by_key(|p| p.id);

    let mut paint_shaders: Vec<GpuPaintShaderInfo> = self
      .paint_shaders
      .iter()
      .map(|(id, record)| GpuPaintShaderInfo { id: *id, label: record.label.clone() })
      .collect();
    paint_shaders.sort_by_key(|p| p.id);

    let window_shader = self.window_shader.as_ref().map(|state| GpuWindowShaderInfo {
      program_id: state.spec.program,
      width: state.layer.as_ref().map_or(0, |l| l.width),
      height: state.layer.as_ref().map_or(0, |l| l.height),
      previous: state.spec.previous && state.prev_layer.is_some(),
      pass_only_frames: self.pass_only_frames,
    });

    GpuResources { textures, buffers, pipelines, render_pipelines, programs, paint_shaders, window_shader }
  }
}

// The renderer's own vertex-stage uniforms in every paint shader (the
// target's size, which it sets on every draw, and the ramp atlas's height,
// which its shared vertex stage reads for the gradient programs and a
// driver without cross-stage elimination reports active here too): left
// out of the table an app's params validate against, so no param can name
// them.
const PAINT_VERTEX_UNIFORMS: [&str; 2] = ["uSize", "uRampRows"];

/// A paint shader's uniforms as the UI side validates against them: the
/// renderer's reflection mapped onto the GPU vocabulary (a type outside
/// the renderer's own set through `UniformKind::from_gl`), less the
/// renderer's vertex uniforms (`iResolution`, which the renderer sets too,
/// stays, as it does in a shader texture's table), plus an `Inactive` slot
/// for each uniform `source` declares that the compiler optimized out, so a
/// write to it warns where a never-declared name throws, as for a linked
/// program.
pub(crate) fn paint_uniform_table(infos: &[UniformInfo], source: &str) -> UniformTable {
  use crate::renderer::UniformKind as Reflected;
  let mut table: UniformTable = infos
    .iter()
    .filter(|info| !PAINT_VERTEX_UNIFORMS.contains(&info.name.as_str()))
    .map(|info| {
      let kind = match info.kind {
        Reflected::Float => UniformKind::Float,
        Reflected::Int => UniformKind::Int,
        Reflected::Bool => UniformKind::Bool,
        Reflected::Vec2 => UniformKind::Vec2,
        Reflected::Vec3 => UniformKind::Vec3,
        Reflected::Vec4 => UniformKind::Vec4,
        Reflected::Mat4 => UniformKind::Mat4,
        Reflected::Sampler2D => UniformKind::Sampler2D,
        Reflected::Other(utype) => UniformKind::from_gl(utype),
      };
      (info.name.clone(), UniformSlot { kind, count: info.count })
    })
    .collect();
  for name in crate::gl::declared_uniform_names(source) {
    table.entry(name).or_insert(UniformSlot { kind: UniformKind::Inactive, count: 1 });
  }
  table
}

/// `7 (bloom-h)` with a label, `7` without: the one spelling for a labeled id
/// in raster-side messages.
/// The reported form of a pipeline's buffer layouts.
fn layout_infos(layouts: &[BufferLayout]) -> Vec<GpuBufferLayoutInfo> {
  layouts
    .iter()
    .map(|layout| GpuBufferLayoutInfo {
      step: layout.step.name(),
      stride: layout.stride,
      attributes: layout.attributes.iter().map(|a| (a.name.clone(), a.format.name().to_string(), a.offset)).collect(),
    })
    .collect()
}

fn describe(id: u64, label: &Option<String>) -> String {
  match label {
    Some(label) => format!("{id} ({label})"),
    None => id.to_string(),
  }
}
