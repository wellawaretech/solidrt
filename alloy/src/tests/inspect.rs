// What a test or a dev tool reads a node by: the label, `find`,
// `visibility`, `pointer_events`, `path_to` and `hit_path`
// (rendertree/tree/inspect.rs).

use taffy::style::Overflow;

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
  l.laid_out = true;
}

fn view(tree: &mut RenderTree, id: u64, parent: Option<u64>, (x, y, w, h): (f32, f32, f32, f32)) {
  tree.create_node(id, attached());
  if let Some(parent) = parent {
    tree.insert_node(parent, id, None).expect("insert");
  }
  place(tree, id, x, y, w, h);
}

// A 200x200 root with a 100x100 panel at (10, 10) and two labelled boxes
// in it, the second below the panel's bottom edge.
fn panel() -> RenderTree {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 200.0, 200.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (10.0, 10.0, 100.0, 100.0));
  view(&mut tree, 3, Some(2), (0.0, 0.0, 50.0, 50.0));
  view(&mut tree, 4, Some(2), (0.0, 150.0, 50.0, 50.0));
  tree.node_mut(3).label = Some("first".to_string());
  tree.node_mut(4).label = Some("second".to_string());
  tree
}

fn found(tree: &RenderTree, root: Option<u64>, query: NodeQuery) -> Vec<u64> {
  tree.find(root, &query, 100).expect("the root exists").iter().map(|m| m.node.id).collect()
}

fn by_label(label: Match<'_>) -> NodeQuery<'_> {
  NodeQuery { kind: None, text: Match::Any, label }
}

#[test]
fn find_matches_a_label_exactly_and_reports_the_path() {
  let tree = panel();
  assert_eq!(found(&tree, None, by_label(Match::Exact("second"))), vec![4]);
  assert_eq!(found(&tree, None, by_label(Match::Exact("Second"))), Vec::<u64>::new());
  assert_eq!(found(&tree, None, by_label(Match::Exact("sec"))), Vec::<u64>::new());
  assert_eq!(found(&tree, None, by_label(Match::Present)), vec![3, 4]);
  let matches = tree.find(None, &by_label(Match::Exact("second")), 100).expect("a tree");
  assert_eq!(matches[0].path, vec![1, 2, 4]);
  assert_eq!(matches[0].node.label.as_deref(), Some("second"));
}

#[test]
fn find_is_scoped_by_its_root_kind_and_limit() {
  let tree = panel();
  let views = NodeQuery { kind: Some("view"), text: Match::Any, label: Match::Any };
  assert_eq!(found(&tree, None, views), vec![1, 2, 3, 4]);
  let views = NodeQuery { kind: Some("view"), text: Match::Any, label: Match::Any };
  assert_eq!(found(&tree, Some(2), views), vec![2, 3, 4]);
  let texts = NodeQuery { kind: Some("text"), text: Match::Any, label: Match::Any };
  assert_eq!(found(&tree, None, texts), Vec::<u64>::new());
  assert_eq!(tree.find(None, &by_label(Match::Present), 1).expect("a tree").len(), 1);
  assert!(tree.find(Some(99), &by_label(Match::Present), 100).is_none());
}

// The loose query a person types matches a label as it matches a text.
#[test]
fn the_loose_query_matches_a_part_of_a_label() {
  let tree = panel();
  let ids: Vec<u64> = tree.snapshot_matches(None, "SEC", 100).expect("a tree").iter().map(|m| m.node.id).collect();
  assert_eq!(ids, vec![4]);
}

// How far a cut edge may land from the clip's edge: the crossings are
// computed in floats, from corners a rotation already rounded.
const CROSSING_SLACK: f32 = 1e-3;

fn inside(outer: Rect, inner: Rect) -> bool {
  outer.inflate(CROSSING_SLACK, CROSSING_SLACK).contains_rect(&inner)
}

// Whether anything cut the node's painted quad.
fn cut(tree: &RenderTree, id: u64) -> bool {
  matches!(tree.visibility(id), Visibility::Visible { cut: true, .. })
}

fn seen(tree: &RenderTree, id: u64) -> bool {
  !matches!(tree.visibility(id), Visibility::Hidden(_))
}

// The part seen, as bounds and aim.
fn part(tree: &RenderTree, id: u64) -> (Rect, Point) {
  match tree.visibility(id) {
    Visibility::Visible { bounds, aim, .. } => (bounds, aim),
    hidden => panic!("node {id} is not visible: {hidden:?}"),
  }
}

#[test]
fn a_node_overflowing_a_visible_parent_is_visible() {
  let tree = panel();
  assert!(seen(&tree, 3));
  // The panel does not clip: the box below its edge is painted, inside
  // the window.
  assert!(seen(&tree, 4));
}

#[test]
fn a_clipping_ancestor_cuts_what_is_outside_its_box() {
  let mut tree = panel();
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  assert!(seen(&tree, 3));
  assert!(!seen(&tree, 4));
  // The clip is per axis: a horizontal one leaves the box below alone.
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Visible;
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  assert!(seen(&tree, 4));
}

#[test]
fn the_window_cuts_what_is_outside_it() {
  let mut tree = panel();
  place(&mut tree, 4, 0.0, 250.0, 50.0, 50.0);
  assert!(!seen(&tree, 4));
  // A part inside is enough.
  place(&mut tree, 4, 0.0, 170.0, 50.0, 50.0);
  assert!(seen(&tree, 4));
}

#[test]
fn opacity_multiplies_up_the_chain() {
  let mut tree = panel();
  let ElementKind::View(panel_view) = &mut tree.node_mut(2).kind else { panic!("a view") };
  panel_view.set_opacity(Some(0.0));
  assert!(!seen(&tree, 3));
  assert!(!seen(&tree, 2));
  assert!(seen(&tree, 1));
}

#[test]
fn a_node_without_area_off_the_tree_or_exiting_is_not_visible() {
  let mut tree = panel();
  place(&mut tree, 3, 0.0, 0.0, 0.0, 50.0);
  assert!(!seen(&tree, 3));
  // Created, never inserted.
  view(&mut tree, 5, None, (0.0, 0.0, 10.0, 10.0));
  assert!(!seen(&tree, 5));
  assert!(!seen(&tree, 99));
  tree.node_mut(2).lifecycle.exiting = true;
  assert!(!seen(&tree, 4));
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
  Rect::new(Point::new(x, y), Size::new(w, h))
}

#[test]
fn visibility_is_the_box_where_nothing_cuts_it() {
  let tree = panel();
  let (bounds, aim) = part(&tree, 3);
  assert!(!cut(&tree, 3));
  // Exactly the painted box, not a recomputation an ulp off it.
  assert_eq!(Some(bounds), tree.bounding_box_viewport(3));
  assert_eq!(aim, Point::new(35.0, 35.0));
}

#[test]
fn visibility_is_the_box_cut_by_its_clipping_ancestors() {
  let mut tree = panel();
  // Cut on one axis: the panel clips vertically, the box hangs out below.
  place(&mut tree, 4, 0.0, 80.0, 150.0, 50.0);
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  assert_eq!(part(&tree, 4), (rect(10.0, 90.0, 150.0, 20.0), Point::new(85.0, 100.0)));
  // Cut on both: the panel clips horizontally too.
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  assert_eq!(part(&tree, 4), (rect(10.0, 90.0, 100.0, 20.0), Point::new(60.0, 100.0)));
}

#[test]
fn visibility_is_the_box_cut_by_the_window() {
  let mut tree = panel();
  place(&mut tree, 4, 0.0, 170.0, 50.0, 50.0);
  assert_eq!(part(&tree, 4), (rect(10.0, 180.0, 50.0, 20.0), Point::new(35.0, 190.0)));
}

// A bar rotated an eighth of a turn and cut by the window's bottom right:
// the bounds of its box cut by the window (box against box) center on the
// page beside it, 60 points off the bar. Cut along its quad, the bounds are
// the cut bar's, and the aim, the centroid, is on the bar.
#[test]
fn a_rotated_node_is_cut_along_its_quad_and_aimed_inside_it() {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 320.0, 300.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (100.0, 145.0, 400.0, 10.0));
  let ElementKind::View(bar) = &mut tree.node_mut(2).kind else { panic!("a view") };
  bar.set_rotate(Some(std::f32::consts::FRAC_PI_4));
  let painted = tree.bounding_box_viewport(2).expect("the bar's box");
  let (bounds, aim) = part(&tree, 2);
  assert!(inside(rect(0.0, 0.0, 320.0, 300.0), bounds), "{bounds:?} is inside the window");
  assert!(bounds.size.height < painted.size.height.min(300.0), "{bounds:?} is the cut bar's, not the cut box's");
  // The box cut box against box centers off the bar, on the root.
  let boxed = painted.intersection(&rect(0.0, 0.0, 320.0, 300.0)).expect("the box is in the window");
  assert_eq!(tree.hit_path(boxed.center()).last(), Some(&1));
  assert_eq!(tree.hit_path(aim).last(), Some(&2), "{aim:?}");
}

