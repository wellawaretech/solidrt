// A content change to a `<text>` prepares and breaks again from the last
// paragraph that starts before the change (rendertree/text/shape.rs
// prepare_owned, break_layout): every case here ends equal to a text of
// the final content made fresh, at every width asked for, and an append
// costs its last paragraph plus what was added.
use crate::renderer::{Point, Rect, Size};
use crate::rendertree::counters;
use crate::rendertree::text::layout::{Clear, Side, Wrap};
use crate::rendertree::text::{OverflowWrap, RunOverrides, Text, TextOverflow, TextRun, ATOM_CHAR};
use crate::rendertree::{Bounded, Measurable, MeasureContext, PlatformContext};
use std::sync::Arc;
use taffy::{AvailableSpace, Size as TaffySize};

// The size every text here shapes at.
const FONT_SIZE: f32 = 16.0;
// The widths a text is asked for: a narrow column and a wide one.
const NARROW: f32 = 120.0;
const WIDE: f32 = 300.0;
// Words per paragraph of the balanced text the appends grow.
const BALANCE_PARAGRAPH_WORDS: usize = 4;
// Paragraphs of the long text and words per paragraph.
const PARAGRAPHS: usize = 12;
const PARAGRAPH_WORDS: usize = 30;
// The words the long text is made of, in turn.
const WORDS: [&str; 8] = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"];
// The random texts of the segmentation check: an LCG over a character set.
const LCG_MUL: u64 = 6_364_136_223_846_793_005;
const LCG_ADD: u64 = 1_442_695_040_888_963_407;
const LCG_SHIFT: u32 = 33;
const RANDOM_TEXTS: u64 = 12;
const RANDOM_CHARS: usize = 24;
// Every kind of break and joiner UAX #14 treats apart: CR, LF, CRLF, NEL,
// U+2028, U+2029, space, NBSP, quotes of both kinds, a hyphen, digits and
// punctuation, ideographs, regional indicators, combining marks and ZWJ.
const RANDOM_ALPHABET: [&str; 24] = [
  "\r",
  "\n",
  "\r\n",
  "\u{85}",
  "\u{2028}",
  "\u{2029}",
  " ",
  "\u{a0}",
  "\"",
  "'",
  "\u{201c}",
  "\u{201d}",
  "-",
  "1",
  "2",
  ".",
  ",",
  "\u{4f60}",
  "\u{597d}",
  "\u{1f1f3}",
  "\u{1f1f1}",
  "\u{301}",
  "\u{200d}",
  "ab",
];

// A Context with no raster thread behind it: measuring never sends one.
fn headless() -> crate::Context {
  let stats = Arc::new(crate::raster::RasterStats::new());
  let (tx, _rx) = std::sync::mpsc::channel();
  crate::Context::new(crate::raster::RasterSender::new(tx, stats.clone()), stats, None)
}

struct Probe {
  platform: PlatformContext,
  alloy: crate::Context,
}

impl Probe {
  fn new() -> Self {
    Self { platform: super::text_platform(), alloy: headless() }
  }

  fn measure(&self, t: &Text, width: Option<f32>, available: AvailableSpace) -> Size {
    let ctx = MeasureContext {
      platform: &self.platform,
      alloy: &self.alloy,
      known: TaffySize { width, height: None },
      available: TaffySize { width: available, height: AvailableSpace::MaxContent },
    };
    t.measure(&ctx)
  }

  // The text laid out at `width` as taffy asks for it.
  fn at(&self, t: &Text, width: f32) -> Size {
    self.measure(t, Some(width), AvailableSpace::Definite(width))
  }

