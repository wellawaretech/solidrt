use crate::process::crash::{describe, Access, Line};
use crate::process::{alive, exec_path, pid};

fn crash_line(status: u32, module: Option<(&str, usize)>, access: Option<(Access, usize)>) -> String {
  let mut line = Line::new();
  describe(&mut line, status, module.map(|(name, offset)| (name.chars(), offset)), access);
  String::from_utf8(line.as_bytes().to_vec()).expect("the line is ASCII")
}

#[test]
fn crash_line_names_the_fault_its_address_and_module() {
  let line = crash_line(0xC0000005, Some(("libGLESv2.dll", 0x2e2f16)), Some((Access::Read, 0x20)));
  assert_eq!(line, "[sol] Crashed: access violation (0xC0000005) reading 0x20 in libGLESv2.dll+0x2E2F16\n");
}

#[test]
fn crash_line_reads_an_unnamed_status_as_hex_with_what_it_knows() {
  assert_eq!(crash_line(0xC0000420, None, None), "[sol] Crashed: exception 0xC0000420\n");
  assert_eq!(
    crash_line(0xC0000374, Some(("solidrt-go.exe", 0x10)), None),
    "[sol] Crashed: heap corruption (0xC0000374) in solidrt-go.exe+0x10\n"
  );
}

#[test]
fn crash_line_cuts_at_its_buffer_instead_of_overrunning() {
  let long = "x".repeat(2000);
  let line = crash_line(0xC0000005, Some((&long, 1)), None);
  assert_eq!(line.len(), 512, "the line fills its buffer and stops");
  assert!(line.starts_with("[sol] Crashed: access violation (0xC0000005) in xxx"));
}

#[test]
fn alive_reports_own_process_and_not_a_free_pid() {
  assert!(alive(pid(), None), "the current process is alive");
  // A pid nobody is likely to hold: the highest pids are far past any test
  // runner, and a false positive would need that exact process to exist.
  assert!(!alive(u32::MAX - 1, None), "a free pid is not alive");
}

#[test]
fn exec_path_names_an_existing_file() {
  let path = exec_path().expect("the test runner is a named executable");
  assert!(std::path::Path::new(&path).is_file(), "exec_path points at a file: {path}");
}

/// The environment variable that makes `descendants_helper` a sleeper that
/// first starts one more of itself when its value is `parent`; unset, the
/// helper does nothing (the normal test run).
const DESCENDANTS_HELPER: &str = "FORGE_DESCENDANTS_HELPER";

/// How long a helper sleeps: far past the test, which kills it first.
const HELPER_SLEEP: std::time::Duration = std::time::Duration::from_secs(60);

/// How long the test waits for a helper's own child to show up.
const HELPER_START: std::time::Duration = std::time::Duration::from_secs(10);

/// How often the test looks for it.
const HELPER_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// How long the test gives a helper's thread to show up in the process
/// table, were threads listed.
const THREAD_SETTLE: std::time::Duration = std::time::Duration::from_millis(100);

/// Start this test binary as a sleeper helper; `parent` makes it start a
/// child sleeper of its own first.
fn start_helper(parent: bool) -> std::process::Child {
  let exe = std::env::current_exe().expect("the test binary");
  std::process::Command::new(exe)
    .args(["--exact", "tests::process::descendants_helper", "--test-threads=1"])
    .env(DESCENDANTS_HELPER, if parent { "parent" } else { "leaf" })
    .stdout(std::process::Stdio::null())
    .spawn()
    .expect("the helper starts")
}

/// Kills the helpers it holds on every outcome of a test: its own children,
/// waited for, and the processes below them by pid and start time (never a
/// later process given the same pid).
struct Helpers {
  children: Vec<std::process::Child>,
  below: Vec<(u32, u64)>,
}

impl Drop for Helpers {
  fn drop(&mut self) {
    for (pid, started_at) in &self.below {
      crate::process::kill(*pid, Some(*started_at), crate::process::sigkill());
    }
    for child in &mut self.children {
      let _ = child.kill();
      let _ = child.wait();
    }
  }
}

#[test]
fn descendants_helper() {
  let Ok(role) = std::env::var(DESCENDANTS_HELPER) else {
    return;
  };
  // The grandchild is a leaf: it must not start a helper of its own. A
  // thread of the parent's is no process below it.
  let _child = (role == "parent").then(|| start_helper(false));
  let _thread = std::thread::spawn(|| std::thread::sleep(HELPER_SLEEP));
  std::thread::sleep(HELPER_SLEEP);
}