// A clipper rotated an eighth of a turn cuts along its own edges: a child
// far wider than it is seen where the rotated box covers it, and aimed
// there, where box against box would aim at the clipper beside it.
#[test]
fn a_rotated_clipper_cuts_along_its_own_edges() {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 400.0, 400.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (0.0, 0.0, 200.0, 200.0));
  view(&mut tree, 3, Some(2), (0.0, 0.0, 2000.0, 30.0));
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  let ElementKind::View(card) = &mut tree.node_mut(2).kind else { panic!("a view") };
  card.set_rotate(Some(std::f32::consts::FRAC_PI_4));
  let (bounds, aim) = part(&tree, 3);
  let card_box = tree.bounding_box_viewport(2).expect("the card's box");
  assert!(inside(card_box, bounds), "{bounds:?} is inside {card_box:?}");
  let boxed = tree
    .bounding_box_viewport(3)
    .and_then(|child| child.intersection(&card_box))
    .and_then(|cut| cut.intersection(&rect(0.0, 0.0, 400.0, 400.0)))
    .expect("the child's box meets the card's");
  assert_eq!(tree.hit_path(boxed.center()).last(), Some(&2));
  assert_eq!(tree.hit_path(aim).last(), Some(&3), "{aim:?}");
}

// A clipper with no extent on the axis it leaves alone still clips the
// other: a zero-height box with overflow-x hidden is a vertical strip, and
// a zero-width one with overflow-y hidden a horizontal one.
#[test]
fn a_box_with_no_extent_across_still_clips_its_axis() {
  let mut tree = panel();
  place(&mut tree, 2, 10.0, 10.0, 100.0, 0.0);
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  place(&mut tree, 3, 50.0, 0.0, 100.0, 50.0);
  assert_eq!(part(&tree, 3), (rect(60.0, 10.0, 50.0, 50.0), Point::new(85.0, 35.0)));
  assert!(cut(&tree, 3));
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Visible;
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  place(&mut tree, 2, 10.0, 10.0, 0.0, 100.0);
  place(&mut tree, 3, 0.0, 50.0, 50.0, 100.0);
  assert_eq!(part(&tree, 3), (rect(10.0, 60.0, 50.0, 50.0), Point::new(35.0, 85.0)));
  // No extent on the axis it clips: nothing is left.
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Clipped(2)));
}

// A clipper rotated an eighth of a turn snips the four corners off a
// square that sits upright in the window (rotated back inside it): every
// side keeps a point at its extreme, so the bounds are the box's, but the
// quad was cut.
#[test]
fn a_cut_that_keeps_the_bounds_is_still_a_cut() {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 200.0, 200.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (50.0, 50.0, 100.0, 100.0));
  view(&mut tree, 3, Some(2), (5.0, 5.0, 90.0, 90.0));
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  let ElementKind::View(card) = &mut tree.node_mut(2).kind else { panic!("a view") };
  card.set_rotate(Some(std::f32::consts::FRAC_PI_4));
  let ElementKind::View(square) = &mut tree.node_mut(3).kind else { panic!("a view") };
  square.set_rotate(Some(-std::f32::consts::FRAC_PI_4));
  let (bounds, aim) = part(&tree, 3);
  let painted = tree.bounding_box_viewport(3).expect("the square's box");
  assert!(inside(painted, bounds) && inside(bounds, painted), "{bounds:?} keeps {painted:?}");
  assert!(cut(&tree, 3));
  assert_eq!(tree.hit_path(aim).last(), Some(&3), "{aim:?}");
}

#[test]
fn a_hidden_node_says_why() {
  let mut tree = panel();
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::Clipped(2)));
  // The window is the root.
  place(&mut tree, 3, 0.0, 250.0, 50.0, 50.0);
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Visible;
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Clipped(1)));
  place(&mut tree, 3, 0.0, 0.0, 0.0, 50.0);
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Empty));
  // The nearest node whose own opacity is 0, itself or an ancestor.
  let ElementKind::View(panel_view) = &mut tree.node_mut(2).kind else { panic!("a view") };
  panel_view.set_opacity(Some(0.0));
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::Transparent(2)));
  assert_eq!(tree.visibility(2), Visibility::Hidden(Hidden::Transparent(2)));
  let ElementKind::View(own) = &mut tree.node_mut(4).kind else { panic!("a view") };
  own.set_opacity(Some(0.0));
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::Transparent(4)));
  tree.node_mut(2).lifecycle.exiting = true;
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::Transparent(4)));
  let ElementKind::View(own) = &mut tree.node_mut(4).kind else { panic!("a view") };
  own.set_opacity(None);
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::Exiting));
  // Not displayed: the nearest display: none node, named before the rest.
  tree.node_mut(2).layout_data_mut().style.display = taffy::style::Display::None;
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::NotDisplayed(2)));
  tree.node_mut(4).layout_data_mut().style.display = taffy::style::Display::None;
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::NotDisplayed(4)));
  // Created, never inserted; and no node at all.
  view(&mut tree, 5, None, (0.0, 0.0, 10.0, 10.0));
  assert_eq!(tree.visibility(5), Visibility::Hidden(Hidden::Unmounted));
  assert_eq!(tree.visibility(99), Visibility::Hidden(Hidden::Unmounted));
  // A box of no area is Empty, under a faded or an exiting ancestor too.
  let mut tree = panel();
  place(&mut tree, 3, 0.0, 0.0, 0.0, 0.0);
  let ElementKind::View(panel_view) = &mut tree.node_mut(2).kind else { panic!("a view") };
  panel_view.set_opacity(Some(0.0));
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Empty));
  tree.node_mut(2).lifecycle.exiting = true;
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Empty));
}

