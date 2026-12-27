//! Inspection surfaces: node and mounted counts, the snapshot tree the dev
//! tooling reads (full snapshots, rooted/depth-limited ones, and text
//! matches with their paths), and what a test reads a node by: `find`,
//! `visibility` and `hit_path`.

use super::geometry::{
  clip_to_rect64, has_area64, has_extent, is_upright_box, polygon_centroid, rect_corners, Ancestor, P64,
};
use super::RenderTree;
use crate::rendertree::hit::{self, DefaultHitTester, HitTester, PointerEvents, PointerRegion};
use crate::rendertree::{Element, ElementKind, Point, Rect, Size};

// How far (window pixels, per axis) a text's aim may sit from the center of
// its box and still count as that center: a one-line label's glyphs center
// on its box but for float noise, and a record rounds its box to hundredths.
const GLYPHS_CENTERED_WITHIN: f32 = 0.01;

impl RenderTree {
  /// Number of live nodes (attached and detached), for the stats counters.
  pub fn node_count(&self) -> usize {
    self.nodes.len()
  }

  /// Number of nodes reachable from the root. The difference to node_count()
  /// is the orphan population: nodes created but never inserted, or detached
  /// and never destroyed - a growing gap at a stable tree shape means an
  /// unmount leak. Walks the mounted tree, so it is meant for on-demand
  /// diagnostics (the stats query), not per-frame use.
  pub fn mounted_count(&self) -> usize {
    let Some(root) = self.root else { return 0 };
    let mut count = 0;
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
      let Some(node) = self.try_node(id) else { continue };
      count += 1;
      stack.extend(node.children.iter().copied());
    }
    count
  }

  /// Plain-data copy of the whole tree for external inspection (debug and dev
  /// tooling). Engine-free: the caller decides how to encode it. Boxes are
  /// window-relative (see bounding_box_viewport) and zero before the first
  /// layout.
  pub fn snapshot(&self) -> Option<NodeSnapshot> {
    self.snapshot_from(None, None)
  }

  /// Subtree snapshot: start at `root` (the tree root when None) and include
  /// `depth` levels of children below it (unlimited when None; 0 = the start
  /// node only). A node whose children are cut off by the cap still reports
  /// them through `child_count`. None when the tree is empty or `root` is not
  /// a current node.
  pub fn snapshot_from(&self, root: Option<u64>, depth: Option<usize>) -> Option<NodeSnapshot> {
    let start = root.or(self.root)?;
    self.snapshot_node(start, depth.unwrap_or(usize::MAX))
  }

  /// Depth-first search of the subtree under `root` (the tree root when None)
  /// for nodes whose kind equals `query` or whose text or label contains
  /// it, all case-insensitive. Matches are childless snapshots paired with the id
  /// path from the search root down to the node (inclusive), capped at
  /// `limit`. None when the tree is empty or `root` is not a current node.
  pub fn snapshot_matches(&self, root: Option<u64>, query: &str, limit: usize) -> Option<Vec<NodeMatch>> {
    let start = root.or(self.root)?;
    self.try_node(start)?;
    let needle = query.to_lowercase();
    let mut matches = Vec::new();
    let mut path = Vec::new();
    self.collect_matches(start, &needle, limit, &mut path, &mut matches);
    Some(matches)
  }

  fn collect_matches(&self, id: u64, needle: &str, limit: usize, path: &mut Vec<u64>, out: &mut Vec<NodeMatch>) {
    if out.len() >= limit {
      return;
    }
    let Some(node) = self.try_node(id) else { return };
    path.push(id);
    let kind_hit = node.kind.name().eq_ignore_ascii_case(needle);
    let text_hit = match &node.kind {
      ElementKind::Text(t) => t.computed_text.to_lowercase().contains(needle),
      ElementKind::Span(s) => s.text.to_lowercase().contains(needle),
      _ => false,
    };
    let label_hit = node.label.as_ref().is_some_and(|label| label.to_lowercase().contains(needle));
    if kind_hit || text_hit || label_hit {
      if let Some(snapshot) = self.snapshot_node(id, 0) {
        out.push(NodeMatch { path: path.clone(), node: snapshot });
      }
    }
    for &child in &node.children {
      self.collect_matches(child, needle, limit, path, out);
    }
    path.pop();
  }

  /// A node a transition is running on, named the way `describe` names it.
  /// None when no transition runs; a frozen one (`timeScale` 0) waits and
  /// does not run.
  pub fn running_transition(&self) -> Option<String> {
    self.transitions.running_node(&|id| self.nodes.get(&id).map(|el| el.rate)).map(|id| self.describe_under(id))
  }

  /// `describe`, placed: the node and then the kinds (labelled where they
  /// are) of its ancestors from the root down, for a message about a node
  /// an outline cannot be searched for by id ("rect #1555 under window >
  /// column > row labelled \"toolbar\""); the node alone at the root.
  pub fn describe_under(&self, id: u64) -> String {
    let mut ancestors = Vec::new();
    let mut at = self.try_node(id).and_then(|node| node.parent);
    while let Some(parent_id) = at {
      let Some(parent) = self.try_node(parent_id) else {
        break;
      };
      ancestors.push(match &parent.label {
        Some(label) => format!("{} labelled {label:?}", parent.kind.name()),
        None => parent.kind.name().to_string(),
      });
      at = parent.parent;
    }
    if ancestors.is_empty() {
      return self.describe(id);
    }
    ancestors.reverse();
    format!("{} under {}", self.describe(id), ancestors.join(" > "))
  }

  /// A node in a few words, for a message: its kind and the text it shows
  /// or its label, its id otherwise.
  pub fn describe(&self, id: u64) -> String {
    let Some(node) = self.try_node(id) else {
      return format!("node #{id}");
    };
    let kind = node.kind.name();
    if let Some(text) = self.node_text(id) {
      return format!("{kind} {text:?}");
    }
    match &node.label {
      Some(label) => format!("{kind} labelled {label:?}"),
      None => format!("{kind} #{id}"),
    }
  }

  /// The text a node shows, for the kinds that are text.
  fn node_text(&self, id: u64) -> Option<&str> {
    match &self.try_node(id)?.kind {
      ElementKind::Text(t) => Some(&t.computed_text),
      ElementKind::Span(s) => Some(&s.text),
      _ => None,
    }
  }

  /// Depth-first search of the subtree under `root` (the tree root when
  /// None, `root` itself included) for the nodes `query` matches: exact and
  /// case-sensitive, unlike the loose `snapshot_matches` a person types
  /// into. A node whose text matches under an ancestor showing the very
  /// same text is left out (a span that is all of its text: one visible
  /// text, one match). Matches are childless snapshots with their id path,
  /// capped at `limit`. None when the tree is empty or `root` is not a
  /// current node.
  pub fn find(&self, root: Option<u64>, query: &NodeQuery, limit: usize) -> Option<Vec<NodeMatch>> {
    let start = root.or(self.root)?;
    self.try_node(start)?;
    let mut matches = Vec::new();
    let mut path = Vec::new();
    self.collect_found(start, query, limit, None, &mut path, &mut matches);
    Some(matches)
  }

  fn collect_found(
    &self,
    id: u64,
    query: &NodeQuery,
    limit: usize,
    text_above: Option<&str>,
    path: &mut Vec<u64>,
    out: &mut Vec<NodeMatch>,
  ) {
    if out.len() >= limit {
      return;
    }
    let Some(node) = self.try_node(id) else { return };
    path.push(id);
    let text = self.node_text(id);
    let repeats = text.is_some() && text == text_above;
    let hit = query.kind.is_none_or(|kind| node.kind.name() == kind)
      && query.text.holds(text)
      && query.label.holds(node.label.as_deref())
      && !(repeats && query.text != Match::Any);
    if hit {
      if let Some(snapshot) = self.snapshot_node(id, 0) {
        out.push(NodeMatch { path: path.clone(), node: snapshot });
      }
    }
    for &child in &node.children {
      self.collect_found(child, query, limit, text.or(text_above), path, out);
    }
    path.pop();
  }

  /// Whether the node is painted where a user could see it, the part of it
  /// a user sees, and a point inside that part; or why nothing of it is
  /// seen. It is seen when it is mounted and displayed, not on its way out,
  /// its painted box still has area once every clipping ancestor (an
  /// overflow other than visible, per axis) and the window have cut it, and
  /// the opacity multiplied up its ancestor chain is above 0. Each clipper
  /// cuts in its own frame as the hit test's overflow gate does
  /// (`hit::clip_box`), on the walk up the chain (`chain_polygon`) before
  /// its matrix, so a rotated or projected clipper cuts along its own
  /// edges, and a perspective's eye plane cuts off what is behind the eye.
  /// A node not displayed (itself or an ancestor) is named first, since it
  /// has no box to cut; past that, walking from the node up, the first
  /// cause met is the one named. The aim is inside the node's pointer
  /// region (`pointer_region`, what the hit test takes it by) as the same
  /// clips leave it: the box for most kinds, the first run of glyphs left
  /// for a text or a span (cut to the text's hit frame), the band around
  /// its stroke a line is hit in. A region with nothing left hides the
  /// node: no glyph laid out, or every piece clipped away. A text is painted
  /// past its hit frame, so glyphs seen only there are painted out of reach
  /// (`OutOfReach`), not hidden. It says nothing about what is painted over
  /// the node: that is a hit test's answer (`hit_path`).
  pub fn visibility(&self, id: u64) -> Visibility {
    let Some(path) = self.path_to(id) else { return Visibility::Hidden(Hidden::Unmounted) };
    // Off the mounted tree: nothing of it is painted.
    if path.first().copied() != self.root {
      return Visibility::Hidden(Hidden::Unmounted);
    }
    let not_displayed = path.iter().rev().find(|&&at| self.try_node(at).is_some_and(|node| node.is_hidden()));
    if let Some(&by) = not_displayed {
      return Visibility::Hidden(Hidden::NotDisplayed(by));
    }
    let Some(node) = self.try_node(id) else { return Visibility::Hidden(Hidden::Unmounted) };
    let root = path[0];
    // The node itself, then each ancestor up from it: the first cause met.
    if hit::exiting(node) {
      return Visibility::Hidden(Hidden::Exiting);
    }
    let mut opacity = match &node.kind {
      ElementKind::View(view) => view.opacity.unwrap_or(1.0),
      _ => 1.0,
    };
    if opacity.is_nan() || opacity <= 0.0 {
      return Visibility::Hidden(Hidden::Transparent(id));
    }
    let Some(bounds) = self.bounding_box_viewport(id) else { return Visibility::Hidden(Hidden::Empty) };
    // A text and a span are painted by their glyphs, which can stand past
    // their box (a label in a cell of no size).
    let has_glyphs = matches!(node.kind, ElementKind::Text(_) | ElementKind::Span(_));
    // A box of no area has nothing to walk up: Empty, whatever is above.
    let own = self.own_box(id).unwrap_or_default();
    let has_box = own.size.width > 0.0 && own.size.height > 0.0;
    if !has_glyphs && !has_box {
      return Visibility::Hidden(Hidden::Empty);
    }
    // The walk goes on past a clipper that cut the last of the box away (a
    // line's bands and a text's glyphs can stand past its box); a cause met
    // above that comes after it, so the box's answer names the clipper,
    // while a line's or a text's names the cause.
    let (mut cause, mut cause_above, mut cut_by) = (None, None, None);
    let walked = {
      let mut at_ancestor = |at: u64, element: &Element, size: Size, polygon: &mut Vec<P64>| {
        let found = if hit::exiting(element) {
          Some(Hidden::Exiting)
        } else {
          if let ElementKind::View(view) = &element.kind {
            opacity *= view.opacity.unwrap_or(1.0);
          }
          (opacity.is_nan() || opacity <= 0.0).then_some(Hidden::Transparent(at))
        };
        if let Some(found) = found {
          match has_area64(polygon) {
            true => cause = Some(found),
            false => cause_above = Some(found),
          }
          return Ancestor::Stop;
        }
        match clip(at == root, element, size, polygon) {
          Ancestor::Cut => {
            cut_by = Some(at);
            Ancestor::Cut
          }
          other => other,
        }
      };
      self.chain_polygon(id, false, None, Some(&mut at_ancestor))
    };
    if let Some(cause) = cause {
      return Visibility::Hidden(cause);
    }
    let Some(walked) = walked else { return Visibility::Hidden(Hidden::Empty) };
    if let Some(cause) = cause_above {
      // What stands past its box does not stand past this cause.
      if has_glyphs || matches!(node.kind, ElementKind::Line(_)) {
        return Visibility::Hidden(cause);
      }
      // The box was gone below it: what took it is named.
      return Visibility::Hidden(match (walked.behind_eye, cut_by) {
        (true, _) => Hidden::BehindEye,
        (false, Some(by)) => Hidden::Clipped(by),
        (false, None) => Hidden::Empty,
      });
    }
    let cut = cut_by.is_some() || walked.eye_cut;
    let part = to_window(&walked.placed());
    // Why nothing of the box is seen, when nothing is: the eye's plane took
    // the last of it, or the last clipper that cut it did, or it had none.
    let box_gone = || {
      if walked.behind_eye {
        Hidden::BehindEye
      } else {
        cut_by.map_or(Hidden::Empty, Hidden::Clipped)
      }
    };
    // An upright box nothing cut is aimed at its center, as it reports it;
    // anything else (cut, turned, under a perspective) at the centroid of
    // what is left, which is inside it and must leave room to aim into: the
    // center of a turned box's bounds can sit on its edge within float
    // noise, as seen edge on.
    let upright = !cut && <[Point; 4]>::try_from(&part[..]).is_ok_and(|q| is_upright_box(&q));
    let seen = if upright {
      Ok((bounds, bounds.center(), true))
    } else if !has_extent(&part) {
      Err(box_gone())
    } else {
      Ok((if cut { Rect::from_points(&part) } else { bounds }, polygon_centroid(&part), false))
    };
    // The aim is where the hit test takes the node (`pointer_region`): its
    // box, its design rect, the band around a line's stroke, or the rects of
    // a text's glyphs, each clipped as the box was.
    let visible = |bounds, aim, region| Visibility::Visible { bounds, aim, cut, centered: false, region };
    match self.pointer_region(id) {
      None | Some(PointerRegion::Box) => match seen {
        Ok((bounds, aim, centered)) => Visibility::Visible { bounds, aim, cut, centered, region: AimRegion::Box },
        Err(why) => Visibility::Hidden(why),
      },
      Some(PointerRegion::Design { rect }) => {
        let Ok((bounds, box_aim, centered)) = seen else { return Visibility::Hidden(box_gone()) };
        // The design rect fills the box (no letterbox): the box's own aim.
        let fills = node
          .painted_size()
          .is_some_and(|size| rect[0] == Point::zero() && rect[2] == Point::new(size.width, size.height));
        if fills {
          return Visibility::Visible { bounds, aim: box_aim, cut, centered, region: AimRegion::Design };
        }
        match self.aim_in(id, &[rect.to_vec()], root) {
          Ok((aim, _)) => visible(bounds, aim, AimRegion::Design),
          Err(miss) => Visibility::Hidden(miss.hidden().unwrap_or(Hidden::Empty)),
        }
      }
      Some(PointerRegion::Rects { rects, placed, .. }) if placed.is_empty() && (rects.is_empty() || !has_box) => {
        // A span is its glyphs; a text with none and no box shows nothing
        // (an empty label), one with a box is hit in it.
        Visibility::Hidden(if rects.is_empty() { Hidden::NoGlyphs } else { Hidden::Empty })
      }
      // The glyphs decide, whatever the clips left of the box: they can
      // stand past it.
      Some(PointerRegion::Rects { frame_of, rects, placed }) => {
        let shapes = |rects: &[Rect]| rects.iter().map(|r| rect_corners(r).to_vec()).collect::<Vec<_>>();
        // What is seen of the box, else of the glyphs past it.
        let seen_of = |glyphs: Rect| seen.map(|(bounds, _, _)| bounds).unwrap_or(glyphs);
        if let Ok((aim, glyphs)) = self.aim_in(frame_of, &shapes(&rects), root) {
          let bounds = seen_of(glyphs);
          let off = aim - bounds.center();
          let centered = !cut && off.x.abs() < GLYPHS_CENTERED_WITHIN && off.y.abs() < GLYPHS_CENTERED_WITHIN;
          return Visibility::Visible { bounds, aim, cut, centered, region: AimRegion::Glyphs };
        }
        match self.seen_parts(frame_of, &shapes(&placed), root) {
          Ok((glyphs, glyphs_cut)) => {
            let cut = if seen.is_ok() { cut } else { glyphs_cut };
            Visibility::OutOfReach { bounds: seen_of(glyphs), cut, by: frame_of }
          }
          // The box names what took it; one of no area met no clipper, so
          // the glyphs do.
          Err(_) if has_box && seen.is_err() => Visibility::Hidden(box_gone()),
          Err(miss) => Visibility::Hidden(miss.hidden().unwrap_or(Hidden::Empty)),
        }
      }
      // A line is hit within its reach of the stroke, which can stand past
      // its painted box (a thin stroke's slop), so its bands decide, whatever
      // the clips left of the box.
      Some(PointerRegion::Stroke { bands }) => {
        let shapes: Vec<Vec<Point>> = bands.iter().map(|band| band.to_vec()).collect();
        match self.aim_in(id, &shapes, root) {
          Ok((aim, reached)) => {
            // Cut when a clipper or the eye cut the box, or only the bands
            // reach where the box is gone.
            let cut = cut || seen.is_err();
            let bounds = seen.map(|(bounds, _, _)| bounds).unwrap_or(reached);
            Visibility::Visible { bounds, aim, cut, centered: false, region: AimRegion::Stroke }
          }
          Err(miss) => Visibility::Hidden(miss.hidden().unwrap_or(Hidden::Empty)),
        }
      }
    }
  }

  // A point inside the first of `shapes` (polygons in node `frame_of`'s
  // frame) that the clipping ancestors of `frame_of`, the window and the
  // eye's plane leave a part of: the part's centroid in window coordinates,
  // and the part's bounds. A part thinner than a pointer can be aimed into
  // (`has_extent`) counts as none. When they leave none, what took the
  // first shape (`Miss`).
  fn aim_in(&self, frame_of: u64, shapes: &[Vec<Point>], root: u64) -> Result<(Point, Rect), Miss> {
    let mut first = None;
    for shape in shapes {
      let (part, miss) = self.cut_shape(frame_of, shape, root);
      if has_extent(&part) {
        return Ok((polygon_centroid(&part), Rect::from_points(&part)));
      }
      first = first.or(Some(miss));
    }
    Err(first.unwrap_or_default())
  }

  // What the same cuts leave of all of `shapes`: the bounds of the parts,
  // and whether anything was cut off them; when they leave none, what took
  // the first shape.
  fn seen_parts(&self, frame_of: u64, shapes: &[Vec<Point>], root: u64) -> Result<(Rect, bool), Miss> {
    let (mut bounds, mut cut, mut first): (Option<Rect>, bool, Option<Miss>) = (None, false, None);
    for shape in shapes {
      let (part, miss) = self.cut_shape(frame_of, shape, root);
      cut |= miss.cut_by.is_some() || miss.eye_cut;
      if has_extent(&part) {
        let part = Rect::from_points(&part);
        bounds = Some(bounds.map_or(part, |bounds| bounds.union(&part)));
      }
      first = first.or(Some(miss));
    }
    bounds.map(|bounds| (bounds, cut)).ok_or(first.unwrap_or_default())
  }

  // The part of `shape` (a polygon in node `frame_of`'s frame) its clipping
  // ancestors, the window and the eye's plane leave, in window coordinates,
  // and what cut it.
  fn cut_shape(&self, frame_of: u64, shape: &[Point], root: u64) -> (Vec<Point>, Miss) {
    let mut cut_by = None;
    let walked = {
      let mut at_ancestor = |at: u64, element: &Element, size: Size, polygon: &mut Vec<P64>| {
        let verdict = clip(at == root, element, size, polygon);
        if matches!(verdict, Ancestor::Cut) {
          cut_by = Some(at);
        }
        verdict
      };
      self.chain_polygon(frame_of, false, Some(shape), Some(&mut at_ancestor))
    };
    let Some(walked) = walked else { return (Vec::new(), Miss { cut_by, ..Miss::default() }) };
    let miss = Miss { cut_by, eye_cut: walked.eye_cut, behind_eye: walked.behind_eye };
    (to_window(&walked.placed()), miss)
  }

  /// The `pointerEvents` in force on the node, as the hit test resolves it
  /// (`hit::pointer_events_in_force` folded from the root down): its own,
  /// else the nearest ancestor's, else auto. None when `id` is no current
  /// node.
  pub fn pointer_events(&self, id: u64) -> Option<PointerEvents> {
    let path = self.path_to(id)?;
    let resolved = path
      .iter()
      .filter_map(|&at| self.try_node(at))
      .fold(hit::ROOT_POINTER_EVENTS, |inherited, node| hit::pointer_events_in_force(node, inherited));
    Some(resolved)
  }

  /// The ids from the root of `id`'s tree down to `id` (inclusive), along
  /// the parent links; None when `id` is not a current node.
  pub fn path_to(&self, id: u64) -> Option<Vec<u64>> {
    self.try_node(id)?;
    let mut path = vec![id];
    while let Some(parent) = self.try_node(path[path.len() - 1]).and_then(|node| node.parent) {
      path.push(parent);
    }
    path.reverse();
    Some(path)
  }

  /// The nodes a pointer at `point` (window coordinates) reaches, root
  /// first, the node it lands on last: what the input router dispatches
  /// along. Empty when nothing is hit.
  pub fn hit_path(&self, point: Point) -> Vec<u64> {
    DefaultHitTester.hit_test(self, point).into_iter().map(|(id, _, _)| id).collect()
  }

  fn snapshot_node(&self, id: u64, depth: usize) -> Option<NodeSnapshot> {
    let node = self.try_node(id)?;
    let bounds = self.bounding_box_viewport(id).unwrap_or(Rect::zero());
    let text = self.node_text(id).map(str::to_string);
    let children = if depth == 0 {
      Vec::new()
    } else {
      node.children.iter().filter_map(|&child| self.snapshot_node(child, depth - 1)).collect()
    };
    Some(NodeSnapshot {
      id,
      kind: node.kind.name(),
      detached: !node.has_layout(),
      x: bounds.origin.x,
      y: bounds.origin.y,
      width: bounds.size.width,
      height: bounds.size.height,
      text,
      label: node.label.clone(),
      child_count: node.children.len(),
      children,
    })
  }
}

