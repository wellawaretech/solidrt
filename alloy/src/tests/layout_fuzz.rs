// A seeded layout fuzzer: random trees, laid out incrementally after each of
// several style writes, compared box for box with a fresh tree laid out
// without a cache (composite::layout_phase_uncached). A cache's contract is
// to answer what the layout without it computes, so a box that differs is a
// stale cache entry (okf/upstream/taffy-measure-cache-ignores-parent-height.md).
//
// By hand:
//   cargo test -p alloy --lib incremental_layout_equals_uncached_long -- --ignored
//   LAYOUT_FUZZ_SEEDS=1126,26150 cargo test -p alloy --lib reduce_a_seed -- --ignored --nocapture
// The release measurement of an incremental layout, layout_cost, is at the
// end of this file.

use super::layout::{headless, layout, reader_panel, text_node, view_in, write_text};
use crate::renderer::Rect;
use crate::rendertree::composite::{layout_phase, layout_phase_uncached};
use crate::rendertree::counters;
use crate::rendertree::*;
use std::panic::{catch_unwind, AssertUnwindSafe};
use taffy::prelude::*;

// Seeds the CI run checks, from 0: a few seconds in a debug build, and
// past 1126, the first seed that diverges without LayoutCache.
const FUZZ_SEEDS: u64 = 1_200;
// Seeds the long run checks, from 0.
const FUZZ_SEEDS_LONG: u64 = 30_000;

// The generator. Its random draws are made in a fixed order, so a seed
// names the same tree and writes as long as the generator does not change.
//
// The seed mix: a seed times the golden-ratio constant, plus one, so that
// neighbouring seeds start far apart.
const SEED_MIX: u64 = 0x9E37_79B9_7F4A_7C15;
const SEED_OFFSET: u64 = 3;
// Knuth's MMIX linear congruential step.
const LCG_MULTIPLIER: u64 = 6_364_136_223_846_793_005;
const LCG_INCREMENT: u64 = 1_442_695_040_888_963_407;
// The draw is the state's high bits.
const LCG_SHIFT: u32 = 33;
// A tree has MIN_NODES to MIN_NODES + NODE_SPAN - 1 nodes.
const MIN_NODES: usize = 4;
const NODE_SPAN: usize = 14;
// The style writes made to a tree, each followed by a layout.
const WRITES: usize = 6;
// A length is LENGTH_MIN to LENGTH_MIN + LENGTH_SPAN - 1 px.
const LENGTH_MIN: f32 = 10.0;
const LENGTH_SPAN: usize = 180;
// The percentages a dimension takes.
const PERCENTS: [f32; 4] = [0.25, 0.5, 0.8, 1.0];
// Padding and gap are a dimension divided by this, so they stay small.
const INSET_DIVISOR: f32 = 10.0;
// The displays a node draws from (0 and 1 flex, 2 block, 3 grid): biased
// toward block layout.
const DISPLAYS: [u8; 6] = [0, 2, 2, 2, 3, 0];
// The flex-grow values a node draws from.
const GROWS: [f32; 3] = [0.0, 0.0, 1.0];
// The flex-shrink values a node draws from.
const SHRINKS: [f32; 2] = [0.0, 1.0];
// One node in WRAP_ODDS wraps, one in ABSOLUTE_ODDS is absolute, one in
// ASPECT_ODDS has an aspect ratio of ASPECT.
const WRAP_ODDS: usize = 5;
const ABSOLUTE_ODDS: usize = 7;
const ASPECT_ODDS: usize = 8;
const ASPECT: f32 = 1.5;
// The alignments a node draws from (0 none, 1 stretch, 2 center, 3 end).
const ALIGNS: usize = 4;
// Half the leaves are texts of 1 to TEXT_REPEATS times TEXT.
const TEXT_REPEATS: usize = 6;
const TEXT: &str = "lorem ipsum dolor sit amet ";
// What a text write appends.
const TEXT_MORE: &str = "more words to wrap onto another line ";
// The kinds of write (0 and 1 a height, 2 a width, 3 a padding, 4 a minimum
// and a maximum height, 5 a text or a flex-grow).
const WRITE_KINDS: usize = 6;

// The weights of `auto`, a length and a percentage in one draw.
struct Weights(usize, usize, usize);
const WIDTH: Weights = Weights(3, 2, 2);
const HEIGHT: Weights = Weights(4, 2, 2);
const BOUND: Weights = Weights(6, 1, 1);
const INSET: Weights = Weights(4, 1, 1);
const MARGIN: Weights = Weights(4, 1, 1);
const TOP: Weights = Weights(1, 1, 1);
const BOTTOM: Weights = Weights(2, 1, 1);
const GAP: Weights = Weights(4, 1, 1);
// The weights of a write's new value.
const WRITE_SIZE: Weights = Weights(2, 3, 2);
const WRITE_INSET: Weights = Weights(2, 2, 1);
const WRITE_BOUND: Weights = Weights(2, 2, 2);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dim {
  Auto,
  Len(f32),
  Pct(f32),
}

// One node: `parent` is an index into the tree's nodes, the root is node 0.
// `margin_top`, `top` and `bottom` take `Auto` as `auto`.
#[derive(Clone, Debug)]
struct Spec {
  parent: Option<usize>,
  display: u8,
  column: bool,
  wrap: bool,
  w: Dim,
  h: Dim,
  min_h: Dim,
  max_h: Dim,
  grow: f32,
  shrink: f32,
  pad: Dim,
  margin_top: Dim,
  abs: bool,
  top: Dim,
  bottom: Dim,
  aspect: Option<f32>,
  align: u8,
  gap: Dim,
  text: Option<String>,
}

