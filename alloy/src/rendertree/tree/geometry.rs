//! Node geometry queries: bounding boxes (window- and viewport-relative),
//! layout boxes, painted quads, and the transform walk they share - the
//! read-only geometry surface inspection and hit consumers ask of the tree.

use super::RenderTree;
use crate::renderer::{IRect, Matrix};
use crate::rendertree::grid;
use crate::rendertree::kinds::NEAR_W;
use crate::rendertree::{ElementKind, Point, Rect, Size, Vector};

impl RenderTree {
  /// Bounding box of a node relative to its nearest positioning context: the
  /// closest ancestor whose JSX explicitly set `position="relative"`. Falls
  /// back to the window when there is none. This is the frame an absolutely
  /// positioned sibling overlay is drawn in, so coordinates from here can feed
  /// directly into such an overlay. Detached nodes report the box inherited from
  /// their nearest laid-out ancestor. Returns None before the first layout.
  pub fn bounding_box(&self, id: u64) -> Option<Rect> {
    self.compute_bounding_box(id, true)
  }

  /// Bounding box of a node relative to the window root (CSS getBoundingClientRect
  /// semantics), for callers that want absolute coordinates (e.g. snapshot).
  pub fn bounding_box_viewport(&self, id: u64) -> Option<Rect> {
    self.compute_bounding_box(id, false)
  }

  /// The window's device pixels at display `scale` that the node's box
  /// paints: the box `bounding_box_viewport` gives, rounded once on its
  /// absolute position, as the paint walk rounds a box where it draws it.
  /// When the chain keeps the box axis-aligned, the box snaps by the
  /// paint's own rule (`grid::snap_box`: origin and far edges each to the
  /// nearest whole pixel), so the result is the pixels the paint covers and
  /// none of a neighbour's. That holds for a box with no movement and no
  /// boundary above it. The paint rounds a movement on the chain (a
  /// translate, a scroll offset, a held slide) by itself and a boundary's
  /// origin ahead of its interior, so under either the paint can land one
  /// device pixel from this box; and it rounds nothing under a running
  /// track or `pixelSnap={false}`, where the paint is up to half a pixel
  /// off it. Under a rotation, a flip or a 3D transform nothing snaps, and
  /// the bounds are outset to every pixel they touch, anti-aliased edges
  /// included. Window-relative, so a box past the window's top-left has a
  /// negative origin. None when `bounding_box_viewport` is.
  pub fn device_box(&self, id: u64, scale: f32) -> Option<IRect> {
    let Quad { corners, shift } = self.compute_corners(id, false)?;
    let bounds = Rect::from_points(&corners).translate(shift);
    let upright = <[Point; 4]>::try_from(&corners[..]).is_ok_and(|q| is_upright_box(&q));
    let (near, far) = if upright {
      let (origin, size) = grid::snap_box(&grid::at_scale(scale), bounds.origin, bounds.size);
      ((origin.to_vector() * scale).round(), ((origin + size).to_vector() * scale).round())
    } else {
      ((bounds.min().to_vector() * scale).floor(), (bounds.max().to_vector() * scale).ceil())
    };
    let origin = euclid::point2(near.x as i64, near.y as i64);
    Some(IRect::new(origin, euclid::size2(far.x as i64 - origin.x, far.y as i64 - origin.y)))
  }

  /// The node's laid-out box in its parent's frame: layout output before any
  /// transform composes (DOM offsetLeft/offsetTop/offsetWidth/offsetHeight
  /// semantics). The untransformed companion to bounding_box: pointer events
  /// report local coordinates in this box's units, whatever designSize fits
  /// or transforms sit on the ancestor chain. None for detached nodes,
  /// before the first layout and while hidden (no box is generated); a
  /// style write pending its layout still reads the last solved box.
  pub fn layout_box(&self, id: u64) -> Option<Rect> {
    let node = self.try_node(id)?;
    let layout = node.layout.as_ref()?;
    if !layout.laid_out {
      return None;
    }
    Some(Rect::new(layout.location(), layout.size()))
  }

  /// The scroll offset a view is painted at: the animated value while a
  /// scrollX/scrollY track runs, not the destination the app wrote. A step
  /// of the tracks (`advance_transitions`) moves it, so it is this frame's
  /// value from that step on. None for an id that is not in the tree and
  /// for an element that is not a view.
  pub fn scroll_offset(&self, id: u64) -> Option<Vector> {
    match &self.try_node(id)?.kind {
      ElementKind::View(view) => Some(view.scroll.unwrap_or_default()),
      _ => None,
    }
  }

