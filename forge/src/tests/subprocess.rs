// forge::subprocess with `group`: the timeout, the exit and a dropped
// supervisor end every process the child started. And `output()` with more
// stdin and more output than a pipe holds, with and without the group: the
// stdin is written while the output is read, under the one timeout. The processes are this
// test binary run again in a helper role; what they start is held by
// `Below`, which kills it by pid and start on every outcome.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::TempDir;
use crate::process::{alive, descendants, kill, pid, sigkill};
use crate::subprocess::CommandSpec;

/// The environment variable that names a helper's role; unset, the helper
/// test does nothing (the normal test run).
const HELPER: &str = "FORGE_SUBPROCESS_HELPER";

/// The environment variable that names the file a helper writes the pid
/// and start of the sleeper it started to.
const PID_FILE: &str = "FORGE_SUBPROCESS_PID_FILE";

/// How long a helper sleeps: far past the test, which ends it first.
const HELPER_SLEEP: Duration = Duration::from_secs(60);

/// The first timeout of the timed `output()`; a run whose helper had not
/// started its sleeper by then is run again with twice the timeout, up to
/// TIMEOUT_TRIES runs, so the case waits on the helper, not on a guess.
const TIMEOUT_MS: u64 = 250;
const TIMEOUT_TRIES: u32 = 6;

/// How long a process the test ended may take to be gone, and how long an
/// `output()` that must return at the exit may take.
const ENDED_WITHIN: Duration = Duration::from_secs(10);

/// How often the test looks again.
const POLL: Duration = Duration::from_millis(10);

/// The line the leaving helper prints before it exits.
const HELLO: &str = "forge-hello";

/// How many bytes the stdin cases feed and get back: far more than a pipe
/// holds (64 KiB at most on the systems the tests run on).
const PIPE_FILL_BYTES: usize = 1024 * 1024;

/// The chunk the echoing helper copies its stdin to its stderr in.
const ECHO_CHUNK_BYTES: usize = 16 * 1024;

/// The timeout of the case whose child never reads its stdin.
const FLOOD_TIMEOUT_MS: u64 = 1000;

/// The stdin of the stdin cases: PIPE_FILL_BYTES of a pattern that shows a
/// lost or reordered chunk.
fn payload() -> Vec<u8> {
  /// The pattern's period: a prime, so no chunk size lines up with it.
  const PERIOD: usize = 251;
  (0..PIPE_FILL_BYTES).map(|i| (i % PERIOD) as u8).collect()
}

/// The processes below the test (pid, start), killed on drop if still the
/// same process.
#[derive(Default)]
struct Below(Vec<(u32, u64)>);

impl Below {
  /// Read what a helper wrote to `file`, hold it, and give it.
  fn take(&mut self, file: &Path) -> (u32, u64) {
    let entry = read_pid_file(file).expect("the helper wrote what it started");
    self.0.push(entry);
    entry
  }
}

impl Drop for Below {
  fn drop(&mut self) {
    for (pid, started) in &self.0 {
      kill(*pid, Some(*started), sigkill());
    }
  }
}

fn read_pid_file(file: &Path) -> Option<(u32, u64)> {
  let text = std::fs::read_to_string(file).ok()?;
  let (pid, started) = text.trim().split_once(' ')?;
  Some((pid.parse().ok()?, started.parse().ok()?))
}

/// Wait until a helper wrote `file`, within ENDED_WITHIN.
async fn written(file: &Path) {
  let deadline = Instant::now() + ENDED_WITHIN;
  while read_pid_file(file).is_none() && Instant::now() < deadline {
    tokio::time::sleep(POLL).await;
  }
}

/// Whether the process (pid, start) is gone within ENDED_WITHIN.
fn ends((pid, started): (u32, u64)) -> bool {
  let deadline = Instant::now() + ENDED_WITHIN;
  while alive(pid, Some(started)) {
    if Instant::now() > deadline {
      return false;
    }
    std::thread::sleep(POLL);
  }
  true
}

