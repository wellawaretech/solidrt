// gl/timing.rs: the frame's timer span as pure state (`Span`), the queries
// in flight (`SpanQueue`, over plain numbers for query handles), and the
// fold of retired spans into a frame figure (`FrameFold`), with no GL
// context.

use crate::gl::{FrameExec, FrameFold, Span, SpanQueue, Timed};

// A query maker over plain numbers, counting up from 1.
fn maker(next: &mut u32) -> impl FnMut() -> Option<u32> + '_ {
  move || {
    *next += 1;
    Some(*next)
  }
}

#[test]
fn a_frame_opens_its_span_and_closes_it() {
  let (span, issue) = Span::Idle.frame_begins(true);
  assert_eq!((span, issue), (Span::Frame, true));
  assert_eq!(span.frame_ends(), (Span::Idle, true));
}

#[test]
fn a_pass_inside_a_frame_span_is_not_timed() {
  for open in [Span::Frame, Span::Held] {
    let (span, issue) = open.pass_begins(true);
    assert_eq!((span, issue), (open, false), "a pass begins inside {open:?}");
    // Its end closes nothing: the frame's span stays open.
    let (span, issue) = span.pass_ends();
    assert_eq!((span, issue), (open, false), "a pass ends inside {open:?}");
  }
}

#[test]
fn a_pass_with_no_span_open_is_timed() {
  let (span, issue) = Span::Idle.pass_begins(true);
  assert_eq!((span, issue), (Span::Pass, true));
  assert_eq!(span.pass_ends(), (Span::Idle, true));
  // Not timeable (no timer, queue full): nothing opens, nothing closes.
  assert_eq!(Span::Idle.pass_begins(false), (Span::Idle, false));
  assert_eq!(Span::Idle.pass_ends(), (Span::Idle, false));
}

#[test]
fn a_frame_end_closes_nothing_while_a_pass_is_open() {
  assert_eq!(Span::Pass.frame_ends(), (Span::Pass, false));
  assert_eq!(Span::Pass.frame_begins(true), (Span::Pass, false));
}

#[test]
fn a_held_frame_issues_nothing() {
  let held = Span::Idle.held();
  assert_eq!(held, Span::Held);
  assert_eq!(held.frame_ends(), (Span::Idle, false));
  // A frame that cannot be timed is held the same way.
  assert_eq!(Span::Idle.frame_begins(false), (Span::Held, false));
}

#[test]
fn the_frame_figure_is_its_span_and_the_cadence_term_adds_the_passes() {
  let mut fold = FrameFold::default();
  fold.pass(300);
  fold.pass(200);
  assert_eq!(fold.frame(1_250), Some(FrameExec { frame_micros: 1_250, with_passes_micros: 1_750 }));
  // The next frame starts empty.
  assert_eq!(fold.frame(40), Some(FrameExec { frame_micros: 40, with_passes_micros: 40 }));
}

#[test]
fn a_dropped_span_gives_no_figure_and_the_next_frame_is_whole() {
  let mut fold = FrameFold::default();
  fold.pass(100);
  fold.spoil();
  assert_eq!(fold.frame(50), None);
  fold.pass(10);
  assert_eq!(fold.frame(30), Some(FrameExec { frame_micros: 30, with_passes_micros: 40 }));
}

#[test]
fn a_reset_drops_stale_passes() {
  let mut fold = FrameFold::default();
  fold.pass(5_000);
  fold.reset();
  // The frame in progress had spans voided: it reports nothing.
  assert_eq!(fold.frame(100), None);
  // The passes from before the reset never reach a later frame.
  fold.pass(1);
  assert_eq!(fold.frame(3), Some(FrameExec { frame_micros: 3, with_passes_micros: 4 }));
}

#[test]
fn a_timed_frame_books_one_span_as_the_frame() {
  let mut next = 0;
  let mut q = SpanQueue::new();
  let frame = q.begin_frame(true, maker(&mut next)).expect("a timed frame");
  q.opened(frame, Timed::Frame);
  // A pass inside the frame takes no query and ends nothing.
  assert_eq!(q.begin_pass(true, maker(&mut next)), None);
  assert!(!q.end_pass());
  assert!(q.end_frame(), "the frame span is ended");
  assert_eq!(q.booked(), vec![Timed::Frame]);
  q.retire_front().expect("the frame retires");
  assert_eq!(q.free_count(), 1, "its query goes back");
}

#[test]
fn a_frame_without_a_query_is_held_and_ends_nothing() {
  let mut q: SpanQueue<u32> = SpanQueue::new();
  assert_eq!(q.begin_frame(true, || None), None);
  assert!(!q.end_frame(), "a held frame ends nothing");
  assert!(q.booked().is_empty());
}

#[test]
fn a_disjoint_read_voids_the_spans_in_flight() {
  let mut next = 0;
  let mut q = SpanQueue::new();
  let pass = q.begin_pass(true, maker(&mut next)).expect("a timed pass");
  q.opened(pass, Timed::Frame);
  assert!(q.end_pass());
  q.ended(Timed::Pass { target: 7 });
  q.void_pending();
  let retired = q.retire_front().expect("the pass retires");
  assert!(retired.void, "a span in flight at the disjoint read is void");
  assert_eq!(retired.what, Timed::Pass { target: 7 });
  // A span begun after the read is not.
  let later = q.begin_pass(true, maker(&mut next)).expect("a later pass");
  q.opened(later, Timed::Frame);
  assert!(!q.front().expect("in flight").void);
}

#[test]
fn passes_from_before_the_timestamps_armed_do_not_reach_a_later_frame() {
  let mut fold = FrameFold::default();
  // Passes retired unarmed; the timestamps then arm, and the frame span
  // issued before that retires into nothing.
  fold.pass(4_000);
  fold.harvest_begins(true, false);
  // A later rebind disarms them; the first frame after it starts whole.
  fold.harvest_begins(false, false);
  fold.pass(5);
  assert_eq!(fold.frame(20), Some(FrameExec { frame_micros: 20, with_passes_micros: 25 }));
}

#[test]
fn a_disjoint_sweep_unarmed_resets_the_fold() {
  let mut fold = FrameFold::default();
  fold.pass(700);
  fold.harvest_begins(false, true);
  assert_eq!(fold.frame(10), None, "the frame in progress reports nothing");
  // Armed, a disjoint sweep leaves no spoil behind.
  fold.harvest_begins(true, true);
  assert_eq!(fold.frame(10), Some(FrameExec { frame_micros: 10, with_passes_micros: 10 }));
}
