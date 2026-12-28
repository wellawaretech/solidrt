use taffy::style::Overflow;

use super::cull::Extent;
use super::{Element, ElementKind, Point, Rect, RenderTree, Size, Vector};
use ore::cursor::Cursor;

/// Controls whether an element participates in hit testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerEvents {
  /// Default: element is hit-testable; miss clips children.
  Auto,
  /// Element is transparent to hit testing.
  None,
  /// Element captures all pointer events within bounds, stopping propagation.
  All,
}

/// Which deliveries an element wants, as a bitmask: the consumer's per-node
/// handler registry mirrored into the tree, so the router can skip building
/// pointer deliveries that would reach nobody (see router.rs), and the tree
/// watches the size and the scroll offset of the nodes that ask for it and
/// of no other (tree/observe.rs).
/// Per-node presence, not inherited - a handler either exists on a node or it
/// does not. Down, Up and Cancel are recorded but never gated (focus and
/// gesture side effects hang off them regardless of handlers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EventInterest(pub u32);

impl EventInterest {
  pub const MOVE: u32 = 1 << 0;
  pub const DOWN: u32 = 1 << 1;
  pub const UP: u32 = 1 << 2;
  pub const ENTER: u32 = 1 << 3;
  pub const LEAVE: u32 = 1 << 4;
  pub const WHEEL: u32 = 1 << 5;
  pub const CANCEL: u32 = 1 << 6;
  /// The size of the element's layout box changed.
  pub const RESIZE: u32 = 1 << 7;
  /// The scroll offset the view is painted at changed.
  pub const SCROLL: u32 = 1 << 8;
  /// Every bit with a defined meaning; decode sites reject anything outside.
  pub const KNOWN: u32 = Self::MOVE
    | Self::DOWN
    | Self::UP
    | Self::ENTER
    | Self::LEAVE
    | Self::WHEEL
    | Self::CANCEL
    | Self::RESIZE
    | Self::SCROLL;

  pub fn has(self, bit: u32) -> bool {
    self.0 & bit != 0
  }
}

pub struct HitConfig {
  // `None` means "not explicitly set" - the element inherits its effective
  // value from the nearest ancestor that does set one (root default: Auto).
  // This mirrors CSS `pointer-events`, which is itself inherited: a `None` on
  // a container is expected to make everything under it non-hittable unless
  // a descendant opts back in explicitly, so a caller doesn't have to repeat
  // the same value on every leaf under a "click-through" overlay.
  pub pointer_events: Option<PointerEvents>,
  pub listens: EventInterest,
  // The mouse cursor to show while this element is on the hovered path: the
  // innermost node along the path that sets one wins (router.rs), so a
  // container's cursor covers its children until one overrides it, as CSS
  // `cursor` inheritance does. Interaction metadata only: never affects
  // layout, paint, or hit testing.
  pub cursor: Option<Cursor>,
}

impl Default for HitConfig {
  fn default() -> Self {
    Self { pointer_events: None, listens: EventInterest::default(), cursor: None }
  }
}

pub struct HitContext {
  /// The element's border box (for a detached node, the inherited frame; for
  /// a design-size view's own bounds, the design size). The box kinds default
  /// their hit extent to.
  pub size: Size,
  /// The element's content box in its own frame (LayoutData::content_box);
  /// equal to `size` at origin zero without a layout. What text geometry
  /// resolves against, matching paint
  /// (okf/done/padding-box-divergence.md).
  pub content: Rect,
}

// -- The gates --
//
// What decides whether a node can take a pointer at all, written once for
// the hit test (`hit_recursive`) and for `RenderTree::visibility`, so the
// node a pointer reaches and the node an aim is found for follow one rule.
// A node `display: none` is skipped by both through `Element::is_hidden`.

/// The pointerEvents the root inherits.
pub(crate) const ROOT_POINTER_EVENTS: PointerEvents = PointerEvents::Auto;

/// An exiting node (playing its removal animation, see tree.rs
/// detach_node) takes no pointer: its component is already disposed, so it
/// must not swallow input on the way out.
pub(crate) fn exiting(element: &Element) -> bool {
  element.lifecycle.exiting
}

