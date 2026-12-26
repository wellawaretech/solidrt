use std::time::Duration;

use crate::io_runtime;

/// Wide enough for a loaded machine; a runtime that does not run fails at it.
const TASK_BUDGET: Duration = Duration::from_secs(5);

// The caller here has no runtime and blocks its thread, as a host does while
// JavaScript runs: the task and its timer go on, on the runtime's own thread.
#[test]
fn a_task_runs_while_the_callers_thread_is_blocked() {
  const NAP: Duration = Duration::from_millis(5);
  let (tx, rx) = std::sync::mpsc::channel();
  io_runtime::handle().spawn(async move {
    tokio::time::sleep(NAP).await;
    let _ = tx.send(std::thread::current().name().map(str::to_string));
  });
  assert_eq!(rx.recv_timeout(TASK_BUDGET).expect("the task ran").as_deref(), Some("forge-io"));
}

#[test]
fn every_call_gives_the_same_runtime() {
  assert_eq!(io_runtime::handle().id(), io_runtime::handle().id());
}
