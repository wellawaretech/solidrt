// Owned text layout (okf/backlog/text-layout-owned.md): pure arithmetic over
// pre-measured runs, in the shape of pretext's prepare/layout split. The
// shaper (today the glyph engine's, glyphs/shape.rs) supplies RunMetrics
// once; this module segments text into wrap units, breaks lines greedily and
// places runs on baselines. It knows nothing about fonts or the scripting
// engine, so measurement and drawing can be swapped underneath it.
//
// The breaker is a value (`LineBreaker`): it is fed runs a stretch at a
// time, takes a `Checkpoint` at a paragraph start (a run after a hard
// break) where the lines before cannot depend on what follows, rewinds to
// one and finishes. A text whose content changed is broken again from the
// checkpoint of the paragraph the change starts in (shape.rs). `layout`,
// `layout_wrap` and `break_lines` feed every run and finish.
//
// LTR only for now: runs are placed in logical order and "start" is left. Bidi
// levels become an input to `layout` later, not a redesign (see the backlog
// item's Bidi section).

use crate::rendertree::layout::FIT_SLACK;
use unicode_linebreak::{break_property, linebreaks, BreakClass, BreakOpportunity};

/// One wrap unit: a byte range of the source text ending at a UAX #14 break
/// opportunity. Trailing whitespace belongs to the segment before it, so a
/// segment's advance includes the gap that follows it and its ink width does
/// not; a line may end on the ink and let the whitespace hang.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
  pub start: usize,
  pub end: usize,
  /// The break after this segment is mandatory (newline, paragraph separator).
  pub hard_break: bool,
}

/// Whether `c` forces a line break after itself: the UAX #14 mandatory
/// break classes (LF, CR, NEL, and BK: VT, FF, U+2028, U+2029). The one
/// definition of a break character, shared by the segmenter and the shaper
/// (which never shapes them).
pub fn is_break_char(c: char) -> bool {
  matches!(
    break_property(c as u32),
    BreakClass::Mandatory | BreakClass::CarriageReturn | BreakClass::LineFeed | BreakClass::NextLine
  )
}

/// Split `text` at every UAX #14 break opportunity. Never below word level:
/// CJK yields per-ideograph segments because the standard allows breaks
/// there, Latin yields whole words. Empty text yields no segments.
pub fn segments(text: &str) -> Vec<Segment> {
  let mut out = Vec::new();
  let mut start = 0;
  for (end, opportunity) in linebreaks(text) {
    if end == start {
      continue;
    }
    // UAX #14 reports end-of-text as mandatory too; hard_break means the
    // segment ends ON a break character, so a text ending in one ("abc\n")
    // has a hard-broken last segment (the blank line after it is real: an
    // editor sits its caret there) and a text ending in a word does not.
    let hard_break = opportunity == BreakOpportunity::Mandatory && text[start..end].ends_with(is_break_char);
    out.push(Segment { start, end, hard_break });
    start = end;
  }
  out
}

/// What the shaper reports for one run, in layout units (pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunMetrics {
  /// Full advance including trailing whitespace: where the next run starts.
  pub advance: f32,
  /// Advance up to the last inked glyph: what must fit on the line.
  pub ink_width: f32,
  /// Distance from the run's top to its baseline.
  pub ascent: f32,
  /// Distance from the baseline to the run's bottom.
  pub descent: f32,
}

impl RunMetrics {
  fn height(&self) -> f32 {
    self.ascent + self.descent
  }
}

/// Which edge a floated run leaves the flow for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
  Left,
  Right,
}

/// Which earlier floats a run must start below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clear {
  Left,
  Right,
  Both,
}

/// A run to lay out: its metrics plus whether a hard break follows it.
/// `glue` marks a continuation piece of the previous run's wrap unit (a unit
/// that straddles styled runs): no break is allowed before it, and the unit's
/// pieces are fitted on a line together. A `float` run is out of the flow:
/// placed at the top of the line where it occurs (this line if still empty,
/// else the next), against that side of the line's extent, its box (advance
/// by height) excludes itself from every line whose top band overlaps it.
/// A `clear` run starts a new line below every earlier float on that side
/// (a floated run with `clear` goes below them instead of beside).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Run {
  pub metrics: RunMetrics,
  pub hard_break: bool,
  pub glue: bool,
  pub float: Option<Side>,
  pub clear: Option<Clear>,
}

/// Ink width of the wrap unit starting at `first`: the advances of every
/// piece but the last, plus the last piece's ink.
fn unit_ink(runs: &[Run], first: usize) -> f32 {
  let mut width = 0.0;
  let mut i = first;
  loop {
    let next_glued = runs.get(i + 1).is_some_and(|r| r.glue);
    if next_glued {
      width += runs[i].metrics.advance;
      i += 1;
    } else {
      return width + runs[i].metrics.ink_width;
    }
  }
}

