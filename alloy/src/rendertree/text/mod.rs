mod decoration;
pub mod glyphs;
pub(crate) mod gradient;
pub mod layout;
mod outline;
mod runs;
mod shape;
mod words;

pub use decoration::{Underline, UnderlineMetrics};
pub use glyphs::Fallback;
pub use outline::TextOutline;
pub use runs::{FontStyle, FontWeight, RunOverrides, RunStyle, Span, TextAlignment, TextRun, ATOM_CHAR};
pub use shape::{prepare_units, CaretColumns, GlyphColumns, PreparedColumns, PreparedRun, PreparedUnit};
pub use words::{CaretStop, ShapedWord, WordCache};

use crate::gpu::{GlyphQuad, GlyphRun};
use crate::renderer::prelude::*;
use crate::renderer::{keeps_destination, BlendMode, DisplayListBuilder, Point, Rect, Size, Texture};
use crate::rendertree::text::glyphs::{split_phase, weight_value, Face, FaceQuery, Hint, StyleKey, MAX_MASK_PPEM};
use crate::rendertree::text::layout::{PlacedRun, Wrap, BALANCE_MAX_LINES};
use crate::rendertree::tree::NodeMap;
use crate::rendertree::{
  base_style, grid, Bounded, BuildContext, Buildable, Damage, Element, ElementKind, Measurable, MeasureContext,
  PaintState, PlatformContext,
};
use crate::Context;
use outline::{straight, Drawn, DrawnGlyphs, Letters, RunRamp};
use shape::OwnedCache;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use taffy::{AvailableSpace, Display, Style};

// Shaping bound: at most this many widths cached per text node. A layout pass
// probes the intrinsic width (f32::MAX) plus the resolved width, and paint
// asks for the content width, so a handful covers a frame; oldest is evicted.
const MAX_CACHED_WIDTHS: usize = 4;

// Lines per block of a text's glyph record (TextRaster): the record is made,
// kept and drawn a block at a time. A screen shows two to four blocks, an
// append remakes at most one block more than it changed, and a text of up
// to this many lines is one block and draws as one run per paint. Cost
// only: what is drawn does not depend on it.
pub(crate) const GLYPH_BLOCK_LINES: usize = 16;

// How far (px) a piece may sit from the end of the piece before it and
// still draw with it as one paragraph: the breaker's pen is a running f32
// sum of advances, so adjacent pieces differ from it by rounding only.
const LINE_JOIN_EPSILON: f32 = 0.01;

// How far a layout's width may be from the width a point is resolved at and
// still be the layout the point is in (hit_layout).
const HIT_LAYOUT_SLACK: f32 = 0.5;

/// What happens to text cut off by `max_lines`.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TextOverflow {
  #[default]
  Clip,
  /// The string drawn at the end of the last line in the paragraph's default
  /// style, the last line trimmed until it fits.
  Ellipsis(String),
}

/// What happens to a wrap unit wider than its line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowWrap {
  /// Keep it whole and let it overflow (CSS's default).
  Normal,
  /// Split it at grapheme boundaries, only when it does not fit alone.
  #[default]
  Anywhere,
}

/// Where a detached text's `x` sits on its lines (SVG text-anchor). Anchored
/// text is point-placed rather than boxed: with no `w` it shapes at its
/// natural width (no wrap), its lines align to the anchor's side unless
/// textAlign says otherwise, and the extent is shifted so the anchor lands
/// on `x`. Owned path only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAnchor {
  Start,
  Middle,
  End,
}

impl TextAnchor {
  // The share of the extent that sits left of x.
  fn fraction(self) -> f32 {
    match self {
      TextAnchor::Start => 0.0,
      TextAnchor::Middle => 0.5,
      TextAnchor::End => 1.0,
    }
  }

  fn alignment(self) -> TextAlignment {
    match self {
      TextAnchor::Start => TextAlignment::Left,
      TextAnchor::Middle => TextAlignment::Center,
      TextAnchor::End => TextAlignment::Right,
    }
  }
}

// The engine text defaults, shared by Default and the null-reset paths in
// set_font_size / set_font_weight. Regular since 2026-10-08: the Medium
// default compensated Impeller's grayscale blending, which thinned light
// text on 1x displays; the glyph pass blends with DirectWrite's recipe now
// (okf/done/dpi-aware-default-font-weight.md).
pub const DEFAULT_FONT_SIZE: f32 = 20.0;
pub const DEFAULT_FONT_WEIGHT: FontWeight = FontWeight::Regular;
/// CSS font-stretch's normal: the width axis at 100 percent.
pub const DEFAULT_FONT_STRETCH: f32 = 100.0;

#[derive(Clone, Debug)]
pub struct Text {
  // Concatenation of every span's text; what search and snapshots read.
  pub computed_text: String,
  // The same text as styled runs, in order: each span leaf's text with the
  // overrides layered along its span ancestry. Resolved against this Text's
  // own fields at shape time, so a `<text>` prop change needs no resync.
  pub runs: Vec<TextRun>,
  // Per span under this text, the runs of its subtree: a contiguous range
  // of `runs`, since they are collected depth first. Written with `runs`
  // (RenderTree::sync_text); what a span's pointer region reads its runs
  // by, without a walk over every run of the text.
  pub(crate) span_runs: NodeMap<Range<usize>>,
  pub font_family: String,
  pub font_size: f32,
  pub font_style: FontStyle,
  pub font_weight: FontWeight,
  // The width axis percentage (CSS font-stretch), 100 normal.
  pub font_stretch: f32,
  // Extra advance after every character, px (CSS letter-spacing).
  pub letter_spacing: f32,
  // None takes the anchor's side, else left (see alignment()).
  pub text_alignment: Option<TextAlignment>,
  // Detached-only: point-places the text at x instead of boxing it.
  pub anchor: Option<TextAnchor>,
  // 0 = unlimited.
  pub max_lines: u32,
  pub text_overflow: TextOverflow,
  pub overflow_wrap: OverflowWrap,
  // First-line indent in pixels; negative hangs: the first line starts at 0
  // and every following line is indented by the magnitude. Owned path only.
  pub text_indent: f32,
  // Owned path only.
  pub text_wrap: Wrap,
  // The most lines a `Wrap::Balance` text balances at (layout::balanced);
  // None balances at any length.
  pub balance_max_lines: Option<u32>,
  pub line_height: f32,
  // Underline (CSS text-decoration: underline) in the run's paint. Offset
  // (baseline to the stroke's top) and thickness in pixels; None takes the
  // font's own metrics (see text::decoration). Paint-only, owned path only.
  pub underline: bool,
  pub underline_offset: Option<f32>,
  pub underline_thickness: Option<f32>,
  // Paint-time box overrides, mirroring Rectangle's x/y/w/h. x/y offset the
  // drawn paragraph. w overrides the shaping (wrap) width, which otherwise
  // falls back to the inherited layout size - detached text has no box of its
  // own, so give it a w for an unwrapped natural line. h cannot affect shaping
  // (paragraph height falls out of the text); it only feeds the reported
  // bounds. None of these affect layout.
  pub x: Option<f32>,
  pub y: Option<f32>,
  pub w: Option<f32>,
  pub h: Option<f32>,
  // The color or gradient every run without one of its own takes, and the
  // mode the whole text blends by (Drawn::draw); no stroke field draws.
  pub paint: PaintState,
  // The line around the letters, under all of them; a width of 0 is none.
  pub outline: Option<TextOutline>,
  // The run metrics per wrap-unit piece (measured once per key through the
  // shared word cache; the shaped words themselves live only in that
  // cache) plus the line layouts derived from them, keyed by width. Shaping
  // dominates measure/build cost and properties are written directly from
  // several places, so validity is checked by fingerprint (ParaKey) instead
  // of setter hooks. Interior-mutable: measure and build take &self.
  owned: RefCell<OwnedCache>,
  // What the last build drew (see TextRaster).
  raster: RefCell<Option<TextRaster>>,
  // The composite scale as the builds saw it (see ScaleSeen): a scale that
  // held over the rest looks is at rest (record_glyphs).
  scale_seen: Cell<Option<ScaleSeen>>,
  // The last build kept its raster under a scale that moved and asked for
  // a look at the next frame (record_glyphs); the walk registers it.
  scale_wait: Cell<bool>,
  // The raster scale the last build chose, whether or not its pass ran.
  chosen_scale: Cell<Option<f32>>,
  // Whether the layout the last build drew was balanced (`balanced`).
  balanced: Cell<Option<bool>>,
  // The glyph records made so far: the next one's id (TextRaster::make).
  makes: Cell<u64>,
}

impl Default for Text {
  fn default() -> Self {
    Self {
      computed_text: String::new(),
      runs: Vec::new(),
      span_runs: NodeMap::default(),
      font_family: "sans".to_string(),
      font_size: DEFAULT_FONT_SIZE,
      font_style: FontStyle::Normal,
      font_weight: DEFAULT_FONT_WEIGHT,
      font_stretch: DEFAULT_FONT_STRETCH,
      letter_spacing: 0.0,
      text_alignment: None,
      anchor: None,
      max_lines: 0,
      text_overflow: TextOverflow::default(),
      overflow_wrap: OverflowWrap::default(),
      text_indent: 0.0,
      text_wrap: Wrap::default(),
      balance_max_lines: Some(BALANCE_MAX_LINES),
      line_height: 0.0,
      underline: false,
      underline_offset: None,
      underline_thickness: None,
      x: None,
      y: None,
      w: None,
      h: None,
      paint: PaintState::default(),
      outline: None,
      owned: RefCell::new(OwnedCache::default()),
      raster: RefCell::new(None),
      scale_seen: Cell::new(None),
      scale_wait: Cell::new(false),
      chosen_scale: Cell::new(None),
      balanced: Cell::new(None),
      makes: Cell::new(0),
    }
  }
}

