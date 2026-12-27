use crate::renderer::{Point, Size};
use crate::rendertree::composite::layout_phase;
use crate::rendertree::hit::{DefaultHitTester, HitTester};
use crate::rendertree::*;
use std::sync::Arc;
use taffy::prelude::*;

pub(super) fn attached() -> Element {
  View::default().with_layout()
}

// A Context with no raster thread behind it: laying out views and
// rectangles never sends a command, so a dangling channel is enough.
pub(super) fn headless() -> crate::Context {
  let stats = Arc::new(crate::raster::RasterStats::new());
  let (tx, _rx) = std::sync::mpsc::channel();
  crate::Context::new(crate::raster::RasterSender::new(tx, stats.clone()), stats, None)
}

fn size(tree: &mut RenderTree, id: u64, w: f32, h: f32) {
  let style = tree.node_mut(id).style_mut().expect("laid-out node");
  style.size = taffy::Size { width: length(w), height: length(h) };
}

// A display write as the property layer makes it: layout damage, so the
// node's cache chain is invalidated like any other style change.
fn display(tree: &mut RenderTree, id: u64, display: Display) {
  tree.edit(id, |e| {
    e.style_mut().expect("laid-out node").display = display;
    Damage::Layout
  });
}

fn box_of(tree: &RenderTree, id: u64) -> Size {
  tree.node(id).layout_data().size()
}

pub(super) fn layout(tree: &mut RenderTree, platform: &PlatformContext, alloy: &crate::Context) {
  platform.set_window_size(400.0, 300.0);
  layout_phase(tree, platform, alloy);
}

// A 400x300 row holding a list pane (2) with a header (3) and a body (4),
// next to a detail pane (5) that takes the rest.
//
// root(1, row) > pane(2, 320 wide) > header(3), body(4)
//              > detail(5, flex 1)
fn split() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.create_node(3, attached());
  tree.create_node(4, Rectangle::default().with_layout());
  tree.create_node(5, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.insert_node(2, 4, None).expect("insert");
  tree.insert_node(1, 5, None).expect("insert");
  tree.root = Some(1);
  tree.node_mut(1).style_mut().expect("root").flex_direction = FlexDirection::Row;
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 320.0, 300.0);
  size(&mut tree, 3, 320.0, 51.0);
  size(&mut tree, 4, 320.0, 637.0);
  // The body overflows the pane like a scroll region does; keep the stated
  // heights instead of letting flex shrink them.
  for id in [3, 4] {
    tree.node_mut(id).style_mut().expect("pane child").flex_shrink = 0.0;
  }
  tree.node_mut(5).style_mut().expect("detail").flex_grow = 1.0;
  tree
}

// display none runs taffy's hidden pass over the whole subtree
// (okf/done/display-none-subtree.md): the pane, its view child and its
// measured leaf all report zero, and the hidden pass clears their caches so
// showing the pane again relays out from scratch.
#[test]
fn hidden_subtree_lays_out_to_zero_and_comes_back() {
  let mut tree = split();
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 3), Size::new(320.0, 51.0));
  assert_eq!(box_of(&tree, 4), Size::new(320.0, 637.0));
  assert_eq!(box_of(&tree, 5), Size::new(80.0, 300.0));

  display(&mut tree, 2, Display::None);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 2), Size::zero());
  assert_eq!(box_of(&tree, 3), Size::zero());
  assert_eq!(box_of(&tree, 4), Size::zero());
  assert_eq!(box_of(&tree, 5), Size::new(400.0, 300.0));

  display(&mut tree, 2, Display::Flex);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 3), Size::new(320.0, 51.0));
  assert_eq!(box_of(&tree, 4), Size::new(320.0, 637.0));
  assert_eq!(box_of(&tree, 5), Size::new(80.0, 300.0));
}

// A design-size view for the layout-space tests: its children lay out at w x h.
fn design_size(w: f32, h: f32) -> Element {
  let mut v = View::default();
  v.set_design_size(Some((w, h)));
  v.with_layout()
}

fn layout_in(tree: &mut RenderTree, platform: &PlatformContext, alloy: &crate::Context, w: f32, h: f32) {
  platform.set_window_size(w, h);
  layout_phase(tree, platform, alloy);
}

fn assert_xy(got: Point, x: f32, y: f32) {
  let eps = 1e-3;
  assert!((got.x - x).abs() < eps && (got.y - y).abs() < eps, "expected ({x}, {y}), got ({}, {})", got.x, got.y);
}

// Children of a design-size view lay out at the design size, not the box: flex
// and percentages resolve against the space the fit then maps onto the box,
// the same space paint and hit testing already hand them
// (okf/done/viewbox-layout-space.md). Pinned in both fit directions, like
// the clip and scroll rules before it.
#[test]
fn design_size_children_lay_out_in_design_space() {
  // root(1, 400x300) > minifying(2, box 100x100, design 200x200) > filler(3, flex 1)
  //                  > magnifying(4, box 100x100, design 50x50) > half(5, 50%)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, design_size(200.0, 200.0));
  tree.create_node(3, attached());
  tree.create_node(4, design_size(50.0, 50.0));
  tree.create_node(5, Rectangle::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.insert_node(1, 4, None).expect("insert");
  tree.insert_node(4, 5, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 100.0, 100.0);
  size(&mut tree, 4, 100.0, 100.0);
  tree.node_mut(3).style_mut().expect("filler").flex_grow = 1.0;
  tree.node_mut(5).style_mut().expect("half").size = taffy::Size { width: percent(0.5), height: percent(0.5) };
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  // The views' own boxes are their layout boxes ...
  assert_eq!(box_of(&tree, 2), Size::new(100.0, 100.0));
  assert_eq!(box_of(&tree, 4), Size::new(100.0, 100.0));
  // ... and their children fill and halve the DESIGN boxes.
  assert_eq!(box_of(&tree, 3), Size::new(200.0, 200.0));
  assert_eq!(box_of(&tree, 5), Size::new(25.0, 25.0));
}

// From the outside a design-size view is a replaced element - the texture's <img>
// rules with the design size as intrinsic size. Unsized in a column it takes
// the column's width and the height the design aspect gives; one sized axis
// derives the other.
#[test]
fn design_size_view_sizes_like_a_replaced_element() {
  // root(1, 400x300 column) > unsized(2, design 200x100), sized(3, width 100, design 200x100)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, design_size(200.0, 100.0));
  tree.create_node(3, design_size(200.0, 100.0));
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(1, 3, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  tree.node_mut(3).style_mut().expect("sized").size.width = length(100.0);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 2), Size::new(400.0, 200.0));
  assert_eq!(box_of(&tree, 3), Size::new(100.0, 50.0));
}

// Unlike a texture, a design-size view compresses: its min-content size is zero,
// since a design has no size it cannot scale below. A flex={1} view whose
// design is taller than the window fits the window instead of overflowing it
// (the canonical `<view flex={1} designSize>` on a phone).
#[test]
fn design_size_view_compresses_below_its_design() {
  // root(1, 400x300) > view(2, flex 1, design 800x1280)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, design_size(800.0, 1280.0));
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  tree.node_mut(2).style_mut().expect("view").flex_grow = 1.0;
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 2), Size::new(400.0, 300.0));
}

