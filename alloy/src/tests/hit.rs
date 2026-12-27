use crate::renderer::DrawStyle;
use crate::rendertree::hit::{self, locals_along_path, DefaultHitTester, HitTester, Hittable};
use crate::rendertree::*;

fn attached() -> Element {
  View::default().with_layout()
}

// Writes a computed layout directly: unit tests have no GPU/platform context,
// so taffy never runs and placements are set by hand.
fn place(tree: &mut RenderTree, id: u64, x: f32, y: f32, w: f32, h: f32) {
  let l = tree.node_mut(id).layout_data_mut();
  l.computed.location = taffy::Point { x, y };
  l.computed.size = taffy::Size { width: w, height: h };
}

fn assert_xy(got: impl Into<Option<Point>>, x: f32, y: f32) {
  let got = got.into().expect("a point in this frame");
  let eps = 1e-3;
  assert!((got.x - x).abs() < eps && (got.y - y).abs() < eps, "expected ({x}, {y}), got ({}, {})", got.x, got.y);
}

#[test]
fn locals_compose_translations() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 10.0, 20.0, 100.0, 100.0);
  place(&mut tree, 3, 5.0, 5.0, 20.0, 20.0);

  let locals = locals_along_path(&tree, &[1, 2, 3], Point::new(40.0, 50.0));
  assert_eq!(locals.len(), 3);
  assert_xy(locals[0], 40.0, 50.0);
  assert_xy(locals[1], 30.0, 30.0);
  assert_xy(locals[2], 25.0, 25.0);
}

#[test]
fn locals_exact_outside_bounds() {
  // A live hit test would reject these points; the projection must not care.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_scale_x(Some(0.5));
  v.set_scale_y(Some(0.5));
  tree.create_node(2, v.with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 50.0, 50.0, 100.0, 100.0);

  // Scale 0.5 around the child's center (50, 50): the inverse doubles the
  // offset from the center. (160, 160) window -> (110, 110) in the child's
  // parent slot -> (170, 170) local, well outside the 100x100 box.
  let locals = locals_along_path(&tree, &[1, 2], Point::new(160.0, 160.0));
  assert_eq!(locals.len(), 2);
  assert_xy(locals[1], 170.0, 170.0);
}

#[test]
fn locals_match_live_hit_test() {
  // The projection replays hit_recursive's math; on a chain the pointer is
  // actually over, both must agree exactly, transforms included.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_rotate(Some(std::f32::consts::FRAC_PI_2));
  v.set_scale_x(Some(2.0));
  v.set_scale_y(Some(2.0));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 40.0, 40.0, 100.0, 100.0);
  place(&mut tree, 3, 10.0, 10.0, 60.0, 60.0);

  // Slightly off node 2's transform center (90, 90 in window space), so the
  // rotation and scale inversions are exercised but the whole chain stays hit.
  let point = Point::new(94.0, 92.0);
  let path = DefaultHitTester.hit_test(&tree, point);
  assert_eq!(path.len(), 3, "point must be over the whole chain for this test");
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  let locals = locals_along_path(&tree, &ids, point);
  assert_eq!(locals.len(), path.len());
  for (i, &(_, _, expected)) in path.iter().enumerate() {
    assert_xy(locals[i], expected.x, expected.y);
  }
}

