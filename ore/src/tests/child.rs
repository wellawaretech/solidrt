// ore::child: a child's group ends every process in it, at a kill, a drop,
// the end after the child's exit, and the death of the process that holds
// it. The processes are this test binary run again in a helper role (and
// the system shell on Unix); every one of them is held by `Procs`, which
// kills what is left on every outcome.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::child::{exit_signal, group, Group, GROUP_KIND};

/// The environment variable that names a helper's role; unset, the helper
/// test does nothing (the normal test run).
const HELPER: &str = "ORE_CHILD_HELPER";

/// The environment variable that gives a storm helper its depth.
const STORM_LEVEL: &str = "ORE_CHILD_STORM_LEVEL";

/// How long a helper sleeps: far past the test, which ends it first.
const HELPER_SLEEP: Duration = Duration::from_secs(60);

/// How long the test waits for a helper to say what it started.
const HELPER_START: Duration = Duration::from_secs(10);

/// How long a process the test ended may take to be gone.
const ENDED_WITHIN: Duration = Duration::from_secs(10);

/// How often the test looks again.
const POLL: Duration = Duration::from_millis(10);

/// How long the test watches a process that must outlive a group kill.
#[cfg(unix)]
const SURVIVES_FOR: Duration = Duration::from_millis(300);

/// A shell that cannot run: the guard's spawn fails.
#[cfg(unix)]
const NO_SHELL: &str = "/nonexistent/ore-no-shell";

/// The deepest a storm of helpers goes, each starting the next: a bound for
/// a test whose kill failed.
const STORM_DEPTH: u32 = 200;

/// How many storm helpers the test sees start before it kills the group,
/// while the storm still grows.
const STORM_SEEN: usize = 20;

/// The line a helper says a process id on.
const PID_MARK: &str = "ore-pid ";

/// The prefix of every line a helper says; libtest's own lines lack it.
const MARK: &str = "ore-";

/// This test binary in the helper role `role`, its stdin null.
fn run_as(role: &str) -> Command {
  let exe = std::env::current_exe().expect("the test binary");
  let mut command = Command::new(exe);
  command.args(["--exact", "tests::child::helper", "--test-threads=1", "--quiet"]).env(HELPER, role);
  command.stdin(Stdio::null());
  command
}

/// Say `line` on stdout, past libtest's capture (which takes `print!`
/// only), at once.
fn say(line: &str) {
  let mut out = std::io::stdout().lock();
  let _ = out.write_all(format!("{line}\n").as_bytes());
  let _ = out.flush();
}

/// The marked lines a helper says, read on a thread of their own so a
/// silent helper cannot hang the test.
struct Lines(mpsc::Receiver<String>);

fn lines(stdout: ChildStdout) -> Lines {
  let (send, receive) = mpsc::channel();
  std::thread::spawn(move || {
    for line in BufReader::new(stdout).lines() {
      let Ok(line) = line else { break };
      if line.starts_with(MARK) && send.send(line).is_err() {
        break;
      }
    }
  });
  Lines(receive)
}

impl Lines {
  /// The next marked line, `None` when none came within `within` or the
  /// pipe ended.
  fn next(&self, within: Duration) -> Option<String> {
    self.0.recv_timeout(within).ok()
  }

  /// The next process id the helper says.
  fn pid(&self) -> u32 {
    let line = self.next(HELPER_START).expect("the helper says a pid");
    line.strip_prefix(PID_MARK).and_then(|pid| pid.parse().ok()).expect("a pid line")
  }

  /// Whether the pipe ended (every process holding it is gone) within
  /// `within`, and the pids said meanwhile.
  fn ended(&self, within: Duration) -> (bool, Vec<u32>) {
    let deadline = Instant::now() + within;
    let mut pids = Vec::new();
    loop {
      let left = deadline.saturating_duration_since(Instant::now());
      match self.0.recv_timeout(left) {
        Ok(line) => pids.extend(line.strip_prefix(PID_MARK).and_then(|pid| pid.parse::<u32>().ok())),
        Err(mpsc::RecvTimeoutError::Disconnected) => return (true, pids),
        Err(mpsc::RecvTimeoutError::Timeout) => return (false, pids),
      }
    }
  }
}