// The inner layout input is constant, so a resize re-solves nothing below a
// design-size view: the child keeps its design-space box and its cache answers.
#[test]
fn design_size_children_survive_a_resize_from_cache() {
  // root(1, window-sized) > view(2, flex 1, design 200x200) > filler(3, flex 1)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, design_size(200.0, 200.0));
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  // The window root's own sizing (Window::initial_style).
  tree.node_mut(1).style_mut().expect("root").size = taffy::Size { width: percent(1.0), height: percent(1.0) };
  tree.node_mut(2).style_mut().expect("view").flex_grow = 1.0;
  tree.node_mut(3).style_mut().expect("filler").flex_grow = 1.0;
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout_in(&mut tree, &platform, &alloy, 400.0, 300.0);
  assert_eq!(box_of(&tree, 2), Size::new(400.0, 300.0));
  assert_eq!(box_of(&tree, 3), Size::new(200.0, 200.0));

  counters::take();
  layout_in(&mut tree, &platform, &alloy, 200.0, 150.0);
  assert_eq!(box_of(&tree, 2), Size::new(200.0, 150.0));
  assert_eq!(box_of(&tree, 3), Size::new(200.0, 200.0));
  let after = counters::take();
  assert!(after.cache_hits > 0, "the filler's layout must come from its cache");
}

// The placements hit testing sees are the design-space ones: a laid-out child
// under a design-size view is hit where the fit paints it, in both directions.
#[test]
fn design_size_laid_out_children_hit_in_design_space() {
  // root(1, 400x300 column) > minifying(2, box 100x100, design 200x200) > a(3, 100x100), b(4, 100x100)
  //                         > magnifying(5, box 100x100, design 50x50) > c(6, 25x25), d(7, 25x25)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, design_size(200.0, 200.0));
  tree.create_node(3, attached());
  tree.create_node(4, attached());
  tree.create_node(5, design_size(50.0, 50.0));
  tree.create_node(6, attached());
  tree.create_node(7, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.insert_node(2, 4, None).expect("insert");
  tree.insert_node(1, 5, None).expect("insert");
  tree.insert_node(5, 6, None).expect("insert");
  tree.insert_node(5, 7, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 100.0, 100.0);
  size(&mut tree, 3, 100.0, 100.0);
  size(&mut tree, 4, 100.0, 100.0);
  size(&mut tree, 5, 100.0, 100.0);
  size(&mut tree, 6, 25.0, 25.0);
  size(&mut tree, 7, 25.0, 25.0);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();
  layout(&mut tree, &platform, &alloy);

  // b sits at design (0,100)-(100,200): box (0,50)-(50,100) under the 0.5 fit.
  let path = DefaultHitTester.hit_test(&tree, Point::new(25.0, 75.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 4]);
  assert_xy(path[2].2, 50.0, 50.0);

  // d sits at design (0,25)-(25,50): box (0,50)-(50,100) under the 2x fit,
  // in view 5, which the column places below view 2.
  let path = DefaultHitTester.hit_test(&tree, Point::new(25.0, 175.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 5, 7]);
  assert_xy(path[2].2, 12.5, 12.5);
}

// In a flex ROW a one-axis-sized design-size view is a flex item like any other:
// with the default stretch alignment the line's cross size wins over the
// design aspect (CSS's rule for a replaced element too - an <img> with a width
// stretches in a flex row), a style aspect ratio does not change that, and a
// non-stretch alignment lets the aspect height through.
#[test]
fn design_size_view_in_a_row_stretches_unless_aligned() {
  // root(1, 400x300 row) > plain(2, width 100), aspect(3, width 100, aspectRatio 2), start(4, width 100, alignSelf start)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  for id in [2, 3, 4] {
    tree.create_node(id, design_size(200.0, 100.0));
    tree.insert_node(1, id, None).expect("insert");
    tree.node_mut(id).style_mut().expect("tile").size.width = length(100.0);
  }
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  tree.node_mut(1).style_mut().expect("root").flex_direction = FlexDirection::Row;
  tree.node_mut(3).style_mut().expect("aspect").aspect_ratio = Some(2.0);
  tree.node_mut(4).style_mut().expect("start").align_self = Some(AlignSelf::FLEX_START);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 2), Size::new(100.0, 300.0));
  assert_eq!(box_of(&tree, 3), Size::new(100.0, 300.0));
  assert_eq!(box_of(&tree, 4), Size::new(100.0, 50.0));
}

// A texture is a replaced element, not a special case: parent alignment
// applies to it in full. An explicitly sized texture centers under
// alignItems: center (cross-axis stretch never applies to a definite cross
// size), and alignSelf is the per-node override - HTML <img> in a flex
// container, exactly.
#[test]
fn texture_honors_parent_cross_axis_alignment() {
  // root(1, 400x300 column, alignItems center) > tex(2, 100x50)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, Texture::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 100.0, 50.0);
  tree.node_mut(1).style_mut().expect("root").align_items = AlignItems::CENTER;
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 2), Size::new(100.0, 50.0));
  let loc = tree.node(2).layout_data().location();
  assert_xy(Point::new(loc.x, loc.y), 150.0, 0.0);
}

// With no explicit size, the default alignItems: stretch reaches the
// texture's auto cross axis and the measured axis follows the intrinsic
// ratio (replaced_size with a known width); alignSelf: flex-start opts a
// node back to its natural size, the same escape as on the web.
#[test]
fn texture_stretch_follows_intrinsic_ratio() {
  // root(1, 400x300 column) > stretched(2), natural(3, alignSelf start);
  // both carry a 200x100 intrinsic via the src crop, no texture registry.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let tex = || Texture { src_w: Some(200.0), src_h: Some(100.0), ..Texture::default() };
  tree.create_node(2, tex().with_layout());
  tree.create_node(3, tex().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(1, 3, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  tree.node_mut(3).style_mut().expect("natural").align_self = Some(AlignSelf::FLEX_START);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 2), Size::new(400.0, 200.0));
  assert_eq!(box_of(&tree, 3), Size::new(200.0, 100.0));
}

// layout_box is the untransformed read: the taffy box in the parent's frame,
// while bounding_box folds ancestor transforms in. A scaled ancestor moves
// the bounding box but never the layout box - the invariant pointer-event
// consumers (fill-mode leaves) rely on.
#[test]
fn layout_box_ignores_ancestor_transforms() {
  // root(1, 400x300) > scaled(2, 200x100, scale 2) > child(3, 100%)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut scaled = View::default();
  scaled.scale_x = Some(2.0);
  scaled.scale_y = Some(2.0);
  tree.create_node(2, scaled.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 200.0, 100.0);
  tree.node_mut(3).style_mut().expect("child").size = taffy::Size { width: percent(1.0), height: percent(1.0) };
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  let lb = tree.layout_box(3).expect("laid out");
  assert_eq!((lb.size.width, lb.size.height), (200.0, 100.0));
  assert_xy(lb.origin, 0.0, 0.0);
  let bb = tree.bounding_box(3).expect("laid out");
  assert_eq!((bb.size.width, bb.size.height), (400.0, 200.0));
}

