// Owned shaping: every wrap unit of the text shaped as its own single-line
// run through the shared word cache, cached per input fingerprint
// (ParaKey), plus the line layouts derived from them per width. The
// breaking itself is text::layout.
use super::{OverflowWrap, Text, TextAnchor, TextOverflow, TextRun, ATOM_CHAR, MAX_CACHED_WIDTHS};
use crate::renderer::Size;
use crate::rendertree::text::glyphs::{FaceId, Fallback, ShapedGlyphs};
use crate::rendertree::text::layout::{self, Align, Layout, LineCursor, LineExtent, Run, RunMetrics, Wrap};
use crate::rendertree::text::CaretStop;
use crate::rendertree::text::RunStyle;
use crate::rendertree::text::{FontStyle, FontWeight, TextAlignment};
use crate::rendertree::PlatformContext;
use std::rc::Rc;

// Snapshot of every input that feeds shaping; the cache is valid only while
// the owning Text still matches it. The paint and the underline are not in
// it: they neither shape nor break (the glyph record recolors its kept runs,
// and the underline is drawn from the layout each build), and the runs
// compare by their shaping inputs alone (TextRun::shapes_like).
#[derive(Clone, Debug)]
pub(super) struct ParaKey {
  runs: Vec<TextRun>,
  font_family: String,
  font_size: f32,
  font_style: FontStyle,
  font_weight: FontWeight,
  font_stretch: f32,
  letter_spacing: f32,
  text_alignment: Option<TextAlignment>,
  anchor: Option<TextAnchor>,
  max_lines: u32,
  text_overflow: TextOverflow,
  overflow_wrap: OverflowWrap,
  text_indent: f32,
  text_wrap: Wrap,
  line_height: f32,
}

impl ParaKey {
  pub(super) fn matches(&self, t: &Text) -> bool {
    self.runs.len() == t.runs.len()
      && self.runs.iter().zip(&t.runs).all(|(a, b)| a.shapes_like(b))
      && self.font_family == t.font_family
      && self.font_size == t.font_size
      && self.font_style == t.font_style
      && self.font_weight == t.font_weight
      && self.font_stretch == t.font_stretch
      && self.letter_spacing == t.letter_spacing
      && self.text_alignment == t.text_alignment
      && self.anchor == t.anchor
      && self.max_lines == t.max_lines
      && self.text_overflow == t.text_overflow
      && self.overflow_wrap == t.overflow_wrap
      && self.text_indent == t.text_indent
      && self.text_wrap == t.text_wrap
      && self.line_height == t.line_height
  }

  pub(super) fn of(t: &Text) -> Self {
    Self {
      runs: t.runs.clone(),
      font_family: t.font_family.clone(),
      font_size: t.font_size,
      font_style: t.font_style,
      font_weight: t.font_weight,
      font_stretch: t.font_stretch,
      letter_spacing: t.letter_spacing,
      text_alignment: t.text_alignment,
      anchor: t.anchor,
      max_lines: t.max_lines,
      text_overflow: t.text_overflow.clone(),
      overflow_wrap: t.overflow_wrap,
      text_indent: t.text_indent,
      text_wrap: t.text_wrap,
      line_height: t.line_height,
    }
  }
}

// One piece of a wrap unit shaped as a single-line run (or an atom's box),
// plus what the breaker needs to know about it and what re-splitting it
// finer needs.
//
// No shaped word is kept here: the shared word cache (words.rs) is the one
// holder of those, and paint asks it per visible run by (text, style) - so
// a mounted text retains metrics and piece strings, not glyphs.
#[derive(Clone)]
pub(super) struct ShapedRun {
  // An atom is a laid-out child's box on the line: nothing to draw here, the
  // element paints itself.
  pub(super) atom: bool,
  pub(super) run: Run,
  pub(super) text: String,
  // Index into the per-run styles the runs were shaped with; also the index
  // of the TextRun the piece came from.
  pub(super) style: usize,
}

// A layout for one width. `runs` is Some when overflowing units were
// re-split at grapheme boundaries for this width: the layout's run indices
// then refer to it instead of `OwnedCache::runs`.
#[derive(Clone)]
pub(super) struct OwnedLayout {
  pub(super) width: f32,
  pub(super) layout: Layout,
  pub(super) runs: Option<Vec<ShapedRun>>,
}

