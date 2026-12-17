// The async jobs' completion side (gpu/jobs.rs): a completed job's result
// is in the mailbox and its frame requested before its `landed` runs, so
// whoever `landed` releases (an engine hold) finds the frame demanded; a
// sender dropped unsent completes with the raster thread's exit. No GL.
// The jobs themselves run on the real GL path in tests/gpu_async_jobs.rs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::gpu::jobs::{GpuJobMailbox, JobOutput, JobSender};

// The job numbers the tests issue under.
const FIRST_JOB: u64 = 1;
const SECOND_JOB: u64 = 2;

fn mailbox(events: &Arc<Mutex<Vec<&'static str>>>) -> Arc<GpuJobMailbox> {
  let woken = events.clone();
  Arc::new(GpuJobMailbox::new(Some(Arc::new(move || woken.lock().expect("events lock").push("wake")))))
}

#[test]
fn a_job_lands_after_its_result_and_its_frame_request() {
  let events = Arc::new(Mutex::new(Vec::new()));
  let mailbox = mailbox(&events);
  let latch = Arc::new(AtomicBool::new(false));
  mailbox.set_latch(latch.clone());
  let (seen, box_seen, latch_seen) = (events.clone(), mailbox.clone(), latch.clone());
  let sender = JobSender::new(
    FIRST_JOB,
    mailbox.clone(),
    Box::new(move || {
      assert!(!box_seen.is_empty(), "the result is in the mailbox before landed");
      assert!(latch_seen.load(Ordering::Relaxed), "the frame is requested before landed");
      seen.lock().expect("events lock").push("landed");
    }),
  );
  sender.complete(Ok(JobOutput::Stage));
  assert_eq!(*events.lock().expect("events lock"), vec!["wake", "landed"]);
  let ready = mailbox.take();
  assert_eq!(ready.len(), 1);
  assert_eq!(ready[0].0, FIRST_JOB);
  assert!(matches!(ready[0].1, Ok(JobOutput::Stage)));
  assert!(mailbox.is_empty(), "take leaves nothing");
}

#[test]
fn a_sender_dropped_unsent_completes_with_the_exit() {
  let events = Arc::new(Mutex::new(Vec::new()));
  let mailbox = mailbox(&events);
  let landed = Arc::new(AtomicBool::new(false));
  let flag = landed.clone();
  drop(JobSender::new(SECOND_JOB, mailbox.clone(), Box::new(move || flag.store(true, Ordering::Relaxed))));
  assert!(landed.load(Ordering::Relaxed), "landed runs for a dropped sender too");
  let ready = mailbox.take();
  assert_eq!(ready.len(), 1);
  match &ready[0].1 {
    Err(e) => assert_eq!(e, "raster thread exited"),
    Ok(_) => panic!("a dropped sender completes with an error"),
  }
}