// Where a record's quads are laid out (Text::glyph_quads): the text's own
// box (what a gradient resolves against), the raster box's origin relative
// to the text origin, the raster scale, whether the cells are hinted, and
// the outline's width in logical px (0: no silhouettes).
#[derive(Clone, Copy)]
struct BlockQuads {
  content: Size,
  box_origin: Point,
  scale: f32,
  hinted: bool,
  outline: f32,
}

// Which of the blocks passed to Text::glyph_quads get which quads: the
// letters from block `letters` on, the silhouettes from block `outline` on.
#[derive(Clone, Copy)]
struct MakeFrom {
  letters: usize,
  outline: usize,
}

// The gradients resolved for a text so far, by the paint each is of (None:
// a solid paint, or a gradient with no parameter).
type RunRamps = Vec<(PaintState, Option<RunRamp>)>;

// One drawn run of a line: a line's adjacent pieces in one style whose
// positions are the sum of their advances, joined into one string (see
// `Text::line_runs`), and where it starts.
struct LineRun {
  text: String,
  style: usize,
  x: f32,
  y: f32,
}

/// One recorded paint run of a block of a text: the glyph run as the
/// frame draws it (its quads and their bounds), shared with every
/// recording that holds it, the run's color (straight alpha) and the
/// gradient it takes its color from, the paint the run was made with, and
/// the run styles (indices into `Text::runs`, as `run_styles()` indexes
/// them) whose line runs it holds: what a paint change is checked against
/// (`Text::paints_current`).
#[derive(Clone)]
struct RecordedRun {
  run: GlyphRun,
  color: [f32; 4],
  gradient: Option<RunRamp>,
  paint: PaintState,
  styles: Vec<usize>,
}

/// One block of a text's glyph record: the lines `first..` up to the next
/// multiple of `GLYPH_BLOCK_LINES`, as one run per paint in first-use order
/// within the block, under them the silhouettes of all its letters as one
/// run when the text has an outline (its color is the outline's, read at
/// the draw), and the union of the runs' bounds in the record's pixels
/// (None for a block with no ink), the one test a frame makes to draw it
/// or not.
#[derive(Clone)]
struct RecordedBlock {
  runs: Vec<RecordedRun>,
  outline: Option<GlyphRun>,
  bounds: Option<Rect>,
}

impl RecordedBlock {
  fn new(runs: Vec<RecordedRun>, outline: Option<GlyphRun>) -> Self {
    let bounds = runs.iter().map(|r| &r.run).chain(&outline).map(GlyphRun::bounds).reduce(|a, b| a.union(&b));
    RecordedBlock { runs, outline, bounds }
  }
}

/// What the last build of a `<text>` drew (okf/done/own-renderer.md,
/// stage 2): its glyph runs recorded straight into the frame as quads of
/// text atlas cells, laid out in the pixels of its painted box at a raster
/// density, in blocks of `GLYPH_BLOCK_LINES` lines. The pixels are the
/// frame's; this records at what density and with which hinting the cells
/// were chosen, which the scale policy reads (record_glyphs: a raster kept
/// under a moving scale draws the cells it was made with, stretched), and
/// the blocks themselves. Validated by fingerprint like the shaping cache
/// beside it: the shaping width, the scale, the rendering generation, the
/// text atlas generation and the box's origin, and for the lines, the
/// layout it was made from (`make`, which the layout keeps with the count
/// of its lines unchanged since, `OwnedLayout::made` and `kept`). The
/// quads change only when one of those does, so a build the record is
/// current for re-records them by reference, with no cell lookup, where a
/// rebuild of the frame would otherwise remake every glyph's quad; after a
/// content change the blocks before the first line broken again are kept
/// by reference and the rest are made. A paint change recolors the kept
/// runs (their quads by reference, a new color on the op); a gradient
/// change, or runs that shared a paint and no longer do, remakes them. The
/// record owns no texture, so it is the text's for its life (dropped with
/// the node, or with the paint caches on a context loss): an atlas move
/// then damages every text that ever recorded, and every recording that
/// holds one lets go of the texture it was made against.
#[derive(Clone)]
struct TextRaster {
  /// The box the quads are laid out in, relative to the text's origin
  /// (logical px).
  rect: Rect,
  scale: f32,
  width: f32,
  /// The platform's text rendering generation the cells were chosen under.
  rendering: u64,
  /// Whether the cells were hinted: a raster made for a scale the text
  /// rests at is, one made mid-motion at an in-between scale is not (see
  /// record_glyphs), and is re-made hinted once the scale rests. Never set
  /// on a display that does not hint.
  hinted: bool,
  /// The text atlas generation the placements were read at
  /// (`PlatformContext::text_atlas_generation`): a move re-reads them.
  atlas_generation: u64,
  /// The outline's width the silhouettes were made at, logical px (0:
  /// none). Another width makes them again and keeps the letters.
  outline: f32,
  /// This record's id among the text's (`Text::makes`): the layout it was
  /// made from holds it (`OwnedLayout::made`).
  make: u64,
  /// The blocks the last build recorded from.
  blocks: Vec<RecordedBlock>,
}

/// A text rasterized outside a tree walk (see `Text::rasterize`): the
/// texture and its size in texels, the box it covers relative to the text's
/// origin (logical px), and the placed ink's box.
pub struct TextImage {
  pub texture: Texture,
  pub tex_w: u32,
  pub tex_h: u32,
  pub rect: Rect,
  pub ink: Rect,
}

impl std::fmt::Debug for TextRaster {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "TextRaster({}x{} at {}, {} blocks)",
      self.rect.size.width,
      self.rect.size.height,
      self.scale,
      self.blocks.len()
    )
  }
}

// The ratio (either way) between the composite scale and the raster scale
// past which a layer re-rasterizes even while the scale is moving: the cap
// on how soft a stretched raster may get mid-animation (Chrome's pinch
// rule re-rasters at 2).
const LAYER_SCALE_MOTION_BOUND: f32 = 1.5;
// Two composite scales within this fraction of each other are the same
// scale: a frame's matrix composition noise, never a step of an animation.
const SCALE_HELD_EPSILON: f32 = 1e-5;
// Consecutive looks a composite scale must hold before it is at rest: 50 ms
// at 60 Hz, past the gap of a writer at half the refresh rate, so an
// animation driven at 30 Hz does not read as resting between its writes.
const SCALE_REST_LOOKS: u32 = 3;

/// A node's observation of its composite scale: the scale at its last
/// look, the frame of that look, and how many consecutive looks it has
/// held for (`scale_observed`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaleSeen {
  pub scale: f32,
  pub frame: u64,
  pub held: u32,
}

impl ScaleSeen {
  /// Whether the scale has held long enough to count as at rest.
  pub fn at_rest(&self) -> bool {
    self.held >= SCALE_REST_LOOKS
  }
}

/// The observation after a look at `now` in `frame`, given the previous
/// one: the hold grows by one when the look follows the previous frame
/// and the scale is the same, and starts over when the scale moved or the
/// node was not looked at last frame (unknown: wait a frame).
pub(crate) fn scale_observed(prev: Option<ScaleSeen>, now: f32, frame: u64) -> ScaleSeen {
  let held = match prev {
    Some(prev) if prev.frame + 1 == frame && scale_held(prev.scale, now) => prev.held + 1,
    _ => 0,
  };
  ScaleSeen { scale: now, frame, held }
}

/// What a raster made at one scale does under another (`raster_scale`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RasterScale {
  /// The scale is the raster's: the raster stays.
  Keep,
  /// The scale moved and has not held yet: the raster stays, stretched,
  /// and the node asks for a look at the next frame.
  Wait,
  /// The scale held at a new value, or ran past the motion bound: a new
  /// raster at the composite scale.
  Rerasterize,
}

/// The raster hysteresis rule (okf/done/text-layer-motion.md), shared by
/// the text layer, a recording boundary holding content made for one scale
/// (text layers, rect strokes floored to device pixels) and a snapshot
/// boundary (through `raster_density`): a raster made at `have` under a
/// composite scale of `now`, `at_rest` when `now` held over the rest
/// looks. The raster scale follows rest, as browsers treat a transform
/// animation: a zoom composites the existing raster stretched and
/// re-rasterizes once where it comes to rest, for exactly that scale; a
/// breathing scale never re-rasterizes; only a drift past the motion
/// bound re-rasterizes in flight.
pub(crate) fn raster_scale(have: f32, now: f32, at_rest: bool) -> RasterScale {
  if !(have > 0.0 && now > 0.0 && have.is_finite() && now.is_finite()) {
    return RasterScale::Keep;
  }
  if (now / have).max(have / now) > LAYER_SCALE_MOTION_BOUND {
    return RasterScale::Rerasterize;
  }
  if scale_held(have, now) {
    return RasterScale::Keep;
  }
  if at_rest {
    RasterScale::Rerasterize
  } else {
    RasterScale::Wait
  }
}