// How a clipping ancestor (`element`, its frame `size`) cuts `polygon` in
// its own frame (the hit test's overflow gate, `hit::clip_box`, on the axes
// `hit::clip_axes` names); the root clips both, as the window: a rule only
// this answer needs, since the hit test is never handed a point outside the
// window. A polygon with nothing left (the eye's plane took it) goes on as
// it is, so the reason stays the eye's.
fn clip(is_root: bool, element: &Element, size: Size, polygon: &mut Vec<P64>) -> Ancestor {
  if !has_area64(polygon) {
    return Ancestor::Keep;
  }
  let (x, y) = hit::clip_axes(element);
  let (x, y) = (x || is_root, y || is_root);
  if !(x || y) {
    return Ancestor::Keep;
  }
  if clip_to_rect64(polygon, hit::clip_box(element, size), x, y) {
    Ancestor::Cut
  } else {
    Ancestor::Keep
  }
}

// What cut a shape (`RenderTree::cut_shape`): the last clipper that did,
// whether the eye's plane did, and whether that took the last of it.
#[derive(Clone, Copy, Default)]
struct Miss {
  cut_by: Option<u64>,
  eye_cut: bool,
  behind_eye: bool,
}

impl Miss {
  // The reason it answers: the eye's plane when that took the last of it,
  // else the clipper that cut it; None when neither did (a sliver, or a
  // shape of no area).
  fn hidden(&self) -> Option<Hidden> {
    if self.behind_eye {
      return Some(Hidden::BehindEye);
    }
    self.cut_by.map(Hidden::Clipped)
  }
}

