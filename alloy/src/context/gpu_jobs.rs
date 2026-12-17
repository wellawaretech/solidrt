//! The UI side of the async GPU jobs (okf/backlog/gpu-async-compile-readback.md):
//! the jobs issued and not yet delivered, each with what its delivery
//! registers and the caller's callback, and the delivery itself. A twin
//! (`compile_shader_stage_async`, ...) validates as its sync form does,
//! reserves its id at once, issues the job here and sends its command; the
//! raster thread completes the job into the mailbox (gpu/jobs.rs), and
//! `deliver_gpu_jobs` - called at the start of a frame by the embedder -
//! updates the mirrors and calls back.
//!
//! A destroy of a reserved id before its job is delivered marks the job
//! here: its result is freed, never registered, and its callback gets the
//! destroy as an error. Between this mark and the raster thread's own (a
//! destroy command for a parked job), a reload that destroys every id it
//! tracked leaks nothing that was still compiling.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::gpu::jobs::{GpuJobMailbox, JobOutput, JobResult, JobSender, JobSpace};
use crate::gpu::{
  BufferIds, DrawBounds, DrawRange, GpuJobDone, GpuJobLanded, GpuJobMode, SamplerState, ShaderStage, TextureEntry,
  TextureFormat,
};
use crate::raster::RasterCmd;

use super::mirror::TargetMirror;
use super::order::EntryOrder;
use super::{Context, PaintShaderEntry};

/// The message for a result whose kind does not match its job: the two
/// tables diverged, which no caller can act on.
const MISMATCH: &str = "the GPU job's result does not match its kind";

/// One job issued and not yet delivered: what its delivery registers, and
/// the caller's callback.
pub(super) enum PendingJob {
  /// A stage compile: `stage_kinds` takes it.
  Stage { id: u64, stage: ShaderStage, done: GpuJobDone<u64> },
  /// A program link or fragment program: the program mirrors take it.
  Program { id: u64, done: GpuJobDone<u64> },
  /// A texture read of `width` x `height`: registers nothing.
  Read { width: u32, height: u32, done: GpuJobDone<(u32, u32, Vec<u8>)> },
  /// A fused create's target: the texture registry and the target mirrors
  /// take it (see `FusedJob`).
  Target(Box<FusedJob>),
  /// A paint shader: the paint shader registry takes it.
  PaintShader { id: u64, done: GpuJobDone<u64> },
}

/// What a fused create's delivery registers beside its handle and uniform
/// table, as the sync create registers it after its RPC. Its bound sources
/// are in `shader_sources` from the call on.
pub(super) struct FusedJob {
  pub(super) id: u64,
  pub(super) width: u32,
  pub(super) height: u32,
  pub(super) sampler: SamplerState,
  pub(super) draw: DrawRange,
  pub(super) bounds: DrawBounds,
  pub(super) buffers: BufferIds,
  pub(super) manual: bool,
  /// A pipeline texture's instance order, begun at the call and committed
  /// (or abandoned) at the delivery; None on a shader texture.
  pub(super) order: Option<EntryOrder>,
  /// Whether the target draws from buffers (a pipeline texture), whose
  /// entry the order registry then notes.
  pub(super) pipeline: bool,
  pub(super) done: GpuJobDone<u64>,
}

impl PendingJob {
  /// The id space and the reserved id the job's result lands under; None
  /// for a readback, which reserves nothing.
  fn reserved(&self) -> Option<(JobSpace, u64)> {
    match self {
      PendingJob::Stage { id, .. } => Some((JobSpace::Stage, *id)),
      PendingJob::Program { id, .. } => Some((JobSpace::Program, *id)),
      PendingJob::Read { .. } => None,
      PendingJob::Target(job) => Some((JobSpace::Texture, job.id)),
      PendingJob::PaintShader { id, .. } => Some((JobSpace::PaintShader, *id)),
    }
  }
}

struct PendingEntry {
  job: PendingJob,
  destroyed: bool,
}