  // The text equals a fresh text of its content at every width in
  // `widths`, and in its pieces, marks and intrinsic widths.
  fn same_as_fresh(&self, t: &Text, widths: &[f32], what: &str) {
    let fresh = t.fresh_copy();
    for &w in widths {
      assert_eq!(t.layout_view(&self.platform, w), fresh.layout_view(&self.platform, w), "{what}: layout at {w}");
    }
    assert_eq!(t.cache_view(&self.platform), fresh.cache_view(&self.platform), "{what}: pieces and marks");
    for available in [AvailableSpace::MinContent, AvailableSpace::MaxContent] {
      assert_eq!(self.measure(t, None, available), self.measure(&fresh, None, available), "{what}: {available:?}");
    }
  }
}

fn text(content: &str) -> Text {
  let mut t = Text::default();
  t.font_size = FONT_SIZE;
  t.set_plain_text(content.to_string());
  t
}

fn long_text() -> String {
  let mut paragraphs = Vec::new();
  for p in 0..PARAGRAPHS {
    let words: Vec<&str> = (0..PARAGRAPH_WORDS).map(|w| WORDS[(p + w) % WORDS.len()]).collect();
    paragraphs.push(words.join(" "));
  }
  paragraphs.join("\n")
}

// What a change cost: lines broken and words looked up.
fn cost() -> (u32, u32) {
  let c = counters::take();
  (c.lines_broken, c.word_hits + c.word_shapes)
}

// An append to the last paragraph breaks and prepares that paragraph and
// the addition, not the text.
#[test]
fn an_append_costs_the_last_paragraph() {
  let probe = Probe::new();
  let mut content = long_text();
  let mut t = text(&content);
  probe.at(&t, WIDE);
  for addition in [" iota", " kappa lambda", " mu"] {
    content.push_str(addition);
    t.set_plain_text(content.clone());
    cost();
    probe.at(&t, WIDE);
    let (lines, words) = cost();
    let paragraph = text(content.rsplit('\n').next().expect("a paragraph"));
    probe.at(&paragraph, WIDE);
    let (paragraph_lines, paragraph_words) = cost();
    assert!(lines <= paragraph_lines, "lines broken {lines}, the last paragraph's {paragraph_lines}");
    assert!(words <= paragraph_words, "words looked up {words}, the last paragraph's {paragraph_words}");
    probe.same_as_fresh(&t, &[WIDE], addition);
  }
}

// Appends at every kind of paragraph edge: after a trailing newline, "\r"
// then "\n", an append that adds paragraphs, a deletion at the end, an
// edit in a middle paragraph and in the first.
#[test]
fn edits_at_paragraph_edges_equal_a_fresh_text() {
  let probe = Probe::new();
  let base = long_text();
  let middle = base.find('\n').map(|i| i + base[i + 1..].find('\n').expect("a third paragraph") / 2);
  let steps: Vec<(&str, String)> = vec![
    ("trailing newline", format!("{base}\n")),
    ("after the newline", format!("{base}\nnext")),
    ("a carriage return", format!("{base}\nnext\r")),
    ("its line feed", format!("{base}\nnext\r\nmore")),
    ("paragraphs added", format!("{base}\nnext\r\nmore\none\ntwo three\n\nfour")),
    ("a deletion at the end", format!("{base}\nnext\r\nmore\none\ntwo")),
    ("an edit in the middle", {
      let mut s = base.clone();
      s.insert_str(middle.expect("a middle"), "inserted words ");
      s
    }),
    ("an edit in the first paragraph", format!("Changed {base}")),
  ];
  let mut t = text(&base);
  probe.at(&t, NARROW);
  probe.at(&t, WIDE);
  for (what, content) in steps {
    t.set_plain_text(content);
    probe.same_as_fresh(&t, &[NARROW, WIDE], what);
  }
}

struct Lcg(u64);

impl Lcg {
  fn next(&mut self) -> usize {
    self.0 = self.0.wrapping_mul(LCG_MUL).wrapping_add(LCG_ADD);
    (self.0 >> LCG_SHIFT) as usize
  }
}

