use super::dash::{dashed_path as dashed, walked_length, Dash, Piece};
use super::PaintState;
use crate::renderer::prelude::*;
use crate::renderer::{DisplayListBuilder, DrawStyle, FillType, Path, PathBuilder, Point, Rect, Size, Vector};
use crate::rendertree::hit::{HitContext, Hittable};
use crate::rendertree::Damage;
use crate::rendertree::{
  base_style, Bounded, BuildContext, Buildable, Element, ElementKind, Measurable, MeasureContext,
};
use std::cell::RefCell;

// Endpoints default to spanning the box: (0,0) to (box.w, box.h), matching how
// a rect with unset w/h fills its box. Explicit endpoints are detached-only.
//
// `points` is the polyline form: a flat [x0, y0, x1, y1, ...] in the same
// local space, taking precedence over the endpoints while set. It is content
// rather than box geometry (like a path's `d`), so it exists on the layout
// form too and drives that form's measure.
//
// x/y offset the whole geometry (endpoints or points) at paint time, the way
// a path's x/y offset its `d`: one write moves a polyline. Detached-only.
//
// The paint defaults to stroke (DEFAULT_DRAW_STYLE), unlike the box kinds: a
// segment has no interior. A polyline honours the draw style, so "fill" or
// "stroke-and-fill" makes it a polygon (nonzero, implicitly closed).
// A drawn path kept across builds, so the renderer's mesh cache on it holds
// while the geometry does: a polyline whose points stand still redraws from
// its mesh instead of tessellating on every rebuild of its list (the way a
// `<path>` keeps its `d`'s path). Cleared when the points or `closed`
// change; a clone starts empty, as a path's does. Dashed paths are not kept:
// a dash pattern that moves is new geometry every build.
#[derive(Default)]
struct PathCache(RefCell<Option<Path>>);

impl Clone for PathCache {
  fn clone(&self) -> Self {
    PathCache::default()
  }
}

impl std::fmt::Debug for PathCache {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(if self.0.borrow().is_some() { "PathCache(built)" } else { "PathCache(empty)" })
  }
}

impl PathCache {
  // The path, built by `build` on the first use after a clear.
  fn get(&self, build: impl FnOnce() -> Path) -> Path {
    self.0.borrow_mut().get_or_insert_with(build).clone()
  }

  fn clear(&self) {
    *self.0.borrow_mut() = None;
  }
}

#[derive(Clone, Debug)]
pub struct Line {
  pub x: Option<f32>,
  pub y: Option<f32>,
  pub x1: Option<f32>,
  pub y1: Option<f32>,
  pub x2: Option<f32>,
  pub y2: Option<f32>,
  pub points: Option<Vec<f32>>,
  pub closed: bool,
  pub on_length: Option<f32>,
  pub off_length: Option<f32>,
  pub dash_offset: Option<f32>,
  pub path_length: Option<f32>,
  pub paint: PaintState,
  // The polyline as the fill draws it (always closed) and as the stroke
  // draws it (closed by `closed`).
  fill_path: PathCache,
  stroke_path: PathCache,
}

impl Default for Line {
  fn default() -> Self {
    Self {
      x: None,
      y: None,
      x1: None,
      y1: None,
      x2: None,
      y2: None,
      points: None,
      closed: false,
      on_length: None,
      off_length: None,
      dash_offset: None,
      path_length: None,
      paint: PaintState { draw_style: Self::DEFAULT_DRAW_STYLE, ..PaintState::default() },
      fill_path: PathCache::default(),
      stroke_path: PathCache::default(),
    }
  }
}

// Half-width floor for hit testing a stroke, in logical px: a thin line
// stays tappable at the width of a comfortable target rather than its ink.
const HIT_SLOP: f32 = 2.0;

fn vertex(points: &[f32], i: usize) -> Point {
  Point::new(points[2 * i], points[2 * i + 1])
}

// The polyline's segments as consecutive vertex pairs, plus the closing pair
// when closed. A trailing odd number (the decoder rejects one, but the kind
// does not depend on that) is ignored.
pub(crate) fn segments(points: &[f32], closed: bool) -> impl Iterator<Item = (Point, Point)> + '_ {
  let n = points.len() / 2;
  let open = (1..n).map(move |i| (vertex(points, i - 1), vertex(points, i)));
  let closing = (closed && n >= 2).then(|| (vertex(points, n - 1), vertex(points, 0)));
  open.chain(closing)
}

// Axis-aligned extent of the vertices; None without any.
fn extent(points: &[f32]) -> Option<Rect> {
  let n = points.len() / 2;
  if n == 0 {
    return None;
  }
  let first = vertex(points, 0);
  let (mut min, mut max) = (first, first);
  for i in 1..n {
    let v = vertex(points, i);
    min = Point::new(min.x.min(v.x), min.y.min(v.y));
    max = Point::new(max.x.max(v.x), max.y.max(v.y));
  }
  Some(Rect::new(min, Size::new(max.x - min.x, max.y - min.y)))
}