/// The axes on which the element's box clips what is hit and seen in it,
/// itself included: an overflow other than visible.
pub(crate) fn clip_axes(element: &Element) -> (bool, bool) {
  element
    .layout
    .as_ref()
    .map_or((false, false), |l| (l.style.overflow.x != Overflow::Visible, l.style.overflow.y != Overflow::Visible))
}

/// Where the element clips (on the axes `clip_axes` names), in its own
/// frame: the frame its hit test resolves a point in and its children are
/// placed in, where `RenderTree::visibility` cuts by it too. The clip means
/// the BOX, `[0, size)` in box space; on a design-size view that frame is
/// the design space, which the fit maps onto the box, so the clip there is
/// the fit's preimage of the box - mirroring record_node, which emits the
/// clip under the user chain before the fit
/// (okf/backlog/overflow-viewbox-clip.md). Half-open, as every hit box.
pub(crate) fn clip_box(element: &Element, size: Size) -> euclid::default::Box2D<f64> {
  let whole = euclid::default::Box2D::new(
    euclid::default::Point2D::new(0.0, 0.0),
    euclid::default::Point2D::new(size.width as f64, size.height as f64),
  );
  let ElementKind::View(view) = &element.kind else { return whole };
  // The fit is a uniform scale and a translate: its preimage of the box is
  // the box with the scale and the offset taken back out.
  let Some(fit) = view.fit_matrix(size) else { return whole };
  let (scale, dx, dy) = (fit.m11 as f64, fit.m41 as f64, fit.m42 as f64);
  if scale == 0.0 {
    return euclid::default::Box2D::zero();
  }
  euclid::default::Box2D::new(
    euclid::default::Point2D::new(-dx / scale, -dy / scale),
    euclid::default::Point2D::new((whole.max.x - dx) / scale, (whole.max.y - dy) / scale),
  )
}

/// The pointerEvents in force on the element: an explicit local value wins,
/// otherwise the value resolved on its parent cascades down (see the
/// comment on HitConfig::pointer_events); the root's parent value is
/// `ROOT_POINTER_EVENTS`.
pub(crate) fn pointer_events_in_force(element: &Element, inherited: PointerEvents) -> PointerEvents {
  element.interaction.as_ref().and_then(|i| i.pointer_events).unwrap_or(inherited)
}

/// Whether `point` is inside a hit frame of `size` at the origin: half-open,
/// `[0, width) x [0, height)`. The test of every kind whose hit area is its
/// frame, and the frame a text's runs are cut to in its pointer region.
pub(crate) fn in_frame(point: Point, size: Size) -> bool {
  point.x >= 0.0 && point.x < size.width && point.y >= 0.0 && point.y < size.height
}

pub trait Hittable {
  /// The point of the element's own frame a point of its parent's frame is
  /// at; None when no point of it is (behind the eye, or the transform
  /// collapses it): nothing of the element or its subtree is there.
  fn transform_to_local(&self, point: Point, _ctx: &HitContext) -> Option<Point> {
    Some(point)
  }

  fn is_in_bounds(&self, point: Point, ctx: &HitContext) -> bool {
    in_frame(point, ctx.size)
  }
}

impl Hittable for ElementKind {
  fn transform_to_local(&self, point: Point, ctx: &HitContext) -> Option<Point> {
    match self {
      ElementKind::View(n) => n.transform_to_local(point, ctx),
      _ => Some(point),
    }
  }

  fn is_in_bounds(&self, point: Point, ctx: &HitContext) -> bool {
    match self {
      ElementKind::Rectangle(n) => n.is_in_bounds(point, ctx),
      ElementKind::Oval(n) => n.is_in_bounds(point, ctx),
      ElementKind::Path(n) => n.is_in_bounds(point, ctx),
      ElementKind::Texture(n) => n.is_in_bounds(point, ctx),
      ElementKind::Shader(n) => n.is_in_bounds(point, ctx),
      // Near its stroke only (or inside a filled polyline).
      ElementKind::Line(n) => n.is_in_bounds(point, ctx),
      ElementKind::Span(_) => false,
      // The border-box test: right for anything whose hit area is its frame.
      ElementKind::Window(_) | ElementKind::View(_) | ElementKind::Text(_) => in_frame(point, ctx.size),
    }
  }
}

