// navigator.share's flow past the JS surface: the sheet is claimed before
// a File is written, so a share the platform refuses writes nothing, and
// a recorded share writes its Files to the runtime's folder in the cache.

use forge::blob::Blob;
use forge::share::SHARE_STAGING_DIR;
use ore::share::{Session, ShareError};

use crate::standards_plugins::share::{share_files, Failure, ShareFile, Unlocated};

// A cache folder of its own for the test, removed with it.
struct Cache(std::path::PathBuf);

impl Cache {
  fn new(tag: &str) -> Cache {
    let dir = std::env::temp_dir().join(format!("flux-share-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the cache folder");
    Cache(dir)
  }
}

impl Drop for Cache {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

fn in_memory(name: &str) -> Unlocated {
  let file =
    ShareFile { blob: Blob::from_bytes(&b"bytes"[..]), name: name.to_string(), mime: "text/plain".to_string() };
  Unlocated { title: None, text: None, url: None, files: vec![file] }
}

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
  tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime").block_on(future)
}

#[cfg(not(target_os = "android"))]
#[test]
fn a_share_the_platform_cannot_show_writes_nothing() {
  let cache = Cache::new("refused");
  let session = Session::new();
  let result = run(share_files(&session, session.reserve(), in_memory("notes.txt"), Some(cache.0.clone())));
  assert!(matches!(result, Err(Failure::Share(ShareError::Unavailable))));
  assert!(!cache.0.join(SHARE_STAGING_DIR).exists());
  // Logged all the same, the File that was not written with no path.
  let requested = session.requested();
  assert_eq!(requested.len(), 1);
  assert_eq!((requested[0].files[0].location.as_str(), requested[0].files[0].name.as_str()), ("", "notes.txt"));
}

#[test]
fn a_recorded_share_writes_its_files_to_the_runtime_s_folder() {
  let cache = Cache::new("recorded");
  let session = Session::new();
  session.set_record_only();
  let result = run(share_files(&session, session.reserve(), in_memory("notes.txt"), Some(cache.0.clone())));
  assert!(result.is_ok());
  let location = session.requested()[0].files[0].location.clone();
  assert!(location.starts_with(&*cache.0.join(SHARE_STAGING_DIR).to_string_lossy()));
  assert!(location.ends_with("notes.txt"));
  assert_eq!(std::fs::read(&location).expect("the written file"), b"bytes");
  assert_eq!(session.requested()[0].files[0].mime, "text/plain");
}