impl Spec {
  // Every field at its simplest: what the reducer strives for, and what a
  // written-out case leaves out.
  const EMPTY: Spec = Spec {
    parent: None,
    display: 0,
    column: false,
    wrap: false,
    w: Dim::Auto,
    h: Dim::Auto,
    min_h: Dim::Auto,
    max_h: Dim::Auto,
    grow: 0.0,
    shrink: 0.0,
    pad: Dim::Auto,
    margin_top: Dim::Auto,
    abs: false,
    top: Dim::Auto,
    bottom: Dim::Auto,
    aspect: None,
    align: 0,
    gap: Dim::Auto,
    text: None,
  };
}

// A write: the index of a node and its whole new spec.
type Write = (usize, Spec);

struct Rng(u64);

impl Rng {
  fn below(&mut self, n: usize) -> usize {
    self.0 = self.0.wrapping_mul(LCG_MULTIPLIER).wrapping_add(LCG_INCREMENT);
    ((self.0 >> LCG_SHIFT) % n as u64) as usize
  }

  fn dim(&mut self, Weights(auto, len, pct): Weights) -> Dim {
    let k = self.below(auto + len + pct);
    if k < auto {
      Dim::Auto
    } else if k < auto + len {
      Dim::Len(LENGTH_MIN + self.below(LENGTH_SPAN) as f32)
    } else {
      Dim::Pct(PERCENTS[self.below(PERCENTS.len())])
    }
  }
}

fn dimension(d: Dim) -> Dimension {
  match d {
    Dim::Auto => auto(),
    Dim::Len(v) => length(v),
    Dim::Pct(p) => percent(p),
  }
}

fn length_percentage_auto(d: Dim) -> LengthPercentageAuto {
  match d {
    Dim::Auto => auto(),
    Dim::Len(v) => length(v),
    Dim::Pct(p) => percent(p),
  }
}

fn inset(d: Dim) -> LengthPercentage {
  match d {
    Dim::Auto => length(0.0),
    Dim::Len(v) => length(v / INSET_DIVISOR),
    Dim::Pct(p) => percent(p / INSET_DIVISOR),
  }
}

fn apply(style: &mut Style, s: &Spec, root: bool) {
  style.display = match s.display {
    0 | 1 => Display::Flex,
    2 => Display::Block,
    _ => Display::Grid,
  };
  style.flex_direction = if s.column { FlexDirection::Column } else { FlexDirection::Row };
  style.flex_wrap = if s.wrap { FlexWrap::Wrap } else { FlexWrap::NoWrap };
  if root {
    style.size = taffy::Size { width: length(400.0), height: length(300.0) };
    return;
  }
  style.size = taffy::Size { width: dimension(s.w), height: dimension(s.h) };
  style.min_size.height = length_percentage_auto(s.min_h);
  style.max_size.height = length_percentage_auto(s.max_h);
  style.flex_grow = s.grow;
  style.flex_shrink = s.shrink;
  let p = inset(s.pad);
  style.padding = taffy::Rect { left: p, right: p, top: p, bottom: p };
  style.margin.top = length_percentage_auto(s.margin_top);
  style.position = if s.abs { Position::Absolute } else { Position::Relative };
  style.inset.top = if s.abs { length_percentage_auto(s.top) } else { auto() };
  style.inset.bottom = if s.abs { length_percentage_auto(s.bottom) } else { auto() };
  style.aspect_ratio = s.aspect;
  style.align_self = match s.align {
    0 => None,
    1 => Some(AlignSelf::STRETCH),
    2 => Some(AlignSelf::CENTER),
    _ => Some(AlignSelf::FLEX_END),
  };
  let g = inset(s.gap);
  style.gap = taffy::Size { width: g, height: g };
}

fn random_spec(rng: &mut Rng, parent: Option<usize>, leaf: bool) -> Spec {
  Spec {
    parent,
    display: DISPLAYS[rng.below(DISPLAYS.len())],
    column: rng.below(2) == 0,
    wrap: rng.below(WRAP_ODDS) == 0,
    w: rng.dim(WIDTH),
    h: rng.dim(HEIGHT),
    min_h: rng.dim(BOUND),
    max_h: rng.dim(BOUND),
    grow: GROWS[rng.below(GROWS.len())],
    shrink: SHRINKS[rng.below(SHRINKS.len())],
    pad: rng.dim(INSET),
    margin_top: rng.dim(MARGIN),
    abs: rng.below(ABSOLUTE_ODDS) == 0,
    top: rng.dim(TOP),
    bottom: rng.dim(BOTTOM),
    aspect: (rng.below(ASPECT_ODDS) == 0).then_some(ASPECT),
    align: rng.below(ALIGNS) as u8,
    gap: rng.dim(GAP),
    text: (leaf && rng.below(2) == 0).then(|| TEXT.repeat(1 + rng.below(TEXT_REPEATS))),
  }
}

// The tree and the writes of `seed`.
fn generate(seed: u64) -> (Vec<Spec>, Vec<Write>) {
  let mut rng = Rng(seed.wrapping_mul(SEED_MIX).wrapping_add(SEED_OFFSET));
  let n = MIN_NODES + rng.below(NODE_SPAN);
  let mut has_children = vec![false; n];
  let mut parents = Vec::new();
  for i in 0..n {
    // A parent among the first half of the nodes before this one: trees
    // both deep and wide.
    let parent = if i == 0 { None } else { Some(rng.below(i.min(1 + i / 2))) };
    parents.push(parent);
    if let Some(p) = parent {
      has_children[p] = true;
    }
  }
  let mut specs = Vec::new();
  for i in 0..n {
    let mut s = random_spec(&mut rng, parents[i], !has_children[i]);
    if has_children[i] {
      s.text = None;
    }
    specs.push(s);
  }
  let mut current = specs.clone();
  let mut writes = Vec::new();
  for _ in 0..WRITES {
    let i = 1 + rng.below(n - 1);
    let mut s = current[i].clone();
    match rng.below(WRITE_KINDS) {
      0 | 1 => s.h = rng.dim(WRITE_SIZE),
      2 => s.w = rng.dim(WRITE_SIZE),
      3 => s.pad = rng.dim(WRITE_INSET),
      4 => {
        s.min_h = rng.dim(WRITE_BOUND);
        s.max_h = rng.dim(WRITE_BOUND);
      }
      _ => {
        if let Some(text) = &mut s.text {
          text.push_str(TEXT_MORE);
        } else {
          s.grow = 1.0 - s.grow;
        }
      }
    }
    current[i] = s.clone();
    writes.push((i, s));
  }
  (specs, writes)
}

