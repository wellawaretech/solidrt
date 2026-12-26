use std::collections::HashMap;
use std::rc::Rc;

use crate::gpu::{
  buffer_strides, resolve_draw_range, stand_in_breaks, validate_buffers, validate_draw_range, validate_order,
  validate_param_if_declared, validate_params, validate_texture_bindings, BufferBound, BufferIds, BufferStride,
  DepthStorage, DrawBounds, DrawSpec, DrawUpdate, ParamValue, PipelineSpec, SamplerState, TargetSpec, TextureBinding,
  TextureEntry, TextureFormat, TextureShape, UniformKind, UniformTable, WindowShader, COVERING_TRIANGLE_RANGE,
  CUBE_FACES, MAX_BUFFERS,
};
use crate::gpu::{GpuJobDone, GpuJobLanded};
use crate::raster::RasterCmd;

use super::content::samples_transitively;
use super::gpu_jobs::{FusedJob, PendingJob};
use super::mirror::{entry_mirror, DrawListMirror, EntryMirror, SubTargetMirror, TargetMirror};
use super::Context;

impl Context {
  /// Compile a GLSL ES fragment body into a new RGBA8 target texture and
  /// register the output in the texture registry: exactly
  /// `compile_fragment_program` (`header` as the call states) +
  /// `create_render_pipeline` (default desc) + `create_shader_target` in one
  /// RPC. Nothing is registered when a step fails, and the target reports
  /// `program_id` None (it owns its program alone). Returns the id the
  /// output is sampleable under (usable anywhere a normal texture id is);
  /// the first render happens at the raster thread's next dirty flush,
  /// before anything observes the pixels. The draw is the covering triangle
  /// (`set_draw` applies, as on any fixed target).
  #[allow(clippy::too_many_arguments)]
  pub fn create_shader_texture(
    &self,
    width: u32,
    height: u32,
    fragment_src: &str,
    header: bool,
    params: &[(String, ParamValue)],
    textures: &[TextureBinding],
    sampler: SamplerState,
    label: Option<String>,
  ) -> Result<u64, String> {
    let limits = self.gpu_limits();
    limits.check_target(width, height, &sampler)?;
    limits.check_texture_units(textures.len())?;
    for b in textures {
      self.check_depth_binding(b)?;
    }
    let id = self.textures.allocate_id();
    let (handle, uniforms) = self.rpc(|reply| RasterCmd::CreateShaderTexture {
      id,
      width,
      height,
      fragment_src: fragment_src.to_string(),
      header,
      params: params.to_vec(),
      textures: textures.to_vec(),
      sampler,
      label,
      reply,
    })??;
    self.textures.insert(id, TextureEntry::d2(handle, width, height, sampler, TextureFormat::Rgba8));
    self.targets.borrow_mut().insert(
      id,
      TargetMirror {
        uniforms: Rc::new(uniforms),
        draw: Some(COVERING_TRIANGLE_RANGE),
        bounds: DrawBounds::default(),
        buffers: BufferIds::default(),
        entries: None,
      },
    );
    self
      .shader_sources
      .borrow_mut()
      .insert(id, textures.iter().map(|b| ((0, b.name.clone()), self.source_of(b.id))).collect());
    Ok(id)
  }

  /// The async twin of `create_shader_texture`: the same checks plus the
  /// header rule here, the texture id reserved at once and returned, and
  /// the compile run as a job (context/gpu_jobs.rs). `done` gets the id, or
  /// the sync form's error (the compile log, an unknown param, a binding
  /// the shader does not take), at a later `deliver_gpu_jobs`; the id is a
  /// target from then on. The bound sources are recorded now, not at the
  /// delivery, so a source destroyed during the compile is not reclaimed
  /// while the new target samples it. `landed` runs on the raster thread
  /// once the outcome is in the mailbox.
  #[allow(clippy::too_many_arguments)]
  pub fn create_shader_texture_async(
    &self,
    width: u32,
    height: u32,
    fragment_src: &str,
    header: bool,
    params: &[(String, ParamValue)],
    textures: &[TextureBinding],
    sampler: SamplerState,
    label: Option<String>,
    landed: GpuJobLanded,
    done: GpuJobDone<u64>,
  ) -> Result<u64, String> {
    let limits = self.gpu_limits();
    limits.check_target(width, height, &sampler)?;
    limits.check_texture_units(textures.len())?;
    for b in textures {
      self.check_depth_binding(b)?;
    }
    crate::gl::check_header(fragment_src, header).map_err(|e| format!("fragment shader: {e}"))?;
    let id = self.textures.allocate_id();
    let sources: HashMap<(u64, String), u64> =
      textures.iter().map(|b| ((0, b.name.clone()), self.source_of(b.id))).collect();
    self.shader_sources.borrow_mut().insert(id, sources);
    let fused = FusedJob {
      id,
      width,
      height,
      sampler,
      draw: COVERING_TRIANGLE_RANGE,
      bounds: DrawBounds::default(),
      buffers: BufferIds::default(),
      manual: false,
      order: None,
      pipeline: false,
      done,
    };
    let job = self.issue_gpu_job(PendingJob::Target(Box::new(fused)), landed);
    self.send(RasterCmd::CreateShaderTextureAsync {
      id,
      width,
      height,
      fragment_src: fragment_src.to_string(),
      header,
      params: params.to_vec(),
      textures: textures.to_vec(),
      sampler,
      label,
      done: job,
    });
    Ok(id)
  }

  /// The binding checks shared by every path that adds sampler edges to
  /// target `id` (pass `entry` 0 for the fixed kinds' single pass): the
  /// merged per-pass count must fit the device's texture units, every source
  /// must exist, and no binding may close a flush-rendered sampling cycle.
  fn validate_new_bindings(&self, id: u64, entry: u64, textures: &[TextureBinding]) -> Result<(), String> {
    let limits = self.gpu_limits();
    let sources = self.shader_sources.borrow();
    let manual = self.manual_targets.borrow();
    // The rebind merges into the entry's existing bindings, so it is the
    // merged count that must fit the device's texture units - per entry,
    // because units rebind per draw.
    let current = sources.get(&id);
    let current_count = current.map_or(0, |c| c.keys().filter(|(e, _)| *e == entry).count());
    let added = textures.iter().filter(|b| current.is_none_or(|c| !c.contains_key(&(entry, b.name.clone())))).count();
    limits.check_texture_units(current_count + added)?;
    // A parent and its sub-targets render in one pass over one storage, so
    // for feedback and cycle questions they are one target: the family of
    // `id` is itself, its parent and its parent's tiles (or its own tiles).
    let tiles = self.tiles_by_parent();
    let mut family = vec![id];
    if let Some(parent) = self.parent_of(id) {
      family.push(parent);
      family.extend(tiles.get(&parent).into_iter().flatten().copied());
    } else {
      family.extend(tiles.get(&id).into_iter().flatten().copied());
    }
    for binding in textures {
      let TextureBinding { name, id: src_id, .. } = binding;
      if self.textures.get(*src_id).is_none() {
        if let Some(parent) = self.parent_of(*src_id) {
          return Err(format!(
            "sampler '{name}' binds target {src_id}, a sub-target with no texture of its own; bind its parent {parent}"
          ));
        }
        return Err(format!("texture {src_id} (sampler '{name}') not found"));
      }
      self.check_depth_binding(binding)?;
      // A depth id stands for its owner in every graph question: binding a
      // target's own depth is the same feedback as binding its color.
      let src = self.source_of(*src_id);
      if family.contains(&src) {
        return Err(format!("sampler '{name}' binds shader texture {id} to its own target (same-pass feedback)"));
      }
      // The flush-rendered subgraph is acyclic, and this call only changes
      // `id`'s own outgoing edges, so any new all-pure cycle runs through
      // one of the updated bindings: per binding, reject if the target (or
      // a member of its family) can already be reached from the new source
      // without passing through a manual target. A manual `id` needs no
      // walk at all - every cycle through it has a manual member (its
      // direct self-bind was rejected above). The walk never needs `id`'s
      // own edges (it stops on reaching `id`), so the pre-update graph is
      // the right one.
      if !manual.contains(&id) && family.iter().any(|to| samples_transitively(&sources, &manual, &tiles, src, *to)) {
        return Err(format!("sampler '{name}' would create a sampling cycle back to shader texture {id}"));
      }
    }
    Ok(())
  }

