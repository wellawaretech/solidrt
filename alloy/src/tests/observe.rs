use super::layout::headless;
use crate::renderer::Size;
use crate::rendertree::composite::layout_phase;
use crate::rendertree::*;
use taffy::prelude::*;

// Observed nodes (tree/observe.rs): what a layout pass and a frame's motion
// did to the nodes whose handlers want it, and nothing about any other.

const ROW: f32 = 50.0;

fn listen(tree: &mut RenderTree, id: u64, bits: u32) {
  tree.set_event_interest(id, EventInterest(bits)).expect("known node");
}

fn set_height(tree: &mut RenderTree, id: u64, h: f32) {
  tree.edit(id, |el| {
    el.style_mut().expect("laid-out node").size.height = length(h);
    Damage::Layout
  });
}

fn set_display(tree: &mut RenderTree, id: u64, display: Display) {
  tree.edit(id, |el| {
    el.style_mut().expect("laid-out node").display = display;
    Damage::Layout
  });
}

fn row(tree: &mut RenderTree, id: u64) {
  tree.create_node(id, View::default().with_layout());
  let style = tree.node_mut(id).style_mut().expect("laid-out node");
  style.size = taffy::Size { width: length(100.0), height: length(ROW) };
  style.flex_shrink = 0.0;
}

struct Stage {
  tree: RenderTree,
  platform: PlatformContext,
  alloy: crate::Context,
}

impl Stage {
  // A 100x300 column of two rows: root(1) > rows 2 and 3.
  fn new() -> Self {
    let mut tree = RenderTree::new();
    row(&mut tree, 1);
    let root = tree.node_mut(1).style_mut().expect("root");
    root.size.height = length(300.0);
    root.flex_direction = FlexDirection::Column;
    for id in [2, 3] {
      row(&mut tree, id);
      tree.insert_node(1, id, None).expect("insert");
    }
    tree.root = Some(1);
    let platform = PlatformContext::new(Vec::new());
    platform.set_window_size(100.0, 300.0);
    Stage { tree, platform, alloy: headless() }
  }

  fn layout(&mut self) {
    layout_phase(&mut self.tree, &self.platform, &self.alloy);
  }

  // Lay out and report what there is to report.
  fn round(&mut self) -> Vec<Observation> {
    self.layout();
    let any = self.tree.has_observations();
    let found = self.tree.observations();
    assert_eq!(any, !found.is_empty(), "has_observations says whether there are any");
    for observation in &found {
      assert!(self.tree.report_observation(observation));
    }
    assert!(!self.tree.has_observations(), "reported once");
    found
  }
}

fn resize(node: u64, height: f32) -> Observation {
  Observation::Resize { node, size: Size::new(100.0, height) }
}

fn scroll(node: u64, y: f32) -> Observation {
  Observation::Scroll { node, offset: Vector::new(0.0, y) }
}

#[test]
fn the_first_layout_and_a_change_of_size_are_reported_and_a_move_is_not() {
  let mut s = Stage::new();
  listen(&mut s.tree, 3, EventInterest::RESIZE);
  assert!(!s.tree.has_observations(), "nothing is laid out yet");
  assert_eq!(s.round(), [resize(3, ROW)]);
  assert_eq!(s.round(), [], "nothing changed");
  // Row 2 pushes row 3 down: solved again, at the same size.
  set_height(&mut s.tree, 2, 80.0);
  assert_eq!(s.round(), []);
  set_height(&mut s.tree, 3, 70.0);
  assert_eq!(s.round(), [resize(3, 70.0)]);
}

#[test]
fn only_nodes_that_ask_are_reported() {
  let mut s = Stage::new();
  listen(&mut s.tree, 2, EventInterest::MOVE | EventInterest::SCROLL);
  assert_eq!(s.round(), []);
  set_height(&mut s.tree, 2, 80.0);
  set_height(&mut s.tree, 3, 80.0);
  assert_eq!(s.round(), []);
}