// Node `i` of a built tree has id i + 1.
fn id_of(i: usize) -> u64 {
  i as u64 + 1
}

fn build(specs: &[Spec]) -> RenderTree {
  let mut tree = RenderTree::new();
  for (i, s) in specs.iter().enumerate() {
    match &s.text {
      Some(text) => text_node(&mut tree, id_of(i), text),
      None => {
        tree.create_node(id_of(i), super::layout::attached());
      }
    }
    let style = tree.node_mut(id_of(i)).style_mut().expect("a laid-out node");
    // A text keeps its own display.
    let display = style.display;
    apply(style, s, i == 0);
    if s.text.is_some() {
      style.display = display;
    }
  }
  for (i, s) in specs.iter().enumerate() {
    if let Some(p) = s.parent {
      tree.insert_node(id_of(p), id_of(i), None).expect("insert");
    }
  }
  tree.root = Some(id_of(0));
  tree
}

// Makes `write` on a built tree as the property layer would, and in `specs`.
fn make_write(tree: &mut RenderTree, specs: &mut [Spec], (i, s): &Write) {
  if s.text != specs[*i].text {
    write_text(tree, id_of(*i), s.text.clone().expect("a text node"));
  } else {
    tree.edit(id_of(*i), |e| {
      let style = e.style_mut().expect("a laid-out node");
      let display = style.display;
      apply(style, s, false);
      if s.text.is_some() {
        style.display = display;
      }
      Damage::Layout
    });
  }
  specs[*i] = s.clone();
}

// Every node's solved box, by id.
fn boxes(tree: &RenderTree, n: usize) -> Vec<(u64, Rect)> {
  (0..n).map(|i| (id_of(i), tree.node(id_of(i)).layout_data().solved_box())).collect()
}

// Where an incremental layout first differs from the uncached one: after
// `writes` writes (0 is the first layout), the boxes as (id, got, want).
struct Divergence {
  writes: usize,
  boxes: Vec<(u64, Rect, Rect)>,
}

enum Outcome {
  Equal,
  Diverged(Divergence),
  // The layout panicked, with the panic's message.
  Panicked(String),
}

// The differing boxes a failure prints at most.
const SHOWN_BOXES: usize = 4;

impl Outcome {
  fn equal(&self) -> bool {
    matches!(self, Outcome::Equal)
  }

  fn describe(&self) -> String {
    match self {
      Outcome::Equal => "equal".to_string(),
      Outcome::Diverged(d) => {
        let boxes: Vec<String> = d
          .boxes
          .iter()
          .take(SHOWN_BOXES)
          .map(|(id, got, want)| format!("node {id} {got:?}, uncached {want:?}"))
          .collect();
        format!("diverged after {} writes: {}", d.writes, boxes.join("; "))
      }
      Outcome::Panicked(message) => format!("panicked: {message}"),
    }
  }
}

// Lays out the tree of `specs`, then makes `writes` one at a time with a
// layout after each, and compares every layout with a fresh tree of the
// same specs laid out without a cache.
fn check(specs: &[Spec], writes: &[Write], platform: &PlatformContext, alloy: &crate::Context) -> Outcome {
  let run = || {
    let mut specs = specs.to_vec();
    let n = specs.len();
    let mut tree = build(&specs);
    for step in 0..=writes.len() {
      if step > 0 {
        make_write(&mut tree, &mut specs, &writes[step - 1]);
      }
      layout(&mut tree, platform, alloy);
      let mut fresh = build(&specs);
      platform.set_window_size(400.0, 300.0);
      layout_phase_uncached(&mut fresh, platform, alloy);
      let (got, want) = (boxes(&tree, n), boxes(&fresh, n));
      if got != want {
        let boxes = got.iter().zip(&want).filter(|(a, b)| a != b).map(|(a, b)| (a.0, a.1, b.1)).collect();
        return Outcome::Diverged(Divergence { writes: step, boxes });
      }
    }
    Outcome::Equal
  };
  catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|panic| {
    let message = panic
      .downcast_ref::<&str>()
      .map(|s| s.to_string())
      .or_else(|| panic.downcast_ref::<String>().cloned())
      .unwrap_or_default();
    Outcome::Panicked(message)
  })
}

// Checks the seeds of `seeds`; returns each that fails, with its outcome.
fn check_seeds(seeds: std::ops::Range<u64>) -> Vec<(u64, Outcome)> {
  let platform = super::text_platform();
  let alloy = headless();
  seeds
    .filter_map(|seed| {
      let (specs, writes) = generate(seed);
      let outcome = check(&specs, &writes, &platform, &alloy);
      (!outcome.equal()).then_some((seed, outcome))
    })
    .collect()
}