// Segmentation from a paragraph start is segmentation of the whole text:
// random texts over every break kind, each split point an append.
#[test]
fn incremental_segmentation_equals_the_segmenter() {
  let probe = Probe::new();
  for seed in 0..RANDOM_TEXTS {
    let mut rng = Lcg(seed);
    let content: String = (0..RANDOM_CHARS).map(|_| RANDOM_ALPHABET[rng.next() % RANDOM_ALPHABET.len()]).collect();
    for (split, _) in content.char_indices().skip(1) {
      let mut t = text(&content[..split]);
      probe.at(&t, NARROW);
      t.set_plain_text(content.clone());
      probe.same_as_fresh(&t, &[NARROW], &format!("seed {seed} split {split} of {content:?}"));
    }
  }
}

fn run(text: &str, node: u64) -> TextRun {
  TextRun { text: text.to_string(), node, ..TextRun::default() }
}

fn set_runs(t: &mut Text, runs: Vec<TextRun>) {
  t.computed_text = runs.iter().map(|r| r.text.as_str()).collect();
  t.runs = runs;
}

// Several runs: a difference in a later run, a run added, a run removed, a
// span's font size changed in the middle and an atom's box changed restart
// at their paragraph; a paint-only change keeps everything.
#[test]
fn run_changes_restart_at_their_paragraph() {
  let probe = Probe::new();
  let base = long_text();
  let atom = |size: Size| TextRun { text: ATOM_CHAR.to_string(), node: 9, atom: Some(size), ..TextRun::default() };
  let big = RunOverrides { font_size: Some(FONT_SIZE * 2.0), ..RunOverrides::default() };
  let red = RunOverrides { paint: Some(crate::rendertree::PaintState::default()), ..RunOverrides::default() };
  let mut t = text("");
  set_runs(&mut t, vec![run(&base, 1), run(" tail", 2)]);
  probe.at(&t, WIDE);
  let steps: Vec<(&str, Vec<TextRun>)> = vec![
    ("a later run", vec![run(&base, 1), run(" tail grows", 2)]),
    ("a run added", vec![run(&base, 1), run(" tail grows", 2), run("\nnew", 3)]),
    ("an atom added", vec![run(&base, 1), run(" tail grows", 2), atom(Size::new(10.0, 10.0)), run(" end", 4)]),
    ("an atom's box", vec![run(&base, 1), run(" tail grows", 2), atom(Size::new(30.0, 12.0)), run(" end", 4)]),
    ("a run removed", vec![run(&base, 1), run(" tail grows", 2)]),
    ("a font size in the middle", vec![run(&base[..40], 1), TextRun { overrides: big, ..run(&base[40..], 5) }]),
  ];
  for (what, runs) in steps {
    set_runs(&mut t, runs);
    probe.same_as_fresh(&t, &[WIDE], what);
  }
  let generation = t.shaping_generation();
  let mut runs = t.runs.clone();
  runs[0].overrides = runs[0].overrides.layer(&red);
  set_runs(&mut t, runs);
  cost();
  probe.at(&t, WIDE);
  assert_eq!(cost(), (0, 0), "a paint change breaks and shapes nothing");
  assert_eq!(t.shaping_generation(), generation);
}

// Widths: a second width asked for only after two appends, the intrinsic
// widths after appends, a new width after appends, and a font size change,
// which prepares whole.
#[test]
fn widths_after_appends_equal_a_fresh_text() {
  let probe = Probe::new();
  let mut content = long_text();
  let mut t = text(&content);
  probe.at(&t, WIDE);
  probe.at(&t, NARROW);
  for addition in [" one", " two\nthree"] {
    content.push_str(addition);
    t.set_plain_text(content.clone());
    probe.at(&t, WIDE);
  }
  assert!(t.cached_widths().contains(&(NARROW, true)), "the narrow layout waits, stale");
  probe.same_as_fresh(&t, &[NARROW, WIDE, WIDE / 2.0], "after two appends");
  t.font_size = FONT_SIZE + 1.0;
  cost();
  probe.at(&t, WIDE);
  let (lines, _) = cost();
  assert_eq!(lines as usize, t.layout_view(&probe.platform, WIDE).layout.lines.len(), "a font change breaks whole");
  probe.same_as_fresh(&t, &[WIDE], "a font size change");
}

