//! The contract a renderer implements: one trait per renderer type, written
//! against the crate's concrete types (`super::Texture`,
//! `super::DisplayList`, ...), so a second implementation swaps those
//! re-exports and the compiler lists what it is missing.
//!
//! Recording and drawing are separate halves. Recording (a
//! `DisplayListBuilder` and what it takes) runs on any thread and touches no
//! GL: the rendertree records on the UI thread, the raster thread records
//! the small wrappers it needs. Drawing (`Renderer`) runs only on the
//! raster thread, with the process's GL context current.
//!
//! Coordinates are logical pixels, origin top-left, y down; the caller
//! scales to device pixels in the list itself. A framebuffer is drawn as GL
//! stores it, bottom-up, so a list meant for a texture that is later sampled
//! upright is pre-flipped by the caller (`raster::offscreen::flip_for_fbo`).
//! Anti-aliasing is the caller's: it draws into multisampled storage and
//! resolves; the renderer rasterizes without coverage AA.

use super::vocab::{
  BlendMode, ClipOperation, Color, ColorMatrix, DrawStyle, FillType, ISize, Matrix, Point, Rect, RoundingRadii,
  ShaderParam, StrokeCap, StrokeJoin, TextureSampling, TileMode, UniformInfo,
};
use crate::{CoveragePolicy, GlyphRun, RampGradient};
use std::os::raw::c_void;
use std::sync::Arc;

/// Where a draw lands: a framebuffer by GL name (None is the window's
/// default framebuffer, FBO 0) and its size in pixels. Every target is
/// RGBA8.
#[derive(Clone, Copy, Debug)]
pub struct Target {
  pub framebuffer: Option<glow::NativeFramebuffer>,
  pub size: ISize,
}

/// What one `Renderer::draw` issued: the quads it wrote to the GPU, the
/// draw calls it made (a batch each) and the path meshes it drew.
/// Cumulative counters on the raster thread sum them, so `/stats` reports
/// instances and draw calls per frame: the number behind "a screen draws in
/// a few batches".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawReport {
  pub instances: u32,
  pub draw_calls: u32,
  /// The path meshes drawn: one per path op (a fill or a stroke) that the
  /// clip kept.
  pub meshes: u32,
  /// The meshes this draw tessellated: the mesh cache's misses. Zero when
  /// every path was redrawn from its cache.
  pub tessellated: u32,
  /// The stencil clip draws: a clip's raise and a difference clip's lower
  /// into the stencil, and the reset of a restore out of one. Each is a
  /// draw call too, counted in `draw_calls`.
  pub clips: u32,
  /// The layers drawn offscreen (a group's opacity) and composited; a
  /// layer whose alpha folded into its content is not one. Each composite
  /// is a draw call too, counted in `draw_calls`.
  pub layers: u32,
  /// Of `layers`, those drawn ahead of the frame they composite into, so
  /// that frame's pass does not break for them: every layer but a backdrop
  /// layer, which reads the pixels drawn beneath it so far.
  pub layers_ahead: u32,
  /// The blur render passes the drawn layers ran, not counted in
  /// `draw_calls`: render passes, not draws. A blurred layer in storage of
  /// its own runs one per halving of a large blur's content and one per
  /// horizontal and vertical gaussian pass; a group of backdrop panes runs
  /// each such stage once for all its panes, plus the pass of the atlas
  /// their captures are copied into when a pane has content of its own (or
  /// no blur stage follows).
  pub blur_passes: u32,
  /// The render passes the layers took: each atlas (the plain layers drawn
  /// ahead at one nesting level, sharing one storage), each layer in
  /// storage of its own (a blurred one, or every one with the atlas off)
  /// and each inline layer (a backdrop). On a tiler a pass costs a fixed
  /// amount beyond its pixels, so a scene of layers is read by this. Twelve
  /// fading cards read 12 layers, 12 ahead and 1 pass.
  pub layer_passes: u32,
  /// The resolves of the frame a draw's backdrop layers took, one per
  /// group of panes captured together: a main-pass break each.
  pub captures: u32,
}

/// The drawing half, owned by the raster thread beside the GL context.
pub trait Renderer: Sized {
  /// Create the renderer over the GL context current on the calling
  /// thread, resolving entry points through `proc_address`.
  ///
  /// # Safety
  /// The calling thread must have the GL context current for the
  /// renderer's whole life, and `proc_address` must resolve that context's
  /// entry points.
  unsafe fn new(proc_address: &mut dyn FnMut(&str) -> *mut c_void) -> Result<Self, String>;

  /// Adopt a live 2D GL texture of `size`, any format, as a `Texture` the
  /// lists can draw. The renderer owns the GL name from here on and deletes
  /// it when the last handle drops; the caller never deletes it.
  fn adopt_texture(&self, texture: glow::NativeTexture, size: ISize) -> super::Texture;