/// The UI thread's job table: the next job number, the jobs issued and not
/// yet delivered, and the mailbox the raster thread completes them into.
pub(super) struct GpuJobTable {
  next: u64,
  pending: HashMap<u64, PendingEntry>,
  pub(super) mailbox: Arc<GpuJobMailbox>,
}

impl GpuJobTable {
  pub(super) fn new(wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
    GpuJobTable { next: 1, pending: HashMap::new(), mailbox: Arc::new(GpuJobMailbox::new(wake)) }
  }

  /// Record a job and hand out its completion side, which its command
  /// carries to the raster thread.
  pub(super) fn issue(&mut self, job: PendingJob, landed: GpuJobLanded) -> JobSender {
    let number = self.next;
    self.next += 1;
    self.pending.insert(number, PendingEntry { job, destroyed: false });
    JobSender::new(number, self.mailbox.clone(), landed)
  }

  /// Mark the pending job whose result lands as (`space`, `id`): its
  /// delivery frees the result. False when no such job is pending.
  pub(super) fn mark_destroyed(&mut self, space: JobSpace, id: u64) -> bool {
    match self.pending.values_mut().find(|entry| entry.job.reserved() == Some((space, id))) {
      Some(entry) => {
        entry.destroyed = true;
        true
      }
      None => false,
    }
  }
}

impl Context {
  /// Issue a job (see `GpuJobTable::issue`).
  pub(super) fn issue_gpu_job(&self, job: PendingJob, landed: GpuJobLanded) -> JobSender {
    self.gpu_jobs.borrow_mut().issue(job, landed)
  }

  /// Mark a pending job of a destroyed reserved id (see
  /// `GpuJobTable::mark_destroyed`).
  pub(super) fn mark_destroyed_job(&self, space: JobSpace, id: u64) -> bool {
    self.gpu_jobs.borrow_mut().mark_destroyed(space, id)
  }

  /// Deliver every job the raster thread completed since the last call:
  /// update the mirrors (`stage_kinds`, `program_uniforms`,
  /// `program_attributes`, the texture registry and target mirrors, the
  /// paint shader registry) and call each job's callback (a readback's with
  /// its pixels) with its outcome,
  /// in completion order, returning how many there were. The embedder calls
  /// it at the start of a frame (a completion requested that frame); a
  /// callback runs with no borrow of the table held, so it may issue or
  /// destroy.
  pub fn deliver_gpu_jobs(&self) -> usize {
    let ready = self.gpu_jobs.borrow().mailbox.take();
    let count = ready.len();
    for (number, result) in ready {
      let entry = self.gpu_jobs.borrow_mut().pending.remove(&number);
      if let Some(entry) = entry {
        self.deliver_gpu_job(entry, result);
      }
    }
    count
  }

  fn deliver_gpu_job(&self, entry: PendingEntry, result: JobResult) {
    let PendingEntry { job, destroyed } = entry;
    match job {
      PendingJob::Stage { id, stage, done } => {
        let outcome = match result {
          _ if destroyed => Err(JobSpace::Stage.destroyed(id)),
          Ok(JobOutput::Stage) => {
            self.stage_kinds.borrow_mut().insert(id, stage);
            Ok(id)
          }
          Ok(_) => Err(MISMATCH.to_string()),
          Err(e) => Err(e),
        };
        done(outcome);
      }
      PendingJob::Program { id, done } => {
        let outcome = match result {
          _ if destroyed => Err(JobSpace::Program.destroyed(id)),
          Ok(JobOutput::Program(uniforms, attributes)) => {
            self.program_uniforms.borrow_mut().insert(id, Rc::new(uniforms));
            self.program_attributes.borrow_mut().insert(id, Rc::new(attributes));
            Ok(id)
          }
          Ok(_) => Err(MISMATCH.to_string()),
          Err(e) => Err(e),
        };
        done(outcome);
      }
      PendingJob::Read { width, height, done } => {
        let outcome = match result {
          Ok(JobOutput::Pixels(pixels)) => Ok((width, height, pixels)),
          Ok(_) => Err(MISMATCH.to_string()),
          Err(e) => Err(e),
        };
        done(outcome);
      }
      PendingJob::Target(job) => self.deliver_fused(*job, destroyed, result),
      PendingJob::PaintShader { id, done } => {
        let outcome = match result {
          _ if destroyed => Err(JobSpace::PaintShader.destroyed(id)),
          Ok(JobOutput::PaintShader(handle, uniforms)) => {
            self.paint_shaders.insert(id, PaintShaderEntry { handle, uniforms: Rc::new(uniforms) });
            Ok(id)
          }
          Ok(_) => Err(MISMATCH.to_string()),
          Err(e) => Err(e),
        };
        done(outcome);
      }
    }
  }

