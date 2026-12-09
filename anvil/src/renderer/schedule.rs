//! The order a draw runs its batches in (`exec`). The walk emits a layer
//! inline, between its two marker batches, where it composites. Drawn in
//! that order, every layer leaves the frame it composites into and comes
//! back, and on a tiler each round trip stores and reloads that frame's
//! tiles: twelve fading cards cost twelve stores and reloads of the window
//! per frame. So every layer whose content does not read the pixels beneath
//! it is drawn ahead: into its storage, before the frame it composites into
//! is bound, in the order the layers close (a layer's own drawn-ahead
//! layers before it), its storage held until its composite. Then the
//! target is bound, cleared and drawn once, a drawn-ahead layer contributing
//! only its composite. Its content starts transparent and the clips in
//! effect where it opened apply at the composite alone (`walk::Layer`), so
//! drawing it earlier changes no pixel.
//!
//! A render pass has a fixed cost of its own on a tiler (about 2.5 ms per
//! pass on a Mali-T860, okf/done/own-renderer.md stage 6 Findings), so the
//! layers drawn ahead do not each take a pass: the plain ones of one
//! nesting level share one atlas storage, each in a region of its own,
//! drawn in one pass under its own viewport offset and scissor, its stencil
//! cleared per region. Each nesting level gets atlases of its own, the
//! deepest level first: a layer samples the atlas its inner layers drew
//! into, and nothing samples the atlas it draws into. A level whose regions
//! do not fit one atlas takes another. A blurred layer keeps storage of
//! its own (its blur passes read that storage whole), a backdrop layer
//! stays inline, and the storage a region draws into is the pool's as any
//! layer's is.
//!
//! A backdrop layer starts from the pixels drawn beneath it so far, so it
//! is drawn where it sits in its parent's pass, in a group of panes
//! (`BackdropGroup`): the group's captures (`Step::Capture`) resolve the
//! parent's pixels under every pane's rect into the resolve scratch, and
//! its blur passes (`Step::Blur`) run stage by stage, every pane of the
//! group a region of each stage's storage. A pane reads exactly its own
//! device rect (walk.rs `close_layer`: a backdrop layer is never inflated,
//! its taps clamp at its edge), so no pixel outside it enters its result.
//! A pane usually has no content of its own (its view's children draw after
//! its composite, in the parent's pass): then its first blur stage reads
//! the scratch, and no storage is filled for it (`BackdropGroup::fill`).
//! Panes share a group when their captures do not depend on each other:
//! walking one pass, a group opens at its first pane, its block (the
//! captures, the filled stage, the blur stages) anchored just before that
//! pane's composite, and a later pane joins it when nothing the pass wrote
//! since the anchor (a batch's device box, `bounds`, or a composite's rect,
//! the group's own panes' among them) meets the pane's rect, and its blur
//! has the group's shape (`ladder`). Its capture taken at the anchor then
//! holds the pixels it would hold where it sits. Otherwise the group closes
//! and the pane opens the next one. Each pane composites where it sits, the
//! first right after the group's block. Each stage packs the group's panes
//! into storages bounded by the target's bucket, halved per halving, and
//! takes only the bucket of what its regions reach (`Stage::size`). A pane
//! whose content uses the resolve scratch (a backdrop inside it, or a
//! shader blend mode's composite) is the last of its group: the panes after
//! it would copy their captures from the scratch after its content drew.
//!
//! A shader blend mode's composite copies its destination where it draws;
//! its content is drawn ahead all the same. A layer that nothing of shows (an empty rect) is
//! dropped with everything inside it, as the executor always skipped it.
//! Pure: no GL, so the tests read a schedule off a walk.

use super::blend::shader_mode;
use super::blur::{blur_levels, halved, level_sigmas, DeviceBlur, BLUR_SIGMA_MIN};
use super::layers::bucket;
use super::walk::{Batch, BatchProgram, Layer};
use euclid::default::Box2D;

/// Where a layer's content draws: storage of its own, or a region of an
/// atlas shared with the other layers of its nesting level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
  Own,
  /// The region at `offset` of the atlas numbered `atlas` (within a draw):
  /// window pixels of the atlas, x right and y up from its bottom-left
  /// corner, the region's size the layer's content size.
  Region {
    atlas: usize,
    offset: (i32, i32),
  },
}