/// The density a raster is made or kept at, and whether the node waits for
/// rest: `have` the raster's scale (None before the first), `now` the
/// composite scale, `factor` where the running scale transitions on the
/// chain take it (`BuildContext::scale_target`, 1 with none), `at_rest`
/// whether `now` held over the rest looks. A known end rasters for that
/// end, up or down. Headed up, the raster is made for the end at once and
/// the motion minifies it, as Chrome rasters a known animation at its
/// larger end. Headed down, while `now` is within the motion bound of the
/// end, the raster is made at the end too and the motion magnifies it,
/// whether or not a raster exists: the one re-raster of a zoom then falls
/// at its start, where the motion hides it, and nothing is left to do when
/// the scale rests, so the text does not step there
/// (okf/done/pixel-snap-at-draw.md). Past the bound a downward zoom
/// keeps its raster and minifies it until it is within the bound. Past the
/// bound the raster is re-made for the larger of now and the end, unless
/// that is the raster's own scale (a raster already made for the end of a
/// zoom up that `now` is still far below): then the raster is kept, with
/// its exact scale, so a caller comparing scales exactly does not re-make
/// it for an end recomputed with float noise.
pub(crate) fn raster_density(have: Option<f32>, now: f32, factor: f32, at_rest: bool) -> (f32, bool) {
  let end = (factor != 1.0 && factor > 0.0 && factor.is_finite()).then_some(now * factor);
  let ahead = end.filter(|&end| end > now);
  let below = end.filter(|&end| end < now && now / end <= LAYER_SCALE_MOTION_BOUND);
  if let Some(end) = below {
    // A raster already at the end is the one to keep, its exact scale too.
    return (have.filter(|&have| scale_held(have, end)).unwrap_or(end), false);
  }
  let Some(have) = have else {
    return (ahead.unwrap_or(now), false);
  };
  let up = ahead.filter(|&end| end > have && !scale_held(have, end));
  match raster_scale(have, now, at_rest) {
    RasterScale::Rerasterize => {
      // A target that is the raster's own scale keeps it, its exact scale
      // too: an end recomputed every frame as `now * factor` is the same
      // end up to float noise.
      let target = ahead.map_or(now, |end| end.max(now));
      (if scale_held(have, target) { have } else { target }, false)
    }
    RasterScale::Keep => (up.unwrap_or(have), false),
    RasterScale::Wait => match up {
      Some(end) => (end, false),
      None => (have, true),
    },
  }
}

/// Whether two composite scales observed a frame apart are the same scale.
pub(crate) fn scale_held(a: f32, b: f32) -> bool {
  (a - b).abs() <= b.abs() * SCALE_HELD_EPSILON
}

// The composite scale a text is drawn under: the device pixels per logical
// pixel of the target the text is drawn into, from the walk's grid map (the
// display scale times the ancestors' scale; the display scale alone past a
// 3d transform, where the map is gone).
fn composite_scale(ctx: &BuildContext<'_>) -> f32 {
  grid::scale(&ctx.grid).unwrap_or_else(|| ctx.platform.display_scale())
}

// A run's color as its glyphs draw it, straight alpha. Under a gradient
// that resolved to `ramp` only the alpha counts (the program reads the
// color off the ramp), and the stops carry their own.
fn run_color(paint: &PaintState, ramp: Option<&RunRamp>) -> [f32; 4] {
  let [r, g, b, a] = straight(paint.color);
  [r, g, b, if ramp.is_some() { 1.0 } else { a }]
}

impl Buildable for Text {
  fn build<'a>(&'a self, ctx: &mut BuildContext<'a>, builder: &mut DisplayListBuilder) {
    // Lines wrap at and start from the content box - the box taffy measured
    // the text against, and the inset place_atoms already applies to inline
    // atoms (okf/done/padding-box-divergence.md). x/y are detached-only
    // geometry, where the content box is the whole frame at origin zero.
    let mut origin =
      Point::new(ctx.content.origin.x + self.x.unwrap_or(0.0), ctx.content.origin.y + self.y.unwrap_or(0.0));
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(ctx.platform, &mut owned);
    let width = self.shaping_width(&owned, ctx.content.size.width);
    origin.x += self.anchor_shift(width);
    let index = self.owned_layout(ctx.platform, &mut owned, width);
    let owned = &*owned;
    self.balanced.set(owned.layouts[index].balanced);
    let pieces = owned.pieces_for(index);
    let layout = &owned.layouts[index].layout;
    let glyphs = self.record_glyphs(ctx, origin, owned, index);
    // CSS decorating boxes: the text's underline is one line in its own
    // style under everything (atoms excepted); a span's underline is its
    // own line in the span's style. Both may cover a run.
    let spans_underlined = self.runs.iter().any(|r| r.overrides.underline == Some(true));
    let raster = self.raster.borrow();
    let mut drawn = Drawn {
      glyphs: glyphs.zip(raster.as_ref()).map(|((atlas, origin), raster)| DrawnGlyphs {
        atlas,
        blocks: &raster.blocks,
        origin,
        scale: raster.scale,
        cull: ctx.cull,
        policy: ctx.platform.coverage_policy(),
      }),
      underlines: &[],
    };
    // The text's own paint draws its underline and the ellipsis, whatever
    // paints its spans have.
    let own_paint = (self.underline || layout.ellipsis.is_some()).then_some(&self.paint);
    let run_paints = self.runs.iter().filter(|r| r.atom.is_none()).map(|r| self.paint_of(r));
    let letters = Letters::of(run_paints.chain(own_paint));
    let draw = |drawn: &Drawn<'_>, builder: &mut DisplayListBuilder| {
      drawn.draw(builder, self.drawn_outline(), letters, self.paint.blend_mode)
    };
    if !self.underline && !spans_underlined {
      draw(&drawn, builder);
      return;
    }
    let mut underlines = Vec::new();
    let fonts = ctx.platform.glyphs();
    let underline_metrics = |style: &RunStyle| {
      fonts
        .resolve(&style.font_family, &FaceQuery::of(style))
        .and_then(|id| fonts.face(id))
        .map_or(UnderlineMetrics::DEFAULT, Face::underline)
    };
    let ink_of = |placed: &PlacedRun| pieces.runs[placed.run].metrics.ink_width;
    let own_style = self.run_style();
    let own = self.underline.then(|| {
      Underline::resolve(
        underline_metrics(&own_style),
        own_style.font_size,
        self.underline_offset,
        self.underline_thickness,
      )
    });
    // Each span's underline in its own style, by run index (None: not
    // underlined), resolved once per build: the per-run styles are built
    // only when a span underline needs them, so a build whose glyph record
    // is current makes nothing else per run.
    let styles = if spans_underlined { self.run_styles() } else { Vec::new() };
    let spans: Vec<Option<Underline>> = (0..styles.len())
      .map(|i| {
        let overrides = &self.runs[i].overrides;
        (overrides.underline == Some(true)).then(|| {
          Underline::resolve(
            underline_metrics(&styles[i]),
            styles[i].font_size,
            overrides.underline_offset.or(self.underline_offset),
            overrides.underline_thickness.or(self.underline_thickness),
          )
        })
      })
      .collect();
    // The lines whose underlines can meet what the walk can see, whatever
    // glyph blocks it drew: an underline reaches below its line's ink.
    let outline = self.drawn_outline().map_or(0.0, |o| o.width);
    let lines = decoration::lines_in_view(layout, origin, ctx.cull, outline, own.iter().chain(spans.iter().flatten()));
    if let Some(underline) = own {
      decoration::push_underlines(
        &mut underlines,
        origin,
        layout,
        lines.clone(),
        |placed| (!pieces.pieces[placed.run].atom).then_some((underline, &own_style.paint)),
        ink_of,
      );
    }
    if spans_underlined {
      let underline_of = |placed: &PlacedRun| {
        let shaped = &pieces.pieces[placed.run];
        if shaped.atom {
          return None;
        }
        spans[shaped.style].map(|underline| (underline, &styles[shaped.style].paint))
      };
      decoration::push_underlines(&mut underlines, origin, layout, lines, underline_of, ink_of);
    }
    drawn.underlines = &underlines;
    draw(&drawn, builder);
  }
}

impl Measurable for Text {
  fn measure(&self, ctx: &MeasureContext) -> Size {
    crate::rendertree::counters::note_measure_call();
    if let (Some(w), Some(h)) = (ctx.known.width, ctx.known.height) {
      return Size::new(w, h);
    }
    self.measure_owned(ctx)
  }
}

impl Bounded for Text {
  // A box-level answer on purpose: `fallback` is taken raw, with no content
  // inset. The bounding-box path (tree::compute_corners) passes the layout box
  // and wants the element's box for laid-out text; a detached text, which has
  // no box, answers with detached_bounds instead. Line-level ink (content
  // origin, wrap width) is painted_extent's job
  // (okf/done/padding-box-divergence.md).
  fn local_bounds(&self, fallback: Size) -> Rect {
    Rect::new(
      Point::new(self.x.unwrap_or(0.0) + self.w.map_or(0.0, |w| self.anchor_shift(w)), self.y.unwrap_or(0.0)),
      Size::new(self.w.unwrap_or(fallback.width), self.h.unwrap_or(fallback.height)),
    )
  }
}