#[test]
fn pointer_events_cascade_from_the_nearest_declaration() {
  let mut tree = panel();
  assert_eq!(tree.pointer_events(4), Some(PointerEvents::Auto));
  tree.node_mut(2).interaction = Some(HitConfig { pointer_events: Some(PointerEvents::None), ..Default::default() });
  assert_eq!(tree.pointer_events(4), Some(PointerEvents::None));
  tree.node_mut(4).interaction = Some(HitConfig { pointer_events: Some(PointerEvents::All), ..Default::default() });
  assert_eq!(tree.pointer_events(4), Some(PointerEvents::All));
  assert_eq!(tree.pointer_events(1), Some(PointerEvents::Auto));
  assert_eq!(tree.pointer_events(99), None);
}

#[test]
fn the_path_and_the_hit_path_run_root_first() {
  let tree = panel();
  assert_eq!(tree.path_to(4), Some(vec![1, 2, 4]));
  assert_eq!(tree.path_to(99), None);
  assert_eq!(tree.hit_path(Point::new(20.0, 20.0)), vec![1, 2, 3]);
  assert_eq!(tree.hit_path(Point::new(500.0, 500.0)), Vec::<u64>::new());
}

#[test]
fn describe_names_a_node_by_its_label_or_its_id() {
  let tree = panel();
  assert_eq!(tree.describe(3), "view labelled \"first\"");
  assert_eq!(tree.describe(2), "view #2");
  assert_eq!(tree.describe(99), "node #99");
  assert_eq!(tree.running_transition(), None);
}

// -- Texts: the aim is in the glyphs the hit test takes, cut to the frame --

// A tree with a root 400 x 300 and a cell (node 2) placed at `cell`, the
// view `edit` writes; returns it with the text platform the texts lay out
// on.
fn cell(at: (f32, f32, f32, f32), edit: impl FnOnce(&mut View)) -> (RenderTree, PlatformContext) {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 400.0, 300.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), at);
  let ElementKind::View(v) = &mut tree.node_mut(2).kind else { panic!("a view") };
  edit(v);
  (tree, super::text_platform())
}

// A detached text (node 3) in the cell, written by `edit`, holding `spans`
// (nodes 4 on) or, with none, `plain` as its own text; laid out as paint
// lays it out in the cell's frame.
fn detached_text(tree: &mut RenderTree, platform: &PlatformContext, edit: impl FnOnce(&mut Text), spans: &[&str]) {
  let mut text = Text::default();
  edit(&mut text);
  tree.create_node(3, text.no_layout());
  tree.insert_node(2, 3, None).expect("insert the text");
  for (i, span) in spans.iter().enumerate() {
    let id = 4 + i as u64;
    tree.create_node(id, Span { text: span.to_string(), ..Default::default() }.no_layout());
    tree.insert_node(3, id, None).expect("insert a span");
  }
  lay_out(tree, platform, 3);
}

// The text laid out at its hit frame, as paint does.
fn lay_out(tree: &RenderTree, platform: &PlatformContext, id: u64) {
  let frame = tree.content_fallback(id).expect("a frame");
  let content = tree.node(id).content_box().unwrap_or(Rect::new(Point::zero(), frame));
  let ElementKind::Text(text) = &tree.node(id).kind else { panic!("a text") };
  text.painted_extent(platform, content);
}

// Every aim reaches its node: the hit test at it lands on the node or on
// something inside it (a text's span).
fn aims_at_itself(tree: &RenderTree, id: u64) {
  let (_, aim) = part(tree, id);
  assert!(tree.hit_path(aim).contains(&id), "node {id} aimed at {aim:?} is hit along {:?}", tree.hit_path(aim));
}

// An end-anchored label at the cell's right edge runs out to the left of
// its frame: the aim is in the part of its run inside the frame.
#[test]
fn an_end_anchored_span_is_aimed_inside_its_frame() {
  let (mut tree, platform) = cell((200.0, 0.0, 100.0, 30.0), |_| {});
  detached_text(
    &mut tree,
    &platform,
    |t| {
      t.set_anchor(Some(TextAnchor::End));
      t.set_x(Some(100.0));
    },
    &["a long label text here that runs out"],
  );
  aims_at_itself(&tree, 4);
  aims_at_itself(&tree, 3);
}

// A big word started near the cell's right edge: only its first sliver is
// in the frame, and the aim is there.
#[test]
fn a_span_past_its_frame_is_aimed_at_the_part_inside() {
  let (mut tree, platform) = cell((0.0, 0.0, 100.0, 40.0), |_| {});
  detached_text(
    &mut tree,
    &platform,
    |t| {
      t.set_anchor(Some(TextAnchor::Start));
      t.set_x(Some(85.0));
      t.set_font_size(Some(30.0));
    },
    &["wide"],
  );
  aims_at_itself(&tree, 4);
}

// In a scrolled clipper the text's frame moves with the content: the aim
// is where the frame and the clipper overlap, never on the frame's
// exclusive edge.
#[test]
fn a_span_in_a_scrolled_clipper_is_aimed_inside_frame_and_clip() {
  let (mut tree, platform) = cell((0.0, 0.0, 60.0, 30.0), |v| {
    v.set_scroll_x(Some(30.0));
  });
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  detached_text(
    &mut tree,
    &platform,
    |t| {
      t.set_anchor(Some(TextAnchor::Start));
    },
    &["alphabetical ", "order"],
  );
  aims_at_itself(&tree, 4);
}

// A text that is one span (the text a JSX string child makes) is aimed in
// its own glyphs inside the frame, not at the center of its ink, which is
// past the frame.
#[test]
fn a_plain_text_wider_than_its_cell_is_aimed_inside_its_frame() {
  let (mut tree, platform) = cell((0.0, 0.0, 100.0, 40.0), |_| {});
  detached_text(
    &mut tree,
    &platform,
    |t| {
      t.set_anchor(Some(TextAnchor::Start));
      t.set_x(Some(60.0));
    },
    &["a label wider than its cell"],
  );
  aims_at_itself(&tree, 3);
  let (_, aim) = part(&tree, 3);
  assert!(aim.x < 100.0, "{aim:?} is inside the cell's frame");
}