// Nonzero winding number of `p` against the vertex ring (implicitly closed,
// as a fill is): 0 outside, otherwise inside.
fn winding(points: &[f32], p: Point) -> i32 {
  let n = points.len() / 2;
  let is_left = |a: Point, b: Point| (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y);
  let mut wn = 0;
  for i in 0..n {
    let a = vertex(points, i);
    let b = vertex(points, (i + 1) % n);
    if a.y <= p.y {
      if b.y > p.y && is_left(a, b) > 0.0 {
        wn += 1;
      }
    } else if b.y <= p.y && is_left(a, b) < 0.0 {
      wn -= 1;
    }
  }
  wn
}

fn polyline_path(points: &[f32], closed: bool) -> Path {
  let mut path = PathBuilder::default();
  path.move_to(vertex(points, 0));
  for i in 1..points.len() / 2 {
    path.line_to(vertex(points, i));
  }
  if closed {
    path.close();
  }
  path.build(FillType::NonZero)
}

// The polyline's segments as walker pieces.
pub(crate) fn pieces(points: &[f32], closed: bool) -> impl Iterator<Item = Piece> + '_ {
  segments(points, closed).map(|(a, b)| Piece::line(a, b))
}

fn dashed_path(points: &[f32], closed: bool, dash: Dash) -> Path {
  dashed(pieces(points, closed), dash)
}

fn dist_sq_to_segment(p: Point, a: Point, b: Point) -> f32 {
  let dx = b.x - a.x;
  let dy = b.y - a.y;
  let len_sq = dx * dx + dy * dy;
  if len_sq == 0.0 {
    let ex = p.x - a.x;
    let ey = p.y - a.y;
    return ex * ex + ey * ey;
  }
  let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq;
  let t = t.clamp(0.0, 1.0);
  let proj_x = a.x + t * dx;
  let proj_y = a.y + t * dy;
  let ex = p.x - proj_x;
  let ey = p.y - proj_y;
  ex * ex + ey * ey
}

impl Line {
  pub const DEFAULT_DRAW_STYLE: DrawStyle = DrawStyle::Stroke;

  fn endpoints(&self, box_w: f32, box_h: f32) -> (Point, Point) {
    (
      Point::new(self.x1.unwrap_or(0.0), self.y1.unwrap_or(0.0)),
      Point::new(self.x2.unwrap_or(box_w), self.y2.unwrap_or(box_h)),
    )
  }

  fn dashed(&self) -> bool {
    Dash::new(self.on_length, self.off_length, self.dash_offset).is_some()
  }

  // The pattern in local units for the geometry being dashed; a declared
  // `pathLength` (SVG) maps the author's units onto its walked length.
  pub(crate) fn dash(&self, points: &[f32], closed: bool) -> Option<Dash> {
    let dash = Dash::new(self.on_length, self.off_length, self.dash_offset)?;
    match self.path_length.filter(|declared| *declared > 0.0) {
      Some(declared) => dash.scaled(walked_length(pieces(points, closed)) / declared),
      None => Some(dash),
    }
  }

  // The geometry the build draws, as an AABB in local space: the points, or
  // the endpoints with their box defaults resolved against `fallback`. None
  // when nothing is drawn (fewer than two points).
  fn geometry(&self, fallback: Size) -> Option<Rect> {
    match &self.points {
      Some(points) => (points.len() >= 4).then(|| extent(points)).flatten(),
      None => {
        let (a, b) = self.endpoints(fallback.width, fallback.height);
        extent(&[a.x, a.y, b.x, b.y])
      }
    }
  }

  // Caps sit on open ends: an open polyline's two, the segment's, and every
  // dash's; joins need a vertex between two segments.
  fn stroke_outset(&self) -> f32 {
    let vertices = self.points.as_ref().map_or(2, |p| p.len() / 2);
    let capped = self.points.is_none() || !self.closed || self.dashed();
    let joined = self.points.is_some() && (vertices >= 3 || (self.closed && vertices >= 2));
    self.paint.stroke_outset(capped, joined)
  }