fn assert_no_failure(failures: &[(u64, Outcome)]) {
  for (seed, outcome) in failures {
    let (specs, writes) = generate(*seed);
    eprintln!("seed {seed}: {}", outcome.describe());
    if let Outcome::Diverged(d) = outcome {
      if d.writes > 0 {
        let (i, s) = &writes[d.writes - 1];
        eprintln!("  write {}: node {} -> {}", d.writes, id_of(*i), literal(s));
      }
      eprintln!("  tree of {} nodes; reduce it with reduce_a_seed", specs.len());
    }
  }
  let seeds: Vec<u64> = failures.iter().map(|(seed, _)| *seed).collect();
  assert!(failures.is_empty(), "{} failing seeds: {seeds:?}", failures.len());
}

#[test]
fn incremental_layout_equals_uncached() {
  assert_no_failure(&check_seeds(0..FUZZ_SEEDS));
}

#[test]
#[ignore = "the long run, by hand"]
fn incremental_layout_equals_uncached_long() {
  assert_no_failure(&check_seeds(0..FUZZ_SEEDS_LONG));
}

// A node of a written-out case: `parent` is the index of its parent.
fn child(parent: usize, spec: Spec) -> Spec {
  Spec { parent: Some(parent), ..spec }
}

// The root of a written-out case: the generator's 400 x 300 flex row.
fn root() -> Spec {
  Spec::EMPTY
}

fn text() -> Option<String> {
  Some(TEXT.to_string())
}

// Every seed the fuzzer found diverging, reduced to its smallest tree and
// write (reduce_a_seed) and written out, so a change to the generator does
// not lose them. Each is a percentage height, minimum or maximum on a node
// the write leaves alone, under a container whose height the write changes:
// the node's measure entries made under the old parent height.
fn divergent_cases() -> Vec<(u64, Vec<Spec>, Write)> {
  let e = Spec::EMPTY;
  vec![
    (
      1126,
      vec![
        root(),
        child(0, Spec { ..e.clone() }),
        child(1, Spec { column: true, ..e.clone() }),
        child(2, Spec { min_h: Dim::Pct(0.8), aspect: Some(ASPECT), ..e.clone() }),
        child(2, Spec { ..e.clone() }),
      ],
      (4, child(2, Spec { h: Dim::Len(32.0), ..e.clone() })),
    ),
    (
      5703,
      vec![
        root(),
        child(0, Spec { column: true, ..e.clone() }),
        child(1, Spec { w: Dim::Len(60.0), text: text(), ..e.clone() }),
        child(1, Spec { min_h: Dim::Pct(1.0), aspect: Some(ASPECT), ..e.clone() }),
      ],
      (2, child(1, Spec { w: Dim::Len(41.0), text: text(), ..e.clone() })),
    ),
    (
      10986,
      vec![
        root(),
        child(0, Spec { h: Dim::Len(82.0), grow: 1.0, ..e.clone() }),
        child(
          1,
          Spec {
            max_h: Dim::Pct(0.5),
            grow: 1.0,
            margin_top: Dim::Pct(0.8),
            aspect: Some(ASPECT),
            align: 2,
            ..e.clone()
          },
        ),
        child(2, Spec { text: text(), ..e.clone() }),
      ],
      (1, child(0, Spec { h: Dim::Len(42.0), grow: 1.0, ..e.clone() })),
    ),
    (
      11515,
      vec![
        root(),
        child(0, Spec { column: true, ..e.clone() }),
        child(1, Spec { display: 2, max_h: Dim::Pct(0.25), aspect: Some(ASPECT), align: 3, ..e.clone() }),
        child(1, Spec { text: text(), ..e.clone() }),
        child(2, Spec { margin_top: Dim::Len(150.0), ..e.clone() }),
      ],
      (3, child(1, Spec { w: Dim::Pct(0.25), text: text(), ..e.clone() })),
    ),
    (
      20891,
      vec![
        root(),
        child(0, Spec { ..e.clone() }),
        child(1, Spec { max_h: Dim::Pct(1.0), abs: true, top: Dim::Pct(1.0), ..e.clone() }),
        child(1, Spec { ..e.clone() }),
        child(2, Spec { text: text(), ..e.clone() }),
      ],
      (3, child(1, Spec { min_h: Dim::Len(153.0), ..e.clone() })),
    ),
    (
      22071,
      vec![
        root(),
        child(0, Spec { h: Dim::Len(14.0), ..e.clone() }),
        child(1, Spec { max_h: Dim::Pct(0.25), abs: true, bottom: Dim::Pct(1.0), ..e.clone() }),
        child(2, Spec { text: text(), ..e.clone() }),
      ],
      (1, child(0, Spec { h: Dim::Len(80.0), ..e.clone() })),
    ),
    (
      22145,
      vec![
        root(),
        child(0, Spec { ..e.clone() }),
        child(1, Spec { column: true, ..e.clone() }),
        child(2, Spec { ..e.clone() }),
        child(2, Spec { min_h: Dim::Pct(0.5), aspect: Some(ASPECT), ..e.clone() }),
        child(3, Spec { min_h: Dim::Pct(1.0), ..e.clone() }),
      ],
      (5, child(3, Spec { min_h: Dim::Len(95.0), ..e.clone() })),
    ),
    (
      23046,
      vec![
        root(),
        child(0, Spec { h: Dim::Len(88.0), ..e.clone() }),
        child(
          1,
          Spec {
            max_h: Dim::Pct(0.25),
            abs: true,
            top: Dim::Len(122.0),
            bottom: Dim::Len(122.0),
            align: 2,
            ..e.clone()
          },
        ),
        child(2, Spec { min_h: Dim::Len(115.0), ..e.clone() }),
      ],
      (1, child(0, Spec { h: Dim::Len(124.0), ..e.clone() })),
    ),
    (
      24219,
      vec![
        root(),
        child(0, Spec { column: true, ..e.clone() }),
        child(1, Spec { min_h: Dim::Pct(1.0), aspect: Some(ASPECT), ..e.clone() }),
        child(1, Spec { h: Dim::Pct(0.5), ..e.clone() }),
      ],
      (3, child(1, Spec { h: Dim::Len(19.0), ..e.clone() })),
    ),
    (
      24381,
      vec![
        root(),
        child(0, Spec { h: Dim::Len(149.0), ..e.clone() }),
        child(1, Spec { column: true, max_h: Dim::Pct(0.25), ..e.clone() }),
        child(2, Spec { min_h: Dim::Pct(1.0), aspect: Some(ASPECT), ..e.clone() }),
        child(2, Spec { margin_top: Dim::Len(76.0), ..e.clone() }),
      ],
      (2, child(1, Spec { column: true, ..e.clone() })),
    ),
    (
      26150,
      vec![
        root(),
        child(0, Spec { column: true, ..e.clone() }),
        child(1, Spec { min_h: Dim::Pct(0.8), aspect: Some(ASPECT), ..e.clone() }),
        child(1, Spec { ..e.clone() }),
      ],
      (3, child(1, Spec { h: Dim::Len(45.0), ..e.clone() })),
    ),
    (
      28122,
      vec![
        root(),
        child(0, Spec { ..e.clone() }),
        child(1, Spec { max_h: Dim::Pct(0.5), abs: true, top: Dim::Pct(1.0), ..e.clone() }),
        child(2, Spec { text: text(), ..e.clone() }),
      ],
      (1, child(0, Spec { h: Dim::Pct(0.8), ..e.clone() })),
    ),
    (
      29494,
      vec![
        root(),
        child(0, Spec { pad: Dim::Pct(1.0), ..e.clone() }),
        child(1, Spec { abs: true, ..e.clone() }),
        child(2, Spec { max_h: Dim::Pct(0.5), abs: true, top: Dim::Len(21.0), ..e.clone() }),
        child(3, Spec { text: text(), ..e.clone() }),
      ],
      (2, child(1, Spec { h: Dim::Pct(0.25), abs: true, ..e.clone() })),
    ),
    // Found on taffy 0.17.0, whose percentage heights resolve against an
    // indefinite height as `auto`: the parent's height goes from 100% to
    // auto, and the child's `min-height: 25%` from 75 to 0.
    (
      18759,
      vec![
        root(),
        child(0, Spec { h: Dim::Pct(1.0), ..e.clone() }),
        child(1, Spec { min_h: Dim::Pct(0.25), ..e.clone() }),
      ],
      (1, child(0, Spec { ..e.clone() })),
    ),
  ]
}