#[test]
fn a_node_that_asks_when_it_is_laid_out_hears_the_next_change() {
  let mut s = Stage::new();
  s.layout();
  listen(&mut s.tree, 2, EventInterest::RESIZE);
  assert_eq!(s.round(), []);
  // Solved again with its sibling, at the size it had when it asked.
  set_height(&mut s.tree, 3, 80.0);
  assert_eq!(s.round(), []);
  set_height(&mut s.tree, 2, 80.0);
  assert_eq!(s.round(), [resize(2, 80.0)]);
  // Another interest on top starts nothing over; dropping it ends it.
  listen(&mut s.tree, 2, EventInterest::RESIZE | EventInterest::DOWN);
  set_height(&mut s.tree, 2, 90.0);
  s.layout();
  listen(&mut s.tree, 2, EventInterest::DOWN);
  assert!(!s.tree.has_observations());
  assert_eq!(s.tree.observations(), []);
}

#[test]
fn a_size_that_changes_back_before_it_is_reported_is_no_change() {
  let mut s = Stage::new();
  listen(&mut s.tree, 2, EventInterest::RESIZE);
  s.round();
  set_height(&mut s.tree, 2, 80.0);
  s.layout();
  assert!(s.tree.has_observations());
  set_height(&mut s.tree, 2, ROW);
  assert_eq!(s.round(), []);
}

#[test]
fn a_hidden_node_is_not_reported_until_it_shows_with_another_size() {
  let mut s = Stage::new();
  listen(&mut s.tree, 2, EventInterest::RESIZE);
  assert_eq!(s.round(), [resize(2, ROW)]);
  set_display(&mut s.tree, 2, Display::None);
  assert_eq!(s.round(), []);
  set_display(&mut s.tree, 2, Display::Flex);
  assert_eq!(s.round(), [], "back at the size it had");
  set_display(&mut s.tree, 2, Display::None);
  set_height(&mut s.tree, 2, 80.0);
  assert_eq!(s.round(), []);
  set_display(&mut s.tree, 2, Display::Flex);
  assert_eq!(s.round(), [resize(2, 80.0)]);
}

#[test]
fn a_child_of_a_hidden_node_is_not_reported() {
  let mut s = Stage::new();
  row(&mut s.tree, 4);
  s.tree.insert_node(2, 4, None).expect("insert");
  listen(&mut s.tree, 4, EventInterest::RESIZE);
  set_display(&mut s.tree, 2, Display::None);
  assert_eq!(s.round(), []);
  set_display(&mut s.tree, 2, Display::Flex);
  assert_eq!(s.round(), [resize(4, ROW)]);
  // Hidden again, resized there, and back.
  set_display(&mut s.tree, 2, Display::None);
  s.layout();
  set_height(&mut s.tree, 4, 70.0);
  assert_eq!(s.round(), []);
  set_display(&mut s.tree, 2, Display::Flex);
  assert_eq!(s.round(), [resize(4, 70.0)]);
}

#[test]
fn a_node_taken_out_or_freed_after_the_layout_is_not_reported() {
  let mut s = Stage::new();
  for id in [2, 3] {
    listen(&mut s.tree, id, EventInterest::RESIZE | EventInterest::SCROLL);
  }
  s.layout();
  s.tree.shift_scroll(2, Vector::new(0.0, 5.0)).expect("a view");
  s.tree.shift_scroll(3, Vector::new(0.0, 5.0)).expect("a view");
  s.tree.detach_node(1, 2).expect("detach");
  s.tree.delete_node(1, 3).expect("delete");
  assert!(!s.tree.has_observations());
  assert_eq!(s.tree.observations(), []);
  // The one that comes back reports what it has then.
  s.tree.insert_node(1, 2, None).expect("insert");
  assert_eq!(s.round(), [scroll(2, 5.0), resize(2, ROW)]);
  // A new node under the freed one's id asked for nothing.
  row(&mut s.tree, 3);
  s.tree.insert_node(1, 3, None).expect("insert");
  s.tree.shift_scroll(3, Vector::new(0.0, 5.0)).expect("a view");
  assert_eq!(s.round(), []);
}