/// Where a node takes a pointer, as the hit tester decides it
/// (`RenderTree::pointer_region`).
#[derive(Clone, Debug, PartialEq)]
pub enum PointerRegion {
  /// Its painted box (`painted_quad`): a view or window without a design
  /// size is hit anywhere in its frame, a shape over its own geometry,
  /// where the shape's point test (a path, an oval, a stroke's hole, a
  /// fill-only line) decides in the end.
  Box,
  /// A view with a design size: hit inside the design rect only, which
  /// the fit letterboxes in its box; the rect as the fit places it, in the
  /// view's own frame (its box at the origin).
  Design { rect: [Point; 4] },
  /// A stroked line: the bands around its stroke segments it is hit in
  /// (`Line::stroke_bands`), in its own frame.
  Stroke { bands: Vec<[Point; 4]> },
  /// Rects in the local frame of node `frame_of` (the frame the hit tester
  /// tests the node in), already cut to its hit frame: for a text, the runs
  /// of its glyphs (with none laid out, its frame, where it is hit too);
  /// for a span, the runs of its own glyphs and its nested spans', in its
  /// text's frame. `placed` are the runs before the frame cut them, where
  /// they are painted: a text paints past its frame, where no pointer
  /// reaches it. Empty with no glyph laid out, a text's `rects` too then
  /// being its frame.
  Rects { frame_of: u64, rects: Vec<Rect>, placed: Vec<Rect> },
}

impl RenderTree {
  /// Where node `id` takes a pointer, in the terms the hit test uses for
  /// it: what `hit_recursive` tests the node against, so a point inside
  /// the region (and inside every clip on the way) reaches the node. A text
  /// is aimed at in its glyphs, not anywhere in its frame where it would
  /// also be hit, so a tap on a text lands on the words a user sees. None
  /// when `id` is no current node, or its text has no frame yet.
  pub fn pointer_region(&self, id: u64) -> Option<PointerRegion> {
    let node = self.try_node(id)?;
    match &node.kind {
      ElementKind::View(view) if view.design_space().is_some() => {
        let size = node.painted_size().or_else(|| self.content_fallback(id))?;
        let design = view.design_space()?;
        let Some(fit) = view.fit_matrix(size) else { return Some(PointerRegion::Box) };
        let (scale, dx, dy) = (fit.m11, fit.m41, fit.m42);
        let corner = |x: f32, y: f32| Point::new(dx + x * scale, dy + y * scale);
        let (w, h) = (design.width, design.height);
        Some(PointerRegion::Design { rect: [corner(0.0, 0.0), corner(w, 0.0), corner(w, h), corner(0.0, h)] })
      }
      ElementKind::Line(line) => {
        let bands = line.stroke_bands(self.content_fallback(id)?);
        Some(if bands.is_empty() { PointerRegion::Box } else { PointerRegion::Stroke { bands } })
      }
      ElementKind::Text(_) => self.run_region(id, id),
      ElementKind::Span(_) => {
        // The text the span is in: the nearest text ancestor.
        let mut text_id = node.parent?;
        loop {
          let ancestor = self.try_node(text_id)?;
          match &ancestor.kind {
            ElementKind::Text(_) => break,
            ElementKind::Span(_) => text_id = ancestor.parent?,
            _ => return None,
          }
        }
        self.run_region(text_id, id)
      }
      _ => Some(PointerRegion::Box),
    }
  }