#[test]
fn divergent_seeds_stay_fixed() {
  assert_cases_equal(divergent_cases());
}

// Each written-out case lays out equal to the uncached layout.
fn assert_cases_equal(cases: Vec<(u64, Vec<Spec>, Write)>) {
  let platform = super::text_platform();
  let alloy = headless();
  let failures: Vec<(u64, Outcome)> = cases
    .into_iter()
    .map(|(seed, specs, write)| (seed, check(&specs, &[write], &platform, &alloy)))
    .filter(|(_, outcome)| !outcome.equal())
    .collect();
  for (seed, outcome) in &failures {
    eprintln!("case {seed}: {}", outcome.describe());
  }
  let seeds: Vec<u64> = failures.iter().map(|(seed, _)| *seed).collect();
  assert!(failures.is_empty(), "cases that fail again: {seeds:?}");
}

// Every seed the fuzzer found panicking on taffy 0.17.0, reduced and
// written out: a flex item whose percentage padding exceeds its box, and
// inside it a percentage padding resolved against the negative inner size,
// which trips taffy's assertion that a box's overflow holds the origin
// (LayoutContext::at_least_insets floors the content box at zero).
fn negative_basis_cases() -> Vec<(u64, Vec<Spec>, Write)> {
  let e = Spec::EMPTY;
  let block_root = || Spec { display: 2, ..root() };
  vec![
    (
      7493,
      vec![
        block_root(),
        child(0, Spec { w: Dim::Len(41.0), ..e.clone() }),
        child(1, Spec { w: Dim::Pct(0.5), pad: Dim::Pct(0.8), text: text(), ..e.clone() }),
      ],
      (1, child(0, Spec { w: Dim::Len(41.0), pad: Dim::Pct(0.8), ..e.clone() })),
    ),
    (
      11000,
      vec![
        block_root(),
        child(0, Spec { w: Dim::Len(60.0), pad: Dim::Pct(0.8), ..e.clone() }),
        child(1, Spec { ..e.clone() }),
        child(1, Spec { w: Dim::Pct(0.8), pad: Dim::Pct(1.0), text: text(), ..e.clone() }),
      ],
      (2, child(1, Spec { ..e.clone() })),
    ),
    (
      11755,
      vec![
        block_root(),
        child(0, Spec { column: true, h: Dim::Len(171.0), ..e.clone() }),
        child(1, Spec { max_h: Dim::Pct(0.25), pad: Dim::Pct(1.0), aspect: Some(ASPECT), ..e.clone() }),
        child(2, Spec { w: Dim::Pct(0.25), pad: Dim::Pct(0.8), text: text(), ..e.clone() }),
      ],
      (3, child(2, Spec { w: Dim::Pct(0.25), pad: Dim::Pct(0.8), text: text(), ..e.clone() })),
    ),
    (
      14606,
      vec![
        block_root(),
        child(
          0,
          Spec { w: Dim::Pct(0.8), max_h: Dim::Len(18.0), pad: Dim::Pct(0.5), aspect: Some(ASPECT), ..e.clone() },
        ),
        child(1, Spec { max_h: Dim::Pct(1.0), aspect: Some(ASPECT), text: text(), ..e.clone() }),
      ],
      (2, child(1, Spec { max_h: Dim::Pct(1.0), pad: Dim::Pct(1.0), aspect: Some(ASPECT), text: text(), ..e.clone() })),
    ),
    (
      14701,
      vec![
        root(),
        child(0, Spec { display: 2, grow: 1.0, ..e.clone() }),
        child(0, Spec { ..e.clone() }),
        child(1, Spec { w: Dim::Len(16.0), pad: Dim::Pct(0.8), ..e.clone() }),
        child(3, Spec { w: Dim::Pct(1.0), pad: Dim::Pct(1.0), text: text(), ..e.clone() }),
      ],
      (2, child(0, Spec { ..e.clone() })),
    ),
    (
      19797,
      vec![
        block_root(),
        child(0, Spec { w: Dim::Len(63.0), pad: Dim::Pct(1.0), ..e.clone() }),
        child(1, Spec { w: Dim::Pct(0.8), text: text(), ..e.clone() }),
      ],
      (2, child(1, Spec { w: Dim::Pct(0.8), pad: Dim::Pct(0.8), text: text(), ..e.clone() })),
    ),
    (
      21132,
      vec![
        block_root(),
        child(0, Spec { w: Dim::Len(63.0), pad: Dim::Pct(0.8), ..e.clone() }),
        child(1, Spec { ..e.clone() }),
        child(1, Spec { w: Dim::Pct(1.0), pad: Dim::Pct(0.5), text: text(), ..e.clone() }),
      ],
      (2, child(1, Spec { ..e.clone() })),
    ),
    (
      23388,
      vec![
        Spec { column: true, ..root() },
        child(0, Spec { w: Dim::Len(12.0), pad: Dim::Pct(0.8), ..e.clone() }),
        child(1, Spec { ..e.clone() }),
        child(2, Spec { ..e.clone() }),
        child(1, Spec { w: Dim::Pct(1.0), pad: Dim::Pct(1.0), text: text(), ..e.clone() }),
      ],
      (3, child(2, Spec { ..e.clone() })),
    ),
    (
      25400,
      vec![
        Spec { column: true, ..root() },
        child(0, Spec { h: Dim::Len(26.0), pad: Dim::Pct(1.0), aspect: Some(ASPECT), ..e.clone() }),
        child(0, Spec { ..e.clone() }),
        child(1, Spec { w: Dim::Pct(0.5), pad: Dim::Pct(0.5), text: text(), ..e.clone() }),
      ],
      (2, child(0, Spec { ..e.clone() })),
    ),
    (
      26642,
      vec![
        block_root(),
        child(0, Spec { w: Dim::Len(37.0), pad: Dim::Pct(1.0), ..e.clone() }),
        child(1, Spec { w: Dim::Pct(1.0), pad: Dim::Pct(0.5), text: text(), ..e.clone() }),
        child(1, Spec { ..e.clone() }),
      ],
      (3, child(1, Spec { ..e.clone() })),
    ),
  ]
}