  /// Computed lazily: walks from the node upward each call, so nothing is cached
  /// and only queried nodes cost anything. Call after layout_phase (e.g. from
  /// the postLayout hook) for current-frame values. When `stop_at_context` is
  /// set the ascent stops at (and does not fold in) the first positioning
  /// context ancestor, yielding coordinates in that ancestor's frame; otherwise
  /// it continues to the root.
  ///
  /// The four corners of the node's box are carried up through every ancestor:
  /// layout position, scroll (inverse), and the full View paint matrix
  /// (translate, rotate, scale, 3D) all compose, the forward companion of the
  /// hit-test descent. The result is the axis-aligned bounds of the transformed
  /// quad (CSS getBoundingClientRect semantics). Corners transform on the
  /// z = 0 plane with the homogeneous divide, the plane's own projection,
  /// which hit testing inverts exactly (`View::transform_to_local`); a box a
  /// perspective puts partly behind the eye is the part in front
  /// (`chain_polygon`). Views without matrix props keep the cheap
  /// translation-only path.
  ///
  /// The box's size depends only on the corners as the last matrix left
  /// them: the translation the chain adds after that is applied to the
  /// finished box, not to the corners. Translated corners would put the size
  /// at (x + w + t) - (x + t), which in f32 lands an ulp off w as soon as the
  /// sum crosses a binade and changes with t, so a node under an ancestor a
  /// layout slide moves read a different size every frame and every consumer
  /// comparing sizes (a text editor's wrap width) re-laid out per frame.
  fn compute_bounding_box(&self, id: u64, stop_at_context: bool) -> Option<Rect> {
    let Quad { corners, shift } = self.compute_corners(id, stop_at_context)?;
    Some(Rect::from_points(&corners).translate(shift))
  }

  /// The corners of the node's painted box in window coordinates, after
  /// every transform on the ancestor chain - the quad `bounding_box_viewport`
  /// collapses to an AABB. Corner order follows `rect_corners` (top-left,
  /// top-right, bottom-right, bottom-left, pre-transform). Under a rotation
  /// or 3D transform the AABB alone says a transform happened but not where
  /// the edges landed; the quad is the readable form. Where a perspective
  /// puts part of the box behind the eye, the corners of the part in front,
  /// which can be more or fewer than four.
  pub fn painted_quad(&self, id: u64) -> Option<Vec<Point>> {
    let Quad { corners, shift } = self.compute_corners(id, false)?;
    Some(corners.into_iter().map(|p| p + shift).collect())
  }

  fn compute_corners(&self, id: u64, stop_at_context: bool) -> Option<Quad> {
    let walked = self.chain_polygon(id, stop_at_context, None, None)?;
    let corners = walked.points.iter().map(|p| Point::new(p.x as f32, p.y as f32)).collect();
    Some(Quad { corners, shift: walked.shift })
  }

  /// The node's box in its own local frame, before any transform: the rect
  /// the walk (`chain_polygon`) starts from.
  pub(crate) fn own_box(&self, id: u64) -> Option<Rect> {
    let node = self.try_node(id)?;
    let fallback = self.content_fallback(id)?;
    Some(match &node.kind {
      // A detached text has no box of its own: its bounds are the laid-out
      // paragraph. A laid-out text keeps the box answer (its element box).
      ElementKind::Text(t) if node.layout.is_none() => t.detached_bounds(fallback),
      _ => node.kind.local_bounds(fallback),
    })
  }