  /// Compile and link the fragment program `fragment_src` behind the
  /// renderer's own vertex stage into a `PaintShader` the lists can draw
  /// (`DisplayListBuilder::draw_shader`, which states the fragment
  /// contract). The source is fragment-only GLSL ES with no `#version` line:
  /// the renderer supplies the header. The error is the GL log, prefixed
  /// with the stage that failed; a source with a `#version` line is refused
  /// before it compiles.
  fn create_paint_shader(&self, fragment_src: &str) -> Result<super::PaintShader, String>;

  /// The issuing half of `create_paint_shader`: the source check
  /// (`check_paint_source`), then the compiles and the link, with nothing
  /// read back, so a caller that polls (`paint_shader_ready`) never waits
  /// on the driver.
  fn begin_paint_shader(&self, fragment_src: &str) -> Result<super::PendingPaintShader, String>;

  /// Whether a pending paint shader's link is done, without waiting. Only
  /// where the context lists GL_KHR_parallel_shader_compile; elsewhere
  /// `finish_paint_shader` blocks until it is.
  fn paint_shader_ready(&self, pending: &super::PendingPaintShader) -> bool;

  /// The reading half of `create_paint_shader`: the stages' and the link's
  /// statuses and the reflection, with `create_paint_shader`'s errors.
  /// Blocks until the link is done.
  fn finish_paint_shader(&self, pending: super::PendingPaintShader) -> Result<super::PaintShader, String>;

  /// Draw a display list into `target`, replacing its contents: the target
  /// is cleared first. The renderer may leave any GL state changed; the
  /// caller rebinds what it relies on afterwards. Returns what the draw
  /// issued; a draw that issued nothing (an empty list) reports zeros and
  /// still clears the target.
  fn draw(&mut self, target: Target, dl: &super::DisplayList) -> Result<DrawReport, String>;
}

/// A texture the renderer can draw: a refcounted handle, shared across
/// threads, whose last drop releases the storage.
pub trait Texture: Clone + Send + Sync {
  /// The GL name behind the handle, for alloy's own passes to sample or
  /// render into.
  fn gl_name(&self) -> glow::NativeTexture;
}

/// A linked paint shader: a refcounted handle, shared across threads, whose
/// last drop releases the program.
pub trait PaintShader: Clone + Send + Sync {
  /// Every active uniform of the program, as reflected at link time, for
  /// the caller to validate params and inputs against before it records
  /// them. The renderer's own uniforms (`uSize`, and `iResolution` when the
  /// source reads it) are among them.
  fn uniforms(&self) -> &[UniformInfo];
}

/// A finished recording: immutable, refcounted, shared across threads.
/// Drawn by `Renderer::draw` or nested into another list by
/// `DisplayListBuilder::draw_display_list`, which keeps it by reference, so
/// a retained list (a repaint boundary's) is recorded once and replayed
/// from every frame that nests it.
pub trait DisplayList: Clone + Send + Sync {
  /// The ops the list recorded, in order with their arguments, a nested
  /// list as one op that holds its own. With the op log only (the `oplog`
  /// feature, or this crate's tests): alloy's tests read what the paint
  /// walk drew through it, so a second renderer must supply it too.
  #[cfg(any(test, feature = "oplog"))]
  fn ops(&self) -> &[super::oplog::Op];
}

/// Records a display list. Every call appends one op; the state ops
/// (save, clip, transform) scope the draws after them until the matching
/// restore. Returns `&mut Self` so calls chain.
pub trait DisplayListBuilder: Sized {
  /// A builder, optionally with a cull rect: ops entirely outside it may
  /// be dropped at record time.
  fn new(cull: Option<&Rect>) -> Self;
  /// The recording; None when nothing could be recorded.
  fn build(self) -> Option<super::DisplayList>;

  /// Push the transform and clip state; `restore` pops it.
  fn save(&mut self) -> &mut Self;
  /// Push state and open a layer over `bounds`: the draws until the
  /// matching restore render offscreen and composite as one with `paint`
  /// (its alpha as group opacity, its filters over the group, its blend
  /// mode against what is beneath the group). A mode that clears the
  /// destination under a transparent source clears within the content's box.
  fn save_layer(&mut self, bounds: &Rect, paint: Option<&super::Paint>) -> &mut Self;
  /// `save_layer` that is a layer also when `paint` changes nothing (alpha
  /// 1, source-over, no filter), where `save_layer` is a plain save: for
  /// draws that blend with each other by a mode of their own and must not
  /// reach what is beneath the group (CSS `isolation: isolate`).
  fn save_isolated_layer(&mut self, bounds: &Rect, paint: &super::Paint) -> &mut Self;
  /// `save_layer` whose layer starts from the pixels already beneath
  /// `bounds` (within the clip in effect), run through `filter` when one
  /// is given; the restore paints them back with `paint`. A backdrop
  /// filter is this with the restore immediately after.
  fn save_backdrop_layer(
    &mut self,
    bounds: &Rect,
    paint: Option<&super::Paint>,
    filter: Option<&super::ImageFilter>,
  ) -> &mut Self;
  fn restore(&mut self) -> &mut Self;