impl Text {
  // The drawn runs of the lines `lines` of the layout at `index`: a line's
  // adjacent pieces in one style whose positions are the sum of their
  // advances draw as ONE run of their joined text: the breaker placed them
  // exactly where the shaper puts them in one string, so the joined draw
  // lands the glyphs where the per-piece draws would, and the line costs
  // one cache lookup and one draw instead of one per word. Where placement
  // is not the sum of advances the pieces stay apart: a justified line (its
  // gaps are spread), a style change, an atom, and a piece of a unit
  // re-split at graphemes (overflowWrap: `ShapedRun::split`), a letter the
  // shaper would kern and ligate back together with its neighbours. What
  // joins is a fact of the pieces, so a line draws the same runs whatever
  // the other lines of its layout hold. Hit testing and carets keep reading the
  // per-piece metrics, and this is as LTR-only as the breaker: bidi becomes
  // an input to both. The ellipsis, when the layout placed one, comes last,
  // with the last line.
  fn line_runs(&self, owned: &OwnedCache, index: usize, lines: Range<usize>) -> Vec<LineRun> {
    let pieces = owned.pieces_for(index);
    let layout = &owned.layouts[index].layout;
    let last = lines.end == layout.lines.len();
    let mut out = Vec::new();
    for line in &layout.lines[lines] {
      // The run being joined: its text, style, origin, where its ink ends
      // (where the next piece must start to join it), and whether it is a
      // split piece, which takes nothing after it.
      let mut pending: Option<(String, usize, f32, f32, f32, bool)> = None;
      for placed in &layout.runs[line.first..line.end] {
        let shaped = &pieces.pieces[placed.run];
        let advance = pieces.runs[placed.run].metrics.advance;
        if let Some((text, style, _, y, end, split)) = &mut pending {
          let adjacent = (*end - placed.x).abs() <= LINE_JOIN_EPSILON && (*y - placed.y).abs() <= LINE_JOIN_EPSILON;
          if !*split && !shaped.split && !shaped.atom && *style == shaped.style && adjacent {
            text.push_str(&shaped.text);
            *end = placed.x + advance;
            continue;
          }
          let (text, style, x, y, _, _) = pending.take().expect("checked above");
          out.push(LineRun { text, style, x, y });
        }
        if !shaped.atom {
          let end = placed.x + advance;
          pending = Some((shaped.text.clone(), shaped.style, placed.x, placed.y, end, shaped.split));
        }
      }
      if let Some((text, style, x, y, _, _)) = pending {
        out.push(LineRun { text, style, x, y });
      }
    }
    if let (true, Some((x, y)), Some((ellipsis, _))) = (last, layout.ellipsis, owned.ellipsis.as_ref()) {
      out.push(LineRun { text: ellipsis.text.clone(), style: ellipsis.style, x, y });
    }
    out
  }

  // The line runs of every block of the layout at `index` from block
  // `from` on (see GLYPH_BLOCK_LINES).
  fn block_line_runs(&self, owned: &OwnedCache, index: usize, from: usize) -> Vec<Vec<LineRun>> {
    let lines = owned.layouts[index].layout.lines.len();
    (from * GLYPH_BLOCK_LINES..lines)
      .step_by(GLYPH_BLOCK_LINES)
      .map(|first| self.line_runs(owned, index, first..(first + GLYPH_BLOCK_LINES).min(lines)))
      .collect()
  }

  // Draw the text straight into the frame: the runs' glyphs as quads from
  // the text atlas, laid out in the pixels of the text's painted box at the
  // raster scale and recorded per block of lines, one glyph run per paint,
  // under the box's origin and density. The raster scale follows the
  // composite scale at rest and holds while it moves (`raster_density`): a
  // text under a scale animation draws its cells for the kept scale
  // stretched until the scale has held, then re-makes them once, or makes
  // them for a known end (a transition's) at once and has nothing left to
  // do at rest; a text that decides to wait asks for a look at the next
  // frame (`scale_wait`, which the walk registers with the tree). What the
  // build drew is kept (see TextRaster): after a content change the blocks
  // before the first line broken again are kept and the rest are made. A
  // frame draws the blocks whose bounds meet the walk's cull rect, every
  // block where the walk has none (inside a recording or a snapshot, which
  // hold the whole subtree: the raster thread's walk then rejects a block
  // outside the clip by its runs' bounds). A count of the records remade
  // (`counters::note_text_raster_made`: a paint change recolors and is not
  // one) and of the glyphs placed (`note_glyphs_placed`) is kept. A block
  // is drawn by its glyphs' ink alone: the text's decorations choose their
  // lines themselves (decoration::lines_in_view).
  fn record_glyphs(
    &self,
    ctx: &mut BuildContext<'_>,
    origin: Point,
    owned: &OwnedCache,
    index: usize,
  ) -> Option<(Texture, Point)> {
    let composite = composite_scale(ctx);
    // At rest when the scale held over the rest looks, or when an enclosing
    // recording decided so for its record walk.
    let last_look = self.scale_seen.get();
    let seen = scale_observed(last_look, composite, ctx.frame);
    self.scale_seen.set(Some(seen));
    let at_rest = seen.at_rest() || ctx.scale_at_rest;
    // Steady when nothing says the scale moves: it is the scale of the last
    // look, however long ago that was (or this is the first), and no
    // transition on the chain is taking it elsewhere. Rest is proven by
    // consecutive looks, which an app at rest never makes; steady is what a
    // text has to go on without them.
    let steady = ctx.scale_target == 1.0 && last_look.is_none_or(|last| scale_held(last.scale, composite));
    let mut raster = self.raster.borrow_mut();
    let (scale, wait) = raster_density(raster.as_ref().map(|l| l.scale), composite, ctx.scale_target, at_rest);
    // Inside a snapshot raster the snapshot owns the look at rest: the text
    // waits for nothing and asks for no frame of its own.
    let wait = wait && !ctx.in_snapshot_raster;
    self.scale_wait.set(wait);
    self.chosen_scale.set(Some(scale));
    if wait {
      ctx.platform.request_frame();
    }
    // Hinted when made for a scale the text rests at, as far as it can
    // tell: at rest, steady (a text drawn into an app at rest, under a
    // design-size fit or any scale that is not the display's; a text whose
    // content changed there), at the display scale, or at a running
    // transition's end, which it rests at next. A raster made mid-motion
    // at an in-between scale is unhinted, so its x-height does not pop
    // between rows as the size moves; a kept raster keeps its hinting while
    // the scale moves and is re-made hinted once it rests. Where the
    // display does not hint at all there is nothing to tell apart, and
    // nothing to re-make.
    let hints = ctx.platform.text_hint() != Hint::Off;
    let display_scale = ctx.platform.display_scale();
    let at_end = ctx.scale_target != 1.0 && scale_held(scale, composite * ctx.scale_target);
    let hinted = hints && (at_rest || steady || scale == display_scale || at_end);
    // The box without the outline: it places the quads and cuts nothing off
    // (they reach past it), and a new outline width then leaves the
    // letters' quads where they are.
    let (rect, _, _) = Self::raster_box(owned, index, scale, 0.0)?;
    let outline = self.drawn_outline().map_or(0.0, |o| o.width);
    ctx.scale_bound += 1;
    let entry = &owned.layouts[index];
    let width = entry.width;
    let lines = entry.layout.lines.len();
    let blocks = lines.div_ceil(GLYPH_BLOCK_LINES);
    let content = Size::new(width, entry.layout.height);
    let rendering = ctx.platform.text_rendering_generation();
    let atlas_generation = ctx.platform.text_atlas_generation();
    // The blocks the record keeps: every one while the layout it was made
    // from is unchanged, the ones that end at or before its first line
    // broken again since (`OwnedLayout::kept`), none when anything else it
    // was made for changed. The kept runs' paints are brought up to the
    // text's own on the way (paints_current): a recolor keeps them.
    let keep = raster.as_mut().map_or(0, |l| {
      let made_for = l.rendering == rendering
        && l.width == width
        && l.scale == scale
        && (l.hinted == hinted || !at_rest)
        && l.atlas_generation == atlas_generation
        && l.rect.origin == rect.origin
        && l.make == entry.made.get();
      if !made_for {
        return 0;
      }
      let kept = entry.kept.get();
      let keep = if kept >= lines { blocks } else { kept / GLYPH_BLOCK_LINES }.min(l.blocks.len());
      if self.paints_current(&mut l.blocks[..keep]) {
        keep
      } else {
        0
      }
    });
    // A raster still current draws the cells it was made with: a kept
    // raster keeps its hinting while the scale moves.
    let hinted = match raster.as_ref() {
      Some(l) if keep > 0 => l.hinted,
      _ => hinted,
    };
    // A current record re-records its runs as they are: no cell lookup,
    // no ensure, no flush. Its cells' frame stamps, which the atlas's
    // eviction reads, then go untouched and age. At the cap a build's cell
    // evicts the least recently stamped cells its frame has not used, only
    // as many as it needs, and a current record's cells may be among them
    // (as may those of a text later in this frame's paint order). An
    // eviction is a move, which refreshes every text: the next frame each
    // text's ensure stamps the cells it finds and re-makes the few that
    // went. While the live texts' cells fit the cap that settles within two
    // frames; when they exceed it (an overflow), the texts take turns in
    // the atlas and re-make a share of their cells every frame.
    // The silhouettes of the kept blocks stay while the outline's width does.
    let keep_outline = if raster.as_ref().is_some_and(|l| l.outline == outline) { keep } else { 0 };
    let current = raster.as_ref().is_some_and(|l| keep_outline == blocks && l.blocks.len() == blocks);
    let (made, atlas_id) = if current {
      (None, ctx.platform.text_atlas_texture_id())
    } else {
      // The run styles and line runs are built only for the blocks made: a
      // kept block records its runs without them.
      let styles = self.run_styles();
      let mut gradients = Vec::new();
      let make = |letters: usize, outlined: usize, gradients: &mut RunRamps| {
        // The silhouettes are never kept past the letters.
        let block_runs = self.block_line_runs(owned, index, outlined);
        let from = MakeFrom { letters: letters - outlined, outline: 0 };
        let quads = BlockQuads { content, box_origin: rect.origin, scale, hinted, outline };
        self.glyph_quads(ctx.platform, ctx.alloy, &styles, &block_runs, &quads, from, gradients)
      };
      let mut keep_outline = keep_outline;
      let (mut new_blocks, mut atlas_id, mut placed) = make(keep, keep_outline, &mut gradients);
      // The generation read after the call: its ensure may have grown or
      // repacked the atlas, and these placements are into the texture
      // after that move. A move during the make leaves the kept blocks'
      // placements in the old texture: every block is made, in this call.
      let after = ctx.platform.text_atlas_generation();
      let mut keep = keep;
      if keep > 0 && after != atlas_generation {
        (keep, keep_outline) = (0, 0);
        gradients.clear();
        (new_blocks, atlas_id, placed) = make(0, 0, &mut gradients);
      }
      let atlas_generation = ctx.platform.text_atlas_generation();
      (Some((keep, keep_outline, new_blocks, gradients, placed, atlas_generation)), atlas_id)
    };
    // The atlas handle read from the registry every build: a growth or a
    // repack replaced the registry entry with a new texture, which the
    // placements are into. None when the GPU refused the atlas (logged
    // there): nothing to draw this frame, and nothing recorded.
    let atlas = atlas_id.and_then(|id| ctx.alloy.textures.get(id)).and_then(|e| e.handle.clone())?;
    if let Some((keep, keep_outline, mut new_blocks, gradients, placed, atlas_generation)) = made {
      crate::rendertree::counters::note_text_raster_made();
      crate::rendertree::counters::note_glyphs_placed(placed);
      let mut kept: Vec<RecordedBlock> = raster.take().map(|l| l.blocks).unwrap_or_default();
      kept.truncate(keep);
      // A kept block's gradient runs take the text's gradient as resolved
      // for its box now (the box grew with the lines); their quads do not
      // depend on it.
      let mut gradients = gradients;
      for run in kept.iter_mut().flat_map(|b| b.runs.iter_mut()).filter(|r| r.gradient.is_some()) {
        let shared = match gradients.iter().find(|(p, _)| *p == run.paint) {
          Some((_, g)) => g.clone(),
          None => {
            let g = run.paint.gradient.as_ref().and_then(|g| gradient::layer_gradient(g, content, rect.origin, scale));
            let g = g.map(RunRamp::new);
            gradients.push((run.paint.clone(), g.clone()));
            g
          }
        };
        run.color = run_color(&run.paint, shared.as_ref());
        run.gradient = shared;
      }
      // The blocks that keep their letters and take new silhouettes.
      let outlines = new_blocks.drain(..keep - keep_outline).map(|b| b.outline);
      for (block, outline) in kept[keep_outline..].iter_mut().zip(outlines) {
        *block = RecordedBlock::new(std::mem::take(&mut block.runs), outline);
      }
      kept.extend(new_blocks);
      let make = self.makes.get() + 1;
      self.makes.set(make);
      entry.made.set(make);
      entry.kept.set(lines);
      *raster =
        Some(TextRaster { rect, scale, width, rendering, hinted, atlas_generation, outline, make, blocks: kept });
    }
    let raster = raster.as_ref().expect("built above");
    // An unhinted raster on a display that hints was made while the scale
    // moved (a step of an animation, or one direct write far enough to
    // re-make it at once). It is re-made hinted when the scale rests, and
    // rest takes consecutive looks: ask for them, so a scale that stopped
    // on this very frame is not left unhinted until something else draws.
    // Inside a snapshot raster the text is counted instead, as content for
    // rest to re-make (BuildContext::rest_pending): the snapshot makes the
    // looks and re-renders, hinted, once it is at rest.
    if hints && !raster.hinted {
      if ctx.in_snapshot_raster {
        ctx.rest_pending += 1;
      } else if !at_rest {
        self.scale_wait.set(true);
        ctx.platform.request_frame();
      }
    }
    // The glyph quads snap to pixel rows and subpixel phases inside the
    // box's pixels, so the box is a painted box like any other: its origin
    // (the text origin plus the slack, fractional) lands on a whole device
    // pixel, and the text moves by under a pixel with it. This is the
    // text's one rounding, against the grid of the frame the builder is in
    // (the walk gives a text no box offset); none where the grid does not
    // round (a rotation, a running track, pixelSnap={false}). A quad's
    // pixel is 1/scale logical pixels: at rest, where the scale is the
    // grid's, one device pixel at a whole device position, so a glyph
    // samples its cell's texels one to one; under a moving scale the quads
    // stretch with it.
    let mut origin = origin + raster.rect.origin.to_vector();
    if let Some(shift) = grid::shift(&ctx.grid, origin) {
      origin += shift;
    }
    Some((atlas, origin))
  }

