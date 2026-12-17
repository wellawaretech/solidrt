//! The raster half of the async GPU jobs
//! (okf/backlog/gpu-async-compile-readback.md): a job's command issues its
//! GL work and parks the job here, or finishes it at once; the loop polls
//! the parked jobs at frame start and on its bounded wait between commands
//! (`RasterState::poll_gpu_jobs`), and a finished job registers its result
//! under its reserved id and completes into the mailbox
//! (`gpu::jobs::JobSender`).
//!
//! Where a compile is parked: with GL_KHR_parallel_shader_compile
//! (`GpuLimits::parallel_shader_compile`) the driver compiles off this
//! thread and the completion status is polled without waiting; without it
//! the compile is finished at its command, which blocks this thread as the
//! sync form does but frees the UI thread. The test seam
//! (`GpuJobMode`) forces either path, or holds every job parked.
//!
//! A readback is parked on every driver (a pixel-pack buffer behind a
//! fence is core GLES 3.0) except where pack buffers read back wrong
//! (`gl::pack_readback_works`), where it reads inline at its command.
//!
//! A destroy of a reserved id whose job is still parked (commands are
//! ordered, so it can only follow the job's own command) marks the job: it
//! frees its result on completion instead of registering it.

use std::collections::HashMap;

use std::sync::atomic::Ordering;

use crate::gl::{self, PackPool, PendingProgram, PendingRead, PendingStage, ShaderProgram};
use crate::gpu::jobs::{GpuJobMode, JobOutput, JobResult, JobSender, JobSpace};
use crate::gpu::{BoundTexture, ShaderStage};
use crate::renderer::prelude::*;
use crate::renderer::{ISize, PendingPaintShader, Texture};

use super::targets::FusedTarget;
use super::{resolve_entry_buffers, RasterState};

/// A readback pending at a context loss, or cut by a GPU reset: the
/// texture's pixels are gone.
const READ_LOST: &str = "GPU context lost before the readback finished";

/// The parked jobs, the seam's mode, and the readbacks' pack buffers.
pub(crate) struct GpuJobs {
  parked: Vec<ParkedJob>,
  pub(super) mode: GpuJobMode,
  pack_pool: PackPool,
  // Whether pack buffers read back correctly here (`gl::pack_readback_works`).
  pack_readback: bool,
}

/// One parked job: its completion side, its GL work in flight, and whether
/// its reserved id was destroyed meanwhile.
struct ParkedJob {
  done: JobSender,
  work: ParkedWork,
  destroyed: bool,
}

/// A job's GL work in flight, with what its finish registers.
enum ParkedWork {
  /// A stage compile, registered as stage `id`.
  Stage { id: u64, pending: PendingStage },
  /// A program link (from stages or from a fragment body), registered as
  /// program `id`.
  Program { id: u64, label: Option<String>, pending: PendingProgram },
  /// A texture read, registering nothing. The handle keeps the texture's
  /// name alive while the read is in flight.
  Read { texture: Texture, pending: PendingRead },
  /// A fused create's program, its target half built and registered as
  /// texture `id` at the finish, its bindings checked against the shapes
  /// its command found.
  Target { id: u64, target: Box<FusedTarget>, shapes: HashMap<u64, BoundTexture>, pending: PendingProgram },
  /// A paint shader's link on the renderer, registered as paint shader `id`
  /// with its source and label (what a recovery links again from).
  PaintShader { id: u64, source: String, label: Option<String>, pending: PendingPaintShader },
}

impl ParkedWork {
  /// The id space and the reserved id the job's result lands under; None
  /// for a readback, which reserves nothing.
  fn reserved(&self) -> Option<(JobSpace, u64)> {
    match self {
      ParkedWork::Stage { id, .. } => Some((JobSpace::Stage, *id)),
      ParkedWork::Program { id, .. } => Some((JobSpace::Program, *id)),
      ParkedWork::Read { .. } => None,
      ParkedWork::Target { id, .. } => Some((JobSpace::Texture, *id)),
      ParkedWork::PaintShader { id, .. } => Some((JobSpace::PaintShader, *id)),
    }
  }
}

impl GpuJobs {
  pub(super) fn new(pack_readback: bool) -> Self {
    GpuJobs { parked: Vec::new(), mode: GpuJobMode::default(), pack_pool: PackPool::new(), pack_readback }
  }