// overflowWrap: a unit too long for its line in an early paragraph with
// appends after it, one arriving in an append, and `normal`, which keeps
// it whole.
#[test]
fn overflow_wrap_after_appends_equals_a_fresh_text() {
  let probe = Probe::new();
  let long_word = "Supercalifragilisticexpialidocious".repeat(2);
  for wrap in [OverflowWrap::Anywhere, OverflowWrap::Normal] {
    let mut content = format!("{long_word} first\n{}", long_text());
    let mut t = text(&content);
    t.overflow_wrap = wrap;
    probe.at(&t, NARROW);
    for addition in [" more", " words\nand", &format!(" {long_word}"), " after"] {
      content.push_str(addition);
      t.set_plain_text(content.clone());
      probe.same_as_fresh(&t, &[NARROW], &format!("{wrap:?} {addition}"));
    }
    let view = t.layout_view(&probe.platform, NARROW);
    assert_eq!(view.own.is_some(), wrap == OverflowWrap::Anywhere, "{wrap:?}: split pieces");
  }
}

// textWrap: pretty over a run of appends (one starting a paragraph after
// an adjusted one), balance growing across its line limit by appends
// (balanced, then greedy and resumed), and balance with no limit.
#[test]
fn text_wrap_after_appends_equals_a_fresh_text() {
  let probe = Probe::new();
  let mut content = String::from("one two three four");
  let mut t = text(&content);
  t.text_wrap = Wrap::Pretty;
  probe.at(&t, NARROW);
  for addition in [" five", " six", " seven", "\neight", " nine ten", " eleven"] {
    content.push_str(addition);
    t.set_plain_text(content.clone());
    probe.same_as_fresh(&t, &[NARROW], &format!("pretty {addition}"));
  }
  for limit in [Some(crate::rendertree::text::layout::BALANCE_MAX_LINES), None] {
    let mut content = String::from("one two three");
    let mut t = text(&content);
    t.text_wrap = Wrap::Balance;
    t.balance_max_lines = limit;
    probe.at(&t, NARROW);
    let mut seen = Vec::new();
    for i in 0..PARAGRAPH_WORDS {
      // A short paragraph every few words: past the limit an append
      // breaks the last one again, not the text.
      let separator = if i % BALANCE_PARAGRAPH_WORDS == 0 { "\n" } else { " " };
      content.push_str(&format!("{separator}{}", WORDS[i % WORDS.len()]));
      t.set_plain_text(content.clone());
      cost();
      probe.at(&t, NARROW);
      let (lines, _) = cost();
      let view = t.layout_view(&probe.platform, NARROW);
      // The append that crosses the limit breaks whole (a balanced layout
      // keeps no checkpoint past its first paragraph); past it an append
      // resumes.
      if view.balanced == Some(false) && seen.last() == Some(&Some(false)) {
        assert!(lines < view.layout.lines.len() as u32, "past the limit an append resumes: {lines} lines broken");
      }
      seen.push(view.balanced);
      probe.same_as_fresh(&t, &[NARROW], &format!("balance {limit:?} word {i}"));
    }
    assert!(seen.contains(&Some(true)));
    assert_eq!(seen.contains(&Some(false)), limit.is_some(), "{limit:?}: {seen:?}");
  }
}