#[test]
fn negative_basis_seeds_stay_fixed() {
  assert_cases_equal(negative_basis_cases());
}

// A spec as the Rust a written-out case holds: its fields that are not
// Spec::EMPTY's.
fn literal(s: &Spec) -> String {
  let e = Spec::EMPTY;
  let mut fields = Vec::new();
  if s.display != e.display {
    fields.push(format!("display: {}", s.display));
  }
  if s.column {
    fields.push("column: true".to_string());
  }
  if s.wrap {
    fields.push("wrap: true".to_string());
  }
  for (name, value, empty) in [
    ("w", s.w, e.w),
    ("h", s.h, e.h),
    ("min_h", s.min_h, e.min_h),
    ("max_h", s.max_h, e.max_h),
    ("pad", s.pad, e.pad),
    ("margin_top", s.margin_top, e.margin_top),
    ("top", s.top, e.top),
    ("bottom", s.bottom, e.bottom),
    ("gap", s.gap, e.gap),
  ] {
    if value != empty {
      fields.push(format!("{name}: Dim::{value:?}"));
    }
  }
  if s.grow != e.grow {
    fields.push(format!("grow: {:?}", s.grow));
  }
  if s.shrink != e.shrink {
    fields.push(format!("shrink: {:?}", s.shrink));
  }
  if s.abs {
    fields.push("abs: true".to_string());
  }
  if s.aspect.is_some() {
    fields.push("aspect: Some(ASPECT)".to_string());
  }
  if s.align != e.align {
    fields.push(format!("align: {}", s.align));
  }
  if let Some(t) = &s.text {
    fields.push(format!("text: {:?}.into()", t));
  }
  fields.push("..e.clone()".to_string());
  format!("Spec {{ {} }}", fields.join(", "))
}