// A span has no layout of its own but feeds its text's measure: inserting or
// detaching one invalidates the text's cache like a text write does. (A text
// laid out empty, then given a span, otherwise keeps its 0-wide box.)
#[test]
fn span_insert_and_detach_invalidate_the_text_layout() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, Text::default().with_layout());
  tree.create_node(3, Span { text: "NITRO!".into(), ..Default::default() }.no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();
  let cached = |tree: &RenderTree| !tree.node(2).layout_data().cache.is_empty();

  layout(&mut tree, &platform, &alloy);
  assert!(cached(&tree));
  tree.insert_node(2, 3, None).expect("insert");
  assert!(!cached(&tree));

  layout(&mut tree, &platform, &alloy);
  assert!(cached(&tree));
  tree.detach_node(2, 3).expect("detach");
  assert!(!cached(&tree));
}

// An exiting node leaves the layout flow at exit start
// (okf/done/exit-transitions-subtree.md): the row below moves up at the next
// layout while the exiting row is painted at its last box.
#[test]
fn exiting_row_pops_out_of_the_column() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(1, 3, None).expect("insert");
  tree.root = Some(1);
  tree.node_mut(1).style_mut().expect("root").flex_direction = FlexDirection::Column;
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 400.0, 100.0);
  size(&mut tree, 3, 400.0, 100.0);
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      props: vec![(
        AnimProp::Opacity,
        TransitionEntry {
          spec: TransitionSpec::Tween { duration_ms: 100.0, curve: Curve::Linear },
          delay_ms: 0.0,
          from: None,
          exit: Some(crate::rendertree::Endpoint {
            value: crate::rendertree::transitions::AnimValue::Scalar(0.0),
            spec: TransitionSpec::Tween { duration_ms: 100.0, curve: Curve::Linear },
            delay_ms: 0.0,
          }),
        },
      )],
      ..Default::default()
    }));
    Damage::None
  });
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();
  layout(&mut tree, &platform, &alloy);
  assert_eq!(tree.node(3).layout_data().location().y, 100.0);
  // Only a node that was shown has an exit to play.
  tree.node(2).lifecycle.painted.set(true);

  tree.set_transition_now(0.0);
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  assert!(tree.try_node(2).is_some(), "exiting");
  layout(&mut tree, &platform, &alloy);
  assert_eq!(tree.node(3).layout_data().location().y, 0.0, "the sibling moves up at once");
  assert_eq!(tree.node(2).layout_data().location().y, 0.0);
  assert_eq!(box_of(&tree, 2), Size::new(400.0, 100.0), "the exiting row keeps its last box");

  tree.set_transition_now(100.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none(), "freed at the settle");
  layout(&mut tree, &platform, &alloy);
  assert_eq!(tree.node(3).layout_data().location().y, 0.0);
}

// A node's layout box is its placement, a fact the layout pass states
// (LayoutData::laid_out), not the state of its cache: None before the first
// layout and while hidden (no box is generated), and still the last solved
// box between a style write and the layout that absorbs it.
#[test]
fn layout_box_follows_placement_not_the_cache() {
  let mut tree = split();
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();
  assert!(tree.layout_box(3).is_none(), "before the first layout");
  layout(&mut tree, &platform, &alloy);
  assert_eq!(tree.layout_box(3).expect("laid out").size, Size::new(320.0, 51.0));
  size(&mut tree, 3, 320.0, 60.0);
  tree.invalidate_cache(3);
  assert!(tree.layout_box(3).is_some(), "a pending relayout keeps the last box");
  display(&mut tree, 2, Display::None);
  layout(&mut tree, &platform, &alloy);
  assert!(tree.layout_box(3).is_none(), "hidden under its pane: no box");
  display(&mut tree, 2, Display::Flex);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(tree.layout_box(3).expect("shown again").size, Size::new(320.0, 60.0));
}

// CSS `contain: size` (LayoutData::contain_size): the node sizes as if it
// had no content.
fn contain(tree: &mut RenderTree, id: u64) {
  tree.edit(id, |e| {
    e.set_contain_size(true);
    Damage::Layout
  });
}

// A fill leaf (okf/done/fill-leaf-intrinsic-size.md): a texture at 100%
// whose target follows its box, so whatever size it measures once, it
// holds. Under size containment it measures as empty and its ancestors size
// as if it were an empty view: the leaf takes what the column leaves and
// the footer stays in view, however large the texture it shows.
#[test]
fn contained_fill_leaf_adds_nothing_to_its_column() {
  // root(1, 400x300 column) > header(2, 40), leaf(3, 100% x 100%, grows,
  //                           1280x1280 intrinsic via the crop), footer(4, 40)
  let build = |contained: bool| {
    let mut tree = RenderTree::new();
    tree.create_node(1, attached());
    tree.create_node(2, attached());
    tree.create_node(3, Texture { src_w: Some(1280.0), src_h: Some(1280.0), ..Texture::default() }.with_layout());
    tree.create_node(4, attached());
    for id in [2, 3, 4] {
      tree.insert_node(1, id, None).expect("insert");
    }
    tree.root = Some(1);
    tree.node_mut(1).style_mut().expect("root").flex_direction = FlexDirection::Column;
    size(&mut tree, 1, 400.0, 300.0);
    size(&mut tree, 2, 400.0, 40.0);
    size(&mut tree, 4, 400.0, 40.0);
    for id in [2, 4] {
      tree.node_mut(id).style_mut().expect("bar").flex_shrink = 0.0;
    }
    let leaf = tree.node_mut(3).style_mut().expect("leaf");
    leaf.size = taffy::Size { width: percent(1.0), height: percent(1.0) };
    leaf.flex_grow = 1.0;
    if contained {
      contain(&mut tree, 3);
    }
    tree
  };
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  // The trap: the texture's intrinsic size is the leaf's automatic minimum,
  // so the leaf cannot shrink to its share and the footer leaves the box.
  let mut tree = build(false);
  layout(&mut tree, &platform, &alloy);
  assert!(box_of(&tree, 3).height > 220.0, "uncontained, the texture pins the leaf");
  assert!(tree.node(4).layout_data().location().y > 300.0, "and pushes the footer off screen");

  let mut tree = build(true);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 3), Size::new(400.0, 220.0));
  assert_eq!(tree.node(3).layout_data().location().y, 40.0);
  assert_eq!(tree.node(4).layout_data().location().y, 260.0);
}

