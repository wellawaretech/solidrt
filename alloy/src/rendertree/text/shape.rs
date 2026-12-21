// Owned shaping: every wrap unit of the text shaped as its own single-line
// run through the shared word cache, cached per input fingerprint
// (ParaKey), plus the line layouts derived from them per width. The
// breaking itself is text::layout.
//
// The cache is a stack of paragraphs (a paragraph ends at a hard break):
// a content change finds its first changed byte by comparing the key's
// runs with the text's (`ParaKey::first_difference`), prepares again from
// the last paragraph that starts before it, and marks every line layout
// stale from that paragraph; a layout is broken again from its checkpoint
// there when a caller asks for its width (`owned_layout`). The lines
// before keep their breaks, and the pieces before keep their widths.
use super::{OverflowWrap, Text, TextAnchor, TextOverflow, TextRun, ATOM_CHAR, MAX_CACHED_WIDTHS};
use crate::renderer::Size;
use crate::rendertree::text::glyphs::{FaceId, Fallback, ShapedGlyphs};
use crate::rendertree::text::layout::{
  self, Align, BreakInput, Checkpoint, Layout, LineBreaker, LineCursor, LineExtent, Run, RunMetrics, Shape, Wrap,
};
use crate::rendertree::text::CaretStop;
use crate::rendertree::text::RunStyle;
use crate::rendertree::text::{FontStyle, FontWeight, TextAlignment};
use crate::rendertree::PlatformContext;
use std::cell::Cell;
use std::ops::Range;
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
  balance_max_lines: Option<u32>,
  line_height: f32,
}

// The length of the longest common prefix of `a` and `b`, cut back to a
// character boundary (one of both: their bytes before it are equal).
fn common_prefix(a: &str, b: &str) -> usize {
  let mut n = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
  while !a.is_char_boundary(n) {
    n -= 1;
  }
  n
}

impl ParaKey {
  pub(super) fn matches(&self, t: &Text) -> bool {
    self.first_difference(t).is_none()
  }

  /// Where the text first differs from what the cache was made from, as a
  /// byte offset into the text: None when it does not. The runs compare as
  /// runs: the first one that does not shape alike gives the offset, its
  /// start plus the common prefix of the two texts when only its text
  /// differs, its start for any other difference (the node, an atom's box,
  /// float, clear, a shaping override); a run added or removed gives the
  /// start of the first one past the shorter list. Any other field that
  /// differs gives 0: everything shapes again.
  pub(super) fn first_difference(&self, t: &Text) -> Option<usize> {
    let fields = self.font_family == t.font_family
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
      && self.balance_max_lines == t.balance_max_lines
      && self.line_height == t.line_height;
    if !fields {
      return Some(0);
    }
    let mut offset = 0;
    for (a, b) in self.runs.iter().zip(&t.runs) {
      if a.shapes_like(b) {
        offset += a.text.len();
        continue;
      }
      let text_only = a.node == b.node
        && a.atom == b.atom
        && a.float == b.float
        && a.clear == b.clear
        && a.overrides.shapes_like(&b.overrides);
      return Some(if text_only { offset + common_prefix(&a.text, &b.text) } else { offset });
    }
    (self.runs.len() != t.runs.len()).then_some(offset)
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
      balance_max_lines: t.balance_max_lines,
      line_height: t.line_height,
    }
  }
}

// One piece of a wrap unit shaped as a single-line run (or an atom's box)
// and what re-splitting it finer needs; the breaker's `Run` for it lives
// beside it in `Pieces::runs`.
//
// No shaped word is kept here: the shared word cache (words.rs) is the one
// holder of those, and paint asks it per visible run by (text, style) - so
// a mounted text retains metrics and piece strings, not glyphs.
#[derive(Clone)]
pub(super) struct ShapedRun {
  // An atom is a laid-out child's box on the line: nothing to draw here, the
  // element paints itself.
  pub(super) atom: bool,
  pub(super) text: String,
  // Index into the per-run styles the runs were shaped with; also the index
  // of the TextRun the piece came from.
  pub(super) style: usize,
  // A grapheme of a unit re-split for a line too narrow for it
  // (overflowWrap: anywhere): drawn on its own, never joined with the
  // pieces beside it (Text::line_runs).
  pub(super) split: bool,
}

