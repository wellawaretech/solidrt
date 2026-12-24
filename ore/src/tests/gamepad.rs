use crate::gamepad::{GamepadCommand, Gamepads, PressLatch};

#[test]
fn a_down_and_an_up_in_one_read_give_one_pressed_snapshot_then_a_released_one() {
  let mut latch = PressLatch::default();
  latch.press(0, "south");
  // The level reads "released": the up came out of the same read.
  let mut first = Vec::new();
  assert!(latch.merge(0, &mut first), "the table stays dirty for the release");
  assert_eq!(first, vec!["south"]);
  let mut second = Vec::new();
  assert!(!latch.merge(0, &mut second), "the release needs no third snapshot");
  assert!(second.is_empty());
}

#[test]
fn a_press_still_held_is_reported_once_and_keeps_nothing_dirty() {
  let mut latch = PressLatch::default();
  latch.press(0, "south");
  latch.press(0, "south");
  let mut buttons = vec!["south"];
  assert!(!latch.merge(0, &mut buttons), "the level carries the press");
  assert_eq!(buttons, vec!["south"]);
}

#[test]
fn presses_stay_with_their_slot() {
  let mut latch = PressLatch::default();
  latch.press(1, "east");
  let mut first = Vec::new();
  assert!(!latch.merge(0, &mut first));
  assert!(first.is_empty());
  let mut second = Vec::new();
  assert!(latch.merge(1, &mut second));
  assert_eq!(second, vec!["east"]);
}

#[test]
fn a_pad_that_is_gone_takes_its_presses_with_it() {
  let mut latch = PressLatch::default();
  latch.press(0, "north");
  latch.forget(0);
  let mut buttons = Vec::new();
  assert!(!latch.merge(0, &mut buttons));
  assert!(buttons.is_empty());
}

// The back levels of a physical pad alone (`PressLatch::back_edge`).
const PHYSICAL: (bool, bool) = (true, false);
const RELEASED: (bool, bool) = (false, false);

fn back_edge(latch: &mut PressLatch, (physical, synthetic): (bool, bool)) -> bool {
  latch.back_edge(physical, synthetic)
}

#[test]
fn a_short_back_press_is_one_edge() {
  let mut latch = PressLatch::default();
  latch.press_back();
  assert!(back_edge(&mut latch, RELEASED), "the latched press is an edge with the level up again");
  assert!(!back_edge(&mut latch, RELEASED), "the edge fires once");
}

#[test]
fn a_held_back_is_one_edge_and_a_press_between_two_reads_is_another() {
  let mut latch = PressLatch::default();
  latch.press_back();
  assert!(back_edge(&mut latch, PHYSICAL));
  assert!(!back_edge(&mut latch, PHYSICAL), "holding is one request");
  // Released and pressed again between two reads: the level never fell.
  latch.release_back();
  latch.press_back();
  assert!(back_edge(&mut latch, PHYSICAL), "the second press is a second request");
}

#[test]
fn a_back_already_held_is_an_edge_by_its_level() {
  let mut latch = PressLatch::default();
  assert!(back_edge(&mut latch, PHYSICAL), "a pad that connects with back held");
  assert!(!back_edge(&mut latch, PHYSICAL));
  assert!(!back_edge(&mut latch, RELEASED));
}

// SDL sets the level before it queues the down event (on Android, on the
// Java thread), so a read can find the level of a press whose event comes
// out of the next wait.
#[test]
fn a_rise_then_the_late_down_event_is_one_edge() {
  let mut latch = PressLatch::default();
  assert!(back_edge(&mut latch, PHYSICAL), "the rise");
  latch.press_back();
  assert!(!back_edge(&mut latch, PHYSICAL), "the late down event is the same press");
  latch.release_back();
  assert!(!back_edge(&mut latch, RELEASED));
}

#[test]
fn a_rise_then_an_up_and_a_down_is_two_edges() {
  let mut latch = PressLatch::default();
  assert!(back_edge(&mut latch, PHYSICAL), "the rise");
  // The press's own late down, then a release and a press again, all
  // before the next read: the level never fell.
  latch.press_back();
  latch.release_back();
  latch.press_back();
  assert!(back_edge(&mut latch, PHYSICAL), "the press after the up is a second request");
  assert!(!back_edge(&mut latch, PHYSICAL));
}