// A text whose glyphs all lie past its frame is painted but takes no
// pointer; a span its maxLines cut off has no glyph laid out.
#[test]
fn glyphs_out_of_the_frame_or_cut_off_take_no_pointer() {
  let (mut tree, platform) = cell((0.0, 0.0, 100.0, 40.0), |_| {});
  detached_text(
    &mut tree,
    &platform,
    |t| {
      t.set_anchor(Some(TextAnchor::Start));
      t.set_x(Some(150.0));
    },
    &["out of reach"],
  );
  let Visibility::OutOfReach { bounds, cut, by } = tree.visibility(3) else { panic!("{:?}", tree.visibility(3)) };
  assert_eq!((cut, by), (false, 3));
  assert_eq!(bounds.origin.x, 150.0);
  assert!(!tree.hit_path(bounds.center()).contains(&3));
  // Clipped at the cell, the same glyphs are painted nowhere.
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Clipped(2)));

  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 400.0, 300.0));
  tree.root = Some(1);
  let mut text = Text::default();
  text.set_max_lines(Some(1));
  tree.create_node(3, text.with_layout());
  tree.insert_node(1, 3, None).expect("insert the text");
  place(&mut tree, 3, 0.0, 0.0, 80.0, 30.0);
  tree.create_node(4, Span { text: "first words here ".to_string(), ..Default::default() }.no_layout());
  tree.insert_node(3, 4, None).expect("insert a span");
  tree.create_node(5, Span { text: "second".to_string(), ..Default::default() }.no_layout());
  tree.insert_node(3, 5, None).expect("insert a span");
  lay_out(&tree, &super::text_platform(), 3);
  aims_at_itself(&tree, 4);
  assert_eq!(tree.visibility(5), Visibility::Hidden(Hidden::NoGlyphs));
}

// A label in a cell of no size (a pin with its name) is painted whole; its
// span, whose box is that frame, is seen by its glyphs all the same.
#[test]
fn a_label_in_a_cell_of_no_size_is_painted_out_of_reach() {
  let (mut tree, platform) = cell((100.0, 50.0, 0.0, 0.0), |_| {});
  detached_text(
    &mut tree,
    &platform,
    |t| {
      t.set_anchor(Some(TextAnchor::Middle));
    },
    &["Pinned"],
  );
  for id in [3, 4] {
    let Visibility::OutOfReach { bounds, by: 3, .. } = tree.visibility(id) else {
      panic!("node {id}: {:?}", tree.visibility(id))
    };
    assert!(bounds.size.width > 0.0 && bounds.contains(Point::new(100.0, 55.0)), "node {id}: {bounds:?}");
  }
  // Faded out above, it is not painted.
  let ElementKind::View(v) = &mut tree.node_mut(2).kind else { panic!("a view") };
  v.set_opacity(Some(0.0));
  for id in [3, 4] {
    assert_eq!(tree.visibility(id), Visibility::Hidden(Hidden::Transparent(2)));
  }
}

// The spans of such a label are cut and hidden as they are painted: whole
// and uncut in view, named clipped by what clips them.
#[test]
fn a_span_past_a_box_of_no_size_is_cut_as_it_is_painted() {
  let pin = |at| {
    let (mut tree, platform) = cell(at, |_| {});
    detached_text(
      &mut tree,
      &platform,
      |t| {
        t.set_anchor(Some(TextAnchor::Middle));
      },
      &["Pinned ", "name"],
    );
    tree
  };
  let mut tree = pin((100.0, 50.0, 0.0, 0.0));
  for id in [4, 5] {
    let Visibility::OutOfReach { cut, by: 3, .. } = tree.visibility(id) else { panic!("{:?}", tree.visibility(id)) };
    assert!(!cut, "node {id} is whole");
  }
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  let outside = pin((500.0, 50.0, 0.0, 0.0));
  for id in [3, 4, 5] {
    assert_eq!(tree.visibility(id), Visibility::Hidden(Hidden::Clipped(2)), "node {id} in a cell that clips");
    assert_eq!(outside.visibility(id), Visibility::Hidden(Hidden::Clipped(1)), "node {id} outside the window");
  }
  // At the window's edge a part is left, and it is cut.
  let edge = pin((400.0, 50.0, 0.0, 0.0));
  let Visibility::OutOfReach { bounds, cut: true, .. } = edge.visibility(4) else { panic!("{:?}", edge.visibility(4)) };
  assert_eq!(bounds.max_x(), 400.0);
}

// An empty label paints nothing: it is not visible, whatever its cell.
#[test]
fn an_empty_detached_text_is_not_visible() {
  let (mut tree, platform) = cell((100.0, 50.0, 200.0, 40.0), |_| {});
  detached_text(
    &mut tree,
    &platform,
    |t| {
      t.set_anchor(Some(TextAnchor::Start));
    },
    &[],
  );
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Empty));
}

// A text not laid out at its current state (changed since its last paint)
// is hit in its frame, and aimed there; its spans, hit by their runs
// alone, are not.
#[test]
fn a_text_with_no_run_laid_out_is_aimed_in_its_frame() {
  let (mut tree, platform) = cell((0.0, 0.0, 100.0, 40.0), |_| {});
  detached_text(&mut tree, &platform, |_| {}, &["laid out"]);
  tree.edit(4, |el| match &mut el.kind {
    ElementKind::Span(s) => s.set_text("changed since".into()),
    _ => unreachable!(),
  });
  aims_at_itself(&tree, 3);
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::NoGlyphs));
}

// A span's box is its text's frame, so its aim is not the box's center:
// `centered` says so, and the record writes the aim.
#[test]
fn an_uncut_span_is_aimed_off_its_box_center() {
  let (mut tree, platform) = cell((20.0, 20.0, 120.0, 200.0), |_| {});
  tree.create_node(3, Text::default().with_layout());
  tree.insert_node(2, 3, None).expect("insert the text");
  place(&mut tree, 3, 0.0, 0.0, 120.0, 200.0);
  for (i, span) in ["first words that wrap over lines ", "tail"].iter().enumerate() {
    let id = 4 + i as u64;
    tree.create_node(id, Span { text: span.to_string(), ..Default::default() }.no_layout());
    tree.insert_node(3, id, None).expect("insert a span");
  }
  lay_out(&tree, &platform, 3);
  let Visibility::Visible { aim, cut, centered, bounds, .. } = tree.visibility(5) else { panic!("the tail is seen") };
  assert!(!cut && !centered);
  assert_eq!(tree.hit_path(aim).last(), Some(&5), "{aim:?}");
  assert_ne!(tree.hit_path(bounds.center()).last(), Some(&5), "the box's center is on other words");
  assert!(matches!(tree.visibility(2), Visibility::Visible { centered: true, .. }));
}

// A deterministic generator for the fuzz below.
struct Lcg(u64);

impl Lcg {
  fn next(&mut self) -> f32 {
    // Knuth's MMIX constants; the top 24 bits are the sample.
    self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
  }

  fn range(&mut self, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * self.next()
  }
}