// The pieces of a text and the breaker's runs for them, as parallel
// vectors (`runs[i]` is `pieces[i]`'s), so a break reads its runs in place.
#[derive(Clone, Default)]
pub(super) struct Pieces {
  pub(super) pieces: Vec<ShapedRun>,
  pub(super) runs: Vec<Run>,
}

impl Pieces {
  fn push(&mut self, piece: ShapedRun, run: Run) {
    self.pieces.push(piece);
    self.runs.push(run);
  }

  fn truncate(&mut self, len: usize) {
    self.pieces.truncate(len);
    self.runs.truncate(len);
  }

  pub(super) fn len(&self) -> usize {
    self.runs.len()
  }

  fn extend_from(&mut self, other: &Pieces, range: Range<usize>) {
    self.pieces.extend_from_slice(&other.pieces[range.clone()]);
    self.runs.extend_from_slice(&other.runs[range]);
  }

  fn split_off(&mut self, at: usize) -> Pieces {
    Pieces { pieces: self.pieces.split_off(at), runs: self.runs.split_off(at) }
  }

  fn append(&mut self, mut other: Pieces) {
    self.pieces.append(&mut other.pieces);
    self.runs.append(&mut other.runs);
  }
}

// A paragraph of the prepared text: its first byte, its first piece, and
// the intrinsic widths of the text up to and including it (running maxima
// of the widest hard-broken line and of the widest unit).
//
// The marks are taken at UAX #14 mandatory breaks (LF, CR, NEL, VT, FF,
// U+2028, U+2029). When bidi levels arrive (text-bidi), U+2028, VT and FF
// end a line but not a bidi paragraph (they are not class B): the marks
// are then taken at class B breaks only, here.
#[derive(Clone, Copy, Debug)]
pub(super) struct ParaMark {
  byte: usize,
  piece: usize,
  max_width: f32,
  min_width: f32,
}

// A paragraph of a line layout: its first piece in the layout's pieces (its
// own when split, else the cache's) and the breaker's checkpoint at its
// start, when one could be taken there (see layout::Checkpoint) and the
// lines before it are greedy ones.
#[derive(Clone)]
pub(super) struct LayoutPara {
  piece: usize,
  checkpoint: Option<Checkpoint>,
}

// A layout for one width. `own` is Some when overflowing units were
// re-split at grapheme boundaries for this width: the layout's run indices
// then refer to it instead of `OwnedCache::shared` (it holds the unsplit
// pieces too, copied once at the first split), and `first_split` is the
// paragraph of that first split; a break again from it or before drops
// `own`, and a later split makes it again. `stale_from` is the first
// paragraph a content change touched since the layout was last asked for:
// it is broken again from there when asked for (`owned_layout`).
// `balanced` is the observable of `textWrap="balance"` (None for any other
// wrap): whether the last break balanced (layout::balanced).
#[derive(Clone, Default)]
pub(super) struct OwnedLayout {
  pub(super) width: f32,
  pub(super) layout: Layout,
  pub(super) own: Option<Pieces>,
  first_split: Option<usize>,
  paras: Vec<LayoutPara>,
  pub(super) stale_from: Option<usize>,
  pub(super) balanced: Option<bool>,
  // The glyph record's side (TextRaster): the id of the last record made
  // from this layout (0: none), and how many of its lines are unchanged
  // since (lowered at each resume to the checkpoint's lines, set to every
  // line when a record is made). Cells: the record writes them while it
  // reads the layout.
  pub(super) made: Cell<u64>,
  pub(super) kept: Cell<usize>,
}