  /// The walk behind the painted quad and the bounding boxes, and the one
  /// `visibility` cuts by the clipping ancestors: the node's box (or `own`,
  /// a polygon in the node's own frame: for a view, the frame its box sits
  /// at the origin of) carried up through every ancestor. Per ancestor, in
  /// application order: remove any scroll it applies to its children, hand
  /// the polygon to `at_ancestor` in the ancestor's own frame (the frame its
  /// hit test resolves a point in, where it clips: `hit::clip_box`), apply
  /// its paint matrix (or just its translate when no matrix props are set),
  /// then add its layout position to enter the next frame up. A matrix with
  /// a perspective first cuts the polygon at the eye's near plane
  /// (`NEAR_W`), so what goes on is the part in front, bounded. The points
  /// stay f32 values mapped as euclid maps them while nothing cuts them, so
  /// an untransformed or affine box is what it always was; past a cut they
  /// are f64. For the container-relative box, stop before folding in the
  /// first positioning context: the result is then expressed in that
  /// ancestor's frame. Absolute ancestors are deliberately transparent
  /// here - their offset is still accumulated, they just never act as the
  /// stop. None when the node or its frame is not there; when `at_ancestor`
  /// stopped the walk, the polygon as far as it got (`Walked::stopped`).
  pub(crate) fn chain_polygon(
    &self,
    id: u64,
    stop_at_context: bool,
    own: Option<&[Point]>,
    mut at_ancestor: Option<AncestorHook<'_>>,
  ) -> Option<Walked> {
    let node = self.try_node(id)?;
    let local = self.own_box(id)?;
    let to_walk = |points: &[Point]| points.iter().map(|p| P64::new(p.x as f64, p.y as f64)).collect::<Vec<_>>();

    // A View's own paint matrix already contains its translate (which is what
    // local_bounds reports as its origin), so the matrix path starts from the
    // plain layout box and applies the matrix instead; every other case keeps
    // the kind's local offset. The view's OWN box transforms by the user chain
    // only (box_matrix): a design-size fit maps children into the box, it never
    // moves the box itself. `own` is in the frame the box would be: a view's
    // own frame (its box at the origin), any other kind's local frame.
    let mut walked = Walked {
      points: Vec::new(),
      shift: Vector::zero(),
      exact: true,
      eye_cut: false,
      behind_eye: false,
      stopped: false,
    };
    match (&node.kind, own) {
      (ElementKind::View(v), own) if v.needs_matrix() => {
        let corners = own.map(to_walk).unwrap_or_else(|| to_walk(&rect_corners(&Rect::new(Point::zero(), local.size))));
        walked.points = corners;
        walked.apply(&v.box_matrix(local.size));
      }
      (ElementKind::View(v), Some(own)) => {
        walked.points = to_walk(own);
        walked.shift = v.translate.unwrap_or_default();
      }
      (_, Some(own)) => walked.points = to_walk(own),
      (_, None) => walked.points = to_walk(&rect_corners(&local)),
    }

    // Detached nodes have no layout placement; they inherit position from the
    // ancestor walk below. A laid-out node's placement is where it is
    // painted (a layout slide in flight included, Element::placement).
    if node.has_layout() {
      walked.shift += node.placement().to_vector();
    }

    let mut cur_id = id;
    while let Some(parent_id) = self.try_node(cur_id).and_then(|n| n.parent) {
      let Some(parent) = self.try_node(parent_id) else {
        break;
      };
      if stop_at_context && parent.layout.as_ref().is_some_and(|l| l.positioning_context) {
        break;
      }
      let size = parent.painted_size().or_else(|| self.content_fallback(parent_id)).unwrap_or_default();
      if let ElementKind::View(v) = &parent.kind {
        if v.scroll.is_some() {
          // Scroll means box pixels; these corners are in the parent's child
          // frame (design space under a design-size fit), so the offset divides
          // by the fit scale, matching the hit descent and the paint order.
          walked.shift -= v.content_scroll(size);
        }
      }
      if let Some(hook) = at_ancestor.as_mut() {
        let mut here = walked.placed();
        match hook(parent_id, parent, size, &mut here) {
          Ancestor::Keep => {}
          Ancestor::Cut => {
            walked.points = here;
            walked.shift = Vector::zero();
            walked.exact = false;
          }
          Ancestor::Stop => {
            walked.stopped = true;
            return Some(walked);
          }
        }
      }
      if let ElementKind::View(v) = &parent.kind {
        if v.needs_matrix() {
          walked.apply(&v.paint_matrix(size));
        } else if let Some(t) = v.translate {
          walked.shift += t;
        }
      }
      if parent.has_layout() {
        walked.shift += parent.placement().to_vector();
      }
      cur_id = parent_id;
    }

    Some(walked)
  }

  /// Fallback size for shapes without explicit w/h: the nearest laid-out node's
  /// box (self, or the ancestor a detached subtree hangs from). None before the
  /// first layout has populated the cache.
  pub(crate) fn content_fallback(&self, id: u64) -> Option<Size> {
    let mut cur = id;
    loop {
      let node = self.try_node(cur)?;
      // A design-size ANCESTOR redefines the space its children draw in: the box
      // they inherit is the design size, which the fit matrix maps onto the
      // layout box during the ancestor walk. The node's own design_size does not
      // apply to itself (its own box is its layout box).
      if cur != id {
        if let ElementKind::View(v) = &node.kind {
          if let Some(vb) = v.design_space() {
            return Some(vb);
          }
        }
      }
      if let Some(layout) = node.layout.as_ref() {
        if !layout.laid_out {
          return None;
        }
        return node.painted_size();
      }
      cur = node.parent?;
    }
  }
}