  // The paint a run takes its color from: its span's, else the text's.
  fn paint_of<'a>(&'a self, run: &'a TextRun) -> &'a PaintState {
    run.overrides.paint.as_ref().unwrap_or(&self.paint)
  }

  // The outline when it draws: one with a width.
  fn drawn_outline(&self) -> Option<TextOutline> {
    self.outline.filter(|o| o.width > 0.0)
  }

  // Bring the kept blocks' runs' paints up to the text's current ones, for
  // a record that is otherwise current; false when the record must be
  // remade. A run's styles are read as `RunOverrides::resolve` reads them
  // (the span's paint, else the text's). All of them still the run's
  // paint: nothing to do. All of them on one new paint with the run's
  // gradient: a recolor, the run takes the new color and keeps its quads.
  // Otherwise (a gradient changed, which the quads' ramp was resolved from,
  // or styles that shared a paint no longer do) the record is remade. The
  // indices are into the runs the record was made from: a run added or
  // removed before a kept block restarts the layout before it, so a kept
  // run's styles are of the current runs; the bound check only keeps a
  // stale index from panicking.
  fn paints_current(&self, blocks: &mut [RecordedBlock]) -> bool {
    for run in blocks.iter_mut().flat_map(|b| b.runs.iter_mut()) {
      let mut current: Option<&PaintState> = None;
      for &i in &run.styles {
        let Some(text_run) = self.runs.get(i) else { return false };
        let paint = self.paint_of(text_run);
        match current {
          None => current = Some(paint),
          Some(other) if other.same_source(paint) => {}
          Some(_) => return false,
        }
      }
      let Some(paint) = current else { return false };
      if run.paint.same_source(paint) {
        continue;
      }
      if paint.gradient != run.paint.gradient {
        return false;
      }
      run.color = run_color(paint, run.gradient.as_ref());
      run.paint = paint.source();
    }
    true
  }

  /// This text drawn on its own, outside a tree walk (the stats HUD): laid
  /// out at `width`, rasterized at `scale` device pixels per logical pixel,
  /// re-rendered into `previous`'s texture while the texel size matches.
  /// None when nothing could be drawn (no fonts, no atlas texture, a
  /// rasterization failure, which is logged).
  pub fn rasterize(
    &self,
    platform: &PlatformContext,
    alloy: &Context,
    width: f32,
    scale: f32,
    previous: Option<&TextImage>,
  ) -> Option<TextImage> {
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(platform, &mut owned);
    let index = self.owned_layout(platform, &mut owned, width);
    let owned = &*owned;
    let outline = self.drawn_outline().map_or(0.0, |o| o.width);
    let (rect, tex_w, tex_h) = Self::raster_box(owned, index, scale, outline)?;
    let content = Size::new(width, owned.layouts[index].layout.height);
    let styles = self.run_styles();
    let block_runs = self.block_line_runs(owned, index, 0);
    let into = previous.filter(|p| p.tex_w == tex_w && p.tex_h == tex_h).map(|p| &p.texture);
    let hinted = scale == platform.display_scale();
    let quads = BlockQuads { content, box_origin: rect.origin, scale, hinted, outline };
    let texture = match self.rasterize_runs(platform, alloy, &styles, &block_runs, &quads, tex_w, tex_h, into) {
      Ok(drawn) => drawn?,
      Err(e) => {
        log::warn!("[text] rasterization failed: {e}");
        return None;
      }
    };
    Some(TextImage { texture, tex_w, tex_h, rect, ink: Self::ink_box(owned, index) })
  }

  // The box the glyph quads of the layout at `index` are laid out in,
  // relative to the text origin (logical px): the lines plus a line height
  // of slack on every side, since ink overhangs its line box (italics,
  // descenders), as painted_extent reckons, and the outline's width past
  // that; and its size in texels at `scale`. None when there is nothing to
  // draw into.
  fn raster_box(owned: &OwnedCache, index: usize, scale: f32, outline: f32) -> Option<(Rect, u32, u32)> {
    let layout = &owned.layouts[index].layout;
    let width = owned.layouts[index].width;
    let slack = layout.tallest + outline;
    let rect = Rect::new(
      Point::new(-slack, -slack),
      Size::new(width.max(layout.width) + 2.0 * slack, layout.height + 2.0 * slack),
    );
    let tex_w = (rect.size.width * scale).ceil() as u32;
    let tex_h = (rect.size.height * scale).ceil() as u32;
    if tex_w == 0 || tex_h == 0 || !scale.is_finite() {
      return None;
    }
    Some((rect, tex_w, tex_h))
  }

  // Rasterize the blocks' line runs into a texture of `tex_w` x `tex_h`
  // texels covering the box `quads` names (or `into` an earlier one of
  // that size). The runs are recorded as `draw_glyphs` ops, as a tree walk
  // records them, into a list whose space is the texture's texels (the
  // quads are laid out in them already), and the list is rasterized like a
  // snapshot's, single-sample: a glyph's coverage is its atlas texels.
  // Ok(None) when there is no atlas texture (the GPU refused it, logged
  // there), Err when the rasterization failed.
  #[allow(clippy::too_many_arguments)]
  fn rasterize_runs(
    &self,
    platform: &PlatformContext,
    alloy: &Context,
    styles: &[RunStyle],
    block_runs: &[Vec<LineRun>],
    quads: &BlockQuads,
    tex_w: u32,
    tex_h: u32,
    into: Option<&Texture>,
  ) -> Result<Option<Texture>, String> {
    let from = MakeFrom { letters: 0, outline: 0 };
    let (blocks, atlas_id, _) = self.glyph_quads(platform, alloy, styles, block_runs, quads, from, &mut Vec::new());
    // The atlas handle the tree walk draws from (see record_glyphs).
    let Some(atlas) = atlas_id.and_then(|id| alloy.textures.get(id)).and_then(|e| e.handle.clone()) else {
      return Ok(None);
    };
    let glyphs = DrawnGlyphs {
      atlas,
      blocks: &blocks,
      origin: Point::zero(),
      scale: 1.0,
      cull: None,
      policy: platform.coverage_policy(),
    };
    let mut builder = DisplayListBuilder::new(None);
    // There is nothing beneath the text in its own image to blend with.
    Drawn { glyphs: Some(glyphs), underlines: &[] }.draw(
      &mut builder,
      self.drawn_outline(),
      Letters::of(styles.iter().map(|s| &s.paint)),
      BlendMode::SourceOver,
    );
    let dl = builder.build().ok_or_else(|| "the text's list did not build".to_string())?;
    match into {
      Some(texture) => {
        alloy.render_display_list_into_texture(&dl, texture, tex_w, tex_h, false)?;
        Ok(Some(texture.clone()))
      }
      None => Ok(Some(alloy.render_display_list_to_texture(&dl, tex_w, tex_h, false)?)),
    }
  }