  /// Compile a vertex+fragment pipeline, render it once into a new RGBA8
  /// target texture, and register the output exactly like
  /// `create_shader_texture` (same id space; `set_target_params`,
  /// `destroy_texture`, and `<texture src>` all apply). The fused convenience:
  /// exactly `compile_shader_stage` x2 (`spec.header` for both) +
  /// `link_shader_program` + `create_render_pipeline` +
  /// `create_shader_target` in one RPC; the anonymous program and pipeline
  /// die with the target.
  pub fn create_pipeline_texture(&self, mut spec: PipelineSpec) -> Result<u64, String> {
    let limits = self.gpu_limits();
    limits.check_target(spec.target.width, spec.target.height, &spec.target.sampler)?;
    limits.check_texture_units(spec.entry.textures.len())?;
    for b in &spec.entry.textures {
      self.check_depth_binding(b)?;
    }
    limits.check_vertex_attribs(spec.pipeline.attribute_count())?;
    validate_buffers(&spec.pipeline.buffers)?;
    validate_load(&spec.target)?;
    let strides = buffer_strides(&spec.pipeline.buffers);
    let bounds = self.resolve_entry_range(&mut spec.entry, strides)?;
    // The instance order is UI-side state: checked before the create RPC (so
    // a bad declaration throws with nothing created), taken off the spec (the
    // raster thread never sees it), committed only once the create succeeds.
    let draw = spec.entry.draw;
    let buffers = spec.entry.buffer_ids();
    let order = self.begin_entry_order(strides, &mut spec.entry, buffers)?;
    let id = self.textures.allocate_id();
    let (width, height, sampler) = (spec.target.width, spec.target.height, spec.target.sampler);
    let manual = spec.target.manual;
    let sources: HashMap<(u64, String), u64> =
      spec.entry.textures.iter().map(|b| ((0, b.name.clone()), self.source_of(b.id))).collect();
    let created = self.rpc(|reply| RasterCmd::CreatePipelineTexture { id, spec, reply }).and_then(|r| r);
    let (handle, uniforms) = match created {
      Ok(created) => created,
      Err(e) => {
        if let Some(order) = order {
          self.abandon_entry_order(order);
        }
        return Err(e);
      }
    };
    self.textures.insert(id, TextureEntry::d2(handle, width, height, sampler, TextureFormat::Rgba8));
    self
      .targets
      .borrow_mut()
      .insert(id, TargetMirror { uniforms: Rc::new(uniforms), draw: Some(draw), bounds, buffers, entries: None });
    self.shader_sources.borrow_mut().insert(id, sources);
    if manual {
      self.manual_targets.borrow_mut().insert(id);
    }
    if let Some(order) = order {
      // Borrow-free: the targets borrow is a per-statement temporary above.
      self.commit_entry_order(id, 0, order);
    }
    self.note_entry_buffers();
    Ok(id)
  }

  /// The async twin of `create_pipeline_texture` (see
  /// `create_shader_texture_async`): the same checks plus the header rule
  /// for both stages here; the instance order is begun now and committed
  /// (or abandoned) at the delivery.
  pub fn create_pipeline_texture_async(
    &self,
    mut spec: PipelineSpec,
    landed: GpuJobLanded,
    done: GpuJobDone<u64>,
  ) -> Result<u64, String> {
    let limits = self.gpu_limits();
    limits.check_target(spec.target.width, spec.target.height, &spec.target.sampler)?;
    limits.check_texture_units(spec.entry.textures.len())?;
    for b in &spec.entry.textures {
      self.check_depth_binding(b)?;
    }
    limits.check_vertex_attribs(spec.pipeline.attribute_count())?;
    validate_buffers(&spec.pipeline.buffers)?;
    validate_load(&spec.target)?;
    crate::gl::check_header(&spec.vertex_src, spec.header).map_err(|e| format!("vertex shader: {e}"))?;
    crate::gl::check_header(&spec.fragment_src, spec.header).map_err(|e| format!("fragment shader: {e}"))?;
    let strides = buffer_strides(&spec.pipeline.buffers);
    let bounds = self.resolve_entry_range(&mut spec.entry, strides)?;
    let draw = spec.entry.draw;
    let buffers = spec.entry.buffer_ids();
    let order = self.begin_entry_order(strides, &mut spec.entry, buffers)?;
    let id = self.textures.allocate_id();
    let sources: HashMap<(u64, String), u64> =
      spec.entry.textures.iter().map(|b| ((0, b.name.clone()), self.source_of(b.id))).collect();
    self.shader_sources.borrow_mut().insert(id, sources);
    let fused = FusedJob {
      id,
      width: spec.target.width,
      height: spec.target.height,
      sampler: spec.target.sampler,
      draw,
      bounds,
      buffers,
      manual: spec.target.manual,
      order,
      pipeline: true,
      done,
    };
    let job = self.issue_gpu_job(PendingJob::Target(Box::new(fused)), landed);
    self.send(RasterCmd::CreatePipelineTextureAsync { id, spec, done: job });
    Ok(id)
  }

  /// Check an entry's buffers against the pipeline's declared layouts and
  /// resolve its draw range in place, capturing the bounds for the entry's
  /// mirror: one bound per declared buffer at its layout's step and
  /// stride, and the index buffer at the format's element size on an
  /// indexed entry - whose vertex fetch runs through the index VALUES and
  /// so cannot be bounds-checked here (raw GL semantics; robust drivers
  /// clamp). Shared by the two split creates, the fused create, and
  /// add_draw.
  fn resolve_entry_range(
    &self,
    entry: &mut DrawSpec,
    strides: [BufferStride; MAX_BUFFERS],
  ) -> Result<DrawBounds, String> {
    let mut buffers = [BufferBound::default(); MAX_BUFFERS];
    for (index, (layout, &id)) in strides.iter().zip(entry.buffers.iter()).enumerate() {
      match (layout.stride, id) {
        (0, 0) => {}
        (0, _) => {
          return Err(format!("the entry binds buffer {id} at index {index} but the pipeline declares no layout there; it would never be read"))
        }
        (_, 0) => return Err(format!("pipeline declares buffer layout {index} but the entry binds no buffer there")),
        (stride, id) => {
          let size = self.buffer_sizes.borrow().get(&id).copied().ok_or_else(|| format!("buffer {id} not found"))?;
          buffers[index] = BufferBound { step: layout.step, stride, size };
        }
      }
    }
    let index = match entry.index {
      Some((index_buffer, format)) => {
        let bytes = match index_buffer {
          0 => None,
          id => self.buffer_sizes.borrow().get(&id).copied(),
        }
        .ok_or_else(|| format!("index buffer {index_buffer} not found"))?;
        Some((format.size() as usize, bytes))
      }
      None => None,
    };
    let bounds = DrawBounds { index, buffers };
    entry.draw = resolve_draw_range(entry.draw, bounds)?;
    Ok(bounds)
  }

  /// Create a render target over a pipeline from `create_render_pipeline` and
  /// register the output exactly like `create_shader_texture` (same texture
  /// id space: params updates, `resize_target`, `<texture src>` and
  /// `destroy_texture` all apply). Many targets may share one pipeline, and
  /// creating a target compiles nothing.
  pub fn create_shader_target(&self, pipeline: u64, spec: TargetSpec, mut entry: DrawSpec) -> Result<u64, String> {
    let limits = self.gpu_limits();
    limits.check_target(spec.width, spec.height, &spec.sampler)?;
    limits.check_texture_units(entry.textures.len())?;
    for b in &entry.textures {
      self.check_depth_binding(b)?;
    }
    let (uniforms, strides) = match self.pipeline_mirrors.borrow().get(&pipeline) {
      Some(mirror) => (mirror.uniforms.clone(), mirror.strides),
      None => return Err(format!("pipeline {pipeline} not found")),
    };
    validate_load(&spec)?;
    entry.pipeline = pipeline;
    let bounds = self.resolve_entry_range(&mut entry, strides)?;
    // Same order handling as create_pipeline_texture: check before the RPC,
    // take off the spec, commit after success.
    let draw = entry.draw;
    let buffers = entry.buffer_ids();
    let order = self.begin_entry_order(strides, &mut entry, buffers)?;
    let id = self.textures.allocate_id();
    let (width, height, sampler) = (spec.width, spec.height, spec.sampler);
    let manual = spec.manual;
    let sources: HashMap<(u64, String), u64> =
      entry.textures.iter().map(|b| ((0, b.name.clone()), self.source_of(b.id))).collect();
    let handle = match self.rpc(|reply| RasterCmd::CreateShaderTarget { id, spec, entry, reply }).and_then(|r| r) {
      Ok(handle) => handle,
      Err(e) => {
        if let Some(order) = order {
          self.abandon_entry_order(order);
        }
        return Err(e);
      }
    };
    self.textures.insert(id, TextureEntry::d2(handle, width, height, sampler, TextureFormat::Rgba8));
    self.targets.borrow_mut().insert(id, TargetMirror { uniforms, draw: Some(draw), bounds, buffers, entries: None });
    self.shader_sources.borrow_mut().insert(id, sources);
    if manual {
      self.manual_targets.borrow_mut().insert(id);
    }
    if let Some(order) = order {
      // Borrow-free: the targets borrow is a per-statement temporary above.
      self.commit_entry_order(id, 0, order);
    }
    self.note_entry_buffers();
    Ok(id)
  }

