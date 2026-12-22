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
//! Windows: SIGINT (Ctrl+C, Ctrl+Break is not one) is the one signal.
//! tokio's console handler answers an event only while a receiver of it is
//! alive, else it hands the event to the next handler, the default one
//! (`STATUS_CONTROL_C_EXIT`), so each stream holds one receiver for its
//! whole life. SIGTERM does not exist on Windows; `open` refuses it.

/// Signal names with an OS watcher. Unknown names install no watcher (their
/// listeners simply never fire).
pub const KNOWN_SIGNALS: &[&str] = &["SIGINT", "SIGTERM", "SIGHUP", "SIGQUIT", "SIGUSR1", "SIGUSR2"];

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

  /// How many streams of `signal` are open, for the tests.
  #[cfg(test)]
  pub(crate) fn open_streams(signal: libc::c_int) -> usize {
    let watches = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
    watches.get(&signal).map_or(0, |watch| watch.streams)
  }
}

#[cfg(all(test, unix))]
pub(crate) use unix::open_streams;
