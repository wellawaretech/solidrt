//! Anvil, the 2D renderer behind alloy's renderer seam
//! (okf/done/own-renderer.md). Alloy describes a frame in this crate's
//! vocabulary (`vocab`, the glyph vocabulary of `glyphs` and the gradients
//! of `gradient`) through the
//! recording types, and draws it through the renderer, which implements the
//! contract (`contract`). Which renderer is a compile-time choice, and a
//! build holds exactly one; Impeller and its crate are gone. Alloy's
//! `src/renderer/` re-exports this crate and is the one place in alloy that
//! names it, so nothing else in alloy changes with the renderer.
//!
//! A builder records anvil's own executable ops (`ops`, recorded by
//! `record`, beside the op log `oplog`); a draw walks them into instances
//! (`walk`, pure) and draws those as instanced quads through its programs
//! (`exec`): plain rect fills through a fill program with no discard and no
//! derivatives, every other shape through the shape program, glyph runs
//! through a glyph program of their own; the fill and the shape program
//! each have a gradient variant. A path draws as a mesh lyon tessellated
//! (`mesh`, cached on the path) through the mesh program, which has a
//! gradient and a textured variant: eight programs in all. A paint shader (an app's fragment
//! program, linked by `Renderer::create_paint_shader` behind anvil's own
//! vertex stage) draws as one quad through its own program, a batch of its
//! own per draw. Stage 1 draws the state ops, rect
//! and oval fills and strokes, lines, texture quads and the axis-aligned
//! intersect clip. Stage 2, step 1 adds rounded rects (per-corner radii,
//! fill, stroke and stroke-and-fill), an axis-aligned rounded clip, and
//! rects, rounded rects and ovals filled with an image color source (the
//! rounded `<texture>`). A glyph run draws straight from the text atlas:
//! one instance per glyph, the atlas's red channel as coverage under the
//! run's coverage policy, a gradient run from a ramp, so a screen of text
//! is a few batches over one texture: the glyph runs, and the shapes
//! between them in batches of their own. Stage 4, step 1 draws a paint's
//! linear or radial gradient on rects, rounded rects, ovals and lines
//! through the same ramp as text (`gradient`); since stage 5 a gradient is
//! evaluated in its quad's local space from rows on its instance, its ramp
//! a row of one ramp atlas, so gradient quads batch together. Stage 5 also
//! draws every quad under a perspective map. Stage 4, step 2 draws every path: a
//! fill under its rule, a stroke with the paint's width, cap, join and
//! miter limit, from a mesh tessellated once per style and scale bucket
//! and batched like the quads. Stage 5, step 2 draws every clip (rect,
//! rounded rect and oval, intersect and difference, under any transform,
//! nested), those the device box and the per-instance rounded clip cannot
//! take through the stencil. Stage 6, step 2 draws a group's opacity (a
//! `save_layer` paint's alpha, a nested list below opacity 1) as a layer
//! drawn offscreen and composited, or folded into its content's colors where
//! that is exact. Stage 6, step 3 draws every blend mode; step 4 a layer's
//! gaussian blur (a `save_layer` paint's image filter), a color matrix (a
//! layer's or a draw's color filter) and a backdrop layer, which starts
//! from the target's pixels under its bounds; step 5 a paint's mask filter,
//! the blurred coverage a shadow draws with: analytically on a rect or
//! rounded rect fill through a shadow program of its own, through the layer
//! blur on any other shape. What does not draw yet warns once per process,
//! naming itself and what happens instead.
//!
//! With the `oplog` feature (alloy enables it for its tests only), and in
//! this crate's own tests, the recording types also keep a plain-data log
//! of what they recorded (`oplog`), which a list returns through
//! `DisplayList::ops`, so a test reads back what the paint walk drew. A
//! shipped build has no log.
//!
//! The concrete types are re-exported here under the contract's names; the
//! traits are in scope through the prelude:
//!
//! ```ignore
//! use anvil::prelude::*;
//! use anvil::{DisplayListBuilder, Paint, Rect};
//! ```

pub mod contract;
mod glyphs;
mod gradient;
#[cfg(any(test, feature = "oplog"))]
pub mod oplog;
mod renderer;
mod vocab;

pub use contract::Target;
pub use glyphs::{CoverageMode, CoveragePolicy, GlyphQuad, GlyphRun};
pub use gradient::{affine, Affine, GradientKind, RampGradient, RAMP_WIDTH};
pub use renderer::{
  blend::keeps_destination, check_paint_source, ColorFilter, ColorSource, DisplayList, DisplayListBuilder, ImageFilter,
  MaskFilter, Paint, PaintShader, Path, PathBuilder, PendingPaintShader, Renderer, ShaderInput, Texture,
};
pub use vocab::*;

// A texture handle with no renderer behind it, for tests that record
// without GL.
#[cfg(any(test, feature = "oplog"))]
pub use renderer::test_texture;
// A paint shader handle with no program behind it, for the same tests.
#[cfg(any(test, feature = "oplog"))]
pub use renderer::test_paint_shader;
// The pure walk and the ramp table it assigns rows from, for tests that
// read which instances and batches a list draws.
#[cfg(feature = "oplog")]
pub use renderer::{ramps, walk};

/// The contract traits, anonymously: glob-import this to call the
/// methods on the concrete types without naming the traits beside them.
pub mod prelude {
  pub use super::contract::{
    ColorFilter as _, ColorSource as _, DisplayList as _, DisplayListBuilder as _, ImageFilter as _, MaskFilter as _,
    Paint as _, PaintShader as _, Path as _, PathBuilder as _, Pen as _, Renderer as _, Texture as _,
  };
}

// The selected implementation satisfies the whole contract: a renderer
// that falls short fails here, not at its first caller.
#[allow(dead_code)]
fn selected_renderer_implements_the_contract() {
  fn renderer<T: contract::Renderer>() {}
  fn texture<T: contract::Texture>() {}
  fn display_list<T: contract::DisplayList>() {}
  fn builder<T: contract::DisplayListBuilder>() {}
  fn paint<T: contract::Paint>() {}
  fn color_source<T: contract::ColorSource>() {}
  fn color_filter<T: contract::ColorFilter>() {}
  fn image_filter<T: contract::ImageFilter>() {}
  fn mask_filter<T: contract::MaskFilter>() {}
  fn path<T: contract::Path>() {}
  fn pen<T: contract::Pen>() {}
  fn path_builder<T: contract::PathBuilder>() {}
  fn paint_shader<T: contract::PaintShader>() {}
  renderer::<Renderer>();
  texture::<Texture>();
  display_list::<DisplayList>();
  builder::<DisplayListBuilder>();
  paint::<Paint>();
  color_source::<ColorSource>();
  color_filter::<ColorFilter>();
  image_filter::<ImageFilter>();
  mask_filter::<MaskFilter>();
  path::<Path>();
  pen::<PathBuilder>();
  path_builder::<PathBuilder>();
  paint_shader::<PaintShader>();
}

#[cfg(test)]
mod tests;