  fn translate(&mut self, x: f32, y: f32) -> &mut Self;
  fn scale(&mut self, x: f32, y: f32) -> &mut Self;
  /// Compose `matrix` onto the current transform (applied before it).
  fn transform(&mut self, matrix: &Matrix) -> &mut Self;

  fn clip_rect(&mut self, rect: &Rect, op: ClipOperation) -> &mut Self;
  fn clip_oval(&mut self, bounds: &Rect, op: ClipOperation) -> &mut Self;
  fn clip_rounded_rect(&mut self, rect: &Rect, radii: &RoundingRadii, op: ClipOperation) -> &mut Self;

  /// A segment, always stroked with the paint's stroke whatever its draw
  /// style.
  fn draw_line(&mut self, from: Point, to: Point, paint: &super::Paint) -> &mut Self;
  fn draw_rect(&mut self, rect: &Rect, paint: &super::Paint) -> &mut Self;
  fn draw_oval(&mut self, bounds: &Rect, paint: &super::Paint) -> &mut Self;
  fn draw_rounded_rect(&mut self, rect: &Rect, radii: &RoundingRadii, paint: &super::Paint) -> &mut Self;
  fn draw_path(&mut self, path: &super::Path, paint: &super::Paint) -> &mut Self;
  /// The `src` texels of `texture` mapped onto `dst`. With a paint, its
  /// color modulates the texels (white keeps them), its alpha fades them
  /// and its filters and blend apply; without, a plain source-over copy.
  fn draw_texture_rect(
    &mut self,
    texture: &super::Texture,
    src: &Rect,
    dst: &Rect,
    sampling: TextureSampling,
    paint: Option<&super::Paint>,
  ) -> &mut Self;
  /// A run of glyph quads from a mask atlas: each quad's `dst` in the
  /// current space, its `src` in atlas texels (row 0 the top), the atlas's
  /// red channel as coverage, turned into color under `policy` from
  /// `color`, or from `gradient` evaluated at the quad's position in the
  /// current space. `color` is the run's color, straight alpha in 0..1 (the
  /// program premultiplies); under a gradient only its alpha counts, and a
  /// run whose alpha is 0 draws nothing. Blended by `blend`, premultiplied.
  /// A run writes zero around its ink, so it takes only a mode that leaves
  /// the destination unchanged there (blend.rs `keeps_destination`, and
  /// Destination, which draws nothing); under any other it warns and draws
  /// source-over. The sampling is linear. What a `<text>` records per paint run of a
  /// block of lines. The run (its quads and their bounds, made together)
  /// and its gradient are shared, not copied: a retained recording and a
  /// text that keeps its runs hold the one slice the text made, and a
  /// recolored run passes the same slice with a new `color`.
  fn draw_glyphs(
    &mut self,
    atlas: &super::Texture,
    run: &GlyphRun,
    color: [f32; 4],
    policy: CoveragePolicy,
    gradient: Option<&Arc<RampGradient>>,
    blend: BlendMode,
  ) -> &mut Self;
  /// The paint shader `shader` drawn as one quad over `rect` in the current
  /// space, under the transform and the clips in effect. The fragment
  /// contract: `vUV` runs 0..1 over `rect` with a top-left origin;
  /// `iResolution` is `rect`'s size in device pixels; the program writes
  /// `fragColor`, premultiplied, which is drawn source-over; a param sets
  /// the uniform of its name (a number a scalar, the flat components the
  /// declared type), an input binds its texture to the sampler2D of its
  /// name. A param or an input whose name the program has not got is
  /// skipped, as is a param whose component count does not fit its
  /// uniform; the caller validates against `PaintShader::uniforms`.
  /// Rounded corners are a `clip_rounded_rect` around the draw. The params
  /// and inputs are shared, not copied: a retained recording and an element
  /// that keeps them hold one slice.
  fn draw_shader(
    &mut self,
    rect: &Rect,
    shader: &super::PaintShader,
    params: &Arc<[ShaderParam]>,
    inputs: &Arc<[super::ShaderInput]>,
  ) -> &mut Self;
  /// Nest `dl` under the current state, faded by `opacity` as a group.
  fn draw_display_list(&mut self, dl: &super::DisplayList, opacity: f32) -> &mut Self;
}

