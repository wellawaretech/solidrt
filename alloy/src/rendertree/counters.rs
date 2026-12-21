use std::cell::Cell;

// Layout-activity counters for perf diagnosis (the "one layer below the phase
// timings" instrumentation): how much measuring/shaping a rebuild did and how
// much of the tree was dirtied leading into it. Thread-locals because the
// increment sites (Text::measure, the word cache, invalidate_cache) have no
// tree reference in scope, and everything that touches them runs on the one
// UI thread.
//
// Always on BY DESIGN, in production builds too (decided 2026-07-17): a
// counter is a branchless thread-local integer bump on paths that each do
// orders of magnitude more work, and these numbers are exactly what a
// production bug report needs. The line to hold: bump-an-integer diagnostics
// stay ungated; anything heavier (formatting, allocating, per-event dumps)
// must be gated or must not ship.

thread_local! {
  static MEASURE_CALLS: Cell<u32> = const { Cell::new(0) };
  static WORD_SHAPES: Cell<u32> = const { Cell::new(0) };
  static WORD_HITS: Cell<u32> = const { Cell::new(0) };
  static DIRTIED: Cell<u32> = const { Cell::new(0) };
  static CACHE_GETS: Cell<u32> = const { Cell::new(0) };
  static CACHE_HITS: Cell<u32> = const { Cell::new(0) };
  static DRAWS: Cell<u32> = const { Cell::new(0) };
  static TEXT_RASTERS: Cell<u32> = const { Cell::new(0) };
  static LINES_BROKEN: Cell<u32> = const { Cell::new(0) };
  static GLYPHS_PLACED: Cell<u32> = const { Cell::new(0) };
  static CLIPS: Cell<u32> = const { Cell::new(0) };
  static ROUNDED_CLIPS: Cell<u32> = const { Cell::new(0) };
  static SAVE_LAYERS: Cell<u32> = const { Cell::new(0) };
  static BLENDS: Cell<u32> = const { Cell::new(0) };
  static GRADIENTS: Cell<u32> = const { Cell::new(0) };
}

/// Counter values accumulated since the previous `take`.
#[derive(Clone, Copy, Default)]
pub struct LayoutCounters {
  /// Text measure invocations (mostly cache hits; cheap).
  pub measure_calls: u32,
  /// Words actually shaped (word cache misses; the expensive signal).
  pub word_shapes: u32,
  /// Words answered from the shared word cache (see rendertree/text/words.rs).
  pub word_hits: u32,
  /// Lines the text line breaker closed (text/layout.rs): what breaking
  /// cost. An append to a long text breaks its last paragraph again, not
  /// every line; a new width or a full prepare breaks every line.
  pub lines_broken: u32,
  /// Taffy layout caches cleared by property writes (invalidate_cache walks;
  /// how much of the tree a write burst dirtied).
  pub dirtied: u32,
  /// Taffy per-node cache lookups (one per compute_child_layout entry).
  pub cache_gets: u32,
  /// Lookups answered from the cache. A hit on a container skips its whole
  /// subtree, so gets minus hits bounds how much of the tree was re-solved.
  pub cache_hits: u32,
  /// Display-list ops the paint walk recorded (the frame's cost on the
  /// raster thread and the GPU scales with these on a slow CPU or a tiled
  /// GPU, okf/plans/display-list-op-cost.md): draw ops of every kind
  /// (rects, paths, textures, glyph runs, replayed recordings); clip ops,
  /// of which `rounded_clips` are the rounded (and oval) ones, the kind
  /// that costs a third of a tiled GPU's frame on a resizing box; and
  /// save layers (opacity and filter groups, backdrop filters). Ops inside
  /// a reused repaint-boundary recording are not re-recorded and so not
  /// counted; its replay is one draw. `text_rasters` counts the texts whose
  /// glyph record the walk remade (a shaping change, a new raster scale at
  /// rest, an atlas move, a text rendering change); a text whose record is
  /// current re-records its runs and is not counted, nor is a solid color
  /// change, which recolors the kept runs (a gradient change remakes them
  /// and is counted).
  pub draws: u32,
  pub text_rasters: u32,
  /// Glyphs whose quads the paint walk made (Text::record_glyphs): a text
  /// whose record is current makes none, an append makes those of the
  /// blocks of lines it changed, a remade record those of every line.
  pub glyphs_placed: u32,
  pub clips: u32,
  pub rounded_clips: u32,
  pub save_layers: u32,
  /// Paints built for those draws with a blend mode other than source-over
  /// (a tiny destination-out draw leaves a tiled GPU's fast blend path) and
  /// with a gradient color source (shaded per pixel per frame).
  pub blends: u32,
  pub gradients: u32,
}

