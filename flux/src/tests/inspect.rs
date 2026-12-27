// The node record's `visible` field and the visibility record
// (alloy_plugins/inspect.rs): the part of a node a user sees, written only
// where it is not the whole box, and why nothing is seen.

use alloy::rendertree::{Element, RenderTree, View};
use taffy::style::Overflow;

use crate::alloy_plugins::inspect::{node_record, visibility_record};

// A laid-out view placed by hand: no layout pass runs in a unit test.
fn placed(overflow: Overflow, (x, y, w, h): (f32, f32, f32, f32)) -> Element {
  let mut element = View::default().with_layout();
  let layout = element.layout_data_mut();
  layout.style.overflow.x = overflow;
  layout.computed.location = taffy::Point { x, y };
  layout.computed.size = taffy::Size { width: w, height: h };
  layout.laid_out = true;
  element
}

// A 300x200 root holding a 200x100 scroller that clips, with a node wider
// than it, one inside it and one past its right edge.
fn scroller() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, placed(Overflow::Visible, (0.0, 0.0, 300.0, 200.0)));
  tree.root = Some(1);
  tree.create_node(2, placed(Overflow::Hidden, (0.0, 0.0, 200.0, 100.0)));
  tree.insert_node(1, 2, None).expect("insert the scroller");
  for (id, at) in [(3, (0.0, 0.0, 500.0, 40.0)), (4, (0.0, 50.0, 40.0, 40.0)), (5, (250.0, 50.0, 40.0, 40.0))] {
    tree.create_node(id, placed(Overflow::Visible, at));
    tree.insert_node(2, id, None).expect("insert a row");
  }
  tree
}

// The root with a `display: none` view (node 2) holding a row (node 4).
fn not_displayed() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, placed(Overflow::Visible, (0.0, 0.0, 300.0, 200.0)));
  tree.root = Some(1);
  let mut hidden = placed(Overflow::Visible, (0.0, 0.0, 200.0, 100.0));
  hidden.layout_data_mut().style.display = taffy::style::Display::None;
  tree.create_node(2, hidden);
  tree.insert_node(1, 2, None).expect("insert the hidden view");
  tree.create_node(4, placed(Overflow::Visible, (0.0, 50.0, 40.0, 40.0)));
  tree.insert_node(2, 4, None).expect("insert a row");
  tree
}

fn record(tree: &RenderTree, id: u64) -> serde_json::Value {
  let snapshot = tree.snapshot_from(Some(id), Some(0)).expect("a node");
  node_record(&snapshot, tree, false)
}

#[test]
fn a_cut_node_records_its_visible_part() {
  let tree = scroller();
  let wide = record(&tree, 3);
  assert_eq!(wide["width"], 500.0);
  assert_eq!(wide["visible"], serde_json::json!({ "x": 0.0, "y": 0.0, "width": 200.0, "height": 40.0 }));
  // The point a tap reaches it at, beside the part, only where it is cut.
  assert_eq!(wide["aim"], serde_json::json!({ "x": 100.0, "y": 20.0 }));
}

#[test]
fn a_whole_node_records_no_visible_part_and_a_hidden_one_false() {
  let tree = scroller();
  assert!(record(&tree, 4).get("visible").is_none());
  assert!(record(&tree, 4).get("aim").is_none());
  assert!(record(&tree, 5).get("aim").is_none());
  assert_eq!(record(&tree, 5)["visible"], false);
}

#[test]
fn the_visibility_record_names_the_part_or_the_reason() {
  let tree = scroller();
  assert_eq!(
    visibility_record(tree.visibility(3)),
    serde_json::json!({ "box": { "x": 0.0, "y": 0.0, "width": 200.0, "height": 40.0 }, "aim": { "x": 100.0, "y": 20.0 }, "cut": true, "region": "box" })
  );
  assert_eq!(
    visibility_record(tree.visibility(4)),
    serde_json::json!({ "box": { "x": 0.0, "y": 50.0, "width": 40.0, "height": 40.0 }, "aim": { "x": 20.0, "y": 70.0 }, "cut": false, "region": "box" })
  );
  assert_eq!(visibility_record(tree.visibility(5)), serde_json::json!({ "hidden": "clipped", "by": 2 }));
  assert_eq!(visibility_record(tree.visibility(99)), serde_json::json!({ "hidden": "unmounted" }));
  let tree = not_displayed();
  assert_eq!(visibility_record(tree.visibility(4)), serde_json::json!({ "hidden": "not-displayed", "by": 2 }));
  assert_eq!(record(&tree, 4)["visible"], false);
}

// The aim crosses unrounded: rounded to hundredths, the center of a sliver
// at the scroller's edge would sit on the edge, outside the part.
#[test]
fn the_aim_is_not_rounded_off_a_sliver() {
  let mut tree = scroller();
  tree.create_node(6, placed(Overflow::Visible, (199.996, 0.0, 50.0, 40.0)));
  tree.insert_node(2, 6, None).expect("insert the sliver");
  let aim = visibility_record(tree.visibility(6))["aim"]["x"].as_f64().expect("an aim");
  assert!(aim > 199.996 && aim < 200.0, "{aim}");
}
