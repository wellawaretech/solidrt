//! OS signal deliveries: while a stream for a signal is open the signal is
//! delivered to it, and once the last one is dropped the signal gets its
//! default action (SIGTERM, SIGINT and SIGHUP end the process). The default
//! action, not whatever disposition the process inherited: a SIGHUP ignored
//! by `nohup` is caught once a stream opens and ends the process after.
//!
//! Unix: tokio's signal source (`tokio::signal::unix`) catches the signal,
//! and tokio never puts the default disposition back. So beside tokio's,
//! one more action is registered per signal at its first open
//! (`signal_hook::flag::register_conditional_default`): with no stream
//! open it runs the default action, else it does nothing and tokio
//! delivers. Every signal of `KNOWN_SIGNALS` is supported.
//!
//! `ignored_at_start` says whether the process was started with a signal
//! ignored (`nohup` starts its command with SIGHUP ignored), so a host that
//! honours that can leave the signal alone: a stream overrides it. Unix
//! reads it once, before ore installs anything for any signal.
//!
//! Windows: SIGINT (Ctrl+C, Ctrl+Break is not one) is the one signal.
//! tokio's console handler answers an event only while a receiver of it is
//! alive, else it hands the event to the next handler, the default one
//! (`STATUS_CONTROL_C_EXIT`), so each stream holds one receiver for its
//! whole life. SIGTERM does not exist on Windows; `open` refuses it.

/// Signal names with an OS watcher. Unknown names install no watcher (their
/// listeners simply never fire).
pub const KNOWN_SIGNALS: &[&str] = &["SIGINT", "SIGTERM", "SIGHUP", "SIGQUIT", "SIGUSR1", "SIGUSR2"];

/// Whether the process was started with `signal` ignored (a `nohup` SIGHUP):
/// the disposition it inherited, read before ore installs anything (at the
/// first open of a stream or the first ask, for every known signal at once;
/// nothing else in the process installs signal handlers before, SDL's
/// SIGINT and SIGTERM handlers aside, so ask before SDL starts for those).
/// `Ok(None)` where the platform cannot say (Windows, whose one signal has
/// no inherited ignore one can read). `Err` for an unknown name.
pub fn ignored_at_start(signal: &str) -> Result<Option<bool>, String> {
  if !KNOWN_SIGNALS.contains(&signal) {
    return Err(format!("unrecognized signal: {signal}"));
  }
  #[cfg(unix)]
  return Ok(unix::number(signal).map(unix::ignored_at_start));
  #[cfg(not(unix))]
  return Ok(None);
}

/// The signals `send` takes by name: Node's names for them.
pub const SENDABLE_SIGNALS: &[&str] =
  &["SIGKILL", "SIGTERM", "SIGINT", "SIGHUP", "SIGQUIT", "SIGUSR1", "SIGUSR2", "SIGSTOP", "SIGCONT"];

/// The signals Windows can send: each ends the process, as Node does there
/// (TerminateProcess). Windows has no other signals between processes.
#[cfg(windows)]
const WINDOWS_SENDABLE: &[&str] = &["SIGKILL", "SIGTERM", "SIGINT"];

/// A signal `send` can send on this platform, checked by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sendable(&'static str);

impl Sendable {
  /// `name` as a signal this platform can send: `Err` names an unknown
  /// signal, or one this platform cannot send (on Windows anything but
  /// SIGKILL, SIGTERM and SIGINT).
  pub fn parse(name: &str) -> Result<Sendable, String> {
    let Some(known) = SENDABLE_SIGNALS.iter().find(|known| **known == name) else {
      return Err(format!("unknown signal {name:?} (one of {})", SENDABLE_SIGNALS.join(", ")));
    };
    #[cfg(windows)]
    if !WINDOWS_SENDABLE.contains(known) {
      return Err(format!("{name} cannot be sent on Windows (only {})", WINDOWS_SENDABLE.join(", ")));
    }
    Ok(Sendable(known))
  }

  /// The signal's name.
  pub fn name(self) -> &'static str {
    self.0
  }
}

/// Send `signal` to the process `pid`: whether the OS took it (`false` for
/// no such process, pid 0 (which unix reads as this process group), or one
/// the OS does not let this process signal). Unix:
/// `kill(2)`. Windows: every sendable signal ends the process
/// (TerminateProcess), as Node does.
pub fn send(pid: u32, signal: Sendable) -> bool {
  if pid == 0 {
    return false;
  }
  #[cfg(unix)]
  return unix::send(pid, signal.0);
  #[cfg(windows)]
  return win::terminate(pid);
  #[cfg(not(any(unix, windows)))]
  return false;
}

