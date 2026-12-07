use std::sync::atomic::AtomicU8;
use std::sync::{Arc, Mutex};

use crate::lifecycle::{dedupe, BackgroundTask, SuspendHold, TaskId, Transition};

// A platform task that records its begins and ends and keeps the
// expiration closure for the test to call.
#[derive(Default)]
struct FakeTask {
  refuse: bool,
  begins: Mutex<usize>,
  ends: Mutex<Vec<usize>>,
  expire: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

const FAKE_ID: usize = 7;

impl FakeTask {
  fn ends(&self) -> Vec<usize> {
    self.ends.lock().expect("fake task ends").clone()
  }

  fn expire(&self) {
    let expire = self.expire.lock().expect("fake task expire").take().expect("an expiration handler");
    expire();
  }
}

impl BackgroundTask for FakeTask {
  fn begin(&self, on_expire: Box<dyn Fn() + Send + Sync>) -> Option<TaskId> {
    *self.begins.lock().expect("fake task begins") += 1;
    if self.refuse {
      return None;
    }
    *self.expire.lock().expect("fake task expire") = Some(on_expire);
    Some(TaskId(FAKE_ID))
  }

  fn end(&self, id: TaskId) {
    self.ends.lock().expect("fake task ends").push(id.0);
  }
}

#[test]
fn last_clone_drop_ends_once() {
  let task = Arc::new(FakeTask::default());
  let hold = SuspendHold::take_with(task.clone());
  assert_eq!(*task.begins.lock().expect("begins"), 1);
  let clone = hold.clone();
  drop(hold);
  assert!(task.ends().is_empty(), "a live clone keeps the assertion");
  drop(clone);
  assert_eq!(task.ends(), vec![FAKE_ID]);
}

#[test]
fn expire_then_drop_ends_once() {
  let task = Arc::new(FakeTask::default());
  let hold = SuspendHold::take_with(task.clone());
  assert!(!hold.expired());
  task.expire();
  assert!(hold.expired());
  assert_eq!(task.ends(), vec![FAKE_ID]);
  drop(hold);
  assert_eq!(task.ends(), vec![FAKE_ID]);
}

#[test]
fn drop_then_expire_ends_once() {
  let task = Arc::new(FakeTask::default());
  let hold = SuspendHold::take_with(task.clone());
  drop(hold);
  assert_eq!(task.ends(), vec![FAKE_ID]);
  task.expire();
  assert_eq!(task.ends(), vec![FAKE_ID]);
}

#[test]
fn refused_begin_drops_without_end() {
  let task = Arc::new(FakeTask { refuse: true, ..FakeTask::default() });
  let hold = SuspendHold::take_with(task.clone());
  assert!(!hold.expired());
  drop(hold);
  assert!(task.ends().is_empty());
}

// Run `transitions` through one dedupe state; the delivered ones.
fn delivered(transitions: &[Transition]) -> Vec<Transition> {
  let last = AtomicU8::new(0);
  transitions.iter().copied().filter(|t| dedupe(&last, *t)).collect()
}

#[test]
fn ios_double_send_is_delivered_once() {
  use Transition::*;
  // SDL's scene delegate and its notification observer both send each.
  let sent = [WillBackground, WillBackground, DidBackground, DidBackground, DidForeground, DidForeground];
  assert_eq!(delivered(&sent), vec![WillBackground, DidBackground, DidForeground]);
}

#[test]
fn late_will_background_after_did_is_dropped() {
  use Transition::*;
  assert_eq!(delivered(&[WillBackground, DidBackground, WillBackground]), vec![WillBackground, DidBackground]);
}

#[test]
fn control_center_sequence_passes() {
  use Transition::*;
  // Resign-active, active again, resign-active again: every one delivered.
  let sent = [WillBackground, DidForeground, WillBackground];
  assert_eq!(delivered(&sent), sent.to_vec());
}

#[test]
fn terminating_is_never_dropped() {
  use Transition::*;
  assert_eq!(delivered(&[Terminating, Terminating]), vec![Terminating, Terminating]);
}

#[test]
fn a_cancelled_return_delivers_no_second_background() {
  use Transition::*;
  // In the background, the return starts (WILL_ENTER_FOREGROUND, not
  // watched) and is cancelled: the app was never active in between, so no
  // second background is due.
  assert_eq!(delivered(&[WillBackground, DidBackground, DidBackground]), vec![WillBackground, DidBackground]);
}

#[test]
fn the_launch_foreground_is_delivered_once_and_a_background_follows() {
  use Transition::*;
  // iOS sends DID_ENTER_FOREGROUND at launch, twice like every transition.
  assert_eq!(delivered(&[DidForeground, DidForeground, WillBackground]), vec![DidForeground, WillBackground]);
}