/// This test binary in the helper role `role`, writing to `file`.
fn spec(role: &str, file: &Path, group: bool, timeout_ms: Option<u64>) -> CommandSpec {
  CommandSpec {
    cmd: std::env::current_exe().expect("the test binary").to_string_lossy().into_owned(),
    args: ["--exact", "tests::subprocess::helper", "--test-threads=1", "--quiet"].map(String::from).to_vec(),
    cwd: None,
    env: vec![(HELPER.to_string(), role.to_string()), (PID_FILE.to_string(), file.to_string_lossy().into_owned())],
    stdin: None,
    timeout_ms,
    as_bytes: false,
    detached: false,
    group,
  }
}

fn runtime() -> tokio::runtime::Runtime {
  tokio::runtime::Builder::new_current_thread().enable_all().build().expect("test runtime")
}

/// What a helper's sleeper holds of the helper's own pipes.
#[derive(Clone, Copy, PartialEq)]
enum Holds {
  Nothing,
  Output,
  Stdin,
}

/// Start a sleeper below this helper, holding the pipes `holds` names, and
/// write its pid and start to the pid file. Never waited for here: the test
/// ends it.
#[allow(clippy::zombie_processes)]
fn start_sleeper(holds: Holds) {
  let file = PathBuf::from(std::env::var(PID_FILE).expect("a pid file"));
  let exe = std::env::current_exe().expect("the test binary");
  let mut command = std::process::Command::new(exe);
  command.args(["--exact", "tests::subprocess::helper", "--test-threads=1", "--quiet"]).env(HELPER, "sleep");
  if holds != Holds::Stdin {
    command.stdin(std::process::Stdio::null());
  }
  if holds != Holds::Output {
    command.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
  }
  let sleeper = command.spawn().expect("the sleeper starts");
  let started = descendants(pid(), None)
    .into_iter()
    .find(|entry| entry.pid == sleeper.id())
    .expect("the sleeper is below the helper")
    .started_at;
  // Written whole, then renamed: the test never reads half of it.
  let part = file.with_extension("part");
  std::fs::write(&part, format!("{} {started}", sleeper.id())).expect("write the pid file");
  std::fs::rename(&part, &file).expect("publish the pid file");
}

#[test]
fn helper() {
  let Ok(role) = std::env::var(HELPER) else {
    return;
  };
  match role.as_str() {
    // Starts a sleeper and sleeps.
    "parent" => {
      start_sleeper(Holds::Nothing);
      std::thread::sleep(HELPER_SLEEP);
    }
    // Starts a sleeper that holds its stdout, prints and exits.
    "leave" => {
      start_sleeper(Holds::Output);
      use std::io::Write;
      let mut out = std::io::stdout().lock();
      let _ = out.write_all(format!("{HELLO}\n").as_bytes());
      let _ = out.flush();
    }
    // Copies stdin to stderr chunk by chunk as it reads: it writes before
    // it has read all of its stdin. stderr, as libtest prints to stdout.
    "echo" => {
      use std::io::{Read, Write};
      let mut input = std::io::stdin().lock();
      let mut out = std::io::stderr().lock();
      let mut chunk = vec![0u8; ECHO_CHUNK_BYTES];
      loop {
        let n = input.read(&mut chunk).expect("stdin reads");
        if n == 0 {
          break;
        }
        out.write_all(&chunk[..n]).expect("stderr takes it");
      }
    }
    // Says its pid, fills stderr, and never reads its stdin nor exits.
    "flood" => {
      use std::io::Write;
      let file = PathBuf::from(std::env::var(PID_FILE).expect("a pid file"));
      let part = file.with_extension("part");
      std::fs::write(&part, format!("{} 0", std::process::id())).expect("write the pid file");
      std::fs::rename(&part, &file).expect("publish the pid file");
      let _ = std::io::stderr().lock().write_all(&payload());
      std::thread::sleep(HELPER_SLEEP);
    }
    // Starts a sleeper that holds its stdin and exits without reading it.
    "hold-stdin" => start_sleeper(Holds::Stdin),
    "sleep" => std::thread::sleep(HELPER_SLEEP),
    // "exit": nothing.
    _ => {}
  }
}

/// A test's runtime, ended without waiting for its blocking pool. On
/// Windows a process inherits every inheritable handle of its parent, so a
/// sleeper that outlives a plain child holds the child's output pipes, and
/// tokio reads those pipes on its blocking pool: a runtime dropped the
/// plain way would wait for that read until the sleeper exits, which only
/// `Below`'s drop brings about. The read ends then.
fn on_runtime<T>(run: impl std::future::Future<Output = T>) -> T {
  let rt = runtime();
  let out = rt.block_on(run);
  rt.shutdown_background();
  out
}