#[derive(Clone, Default)]
pub(super) struct OwnedCache {
  pub(super) key: Option<ParaKey>,
  // The last prepare shaped every piece: a prepare the shaper cut short is
  // not prepared from a paragraph but whole.
  complete: bool,
  // Bumped every time the cache is prepared again, whole or from a
  // paragraph (a test's read, Text::shaping_generation). A paint change
  // does not move it (the paint is not in the key). The glyph record knows
  // what changed from its layout instead (OwnedLayout::made, kept).
  pub(super) generation: u64,
  pub(super) shared: Pieces,
  marks: Vec<ParaMark>,
  // Ellipsis run in the text's default style, when text_overflow asks for
  // one, and its breaker run.
  pub(super) ellipsis: Option<(ShapedRun, Run)>,
  pub(super) layouts: Vec<OwnedLayout>,
}

impl OwnedCache {
  pub(super) fn pieces_for(&self, index: usize) -> &Pieces {
    self.layouts[index].own.as_ref().unwrap_or(&self.shared)
  }

  /// The width of the widest hard-broken line, with no wrapping.
  pub(super) fn max_width(&self) -> f32 {
    self.marks.last().map_or(0.0, |m| m.max_width)
  }

  /// The width of the widest wrap unit.
  pub(super) fn min_width(&self) -> f32 {
    self.marks.last().map_or(0.0, |m| m.min_width)
  }
}

impl std::fmt::Debug for OwnedCache {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "OwnedCache({} runs, {} layouts)", self.shared.len(), self.layouts.len())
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

// A maker of break inputs over any runs: the closure's signature stated,
// so its result borrows the runs it is given.
fn inputs<'e, F>(f: F) -> F
where
  F: for<'r> Fn(&'r [Run], Option<(usize, f32)>) -> BreakInput<'r, 'e>,
{
  f
}

impl Text {
  // Shape every wrap unit of the current text as its own single-line run
  // (through the shared word cache), unless this text's cache already holds
  // them for the current inputs. A change after the first byte prepares
  // again from the paragraph of the last unchanged character (the last one
  // that starts before the change: at a paragraph boundary the text before
  // can segment differently, "\r" then "\n" is one break) and marks every
  // line layout stale from there. A change at byte 0, a change of any other
  // key field, or a last prepare the shaper cut short, prepares whole.
  pub(super) fn prepare_owned(&self, platform: &PlatformContext, owned: &mut OwnedCache) {
    let from = match &owned.key {
      Some(key) => match key.first_difference(self) {
        None => return,
        Some(from) => from,
      },
      None => 0,
    };
    let restart = (owned.complete && from > 0).then(|| owned.marks.iter().rposition(|m| m.byte < from)).flatten();
    owned.key = Some(ParaKey::of(self));
    owned.generation += 1;
    match restart {
      Some(q) => {
        let mark = owned.marks[q];
        owned.shared.truncate(mark.piece);
        owned.marks.truncate(q);
        for layout in &mut owned.layouts {
          layout.stale_from = Some(layout.stale_from.map_or(q, |s| s.min(q)));
        }
        self.shape_from(platform, owned, mark.byte);
      }
      None => {
        owned.shared = Pieces::default();
        owned.marks.clear();
        owned.layouts.clear();
        owned.ellipsis = None;
        self.shape_from(platform, owned, 0);
        if let TextOverflow::Ellipsis(s) = &self.text_overflow {
          let styles = [self.run_style()];
          owned.ellipsis = Self::shape_piece(platform, &styles, 0, s, false, false);
        }
      }
    }
  }

