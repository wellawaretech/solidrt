//! A child's process group: what holds every process a child starts, so one
//! call ends them all, also a process forked at that moment.
//!
//! Unix: the child leads a process group of its own (`process_group(0)`),
//! ended with one `killpg(SIGKILL)`; the kernel lets no fork in progress
//! miss a group signal. Beside it runs a lifeline guard: a `/bin/sh`
//! (`/system/bin/sh` on Android), a direct child of this process in a group
//! of its own, that reads a line from a pipe whose write end only this
//! process holds and then kills the child's group. Nothing is ever written
//! to the pipe, so the read ends only at end of file: when this process
//! died (a crash, a SIGKILL), and the guard, an orphan then, ends the group.
//! While this process lives it ends the guard itself: it kills it and reaps
//! it, after it ended the group and before it closes the pipe, so the guard
//! never sees end of file from here and never signals the group's id after
//! the leader was reaped. The guard is a child of this process, so a
//! listing of this process's descendants shows it; `is_guard` tells it
//! apart, and a kill of that tree leaves it, to end its group once this
//! process is gone. Windows: the child is created suspended, assigned
//! to a job object with `KILL_ON_JOB_CLOSE` and no breakaway, then resumed,
//! so it starts nothing outside the job; `TerminateJobObject` ends it, and
//! the job dies with the last handle, which only this process holds.
//!
//! The limit on Unix: a process that leaves the group by its own call
//! (`setsid`, `setpgid`) is not ended by the group kill. On Windows nothing
//! leaves a job without a breakaway flag, which the job does not allow.
//!
//! Also here: the per-OS spawn flags of a detached child (`detach`) and the
//! name of the signal that ended a process (`exit_signal`).

use std::io;
use std::process::{Command, ExitStatus};

/// What `group` makes here: a process group on Unix, a job object on
/// Windows.
#[cfg(unix)]
pub const GROUP_KIND: &str = "process-group";
#[cfg(windows)]
pub const GROUP_KIND: &str = "job";

/// The lowest pid `Group::adopt` takes: 0 names the caller's own group and
/// 1 (`kill(-1)`) every process it may signal.
const FIRST_CHILD_PID: u32 = 2;

/// Before the spawn: the child gets a group of its own, so a Ctrl+C aimed at
/// this process's terminal or console does not reach it (a detached child,
/// which outlives this process).
pub fn detach(command: &mut Command) {
  imp::detach(command);
}

/// Before the spawn: the child will lead a group of its own. `Group::adopt`
/// with its pid right after the spawn finishes it (Windows: the child is
/// created suspended and only runs once adopted).
pub fn group(command: &mut Command) {
  imp::group(command);
}

/// The name of the signal that ended a process (Unix: `SIGKILL`, ...),
/// `None` when it exited by itself or the system has no signals.
pub fn exit_signal(status: &ExitStatus) -> Option<String> {
  imp::exit_signal(status)
}

/// The group of one child, from `adopt` to its end: dropped, it kills every
/// process in it. `Send`, so the owner may hold it on any thread; not
/// `Clone`: one owner ends it.
///
/// The pid reuse rule (Unix): the group's id is the leader's pid, which the
/// system cannot give out while the leader is not reaped. So `kill` and the
/// drop run only while the owner has not reaped the leader, and `end` runs
/// right after the reap, in the same step: a reused id would need the pid
/// counter to wrap in between. The types carry part of it: `end` consumes
/// the group and takes the leader's exit status, which only a reap gives.
/// That the drop and `kill` come before the reap they cannot carry, as the
/// owner, not the group, holds the leader; it stays the owner's rule.
pub struct Group(imp::Group);