// A node's painted quad part-way up the ancestor chain: the corners as the
// last matrix left them, and the translation (layout placements, translates,
// scroll) accumulated since. The two stay apart so that a box taken from the
// corners keeps a size the chain's position cannot disturb (see
// compute_bounding_box); the painted position is the corners plus the shift.
struct Quad {
  corners: Vec<Point>,
  shift: Vector,
}

/// A point of the geometry walk (`RenderTree::chain_polygon`), in f64.
pub(crate) type P64 = euclid::default::Point2D<f64>;

/// What `chain_polygon`'s ancestor hook decides at an ancestor.
pub(crate) enum Ancestor {
  /// The polygon goes on as it was.
  Keep,
  /// The hook cut the polygon; the cut one goes on.
  Cut,
  /// Stop the walk: nothing is left to follow.
  Stop,
}

/// Called at each ancestor of the walk with its id, its element, its frame
/// size and the polygon in its own frame (see `chain_polygon`).
pub(crate) type AncestorHook<'a> = &'a mut dyn FnMut(u64, &crate::rendertree::Element, Size, &mut Vec<P64>) -> Ancestor;

// The walk cuts at the eye's near plane the hit test cuts at
// (kinds::view::NEAR_W), so the part it carries on is the part the hit
// test takes.

/// The polygon part-way up a `chain_polygon` walk: its points as the last
/// matrix (or cut) left them, the translation accumulated since, whether the
/// points are still the f32 values euclid maps (`exact`), whether the eye's
/// near plane cut it, and whether that cut left none of it (all of what was
/// left behind the eye).
pub(crate) struct Walked {
  pub(crate) points: Vec<P64>,
  pub(crate) shift: Vector,
  exact: bool,
  pub(crate) eye_cut: bool,
  pub(crate) behind_eye: bool,
  /// The ancestor hook stopped the walk here: the points are as far as it
  /// got.
  pub(crate) stopped: bool,
}

impl Walked {
  /// The points with the shift applied: where they are in the frame the
  /// walk has reached.
  pub(crate) fn placed(&self) -> Vec<P64> {
    if self.exact {
      return self
        .points
        .iter()
        .map(|p| P64::new((p.x as f32 + self.shift.x) as f64, (p.y as f32 + self.shift.y) as f64))
        .collect();
    }
    let shift = (self.shift.x as f64, self.shift.y as f64);
    self.points.iter().map(|p| P64::new(p.x + shift.0, p.y + shift.1)).collect()
  }

  // Carry the polygon through paint matrix `m`: as euclid maps f32 points
  // while every point is in front of the near plane and nothing cut them
  // yet; otherwise cut at the near plane and projected in f64.
  fn apply(&mut self, m: &Matrix) {
    let placed = self.placed();
    let w = |p: &P64| p.x * m.m14 as f64 + p.y * m.m24 as f64 + m.m44 as f64;
    if self.exact && placed.iter().all(|p| w(p) >= NEAR_W) {
      self.points = placed
        .iter()
        .map(|p| {
          let q = transform_point(m, Point::new(p.x as f32, p.y as f32));
          P64::new(q.x as f64, q.y as f64)
        })
        .collect();
      self.shift = Vector::zero();
      return;
    }
    let mut cut = placed;
    if cut.iter().any(|p| w(p) < NEAR_W) {
      self.eye_cut = true;
      clip_half_plane64(&mut cut, |p| w(p) - NEAR_W);
      self.behind_eye |= !has_area64(&cut);
    }
    // Every point is at w >= NEAR_W now: it projects, bounded.
    self.points = cut
      .iter()
      .map(|p| {
        let w = w(p);
        P64::new(
          (p.x * m.m11 as f64 + p.y * m.m21 as f64 + m.m41 as f64) / w,
          (p.x * m.m12 as f64 + p.y * m.m22 as f64 + m.m42 as f64) / w,
        )
      })
      .collect();
    self.shift = Vector::zero();
    self.exact = false;
  }
}

/// Whether an f64 polygon encloses any area.
pub(crate) fn has_area64(polygon: &[P64]) -> bool {
  polygon.len() >= 3
    && (0..polygon.len())
      .map(|i| {
        let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
        p.x * q.y - q.x * p.y
      })
      .sum::<f64>()
      != 0.0
}

/// `polygon` cut to where `side` (linear on the plane) is at least 0, in
/// place; true when anything was cut away. Sutherland-Hodgman for one
/// half-plane, in f64: a crossing is placed where `side` is 0 on its edge.
pub(crate) fn clip_half_plane64(polygon: &mut Vec<P64>, side: impl Fn(&P64) -> f64) -> bool {
  if polygon.iter().all(|p| side(p) >= 0.0) {
    return false;
  }
  let mut out = Vec::with_capacity(polygon.len() + 1);
  for (i, p) in polygon.iter().enumerate() {
    let q = &polygon[(i + 1) % polygon.len()];
    let (sp, sq) = (side(p), side(q));
    if sp >= 0.0 {
      out.push(*p);
    }
    if (sp >= 0.0) != (sq >= 0.0) {
      out.push(p.lerp(*q, sp / (sp - sq)));
    }
  }
  *polygon = out;
  true
}