/// Horizontal placement of lines within the layout width. `Justify` spreads
/// the slack of every wrapped line over the gaps between its wrap units; the
/// last line and lines ending in a hard break stay left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
  Left,
  Center,
  Right,
  Justify,
}

/// A run's position in the layout: `x`/`y` is the run's top-left, already
/// baseline-aligned within its line, relative to the layout origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedRun {
  pub run: usize,
  pub x: f32,
  pub y: f32,
}

/// Where a line is about to open: `index` counts lines from 0, `y` is the
/// line's top and `height` the height of the run opening it (the line may
/// still grow taller). Asked once per line, as CSS shapes do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineCursor {
  pub index: usize,
  pub y: f32,
  pub height: f32,
}

/// One horizontal span a line may use: its start x within the layout and its
/// width. The extent hook answers a cursor with the line's spans in left to
/// right order (one for a plain column, two around an exclusion in the
/// middle); an empty answer means no room on that line, and the breaker
/// moves down by the cursor's height and asks again, so a hook must leave
/// room below every exclusion. Alignment works inside each span; the
/// intrinsic widths ignore the hook.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineExtent {
  pub x: f32,
  pub width: f32,
}

impl LineExtent {
  /// The whole layout width.
  pub fn full(width: f32) -> Self {
    Self { x: 0.0, width }
  }
}

/// A filled span of a line: the extent it was given plus what went in it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LineSegment {
  pub x: f32,
  pub width: f32,
  /// Ink used from `x`: to the last run's last inked glyph (the full width
  /// when justified).
  pub ink: f32,
  /// Range into `Layout::runs`.
  pub first: usize,
  pub end: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
  pub y: f32,
  pub height: f32,
  /// Baseline offset from the line's top.
  pub ascent: f32,
  /// Range into `Layout::runs`: every segment's runs, in order.
  pub first: usize,
  pub end: usize,
  /// The line's spans in left to right order, as the extent hook gave them;
  /// a segment can be empty when nothing fit in it.
  pub segments: Vec<LineSegment>,
}

impl Line {
  /// Rightmost ink edge over the line's segments, from the layout origin.
  pub fn right_edge(&self) -> f32 {
    self.segments.iter().map(|s| s.x + s.ink).fold(0.0, f32::max)
  }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
  pub lines: Vec<Line>,
  pub runs: Vec<PlacedRun>,
  /// Floated runs, out of the flow: top-left of each, in text order.
  pub floats: Vec<PlacedRun>,
  /// Right edge of the widest line's ink, from the layout origin; floats
  /// count.
  pub width: f32,
  /// Bottom of the last line or the lowest float, whichever is lower.
  pub height: f32,
  /// Runs were dropped because `max_lines` was reached.
  pub truncated: bool,
  /// Where the ellipsis run goes (top-left, baseline-aligned on the last
  /// line) when truncated and an ellipsis was supplied.
  pub ellipsis: Option<(f32, f32)>,
  /// First-piece indices of wrap units whose ink alone exceeds the width;
  /// they overflow their line. The caller may re-split them finer and lay
  /// out again (overflowWrap: anywhere).
  pub overflowing: Vec<usize>,
  /// The boxes of the placed floats, in placement order: what a resumed
  /// break cuts its lines around.
  pub exclusions: Vec<Exclusion>,
  /// The height of the tallest line: the slack the painted box keeps
  /// around the lines for ink that overhangs them.
  pub tallest: f32,
}

/// Greedy line breaking: wrap units (a run plus the glued runs after it) go
/// on the current line while their ink fits in the line's current segment,
/// then in its next segment, then on the next line; `extent` supplies the
/// segments per line (`vec![LineExtent::full(w)]` for a plain column). A unit
/// that fits in no segment of an empty line is placed anyway and overflows.
/// `max_lines` of 0 means unlimited; when it cuts the text short and
/// `ellipsis` gives the metrics of an ellipsis run, the last line's last
/// segment is trimmed until the ellipsis fits and its position is reported.
/// Every run's baseline sits on the line's baseline, across segments, and
/// the line is as tall as its highest ascent plus its deepest descent (the
/// CSS line box of baseline-aligned content): an inline atom, all ascent,
/// beside text that descends makes the line taller than either.
pub fn layout(
  runs: &[Run],
  extent: &dyn Fn(LineCursor) -> Vec<LineExtent>,
  align: Align,
  max_lines: u32,
  ellipsis: Option<RunMetrics>,
) -> Layout {
  layout_capped(runs, extent, align, max_lines, ellipsis, None)
}