  // The runs of text `text_id` that come from `owner` (the text itself:
  // every run; a span: its own and its nested spans', `Text::span_runs`),
  // cut to the text's hit frame. Within a read (`RenderTree::reading`) the
  // text's placed runs are worked out once and a span picks its own out of
  // them by a binary search, so the regions of a text's every span are
  // linear in its runs.
  fn run_region(&self, text_id: u64, owner: u64) -> Option<PointerRegion> {
    let element = self.try_node(text_id)?;
    let ElementKind::Text(text) = &element.kind else { return None };
    let owned = if owner == text_id { 0..text.runs.len() } else { text.span_runs.get(&owner).cloned().unwrap_or(0..0) };
    let mut cache = self.read_cache.borrow_mut();
    let Some(cache) = cache.as_mut() else {
      return Some(PlacedText::of(self, text_id, text)?.region(text_id, owner, owned));
    };
    let placed = match cache.entry(text_id) {
      std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
      std::collections::hash_map::Entry::Vacant(entry) => entry.insert(PlacedText::of(self, text_id, text)?),
    };
    Some(placed.region(text_id, owner, owned))
  }
}

/// A text's placed runs (`Text::placed_runs`) with the text run each is
/// of, in reading order, and the frame the text is hit in: the frame and
/// the content box `hit_recursive` gives the text, its laid-out box or the
/// frame a detached text inherits. What a read keeps per text
/// (`RenderTree::reading`).
pub(crate) struct PlacedText {
  frame: Rect,
  runs: Vec<(Rect, usize)>,
}

impl PlacedText {
  // The region of `owner` (the text `text_id` itself, or a span in it,
  // whose runs are the text runs `owned`).
  fn region(&self, text_id: u64, owner: u64, owned: std::ops::Range<usize>) -> PointerRegion {
    // The placed runs follow the text runs in order (pieces split runs in
    // text order, the breaker places them left to right, floats apart), so
    // the owner's are one stretch of them.
    let first = self.runs.partition_point(|&(_, style)| style < owned.start);
    let mine = self.runs[first..].iter().take_while(|&&(_, style)| style < owned.end);
    let (mut rects, mut placed) = (Vec::new(), Vec::new());
    for &(run, _) in mine {
      placed.push(run);
      if let Some(part) = run.intersection(&self.frame).filter(|part| !part.is_empty()) {
        rects.push(part);
      }
    }
    // A text with no run laid out (empty, or changed since its last paint)
    // is still hit in its frame; a span is hit by its runs alone.
    if placed.is_empty() && owner == text_id {
      return PointerRegion::Rects { frame_of: text_id, rects: vec![self.frame], placed };
    }
    PointerRegion::Rects { frame_of: text_id, rects, placed }
  }

  fn of(tree: &RenderTree, text_id: u64, text: &super::Text) -> Option<PlacedText> {
    let frame = Rect::new(Point::zero(), tree.content_fallback(text_id)?);
    let content = tree.try_node(text_id)?.content_box().unwrap_or(frame);
    let mut runs = Vec::new();
    text.placed_runs(content, &mut |run, style, _| {
      runs.push((run, style));
      false
    });
    Some(PlacedText { frame, runs })
  }
}

/// (node_id, parent-space point, local point after element's transform)
pub type HitEntry = (u64, Point, Point);

/// Diffs a previously-hovered hit path against a freshly computed one, both
/// ordered root->leaf, relative to their longest shared prefix. Returns:
/// - `left`: ids no longer in the path, deepest-first (leaf->root), so a
///   consumer dispatches leave events from the innermost element outward.
/// - `entered`: newly present ids, root->leaf, for enter events outermost-in.
pub fn path_diff(old_ids: &[u64], new_ids: &[u64]) -> (Vec<u64>, Vec<u64>) {
  let mut diverge = 0;
  while diverge < old_ids.len() && diverge < new_ids.len() && old_ids[diverge] == new_ids[diverge] {
    diverge += 1;
  }
  let left: Vec<u64> = old_ids[diverge..].iter().rev().copied().collect();
  let entered: Vec<u64> = new_ids[diverge..].to_vec();
  (left, entered)
}