// The random-box test's shape: how many cases, the window, and how often
// and how far each feature is drawn.
const FUZZ_ROUNDS: usize = 20_000;
const FUZZ_SEED: u64 = 42;
const FUZZ_WINDOW: (f32, f32) = (400.0, 300.0);
// How often the clipper is scrolled thousands of points out, and how far.
const FUZZ_FAR_SHARE: f32 = 0.3;
const FUZZ_FAR_SCROLL: f32 = 5000.0;
// How often the box is a sliver at the clipper's right edge, and the range
// of its thickness, in powers of ten of a point.
const FUZZ_SLIVER_SHARE: f32 = 0.4;
const FUZZ_SLIVER_POWERS: (f32, f32) = (-6.0, 0.0);
// How often the clipper clips x alone (below), y alone (above 1 minus it),
// or both.
const FUZZ_ONE_AXIS_SHARE: f32 = 0.2;
const FUZZ_TURN_SHARE: f32 = 0.3;
const FUZZ_SCALE_SHARE: f32 = 0.2;
const FUZZ_SCALE_RANGE: (f32, f32) = (0.1, 3.0);
const FUZZ_NEAR_SCROLL_SHARE: f32 = 0.3;
const FUZZ_NEAR_SCROLL: f32 = 100.0;
// How often the clipper, and the box, are turned in depth, and the range
// of the perspective: below about 150 points a box this size reaches behind
// the eye, so its plane straddles the eye's.
const FUZZ_PERSPECTIVE_SHARE: f32 = 0.3;
const FUZZ_PERSPECTIVE_RANGE: (f32, f32) = (50.0, 800.0);
const FUZZ_DEPTH_TURN: f32 = 1.2;
// The hit scan a Hidden answer is checked against: the grid step, and how
// many Hidden answers are scanned (the scan is a hit test per grid point).
const FUZZ_SCAN_STEP: f32 = 5.0;
// How often the clipper or the box has a design size, and its range.
const FUZZ_DESIGN_SHARE: f32 = 0.2;
const FUZZ_DESIGN_RANGE: (f32, f32) = (20.0, 400.0);
// How often the box holds a leaf shape (a rounded rect, an oval or a
// diamond path, a third each).
const FUZZ_LEAF_SHARE: f32 = 0.5;
// How far around a scanned point the hit must hold for it to count: well
// above the thinnest part a pointer is aimed into (geometry.rs
// MIN_PART_THICKNESS), so a hit on a hair does not.
const FUZZ_SCAN_MARGIN: f32 = 0.05;
const FUZZ_SCANS: usize = 300;

// A detached box is aimed at where its anchor puts it: a 40 x 20 box whose
// center sits on (100, 50) is reported and aimed there, not at the box the
// same x and y give without an anchor.
#[test]
fn an_anchored_box_is_aimed_where_its_anchor_puts_it() {
  macro_rules! anchored {
    ($kind:ty) => {{
      let mut shape = <$kind>::default();
      shape.set_x(Some(100.0));
      shape.set_y(Some(50.0));
      shape.set_w(Some(40.0));
      shape.set_h(Some(20.0));
      shape.set_anchor_x(Some(0.5));
      shape.set_anchor_y(Some(0.5));
      shape.no_layout()
    }};
  }
  let shapes = [
    ("rect", anchored!(Rectangle)),
    ("oval", anchored!(Oval)),
    ("texture", anchored!(Texture)),
    ("shader", anchored!(Shader)),
  ];
  for (kind, element) in shapes {
    let mut tree = RenderTree::new();
    view(&mut tree, 1, None, (0.0, 0.0, 400.0, 300.0));
    tree.root = Some(1);
    tree.create_node(2, element);
    tree.insert_node(1, 2, None).expect("insert");
    let Visibility::Visible { bounds, aim, cut, .. } = tree.visibility(2) else { panic!("{kind} is visible") };
    assert_eq!(bounds, Rect::new(Point::new(80.0, 40.0), Size::new(40.0, 20.0)), "{kind}");
    assert_eq!(aim, Point::new(100.0, 50.0), "{kind}");
    assert!(!cut, "{kind}");
    assert_eq!(tree.hit_path(aim), vec![1, 2], "{kind}");
  }
}