impl Group {
  /// Make the group of the child with id `pid`, spawned after `group`, and
  /// start its lifeline guard (Unix: spawned, not waited for) or resume it
  /// inside its job (Windows). Refuses a pid below 2. On any other error the
  /// group is already ended: on Unix killed while the caller still holds
  /// the unreaped leader, on Windows the child is still suspended (it ran
  /// nothing) or its job was terminated. The caller then drops the child.
  pub fn adopt(pid: u32) -> io::Result<Group> {
    if pid < FIRST_CHILD_PID {
      return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("no child process group has id {pid}")));
    }
    imp::Group::adopt(pid).map(Group)
  }

  /// `adopt` with another shell for the guard, for the tests to make the
  /// guard fail to start.
  #[cfg(all(test, unix))]
  pub(crate) fn adopt_with_shell(pid: u32, shell: &str) -> io::Result<Group> {
    imp::Group::adopt_with(pid, shell).map(Group)
  }

  /// End every process in the group. Only while the leader is not reaped.
  pub fn kill(&self) {
    self.0.kill();
  }

  /// The leader exited and was reaped just now, with `reaped` its status:
  /// end what is left in the group, and say whether anything was. On Linux
  /// and macOS a process that exited and whose parent has not reaped it yet
  /// counts. On Windows the console host the system attaches to a console
  /// child of a host without a console does not.
  pub fn end(self, reaped: &ExitStatus) -> bool {
    let _ = reaped;
    self.0.end()
  }

  /// The guard's pid, which is also its group's id, for the tests (Unix).
  #[cfg(all(test, unix))]
  pub(crate) fn guard_pid(&self) -> u32 {
    self.0.guard_pid()
  }
}

/// Whether `argv`, a process's command line, is a lifeline guard of a
/// group (Unix): the exact command this module starts it with, the shell,
/// `-c`, the one-line script, the guard's name and a group id above 1.
/// What a kill of this process's descendants leaves alone: the guard ends
/// its group once its host is gone, and a member that left the tree but
/// not the group goes with it then. As the whole command line is matched,
/// no ordinary process is taken for a guard; one that copies it only
/// escapes such a kill, and is never handed a group to end. Always false
/// on Windows, which has no guard (the job does that work).
pub fn is_guard(argv: &[impl AsRef<std::ffi::OsStr>]) -> bool {
  #[cfg(unix)]
  {
    imp::is_guard(argv)
  }
  #[cfg(windows)]
  {
    let _ = argv;
    false
  }
}

/// Whether a process with the short name `name` (as a process listing
/// gives it, the first bytes of its executable's name) can be a lifeline
/// guard: the guard's shell runs under one of a few names. A lister reads
/// the whole command line (`is_guard`) of such a process alone, so a large
/// tree of other processes costs it nothing. Always false on Windows.
pub fn may_be_guard(name: &std::ffi::OsStr) -> bool {
  #[cfg(unix)]
  {
    imp::GUARD_SHELL_NAMES.iter().any(|known| name == *known)
  }
  #[cfg(windows)]
  {
    let _ = name;
    false
  }
}

/// The guard's script, for the tests to run it under every shell at hand,
/// and the rule of the list of unreaped guards, for a test of its cap.
#[cfg(all(test, unix))]
pub(crate) use imp::{keep_unreaped, GUARD_SCRIPT};

#[cfg(unix)]
mod imp {
  use std::io;
  use std::os::unix::process::{CommandExt, ExitStatusExt};
  use std::process::{Child, Command, ExitStatus, Stdio};
  use std::sync::{Mutex, PoisonError};
  use std::time::{Duration, Instant};

  /// The shell the guard runs in.
  #[cfg(target_os = "android")]
  const SHELL: &str = "/system/bin/sh";
  #[cfg(not(target_os = "android"))]
  const SHELL: &str = "/bin/sh";

  /// The guard: read a line from stdin, the pipe, then kill the group `$1`.
  /// Nothing is written to the pipe, so the read returns only at end of
  /// file, when the process that holds the write end died. Nothing runs in
  /// the background, so no rule about a background command's stdin applies.
  /// Plain POSIX: it runs under dash, mksh and bash alike.
  /// The short names the guard's shell runs under: `sh` where `/bin/sh` is
  /// itself the shell (Linux, Android); on macOS `/bin/sh` hands over to
  /// the shell `/private/var/select/sh` names (bash, dash or zsh), and the
  /// process then carries that shell's name.
  #[cfg(not(target_os = "macos"))]
  pub(super) const GUARD_SHELL_NAMES: &[&str] = &["sh"];
  #[cfg(target_os = "macos")]
  pub(super) const GUARD_SHELL_NAMES: &[&str] = &["sh", "bash", "dash", "zsh"];

