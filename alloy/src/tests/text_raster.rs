// A `<text>` drawn straight into the frame (okf/done/own-renderer.md,
// stage 2): its glyph runs recorded as `draw_glyphs` ops under the painted
// box's origin and density, against the text atlas's texture, and what
// the tree does when the atlas moves its cells beneath those recordings.
// No GL: a stand-in raster thread answers texture creates with handles of
// no renderer (`renderer::test_texture`) and refuses everything else, so
// the atlas has a texture and the walk reads back what the paint walk drew
// (`DisplayList::ops`, `renderer::oplog::placed`, and anvil's own walk for
// the texture a run samples), and which runs a text recorded by reference
// from its record (anvil's `DisplayList::glyph_runs`). The pixels are
// alloy/tests/glyph_run.rs.
use crate::gpu::{GlyphQuad, GlyphRun};
use crate::raster::RasterCmd;
use crate::renderer::anvil::ramps::RampTable;
use crate::renderer::anvil::walk::{walk, KIND_GLYPH};
use crate::renderer::oplog::{placed, Op};
use crate::renderer::prelude::*;
use crate::renderer::{test_texture, DisplayList, DisplayListBuilder, ISize, Rect, Size};
use crate::rendertree::composite::{apply_content_changes, paint_phase, PaintStats};
use crate::rendertree::text::glyphs::FaceQuery;
use crate::rendertree::text::GLYPH_BLOCK_LINES;
use crate::rendertree::*;
use std::sync::Arc;
use std::time::{Duration, Instant};
use taffy::prelude::*;
use taffy::style::Overflow;

const ROOT: u64 = 1;
const HOLDER: u64 = 2;
const FIRST: u64 = 3;
const SECOND: u64 = 4;

// The window, logical px.
const WINDOW_W: f32 = 400.0;
const WINDOW_H: f32 = 300.0;
// A display that is not 1x, so the run's 1/scale is visible.
const HIDPI: f32 = 2.0;
// How far a run's device bounds may reach past the ink box: a mask cell's
// one texel of padding per side, plus the pixel its quad snaps to.
const CELL_SLOP: f32 = 2.0;
// Float noise on a device coordinate.
const EPS: f32 = 1e-3;
// How long a test gives the glyph worker to make a style's warm-up.
const WORKER_WAIT: Duration = Duration::from_secs(10);
// Frames a test paints for the warm-up to land without moving the atlas:
// a style warms once, so a move is followed by at most one more.
const REST_ROUNDS: u32 = 3;
// Frames the holder's recording replays without building its texts: past
// the 120 after which a text's record used to be released.
const STANDING_FRAMES: u32 = 150;

// A context whose raster thread is a stand-in: a texture create gets a
// handle with a fresh GL name and the asked size, every other command is
// refused (which answers a blocked rpc). The thread ends with the context.
pub(super) fn stand_in() -> crate::Context {
  let stats = Arc::new(crate::raster::RasterStats::new());
  let (tx, rx) = std::sync::mpsc::channel::<RasterCmd>();
  std::thread::spawn(move || {
    let mut name = 0;
    for cmd in rx {
      match cmd {
        RasterCmd::CreateTexture { width, height, reply, .. } => {
          name += 1;
          reply.send(Ok(test_texture(name, ISize::new(width as i64, height as i64)))).ok();
        }
        other => other.refuse("no raster thread in a lib test"),
      }
    }
  });
  crate::Context::new(crate::raster::RasterSender::new(tx, stats.clone()), stats, None)
}

fn size(tree: &mut RenderTree, id: u64, w: f32, h: f32) {
  let style = tree.node_mut(id).style_mut().expect("laid-out node");
  style.size = taffy::Size { width: length(w), height: length(h) };
}

fn label(text: &str) -> Text {
  let mut label = Text::default();
  label.set_plain_text(text.to_string());
  label
}

// root(1) > holder(2, a Recording boundary, a column) > first(3), second(4)
fn tree_with_two_texts() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  let mut holder = View::default().with_layout();
  holder.repaint_boundary = BoundaryMode::Recording;
  tree.create_node(HOLDER, holder);
  tree.create_node(FIRST, label("Hello").with_layout());
  tree.create_node(SECOND, label("world").with_layout());
  tree.insert_node(ROOT, HOLDER, None).expect("insert");
  tree.insert_node(HOLDER, FIRST, None).expect("insert");
  tree.insert_node(HOLDER, SECOND, None).expect("insert");
  tree.root = Some(ROOT);
  size(&mut tree, ROOT, WINDOW_W, WINDOW_H);
  size(&mut tree, HOLDER, WINDOW_W, WINDOW_H);
  tree.node_mut(HOLDER).style_mut().expect("laid-out node").flex_direction = FlexDirection::Column;
  tree
}

struct Stage {
  platform: PlatformContext,
  alloy: crate::Context,
  tree: RenderTree,
}

impl Stage {
  fn new() -> Self {
    let platform = crate::tests::text_platform();
    platform.set_window_size(WINDOW_W, WINDOW_H);
    platform.set_display_scale(HIDPI);
    Stage { platform, alloy: stand_in(), tree: tree_with_two_texts() }
  }

  // One frame as composite::render records it: the display scale first,
  // then the walk in logical px.
  fn frame(&mut self) -> (DisplayList, PaintStats) {
    apply_content_changes(&mut self.tree, &self.platform, &self.alloy);
    let mut builder = DisplayListBuilder::new(None);
    builder.scale(HIDPI, HIDPI);
    let stats = paint_phase(&mut builder, &mut self.tree, &self.platform, &self.alloy);
    (builder.build().expect("a builder always builds a list"), stats)
  }

  fn settle_warm(&self) -> bool {
    settle_warm(&self.platform)
  }

  // Frames until the warm-up has landed without moving the atlas: the
  // last frame's list, whose runs the next frame keeps unless something
  // changes.
  fn rest(&mut self) -> DisplayList {
    for _ in 0..REST_ROUNDS {
      let (dl, _) = self.frame();
      if !self.settle_warm() {
        return dl;
      }
    }
    panic!("the warm-up kept moving the atlas");
  }

  fn text(&self, id: u64) -> &Text {
    match &self.tree.node(id).kind {
      ElementKind::Text(text) => text,
      _ => panic!("node {id} is a text"),
    }
  }

  // The atlas's GL name now, from the registry.
  fn atlas_name(&self) -> glow::NativeTexture {
    let id = self.platform.text_atlas_texture_id().expect("a text flushed the atlas");
    let entry = self.alloy.textures.get(id).expect("the atlas is registered");
    entry.handle.as_ref().map(|h| h.gl_name()).expect("the atlas has a handle")
  }
}

// Land the glyph worker's warm-up cells until none is queued: a text at
// the display scale warms its style on first sight, and a landing that
// grows the atlas is a move like any other. Returns whether the atlas
// moved while landing them.
pub(super) fn settle_warm(platform: &PlatformContext) -> bool {
  let generation = platform.text_atlas_generation();
  let started = Instant::now();
  loop {
    let mut atlas = platform.text_atlas();
    atlas.land();
    if atlas.queued_cells() == 0 {
      break;
    }
    assert!(started.elapsed() < WORKER_WAIT, "the worker did not finish: {} cells queued", atlas.queued_cells());
    drop(atlas);
    std::thread::sleep(Duration::from_millis(1));
  }
  platform.text_atlas_generation() != generation
}

// The shared quads of the frame's glyph runs, in recording order, the
// holder's recording flattened in place.
pub(super) fn runs(dl: &DisplayList) -> Vec<Arc<[GlyphQuad]>> {
  dl.glyph_runs().into_iter().map(|(quads, _)| quads).collect()
}

// Whether two frames hold the very same runs, by reference.
pub(super) fn same_runs(a: &[Arc<[GlyphQuad]>], b: &[Arc<[GlyphQuad]>]) -> bool {
  a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}