#[test]
fn a_node_that_a_handler_takes_out_is_not_told_and_hears_it_when_it_is_back() {
  let mut s = Stage::new();
  for id in [2, 3] {
    listen(&mut s.tree, id, EventInterest::RESIZE | EventInterest::SCROLL);
    s.tree.shift_scroll(id, Vector::new(0.0, 5.0)).expect("a view");
  }
  s.layout();
  let found = s.tree.observations();
  assert_eq!(found, [scroll(2, 5.0), scroll(3, 5.0), resize(2, ROW), resize(3, ROW)]);
  assert!(s.tree.report_observation(&found[0]));
  // The handler of row 2 takes row 3 out and stops listening to its size.
  s.tree.detach_node(1, 3).expect("detach");
  listen(&mut s.tree, 2, EventInterest::SCROLL);
  assert!(found[1..].iter().all(|o| !s.tree.report_observation(o)));
  assert!(!s.tree.has_observations());
  s.tree.insert_node(1, 3, None).expect("insert");
  assert_eq!(s.round(), [scroll(3, 5.0), resize(3, ROW)]);
}

#[test]
fn an_exiting_node_is_not_reported() {
  let mut s = Stage::new();
  listen(&mut s.tree, 2, EventInterest::RESIZE);
  s.round();
  s.tree.node_mut(2).lifecycle.exiting = true;
  set_height(&mut s.tree, 2, 80.0);
  assert_eq!(s.round(), []);
}

#[test]
fn a_scroll_offset_is_reported_when_it_moves_whatever_moves_it() {
  let mut s = Stage::new();
  listen(&mut s.tree, 2, EventInterest::SCROLL);
  assert_eq!(s.round(), [], "at zero from the start");
  s.tree.shift_scroll(2, Vector::new(0.0, 5.0)).expect("a view");
  assert!(!s.tree.layout_dirty(), "a scroll offset lays nothing out");
  assert_eq!(s.round(), [scroll(2, 5.0)]);
  s.tree.shift_scroll(2, Vector::new(0.0, 5.0)).expect("a view");
  s.tree.shift_scroll(2, Vector::new(0.0, -5.0)).expect("a view");
  assert_eq!(s.round(), [], "back where it was reported");
}

#[test]
fn an_offset_set_before_the_first_paint_is_reported_and_one_already_shown_is_not() {
  let mut s = Stage::new();
  for id in [2, 3] {
    s.tree.shift_scroll(id, Vector::new(0.0, 5.0)).expect("a view");
  }
  s.tree.node(3).lifecycle.painted.set(true);
  listen(&mut s.tree, 2, EventInterest::SCROLL);
  listen(&mut s.tree, 3, EventInterest::SCROLL);
  assert_eq!(s.round(), [scroll(2, 5.0)]);
}

#[test]
fn scrolls_come_before_sizes_each_in_creation_order() {
  let mut s = Stage::new();
  for id in [3, 2] {
    listen(&mut s.tree, id, EventInterest::RESIZE | EventInterest::SCROLL);
    s.tree.shift_scroll(id, Vector::new(0.0, 5.0)).expect("a view");
  }
  assert_eq!(s.round(), [scroll(2, 5.0), scroll(3, 5.0), resize(2, ROW), resize(3, ROW)]);
}

#[test]
fn the_layout_is_dirty_from_a_write_that_reaches_the_root_to_the_next_pass() {
  let mut s = Stage::new();
  assert!(s.tree.layout_dirty(), "never laid out");
  s.layout();
  assert!(!s.tree.layout_dirty());
  set_height(&mut s.tree, 2, 80.0);
  assert!(s.tree.layout_dirty());
  s.layout();
  assert!(!s.tree.layout_dirty());
  // A node that hangs on nothing lays nothing out.
  row(&mut s.tree, 9);
  set_height(&mut s.tree, 9, 80.0);
  assert!(!s.tree.layout_dirty());
}

#[test]
fn a_requested_layout_runs_and_changes_nothing() {
  let mut s = Stage::new();
  listen(&mut s.tree, 2, EventInterest::RESIZE);
  assert_eq!(s.round(), [resize(2, ROW)]);
  assert!(s.tree.request_layout(2));
  assert!(s.tree.layout_dirty());
  assert_eq!(s.round(), [], "the same size again");
  assert!(!s.tree.layout_dirty());
  assert!(!s.tree.request_layout(99), "not in the tree");
  assert!(!s.tree.layout_dirty());
}

#[test]
fn a_tree_with_nothing_to_lay_out_is_never_dirty() {
  assert!(!RenderTree::new().layout_dirty());
  let mut s = Stage::new();
  set_display(&mut s.tree, 1, Display::None);
  s.layout();
  assert!(!s.tree.layout_dirty(), "a hidden root must not read as dirty for ever");
}

