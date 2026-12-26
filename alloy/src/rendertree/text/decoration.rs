// Text decoration (underline) metrics and painting. The owned engine shapes
// one run per wrap unit, so it draws decorations itself, one rect per line,
// from the fonts' own metrics (read per face at registration, see
// glyphs::Face::underline).
use crate::renderer::{Point, Rect, Size};
use crate::rendertree::text::layout::{Layout, PlacedRun};
use crate::rendertree::PaintState;
use std::ops::Range;

/// Underline geometry in em: `position` is the stroke's center below the
/// baseline (the OpenType `post` value, negated), `thickness` its height.
/// Skia draws the font's underline this way, so a rect from these matches
/// what every other renderer draws for the font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnderlineMetrics {
  pub position: f32,
  pub thickness: f32,
}

impl UnderlineMetrics {
  /// What a face without a `post` table gets (the table the underline
  /// metrics live in): the shipped Noto fonts' values.
  pub const DEFAULT: UnderlineMetrics = UnderlineMetrics { position: 0.10, thickness: 0.05 };
}

/// A run's resolved underline, in pixels: `offset` from the baseline to the
/// stroke's top, `thickness` its height. None when not underlined.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Underline {
  pub offset: f32,
  pub thickness: f32,
}

impl Underline {
  /// The font's underline at `font_size`, with either value overridden.
  pub fn resolve(metrics: UnderlineMetrics, font_size: f32, offset: Option<f32>, thickness: Option<f32>) -> Self {
    let thickness = thickness.unwrap_or(metrics.thickness * font_size);
    let offset = offset.unwrap_or(metrics.position * font_size - thickness / 2.0);
    Self { offset, thickness }
  }
}

/// The lines of `layout` (at `origin`) whose `underlines` can meet `cull`
/// (what the walk can see, in the same frame; None: every line). An
/// underline lies `offset` to `offset + thickness` below its line's
/// baseline, which sits between the line's top and the tallest line's
/// height below it, and the lines are in y order: two binary searches give
/// a range that holds every line whose underline meets the cull rect's
/// rows (a line or two more, never fewer). `outline` is how far a line's
/// outline reaches past it. Across, nothing is culled.
pub fn lines_in_view<'a>(
  layout: &Layout,
  origin: Point,
  cull: Option<Rect>,
  outline: f32,
  underlines: impl Iterator<Item = &'a Underline>,
) -> Range<usize> {
  let Some(cull) = cull else { return 0..layout.lines.len() };
  let (above, below) =
    underlines.fold((f32::MAX, f32::MIN), |(a, b), u| (a.min(u.offset), b.max(u.offset + u.thickness)));
  if above > below {
    return 0..0;
  }
  let (top, bottom) = (cull.min_y() - origin.y - outline, cull.max_y() - origin.y + outline);
  let first = layout.lines.partition_point(|l| l.y + layout.tallest + below < top);
  let end = layout.lines.partition_point(|l| l.y + above <= bottom);
  first..end.max(first)
}

/// One underline as it draws: its rect in the walk's frame and the source
/// it takes its color from.
pub struct UnderlineRect<'a> {
  pub rect: Rect,
  pub paint: &'a PaintState,
}

/// Append to `out` the underlines of the lines `lines` of `layout` at
/// `origin` (a text draws those that can be seen, `lines_in_view`). `underline_of` answers a
/// placed run with its underline and paint (None: not underlined, or an
/// atom), `ink_of` with its ink width. Maximal runs of adjacent underlined
/// runs with the same geometry and paint on a line become one rect from the
/// first run's start to the last run's ink end, so spaces inside are covered
/// and trailing whitespace hangs, as a browser's decoration does per line.
pub fn push_underlines<'a>(
  out: &mut Vec<UnderlineRect<'a>>,
  origin: Point,
  layout: &Layout,
  lines: Range<usize>,
  underline_of: impl Fn(&PlacedRun) -> Option<(Underline, &'a PaintState)>,
  ink_of: impl Fn(&PlacedRun) -> f32,
) {
  for line in &layout.lines[lines] {
    let baseline = origin.y + line.y + line.ascent;
    let placed = &layout.runs[line.first..line.end];
    let mut i = 0;
    while i < placed.len() {
      let Some((underline, paint)) = underline_of(&placed[i]) else {
        i += 1;
        continue;
      };
      let start = placed[i].x;
      let mut end = start + ink_of(&placed[i]);
      let mut j = i + 1;
      while j < placed.len() {
        match underline_of(&placed[j]) {
          Some((next, next_paint)) if next == underline && next_paint == paint => {
            end = placed[j].x + ink_of(&placed[j]);
            j += 1;
          }
          _ => break,
        }
      }
      // A run at fontSize 0 has no ink and a line of no thickness: nothing
      // to draw.
      if end <= start || underline.thickness <= 0.0 {
        i = j;
        continue;
      }
      let rect = Rect::new(
        Point::new(origin.x + start, baseline + underline.offset),
        Size::new(end - start, underline.thickness),
      );
      out.push(UnderlineRect { rect, paint });
      i = j;
    }
  }
}