  /// One line, so a process listing shows the whole command as it is.
  pub(crate) const GUARD_SCRIPT: &str = "read line; kill -s KILL -- \"-$1\"";

  /// What the guard's shell is called in the process list (its `$0`).
  const GUARD_NAME: &str = "ore-child-guard";

  /// How long ending a group waits for its killed guard to be reaped, on
  /// the thread that ends it (the engine's, the frame thread in a GUI
  /// host): a SIGKILLed shell blocked in a pipe read is gone within
  /// microseconds, and once the kill is queued the guard can no longer act,
  /// so a guard not reaped by then is kept in UNREAPED, its pipe still
  /// open, and reaped by a later adopt, end or drop.
  const GUARD_REAP: Duration = Duration::from_millis(2);

  /// How often the end looks whether the killed guard is gone.
  const GUARD_POLL: Duration = Duration::from_micros(50);

  /// The most killed guards UNREAPED keeps for a later reap. Past it a
  /// guard is let go unreaped (killed already, it can no longer act): its
  /// process entry stays until this process ends, and a warning says so.
  const UNREAPED_MAX: usize = 64;

  /// Guards killed but not reaped within GUARD_REAP on a stalled host,
  /// reaped by the next adopt, end or drop.
  static UNREAPED: Mutex<Vec<Child>> = Mutex::new(Vec::new());

  /// Whether `argv` is the exact command line of a guard started here.
  pub(super) fn is_guard(argv: &[impl AsRef<std::ffi::OsStr>]) -> bool {
    let [shell, flag, script, name, pgid] = argv else {
      return false;
    };
    let is = |arg: &dyn AsRef<std::ffi::OsStr>, text: &str| arg.as_ref() == std::ffi::OsStr::new(text);
    is(shell, SHELL)
      && is(flag, "-c")
      && is(script, GUARD_SCRIPT)
      && is(name, GUARD_NAME)
      && pgid.as_ref().to_str().and_then(|id| id.parse::<libc::pid_t>().ok()).is_some_and(|id| id > 1)
  }

  pub(super) fn detach(command: &mut Command) {
    command.process_group(0);
  }

  pub(super) fn group(command: &mut Command) {
    command.process_group(0);
  }

  pub(super) fn exit_signal(status: &ExitStatus) -> Option<String> {
    status.signal().map(signal_name)
  }

  fn signal_name(number: i32) -> String {
    let name = match number {
      libc::SIGHUP => "SIGHUP",
      libc::SIGINT => "SIGINT",
      libc::SIGQUIT => "SIGQUIT",
      libc::SIGILL => "SIGILL",
      libc::SIGTRAP => "SIGTRAP",
      libc::SIGABRT => "SIGABRT",
      libc::SIGFPE => "SIGFPE",
      libc::SIGKILL => "SIGKILL",
      libc::SIGSEGV => "SIGSEGV",
      libc::SIGPIPE => "SIGPIPE",
      libc::SIGTERM => "SIGTERM",
      other => return format!("SIG{other}"),
    };
    name.to_string()
  }

  /// `killpg(SIGKILL)` of `pgid`; whether the group existed. Only ESRCH
  /// means no such group: any other answer means it was there. EPERM comes
  /// for a member this process may not signal (one that changed its user)
  /// and, on macOS, for a group that holds only zombies; Linux signals a
  /// zombie-only group without an error. So on both a process that exited
  /// and was not yet reaped counts as left, as it is still in the group.
  fn signal(pgid: libc::pid_t) -> bool {
    // SAFETY: killpg takes plain values and no pointer; a group that no
    // longer exists only makes it fail with ESRCH.
    let sent = unsafe { libc::killpg(pgid, libc::SIGKILL) } == 0;
    sent || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
  }