#[derive(Clone, Default)]
pub(super) struct OwnedCache {
  pub(super) key: Option<ParaKey>,
  // Bumped every time the cache is prepared anew: what the glyph record
  // (TextRaster) checks to know its quads are laid out from the current
  // shaping. A paint change does not move it (the paint is not in the key).
  pub(super) generation: u64,
  pub(super) runs: Vec<ShapedRun>,
  // Ellipsis run in the text's default style, when text_overflow asks for
  // one.
  pub(super) ellipsis: Option<ShapedRun>,
  pub(super) layouts: Vec<OwnedLayout>,
}

impl OwnedCache {
  pub(super) fn runs_for(&self, index: usize) -> &[ShapedRun] {
    self.layouts[index].runs.as_deref().unwrap_or(&self.runs)
  }
}

impl std::fmt::Debug for OwnedCache {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "OwnedCache({} runs, {} layouts)", self.runs.len(), self.layouts.len())
  }
}

// One piece of a wrap unit after splitting it at style-region boundaries.
struct Piece<R> {
  start: usize,
  end: usize,
  region: R,
  first: bool,
  last: bool,
}

// `segment` split at region boundaries: `region_at(offset)` names the
// region covering `offset` and where it ends (beyond the segment is fine).
// A wrap unit may straddle styled runs (a code span and the comma glued to
// it); each (unit, region) intersection becomes a piece, and pieces after
// the first are glued so the breaker keeps the unit whole.
fn split_at_regions<R>(segment: layout::Segment, mut region_at: impl FnMut(usize) -> (R, usize)) -> Vec<Piece<R>> {
  let mut out = Vec::new();
  let mut start = segment.start;
  while start < segment.end {
    let (region, region_end) = region_at(start);
    debug_assert!(region_end > start, "region ends before the piece it covers");
    let end = if region_end > start { segment.end.min(region_end) } else { segment.end };
    out.push(Piece { start, end, region, first: start == segment.start, last: end == segment.end });
    start = end;
  }
  out
}

/// One wrap unit of a prepared text (see `prepare_units`), or one piece of
/// a unit that straddles styled runs: everything the engine knows about it,
/// for app-side line breaking.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedUnit {
  /// Byte range in the source text, break characters included, so the
  /// ranges tile the text.
  pub start: usize,
  pub end: usize,
  pub metrics: RunMetrics,
  pub hard_break: bool,
  /// A continuation piece of the previous unit (the wrap unit crossed a run
  /// boundary): no line break before it.
  pub glue: bool,
  /// Index of the styled run this piece was shaped in, `None` for the base
  /// style.
  pub run: Option<usize>,
  /// Caret stops within the unit's text (offsets relative to the unit's
  /// start, in UTF-16), when asked for (see `WordCache::carets`).
  pub carets: Option<Rc<[CaretStop]>>,
  /// The unit's glyphs and positions, for a consumer that draws them itself
  /// from a glyph atlas.
  pub glyphs: Rc<ShapedGlyphs>,
}

/// A styled range of a prepared text: a byte range and the style its text
/// is shaped in. Ranges are sorted and disjoint; text between them is in
/// the base style.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedRun {
  pub start: usize,
  pub end: usize,
  pub style: RunStyle,
}

/// The wrap units of `text` in `style` (and `runs` overriding it per range),
/// shaped through the shared word cache: the power-user counterpart of what
/// a `<text>` does for itself in `prepare_owned` (no atoms). A wrap unit
/// that crosses a run boundary comes back as one piece per run, the pieces
/// after the first glued. With `carets`, each unit also carries its
/// grapheme caret stops (for editing). `fallback` says where a cluster
/// the style's face lacks may come from: another registered face (what a
/// `<text>` does), a font handle's chain, or nowhere (its notdef). Stops
/// at the first unit the shaper refuses.
pub fn prepare_units(
  platform: &PlatformContext,
  text: &str,
  style: &RunStyle,
  runs: &[PreparedRun],
  carets: bool,
  fallback: Fallback<'_>,
) -> Vec<PreparedUnit> {
  let fonts = platform.glyphs();
  let mut words = platform.words();
  let mut units: Vec<PreparedUnit> = Vec::new();
  let mut run_index = 0;
  for segment in layout::segments(text) {
    // The run covering the offset, or the gap up to the next run.
    let pieces = split_at_regions(segment, |offset| {
      while run_index < runs.len() && runs[run_index].end <= offset {
        run_index += 1;
      }
      match runs.get(run_index) {
        Some(r) if r.start <= offset => (Some(run_index), r.end),
        Some(r) => (None, r.start),
        None => (None, text.len()),
      }
    });
    for piece in pieces {
      let hard_break = segment.hard_break && piece.last;
      let word_text = text[piece.start..piece.end].trim_end_matches(layout::is_break_char);
      // Only break characters left over after a run boundary: they belong to
      // the piece before them, nothing to shape.
      if word_text.is_empty() && !piece.first {
        let prev = units.last_mut().expect("a first piece was pushed");
        prev.end = piece.end;
        prev.hard_break = hard_break;
        continue;
      }
      let style = piece.region.map_or(style, |i| &runs[i].style);
      let Some(word) = words.get_or_shape(&fonts, word_text, style, fallback) else {
        return units;
      };
      let stops = if carets { words.carets(&fonts, word_text, style, fallback) } else { None };
      units.push(PreparedUnit {
        start: piece.start,
        end: piece.end,
        metrics: word.metrics,
        hard_break,
        glue: !piece.first,
        run: piece.region,
        carets: stops,
        glyphs: word.glyphs,
      });
    }
  }
  units
}

