use crate::renderer::prelude::*;
use crate::renderer::{
  BlendMode, Color, ColorSource, DrawStyle, Matrix, Paint, Point, Rect, StrokeCap, StrokeJoin, TileMode,
};
use crate::rendertree::Damage;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, PartialEq)]
pub struct GradientStop {
  pub offset: f32,
  pub color: Color,
}

// Whether a gradient's coordinates are already in the drawing space (SVG resolves
// everything to absolute coordinates) or are box-relative 0..1 fractions resolved
// against the painted element's bounds at paint time (the factory API).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GradientUnits {
  Absolute,
  BoundingBox,
}

// A gradient color source described as plain data. The native ColorSource is
// built on demand in `to_paint*` (like Paint itself), so PaintState stays cheap
// to clone and compare. For Absolute units, `transform` maps the parametric
// coordinates into the drawing space; for BoundingBox units it is unused (the
// box transform is derived from the element bounds at paint time).
#[derive(Clone, Debug, PartialEq)]
pub enum Gradient {
  Linear {
    start: Point,
    end: Point,
    stops: Vec<GradientStop>,
    tile: TileMode,
    transform: Matrix,
    units: GradientUnits,
  },
  Radial {
    center: Point,
    radius: f32,
    stops: Vec<GradientStop>,
    tile: TileMode,
    transform: Matrix,
    units: GradientUnits,
    // For BoundingBox radials: true keeps a true circle (radius a fraction of the
    // shorter side); false lets the non-uniform box transform stretch it into an
    // ellipse. Ignored for Absolute units.
    circle: bool,
  },
}

impl Gradient {
  // Box-relative linear gradient (factory API): endpoints in 0..1 of the element
  // box, clamped at the ends like CSS.
  pub fn linear_box(start: Point, end: Point, stops: Vec<GradientStop>) -> Self {
    Gradient::Linear {
      start,
      end,
      stops,
      tile: TileMode::Clamp,
      transform: Matrix::identity(),
      units: GradientUnits::BoundingBox,
    }
  }

  // Box-relative radial gradient (factory API): center in 0..1, radius in 0..1.
  pub fn radial_box(center: Point, radius: f32, circle: bool, stops: Vec<GradientStop>) -> Self {
    Gradient::Radial {
      center,
      radius,
      stops,
      tile: TileMode::Clamp,
      transform: Matrix::identity(),
      units: GradientUnits::BoundingBox,
      circle,
    }
  }

  // Builds the native color source, resolving box-relative coordinates against
  // `bounds` (x, y, w, h) when given. Returns None for a box-relative gradient
  // with no bounds, so the caller falls back to the solid color.
  fn to_color_source(&self, bounds: Option<(f32, f32, f32, f32)>) -> Option<ColorSource> {
    match self {
      Gradient::Linear { start, end, stops, tile, transform, units } => {
        let (colors, offsets) = split_stops(stops);
        let xform = match units {
          GradientUnits::Absolute => *transform,
          GradientUnits::BoundingBox => box_matrix(bounds?),
        };
        Some(ColorSource::linear_gradient(*start, *end, &colors, &offsets, *tile, Some(&xform)))
      }
      Gradient::Radial { center, radius, stops, tile, transform, units, circle } => {
        let (colors, offsets) = split_stops(stops);
        match units {
          GradientUnits::Absolute => {
            Some(ColorSource::radial_gradient(*center, *radius, &colors, &offsets, *tile, Some(transform)))
          }
          GradientUnits::BoundingBox if *circle => {
            // True circle: resolve center and radius to pixels; no stretch.
            let (x, y, w, h) = bounds?;
            let c = Point::new(x + center.x * w, y + center.y * h);
            let r = radius * w.min(h);
            Some(ColorSource::radial_gradient(c, r, &colors, &offsets, *tile, None))
          }
          GradientUnits::BoundingBox => {
            // Ellipse: keep 0..1 coords and let the box transform stretch the circle.
            let xform = box_matrix(bounds?);
            Some(ColorSource::radial_gradient(*center, *radius, &colors, &offsets, *tile, Some(&xform)))
          }
        }
      }
    }
  }
}

// Maps the unit square (0..1) onto the box (x, y, w, h).
fn box_matrix((x, y, w, h): (f32, f32, f32, f32)) -> Matrix {
  Matrix::new_2d(w, 0.0, 0.0, h, x, y)
}