  /// Reap the guards a stalled host left unreaped; keep those still there.
  fn sweep() {
    let mut unreaped = UNREAPED.lock().unwrap_or_else(PoisonError::into_inner);
    unreaped.retain_mut(|guard| matches!(guard.try_wait(), Ok(None)));
  }

  /// Say that the guard of `pgid` had ended by itself (`status`): its group
  /// had no lifeline since then.
  fn warn_dead(pgid: libc::pid_t, status: ExitStatus) {
    log::warn!("[ore] the lifeline guard of process group {pgid} had ended ({status}): the group had no lifeline");
  }

  /// Kill the guard, this process's own unreaped child (so its pid is still
  /// its own), and reap it within GUARD_REAP; its pipe closes after it is
  /// gone, so it never reads end of file from here.
  fn end_guard(pgid: libc::pid_t, mut guard: Child) {
    if let Ok(Some(status)) = guard.try_wait() {
      warn_dead(pgid, status);
      sweep();
      return;
    }
    let _ = guard.kill();
    let deadline = Instant::now() + GUARD_REAP;
    loop {
      match guard.try_wait() {
        Ok(Some(_)) | Err(_) => break,
        Ok(None) if Instant::now() < deadline => std::thread::sleep(GUARD_POLL),
        Ok(None) => {
          let mut unreaped = UNREAPED.lock().unwrap_or_else(PoisonError::into_inner);
          if keep_unreaped(&mut unreaped, guard, UNREAPED_MAX).is_err() {
            log::warn!(
              "[ore] {UNREAPED_MAX} killed lifeline guards wait to be reaped; one more is let go, and stays a process entry until this process ends"
            );
          }
          break;
        }
      }
    }
    sweep();
  }

  /// Keep a killed, unreaped `guard` in `unreaped` for a later reap, unless
  /// the list holds `max` already: then the guard is handed back, to be let
  /// go (dropped unreaped).
  pub(crate) fn keep_unreaped(unreaped: &mut Vec<Child>, guard: Child, max: usize) -> Result<(), Child> {
    if unreaped.len() >= max {
      return Err(guard);
    }
    unreaped.push(guard);
    Ok(())
  }

  pub(super) struct Group {
    /// The group's id: the leader's pid.
    pgid: libc::pid_t,
    /// The lifeline guard, with the write end of its pipe; `None` once
    /// ended.
    guard: Option<Child>,
  }

  impl Group {
    pub(super) fn adopt(pid: u32) -> io::Result<Group> {
      Group::adopt_with(pid, SHELL)
    }

    pub(super) fn adopt_with(pid: u32, shell: &str) -> io::Result<Group> {
      let pgid = libc::pid_t::try_from(pid)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, format!("no such process id: {pid}")))?;
      sweep();
      let spawned = Command::new(shell)
        .arg("-c")
        .arg(GUARD_SCRIPT)
        .arg(GUARD_NAME)
        .arg(pgid.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // The guard holds no directory of ours busy for the child's life.
        .current_dir("/")
        // Its own group: a Ctrl+C or hangup aimed at this process's group
        // does not end the guard before the group it guards.
        .process_group(0)
        .spawn();
      match spawned {
        Ok(mut guard) => {
          // A shell that cannot run the script ends at once; one caught
          // here is said (the group runs without a lifeline), as is one the
          // end finds already gone.
          if let Ok(Some(status)) = guard.try_wait() {
            warn_dead(pgid, status);
          }
          Ok(Group { pgid, guard: Some(guard) })
        }
        Err(e) => {
          // The leader is unreaped (the caller holds it): its id is still
          // the group's.
          signal(pgid);
          Err(e)
        }
      }
    }

    #[cfg(test)]
    pub(super) fn guard_pid(&self) -> u32 {
      self.guard.as_ref().map_or(0, Child::id)
    }

    pub(super) fn kill(&self) {
      signal(self.pgid);
    }