  /// Whether the loop should poll: a job is parked and the seam does not
  /// hold them.
  pub(super) fn pollable(&self) -> bool {
    !self.parked.is_empty() && self.mode != GpuJobMode::Held
  }

  /// Mark the parked job whose result lands as (`space`, `id`): it frees
  /// the result instead of registering it. False when no such job waits.
  pub(super) fn mark(&mut self, space: JobSpace, id: u64) -> bool {
    match self.parked.iter_mut().find(|job| job.work.reserved() == Some((space, id))) {
      Some(job) => {
        job.destroyed = true;
        true
      }
      None => false,
    }
  }
}

impl RasterState {
  /// `RasterCmd::CompileStageAsync`: issue the compile and run the job.
  pub(super) fn compile_stage_async(
    &mut self,
    id: u64,
    stage: ShaderStage,
    source: &str,
    header: bool,
    done: JobSender,
  ) {
    match gl::begin_compile_stage(&self.gl, stage, source, header) {
      Ok(pending) => self.run_job(done, ParkedWork::Stage { id, pending }),
      Err(e) => done.complete(Err(e)),
    }
  }

  /// `RasterCmd::LinkProgramAsync`: issue the link of two registered stages
  /// and run the job.
  pub(super) fn link_program_async(
    &mut self,
    id: u64,
    vertex: u64,
    fragment: u64,
    label: Option<String>,
    done: JobSender,
  ) {
    match self.begin_link_program(vertex, fragment) {
      Ok(pending) => self.run_job(done, ParkedWork::Program { id, label, pending }),
      Err(e) => done.complete(Err(e)),
    }
  }

  /// `RasterCmd::CompileFragmentProgramAsync`: issue the fragment body's
  /// compile with the runtime vertex stage and the link, and run the job.
  pub(super) fn compile_fragment_program_async(
    &mut self,
    id: u64,
    source: &str,
    header: bool,
    label: Option<String>,
    done: JobSender,
  ) {
    match ShaderProgram::begin_fragment(&self.gl, source, header) {
      Ok(pending) => self.run_job(done, ParkedWork::Program { id, label, pending }),
      Err(e) => done.complete(Err(e)),
    }
  }

  /// `RasterCmd::CreateShaderTextureAsync`: the shapes the bindings name
  /// read now, the compile and link issued, the target half left for the
  /// finish (`finish_fused`).
  pub(super) fn create_shader_texture_async(
    &mut self,
    id: u64,
    source: &str,
    header: bool,
    target: FusedTarget,
    done: JobSender,
  ) {
    let shapes = self.binding_shapes(target.bindings());
    match ShaderProgram::begin_fragment(&self.gl, source, header) {
      Ok(pending) => self.run_job(done, ParkedWork::Target { id, target: Box::new(target), shapes, pending }),
      Err(e) => done.complete(Err(e)),
    }
  }

  /// `RasterCmd::CreatePipelineTextureAsync`: the buffers resolved and the
  /// shapes read now, as the sync create does at its command, the compile
  /// and link issued, the target half left for the finish.
  pub(super) fn create_pipeline_texture_async(&mut self, id: u64, spec: crate::gpu::PipelineSpec, done: JobSender) {
    let buffers = match resolve_entry_buffers(&self.buffers, spec.entry.buffer_ids()) {
      Ok(buffers) => buffers,
      Err(e) => return done.complete(Err(e)),
    };
    let shapes = self.binding_shapes(&spec.entry.textures);
    match ShaderProgram::begin_pipeline(&self.gl, &spec.vertex_src, &spec.fragment_src, spec.header) {
      Ok(pending) => self.run_job(
        done,
        ParkedWork::Target {
          id,
          target: Box::new(FusedTarget::Pipeline { spec: Box::new(spec), buffers }),
          shapes,
          pending,
        },
      ),
      Err(e) => done.complete(Err(e)),
    }
  }

  /// `RasterCmd::CreatePaintShaderAsync`: the renderer's compiles and link
  /// issued, the job run like a compile.
  pub(super) fn create_paint_shader_async(&mut self, id: u64, source: String, label: Option<String>, done: JobSender) {
    match self.renderer.begin_paint_shader(&source) {
      Ok(pending) => self.run_job(done, ParkedWork::PaintShader { id, source, label, pending }),
      Err(e) => done.complete(Err(e)),
    }
  }