  // A box-relative gradient resolves against the points' extent, as a
  // path's does against its bounds.
  fn build_polyline(&self, points: &[f32], builder: &mut DisplayListBuilder) {
    let Some(bounds) = extent(points).filter(|_| points.len() >= 4) else { return };
    if self.paint.fills() {
      let mut paint = self.paint.to_paint_in(&bounds);
      paint.set_draw_style(DrawStyle::Fill);
      crate::rendertree::counters::note_draw();
      builder.draw_path(&self.fill_path.get(|| polyline_path(points, true)), &paint);
    }
    if self.paint.strokes() {
      let mut paint = self.paint.to_paint_in(&bounds);
      paint.set_draw_style(DrawStyle::Stroke);
      let path = match self.dash(points, self.closed) {
        Some(dash) => dashed_path(points, self.closed, dash),
        None => self.stroke_path.get(|| polyline_path(points, self.closed)),
      };
      crate::rendertree::counters::note_draw();
      builder.draw_path(&path, &paint);
    }
  }
}

impl Line {
  // The box a two-point line's box-relative gradient resolves against: the
  // endpoints' extent, as a polyline's is its points'. An axis-aligned
  // segment has a zero side there, which maps the unit square singularly and
  // drops the gradient, so a zero side is grown by half the stroke width on
  // each end (the stroke's reach across the segment); the other side keeps
  // the endpoints, so the gradient runs along the segment exactly as a
  // polyline's does.
  fn segment_box(&self, points: &[f32; 4]) -> Rect {
    let bounds = extent(points).expect("a segment has two endpoints");
    let half = self.paint.stroke_width / 2.0;
    let grow = |side: f32| if side > 0.0 { 0.0 } else { half };
    bounds.inflate(grow(bounds.size.width), grow(bounds.size.height))
  }
}

impl Buildable for Line {
  fn build<'a>(&'a self, ctx: &mut BuildContext<'a>, builder: &mut DisplayListBuilder) {
    let (dx, dy) = (self.x.unwrap_or(0.0), self.y.unwrap_or(0.0));
    let translated = dx != 0.0 || dy != 0.0;
    if translated {
      builder.save();
      builder.translate(dx, dy);
    }
    self.build_geometry(ctx.size, builder);
    if translated {
      builder.restore();
    }
  }
}

impl Line {
  // The geometry in its own (un-offset) space.
  fn build_geometry(&self, size: Size, builder: &mut DisplayListBuilder) {
    if let Some(points) = &self.points {
      self.build_polyline(points, builder);
      return;
    }
    let (from, to) = self.endpoints(size.width, size.height);
    // A segment is its stroke (draw_line strokes whatever the style): with
    // no stroke width there is nothing to draw (PaintState::strokes).
    if !self.paint.strokes() {
      return;
    }
    let points = [from.x, from.y, to.x, to.y];
    let mut paint = self.paint.to_paint_in(&self.segment_box(&points));
    match self.dash(&points, false) {
      // Through the same walker as a polyline (dashOffset, phase); stroked
      // regardless of the style, like draw_line.
      Some(dash) => {
        paint.set_draw_style(DrawStyle::Stroke);
        crate::rendertree::counters::note_draw();
        builder.draw_path(&dashed_path(&points, false, dash), &paint);
      }
      None => {
        crate::rendertree::counters::note_draw();
        builder.draw_line(from, to, &paint);
      }
    }
  }
}

// The painted box: the geometry's AABB plus the stroke outset. A line's
// stroke is centered on its geometry, so unlike a rect's (painted inside the
// box) it straddles the box; the bounds say where the pixels are, which is
// what culling, a detached capture and getBoundingBox want.
impl Bounded for Line {
  fn local_bounds(&self, fallback: Size) -> Rect {
    match self.geometry(fallback) {
      Some(geometry) => {
        let outset = self.stroke_outset();
        let origin = Point::new(geometry.origin.x + self.x.unwrap_or(0.0), geometry.origin.y + self.y.unwrap_or(0.0));
        Rect::new(origin, geometry.size).inflate(outset, outset)
      }
      None => Rect::zero(),
    }
  }
}

// The two-point form has no intrinsic size: a layout line is sized by the
// width/height layout props (endpoints are detached-only geometry and never
// reach taffy). A polyline measures its points' extent, the way a path
// measures its `d`.
impl Measurable for Line {
  fn measure(&self, ctx: &MeasureContext) -> Size {
    if let (Some(w), Some(h)) = (ctx.known.width, ctx.known.height) {
      return Size::new(w, h);
    }
    let intrinsic = self.points.as_deref().and_then(extent).map(|r| r.size).unwrap_or(Size::zero());
    Size::new(ctx.known.width.unwrap_or(intrinsic.width), ctx.known.height.unwrap_or(intrinsic.height))
  }
}