#[test]
fn descendants_finds_a_child_and_a_grandchild_but_not_a_sibling_or_itself() {
  use crate::process::descendants;
  let mut helpers = Helpers { children: vec![start_helper(true), start_helper(false)], below: Vec::new() };
  let (child, sibling) = (helpers.children[0].id(), helpers.children[1].id());
  let deadline = std::time::Instant::now() + HELPER_START;
  while descendants(child, None).is_empty() && std::time::Instant::now() < deadline {
    std::thread::sleep(HELPER_POLL);
  }
  // Let a thread that would be listed show up too.
  std::thread::sleep(THREAD_SETTLE);
  let below = descendants(child, None);
  assert_eq!(below.len(), 1, "the grandchild alone, no thread: {below:?}");
  helpers.below.extend(below.iter().map(|d| (d.pid, d.started_at)));
  let mine = descendants(pid(), None);
  let pids: Vec<u32> = mine.iter().map(|d| d.pid).collect();
  // Parents first: the child comes before its own child.
  let at = |pid: u32| pids.iter().position(|p| *p == pid);
  assert!(at(child).expect("the child") < at(below[0].pid).expect("the grandchild"), "{mine:?}");
  assert!(at(sibling).is_some(), "the sibling is this process's child: {mine:?}");
  assert!(!pids.contains(&pid()), "the pid itself is left out");
  assert!(!below.iter().any(|d| d.pid == sibling || d.pid == child), "{below:?}");
  let name = &mine[at(child).expect("the child")].name;
  let exe = std::env::current_exe().expect("the test binary");
  let stem = exe.file_stem().and_then(|s| s.to_str()).expect("a name");
  assert!(stem.starts_with(name.trim_end_matches(".exe")) || name.starts_with(stem), "{name} for {stem}");
  assert!(descendants(u32::MAX - 1, None).is_empty(), "no such process, nothing below it");
}

#[test]
fn a_start_time_tells_a_process_from_a_later_one_with_its_pid() {
  use crate::process::{alive, descendants, kill};
  let mut helpers = Helpers { children: vec![start_helper(false)], below: Vec::new() };
  let child = helpers.children[0].id();
  let mine = descendants(pid(), None);
  let entry = mine.iter().find(|d| d.pid == child).expect("the child is listed");
  let now_ms = u64::try_from(
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("after the epoch").as_millis(),
  )
  .expect("a time in range");
  // Whole seconds, at or before now, and not long before.
  assert_eq!(entry.started_at % 1000, 0, "the OS's precision: whole seconds");
  assert!(entry.started_at <= now_ms && now_ms - entry.started_at < HELPER_START.as_millis() as u64, "{entry:?}");
  let again = descendants(pid(), None).into_iter().find(|d| d.pid == child).expect("still listed");
  assert_eq!(again.started_at, entry.started_at, "the same start on every reading");
  // Another start time is another process: neither alive nor killed.
  let other = entry.started_at + 1000;
  assert!(alive(child, Some(entry.started_at)));
  assert!(!alive(child, Some(other)));
  assert!(!kill(child, Some(other), crate::process::sigkill()));
  assert!(alive(child, None), "not killed under another start time");
  assert!(kill(child, Some(entry.started_at), crate::process::sigkill()));
  let _ = helpers.children[0].wait();
  assert!(!alive(child, None));
}

#[test]
fn a_start_time_names_the_process_whose_tree_is_asked_for() {
  use crate::process::descendants;
  let mut helpers = Helpers { children: vec![start_helper(true)], below: Vec::new() };
  let child = helpers.children[0].id();
  let deadline = std::time::Instant::now() + HELPER_START;
  while descendants(child, None).is_empty() && std::time::Instant::now() < deadline {
    std::thread::sleep(HELPER_POLL);
  }
  let started = descendants(pid(), None).into_iter().find(|d| d.pid == child).expect("the child").started_at;
  let below = descendants(child, None);
  helpers.below.extend(below.iter().map(|d| (d.pid, d.started_at)));
  assert_eq!(below.len(), 1, "{below:?}");
  // The process that started then: the same tree.
  assert_eq!(descendants(child, Some(started)), below);
  // A process with this pid that started later is another one: the one asked
  // for is gone, and nothing it left (unix: its orphans went to init).
  assert!(descendants(child, Some(started + 1000)).is_empty());
}

// Windows keeps a dead parent's pid on its children: a process that
// started a child and ended still names its orphan, by its start.
#[cfg(windows)]
#[test]
fn a_gone_process_with_its_start_names_its_orphans() {
  use crate::process::{descendants, kill};
  let mut helpers = Helpers { children: vec![start_helper(true)], below: Vec::new() };
  let child = helpers.children[0].id();
  let deadline = std::time::Instant::now() + HELPER_START;
  while descendants(child, None).is_empty() && std::time::Instant::now() < deadline {
    std::thread::sleep(HELPER_POLL);
  }
  let started = descendants(pid(), None).into_iter().find(|d| d.pid == child).expect("the child").started_at;
  let below = descendants(child, None);
  helpers.below.extend(below.iter().map(|d| (d.pid, d.started_at)));
  assert!(kill(child, Some(started), crate::process::sigkill()));
  let _ = helpers.children[0].wait();
  assert!(descendants(child, None).is_empty(), "gone: without its start, nothing");
  assert_eq!(descendants(child, Some(started)), below, "with it, its orphan");
}