/// One step of a draw, by the index of the batch it concerns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
  /// Bind and clear the target: the main pass starts. Every step before it
  /// draws a layer ahead.
  Target,
  /// Draw the batch at this index into the frame drawing now.
  Batch(usize),
  /// Take and clear the atlas numbered `atlas`, of `size` pixels: the
  /// regions opened before its `AtlasEnd` draw into it.
  AtlasBegin { atlas: usize, size: (i32, i32) },
  /// The atlas's regions are drawn: finish its storage, and hold it until
  /// the last of its regions composites.
  AtlasEnd(usize),
  /// Open the layer whose `LayerBegin` is at this index: draw into its place
  /// from here on (a backdrop layer's own storage, filled from the frame
  /// beneath it).
  Open(usize, Place),
  /// Close the layer whose `LayerEnd` is at this index: finish its own
  /// storage and run its blur if it blurs, or leave its region as drawn,
  /// and hold the image for its composite.
  Close(usize, Place),
  /// Composite the held image of the layer whose `LayerEnd` is at this
  /// index into the frame drawing now.
  Composite(usize),
  /// Resolve the frame drawing now under every pane of the backdrop group
  /// at this index (`Schedule::groups`) into the resolve scratch.
  Capture(usize),
  /// Run the blur stages of the backdrop group at this index, its panes'
  /// images in the last stage's regions after.
  Blur(usize),
}

/// What `schedule` decides beside the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
  /// Whether the layers that do not read the pixels beneath them draw
  /// ahead of the frame they composite into.
  pub ahead: bool,
  /// The size of the atlases the plain layers drawn ahead share; None:
  /// every one in storage of its own.
  pub atlas: Option<(i32, i32)>,
  /// Whether the backdrop panes whose captures do not depend on each other
  /// share a group; false: every pane a group of its own.
  pub group: bool,
  /// The target's size, its bucket's (`layers::bucket`): the area a
  /// backdrop group's first stage packs its regions into, the stages after
  /// it into that area halved (and bucketed) per halving.
  pub target: (i32, i32),
}

/// One stage of a backdrop group: storage of `size` pixels (the bucket of
/// the width and height its regions reach, the most over its storages),
/// numbered from `atlas` within the draw (a stage whose regions spill takes
/// the numbers after it), and each pane's region in it, parallel to the
/// group's panes (`Placed::atlas` counts a spill within the stage).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stage {
  pub atlas: usize,
  pub size: (i32, i32),
  pub regions: Vec<Placed>,
}

impl Stage {
  /// The storages the stage takes: one, and one more per spill.
  pub(crate) fn storages(&self) -> usize {
    self.regions.iter().map(|r| r.atlas + 1).max().unwrap_or(0)
  }
}

/// Backdrop panes captured together and blurred in shared passes: the
/// panes' layer table indices and their `LayerBegin` batch indices in walk
/// order, whether a first stage at the target's sample count is filled
/// from the capture (some pane has content drawn over its backdrop, or no
/// blur stage follows to read the capture), and the stages: the filled one
/// first when `fill`, then a stage per halving (blur.rs `blur_levels`),
/// then the horizontal and the vertical gaussian pass, each where its
/// axis's sigma reaches BLUR_SIGMA_MIN (`ladder`). The last stage holds
/// what the composites sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BackdropGroup {
  pub panes: Vec<usize>,
  pub begins: Vec<usize>,
  pub fill: bool,
  pub stages: Vec<Stage>,
}

/// A draw's steps and the backdrop groups its `Capture` and `Blur` steps
/// name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Schedule {
  pub steps: Vec<Step>,
  pub groups: Vec<BackdropGroup>,
}

/// The shape of a blur's passes: its halvings (blur.rs `blur_levels`) and
/// whether a horizontal and a vertical gaussian pass follow them (the
/// axis's sigma at that level reaching BLUR_SIGMA_MIN); no pass at all for
/// no blur or one below BLUR_SIGMA_MIN on both axes.
pub(crate) fn ladder(blur: Option<DeviceBlur>) -> (u32, bool, bool) {
  let Some(b) = blur.filter(|b| b.sigma_x >= BLUR_SIGMA_MIN || b.sigma_y >= BLUR_SIGMA_MIN) else {
    return (0, false, false);
  };
  let levels = blur_levels(b.sigma_x, b.sigma_y);
  let (x, y) = level_sigmas(b.sigma_x, b.sigma_y, levels);
  (levels, x >= BLUR_SIGMA_MIN, y >= BLUR_SIGMA_MIN)
}