impl Line {
  pub fn set_x(&mut self, v: Option<f32>) -> Damage {
    self.x = v;
    Damage::Paint
  }
  pub fn set_y(&mut self, v: Option<f32>) -> Damage {
    self.y = v;
    Damage::Paint
  }
  pub fn set_x1(&mut self, v: Option<f32>) -> Damage {
    self.x1 = v;
    Damage::Paint
  }
  pub fn set_y1(&mut self, v: Option<f32>) -> Damage {
    self.y1 = v;
    Damage::Paint
  }
  pub fn set_x2(&mut self, v: Option<f32>) -> Damage {
    self.x2 = v;
    Damage::Paint
  }
  pub fn set_y2(&mut self, v: Option<f32>) -> Damage {
    self.y2 = v;
    Damage::Paint
  }
  // Layout, not Paint: the points size the laid-out form (see measure), the
  // same way `Path::set_d` does.
  pub fn set_points(&mut self, v: Option<Vec<f32>>) -> Damage {
    self.points = v;
    self.fill_path.clear();
    self.stroke_path.clear();
    Damage::Layout
  }
  pub fn set_closed(&mut self, v: bool) -> Damage {
    self.closed = v;
    self.stroke_path.clear();
    Damage::Paint
  }
  pub fn set_on_length(&mut self, v: Option<f32>) -> Damage {
    self.on_length = v;
    Damage::Paint
  }
  pub fn set_off_length(&mut self, v: Option<f32>) -> Damage {
    self.off_length = v;
    Damage::Paint
  }
  pub fn set_dash_offset(&mut self, v: Option<f32>) -> Damage {
    self.dash_offset = v;
    Damage::Paint
  }
  pub fn set_path_length(&mut self, v: Option<f32>) -> Damage {
    self.path_length = v;
    Damage::Paint
  }

  pub fn initial_style() -> taffy::Style {
    taffy::Style { display: taffy::Display::Block, ..base_style() }
  }

  pub fn with_layout(self) -> Element {
    Element::with_layout(ElementKind::Line(self), Self::initial_style())
  }

  pub fn no_layout(self) -> Element {
    Element::no_layout(ElementKind::Line(self))
  }
}

impl Line {
  /// How far from the stroke's middle a point takes the pointer: half the
  /// stroke width, at least `HIT_SLOP`. What `is_in_bounds` measures by.
  pub(crate) fn hit_reach(&self) -> f32 {
    (self.paint.stroke_width / 2.0).max(HIT_SLOP)
  }

  /// The bands the line's stroke is hit in, in its own frame (`frame`: the
  /// box it inherits), in order: each segment inflated by `hit_reach` to
  /// either side (the round ends the point test also takes are left out), a
  /// zero-length segment the square inscribed in its hit circle. Dashes and caps do
  /// not change them: the hit test takes the whole stroked segment, gaps
  /// included. Empty when nothing of the line takes a pointer by its stroke
  /// (no stroke paints, or a polyline of one point).
  pub(crate) fn stroke_bands(&self, frame: Size) -> Vec<[Point; 4]> {
    if !self.paint.strokes() {
      return Vec::new();
    }
    let reach = self.hit_reach();
    let offset = Vector::new(self.x.unwrap_or(0.0), self.y.unwrap_or(0.0));
    let band = |(a, b): (Point, Point)| {
      let (a, b) = (a + offset, b + offset);
      let along = b - a;
      let length = along.length();
      // Past the ends: nothing for a segment; for a point, the square
      // inscribed in the circle of `reach` it is hit in (half side
      // reach / sqrt 2), so every point of the band is in that circle.
      let (past, normal) = if length > 0.0 {
        let unit = along / length;
        (Vector::zero(), Vector::new(-unit.y, unit.x) * reach)
      } else {
        let half = reach * std::f32::consts::FRAC_1_SQRT_2;
        (Vector::new(half, 0.0), Vector::new(0.0, half))
      };
      [a - past - normal, b + past - normal, b + past + normal, a - past + normal]
    };
    match &self.points {
      Some(points) => segments(points, self.closed).map(band).collect(),
      None => vec![band(self.endpoints(frame.width, frame.height))],
    }
  }
}

impl Hittable for Line {
  fn is_in_bounds(&self, pt: Point, ctx: &HitContext) -> bool {
    // The geometry is offset-independent; undo the draw-time translate.
    let pt = Point::new(pt.x - self.x.unwrap_or(0.0), pt.y - self.y.unwrap_or(0.0));
    let half_sw = self.hit_reach();
    let max_sq = half_sw * half_sw;
    // The hit region follows what paints: a stroke without width is not
    // there to hit, and a segment is nothing but its stroke.
    match &self.points {
      Some(points) => {
        let on_stroke =
          self.paint.strokes() && segments(points, self.closed).any(|(a, b)| dist_sq_to_segment(pt, a, b) <= max_sq);
        on_stroke || (self.paint.fills() && winding(points, pt) != 0)
      }
      None => {
        let (from, to) = self.endpoints(ctx.size.width, ctx.size.height);
        self.paint.strokes() && dist_sq_to_segment(pt, from, to) <= max_sq
      }
    }
  }
}