  /// Create a draw target: a render target whose contents are an ordered,
  /// mutable list of draws (see `add_draw`/`remove_draw`), over color storage
  /// plus optional target-owned `depth` storage shared by every entry. The
  /// output registers exactly like every shader target (same texture id
  /// space; `<texture src>`, resize, and destroy all apply). With no entries
  /// a render is the clear alone. Entry order is draw order; the purity
  /// contract is unchanged - the list is input data, so a flush-rendered
  /// draw target re-renders whenever its entries or their inputs change.
  ///
  /// `DepthStorage::Texture` registers the depth under an id of its own
  /// (see `depth_texture`), allocated here beside the color id and adopted
  /// with it; the two live and die together.
  pub fn create_draw_target(
    &self,
    spec: TargetSpec,
    depth: DepthStorage,
    format: TextureFormat,
  ) -> Result<u64, String> {
    self.gpu_limits().check_target(spec.width, spec.height, &spec.sampler)?;
    // The renderable formats: rgba8, rgba8-srgb (encodes on write) and
    // rgba16f (keeps the range: HDR views, bakes). Each displays as a
    // `<texture>` and binds as a paint input; readback stays rgba8.
    self.gpu_limits().check_render_format(format)?;
    validate_load(&spec)?;
    if depth == DepthStorage::Texture && spec.samples >= 2 {
      return Err(
        "depth \"texture\" cannot be multisampled (a multisampled depth texture is not sampleable); use samples 1"
          .to_string(),
      );
    }
    let id = self.textures.allocate_id();
    let depth_id = (depth == DepthStorage::Texture).then(|| self.textures.allocate_id());
    let (width, height, sampler) = (spec.width, spec.height, spec.sampler);
    let manual = spec.manual;
    let handles = self.rpc(|reply| RasterCmd::CreateDrawTarget { id, depth_id, spec, depth, format, reply })??;
    self.textures.insert(id, TextureEntry::d2(handles.color, width, height, sampler, format));
    if let (Some(depth_id), Some(handle)) = (depth_id, handles.depth) {
      self
        .textures
        .insert(depth_id, TextureEntry::d2(handle, width, height, SamplerState::DEPTH, TextureFormat::Depth24));
      self.depth_ids.borrow_mut().insert(depth_id, id);
    }
    self.targets.borrow_mut().insert(
      id,
      TargetMirror {
        uniforms: Rc::new(UniformTable::default()),
        draw: None,
        bounds: DrawBounds::default(),
        buffers: BufferIds::default(),
        entries: Some(DrawListMirror {
          stand_ins: 0,
          depth: depth.is_some(),
          depth_texture: depth_id,
          next_draw: 1,
          entries: HashMap::new(),
          order: Vec::new(),
        }),
      },
    );
    self.shader_sources.borrow_mut().insert(id, HashMap::new());
    if manual {
      self.manual_targets.borrow_mut().insert(id);
    }
    Ok(id)
  }

  /// Create a cube draw target: a draw target whose output is a `size` x
  /// `size` cube map, rendered one face at a time through
  /// `render_target(id, Some(face), level)` - dynamic reflection probes and
  /// sky bakes. Manual by contract (a render is one face; the app sequences
  /// six), single-sample, `depth` a private renderbuffer or none (a depth
  /// texture cannot serve six faces), `format` rgba8, rgba8-srgb (the cube
  /// decodes on sample like an uploaded one) or rgba16f where half float is
  /// renderable (`GpuLimits::check_render_format`). With `mipmap` the chain is allocated
  /// and each level is renderable (the prefiltered environment chain); a
  /// face render without a level regenerates it, as any content write. The
  /// id is a cube map to every consumer: sampler-only (`samplerCube`
  /// bindings), never displayed, read back, copied or resized. The face
  /// pass inverts the front-face rule (see `ShaderTexture::cube`), so the
  /// app renders each face through an x-mirrored projection and its
  /// pipelines' cull modes keep their meaning.
  pub fn create_cube_draw_target(
    &self,
    size: u32,
    spec: TargetSpec,
    depth: DepthStorage,
    format: TextureFormat,
  ) -> Result<u64, String> {
    if size == 0 {
      return Err("cube draw target face size must be non-zero".to_string());
    }
    // An sRGB target encodes on write (GLES), so a pass writes linear light
    // into it as into any other; half float keeps the range (HDR probes).
    self.gpu_limits().check_render_format(format)?;
    self.gpu_limits().check_cube_target(size, &spec.sampler)?;
    validate_load(&spec)?;
    if !spec.manual {
      return Err("a cube draw target is manual: render it face by face with renderTarget(id, face)".to_string());
    }
    if spec.samples >= 2 {
      return Err("a cube draw target cannot be multisampled yet; use samples 1".to_string());
    }
    if depth == DepthStorage::Texture {
      return Err(
        "a cube draw target cannot expose a depth texture (one renderbuffer serves its six faces)".to_string(),
      );
    }
    let id = self.textures.allocate_id();
    let sampler = spec.sampler;
    self.rpc(|reply| RasterCmd::CreateCubeDrawTarget { id, size, spec, depth, format, reply })??;
    self.textures.insert(id, TextureEntry::cube(size, sampler, format));
    self.targets.borrow_mut().insert(
      id,
      TargetMirror {
        uniforms: Rc::new(UniformTable::default()),
        draw: None,
        bounds: DrawBounds::default(),
        buffers: BufferIds::default(),
        entries: Some(DrawListMirror {
          stand_ins: 0,
          depth: depth.is_some(),
          depth_texture: None,
          next_draw: 1,
          entries: HashMap::new(),
          order: Vec::new(),
        }),
      },
    );
    self.shader_sources.borrow_mut().insert(id, HashMap::new());
    self.manual_targets.borrow_mut().insert(id);
    Ok(id)
  }

  /// Create a sub-target: a draw target that renders into the
  /// `spec`-sized rectangle at `(x, y)` (top-left origin, the texture
  /// leaf's `srcX`/`srcY` space) of draw target `parent`'s storage instead
  /// of owning any. It is a draw target to every verb (entries, shared
  /// params and bindings, order, size via `set_target_rect`) with its own
  /// dirty state, and the parent renders all its tiles in ONE pass: a
  /// changed tile redraws over its rectangle alone, a changed parent
  /// redraws everything. The id is not a texture: nothing can sample,
  /// display, read back or copy it - those name the parent, whose depth is
  /// the tile's too. A rectangle partly outside the parent is clipped.
  /// Errs when `parent` is not a flush-rendered draw target that owns its
  /// storage, or when `spec` asks for a render mode, load op or sample
  /// count of its own (the parent's apply).
  pub fn create_sub_target(&self, parent: u64, x: i32, y: i32, spec: TargetSpec) -> Result<u64, String> {
    self.gpu_limits().check_texture_size(spec.width, spec.height)?;
    if spec.manual || spec.load {
      return Err("a sub-target has no render mode or loadOp of its own; it renders with its parent".to_string());
    }
    if spec.samples > 1 {
      return Err("a sub-target has no samples of its own; the parent's multisampling covers it".to_string());
    }
    if self.sub_targets.borrow().contains_key(&parent) {
      return Err(format!("target {parent} is itself a sub-target; tiles do not nest"));
    }
    if self.manual_targets.borrow().contains(&parent) {
      return Err(format!("target {parent} is a manual target; a sub-target needs a flush-rendered parent"));
    }
    let depth = {
      let targets = self.targets.borrow();
      let mirror = targets.get(&parent).ok_or_else(|| format!("target {parent} not found"))?;
      let Some(list) = mirror.entries.as_ref() else {
        return Err(format!("target {parent} is not a draw target (create it with createDrawTarget)"));
      };
      list.depth
    };
    let id = self.textures.allocate_id();
    let (width, height) = (spec.width, spec.height);
    self.rpc(|reply| RasterCmd::CreateSubTarget { id, parent, x, y, spec, reply })??;
    self.targets.borrow_mut().insert(
      id,
      TargetMirror {
        uniforms: Rc::new(UniformTable::default()),
        draw: None,
        bounds: DrawBounds::default(),
        buffers: BufferIds::default(),
        entries: Some(DrawListMirror {
          stand_ins: 0,
          depth,
          depth_texture: None,
          next_draw: 1,
          entries: HashMap::new(),
          order: Vec::new(),
        }),
      },
    );
    self.shader_sources.borrow_mut().insert(id, HashMap::new());
    self.sub_targets.borrow_mut().insert(id, SubTargetMirror { parent, x, y, width, height });
    Ok(id)
  }