/// The size of each storage numbered within a draw: every atlas
/// (`Step::AtlasBegin`) and every backdrop stage's storages.
pub(crate) fn atlas_sizes(s: &Schedule) -> Vec<(i32, i32)> {
  let mut sizes = Vec::new();
  let mut put = |number: usize, size: (i32, i32)| {
    if sizes.len() <= number {
      sizes.resize(number + 1, (0, 0));
    }
    sizes[number] = size;
  };
  for step in &s.steps {
    if let Step::AtlasBegin { atlas, size } = *step {
      put(atlas, size);
    }
  }
  for stage in s.groups.iter().flat_map(|g| g.stages.iter()) {
    for spill in 0..stage.storages() {
      put(stage.atlas + spill, stage.size);
    }
  }
  sizes
}

/// Where each of `layers_len` layers' image lies when it composites: the
/// place it opens in (`Step::Open`), or for a backdrop pane its region of
/// its group's last stage; `Own` for a layer that does not draw.
pub(crate) fn places(s: &Schedule, batches: &[Batch], layers_len: usize) -> Vec<Place> {
  let mut places = vec![Place::Own; layers_len];
  for step in &s.steps {
    if let Step::Open(begin, place) = *step {
      places[batches[begin].start] = place;
    }
  }
  for group in &s.groups {
    let Some(last) = group.stages.last() else { continue };
    for (&pane, region) in group.panes.iter().zip(&last.regions) {
      places[pane] = Place::Region { atlas: last.atlas + region.atlas, offset: region.offset };
    }
  }
  places
}

/// Whether `layer` is drawn ahead of the frame it composites into: every
/// layer but a backdrop layer, whose content starts from that frame.
pub(crate) fn draws_ahead(layer: &Layer) -> bool {
  !layer.backdrop
}

/// Whether a layer drawn ahead shares an atlas: every one but a blurred
/// layer, whose blur passes read its storage whole.
fn shares_atlas(layer: &Layer) -> bool {
  layer.blur.is_none()
}

/// The steps that draw `batches`, the layer table `layers` beside them:
/// the drawn-ahead layers first (with `options.ahead` false, none: every
/// layer inline, the walk's order), by nesting level from the deepest, each
/// level's plain layers packed into atlases of `options.atlas` pixels
/// (None: every layer in storage of its own), then `Step::Target`, then the
/// target's own pass, a backdrop pane's group where the pane sits. `bounds`
/// is the device box a batch may write (walk.rs `Walked::batch_bounds`).
pub(crate) fn schedule(
  batches: &[Batch],
  layers: &[Layer],
  bounds: &dyn Fn(usize) -> Option<Box2D<i32>>,
  options: Options,
) -> Schedule {
  let ends = matching_ends(batches);
  let walk = Walk { batches, layers, ends: &ends, bounds, options };
  let mut levels: Vec<Vec<Block>> = Vec::new();
  let mut groups = Vec::new();
  let mut atlases = 0;
  let main = pass(&walk, 0, batches.len(), 0, &mut levels, &mut groups, &mut atlases);
  let mut steps = Vec::new();
  for blocks in levels.iter().rev() {
    emit_level(blocks, layers, options.atlas, &mut atlases, &mut steps);
  }
  steps.push(Step::Target);
  steps.extend(main);
  Schedule { steps, groups }
}

// What every recursion of `pass` reads: the batches, the layer table, each
// `LayerBegin`'s `LayerEnd`, the device box each batch may write (None:
// unbounded) and the options.
struct Walk<'a> {
  batches: &'a [Batch],
  layers: &'a [Layer],
  ends: &'a [usize],
  bounds: &'a dyn Fn(usize) -> Option<Box2D<i32>>,
  options: Options,
}