  /// `RasterCmd::ReadTextureAsync`: first what the sync read does first (an
  /// unshown video output's parked frame uploaded, the pending renders
  /// flushed), then the read issued as of now and parked; inline under the
  /// Inline seam and where pack buffers read back wrong.
  pub(super) fn read_texture_async(&mut self, texture: Texture, width: u32, height: u32, done: JobSender) {
    if let Some(id) = self.yuv_output_of(&texture) {
      self.latch_held_video(id);
    }
    self.flush_dirty();
    let size = ISize::new(width as i64, height as i64);
    if self.jobs.mode == GpuJobMode::Inline || !self.jobs.pack_readback {
      done.complete(gl::read_texture_pixels(&self.gl, &texture, size).map(JobOutput::Pixels));
      return;
    }
    match gl::begin_read_texture(&self.gl, &mut self.jobs.pack_pool, &texture, size) {
      Ok(pending) => self.park(ParkedJob { done, work: ParkedWork::Read { texture, pending }, destroyed: false }),
      Err(e) => done.complete(Err(e)),
    }
  }

  /// A compile job whose GL work is issued: finished now where its command
  /// finishes it (`finishes_at_command`), parked otherwise.
  fn run_job(&mut self, done: JobSender, work: ParkedWork) {
    let job = ParkedJob { done, work, destroyed: false };
    if self.finishes_at_command() {
      self.finish_job(job);
    } else {
      self.park(job);
    }
  }

  /// Park a job to be polled, counted (`RasterStats::gpu_jobs_parked`).
  fn park(&mut self, job: ParkedJob) {
    self.stats.gpu_jobs_parked.fetch_add(1, Ordering::Relaxed);
    self.jobs.parked.push(job);
  }

  /// A job whose reserved id was destroyed freed its result, counted
  /// (`RasterStats::gpu_jobs_freed`).
  fn note_freed(&self) {
    self.stats.gpu_jobs_freed.fetch_add(1, Ordering::Relaxed);
  }

  /// Whether a compile job finishes at its own command: under the Inline
  /// seam, and in Auto where the driver does not compile in parallel.
  fn finishes_at_command(&self) -> bool {
    match self.jobs.mode {
      GpuJobMode::Inline => true,
      GpuJobMode::Held => false,
      GpuJobMode::Auto => !self.limits.parallel_shader_compile,
    }
  }

  /// Whether a parked job can finish without waiting: a readback's fence,
  /// a compile's completion status where the driver compiles in parallel.
  /// Elsewhere (a compile parked by the Held seam and released) the finish
  /// blocks, as at a command.
  fn job_ready(&self, work: &ParkedWork) -> bool {
    match self.jobs.mode {
      GpuJobMode::Held => false,
      GpuJobMode::Inline => true,
      GpuJobMode::Auto => match work {
        ParkedWork::Read { pending, .. } => gl::read_ready(&self.gl, pending),
        _ if !self.limits.parallel_shader_compile => true,
        ParkedWork::Stage { pending, .. } => gl::stage_ready(&self.gl, pending),
        ParkedWork::Program { pending, .. } | ParkedWork::Target { pending, .. } => {
          ShaderProgram::ready(&self.gl, pending)
        }
        ParkedWork::PaintShader { pending, .. } => self.renderer.paint_shader_ready(pending),
      },
    }
  }

  /// Finish every parked job that is done. Called at frame start and on the
  /// loop's bounded wait between commands, both only while the GPU gate
  /// allows GL; a job parked across a pause is polled again after it.
  pub(super) fn poll_gpu_jobs(&mut self) {
    if !self.jobs.pollable() {
      return;
    }
    for job in std::mem::take(&mut self.jobs.parked) {
      if self.job_ready(&job.work) {
        self.finish_job(job);
      } else {
        self.jobs.parked.push(job);
      }
    }
  }