/// Project a window-space point into the local frame of every node along a
/// root->leaf id chain, replaying `hit_recursive`'s descent math without the
/// bounds checks: the chain does not need to be under the pointer, so a stored
/// path (frozen-drag routing, hover diffs) still yields exact locals. A node
/// missing from the tree truncates the result - the frames below a dead node
/// are meaningless. A node with no point under the pointer (the pointer
/// behind the eye of its perspective, or its transform collapsed) keeps its
/// place: it and every node below answer None, so the result stays parallel
/// to the chain and no handler is handed a made-up coordinate.
pub fn locals_along_path(tree: &RenderTree, chain: &[u64], point: Point) -> Vec<Option<Point>> {
  let mut locals = Vec::with_capacity(chain.len());
  let mut point = point;
  let mut parent_size = Size::default();
  let mut parent_scroll = Vector::default();
  for (i, &id) in chain.iter().enumerate() {
    let Some(element) = tree.try_node(id) else { break };
    let size = element.frame_size(parent_size);
    let content = element.content_box().unwrap_or(Rect::new(Point::zero(), size));
    if i > 0 {
      let pos = element.placement();
      point = point - pos.to_vector() + parent_scroll;
    }
    let Some(local) = element.kind.transform_to_local(point, &HitContext { size, content }) else {
      let reached = chain[i..].iter().take_while(|&&id| tree.try_node(id).is_some()).count();
      locals.extend(std::iter::repeat_n(None, reached));
      break;
    };
    locals.push(Some(local));
    point = local;
    // A design-size view hands its children the design-space size, matching
    // hit_recursive and the paint-time walk.
    parent_size = match &element.kind {
      ElementKind::View(v) => v.design_space().unwrap_or(size),
      _ => size,
    };
    // In the children's frame, like hit_recursive (box pixels divided by any
    // design-size fit scale).
    parent_scroll = match &element.kind {
      ElementKind::View(v) => v.content_scroll(size),
      _ => Vector::default(),
    };
  }
  locals
}

pub trait HitTester {
  fn hit_test(&self, tree: &RenderTree, point: Point) -> Vec<HitEntry>;
}

pub struct DefaultHitTester;

impl HitTester for DefaultHitTester {
  fn hit_test(&self, tree: &RenderTree, point: Point) -> Vec<HitEntry> {
    let Some(root_id) = tree.root else {
      return vec![];
    };
    let size = tree.node(root_id).painted_size().unwrap_or_default();
    let mut path = Vec::new();
    hit_recursive(tree, root_id, point, size, size, ROOT_POINTER_EVENTS, &mut path);
    path
  }
}