#[test]
fn a_latched_press_then_its_level_is_one_edge() {
  let mut latch = PressLatch::default();
  latch.press_back();
  assert!(back_edge(&mut latch, PHYSICAL), "the latched press");
  assert!(!back_edge(&mut latch, PHYSICAL), "its level is no second request");
  // The latch took that press's event: the next press is latched again.
  latch.release_back();
  assert!(!back_edge(&mut latch, RELEASED));
  latch.press_back();
  assert!(back_edge(&mut latch, RELEASED), "a short press after it");
}

// On Android a mapped pad whose mapping has Back sends two down events for
// one press (the gamepad button's, then the joystick button's), and the
// drain can split them over two turns.
#[test]
fn two_down_events_of_one_press_split_over_two_turns_are_one_edge() {
  let mut latch = PressLatch::default();
  latch.press_back();
  assert!(back_edge(&mut latch, PHYSICAL), "the first down event");
  latch.press_back();
  assert!(!back_edge(&mut latch, PHYSICAL), "the second down event is the same press");
  // Released and pressed again between two reads, two events each.
  latch.release_back();
  latch.release_back();
  latch.press_back();
  latch.press_back();
  assert!(back_edge(&mut latch, PHYSICAL), "the press after the ups is a second request");
}

#[test]
fn two_downs_and_two_ups_in_one_drain_are_one_edge() {
  let mut latch = PressLatch::default();
  latch.press_back();
  latch.press_back();
  latch.release_back();
  latch.release_back();
  assert!(back_edge(&mut latch, RELEASED), "the short press");
  assert!(!back_edge(&mut latch, RELEASED), "the edge fires once");
}

// A synthetic pad has no events: its rise marks nothing, so a short
// physical press after it is still latched.
#[test]
fn a_synthetic_rise_leaves_the_next_physical_press_latched() {
  let mut latch = PressLatch::default();
  assert!(latch.back_edge(false, true), "the synthetic rise");
  assert!(!back_edge(&mut latch, RELEASED));
  latch.press_back();
  assert!(back_edge(&mut latch, RELEASED), "the short physical press");
}

#[test]
fn the_mute_clears_the_latch_and_keeps_the_back_level() {
  let mut latch = PressLatch::default();
  latch.press(0, "south");
  latch.press_back();
  latch.clear();
  let mut buttons = Vec::new();
  assert!(!latch.merge(0, &mut buttons));
  assert!(buttons.is_empty());
  assert!(!back_edge(&mut latch, RELEASED), "the mute dropped the back press");
  // A back held across the mute is no edge when it lifts.
  assert!(back_edge(&mut latch, PHYSICAL));
  latch.clear();
  assert!(!back_edge(&mut latch, PHYSICAL));
}

// The mute keeps a press the level reported: its late down event is still
// that press, and its up still ends it.
#[test]
fn the_mute_keeps_a_press_the_level_reported() {
  let mut latch = PressLatch::default();
  assert!(back_edge(&mut latch, PHYSICAL), "the rise");
  latch.clear();
  latch.press_back();
  assert!(!back_edge(&mut latch, PHYSICAL), "the late down event is the same press");
  latch.release_back();
  latch.press_back();
  assert!(back_edge(&mut latch, PHYSICAL), "a new press after the up");
}

#[test]
fn a_synthetic_back_is_read_by_its_level_and_passes_the_mute() {
  let mut pads = Gamepads::synthetic();
  pads.apply(GamepadCommand::Connect { slot: None, name: "test pad".to_string() }).expect("a free slot");
  let press = |pads: &mut Gamepads, buttons: Vec<&'static str>| {
    pads.apply(GamepadCommand::Set { slot: 0, buttons, axes: Vec::new() }).expect("the synthetic pad");
  };
  press(&mut pads, vec!["back"]);
  assert!(pads.take_back_edge());
  assert!(!pads.take_back_edge(), "holding is one request");
  press(&mut pads, Vec::new());
  assert!(!pads.take_back_edge());
  pads.set_muted(true);
  press(&mut pads, vec!["back"]);
  assert!(pads.take_back_edge(), "the dev tools' own back passes the mute");
  let snapshot = pads.take_snapshot_if_dirty().expect("the press is news");
  let state = snapshot[0].as_ref().expect("the pad in slot 0");
  assert_eq!(state.buttons, vec!["back"], "a synthetic pad passes the mute");
  assert!(pads.take_snapshot_if_dirty().is_none(), "nothing is latched for a synthetic pad");
}