/// How lines are chosen beyond greedy fitting (CSS text-wrap). Post-passes
/// over the greedy result, arithmetic only (the rules `balance_cap`,
/// `balance_takes`, `pretty_cap`, `pretty_takes`); both keep the greedy line
/// count and neither applies once `max_lines` truncates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wrap {
  /// Greedy: each line takes as much as fits.
  #[default]
  Wrap,
  /// Even line lengths: the widest line gives up its last unit while the
  /// line count holds, so a two-line heading does not leave a lone word.
  /// Only for a text of a few lines (`BALANCE_MAX_LINES`, `balanced`).
  Balance,
  /// Greedy, except a lone word on the last line pulls a unit down from the
  /// line above when that keeps the count.
  Pretty,
}

/// How many lines a text may have and still be balanced
/// (`Wrap::Balance`): a text whose greedy break has more keeps the greedy
/// break, so a change to a long text is not a whole break per balancing
/// step. Chrome's `kMaxLinesForBalance` (score_line_break_context.h) is the
/// same 6, with no property; here `balanceMaxLines` sets it per text.
pub const BALANCE_MAX_LINES: u32 = 6;

/// What a declared balance line limit must be, in the words every refusal
/// uses (`balance_max_lines_of`, and a binding refusing a value that is no
/// number).
pub const BALANCE_MAX_LINES_RULE: &str = "balanceMaxLines must be a positive integer, Infinity, or null";

/// The one check for a declared balance line limit (a `<text>`'s
/// `balanceMaxLines`, `breakLines`' option), as `layout_wrap` takes it:
/// null (None) is the default `BALANCE_MAX_LINES`, Infinity is no limit
/// (None), a positive integer is the limit. Anything else is refused with
/// `BALANCE_MAX_LINES_RULE`, the value printed as a number reads (`NaN`,
/// `-Infinity` spelled out).
pub fn balance_max_lines_of(value: Option<f64>) -> Result<Option<u32>, String> {
  let Some(value) = value else {
    return Ok(Some(BALANCE_MAX_LINES));
  };
  if value == f64::INFINITY {
    return Ok(None);
  }
  if value >= 1.0 && value.fract() == 0.0 {
    // A limit past any line count a text can reach is no limit.
    return Ok(Some(value.min(u32::MAX as f64) as u32));
  }
  let shown = match value {
    f64::NEG_INFINITY => "-Infinity".to_string(),
    v if v.is_nan() => "NaN".to_string(),
    v => v.to_string(),
  };
  Err(format!("{BALANCE_MAX_LINES_RULE}; got {shown}"))
}

/// `layout` with a wrapping policy. `balance_max_lines` bounds balancing
/// (see `balanced`); None balances at any length.
pub fn layout_wrap(
  runs: &[Run],
  extent: &dyn Fn(LineCursor) -> Vec<LineExtent>,
  align: Align,
  max_lines: u32,
  ellipsis: Option<RunMetrics>,
  wrap: Wrap,
  balance_max_lines: Option<u32>,
) -> Layout {
  let greedy = layout(runs, extent, align, max_lines, ellipsis);
  match wrap {
    Wrap::Wrap => greedy,
    Wrap::Balance => {
      if !balanced(&greedy, balance_max_lines) || greedy.lines.len() < 2 {
        return greedy;
      }
      let shape = Shape::of(&greedy);
      let mut best = greedy;
      loop {
        let cap = balance_cap(&best);
        let next = layout_capped(runs, extent, align, max_lines, ellipsis, Some((0, cap)));
        if !balance_takes(shape, &next, cap) {
          return best;
        }
        best = next;
      }
    }
    Wrap::Pretty => match pretty_cap(runs, &greedy) {
      Some(cap) => {
        let next = layout_capped(runs, extent, align, max_lines, ellipsis, Some(cap));
        if pretty_takes(runs, Shape::of(&greedy), &next) {
          next
        } else {
          greedy
        }
      }
      None => greedy,
    },
  }
}

/// What the wrap rules compare a candidate with: the greedy layout's line
/// count and its overflowing units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
  lines: usize,
  overflowing: usize,
}

impl Shape {
  pub fn of(layout: &Layout) -> Self {
    Self { lines: layout.lines.len(), overflowing: layout.overflowing.len() }
  }
}

// A candidate is acceptable when it changed nothing but where lines break.
fn same_shape(greedy: Shape, candidate: &Layout) -> bool {
  candidate.lines.len() == greedy.lines && candidate.overflowing.len() == greedy.overflowing && !candidate.truncated
}

// The rightmost ink edge over a layout's lines.
fn widest(layout: &Layout) -> f32 {
  layout.lines.iter().map(|l| l.right_edge()).fold(0.0, f32::max)
}

/// Whether a greedy layout is balanced under `Wrap::Balance`: not cut
/// short by `max_lines`, and of at most `limit` lines (None: no limit). A
/// text past the limit keeps its greedy break; a text of one line is
/// balanced as it is. The balancing steps run on a balanced text of two
/// lines or more.
pub fn balanced(greedy: &Layout, limit: Option<u32>) -> bool {
  !greedy.truncated && limit.is_none_or(|n| greedy.lines.len() <= n as usize)
}