/// A prepared text as columns, the shape a script reads it in: entry `i`
/// of every per-unit column is unit `i`, offsets are UTF-16 code units
/// into the source text (a JS string's indexing), and the optional parts
/// are tables indexed through `first`. One allocation per column rather
/// than one object per unit is what makes a long text cheap to hand over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreparedColumns {
  pub start: Vec<u32>,
  pub end: Vec<u32>,
  pub advance: Vec<f32>,
  pub width: Vec<f32>,
  pub ascent: Vec<f32>,
  pub descent: Vec<f32>,
  /// 1 where the unit ends at a hard line break.
  pub hard_break: Vec<u8>,
  /// 1 where the unit continues the one before it (no break between).
  pub glue: Vec<u8>,
  /// The styled run each unit was shaped in, -1 for the base style; None
  /// when the prepare had no runs.
  pub run: Option<Vec<i32>>,
  pub carets: Option<CaretColumns>,
  pub glyphs: Option<GlyphColumns>,
}

/// Every unit's caret stops in one table: unit `i`'s are entries
/// `first[i]..first[i + 1]`, offsets absolute (UTF-16 into the text), x
/// from the unit's pen position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaretColumns {
  pub first: Vec<u32>,
  pub offset: Vec<u32>,
  pub x: Vec<f32>,
}

/// Every unit's glyphs in one table: unit `i`'s are entries
/// `first[i]..first[i + 1]`, each the face it came from (a `FaceId`; a
/// `FontHandle` rewrites it to an index into its own faces), the face's
/// glyph id and its origin and advance from the unit's pen position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlyphColumns {
  pub first: Vec<u32>,
  pub face: Vec<FaceId>,
  pub id: Vec<u16>,
  pub x: Vec<f32>,
  pub y: Vec<f32>,
  pub advance: Vec<f32>,
}

impl PreparedColumns {
  /// `units` of `text` (from `prepare_units`) as columns: with `runs` the
  /// run column, with `carets` the caret table (the units must carry their
  /// stops), with `glyphs` the glyph table.
  pub fn from_units(text: &str, units: &[PreparedUnit], runs: bool, carets: bool, glyphs: bool) -> Self {
    let n = units.len();
    let mut out = PreparedColumns {
      start: Vec::with_capacity(n),
      end: Vec::with_capacity(n),
      advance: Vec::with_capacity(n),
      width: Vec::with_capacity(n),
      ascent: Vec::with_capacity(n),
      descent: Vec::with_capacity(n),
      hard_break: Vec::with_capacity(n),
      glue: Vec::with_capacity(n),
      run: runs.then(|| Vec::with_capacity(n)),
      carets: carets.then(|| CaretColumns { first: Vec::with_capacity(n + 1), ..CaretColumns::default() }),
      glyphs: glyphs.then(|| GlyphColumns { first: Vec::with_capacity(n + 1), ..GlyphColumns::default() }),
    };
    // Byte offsets to UTF-16, incrementally: the units tile the text in
    // order.
    let (mut byte, mut utf16) = (0usize, 0u32);
    let mut to_utf16 = |at: usize| {
      utf16 += text[byte..at].encode_utf16().count() as u32;
      byte = at;
      utf16
    };
    for unit in units {
      let start = to_utf16(unit.start);
      out.start.push(start);
      out.end.push(to_utf16(unit.end));
      out.advance.push(unit.metrics.advance);
      out.width.push(unit.metrics.ink_width);
      out.ascent.push(unit.metrics.ascent);
      out.descent.push(unit.metrics.descent);
      out.hard_break.push(unit.hard_break as u8);
      out.glue.push(unit.glue as u8);
      if let Some(run) = &mut out.run {
        run.push(unit.run.map_or(-1, |r| r as i32));
      }
      if let Some(table) = &mut out.carets {
        table.first.push(table.offset.len() as u32);
        for stop in unit.carets.iter().flat_map(|stops| stops.iter()) {
          table.offset.push(start + stop.offset);
          table.x.push(stop.x);
        }
      }
      if let Some(table) = &mut out.glyphs {
        table.first.push(table.id.len() as u32);
        for glyph in &unit.glyphs.glyphs {
          table.face.push(glyph.face);
          table.id.push(glyph.id);
          table.x.push(glyph.x);
          table.y.push(glyph.y);
          table.advance.push(glyph.advance);
        }
      }
    }
    if let Some(table) = &mut out.carets {
      table.first.push(table.offset.len() as u32);
    }
    if let Some(table) = &mut out.glyphs {
      table.first.push(table.id.len() as u32);
    }
    out
  }