  // A fused create's delivery: registered as the sync create registers it,
  // or - failed, or destroyed before it arrived - its bound sources and its
  // order dropped, and a destroyed one's target destroyed on the raster
  // thread (a texture destroy is not a raster command, so the raster thread
  // registered it).
  fn deliver_fused(&self, job: FusedJob, destroyed: bool, result: JobResult) {
    let FusedJob { id, width, height, sampler, draw, bounds, buffers, manual, order, pipeline, done } = job;
    let outcome = match result {
      Ok(JobOutput::Target(handle, uniforms)) if !destroyed => {
        self.textures.insert(id, TextureEntry::d2(handle, width, height, sampler, TextureFormat::Rgba8));
        self
          .targets
          .borrow_mut()
          .insert(id, TargetMirror { uniforms: Rc::new(uniforms), draw: Some(draw), bounds, buffers, entries: None });
        if manual {
          self.manual_targets.borrow_mut().insert(id);
        }
        if let Some(mut order) = order {
          self.retire_dead_order_buffers(&mut order);
          self.commit_entry_order(id, 0, order);
        }
        if pipeline {
          self.note_entry_buffers();
        }
        done(Ok(id));
        return;
      }
      Ok(JobOutput::Target(..)) => {
        self.send(RasterCmd::DestroyTexture { id });
        Err(JobSpace::Texture.destroyed(id))
      }
      _ if destroyed => Err(JobSpace::Texture.destroyed(id)),
      Ok(_) => Err(MISMATCH.to_string()),
      Err(e) => Err(e),
    };
    self.shader_sources.borrow_mut().remove(&id);
    if let Some(order) = order {
      self.abandon_entry_order(order);
    }
    done(outcome);
  }

  /// Whether a completed job waits for delivery: what keeps a frame
  /// demanded until `deliver_gpu_jobs` runs. A job still compiling is not
  /// counted here (its embedder hold covers it), so an idle app is not kept
  /// drawing while it waits.
  pub fn gpu_jobs_ready(&self) -> bool {
    !self.gpu_jobs.borrow().mailbox.is_empty()
  }

  /// Whether any job is issued and not yet delivered.
  pub fn has_pending_gpu_jobs(&self) -> bool {
    !self.gpu_jobs.borrow().pending.is_empty()
  }

  /// The GL tests' seam onto the job table (see `GpuJobMode`): force every
  /// job to finish at its command, hold every job parked, or go back to
  /// the device's path. Ordered with the commands like every write. Not
  /// API.
  #[doc(hidden)]
  pub fn test_gpu_job_mode(&self, mode: GpuJobMode) {
    self.send(RasterCmd::SetGpuJobMode { mode });
  }

  /// The GL tests' view of which path the jobs took, raster side: how many
  /// were parked to be polled, and how many parked jobs freed their result
  /// because its reserved id was destroyed meanwhile (cumulative). Not
  /// API.
  #[doc(hidden)]
  pub fn test_gpu_job_counts(&self) -> (u64, u64) {
    (
      self.stats.gpu_jobs_parked.load(std::sync::atomic::Ordering::Relaxed),
      self.stats.gpu_jobs_freed.load(std::sync::atomic::Ordering::Relaxed),
    )
  }
}
