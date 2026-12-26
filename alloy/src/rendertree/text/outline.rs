// A text's outline and blend mode, and the order its parts draw in
// (okf/done/text-ignores-paint-props.md). A text has up to two coats: its
// letters, and under them the silhouettes, the letters grown by the
// outline's width. The outline must not show through a letter that lets
// light through, so a text with such a letter cuts its letters out of the
// silhouettes, in a layer of their own.
use super::decoration::UnderlineRect;
use super::RecordedBlock;
use crate::gpu::{CoveragePolicy, RampGradient};
use crate::renderer::prelude::*;
use crate::renderer::{BlendMode, Color, DisplayListBuilder, Paint, Point, Rect, RoundingRadii, Size, Texture};
use crate::rendertree::composite::CLIP_INF;
use crate::rendertree::counters;
use crate::rendertree::PaintState;
use std::sync::Arc;

/// A line around a text's letters: `width` logical pixels, all of it outside
/// the letters' edge, with round corners. It lies under every letter of the
/// text and never shows through one, whatever the letters' own alpha. Like
/// a shape's shadow it changes no layout, hit test or reported bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextOutline {
  pub color: Color,
  pub width: f32,
}

/// A run's gradient as its glyphs draw it, and the same with every stop
/// opaque, which is what cuts the run out of the silhouettes: the coverage
/// policy reads the color, so a cut in another color would have another
/// edge. One and the same for a gradient that is opaque already.
#[derive(Clone)]
pub(super) struct RunRamp {
  pub ramp: Arc<RampGradient>,
  pub opaque: Arc<RampGradient>,
}

impl RunRamp {
  pub fn new(ramp: RampGradient) -> Self {
    let ramp = Arc::new(ramp);
    let solid = |texel: &[u8; 4]| [texel[0], texel[1], texel[2], u8::MAX];
    let opaque = match ramp.ramp.iter().all(|texel| texel[3] == u8::MAX) {
      true => ramp.clone(),
      false => Arc::new(RampGradient { ramp: ramp.ramp.iter().map(solid).collect(), ..(*ramp).clone() }),
    };
    RunRamp { ramp, opaque }
  }
}

/// How much of what lies under them the letters of a text let through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Letters {
  Opaque,
  /// Every letter is fully transparent: a hollow text.
  Transparent,
  /// Anything between, a text of opaque and transparent spans among it.
  SeeThrough,
}

impl Letters {
  pub fn of<'a>(paints: impl Iterator<Item = &'a PaintState>) -> Self {
    let (mut opaque, mut transparent) = (true, true);
    for paint in paints {
      opaque &= paint.is_opaque();
      transparent &= paint.is_transparent();
    }
    match (opaque, transparent) {
      (true, _) => Letters::Opaque,
      (false, true) => Letters::Transparent,
      (false, false) => Letters::SeeThrough,
    }
  }
}

/// What a text draws: its glyph runs in the pixels of the box at `origin`,
/// `scale` of them per logical pixel, and its underlines.
pub(super) struct Drawn<'a> {
  pub glyphs: Option<DrawnGlyphs<'a>>,
  pub underlines: &'a [UnderlineRect<'a>],
}

pub(super) struct DrawnGlyphs<'a> {
  pub atlas: Texture,
  pub blocks: &'a [RecordedBlock],
  pub origin: Point,
  pub scale: f32,
  /// What can be seen, in the walk's frame; None draws every block.
  pub cull: Option<Rect>,
  pub policy: CoveragePolicy,
}

/// One pass over a text's glyphs and underlines.
#[derive(Clone, Copy)]
enum Coat {
  Letters,
  /// The letters taken out of what is beneath them, whole: at alpha 1.
  Cut,
  /// The silhouettes, in this color at alpha 1: silhouettes overlap, so
  /// the outline's alpha is its layer's.
  Outline(TextOutline),
}