// Window points of a walk, as f32: the window clip has bounded them.
fn to_window(points: &[P64]) -> Vec<Point> {
  points.iter().map(|p| Point::new(p.x as f32, p.y as f32)).collect()
}

/// What `RenderTree::visibility` answers for a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Visibility {
  /// Painted where a user could see it, in window coordinates. `bounds`
  /// are the axis-aligned bounds of the painted quad as every clipping
  /// ancestor, the window and the eye's plane (a perspective putting part
  /// of it behind the eye) cut it. `aim` is a point of the node's pointer
  /// region those cuts leave, where the hit test takes the node: the center
  /// of the bounds for an upright box nothing cut, else the centroid of
  /// what is left (for a text or a span, of its first run of glyphs left);
  /// a line is aimed on its stroke. `cut` says whether anything cut the
  /// painted quad at all: a cut can leave the bounds as they were (a corner
  /// snipped off a box). `centered` says whether `aim` is the center of the
  /// box itself: an upright box nothing cut, or a text whose glyphs center
  /// on it.
  Visible { bounds: Rect, aim: Point, cut: bool, centered: bool, region: AimRegion },
  /// Painted where a user could see it, but no pointer reaches it: every
  /// glyph seen of a text or a span lies outside the frame its text (`by`)
  /// is hit in (a label drawn beside a marker). `bounds` and `cut` as for
  /// `Visible`.
  OutOfReach { bounds: Rect, cut: bool, by: u64 },
  /// Not painted where a user could see it, and why.
  Hidden(Hidden),
}