#[test]
fn a_value_that_is_not_a_number_is_reported_once() {
  let mut s = Stage::new();
  listen(&mut s.tree, 2, EventInterest::SCROLL);
  s.tree.edit(2, |el| el.set_anim_value(AnimProp::ScrollY, transitions::AnimValue::Scalar(f32::NAN)));
  // `round` checks that nothing is left once it is reported.
  let found = s.round();
  let [Observation::Scroll { node: 2, offset }] = found[..] else { panic!("one offset, got {found:?}") };
  assert!(offset.y.is_nan());
  assert_eq!(s.round(), []);
  s.tree.edit(2, |el| el.set_anim_value(AnimProp::ScrollY, transitions::AnimValue::Scalar(5.0)));
  assert_eq!(s.round(), [scroll(2, 5.0)], "a number after it is news");

  // The same for a size: a solved box takes whatever the style says.
  listen(&mut s.tree, 3, EventInterest::RESIZE);
  assert_eq!(s.round(), []);
  let nan = Size::new(100.0, f32::NAN);
  assert!(s.tree.report_observation(&Observation::Resize { node: 3, size: nan }));
  s.tree.node_mut(3).layout.as_mut().expect("laid out").computed.size.height = f32::NAN;
  s.tree.note_relaid(3);
  assert!(!s.tree.has_observations(), "a size that is still not a number is no change");
}

#[test]
fn a_node_detached_and_attached_again_reports_what_changed_meanwhile() {
  let mut s = Stage::new();
  listen(&mut s.tree, 3, EventInterest::RESIZE | EventInterest::SCROLL);
  assert_eq!(s.round(), [resize(3, ROW)]);
  // Back at the size it had: a move is not a change.
  s.tree.detach_node(1, 3).expect("detach");
  assert_eq!(s.round(), []);
  s.tree.insert_node(1, 3, Some(2)).expect("insert");
  assert_eq!(s.round(), []);
  // What it is given while it is out waits until it is laid out again.
  s.tree.detach_node(1, 3).expect("detach");
  set_height(&mut s.tree, 3, 70.0);
  s.tree.edit(3, |el| el.set_anim_value(AnimProp::ScrollY, transitions::AnimValue::Scalar(5.0)));
  assert_eq!(s.round(), []);
  s.tree.insert_node(1, 3, None).expect("insert");
  assert_eq!(s.round(), [scroll(3, 5.0), resize(3, 70.0)]);
}

#[test]
fn a_node_that_asks_while_it_is_detached_counts_the_box_it_had_as_told() {
  let mut s = Stage::new();
  s.layout();
  s.tree.node(3).lifecycle.painted.set(true);
  s.tree.detach_node(1, 3).expect("detach");
  // What `layout_box` answers for it is what its handler starts from.
  assert_eq!(s.tree.layout_box(3).map(|b| b.size), Some(Size::new(100.0, ROW)));
  listen(&mut s.tree, 3, EventInterest::RESIZE);
  s.tree.insert_node(1, 3, None).expect("insert");
  assert_eq!(s.round(), []);
  s.tree.detach_node(1, 3).expect("detach");
  listen(&mut s.tree, 3, 0);
  listen(&mut s.tree, 3, EventInterest::RESIZE);
  set_height(&mut s.tree, 3, 70.0);
  s.tree.insert_node(1, 3, None).expect("insert");
  assert_eq!(s.round(), [resize(3, 70.0)]);
}

#[test]
fn a_change_inside_a_branch_taken_out_ahead_of_the_report_is_told_when_it_is_back() {
  let mut s = Stage::new();
  row(&mut s.tree, 4);
  s.tree.insert_node(3, 4, None).expect("insert");
  listen(&mut s.tree, 4, EventInterest::RESIZE);
  assert_eq!(s.round(), [resize(4, ROW)]);
  set_height(&mut s.tree, 4, 30.0);
  s.layout();
  s.tree.detach_node(1, 3).expect("detach");
  assert_eq!(s.tree.observations(), []);
  // The branch comes back as it was, so the pass solves nothing inside it.
  s.tree.insert_node(1, 3, None).expect("insert");
  assert_eq!(s.round(), [resize(4, 30.0)]);
}