// maxLines with an ellipsis: appends before the cap, across it and past it.
#[test]
fn max_lines_after_appends_equals_a_fresh_text() {
  let probe = Probe::new();
  let mut content = String::from("one");
  let mut t = text(&content);
  t.max_lines = 3;
  t.text_overflow = TextOverflow::Ellipsis("\u{2026}".to_string());
  probe.at(&t, NARROW);
  for i in 0..PARAGRAPH_WORDS {
    let addition = if i % 7 == 6 { "\nnew".to_string() } else { format!(" {}", WORDS[i % WORDS.len()]) };
    content.push_str(&addition);
    t.set_plain_text(content.clone());
    probe.same_as_fresh(&t, &[NARROW], &format!("max lines word {i}"));
  }
  assert!(t.layout_view(&probe.platform, NARROW).layout.truncated);
}

// Floats and clears in the text, appends after them.
#[test]
fn floats_after_appends_equal_a_fresh_text() {
  let probe = Probe::new();
  let float = |side, node| TextRun {
    text: ATOM_CHAR.to_string(),
    node,
    atom: Some(Size::new(40.0, 50.0)),
    float: Some(side),
    ..TextRun::default()
  };
  let cleared = TextRun { clear: Some(Clear::Both), ..run("cleared", 4) };
  let mut tail = String::from(" start");
  let mut t = text("");
  let runs = |tail: &str| {
    vec![
      run("lead ", 1),
      float(Side::Left, 2),
      run(&long_text(), 3),
      cleared.clone(),
      float(Side::Right, 5),
      run(tail, 6),
    ]
  };
  set_runs(&mut t, runs(&tail));
  probe.at(&t, WIDE);
  for addition in [" one", " two\nthree", " four five six seven eight"] {
    tail.push_str(addition);
    set_runs(&mut t, runs(&tail));
    probe.same_as_fresh(&t, &[WIDE, NARROW], addition);
  }
}

// hit_run and detached_bounds read only a layout of the current text: a
// stale one in the list is skipped.
#[test]
fn hit_and_bounds_skip_a_stale_layout() {
  let probe = Probe::new();
  let mut t = text(&long_text());
  t.w = Some(WIDE);
  let content = Rect::new(Point::zero(), Size::new(WIDE, 1000.0));
  probe.at(&t, NARROW);
  t.cache_view(&probe.platform);
  t.layout_view(&probe.platform, WIDE);
  assert!(t.hit_run(Point::new(5.0, 5.0), content).is_some());
  t.set_plain_text(format!("{} more", long_text()));
  t.cache_view(&probe.platform);
  assert!(t.cached_widths().iter().all(|&(_, stale)| stale));
  assert_eq!(t.hit_run(Point::new(5.0, 5.0), content), None, "the only layout at the width is stale");
  assert_eq!(t.detached_bounds(content.size), t.local_bounds(content.size));
  t.layout_view(&probe.platform, WIDE);
  assert!(t.hit_run(Point::new(5.0, 5.0), content).is_some());
}

// Seeded edits of every kind on texts of every option: after each edit, at
// the widths asked for, the text equals a fresh text of its content (the
// layout, the balance observable, whether the layout split pieces of its
// own, and the prepared pieces), and the paragraph driver equals the
// breaker run over the whole text.

// Seeds of each property check, and edits per seed.
const PROPERTY_SEEDS: u64 = 160;
const PROPERTY_STEPS: usize = 10;
// The widths the property checks ask for.
const PROPERTY_WIDTHS: [f32; 6] = [40.0, 90.0, 120.0, 200.0, 300.0, 520.0];
// The tokens texts are made of: words, punctuation, quotes, digits, a unit
// too wide for any line, and every kind of break.
const TOKENS: [&str; 16] = [
  "alpha ",
  "be ",
  "gamma-delta ",
  "\n",
  "\n",
  "\r",
  "x ",
  "supercalifragilisticexpialidocious_and_a_long_tail ",
  "eta, ",
  "\"theta\" ",
  "12,5 ",
  "i ",
  "\u{2028}",
  "  ",
  "omicron ",
  "pi\n",
];

impl Lcg {
  fn below(&mut self, n: usize) -> usize {
    self.next() % n
  }

  fn pick<T: Copy>(&mut self, items: &[T]) -> T {
    items[self.below(items.len())]
  }
}