/// A process below the test's children, known by more than its pid, so the
/// cleanup never meets a later process given the same pid: its start time
/// on Unix (`ps`), a handle on Windows.
#[cfg(unix)]
struct Proc {
  pid: u32,
  start: Option<String>,
}

#[cfg(unix)]
impl Proc {
  fn of(pid: u32) -> Proc {
    Proc { pid, start: ps_entry(pid).map(|(_, start)| start) }
  }

  /// Alive, not a zombie, and the process that started then.
  fn running(&self) -> bool {
    match (ps_entry(self.pid), &self.start) {
      (Some((stat, start)), Some(known)) => start == *known && !stat.starts_with('Z'),
      _ => false,
    }
  }

  fn kill(&self) {
    if self.running() {
      // SAFETY: kill takes plain values and no pointer.
      unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) };
    }
  }
}

/// `ps`'s state and start time of `pid`, `None` when there is no such
/// process.
#[cfg(unix)]
fn ps_entry(pid: u32) -> Option<(String, String)> {
  let out = Command::new("ps").args(["-o", "stat=", "-o", "lstart=", "-p", &pid.to_string()]).output().ok()?;
  let text = String::from_utf8_lossy(&out.stdout).into_owned();
  let line = text.lines().next()?.trim().to_string();
  let (stat, start) = line.split_once(char::is_whitespace)?;
  Some((stat.to_string(), start.trim().to_string()))
}

/// How many live processes (no zombies) are in the group `pgid`.
#[cfg(unix)]
fn group_members(pgid: i32) -> usize {
  let Ok(out) = Command::new("ps").args(["-A", "-o", "pgid=", "-o", "stat="]).output() else {
    return 0;
  };
  String::from_utf8_lossy(&out.stdout)
    .lines()
    .filter(|line| {
      let mut fields = line.split_whitespace();
      fields.next().and_then(|id| id.parse::<i32>().ok()) == Some(pgid)
        && fields.next().is_some_and(|stat| !stat.starts_with('Z'))
    })
    .count()
}

#[cfg(windows)]
struct Proc(Option<std::os::windows::io::OwnedHandle>);

#[cfg(windows)]
impl Proc {
  fn of(pid: u32) -> Proc {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
    // SAFETY: plain values; a null answer is no process.
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
    // SAFETY: a valid process handle the call just returned, owned here.
    Proc((!handle.is_null()).then(|| unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle) }))
  }

  fn running(&self) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::WAIT_TIMEOUT;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    // SAFETY: a process handle opened with PROCESS_SYNCHRONIZE; a zero
    // wait only asks whether it has ended.
    self.0.as_ref().is_some_and(|handle| unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } == WAIT_TIMEOUT)
  }

  fn kill(&self) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Threading::TerminateProcess;
    if let Some(handle) = &self.0 {
      // SAFETY: a process handle opened with PROCESS_TERMINATE.
      unsafe { TerminateProcess(handle.as_raw_handle(), 1) };
    }
  }
}

impl Proc {
  /// Whether the process is gone within `within`.
  fn ends_within(&self, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while self.running() {
      if Instant::now() > deadline {
        return false;
      }
      std::thread::sleep(POLL);
    }
    true
  }
}

/// Every process a test started or found: its own children, waited for,
/// and the processes below them. Dropped on every outcome, it kills what is
/// left. A test declares it before its groups, so a group drops (and kills)
/// while its leader is not yet reaped.
struct Procs {
  children: Vec<Child>,
  below: Vec<Proc>,
}