  /// The number of units.
  pub fn len(&self) -> usize {
    self.start.len()
  }

  pub fn is_empty(&self) -> bool {
    self.start.is_empty()
  }
}

impl Text {
  // Shape every wrap unit of the current text as its own single-line run
  // (through the shared word cache), unless this text's cache already holds
  // them for the current inputs.
  pub(super) fn prepare_owned(&self, platform: &PlatformContext, owned: &mut OwnedCache) {
    if owned.key.as_ref().is_some_and(|k| k.matches(self)) {
      return;
    }
    owned.runs.clear();
    owned.layouts.clear();
    owned.ellipsis = None;
    owned.key = Some(ParaKey::of(self));
    owned.generation += 1;

    let styles = self.run_styles();
    let mut run_starts = Vec::with_capacity(self.runs.len());
    let mut offset = 0;
    for run in &self.runs {
      run_starts.push(offset);
      offset += run.text.len();
    }
    let mut run_index = 0;
    for segment in layout::segments(&self.computed_text) {
      let pieces = split_at_regions(segment, |offset| {
        while run_index + 1 < self.runs.len() && run_starts[run_index + 1] <= offset {
          run_index += 1;
        }
        (run_index, run_starts[run_index] + self.runs[run_index].text.len())
      });
      for piece in pieces {
        let run_index = piece.region;
        let hard_break = segment.hard_break && piece.last;
        let shaped = match self.runs[run_index].atom {
          Some(size) => Self::atom_piece(run_index, size, &self.runs[run_index], hard_break, !piece.first),
          None => {
            // The break characters themselves are not shaped; left alone
            // after a run boundary they belong to the piece before them.
            let text = self.computed_text[piece.start..piece.end].trim_end_matches(layout::is_break_char);
            if text.is_empty() && !piece.first {
              if let Some(prev) = owned.runs.last_mut() {
                prev.run.hard_break = hard_break;
              }
              continue;
            }
            let Some(shaped) = Self::shape_piece(platform, &styles, run_index, text, hard_break, !piece.first) else {
              return;
            };
            shaped
          }
        };
        owned.runs.push(shaped);
      }
    }
    if let TextOverflow::Ellipsis(s) = &self.text_overflow {
      let styles = [self.run_style()];
      owned.ellipsis = Self::shape_piece(platform, &styles, 0, s, false, false);
    }
  }

  // One piece of a wrap unit as a single-line run in `styles[style]`, from
  // the shared word cache.
  fn shape_piece(
    platform: &PlatformContext,
    styles: &[RunStyle],
    style: usize,
    text: &str,
    hard_break: bool,
    glue: bool,
  ) -> Option<ShapedRun> {
    let metrics = platform.words().metrics(&platform.glyphs(), text, &styles[style], Fallback::Registered)?;
    Some(ShapedRun {
      atom: false,
      run: Run { metrics, hard_break, glue, float: None, clear: None },
      text: text.to_string(),
      style,
    })
  }

  // An atom's box as a run: as wide as the box on the line, its whole height
  // above the baseline (bottom on the baseline, HTML's default for inline
  // blocks), nothing to draw.
  fn atom_piece(style: usize, size: Size, run: &TextRun, hard_break: bool, glue: bool) -> ShapedRun {
    let metrics = RunMetrics { advance: size.width, ink_width: size.width, ascent: size.height, descent: 0.0 };
    let run = Run { metrics, hard_break, glue, float: run.float, clear: run.clear };
    ShapedRun { atom: true, run, text: ATOM_CHAR.to_string(), style }
  }