/// An async source of one OS signal's deliveries. `open` installs the
/// watcher; each `recv().await` resolves on the next delivery and returns
/// `false` once the source ends. While any stream of a signal is open the
/// signal is caught; when the last one is dropped it gets its default
/// action.
pub struct SignalStream {
  #[cfg(unix)]
  stream: tokio::signal::unix::Signal,
  /// This stream's place in the signal's count of open streams.
  #[cfg(unix)]
  _open: unix::Open,
  #[cfg(windows)]
  ctrl_c: tokio::signal::windows::CtrlC,
}

impl SignalStream {
  /// Install an OS watcher for `signal`. `Err` if the name is unknown,
  /// unsupported on this platform, or the OS handler could not be
  /// installed. Needs a tokio runtime with its IO driver.
  pub fn open(signal: &str) -> Result<SignalStream, String> {
    if !KNOWN_SIGNALS.contains(&signal) {
      return Err(format!("unrecognized signal: {signal}"));
    }
    platform_open(signal)
  }

  /// Await the next delivery. Returns `false` when the source ends.
  pub async fn recv(&mut self) -> bool {
    #[cfg(unix)]
    return self.stream.recv().await.is_some();
    #[cfg(windows)]
    return self.ctrl_c.recv().await.is_some();
    #[cfg(not(any(unix, windows)))]
    return false;
  }
}

#[cfg(unix)]
fn platform_open(signal: &str) -> Result<SignalStream, String> {
  use tokio::signal::unix::SignalKind;
  // The inherited dispositions, before tokio's handler changes this one.
  unix::snapshot_start();
  let (kind, number) = match signal {
    "SIGINT" => (SignalKind::interrupt(), libc::SIGINT),
    "SIGTERM" => (SignalKind::terminate(), libc::SIGTERM),
    "SIGHUP" => (SignalKind::hangup(), libc::SIGHUP),
    "SIGQUIT" => (SignalKind::quit(), libc::SIGQUIT),
    "SIGUSR1" => (SignalKind::user_defined1(), libc::SIGUSR1),
    "SIGUSR2" => (SignalKind::user_defined2(), libc::SIGUSR2),
    _ => return Err(format!("unrecognized signal: {signal}")),
  };
  let stream = tokio::signal::unix::signal(kind).map_err(|e| format!("failed to install {signal} handler: {e}"))?;
  let open = unix::Open::count(number).map_err(|e| format!("failed to install {signal} handler: {e}"))?;
  Ok(SignalStream { stream, _open: open })
}

#[cfg(windows)]
fn platform_open(signal: &str) -> Result<SignalStream, String> {
  if signal != "SIGINT" {
    return Err(format!("unsupported signal on this platform: {signal}"));
  }
  let ctrl_c = tokio::signal::windows::ctrl_c().map_err(|e| format!("failed to install {signal} handler: {e}"))?;
  Ok(SignalStream { ctrl_c })
}

#[cfg(not(any(unix, windows)))]
fn platform_open(signal: &str) -> Result<SignalStream, String> {
  Err(format!("unsupported signal on this platform: {signal}"))
}

#[cfg(unix)]
mod unix {
  use std::collections::btree_map::Entry;
  use std::collections::BTreeMap;
  use std::sync::atomic::{AtomicBool, Ordering};
  use std::sync::{Arc, Mutex, PoisonError};

  /// Per signal number: how many streams are open, and the flag the
  /// signal's default action reads (set while none is).
  struct Watch {
    streams: usize,
    no_stream: Arc<AtomicBool>,
  }

  static WATCHES: Mutex<BTreeMap<libc::c_int, Watch>> = Mutex::new(BTreeMap::new());

  /// One open stream of a signal, counted until it is dropped.
  pub(super) struct Open(libc::c_int);

