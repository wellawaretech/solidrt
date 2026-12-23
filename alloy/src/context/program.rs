use std::rc::Rc;

use crate::gpu::jobs::JobSpace;
use crate::gpu::{
  buffer_strides, validate_buffers, AttributeTable, GpuJobDone, GpuJobLanded, PipelineDesc, ShaderStage,
};
use crate::raster::RasterCmd;

use super::gpu_jobs::PendingJob;
use super::mirror::PipelineMirror;
use super::Context;

impl Context {
  /// Compile a single raw shader stage, returning its stage id (its own id
  /// space). The source is complete GLSL ES unless `header` explicitly asks
  /// for the standard header (see `gpu::compile_stage`). Compile errors
  /// surface here, synchronously, at a call site the app chose. Free with
  /// `destroy_shader_stage` - safe right after linking.
  pub fn compile_shader_stage(&self, stage: ShaderStage, source: &str, header: bool) -> Result<u64, String> {
    let id = self.next_stage_id.get();
    self.rpc(|reply| RasterCmd::CompileStage { id, stage, source: source.to_string(), header, reply })??;
    self.next_stage_id.set(id + 1);
    self.stage_kinds.borrow_mut().insert(id, stage);
    self.note_instance_id_stage(id, stage, source);
    Ok(id)
  }

  // Record a vertex stage that reads `gl_InstanceID` (see
  // `instance_id_stages`).
  fn note_instance_id_stage(&self, id: u64, stage: ShaderStage, source: &str) {
    if stage == ShaderStage::Vertex && crate::gl::reads_instance_id(source) {
      self.instance_id_stages.borrow_mut().insert(id);
    }
  }

  // Record a program whose vertex stage reads `gl_InstanceID`.
  fn note_instance_id_program(&self, id: u64, vertex: u64) {
    if self.instance_id_stages.borrow().contains(&vertex) {
      self.instance_id_programs.borrow_mut().insert(id);
    }
  }

  /// The async twin of `compile_shader_stage`: the header rule is checked
  /// here, the stage id is reserved at once and returned, and the compile
  /// runs as a job (context/gpu_jobs.rs). `done` gets the id, or the sync
  /// form's compile error, at a later `deliver_gpu_jobs`; the id is a stage
  /// from then on. `landed` runs on the raster thread once the outcome is
  /// in the mailbox. A failed job leaves its id unused.
  pub fn compile_shader_stage_async(
    &self,
    stage: ShaderStage,
    source: &str,
    header: bool,
    landed: GpuJobLanded,
    done: GpuJobDone<u64>,
  ) -> Result<u64, String> {
    crate::gl::check_header(source, header).map_err(|e| format!("{} shader: {e}", stage.name()))?;
    let id = self.next_stage_id.get();
    self.next_stage_id.set(id + 1);
    self.note_instance_id_stage(id, stage, source);
    let job = self.issue_gpu_job(PendingJob::Stage { id, stage, done }, landed);
    self.send(RasterCmd::CompileStageAsync { id, stage, source: source.to_string(), header, done: job });
    Ok(id)
  }

  /// Link a compiled vertex and fragment stage into a shared program,
  /// returning its program id (a separate id space from textures, like
  /// buffers). The program backs any number of targets via
  /// `create_shader_target`, is freed with `destroy_shader_program`, and link
  /// errors surface here, synchronously. The stages remain usable for further
  /// links.
  pub fn link_shader_program(&self, vertex: u64, fragment: u64, label: Option<String>) -> Result<u64, String> {
    self.check_link_stages(vertex, fragment)?;
    let id = self.next_program_id.get();
    let (uniforms, attributes) = self.rpc(|reply| RasterCmd::LinkProgram { id, vertex, fragment, label, reply })??;
    self.next_program_id.set(id + 1);
    self.program_uniforms.borrow_mut().insert(id, Rc::new(uniforms));
    self.program_attributes.borrow_mut().insert(id, Rc::new(attributes));
    self.note_instance_id_program(id, vertex);
    Ok(id)
  }

  /// The async twin of `link_shader_program`: the stages are checked here,
  /// the program id is reserved at once and returned, and the link runs as
  /// a job (see `compile_shader_stage_async`).
  pub fn link_shader_program_async(
    &self,
    vertex: u64,
    fragment: u64,
    label: Option<String>,
    landed: GpuJobLanded,
    done: GpuJobDone<u64>,
  ) -> Result<u64, String> {
    self.check_link_stages(vertex, fragment)?;
    let id = self.next_program_id.get();
    self.next_program_id.set(id + 1);
    self.note_instance_id_program(id, vertex);
    let job = self.issue_gpu_job(PendingJob::Program { id, done }, landed);
    self.send(RasterCmd::LinkProgramAsync { id, vertex, fragment, label, done: job });
    Ok(id)
  }

  // A link's two stages, against the stage mirror: both registered, the
  // first a vertex stage, the second a fragment stage.
  fn check_link_stages(&self, vertex: u64, fragment: u64) -> Result<(), String> {
    let kinds = self.stage_kinds.borrow();
    match kinds.get(&vertex) {
      None => return Err(format!("shader {vertex} not found")),
      Some(ShaderStage::Vertex) => {}
      Some(s) => return Err(format!("shader {vertex} is a {} stage, expected vertex", s.name())),
    }
    match kinds.get(&fragment) {
      None => return Err(format!("shader {fragment} not found")),
      Some(ShaderStage::Fragment) => {}
      Some(s) => return Err(format!("shader {fragment} is a {} stage, expected fragment", s.name())),
    }
    Ok(())
  }

