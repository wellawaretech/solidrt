// The frame threads' placement (frame_threads.rs): who is placed when, over
// a recorder in the OS call's place.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use crate::frame_threads::{FramePlacement, FrameThreads, Role, REPLACE_INTERVAL};
use ore::threads::{Cores, ThreadRef};

thread_local! {
  // The placements asked for since the last read, and what the OS answers.
  static ASKED: RefCell<Vec<Cores>> = const { RefCell::new(Vec::new()) };
  static TAKEN: Cell<bool> = const { Cell::new(true) };
}

fn record(_: ThreadRef, cores: Cores) -> bool {
  ASKED.with_borrow_mut(|asked| asked.push(cores));
  TAKEN.get()
}

fn asked() -> Vec<Cores> {
  ASKED.take()
}

// Two threads of the test: their ids differ, and nothing is placed for real.
fn two_threads() -> (ThreadRef, ThreadRef) {
  let other = std::thread::spawn(ThreadRef::current).join().expect("the thread names itself");
  (ThreadRef::current(), other)
}

#[test]
fn every_thread_follows_the_placement() {
  let (ui, raster) = two_threads();
  let now = Instant::now();
  let mut threads = FrameThreads::new(record);
  threads.register(Role::Ui, ui, now);
  assert_eq!(asked(), [], "the OS places a thread until told");
  assert_eq!(threads.set(FramePlacement::FastCores, now), FramePlacement::FastCores);
  assert_eq!(asked(), [Cores::Fast]);
  threads.register(Role::Raster, raster, now);
  assert_eq!(asked(), [Cores::Fast, Cores::Fast], "a late thread takes the placement in force");
  assert_eq!(threads.set(FramePlacement::Os, now), FramePlacement::Os);
  assert_eq!(asked(), [Cores::All, Cores::All]);
}

#[test]
fn a_new_run_in_the_process_replaces_the_threads_of_the_last() {
  let (old, new) = two_threads();
  let now = Instant::now();
  let mut threads = FrameThreads::new(record);
  threads.set(FramePlacement::FastCores, now);
  threads.register(Role::Ui, old, now);
  threads.register(Role::Ui, new, now);
  asked();
  threads.set(FramePlacement::FastCores, now);
  assert_eq!(asked(), [Cores::Fast], "one thread has the role");
  threads.remove(Role::Ui, old);
  threads.set(FramePlacement::FastCores, now);
  assert_eq!(asked(), [Cores::Fast], "the old one's end does not take the new one's slot");
  threads.remove(Role::Ui, new);
  threads.set(FramePlacement::FastCores, now);
  assert_eq!(asked(), [], "a thread that ended is not placed: its id may be another's");
}

#[test]
fn the_placement_is_renewed_when_it_is_old() {
  let mut threads = FrameThreads::new(record);
  let start = Instant::now();
  threads.register(Role::Ui, ThreadRef::current(), start);
  threads.set(FramePlacement::FastCores, start);
  asked();
  assert!(!threads.renew(start + REPLACE_INTERVAL / 2));
  assert_eq!(asked(), []);
  assert!(!threads.renew(start + REPLACE_INTERVAL), "the same outcome is no news");
  assert_eq!(asked(), [Cores::Fast]);
  threads.renew(start + REPLACE_INTERVAL * 3 / 2);
  assert_eq!(asked(), [], "the interval counts from the renewal");
  threads.set(FramePlacement::Os, start);
  asked();
  threads.renew(start + REPLACE_INTERVAL * 4);
  assert_eq!(asked(), [], "the OS's own placement needs no renewal");
}

#[test]
fn a_refusal_is_told_and_tried_again_at_once() {
  let mut threads = FrameThreads::new(record);
  let now = Instant::now();
  threads.register(Role::Ui, ThreadRef::current(), now);
  TAKEN.set(false);
  assert_eq!(threads.set(FramePlacement::FastCores, now), FramePlacement::Os);
  assert!(!threads.renew(now), "still refused");
  TAKEN.set(true);
  assert!(threads.renew(now), "no wait for the interval");
  assert_eq!(threads.outcome(), FramePlacement::FastCores);
  assert!(!threads.renew(now), "told once");
  TAKEN.set(false);
  assert!(threads.renew(now + REPLACE_INTERVAL));
  assert_eq!(threads.outcome(), FramePlacement::Os);
}

#[test]
fn a_refusal_to_a_late_thread_is_news() {
  let (ui, raster) = two_threads();
  let now = Instant::now();
  let mut threads = FrameThreads::new(record);
  threads.register(Role::Ui, ui, now);
  assert_eq!(threads.set(FramePlacement::FastCores, now), FramePlacement::FastCores);
  TAKEN.set(false);
  threads.register(Role::Raster, raster, now);
  assert_eq!(threads.outcome(), FramePlacement::Os, "a read does not wait for the news");
  assert!(threads.renew(now), "the embedder has not heard it");
}
