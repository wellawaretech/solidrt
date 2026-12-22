//! Engine-free process core: host metadata and OS signal sources.
//!
//! Names no scripting-engine types. The marshalling layer (flux
//! `forge_plugins/process.rs`) owns the event-bus wiring (`ctx.spawn`,
//! emit/has-listeners, the per-context dedup) and forwards to the pieces here:
//! host metadata (`platform`/`arch`/`rss`/`home_dir`/`exec_path`/`env_vars`, the OS and host
//! names), `kill`/`alive`/`descendants`, `exit`, the allocator setting
//! (`return_large_allocations`), the Windows crash line (`report_crashes`),
//! and `SignalStream`, ore's OS signal source (`ore::signal`), which hides
//! the unix vs Windows split behind one async source.

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};

// The wording half compiles everywhere for its test; only Windows installs
// the filter that calls it.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod crash;

/// The host OS ("darwin", "win32", "linux", "android", ...).
pub fn platform() -> &'static str {
  match std::env::consts::OS {
    "macos" => "darwin",
    "windows" => "win32",
    other => other,
  }
}

/// The CPU architecture ("x64", "arm64", ...).
pub fn arch() -> &'static str {
  match std::env::consts::ARCH {
    "x86_64" => "x64",
    "aarch64" => "arm64",
    "x86" => "ia32",
    other => other,
  }
}

/// The OS process id of the current process.
pub fn pid() -> u32 {
  std::process::id()
}

/// Resident set size of the current process in bytes (0 if unavailable).
pub fn rss() -> u64 {
  let Ok(mut system) = System::new_with_specifics(RefreshKind::nothing()) else {
    return 0;
  };
  let Ok(pid) = sysinfo::get_current_pid() else {
    return 0;
  };
  system.refresh_processes_specifics(
    ProcessesToUpdate::Some(&[pid]),
    true,
    ProcessRefreshKind::nothing().with_memory(),
  );
  system.process(pid).map(|proc| proc.memory()).unwrap_or(0)
}

/// The current user's home directory, or `None` when the environment does not
/// name one; delegates to `ore::folders::home_dir` (HOME on unix, USERPROFILE
/// on Windows).
pub fn home_dir() -> Option<String> {
  ore::folders::home_dir()
}

/// The path of the running executable, or `None` when the OS cannot name it
/// (a deleted or unlinked binary, a platform without the query). What a tool
/// passes to spawn another instance of itself.
pub fn exec_path() -> Option<String> {
  std::env::current_exe().ok().and_then(|path| path.to_str().map(String::from))
}

/// The OS as a person names it: "Linux (Arch Linux)", "Android 15 on Pixel 9
/// Pro" (sysinfo folds the device model in), "macOS 15.2", "Windows 11 Pro".
/// `None` when the platform does not say.
pub fn os_description() -> Option<String> {
  System::long_os_version().ok()
}

/// The kernel version ("7.1.4-arch1-1", a Darwin or NT build), or `None`.
pub fn kernel_version() -> Option<String> {
  System::kernel_version().ok()
}

/// The machine's hostname, or `None`. What tells one client's machine from
/// another's once clients connect over the network.
pub fn host_name() -> Option<String> {
  System::host_name().ok()
}

/// The process environment as name/value pairs (non-UTF-8 entries skipped).
pub fn env_vars() -> Vec<(String, String)> {
  std::env::vars().collect()
}

/// The milliseconds a second has: a start time is the OS's whole seconds.
const MS_PER_SECOND: u64 = 1000;

/// When `process` started, in milliseconds since the Unix epoch, at the
/// precision the OS reports (sysinfo's start time: whole seconds).
fn started_at(process: &sysinfo::Process) -> u64 {
  process.start_time().saturating_mul(MS_PER_SECOND)
}

