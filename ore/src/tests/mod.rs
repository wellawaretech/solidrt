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