// Where the leaf's height is indefinite (a content-sized parent) an
// uncontained leaf derives it from the width by the texture's aspect, a
// square for a square target. Contained, it is empty, as an empty view at
// 100% would be: the case the fill components warn about.
#[test]
fn contained_leaf_in_a_content_sized_parent_is_empty() {
  // root(1, 400x300 row) > pane(2, 200 wide, alignSelf start: content-sized
  //                        height) > leaf(3, 100% x 100%, 1280x1280 intrinsic)
  let build = |contained: bool| {
    let mut tree = RenderTree::new();
    tree.create_node(1, attached());
    tree.create_node(2, attached());
    tree.create_node(3, Texture { src_w: Some(1280.0), src_h: Some(1280.0), ..Texture::default() }.with_layout());
    tree.insert_node(1, 2, None).expect("insert");
    tree.insert_node(2, 3, None).expect("insert");
    tree.root = Some(1);
    size(&mut tree, 1, 400.0, 300.0);
    let pane = tree.node_mut(2).style_mut().expect("pane");
    pane.size.width = length(200.0);
    pane.align_self = Some(AlignSelf::FLEX_START);
    tree.node_mut(3).style_mut().expect("leaf").size = taffy::Size { width: percent(1.0), height: percent(1.0) };
    if contained {
      contain(&mut tree, 3);
    }
    tree
  };
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  let mut tree = build(false);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 3), Size::new(200.0, 200.0), "uncontained: square, by the texture's aspect");

  let mut tree = build(true);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 3), Size::new(200.0, 0.0));
  assert_eq!(box_of(&tree, 2), Size::new(200.0, 0.0));
}

// A contained text measures as empty too: stretched to the column's width,
// no height of its own. Its lines still lay out at paint, in the box it gets.
#[test]
fn contained_text_sizes_as_if_empty() {
  // root(1, 400x300 column) > text(2, "NITRO!", contained)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut text = Text::default();
  text.set_plain_text("NITRO!".to_string());
  tree.create_node(2, text.with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  tree.node_mut(1).style_mut().expect("root").flex_direction = FlexDirection::Column;
  size(&mut tree, 1, 400.0, 300.0);
  contain(&mut tree, 2);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 2), Size::new(400.0, 0.0));
}

// A contained container is a layout boundary (LayoutContext::contained_layout):
// its children never reach its parent, and lay out inside the box the parent
// solved - overflowing it, as on the web, when they are larger.
#[test]
fn contained_view_lays_out_its_children_in_the_box_it_gets() {
  // root(1, 400x300 column) > header(2, 40), pane(3, grows) > body(4, 400x637),
  //                           footer(5, 40)
  let build = |contained: bool| {
    let mut tree = RenderTree::new();
    tree.create_node(1, attached());
    tree.create_node(2, attached());
    tree.create_node(3, attached());
    tree.create_node(4, Rectangle::default().with_layout());
    tree.create_node(5, attached());
    for id in [2, 3, 5] {
      tree.insert_node(1, id, None).expect("insert");
    }
    tree.insert_node(3, 4, None).expect("insert");
    tree.root = Some(1);
    tree.node_mut(1).style_mut().expect("root").flex_direction = FlexDirection::Column;
    size(&mut tree, 1, 400.0, 300.0);
    size(&mut tree, 2, 400.0, 40.0);
    size(&mut tree, 4, 400.0, 637.0);
    size(&mut tree, 5, 400.0, 40.0);
    // The body overflows the pane like a scroll region does: keep its
    // stated height instead of letting flex shrink it.
    for id in [2, 4, 5] {
      tree.node_mut(id).style_mut().expect("fixed height").flex_shrink = 0.0;
    }
    tree.node_mut(3).style_mut().expect("pane").flex_grow = 1.0;
    if contained {
      contain(&mut tree, 3);
    }
    tree
  };
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  // The trap: the body's height is the pane's automatic minimum.
  let mut tree = build(false);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 3), Size::new(400.0, 637.0));
  assert_eq!(tree.node(5).layout_data().location().y, 677.0);

  let mut tree = build(true);
  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 3), Size::new(400.0, 220.0));
  assert_eq!(tree.node(5).layout_data().location().y, 260.0);
  assert_eq!(box_of(&tree, 4), Size::new(400.0, 637.0), "the body keeps its size inside");
  let loc = tree.node(4).layout_data().location();
  assert_xy(Point::new(loc.x, loc.y), 0.0, 0.0);
}

// An absolute box is placed against its parent: every kind starts relative
// (base_style), so every node is the containing block of its absolute
// children. It sizes and insets from the parent's box and takes no space in
// its flow. Under taffy's static initial position it would resolve against
// the root (here 100x30 at (290, 250)).
#[test]
fn absolute_child_places_against_its_parent() {
  // root(1, 400x300 row) > spacer(2, 100 wide), pane(3, 200x200) > badge(4, absolute,
  //                                                              25% x 10%, right 10 bottom 20),
  //                                                              item(5, 50x50)
  let mut tree = RenderTree::new();
  for id in 1..=5 {
    tree.create_node(id, attached());
  }
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(1, 3, None).expect("insert");
  tree.insert_node(3, 4, None).expect("insert");
  tree.insert_node(3, 5, None).expect("insert");
  tree.root = Some(1);
  tree.node_mut(1).style_mut().expect("root").flex_direction = FlexDirection::Row;
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 100.0, 300.0);
  size(&mut tree, 3, 200.0, 200.0);
  size(&mut tree, 5, 50.0, 50.0);
  let badge = tree.node_mut(4).style_mut().expect("badge");
  badge.position = Position::Absolute;
  badge.inset.right = length(10.0);
  badge.inset.bottom = length(20.0);
  badge.size = taffy::Size { width: percent(0.25), height: percent(0.1) };
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  assert_eq!(box_of(&tree, 4), Size::new(50.0, 20.0), "percentages of the pane, not the root");
  let loc = tree.node(4).layout_data().location();
  assert_xy(Point::new(loc.x, loc.y), 140.0, 160.0);
  let loc = tree.node(5).layout_data().location();
  assert_xy(Point::new(loc.x, loc.y), 0.0, 0.0);
}

// An absolute item with a grid placement insets from its grid area: the
// out-of-flow pass reads the areas the grid stored (LayoutData::detailed). A
// node that stops being a grid drops them, and the item insets from the
// container's padding box again.
#[test]
fn absolute_grid_item_insets_from_its_grid_area() {
  // root(1, 400x300) > grid(2, 200x200, two 100px columns and rows)
  //                    > item(3, absolute, 10x10, column 2 / row 2, left 5 top 5)
  let mut tree = RenderTree::new();
  for id in 1..=3 {
    tree.create_node(id, attached());
  }
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 200.0, 200.0);
  size(&mut tree, 3, 10.0, 10.0);
  let grid = tree.node_mut(2).style_mut().expect("grid");
  grid.display = Display::Grid;
  grid.grid_template_columns = vec![length(100.0), length(100.0)];
  grid.grid_template_rows = vec![length(100.0), length(100.0)];
  let item = tree.node_mut(3).style_mut().expect("item");
  item.position = Position::Absolute;
  item.grid_column = taffy::Line { start: taffy::style_helpers::line(2), end: auto() };
  item.grid_row = taffy::Line { start: taffy::style_helpers::line(2), end: auto() };
  item.inset.left = length(5.0);
  item.inset.top = length(5.0);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  let loc = tree.node(3).layout_data().location();
  assert_xy(Point::new(loc.x, loc.y), 105.0, 105.0);

  display(&mut tree, 2, Display::Flex);
  layout(&mut tree, &platform, &alloy);
  let loc = tree.node(3).layout_data().location();
  assert_xy(Point::new(loc.x, loc.y), 5.0, 5.0);
}