/// Which region of a node `Visibility::Visible`'s aim is in
/// (`RenderTree::pointer_region`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AimRegion {
  /// Its painted box.
  Box,
  /// The design rect a design-size view letterboxes in its box.
  Design,
  /// The glyphs of a text or a span.
  Glyphs,
  /// The band around a line's stroke.
  Stroke,
}

/// Why `RenderTree::visibility` finds a node hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
  /// No such node, or it is off the mounted tree.
  Unmounted,
  /// The node or an ancestor is `display: none`; the id is the nearest
  /// such node (itself or an ancestor).
  NotDisplayed(u64),
  /// The node or an ancestor is on its way out.
  Exiting,
  /// The opacity multiplied up the chain is 0; the id is the nearest node
  /// (itself or an ancestor) whose own opacity brought it there.
  Transparent(u64),
  /// Its own painted box has no area (or it has no box: not laid out yet).
  Empty,
  /// A span none of whose glyphs is laid out (a `maxLines` cut it off, it
  /// is empty, or its text changed since its last paint): a span is hit
  /// by its glyphs alone.
  NoGlyphs,
  /// This ancestor (the root: the window) cut the last of it away.
  Clipped(u64),
  /// What was left of it is wholly behind the eye of a perspective on its
  /// chain: no point of it is painted or takes the pointer.
  BehindEye,
}