impl Procs {
  fn new() -> Procs {
    Procs { children: Vec::new(), below: Vec::new() }
  }

  fn start(&mut self, command: &mut Command) -> usize {
    self.children.push(command.spawn().expect("the helper starts"));
    self.children.len() - 1
  }

  /// A helper in `role`, spawned as the head of a group, adopted, and its
  /// stdout read for what it says.
  fn grouped(&mut self, role: &str) -> (usize, Group, Lines) {
    let mut command = run_as(role);
    command.stdout(Stdio::piped());
    group(&mut command);
    let index = self.start(&mut command);
    let child = &mut self.children[index];
    let group = Group::adopt(child.id()).expect("the group is made");
    let lines = lines(child.stdout.take().expect("stdout is a pipe"));
    (index, group, lines)
  }

  /// Hold the process `pid`, found below a child, for the cleanup.
  fn watch(&mut self, pid: u32) -> usize {
    self.below.push(Proc::of(pid));
    self.below.len() - 1
  }

  /// The exit of child `index` within `within` (reaped), `None` past it.
  fn exit_within(&mut self, index: usize, within: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + within;
    loop {
      if let Some(status) = self.children[index].try_wait().expect("the child can be waited for") {
        return Some(status);
      }
      if Instant::now() > deadline {
        return None;
      }
      std::thread::sleep(POLL);
    }
  }
}

impl Drop for Procs {
  fn drop(&mut self) {
    for proc in &self.below {
      proc.kill();
    }
    for child in &mut self.children {
      let _ = child.kill();
      let _ = child.wait();
    }
  }
}

// A helper never waits for what it starts: the test ends it all.
#[allow(clippy::zombie_processes)]
#[test]
fn helper() {
  let Ok(role) = std::env::var(HELPER) else {
    return;
  };
  match role.as_str() {
    // Starts a sleeper below it and says its pid.
    "parent" => {
      let mut sleeper = run_as("sleep");
      sleeper.stdout(Stdio::null());
      let sleeper = sleeper.spawn().expect("the sleeper starts");
      say(&format!("{PID_MARK}{}", sleeper.id()));
      std::thread::sleep(HELPER_SLEEP);
    }
    // Starts a sleeper, says its pid and exits, leaving it.
    "leave" => {
      let mut sleeper = run_as("sleep");
      sleeper.stdout(Stdio::null());
      let sleeper = sleeper.spawn().expect("the sleeper starts");
      say(&format!("{PID_MARK}{}", sleeper.id()));
    }
    // Holds a grouped parent and says its pid and its child's: the process
    // a test kills hard.
    "host" => {
      let mut command = run_as("parent");
      command.stdout(Stdio::piped());
      group(&mut command);
      let mut child = command.spawn().expect("the parent starts");
      let held = Group::adopt(child.id()).expect("the group is made");
      let below = lines(child.stdout.take().expect("stdout is a pipe"));
      let grandchild = below.pid();
      say(&format!("{PID_MARK}{}", child.id()));
      say(&format!("{PID_MARK}{grandchild}"));
      std::thread::sleep(HELPER_SLEEP);
      drop(held);
    }
    // Says its pid and starts the next level, which does the same, until
    // STORM_DEPTH: processes that keep starting processes, every one on
    // the same stdout.
    "storm" => {
      let level: u32 = std::env::var(STORM_LEVEL).ok().and_then(|level| level.parse().ok()).unwrap_or(0);
      say(&format!("{PID_MARK}{}", std::process::id()));
      if level < STORM_DEPTH {
        let mut next = run_as("storm");
        next.env(STORM_LEVEL, (level + 1).to_string()).stdout(Stdio::inherit());
        let _ = next.spawn();
      }
      std::thread::sleep(HELPER_SLEEP);
    }
    // Starts a child that leaves the group (`setsid`) and says its pid once
    // it has.
    #[cfg(unix)]
    "parent-setsid" => {
      let mut command = run_as("setsid");
      command.stdout(Stdio::piped());
      let mut child = command.spawn().expect("the child starts");
      let below = lines(child.stdout.take().expect("stdout is a pipe"));
      assert_eq!(below.next(HELPER_START).as_deref(), Some("ore-ready"), "the child left the group");
      say(&format!("{PID_MARK}{}", child.id()));
      std::thread::sleep(HELPER_SLEEP);
    }
    #[cfg(unix)]
    "setsid" => {
      // SAFETY: setsid takes nothing; this process leads no group, so it
      // succeeds.
      assert!(unsafe { libc::setsid() } > 0, "a new session");
      say("ore-ready");
      std::thread::sleep(HELPER_SLEEP);
    }
    // Tries to start a process outside the job, and says whether it could.
    #[cfg(windows)]
    "breakaway" => {
      use std::os::windows::process::CommandExt;
      use windows_sys::Win32::System::Threading::CREATE_BREAKAWAY_FROM_JOB;
      let mut sleeper = run_as("sleep");
      sleeper.stdout(Stdio::null()).creation_flags(CREATE_BREAKAWAY_FROM_JOB);
      match sleeper.spawn() {
        Err(_) => say("ore-refused"),
        Ok(mut escaped) => {
          let _ = escaped.kill();
          let _ = escaped.wait();
          say("ore-escaped");
        }
      }
    }
    "sleep" => std::thread::sleep(HELPER_SLEEP),
    // "exit": nothing, an exit with nothing left.
    _ => {}
  }
}