// For each `LayerBegin`, the index of its `LayerEnd`; 0 for any other
// batch, which nothing reads.
fn matching_ends(batches: &[Batch]) -> Vec<usize> {
  let mut ends = vec![0; batches.len()];
  let mut open = Vec::new();
  for (i, batch) in batches.iter().enumerate() {
    match batch.program {
      BatchProgram::LayerBegin => open.push(i),
      BatchProgram::LayerEnd => {
        let begin = open.pop().expect("a layer's end marker closes its begin marker");
        ends[begin] = i;
      }
      _ => {}
    }
  }
  debug_assert!(open.is_empty(), "every layer's begin marker has its end");
  ends
}

// A layer drawn ahead: its marker batches, its index in the layer table
// and the steps of its content.
struct Block {
  begin: usize,
  end: usize,
  layer: usize,
  inner: Vec<Step>,
}

// The steps of the frame drawing batches `from..to` at nesting `depth`
// (0: the target's pass), a drawn-ahead layer inside it replaced by its
// composite and its block pushed onto `levels[depth]`, after the blocks of
// the layers inside it (at deeper levels); the backdrop panes gathered into
// groups (`Gathering`), each group's steps (`group_steps`) at its anchor,
// just before its first pane's composite, the group pushed onto `groups`
// and its storages numbered on from `atlases`.
fn pass(
  walk: &Walk,
  from: usize,
  to: usize,
  depth: usize,
  levels: &mut Vec<Vec<Block>>,
  groups: &mut Vec<BackdropGroup>,
  atlases: &mut usize,
) -> Vec<Step> {
  let (batches, layers, ends) = (walk.batches, walk.layers, walk.ends);
  let mut steps = Vec::new();
  let mut open: Option<Gathering> = None;
  let mut i = from;
  while i < to {
    if batches[i].program != BatchProgram::LayerBegin {
      steps.push(Step::Batch(i));
      if let Some(gathering) = open.as_mut() {
        gathering.write((walk.bounds)(i));
      }
      i += 1;
      continue;
    }
    let end = ends[i];
    let layer = &layers[batches[i].start];
    if !layer.rect.is_empty() {
      let inner = pass(walk, i + 1, end, depth + 1, levels, groups, atlases);
      if layer.backdrop {
        let shape = ladder(layer.blur);
        let seals = uses_scratch(walk, &inner);
        let pane = Block { begin: i, end, layer: batches[i].start, inner };
        let joins = walk.options.group && open.as_ref().is_some_and(|g| g.admits(layer.rect, shape));
        match open.as_mut().filter(|_| joins) {
          Some(gathering) => {
            gathering.panes.push(pane);
            gathering.sealed |= seals;
          }
          None => {
            if let Some(closed) = open.take() {
              close(walk, closed, &mut steps, groups, atlases);
            }
            open = Some(Gathering {
              anchor: steps.len(),
              panes: vec![pane],
              shape,
              writes: Vec::new(),
              everything: false,
              sealed: seals,
            });
          }
        }
      } else if walk.options.ahead && draws_ahead(layer) {
        if levels.len() <= depth {
          levels.resize_with(depth + 1, Vec::new);
        }
        levels[depth].push(Block { begin: i, end, layer: batches[i].start, inner });
      } else {
        steps.push(Step::Open(i, Place::Own));
        steps.extend(inner);
        steps.push(Step::Close(end, Place::Own));
      }
      steps.push(Step::Composite(end));
      if let Some(gathering) = open.as_mut() {
        gathering.write(Some(layer.rect));
      }
    }
    i = end + 1;
  }
  if let Some(closed) = open.take() {
    close(walk, closed, &mut steps, groups, atlases);
  }
  steps
}

// A backdrop group gathering in one `pass`: where its steps go (`anchor`,
// the index in the pass's steps just before its first pane's composite),
// its panes in walk order, their blur's shape (`ladder`), the device boxes
// the pass wrote since the anchor (`everything` once one is unbounded), and
// whether a pane's content used the resolve scratch, so no pane joins
// after it (`sealed`).
struct Gathering {
  anchor: usize,
  panes: Vec<Block>,
  shape: (u32, bool, bool),
  writes: Vec<Box2D<i32>>,
  everything: bool,
  sealed: bool,
}

impl Gathering {
  // Note a write of the pass since the anchor: a device box, None for an
  // unbounded one; an empty box (a batch that writes no color) is none.
  fn write(&mut self, bounds: Option<Box2D<i32>>) {
    match bounds {
      None => self.everything = true,
      Some(b) if !b.is_empty() => self.writes.push(b),
      Some(_) => {}
    }
  }