/// The balance rule's next cap, from the best layout so far: just under
/// the widest line's ink edge, so that line drops its last unit. Every
/// line is capped (from line 0).
pub fn balance_cap(best: &Layout) -> f32 {
  widest(best)
}

/// Whether a layout made under the balance cap `cap` is taken over the
/// best so far: it keeps the greedy shape and its widest line moved left
/// of the cap. The balancing stops at the first that is not.
pub fn balance_takes(greedy: Shape, next: &Layout, cap: f32) -> bool {
  same_shape(greedy, next) && widest(next) < cap
}

// The number of wrap units on a line (glued pieces count with their unit).
fn units_on(runs: &[Run], layout: &Layout, line: &Line) -> usize {
  layout.runs[line.first..line.end].iter().filter(|p| !runs[p.run].glue).count()
}

/// The pretty rule: a lone unit on the last line of a greedy layout asks
/// for a break with the line above it capped under its own ink edge (that
/// line and the ones after it, `(from_line, x)`), so its last unit joins
/// the lone one. None when the rule does not apply: fewer than two lines,
/// a truncated layout, or a last line of two units or more.
pub fn pretty_cap(runs: &[Run], greedy: &Layout) -> Option<(usize, f32)> {
  let lines = greedy.lines.len();
  if greedy.truncated || lines < 2 || units_on(runs, greedy, &greedy.lines[lines - 1]) != 1 {
    return None;
  }
  Some((lines - 2, greedy.lines[lines - 2].right_edge()))
}

/// Whether the layout made under the pretty cap is taken: it keeps the
/// greedy shape and its last line holds two units or more.
pub fn pretty_takes(runs: &[Run], greedy: Shape, next: &Layout) -> bool {
  same_shape(greedy, next) && next.lines.last().is_some_and(|l| units_on(runs, next, l) >= 2)
}

/// One line of `break_lines`: the runs `first..end` it holds, its top `y`,
/// its ink width (to the last run's last inked glyph), its baseline
/// `ascent` below the top and its `height`, and whether it ended at a hard
/// break rather than by running out of width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrokenLine {
  pub first: usize,
  pub end: usize,
  pub y: f32,
  pub width: f32,
  pub ascent: f32,
  pub height: f32,
  pub hard_break: bool,
}

/// The lines `runs` (in-flow runs only: no floats or clears) break into at
/// `width` under `wrap`: the `<text>` breaker itself on a plain column,
/// left aligned and uncapped, so app-side breaking of a prepared text
/// lands every break where a `<text>` of the same words would. A width of
/// infinity breaks at hard breaks only. `balance_max_lines` bounds
/// balancing as on a `<text>` (`balanced`): past it the lines are the
/// greedy ones, so a result longer than the limit says the text was not
/// balanced.
pub fn break_lines(runs: &[Run], width: f32, wrap: Wrap, balance_max_lines: Option<u32>) -> Vec<BrokenLine> {
  let extent = move |_: LineCursor| vec![LineExtent::full(width)];
  let layout = layout_wrap(runs, &extent, Align::Left, 0, None, wrap, balance_max_lines);
  // No floats and no cap: every run is placed, in order, so the placed
  // ranges are run ranges.
  debug_assert_eq!(layout.runs.len(), runs.len(), "break_lines takes in-flow runs only");
  layout
    .lines
    .iter()
    .map(|line| BrokenLine {
      first: line.first,
      end: line.end,
      y: line.y,
      width: line.right_edge(),
      ascent: line.ascent,
      height: line.height,
      hard_break: line.end > line.first && runs[line.end - 1].hard_break,
    })
    .collect()
}

// `layout` with an optional break cap `(from_line, x)`: on lines with index
// >= from_line a unit only fits while its ink ends left of `x` (from the
// layout origin). Fitting only; alignment and justify still use the real
// extents. Every run fed, then finished.
fn layout_capped(
  runs: &[Run],
  extent: &dyn Fn(LineCursor) -> Vec<LineExtent>,
  align: Align,
  max_lines: u32,
  ellipsis: Option<RunMetrics>,
  cap: Option<(usize, f32)>,
) -> Layout {
  let input = BreakInput { runs, extent, align, max_lines, cap };
  let mut breaker = LineBreaker::new();
  breaker.feed(&input, runs.len(), false);
  breaker.finish(&input, ellipsis)
}

/// A float's box: the lines it overlaps lose `left..right`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exclusion {
  pub left: f32,
  pub right: f32,
  pub top: f32,
  pub bottom: f32,
  pub side: Side,
}