  /// Move and resize sub-target `id`'s rectangle in its parent (top-left
  /// origin; a rectangle partly outside the parent is clipped, so a parent
  /// resize and its tiles' rectangles can land in any order). The parent
  /// re-renders in full at the next flush. Errs for anything but a
  /// sub-target. The caller must request a frame.
  pub fn set_target_rect(&self, id: u64, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
    self.gpu_limits().check_texture_size(width, height)?;
    let mut tiles = self.sub_targets.borrow_mut();
    let tile = tiles.get_mut(&id).ok_or_else(|| format!("target {id} is not a sub-target"))?;
    tile.x = x;
    tile.y = y;
    tile.width = width;
    tile.height = height;
    drop(tiles);
    self.send(RasterCmd::SetTargetRect { id, x, y, width, height });
    self.note_content(id);
    // A packed population on the tile selects in its pixels: re-select.
    self.reselect_target_orders(id);
    Ok(())
  }

  /// The sub-target `id` is a tile of, when it is one.
  pub(super) fn parent_of(&self, id: u64) -> Option<u64> {
    self.sub_targets.borrow().get(&id).map(|t| t.parent)
  }

  /// Parent -> its sub-targets, for the graph walks that must see a tile's
  /// bindings as its parent's.
  pub(super) fn tiles_by_parent(&self) -> HashMap<u64, Vec<u64>> {
    let mut map: HashMap<u64, Vec<u64>> = HashMap::new();
    for (id, tile) in self.sub_targets.borrow().iter() {
      map.entry(tile.parent).or_default().push(*id);
    }
    map
  }

  /// The depth texture id of draw target `target` (created with
  /// `DepthStorage::Texture`): a sampler-only id, stable for the target's
  /// life (resizes follow the color). Bind it like any texture; it samples
  /// as window depth in `.r`. Errs for a non-draw target and for a target
  /// without texture depth.
  pub fn depth_texture(&self, target: u64) -> Result<u64, String> {
    if let Some(parent) = self.parent_of(target) {
      return Err(format!("target {target} is a sub-target; its depth is its parent's (depthTexture({parent}))"));
    }
    let targets = self.targets.borrow();
    let mirror = targets.get(&target).ok_or_else(|| format!("target {target} not found"))?;
    let Some(list) = mirror.entries.as_ref() else {
      return Err(format!("target {target} is not a draw target (create it with createDrawTarget)"));
    };
    list
      .depth_texture
      .ok_or_else(|| format!("target {target} has no depth texture (create it with depth: \"texture\")"))
  }

  /// Add a draw entry to a draw target: `entry.pipeline` draws
  /// `entry.buffers` over the target's shared storage, with its own params
  /// and sampler inputs - appended (drawing last in list order), or
  /// inserted immediately before entry `before` when given. Returns the
  /// entry's stable draw id (target-scoped, never reused), the handle every
  /// per-entry update takes. Fire-and-forget after validation: everything is
  /// checked here against the mirrors - unknown ids, depth compatibility (a
  /// depth-testing pipeline needs a target created with depth), draw-range
  /// bounds, uniform names and arities, per-entry texture-unit count, and
  /// sampling cycles - so errors throw at the call site. The caller must
  /// request a frame.
  pub fn add_draw(&self, target: u64, mut entry: DrawSpec, before: Option<u64>) -> Result<u64, String> {
    let mut targets = self.targets.borrow_mut();
    let mirror = targets.get_mut(&target).ok_or_else(|| format!("shader texture {target} not found"))?;
    let Some(list) = mirror.entries.as_mut() else {
      return Err(format!("target {target} is not a draw target (create it with createDrawTarget)"));
    };
    if let Some(before_id) = before {
      if !list.entries.contains_key(&before_id) {
        return Err(format!("draw {before_id} (before) not found on target {target}"));
      }
    }
    let (uniforms, strides, depth, instance_id) = match self.pipeline_mirrors.borrow().get(&entry.pipeline) {
      Some(pm) => (pm.uniforms.clone(), pm.strides, pm.depth, pm.instance_id),
      None => return Err(format!("pipeline {} not found", entry.pipeline)),
    };
    if depth && !list.depth {
      return Err(format!(
        "pipeline {} tests depth but target {target} has no depth buffer (create the draw target with depth: true)",
        entry.pipeline
      ));
    }
    // A stand-in binds its host's instance records at the record: the
    // host's buffers (its draw list's own when it has one) fill its
    // instance-step indices in what the raster thread binds, and it draws
    // one instance. Its mirror keeps its own ids alone (`own`): the host's
    // change under it, and the raster side follows them.
    let mut own: Option<crate::gpu::BufferIds> = None;
    if let Some(stand_in) = entry.stand_in {
      if before.is_some() {
        return Err("standIn: a stand-in takes no 'before'; it draws at its host record's place".to_string());
      }
      if entry.order.is_some() {
        return Err("standIn: a stand-in has no instance order; it draws one record of its host".to_string());
      }
      // A host drawn through an index stream (an indexed or packed
      // instance order) has no list positions to cut at: its record's
      // place is not the record.
      if self.orders.borrow().entries.contains_key(&(target, stand_in.draw)) {
        return Err(format!(
          "standIn: draw {} draws through an index stream (an indexed or packed instance order); such a host takes no stand-in",
          stand_in.draw
        ));
      }
      let host = self.listed_ids(target, stand_in.draw, list.check_stand_in(stand_in, &strides)?);
      own = Some(entry.buffer_ids());
      for (i, s) in strides.iter().enumerate() {
        if s.stride > 0 && s.step == crate::gpu::StepMode::Instance {
          if entry.buffers[i] != 0 {
            return Err(format!("standIn: buffer index {i} reads the host's instance records; leave it unbound"));
          }
          entry.buffers[i] = host.buffers[i];
        }
      }
      entry.draw.instance_count = 1;
    }
    let bounds = self.resolve_entry_range(&mut entry, strides)?;
    validate_params(&uniforms, &entry.params)?;
    validate_texture_bindings(&uniforms, &entry.textures)?;
    self.check_binding_shapes(&uniforms, &entry.textures)?;
    let draw_id = list.next_draw;
    self.validate_new_bindings(target, draw_id, &entry.textures)?;
    // The entry's effective inputs include the shared names its program
    // declares and does not bind itself (shared bindings live under entry
    // key 0): the unit budget must hold for the combination, checked here so
    // an over-budget add throws at its call site instead of dropping inputs
    // raster-side. The one place existing shared state gates an add.
    {
      let sources = self.shader_sources.borrow();
      let shared_extra = sources.get(&target).map_or(0, |c| {
        c.keys()
          .filter(|(e, name)| {
            *e == 0
              && uniforms.get(name.as_str()).is_some_and(|s| s.kind.is_sampler())
              && !entry.textures.iter().any(|b| b.name == *name)
          })
          .count()
      });
      self.gpu_limits().check_texture_units(entry.textures.len() + shared_extra)?;
    }
    // The instance order is UI-side state: checked last (so a bad
    // declaration commits nothing), taken off the spec before it crosses
    // the channel, registered with the mirror insert.
    let (declared, draw) = (entry.buffer_ids(), entry.draw);
    let order = self.begin_entry_order(strides, &mut entry, declared)?;
    list.next_draw += 1;
    let stand_in = entry.stand_in;
    list.stand_ins += usize::from(stand_in.is_some());
    list.entries.insert(
      draw_id,
      EntryMirror {
        uniforms,
        draw,
        bounds,
        buffers: own.unwrap_or(declared),
        strides,
        stand_in,
        instance_id,
        breaks: Vec::new(),
      },
    );
    if stand_in.is_none() {
      match before.and_then(|b| list.order.iter().position(|&d| d == b)) {
        Some(at) => list.order.insert(at, draw_id),
        None => list.order.push(draw_id),
      }
    }
    drop(targets);
    if let Some(order) = order {
      // A handed-off mirror seeds the first indexed sort here, with no
      // publish from the app; a draw list registers its buffers.
      self.commit_entry_order(target, draw_id, order);
    }
    let mut sources = self.shader_sources.borrow_mut();
    let record = sources.entry(target).or_default();
    for b in &entry.textures {
      record.insert((draw_id, b.name.clone()), self.source_of(b.id));
    }
    drop(sources);
    self.send(RasterCmd::AddDraw { target, draw: draw_id, entry, before });
    self.note_entry_buffers();
    match stand_in {
      // The stand-in comes to its host record's place: that box changes.
      Some(stand_in) => {
        self.stand_ins.borrow_mut().insert((target, draw_id), (stand_in.draw, stand_in.record));
        self.refresh_stand_ins(target, stand_in.draw);
        self.damage_record(target, stand_in.draw, stand_in.record);
      }
      None => self.note_target_content(target),
    }
    Ok(draw_id)
  }