  /// Read a job's outcome, register its result under its reserved id (or
  /// free it, when the id was destroyed meanwhile) and complete it.
  fn finish_job(&mut self, job: ParkedJob) {
    let ParkedJob { done, work, destroyed } = job;
    let result: JobResult = match work {
      ParkedWork::Stage { id, pending } => gl::finish_compile_stage(&self.gl, pending).and_then(|stage| {
        if destroyed {
          gl::delete_stage(&self.gl, stage.shader);
          self.note_freed();
          Err(JobSpace::Stage.destroyed(id))
        } else {
          self.stages.insert(id, stage);
          Ok(JobOutput::Stage)
        }
      }),
      ParkedWork::Program { id, label, pending } => {
        if destroyed {
          ShaderProgram::finish(&self.gl, pending).and_then(|program| {
            program.delete(&self.gl);
            self.note_freed();
            Err(JobSpace::Program.destroyed(id))
          })
        } else {
          self.finish_program(id, label, pending).map(|(uniforms, attributes)| JobOutput::Program(uniforms, attributes))
        }
      }
      // A texture's destroy is not a raster command (the UI side marks the
      // job and destroys the result once delivered), so a target is always
      // registered here.
      ParkedWork::Target { id, target, shapes, pending } => ShaderProgram::finish(&self.gl, pending)
        .and_then(|program| self.finish_fused(id, program, *target, &shapes))
        .map(|(texture, uniforms)| JobOutput::Target(texture, uniforms)),
      ParkedWork::PaintShader { id, source, label, pending } => {
        self.renderer.finish_paint_shader(pending).and_then(|handle| {
          if destroyed {
            // The record's removal is the raster side's whole share: the
            // program goes with this, the last handle.
            drop(handle);
            self.note_freed();
            Err(JobSpace::PaintShader.destroyed(id))
          } else {
            let (handle, uniforms) = self.register_paint_shader(id, source, label, handle);
            Ok(JobOutput::PaintShader(handle, uniforms))
          }
        })
      }
      ParkedWork::Read { texture, pending } => {
        let pixels = gl::finish_read(&self.gl, &mut self.jobs.pack_pool, pending);
        drop(texture);
        // A read cut by a GPU reset completes without error on some
        // drivers and delivers unwritten memory (gpu-driver-faults.md,
        // chromium 503): the reset status decides, not the read. The status
        // is latched for the next frame's guard (`frame_reset_status`): the
        // driver may not report it again.
        let status = self.robustness.reset_status();
        if status.is_reset() {
          self.pending_reset = Some(status);
          Err(READ_LOST.to_string())
        } else {
          pixels.map(JobOutput::Pixels)
        }
      }
    };
    done.complete(result);
  }

  /// The parked jobs of a lost context, issued again on this one from
  /// their sources (okf/done/gpu-context-loss.md); a job whose id was
  /// destroyed meanwhile completes as destroyed, with nothing to free, and
  /// a readback fails (the old pack buffers go with the old context).
  pub(super) fn reissue_gpu_jobs(&mut self, jobs: GpuJobs) {
    self.jobs.mode = jobs.mode;
    for ParkedJob { done, work, destroyed } in jobs.parked {
      if let (true, Some((space, id))) = (destroyed, work.reserved()) {
        done.complete(Err(space.destroyed(id)));
        continue;
      }
      let restarted = match work {
        ParkedWork::Stage { id, pending } => pending.restart(&self.gl).map(|pending| ParkedWork::Stage { id, pending }),
        ParkedWork::Program { id, label, pending } => {
          pending.restart(&self.gl).map(|pending| ParkedWork::Program { id, label, pending })
        }
        // The texture's pixels died with the context.
        ParkedWork::Read { .. } => Err(READ_LOST.to_string()),
        ParkedWork::PaintShader { id, source, label, .. } => self
          .renderer
          .begin_paint_shader(&source)
          .map(|pending| ParkedWork::PaintShader { id, source, label, pending }),
        // The buffers a pipeline texture resolved at its command belong to
        // the dead context: resolved again from the rebuilt registry.
        ParkedWork::Target { id, target, shapes, pending } => {
          let target = match *target {
            FusedTarget::Pipeline { spec, .. } => resolve_entry_buffers(&self.buffers, spec.entry.buffer_ids())
              .map(|buffers| Box::new(FusedTarget::Pipeline { spec, buffers })),
            fragment => Ok(Box::new(fragment)),
          };
          target.and_then(|target| {
            pending.restart(&self.gl).map(|pending| ParkedWork::Target { id, target, shapes, pending })
          })
        }
      };
      match restarted {
        Ok(work) => self.run_job(done, work),
        Err(e) => done.complete(Err(e)),
      }
    }
  }
}