// The smallest tree and writes that still fail: drops writes, folds leading
// writes into the tree, removes leaves and simplifies fields, until no step
// keeps the failure.
fn reduce(
  mut specs: Vec<Spec>,
  mut writes: Vec<Write>,
  platform: &PlatformContext,
  alloy: &crate::Context,
) -> (Vec<Spec>, Vec<Write>) {
  let fails = |s: &[Spec], w: &[Write]| !check(s, w, platform, alloy).equal();
  if let Outcome::Diverged(d) = check(&specs, &writes, platform, alloy) {
    writes.truncate(d.writes.max(1));
  }
  // Each sets one field of a spec to Spec::EMPTY's and says whether it changed.
  type Simplify = fn(&mut Spec) -> bool;
  let simplify: [Simplify; 19] = [
    |s| std::mem::replace(&mut s.display, 0) != 0,
    |s| std::mem::replace(&mut s.column, false),
    |s| std::mem::replace(&mut s.wrap, false),
    |s| std::mem::replace(&mut s.w, Dim::Auto) != Dim::Auto,
    |s| std::mem::replace(&mut s.h, Dim::Auto) != Dim::Auto,
    |s| std::mem::replace(&mut s.min_h, Dim::Auto) != Dim::Auto,
    |s| std::mem::replace(&mut s.max_h, Dim::Auto) != Dim::Auto,
    |s| std::mem::replace(&mut s.grow, 0.0) != 0.0,
    |s| std::mem::replace(&mut s.shrink, 0.0) != 0.0,
    |s| std::mem::replace(&mut s.pad, Dim::Auto) != Dim::Auto,
    |s| std::mem::replace(&mut s.margin_top, Dim::Auto) != Dim::Auto,
    |s| std::mem::replace(&mut s.abs, false),
    |s| std::mem::replace(&mut s.top, Dim::Auto) != Dim::Auto,
    |s| std::mem::replace(&mut s.bottom, Dim::Auto) != Dim::Auto,
    |s| s.aspect.take().is_some(),
    |s| std::mem::replace(&mut s.align, 0) != 0,
    |s| std::mem::replace(&mut s.gap, Dim::Auto) != Dim::Auto,
    |s| s.text.take().is_some(),
    |s| match &mut s.text {
      Some(t) if t.len() > TEXT.len() => {
        t.truncate(TEXT.len());
        true
      }
      _ => false,
    },
  ];
  loop {
    let mut changed = false;
    // Drop a write.
    let mut k = 0;
    while k < writes.len() {
      let mut w = writes.clone();
      w.remove(k);
      if !w.is_empty() && fails(&specs, &w) {
        writes = w;
        changed = true;
      } else {
        k += 1;
      }
    }
    // Fold the first write into the tree.
    while writes.len() > 1 {
      let mut s = specs.clone();
      s[writes[0].0] = writes[0].1.clone();
      if !fails(&s, &writes[1..]) {
        break;
      }
      specs = s;
      writes.remove(0);
      changed = true;
    }
    // Remove a leaf.
    let mut k = specs.len();
    while k > 1 {
      k -= 1;
      if specs.iter().any(|s| s.parent == Some(k)) {
        continue;
      }
      let shift = |s: &mut Spec| {
        if let Some(p) = &mut s.parent {
          if *p > k {
            *p -= 1;
          }
        }
      };
      let mut s = specs.clone();
      s.remove(k);
      s.iter_mut().for_each(shift);
      let w: Vec<Write> = writes
        .iter()
        .filter(|(i, _)| *i != k)
        .map(|(i, x)| {
          let mut x = x.clone();
          shift(&mut x);
          (if *i > k { *i - 1 } else { *i }, x)
        })
        .collect();
      if !w.is_empty() && fails(&s, &w) {
        specs = s;
        writes = w;
        changed = true;
      }
    }
    // Simplify a field, in the node and in its writes.
    for k in 0..specs.len() {
      for f in &simplify {
        let mut s = specs.clone();
        let mut w = writes.clone();
        let mut any = f(&mut s[k]);
        for (i, x) in &mut w {
          if *i == k {
            any |= f(x);
          }
        }
        if any && fails(&s, &w) {
          specs = s;
          writes = w;
          changed = true;
        }
      }
    }
    if !changed {
      return (specs, writes);
    }
  }
}

// Prints each failing seed of LAYOUT_FUZZ_SEEDS (a comma list) as its
// smallest tree and writes, in the form divergent_cases holds.
#[test]
#[ignore = "the reducer, by hand"]
fn reduce_a_seed() {
  let seeds = std::env::var("LAYOUT_FUZZ_SEEDS").expect("LAYOUT_FUZZ_SEEDS: the seeds to reduce, comma-separated");
  let platform = super::text_platform();
  let alloy = headless();
  for seed in seeds.split(',').map(|s| s.trim().parse::<u64>().expect("a seed")) {
    let (specs, writes) = generate(seed);
    if check(&specs, &writes, &platform, &alloy).equal() {
      eprintln!("seed {seed}: no failure");
      continue;
    }
    let (specs, writes) = reduce(specs, writes, &platform, &alloy);
    eprintln!("seed {seed}: {}", check(&specs, &writes, &platform, &alloy).describe());
    eprintln!("    ({seed}, vec![");
    for s in &specs {
      match s.parent {
        None => eprintln!("      root(),"),
        Some(p) => eprintln!("      child({p}, {}),", literal(s)),
      }
    }
    for (i, s) in &writes {
      eprintln!("    ], ({i}, child({}, {}))),", s.parent.expect("a written node has a parent"), literal(s));
    }
  }
}

// ---- layout_cost: the release measurement of an incremental layout ----
//
// Three layout-heavy trees, each laid out once, then (a) one pass after each
// of COST_TEXT_PASSES text writes and (b) one pass after each of
// COST_RESIZE_PASSES window heights 1 px apart (every reader of a parent
// height sees a new one). Prints the median and the maximum of a pass in
// microseconds, and per pass the cache lookups, hits, text measures and
// caches cleared. Release only, by hand:
//
//   cargo test --release -p alloy --lib layout_cost -- --ignored --nocapture --test-threads=1

// Passes after a text write, per tree.
const COST_TEXT_PASSES: usize = 200;
// Passes after a window height change, per tree.
const COST_RESIZE_PASSES: usize = 20;
// The rows tree: rows in its column.
const COST_ROWS: usize = 1_000;
// The readers tree: the panel's columns, and the cards in each.
const COST_READER_COLUMNS: usize = 6;
const COST_READER_CARDS: usize = 30;
// The deep tree: its levels of `height: 100%` columns, the levels at the
// bottom that fan out, and their children each.
const COST_DEEP_LEVELS: usize = 12;
const COST_DEEP_FANNED: usize = 5;
const COST_DEEP_FAN: usize = 3;
// The window every measured tree starts in.
const COST_WINDOW: (f32, f32) = (400.0, 300.0);