#[test]
fn the_group_kind_is_the_systems() {
  assert_eq!(GROUP_KIND, if cfg!(windows) { "job" } else { "process-group" });
}

#[test]
fn a_group_kill_ends_the_child_and_its_grandchild() {
  let mut procs = Procs::new();
  let (child, group, lines) = procs.grouped("parent");
  let grandchild = procs.watch(lines.pid());
  assert!(procs.below[grandchild].running(), "the grandchild runs before the kill");
  group.kill();
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the child is ended");
  group.end(&status);
  assert!(!status.success());
  if cfg!(unix) {
    assert_eq!(exit_signal(&status).as_deref(), Some("SIGKILL"));
  }
  assert!(procs.below[grandchild].ends_within(ENDED_WITHIN), "the grandchild is ended");
}

#[test]
fn a_storm_of_processes_that_start_processes_is_ended_whole() {
  let mut procs = Procs::new();
  let (child, group, lines) = procs.grouped("storm");
  for _ in 0..STORM_SEEN {
    let pid = lines.pid();
    procs.watch(pid);
  }
  // Killed while the storm still grows: a level is being started.
  group.kill();
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the head is ended");
  group.end(&status);
  // Every level holds the same stdout: its end is every level gone. The
  // pids said after the kill are not watched: the pipe close already proves
  // they are gone, and opening a handle to them would hit pid reuse on
  // Windows (the original process is dead, `OpenProcess` on its pid gives
  // an unrelated live process).
  let (ended, _said) = lines.ended(ENDED_WITHIN);
  assert!(ended, "no level of the storm is left");
  // On Windows, `TerminateJobObject` is asynchronous: a dying process
  // closes its handles (ending the pipe) before its process object is
  // signaled; allow time, as the other tests do.
  assert!(procs.below.iter().all(|proc| proc.ends_within(ENDED_WITHIN)));
}

#[test]
fn the_end_says_whether_the_group_held_a_process_and_ends_it() {
  let mut procs = Procs::new();
  let (child, group, lines) = procs.grouped("leave");
  let grandchild = procs.watch(lines.pid());
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the child exits");
  assert!(status.success());
  assert!(procs.below[grandchild].running(), "the grandchild outlived its parent");
  assert!(group.end(&status), "the grandchild was left");
  assert!(procs.below[grandchild].ends_within(ENDED_WITHIN), "the end ended it");

  let (child, group, _lines) = procs.grouped("exit");
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the child exits");
  assert!(status.success());
  assert!(!group.end(&status), "nothing was left");
}