fn hit_recursive(
  tree: &RenderTree,
  node_id: u64,
  point: Point,
  size: Size,
  inherited: Size,
  inherited_events: PointerEvents,
  path: &mut Vec<HitEntry>,
) -> bool {
  let element = tree.node(node_id);

  if exiting(element) {
    return false;
  }
  let pointer_events = pointer_events_in_force(element, inherited_events);

  // The content box paint derives from the same layout, so text geometry
  // resolves identically on both paths
  // (okf/done/padding-box-divergence.md). No layout: the whole frame.
  let content = element.content_box().unwrap_or(Rect::new(Point::zero(), size));

  let ctx = HitContext { size, content };
  // No point of the element's plane is under the pointer (behind the eye):
  // nothing of it or its subtree is hit.
  let Some(local) = element.kind.transform_to_local(point, &ctx) else { return false };

  // `local` lives in the frame the element's transform maps INTO, which for a
  // design-size view is the design space, not the layout box (the inverse includes
  // the fit). Bounds have to be measured in that same frame: against the box a
  // design space wider than its box would reject its own overflowing part, and
  // a rejected view takes its whole subtree with it.
  let local_size = match &element.kind {
    ElementKind::View(v) => v.design_space().unwrap_or(size),
    _ => size,
  };
  let local_ctx = HitContext { size: local_size, content };

  // Overflow gate: when an axis has non-visible overflow, the layout box clips
  // both self and any descendants on that axis (`clip_box`, in the frame
  // `local` is in).
  let (clip_x, clip_y) = clip_axes(element);
  let clip = clip_box(element, size);
  let (lx, ly) = (local.x as f64, local.y as f64);
  let clipped_out =
    (clip_x && !(lx >= clip.min.x && lx < clip.max.x)) || (clip_y && !(ly >= clip.min.y && ly < clip.max.y));
  if clipped_out {
    return false;
  }

  // Auto and All both need the point inside for the node's own hit; only
  // None descends regardless, so a click-through container's children can
  // opt back in. (All used to skip this gate and fall through to `true`
  // below, so an All node anywhere in the tree captured every point
  // outside it.)
  let inside = element.kind.is_in_bounds(local, &local_ctx);
  // A miss on an Auto node does not end the walk: paint honors overflow
  // visible, so a child drawn outside its parent's box (a dropdown hanging
  // below its trigger, a badge over a corner) shows there and must be
  // hittable there. The descent is gated on the subtree's paint envelope
  // from the last paint walk, stated in the slot frame `point` is in: the
  // envelope holds every node's hit extent as well as its paint (every
  // laid-out box, a line's slop past its stroke: cull::own_extent), so a
  // point outside it misses the whole subtree for one rect test, and the
  // walk stays a box test per sibling in the common case. An unknown
  // envelope (not painted yet, a 3D transform in the chain) descends. The
  // node joins the path only for a descendant's hit, so the path stays a
  // root-to-leaf chain (bubbling, locals_along_path) and the node's own
  // hover region stays its box. An All node captures nothing outside its
  // box.
  if pointer_events != PointerEvents::None && !inside {
    if pointer_events == PointerEvents::All || !subtree_may_contain(element, inherited, point) {
      return false;
    }
  }

  let my_index = path.len();
  path.push((node_id, point, local));

  if pointer_events == PointerEvents::All {
    return true;
  }

  // Scroll offset on a View shifts its children's apparent positions by
  // -scroll (box pixels) in viewport space, so to map a viewport-local point
  // into a child's frame we add scroll back - expressed in the children's
  // frame, which under a design-size fit divides the offset by the fit scale
  // (View::content_scroll), mirroring the paint side's box-space translate.
  let scroll = match &element.kind {
    ElementKind::View(v) => v.content_scroll(size),
    _ => Vector::default(),
  };

  // A text's laid-out children are its inline atoms, hit like any child at
  // their placed location; its spans have no box of their own and are
  // resolved from the line layout below.
  let text = match &element.kind {
    ElementKind::Text(t) => Some(t),
    _ => None,
  };

  // Children inherit the frame `local` is in - the design size under a design size
  // view, matching the paint-time walk in composite.rs.
  for &child_id in element.children.iter().rev() {
    let child = tree.node(child_id);
    if child.is_hidden() {
      continue;
    }
    if text.is_some() && !child.has_layout() {
      continue;
    }
    let child_size = child.frame_size(local_size);
    let child_pos = child.placement();
    let child_point = local - child_pos.to_vector() + scroll;
    if hit_recursive(tree, child_id, child_point, child_size, local_size, pointer_events, path) {
      if pointer_events == PointerEvents::None {
        path.remove(my_index);
      }
      return true;
    }
  }

  if pointer_events == PointerEvents::None || !inside {
    // On the path for its children only (click-through, or a miss on its
    // box with a subtree that may overflow it), and none was hit.
    path.pop();
    return false;
  }

  // The span under the point, with its span ancestors: pushed innermost-last
  // so the leaf span is the target and events bubble span -> span -> text.
  // Spans have no frame of their own, so they share the text's local point.
  if let Some(leaf) = text.and_then(|t| t.hit_run(local, content)) {
    let mut chain = Vec::new();
    let mut id = leaf;
    while id != node_id {
      chain.push(id);
      match tree.try_node(id).and_then(|n| n.parent) {
        Some(parent) => id = parent,
        None => break,
      }
    }
    for &span in chain.iter().rev() {
      path.push((span, local, local));
    }
  }

  true
}

/// Whether `element`'s subtree can paint, and so be hit, at `point` (a
/// point in its slot frame), by the envelope the last paint walk cached for
/// it against `inherited` (cull::envelope). Conservative: an envelope not
/// yet computed or unbounded says yes.
fn subtree_may_contain(element: &Element, inherited: Size, point: Point) -> bool {
  match element.envelope.cached(inherited) {
    Some(Extent::Bounded(r)) => r.contains(point),
    Some(Extent::Empty) => false,
    Some(Extent::Unbounded) | None => true,
  }
}