// A column of COST_ROWS rows, each a fixed-size box beside a text: no node
// reads its parent's height. Returns the tree and the middle row's text.
fn rows_tree() -> (RenderTree, u64) {
  let mut tree = RenderTree::new();
  let mut ids = 1u64..;
  let mut id = || ids.next().expect("a node id");
  let root = id();
  tree.create_node(root, super::layout::attached());
  tree.root = Some(root);
  tree.node_mut(root).style_mut().expect("root").flex_direction = FlexDirection::Column;
  let mut middle = 0;
  for row_index in 0..COST_ROWS {
    let row = view_in(&mut tree, root, id());
    let style = tree.node_mut(row).style_mut().expect("row");
    style.flex_direction = FlexDirection::Row;
    style.flex_shrink = 0.0;
    let icon = view_in(&mut tree, row, id());
    tree.node_mut(icon).style_mut().expect("icon").size = taffy::Size { width: length(24.0), height: length(24.0) };
    let text = id();
    text_node(&mut tree, text, "lorem ipsum dolor sit amet");
    tree.insert_node(row, text, None).expect("insert");
    if row_index == COST_ROWS / 2 {
      middle = text;
    }
  }
  (tree, middle)
}

// COST_DEEP_LEVELS levels of `height: 100%` columns, one child each down
// to the last COST_DEEP_FANNED levels, which have COST_DEEP_FAN children
// each; the last level's children are texts. Returns the tree and the
// first text.
fn deep_tree() -> (RenderTree, u64) {
  let mut tree = RenderTree::new();
  let mut ids = 1u64..;
  let mut id = || ids.next().expect("a node id");
  let root = id();
  tree.create_node(root, super::layout::attached());
  tree.root = Some(root);
  let mut level = vec![root];
  let mut first_text = None;
  for depth in 0..COST_DEEP_LEVELS {
    let fan = if depth < COST_DEEP_LEVELS - COST_DEEP_FANNED { 1 } else { COST_DEEP_FAN };
    let mut next_level = Vec::new();
    for &parent in &level {
      for _ in 0..fan {
        let child = view_in(&mut tree, parent, id());
        let style = tree.node_mut(child).style_mut().expect("level");
        style.size.height = percent(1.0);
        style.flex_direction = FlexDirection::Column;
        next_level.push(child);
      }
    }
    level = next_level;
  }
  for &parent in &level {
    for _ in 0..COST_DEEP_FAN {
      let text = id();
      text_node(&mut tree, text, "lorem ipsum dolor sit amet");
      tree.insert_node(parent, text, None).expect("insert");
      first_text.get_or_insert(text);
    }
  }
  (tree, first_text.expect("a text leaf"))
}

// The median and the maximum of `micros`.
fn median_max(mut micros: Vec<u128>) -> (u128, u128) {
  micros.sort_unstable();
  (micros[micros.len() / 2], *micros.last().expect("a pass"))
}

// One timed pass, and the counters of the change before it and of the pass.
fn timed_pass(
  tree: &mut RenderTree,
  platform: &PlatformContext,
  alloy: &crate::Context,
) -> (u128, counters::LayoutCounters) {
  let start = std::time::Instant::now();
  layout_phase(tree, platform, alloy);
  let micros = start.elapsed().as_micros();
  (micros, counters::take())
}

fn report(name: &str, what: &str, passes: Vec<(u128, counters::LayoutCounters)>) {
  let count = passes.len() as u64;
  let sum = |f: fn(&counters::LayoutCounters) -> u32| passes.iter().map(|(_, c)| u64::from(f(c))).sum::<u64>() / count;
  let (gets, hits) = (sum(|c| c.cache_gets), sum(|c| c.cache_hits));
  let (measures, dirtied) = (sum(|c| c.measure_calls), sum(|c| c.dirtied));
  let (median, max) = median_max(passes.iter().map(|(micros, _)| *micros).collect());
  eprintln!(
    "layout_cost {name:8} {what:6} median {median:6} us max {max:6} us | per pass: gets {gets} hits {hits} misses {} measures {measures} dirtied {dirtied}",
    gets - hits
  );
}

fn measure(name: &str, (mut tree, text): (RenderTree, u64)) {
  let platform = super::text_platform();
  let alloy = headless();
  // The root fills the window, so a window height change reaches every
  // node that reads its parent's height.
  let root = tree.root.expect("a root");
  tree.node_mut(root).style_mut().expect("root").size = taffy::Size { width: percent(1.0), height: percent(1.0) };
  platform.set_window_size(COST_WINDOW.0, COST_WINDOW.1);
  layout_phase(&mut tree, &platform, &alloy);
  let mut passes = Vec::new();
  for pass in 0..COST_TEXT_PASSES {
    counters::take();
    write_text(&mut tree, text, format!("lorem ipsum dolor sit amet {pass}"));
    passes.push(timed_pass(&mut tree, &platform, &alloy));
  }
  report(name, "text", passes);
  let mut passes = Vec::new();
  for pass in 1..=COST_RESIZE_PASSES {
    counters::take();
    platform.set_window_size(COST_WINDOW.0, COST_WINDOW.1 + pass as f32);
    passes.push(timed_pass(&mut tree, &platform, &alloy));
  }
  report(name, "resize", passes);
}

#[test]
#[ignore = "a release measurement, run by hand"]
fn layout_cost() {
  measure("rows", rows_tree());
  measure("readers", reader_panel(COST_READER_COLUMNS, COST_READER_CARDS));
  measure("deep", deep_tree());
}