/// How `RenderTree::find` constrains one field of a node.
#[derive(Clone, Copy, PartialEq)]
pub enum Match<'a> {
  /// No constraint.
  Any,
  /// The node has the field, whatever it holds: the candidates for a
  /// pattern the caller matches itself.
  Present,
  /// The field is exactly this.
  Exact(&'a str),
}

impl Match<'_> {
  fn holds(&self, value: Option<&str>) -> bool {
    match self {
      Match::Any => true,
      Match::Present => value.is_some(),
      Match::Exact(wanted) => value == Some(*wanted),
    }
  }
}

/// What `RenderTree::find` looks for; every constraint has to hold.
pub struct NodeQuery<'a> {
  /// The element kind's name ("view", "text", ...), exact.
  pub kind: Option<&'a str>,
  pub text: Match<'a>,
  pub label: Match<'a>,
}

/// One node of a RenderTree::snapshot: kind, window-relative box, text content
/// and children. `children` may hold fewer entries than `child_count` when a
/// depth cap cut the copy off.
pub struct NodeSnapshot {
  pub id: u64,
  pub kind: &'static str,
  pub detached: bool,
  pub x: f32,
  pub y: f32,
  pub width: f32,
  pub height: f32,
  pub text: Option<String>,
  pub label: Option<String>,
  pub child_count: usize,
  pub children: Vec<NodeSnapshot>,
}

/// One result of RenderTree::snapshot_matches: the childless node snapshot
/// plus the id path from the search root down to it (inclusive), for rooting
/// a follow-up snapshot_from at the match or an ancestor.
pub struct NodeMatch {
  pub path: Vec<u64>,
  pub node: NodeSnapshot,
}