  // Shape the text from byte `start` (a paragraph start, or 0) onto the
  // cache's pieces, a mark per paragraph.
  fn shape_from(&self, platform: &PlatformContext, owned: &mut OwnedCache, start: usize) {
    owned.complete = false;
    let styles = self.run_styles();
    let mut run_starts = Vec::with_capacity(self.runs.len());
    let mut offset = 0;
    for run in &self.runs {
      run_starts.push(offset);
      offset += run.text.len();
    }
    let mut run_index = 0;
    // Whether a paragraph is open: its mark pushed, its widths not yet.
    let mut open = false;
    for segment in layout::segments(&self.computed_text[start..]) {
      let segment = layout::Segment { start: segment.start + start, end: segment.end + start, ..segment };
      if !open {
        owned.marks.push(ParaMark { byte: segment.start, piece: owned.shared.len(), max_width: 0.0, min_width: 0.0 });
        open = true;
      }
      let pieces = split_at_regions(segment, |offset| {
        while run_index + 1 < self.runs.len() && run_starts[run_index + 1] <= offset {
          run_index += 1;
        }
        (run_index, run_starts[run_index] + self.runs[run_index].text.len())
      });
      for piece in pieces {
        let run_index = piece.region;
        let hard_break = segment.hard_break && piece.last;
        let (shaped, run) = match self.runs[run_index].atom {
          Some(size) => Self::atom_piece(run_index, size, &self.runs[run_index], hard_break, !piece.first),
          None => {
            // The break characters themselves are not shaped; left alone
            // after a run boundary they belong to the piece before them.
            let text = self.computed_text[piece.start..piece.end].trim_end_matches(layout::is_break_char);
            if text.is_empty() && !piece.first {
              if let Some(prev) = owned.shared.runs.last_mut() {
                prev.hard_break = hard_break;
              }
              continue;
            }
            let Some(shaped) = Self::shape_piece(platform, &styles, run_index, text, hard_break, !piece.first) else {
              Self::close_mark(owned);
              return;
            };
            shaped
          }
        };
        owned.shared.push(shaped, run);
      }
      if segment.hard_break {
        Self::close_mark(owned);
        open = false;
      }
    }
    if open {
      Self::close_mark(owned);
    }
    owned.complete = true;
  }

  // The intrinsic widths of the last mark's paragraph, folded into the
  // running maxima of the marks before it.
  fn close_mark(owned: &mut OwnedCache) {
    let n = owned.marks.len();
    let (max_before, min_before) = match n {
      0 | 1 => (0.0, 0.0),
      _ => (owned.marks[n - 2].max_width, owned.marks[n - 2].min_width),
    };
    let Some(mark) = owned.marks.last_mut() else { return };
    let runs = &owned.shared.runs[mark.piece..];
    mark.max_width = layout::max_intrinsic_width(runs).max(max_before);
    mark.min_width = layout::min_intrinsic_width(runs).max(min_before);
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
  ) -> Option<(ShapedRun, Run)> {
    let metrics = platform.words().metrics(&platform.glyphs(), text, &styles[style], Fallback::Registered)?;
    Some((
      ShapedRun { atom: false, text: text.to_string(), style, split: false },
      Run { metrics, hard_break, glue, float: None, clear: None },
    ))
  }

  // An atom's box as a run: as wide as the box on the line, its whole height
  // above the baseline (bottom on the baseline, HTML's default for inline
  // blocks), nothing to draw.
  fn atom_piece(style: usize, size: Size, run: &TextRun, hard_break: bool, glue: bool) -> (ShapedRun, Run) {
    let metrics = RunMetrics { advance: size.width, ink_width: size.width, ascent: size.height, descent: 0.0 };
    let shaped = ShapedRun { atom: true, text: ATOM_CHAR.to_string(), style, split: false };
    (shaped, Run { metrics, hard_break, glue, float: run.float, clear: run.clear })
  }