/// The process with id `pid` when it exists and, given `started_at` (as
/// `descendants` reports it), started then: a pid the OS gave to a later
/// process is not the one asked for. A zombie (exited, not yet reaped)
/// counts as gone.
fn with_process<T>(pid: u32, started: Option<u64>, then: impl FnOnce(&sysinfo::Process) -> T) -> Option<T> {
  let pid = sysinfo::Pid::from_u32(pid);
  let mut system = System::new_with_specifics(RefreshKind::nothing()).ok()?;
  system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
  let process = system.process(pid)?;
  let same = started.is_none_or(|at| started_at(process) == at);
  (same && !matches!(process.status(), sysinfo::ProcessStatus::Zombie)).then(|| then(process))
}

/// Send `signal` to the process with id `pid` (`ore::signal::send`), only
/// if it started at `started_at` when one is given (the pid read with it
/// from `descendants`, never a later process's): the start is checked in the
/// same lookup as the send. `false` when no such process exists (or it
/// started at another time) or the OS refused (permissions).
pub fn kill(pid: u32, started_at: Option<u64>, signal: Sendable) -> bool {
  with_process(pid, started_at, |_| ore::signal::send(pid, signal)).unwrap_or(false)
}

/// SIGKILL (TerminateProcess on Windows), what `kill` sends by default, as
/// `Child::kill` does.
pub fn sigkill() -> Sendable {
  Sendable::parse("SIGKILL").expect("SIGKILL is sendable on every platform")
}

/// Whether a process with id `pid` exists and, given `started_at`, started
/// then. A zombie (exited, not yet reaped) counts as gone: it holds no port
/// and serves nothing. What a registry reader asks before trusting a record.
pub fn alive(pid: u32, started_at: Option<u64>) -> bool {
  with_process(pid, started_at, |_| ()).is_some()
}

/// A process below another (`descendants`): its id, its name, and when it
/// started, in milliseconds since the Unix epoch at the OS's precision
/// (whole seconds): with the pid, what tells it from a later process the OS
/// gives the same pid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descendant {
  pub pid: u32,
  pub name: String,
  pub started_at: u64,
}

/// Every live process whose parent chain leads to `pid`, parents before
/// their children, `pid` itself left out: what a host that ends stops, the
/// children it has no handle for included (what its children started). A
/// parent link counts only when the child started at or after its parent,
/// as pids are reused and Windows keeps a dead parent's pid on its children.
/// A zombie (exited, not yet reaped) counts as gone, as for `alive`. Empty
/// when `pid` does not exist or the process table cannot be read. The same
/// table on every desktop system (sysinfo's); no process group is involved.
///
/// Given `started_at` (as an entry reported it), `pid` is the process that
/// started then, alive or not: when it is gone (or its pid is another
/// process's now), its orphans still count, the processes whose recorded
/// parent is `pid` and that started at or after it (before the pid's new
/// owner, if any), and what is below them. Windows keeps a dead parent's
/// pid on its children, so a stop that killed a process finds what it
/// started in the meantime; unix hands orphans to init at once, so there
/// none are left to find.
pub fn descendants(pid: u32, started: Option<u64>) -> Vec<Descendant> {
  use std::collections::{BTreeMap, BTreeSet, VecDeque};
  let Ok(mut system) = System::new_with_specifics(RefreshKind::nothing()) else {
    return Vec::new();
  };
  // Threads are no processes here: sysinfo lists a Linux process's tasks
  // as processes of their own unless told not to.
  system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().without_tasks());
  let processes = system.processes();
  let root = sysinfo::Pid::from_u32(pid);
  // The process asked for is there, as the one that started then.
  let present = processes.get(&root).filter(|process| started.is_none_or(|at| started_at(process) == at));
  if present.is_none() && started.is_none() {
    return Vec::new();
  }
  let mut children: BTreeMap<sysinfo::Pid, Vec<sysinfo::Pid>> = BTreeMap::new();
  for (child, process) in processes {
    if process.thread_kind().is_some() {
      continue;
    }
    let Some(parent) = process.parent().filter(|parent| parent != child) else {
      continue;
    };
    if processes.get(&parent).is_some_and(|parent| process.start_time() >= parent.start_time()) {
      children.entry(parent).or_default().push(*child);
    }
  }
  if present.is_none() {
    // Gone: its orphans, by their recorded parent and their start, before
    // the start of a later process with its pid.
    let from = started.unwrap_or_default();
    let until = processes.get(&root).map(started_at);
    let orphans = processes
      .iter()
      .filter(|(child, process)| {
        **child != root
          && process.thread_kind().is_none()
          && process.parent() == Some(root)
          && started_at(process) >= from
          && until.is_none_or(|until| started_at(process) < until)
      })
      .map(|(child, _)| *child)
      .collect();
    children.insert(root, orphans);
  }
  let mut found = Vec::new();
  let mut seen = BTreeSet::from([root]);
  let mut queue = VecDeque::from([root]);
  while let Some(parent) = queue.pop_front() {
    let mut below = children.remove(&parent).unwrap_or_default();
    below.sort();
    for child in below {
      if !seen.insert(child) {
        continue;
      }
      let process = &processes[&child];
      if !matches!(process.status(), sysinfo::ProcessStatus::Zombie) {
        found.push(Descendant {
          pid: child.as_u32(),
          name: process.name().to_string_lossy().into_owned(),
          started_at: started_at(process),
        });
      }
      queue.push_back(child);
    }
  }
  found
}