// Boxes in a clipper placed at random, slivers at its edge a millionth of a
// point to a point wide among them, scrolled thousands of points out,
// rotated, scaled, and turned in depth under a perspective strong enough to
// put part of them behind the eye (clipper and box alike): every Visible
// aim lands on its node, and a node answered Hidden (but for a faded one,
// which the hit test still takes) has no point of a grid scan of the window
// that lands on it.
#[test]
fn every_aim_of_random_boxes_hits_its_node() {
  let mut rng = Lcg(FUZZ_SEED);
  let (mut misses, mut wrongly_hidden, mut scans) = (Vec::new(), Vec::new(), 0);
  let (mut outside, mut visible_scans) = (Vec::new(), 0);
  let turn = |rng: &mut Lcg| rng.range(-std::f32::consts::PI, std::f32::consts::PI);
  for round in 0..FUZZ_ROUNDS {
    let mut tree = RenderTree::new();
    view(&mut tree, 1, None, (0.0, 0.0, FUZZ_WINDOW.0, FUZZ_WINDOW.1));
    tree.root = Some(1);
    let far = rng.next() < FUZZ_FAR_SHARE;
    let offset = if far { rng.range(0.0, FUZZ_FAR_SCROLL) } else { 0.0 };
    let clipper = (rng.range(-50.0, 300.0), rng.range(-50.0, 200.0), rng.range(0.0, 200.0), rng.range(0.0, 200.0));
    view(&mut tree, 2, Some(1), clipper);
    let width = rng.range(0.0, 300.0);
    let sliver = rng.next() < FUZZ_SLIVER_SHARE;
    let thickness = 10f32.powf(rng.range(FUZZ_SLIVER_POWERS.0, FUZZ_SLIVER_POWERS.1));
    let x = if sliver { clipper.2 - thickness + offset } else { rng.range(-100.0, 250.0) + offset };
    view(&mut tree, 3, Some(2), (x, rng.range(-100.0, 250.0), width, rng.range(0.0, 300.0)));
    let axes = rng.next();
    if axes < 1.0 - FUZZ_ONE_AXIS_SHARE {
      tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
    }
    if axes > FUZZ_ONE_AXIS_SHARE {
      tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
    }
    let (turn_clipper, turn_box) = (rng.next() < FUZZ_TURN_SHARE, rng.next() < FUZZ_TURN_SHARE);
    let scale = rng.next() < FUZZ_SCALE_SHARE;
    let ElementKind::View(v) = &mut tree.node_mut(2).kind else { panic!("a view") };
    if turn_clipper {
      v.set_rotate(Some(turn(&mut rng)));
    }
    if far {
      v.set_scroll_x(Some(offset));
    } else if rng.next() < FUZZ_NEAR_SCROLL_SHARE {
      v.set_scroll_x(Some(rng.range(0.0, FUZZ_NEAR_SCROLL)));
      v.set_scroll_y(Some(rng.range(0.0, FUZZ_NEAR_SCROLL)));
    }
    if rng.next() < FUZZ_PERSPECTIVE_SHARE {
      v.set_perspective(Some(rng.range(FUZZ_PERSPECTIVE_RANGE.0, FUZZ_PERSPECTIVE_RANGE.1)));
      v.set_rotate_y(Some(rng.range(-FUZZ_DEPTH_TURN, FUZZ_DEPTH_TURN)));
      v.set_rotate_x(Some(rng.range(-FUZZ_DEPTH_TURN, FUZZ_DEPTH_TURN)));
    }
    let ElementKind::View(v) = &mut tree.node_mut(3).kind else { panic!("a view") };
    if turn_box {
      v.set_rotate(Some(turn(&mut rng)));
    }
    if scale {
      v.set_scale(Some(rng.range(FUZZ_SCALE_RANGE.0, FUZZ_SCALE_RANGE.1)));
    }
    if rng.next() < FUZZ_PERSPECTIVE_SHARE {
      v.set_perspective(Some(rng.range(FUZZ_PERSPECTIVE_RANGE.0, FUZZ_PERSPECTIVE_RANGE.1)));
      v.set_rotate_x(Some(rng.range(-FUZZ_DEPTH_TURN, FUZZ_DEPTH_TURN)));
      v.set_rotate_y(Some(rng.range(-FUZZ_DEPTH_TURN, FUZZ_DEPTH_TURN)));
    }
    if rng.next() < FUZZ_DESIGN_SHARE {
      let design = Size::new(
        rng.range(FUZZ_DESIGN_RANGE.0, FUZZ_DESIGN_RANGE.1),
        rng.range(FUZZ_DESIGN_RANGE.0, FUZZ_DESIGN_RANGE.1),
      );
      let ElementKind::View(v) = &mut tree.node_mut(if rng.next() < 0.5 { 2 } else { 3 }).kind else {
        panic!("a view")
      };
      v.design_size = Some(design);
    }
    let leaf = rng.next();
    if leaf < FUZZ_LEAF_SHARE {
      let at = (rng.range(-50.0, 200.0), rng.range(-50.0, 200.0), rng.range(1.0, 200.0), rng.range(1.0, 200.0));
      let anchor = (rng.range(0.0, 1.0), rng.range(0.0, 1.0));
      let element = match (leaf / FUZZ_LEAF_SHARE * 3.0) as usize {
        0 => {
          let mut r = Rectangle::default();
          r.set_x(Some(at.0));
          r.set_y(Some(at.1));
          r.set_w(Some(at.2));
          r.set_h(Some(at.3));
          r.set_anchor_x(Some(anchor.0));
          r.set_anchor_y(Some(anchor.1));
          r.radius = Some([rng.range(0.0, 30.0); 4]);
          r.no_layout()
        }
        1 => {
          let mut o = Oval::default();
          o.set_x(Some(at.0));
          o.set_y(Some(at.1));
          o.set_w(Some(at.2));
          o.set_h(Some(at.3));
          o.set_anchor_x(Some(anchor.0));
          o.set_anchor_y(Some(anchor.1));
          o.no_layout()
        }
        _ => {
          // A diamond in the box the leaf would take.
          let (x, y, w, h) = at;
          let mut path = Path::default();
          path.set_d(format!(
            "M{} {} L{} {} L{} {} L{} {} Z",
            x + w / 2.0,
            y,
            x + w,
            y + h / 2.0,
            x + w / 2.0,
            y + h,
            x,
            y + h / 2.0
          ));
          path.no_layout()
        }
      };
      tree.create_node(4, element);
      tree.insert_node(3, 4, None).expect("insert the leaf");
    }
    for id in [2, 3, 4] {
      if tree.try_node(id).is_none() {
        continue;
      }
      match tree.visibility(id) {
        Visibility::Visible { aim, region, .. } => {
          // A shape's own point test can miss the aim (a diamond's corner
          // of its box); a view and a rect cannot.
          let shaped =
            matches!(tree.node(id).kind, ElementKind::Path(_) | ElementKind::Oval(_) | ElementKind::Rectangle(_));
          if !shaped && !tree.hit_path(aim).contains(&id) {
            misses.push((round, id, aim));
          }
          let _ = region;
          if visible_scans < FUZZ_SCANS {
            visible_scans += 1;
            if let Some(point) = hit_outside_painted(&tree, id) {
              outside.push((round, id, point));
            }
          }
        }
        out @ Visibility::OutOfReach { .. } => panic!("round {round}: node {id} is no text: {out:?}"),
        Visibility::Hidden(Hidden::Transparent(_)) => {}
        Visibility::Hidden(why) if scans < FUZZ_SCANS => {
          scans += 1;
          if let Some(point) = scan_hit(&tree, id) {
            wrongly_hidden.push((round, id, why, point));
          }
        }
        Visibility::Hidden(_) => {}
      }
    }
  }
  assert!(misses.is_empty(), "{} aims missed, the first: {:?}", misses.len(), &misses[..misses.len().min(5)]);
  assert!(
    outside.is_empty(),
    "{} nodes are hit outside their painted shape, the first: {:?}",
    outside.len(),
    &outside[..outside.len().min(5)]
  );
  assert!(
    wrongly_hidden.is_empty(),
    "{} Hidden answers have a hittable point, the first: {:?}",
    wrongly_hidden.len(),
    &wrongly_hidden[..wrongly_hidden.len().min(5)]
  );
}

// A window point a grid scan lands on node `id` itself at, outside the
// polygon it is painted as (its painted quad, the part in front of the
// eye) by more than `FUZZ_SCAN_MARGIN`; None when every such point is
// inside.
fn hit_outside_painted(tree: &RenderTree, id: u64) -> Option<Point> {
  let painted = tree.painted_quad(id)?;
  let (columns, rows) = ((FUZZ_WINDOW.0 / FUZZ_SCAN_STEP) as usize, (FUZZ_WINDOW.1 / FUZZ_SCAN_STEP) as usize);
  (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column))).find_map(|(row, column)| {
    let point = Point::new((column as f32 + 0.5) * FUZZ_SCAN_STEP, (row as f32 + 0.5) * FUZZ_SCAN_STEP);
    (tree.hit_path(point).last() == Some(&id) && !near_polygon(&painted, point, FUZZ_SCAN_MARGIN)).then_some(point)
  })
}

// Whether `point` is inside convex `polygon` or within `margin` of it.
fn near_polygon(polygon: &[Point], point: Point, margin: f32) -> bool {
  let area: f32 = (0..polygon.len())
    .map(|i| {
      let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
      p.x * q.y - q.x * p.y
    })
    .sum();
  let sign = area.signum();
  (0..polygon.len()).all(|i| {
    let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
    let edge = q - p;
    let length = edge.length();
    if length == 0.0 {
      return true;
    }
    (edge.x * (point.y - p.y) - edge.y * (point.x - p.x)) * sign / length >= -margin
  })
}