  // The placed ink of the layout at `index`, in the text's frame: from the
  // leftmost run's start to the rightmost run's ink end (floats count), the
  // lines' full height. Alignment moves lines within the wrap width, so
  // this is where the ink landed, not the extent.
  fn ink_box(owned: &OwnedCache, index: usize) -> Rect {
    let layout = &owned.layouts[index].layout;
    let runs = &owned.pieces_for(index).runs;
    let (left, right) = layout
      .runs
      .iter()
      .chain(&layout.floats)
      .fold((f32::MAX, f32::MIN), |(l, r), p| (l.min(p.x), r.max(p.x + runs[p.run].metrics.ink_width)));
    let (left, width) = if left <= right { (left, right - left) } else { (0.0, 0.0) };
    Rect::new(Point::new(left, 0.0), Size::new(width, layout.height))
  }

  // The blocks' line runs' glyphs as quads in the box's pixels (the box at
  // `quads.box_origin` relative to the text origin, scaled by
  // `quads.scale`), their cells ensured in the text atlas, grouped per
  // block by paint into the runs a recording draws: the line runs whose
  // styles have equal paints together, in first-use order within the
  // block, each group's color its paint's and its gradient, if any,
  // resolved once per text and paint against `quads.content` (the text's
  // own box) into `gradients` and shared by every block. Spans of different
  // colors record one `draw_glyphs` each; the raster side batches their
  // instances all the same, since a glyph batch keys on the atlas, the
  // policy and the gradient, not the color. Groups draw in text order
  // (first use) within a block and blocks in line order, so where ink of
  // two paints overlaps it composes in that order. Returns the blocks, the
  // atlas texture (None when the GPU refused it) and the glyphs placed.
  // Each run is shaped through the word cache; a glyph's pen x splits into
  // the pixel its cell snaps to and the subpixel phase the cell is made at,
  // its baseline y snaps to a pixel row. Glyphs are asked of the atlas per
  // style key and phase, since a run's glyphs may come from several faces
  // (fallback) and a cell's style key names its face; every bucket of every
  // block is ensured before any placement is read, so the atlas may grow
  // or evict under the text without moving a cell the text has used, and
  // the texture the flush leaves is the one the placements are into (see
  // TextAtlas). A run whose device size is 0 draws nothing (as CSS
  // font-size: 0). A run above `MAX_MASK_PPEM` draws cells made at that
  // size, unhinted at phase 0, stretched to its own at float positions:
  // the glyph program samples them linearly, as it does a text under a
  // moving scale. With an outline each block also gets the silhouettes of
  // its letters, as one run: each in the letter's place, made in the
  // letter's style grown by the width. `from` says which blocks get which.
  #[allow(clippy::too_many_arguments)]
  fn glyph_quads(
    &self,
    platform: &PlatformContext,
    alloy: &Context,
    styles: &[RunStyle],
    block_runs: &[Vec<LineRun>],
    quads: &BlockQuads,
    from: MakeFrom,
    gradients: &mut RunRamps,
  ) -> (Vec<RecordedBlock>, Option<u64>, u32) {
    let BlockQuads { content, box_origin, scale, hinted, outline } = *quads;
    let fonts = platform.glyphs();
    let mut words = platform.words();
    let mut atlas = platform.text_atlas();
    let display_scale = platform.display_scale();
    let darken_em = platform.text_darken_em();
    // Hinted as the caller decided (record_glyphs: a raster for a scale the
    // text rests at); a text at the display scale is one at rest on the
    // pixel grid, whose style every other text of its size shares.
    let native = scale == display_scale;
    let hint = if hinted { platform.text_hint() } else { Hint::Off };
    // An untransformed text's style is the one every other text of its
    // size shares, worth warming on first sight; a scaled one is not. Only
    // the run's own face is warmed: a face borrowed for a cluster the
    // primary lacks (fallback) draws those clusters, not the warm-up's
    // ASCII.
    let warm = native;
    // A glyph's quad before its placement is known: its cell key, where
    // the quad goes (its pixel x and baseline y; for a stretched cell its
    // exact x and the stretch, cell to device), which block it joins, and
    // which group of it (None: its silhouettes).
    struct Slot {
      style: StyleKey,
      phase: u8,
      id: u16,
      px: i32,
      baseline: f32,
      stretch: Option<(f32, f32)>,
      block: usize,
      group: Option<usize>,
    }
    let mut slots: Vec<Slot> = Vec::new();
    // Per (style key, phase): the glyph ids to ensure, and whether the
    // style is warmed on first sight.
    let mut buckets: Vec<(StyleKey, u8, Vec<u16>, bool)> = Vec::new();
    // One group per paint per block in first-use order: its paint, its
    // quads and the styles whose line runs it holds.
    struct Group<'p> {
      paint: &'p PaintState,
      quads: Vec<GlyphQuad>,
      styles: Vec<usize>,
    }
    let mut blocks: Vec<Vec<Group>> = Vec::with_capacity(block_runs.len());
    for (b, line_runs) in block_runs.iter().enumerate() {
      let mut groups: Vec<Group> = Vec::new();
      for run in line_runs {
        let style = &styles[run.style];
        let ppem = style.font_size * scale;
        if ppem <= 0.0 {
          continue;
        }
        // Above the mask cap: the cap's cells, stretched by `k`. A
        // silhouette counts with the outline on both sides, on its own: the
        // letters keep their sharpness, and no cell outgrows the atlas.
        let grow = outline * scale;
        let capped = |size: f32| (size > MAX_MASK_PPEM).then_some(size / MAX_MASK_PPEM);
        let coats = [
          (b >= from.outline && grow > 0.0).then_some((grow, capped(ppem + 2.0 * grow))),
          (b >= from.letters).then_some((0.0, capped(ppem))),
        ];
        let Some(word) = words.get_or_shape(&fonts, &run.text, style, Fallback::Registered) else { continue };
        let primary = fonts.resolve(&style.font_family, &FaceQuery::of(style));
        let weight = weight_value(style.font_weight);
        let italic = style.font_style == FontStyle::Italic;
        let group = match groups.iter().position(|g| *g.paint == style.paint) {
          Some(group) => group,
          None => {
            groups.push(Group { paint: &style.paint, quads: Vec::new(), styles: Vec::new() });
            groups.len() - 1
          }
        };
        if !gradients.iter().any(|(p, _)| *p == style.paint) {
          let gradient = style
            .paint
            .gradient
            .as_ref()
            .and_then(|g| gradient::layer_gradient(g, content, box_origin, scale))
            .map(RunRamp::new);
          gradients.push((style.paint.clone(), gradient));
        }
        if !groups[group].styles.contains(&run.style) {
          groups[group].styles.push(run.style);
        }
        let x0 = (run.x - box_origin.x) * scale;
        let baseline = (run.y + word.metrics.ascent - box_origin.y) * scale;
        for (coat, stretched) in coats.into_iter().flatten() {
          let silhouette = coat > 0.0;
          for g in &word.glyphs.glyphs {
            let x = x0 + g.x * scale;
            let key =
              |ppem: f32, hint: Hint| StyleKey::new(g.face, ppem, weight, style.font_stretch, italic, darken_em, hint);
            let (px, phase, key, stretch) = match stretched {
              Some(k) => (0, 0, key(ppem / k, Hint::Off).with_outline(coat / k), Some((x, k))),
              None => {
                // A fully hinted cell has its stems on whole pixels: one
                // phase, the quad at the nearest pixel.
                let (px, phase) = if hint == Hint::Full { (x.round() as i32, 0) } else { split_phase(x) };
                (px, phase, key(ppem, hint).with_outline(coat), None)
              }
            };
            // A stretched style is the text's own size, not one other texts
            // share, and an outline is one title's: neither is warmed.
            let warm_face = warm && stretched.is_none() && !silhouette && primary == Some(g.face);
            match buckets.iter_mut().find(|(k, p, _, _)| *k == key && *p == phase) {
              Some(bucket) => {
                bucket.2.push(g.id);
                bucket.3 |= warm_face;
              }
              None => buckets.push((key, phase, vec![g.id], warm_face)),
            }
            slots.push(Slot {
              style: key,
              phase,
              id: g.id,
              px,
              baseline: baseline + g.y * scale,
              stretch,
              block: b,
              group: (!silhouette).then_some(group),
            });
          }
        }
      }
      blocks.push(groups);
    }
    for (key, phase, ids, warm_face) in &buckets {
      atlas.ensure(&fonts, *key, *phase, ids, *warm_face);
    }
    let texture = atlas.flush(alloy);
    let mut silhouettes: Vec<Vec<GlyphQuad>> = vec![Vec::new(); blocks.len()];
    let mut placed = 0u32;
    for slot in slots {
      let Some(p) = atlas.placement(slot.style, slot.phase, slot.id) else { continue };
      if p.width == 0 {
        continue;
      }
      let dst = match slot.stretch {
        Some((x, k)) => {
          [x + p.left as f32 * k, slot.baseline - p.top as f32 * k, p.width as f32 * k, p.height as f32 * k]
        }
        None => {
          [(slot.px + p.left) as f32, (slot.baseline.round() as i32 - p.top) as f32, p.width as f32, p.height as f32]
        }
      };
      placed += 1;
      let quad = GlyphQuad { dst, src: [p.x as f32, p.y as f32, p.width as f32, p.height as f32] };
      match slot.group {
        Some(group) => blocks[slot.block][group].quads.push(quad),
        None => silhouettes[slot.block].push(quad),
      }
    }
    // A group with no quads (blank glyphs only) draws nothing and is not
    // kept.
    let blocks = blocks
      .into_iter()
      .zip(silhouettes)
      .map(|(groups, silhouettes)| {
        let runs: Vec<RecordedRun> = groups
          .into_iter()
          .filter(|g| !g.quads.is_empty())
          .map(|g| {
            let gradient = gradients.iter().find(|(p, _)| p == g.paint).and_then(|(_, gradient)| gradient.clone());
            RecordedRun {
              run: GlyphRun::new(g.quads),
              color: run_color(g.paint, gradient.as_ref()),
              gradient,
              paint: g.paint.clone(),
              styles: g.styles,
            }
          })
          .collect();
        RecordedBlock::new(runs, (!silhouettes.is_empty()).then(|| GlyphRun::new(silhouettes)))
      })
      .collect();
    (blocks, texture, placed)
  }

  /// Whether a build recorded glyph placements (a raster record is held,
  /// for the text's life): what an atlas move or a text rendering change
  /// re-records.
  pub(crate) fn has_raster(&self) -> bool {
    self.raster.borrow().is_some()
  }

  /// Whether the last build kept its raster under a scale that moved and
  /// wants a look at the next frame, to tell rest from motion.
  pub(crate) fn scale_wait(&self) -> bool {
    self.scale_wait.get()
  }

  /// Under `textWrap="balance"`, whether the text's last layout was
  /// balanced: false when its greedy break had more lines than
  /// `balance_max_lines` (or `maxLines` cut it short), so it kept the
  /// greedy lines. The last layout is the layout pass's at the box's
  /// content width (`note_box_width`), or a build's (a detached text's).
  /// None for any other wrap, or before either.
  pub fn balanced(&self) -> Option<bool> {
    self.balanced.get()
  }

  /// The layout pass placed this text in a box of content width `width`:
  /// a balanced text lays out at it now, so `balanced` tells of the box
  /// whether or not the text is drawn (culled, or read before the next
  /// paint). The layout is the one paint asks for at that width.
  pub(crate) fn note_box_width(&self, platform: &PlatformContext, width: f32) {
    if self.text_wrap != Wrap::Balance {
      self.balanced.set(None);
      return;
    }
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(platform, &mut owned);
    let width = self.shaping_width(&owned, width);
    let index = self.owned_layout(platform, &mut owned, width);
    self.balanced.set(owned.layouts[index].balanced);
  }

  /// The glyph record's runs per block (a test's read), by reference.
  #[cfg(test)]
  pub(crate) fn record_blocks(&self) -> Vec<Vec<GlyphRun>> {
    let raster = self.raster.borrow();
    raster.iter().flat_map(|r| &r.blocks).map(|b| b.runs.iter().map(|r| r.run.clone()).collect()).collect()
  }

  /// The gradients of the glyph record's runs (a test's read), by
  /// reference, in block and run order.
  #[cfg(test)]
  pub(crate) fn record_gradients(&self) -> Vec<std::sync::Arc<crate::gpu::RampGradient>> {
    let raster = self.raster.borrow();
    raster
      .iter()
      .flat_map(|r| &r.blocks)
      .flat_map(|b| &b.runs)
      .filter_map(|r| r.gradient.as_ref().map(|g| g.ramp.clone()))
      .collect()
  }

  /// The raster scale the last build chose (a test's read).
  #[cfg(test)]
  pub(crate) fn chosen_scale(&self) -> Option<f32> {
    self.chosen_scale.get()
  }

  /// The shaping cache's generation (a test's read): it moves when the text
  /// is shaped anew, not on a paint change.
  #[cfg(test)]
  pub(crate) fn shaping_generation(&self) -> u64 {
    self.owned.borrow().generation
  }

  /// Drop the raster record now: its placements are into a texture of a
  /// GL context that is gone (RenderTree::drop_paint_caches). The next
  /// build makes a new one; there is nothing to free.
  pub(crate) fn drop_raster(&self) {
    self.raster.borrow_mut().take();
  }

  /// Bounds of a detached text in its own frame (`frame` is the box it
  /// inherits): the laid-out paragraph from the layout the last paint used -
  /// widest line by line stack - with `w`/`h` overriding a side each. Before
  /// a first paint (nothing laid out yet) it is the box answer of
  /// local_bounds.
  pub fn detached_bounds(&self, frame: Size) -> Rect {
    let owned = self.owned.borrow();
    if !owned.key.as_ref().is_some_and(|k| k.matches(self)) {
      return self.local_bounds(frame);
    }
    let width = self.shaping_width(&owned, frame.width);
    // A stale layout is of the text before a change: not this text's.
    let Some(index) = owned.layouts.iter().position(|l| l.width == width && l.stale_from.is_none()) else {
      return self.local_bounds(frame);
    };
    // The placed ink, not the extent: alignment moves lines within the wrap
    // width (Layout::width is measured from the extent's start, before that
    // offset), so a right-aligned boxed text reports where its ink landed.
    // `w` names the box itself and wins over the ink on that axis.
    let ink = Self::ink_box(&owned, index);
    let x = self.x.unwrap_or(0.0) + self.anchor_shift(width);
    Rect::new(
      Point::new(x + if self.w.is_some() { 0.0 } else { ink.origin.x }, self.y.unwrap_or(0.0)),
      Size::new(self.w.unwrap_or(ink.size.width), self.h.unwrap_or(ink.size.height)),
    )
  }

  /// The alignment lines are laid out with: textAlign, else the anchor's
  /// side, else left.
  pub fn alignment(&self) -> TextAlignment {
    self.text_alignment.or_else(|| self.anchor.map(TextAnchor::alignment)).unwrap_or(TextAlignment::Left)
  }

  // The width lines wrap at, shared by paint, bounds and hit testing: `w`,
  // else the natural (unwrapped) width for anchored text, else the content
  // width the text inherits. `owned` must be prepared.
  fn shaping_width(&self, owned: &OwnedCache, content_width: f32) -> f32 {
    if let Some(w) = self.w {
      return w;
    }
    if self.anchor.is_none() {
      return content_width;
    }
    owned.max_width() + self.text_indent.abs()
  }

  // Where the extent's left edge sits relative to x: the anchor's share of
  // the width, leftward. Zero without an anchor.
  fn anchor_shift(&self, width: f32) -> f32 {
    -width * self.anchor.map_or(0.0, TextAnchor::fraction)
  }

  fn measure_owned(&self, ctx: &MeasureContext) -> Size {
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(ctx.platform, &mut owned);
    // The intrinsic widths are of the runs alone (kept per paragraph by the
    // prepare); an indented line needs its indent on top, else a
    // shrink-to-fit text wraps where it need not.
    let indent = self.text_indent.abs();
    let width = ctx.known.width.unwrap_or_else(|| match ctx.available.width {
      AvailableSpace::Definite(w) => (owned.max_width() + indent).min(w),
      AvailableSpace::MaxContent => owned.max_width() + indent,
      AvailableSpace::MinContent => owned.min_width() + indent,
    });
    let height = ctx.known.height.unwrap_or_else(|| {
      let index = self.owned_layout(ctx.platform, &mut owned, width);
      owned.layouts[index].layout.height
    });
    Size::new(width, height)
  }

  /// The box the lines and decorations paint into when built against
  /// `content` (the content box build() reads its origin and width from), in
  /// the text's own frame.
  pub(crate) fn painted_extent(&self, platform: &PlatformContext, content: Rect) -> Option<Rect> {
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(platform, &mut owned);
    let width = self.shaping_width(&owned, content.size.width);
    let origin = Point::new(
      content.origin.x + self.x.unwrap_or(0.0) + self.anchor_shift(width),
      content.origin.y + self.y.unwrap_or(0.0),
    );
    let index = self.owned_layout(platform, &mut owned, width);
    let layout = &owned.layouts[index].layout;
    // Ink overhangs its line box (italics, descenders, an underline pushed
    // below the last line); a line height of slack on every side covers it,
    // and an outline grows whatever is drawn by its width.
    let slack = layout.tallest + self.drawn_outline().map_or(0.0, |o| o.width);
    Some(Rect::new(origin, Size::new(width.max(layout.width), layout.height)).inflate(slack, slack))
  }

  /// Content for a Text outside a tree (measureText, tests): the plain string
  /// as computed_text AND as one unstyled run. The two must agree - shaping
  /// walks the runs to cover the text and indexes them by position, so text
  /// with no runs is a panic, not an empty paragraph. In-tree Texts get both
  /// from their span children (RenderTree::sync_text).
  pub fn set_plain_text(&mut self, text: String) {
    self.runs.clear();
    if !text.is_empty() {
      self.runs.push(TextRun { text: text.clone(), ..TextRun::default() });
    }
    self.computed_text = text;
  }

  // This Text's own fields as the run style every span layers on.
  pub fn run_style(&self) -> RunStyle {
    RunStyle {
      font_family: self.font_family.clone(),
      font_size: self.font_size,
      font_style: self.font_style,
      font_weight: self.font_weight,
      font_stretch: self.font_stretch,
      line_height: self.line_height,
      letter_spacing: self.letter_spacing,
      paint: self.paint.source(),
    }
  }

  /// Record an atom's measured box, from the layout pass. Returns whether it
  /// changed (a change re-shapes the paragraph via the cache key).
  pub fn set_atom_size(&mut self, node: u64, size: Size) -> bool {
    let Some(run) = self.runs.iter_mut().find(|r| r.node == node && r.atom.is_some()) else {
      return false;
    };
    if run.atom == Some(size) {
      return false;
    }
    run.atom = Some(size);
    true
  }

  /// Where the atoms sit for a layout at `width` (content width), as (node,
  /// top-left) relative to the text's box: the layout pass writes these into
  /// the atoms' computed layouts after the text's own.
  pub fn atom_positions(&self, platform: &PlatformContext, width: f32) -> Vec<(u64, Point)> {
    if self.runs.iter().all(|r| r.atom.is_none()) {
      return Vec::new();
    }
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(platform, &mut owned);
    let index = self.owned_layout(platform, &mut owned, width);
    let pieces = &owned.pieces_for(index).pieces;
    let layout = &owned.layouts[index].layout;
    layout
      .runs
      .iter()
      .chain(&layout.floats)
      .filter(|p| pieces[p.run].atom)
      .map(|p| (self.runs[pieces[p.run].style].node, Point::new(p.x, p.y)))
      .collect()
  }

  /// The span whose text is under `point` (text-local), from the layout
  /// the last paint used: the run of `placed_runs` that holds the point,
  /// half-open like every hit box. None on a miss, or when nothing has been
  /// laid out yet. Atoms are hit as elements, not through here.
  pub fn hit_run(&self, point: Point, content: Rect) -> Option<u64> {
    let mut hit = None;
    self.placed_runs(content, &mut |run, _, node| {
      let inside = point.x >= run.min_x() && point.x < run.max_x() && point.y >= run.min_y() && point.y < run.max_y();
      if inside {
        hit = Some(node);
      }
      inside
    });
    hit
  }

  /// Every run of glyphs as the last paint placed it, in reading order: the
  /// run's advance by its line's height, in the text's own frame, the index
  /// of the text run it is of (into `self.runs`; a span's runs are its
  /// `span_runs`) and the node it comes from (the leaf span, or the text
  /// itself). The one placement a pointer is resolved against: `hit_run`
  /// looks a point up in it, and the pointer region of a text or a span
  /// (`RenderTree::pointer_region`) is made of it. `visit` answers true to
  /// stop. Atoms are left out: they are hit as elements. Nothing before the
  /// text is laid out at `content`'s width.
  pub fn placed_runs(&self, content: Rect, visit: &mut dyn FnMut(Rect, usize, u64) -> bool) {
    let owned = self.owned.borrow();
    if !owned.key.as_ref().is_some_and(|k| k.matches(self)) {
      return;
    }
    // The content box, matching build(): the lines were laid out at the
    // content width and drawn from the content origin, so the runs resolve
    // against that box, not the border box
    // (okf/done/padding-box-divergence.md).
    let width = self.shaping_width(&owned, content.size.width);
    let Some(index) = Self::hit_layout(&owned, width) else { return };
    let pieces = owned.pieces_for(index);
    let layout = &owned.layouts[index].layout;
    let origin = Point::new(
      content.origin.x + self.x.unwrap_or(0.0) + self.anchor_shift(width),
      content.origin.y + self.y.unwrap_or(0.0),
    );
    for line in &layout.lines {
      for p in &layout.runs[line.first..line.end] {
        let piece = &pieces.pieces[p.run];
        if piece.atom {
          continue;
        }
        let advance = pieces.runs[p.run].metrics.advance;
        let run = Rect::new(Point::new(origin.x + p.x, origin.y + line.y), Size::new(advance, line.height));
        if visit(run, piece.style, self.runs[piece.style].node) {
          return;
        }
      }
    }
  }

  // The layout a point is resolved against at `width`. Paint and hit
  // derive the width from the same content_box() arithmetic, so the nearest
  // layout is normally an exact match; the tolerance keeps span hits alive
  // should a caller ever round differently, and a wrap half a pixel off
  // resolves the same runs (HIT_LAYOUT_SLACK). A stale layout is of the
  // text before a change: not this text's.
  fn hit_layout(owned: &OwnedCache, width: f32) -> Option<usize> {
    owned
      .layouts
      .iter()
      .enumerate()
      .filter(|(_, l)| (l.width - width).abs() < HIT_LAYOUT_SLACK && l.stale_from.is_none())
      .min_by(|(_, a), (_, b)| {
        (a.width - width).abs().partial_cmp(&(b.width - width).abs()).expect("layout widths are finite")
      })
      .map(|(i, _)| i)
  }

  /// Whether a text can blend by `mode`: every mode but those that clear
  /// what is beneath a transparent pixel. A text is one picture the size of
  /// its box, so they would clear the whole box and not the letters' shape.
  pub fn blends_by(mode: BlendMode) -> bool {
    keeps_destination(mode)
  }
  pub fn set_outline(&mut self, outline: Option<TextOutline>) -> Damage {
    self.outline = outline;
    Damage::Paint
  }
  pub fn set_underline(&mut self, on: Option<bool>) -> Damage {
    self.underline = on.unwrap_or(false);
    Damage::Paint
  }
  pub fn set_underline_offset(&mut self, v: Option<f32>) -> Damage {
    self.underline_offset = v;
    Damage::Paint
  }
  pub fn set_underline_thickness(&mut self, v: Option<f32>) -> Damage {
    self.underline_thickness = v;
    Damage::Paint
  }

  pub fn set_text_overflow(&mut self, v: Option<TextOverflow>) -> Damage {
    self.text_overflow = v.unwrap_or_default();
    Damage::Layout
  }
  pub fn set_overflow_wrap(&mut self, v: Option<OverflowWrap>) -> Damage {
    self.overflow_wrap = v.unwrap_or_default();
    Damage::Layout
  }
  pub fn set_text_indent(&mut self, v: Option<f32>) -> Damage {
    self.text_indent = v.unwrap_or(0.0);
    Damage::Layout
  }
  pub fn set_text_wrap(&mut self, v: Option<Wrap>) -> Damage {
    self.text_wrap = v.unwrap_or_default();
    Damage::Layout
  }
  /// The balance line limit as `layout::balance_max_lines_of` resolves it:
  /// the limit, or None for none.
  pub fn set_balance_max_lines(&mut self, v: Option<u32>) -> Damage {
    self.balance_max_lines = v;
    Damage::Layout
  }

  // Box overrides paint within (or independent of) the layout box, so none of
  // them affect layout.
  pub fn set_x(&mut self, v: Option<f32>) -> Damage {
    self.x = v;
    Damage::Paint
  }
  pub fn set_y(&mut self, v: Option<f32>) -> Damage {
    self.y = v;
    Damage::Paint
  }
  pub fn set_w(&mut self, v: Option<f32>) -> Damage {
    self.w = v;
    Damage::Paint
  }
  pub fn set_h(&mut self, v: Option<f32>) -> Damage {
    self.h = v;
    Damage::Paint
  }

  // All other text properties feed measurement, so every change affects layout.
  // The resolved font family name and FontWeight come in already decoded.
  // None on the numeric props resets to the Default value.
  pub fn set_font_family(&mut self, family: Option<String>) -> Damage {
    self.font_family = family.unwrap_or_else(|| Self::default().font_family);
    Damage::Layout
  }
  pub fn set_font_size(&mut self, v: Option<f32>) -> Damage {
    self.font_size = v.unwrap_or(DEFAULT_FONT_SIZE);
    Damage::Layout
  }
  pub fn set_line_height(&mut self, v: Option<f32>) -> Damage {
    self.line_height = v.unwrap_or(0.0);
    Damage::Layout
  }
  pub fn set_max_lines(&mut self, v: Option<u32>) -> Damage {
    self.max_lines = v.unwrap_or(0);
    Damage::Layout
  }
  // fontWeight is numeric on the JS surface, so it resets like the numbers.
  pub fn set_font_weight(&mut self, weight: Option<FontWeight>) -> Damage {
    self.font_weight = weight.unwrap_or(DEFAULT_FONT_WEIGHT);
    Damage::Layout
  }
  pub fn set_font_style(&mut self, style: Option<FontStyle>) -> Damage {
    self.font_style = style.unwrap_or(FontStyle::Normal);
    Damage::Layout
  }
  pub fn set_font_stretch(&mut self, v: Option<f32>) -> Damage {
    self.font_stretch = v.unwrap_or(DEFAULT_FONT_STRETCH);
    Damage::Layout
  }
  pub fn set_letter_spacing(&mut self, v: Option<f32>) -> Damage {
    self.letter_spacing = v.unwrap_or(0.0);
    Damage::Layout
  }
  pub fn set_text_alignment(&mut self, alignment: Option<TextAlignment>) -> Damage {
    self.text_alignment = alignment;
    Damage::Layout
  }
  // Detached-only, so paint damage is enough; the shaping key carries it.
  pub fn set_anchor(&mut self, anchor: Option<TextAnchor>) -> Damage {
    self.anchor = anchor;
    Damage::Paint
  }

  pub fn initial_style() -> Style {
    Style { display: Display::Block, ..base_style() }
  }

  pub fn with_layout(self) -> Element {
    Element::with_layout(ElementKind::Text(self), Self::initial_style())
  }

  pub fn no_layout(self) -> Element {
    Element::no_layout(ElementKind::Text(self))
  }
}
