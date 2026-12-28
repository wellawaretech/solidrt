mod app_entry;
mod audio;
mod availability;
mod camera;
mod child;
mod clipboard;
mod content;
mod crash;
#[cfg(feature = "window")]
mod density;
#[cfg(feature = "window")]
mod dialog;
mod discovery;
mod discovery_names;
mod discovery_routes;
mod file_id;
mod file_private;
mod file_replace;
mod folders;
mod gamepad;
#[cfg(feature = "window")]
mod gl_surface;
mod haptics;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod idle;
mod input;
mod lifecycle;
mod link;
mod locale;
mod notify;
mod permission;
mod platform;
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios")))]
mod portal;
mod power;
mod share;
mod signal;
mod threads;
mod time;
mod timezone;
mod video_codec;
mod wake;
#[cfg(feature = "window")]
mod window;

use std::sync::{Mutex, MutexGuard, PoisonError};

// The availability table is process-wide and the tests run in parallel:
// a test that sets a facility's state, or that depends on it, holds this
// for its whole run.
static FACTS: Mutex<()> = Mutex::new(());

pub(crate) fn facts_lock() -> MutexGuard<'static, ()> {
  FACTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A fresh directory for one test, named for it and the process, removed
/// with everything in it when dropped.
pub(crate) struct TempDir(std::path::PathBuf);

impl TempDir {
  pub(crate) fn new(tag: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("ore-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the test directory");
    TempDir(dir)
  }
}

impl std::ops::Deref for TempDir {
  type Target = std::path::Path;
  fn deref(&self) -> &std::path::Path {
    &self.0
  }
}

impl Drop for TempDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

/// Make a symlink at `link` to `target`; false where this run may not (a
/// privilege Windows asks for), and the case is not checked. In CI, which
/// has the privilege, that is a failure.
pub(crate) fn symlink(target: &std::path::Path, link: &std::path::Path) -> bool {
  use std::io::Write;
  #[cfg(unix)]
  let made = std::os::unix::fs::symlink(target, link);
  #[cfg(windows)]
  let made = std::os::windows::fs::symlink_file(target, link);
  match made {
    Ok(()) => true,
    Err(e) if cfg!(windows) && std::env::var_os("CI").is_none() => {
      // Not `eprintln`, which the harness keeps back from a passing test.
      let line = format!("no symlink in this run ({e}): the case is not checked\n");
      let _ = std::io::stderr().write_all(line.as_bytes());
      false
    }
    Err(e) => panic!("symlink: {e}"),
  }
}
