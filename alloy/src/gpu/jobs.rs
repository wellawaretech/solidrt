//! The async GPU jobs' shared half (okf/backlog/gpu-async-compile-readback.md):
//! what crosses between the UI thread's job table (`context/gpu_jobs.rs`)
//! and the raster thread's (`raster/jobs.rs`). A job's command carries a
//! `JobSender`; the raster thread completes it into the `GpuJobMailbox`,
//! which latches the frame request and wakes the loop, and the UI thread
//! takes the results at the start of a later frame
//! (`Context::deliver_gpu_jobs`). No GL here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::{AttributeTable, UniformTable};
use crate::renderer::{PaintShader, Texture};

/// A job's UI-thread callback: called once, at delivery, with the job's
/// outcome. Runs on the UI thread, out of any GPU call.
pub type GpuJobDone<T> = Box<dyn FnOnce(Result<T, String>)>;

/// What the raster thread calls once a job's result is in the mailbox and
/// its frame is requested (an embedder's engine hold is dropped here: the
/// hold ends when the work did, not when its result is delivered).
pub type GpuJobLanded = Box<dyn FnOnce() + Send>;

/// The test seam over the job table (`Context::test_gpu_job_mode`). `Auto`
/// parks a compile where the driver compiles in parallel
/// (`GpuLimits::parallel_shader_compile`) and finishes it at its command
/// elsewhere, and parks every readback; `Inline` finishes every job at its
/// command, the path a driver without the extension takes; `Held` parks
/// every job and polls none until the mode changes again, so a destroy
/// while a job is parked is deterministic on any driver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GpuJobMode {
  #[default]
  Auto,
  Inline,
  Held,
}

/// The id space a job's result is registered in: what a destroy of a
/// reserved id marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JobSpace {
  Stage,
  Program,
  Texture,
  PaintShader,
}

impl JobSpace {
  /// The outcome of a job whose reserved id was destroyed before the job
  /// finished: its result is freed, never registered.
  pub(crate) fn destroyed(self, id: u64) -> String {
    let what = match self {
      JobSpace::Stage => "shader",
      JobSpace::Program => "program",
      JobSpace::Texture => "texture",
      JobSpace::PaintShader => "paint shader",
    };
    format!("{what} {id} was destroyed before its compile finished")
  }
}

/// A completed job's result, as the raster thread registered it.
pub(crate) enum JobOutput {
  /// A compiled stage, registered under its reserved id.
  Stage,
  /// A linked program: its uniform and attribute tables, for the UI-side
  /// mirrors.
  Program(UniformTable, AttributeTable),
  /// A read texture's RGBA8 pixels, rows in memory order.
  Pixels(Vec<u8>),
  /// A fused create's target: the adopted handle and the program's
  /// uniform table.
  Target(Texture, UniformTable),
  /// A linked paint shader: the renderer's handle and its uniform table.
  PaintShader(PaintShader, UniformTable),
}

pub(crate) type JobResult = Result<JobOutput, String>;

/// The message a job gets when its raster thread is gone (the sync forms'
/// RPC error).
const RASTER_GONE: &str = "raster thread exited";

/// Where completed jobs wait for the UI thread: the results in completion
/// order, the frame-request latch a completion sets (installed by the
/// embedder, `Context::set_frame_request_latch`), and the main loop's wake
/// (None headless, where the host steps every frame).
pub(crate) struct GpuJobMailbox {
  ready: Mutex<Vec<(u64, JobResult)>>,
  latch: Mutex<Option<Arc<AtomicBool>>>,
  wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl GpuJobMailbox {
  pub(crate) fn new(wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
    GpuJobMailbox { ready: Mutex::new(Vec::new()), latch: Mutex::new(None), wake }
  }

  pub(crate) fn set_latch(&self, latch: Arc<AtomicBool>) {
    *self.latch.lock().unwrap_or_else(|e| e.into_inner()) = Some(latch);
  }

  /// Every result waiting, in completion order, leaving none.
  pub(crate) fn take(&self) -> Vec<(u64, JobResult)> {
    std::mem::take(&mut *self.ready.lock().unwrap_or_else(|e| e.into_inner()))
  }

  pub(crate) fn is_empty(&self) -> bool {
    self.ready.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
  }

  // A poisoned lock still guards a whole vector (a panic cannot leave it
  // half pushed), so it is taken over rather than refused.
  fn push(&self, job: u64, result: JobResult) {
    self.ready.lock().unwrap_or_else(|e| e.into_inner()).push((job, result));
    if let Some(latch) = self.latch.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
      latch.store(true, Ordering::Relaxed);
    }
    if let Some(wake) = &self.wake {
      wake();
    }
  }
}

/// One job's completion side, carried by its command to the raster thread
/// (or parked there with the job). `complete` puts the result in the
/// mailbox, which requests the frame that delivers it, and then calls the
/// job's `landed`, in that order: whoever `landed` releases finds the frame
/// demanded. A sender dropped without completing (a command the raster
/// thread never ran) completes with the raster thread's exit, so no
/// requester waits on a job that will not run.
pub(crate) struct JobSender {
  job: u64,
  mailbox: Arc<GpuJobMailbox>,
  landed: Option<GpuJobLanded>,
  sent: bool,
}

impl JobSender {
  pub(crate) fn new(job: u64, mailbox: Arc<GpuJobMailbox>, landed: GpuJobLanded) -> Self {
    JobSender { job, mailbox, landed: Some(landed), sent: false }
  }

  pub(crate) fn complete(mut self, result: JobResult) {
    self.send(result);
  }

  fn send(&mut self, result: JobResult) {
    self.sent = true;
    self.mailbox.push(self.job, result);
    if let Some(landed) = self.landed.take() {
      landed();
    }
  }
}

impl Drop for JobSender {
  fn drop(&mut self) {
    if !self.sent {
      self.send(Err(RASTER_GONE.to_string()));
    }
  }
}