  // Whether a pane of device rect `rect` and blur shape `shape` joins: its
  // capture taken at the anchor holds what it would hold where it sits, as
  // nothing written since meets its rect, and its stages are the group's.
  fn admits(&self, rect: Box2D<i32>, shape: (u32, bool, bool)) -> bool {
    !self.sealed && !self.everything && self.shape == shape && !self.writes.iter().any(|w| w.intersects(&rect))
  }
}

// Whether a pane's content `inner` uses the resolve scratch, where the
// group's captures lie until its blur stages and fill copies read them: a
// backdrop inside it captures there, and a shader blend mode's composite
// copies its destination there.
fn uses_scratch(walk: &Walk, inner: &[Step]) -> bool {
  inner.iter().any(|step| match *step {
    Step::Capture(_) => true,
    Step::Composite(end) => shader_mode(walk.layers[walk.batches[end].start].blend).is_some(),
    _ => false,
  })
}

// Close `gathering`: its group's steps spliced into `steps` at its anchor.
// The executor rebinds the parent's frame at a composite only, so the first
// pane's composite must follow the group's steps with no batch between.
fn close(
  walk: &Walk,
  gathering: Gathering,
  steps: &mut Vec<Step>,
  groups: &mut Vec<BackdropGroup>,
  atlases: &mut usize,
) {
  let first = gathering.panes[0].end;
  let block = group_steps(walk, gathering.panes, groups, atlases);
  let after = gathering.anchor + block.len();
  steps.splice(gathering.anchor..gathering.anchor, block);
  debug_assert_eq!(
    steps.get(after),
    Some(&Step::Composite(first)),
    "a backdrop group's first composite follows its steps"
  );
}

// The steps of the backdrop group of `panes` (blocks of one nesting level,
// in walk order, of one ladder shape), pushed onto `groups`: its captures,
// its filled first stage when it fills (`BackdropGroup`), each pane a
// region of it drawn as a plain atlas's is, and its blur stages. A stage
// packs its regions into the target's bucket, halved per halving, and its
// storages take the bucket of what the regions reach (`extent`). Each
// stage's storages are numbered on from `atlases`.
fn group_steps(walk: &Walk, panes: Vec<Block>, groups: &mut Vec<BackdropGroup>, atlases: &mut usize) -> Vec<Step> {
  let target = walk.options.target;
  let first = &walk.layers[panes[0].layer];
  let (levels, x, y) = ladder(first.blur);
  let fill = panes.iter().any(|p| !p.inner.is_empty()) || (levels == 0 && !x && !y);
  // Each pane's content size in its storage (`Layer::drawn`, its device
  // rect: a backdrop layer is never prescaled).
  let content: Vec<(i32, i32)> = panes
    .iter()
    .map(|p| {
      let drawn = walk.layers[p.layer].drawn;
      (drawn.width(), drawn.height())
    })
    .collect();
  let number = groups.len();
  let mut steps = vec![Step::Capture(number)];
  let mut stages = Vec::new();
  // A stage packed into `bound` pixels, each pane's region its content
  // halved `halvings` times.
  let mut stage = |bound: (i32, i32), halvings: u32| {
    let sizes: Vec<(i32, i32)> = content.iter().map(|&c| halved(c, halvings)).collect();
    let regions = pack(&sizes, bound);
    let stage = Stage { atlas: *atlases, size: bucket(extent(&sizes, &regions)), regions };
    *atlases += stage.storages();
    stage
  };
  if fill {
    let filled = stage(target, 0);
    emit_regions(&panes, &filled, &mut steps);
    stages.push(filled);
  }
  for k in 1..=levels {
    stages.push(stage(bucket(halved(target, k)), k));
  }
  let last_bound = bucket(halved(target, levels));
  for _ in [x, y].into_iter().filter(|&axis| axis) {
    stages.push(stage(last_bound, levels));
  }
  steps.push(Step::Blur(number));
  groups.push(BackdropGroup {
    panes: panes.iter().map(|p| p.layer).collect(),
    begins: panes.iter().map(|p| p.begin).collect(),
    fill,
    stages,
  });
  steps
}