// The GL names the frame's glyph runs sample, in batch order.
fn glyph_names(dl: &DisplayList) -> Vec<glow::NativeTexture> {
  let walked = walk(dl, ISize::new((WINDOW_W * HIDPI) as i64, (WINDOW_H * HIDPI) as i64), &mut RampTable::new());
  walked
    .batches
    .iter()
    .filter(|b| walked.instances[b.start..b.start + b.count].iter().any(|i| i.offset_kind_stroke[2] == KIND_GLYPH))
    .map(|b| b.texture.expect("a glyph batch samples the atlas").0)
    .collect()
}

// The ops of `ops` with every nested list's ops in its place (the
// holder's recording replays as one).
fn flat(ops: &[Op]) -> Vec<&Op> {
  let mut out = Vec::new();
  for op in ops {
    match op {
      Op::DrawDisplayList { ops, .. } => out.extend(flat(ops)),
      op => out.push(op),
    }
  }
  out
}

#[test]
fn a_text_records_its_glyph_runs_under_its_box_origin_and_density() {
  let mut stage = Stage::new();
  let (dl, _) = stage.frame();
  let ops = flat(dl.ops());
  // Each text: save, translate to its box's origin, scale by 1/density,
  // its runs, restore.
  let runs: Vec<usize> =
    ops.iter().enumerate().filter(|(_, op)| matches!(op, Op::DrawGlyphs { .. })).map(|(at, _)| at).collect();
  assert_eq!(runs.len(), 2, "one solid run per text: {ops:?}");
  for &at in &runs {
    assert!(matches!(ops[at - 3], Op::Save), "{:?}", &ops[at - 3..=at + 1]);
    assert!(matches!(ops[at - 2], Op::Translate { .. }), "{:?}", ops[at - 2]);
    assert_eq!(*ops[at - 1], Op::Scale { x: 1.0 / HIDPI, y: 1.0 / HIDPI });
    assert!(matches!(ops[at + 1], Op::Restore), "{:?}", ops[at + 1]);
    let Op::DrawGlyphs { quads, gradient, .. } = ops[at] else { unreachable!() };
    assert_eq!((*quads, *gradient), (5, false), "five letters, solid");
  }
  // In device pixels a quad's pixel is one device pixel, and the box's
  // origin lands on a whole one, so every quad sits on the device grid.
  let draws: Vec<_> = placed(dl.ops()).into_iter().filter(|p| matches!(p.op, Op::DrawGlyphs { .. })).collect();
  for draw in &draws {
    let m = draw.to_device;
    assert!((m.m11 - 1.0).abs() < EPS && (m.m22 - 1.0).abs() < EPS, "{m:?}");
    assert!((m.m41.round() - m.m41).abs() < EPS && (m.m42.round() - m.m42).abs() < EPS, "{m:?}");
  }
  // The run's device bounds lie on the text's ink: across, inside its ink
  // box (from the pen, before the first glyph's bearing, to the last
  // glyph's extent), a cell's padding and its snapped pixel aside; down,
  // inside its line box.
  let mut top = 0.0;
  for (id, draw) in [FIRST, SECOND].into_iter().zip(&draws) {
    let run: Rect = draw.device_rect().expect("an upright run");
    let ink = stage.text(id).detached_bounds(Size::new(WINDOW_W, WINDOW_H));
    let (left, right) = (ink.min_x() * HIDPI, ink.max_x() * HIDPI);
    let (line_top, line_bottom) = (top * HIDPI, (top + ink.size.height) * HIDPI);
    top += ink.size.height;
    assert!(run.size.width > 0.0 && run.size.height > 0.0, "node {id}: {run:?}");
    assert!(run.min_x() >= left - CELL_SLOP && run.max_x() <= right + CELL_SLOP, "node {id}: {run:?} vs {ink:?}");
    assert!(run.min_y() >= line_top && run.max_y() <= line_bottom, "node {id}: {run:?} in {line_top}..{line_bottom}");
  }
}

#[test]
fn texts_in_one_frame_record_against_one_atlas_texture() {
  let mut stage = Stage::new();
  let (dl, _) = stage.frame();
  // Both texts' runs share one batch over the atlas as the registry has it.
  assert_eq!(glyph_names(&dl), vec![stage.atlas_name()]);
  // Each recorded glyph placements, and the tree holds both for the next
  // move of the atlas.
  assert!(stage.text(FIRST).has_raster() && stage.text(SECOND).has_raster());
  let mut held = stage.tree.text_raster_nodes();
  held.sort_unstable();
  assert_eq!(held, vec![FIRST, SECOND]);
}

#[test]
fn a_move_of_the_atlas_re_records_the_texts_on_a_new_texture() {
  let mut stage = Stage::new();
  let (before, _) = stage.frame();
  let old = stage.atlas_name();
  // At rest nothing re-records, the holder's recording replays, unless the
  // warm-up's landing moved the cells.
  let warm_moved = stage.settle_warm();
  let (_, rest) = stage.frame();
  assert_eq!(rest.boundaries_recorded, u32::from(warm_moved), "warm-up moved the atlas: {warm_moved}");
  let old = if warm_moved { stage.atlas_name() } else { old };
  // A font reset moves every cell (the same fonts, re-registered): the
  // generation moves, and the next frame re-records the texts' boundary
  // against the texture the flush made, at a new GL name.
  let generation = stage.platform.text_atlas_generation();
  stage.platform.reset_fonts(vec![FontPayload {
    alias: Some("sans".to_string()),
    bytes: std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/NotoSans.ttf")),
  }]);
  assert!(stage.platform.text_atlas_generation() > generation);
  let (after, moved) = stage.frame();
  assert_eq!(moved.boundaries_recorded, 1, "the damage re-records the holder");
  let new = stage.atlas_name();
  assert_ne!(new, old, "a whole upload takes a new name");
  assert_eq!(glyph_names(&after), vec![new]);
  // The frame recorded before still names the texture it was made
  // against, whose handle it holds: it draws the old placements from the
  // old texels.
  let first = glyph_names(&before);
  assert_eq!(first.len(), 1);
  assert_ne!(first[0], new);
  // Seen once: the frame after re-records only if the re-made style's
  // warm-up moved the cells again.
  let warm_moved = stage.settle_warm();
  let (_, settled) = stage.frame();
  assert_eq!(settled.boundaries_recorded, u32::from(warm_moved), "warm-up moved the atlas: {warm_moved}");
}

#[test]
fn a_text_at_rest_re_records_the_same_runs() {
  // No recording boundary: every frame builds both texts.
  let mut stage = Stage::new();
  stage.tree.node_mut(HOLDER).repaint_boundary = BoundaryMode::None;
  let first = stage.rest();
  let generation = stage.platform.text_atlas_generation();
  let (second, stats) = stage.frame();
  assert_eq!(stage.platform.text_atlas_generation(), generation, "nothing moved the atlas");
  assert_eq!((stats.boundaries_recorded, stats.boundaries_reused), (0, 0), "nothing replays");
  // Built again, recorded by reference: the runs are the ones the record
  // kept, not remade.
  let (before, after) = (runs(&first), runs(&second));
  assert_eq!(after.len(), 2, "one run per text");
  assert!(same_runs(&before, &after), "the runs were remade");
}

#[test]
fn an_atlas_move_refreshes_the_runs() {
  let mut stage = Stage::new();
  let before = stage.rest();
  let generation = stage.platform.text_atlas_generation();
  stage.platform.reset_fonts(vec![FontPayload {
    alias: Some("sans".to_string()),
    bytes: std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/NotoSans.ttf")),
  }]);
  assert!(stage.platform.text_atlas_generation() > generation);
  let (after, moved) = stage.frame();
  assert_eq!(moved.boundaries_recorded, 1, "the damage re-records the holder");
  // Both texts read their placements again, into the new texture.
  let (old, new) = (runs(&before), runs(&after));
  assert_eq!((old.len(), new.len()), (2, 2));
  assert!(old.iter().zip(&new).all(|(a, b)| !Arc::ptr_eq(a, b)), "a run outlived the move");
  assert_eq!(glyph_names(&after), vec![stage.atlas_name()]);
}

// The colors of the frame's glyph runs, in recording order, the holder's
// recording flattened in place.
fn run_colors(dl: &DisplayList) -> Vec<[f32; 4]> {
  flat(dl.ops())
    .into_iter()
    .filter_map(|op| match op {
      Op::DrawGlyphs { color, .. } => Some(*color),
      _ => None,
    })
    .collect()
}