// A contained container lays its children out in an inner pass
// (LayoutContext::boxed_layout), and the out-of-flow pass runs there too: an
// absolute child is placed against the box the container got.
#[test]
fn contained_view_places_absolute_children_in_its_box() {
  // root(1, 400x300 column) > pane(2, 200x100, contained)
  //                           > badge(3, absolute, 20x20, right 10 bottom 10)
  let mut tree = RenderTree::new();
  for id in 1..=3 {
    tree.create_node(id, attached());
  }
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  size(&mut tree, 2, 200.0, 100.0);
  size(&mut tree, 3, 20.0, 20.0);
  contain(&mut tree, 2);
  let badge = tree.node_mut(3).style_mut().expect("badge");
  badge.position = Position::Absolute;
  badge.inset.right = length(10.0);
  badge.inset.bottom = length(10.0);
  let platform = PlatformContext::new(Vec::new());
  let alloy = headless();

  layout(&mut tree, &platform, &alloy);
  let loc = tree.node(3).layout_data().location();
  assert_xy(Point::new(loc.x, loc.y), 170.0, 70.0);
}

// A final layout is keyed without the parent's height unless the node reads
// it (LayoutCache): a container that grows does not perform
// its unchanged children again.

// The word a growing leaf of the column tests gains per step.
const GROW_WORDS: &str = " lo";
// Steps the growing leaf takes: enough to add several lines at the column
// width.
const GROW_STEPS: usize = 24;
// Width of the column, px: a few words a line at the test font's size.
const COLUMN_WIDTH: f32 = 200.0;

// A text node `id` holding one span `id + 1` with `text`.
fn text_leaf(tree: &mut RenderTree, id: u64, text: &str) {
  tree.create_node(id, Text::default().with_layout());
  tree.create_node(id + 1, Span { text: text.into(), ..Default::default() }.no_layout());
  tree.insert_node(id, id + 1, None).expect("insert span");
}

fn set_span(tree: &mut RenderTree, span: u64, text: String) {
  tree.edit(span, |el| match &mut el.kind {
    ElementKind::Span(s) => s.set_text(text),
    _ => unreachable!("a span"),
  });
}

// root(1, 400x300) > column(2, COLUMN_WIDTH wide, auto height) > one child
// per entry of `texts`, ids 10, 20, ...: a text (span id + 1), or with
// `wrapped` a view (id) holding the text (id + 2, span id + 3).
fn column_of(texts: &[String], wrapped: bool) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  let column = tree.node_mut(2).style_mut().expect("column");
  column.size.width = length(COLUMN_WIDTH);
  column.flex_shrink = 0.0;
  for (i, text) in texts.iter().enumerate() {
    let id = 10 * (i as u64 + 1);
    if wrapped {
      tree.create_node(id, attached());
      text_leaf(&mut tree, id + 2, text);
      tree.insert_node(id, id + 2, None).expect("insert text");
    } else {
      text_leaf(&mut tree, id, text);
    }
    tree.insert_node(2, id, None).expect("insert child");
  }
  tree
}

// Every laid-out node's box, by id.
fn boxes(tree: &RenderTree) -> Vec<(u64, crate::renderer::Rect)> {
  let mut out = Vec::new();
  let mut stack = vec![tree.root.expect("root")];
  while let Some(id) = stack.pop() {
    let node = tree.node(id);
    if node.layout.is_some() {
      out.push((id, node.layout_data().solved_box()));
    }
    stack.extend(node.children.iter().copied());
  }
  out.sort_by_key(|(id, _)| *id);
  out
}

// The growing-leaf run over a column of `count` children: every step that
// changes the column's height measures what a step that does not change it
// measures (the changed leaf alone), and the boxes equal a fresh tree's.
fn grow_last(count: usize, wrapped: bool) {
  let mut texts: Vec<String> = (0..count).map(|i| format!("block {i} of the column")).collect();
  let mut tree = column_of(&texts, wrapped);
  let platform = crate::tests::text_platform();
  let alloy = headless();
  layout(&mut tree, &platform, &alloy);
  let last = 10 * count as u64;
  let span = if wrapped { last + 3 } else { last + 1 };
  let (mut grown, mut still) = (Vec::new(), Vec::new());
  for _ in 0..GROW_STEPS {
    texts[count - 1].push_str(GROW_WORDS);
    let before = box_of(&tree, 2).height;
    set_span(&mut tree, span, texts[count - 1].clone());
    counters::take();
    layout(&mut tree, &platform, &alloy);
    // What the step measured and how many nodes it solved again.
    let c = counters::take();
    let work = (c.measure_calls, c.cache_gets - c.cache_hits);
    if box_of(&tree, 2).height != before {
      grown.push(work);
    } else {
      still.push(work);
    }
  }
  assert!(!grown.is_empty() && !still.is_empty(), "the run must cross lines and stay on some: {grown:?} {still:?}");
  let most_measured = still.iter().map(|w| w.0).max().expect("not empty");
  let most_solved = still.iter().map(|w| w.1).max().expect("not empty");
  assert!(
    grown.iter().all(|&(measured, solved)| measured <= most_measured && solved <= most_solved),
    "a step that grows the column performs no sibling: grown {grown:?}, still {still:?}"
  );
  let mut fresh = column_of(&texts, wrapped);
  layout(&mut fresh, &platform, &alloy);
  assert_eq!(boxes(&tree), boxes(&fresh));
}

#[test]
fn a_growing_child_performs_no_sibling() {
  grow_last(12, false);
}

#[test]
fn a_growing_child_performs_no_sibling_container() {
  grow_last(12, true);
}