  /// Compile `source` under the fragment contract (`vUV`, `fragColor`,
  /// `iResolution`; the header prepended when `header`) and link it with the
  /// runtime's covering-triangle vertex stage, returning an ordinary program
  /// id: `create_render_pipeline` (attributeless), the window shader and the
  /// node shader all take it; `destroy_shader_program` frees it. `vUV` is
  /// top-left over the output at every use, the window included (the window
  /// pass sets the runtime vertex stage's hidden orientation uniform). The
  /// engine carries the JS name (compileFragmentProgram). Compile and link
  /// errors surface here, synchronously.
  pub fn compile_fragment_program(&self, source: &str, header: bool, label: Option<String>) -> Result<u64, String> {
    let id = self.next_program_id.get();
    let uniforms = self.rpc(|reply| RasterCmd::CompileFragmentProgram {
      id,
      source: source.to_string(),
      header,
      label,
      reply,
    })??;
    self.next_program_id.set(id + 1);
    self.program_uniforms.borrow_mut().insert(id, Rc::new(uniforms));
    self.program_attributes.borrow_mut().insert(id, Rc::new(AttributeTable::new()));
    Ok(id)
  }

  /// The async twin of `compile_fragment_program`: the header rule is
  /// checked here, the program id is reserved at once and returned, and the
  /// compile and link run as a job (see `compile_shader_stage_async`).
  pub fn compile_fragment_program_async(
    &self,
    source: &str,
    header: bool,
    label: Option<String>,
    landed: GpuJobLanded,
    done: GpuJobDone<u64>,
  ) -> Result<u64, String> {
    crate::gl::check_header(source, header).map_err(|e| format!("fragment shader: {e}"))?;
    let id = self.next_program_id.get();
    self.next_program_id.set(id + 1);
    let job = self.issue_gpu_job(PendingJob::Program { id, done }, landed);
    self.send(RasterCmd::CompileFragmentProgramAsync { id, source: source.to_string(), header, label, done: job });
    Ok(id)
  }

  /// The active vertex attributes (name, format) of a program from
  /// `link_shader_program`, as the compiler left them: an `in` the vertex
  /// stage never reads is not listed. A pipeline over the program must
  /// declare every one of these across its buffer layouts.
  pub fn program_attributes(&self, id: u64) -> Result<Rc<AttributeTable>, String> {
    self.program_attributes.borrow().get(&id).cloned().ok_or_else(|| format!("program {id} not found"))
  }

  /// Delete a compiled stage and retire its id. Programs linked from it are
  /// unaffected: a linked program keeps its own compiled copies. A stage
  /// still compiling is freed when its job finishes.
  pub fn destroy_shader_stage(&self, id: u64) {
    self.mark_destroyed_job(JobSpace::Stage, id);
    self.stage_kinds.borrow_mut().remove(&id);
    self.send(RasterCmd::DestroyStage { id });
  }

  /// Pair a program from `link_shader_program` with draw state, returning the
  /// pipeline id (its own id space, like programs and buffers). The pipeline
  /// is the draw-state object every target created from it shares; creating
  /// one compiles nothing. Free with `destroy_render_pipeline`.
  pub fn create_render_pipeline(&self, program: u64, desc: PipelineDesc, label: Option<String>) -> Result<u64, String> {
    self.gpu_limits().check_vertex_attribs(desc.attribute_count())?;
    validate_buffers(&desc.buffers)?;
    let uniforms = match self.program_uniforms.borrow().get(&program) {
      Some(uniforms) => uniforms.clone(),
      None => return Err(format!("program {program} not found")),
    };
    let strides = buffer_strides(&desc.buffers);
    let depth = desc.depth.is_some();
    let instance_id = self.instance_id_programs.borrow().contains(&program);
    let id = self.next_pipeline_id.get();
    self.rpc(|reply| RasterCmd::CreateRenderPipeline { id, program, desc, label, reply })??;
    self.next_pipeline_id.set(id + 1);
    self.pipeline_mirrors.borrow_mut().insert(id, PipelineMirror { uniforms, strides, depth, instance_id });
    Ok(id)
  }

  /// Drop a shared pipeline's registry entry and retire its id. Targets
  /// created from it keep rendering - they hold the pipeline until they are
  /// destroyed - so either destruction order is safe. The program it was
  /// created from is yours and unaffected.
  pub fn destroy_render_pipeline(&self, id: u64) {
    self.pipeline_mirrors.borrow_mut().remove(&id);
    self.send(RasterCmd::DestroyRenderPipeline { id });
  }

  /// Drop a shared program's registry entry and retire its id. Pipelines
  /// created from it keep rendering - they hold the program until they are
  /// destroyed - and the GL program is deleted once the last user is gone, so
  /// either destruction order is safe.
  pub fn destroy_shader_program(&self, id: u64) {
    self.mark_destroyed_job(JobSpace::Program, id);
    self.program_uniforms.borrow_mut().remove(&id);
    self.program_attributes.borrow_mut().remove(&id);
    self.send(RasterCmd::DestroyProgram { id });
  }
}