/// Run the "parent" helper under a timeout until its sleeper had started
/// before the timeout (its pid file is there), with the timeout doubled on
/// each run; the error and the sleeper, held in `below`.
fn timed_out_parent(dir: &Path, group: bool, below: &mut Below) -> (String, (u32, u64)) {
  let mut timeout_ms = TIMEOUT_MS;
  for attempt in 0..TIMEOUT_TRIES {
    let file = dir.join(format!("parent-{group}-{attempt}"));
    let failed = on_runtime(spec("parent", &file, group, Some(timeout_ms)).run_output()).err();
    if read_pid_file(&file).is_some() {
      let grandchild = below.take(&file);
      return (failed.expect("it timed out"), grandchild);
    }
    timeout_ms *= 2;
  }
  panic!("the helper never started its sleeper within {TIMEOUT_TRIES} timeouts");
}

#[test]
fn a_timed_out_grouped_output_ends_the_grandchild() {
  let dir = TempDir::new("subprocess-timeout");
  let mut below = Below::default();
  let (failed, grandchild) = timed_out_parent(&dir, true, &mut below);
  assert!(failed.contains("timed out"), "{failed}");
  assert!(ends(grandchild), "the group was killed at the timeout");

  // Without the group the grandchild outlives the timeout: what the group
  // is for.
  let (failed, grandchild) = timed_out_parent(&dir, false, &mut below);
  assert!(failed.contains("timed out"), "{failed}");
  assert!(alive(grandchild.0, Some(grandchild.1)), "only the child was killed");
}

#[test]
fn a_grouped_output_returns_at_the_exit_and_ends_what_was_left() {
  let dir = TempDir::new("subprocess-leftover");
  let mut below = Below::default();
  let file = dir.join("leave");
  let start = Instant::now();
  let output = runtime()
    .block_on(async { tokio::time::timeout(ENDED_WITHIN, spec("leave", &file, true, None).run_output()).await })
    .expect("it returned although a grandchild holds its stdout")
    .expect("it ran");
  assert!(start.elapsed() < HELPER_SLEEP);
  let grandchild = below.take(&file);
  assert_eq!(output.code, Some(0));
  assert_eq!(output.leftover, Some(true), "the grandchild was left");
  assert!(String::from_utf8_lossy(&output.stdout).contains(HELLO), "what the child printed is kept");
  assert!(ends(grandchild), "the exit ended it");

  let none = runtime().block_on(spec("exit", &dir.join("exit"), true, None).run_output()).expect("it ran");
  assert_eq!(none.leftover, Some(false), "nothing was left");
  let plain = runtime().block_on(spec("exit", &dir.join("plain"), false, None).run_output()).expect("it ran");
  assert_eq!(plain.leftover, None, "no group, no answer");
}

#[test]
fn a_dropped_supervisor_ends_the_group() {
  let dir = TempDir::new("subprocess-drop");
  let mut below = Below::default();
  let file = dir.join("parent");
  let child = runtime().block_on(async {
    let spawned = spec("parent", &file, true, None).spawn().expect("it spawns");
    assert_eq!(spawned.child.group_kind(), Some(ore::child::GROUP_KIND));
    let child = spawned.child.pid().expect("a pid");
    let started = descendants(pid(), None).into_iter().find(|entry| entry.pid == child).expect("the child").started_at;
    written(&file).await;
    drop(spawned);
    (child, started)
  });
  below.0.push(child);
  let grandchild = below.take(&file);
  assert!(ends(child), "the child was ended");
  assert!(ends(grandchild), "the grandchild was ended");
}

#[test]
fn a_grouped_kill_ends_the_grandchild_and_its_status_has_no_leftover() {
  let dir = TempDir::new("subprocess-kill");
  let mut below = Below::default();
  let file = dir.join("parent");
  let status = runtime().block_on(async {
    let spawned = spec("parent", &file, true, None).spawn().expect("it spawns");
    let child = spawned.child.clone();
    let (_, status) = tokio::join!(spawned.supervisor.run(), async {
      written(&file).await;
      child.kill();
      child.status().await
    });
    status
  });
  let grandchild = below.take(&file);
  assert!(ends(grandchild), "the kill ended the group");
  assert_eq!(status.leftover, None, "after a kill what was left says nothing");
  if cfg!(unix) {
    assert_eq!(status.signal.as_deref(), Some("SIGKILL"), "killed");
  }

  let plain = runtime().block_on(async {
    let spawned = spec("exit", &dir.join("plain"), false, None).spawn().expect("it spawns");
    assert_eq!(spawned.child.group_kind(), None);
    let child = spawned.child.clone();
    let (_, status) = tokio::join!(spawned.supervisor.run(), child.status());
    status
  });
  assert_eq!(plain.leftover, None);
}