// Whether the frame's glyph runs carry a gradient, in recording order.
fn run_gradients(dl: &DisplayList) -> Vec<bool> {
  flat(dl.ops())
    .into_iter()
    .filter_map(|op| match op {
      Op::DrawGlyphs { gradient, .. } => Some(*gradient),
      _ => None,
    })
    .collect()
}

#[test]
fn a_color_change_recolors_the_kept_runs() {
  let mut stage = Stage::new();
  let before = runs(&stage.rest());
  let red = crate::renderer::Color::new_srgba(1.0, 0.0, 0.0, 1.0);
  stage.tree.edit(FIRST, |el| el.kind.paint_mut().expect("a text paints").set_color(Some(red)));
  let (dl, changed) = stage.frame();
  assert_eq!(changed.boundaries_recorded, 1, "the paint damage re-records the holder");
  let after = runs(&dl);
  assert_eq!(after.len(), 2);
  // Both texts re-recorded their kept quads by reference; the recolored
  // one carries its new color on the op.
  assert!(Arc::ptr_eq(&before[0], &after[0]), "the recolored text remade its quads");
  assert!(Arc::ptr_eq(&before[1], &after[1]), "the unchanged text remade its quads");
  assert_eq!(run_colors(&dl)[0], [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn a_color_change_does_not_reshape() {
  let mut stage = Stage::new();
  stage.rest();
  let generation = stage.text(FIRST).shaping_generation();
  let red = crate::renderer::Color::new_srgba(1.0, 0.0, 0.0, 1.0);
  stage.tree.edit(FIRST, |el| el.kind.paint_mut().expect("a text paints").set_color(Some(red)));
  stage.frame();
  assert_eq!(stage.text(FIRST).shaping_generation(), generation, "a recolor reshaped the text");
  // A text change does reshape.
  stage.tree.edit(FIRST, |el| match &mut el.kind {
    ElementKind::Text(text) => {
      text.set_plain_text("Goodbye".to_string());
      Damage::Layout
    }
    _ => panic!("node {FIRST} is a text"),
  });
  stage.frame();
  assert!(stage.text(FIRST).shaping_generation() > generation, "a text change kept the shaping");
}

#[test]
fn a_gradient_change_remakes_the_runs() {
  let mut stage = Stage::new();
  let before = runs(&stage.rest());
  let stops = vec![
    GradientStop { offset: 0.0, color: crate::renderer::Color::new_srgba(1.0, 0.0, 0.0, 1.0) },
    GradientStop { offset: 1.0, color: crate::renderer::Color::new_srgba(0.0, 0.0, 1.0, 1.0) },
  ];
  let gradient =
    Gradient::linear_box(crate::renderer::Point::new(0.0, 0.0), crate::renderer::Point::new(1.0, 0.0), stops);
  stage.tree.edit(FIRST, |el| el.kind.paint_mut().expect("a text paints").set_gradient(gradient));
  let (dl, _) = stage.frame();
  let after = runs(&dl);
  assert_eq!(after.len(), 2);
  // The gradient's ramp is resolved into the run: its quads are remade,
  // and the op carries the gradient. The other text keeps its run.
  assert!(!Arc::ptr_eq(&before[0], &after[0]), "the graded text kept its quads");
  assert!(Arc::ptr_eq(&before[1], &after[1]), "the unchanged text remade its quads");
  assert_eq!(run_gradients(&dl), vec![true, false]);
}

#[test]
fn a_released_boundary_text_is_still_damaged_by_a_move() {
  let mut stage = Stage::new();
  stage.rest();
  // The holder replays for longer than a text's record used to live
  // unbuilt: its texts are never entered.
  for frame in 0..STANDING_FRAMES {
    let (_, standing) = stage.frame();
    assert_eq!((standing.boundaries_recorded, standing.boundaries_reused), (0, 1), "frame {frame}");
  }
  let mut held = stage.tree.text_raster_nodes();
  held.sort_unstable();
  assert_eq!(held, vec![FIRST, SECOND], "the texts keep their records");
  // A move still reaches them: the holder re-records against the new
  // texture, so the standing recording lets go of the old one.
  let old = stage.atlas_name();
  stage.platform.reset_fonts(vec![FontPayload {
    alias: Some("sans".to_string()),
    bytes: std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/NotoSans.ttf")),
  }]);
  let (after, moved) = stage.frame();
  assert_eq!(moved.boundaries_recorded, 1, "the damage re-records the holder");
  let new = stage.atlas_name();
  assert_ne!(new, old);
  assert_eq!(glyph_names(&after), vec![new]);
}

// A font size whose device ppem at HIDPI (800) is far above the mask cap.
const LARGE_FONT_SIZE: f32 = 400.0;
// The atlas side the large-text check caps at: smaller than one cell at
// the text's own ppem would be.
const SMALL_ATLAS: u32 = 512;

#[test]
fn a_text_above_the_mask_cap_draws_stretched_cells() {
  let mut stage = Stage::new();
  stage.tree.delete_node(HOLDER, SECOND).expect("delete");
  stage.platform.text_atlas().set_side_cap(SMALL_ATLAS);
  stage.tree.edit(FIRST, |el| match &mut el.kind {
    ElementKind::Text(text) => text.set_font_size(Some(LARGE_FONT_SIZE)),
    _ => panic!("node {FIRST} is a text"),
  });
  let (dl, _) = stage.frame();
  let draws: Vec<_> = placed(dl.ops()).into_iter().filter(|p| matches!(p.op, Op::DrawGlyphs { .. })).collect();
  assert_eq!(draws.len(), 1, "one run");
  let Op::DrawGlyphs { quads, .. } = draws[0].op else { unreachable!() };
  assert_eq!(*quads, 5, "five letters, every one drawn");
  let (width, height) = stage.platform.text_atlas().size();
  assert!(width <= SMALL_ATLAS && height <= SMALL_ATLAS, "{width}x{height}");
  // The run lies on the text's ink, a stretched cell's padding and AA
  // fringe aside: the slop of a cell texel, stretched.
  let stretch = LARGE_FONT_SIZE * HIDPI / text::glyphs::MAX_MASK_PPEM;
  let slop = CELL_SLOP * stretch;
  let run: Rect = draws[0].device_rect().expect("an upright run");
  let ink = stage.text(FIRST).detached_bounds(Size::new(WINDOW_W, WINDOW_H));
  let (left, right) = (ink.min_x() * HIDPI, ink.max_x() * HIDPI);
  assert!(run.size.width > 0.0 && run.size.height > 0.0, "{run:?}");
  assert!(run.min_x() >= left - slop && run.max_x() <= right + slop, "{run:?} vs {ink:?}");
  assert!(run.min_y() >= -slop && run.max_y() <= ink.size.height * HIDPI + slop, "{run:?} vs {ink:?}");
  // At its own size the text's cells would not fit the square at all: the
  // run's ink is several atlas sides tall.
  assert!(run.size.height > SMALL_ATLAS as f32, "{run:?}");
}

#[test]
fn a_span_at_font_size_zero_draws_nothing_and_the_rest_draws() {
  let mut stage = Stage::new();
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  tree.create_node(FIRST, Text::default().with_layout());
  let parts = [("Hello, ", None), ("hidden ", Some(0.0)), ("world", None)];
  for (at, (text, font_size)) in parts.into_iter().enumerate() {
    let mut span = Span { text: text.into(), ..Default::default() };
    span.set_font_size(font_size);
    let id = SECOND + at as u64;
    tree.create_node(id, span.no_layout());
    tree.insert_node(FIRST, id, None).expect("insert");
  }
  tree.insert_node(ROOT, FIRST, None).expect("insert");
  tree.root = Some(ROOT);
  size(&mut tree, ROOT, WINDOW_W, WINDOW_H);
  stage.tree = tree;
  let (dl, _) = stage.frame();
  let ops = flat(dl.ops());
  let quads: usize = ops.iter().map(|op| if let Op::DrawGlyphs { quads, .. } = op { *quads } else { 0 }).sum();
  // "Hello," and "world": the zero-size span adds no quad.
  assert_eq!(quads, 11, "{ops:?}");
  // The run's style is warmed at its device size; a zero-size one never
  // reaches the atlas.
  use text::glyphs::{weight_value, Hint, StyleKey};
  let platform = &stage.platform;
  let style = Text::default().run_style();
  let face = platform.glyphs().resolve(&style.font_family, &FaceQuery::of(&style)).expect("the default family");
  let weight = weight_value(style.font_weight);
  let darken = platform.text_darken_em();
  let key = |ppem: f32| StyleKey::new(face, ppem, weight, style.font_stretch, false, darken, Hint::Off);
  let atlas = platform.text_atlas();
  assert!(atlas.is_warmed(key(style.font_size * HIDPI)), "the paragraph's style is warmed");
  assert!(!atlas.is_warmed(key(0.0)), "a zero-size style reached the atlas");
}

// Set the first text's font size, and its underline.
fn style_first(stage: &mut Stage, font_size: f32, underline: bool) {
  stage.tree.edit(FIRST, |el| match &mut el.kind {
    ElementKind::Text(text) => {
      text.set_underline(Some(underline));
      text.set_font_size(Some(font_size))
    }
    _ => panic!("node {FIRST} is a text"),
  });
}

fn rect_draws(dl: &DisplayList) -> usize {
  flat(dl.ops()).into_iter().filter(|op| matches!(op, Op::DrawRect { .. })).count()
}

#[test]
fn an_underline_at_font_size_zero_draws_nothing() {
  let mut stage = Stage::new();
  stage.tree.delete_node(HOLDER, SECOND).expect("delete");
  // At a size, the underline is one rect under the run.
  style_first(&mut stage, text::DEFAULT_FONT_SIZE, true);
  let (dl, _) = stage.frame();
  assert_eq!(rect_draws(&dl), 1, "{:?}", flat(dl.ops()));
  // At 0 the run has no ink and the line no thickness: no rect, no glyph.
  style_first(&mut stage, 0.0, true);
  let (dl, _) = stage.frame();
  assert_eq!(rect_draws(&dl), 0, "{:?}", flat(dl.ops()));
  assert!(runs(&dl).is_empty(), "a zero-size text drew glyphs");
}

// A stretched size and twice it: both draw the cap's cells, the second
// stretched twice as far.
const STRETCHED_SIZE: f32 = 300.0;
const STRETCH_RATIO: f32 = 2.0;
// A fractional shift of the text's box, logical px.
const FRACTIONAL_SHIFT: f32 = 0.3;
// A scale on the text's parent, and how far its device bounds may stray
// from that ratio (the box origin snaps to a device pixel).
const PARENT_SCALE: f32 = 1.5;
const SCALE_SLACK: f32 = 0.02;
// A box wide enough for the stretched word on one line, logical px.
const WIDE_BOX: f32 = 4000.0;
// Float noise on a stretched quad's coordinate, device px.
const QUAD_EPS: f32 = 1e-2;

// The quads of the frame's only glyph run, each relative to the first
// quad's position: (x, y, w, h) and the cell it samples.
fn relative_quads(dl: &DisplayList) -> Vec<([f32; 4], [f32; 4])> {
  let runs = runs(dl);
  assert_eq!(runs.len(), 1, "one run");
  let first = runs[0][0].dst;
  runs[0].iter().map(|q| ([q.dst[0] - first[0], q.dst[1] - first[1], q.dst[2], q.dst[3]], q.src)).collect()
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
  a.iter().zip(b).all(|(a, b)| (a - b).abs() < QUAD_EPS)
}

#[test]
fn a_stretched_run_places_its_quads_in_proportion_anywhere() {
  let mut stage = Stage::new();
  stage.tree.delete_node(HOLDER, SECOND).expect("delete");
  // Room for the word on one line at every size.
  for id in [ROOT, HOLDER] {
    size(&mut stage.tree, id, WIDE_BOX, WINDOW_H);
  }
  style_first(&mut stage, STRETCHED_SIZE, false);
  let (dl, _) = stage.frame();
  let base = relative_quads(&dl);
  assert_eq!(base.len(), 5, "five letters");
  let base_device =
    placed(dl.ops()).into_iter().find_map(|p| p.device_rect().filter(|_| matches!(p.op, Op::DrawGlyphs { .. })));
  let base_device = base_device.expect("an upright run");
  // Twice the size: the same cells, every quad and every offset between
  // them twice as large, at float positions (no snapping).
  style_first(&mut stage, STRETCHED_SIZE * STRETCH_RATIO, false);
  let (dl, _) = stage.frame();
  let doubled = relative_quads(&dl);
  for ((a, a_src), (b, b_src)) in base.iter().zip(&doubled) {
    assert_eq!(a_src, b_src, "a stretched size samples the cap's cells");
    assert!(close(a.map(|v| v * STRETCH_RATIO), *b), "{a:?} doubled is not {b:?}");
  }
  // A fractional shift of the box moves the run, not the quads within it.
  style_first(&mut stage, STRETCHED_SIZE, false);
  stage.tree.node_mut(HOLDER).style_mut().expect("laid-out node").padding.left = length(FRACTIONAL_SHIFT);
  let (dl, _) = stage.frame();
  let shifted = relative_quads(&dl);
  for ((a, a_src), (b, b_src)) in base.iter().zip(&shifted) {
    assert_eq!(a_src, b_src);
    assert!(close(*a, *b), "{a:?} moved to {b:?} within the run");
  }
  // Under a scaling parent the run's device bounds scale with it.
  stage.tree.node_mut(HOLDER).style_mut().expect("laid-out node").padding.left = length(0.0);
  stage.tree.edit(HOLDER, |el| match &mut el.kind {
    ElementKind::View(view) => view.set_scale(Some(PARENT_SCALE)),
    _ => panic!("node {HOLDER} is a view"),
  });
  let (dl, _) = stage.frame();
  let draws: Vec<_> = placed(dl.ops()).into_iter().filter(|p| matches!(p.op, Op::DrawGlyphs { .. })).collect();
  assert_eq!(draws.len(), 1, "one run");
  let Op::DrawGlyphs { quads, .. } = draws[0].op else { unreachable!() };
  assert_eq!(*quads, 5, "five letters under the scale");
  let scaled = draws[0].device_rect().expect("an upright run");
  for (got, want) in [(scaled.size.width, base_device.size.width), (scaled.size.height, base_device.size.height)] {
    let ratio = got / want;
    assert!((ratio - PARENT_SCALE).abs() < SCALE_SLACK, "{scaled:?} over {base_device:?}: {ratio}");
  }
}

// The glyph record in blocks of lines (Text::record_glyphs, TextRaster): a
// long text keeps the blocks before an append and makes the rest, and a
// frame draws the blocks near the screen.

const SCROLLER: u64 = 20;
const COLUMN: u64 = 21;
const LONG: u64 = 22;
// A second text in the column: a fresh one of the long text's content.
const FRESH: u64 = 23;
// The long text's paragraphs and the words in each, and its width.
const LONG_PARAGRAPHS: usize = 40;
const LONG_WORDS: usize = 8;
const LONG_WIDTH: f32 = 360.0;
// Frames a new display scale takes to rest and be rastered at: past the
// raster policy's rest looks (text::SCALE_REST_LOOKS).
const SCALE_REST_FRAMES: u32 = 6;
// The scroll step of the cull sweep, logical px.
const SWEEP_STEP: f32 = 150.0;

fn long_content() -> String {
  let words = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"];
  (0..LONG_PARAGRAPHS)
    .map(|p| (0..LONG_WORDS).map(|w| words[(p + w) % words.len()]).collect::<Vec<_>>().join(" "))
    .collect::<Vec<_>>()
    .join("\n")
}

// root(1) > scroller(20, clips, a Recording boundary when `recording`) >
// column(21) > long(22, LONG_WIDTH wide)
fn long_stage(recording: bool) -> Stage {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  let mut scroller = View::default().with_layout();
  if recording {
    scroller.repaint_boundary = BoundaryMode::Recording;
  }
  tree.create_node(SCROLLER, scroller);
  tree.create_node(COLUMN, View::default().with_layout());
  tree.create_node(LONG, label(&long_content()).with_layout());
  tree.insert_node(ROOT, SCROLLER, None).expect("insert");
  tree.insert_node(SCROLLER, COLUMN, None).expect("insert");
  tree.insert_node(COLUMN, LONG, None).expect("insert");
  tree.root = Some(ROOT);
  size(&mut tree, ROOT, WINDOW_W, WINDOW_H);
  size(&mut tree, SCROLLER, WINDOW_W, WINDOW_H);
  let scroller = tree.node_mut(SCROLLER).style_mut().expect("laid-out node");
  scroller.overflow.x = Overflow::Hidden;
  scroller.overflow.y = Overflow::Hidden;
  tree.node_mut(COLUMN).style_mut().expect("laid-out node").flex_shrink = 0.0;
  tree.node_mut(LONG).style_mut().expect("laid-out node").size.width = length(LONG_WIDTH);
  let mut stage = Stage::new();
  stage.tree = tree;
  stage
}

impl Stage {
  fn set_text(&mut self, id: u64, content: String) {
    self.tree.edit(id, |el| match &mut el.kind {
      ElementKind::Text(text) => {
        text.set_plain_text(content);
        Damage::Layout
      }
      _ => panic!("node {id} is a text"),
    });
  }

  fn scroll_to(&mut self, y: f32) {
    self.tree.edit(SCROLLER, |el| match &mut el.kind {
      ElementKind::View(view) => view.set_scroll_y(Some(y)),
      _ => panic!("the scroller is a view"),
    });
  }

  // A fresh text of `content` beside the long one, built in the same
  // frames, against the same atlas.
  fn add_fresh(&mut self, content: &str) {
    self.tree.create_node(FRESH, label(content).with_layout());
    self.tree.insert_node(COLUMN, FRESH, None).expect("insert");
    self.tree.node_mut(FRESH).style_mut().expect("laid-out node").size.width = length(LONG_WIDTH);
  }

  fn blocks(&self, id: u64) -> Vec<Vec<GlyphRun>> {
    self.text(id).record_blocks()
  }
}

fn quads_of(blocks: &[Vec<GlyphRun>]) -> Vec<Vec<Vec<GlyphQuad>>> {
  blocks.iter().map(|b| b.iter().map(|r| r.quads().to_vec()).collect()).collect()
}

fn glyphs_placed() -> u32 {
  crate::rendertree::counters::take().glyphs_placed
}

// A text of several blocks records one run per paint per block (inside a
// recording, every block), a block a line range of GLYPH_BLOCK_LINES.
#[test]
fn a_long_text_records_a_run_per_block() {
  let mut stage = long_stage(true);
  let dl = stage.rest();
  let blocks = stage.blocks(LONG);
  assert!(blocks.len() >= 4, "a long text: {} blocks", blocks.len());
  assert!(blocks.iter().all(|b| b.len() == 1), "one paint, one run a block");
  assert_eq!(runs(&dl).len(), blocks.len(), "every block recorded inside the recording");
}

// An append keeps the blocks before the first line broken again, by
// reference, makes the rest, and ends equal to a fresh text of the content.
#[test]
fn an_append_makes_the_changed_blocks_only() {
  let mut stage = long_stage(true);
  stage.rest();
  let before = stage.blocks(LONG);
  let mut content = long_content();
  content.push_str(" iota kappa");
  stage.set_text(LONG, content.clone());
  glyphs_placed();
  stage.frame();
  let placed = glyphs_placed();
  let after = stage.blocks(LONG);
  let changed = after.len() - 1;
  for i in 0..changed.min(before.len() - 1) {
    assert!(before[i].iter().zip(&after[i]).all(|(a, b)| a.same(b)), "block {i} was remade");
  }
  let tail: usize = after[changed - 1..].iter().flatten().map(|r| r.quads().len()).sum();
  assert!(placed > 0 && placed as usize <= tail, "placed {placed} glyphs, the last two blocks hold {tail}");
  stage.add_fresh(&content);
  stage.rest();
  assert_eq!(quads_of(&stage.blocks(LONG)), quads_of(&stage.blocks(FRESH)), "the appended record is a fresh one");
}

// The cull: the frame records the blocks that meet the window only, a
// sweep of scroll offsets records every block between them, and a frame
// at rest records the same runs by reference. Inside a recording every
// block is recorded, and anvil's walk keeps the instances in the clip.
#[test]
fn a_frame_draws_the_blocks_near_the_screen() {
  let mut stage = long_stage(false);
  let first = stage.rest();
  let blocks = stage.blocks(LONG);
  let drawn = runs(&first);
  assert!(!drawn.is_empty() && drawn.len() < blocks.len(), "{} of {} blocks drawn", drawn.len(), blocks.len());
  let (again, _) = stage.frame();
  assert!(same_runs(&drawn, &runs(&again)), "a frame at rest records the same runs");
  let height = stage.tree.node(LONG).layout_data().size().height;
  let mut seen: Vec<Arc<[GlyphQuad]>> = Vec::new();
  let mut y = 0.0;
  while y < height {
    stage.scroll_to(y);
    let (dl, _) = stage.frame();
    for run in runs(&dl) {
      if !seen.iter().any(|s| Arc::ptr_eq(s, &run)) {
        seen.push(run);
      }
    }
    y += SWEEP_STEP;
  }
  assert_eq!(seen.len(), blocks.len(), "the sweep drew every block");
  // Inside a recording every block is recorded; the walk keeps only the
  // glyphs in the window's clip.
  let mut recorded = long_stage(true);
  let dl = recorded.rest();
  assert_eq!(runs(&dl).len(), recorded.blocks(LONG).len());
  let size = ISize::new((WINDOW_W * HIDPI) as i64, (WINDOW_H * HIDPI) as i64);
  let walked = walk(&dl, size, &mut RampTable::new());
  let glyphs = walked.instances.iter().filter(|i| i.offset_kind_stroke[2] == KIND_GLYPH).count();
  let all: usize = recorded.blocks(LONG).iter().flatten().map(|r| r.quads().len()).sum();
  assert!(glyphs > 0 && glyphs < all / 2, "{glyphs} of {all} glyphs walked");
}

// A record kept on an append takes what else changed with it: a paint
// first used in the appended lines, a color change in the same frame, and
// a gradient (one shared gradient, the kept quads).
#[test]
fn an_append_with_paint_changes_keeps_the_blocks() {
  let mut stage = long_stage(true);
  stage.rest();
  let before = stage.blocks(LONG);
  let red = crate::renderer::Color::new_srgba(1.0, 0.0, 0.0, 1.0);
  let mut content = long_content();
  content.push_str(" iota");
  stage.set_text(LONG, content.clone());
  stage.tree.edit(LONG, |el| el.kind.paint_mut().expect("a text paints").set_color(Some(red)));
  let (dl, _) = stage.frame();
  let after = stage.blocks(LONG);
  assert!(before[0][0].same(&after[0][0]), "a recolor and an append keep the first block");
  assert!(run_colors(&dl).iter().all(|c| *c == [1.0, 0.0, 0.0, 1.0]), "every block takes the new color");

  // A second paint, first used in the appended lines: a span.
  let mut stage = long_stage(true);
  stage.tree.create_node(30, Span { text: long_content(), ..Default::default() }.no_layout());
  let mut blue = Span { text: String::new(), ..Default::default() };
  blue.overrides.paint =
    Some(PaintState { color: crate::renderer::Color::new_srgba(0.0, 0.0, 1.0, 1.0), ..PaintState::default() });
  stage.tree.create_node(31, blue.no_layout());
  stage.tree.edit(LONG, |el| match &mut el.kind {
    ElementKind::Text(text) => {
      text.set_plain_text(String::new());
      Damage::Layout
    }
    _ => panic!("a text"),
  });
  stage.tree.insert_node(LONG, 30, None).expect("insert");
  stage.tree.insert_node(LONG, 31, None).expect("insert");
  stage.rest();
  let before = stage.blocks(LONG);
  stage.tree.edit(31, |el| match &mut el.kind {
    ElementKind::Span(s) => s.set_text(" blue words at the end".into()),
    _ => panic!("a span"),
  });
  stage.frame();
  let after = stage.blocks(LONG);
  assert!(before[0][0].same(&after[0][0]), "the first block kept");
  assert_eq!(after.last().expect("blocks").len(), 2, "the last block holds both paints");

  // A gradient text: one gradient shared by every block, the kept quads.
  let mut stage = long_stage(true);
  let stops = vec![
    GradientStop { offset: 0.0, color: crate::renderer::Color::new_srgba(1.0, 0.0, 0.0, 1.0) },
    GradientStop { offset: 1.0, color: crate::renderer::Color::new_srgba(0.0, 0.0, 1.0, 1.0) },
  ];
  let gradient =
    Gradient::linear_box(crate::renderer::Point::new(0.0, 0.0), crate::renderer::Point::new(0.0, 1.0), stops);
  stage.tree.edit(LONG, |el| el.kind.paint_mut().expect("a text paints").set_gradient(gradient));
  stage.rest();
  let before = stage.blocks(LONG);
  stage.set_text(LONG, format!("{}\nmore words\nand more", long_content()));
  stage.frame();
  let after = stage.blocks(LONG);
  assert!(before[0][0].same(&after[0][0]), "a gradient text keeps its first block's quads");
  let gradients = stage.text(LONG).record_gradients();
  assert_eq!(gradients.len(), after.len());
  assert!(gradients.iter().all(|g| Arc::ptr_eq(g, &gradients[0])), "one gradient, shared by every block");
}

// What else the record was made for changes with the append: the record is
// remade whole, and equal to a fresh one.
#[test]
fn an_append_with_a_new_scale_or_rendering_remakes_the_record() {
  type Change = fn(&mut Stage);
  let changes: [(&str, Change); 3] = [
    ("scale", |stage| stage.platform.set_display_scale(HIDPI + 1.0)),
    ("rendering", |stage| {
      let mut rendering = stage.platform.text_rendering();
      rendering.coverage.gamma += 0.1;
      stage.platform.set_text_rendering(rendering);
    }),
    ("font reset", |stage| {
      stage.platform.reset_fonts(vec![FontPayload {
        alias: Some("sans".to_string()),
        bytes: std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/NotoSans.ttf")),
      }])
    }),
  ];
  for (what, change) in changes {
    let mut stage = long_stage(true);
    stage.rest();
    let before = stage.blocks(LONG);
    change(&mut stage);
    let content = format!("{} iota", long_content());
    stage.set_text(LONG, content.clone());
    glyphs_placed();
    // A new scale is taken once it rests (the raster scale policy): the
    // frames up to it.
    for _ in 0..SCALE_REST_FRAMES {
      stage.frame();
    }
    stage.rest();
    let placed = glyphs_placed();
    let after = stage.blocks(LONG);
    assert!(!before[0][0].same(&after[0][0]), "{what}: the first block was kept");
    let all: usize = after.iter().flatten().map(|r| r.quads().len()).sum();
    assert!(placed as usize >= all, "{what}: placed {placed} of the text's {all}");
    stage.add_fresh(&content);
    stage.rest();
    assert_eq!(quads_of(&stage.blocks(LONG)), quads_of(&stage.blocks(FRESH)), "{what}");
  }
}

// An underlined long text draws the underlines of the lines in view, not
// every line's.
#[test]
fn an_underlined_long_text_draws_the_underlines_in_view() {
  let mut stage = long_stage(false);
  underline(&mut stage, None);
  let dl = stage.rest();
  let lines = rect_draws(&dl);
  let total = stage.blocks(LONG).len() * GLYPH_BLOCK_LINES;
  assert!(lines > 0 && lines < total / 2, "{lines} underlines of a text of about {total} lines");
}

fn underline(stage: &mut Stage, offset: Option<f32>) {
  stage.tree.edit(LONG, |el| match &mut el.kind {
    ElementKind::Text(text) => {
      text.set_underline_offset(offset);
      text.set_underline(Some(true))
    }
    _ => panic!("a text"),
  });
}

// Paragraphs whose last lines have no descender, so an underline reaches
// below the glyphs' ink, and below a block's.
const CAPITALS_PARAGRAPHS: usize = 80;
// The scroll step of the cull-edge sweep: half a logical pixel, a device
// pixel at HIDPI.
const HALF_PIXEL: f32 = 0.5;
// The underline offset below the baseline of the second sweep: far below
// the ink.
const LOW_UNDERLINE: f32 = 6.0;
// The outline of the third sweep, wider than a line is high: it reaches into
// view off a line whose letters and underline do not.
const LINE_WIDE_OUTLINE: f32 = 24.0;

// What a frame shows of the text in device pixels: its glyph instances
// that reach the window (snapped to a sixteenth of a pixel) and the
// underline rects that do, both sorted.
fn shown(dl: &DisplayList) -> (Vec<[i64; 4]>, Vec<[i64; 4]>) {
  const SUBPIXELS: f32 = 16.0;
  let size = ISize::new((WINDOW_W * HIDPI) as i64, (WINDOW_H * HIDPI) as i64);
  let window = Rect::new(crate::renderer::Point::zero(), Size::new(WINDOW_W * HIDPI, WINDOW_H * HIDPI));
  let snap = |r: Rect| [r.origin.x, r.origin.y, r.size.width, r.size.height].map(|v| (v * SUBPIXELS).round() as i64);
  let walked = walk(dl, size, &mut RampTable::new());
  let mut glyphs: Vec<[i64; 4]> = walked
    .instances
    .iter()
    .filter(|i| i.offset_kind_stroke[2] == KIND_GLYPH)
    .map(|i| {
      let x = i.rect[0] * i.linear[0] + i.offset_kind_stroke[0];
      let y = i.rect[1] * i.linear[3] + i.offset_kind_stroke[1];
      Rect::new(crate::renderer::Point::new(x, y), Size::new(i.rect[2], i.rect[3]))
    })
    .filter(|r| r.intersects(&window))
    .map(snap)
    .collect();
  let mut underlines: Vec<[i64; 4]> = placed(dl.ops())
    .iter()
    .filter(|p| matches!(p.op, Op::DrawRect { .. } | Op::DrawRoundedRect { .. }))
    .filter_map(|p| p.device_rect())
    .filter(|r| r.intersects(&window))
    .map(snap)
    .collect();
  glyphs.sort_unstable();
  underlines.sort_unstable();
  (glyphs, underlines)
}

// A culled record draws what a whole record draws, glyphs and underlines,
// at every half pixel of scroll where a block crosses the window's top or
// bottom edge: an underline below a block's ink, by the font's metrics or
// by an offset, is drawn while it can be seen.
#[test]
fn a_culled_record_draws_what_a_whole_record_draws_at_the_cull_edge() {
  let content = vec!["AAAA BBBB"; CAPITALS_PARAGRAPHS].join("\n");
  for (offset, outline) in [(None, 0.0), (Some(LOW_UNDERLINE), 0.0), (None, LINE_WIDE_OUTLINE)] {
    let make = |recording: bool| {
      let mut stage = long_stage(recording);
      stage.set_text(LONG, content.clone());
      underline(&mut stage, offset);
      stage.tree.edit(LONG, |el| match &mut el.kind {
        ElementKind::Text(text) => text.set_outline(Some(TextOutline { color: BLUE, width: outline })),
        _ => panic!("a text"),
      });
      stage.rest();
      stage
    };
    let (mut culled, mut whole) = (make(false), make(true));
    let height = culled.tree.node(LONG).layout_data().size().height;
    let line = height / CAPITALS_PARAGRAPHS as f32;
    let boundary = line * GLYPH_BLOCK_LINES as f32;
    // The second block's top at the window's top, then at its bottom: a
    // few lines either side, a half pixel at a time.
    let mut compared = 0;
    for edge in [boundary, boundary - WINDOW_H] {
      let mut y = edge - 2.0 * line;
      while y < edge + line {
        culled.scroll_to(y);
        whole.scroll_to(y);
        let (a, _) = culled.frame();
        let (b, _) = whole.frame();
        let (got, want) = (shown(&a), shown(&b));
        assert!(!want.1.is_empty(), "underlines in view at {y}");
        assert_eq!(got, want, "offset {offset:?}, outline {outline}, scrolled {y}");
        compared += 1;
        y += HALF_PIXEL;
      }
    }
    assert!(compared > 0);
  }
}

// A text that loses its lines draws none of its old blocks, and one that
// shrinks keeps the blocks before the change.
#[test]
fn a_text_that_shrinks_draws_its_new_lines_only() {
  let mut stage = long_stage(true);
  stage.rest();
  let before = stage.blocks(LONG);
  let half = long_content().split('\n').take(LONG_PARAGRAPHS / 2).collect::<Vec<_>>().join("\n");
  stage.set_text(LONG, half.clone());
  stage.frame();
  let after = stage.blocks(LONG);
  assert!(after.len() < before.len(), "{} blocks after {}", after.len(), before.len());
  assert!(before[0][0].same(&after[0][0]), "the first block kept");
  stage.add_fresh(&half);
  stage.rest();
  assert_eq!(quads_of(&stage.blocks(LONG)), quads_of(&stage.blocks(FRESH)));
  stage.set_text(LONG, String::new());
  let (dl, _) = stage.frame();
  assert_eq!(runs(&dl).len(), stage.blocks(FRESH).len(), "only the fresh text draws");
}

// The record a text of `content` made fresh beside the long one, in the
// same frames, against the long one's: equal quads, block by block.
fn assert_record_is_fresh(stage: &mut Stage, content: &str, what: &str) {
  if stage.tree.try_node(FRESH).is_some() {
    stage.tree.delete_node(COLUMN, FRESH).expect("delete the fresh text");
  }
  stage.add_fresh(content);
  stage.rest();
  assert_eq!(quads_of(&stage.blocks(LONG)), quads_of(&stage.blocks(FRESH)), "{what}");
}

// A unit too wide for its line, re-split at graphemes, splits only its own
// pieces: the record equals a fresh text's with it and after it went, and
// once it went the layout holds no pieces of its own.
#[test]
fn a_split_unit_joins_nothing_beside_it() {
  let mut stage = long_stage(true);
  stage.rest();
  let wide = "w".repeat(WIDE_UNIT_CHARS);
  let with = format!("{} {wide} end", long_content());
  stage.set_text(LONG, with.clone());
  stage.frame();
  assert!(stage.text(LONG).layout_view(&stage.platform, LONG_WIDTH).own.is_some(), "the wide unit was split");
  assert_record_is_fresh(&mut stage, &with, "with the wide unit");
  let without = format!("{} a shorter end of the paragraph now", long_content());
  stage.set_text(LONG, without.clone());
  stage.frame();
  assert!(stage.text(LONG).layout_view(&stage.platform, LONG_WIDTH).own.is_none(), "the split pieces were dropped");
  assert_record_is_fresh(&mut stage, &without, "after the wide unit went");
}

// The atlas moves while an append's glyphs are made (new glyphs grow it):
// the kept blocks' placements are into the old texture, so every block is
// made in that call, and the record is the one a remake gives.
#[test]
fn an_atlas_move_during_an_append_remakes_every_block() {
  let mut stage = long_stage(true);
  stage.rest();
  let before = stage.blocks(LONG);
  let generation = stage.platform.text_atlas_generation();
  // Glyphs the atlas has not seen (`UNSEEN_GLYPHS`).
  let unseen: String =
    UNSEEN_GLYPHS.iter().flat_map(|r| r.clone()).filter_map(char::from_u32).flat_map(|c| [c, ' ']).collect();
  let content = format!("{} {unseen}", long_content());
  stage.set_text(LONG, content.clone());
  glyphs_placed();
  stage.frame();
  let placed = glyphs_placed();
  assert_ne!(stage.platform.text_atlas_generation(), generation, "the append grew the atlas");
  let after = stage.blocks(LONG);
  assert!(!before[0][0].same(&after[0][0]), "a kept block survived the move");
  let all: usize = after.iter().flatten().map(|r| r.quads().len()).sum();
  assert_eq!(placed as usize, all, "every glyph was placed again");
  assert_record_is_fresh(&mut stage, &content, "after the move");
}

// Seeded edits of a long text (appends, paragraphs, deletions, insertions
// in the middle and in the first paragraph): after each the record equals
// a fresh text's.
#[test]
fn records_after_edits_equal_fresh_ones() {
  let words = ["alpha", "beta", "gamma", "delta", "Mi", "fi", "AV", "To"];
  for seed in 0..RECORD_SEEDS {
    let mut rng = Lcg(seed);
    let mut stage = long_stage(true);
    stage.rest();
    let mut content = long_content();
    for step in 0..RECORD_STEPS {
      let what = match rng.next() % 6 {
        0..=2 => {
          for _ in 0..1 + rng.next() % 6 {
            content.push(' ');
            content.push_str(words[rng.next() % words.len()]);
          }
          "append words"
        }
        3 => {
          content.push_str("\nnew paragraph of words here");
          "append a paragraph"
        }
        4 => {
          let at = floor_char(&content, rng.next() % content.len());
          content.insert_str(at, " mid ");
          "insert in the middle"
        }
        _ => {
          let cut = (1 + rng.next() % 200).min(content.len() - 1);
          content.truncate(floor_char(&content, content.len() - cut));
          "delete the tail"
        }
      };
      stage.set_text(LONG, content.clone());
      stage.frame();
      assert_record_is_fresh(&mut stage, &content, &format!("seed {seed} step {step}: {what}"));
    }
  }
}

fn floor_char(s: &str, mut at: usize) -> usize {
  while !s.is_char_boundary(at) {
    at -= 1;
  }
  at
}

// The seeded edits' generator: a 64-bit LCG (Knuth's MMIX constants).
struct Lcg(u64);

impl Lcg {
  fn next(&mut self) -> usize {
    self.0 = self.0.wrapping_mul(LCG_MUL).wrapping_add(LCG_ADD);
    (self.0 >> LCG_SHIFT) as usize
  }
}

const LCG_MUL: u64 = 6_364_136_223_846_793_005;
const LCG_ADD: u64 = 1_442_695_040_888_963_407;
const LCG_SHIFT: u32 = 33;
// Seeds and edits per seed of the record check.
const RECORD_SEEDS: u64 = 12;
const RECORD_STEPS: usize = 6;
// A unit far wider than the long text's line.
const WIDE_UNIT_CHARS: usize = 120;
// Code points of glyphs no other test text draws, all in Noto Sans: Latin
// Extended-A and -B, Greek, Cyrillic and Latin Extended Additional. More
// cells than an atlas at rest has room for at its first growth or its
// second, so the append moves it whatever the warm-up left free.
const UNSEEN_GLYPHS: [std::ops::Range<u32>; 4] = [0x100..0x250, 0x391..0x3C9, 0x410..0x500, 0x1E00..0x1F00];

// The outline of the tests, and a wider one.
const OUTLINE_WIDTH: f32 = 2.0;
const WIDER_OUTLINE: f32 = 3.0;
const BLUE: crate::renderer::Color = crate::renderer::Color::new_srgba(0.0, 0.0, 1.0, 1.0);

fn edit_first(stage: &mut Stage, edit: impl FnOnce(&mut Text) -> Damage) {
  stage.tree.edit(FIRST, |el| match &mut el.kind {
    ElementKind::Text(text) => edit(text),
    _ => panic!("node {FIRST} is a text"),
  });
}

fn outline_first(stage: &mut Stage, color: crate::renderer::Color, width: f32) {
  edit_first(stage, |text| text.set_outline(Some(TextOutline { color, width })));
}

// The first text alone, at rest.
fn lone_stage() -> Stage {
  let mut stage = Stage::new();
  stage.tree.delete_node(HOLDER, SECOND).expect("delete");
  stage.rest();
  stage
}

// The glyph and layer ops of the frame: a layer's alpha and mode, a run's
// color and mode, a rect's mode.
fn coats(dl: &DisplayList) -> Vec<String> {
  flat(dl.ops())
    .into_iter()
    .filter_map(|op| match op {
      Op::SaveLayer { paint: Some(p), .. } => Some(format!("layer {} {:?}", p.color.alpha, p.blend_mode)),
      Op::DrawGlyphs { color: [r, _, b, a], blend, .. } => Some(format!("glyphs r{r} b{b} a{a} {blend:?}")),
      Op::DrawRect { paint: p, .. } => Some(format!("line a{} {:?}", p.color.alpha, p.blend_mode)),
      Op::DrawRoundedRect { paint: p, .. } => Some(format!("grown line a{} {:?}", p.color.alpha, p.blend_mode)),
      _ => None,
    })
    .collect()
}

// An outline's color and the blend mode are read at the draw, its width
// makes the silhouettes: the letters are kept through all of them.
#[test]
fn an_outline_change_keeps_the_letters() {
  let mut stage = lone_stage();
  let letters = runs(&stage.rest()).remove(0);
  glyphs_placed();
  outline_first(&mut stage, BLUE, OUTLINE_WIDTH);
  let outlined = runs(&stage.frame().0);
  assert_eq!((outlined.len(), glyphs_placed()), (2, 5), "five silhouettes under the kept letters");
  assert!(Arc::ptr_eq(&outlined[1], &letters), "the letters were remade");
  assert!(!stage.settle_warm(), "an outline's style is not warmed");

  // At the renderer's own cost: no cell looked up, every quad kept.
  let faded = crate::renderer::Color { alpha: 0.5, ..BLUE };
  outline_first(&mut stage, faded, OUTLINE_WIDTH);
  edit_first(&mut stage, |text| text.paint.set_blend_mode(Some(crate::renderer::BlendMode::Multiply)));
  let recolored = runs(&stage.frame().0);
  assert!(same_runs(&recolored, &outlined), "a new outline color or blend mode remade quads");
  assert_eq!(glyphs_placed(), 0);

  outline_first(&mut stage, BLUE, WIDER_OUTLINE);
  let wider = runs(&stage.frame().0);
  assert!(Arc::ptr_eq(&wider[1], &letters), "a new width remade the letters");
  assert!(!Arc::ptr_eq(&wider[0], &outlined[0]), "a new width kept the silhouettes");
  // One device px and more per side is a wider cell.
  let grown = 2.0 * (WIDER_OUTLINE - OUTLINE_WIDTH) * HIDPI;
  assert!(wider[0][0].dst[2] >= outlined[0][0].dst[2] + grown - 1.0, "{:?}", wider[0][0]);

  edit_first(&mut stage, |text| text.set_outline(None));
  let plain = runs(&stage.frame().0);
  assert!(plain.len() == 1 && Arc::ptr_eq(&plain[0], &letters), "the outline went, the letters stayed");
}

// The draws of each row of the plan's table, bottom up.
#[test]
fn the_letters_alpha_and_the_outlines_choose_the_draws() {
  let red = |alpha: f32| crate::renderer::Color::new_srgba(1.0, 0.0, 0.0, alpha);
  let drawn = |letters: f32, outline: f32| {
    let mut stage = lone_stage();
    edit_first(&mut stage, |text| text.paint.set_color(Some(red(letters))));
    outline_first(&mut stage, crate::renderer::Color { alpha: outline, ..BLUE }, OUTLINE_WIDTH);
    let (dl, _) = stage.frame();
    coats(&dl)
  };
  let (line, cut) = ("glyphs r0 b1 a1 SourceOver", "glyphs r1 b0 a1 DestinationOut");
  assert_eq!(drawn(1.0, 1.0), [line, "glyphs r1 b0 a1 SourceOver"]);
  assert_eq!(drawn(1.0, 0.5), ["layer 0.5 SourceOver", line, "glyphs r1 b0 a1 SourceOver"]);
  assert_eq!(drawn(0.0, 0.5), ["layer 0.5 SourceOver", line, cut]);
  assert_eq!(drawn(0.25, 0.5), ["layer 1 SourceOver", "glyphs r1 b0 a0.25 SourceOver", "layer 0.5 Plus", line, cut]);
}

// The paragraph's blend mode is one layer around every draw, spans of
// another color and underlines too, and no draw inside blends on its own.
#[test]
fn a_blended_text_is_one_layer() {
  let mut stage = lone_stage();
  edit_first(&mut stage, |text| {
    let span = |word: &str, paint: Option<PaintState>| TextRun {
      text: word.to_string(),
      overrides: RunOverrides { paint, underline: Some(true), ..RunOverrides::default() },
      ..TextRun::default()
    };
    let mut blue = PaintState::default();
    blue.set_color(Some(BLUE));
    text.runs = vec![span("Hel", None), span("lo", Some(blue))];
    text.paint.set_color(Some(crate::renderer::Color::new_srgba(1.0, 0.0, 0.0, 1.0)));
    text.paint.set_blend_mode(Some(crate::renderer::BlendMode::Multiply));
    Damage::Layout
  });
  let (dl, _) = stage.frame();
  assert_eq!(
    coats(&dl),
    [
      "layer 1 Multiply",
      "glyphs r1 b0 a1 SourceOver",
      "glyphs r0 b1 a1 SourceOver",
      "line a1 SourceOver",
      "line a1 SourceOver"
    ]
  );
  // With an outline, under both spans and both lines, in the same layer.
  outline_first(&mut stage, BLUE, OUTLINE_WIDTH);
  let (dl, _) = stage.frame();
  let coats = coats(&dl);
  assert_eq!(
    coats[..4],
    ["layer 1 Multiply", "glyphs r0 b1 a1 SourceOver", "grown line a1 SourceOver", "grown line a1 SourceOver"]
  );
  assert_eq!(coats.len(), 8, "{coats:?}");
}

// An outline wide enough that a silhouette at its own size is over what an
// atlas can hold.
const HUGE_OUTLINE: f32 = 3000.0;
// What a cell's box takes past its shape, rounded out to whole texels.
const CELL_ROUNDING: f32 = 2.0;

// A silhouette counts with its outline against the largest cell: past it
// the cell is made smaller and its quad stretched, the letters' cells keep
// their size.
#[test]
fn a_huge_silhouette_stretches_a_capped_cell() {
  let mut stage = lone_stage();
  let letters = runs(&stage.rest()).remove(0);
  outline_first(&mut stage, BLUE, HUGE_OUTLINE);
  let outlined = runs(&stage.frame().0);
  assert_eq!(outlined.len(), 2, "the silhouettes have cells");
  let silhouette = outlined[0][0];
  assert!(silhouette.src[2] <= text::glyphs::MAX_MASK_PPEM + CELL_ROUNDING, "{silhouette:?}");
  assert!(silhouette.dst[2] >= 2.0 * HUGE_OUTLINE * HIDPI, "{silhouette:?}");
  // Its cell moved the atlas, so the letters' cells sit elsewhere in it;
  // the letters themselves stay as large and where they were.
  let places = |quads: &Arc<[GlyphQuad]>| quads.iter().map(|q| (q.dst, [q.src[2], q.src[3]])).collect::<Vec<_>>();
  assert_eq!(places(&outlined[1]), places(&letters));
}

// What the stats call a blend: the layer a text blends through, and the
// letters cut out of their outline.
#[test]
fn a_texts_blends_are_counted() {
  let blends = |change: fn(&mut Text) -> Damage| {
    let mut stage = lone_stage();
    edit_first(&mut stage, change);
    counters::take();
    stage.frame();
    counters::take().blends
  };
  assert_eq!(blends(|_| Damage::Paint), 0);
  assert_eq!(blends(|t| t.paint.set_blend_mode(Some(crate::renderer::BlendMode::Multiply))), 1);
  assert_eq!(
    blends(|t| {
      t.paint.set_color(Some(crate::renderer::Color::new_srgba(0.0, 0.0, 0.0, 0.0)));
      t.set_outline(Some(TextOutline { color: BLUE, width: OUTLINE_WIDTH }))
    }),
    1
  );
}