  impl Open {
    /// Count one more open stream of `signal`. The first open of a signal
    /// registers its conditional default action, which then stays for the
    /// life of the process (as tokio's handler does).
    pub(super) fn count(signal: libc::c_int) -> std::io::Result<Open> {
      let mut watches = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
      let watch = match watches.entry(signal) {
        Entry::Occupied(watch) => watch.into_mut(),
        Entry::Vacant(vacant) => {
          let no_stream = Arc::new(AtomicBool::new(false));
          // The action reads the flag and, when it is set, runs
          // `emulate_default_handler`, which signal-hook documents as
          // async-signal-safe; its registry chains it beside tokio's.
          signal_hook::flag::register_conditional_default(signal, no_stream.clone())?;
          vacant.insert(Watch { streams: 0, no_stream })
        }
      };
      watch.streams += 1;
      watch.no_stream.store(false, Ordering::SeqCst);
      Ok(Open(signal))
    }
  }

  impl Drop for Open {
    fn drop(&mut self) {
      let mut watches = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
      let Some(watch) = watches.get_mut(&self.0) else {
        return;
      };
      watch.streams -= 1;
      if watch.streams == 0 {
        watch.no_stream.store(true, Ordering::SeqCst);
      }
    }
  }

  /// The number of a known signal's name.
  pub(super) fn number(signal: &str) -> Option<libc::c_int> {
    match signal {
      "SIGINT" => Some(libc::SIGINT),
      "SIGTERM" => Some(libc::SIGTERM),
      "SIGHUP" => Some(libc::SIGHUP),
      "SIGQUIT" => Some(libc::SIGQUIT),
      "SIGUSR1" => Some(libc::SIGUSR1),
      "SIGUSR2" => Some(libc::SIGUSR2),
      _ => None,
    }
  }

  /// The known signals the process was started with ignored, read once.
  static IGNORED_AT_START: std::sync::OnceLock<Vec<libc::c_int>> = std::sync::OnceLock::new();

  /// Read the inherited dispositions of every known signal, once; a later
  /// call keeps the first reading.
  pub(super) fn snapshot_start() {
    IGNORED_AT_START
      .get_or_init(|| super::KNOWN_SIGNALS.iter().filter_map(|s| number(s)).filter(|n| ignored_now(*n)).collect());
  }

  /// Whether `signal` was ignored when the process started.
  pub(super) fn ignored_at_start(signal: libc::c_int) -> bool {
    snapshot_start();
    IGNORED_AT_START.get().is_some_and(|ignored| ignored.contains(&signal))
  }

  /// Whether `signal`'s disposition is to be ignored now.
  fn ignored_now(signal: libc::c_int) -> bool {
    // SAFETY: an all-zero `sigaction` is a valid value of the plain C
    // struct, and `old` is a valid pointer to it for the call; a null new
    // action makes the call read the current disposition only, changing
    // nothing.
    let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), &mut old) };
    read == 0 && old.sa_sigaction == libc::SIG_IGN
  }

  /// The number of a sendable signal's name.
  fn send_number(signal: &str) -> Option<libc::c_int> {
    match signal {
      "SIGKILL" => Some(libc::SIGKILL),
      "SIGSTOP" => Some(libc::SIGSTOP),
      "SIGCONT" => Some(libc::SIGCONT),
      other => number(other),
    }
  }

  /// `kill(2)` of `signal` to `pid`.
  pub(super) fn send(pid: u32, signal: &str) -> bool {
    let (Ok(pid), Some(number)) = (libc::pid_t::try_from(pid), send_number(signal)) else {
      return false;
    };
    // SAFETY: kill takes plain values and no pointer; a pid that is no
    // process only makes it fail.
    unsafe { libc::kill(pid, number) == 0 }
  }

  /// How many streams of `signal` are open, for the tests.
  #[cfg(test)]
  pub(crate) fn open_streams(signal: libc::c_int) -> usize {
    let watches = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
    watches.get(&signal).map_or(0, |watch| watch.streams)
  }
}

#[cfg(all(test, unix))]
pub(crate) use unix::open_streams;

#[cfg(windows)]
mod win {
  use windows_sys::Win32::Foundation::CloseHandle;
  use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

  /// The exit code a process ended by `send` gets, as a killed one does
  /// under Node.
  const TERMINATED_EXIT_CODE: u32 = 1;

  /// End the process `pid` (TerminateProcess).
  pub(super) fn terminate(pid: u32) -> bool {
    // SAFETY: OpenProcess takes plain values and returns a handle or null.
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
      return false;
    }
    // SAFETY: `handle` is a process handle opened above with
    // PROCESS_TERMINATE, closed once below.
    let ended = unsafe { TerminateProcess(handle, TERMINATED_EXIT_CODE) } != 0;
    // SAFETY: as above; the handle is not used after.
    unsafe { CloseHandle(handle) };
    ended
  }
}