#[test]
fn a_dropped_group_ends_its_processes() {
  let mut procs = Procs::new();
  let (child, group, lines) = procs.grouped("parent");
  let grandchild = procs.watch(lines.pid());
  #[cfg(unix)]
  let guard = group.guard_pid();
  drop(group);
  // Unix: the drop killed and reaped the guard before it returned, so the
  // guard never outlives it, not even as a zombie.
  #[cfg(unix)]
  assert_eq!(ps_entry(guard), None, "the guard is gone with the drop");
  assert!(procs.exit_within(child, ENDED_WITHIN).is_some(), "the child is ended");
  assert!(procs.below[grandchild].ends_within(ENDED_WITHIN), "the grandchild is ended");
}

#[test]
fn a_host_killed_hard_takes_its_group_with_it() {
  let mut procs = Procs::new();
  let mut command = run_as("host");
  command.stdout(Stdio::piped());
  let host = procs.start(&mut command);
  let lines = lines(procs.children[host].stdout.take().expect("stdout is a pipe"));
  let child = procs.watch(lines.pid());
  let grandchild = procs.watch(lines.pid());
  assert!(procs.below[child].running() && procs.below[grandchild].running());
  procs.children[host].kill().expect("the host is killed");
  procs.children[host].wait().expect("the host is reaped");
  // Unix: the guard reads the end of its pipe; Windows: the job's last
  // handle closed with the host.
  assert!(procs.below[child].ends_within(ENDED_WITHIN), "the child went with its host");
  assert!(procs.below[grandchild].ends_within(ENDED_WITHIN), "the grandchild went with its host");
}

// The guard is this process's child: the end kills and reaps it before it
// returns, so it can neither outlive the end nor signal the group's id
// after the leader was reaped, and leaves no process entry behind.
#[cfg(unix)]
#[test]
fn no_guard_is_left_after_the_end() {
  let mut procs = Procs::new();
  let (child, group, _lines) = procs.grouped("exit");
  let guard = group.guard_pid();
  let watched = Proc::of(guard);
  assert!(watched.running(), "the guard waits on its pipe");
  assert_eq!(group_members(guard as i32), 1, "the guard is one process");
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the child exits");
  group.end(&status);
  assert_eq!(ps_entry(guard), None, "the guard is gone, reaped, when the end returns");
}

// A guard that cannot start fails the adopt, and the group the child leads
// is ended with it: what the child started meanwhile goes too.
#[cfg(unix)]
#[test]
fn a_failed_adopt_ends_the_group() {
  let mut procs = Procs::new();
  let mut command = run_as("parent");
  command.stdout(Stdio::piped());
  group(&mut command);
  let child = procs.start(&mut command);
  let lines = lines(procs.children[child].stdout.take().expect("stdout is a pipe"));
  let grandchild = procs.watch(lines.pid());
  let failed = Group::adopt_with_shell(procs.children[child].id(), NO_SHELL).err().expect("no guard, no group");
  assert_eq!(failed.kind(), std::io::ErrorKind::NotFound, "{failed}");
  assert!(procs.exit_within(child, ENDED_WITHIN).is_some(), "the child is ended");
  assert!(procs.below[grandchild].ends_within(ENDED_WITHIN), "what it started is ended");
}

// Pid 0 is the caller's own group and 1 every process it may signal: no
// group of a child has either id.
#[test]
fn the_adopt_refuses_a_pid_below_two() {
  for pid in [0, 1] {
    let refused = Group::adopt(pid).err().expect("refused");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{pid}: {refused}");
  }
}