/// The process a helper named in `file` (its own pid), with its start, once
/// it is below this process.
async fn named_below(file: &Path) -> (u32, u64) {
  written(file).await;
  let (pid_named, _) = read_pid_file(file).expect("the helper wrote its pid");
  let started =
    descendants(pid(), None).into_iter().find(|entry| entry.pid == pid_named).expect("the helper is below").started_at;
  (pid_named, started)
}

#[test]
fn an_output_fed_and_echoing_more_than_a_pipe_holds_completes() {
  let dir = TempDir::new("subprocess-echo");
  for group in [false, true] {
    let mut spec = spec("echo", &dir.join("echo"), group, None);
    spec.stdin = Some(payload());
    spec.as_bytes = true;
    let output = runtime()
      .block_on(async { tokio::time::timeout(ENDED_WITHIN, spec.run_output()).await })
      .unwrap_or_else(|_| panic!("group {group}: the write and the read do not hold each other"))
      .expect("it ran");
    assert_eq!(output.code, Some(0), "group {group}");
    assert!(output.stderr == payload(), "group {group}: all {} bytes back, in order", PIPE_FILL_BYTES);
  }
}

#[test]
fn an_output_whose_child_never_reads_its_stdin_ends_at_its_timeout() {
  let dir = TempDir::new("subprocess-flood");
  let mut below = Below::default();
  for group in [false, true] {
    let file = dir.join(format!("flood-{group}"));
    let mut spec = spec("flood", &file, group, Some(FLOOD_TIMEOUT_MS));
    spec.stdin = Some(payload());
    let start = Instant::now();
    let (result, child) = runtime()
      .block_on(async {
        tokio::time::timeout(ENDED_WITHIN, async { tokio::join!(spec.run_output(), named_below(&file)) }).await
      })
      .unwrap_or_else(|_| panic!("group {group}: the timeout covers the stdin write"));
    below.0.push(child);
    let failed = result.err().expect("it timed out");
    assert!(failed.contains(&format!("command timed out after {FLOOD_TIMEOUT_MS}ms")), "group {group}: {failed}");
    assert!(start.elapsed() < ENDED_WITHIN, "group {group}");
    assert!(ends(child), "group {group}: the child was killed");
  }
}

// A grouped child that exits while a process it started still holds its
// stdin: the run ends at the exit, the group with it, though most of the
// stdin was never taken. A plain child's run waits for the write, as it
// always has, until its timeout.
#[test]
fn an_output_whose_child_exits_while_its_stdin_is_held_returns_at_the_exit_when_grouped() {
  let dir = TempDir::new("subprocess-stdin-holder");
  let mut below = Below::default();
  let file = dir.join("grouped");
  let mut grouped = spec("hold-stdin", &file, true, None);
  grouped.stdin = Some(payload());
  let output = runtime()
    .block_on(async { tokio::time::timeout(ENDED_WITHIN, grouped.run_output()).await })
    .expect("it returned at the exit, the stdin write pending")
    .expect("it ran");
  let holder = below.take(&file);
  assert_eq!(output.code, Some(0));
  assert_eq!(output.leftover, Some(true), "the holder was left");
  assert!(ends(holder), "the exit ended it");

  let file = dir.join("plain");
  let mut plain = spec("hold-stdin", &file, false, Some(FLOOD_TIMEOUT_MS));
  plain.stdin = Some(payload());
  // The holder lives on with the pipes: `on_runtime` does not wait for
  // their reads (Windows).
  let failed = on_runtime(async { tokio::time::timeout(ENDED_WITHIN, plain.run_output()).await })
    .expect("the timeout covers the write")
    .err()
    .expect("the write waits for the holder");
  let holder = below.take(&file);
  assert!(failed.contains(&format!("command timed out after {FLOOD_TIMEOUT_MS}ms")), "{failed}");
  assert!(alive(holder.0, Some(holder.1)), "a plain child's holder is not the run's to end");
}