  /// The ids the raster thread binds for a stand-in of host (`target`,
  /// `host`) whose own ids are `own`: its own at its vertex-step indices,
  /// the host's current ones (its draw list's own) at the rest.
  fn stand_in_ids(&self, target: u64, host: u64, own: crate::gpu::BufferIds) -> crate::gpu::BufferIds {
    let host_ids = {
      let targets = self.targets.borrow();
      targets
        .get(&target)
        .and_then(|m| m.entries.as_ref())
        .and_then(|l| l.entries.get(&host))
        .map(|e| e.buffers)
        .unwrap_or_default()
    };
    let listed = self.listed_ids(target, host, host_ids);
    let mut ids = own;
    for (i, id) in ids.buffers.iter_mut().enumerate() {
      if *id == 0 {
        *id = listed.buffers[i];
      }
    }
    ids
  }

  /// Damage what a write to stand-in (`target`, `draw`) changes: its host
  /// record's box (`damage_record`). False for an entry that is no
  /// stand-in, whose caller dirties the target as before.
  pub(super) fn damage_stand_in(&self, target: u64, draw: u64) -> bool {
    let Some((host, record)) = self.stand_ins.borrow().get(&(target, draw)).copied() else {
      return false;
    };
    self.damage_record(target, host, record);
    true
  }

  /// Damage record `record` of host (`target`, `host`) as a write to the
  /// record would: its box in the host's culling draw list when the list
  /// draws it, nothing when the list culls it, the whole target on a host
  /// drawn without a culling list (no boxes). Noted as the target's
  /// content (window damage) and sent to the raster thread.
  pub(super) fn damage_record(&self, target: u64, host: u64, record: u32) {
    let dirt = self.record_dirt(target, host, record);
    if matches!(&dirt, crate::gpu::TargetDirt::Rects(r) if r.is_empty()) {
      return;
    }
    self.note_target_content_dirt(target, &dirt);
    self.send(RasterCmd::DamageTarget { target, dirt });
  }

  /// Send host (`target`, `host`)'s stand-in breaks when they changed: each
  /// stand-in's record at its position in the host's drawn order - its
  /// draw list's position, or the record itself on a host without one -
  /// kept while the host draws it (`stand_in_breaks`). Called where those
  /// positions can move: a stand-in added or removed, the host's list
  /// rebuilt, its range changed. On a target without stand-ins (and none
  /// left to take back) this is three lookups and a count; a host on a
  /// target with some scans the target's entries once.
  pub(super) fn refresh_stand_ins(&self, target: u64, host: u64) {
    let (records, range, held) = {
      let targets = self.targets.borrow();
      let Some(list) = targets.get(&target).and_then(|m| m.entries.as_ref()) else { return };
      let Some(entry) = list.entries.get(&host) else { return };
      // No stand-in on the target and none left to take back: nothing.
      if list.stand_ins == 0 && entry.breaks.is_empty() {
        return;
      }
      let records = if list.stand_ins == 0 { Vec::new() } else { list.stand_ins_of(host) };
      if records.is_empty() && entry.breaks.is_empty() {
        return;
      }
      (records, entry.draw, entry.breaks.clone())
    };
    let breaks = match self.list_stand_in_breaks(target, host, &records) {
      Some(breaks) => breaks,
      None => {
        let drawn = self.drawn_range(target, host, range).instance_count.max(0) as usize;
        stand_in_breaks(&records, None, drawn)
      }
    };
    if breaks == held {
      return;
    }
    {
      let mut targets = self.targets.borrow_mut();
      if let Some(entry) =
        targets.get_mut(&target).and_then(|m| m.entries.as_mut()).and_then(|l| l.entries.get_mut(&host))
      {
        entry.breaks = breaks.clone();
      }
    }
    // A break that moved with a list rebuild is that rebuild's dirt; a
    // stand-in added or removed damages its record itself.
    self.send(RasterCmd::SetStandIns { target, host, breaks, dirt: crate::gpu::TargetDirt::Rects(Vec::new()) });
  }

  /// Reorder a draw target's list: `order` must name every current entry
  /// exactly once (a full permutation, validated here against the mirror).
  /// List order is draw order - later entries land over earlier ones where
  /// depth does not decide - so this is the sorting verb: opaque
  /// front-to-back, transparent back-to-front. Fire-and-forget; the caller
  /// must request a frame.
  pub fn set_draw_order(&self, target: u64, order: &[u64]) -> Result<(), String> {
    {
      let mut targets = self.targets.borrow_mut();
      let mirror = targets.get_mut(&target).ok_or_else(|| format!("shader texture {target} not found"))?;
      let Some(list) = mirror.entries.as_mut() else {
        return Err(format!("target {target} is not a draw target (create it with createDrawTarget)"));
      };
      if list.stand_ins == 0 {
        validate_order(order, list.entries.keys().copied())?;
      } else {
        validate_order(order, list.ordered_ids().into_iter())?;
      }
      list.order = order.to_vec();
    }
    self.send(RasterCmd::SetDrawOrder { target, order: order.to_vec() });
    self.note_target_content(target);
    Ok(())
  }

  /// The full permutation `set_draw_order` takes, from the ids of bound
  /// entries in the order the spatial core sorted them: every entry the
  /// core did not name draws first, in its current order (a background),
  /// then the named ones in the given order. A named id no longer on the
  /// target is skipped (its binding is on its way out).
  pub fn compose_draw_order(&self, target: u64, sorted: &[u64]) -> Result<Vec<u64>, String> {
    let targets = self.targets.borrow();
    let mirror = targets.get(&target).ok_or_else(|| format!("shader texture {target} not found"))?;
    let Some(list) = mirror.entries.as_ref() else {
      return Err(format!("target {target} is not a draw target (create it with createDrawTarget)"));
    };
    let mut full: Vec<u64> = list.order.iter().copied().filter(|d| !sorted.contains(d)).collect();
    full.extend(sorted.iter().copied().filter(|d| list.entries.contains_key(d)));
    Ok(full)
  }

  /// Remove a draw entry from a draw target; the remaining entries keep
  /// their order and ids. The removed id errors from then on (never reused).
  /// Fire-and-forget; the caller must request a frame.
  pub fn remove_draw(&self, target: u64, draw: u64) -> Result<(), String> {
    let mut targets = self.targets.borrow_mut();
    let mirror = targets.get_mut(&target).ok_or_else(|| format!("shader texture {target} not found"))?;
    let Some(list) = mirror.entries.as_mut() else {
      return Err(format!("target {target} is not a draw target (create it with createDrawTarget)"));
    };
    let Some(removed) = list.entries.remove(&draw) else {
      return Err(format!("draw {draw} not found on target {target}"));
    };
    list.order.retain(|&d| d != draw);
    list.stand_ins -= usize::from(removed.stand_in.is_some());
    // A host takes its stand-ins with it.
    let stand_ins: Vec<u64> =
      if list.stand_ins == 0 { Vec::new() } else { list.stand_ins_of(draw).into_iter().map(|(_, id)| id).collect() };
    for id in &stand_ins {
      list.entries.remove(id);
    }
    list.stand_ins -= stand_ins.len();
    drop(targets);
    {
      let mut registry = self.stand_ins.borrow_mut();
      registry.remove(&(target, draw));
      for id in &stand_ins {
        registry.remove(&(target, *id));
      }
    }
    for id in stand_ins {
      self.unregister_instance_order(target, id);
      if let Some(record) = self.shader_sources.borrow_mut().get_mut(&target) {
        record.retain(|(d, _), _| *d != id);
      }
      self.send(RasterCmd::RemoveDraw { target, draw: id });
    }
    self.unregister_instance_order(target, draw);
    if let Some(record) = self.shader_sources.borrow_mut().get_mut(&target) {
      record.retain(|(d, _), _| *d != draw);
    }
    self.send(RasterCmd::RemoveDraw { target, draw });
    // A stand-in gives its record back to the host: that box changes.
    match removed.stand_in {
      Some(stand_in) => {
        self.refresh_stand_ins(target, stand_in.draw);
        self.damage_record(target, stand_in.draw, stand_in.record);
      }
      None => self.note_target_content(target),
    }
    Ok(())
  }