  // Re-split the wrap units starting at `units` (first-piece indices into
  // `runs`) at grapheme boundaries: every grapheme becomes its own wrap
  // unit, trailing whitespace staying with the grapheme before it. Returns
  // the full run list with those units replaced.
  fn split_graphemes(
    platform: &PlatformContext,
    styles: &[RunStyle],
    runs: &[ShapedRun],
    units: &[usize],
  ) -> Vec<ShapedRun> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut out = Vec::with_capacity(runs.len() + units.len() * 8);
    let mut i = 0;
    while i < runs.len() {
      // An atom is a box: it overflows whole.
      if !units.contains(&i) || runs[i].atom {
        out.push(runs[i].clone());
        i += 1;
        continue;
      }
      // The unit: this piece plus the glued ones after it.
      let mut end = i + 1;
      while end < runs.len() && runs[end].run.glue {
        end += 1;
      }
      for piece in &runs[i..end] {
        if piece.atom {
          out.push(piece.clone());
          continue;
        }
        let mut pending = String::new();
        let flush = |out: &mut Vec<ShapedRun>, pending: &mut String| {
          if pending.is_empty() {
            return;
          }
          if let Some(shaped) = Self::shape_piece(platform, styles, piece.style, pending, false, false) {
            out.push(shaped);
          }
          pending.clear();
        };
        for grapheme in piece.text.graphemes(true) {
          if !grapheme.chars().all(char::is_whitespace) {
            flush(&mut out, &mut pending);
          }
          pending.push_str(grapheme);
        }
        flush(&mut out, &mut pending);
        if piece.run.hard_break {
          if let Some(last) = out.last_mut() {
            last.run.hard_break = true;
          }
        }
      }
      i = end;
    }
    out
  }

  // The per-run styles resolved against this Text.
  pub(super) fn run_styles(&self) -> Vec<RunStyle> {
    self.runs.iter().map(|r| r.overrides.resolve(self)).collect()
  }

  // Line layout for `width` from the prepared runs, cached per width. Pure
  // arithmetic, except that a unit wider than the line
  // is re-split at grapheme boundaries (overflowWrap: anywhere) and laid out
  // again, which shapes the new pieces. Returns the index into `layouts`.
  pub(super) fn owned_layout(&self, platform: &PlatformContext, owned: &mut OwnedCache, width: f32) -> usize {
    if let Some(i) = owned.layouts.iter().position(|l| l.width == width) {
      return i;
    }
    let align = match self.alignment() {
      TextAlignment::Center => Align::Center,
      TextAlignment::Right => Align::Right,
      TextAlignment::Justify => Align::Justify,
      // LTR only for now, so start is left and end is right.
      TextAlignment::End => Align::Right,
      TextAlignment::Left | TextAlignment::Start => Align::Left,
    };
    let ellipsis = owned.ellipsis.as_ref().map(|e| e.run.metrics);
    let metrics = |shaped: &[ShapedRun]| shaped.iter().map(|r| r.run).collect::<Vec<Run>>();
    // Per-line extent: the first line indented by a positive text_indent, the
    // lines after it by a negative one (hanging); a hard break does not start
    // a new "first line", as in CSS.
    let indent = self.text_indent;
    let extent = |c: LineCursor| {
      let x = match (c.index == 0, indent >= 0.0) {
        (true, true) | (false, false) => indent.abs(),
        _ => 0.0,
      };
      vec![LineExtent { x, width: (width - x).max(0.0) }]
    };
    let wrap = self.text_wrap;
    let mut layout = layout::layout_wrap(&metrics(&owned.runs), &extent, align, self.max_lines, ellipsis, wrap);
    let mut runs = None;
    if self.overflow_wrap == OverflowWrap::Anywhere && !layout.overflowing.is_empty() {
      let split = Self::split_graphemes(platform, &self.run_styles(), &owned.runs, &layout.overflowing);
      layout = layout::layout_wrap(&metrics(&split), &extent, align, self.max_lines, ellipsis, wrap);
      runs = Some(split);
    }
    if owned.layouts.len() >= MAX_CACHED_WIDTHS {
      owned.layouts.remove(0);
    }
    owned.layouts.push(OwnedLayout { width, layout, runs });
    owned.layouts.len() - 1
  }
}