// A window point the hit test lands on node `id` itself at (not on a child
// overflowing it), on a grid of `FUZZ_SCAN_STEP`, and at the points
// `FUZZ_SCAN_MARGIN` to either side of it on both axes: a hit on a hair
// thinner than a pointer can be aimed into (which Hidden answers Clipped)
// is not a point to aim at. None when no grid point is.
fn scan_hit(tree: &RenderTree, id: u64) -> Option<Point> {
  let (columns, rows) = ((FUZZ_WINDOW.0 / FUZZ_SCAN_STEP) as usize, (FUZZ_WINDOW.1 / FUZZ_SCAN_STEP) as usize);
  let lands = |point: Point| tree.hit_path(point).last() == Some(&id);
  let around =
    [(0.0, 0.0), (FUZZ_SCAN_MARGIN, 0.0), (-FUZZ_SCAN_MARGIN, 0.0), (0.0, FUZZ_SCAN_MARGIN), (0.0, -FUZZ_SCAN_MARGIN)];
  (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column))).find_map(|(row, column)| {
    let point = Point::new((column as f32 + 0.5) * FUZZ_SCAN_STEP, (row as f32 + 0.5) * FUZZ_SCAN_STEP);
    around.iter().all(|&(dx, dy)| lands(point + Vector::new(dx, dy))).then_some(point)
  })
}

// A cut that leaves a hair of a node (a ten-thousandth of a point) is cut
// away: no aim can be placed inside it that the hit test resolves there.
#[test]
fn a_hair_left_by_a_cut_is_clipped() {
  let mut tree = panel();
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  place(&mut tree, 3, 100.0 - 1e-4, 0.0, 50.0, 50.0);
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Clipped(2)));
  place(&mut tree, 3, 100.0 - 0.01, 0.0, 50.0, 50.0);
  aims_at_itself(&tree, 3);
}

// -- Lines: taken near their stroke, aimed on it --

// A 200 x 100 view (node 2) holding line 3, written by `edit`.
fn line_tree(edit: impl FnOnce(&mut Line)) -> RenderTree {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 400.0, 300.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (0.0, 0.0, 200.0, 100.0));
  let mut line = Line::default();
  edit(&mut line);
  tree.create_node(3, line.no_layout());
  tree.insert_node(2, 3, None).expect("insert the line");
  tree
}

// A line nothing cuts reads uncut, so its record writes no `visible`.
#[test]
fn an_uncut_line_is_not_cut() {
  let tree = line_tree(|l| (l.x1, l.y1, l.x2, l.y2) = (Some(10.0), Some(20.0), Some(150.0), Some(60.0)));
  assert!(matches!(tree.visibility(3), Visibility::Visible { cut: false, region: AimRegion::Stroke, .. }));
}

#[test]
fn a_line_takes_the_pointer_near_its_stroke_only() {
  let tree = line_tree(|l| {
    (l.x1, l.y1, l.x2, l.y2) = (Some(0.0), Some(5.0), Some(40.0), Some(5.0));
  });
  // Far from the stroke, inside the view's frame: the view, not the line.
  assert_eq!(tree.hit_path(Point::new(20.0, 51.0)).last(), Some(&2));
  // On the stroke, and within its slop.
  assert_eq!(tree.hit_path(Point::new(20.0, 5.0)).last(), Some(&3));
  assert_eq!(tree.hit_path(Point::new(20.0, 6.5)).last(), Some(&3));
  aims_at_itself(&tree, 3);
}

// A line shape, written onto a default line.
type LineEdit = Box<dyn Fn(&mut Line)>;

// Every line shape is aimed on its stroke: vertical, diagonal, thick,
// dashed, capped, a zero-length dot (whole, and cut at a corner), a
// polyline at one point, a polyline whose box's center is off it, and a
// closed one.
#[test]
fn every_line_shape_is_aimed_on_its_stroke() {
  let shapes: Vec<LineEdit> = vec![
    Box::new(|l| (l.x1, l.y1, l.x2, l.y2) = (Some(10.0), Some(0.0), Some(10.0), Some(90.0))),
    Box::new(|l| (l.x1, l.y1, l.x2, l.y2) = (Some(0.0), Some(0.0), Some(190.0), Some(90.0))),
    Box::new(|l| {
      (l.x1, l.y1, l.x2, l.y2) = (Some(5.0), Some(50.0), Some(150.0), Some(50.0));
      l.paint.stroke_width = 12.0;
      l.on_length = Some(4.0);
      l.off_length = Some(30.0);
    }),
    Box::new(|l| (l.x1, l.y1, l.x2, l.y2) = (Some(30.0), Some(30.0), Some(30.0), Some(30.0))),
    // A dot the window's corner cuts: aimed in what is left of its hit
    // circle, not of the square around it.
    Box::new(|l| (l.x1, l.y1, l.x2, l.y2) = (Some(-0.9), Some(-0.9), Some(-0.9), Some(-0.9))),
    // A polyline at one point is a dot too.
    Box::new(|l| l.points = Some(vec![30.0, 30.0, 30.0, 30.0])),
    Box::new(|l| l.points = Some(vec![0.0, 0.0, 100.0, 0.0, 100.0, 80.0])),
    Box::new(|l| {
      l.points = Some(vec![20.0, 20.0, 120.0, 20.0, 70.0, 90.0]);
      l.closed = true;
    }),
  ];
  for (i, shape) in shapes.iter().enumerate() {
    let tree = line_tree(shape);
    let (_, aim) = part(&tree, 3);
    assert_eq!(tree.hit_path(aim).last(), Some(&3), "shape {i} aimed at {aim:?}");
  }
  // A dot whose hit circle the corner leaves nothing of is clipped, though
  // the square around the circle would reach in.
  let tree = line_tree(|l| (l.x1, l.y1, l.x2, l.y2) = (Some(-1.9), Some(-1.9), Some(-1.9), Some(-1.9)));
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Clipped(1)));
}

// -- Perspective: the hit test inverts the plane's projection --

// The card under perspective={400} rotateY={1} holding a 60 x 40 child at
// (20, 20): points just inside the child's painted quad reach it, points
// just outside do not, and its aim does.
#[test]
fn a_child_of_a_card_in_perspective_is_hit_over_its_painted_quad() {
  const INSET: f32 = 0.05;
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 400.0, 300.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (100.0, 50.0, 200.0, 150.0));
  view(&mut tree, 3, Some(2), (20.0, 20.0, 60.0, 40.0));
  let ElementKind::View(card) = &mut tree.node_mut(2).kind else { panic!("a view") };
  card.set_perspective(Some(400.0));
  card.set_rotate_y(Some(1.0));
  let quad = tree.painted_quad(3).expect("the child's quad");
  let center = polygon_center(&quad);
  for corner in quad {
    let toward = |t: f32| corner.lerp(center, t);
    assert_eq!(tree.hit_path(toward(INSET)).last(), Some(&3), "inside near {corner:?}");
    assert_ne!(tree.hit_path(toward(-INSET)).last(), Some(&3), "outside near {corner:?}");
  }
  aims_at_itself(&tree, 3);
}

fn polygon_center(quad: &[Point]) -> Point {
  let sum = quad.iter().fold(Vector::zero(), |sum, p| sum + p.to_vector());
  (sum / quad.len() as f32).to_point()
}

