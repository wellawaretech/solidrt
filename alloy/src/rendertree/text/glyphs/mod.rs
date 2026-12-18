// The glyph engine: the owned half of text behind the shape/draw seam
// (okf/plans/text-own-rasterizer.md). This module shapes a word to glyph
// ids and kerned positions (harfrust, the HarfBuzz team's Rust port) and
// turns glyphs into atlas cells (skrifa outlines, hinted by its autohinter
// at low DPI, zeno coverage masks, msdfgen distance fields) that live in a
// texture a consumer samples itself: the text layer every `<text>` draws
// through (stage 2), the 2d sprite layer's world-space text, a terminal
// grid later. The files:
//
// - fonts.rs: the registered `FontPayload`s as faces (one harfrust font and
//   the bytes skrifa reads, per payload, with the underline metrics), the
//   one reader of the font bytes, resolved by alias or family name and by
//   weight, style and stretch (several files may share one alias), with
//   a variable font's weight axis instanced per requested weight.
// - shape.rs: a word in a run style to `ShapedGlyphs` - glyph ids, pen
//   positions, cluster map, run metrics - with the fallback policy (a
//   cluster the face lacks re-shaped on the next registered face that
//   covers it) and caret stops read off the cluster map in O(n).
// - cells.rs: a glyph to a `Cell` of pixels of a `CellKind`: a coverage
//   mask at an exact pixel size and subpixel phase (what the text layer and
//   a terminal want, one byte a texel), or a multi-channel distance field
//   at a fixed size per em (what a zoomed consumer wants, rgba8).
//   Generated on the UI thread at build, or ahead of use on the worker
//   thread (worker.rs), each thread's rasterizer caching the hinters it
//   has built from the face's glyph styles.
// - outline.rs: the outline skrifa draws a glyph into, as zeno path
//   commands, with the synthetic slant and the outline embolden (bold,
//   darkening) applied before a cell is made.
// - msdf.rs: the distance-field kind, a glyph outline through the vendored
//   msdfgen (ffi.rs binds the C shim build.rs compiles with its core).
// - atlas.rs: cells packed into one growing texture (etagere's shelf
//   allocator, the one behind WebRender's texture cache), keyed by the
//   owner, with frame stamps for eviction, every cell's pixels (what a
//   growth repacks from and a flush uploads; no copy of the texture); R8 for a mask atlas the
//   glyph pass reads, rgba8 for a distance field or a mask atlas sampled
//   as a plain texture.
// - text_atlas.rs: the one mask atlas every `<text>` draws from: cells
//   keyed on face, size, weight, style, phase and glyph, every cell a
//   frame draws made in that frame, and a warm-up on the worker ahead of
//   it.
// - font_handle.rs: a font an app draws glyphs from itself (`flux:font`):
//   one face, its explicit fallback chain and one atlas of cells keyed on
//   (face, glyph), made with the text atlas's recipe.
//
// Engine-independent by the rendertree rule: nothing here names a
// scripting engine, and the only renderer it touches is `crate::Context`'s
// texture registry and glyph pass. `RunStyle` carries the weight and style
// enums of text/runs.rs, which are plain data here (`fonts::weight_value`).

mod atlas;
mod cells;
mod ffi;
mod font_handle;
mod fonts;
mod msdf;
mod outline;
mod shape;
mod text_atlas;
mod worker;

pub use atlas::{AtlasPacker, CellKey as AtlasKey, CellPlacement, Dirty, GlyphAtlas, InsertOutcome};
pub use cells::{Cell, CellKind, CellRequest, Hint, Rasterizer, MSDF_BYTES_PER_TEXEL};
pub use font_handle::{CellState, FaceRequest, Failure, FallbackChain, FontHandle, GlyphKey};
pub use fonts::{family_names, weight_value, Face, FaceId, FaceQuery, FontBytes, FontSet};
#[cfg(test)]
pub(crate) use fonts::{stretch_rank, weight_rank, Side};
pub use shape::{Fallback, PlacedGlyph, ShapeStyle, ShapedGlyphs};
pub use text_atlas::{
  split_phase, CellKey, StyleKey, TextAtlas, TextRendering, WarmRequest, MAX_MASK_PPEM, PHASES, WARM_CHUNK,
};
// The text atlas's cell recipe, for the tests that pin a handle's cells to
// a `<text>`'s.
#[cfg(test)]
pub(crate) use text_atlas::request as text_cell_request;
pub use worker::{CellJob, CellWorker, CellsDone, JobPriority};