/// OS signal sources, from ore (`ore::signal`): a `SignalStream` per signal
/// delivers it while it is open, and once the last one is dropped the
/// signal gets its default action back (SIGTERM ends the process).
/// `KNOWN_SIGNALS` are the names with an OS watcher; `ignored_at_start` says
/// whether the process was started with a signal ignored (`nohup`).
pub use ore::signal::{ignored_at_start, Sendable, SignalStream, KNOWN_SIGNALS, SENDABLE_SIGNALS};

/// End the current process now with `code` as its exit status. Nothing
/// pending runs: what is left is the terminal put back out of raw mode and
/// stdout and stderr flushed, so what was printed is not lost.
pub fn exit(code: u8) -> ! {
  use std::io::Write;
  crate::tty::restore();
  let _ = std::io::stdout().flush();
  let _ = std::io::stderr().flush();
  std::process::exit(i32::from(code))
}

/// The size from which glibc serves an allocation as a mapping of its own,
/// which goes back to the system the moment it is freed: glibc's own
/// default, 128 KiB.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const GLIBC_MMAP_THRESHOLD: libc::c_int = 128 * 1024;

/// Make the process give large buffers back to the system when they are
/// freed. Call once, at startup.
///
/// glibc does that for an allocation above its mmap threshold, but it
/// raises the threshold by itself each time such a block is freed (up to
/// 32 MiB), after which buffers the size of a texture or a decoded image
/// come from the arena heaps, which shrink only from their top: a burst
/// of them at load leaves the process as large as its peak for good.
/// Setting the threshold, even to its default, switches the adjustment
/// off. Measured on a 69 texture model: 110 MB kept without, 15 MB with,
/// and no cost to the frame that this machine could resolve.
///
/// glibc only. The other platforms' allocators do not have the
/// adjustment, and this does nothing there.
pub fn return_large_allocations() {
  #[cfg(all(target_os = "linux", target_env = "gnu"))]
  // SAFETY: mallopt sets a parameter of the allocator; it takes no pointer
  // and may be called at any time. A refusal (0) leaves the default
  // behavior, which is what there was before.
  unsafe {
    libc::mallopt(libc::M_MMAP_THRESHOLD, GLIBC_MMAP_THRESHOLD);
  }
}

/// Name a crash on stderr before the process dies, on Windows: one line
/// with the exception (an access violation, say), the address it touched
/// and the faulting module with the offset in it, written by a last-chance
/// exception filter that then lets the crash proceed (see `crash.rs`). A
/// program installs it once at startup, beside its panic hook. Elsewhere
/// the signal tells every spawner what happened, and this does nothing.
pub fn report_crashes() {
  #[cfg(windows)]
  crash::install();
}