#[test]
fn design_size_bounds_measured_in_design_space() {
  // The recommended fixed-aspect pattern (`<view flex={1} designSize={[W, H]}>`)
  // routinely has a design space wider than its box. The view's local point is
  // in design units, so testing it against the BOX numbers used to reject
  // everything past design x = box width - and a rejected view drops its whole
  // subtree, so the scene went pointer-dead on that side.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_design_size(Some((800.0, 500.0)));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 400.0, 300.0);
  place(&mut tree, 2, 0.0, 0.0, 400.0, 300.0);
  place(&mut tree, 3, 600.0, 100.0, 100.0, 100.0);

  // Fit scale 0.5 (400/800 is the tighter axis), centered vertically by
  // (300 - 500*0.5) / 2 = 25. Design (650, 150) -> window (325, 100), which is
  // past the box width of 400 in design units but well inside the design space.
  let path = DefaultHitTester.hit_test(&tree, Point::new(325.0, 100.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
  // The child's local point is in design units too, no scale factor in sight.
  assert_xy(path[2].2, 50.0, 50.0);

  // The flip side of design-space bounds: the letterbox bars map OUTSIDE the
  // design space (window y = 10 -> design y = -30 here), so the view misses
  // there and the point falls through to whatever is behind it.
  let path = DefaultHitTester.hit_test(&tree, Point::new(200.0, 10.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1]);
}

// Sets both overflow axes to Hidden on an already-created node, the way the
// layout plugin would; unit tests write the style directly.
fn hide_overflow(tree: &mut RenderTree, id: u64) {
  let l = tree.node_mut(id).layout_data_mut();
  l.style.overflow = taffy::Point { x: taffy::style::Overflow::Hidden, y: taffy::style::Overflow::Hidden };
}

#[test]
fn overflow_gate_is_box_space_under_minifying_design_size() {
  // overflow + designSize on one view, design LARGER than the box (fit scale
  // 0.5). The overflow clip means the layout box; measured in design units it
  // would cut at half the box and reject content in the visible bottom-right
  // quadrant (okf/done/overflow-viewbox-clip.md - this is the hit-side mirror of the
  // paint fix).
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_design_size(Some((200.0, 200.0)));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  hide_overflow(&mut tree, 2);
  // Child in the design space's bottom-right quadrant: painted at box
  // (75,75)-(100,100), fully inside the clip box.
  place(&mut tree, 3, 150.0, 150.0, 50.0, 50.0);

  // Window (80, 80) is design (160, 160): inside the box, inside the child.
  // A design-unit gate reads 160 >= 100 and drops the whole subtree.
  let path = DefaultHitTester.hit_test(&tree, Point::new(80.0, 80.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
  assert_xy(path[2].2, 10.0, 10.0);
}

#[test]
fn overflow_gate_is_box_space_under_magnifying_design_size() {
  // The opposite direction: design SMALLER than the box (fit scale 2). A
  // design-unit gate compares against the box number 100 and lets content a
  // whole box-width past the clip edge stay hittable.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_design_size(Some((50.0, 50.0)));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  hide_overflow(&mut tree, 2);
  // Child spans design x 0..80 = box 0..160, overhanging the 100-wide box.
  place(&mut tree, 3, 0.0, 0.0, 80.0, 80.0);

  // Window (120, 20) is design (60, 10): inside the child's design rect but
  // past the clip box, so the view and its subtree must miss.
  let path = DefaultHitTester.hit_test(&tree, Point::new(120.0, 20.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1]);

  // Inside the box the same child still hits.
  let path = DefaultHitTester.hit_test(&tree, Point::new(90.0, 20.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
}

#[test]
fn scroll_is_box_pixels_under_minifying_design_size() {
  // scroll + designSize: the offset means box pixels on every path, settled with
  // the box-space overflow clip (okf/backlog/overflow-viewbox-clip.md). Fit
  // scale 0.5, scroll 10 box px = 20 design units: the child's design edge at
  // 100 lands at window x = 40. An offset added raw in design units would
  // leave the edge at 45.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_design_size(Some((200.0, 200.0)));
  v.set_scroll_x(Some(10.0));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  place(&mut tree, 3, 0.0, 0.0, 100.0, 100.0);

  // Window (38, 20) is design (76, 40); adding the scroll in the children's
  // frame (20 design units) puts (96, 40) inside the child.
  let path = DefaultHitTester.hit_test(&tree, Point::new(38.0, 20.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
  assert_xy(path[2].2, 96.0, 40.0);

  // Window (42, 20) maps to design 104, past the child's edge - a raw
  // design-unit offset would read 94 and still hit.
  let path = DefaultHitTester.hit_test(&tree, Point::new(42.0, 20.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2]);
}

#[test]
fn scroll_is_box_pixels_under_magnifying_design_size() {
  // The opposite direction: fit scale 2, scroll 10 box px = 5 design units.
  // A raw design-unit offset overshoots by double, dropping content that is
  // still on screen.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_design_size(Some((50.0, 50.0)));
  v.set_scroll_x(Some(10.0));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  place(&mut tree, 3, 0.0, 0.0, 40.0, 40.0);

  // Window (65, 20) is design (32.5, 10) + 5 scrolled = (37.5, 10), inside
  // the child's 40-wide design rect; a raw offset would read 42.5 and miss.
  let path = DefaultHitTester.hit_test(&tree, Point::new(65.0, 20.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
  assert_xy(path[2].2, 37.5, 10.0);

  // Past the scrolled edge ((40 - 5) * 2 = 70) the child misses.
  let path = DefaultHitTester.hit_test(&tree, Point::new(75.0, 20.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2]);
}

#[test]
fn design_size_fit_resolves_against_the_border_box_when_padded() {
  // A View's matrices (design-size fit, transform center) resolve against its
  // BORDER box on both the paint and hit paths; padding shrinks the content
  // box that kinds size against, never the fit
  // (okf/done/padding-box-divergence.md). Border box 100 wide with design
  // 200 is fit scale 0.5; a content-box fit (80 wide, scale 0.4) would map
  // window x = 95 to design 237.5 and reject the view entirely.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_design_size(Some((200.0, 200.0)));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  tree.node_mut(2).layout_data_mut().computed.padding =
    taffy::Rect { left: 10.0, right: 10.0, top: 10.0, bottom: 10.0 };
  place(&mut tree, 3, 150.0, 0.0, 50.0, 100.0);

  // Window (95, 49) is design (190, 98) under the border-box fit: inside the
  // design space and inside the child at design x 150..200.
  let path = DefaultHitTester.hit_test(&tree, Point::new(95.0, 49.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
  assert_xy(path[2].2, 40.0, 98.0);
}

#[test]
fn content_box_insets_padding_and_border() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  place(&mut tree, 1, 0.0, 0.0, 100.0, 80.0);
  let l = tree.node_mut(1).layout_data_mut();
  l.computed.padding = taffy::Rect { left: 10.0, right: 6.0, top: 4.0, bottom: 2.0 };
  l.computed.border = taffy::Rect { left: 1.0, right: 1.0, top: 1.0, bottom: 1.0 };
  let c = tree.node(1).content_box().expect("laid out above");
  assert_xy(c.origin, 11.0, 5.0);
  assert_xy(Point::new(c.size.width, c.size.height), 82.0, 72.0);
}

#[test]
fn padded_rect_hits_its_border_box() {
  // A rect's default extent is the border box on paint and hit alike;
  // padding shrinks only the content box
  // (okf/done/padding-box-divergence.md).
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, Rectangle::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  tree.node_mut(2).layout_data_mut().computed.padding =
    taffy::Rect { left: 20.0, right: 20.0, top: 20.0, bottom: 20.0 };

  // Inside the padding ring (outside the content box): still a hit.
  let path = DefaultHitTester.hit_test(&tree, Point::new(95.0, 5.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2]);

  // Past the border box: a miss.
  let path = DefaultHitTester.hit_test(&tree, Point::new(105.0, 5.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1]);
}

#[test]
fn locals_truncate_at_missing_node() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 10.0, 10.0, 100.0, 100.0);

  // Node 99 died mid-drag; the frames below it are meaningless.
  let locals = locals_along_path(&tree, &[1, 99, 2], Point::new(50.0, 50.0));
  assert_eq!(locals.len(), 1);
  assert_xy(locals[0], 50.0, 50.0);
}

#[test]
fn oval_hits_as_ellipse_not_box() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, Oval::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 50.0, 50.0, 100.0, 100.0);

  // The box corner is outside the inscribed ellipse: only the root hits.
  let path = DefaultHitTester.hit_test(&tree, Point::new(55.0, 55.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1]);

  // The center is inside the ellipse.
  let path = DefaultHitTester.hit_test(&tree, Point::new(100.0, 100.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2]);
}

// A display none subtree is skipped by the walk, not by its boxes
// (okf/done/display-none-subtree.md): stale boxes under the hidden pane do
// not hit, and the sibling behind them does.
#[test]
fn hidden_subtree_is_not_hit() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.create_node(3, attached());
  tree.create_node(4, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.insert_node(1, 4, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 400.0, 300.0);
  place(&mut tree, 2, 0.0, 0.0, 0.0, 0.0);
  place(&mut tree, 3, 0.0, 0.0, 320.0, 300.0);
  place(&mut tree, 4, 0.0, 0.0, 400.0, 300.0);
  tree.node_mut(2).style_mut().expect("pane").display = taffy::style::Display::None;

  let path = DefaultHitTester.hit_test(&tree, Point::new(100.0, 100.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 4]);
}

// A box kind's hit region follows what paints: a stroke-only rect or oval
// whose stroke has no width draws nothing and hits nothing, and keeps only
// its interior once it fills too.
#[test]
fn zero_stroke_width_box_kinds_hit_nothing() {
  let ctx =
    hit::HitContext { size: Size::new(100.0, 100.0), content: Rect::new(Point::zero(), Size::new(100.0, 100.0)) };
  let mut rect = Rectangle::default();
  rect.paint.draw_style = DrawStyle::Stroke;
  rect.paint.stroke_width = 4.0;
  assert!(rect.is_in_bounds(Point::new(1.0, 50.0), &ctx));
  rect.paint.stroke_width = 0.0;
  assert!(!rect.is_in_bounds(Point::new(1.0, 50.0), &ctx));
  assert!(!rect.is_in_bounds(Point::new(50.0, 50.0), &ctx));
  rect.paint.draw_style = DrawStyle::StrokeAndFill;
  assert!(rect.is_in_bounds(Point::new(50.0, 50.0), &ctx));

  let mut oval = Oval::default();
  oval.paint.draw_style = DrawStyle::Stroke;
  oval.paint.stroke_width = 4.0;
  assert!(oval.is_in_bounds(Point::new(2.0, 50.0), &ctx));
  oval.paint.stroke_width = 0.0;
  assert!(!oval.is_in_bounds(Point::new(2.0, 50.0), &ctx));
  assert!(!oval.is_in_bounds(Point::new(50.0, 50.0), &ctx));
  oval.paint.draw_style = DrawStyle::StrokeAndFill;
  assert!(oval.is_in_bounds(Point::new(50.0, 50.0), &ctx));
}

// Fills the paint envelopes the way a paint walk would: the hit test's
// descent gate reads them (hit_recursive subtree_may_contain).
fn envelopes(tree: &RenderTree) {
  let platform = PlatformContext::new(Vec::new());
  let root = tree.root.expect("root");
  let size = tree.node(root).painted_size().unwrap_or_default();
  crate::rendertree::cull::envelope(tree, root, &platform, size);
}

// A dropdown hanging below its trigger: node 2's box is 100x40 at (20, 20)
// and its child 3 sits below that box, at (50, 40) in 2's frame, 50x60.
fn tree_with_overflowing_child() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 20.0, 20.0, 100.0, 40.0);
  place(&mut tree, 3, 50.0, 40.0, 50.0, 60.0);
  tree
}

fn ids_at(tree: &RenderTree, x: f32, y: f32) -> Vec<u64> {
  DefaultHitTester.hit_test(tree, Point::new(x, y)).iter().map(|&(id, _, _)| id).collect()
}

#[test]
fn child_outside_parent_box_is_hit_under_overflow_visible() {
  // Paint honors overflow visible, so the child shows below the parent's
  // box and must be hittable there (okf/done/overflow-visible-hit-testing.md).
  let tree = tree_with_overflowing_child();
  envelopes(&tree);

  // Inside the child, below the parent's box: the whole chain, the parent
  // on the path for its child (bubbling) though its own box misses.
  let path = DefaultHitTester.hit_test(&tree, Point::new(90.0, 90.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
  assert_xy(path[2].2, 20.0, 30.0);
  // Below the parent's box but beside the child: inside the subtree's
  // envelope, so the walk descends, finds nothing, and the parent alone
  // never claims a point outside its box.
  assert_eq!(ids_at(&tree, 40.0, 90.0), vec![1]);
  // Outside the envelope altogether: one rect test ends the walk.
  assert_eq!(ids_at(&tree, 90.0, 150.0), vec![1]);
  // The parent's own hover region is still its box.
  assert_eq!(ids_at(&tree, 40.0, 40.0), vec![1, 2]);
}

#[test]
fn clipping_parent_keeps_its_overflowing_child_unhittable() {
  let mut tree = tree_with_overflowing_child();
  hide_overflow(&mut tree, 2);
  envelopes(&tree);
  assert_eq!(ids_at(&tree, 90.0, 90.0), vec![1]);
}

#[test]
fn unpainted_subtree_descends_without_an_envelope() {
  // No paint walk yet, no envelope: the gate is conservative and descends.
  let tree = tree_with_overflowing_child();
  assert_eq!(ids_at(&tree, 90.0, 90.0), vec![1, 2, 3]);
}

#[test]
fn all_captures_nothing_outside_its_box() {
  let mut tree = tree_with_overflowing_child();
  tree.node_mut(2).interaction =
    Some(hit::HitConfig { pointer_events: Some(hit::PointerEvents::All), ..Default::default() });
  envelopes(&tree);
  assert_eq!(ids_at(&tree, 90.0, 90.0), vec![1]);
  assert_eq!(ids_at(&tree, 40.0, 40.0), vec![1, 2]);
}

fn set_pointer_events(tree: &mut RenderTree, id: u64, value: hit::PointerEvents) {
  tree.node_mut(id).interaction = Some(hit::HitConfig { pointer_events: Some(value), ..Default::default() });
}

// A click-through container (node 2, None) over the root with two children in
// its box: 3 leaves pointerEvents unset, 4 opts back in with Auto.
fn tree_with_click_through_container() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.create_node(2, attached());
  tree.create_node(3, attached());
  tree.create_node(4, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.insert_node(2, 4, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  place(&mut tree, 2, 0.0, 0.0, 200.0, 100.0);
  place(&mut tree, 3, 10.0, 10.0, 50.0, 50.0);
  place(&mut tree, 4, 100.0, 10.0, 50.0, 50.0);
  set_pointer_events(&mut tree, 2, hit::PointerEvents::None);
  set_pointer_events(&mut tree, 4, hit::PointerEvents::Auto);
  tree
}

#[test]
fn none_cascades_to_unset_children() {
  let tree = tree_with_click_through_container();
  // Over the unset child: it inherits None, so the container and the child
  // are both transparent and the root alone is hit.
  assert_eq!(ids_at(&tree, 30.0, 30.0), vec![1]);
  // The container's own box, beside its children: never a target itself.
  assert_eq!(ids_at(&tree, 30.0, 80.0), vec![1]);
}

#[test]
fn auto_child_opts_back_in_under_none_and_skips_it_on_the_path() {
  let tree = tree_with_click_through_container();
  assert_eq!(ids_at(&tree, 120.0, 30.0), vec![1, 4]);
}

#[test]
fn all_hits_its_box_as_one_target_and_never_descends() {
  let mut tree = tree_with_click_through_container();
  set_pointer_events(&mut tree, 2, hit::PointerEvents::All);
  assert_eq!(ids_at(&tree, 30.0, 30.0), vec![1, 2]);
  assert_eq!(ids_at(&tree, 120.0, 30.0), vec![1, 2]);
}

#[test]
fn tap_maps_through_a_transform() {
  // root(1) > framed view(2, transform = translate(100, 50) scale(2)) > child(3)
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_transform(Some([2.0, 0.0, 0.0, 2.0, 100.0, 50.0]));
  tree.create_node(2, v.with_layout());
  tree.create_node(3, attached());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 400.0, 400.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  place(&mut tree, 3, 10.0, 10.0, 50.0, 50.0);
  // Window (140, 90) is box (20, 20) in view 2 ((140 - 100) / 2, (90 - 50) / 2),
  // and (10, 10) in the child.
  let path = DefaultHitTester.hit_test(&tree, Point::new(140.0, 90.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1, 2, 3]);
  assert_xy(path[1].2, 20.0, 20.0);
  assert_xy(path[2].2, 10.0, 10.0);
  // Where the view sat before the frame moved it, only the root is hit.
  let path = DefaultHitTester.hit_test(&tree, Point::new(20.0, 20.0));
  assert_eq!(path.len(), 1);
}

#[test]
fn singular_transform_is_a_clean_miss() {
  // A frame that collapses the box (all zeros) has no inverse: the view and
  // its subtree are a clean miss, the root still hits.
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut v = View::default();
  v.set_transform(Some([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]));
  tree.create_node(2, v.with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 400.0, 400.0);
  place(&mut tree, 2, 0.0, 0.0, 100.0, 100.0);
  let path = DefaultHitTester.hit_test(&tree, Point::new(0.0, 0.0));
  let ids: Vec<u64> = path.iter().map(|&(id, _, _)| id).collect();
  assert_eq!(ids, vec![1]);
}

// The anchor moves a detached box kind's box, and hit testing and bounds
// follow it with the build: a 40 x 20 box whose center sits on (100, 50),
// origin (80, 40), for each of the four box kinds. The oval's center is
// the box's center, so its ellipse moves with it.
#[test]
fn anchored_box_kinds_hit_and_bound_their_anchored_box() {
  let ctx =
    hit::HitContext { size: Size::new(400.0, 300.0), content: Rect::new(Point::zero(), Size::new(400.0, 300.0)) };
  let anchored = Rect::new(Point::new(80.0, 40.0), Size::new(40.0, 20.0));
  let place = |set: &mut dyn FnMut(&str, f32)| {
    set("x", 100.0);
    set("y", 50.0);
    set("w", 40.0);
    set("h", 20.0);
    set("anchorX", 0.5);
    set("anchorY", 0.5);
  };
  let mut rect = Rectangle::default();
  place(&mut |name, v| {
    match name {
      "x" => rect.set_x(Some(v)),
      "y" => rect.set_y(Some(v)),
      "w" => rect.set_w(Some(v)),
      "h" => rect.set_h(Some(v)),
      "anchorX" => rect.set_anchor_x(Some(v)),
      _ => rect.set_anchor_y(Some(v)),
    };
  });
  let mut oval = Oval::default();
  place(&mut |name, v| {
    match name {
      "x" => oval.set_x(Some(v)),
      "y" => oval.set_y(Some(v)),
      "w" => oval.set_w(Some(v)),
      "h" => oval.set_h(Some(v)),
      "anchorX" => oval.set_anchor_x(Some(v)),
      _ => oval.set_anchor_y(Some(v)),
    };
  });
  let mut texture = Texture::default();
  place(&mut |name, v| {
    match name {
      "x" => texture.set_x(Some(v)),
      "y" => texture.set_y(Some(v)),
      "w" => texture.set_w(Some(v)),
      "h" => texture.set_h(Some(v)),
      "anchorX" => texture.set_anchor_x(Some(v)),
      _ => texture.set_anchor_y(Some(v)),
    };
  });
  let mut shader = Shader::default();
  place(&mut |name, v| {
    match name {
      "x" => shader.set_x(Some(v)),
      "y" => shader.set_y(Some(v)),
      "w" => shader.set_w(Some(v)),
      "h" => shader.set_h(Some(v)),
      "anchorX" => shader.set_anchor_x(Some(v)),
      _ => shader.set_anchor_y(Some(v)),
    };
  });
  let size = Size::new(400.0, 300.0);
  assert_eq!(rect.local_bounds(size), anchored);
  assert_eq!(oval.local_bounds(size), anchored);
  assert_eq!(texture.local_bounds(size), anchored);
  assert_eq!(shader.local_bounds(size), anchored);
  // Inside the anchored box, near its top-left corner (and the center for
  // the oval); outside it at the unanchored origin's interior, where the
  // box sat without the anchor.
  let inside = Point::new(82.0, 42.0);
  let center = Point::new(100.0, 50.0);
  let unanchored = Point::new(130.0, 65.0);
  for (kind, hits) in
    [("rect", &rect as &dyn Hittable), ("texture", &texture as &dyn Hittable), ("shader", &shader as &dyn Hittable)]
  {
    assert!(hits.is_in_bounds(inside, &ctx), "{kind}");
    assert!(hits.is_in_bounds(center, &ctx), "{kind}");
    assert!(!hits.is_in_bounds(unanchored, &ctx), "{kind}");
  }
  assert!(oval.is_in_bounds(center, &ctx));
  assert!(!oval.is_in_bounds(inside, &ctx), "the box corner is outside the ellipse");
  assert!(!oval.is_in_bounds(unanchored, &ctx));
}

// Through the walk: a detached rect anchored at its bottom-right corner on
// (100, 100) of a 200 x 200 root covers (60, 80)..(100, 100), and nothing
// past the point.
#[test]
fn anchored_detached_rect_hits_through_the_tree() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  let mut rect = Rectangle::default();
  rect.set_x(Some(100.0));
  rect.set_y(Some(100.0));
  rect.set_w(Some(40.0));
  rect.set_h(Some(20.0));
  rect.set_anchor_x(Some(1.0));
  rect.set_anchor_y(Some(1.0));
  tree.create_node(2, rect.no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 200.0, 200.0);
  let ids = |tree: &RenderTree, x: f32, y: f32| -> Vec<u64> {
    DefaultHitTester.hit_test(tree, Point::new(x, y)).iter().map(|&(id, _, _)| id).collect()
  };
  assert_eq!(ids(&tree, 70.0, 90.0), vec![1, 2]);
  assert_eq!(ids(&tree, 105.0, 105.0), vec![1]);
  assert_eq!(ids(&tree, 55.0, 90.0), vec![1]);
}

// A chain whose card in perspective has no point under the window point
// (the pointer is behind its eye): the card and every node below get the
// point at negative infinity, and the arrays stay as long as the chain, so
// a frozen gesture's deliveries go on.
#[test]
fn locals_past_a_plane_the_point_is_behind_the_eye_of_are_negative_infinity() {
  let mut tree = RenderTree::new();
  tree.create_node(1, attached());
  tree.root = Some(1);
  place(&mut tree, 1, 0.0, 0.0, 800.0, 600.0);
  let mut card = View::default();
  card.set_perspective(Some(150.0));
  card.set_rotate_y(Some(1.0));
  tree.create_node(2, card.with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  place(&mut tree, 2, 100.0, 100.0, 600.0, 200.0);
  tree.create_node(3, attached());
  tree.insert_node(2, 3, None).expect("insert");
  place(&mut tree, 3, 50.0, 20.0, 400.0, 160.0);
  let along = |x: usize| Point::new(x as f32 + 0.5, 200.0);
  let card_local = |p: Point| locals_along_path(&tree, &[1, 2], p)[1];
  // A window point a point of the card in front of the eye is painted at:
  // a point in every frame down the chain.
  let seen = (0..800).map(along).find(|&p| card_local(p).is_some()).expect("a window point on the card");
  let seen = locals_along_path(&tree, &[1, 2, 3], seen);
  assert_eq!(seen.len(), 3);
  assert!(seen.iter().flatten().filter(|p| p.x.is_finite() && p.y.is_finite()).count() == 3, "{seen:?}");
  // A window point only the part behind the eye would project to: none in
  // the card's frame, nor in any frame below it.
  let behind = (0..800).map(along).find(|&p| card_local(p).is_none()).expect("a window point behind the card's eye");
  assert_eq!(locals_along_path(&tree, &[1, 2, 3], behind), vec![Some(behind), None, None]);
}