impl Drawn<'_> {
  /// Draw the coats, bottom up, blended into the frame by `blend` as one
  /// picture: under any mode but source-over the draws share a layer, or
  /// the mode would apply twice where a letter, a neighbour and an
  /// underline overlap.
  pub fn draw(
    &self,
    builder: &mut DisplayListBuilder,
    outline: Option<TextOutline>,
    letters: Letters,
    blend: BlendMode,
  ) {
    let grouped = blend != BlendMode::SourceOver;
    if grouped {
      open_layer(builder, 1.0, blend);
    }
    match outline {
      None => self.coat(builder, Coat::Letters),
      Some(outline) => self.outlined(builder, outline, letters, grouped),
    }
    if grouped {
      builder.restore();
    }
  }

  // The letters with their outline. `grouped`: inside a layer of the text's
  // own already.
  fn outlined(&self, builder: &mut DisplayListBuilder, outline: TextOutline, letters: Letters, grouped: bool) {
    match letters {
      Letters::Opaque => {
        let faded = outline.color.alpha < 1.0;
        if faded {
          open_layer(builder, outline.color.alpha, BlendMode::SourceOver);
        }
        self.coat(builder, Coat::Outline(outline));
        if faded {
          builder.restore();
        }
        self.coat(builder, Coat::Letters);
      }
      Letters::Transparent => self.hollow(builder, outline, BlendMode::SourceOver),
      // The letters and the ring each cover their share of an edge pixel,
      // and the shares add up: `plus`, inside a layer, since what is
      // beneath the text takes no part in the sum.
      Letters::SeeThrough => {
        if !grouped {
          open_isolated(builder, 1.0, BlendMode::SourceOver);
        }
        self.coat(builder, Coat::Letters);
        self.hollow(builder, outline, BlendMode::Plus);
        if !grouped {
          builder.restore();
        }
      }
    }
  }

  // The outline alone, nothing where a letter is.
  fn hollow(&self, builder: &mut DisplayListBuilder, outline: TextOutline, blend: BlendMode) {
    open_isolated(builder, outline.color.alpha, blend);
    self.coat(builder, Coat::Outline(outline));
    self.coat(builder, Coat::Cut);
    builder.restore();
  }

  fn coat(&self, builder: &mut DisplayListBuilder, coat: Coat) {
    if let Some(glyphs) = &self.glyphs {
      glyphs.coat(builder, coat);
    }
    for underline in self.underlines {
      counters::note_draw();
      match coat {
        Coat::Letters => builder.draw_rect(&underline.rect, &underline.paint.to_paint()),
        Coat::Cut => {
          counters::note_paint(false, true);
          let mut paint = Paint::default();
          paint.set_color(solid(underline.paint.color)).set_blend_mode(BlendMode::DestinationOut);
          builder.draw_rect(&underline.rect, &paint)
        }
        Coat::Outline(TextOutline { color, width }) => {
          let mut paint = Paint::default();
          paint.set_color(solid(color));
          builder.draw_rounded_rect(&underline.rect.inflate(width, width), &RoundingRadii::circular([width; 4]), &paint)
        }
      };
    }
  }
}

impl DrawnGlyphs<'_> {
  fn coat(&self, builder: &mut DisplayListBuilder, coat: Coat) {
    builder.save();
    builder.translate(self.origin.x, self.origin.y);
    builder.scale(1.0 / self.scale, 1.0 / self.scale);
    for block in self.blocks {
      let Some(bounds) = block.bounds else { continue };
      // The block's ink in the walk's frame, against what can be seen.
      let seen = Rect::new(self.origin + bounds.origin.to_vector() / self.scale, bounds.size / self.scale);
      if self.cull.is_some_and(|cull| !cull.intersects(&seen)) {
        continue;
      }
      let (atlas, policy) = (&self.atlas, self.policy);
      match coat {
        Coat::Outline(outline) => {
          if let Some(run) = &block.outline {
            counters::note_draw();
            builder.draw_glyphs(atlas, run, straight(solid(outline.color)), policy, None, BlendMode::SourceOver);
          }
        }
        Coat::Letters => {
          for run in &block.runs {
            counters::note_draw();
            let ramp = run.gradient.as_ref().map(|g| &g.ramp);
            builder.draw_glyphs(atlas, &run.run, run.color, policy, ramp, BlendMode::SourceOver);
          }
        }
        Coat::Cut => {
          for run in &block.runs {
            counters::note_draw();
            let ramp = run.gradient.as_ref().map(|g| &g.opaque);
            // A glyph run's ramp counts nowhere, the letters' own neither.
            counters::note_paint(false, true);
            let [r, g, b, _] = run.color;
            builder.draw_glyphs(atlas, &run.run, [r, g, b, 1.0], policy, ramp, BlendMode::DestinationOut);
          }
        }
      }
    }
    builder.restore();
  }
}

fn solid(color: Color) -> Color {
  Color { alpha: 1.0, ..color }
}

/// A color as a glyph run's, straight alpha (`draw_glyphs`).
pub(super) fn straight(c: Color) -> [f32; 4] {
  [c.red, c.green, c.blue, c.alpha]
}

// The bounds of a text's layer are a formality, as a view's are: the
// renderer sizes a layer from its content and the clip in effect.
fn layer_bounds() -> Rect {
  Rect::new(Point::new(-CLIP_INF, -CLIP_INF), Size::new(2.0 * CLIP_INF, 2.0 * CLIP_INF))
}

fn layer_paint(alpha: f32, blend: BlendMode) -> Paint {
  counters::note_paint(false, blend != BlendMode::SourceOver);
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(0.0, 0.0, 0.0, alpha)).set_blend_mode(blend);
  paint
}

fn open_layer(builder: &mut DisplayListBuilder, alpha: f32, blend: BlendMode) {
  counters::note_save_layer();
  builder.save_layer(&layer_bounds(), Some(&layer_paint(alpha, blend)));
}

// For draws that blend with each other (`save_isolated_layer`).
fn open_isolated(builder: &mut DisplayListBuilder, alpha: f32, blend: BlendMode) {
  counters::note_save_layer();
  builder.save_isolated_layer(&layer_bounds(), &layer_paint(alpha, blend));
}