fn split_stops(stops: &[GradientStop]) -> (Vec<Color>, Vec<f32>) {
  (stops.iter().map(|s| s.color).collect(), stops.iter().map(|s| s.offset).collect())
}

// Average of the stop colors, used as the solid fallback for hit-testing and for
// when a box-relative gradient is painted without bounds.
fn average_stops(stops: &[GradientStop]) -> Color {
  if stops.is_empty() {
    return Color::new_srgba(0.5, 0.5, 0.5, 1.0);
  }
  let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
  for s in stops {
    r += s.color.red;
    g += s.color.green;
    b += s.color.blue;
    a += s.color.alpha;
  }
  let n = stops.len() as f32;
  Color::new_srgba(r / n, g / n, b / n, a / n)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintState {
  pub color: Color,
  // When set, painted as a gradient color source; `color` remains the solid
  // fallback (hit-testing, and any region the source does not cover).
  pub gradient: Option<Gradient>,
  pub draw_style: DrawStyle,
  pub blend_mode: BlendMode,
  pub stroke_width: f32,
  pub stroke_cap: StrokeCap,
  pub stroke_join: StrokeJoin,
  pub stroke_miter: f32,
}

// Stroke metric defaults, shared by Default and the null-reset paths in the
// setters below. The width is SVG's default (1 user unit): an unsized stroke
// is one logical pixel, never a renderer-defined hairline, and a width of 0
// draws no stroke at all (`painted_style`).
pub const DEFAULT_STROKE_WIDTH: f32 = 1.0;
pub const DEFAULT_STROKE_MITER: f32 = 4.0;

impl Default for PaintState {
  fn default() -> Self {
    Self {
      color: Color::new_srgba(0.5, 0.5, 0.5, 1.0),
      gradient: None,
      draw_style: DrawStyle::Fill,
      blend_mode: BlendMode::SourceOver,
      stroke_width: DEFAULT_STROKE_WIDTH,
      stroke_cap: StrokeCap::Butt,
      stroke_join: StrokeJoin::Miter,
      stroke_miter: DEFAULT_STROKE_MITER,
    }
  }
}

// Eq and a manual Hash over the float fields: the paint is part of the
// shaped-paragraph cache keys in rendertree/text, and floats hash by bits
// (see hash_f32).
impl Eq for PaintState {}

impl Hash for PaintState {
  fn hash<H: Hasher>(&self, state: &mut H) {
    hash_color(self.color, state);
    match &self.gradient {
      None => 0u8.hash(state),
      Some(Gradient::Linear { start, end, stops, tile, transform, units }) => {
        1u8.hash(state);
        hash_point(*start, state);
        hash_point(*end, state);
        hash_stops(stops, state);
        tile.hash(state);
        hash_matrix(transform, state);
        units.hash(state);
      }
      Some(Gradient::Radial { center, radius, stops, tile, transform, units, circle }) => {
        2u8.hash(state);
        hash_point(*center, state);
        hash_f32(*radius, state);
        hash_stops(stops, state);
        tile.hash(state);
        hash_matrix(transform, state);
        units.hash(state);
        circle.hash(state);
      }
    }
    self.draw_style.hash(state);
    self.blend_mode.hash(state);
    hash_f32(self.stroke_width, state);
    self.stroke_cap.hash(state);
    self.stroke_join.hash(state);
    hash_f32(self.stroke_miter, state);
  }
}

// f32 by bits for cache keys, with zero canonicalized so -0.0 and 0.0
// (equal under ==) hash alike.
pub(crate) fn hash_f32<H: Hasher>(v: f32, state: &mut H) {
  (if v == 0.0 { 0.0f32 } else { v }).to_bits().hash(state);
}

fn hash_color<H: Hasher>(c: Color, state: &mut H) {
  hash_f32(c.red, state);
  hash_f32(c.green, state);
  hash_f32(c.blue, state);
  hash_f32(c.alpha, state);
}

fn hash_point<H: Hasher>(p: Point, state: &mut H) {
  hash_f32(p.x, state);
  hash_f32(p.y, state);
}

fn hash_stops<H: Hasher>(stops: &[GradientStop], state: &mut H) {
  stops.len().hash(state);
  for s in stops {
    hash_f32(s.offset, state);
    hash_color(s.color, state);
  }
}

fn hash_matrix<H: Hasher>(m: &Matrix, state: &mut H) {
  for v in m.to_array() {
    hash_f32(v, state);
  }
}

impl PaintState {
  // The color or the gradient alone, every other field at its default: what
  // tells one run of a text from another. The rest of a text's paint (its
  // blend mode) is the paragraph's.
  pub fn source(&self) -> PaintState {
    PaintState { color: self.color, gradient: self.gradient.clone(), ..PaintState::default() }
  }

  // Whether `other` has the same source, whatever its other fields.
  pub fn same_source(&self, other: &PaintState) -> bool {
    self.color == other.color && self.gradient == other.gradient
  }

  // Whether every pixel the source paints is opaque, and whether none shows.
  pub fn is_opaque(&self) -> bool {
    self.alphas().all(|a| a >= 1.0)
  }
  pub fn is_transparent(&self) -> bool {
    self.alphas().all(|a| a <= 0.0)
  }

  // The source's alphas: the stops', else the color's.
  fn alphas(&self) -> impl Iterator<Item = f32> + '_ {
    let stops: &[GradientStop] = match &self.gradient {
      Some(Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. }) => stops,
      None => &[],
    };
    let solid = stops.is_empty().then_some(self.color.alpha);
    stops.iter().map(|s| s.color.alpha).chain(solid)
  }

  // For paints with no box-relative gradient (solids and SVG's absolute
  // gradients). A box-relative gradient reaching here has no bounds to resolve
  // against, so it is skipped and the solid fallback color shows.
  pub fn to_paint(&self) -> Paint {
    self.note();
    self.build_paint(None)
  }

  // For elements that fill a known box; resolves a box-relative gradient against
  // `bounds` in the element's own paint space.
  pub fn to_paint_in(&self, bounds: &Rect) -> Paint {
    self.note();
    self.build_paint(Some((bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height)))
  }

  // The paint-op counters' classification of this paint (see counters.rs):
  // every draw of a PaintState builds its Paint through the two entries
  // above; a texture and a text's layers and cuts note their own.
  fn note(&self) {
    crate::rendertree::counters::note_paint(self.gradient.is_some(), self.blend_mode != BlendMode::SourceOver);
  }

  // Whether the style fills the interior.
  pub fn fills(&self) -> bool {
    matches!(self.draw_style, DrawStyle::Fill | DrawStyle::StrokeAndFill)
  }

  // Whether the paint strokes: a stroking style with a positive width. A
  // zero (or negative) width strokes nothing, as CSS `border-width: 0` and
  // SVG `stroke-width: 0` draw nothing - it is not a hairline, which is what
  // Impeller (like Skia) makes of a zero-width stroke handed to it.
  pub fn strokes(&self) -> bool {
    matches!(self.draw_style, DrawStyle::Stroke | DrawStyle::StrokeAndFill) && self.stroke_width > 0.0
  }

  // The style to hand the renderer: the declared one with a zero-width
  // stroke dropped from it, or None when nothing would paint. Every kind's
  // build draws through this so a zero stroke width means "no stroke" in
  // one place.
  pub fn painted_style(&self) -> Option<DrawStyle> {
    match (self.fills(), self.strokes()) {
      (true, true) => Some(DrawStyle::StrokeAndFill),
      (true, false) => Some(DrawStyle::Fill),
      (false, true) => Some(DrawStyle::Stroke),
      (false, false) => None,
    }
  }

  // Whether the paint can put pixels on screen: a style that draws, with a
  // source that is not fully transparent (or a blend other than source-over,
  // which can change pixels whatever the source is). The display list elides
  // a fully transparent source-over draw as a no-op; a shape's shadow is
  // emitted whether or not its own paint passes this.
  pub fn paints_visibly(&self) -> bool {
    self.painted_style().is_some()
      && (self.gradient.is_some() || self.color.alpha > 0.0 || self.blend_mode != BlendMode::SourceOver)
  }

  // How far a stroke centered on its geometry (line, path) reaches past it:
  // half the width, and more where a square cap (* sqrt 2, its corner on a
  // diagonal) or a miter join (* stroke_miter, the tip's limit) pokes out.
  // `capped`: the geometry has open ends; `joined`: it has a vertex between
  // two segments. Zero for a plain fill.
  pub fn stroke_outset(&self, capped: bool, joined: bool) -> f32 {
    if !self.strokes() {
      return 0.0;
    }
    let cap = match self.stroke_cap {
      StrokeCap::Square if capped => std::f32::consts::SQRT_2,
      _ => 1.0,
    };
    let join = match self.stroke_join {
      StrokeJoin::Miter if joined => self.stroke_miter.max(1.0),
      _ => 1.0,
    };
    self.stroke_width / 2.0 * cap.max(join)
  }

  // Half of `stroke_width`, the width the stroke paints at, when the paint
  // strokes; 0 for a plain fill or a zero-width stroke. The width is the
  // caller's: a rect's stroke paints at its device-pixel floor
  // (`Rectangle::build`), an oval's at the declared width.
  // Rect and oval inset their geometry by this so a stroke paints inside its
  // bounds (CSS border semantics) instead of straddling them; see
  // `Rectangle::build`. Clamped to half the shorter side so a stroke wider
  // than the shape collapses onto the shape's center rather than inverting it.
  pub fn stroke_inset(&self, stroke_width: f32, w: f32, h: f32) -> f32 {
    if !self.strokes() {
      return 0.0;
    }
    let limit = (w / 2.0).min(h / 2.0).max(0.0);
    (stroke_width / 2.0).clamp(0.0, limit)
  }

  fn build_paint(&self, bounds: Option<(f32, f32, f32, f32)>) -> Paint {
    let mut paint = Paint::default();
    paint.set_color(self.color);
    if let Some(gradient) = &self.gradient {
      if let Some(source) = gradient.to_color_source(bounds) {
        paint.set_color_source(&source);
        // The paint's alpha fades a gradient whose stops carry their own:
        // `color` is their average, the stand-in for a gradient that has
        // no parameter.
        if paint.has_gradient() {
          paint.set_color(Color { alpha: 1.0, ..self.color });
        }
      }
    }
    paint.set_draw_style(self.draw_style);
    paint.set_blend_mode(self.blend_mode);
    paint.set_stroke_width(self.stroke_width);
    paint.set_stroke_cap(self.stroke_cap);
    paint.set_stroke_join(self.stroke_join);
    paint.set_stroke_miter(self.stroke_miter);
    paint
  }

  // Paint never affects layout, so all setters report false. Values arrive
  // already decoded (color unpacked, enums resolved) from the binding layer.

  // A solid color clears any gradient (the two are mutually exclusive fills);
  // None resets the whole fill to the default. Like the numeric setters, the
  // enum setters below take None as "back to the Default value".
  pub fn set_color(&mut self, color: Option<Color>) -> Damage {
    self.color = color.unwrap_or_else(|| Self::default().color);
    self.gradient = None;
    Damage::Paint
  }

  // Sets a gradient fill and derives a solid fallback from its stops (used for
  // hit-testing and when painted without resolvable bounds).
  pub fn set_gradient(&mut self, gradient: Gradient) -> Damage {
    self.color = match &gradient {
      Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. } => average_stops(stops),
    };
    self.gradient = Some(gradient);
    Damage::Paint
  }
  pub fn set_draw_style(&mut self, v: Option<DrawStyle>) -> Damage {
    self.draw_style = v.unwrap_or_else(|| Self::default().draw_style);
    Damage::Paint
  }
  pub fn set_blend_mode(&mut self, v: Option<BlendMode>) -> Damage {
    self.blend_mode = v.unwrap_or_else(|| Self::default().blend_mode);
    Damage::Paint
  }
  // None resets to the Default value on both stroke metrics.
  pub fn set_stroke_width(&mut self, v: Option<f32>) -> Damage {
    self.stroke_width = v.unwrap_or(DEFAULT_STROKE_WIDTH);
    Damage::Paint
  }
  pub fn set_stroke_cap(&mut self, v: Option<StrokeCap>) -> Damage {
    self.stroke_cap = v.unwrap_or_else(|| Self::default().stroke_cap);
    Damage::Paint
  }
  pub fn set_stroke_join(&mut self, v: Option<StrokeJoin>) -> Damage {
    self.stroke_join = v.unwrap_or_else(|| Self::default().stroke_join);
    Damage::Paint
  }
  pub fn set_stroke_miter(&mut self, v: Option<f32>) -> Damage {
    self.stroke_miter = v.unwrap_or(DEFAULT_STROKE_MITER);
    Damage::Paint
  }
}