// A card in perspective whose far side reaches behind the eye: what is in
// front is visible, and its aim lands on it.
#[test]
fn a_card_reaching_behind_the_eye_is_seen_by_its_part_in_front() {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 800.0, 600.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (100.0, 100.0, 600.0, 200.0));
  view(&mut tree, 3, Some(2), (0.0, 0.0, 600.0, 200.0));
  let ElementKind::View(card) = &mut tree.node_mut(2).kind else { panic!("a view") };
  card.set_perspective(Some(150.0));
  card.set_rotate_y(Some(1.0));
  for id in [2, 3] {
    let Visibility::Visible { aim, cut, .. } = tree.visibility(id) else { panic!("node {id} is seen") };
    assert!(cut, "the eye's plane cuts node {id}");
    assert!(tree.hit_path(aim).contains(&id), "node {id} aimed at {aim:?}");
  }
}

// A thick diagonal whose middle is cut away by its clipper, with only a
// corner of its band inside: aimed inside the band, where it is hit.
#[test]
fn a_line_whose_middle_is_cut_away_is_aimed_in_its_band() {
  let mut tree = line_tree(|l| {
    (l.x1, l.y1, l.x2, l.y2) = (Some(-40.0), Some(30.0), Some(30.0), Some(-40.0));
    l.paint.stroke_width = 30.0;
  });
  place(&mut tree, 2, 0.0, 0.0, 200.0, 100.0);
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  assert_eq!(tree.hit_path(Point::new(0.5, 0.5)).last(), Some(&3));
  let (_, aim) = part(&tree, 3);
  assert_eq!(tree.hit_path(aim).last(), Some(&3), "{aim:?}");
  // Moved out of the clipper altogether: clipped.
  let ElementKind::Line(l) = &mut tree.node_mut(3).kind else { panic!("a line") };
  (l.x1, l.y1, l.x2, l.y2) = (Some(-90.0), Some(30.0), Some(-20.0), Some(-40.0));
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::Clipped(2)));
}

// A miss behind the eye ends the descent: a rect under nested 3D views (a
// card in perspective={150} rotateY={1} holding a child in
// perspective={300} rotateX={0.4}) is hit only where it is painted, not
// at points the projection sends behind the eye.
#[test]
fn a_rect_under_nested_3d_is_hit_only_where_it_is_painted() {
  const STEP: f32 = 8.0;
  const MARGIN: f32 = 0.5;
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 800.0, 600.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (100.0, 100.0, 600.0, 200.0));
  view(&mut tree, 3, Some(2), (50.0, 20.0, 400.0, 160.0));
  let ElementKind::View(card) = &mut tree.node_mut(2).kind else { panic!("a view") };
  card.set_perspective(Some(150.0));
  card.set_rotate_y(Some(1.0));
  let ElementKind::View(child) = &mut tree.node_mut(3).kind else { panic!("a view") };
  child.set_perspective(Some(300.0));
  child.set_rotate_x(Some(0.4));
  tree.create_node(4, Rectangle::default().no_layout());
  tree.insert_node(3, 4, None).expect("insert the rect");
  let painted = tree.painted_quad(4).expect("the rect's shape");
  let (mut hits, mut outside) = (0, Vec::new());
  for row in 0..(600.0 / STEP) as usize {
    for column in 0..(800.0 / STEP) as usize {
      let point = Point::new((column as f32 + 0.5) * STEP, (row as f32 + 0.5) * STEP);
      if tree.hit_path(point).last() == Some(&4) {
        hits += 1;
        if !near_polygon(&painted, point, MARGIN) {
          outside.push(point);
        }
      }
    }
  }
  assert!(hits > 0);
  assert!(outside.is_empty(), "{} hits outside the painted rect, the first {:?}", outside.len(), outside.first());
}

// A design-size view is hit only inside the design rect the fit letterboxes
// in its box, so it is aimed there: a 400 x 100 stage with a 100 x 100
// design shows it at 150..250, and its clipper cuts it at 220.
#[test]
fn a_design_size_view_is_aimed_inside_its_design_rect() {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 400.0, 300.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (0.0, 0.0, 220.0, 100.0));
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  view(&mut tree, 3, Some(2), (0.0, 0.0, 400.0, 100.0));
  let ElementKind::View(stage) = &mut tree.node_mut(3).kind else { panic!("a view") };
  stage.design_size = Some(Size::new(100.0, 100.0));
  let Visibility::Visible { aim, region, .. } = tree.visibility(3) else { panic!("the stage is seen") };
  assert_eq!(region, AimRegion::Design);
  assert!(aim.x > 150.0 && aim.x < 220.0, "{aim:?}");
  assert_eq!(tree.hit_path(aim).last(), Some(&3));
  // Outside the design rect, inside the box: the clipper, not the stage.
  assert_eq!(tree.hit_path(Point::new(100.0, 50.0)).last(), Some(&2));
}

// A thin line just outside its clipper's edge still takes the pointer in
// its slop inside it: its bands decide, not its painted box.
#[test]
fn a_thin_line_just_outside_a_clipper_is_aimed_in_its_slop() {
  let mut tree = line_tree(|l| {
    (l.x1, l.y1, l.x2, l.y2) = (Some(0.0), Some(-1.5), Some(40.0), Some(-1.5));
    l.paint.stroke_width = 1.0;
  });
  tree.node_mut(2).layout_data_mut().style.overflow.y = Overflow::Hidden;
  assert_eq!(tree.hit_path(Point::new(20.0, 0.2)).last(), Some(&3));
  let Visibility::Visible { aim, region, .. } = tree.visibility(3) else { panic!("the line is reached") };
  assert_eq!(region, AimRegion::Stroke);
  assert_eq!(tree.hit_path(aim).last(), Some(&3), "{aim:?}");
}

// A box wholly behind the eye is BehindEye, and so is one a clipper cut
// part of before the eye's plane took the rest: the reason is the eye's,
// not the clipper's.
#[test]
fn a_box_behind_the_eye_says_so() {
  let mut tree = RenderTree::new();
  view(&mut tree, 1, None, (0.0, 0.0, 800.0, 600.0));
  tree.root = Some(1);
  view(&mut tree, 2, Some(1), (100.0, 100.0, 600.0, 200.0));
  view(&mut tree, 3, Some(2), (0.0, 0.0, 40.0, 200.0));
  view(&mut tree, 4, Some(2), (-100.0, 0.0, 200.0, 200.0));
  let ElementKind::View(card) = &mut tree.node_mut(2).kind else { panic!("a view") };
  card.set_perspective(Some(150.0));
  card.set_rotate_y(Some(1.0));
  assert_eq!(tree.visibility(3), Visibility::Hidden(Hidden::BehindEye));
  // The card clips: it cuts the box at 0, and the eye takes 0..100 (its
  // plane is behind the eye left of about 120).
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::BehindEye));
  tree.node_mut(2).layout_data_mut().style.overflow.x = Overflow::Hidden;
  assert_eq!(tree.visibility(4), Visibility::Hidden(Hidden::BehindEye));
}