/// What a break reads besides its own state: the runs (`runs[i]` is the
/// run a placed `run: i` names; a feed reads up to its end), the extent
/// hook, the alignment, the line cap (`max_lines`, 0 for none) and the
/// break cap of the pretty and balance rules (see `layout_capped`).
pub struct BreakInput<'r, 'e> {
  pub runs: &'r [Run],
  pub extent: &'e dyn Fn(LineCursor) -> Vec<LineExtent>,
  pub align: Align,
  pub max_lines: u32,
  pub cap: Option<(usize, f32)>,
}

/// The state of a break where the lines before it cannot depend on what
/// follows: the start of a paragraph (a run after a hard break, or the
/// first run) with the open line empty, no float waiting for a line top,
/// and fewer lines closed than the line cap. Counts into the layout's
/// lists, which only grow before it, and the running figures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkpoint {
  /// The next run to feed.
  pub index: usize,
  /// The lines closed.
  pub lines: usize,
  runs: usize,
  floats: usize,
  exclusions: usize,
  overflowing: usize,
  y: f32,
  width: f32,
  tallest: f32,
}

impl Checkpoint {
  /// The overflowing units found before it (`Layout::overflowing`).
  pub fn overflowing(&self) -> usize {
    self.overflowing
  }
}

/// The greedy line breaker as a value (see the file header): the layout so
/// far, the open line and the floats waiting for a line top. Fed runs in
/// order (`feed`), it can take a `Checkpoint` at a paragraph start, rewind
/// to one, and `finish` into the `Layout`. `resume` takes a finished layout
/// back to one of its checkpoints.
#[derive(Clone, Debug, Default)]
pub struct LineBreaker {
  out: Layout,
  // The open line: `first..end` of `out.runs` are on it, `y` its top. Its
  // segments are `extents` (empty until the line's first unit arrives) and
  // `seg` is the one being filled: `seg_first..` of `out.runs` are in it,
  // `pen` is where the next run starts relative to the segment's x and
  // `seg_ink` how far the segment's ink reaches.
  line: Line,
  extents: Vec<LineExtent>,
  seg: usize,
  seg_first: usize,
  seg_ink: f32,
  pen: f32,
  y: f32,
  // The open line's deepest descent below its baseline (its ascent is the
  // line's own `ascent`).
  descent: f32,
  // Float runs waiting for the next line top (their boxes, once placed,
  // are `out.exclusions`).
  pending: Vec<usize>,
  // The next run to feed.
  index: usize,
  // The line cap cut the text short: nothing more is placed.
  stopped: bool,
}

impl LineBreaker {
  /// A break at the first run.
  pub fn new() -> Self {
    Self::default()
  }

  /// A finished `layout` taken back to `checkpoint`, one of the checkpoints
  /// taken while it was made: the lines, runs and floats before it are
  /// kept, the rest is dropped, and the next feed continues from there.
  pub fn resume(layout: Layout, checkpoint: &Checkpoint) -> Self {
    let mut breaker = Self { out: layout, ..Self::default() };
    breaker.rewind(checkpoint);
    breaker
  }

  /// Whether the line cap cut the text short: a later feed places nothing.
  pub fn stopped(&self) -> bool {
    self.stopped
  }

  /// The overflowing units found so far (`Layout::overflowing`).
  pub fn overflowing(&self) -> &[usize] {
    &self.out.overflowing
  }

  /// A checkpoint here, when the break is at a point where the lines
  /// before cannot depend on what follows (see `Checkpoint`); the caller
  /// asks at a paragraph start, under the line cap it feeds with.
  pub fn checkpoint(&self, max_lines: u32) -> Option<Checkpoint> {
    let open_empty = self.line.end == self.line.first && self.extents.is_empty();
    let under_cap = max_lines == 0 || self.out.lines.len() < max_lines as usize;
    (open_empty && self.pending.is_empty() && under_cap && !self.stopped).then_some(Checkpoint {
      index: self.index,
      lines: self.out.lines.len(),
      runs: self.out.runs.len(),
      floats: self.out.floats.len(),
      exclusions: self.out.exclusions.len(),
      overflowing: self.out.overflowing.len(),
      y: self.y,
      width: self.out.width,
      tallest: self.out.tallest,
    })
  }

  /// Back to `checkpoint`, one this break (or the one it resumed) took.
  pub fn rewind(&mut self, checkpoint: &Checkpoint) {
    let c = checkpoint;
    self.out.lines.truncate(c.lines);
    self.out.runs.truncate(c.runs);
    self.out.floats.truncate(c.floats);
    self.out.exclusions.truncate(c.exclusions);
    self.out.overflowing.truncate(c.overflowing);
    self.out.width = c.width;
    self.out.tallest = c.tallest;
    self.out.height = 0.0;
    self.out.truncated = false;
    self.out.ellipsis = None;
    self.line = Line { first: c.runs, end: c.runs, ..Line::default() };
    self.extents.clear();
    self.seg = 0;
    self.seg_first = c.runs;
    self.seg_ink = 0.0;
    self.pen = 0.0;
    self.y = c.y;
    self.descent = 0.0;
    self.pending.clear();
    self.index = c.index;
    self.stopped = false;
  }