  /// Update one draw entry's params (the per-entry analog of
  /// `set_target_params`): validated against the entry's program, merged by
  /// name at the next render. The caller must request a frame.
  pub fn set_draw_params(&self, target: u64, draw: u64, params: &[(String, ParamValue)]) -> Result<(), String> {
    {
      let targets = self.targets.borrow();
      let entry = entry_mirror(&targets, target, draw)?;
      validate_params(&entry.uniforms, params)?;
    }
    self.send(RasterCmd::UpdateDrawParams { target, draw, params: params.to_vec() });
    if !self.damage_stand_in(target, draw) {
      self.note_target_content(target);
    }
    Ok(())
  }

  /// Update a target's target-level params, routing by target kind. A
  /// single-program target (shader texture, fixed pipeline target) has one
  /// pass, so target-level params ARE that pass's params: every name must be
  /// an active uniform with a matching component count (validated here,
  /// against the mirror, so the error lands at the call site; note a
  /// declared-but-optimized-out uniform reflects as absent and reports "no
  /// active uniform"), and the target re-renders (sampler inputs
  /// re-resolved) at the raster thread's next dirty flush, as do any targets
  /// sampling it, transitively. The output keeps its id and renderer texture
  /// (no re-adoption); only the GL contents change.
  ///
  /// A draw target's target-level params are its SHARED params: values every
  /// entry reads - a camera's view-projection above all - folded by name like
  /// every params write and applied at render before each entry's own params,
  /// so an entry naming the same uniform overrides the shared value (specific
  /// beats general). Shared params are target state: they survive entry
  /// add/remove/rebuild. A target legitimately mixes material classes, so a
  /// name is applied where declared and skipped elsewhere (the iResolution
  /// rule), down to ZERO coverage: a name no current entry declares is
  /// stored and skips everywhere until a declaring entry arrives. That keeps
  /// shared state independent of write order - a value seeded before any
  /// entry exists and one written after entries attached are the same state -
  /// and lets a scene publish a standard set (camera position beside the
  /// view-projection) whatever materials are present. Validation is arity
  /// where declared: a name must match the declared component count in every
  /// entry program that declares it. The caller must request a frame.
  pub fn set_target_params(&self, target: u64, params: &[(String, ParamValue)]) -> Result<(), String> {
    {
      let targets = self.targets.borrow();
      let mirror = targets.get(&target).ok_or_else(|| format!("target {target} not found"))?;
      let Some(list) = mirror.entries.as_ref() else {
        validate_params(&mirror.uniforms, params)?;
        drop(targets);
        self.send(RasterCmd::UpdateShaderParams { id: target, params: params.to_vec() });
        self.note_target_content(target);
        return Ok(());
      };
      for (name, value) in params {
        for entry in list.entries.values() {
          validate_param_if_declared(&entry.uniforms, name, value)?;
        }
      }
    }
    self.send(RasterCmd::UpdateTargetParams { target, params: params.to_vec() });
    self.note_target_content(target);
    Ok(())
  }

  /// `set_target_params` for params that belong with another target's
  /// program: ones it took, when what shows them moves on to `target`, or
  /// ones for a program still compiling, while `target` stands in for it.
  /// The values this one accepts are written, and a name it does not
  /// declare or a value of another size is skipped without a report: the
  /// write to the other target is the one to check. A `target` that is no
  /// render target takes none.
  pub fn carry_target_params(&self, target: u64, params: &[(String, ParamValue)]) {
    if self.set_target_params(target, params).is_ok() {
      return;
    }
    // A refused list wrote nothing: write what the target takes of it.
    for param in params {
      let _ = self.set_target_params(target, std::slice::from_ref(param));
    }
  }

  /// Rebind a target's target-level sampler2D inputs by uniform name,
  /// routing by target kind like `set_target_params`; bindings not named
  /// keep their current source, and the caller must request a frame. On a
  /// single-program target the bindings are the one pass's inputs, validated
  /// strictly against its uniform table. Every path errors if the target or
  /// any source texture id is unknown, or a binding would create a sampling
  /// cycle whose members are all flush-rendered targets (such a cycle is a
  /// feedback loop the flush cannot order). A cycle through a manual target
  /// is legal: the flush never renders one, so the loop is only ever stepped
  /// by explicit renders - ping-pong feedback is two manual targets bound to
  /// each other. Self-binding stays rejected for every target, manual
  /// included: a pass sampling the very texture it writes is a same-pass GL
  /// feedback loop (undefined pixels), not a scheduling problem.
  ///
  /// A draw target's target-level bindings are its SHARED bindings: sources
  /// every entry reads (an environment map, a shadow map, a LUT), written
  /// once per target. At render each entry gets the shared names its program
  /// declares and its own bindings do not override - an entry's own binding
  /// wins, and coverage may be partial, exactly like `set_target_params`.
  /// Shared bindings are target state: entry add/remove/rebuild cannot lose
  /// them. Validation: each name must be a sampler2D everywhere it is
  /// declared, and coverage may be ZERO exactly like `set_target_params` -
  /// an undeclared name is stored, joins the sampler graph, and binds when
  /// a declaring entry arrives. Every entry's effective input count (its
  /// own bindings plus the applicable merged shared set) must fit the
  /// device's texture units, and a shared edge counts for propagation and
  /// cycles even before any entry declares its name.
  pub fn set_target_textures(&self, target: u64, textures: &[TextureBinding]) -> Result<(), String> {
    {
      let targets = self.targets.borrow();
      let mirror = targets.get(&target).ok_or_else(|| format!("target {target} not found"))?;
      let Some(list) = mirror.entries.as_ref() else {
        validate_texture_bindings(&mirror.uniforms, textures)?;
        self.check_binding_shapes(&mirror.uniforms, textures)?;
        drop(targets);
        self.validate_new_bindings(target, 0, textures)?;
        let mut sources = self.shader_sources.borrow_mut();
        let record = sources.entry(target).or_default();
        for b in textures {
          record.insert((0, b.name.clone()), self.source_of(b.id));
        }
        drop(sources);
        self.send(RasterCmd::UpdateShaderTextures { id: target, textures: textures.to_vec() });
        self.note_target_content(target);
        return Ok(());
      };
      for TextureBinding { name, .. } in textures {
        for entry in list.entries.values() {
          if let Some(slot) = entry.uniforms.get(name) {
            if slot.kind == UniformKind::Inactive {
              continue;
            }
            if !slot.kind.is_sampler() || slot.count > 1 {
              return Err(format!("uniform '{name}' is {}, not a sampler", slot.glsl_name()));
            }
          }
        }
      }
      for entry in list.entries.values() {
        self.check_binding_shapes(&entry.uniforms, textures)?;
      }
      // Per-entry unit budget against the MERGED shared set: an entry's
      // effective inputs are its own bindings plus the shared names its
      // program declares and does not bind itself.
      let sources = self.shader_sources.borrow();
      let record = sources.get(&target);
      let mut shared: Vec<&str> =
        record.map(|c| c.keys().filter(|(e, _)| *e == 0).map(|(_, n)| n.as_str()).collect()).unwrap_or_default();
      for TextureBinding { name, .. } in textures {
        if !shared.contains(&name.as_str()) {
          shared.push(name);
        }
      }
      let limits = self.gpu_limits();
      for (draw_id, entry) in list.entries.iter() {
        let own_count = record.map_or(0, |c| c.keys().filter(|(e, _)| *e == *draw_id).count());
        let extra = shared
          .iter()
          .filter(|n| {
            entry.uniforms.get(**n).is_some_and(|s| s.kind.is_sampler())
              && record.is_none_or(|c| !c.contains_key(&(*draw_id, (**n).to_string())))
          })
          .count();
        limits.check_texture_units(own_count + extra).map_err(|e| format!("draw {draw_id}: {e}"))?;
      }
    }
    self.validate_new_bindings(target, 0, textures)?;
    let mut sources = self.shader_sources.borrow_mut();
    let record = sources.entry(target).or_default();
    for b in textures {
      record.insert((0, b.name.clone()), self.source_of(b.id));
    }
    drop(sources);
    self.send(RasterCmd::UpdateTargetTextures { target, textures: textures.to_vec() });
    self.note_target_content(target);
    Ok(())
  }