fn tokens(rng: &mut Lcg, most: usize) -> String {
  (0..1 + rng.below(most)).map(|_| rng.pick(&TOKENS)).collect()
}

// Runs of text, some in a larger size, and with `atoms` inline boxes, some
// floated, some clearing.
fn random_text_runs(rng: &mut Lcg, atoms: bool) -> Vec<TextRun> {
  let mut out = Vec::new();
  for i in 0..1 + rng.below(4) {
    let node = 10 + i as u64 * 3;
    out.push(run(&tokens(rng, 30), node));
    if rng.below(3) == 0 {
      let big = RunOverrides { font_size: Some(FONT_SIZE * 1.5), ..RunOverrides::default() };
      out.push(TextRun { overrides: big, ..run(&tokens(rng, 6), node + 1) });
    }
    if atoms && rng.below(2) == 0 {
      out.push(TextRun {
        text: ATOM_CHAR.to_string(),
        node: node + 2,
        atom: Some(Size::new(20.0 + rng.below(60) as f32, 10.0 + rng.below(40) as f32)),
        float: [Some(Side::Left), Some(Side::Right), None, None][rng.below(4)],
        clear: (rng.below(4) == 0).then_some(Clear::Both),
        ..TextRun::default()
      });
    }
  }
  out
}

fn floor_char(s: &str, at: usize) -> usize {
  let mut at = at.min(s.len());
  while !s.is_char_boundary(at) {
    at -= 1;
  }
  at
}

// One edit: an append to the last text run (the common case), a deletion
// at its end, an insertion or a deletion in the middle, a run added or
// removed, an atom's box changed.
fn random_edit(rng: &mut Lcg, runs: &mut Vec<TextRun>) {
  let texts: Vec<usize> = (0..runs.len()).filter(|&i| runs[i].atom.is_none()).collect();
  let last = *texts.last().expect("a text run");
  match rng.below(10) {
    0..=3 => {
      let add = tokens(rng, 4);
      runs[last].text.push_str(&add);
    }
    4 => {
      let len = runs[last].text.len();
      let keep = floor_char(&runs[last].text, len.saturating_sub(1 + rng.below(12)));
      runs[last].text.truncate(keep);
    }
    5 => {
      let i = rng.pick(&texts);
      let at = floor_char(&runs[i].text, rng.below(runs[i].text.len() + 1));
      let add = tokens(rng, 3);
      runs[i].text.insert_str(at, &add);
    }
    6 => {
      let i = rng.pick(&texts);
      let a = floor_char(&runs[i].text, rng.below(runs[i].text.len() + 1));
      let b = floor_char(&runs[i].text, a + rng.below(10));
      runs[i].text.replace_range(a..b, "");
    }
    7 => {
      let at = rng.below(runs.len() + 1);
      let node = 100 + rng.below(1000) as u64;
      runs.insert(at, run(&tokens(rng, 5), node));
    }
    8 if texts.len() > 1 => {
      runs.remove(rng.below(runs.len()));
    }
    _ => match runs.iter_mut().find(|r| r.atom.is_some()) {
      Some(atom) => atom.atom = Some(Size::new(10.0 + rng.below(90) as f32, 8.0 + rng.below(50) as f32)),
      None => runs[last].text.push_str("\nmore words here "),
    },
  }
  runs.retain(|r| !r.text.is_empty());
  if runs.iter().all(|r| r.atom.is_some()) {
    runs.push(run("seed ", 7));
  }
}