// The stated limit: a process that left the group by its own call is not
// ended by the group kill. The test's cleanup ends it.
#[cfg(unix)]
#[test]
fn a_process_that_left_the_group_survives_the_group_kill() {
  let mut procs = Procs::new();
  let (child, group, lines) = procs.grouped("parent-setsid");
  let left = procs.watch(lines.pid());
  group.kill();
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the child is ended");
  group.end(&status);
  std::thread::sleep(SURVIVES_FOR);
  assert!(procs.below[left].running(), "the process in its own session lives on");
}

// The guard's script under every POSIX shell this host has: the system's
// `/bin/sh` (dash on Debian and Ubuntu), and bash in its POSIX mode, dash,
// mksh (Android's) and busybox where they are installed. End of file kills
// the group; a guard killed before it read end of file does not.
#[cfg(unix)]
#[test]
fn the_guard_script_runs_under_every_posix_shell_here() {
  use std::os::unix::process::CommandExt;
  let shells: [(&str, &[&str]); 5] =
    [("/bin/sh", &[]), ("bash", &["--posix"]), ("dash", &[]), ("mksh", &[]), ("busybox", &["sh"])];
  let mut ran = Vec::new();
  for (shell, before) in shells {
    for end_of_file in [true, false] {
      let mut procs = Procs::new();
      let mut sleeper = run_as("sleep");
      sleeper.stdout(Stdio::null()).process_group(0);
      let sleeper = procs.start(&mut sleeper);
      let pgid = procs.children[sleeper].id();
      let mut command = Command::new(shell);
      command
        .args(before)
        .arg("-c")
        .arg(crate::child::GUARD_SCRIPT)
        .arg("guard")
        .arg(pgid.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
      let Ok(guard) = command.spawn() else {
        continue;
      };
      procs.children.push(guard);
      let guard = procs.children.len() - 1;
      let lifeline = procs.children[guard].stdin.take();
      if end_of_file {
        drop(lifeline);
        let status = procs.exit_within(sleeper, ENDED_WITHIN).expect("end of file kills the group");
        assert_eq!(exit_signal(&status).as_deref(), Some("SIGKILL"), "{shell}");
        assert!(procs.exit_within(guard, ENDED_WITHIN).is_some(), "{shell}: the guard ended after its kill");
      } else {
        procs.children[guard].kill().expect("the guard is killed");
        assert!(procs.exit_within(guard, ENDED_WITHIN).is_some(), "{shell}: the guard is reaped");
        drop(lifeline);
        std::thread::sleep(SURVIVES_FOR);
        assert!(procs.exit_within(sleeper, Duration::ZERO).is_none(), "{shell}: a killed guard kills nothing");
      }
      ran.push(format!("{shell} {}", if end_of_file { "eof" } else { "killed" }));
    }
  }
  assert!(ran.len() >= 2, "the system shell at least: {ran:?}");
}

#[cfg(unix)]
#[test]
fn the_exit_signal_is_named() {
  let killed = Command::new("/bin/sh").args(["-c", "kill -s TERM $$"]).status().expect("the shell runs");
  assert_eq!(exit_signal(&killed).as_deref(), Some("SIGTERM"));
  let exited = Command::new("/bin/sh").args(["-c", "exit 3"]).status().expect("the shell runs");
  assert_eq!(exit_signal(&exited), None);
}

#[cfg(windows)]
#[test]
fn no_process_leaves_the_job() {
  let mut procs = Procs::new();
  let (child, group, lines) = procs.grouped("breakaway");
  assert_eq!(lines.next(HELPER_START).as_deref(), Some("ore-refused"), "a breakaway spawn fails in the job");
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the helper exits");
  group.end(&status);
}

#[cfg(windows)]
#[test]
fn the_exit_signal_is_none_on_windows() {
  let status = run_as("exit").stdout(Stdio::null()).status().expect("the helper runs");
  assert_eq!(exit_signal(&status), None);
}

// The exact command line a guard is started with is a guard's; a change to
// any part of it is not, nor a group id that names no child's group.
#[cfg(unix)]
#[test]
fn a_guard_is_known_by_its_whole_command_line() {
  use crate::child::is_guard;
  let shell = if cfg!(target_os = "android") { "/system/bin/sh" } else { "/bin/sh" };
  let script = crate::child::GUARD_SCRIPT;
  assert!(is_guard(&[shell, "-c", script, "ore-child-guard", "4242"]));
  assert!(!is_guard(&[shell, "-c", script, "ore-child-guard", "1"]), "group 1 is everything");
  assert!(!is_guard(&[shell, "-c", script, "ore-child-guard", "-4242"]));
  assert!(!is_guard(&[shell, "-c", "sleep 30", "ore-child-guard", "4242"]));
  assert!(!is_guard(&[shell, "-c", script, "other", "4242"]));
  assert!(!is_guard(&["/usr/bin/sh", "-c", script, "ore-child-guard", "4242"]));
  assert!(!is_guard(&[shell, "-c", script, "ore-child-guard", "4242", "more"]));
  assert!(!is_guard(&[shell, "-c", script, "ore-child-guard"]));
}

// A guard that ends at once (a shell that cannot run the script) leaves the
// group without a lifeline: the end still ends the group, and says so in
// the log. `true` through PATH: it is /bin/true, /usr/bin/true (macOS) or
// /system/bin/true (Android).
#[cfg(unix)]
#[test]
fn a_group_whose_guard_died_still_ends() {
  let mut procs = Procs::new();
  let mut command = run_as("parent");
  command.stdout(Stdio::piped());
  group(&mut command);
  let child = procs.start(&mut command);
  let lines = lines(procs.children[child].stdout.take().expect("stdout is a pipe"));
  let grandchild = procs.watch(lines.pid());
  let group = Group::adopt_with_shell(procs.children[child].id(), "true").expect("the shell starts");
  let guard = group.guard_pid();
  let deadline = Instant::now() + ENDED_WITHIN;
  while ps_entry(guard).is_some_and(|(stat, _)| !stat.starts_with('Z')) && Instant::now() < deadline {
    std::thread::sleep(POLL);
  }
  group.kill();
  let status = procs.exit_within(child, ENDED_WITHIN).expect("the child is ended");
  group.end(&status);
  assert_eq!(ps_entry(guard), None, "the dead guard is reaped");
  assert!(procs.below[grandchild].ends_within(ENDED_WITHIN));
}

// The list of killed guards a stalled host could not reap holds at most its
// cap: past it a guard is handed back, to be let go. The rule is driven with
// a small cap and plain children (sleepers), each killed and reaped here.
#[cfg(unix)]
#[test]
fn the_unreaped_guards_are_capped() {
  use crate::child::keep_unreaped;
  /// The cap of the test's list.
  const CAP: usize = 2;
  let mut procs = Procs::new();
  let mut kept = Vec::new();
  for round in 0..=CAP {
    let mut sleeper = run_as("sleep");
    sleeper.stdout(Stdio::null());
    let child = sleeper.spawn().expect("the sleeper starts");
    match keep_unreaped(&mut kept, child, CAP) {
      Ok(()) => assert!(round < CAP, "round {round}: kept past the cap"),
      Err(handed_back) => {
        assert_eq!(round, CAP, "handed back before the cap");
        procs.children.push(handed_back);
      }
    }
  }
  assert_eq!(kept.len(), CAP);
  procs.children.append(&mut kept);
}

// A guard's short name is one a lister reads the command line of; another
// process's is not.
#[test]
fn a_guard_candidate_is_known_by_its_short_name() {
  use crate::child::may_be_guard;
  use std::ffi::OsStr;
  assert_eq!(may_be_guard(OsStr::new("sh")), cfg!(unix));
  assert!(!may_be_guard(OsStr::new("sleep")));
  assert!(!may_be_guard(OsStr::new("flux")));
}