// The width and height the regions of `sizes` placed at `regions` reach
// from their storage's corner, the most over every storage.
fn extent(sizes: &[(i32, i32)], regions: &[Placed]) -> (i32, i32) {
  sizes
    .iter()
    .zip(regions)
    .fold((0, 0), |(w, h), (&(rw, rh), placed)| (w.max(placed.offset.0 + rw), h.max(placed.offset.1 + rh)))
}

// The steps that draw `blocks` into the regions of `stage`'s storages, one
// pass per storage: each storage taken and cleared once
// (`Step::AtlasBegin`), its regions drawn, then finished (`Step::AtlasEnd`).
fn emit_regions<'a>(blocks: impl IntoIterator<Item = &'a Block>, stage: &Stage, steps: &mut Vec<Step>) {
  let mut current = None;
  for (block, placed) in blocks.into_iter().zip(&stage.regions) {
    let number = stage.atlas + placed.atlas;
    if current != Some(number) {
      if let Some(previous) = current {
        steps.push(Step::AtlasEnd(previous));
      }
      steps.push(Step::AtlasBegin { atlas: number, size: stage.size });
      current = Some(number);
    }
    let place = Place::Region { atlas: number, offset: placed.offset };
    steps.push(Step::Open(block.begin, place));
    steps.extend(block.inner.iter().copied());
    steps.push(Step::Close(block.end, place));
  }
  if let Some(last) = current {
    steps.push(Step::AtlasEnd(last));
  }
}

// The steps of one nesting level's drawn-ahead layers: the ones that keep
// storage of their own first, each in a pass of its own, then the rest
// packed into atlases of `atlas` pixels (`pack`), one pass each, numbered
// on from `atlases`.
fn emit_level(
  blocks: &[Block],
  layers: &[Layer],
  atlas: Option<(i32, i32)>,
  atlases: &mut usize,
  steps: &mut Vec<Step>,
) {
  let layer = |block: &Block| &layers[block.layer];
  let shared = |block: &Block| atlas.is_some() && shares_atlas(layer(block));
  for block in blocks.iter().filter(|b| !shared(b)) {
    steps.push(Step::Open(block.begin, Place::Own));
    steps.extend(block.inner.iter().copied());
    steps.push(Step::Close(block.end, Place::Own));
  }
  let Some(size) = atlas else { return };
  let regions: Vec<&Block> = blocks.iter().filter(|b| shared(b)).collect();
  if regions.is_empty() {
    return;
  }
  let sizes: Vec<(i32, i32)> = regions.iter().map(|b| (layer(b).drawn.width(), layer(b).drawn.height())).collect();
  let stage = Stage { atlas: *atlases, size, regions: pack(&sizes, size) };
  *atlases += stage.storages();
  emit_regions(regions, &stage, steps);
}

/// Where one region went: its atlas (numbered from 0 within one `pack`)
/// and its offset in it, window pixels, x right and y up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
  pub atlas: usize,
  pub offset: (i32, i32),
}

/// Where a region of each of `sizes` goes in atlases of `atlas` pixels, in
/// the sizes' order: shelf packing, each region to the right of the one
/// before it along a row as tall as the row's tallest region, a new row
/// above the row when the region does not fit beside it, a new atlas when
/// the row does not fit above. A size the atlas cannot hold at all takes an
/// atlas alone, at its corner (the executor's scissor cuts it; a layer's
/// rect never exceeds the target, which the atlas is at least as large as).
pub(crate) fn pack(sizes: &[(i32, i32)], atlas: (i32, i32)) -> Vec<Placed> {
  let (aw, ah) = atlas;
  let mut out = Vec::with_capacity(sizes.len());
  let mut number = 0;
  // The row's left cursor, its bottom, and its height so far.
  let (mut x, mut y, mut row) = (0, 0, 0);
  let mut empty = true;
  for &(w, h) in sizes {
    debug_assert!(w <= aw && h <= ah, "a region ({w}x{h}) exceeds the atlas ({aw}x{ah})");
    if x + w > aw && x > 0 {
      y += row;
      x = 0;
      row = 0;
    }
    if y + h > ah && !empty {
      number += 1;
      x = 0;
      y = 0;
      row = 0;
    }
    out.push(Placed { atlas: number, offset: (x, y) });
    x += w;
    row = row.max(h);
    empty = false;
  }
  out
}