/// The stroke width a paint starts at, in logical pixels. A renderer whose
/// own paint starts elsewhere (Impeller's starts at zero, a hairline) sets
/// this in its `Default`.
pub const DEFAULT_STROKE_WIDTH: f32 = 1.0;

/// The miter limit a paint starts at, as a ratio of miter length to stroke
/// width: the contract's default for `Paint`.
pub const DEFAULT_STROKE_MITER: f32 = 4.0;

/// How a draw paints: a solid color or a source, the style and stroke
/// metrics, the blend mode, and the filters. Starts at a solid opaque black
/// fill, source-over, a stroke width of `DEFAULT_STROKE_WIDTH`, butt caps,
/// miter joins at limit 4.
pub trait Paint: Default {
  fn set_color(&mut self, color: Color) -> &mut Self;
  /// Paint from `source` instead of the color; the color's alpha still
  /// fades it.
  fn set_color_source(&mut self, source: &super::ColorSource) -> &mut Self;
  /// Whether the source set last is a gradient that draws: false for an
  /// image, and for a degenerate gradient, in whose place the color draws.
  fn has_gradient(&self) -> bool;
  fn set_draw_style(&mut self, style: DrawStyle) -> &mut Self;
  fn set_blend_mode(&mut self, mode: BlendMode) -> &mut Self;
  fn set_stroke_width(&mut self, width: f32) -> &mut Self;
  fn set_stroke_cap(&mut self, cap: StrokeCap) -> &mut Self;
  fn set_stroke_join(&mut self, join: StrokeJoin) -> &mut Self;
  /// The miter limit, as a ratio of miter length to stroke width.
  fn set_stroke_miter(&mut self, miter: f32) -> &mut Self;
  /// Transform the draw's colors after they are produced.
  fn set_color_filter(&mut self, filter: &super::ColorFilter) -> &mut Self;
  /// Filter the draw's pixels (or a layer's, on a `save_layer` paint).
  fn set_image_filter(&mut self, filter: &super::ImageFilter) -> &mut Self;
  /// Filter the draw's coverage mask before it is painted.
  fn set_mask_filter(&mut self, filter: &super::MaskFilter) -> &mut Self;
}

/// What a paint draws with in place of a solid color.
pub trait ColorSource: Sized {
  /// `colors[i]` at `stops[i]` (0..1 along start to end), `tile` beyond
  /// the ends; `transform` maps gradient space into the draw's space.
  fn linear_gradient(
    start: Point,
    end: Point,
    colors: &[Color],
    stops: &[f32],
    tile: TileMode,
    transform: Option<&Matrix>,
  ) -> Self;
  /// `colors[i]` at `stops[i]` (0..1 from the center to the radius).
  fn radial_gradient(
    center: Point,
    radius: f32,
    colors: &[Color],
    stops: &[f32],
    tile: TileMode,
    transform: Option<&Matrix>,
  ) -> Self;
  /// The texture's texels, `transform` mapping texel space into the
  /// draw's space.
  fn image(
    texture: &super::Texture,
    tile_x: TileMode,
    tile_y: TileMode,
    sampling: TextureSampling,
    transform: Option<&Matrix>,
  ) -> Self;
}

/// A per-pixel color transform.
pub trait ColorFilter: Sized {
  fn matrix(matrix: &ColorMatrix) -> Self;
}

/// A filter over a draw's or a layer's pixels.
pub trait ImageFilter: Sized {
  /// A gaussian blur with the given sigmas, `tile` deciding what the
  /// kernel reads past the edge.
  fn gaussian_blur(sigma_x: f32, sigma_y: f32, tile: TileMode) -> Self;
}

/// A filter over a draw's coverage mask.
pub trait MaskFilter: Sized {
  /// A gaussian blur of the mask with sigma `sigma`, inside and out.
  fn blur(sigma: f32) -> Self;
}

/// A finished path: immutable, cheap to clone, kept by the element that
/// draws it across frames.
pub trait Path: Clone {}

/// Where a path walk draws: the segment vocabulary of a `PathBuilder`,
/// and of anything else that wants to see a walk (the dash walker's
/// output, a recording pen in a test). A curve arrives as a curve, so a
/// stroker sees the geometry a solid stroke would.
pub trait Pen {
  fn move_to(&mut self, p: Point) -> &mut Self;
  fn line_to(&mut self, p: Point) -> &mut Self;
  fn quadratic_to(&mut self, ctrl: Point, p: Point) -> &mut Self;
  fn cubic_to(&mut self, ctrl1: Point, ctrl2: Point, p: Point) -> &mut Self;
}

/// Builds a path from a pen walk. Starts empty.
pub trait PathBuilder: Default + Pen {
  /// Close the current subpath back to its start.
  fn close(&mut self) -> &mut Self;
  /// The path, with `fill` deciding its inside.
  fn build(self, fill: FillType) -> super::Path;
}