  /// Rebind one draw entry's sampler2D inputs by uniform name (the per-entry
  /// analog of `set_target_textures`); bindings not named keep their current
  /// source. Same checks as every bind path: names against the entry's
  /// program, per-entry unit count, source existence, cycles. The caller
  /// must request a frame.
  pub fn set_draw_textures(&self, target: u64, draw: u64, textures: &[TextureBinding]) -> Result<(), String> {
    let entry_uniforms = {
      let targets = self.targets.borrow();
      let entry = entry_mirror(&targets, target, draw)?;
      validate_texture_bindings(&entry.uniforms, textures)?;
      entry.uniforms.clone()
    };
    self.check_binding_shapes(&entry_uniforms, textures)?;
    self.validate_new_bindings(target, draw, textures)?;
    // Combined with the target's shared bindings (entry key 0), the entry's
    // merged inputs must still fit the unit budget - the add_draw rule,
    // re-checked because a rebind can add names.
    {
      let sources = self.shader_sources.borrow();
      let record = sources.get(&target);
      let own = record.map_or(0, |c| c.keys().filter(|(e, _)| *e == draw).count())
        + textures.iter().filter(|b| record.is_none_or(|c| !c.contains_key(&(draw, b.name.clone())))).count();
      let shared_extra = record.map_or(0, |c| {
        c.keys()
          .filter(|(e, name)| {
            *e == 0
              && entry_uniforms.get(name.as_str()).is_some_and(|s| s.kind.is_sampler())
              && !c.contains_key(&(draw, name.clone()))
              && !textures.iter().any(|b| b.name == *name)
          })
          .count()
      });
      self.gpu_limits().check_texture_units(own + shared_extra)?;
    }
    let mut sources = self.shader_sources.borrow_mut();
    let record = sources.entry(target).or_default();
    for b in textures {
      record.insert((draw, b.name.clone()), self.source_of(b.id));
    }
    drop(sources);
    self.send(RasterCmd::UpdateDrawTextures { target, draw, textures: textures.to_vec() });
    if !self.damage_stand_in(target, draw) {
      self.note_target_content(target);
    }
    Ok(())
  }

  /// Update one draw entry's range and/or buffers (the per-entry `set_draw`):
  /// see `update_draw`. The caller must request a frame.
  pub fn set_draw_range(&self, target: u64, draw: u64, update: DrawUpdate) -> Result<(), String> {
    self.update_draw(target, Some(draw), update)
  }

  /// Apply a `DrawUpdate` to one entry - `draw` None addresses the
  /// single-draw kinds' one entry (the setDraw side), Some a draw target's
  /// entry (the setDrawRange side). One transaction: the buffer swap
  /// (replace-only, see `BufferIds::merged`) and the range merge are both
  /// validated against the resulting state - the merged range against the
  /// swapped buffers' sizes - before either commits, so an error leaves the
  /// entry exactly as it was. A swap alone keeps the current range, which
  /// must still fit the new buffers (a too-small buffer errors here; a
  /// larger one never does); a swap plus a range extends into the new
  /// buffer in one call. The growth primitive: a population outgrowing its
  /// instance buffer allocates a bigger one, writes it, swaps, and destroys
  /// the old (the entry holds the old buffer alive until the swap lands).
  pub(super) fn update_draw(&self, target: u64, draw: Option<u64>, update: DrawUpdate) -> Result<(), String> {
    let mut targets = self.targets.borrow_mut();
    let mirror = targets.get_mut(&target).ok_or_else(|| format!("shader texture {target} not found"))?;
    let (ids, bounds, range) = match (draw, mirror.entries.as_mut()) {
      (None, Some(_)) => {
        return Err(format!("target {target} is a draw target; update draws per entry with setDrawRange"));
      }
      (Some(_), None) => {
        return Err(format!("target {target} is not a draw target (create it with createDrawTarget)"));
      }
      (None, None) => {
        let Some(range) = mirror.draw.as_mut() else {
          return Err(format!("target {target} has no draw range"));
        };
        (&mut mirror.buffers, &mut mirror.bounds, range)
      }
      (Some(id), Some(list)) => {
        let entry = list.entries.get_mut(&id).ok_or_else(|| format!("draw {id} not found on target {target}"))?;
        (&mut entry.buffers, &mut entry.bounds, &mut entry.draw)
      }
    };
    let next_ids = ids.merged(update.buffers)?;
    let swapped = next_ids != *ids;
    let next_bounds = if swapped { self.rebound(*bounds, next_ids)? } else { *bounds };
    let next_range = range.merged(update, next_bounds.indexed())?;
    validate_draw_range(next_range, next_bounds)?;
    // The order half of the transaction: on an ordered entry the order
    // follows a buffer swap to the new buffers (every swapped
    // instance-step buffer at once), and orderDirection replaces the
    // projected key's direction. Checked here, before anything commits, so
    // a rejected update leaves entry and registry as they were.
    let entry_key = draw.unwrap_or(0);
    let instance_swap = next_ids.buffers != ids.buffers;
    if instance_swap {
      self.check_order_swap(target, entry_key, next_ids)?;
    }
    if let Some(direction) = update.order_direction {
      self.set_instance_order_direction(target, entry_key, direction)?;
    }
    let mut reorder = update.order_direction.is_some();
    if let Some(view) = update.view {
      reorder |= self.set_instance_order_view(target, entry_key, view)?;
    }
    if let Some(viewport) = update.viewport {
      self.set_instance_order_viewport(target, entry_key, viewport)?;
    }
    if let Some(threshold) = update.order_lod {
      reorder |= self.set_instance_order_lod(target, entry_key, threshold)?;
    }
    let order_only = update.order_direction.is_some()
      || update.view.is_some()
      || update.order_lod.is_some()
      || update.viewport.is_some();
    let range_changed = next_range != *range;
    let instances_changed = next_range.instance_count != range.instance_count;
    *ids = next_ids;
    *bounds = next_bounds;
    *range = next_range;
    drop(targets);
    if instance_swap {
      self.commit_order_swap(target, entry_key, next_ids);
    }
    let stand_in = draw.and_then(|d| self.stand_ins.borrow().get(&(target, d)).copied());
    if swapped {
      // A stand-in names its own vertex-step buffers; what the raster
      // thread binds at its instance-step indices is its host's, current.
      let ids = match stand_in {
        Some((host, _)) => self.stand_in_ids(target, host, next_ids),
        None => self.listed_ids(target, entry_key, next_ids),
      };
      self.send(RasterCmd::SetDrawBuffers { target, draw, ids });
      self.note_entry_buffers();
    }
    // An order-only update stages UI-side sort state for the next sort or
    // rebuild and renders nothing now; every other update keeps the
    // send-always behavior it had before orderDirection existed. The range
    // sent is what the entry draws: a packed population's last selection,
    // never more than the range's count, or a draw list's visible records
    // (`drawn_range`).
    // A draw list's entry skips a range the raster thread already holds:
    // an update that changed only the population sends the unchanged
    // drawn count, and the list's own command at the next rebuild point
    // carries the new range with its damage instead of a full dirt here.
    // The skip covers the range command alone: a buffer swap re-renders
    // the target in full on the raster thread, so it notes the content
    // whether the range went out or not.
    if !order_only || swapped || range_changed {
      let sent = self.drawn_range(target, entry_key, next_range);
      let held = self.list_holds_range(target, entry_key, sent);
      if !held {
        match draw {
          None => self.send(RasterCmd::SetDraw { id: target, range: sent }),
          Some(draw) => self.send(RasterCmd::SetDrawRange { target, draw, range: sent }),
        }
      }
      if (swapped || !held) && !draw.is_some_and(|d| self.damage_stand_in(target, d)) {
        self.note_target_content(target);
      }
    }
    // On an indexed entry a direction, view or LOD change re-sorts right
    // here: core re-sorts its key column and writes the ids when the order
    // changed (the write notes content on the reading targets, which is
    // why this runs after the targets borrow dropped). A draw list
    // rebuilds at the rebuild point.
    if reorder {
      self.rematerialize_retained_order(target, entry_key);
    }
    // An instance-count change moves the population: a draw list draws the
    // first n slots from its next rebuild, and on an indexed entry over
    // HANDED-OFF records the first n records become the sorted population,
    // re-sorted here - the count dial with no records on the app side.
    if instances_changed && self.set_instance_order_count(target, entry_key, next_range.instance_count.max(0) as usize)
    {
      self.rematerialize_retained_order(target, entry_key);
    }
    // A host's records past its new count draw no stand-in; one back in
    // range draws its stand-in again.
    if let Some(draw) = draw {
      self.refresh_stand_ins(target, draw);
    }
    Ok(())
  }