pub fn note_measure_call() {
  MEASURE_CALLS.with(|c| c.set(c.get() + 1));
}

pub fn note_word_shape() {
  WORD_SHAPES.with(|c| c.set(c.get() + 1));
}

pub fn note_word_hit() {
  WORD_HITS.with(|c| c.set(c.get() + 1));
}

pub fn note_dirtied() {
  DIRTIED.with(|c| c.set(c.get() + 1));
}

pub fn note_cache_get(hit: bool) {
  CACHE_GETS.with(|c| c.set(c.get() + 1));
  if hit {
    CACHE_HITS.with(|c| c.set(c.get() + 1));
  }
}

/// One display-list draw op recorded by the paint walk.
pub fn note_draw() {
  DRAWS.with(|c| c.set(c.get() + 1));
}

/// One text whose glyph record the paint walk remade (Text::record_glyphs);
/// each of its runs is a draw.
pub fn note_text_raster_made() {
  TEXT_RASTERS.with(|c| c.set(c.get() + 1));
}

/// One line closed by the text line breaker.
pub fn note_line_broken() {
  LINES_BROKEN.with(|c| c.set(c.get() + 1));
}

/// `count` glyphs whose quads a text's record made.
pub fn note_glyphs_placed(count: u32) {
  GLYPHS_PLACED.with(|c| c.set(c.get() + count));
}

/// One clip op; `rounded` for a rounded-rect or oval clip.
pub fn note_clip(rounded: bool) {
  CLIPS.with(|c| c.set(c.get() + 1));
  if rounded {
    ROUNDED_CLIPS.with(|c| c.set(c.get() + 1));
  }
}

/// One save layer.
pub fn note_save_layer() {
  SAVE_LAYERS.with(|c| c.set(c.get() + 1));
}

/// A paint built for a draw: whether it carries a gradient color source
/// and whether its blend mode is other than source-over.
pub fn note_paint(gradient: bool, blend: bool) {
  if gradient {
    GRADIENTS.with(|c| c.set(c.get() + 1));
  }
  if blend {
    BLENDS.with(|c| c.set(c.get() + 1));
  }
}

/// Read and zero all counters. Called once per rebuilt frame by the draw
/// loop, so the values cover exactly one rebuild plus the writes since the
/// previous one.
pub fn take() -> LayoutCounters {
  LayoutCounters {
    measure_calls: MEASURE_CALLS.with(|c| c.replace(0)),
    word_shapes: WORD_SHAPES.with(|c| c.replace(0)),
    word_hits: WORD_HITS.with(|c| c.replace(0)),
    lines_broken: LINES_BROKEN.with(|c| c.replace(0)),
    dirtied: DIRTIED.with(|c| c.replace(0)),
    cache_gets: CACHE_GETS.with(|c| c.replace(0)),
    cache_hits: CACHE_HITS.with(|c| c.replace(0)),
    draws: DRAWS.with(|c| c.replace(0)),
    text_rasters: TEXT_RASTERS.with(|c| c.replace(0)),
    glyphs_placed: GLYPHS_PLACED.with(|c| c.replace(0)),
    clips: CLIPS.with(|c| c.replace(0)),
    rounded_clips: ROUNDED_CLIPS.with(|c| c.replace(0)),
    save_layers: SAVE_LAYERS.with(|c| c.replace(0)),
    blends: BLENDS.with(|c| c.replace(0)),
    gradients: GRADIENTS.with(|c| c.replace(0)),
  }
}
