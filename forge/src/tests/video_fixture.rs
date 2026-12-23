// What the video tests share: the keyframe fixture, its frame interval,
// the lock that takes a poisoned mutex as it stands, a reader opened on a
// fixture and the wait for a state.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::source::Source;
use crate::video::reader::Reader;

/// How long to wait for the reader or the worker to reach a state.
pub(super) const PATIENCE: Duration = Duration::from_secs(10);
/// The fixtures' frame interval (25 fps).
pub(super) const FRAME_US: i64 = 40_000;
/// How long a wait sleeps between two looks at the state.
const POLL: Duration = Duration::from_millis(1);

// 4 s of ffmpeg testsrc2 160x120 at 25 fps, no audio, a keyframe every
// second: 100 frames, seekable.
pub(super) fn kf_path() -> String {
  concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/data/video_kf.webm").to_string()
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
  m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn open_reader(spec: &str) -> Reader {
  let source = Source::parse(spec).expect("a path or URL");
  let (reader, opened) = Reader::open(Box::new(move || source.open("forge-test", None)));
  opened.blocking_recv().expect("the reader answers the open").expect("open");
  reader
}

/// Wait up to PATIENCE for `done`, failing the test with `what`.
pub(super) fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
  let deadline = Instant::now() + PATIENCE;
  while !done() {
    assert!(Instant::now() < deadline, "timed out waiting for {what}");
    thread::sleep(POLL);
  }
}