  // Re-split the wrap units starting at `units` (first-piece indices into
  // `pieces`) at grapheme boundaries: every grapheme becomes its own wrap
  // unit, trailing whitespace staying with the grapheme before it. Returns
  // the pieces with those units replaced.
  fn split_graphemes(platform: &PlatformContext, styles: &[RunStyle], pieces: &Pieces, units: &[usize]) -> Pieces {
    use unicode_segmentation::UnicodeSegmentation;
    let mut out = Pieces::default();
    let runs = &pieces.runs;
    let mut i = 0;
    while i < runs.len() {
      // An atom is a box: it overflows whole.
      if !units.contains(&i) || pieces.pieces[i].atom {
        out.push(pieces.pieces[i].clone(), runs[i]);
        i += 1;
        continue;
      }
      // The unit: this piece plus the glued ones after it.
      let mut end = i + 1;
      while end < runs.len() && runs[end].glue {
        end += 1;
      }
      for (piece, run) in pieces.pieces[i..end].iter().zip(&runs[i..end]) {
        if piece.atom {
          out.push(piece.clone(), *run);
          continue;
        }
        let mut pending = String::new();
        let flush = |out: &mut Pieces, pending: &mut String| {
          if pending.is_empty() {
            return;
          }
          if let Some((shaped, run)) = Self::shape_piece(platform, styles, piece.style, pending, false, false) {
            out.push(ShapedRun { split: true, ..shaped }, run);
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
        if run.hard_break {
          if let Some(last) = out.runs.last_mut() {
            last.hard_break = true;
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

  // Line layout for `width` from the prepared runs, cached per width: a
  // stale one is broken again from its paragraph, a new one whole. Returns
  // the index into `layouts`. At MAX_CACHED_WIDTHS a stale entry is evicted
  // first, else the oldest.
  pub(super) fn owned_layout(&self, platform: &PlatformContext, owned: &mut OwnedCache, width: f32) -> usize {
    if let Some(i) = owned.layouts.iter().position(|l| l.width == width) {
      if owned.layouts[i].stale_from.is_some() {
        let prev = std::mem::take(&mut owned.layouts[i]);
        owned.layouts[i] = self.break_layout(platform, owned, Some(prev), width);
      }
      return i;
    }
    let fresh = self.break_layout(platform, owned, None, width);
    if owned.layouts.len() >= MAX_CACHED_WIDTHS {
      let evict = owned.layouts.iter().position(|l| l.stale_from.is_some()).unwrap_or(0);
      owned.layouts.remove(evict);
    }
    owned.layouts.push(fresh);
    owned.layouts.len() - 1
  }

  // Break the prepared pieces into lines at `width`, a paragraph at a time:
  // from nothing, or `prev` (a stale layout at this width) taken back to the
  // latest checkpoint at or before its stale paragraph. Pure arithmetic,
  // except that a unit wider than its line is re-split at grapheme
  // boundaries (overflowWrap: anywhere) and its paragraph broken again from
  // the last checkpoint, which shapes the new pieces. Then the textWrap
  // rule: `pretty` re-breaks from the checkpoint before the line above the
  // last, `balance` (within its line limit) breaks whole.
  fn break_layout(
    &self,
    platform: &PlatformContext,
    owned: &OwnedCache,
    prev: Option<OwnedLayout>,
    width: f32,
  ) -> OwnedLayout {
    let align = match self.alignment() {
      TextAlignment::Center => Align::Center,
      TextAlignment::Right => Align::Right,
      TextAlignment::Justify => Align::Justify,
      // LTR only for now, so start is left and end is right.
      TextAlignment::End => Align::Right,
      TextAlignment::Left | TextAlignment::Start => Align::Left,
    };
    let ellipsis = owned.ellipsis.as_ref().map(|(_, run)| run.metrics);
    // Per-line extent: the first line indented by a positive text_indent, the
    // lines after it by a negative one (hanging); a hard break does not start
    // a new "first line", as in CSS.
    let indent = self.text_indent;
    let extent = move |c: LineCursor| {
      let x = match (c.index == 0, indent >= 0.0) {
        (true, true) | (false, false) => indent.abs(),
        _ => 0.0,
      };
      vec![LineExtent { x, width: (width - x).max(0.0) }]
    };
    let max_lines = self.max_lines;
    let extent: &dyn Fn(LineCursor) -> Vec<LineExtent> = &extent;
    let input = inputs(move |runs, cap| BreakInput { runs, extent, align, max_lines, cap });
    let marks = &owned.marks;

    // Where to start: the latest paragraph at or before the stale one that
    // has a checkpoint, with the layout taken back to it; else the first.
    let resume = prev.and_then(|prev| {
      let stale = prev.stale_from?;
      let p = (0..prev.paras.len().min(stale + 1)).rev().find(|&p| prev.paras[p].checkpoint.is_some())?;
      Some((prev, p))
    });
    // The glyph record's side: the record made from the layout, and the
    // lines unchanged since, lowered to every checkpoint broken again from.
    let (made, mut kept) = match &resume {
      Some((prev, _)) => (prev.made.get(), prev.kept.get()),
      None => (0, 0),
    };
    let (mut breaker, mut own, mut first_split, mut paras, start) = match resume {
      Some((prev, p)) => {
        let para = &prev.paras[p];
        let checkpoint = para.checkpoint.expect("found with a checkpoint");
        kept = kept.min(checkpoint.lines);
        // The pieces before paragraph `p` are the cache's unless a paragraph
        // before it was split: then the layout keeps its own up to `p`.
        let first_split = prev.first_split.filter(|&f| f < p);
        let mut own = first_split.and(prev.own);
        if let Some(own) = &mut own {
          own.truncate(para.piece);
        }
        let mut paras = prev.paras;
        paras.truncate(p);
        (LineBreaker::resume(prev.layout, &checkpoint), own, first_split, paras, p)
      }
      None => (LineBreaker::new(), None, None, Vec::new(), 0),
    };
    let mut styles: Option<Vec<RunStyle>> = None;
    let mut last = breaker.checkpoint(max_lines).expect("a paragraph start under the cap");
    for k in start..marks.len() {
      let shared = marks[k].piece..marks.get(k + 1).map_or(owned.shared.len(), |m| m.piece);
      let more_after = k + 1 < marks.len();
      let first = own.as_ref().map_or(shared.start, Pieces::len);
      if let Some(own) = &mut own {
        own.extend_from(&owned.shared, shared.clone());
      }
      let end = first + shared.len();
      let checkpoint = breaker.checkpoint(max_lines);
      if let Some(checkpoint) = checkpoint {
        last = checkpoint;
      }
      paras.push(LayoutPara { piece: first, checkpoint });
      breaker.feed(&input(&own.as_ref().unwrap_or(&owned.shared).runs, None), end, more_after);
      // overflowWrap: anywhere: this paragraph's units wider than their
      // line are split at graphemes, and the stretch from the last
      // checkpoint is fed again. A layout owns its pieces from its first
      // split on.
      if self.overflow_wrap == OverflowWrap::Anywhere {
        let units: Vec<usize> =
          breaker.overflowing()[last.overflowing()..].iter().filter(|&&u| u >= first).map(|&u| u - first).collect();
        if !units.is_empty() {
          let pieces = own.get_or_insert_with(|| {
            let mut copy = Pieces::default();
            copy.extend_from(&owned.shared, 0..end);
            copy
          });
          first_split.get_or_insert(k);
          let styles = styles.get_or_insert_with(|| self.run_styles());
          let tail = pieces.split_off(first);
          pieces.append(Self::split_graphemes(platform, styles, &tail, &units));
          breaker.rewind(&last);
          kept = kept.min(last.lines);
          breaker.feed(&input(&pieces.runs, None), pieces.len(), more_after);
        }
      }
      if breaker.stopped() {
        break;
      }
    }

    let pieces = own.as_ref().unwrap_or(&owned.shared);
    let runs = &pieces.runs[..];
    let mut balanced = None;
    let layout = match self.text_wrap {
      Wrap::Wrap => breaker.finish(&input(runs, None), ellipsis),
      Wrap::Pretty => {
        let greedy = breaker.finish(&input(runs, None), ellipsis);
        match layout::pretty_cap(runs, &greedy) {
          // From the latest checkpoint at or before the capped line (the
          // first paragraph's always is): the lines before it are the
          // greedy ones under any cap.
          Some(cap) => {
            let p = (0..paras.len())
              .rev()
              .find(|&p| paras[p].checkpoint.is_some_and(|c| c.lines <= cap.0))
              .expect("the first paragraph's checkpoint has no lines");
            let checkpoint = paras[p].checkpoint.expect("found with a checkpoint");
            kept = kept.min(checkpoint.lines);
            let shape = Shape::of(&greedy);
            let mut capped = LineBreaker::resume(greedy, &checkpoint);
            capped.feed(&input(runs, Some(cap)), runs.len(), false);
            let next = capped.finish(&input(runs, Some(cap)), ellipsis);
            if layout::pretty_takes(runs, shape, &next) {
              // The checkpoints after it were taken in the greedy break.
              for para in &mut paras[p + 1..] {
                para.checkpoint = None;
              }
              next
            } else {
              let mut again = LineBreaker::resume(next, &checkpoint);
              again.feed(&input(runs, None), runs.len(), false);
              again.finish(&input(runs, None), ellipsis)
            }
          }
          None => greedy,
        }
      }
      Wrap::Balance => {
        let greedy = breaker.finish(&input(runs, None), ellipsis);
        let ok = layout::balanced(&greedy, self.balance_max_lines);
        balanced = Some(ok);
        if ok && greedy.lines.len() >= 2 {
          // Within its line limit a balanced text is broken whole by the
          // balancing steps: only the first paragraph's checkpoint holds.
          for para in paras.iter_mut().skip(1) {
            para.checkpoint = None;
          }
          kept = 0;
          let shape = Shape::of(&greedy);
          let mut best = greedy;
          loop {
            let cap = layout::balance_cap(&best);
            let mut step = LineBreaker::new();
            step.feed(&input(runs, Some((0, cap))), runs.len(), false);
            let next = step.finish(&input(runs, Some((0, cap))), ellipsis);
            if !layout::balance_takes(shape, &next, cap) {
              break best;
            }
            best = next;
          }
        } else {
          greedy
        }
      }
    };
    OwnedLayout {
      width,
      layout,
      own,
      first_split,
      paras,
      stale_from: None,
      balanced,
      made: Cell::new(made),
      kept: Cell::new(kept),
    }
  }
}

/// A piece of a prepared text as a test reads it.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PieceView {
  pub(crate) text: String,
  pub(crate) style: usize,
  pub(crate) atom: bool,
  pub(crate) run: Run,
}

#[cfg(test)]
fn pieces_view(pieces: &Pieces) -> Vec<PieceView> {
  pieces
    .pieces
    .iter()
    .zip(&pieces.runs)
    .map(|(p, run)| PieceView { text: p.text.clone(), style: p.style, atom: p.atom, run: *run })
    .collect()
}

/// A prepared text as a test reads it: the pieces and the paragraph marks
/// (first byte, first piece, running intrinsic widths).
#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(crate) struct CacheView {
  pub(crate) pieces: Vec<PieceView>,
  pub(crate) marks: Vec<(usize, usize, f32, f32)>,
}

/// A line layout as a test reads it: the layout, the layout's own pieces
/// when it split units, and the balance observable.
#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(crate) struct LayoutView {
  pub(crate) layout: Layout,
  pub(crate) own: Option<Vec<PieceView>>,
  pub(crate) balanced: Option<bool>,
}

#[cfg(test)]
impl Text {
  /// The prepared cache, prepared for the current text first.
  pub(crate) fn cache_view(&self, platform: &PlatformContext) -> CacheView {
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(platform, &mut owned);
    CacheView {
      pieces: pieces_view(&owned.shared),
      marks: owned.marks.iter().map(|m| (m.byte, m.piece, m.max_width, m.min_width)).collect(),
    }
  }

  /// The line layout at `width`, asked for as a caller asks.
  pub(crate) fn layout_view(&self, platform: &PlatformContext, width: f32) -> LayoutView {
    let mut owned = self.owned.borrow_mut();
    self.prepare_owned(platform, &mut owned);
    let index = self.owned_layout(platform, &mut owned, width);
    let l = &owned.layouts[index];
    LayoutView { layout: l.layout.clone(), own: l.own.as_ref().map(pieces_view), balanced: l.balanced }
  }

  /// The widths the cache holds line layouts for, and whether each is stale.
  pub(crate) fn cached_widths(&self) -> Vec<(f32, bool)> {
    self.owned.borrow().layouts.iter().map(|l| (l.width, l.stale_from.is_some())).collect()
  }

  /// This text with nothing prepared and nothing drawn: what a text of the
  /// same content and style made fresh would hold.
  pub(crate) fn fresh_copy(&self) -> Text {
    let t = self.clone();
    *t.owned.borrow_mut() = OwnedCache::default();
    t.drop_raster();
    t
  }
}