    pub(super) fn end(mut self) -> bool {
      let found = signal(self.pgid);
      if let Some(guard) = self.guard.take() {
        end_guard(self.pgid, guard);
      }
      found
    }
  }

  impl Drop for Group {
    fn drop(&mut self) {
      if let Some(guard) = self.guard.take() {
        signal(self.pgid);
        end_guard(self.pgid, guard);
      }
    }
  }
}

#[cfg(windows)]
mod imp {
  use std::ffi::c_void;
  use std::io;
  use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
  use std::os::windows::process::CommandExt;
  use std::process::{Command, ExitStatus};

  use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE,
  };
  use windows_sys::Win32::System::Diagnostics::ProcessSnapshotting::{
    PssCaptureSnapshot, PssFreeSnapshot, PssWalkMarkerCreate, PssWalkMarkerFree, PssWalkSnapshot, HPSS, HPSSWALK,
    PSS_CAPTURE_THREADS, PSS_THREAD_ENTRY, PSS_WALK_THREADS,
  };
  use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
  };
  use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
  };
  use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenThread, ResumeThread, CREATE_NEW_PROCESS_GROUP, CREATE_SUSPENDED,
    PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, THREAD_SUSPEND_RESUME,
  };

  /// The exit code of a process the job's end terminated, as a killed one
  /// gets under Node (and `ore::signal::send`).
  const TERMINATED_EXIT_CODE: u32 = 1;

  /// How many process ids `end` reads from the job: the exited leader and
  /// what it left; more than fit still counts as something left.
  const LISTED_PROCESSES: usize = 64;

  /// ResumeThread's answer on a failure ((DWORD)-1).
  const RESUME_FAILED: u32 = u32::MAX;

  /// The most ResumeThread calls `resume` makes on one thread: a suspend
  /// count is at most MAXIMUM_SUSPEND_COUNT (127), so this many undo any
  /// suspension a third party added to ours. Past it the adopt fails, and
  /// the job ends the child.
  const MAX_RESUMES: u32 = 127;

  /// `JOBOBJECT_BASIC_PROCESS_ID_LIST` with room for `LISTED_PROCESSES` ids:
  /// the system's struct declares one, and the caller gives the room.
  #[repr(C)]
  struct ProcessIds {
    assigned: u32,
    listed: u32,
    ids: [usize; LISTED_PROCESSES],
  }

  pub(super) fn detach(command: &mut Command) {
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
  }

  pub(super) fn group(command: &mut Command) {
    // Suspended until `adopt` put it in its job, so it starts nothing
    // outside it; its own console group, so a console Ctrl+C does not
    // reach the group: its owner ends it, as on Unix.
    command.creation_flags(CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP);
  }

  pub(super) fn exit_signal(_status: &ExitStatus) -> Option<String> {
    None
  }

  /// A handle the call returned, or the OS error (a null or invalid one).
  fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
      return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle the call just returned, owned by nothing
    // else; OwnedHandle closes it once.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle as _) })
  }

  /// A capture of one process's threads (`PssCaptureSnapshot`), freed on
  /// drop. It lives in this process, so it is freed with this process's
  /// handle, as `PssFreeSnapshot` asks.
  struct ThreadCapture(HPSS);

  impl Drop for ThreadCapture {
    fn drop(&mut self) {
      // SAFETY: a capture PssCaptureSnapshot made in this process, freed
      // once, here.
      unsafe { PssFreeSnapshot(GetCurrentProcess(), self.0) };
    }
  }

  /// A walk marker over a capture (`PssWalkMarkerCreate`), freed on drop.
  struct WalkMarker(HPSSWALK);

  impl Drop for WalkMarker {
    fn drop(&mut self) {
      // SAFETY: a marker PssWalkMarkerCreate made, freed once, here.
      unsafe { PssWalkMarkerFree(self.0) };
    }
  }

  /// A Pss* call's answer as a result: they return the error code instead
  /// of setting the thread's last error.
  fn pss(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
      Ok(())
    } else {
      Err(io::Error::from_raw_os_error(code as i32))
    }
  }

  /// Resume every thread of `process` (one: it was created suspended), by
  /// a documented route that reads that process alone: a capture of its
  /// threads (Process Snapshotting; the handle needs
  /// PROCESS_QUERY_INFORMATION), OpenThread, ResumeThread until the thread
  /// runs (ResumeThread answers the count before the call: 1 or less), so
  /// a child another process suspended too is not left suspended.
  fn resume(process: HANDLE) -> io::Result<()> {
    let mut snapshot: HPSS = std::ptr::null_mut();
    // SAFETY: a process handle with PROCESS_QUERY_INFORMATION and an out
    // pointer to a local; the capture is owned below.
    pss(unsafe { PssCaptureSnapshot(process, PSS_CAPTURE_THREADS, 0, &mut snapshot) })?;
    let capture = ThreadCapture(snapshot);
    let mut marker: HPSSWALK = std::ptr::null_mut();
    // SAFETY: no allocator (the default one) and an out pointer to a
    // local; the marker is owned below.
    pss(unsafe { PssWalkMarkerCreate(std::ptr::null(), &mut marker) })?;
    let walk = WalkMarker(marker);
    let mut resumed = 0;
    loop {
      let mut entry = PSS_THREAD_ENTRY::default();
      // SAFETY: a live capture and marker, and a buffer of the entry's
      // size for the class that fills it.
      let code = unsafe {
        PssWalkSnapshot(
          capture.0,
          PSS_WALK_THREADS,
          walk.0,
          &mut entry as *mut PSS_THREAD_ENTRY as *mut c_void,
          std::mem::size_of::<PSS_THREAD_ENTRY>() as u32,
        )
      };
      if code == ERROR_NO_MORE_ITEMS {
        break;
      }
      pss(code)?;
      // SAFETY: plain values; the thread handle is checked and owned.
      let thread = owned(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.ThreadId) })?;
      let handle = thread.as_raw_handle() as HANDLE;
      let mut calls = 0;
      loop {
        // SAFETY: a thread handle opened with THREAD_SUSPEND_RESUME.
        let before = unsafe { ResumeThread(handle) };
        if before == RESUME_FAILED {
          return Err(io::Error::last_os_error());
        }
        calls += 1;
        if before <= 1 {
          break;
        }
        if calls == MAX_RESUMES {
          return Err(io::Error::other("the child's thread stays suspended"));
        }
      }
      resumed += 1;
    }
    if resumed == 0 {
      return Err(io::Error::new(io::ErrorKind::NotFound, "the suspended child has no thread to resume"));
    }
    Ok(())
  }

  /// The image of the console host Windows attaches to a console child of a
  /// host that has no console: a process of the system's, not one the child
  /// started, so it is not counted as left.
  const CONSOLE_HOST: &str = "conhost.exe";

  /// Whether any of `among` (the job's processes besides the leader) was
  /// left: a process the snapshot still shows, other than the leader's own
  /// console host (`conhost.exe`, its parent the leader `leader`, exited,
  /// its pid still the leader's while this process holds its handle). An id
  /// the job still lists but the snapshot no longer shows has exited (the
  /// console host ends with the leader, and the job lists it for a moment
  /// after): it is not counted. One process snapshot; when it cannot be
  /// made, everything counts.
  fn left_besides(leader: u32, among: &[u32]) -> bool {
    // SAFETY: plain values; the snapshot handle is checked and owned.
    let Ok(snapshot) = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
      return true;
    };
    let snap = snapshot.as_raw_handle() as HANDLE;
    let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: a valid snapshot handle and an entry whose dwSize is set, as
    // Process32FirstW and Process32NextW require.
    let mut more = unsafe { Process32FirstW(snap, &mut entry) } != 0;
    while more {
      if among.contains(&entry.th32ProcessID) {
        let name = &entry.szExeFile;
        let len = name.iter().position(|&unit| unit == 0).unwrap_or(name.len());
        let console_host = entry.th32ParentProcessID == leader
          && String::from_utf16_lossy(&name[..len]).eq_ignore_ascii_case(CONSOLE_HOST);
        if !console_host {
          return true;
        }
      }
      // SAFETY: as for Process32FirstW.
      more = unsafe { Process32NextW(snap, &mut entry) } != 0;
    }
    false
  }

  pub(super) struct Group {
    /// The job; closing its last handle (this one) ends every process in it.
    job: OwnedHandle,
    /// The leader's pid, which `end` does not count as left.
    leader: u32,
    ended: bool,
  }

  impl Group {
    pub(super) fn adopt(pid: u32) -> io::Result<Group> {
      // SAFETY: plain values; the handle is checked and owned.
      // Assign needs PROCESS_SET_QUOTA and PROCESS_TERMINATE, the capture
      // of its threads for the resume PROCESS_QUERY_INFORMATION.
      let process =
        owned(unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION, 0, pid) })?;
      // SAFETY: no security attributes (the handle is not inherited) and no
      // name; the handle is checked and owned.
      let job = owned(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) })?;
      let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
      // Kill on close, no breakaway: nothing leaves the job, and the job
      // ends with this process.
      limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
      // SAFETY: a valid job handle and a pointer to the struct the class
      // names, with its size.
      let set = unsafe {
        SetInformationJobObject(
          job.as_raw_handle() as HANDLE,
          JobObjectExtendedLimitInformation,
          &limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
          std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
      };
      if set == 0 {
        return Err(io::Error::last_os_error());
      }
      // SAFETY: a job handle and a process handle opened with
      // PROCESS_SET_QUOTA and PROCESS_TERMINATE, as the call requires.
      if unsafe { AssignProcessToJobObject(job.as_raw_handle() as HANDLE, process.as_raw_handle() as HANDLE) } == 0 {
        return Err(io::Error::last_os_error());
      }
      // From here a failure drops the job, which ends the child.
      let group = Group { job, leader: pid, ended: false };
      resume(process.as_raw_handle() as HANDLE)?;
      Ok(group)
    }

    fn terminate(&self) {
      // SAFETY: a valid job handle; a job with no process left only makes
      // the call do nothing.
      unsafe {
        TerminateJobObject(self.job.as_raw_handle() as HANDLE, TERMINATED_EXIT_CODE);
      }
    }

    pub(super) fn kill(&self) {
      self.terminate();
    }

    pub(super) fn end(mut self) -> bool {
      let mut ids = ProcessIds { assigned: 0, listed: 0, ids: [0; LISTED_PROCESSES] };
      // SAFETY: a valid job handle and a buffer laid out as
      // JOBOBJECT_BASIC_PROCESS_ID_LIST with room for LISTED_PROCESSES
      // ids, its whole size passed.
      let read = unsafe {
        QueryInformationJobObject(
          self.job.as_raw_handle() as HANDLE,
          JobObjectBasicProcessIdList,
          &mut ids as *mut ProcessIds as *mut c_void,
          std::mem::size_of::<ProcessIds>() as u32,
          std::ptr::null_mut(),
        )
      } != 0;
      let left = if read {
        let listed = (ids.listed as usize).min(LISTED_PROCESSES);
        let others: Vec<u32> =
          ids.ids[..listed].iter().filter_map(|&id| u32::try_from(id).ok()).filter(|&id| id != self.leader).collect();
        // The leader's own console host is no process it left; the snapshot
        // is taken only when something besides the leader is in the job. A
        // left grandchild's console host counts with it.
        !others.is_empty() && left_besides(self.leader, &others)
      } else {
        // More processes than the room: something was left.
        // SAFETY: reads the calling thread's last error, no pointer.
        (unsafe { GetLastError() }) == ERROR_MORE_DATA
      };
      self.terminate();
      self.ended = true;
      left
    }
  }

  impl Drop for Group {
    fn drop(&mut self) {
      if !self.ended {
        self.terminate();
      }
    }
  }
}