  /// `bounds` re-sized for `ids`: the fetch bounds keep their steps and
  /// strides (the pipeline layout and vocabulary are unchanged by a swap;
  /// only an index format change moves the element size) and take the
  /// named buffers' sizes. Errs on an id the buffer registry does not know.
  fn rebound(&self, bounds: DrawBounds, ids: BufferIds) -> Result<DrawBounds, String> {
    let sizes = self.buffer_sizes.borrow();
    let size_of = |id: u64, role: &str| sizes.get(&id).copied().ok_or_else(|| format!("{role} {id} not found"));
    let index = match (bounds.index, ids.index) {
      (Some(_), Some((id, format))) => Some((format.size() as usize, size_of(id, "index buffer")?)),
      (index, _) => index,
    };
    let mut buffers = bounds.buffers;
    for (i, bound) in buffers.iter_mut().enumerate() {
      // A stand-in's instance-step indices are its host's (unbound in its
      // own ids): their bound stays the one taken at its add.
      if bound.stride > 0 && ids.buffers[i] != 0 {
        bound.size = size_of(ids.buffers[i], "buffer")?;
      }
    }
    Ok(DrawBounds { index, buffers })
  }

  /// Update a pipeline texture's draw range - which vertices are drawn
  /// (`first_vertex`, `vertex_count`) and how many instances - and re-render
  /// it with its last-applied params. Fields absent from `update` keep their
  /// current value (the params merge rule), so the common case stays one
  /// field. The caller must request a frame. Errs on a negative field, or a
  /// vertex range whose fetch would run past the end of the target's buffer
  /// (undefined behaviour in raw GLES; validated against the bound captured
  /// at create, see `TargetMirror::bounds` - attributeless targets fetch
  /// nothing, so any non-negative range is safe there).
  pub fn set_draw(&self, id: u64, update: DrawUpdate) -> Result<(), String> {
    self.update_draw(id, None, update)
  }

  /// Render a manual target (`TargetSpec::manual`) once, now. Fire-and-forget
  /// on the ordered raster channel, so renders land in call order relative to
  /// every other GPU command - two renders of one target run twice, in order,
  /// and a readback issued after one observes its pass. Pending pure-target
  /// writes flush first, so the pass samples fresh inputs; targets sampling
  /// this one re-render at the next flush. The caller must request a frame
  /// for displayed output. Errs on an unknown id or a target the flush owns
  /// (a non-manual one, whose pass must stay a pure function of its inputs).
  /// `level` picks the mip level of a cube face to render into (a
  /// mipmapped cube target's chain; level 0 is the only level otherwise);
  /// without one the face's level 0 renders and the chain regenerates.
  pub fn render_target(&self, id: u64, face: Option<u32>, level: Option<u32>) -> Result<(), String> {
    if !self.targets.borrow().contains_key(&id) {
      return Err(format!("shader texture {id} not found"));
    }
    if !self.manual_targets.borrow().contains(&id) {
      return Err(format!("target {id} is not manual (the runtime renders it; create with render: \"manual\")"));
    }
    // A cube target renders one face per call; a 2D target takes no face.
    let entry = self.textures.get(id);
    let cube = entry.as_ref().is_some_and(|entry| entry.shape == TextureShape::Cube);
    match (cube, face) {
      (true, None) => {
        return Err(format!("target {id} is a cube draw target: renderTarget(id, face) names the face to render"))
      }
      (true, Some(f)) if f as usize >= CUBE_FACES => {
        return Err(format!("cube face must be 0..5 (+X, -X, +Y, -Y, +Z, -Z), got {f}"));
      }
      (false, Some(_)) => return Err(format!("target {id} is a 2D target: renderTarget(id) takes no face")),
      _ => {}
    }
    if let Some(l) = level {
      let Some(entry) = entry.filter(|_| cube) else {
        return Err(format!(
          "target {id} is a 2D target: a mip level is a cube face's (renderTarget(id, face, level))"
        ));
      };
      let levels = if entry.sampler.mipmap { crate::gpu::texture::mip_levels(entry.width) } else { 1 };
      if l >= levels {
        return Err(format!(
          "cube target {id} has {levels} mip level(s) (a {}x{} cube{}), got level {l}",
          entry.width,
          entry.width,
          if entry.sampler.mipmap { "" } else { " without mipmap: true" }
        ));
      }
    }
    // The target draws its lists as they stand after this frame's writes.
    self.flush_draw_lists();
    self.send(RasterCmd::RenderTarget { id, face, level });
    // A manual target's pixels change exactly here (and at copy_texture), so
    // this notes directly - note_target_content's manual skip is for the
    // writes that only stage state for a later render.
    self.note_content(id);
    Ok(())
  }

  /// Declare (or clear, with None) the window shader: the frame then resolves
  /// into the runtime-owned layer and `shader.program` draws over it into the
  /// window as the last step before present (see `WindowShader`). Fire-and-
  /// forget on the ordered frame channel, so a change lands cleanly between
  /// two frames; the raster thread holds the program while declared, so
  /// destroying its handle keeps the effect running until it is re-declared
  /// or cleared. The caller must request a frame. Errs on an unknown program
  /// handle, or on params/textures naming anything but the program's active
  /// uniforms (same call-site validation as the target paths; `uSource`,
  /// `uPrevious` and `iResolution` are runtime-filled and need no entry
  /// here - anything else the shader declares, a time uniform included, is
  /// app-driven through `params` like any other uniform).
  pub fn set_window_shader(&self, shader: Option<WindowShader>) -> Result<(), String> {
    if let Some(ws) = &shader {
      // The runtime-filled layers occupy units ahead of the declared inputs:
      // uSource always, uPrevious while declared.
      self.gpu_limits().check_texture_units(1 + usize::from(ws.previous) + ws.textures.len())?;
      let programs = self.program_uniforms.borrow();
      let uniforms = programs.get(&ws.program).ok_or_else(|| format!("program {} not found", ws.program))?;
      validate_params(uniforms, &ws.params)?;
      validate_texture_bindings(uniforms, &ws.textures)?;
      // The window pass resolves bindings without the comparison-sampler
      // path, so a comparing uniform would silently missample - refuse it.
      for TextureBinding { name, .. } in &ws.textures {
        if uniforms.get(name).is_some_and(|s| s.kind == UniformKind::Sampler2DShadow) {
          return Err(format!(
            "uniform '{name}' is a sampler2DShadow; comparison sampling is not available in a window shader"
          ));
        }
      }
      for binding in &ws.textures {
        self.check_depth_binding(binding)?;
      }
      self.check_binding_shapes(uniforms, &ws.textures)?;
    }
    self.send(RasterCmd::SetWindowShader { shader });
    Ok(())
  }

  /// Drop every per-target record for `id`: the target mirror, its instance
  /// orders, its sampler edges, and its manual/sub-target membership. The one
  /// removal doorway - the maps must fall together or validation answers
  /// diverge from the raster thread - so a new per-target map has exactly one
  /// place to join the sweep. (Insertion stays with each create path: the
  /// subsets they record genuinely differ.)
  pub(super) fn remove_target_records(&self, id: u64) {
    self.targets.borrow_mut().remove(&id);
    // The stand-ins of the target's entries go with it: the registry is
    // the content notes' fast-path test (empty: no stand-in to route).
    self.stand_ins.borrow_mut().retain(|&(target, _), _| target != id);
    self.unregister_target_orders(id);
    self.note_entry_buffers();
    self.shader_sources.borrow_mut().remove(&id);
    self.manual_targets.borrow_mut().remove(&id);
    self.sub_targets.borrow_mut().remove(&id);
  }
}

/// The loadOp invariant behind both target create paths: loading the
/// previous contents makes render count observable, which only the app may
/// count - on a flush-rendered target the output would silently depend on
/// how often the flush happened to run.
fn validate_load(spec: &TargetSpec) -> Result<(), String> {
  if spec.load && !spec.manual {
    return Err(
      "loadOp \"load\" requires render: \"manual\" (a runtime-rendered target must stay a pure function of its inputs)"
        .to_string(),
    );
  }
  if spec.load && spec.samples > 1 {
    return Err(
      "loadOp \"load\" cannot combine with samples > 1 (multisampled storage cannot load the previous contents)"
        .to_string(),
    );
  }
  Ok(())
}