  // Whether closing the open line would exceed the line cap: the open line
  // counts.
  fn last_line(&self, max_lines: u32) -> bool {
    max_lines > 0 && self.out.lines.len() as u32 + 1 >= max_lines
  }

  /// Feed the runs from the next one up to `end` (exclusive) of
  /// `input.runs`. `more_after` says whether runs follow `end` in the text
  /// (a later feed): the line cap cuts the text short at a hard break only
  /// when more follows. A unit's glued pieces are fed with it, so `end`
  /// falls between units (a paragraph end always does).
  pub fn feed(&mut self, input: &BreakInput<'_, '_>, end: usize, more_after: bool) {
    let runs = input.runs;
    let max_lines = input.max_lines;
    'runs: while self.index < end && !self.stopped {
      let index = self.index;
      let run = runs[index];
      if let Some(clear) = run.clear {
        if self.line.end > self.line.first {
          if self.last_line(max_lines) {
            self.stop();
            break;
          }
          self.close_line(input, false);
        }
        self.flush_pending(input);
        self.clear(clear);
      }
      if run.float.is_some() {
        // Out of the flow: on this line's top if it is still empty (re-ask its
        // extents so it lands before the segments are cut), else on the next.
        if self.line.end == self.line.first {
          self.extents.clear();
        }
        self.pending.push(index);
        if run.hard_break && self.line.end > self.line.first {
          self.close_line(input, false);
        }
        self.index += 1;
        continue;
      }
      if !run.glue {
        let ink = unit_ink(runs, index);
        let height = run.metrics.height();
        loop {
          let width = self.open(input, height);
          if self.pen + ink <= width + FIT_SLACK && self.under_cap(input, self.pen + ink) {
            break;
          }
          // Does not fit here: try the line's next segment, then the next
          // line if this one has content; an empty line takes it regardless.
          if self.next_segment(input, true) {
            continue;
          }
          if self.line.end == self.line.first {
            self.out.overflowing.push(index);
            break;
          }
          if self.last_line(max_lines) {
            self.stop();
            break 'runs;
          }
          self.close_line(input, true);
        }
      }
      self.place(input, index);
      if run.hard_break {
        let more = index + 1 < end || more_after;
        if more && self.last_line(max_lines) {
          self.stop();
          break;
        }
        self.close_line(input, false);
      }
      self.index += 1;
    }
  }

  // The line cap cut the text short here.
  fn stop(&mut self) {
    self.out.truncated = true;
    self.stopped = true;
  }

  /// The layout: the ellipsis placed when the line cap cut the text short,
  /// the open line closed, the floats still waiting placed below the text
  /// (cut with it past a truncation), and the height.
  pub fn finish(mut self, input: &BreakInput<'_, '_>, ellipsis: Option<RunMetrics>) -> Layout {
    if self.out.truncated {
      if let Some(ell) = ellipsis {
        self.trim_for_ellipsis(input, ell);
      }
    }
    if self.line.end > self.line.first || self.out.ellipsis.is_some() {
      self.close_line(input, false);
    }
    // Floats after the last text land below it; past a truncation they are cut
    // with the text.
    if !self.out.truncated {
      self.flush_pending(input);
    }
    self.out.height = self.y.max(self.out.exclusions.iter().map(|e| e.bottom).fold(0.0, f32::max));
    self.out
  }

  // The current segment's width, opening the line first if needed: asks
  // `extent` with the opening run's `height`, places the floats waiting for
  // this line top against the answer's outer edges, cuts the answer around
  // every float overlapping the line's top band, and skips down past lines
  // with no room: an empty answer, or one a float covers whole. An answer
  // of zero-width extents with no float in the band is taken as it is,
  // since nothing further down can open room and the descent would never
  // end (a text with content laid out against a 0-wide box).
  fn open(&mut self, input: &BreakInput<'_, '_>, height: f32) -> f32 {
    if self.extents.is_empty() {
      let mut segments = loop {
        let extents = (input.extent)(LineCursor { index: self.out.lines.len(), y: self.y, height });
        self.place_pending(input, &extents);
        let segments = self.cut(&extents, height);
        if !segments.is_empty() || height <= 0.0 || (!extents.is_empty() && !self.blocked(height)) {
          break segments;
        }
        self.y += height;
      };
      if segments.is_empty() {
        segments.push(LineExtent { x: 0.0, width: 0.0 });
      }
      self.extents = segments;
      self.seg = 0;
      self.seg_first = self.out.runs.len();
      self.seg_ink = 0.0;
      self.pen = 0.0;
    }
    self.extents[self.seg].width
  }

  // Whether a float overlaps the open line's band at the current y.
  fn blocked(&self, height: f32) -> bool {
    let (top, bottom) = (self.y, self.y + height);
    self.out.exclusions.iter().any(|e| e.top < bottom && e.bottom > top)
  }

  // Whether an ink edge at `pen` in the current segment is left of the break
  // cap, if one applies to the open line.
  fn under_cap(&self, input: &BreakInput<'_, '_>, pen: f32) -> bool {
    match input.cap {
      Some((from, x)) if self.out.lines.len() >= from => self.extents[self.seg].x + pen < x,
      _ => true,
    }
  }

  // Place the waiting floats at the current y without opening a line: asks
  // the hook for the edges with the tallest float's height.
  fn flush_pending(&mut self, input: &BreakInput<'_, '_>) {
    if self.pending.is_empty() {
      return;
    }
    let height = self.pending.iter().map(|&i| input.runs[i].metrics.height()).fold(0.0, f32::max);
    let extents = (input.extent)(LineCursor { index: self.out.lines.len(), y: self.y, height });
    self.place_pending(input, &extents);
    self.extents.clear();
  }

  // Move the (empty) open line down below every float on the cleared side.
  fn clear(&mut self, clear: Clear) {
    let bottom = self
      .out
      .exclusions
      .iter()
      .filter(|e| match clear {
        Clear::Left => e.side == Side::Left,
        Clear::Right => e.side == Side::Right,
        Clear::Both => true,
      })
      .map(|e| e.bottom)
      .fold(self.y, f32::max);
    if bottom > self.y {
      self.y = bottom;
      self.extents.clear();
    }
  }

  // Place the waiting floats at the current y: a left float against the
  // first extent's left edge, a right float against the last extent's right
  // edge, each beside the same-side floats its top band overlaps.
  fn place_pending(&mut self, input: &BreakInput<'_, '_>, extents: &[LineExtent]) {
    let (Some(first), Some(last)) = (extents.first(), extents.last()) else {
      return;
    };
    let (left_edge, right_edge) = (first.x, last.x + last.width);
    for index in std::mem::take(&mut self.pending) {
      let run = input.runs[index];
      let (width, height) = (run.metrics.advance, run.metrics.height());
      let (top, bottom) = (self.y, self.y + height);
      let side = run.float.unwrap_or(Side::Left);
      let overlapping = self.out.exclusions.iter().filter(|e| e.side == side && e.top < bottom && e.bottom > top);
      let x = match side {
        Side::Left => overlapping.map(|e| e.right).fold(left_edge, f32::max),
        Side::Right => overlapping.map(|e| e.left).fold(right_edge, f32::min) - width,
      };
      self.out.exclusions.push(Exclusion { left: x, right: x + width, top, bottom, side });
      self.out.floats.push(PlacedRun { run: index, x, y: top });
      self.out.width = self.out.width.max(x + width);
    }
  }

  // The extents minus every float overlapping the band `y..y+height`.
  fn cut(&self, extents: &[LineExtent], height: f32) -> Vec<LineExtent> {
    let (top, bottom) = (self.y, self.y + height);
    let mut cuts: Vec<(f32, f32)> =
      self.out.exclusions.iter().filter(|e| e.top < bottom && e.bottom > top).map(|e| (e.left, e.right)).collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for e in extents {
      let (mut x, end) = (e.x, e.x + e.width);
      for &(left, right) in &cuts {
        if right <= x || left >= end {
          continue;
        }
        if left > x {
          out.push(LineExtent { x, width: left - x });
        }
        x = x.max(right);
      }
      if end > x {
        out.push(LineExtent { x, width: end - x });
      }
    }
    out
  }

  fn place(&mut self, input: &BreakInput<'_, '_>, index: usize) {
    let run = &input.runs[index];
    self.open(input, run.metrics.height());
    self.out.runs.push(PlacedRun { run: index, x: self.pen, y: 0.0 });
    self.line.end = self.out.runs.len();
    self.seg_ink = self.pen + run.metrics.ink_width;
    self.line.ascent = self.line.ascent.max(run.metrics.ascent);
    self.descent = self.descent.max(run.metrics.descent);
    self.line.height = self.line.ascent + self.descent;
    self.pen += run.metrics.advance;
  }

  // Move to the line's next segment, closing the current one; false when
  // the current segment is the line's last.
  fn next_segment(&mut self, input: &BreakInput<'_, '_>, wrapped: bool) -> bool {
    if self.seg + 1 >= self.extents.len() {
      return false;
    }
    self.close_segment(input, wrapped);
    self.seg += 1;
    self.seg_first = self.out.runs.len();
    self.seg_ink = 0.0;
    self.pen = 0.0;
    true
  }

  // Close the current segment: align its runs within its extent (justify
  // only when text overflowed it), and record it on the line. Run y is the
  // line's business, settled at close_line.
  fn close_segment(&mut self, input: &BreakInput<'_, '_>, wrapped: bool) {
    let e = self.extents[self.seg];
    let slack = (e.width - self.seg_ink).max(0.0);
    let offset = match input.align {
      Align::Left | Align::Justify => 0.0,
      Align::Center => slack / 2.0,
      Align::Right => slack,
    };
    let (first, end) = (self.seg_first, self.out.runs.len());
    let mut justify_step = 0.0;
    if input.align == Align::Justify && wrapped {
      let units = self.out.runs[first..end].iter().filter(|p| !input.runs[p.run].glue).count();
      if units > 1 {
        justify_step = slack / (units - 1) as f32;
      }
    }
    let mut unit = 0usize;
    for (i, placed) in self.out.runs[first..end].iter_mut().enumerate() {
      if i > 0 && !input.runs[placed.run].glue {
        unit += 1;
      }
      placed.x += e.x + offset + justify_step * unit as f32;
    }
    if let Some((x, _)) = &mut self.out.ellipsis {
      // The ellipsis sits in this (last) segment: `x` holds its pen until now.
      *x += e.x + offset;
    }
    let ink = if justify_step > 0.0 { e.width } else { self.seg_ink };
    self.out.width = self.out.width.max(e.x + ink);
    self.line.segments.push(LineSegment { x: e.x, width: e.width, ink, first, end });
  }

  // Close the open line: close its last segment, settle every run's y on the
  // baseline, and start the next line.
  fn close_line(&mut self, input: &BreakInput<'_, '_>, wrapped: bool) {
    self.close_segment(input, wrapped);
    let (first, end) = (self.line.first, self.line.end);
    for placed in &mut self.out.runs[first..end] {
      placed.y = self.y + self.line.ascent - input.runs[placed.run].metrics.ascent;
    }
    if let Some((_, y)) = &mut self.out.ellipsis {
      // `y` held the ellipsis run's ascent until now.
      *y = self.y + self.line.ascent - *y;
    }
    self.line.y = self.y;
    self.y += self.line.height;
    self.out.tallest = self.out.tallest.max(self.line.height);
    let next = Line { first: self.out.runs.len(), end: self.out.runs.len(), ..Line::default() };
    self.descent = 0.0;
    self.out.lines.push(std::mem::replace(&mut self.line, next));
    self.extents.clear();
    self.pen = 0.0;
    crate::rendertree::counters::note_line_broken();
  }

  // Drop runs from the end of the open line's current segment until the
  // ellipsis fits after the last one's ink, then reserve its slot. A segment
  // that cannot fit even the ellipsis alone keeps just the ellipsis.
  fn trim_for_ellipsis(&mut self, input: &BreakInput<'_, '_>, ell: RunMetrics) {
    let width = self.open(input, ell.height());
    let mut ell_x = 0.0;
    while self.line.end > self.seg_first {
      let placed = self.out.runs[self.line.end - 1];
      ell_x = placed.x + input.runs[placed.run].metrics.ink_width;
      if ell_x + ell.ink_width <= width + FIT_SLACK {
        break;
      }
      self.out.runs.pop();
      self.line.end -= 1;
      ell_x = 0.0;
    }
    // Recompute the line box from what remains plus the ellipsis.
    let mut ascent = ell.ascent;
    let mut descent = ell.descent;
    for placed in &self.out.runs[self.line.first..self.line.end] {
      let m = input.runs[placed.run].metrics;
      ascent = ascent.max(m.ascent);
      descent = descent.max(m.descent);
    }
    self.line.ascent = ascent;
    self.descent = descent;
    self.line.height = ascent + descent;
    self.seg_ink = ell_x + ell.ink_width;
    self.out.ellipsis = Some((ell_x, ell.ascent));
  }
}

/// Width the runs take with no wrapping at all: the widest hard-broken line.
pub fn max_intrinsic_width(runs: &[Run]) -> f32 {
  let mut widest = 0.0f32;
  let mut pen = 0.0f32;
  let mut ink = 0.0f32;
  for run in runs {
    ink = pen + run.metrics.ink_width;
    pen += run.metrics.advance;
    if run.hard_break {
      widest = widest.max(ink);
      pen = 0.0;
      ink = 0.0;
    }
  }
  widest.max(ink)
}

/// Narrowest width that breaks nowhere inside a wrap unit: the widest unit's
/// ink.
pub fn min_intrinsic_width(runs: &[Run]) -> f32 {
  (0..runs.len()).filter(|&i| !runs[i].glue).fold(0.0f32, |w, i| w.max(unit_ink(runs, i)))
}