// A text of random options: line cap and ellipsis, overflow wrap, wrap
// rule and balance limit, indent and alignment.
fn random_text(rng: &mut Lcg) -> Text {
  use crate::rendertree::text::TextAlignment;
  let mut t = text("");
  t.max_lines = rng.pick(&[0, 0, 0, 2, 5, 9]);
  if rng.below(2) == 0 {
    t.text_overflow = TextOverflow::Ellipsis("...".to_string());
  }
  t.overflow_wrap = rng.pick(&[OverflowWrap::Anywhere, OverflowWrap::Anywhere, OverflowWrap::Normal]);
  t.text_wrap = rng.pick(&[Wrap::Wrap, Wrap::Wrap, Wrap::Pretty, Wrap::Balance]);
  t.balance_max_lines = rng.pick(&[Some(6), Some(3), None]);
  t.text_indent = rng.pick(&[0.0, 0.0, 24.0, -24.0]);
  t.text_alignment =
    rng.pick(&[None, None, Some(TextAlignment::Center), Some(TextAlignment::Right), Some(TextAlignment::Justify)]);
  t
}

fn incremental_equals_fresh(seeds: std::ops::Range<u64>, atoms: bool) {
  let probe = Probe::new();
  for seed in seeds {
    let mut rng = Lcg(seed);
    let mut t = random_text(&mut rng);
    let mut runs = random_text_runs(&mut rng, atoms);
    set_runs(&mut t, runs.clone());
    probe.at(&t, rng.pick(&PROPERTY_WIDTHS));
    for step in 0..PROPERTY_STEPS {
      random_edit(&mut rng, &mut runs);
      set_runs(&mut t, runs.clone());
      for _ in 0..1 + rng.below(3) {
        let width = rng.pick(&PROPERTY_WIDTHS);
        let fresh = t.fresh_copy();
        let what = format!("seed {seed} step {step} width {width} text {:?}", t.computed_text);
        assert_eq!(t.layout_view(&probe.platform, width), fresh.layout_view(&probe.platform, width), "{what}");
        assert_eq!(t.cache_view(&probe.platform), fresh.cache_view(&probe.platform), "{what}");
      }
    }
  }
}

#[test]
fn seeded_edits_equal_a_fresh_text() {
  incremental_equals_fresh(0..PROPERTY_SEEDS, false);
}

#[test]
fn seeded_edits_with_atoms_equal_a_fresh_text() {
  incremental_equals_fresh(PROPERTY_SEEDS..2 * PROPERTY_SEEDS, true);
}

// Where no unit is re-split, the paragraph driver lays out what the
// breaker over the whole text does (layout_wrap, what breakLines runs).
#[test]
fn the_paragraph_driver_equals_the_whole_break() {
  use crate::rendertree::text::layout::{layout_wrap, Align, LineCursor, LineExtent, Run};
  use crate::rendertree::text::TextAlignment;
  let probe = Probe::new();
  for seed in 0..PROPERTY_SEEDS {
    let mut rng = Lcg(seed);
    let mut t = random_text(&mut rng);
    t.overflow_wrap = OverflowWrap::Normal;
    t.text_overflow = TextOverflow::Clip;
    set_runs(&mut t, random_text_runs(&mut rng, seed % 2 == 0));
    let width = rng.pick(&PROPERTY_WIDTHS);
    let got = t.layout_view(&probe.platform, width);
    let runs: Vec<Run> = t.cache_view(&probe.platform).pieces.iter().map(|p| p.run).collect();
    let indent = t.text_indent;
    let extent = move |c: LineCursor| {
      let x = match (c.index == 0, indent >= 0.0) {
        (true, true) | (false, false) => indent.abs(),
        _ => 0.0,
      };
      vec![LineExtent { x, width: (width - x).max(0.0) }]
    };
    let align = match t.alignment() {
      TextAlignment::Center => Align::Center,
      TextAlignment::Right | TextAlignment::End => Align::Right,
      TextAlignment::Justify => Align::Justify,
      TextAlignment::Left | TextAlignment::Start => Align::Left,
    };
    let want = layout_wrap(&runs, &extent, align, t.max_lines, None, t.text_wrap, t.balance_max_lines);
    assert_eq!(got.layout, want, "seed {seed} width {width} text {:?}", t.computed_text);
  }
}