/// `polygon` cut to axis-aligned `rect` on the axes named, in place (the
/// hit test's overflow gate, in the clipper's own frame); true when
/// anything was cut away.
pub(crate) fn clip_to_rect64(polygon: &mut Vec<P64>, rect: euclid::default::Box2D<f64>, x: bool, y: bool) -> bool {
  let mut cut = false;
  if x {
    cut |= clip_half_plane64(polygon, |p| p.x - rect.min.x);
    cut |= clip_half_plane64(polygon, |p| rect.max.x - p.x);
  }
  if y {
    cut |= clip_half_plane64(polygon, |p| p.y - rect.min.y);
    cut |= clip_half_plane64(polygon, |p| rect.max.y - p.y);
  }
  cut
}

// Twice the signed area of a polygon (the shoelace sum), in f64.
fn double_area(polygon: &[Point]) -> f64 {
  (0..polygon.len())
    .map(|i| {
      let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
      p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64
    })
    .sum()
}

/// Whether a polygon encloses any area.
pub(super) fn has_area(polygon: &[Point]) -> bool {
  polygon.len() >= 3 && double_area(polygon) != 0.0
}

// The thinnest part of a node a pointer is aimed into, in points: a cut
// that leaves less (a box overlapping its clipper's edge by a hair) counts
// as cut away. Tunes where float rounding stops mattering: the hit test
// resolves a point in f32 through every frame on the way down, and with
// scroll offsets thousands of points out its error reaches a few ten
// thousandths of a point, so the aim needs this much room to land inside
// (the random-box test in tests/inspect.rs holds at 0.002 over 200 000
// cases with scrolls up to 5000; this keeps a margin over that).
const MIN_PART_THICKNESS: f64 = 0.003;

/// Whether a polygon is thick enough to aim a pointer into: its area over
/// its half perimeter (a thin strip's width, half a square's side) is at
/// least `MIN_PART_THICKNESS`.
pub(super) fn has_extent(polygon: &[Point]) -> bool {
  if !has_area(polygon) {
    return false;
  }
  let perimeter: f64 = (0..polygon.len())
    .map(|i| {
      let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
      (q.x as f64 - p.x as f64).hypot(q.y as f64 - p.y as f64)
    })
    .sum();
  double_area(polygon).abs() / perimeter >= MIN_PART_THICKNESS
}

/// The centroid of a polygon with area (`has_area`): for a convex one, a
/// point inside it.
pub(super) fn polygon_centroid(polygon: &[Point]) -> Point {
  let double = double_area(polygon);
  let (mut cx, mut cy) = (0.0f64, 0.0f64);
  for i in 0..polygon.len() {
    let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
    let cross = p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64;
    cx += (p.x as f64 + q.x as f64) * cross;
    cy += (p.y as f64 + q.y as f64) * cross;
  }
  // The centroid is the weighted sum over six times the area, which is
  // three times the doubled area.
  Point::new((cx / (3.0 * double)) as f32, (cy / (3.0 * double)) as f32)
}

/// Whether a quad of `rect_corners` order is still an upright box: every
/// edge on an axis, none mirrored, not empty. The paint snaps only such a
/// box (the grid's own test is the same on the matrix).
pub(super) fn is_upright_box(q: &[Point; 4]) -> bool {
  q[0].y == q[1].y && q[1].x == q[2].x && q[2].y == q[3].y && q[3].x == q[0].x && q[1].x > q[0].x && q[3].y > q[0].y
}

/// The four corners of a rectangle, clockwise from top-left.
pub(super) fn rect_corners(r: &Rect) -> [Point; 4] {
  let (min, max) = (r.origin, r.origin + r.size);
  [min, Point::new(max.x, min.y), max, Point::new(min.x, max.y)]
}

// Forward companion of View::transform_to_local: applies a paint matrix to a
// point on the z = 0 plane with the homogeneous divide, as euclid does. The
// walk calls it only for points in front of the near plane (`Walked::apply`
// cuts the rest first), where the divide is well defined; the fallback to
// the untransformed point is not reached from there.
fn transform_point(m: &Matrix, p: Point) -> Point {
  m.transform_point2d(p).unwrap_or(p)
}
