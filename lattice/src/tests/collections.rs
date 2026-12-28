// The moment of a garbage collection (collections.rs): at rest, or at the
// headroom.

use std::time::{Duration, Instant};

use alloy::AlloyEvent;
use flux::heap::CollectionCause;
use ore::input::{Modifiers, PointerType};

use crate::collections::{Activity, CollectionSchedule, Pressed};
use crate::policy::{GarbageCollection, DEFAULT_GARBAGE_COLLECTION};

const MIB: usize = 1024 * 1024;
// Growth past what a collection at rest is worth, under the headroom.
const GROWN: usize = 6 * MIB;
// One refresh at 60 Hz.
const FRAME: Duration = Duration::from_millis(16);
// Longer than the rest the schedule waits for.
const LONG: Duration = Duration::from_millis(250);

const BUSY: Activity = Activity { busy: true, grown: GROWN, live: true };
const STILL: Activity = Activity { busy: false, grown: GROWN, live: true };

#[test]
fn a_rest_collects_once_it_lasted() {
  let start = Instant::now();
  let mut schedule = CollectionSchedule::new(start - LONG);
  let policy = DEFAULT_GARBAGE_COLLECTION;
  assert_eq!(schedule.due(start, BUSY, policy), None);
  assert_eq!(schedule.due(start + FRAME, STILL, policy), None, "one still frame is no rest");
  assert_eq!(schedule.due(start + LONG, STILL, policy), Some(CollectionCause::Rest));
}

#[test]
fn an_engine_that_just_started_is_not_at_rest() {
  let start = Instant::now();
  let mut schedule = CollectionSchedule::new(start);
  assert_eq!(schedule.due(start + FRAME, STILL, DEFAULT_GARBAGE_COLLECTION), None);
}

#[test]
fn a_demand_or_a_press_starts_the_rest_over() {
  let start = Instant::now();
  let mut schedule = CollectionSchedule::new(start);
  let policy = DEFAULT_GARBAGE_COLLECTION;
  schedule.due(start, BUSY, policy);
  assert_eq!(schedule.due(start + LONG, BUSY, policy), None);
  assert_eq!(schedule.due(start + LONG + FRAME, STILL, policy), None);
  assert_eq!(schedule.due(start + LONG + LONG, STILL, policy), Some(CollectionCause::Rest));
}

#[test]
fn a_small_growth_is_not_worth_a_collection_at_rest() {
  let mut schedule = CollectionSchedule::new(Instant::now() - LONG);
  assert_eq!(schedule.due(Instant::now(), Activity { grown: MIB, ..STILL }, DEFAULT_GARBAGE_COLLECTION), None);
}

#[test]
fn an_app_that_never_rests_collects_past_the_headroom() {
  let mut schedule = CollectionSchedule::new(Instant::now() - LONG);
  let headroom = DEFAULT_GARBAGE_COLLECTION.headroom.expect("the default is bounded");
  let at = |grown| Activity { grown, ..BUSY };
  let now = Instant::now();
  assert_eq!(schedule.due(now, at(headroom), DEFAULT_GARBAGE_COLLECTION), None);
  assert_eq!(schedule.due(now, at(headroom + 1), DEFAULT_GARBAGE_COLLECTION), Some(CollectionCause::Headroom));
}

#[test]
fn a_stepped_run_collects_for_the_headroom_alone() {
  let mut schedule = CollectionSchedule::new(Instant::now() - LONG);
  let stepped = Activity { live: false, ..STILL };
  assert_eq!(schedule.due(Instant::now(), stepped, DEFAULT_GARBAGE_COLLECTION), None);
  let past = Activity { grown: usize::MAX, ..stepped };
  assert_eq!(schedule.due(Instant::now(), past, DEFAULT_GARBAGE_COLLECTION), Some(CollectionCause::Headroom));
}

#[test]
fn an_app_can_take_both_moments_away() {
  let mut schedule = CollectionSchedule::new(Instant::now() - LONG);
  let manual = GarbageCollection { at_rest: false, headroom: None };
  let past = Activity { grown: usize::MAX, ..STILL };
  assert_eq!(schedule.due(Instant::now(), past, manual), None);
}

#[test]
fn a_finger_or_a_button_that_is_down_is_pressed() {
  let (x, y, modifiers) = (0.0, 0.0, Modifiers::default());
  let down =
    |pointer_id, pointer_type, button| AlloyEvent::PointerDown { pointer_id, pointer_type, button, x, y, modifiers };
  let up =
    |pointer_id, pointer_type, button| AlloyEvent::PointerUp { pointer_id, pointer_type, button, x, y, modifiers };
  let mut pressed = Pressed::default();
  assert!(!pressed.any());
  pressed.note(&down(1, PointerType::Touch, 0));
  pressed.note(&down(2, PointerType::Touch, 0));
  pressed.note(&up(1, PointerType::Touch, 0));
  assert!(pressed.any(), "the second finger");
  pressed.note(&AlloyEvent::PointerCancel { pointer_id: 2, pointer_type: PointerType::Touch, x, y, modifiers });
  assert!(!pressed.any());
  pressed.note(&down(0, PointerType::Mouse, 0));
  pressed.note(&down(0, PointerType::Mouse, 2));
  pressed.note(&up(0, PointerType::Mouse, 0));
  assert!(pressed.any(), "the second button");
  pressed.note(&up(0, PointerType::Mouse, 2));
  assert!(!pressed.any());
}

// The schedule on an engine: garbage waits while the app has work and for the
// rest after it, and goes once.
#[test]
fn an_engine_at_rest_is_collected_once() {
  use crate::collections::{install, run, REST};
  use std::sync::atomic::{AtomicUsize, Ordering};
  use std::sync::Arc;

  // Cycles of a few KB each, more than REST_GROWTH together.
  const GARBAGE: &str = "for (let i = 0; i < 1000; i++) { let a = { data: new Array(1000).fill(i) }; a.self = a }";
  let policy = DEFAULT_GARBAGE_COLLECTION;
  let engine = flux::FluxEngine::builder().heap_headroom(policy.headroom_bytes()).plugin(|ctx| install(&ctx)).build();
  let steps = Arc::new(AtomicUsize::new(0));
  let done = steps.clone();
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
  let local = tokio::task::LocalSet::new();
  runtime.block_on(local.run_until(engine.eval_module_or(
    flux::ENTRY_MODULE.to_string(),
    flux::ModuleCode::Source(GARBAGE.to_string()),
    move |ctx, _| {
      let collections = || flux::heap::stats(&ctx).collections;
      let before = collections();
      run(&ctx, true, true, policy);
      run(&ctx, false, true, policy);
      assert_eq!(collections(), before, "work, and a still frame right after it");
      std::thread::sleep(REST);
      run(&ctx, false, false, policy);
      assert_eq!(collections(), before, "app time stands still");
      run(&ctx, true, true, policy);
      assert_eq!(collections(), before, "work again");
      std::thread::sleep(REST);
      run(&ctx, false, true, policy);
      assert_eq!(collections(), before + 1, "at rest");
      run(&ctx, false, true, policy);
      assert_eq!(collections(), before + 1, "nothing left to collect");
      done.store(1, Ordering::Relaxed);
    },
    |_| {},
  )));
  assert_eq!(steps.load(Ordering::Relaxed), 1, "the checks ran");
}