// A child whose own height, minimum or maximum is a percentage reads its
// parent's height: it keeps the height in its key, is performed again and
// takes the new size, and so does its own child of full height. A sibling
// of fixed height keeps its box. In block flow the child resolves its own
// height against the parent's; in a flex column the parent resolves it.
#[test]
fn a_percentage_height_child_follows_its_parent() {
  // root(1, 400x300) > container(2, 300x200) > half(3) > inner(4, 100% high)
  //                                          > fixed(5, 20 high)
  for (prop, display, set) in [
    ("height", Display::Block, (|s: &mut Style| s.size.height = percent(0.5)) as fn(&mut Style)),
    ("height", Display::Flex, |s: &mut Style| s.size.height = percent(0.5)),
    ("min height", Display::Flex, |s: &mut Style| s.min_size.height = percent(0.5)),
    ("max height", Display::Flex, |s: &mut Style| {
      s.size.height = length(500.0);
      s.max_size.height = percent(0.5);
    }),
  ] {
    let mut tree = RenderTree::new();
    for id in 1..=5 {
      tree.create_node(id, attached());
    }
    tree.insert_node(1, 2, None).expect("insert");
    tree.insert_node(2, 3, None).expect("insert");
    tree.insert_node(3, 4, None).expect("insert");
    tree.insert_node(2, 5, None).expect("insert");
    tree.root = Some(1);
    size(&mut tree, 1, 400.0, 300.0);
    size(&mut tree, 2, 300.0, 200.0);
    let container = tree.node_mut(2).style_mut().expect("container");
    container.display = display;
    container.flex_direction = FlexDirection::Column;
    container.align_items = AlignItems::FLEX_START;
    tree.node_mut(3).style_mut().expect("half").display = Display::Block;
    tree.node_mut(3).style_mut().expect("half").flex_shrink = 0.0;
    tree.node_mut(5).style_mut().expect("fixed").flex_shrink = 0.0;
    set(tree.node_mut(3).style_mut().expect("half"));
    tree.node_mut(4).style_mut().expect("inner").size.height = percent(1.0);
    tree.node_mut(5).style_mut().expect("fixed").size.height = length(20.0);
    let platform = PlatformContext::new(Vec::new());
    let alloy = headless();
    layout(&mut tree, &platform, &alloy);
    assert_eq!(box_of(&tree, 3).height, 100.0, "{prop}");
    assert_eq!(box_of(&tree, 4).height, 100.0, "{prop}");

    tree.edit(2, |e| {
      e.style_mut().expect("container").size.height = length(300.0);
      Damage::Layout
    });
    layout(&mut tree, &platform, &alloy);
    assert_eq!(box_of(&tree, 3).height, 150.0, "{prop}");
    assert_eq!(box_of(&tree, 4).height, 150.0, "{prop}: the child is performed again");
    assert_eq!(box_of(&tree, 5).height, 20.0, "{prop}");
  }
}

// Children inserted at the end, at the start and in the middle, and one
// removed: the boxes equal those of a tree laid out from nothing.
#[test]
fn inserted_and_removed_children_lay_out_as_fresh() {
  let platform = crate::tests::text_platform();
  let alloy = headless();
  let texts: Vec<String> = (0..6).map(|i| format!("block {i} with a few words to wrap")).collect();
  // The tree keeps `order` (indices into `texts`) as its column's children.
  let mut tree = column_of(&texts[..3], false);
  layout(&mut tree, &platform, &alloy);
  let place = |tree: &mut RenderTree, index: usize, anchor: Option<u64>| {
    let id = 10 * (index as u64 + 1);
    text_leaf(tree, id, &texts[index]);
    tree.insert_node(2, id, anchor).expect("insert");
  };
  // At the end, at the start, in the middle.
  place(&mut tree, 3, None);
  layout(&mut tree, &platform, &alloy);
  place(&mut tree, 4, Some(10));
  layout(&mut tree, &platform, &alloy);
  place(&mut tree, 5, Some(30));
  layout(&mut tree, &platform, &alloy);
  tree.detach_node(2, 20).expect("detach");
  layout(&mut tree, &platform, &alloy);
  let order = [4usize, 0, 5, 2, 3];
  let mut fresh = RenderTree::new();
  fresh.create_node(1, attached());
  fresh.create_node(2, attached());
  fresh.insert_node(1, 2, None).expect("insert");
  fresh.root = Some(1);
  size(&mut fresh, 1, 400.0, 300.0);
  let column = fresh.node_mut(2).style_mut().expect("column");
  column.size.width = length(COLUMN_WIDTH);
  column.flex_shrink = 0.0;
  for index in order {
    let id = 10 * (index as u64 + 1);
    text_leaf(&mut fresh, id, &texts[index]);
    fresh.insert_node(2, id, None).expect("insert");
  }
  layout(&mut fresh, &platform, &alloy);
  let laid = |t: &RenderTree| boxes(t).into_iter().filter(|(id, _)| *id != 20 && *id != 21).collect::<Vec<_>>();
  assert_eq!(laid(&tree), laid(&fresh));
}

// A balanced text's `balanced` tells of its box from the layout pass,
// drawn or not: read after a layout with no paint, and after a change of
// its limit or its wrap.
#[test]
fn balanced_is_known_from_the_layout_pass() {
  let seven = "a b\nc d\ne f\ng h\ni j\nk l\nm n";
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, Text::default().with_layout());
  tree.create_node(3, Span { text: seven.into(), ..Default::default() }.no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  let platform = crate::tests::text_platform();
  let alloy = headless();
  let set = |tree: &mut RenderTree, f: &dyn Fn(&mut Text) -> Damage| {
    tree.edit(2, |el| match &mut el.kind {
      ElementKind::Text(t) => f(t),
      _ => unreachable!("a text"),
    });
  };
  let balanced = |tree: &RenderTree| match &tree.node(2).kind {
    ElementKind::Text(t) => t.balanced(),
    _ => unreachable!("a text"),
  };
  set(&mut tree, &|t| t.set_text_wrap(Some(crate::rendertree::text::layout::Wrap::Balance)));
  layout(&mut tree, &platform, &alloy);
  assert_eq!(balanced(&tree), Some(false), "seven lines, past the default limit");
  set(&mut tree, &|t| t.set_balance_max_lines(Some(8)));
  layout(&mut tree, &platform, &alloy);
  assert_eq!(balanced(&tree), Some(true), "within a limit of eight");
  set(&mut tree, &|t| t.set_text_wrap(None));
  layout(&mut tree, &platform, &alloy);
  assert_eq!(balanced(&tree), None, "not a balanced text");
}