#[test]
fn a_spec_both_detached_and_grouped_is_refused_by_forge() {
  let dir = TempDir::new("subprocess-detached-group");
  let mut both = spec("exit", &dir.join("both"), true, None);
  both.detached = true;
  assert_eq!(both.check(), Err(crate::subprocess::DETACHED_GROUP));
  assert_eq!(runtime().block_on(both.run_output()).err().as_deref(), Some(crate::subprocess::DETACHED_GROUP));
  assert_eq!(runtime().block_on(async { both.spawn().err() }).as_deref(), Some(crate::subprocess::DETACHED_GROUP));
}

// A grouped child that exits without reading its stdin: the exit is the
// result, every time, whatever the kernel's order of the broken pipe and
// the exit. A plain child's broken pipe is the error, as it always was.
#[test]
fn a_grouped_output_whose_child_takes_no_stdin_returns_at_the_exit_every_time() {
  /// Runs of each kind: enough for both orders to come up were they open.
  const RUNS: usize = 20;
  let dir = TempDir::new("subprocess-no-stdin");
  for group in [true, false] {
    for run in 0..RUNS {
      let mut spec = spec("exit", &dir.join(format!("{group}-{run}")), group, None);
      spec.stdin = Some(payload());
      let result = on_runtime(spec.run_output());
      if group {
        let output = result.unwrap_or_else(|e| panic!("run {run}: {e}"));
        assert_eq!((output.code, output.leftover), (Some(0), Some(false)), "run {run}");
      } else {
        let failed = result.err().unwrap_or_else(|| panic!("run {run}: a plain child's broken pipe is the error"));
        assert!(failed.starts_with("failed to write stdin to "), "run {run}: {failed}");
      }
    }
  }
}

#[test]
fn a_detached_spec_with_stdin_is_refused_by_forge() {
  let dir = TempDir::new("subprocess-detached-stdin");
  let mut both = spec("exit", &dir.join("both"), false, None);
  both.detached = true;
  both.stdin = Some(b"x".to_vec());
  assert_eq!(both.check(), Err(crate::subprocess::DETACHED_STDIN));
  assert_eq!(on_runtime(async { both.spawn().err() }).as_deref(), Some(crate::subprocess::DETACHED_STDIN));
}

// A grouped child's lifeline guard is below this process and marked; the
// child is not (Unix; Windows has no guard).
#[test]
fn descendants_mark_the_lifeline_guard() {
  let dir = TempDir::new("subprocess-guard-mark");
  let marked = on_runtime(async {
    let spawned = spec("sleep", &dir.join("sleep"), true, None).spawn().expect("it spawns");
    let child = spawned.child.pid().expect("a pid");
    let mine = descendants(pid(), None);
    drop(spawned);
    let guards: Vec<u32> = mine.iter().filter(|entry| entry.guard).map(|entry| entry.pid).collect();
    let child_marked = mine.iter().find(|entry| entry.pid == child).map(|entry| entry.guard);
    (guards, child_marked)
  });
  assert_eq!(marked.1, Some(false), "the child is no guard");
  // Other tests run grouped children beside this one: their guards are
  // below this process too.
  assert_eq!(!marked.0.is_empty(), cfg!(unix), "{:?}", marked.0);
}

// A write to the stdin of a child that has closed it (it exited) fails at
// that write, not at a later one: on Windows tokio's pipe wrapper buffers a
// write and answers Ok at once, so the error comes only at the flush the
// write makes.
#[test]
fn a_stdin_write_to_a_child_that_closed_it_fails_at_that_write() {
  let dir = TempDir::new("subprocess-write-closed");
  let spec = spec("exit", &dir.join("exit"), false, None);
  let written = on_runtime(async {
    let spawned = spec.spawn().expect("it spawns");
    let child = spawned.child.clone();
    let (_, written) = tokio::join!(spawned.supervisor.run(), async {
      child.status().await;
      child.write_stdin(b"x".to_vec()).await
    });
    written
  });
  let failed = written.expect_err("the write to a closed stdin fails");
  assert!(failed.starts_with("write stdin: "), "{failed}");
}