// A text's percentage padding resolves against its containing block's
// width, in the measure as in the box paint draws in: the text is as tall
// as the lines paint draws at its content width, and the layout pass's
// `balanced` is the one of those lines.
#[test]
fn percentage_padding_measures_the_width_paint_draws() {
  const COLUMN: f32 = 200.0;
  // A side's padding, of the column's width.
  const SIDE: f32 = 0.2;
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.create_node(3, Text::default().with_layout());
  let words = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen";
  tree.create_node(4, Span { text: words.into(), ..Default::default() }.no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.insert_node(3, 4, None).expect("insert");
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  tree.node_mut(2).style_mut().expect("column").size.width = length(COLUMN);
  let style = tree.node_mut(3).style_mut().expect("text");
  style.padding.left = percent(SIDE);
  style.padding.right = percent(SIDE);
  tree.edit(3, |el| match &mut el.kind {
    ElementKind::Text(t) => t.set_text_wrap(Some(crate::rendertree::text::layout::Wrap::Balance)),
    _ => unreachable!("a text"),
  });
  let platform = crate::tests::text_platform();
  let alloy = headless();
  layout(&mut tree, &platform, &alloy);
  let data = tree.node(3).layout_data();
  let content = data.content_box_of(data.size());
  assert!((content.size.width - COLUMN * (1.0 - 2.0 * SIDE)).abs() < 1e-3, "paint's content width");
  let ElementKind::Text(text) = &tree.node(3).kind else { unreachable!("a text") };
  let painted = text.layout_view(&platform, content.size.width);
  assert_eq!(data.size().height, painted.layout.height, "the box holds the lines paint draws");
  assert_eq!(text.balanced(), painted.balanced, "the layout pass's balanced is paint's");
}

// The span of the text node `id` (text_node) sits at this offset from it:
// above every node id the layout tests make.
pub(super) const SPAN_OF: u64 = 1_000_000;

// A text node `id` holding one span of `text`, at SPAN_OF + id.
pub(super) fn text_node(tree: &mut RenderTree, id: u64, text: &str) {
  tree.create_node(id, Text::default().with_layout());
  tree.create_node(SPAN_OF + id, Span { text: text.to_string(), ..Default::default() }.no_layout());
  tree.insert_node(id, SPAN_OF + id, None).expect("span");
}

// Writes `text` into the span of the text node `id`.
pub(super) fn write_text(tree: &mut RenderTree, id: u64, text: String) {
  tree.edit(SPAN_OF + id, |el| match &mut el.kind {
    ElementKind::Span(span) => span.set_text(text),
    _ => unreachable!("a text leaf's span"),
  });
}

// A leaf whose padding exceeds its width measures in zero space: the
// content box floors at zero, the box is its padding, and no kind answers a
// negative size (taffy asserts that a leaf's overflow holds the origin).
#[test]
fn a_leaf_padded_past_its_width_measures_in_zero_space() {
  let platform = crate::tests::text_platform();
  let alloy = headless();
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  tree.node_mut(1).style_mut().expect("root").display = Display::Block;
  text_node(&mut tree, 2, "lorem ipsum dolor sit amet");
  tree.insert_node(1, 2, None).expect("insert");
  let style = tree.node_mut(2).style_mut().expect("text");
  style.size.width = length(12.0);
  style.padding = taffy::Rect { left: length(15.5), right: length(15.5), top: length(15.5), bottom: length(15.5) };
  layout(&mut tree, &platform, &alloy);
  let data = tree.node(2).layout_data();
  assert_eq!(data.size().width, 31.0, "the box is its padding");
  let overflow = data.computed.scrollable_overflow_rect.rect();
  assert_eq!(overflow.right, 15.5, "the content ends where the zero-width content box starts");
}

// The parents an over-padded flex item is tried in: a block, a row and a
// column flex, and a grid.
fn over_padded_parents() -> [(&'static str, Display, FlexDirection); 4] {
  [
    ("block", Display::Block, FlexDirection::Row),
    ("row flex", Display::Flex, FlexDirection::Row),
    ("column flex", Display::Flex, FlexDirection::Column),
    ("grid", Display::Grid, FlexDirection::Row),
  ]
}

// A 400 x 300 root of `display` and `direction` holding a flex item (2)
// that is 41 wide with `padding: 8%`, 32 a side of the root's width: its
// padding exceeds its width, so its content box is 0 wide.
fn over_padded_item(display: Display, direction: FlexDirection) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.root = Some(1);
  size(&mut tree, 1, 400.0, 300.0);
  let style = tree.node_mut(1).style_mut().expect("root");
  style.display = display;
  style.flex_direction = direction;
  view_in(&mut tree, 1, 2);
  let style = tree.node_mut(2).style_mut().expect("item");
  style.display = Display::Flex;
  style.size.width = length(41.0);
  style.padding = taffy::Rect { left: percent(0.08), right: percent(0.08), top: percent(0.08), bottom: percent(0.08) };
  tree
}

// Percentages inside a flex item whose padding exceeds its width resolve
// against zero, as a browser floors the content box: a text in it with
// `width: 50%; padding: 8%` is 0 wide with no padding (not 8% of -23), and
// the content box paint insets by is the one its lines were laid out in.
// Before the floor (LayoutContext::at_least_insets), a debug build panicked
// on taffy's assertion that a box's overflow holds the origin.
#[test]
fn percentages_inside_an_over_padded_flex_item_resolve_against_zero() {
  let platform = crate::tests::text_platform();
  let alloy = headless();
  for (parent, display, direction) in over_padded_parents() {
    let mut tree = over_padded_item(display, direction);
    text_node(&mut tree, 3, "lorem ipsum dolor sit amet");
    tree.insert_node(2, 3, None).expect("insert");
    let style = tree.node_mut(3).style_mut().expect("text");
    style.size.width = percent(0.5);
    style.padding =
      taffy::Rect { left: percent(0.08), right: percent(0.08), top: percent(0.08), bottom: percent(0.08) };
    layout(&mut tree, &platform, &alloy);
    let item = tree.node(2).layout_data();
    let data = tree.node(3).layout_data();
    let content = data.content_box_of(data.size());
    let ElementKind::Text(text) = &tree.node(3).kind else { unreachable!("a text") };
    let painted = text.layout_view(&platform, content.size.width);
    let zero = taffy::Rect { left: 0.0, right: 0.0, top: 0.0, bottom: 0.0 };
    assert_eq!(item.size().width, 64.0, "{parent}: the item is its padding wide");
    assert_eq!(data.computed.padding, zero, "{parent}: 8% of a zero content box");
    assert_eq!(data.size().width, 0.0, "{parent}: 50% of a zero content box");
    assert_eq!(data.location(), Point::new(32.0, 32.0), "{parent}: at the item's content box");
    assert_eq!(content.size.height, painted.layout.height, "{parent}: paint's content box holds the laid-out lines");
  }
}

// A child's percentage margin and relative inset, and the item's
// percentage gap, resolve against the item's zero content box too: the
// children sit side by side from its content box, not left of it (a
// margin of 50% of -23 put the first at 20.5 under a block parent).
#[test]
fn margins_insets_and_gaps_inside_an_over_padded_flex_item_resolve_against_zero() {
  let platform = crate::tests::text_platform();
  let alloy = headless();
  for (parent, display, direction) in over_padded_parents() {
    let mut tree = over_padded_item(display, direction);
    let style = tree.node_mut(2).style_mut().expect("item");
    style.flex_direction = FlexDirection::Row;
    style.gap = taffy::Size { width: percent(0.5), height: percent(0.5) };
    for (id, setup) in [(3, 0), (4, 1), (5, 2)] {
      view_in(&mut tree, 2, id);
      let style = tree.node_mut(id).style_mut().expect("child");
      style.size = taffy::Size { width: length(10.0), height: length(10.0) };
      style.flex_shrink = 0.0;
      match setup {
        0 => style.margin.left = percent(0.5),
        1 => style.inset.left = percent(0.5),
        _ => {}
      }
    }
    layout(&mut tree, &platform, &alloy);
    // Child 3 has `margin-left: 50%`, child 4 `left: 50%`, child 5 neither;
    // the gaps between them are 50%: all of zero.
    for (id, x) in [(3, 32.0), (4, 42.0), (5, 52.0)] {
      let data = tree.node(id).layout_data();
      assert_eq!(data.location(), Point::new(x, 32.0), "{parent}: child {id}");
      assert_eq!(data.computed.margin.left, 0.0, "{parent}: child {id}'s margin");
    }
  }
}

// Every node of `ids` has the same solved box in both trees.
fn assert_same_boxes(tree: &RenderTree, fresh: &RenderTree, ids: std::ops::RangeInclusive<u64>) {
  for id in ids {
    let (got, want) = (tree.node(id).layout_data().solved_box(), fresh.node(id).layout_data().solved_box());
    assert_eq!(got, want, "node {id}: incremental against fresh");
  }
}

// A row holds a column pushed down by `margin-top: auto` (so not stretched:
// its height is its content's); in the column, a box with
// `min-height: 80%` and an aspect ratio beside an empty box. A height on the
// empty box changes the column's height, which the box's minimum reads: the
// box is measured again under it, not answered from its measure under the
// old height (fuzz seed 26150, okf/upstream/taffy-measure-cache-ignores-parent-height.md).
#[test]
fn percent_min_height_follows_a_sibling_write() {
  let platform = crate::tests::text_platform();
  let alloy = headless();
  let build = |empty_height: Dimension| {
    let mut tree = RenderTree::new();
    tree.create_node(1, attached());
    tree.root = Some(1);
    size(&mut tree, 1, 400.0, 300.0);
    tree.node_mut(1).style_mut().expect("row").flex_direction = FlexDirection::Row;
    for (parent, id) in [(1, 2), (2, 3), (2, 4)] {
      view_in(&mut tree, parent, id);
      let style = tree.node_mut(id).style_mut().expect("a view");
      style.margin.top = auto();
      style.flex_shrink = 0.0;
    }
    tree.node_mut(2).style_mut().expect("column").flex_direction = FlexDirection::Column;
    let style = tree.node_mut(3).style_mut().expect("box");
    style.min_size.height = percent(0.8);
    style.aspect_ratio = Some(1.5);
    tree.node_mut(4).style_mut().expect("empty").size.height = empty_height;
    tree
  };
  let mut tree = build(auto());
  layout(&mut tree, &platform, &alloy);
  tree.edit(4, |e| {
    e.style_mut().expect("empty").size.height = length(45.0);
    Damage::Layout
  });
  layout(&mut tree, &platform, &alloy);
  let mut fresh = build(length(45.0));
  layout(&mut fresh, &platform, &alloy);
  assert_same_boxes(&tree, &fresh, 2..=4);
  assert_eq!(box_of(&tree, 2), Size::new(54.0, 81.0), "the column holds the 36 high box and the 45 high one");
  assert_eq!(box_of(&tree, 4), Size::new(54.0, 45.0));
}

// An absolute box with `max-height: 25%` and `bottom: 100%` in a 14 high
// box: when its containing block grows to 80, its maximum follows (20, not
// 3.5), though the write dirties only the containing block.
#[test]
fn absolute_percent_max_height_follows_its_containing_block() {
  let platform = crate::tests::text_platform();
  let alloy = headless();
  let build = |height: f32| {
    let mut tree = RenderTree::new();
    tree.create_node(1, attached());
    tree.root = Some(1);
    size(&mut tree, 1, 400.0, 300.0);
    view_in(&mut tree, 1, 2);
    tree.node_mut(2).style_mut().expect("block").size.height = length(height);
    view_in(&mut tree, 2, 3);
    let style = tree.node_mut(3).style_mut().expect("absolute");
    style.position = Position::Absolute;
    style.max_size.height = percent(0.25);
    style.inset.bottom = percent(1.0);
    text_node(&mut tree, 4, "lorem ipsum dolor sit amet");
    tree.insert_node(3, 4, None).expect("insert");
    tree
  };
  let mut tree = build(14.0);
  layout(&mut tree, &platform, &alloy);
  tree.edit(2, |e| {
    e.style_mut().expect("block").size.height = length(80.0);
    Damage::Layout
  });
  layout(&mut tree, &platform, &alloy);
  let mut fresh = build(80.0);
  layout(&mut fresh, &platform, &alloy);
  assert_same_boxes(&tree, &fresh, 2..=4);
  assert_eq!(box_of(&tree, 3).height, 20.0, "25% of 80");
}

// The cache misses of 10 text writes inside one column of reader_panel.
fn misses_of_ten_writes(columns: usize) -> u32 {
  let platform = crate::tests::text_platform();
  let alloy = headless();
  let (mut tree, text) = reader_panel(columns, 10);
  layout(&mut tree, &platform, &alloy);
  crate::rendertree::counters::take();
  let mut misses = 0;
  for i in 0..10 {
    write_text(&mut tree, text, format!("lorem ipsum dolor sit amet {i}"));
    layout_phase(&mut tree, &platform, &alloy);
    let counters = crate::rendertree::counters::take();
    misses += counters.cache_gets - counters.cache_hits;
  }
  misses
}

// A write inside one column costs the same with 1 or 6 sibling columns that
// read their parent's height: their measure entries under each parent height
// stay (a cache cleared on every new parent height would solve each sibling
// again, twice a pass).
// Counters, so the same in any build profile.
#[test]
fn a_write_costs_no_more_with_reader_siblings() {
  assert_eq!(misses_of_ten_writes(1), misses_of_ten_writes(6));
}

// A 400 x 300 column: a 40 high header, then a flex-grown row panel (with
// `min-height: 0`, so it takes the rest of the column as a scroll region
// does, whatever its content) of `columns` fixed-width columns that are `height: 100%`, each holding
// `cards` cards with a percentage `min-height` around a `height: 100%` box
// with a text. Every node below the panel reads its parent's height.
// Returns the tree and the first text leaf.
pub(super) fn reader_panel(columns: usize, cards: usize) -> (RenderTree, u64) {
  let mut tree = RenderTree::new();
  let mut ids = 1u64..;
  let mut id = || ids.next().expect("a node id");
  let root = id();
  tree.create_node(root, attached());
  tree.root = Some(root);
  size(&mut tree, root, 400.0, 300.0);
  tree.node_mut(root).style_mut().expect("root").flex_direction = FlexDirection::Column;
  let header = view_in(&mut tree, root, id());
  tree.node_mut(header).style_mut().expect("header").size.height = length(40.0);
  let panel = view_in(&mut tree, root, id());
  let style = tree.node_mut(panel).style_mut().expect("panel");
  style.flex_grow = 1.0;
  style.min_size.height = length(0.0);
  style.flex_direction = FlexDirection::Row;
  let mut first_text = None;
  for _ in 0..columns {
    let column = view_in(&mut tree, panel, id());
    let style = tree.node_mut(column).style_mut().expect("column");
    style.size = taffy::Size { width: length(120.0), height: percent(1.0) };
    style.flex_direction = FlexDirection::Column;
    style.flex_shrink = 0.0;
    for _ in 0..cards {
      let card = view_in(&mut tree, column, id());
      let style = tree.node_mut(card).style_mut().expect("card");
      style.min_size.height = percent(0.05);
      style.flex_direction = FlexDirection::Column;
      let inner = view_in(&mut tree, card, id());
      tree.node_mut(inner).style_mut().expect("inner").size.height = percent(1.0);
      let text = id();
      text_node(&mut tree, text, "lorem ipsum dolor sit amet");
      tree.insert_node(inner, text, None).expect("insert");
      first_text.get_or_insert(text);
    }
  }
  (tree, first_text.expect("a text leaf"))
}

// A view `id` appended to `parent`.
pub(super) fn view_in(tree: &mut RenderTree, parent: u64, id: u64) -> u64 {
  tree.create_node(id, attached());
  tree.insert_node(parent, id, None).expect("insert");
  id
}
