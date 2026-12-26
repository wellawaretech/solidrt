//! The pure half of a draw: a list's ops walked into the instances the
//! programs draw (plain rect fills, rounded fills, shapes, glyphs, paint
//! shaders) and the path meshes' draws (a retained mesh by handle with its
//! map, color and clips), with the save stack, the transforms (perspective
//! among them, as the projective row a quad carries and a mesh's 3x3 map)
//! and the clip applied, the draws outside the clip rejected, a large
//! rounded fill split into plain pieces and a rounded rim (`split_rounded`),
//! a gradient's rows and ramp row put on its instances and mesh draws, and
//! the clips the device box and the per-instance rounded clip cannot take
//! turned into stencil clip draws (`ClipDraw`) with the stencil depth every
//! batch tests against, and a group's opacity (`save_layer`, a nested list
//! below opacity 1) as a layer between two marker batches, or folded into
//! its content's colors where that is exact (`close_layer`), and a paint's
//! blend mode, a batch key for the fixed-function modes and an implicit
//! layer around the op for the shader modes (`blended`), and a layer's
//! effects: a blur (sized by its reach, `close_layer`), a color matrix (on
//! a layer, or on an implicit layer around a draw whose paint has one) and
//! the backdrop a `save_backdrop_layer` starts from (`open_layer`), and a
//! paint's mask blur: an analytic shadow instance for a plain rect or
//! rounded rect fill (`push_shadow`), four strips around a large cutout's
//! hole (`shadow_ring`), an implicit blurred layer around any other op
//! (`masked`), drawn prescaled when its blur would halve. No GL here, so
//! the walk is unit-tested without a context (`tests/anvil.rs`,
//! `tests/gradient.rs`, `tests/mesh.rs`, `tests/layers.rs`,
//! `tests/blend.rs`, `tests/effects.rs`, `tests/shadow.rs`,
//! `tests/ring.rs`, `tests/prescale.rs`).

use super::blend::{gl_factors, keeps_destination};
use super::blur::{blur_levels, blur_reach, level_sigmas, DeviceBlur, BLUR_SIGMA_MIN};
use super::mesh::{scale_bucket, Mesh, MeshStyle};
use super::ops::{Blur, Op, Premultiplied, Radii, Source};
use super::path::Path;
use super::ramps::{RampTable, RAMP_ROWS};
use super::record::DisplayList;
use super::{PaintShader, ShaderInput, Texture};
use crate::{affine, Affine, BlendMode, ClipOperation, CoveragePolicy, FillType, GlyphQuad, RampGradient, TileMode};
use crate::{ColorMatrix, ISize, Matrix, Point, Rect, ShaderParam, Size, StrokeCap, TextureSampling};
use euclid::default::{Box2D, Point2D, Transform2D};
use euclid::Angle;
use lyon_path::builder::BorderRadii;
use lyon_path::Winding;
use std::f32::consts::SQRT_2;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// One quad for any program, as the instance buffer carries it. All
/// f32 and `repr(C)`, so a slice of instances is uploaded as its bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
  /// The quad in local space: x, y, width, height.
  pub rect: [f32; 4],
  /// The linear part of the map, local to device: m11, m12, m21, m22
  /// (euclid's row-vector convention: device = local * m).
  pub linear: [f32; 4],
  /// m41, m42 (the map's translation), the shape kind, the stroke width
  /// (0 = fill); a shadow (`KIND_SHADOW`), which never strokes, carries its
  /// sigma in local units in the stroke slot.
  pub offset_kind_stroke: [f32; 4],
  /// Premultiplied color. The glyph kind alone carries straight alpha: its
  /// coverage policy reads the color's luminance and alpha apart, and the
  /// fragment stage premultiplies after it.
  pub color: [f32; 4],
  /// The texture rect in normalized texels at the quad's corners: u0, v0,
  /// u1, v1 for a glyph, which the glyph program samples by; or the line's
  /// cap and length in x and y (line kind). A textured shape or texture
  /// quad keeps its corner texels here too, but only because the glyph
  /// program's layout and the tests read the field: the shape program
  /// never reads `tex` for it and samples through the texel rows in
  /// `grad_x` and `grad_y`. For a rounded fill (`rounded_fill`) the whole
  /// shape quad in local space, x, y, w, h (for a rounded rect its padded
  /// quad): the rounded program measures the shape from it, so a piece of a
  /// split fill (`split_rounded`), whose `rect` is the piece, evaluates the
  /// same distance as the whole quad. For a shadow (`KIND_SHADOW`) the
  /// shape's own rect in local space, x, y, w, h: the shadow program
  /// measures the blurred box from it, its quad lying the reach outside.
  /// Unused, zero, for other untextured rects and ovals.
  pub tex: [f32; 4],
  /// The clip in device pixels: x0, y0, x1, y1. Tested per fragment.
  pub clip: [f32; 4],
  /// The shape's corner radii in local pixels, CSS order; zero for the
  /// kinds without corners.
  pub radii: [f32; 4],
  /// The rounded clip in effect, in device pixels: x0, y0, x1, y1. Read
  /// only when `rclip_radii` has a non-zero entry.
  pub rclip: [f32; 4],
  /// The rounded clip's corner radii in device pixels, CSS order; all zero
  /// when no rounded clip is in effect.
  pub rclip_radii: [f32; 4],
  /// The map's projective row: p1, p2, p3, so w' = x * p1 + y * p2 + p3
  /// (m14, m24, m44), and in the spare fourth float the gradient's tile
  /// mode (`TILE_*`, 0 without a gradient). A 2D map without a gradient
  /// carries [0, 0, 1, 0].
  pub persp: [f32; 4],
  /// A gradient's x row over the quad's local space (3 floats) and its
  /// ramp row; a textured instance's u row over the same space and 0. A
  /// shadow (`KIND_SHADOW`), which has neither, carries its cutout here
  /// (`push_shadow`): the rect the shadow is not drawn in, x, y, w, h in
  /// local space relative to the shape rect's origin (`tex`'s x, y); all
  /// zero for none. Each strip of a ringed shadow (`shadow_ring`) carries
  /// the whole cutout and shape.
  pub grad_x: [f32; 4],
  /// A gradient's y row (3 floats) and its kind (`GradientKind`'s
  /// discriminant); a textured instance's v row and 0. A kind of 0 means
  /// no gradient. A shadow's cutout's corner radii in local pixels, CSS
  /// order, zero for a plain rect cutout or none.
  pub grad_y: [f32; 4],
}

/// The floats of one instance: twelve vec4 attributes (GLES 3.0 guarantees
/// sixteen).
pub const INSTANCE_FLOATS: usize = 48;

// The upload sends a slice of instances as its bytes: no padding, every
// field an f32.
const _: () = assert!(std::mem::size_of::<Instance>() == INSTANCE_FLOATS * std::mem::size_of::<f32>());

/// One vertex of a path mesh, as the mesh's vertex buffer carries it: its
/// position in the path's space (`Mesh::vertices`), uploaded as its bytes.
pub type MeshVertex = [f32; 2];

/// The floats of one mesh vertex: one vec2 attribute.
pub const MESH_VERTEX_FLOATS: usize = 2;

// The upload sends a slice of mesh vertices as its bytes: two f32s, no
// padding.
const _: () = assert!(std::mem::size_of::<MeshVertex>() == MESH_VERTEX_FLOATS * std::mem::size_of::<f32>());

/// The shape kinds the shape program's fragment stage switches on. The
/// `const int KIND_*` declarations in exec.rs's SHAPE_FRAGMENT must match
/// them.
pub const KIND_RECT: f32 = 0.0;
pub const KIND_OVAL: f32 = 1.0;
pub const KIND_LINE: f32 = 2.0;
/// A glyph quad: the atlas's red channel is its coverage, its color
/// straight alpha, turned into color under the batch's coverage policy.
/// It samples without `KIND_TEXTURED`, which means a premultiplied texel.
/// It draws through the glyph program, which never reads the kind; the
/// shape program has no arm for it.
pub const KIND_GLYPH: f32 = 3.0;
pub const KIND_ROUNDED_RECT: f32 = 4.0;
/// A paint shader's quad. It draws through its shader's program, which
/// never reads the kind; the shape program has no arm for it.
pub const KIND_PAINT: f32 = 5.0;
/// An analytic shadow: a rect or rounded rect fill under a mask blur
/// (`push_shadow`). It draws through the shadow program, which never reads
/// the kind; the shape program has no arm for it.
pub const KIND_SHADOW: f32 = 6.0;
/// Added to a shape kind when the instance samples its texture: coverage
/// times texel. A texture quad is `KIND_RECT + KIND_TEXTURED`.
pub const KIND_TEXTURED: f32 = 8.0;

/// Local pixels a rounded rect's quad extends past its edge (and past a
/// stroke's half width), so the quad's edge never coincides with the
/// analytic edge on a straight run, where MSAA and the ramp would both
/// attenuate. exec.rs's GLSL const of the same name must match.
pub const ROUNDED_QUAD_PAD: f32 = 1.0;

/// How far apart the two axis scales of a transform may be and still count
/// as one scale for a rounded clip's device radii: float noise from
/// composed transforms, not a real non-uniform scale (the value oplog.rs
/// uses for the same question about stroke widths).
const UNIFORM_SCALE_EPSILON: f32 = 1e-5;

/// The line caps, as the instance carries them in `tex.x` (line kind). The
/// `const int CAP_*` declarations in exec.rs's SHAPE_FRAGMENT must match them.
pub const CAP_BUTT: f32 = 0.0;
pub const CAP_SQUARE: f32 = 1.0;
pub const CAP_ROUND: f32 = 2.0;

/// The device area, in device pixels, under which a plain rect fill rides
/// along in an open shape batch instead of opening a fill batch of its own,
/// and a texture fill draws as a shape unless a texture batch of its
/// texture is open (256 x 256): about where the fragment cost the lean
/// program would save on the TV's Mali meets the CPU cost of one more draw
/// call. A tuning value, to be re-read on the TV.
pub const FILL_FOLD_AREA: f32 = 65_536.0;

/// The most instances of the last batch a lean fill scans when it joins the
/// batch before it (`Walked::push`): it bounds the box compares one push may
/// cost. Past it the join stops and the fill opens a batch of its own, as
/// without the join, which falls back to a batch per card in a grid.
pub const JOIN_SCAN_LIMIT: usize = 1024;

/// The device area, in device pixels, from which a rounded fill splits into
/// plain pieces and a rim (`split_rounded`) instead of drawing as one
/// rounded instance (128 x 128): below it the extra instances cost more
/// than the rounded-box fragments they save (a chip, a small button). A
/// tuning value; the TV read sets it.
pub const ROUNDED_SPLIT_AREA: f32 = 16_384.0;

/// Device pixels a plain piece of a split rounded fill lies inside every
/// rounded edge, beyond `ROUNDED_QUAD_PAD`: the width of `coverage()`'s
/// ramp (exec.rs FRAGMENT_MATH), so a plain fragment, and the rim fragment
/// beside it, is at least a full ramp inside the edge and its coverage is
/// exactly 1. A cutout shadow's hole (`shadow_hole`) lies the same width
/// inside its cutout's every edge, so the cutout's coverage there is exactly
/// 1 and the shadow's exactly 0.
pub const ROUNDED_SPLIT_MARGIN: f32 = 1.0;

/// The device area, in device pixels, of a cutout shadow's hole from which the
/// shadow draws as four strips around it (64 x 64) instead of one quad: below
/// it the three extra instances cost more than the hole's fragments they save.
/// A tuning value; the TV read sets it.
pub const SHADOW_RING_AREA: f32 = 4096.0;

/// The narrowest width, in pixels of a prescaled layer's grid, a stroke
/// band (a stroked rect, oval or path, a line) keeps when it draws
/// prescaled (`masked`): from one grid pixel up, a straight band's analytic
/// coverage sums to its width across the grid, its ink; below it the band's
/// coverage ramp, a grid pixel wide, puts more ink than the band holds. A
/// line's length with its caps counts as a width too.
pub const PRESCALE_STROKE_MIN: f32 = 1.0;

/// The narrowest extent, in pixels of a prescaled layer's grid, a fill
/// keeps when it draws prescaled (`masked`): a small curved fill over-inks
/// through its edge's coverage ramp (by about a third at one grid pixel
/// across, 15 percent at 1.5, 8 at 2) and its MSAA coverage shifts with its
/// sub-pixel position, so a fill keeps two grid pixels. What it bounds is
/// the op's local box under the map, not every part of the shape: a path
/// fill's thin parts inside a wide box are not measured.
pub const PRESCALE_FILL_MIN: f32 = 2.0;

/// The most instances a layer may hold and still fold its alpha into their
/// colors (`close_layer`): the fold tests every pair of their device boxes
/// for overlap, which is quadratic. Past it the layer draws offscreen.
pub const FOLD_SCAN_LIMIT: usize = 64;

/// How many standard deviations an analytic shadow's quad reaches past its
/// shape on every side (`push_shadow`): past three sigmas the residue is
/// under half a percent of a channel step, the rule the layer blur sizes its
/// reach by (blur.rs BLUR_REACH_SIGMAS). Not rounded to whole pixels: the
/// quad is in local space. exec.rs's GLSL const SHADOW_REACH must match.
pub const SHADOW_REACH_SIGMAS: f32 = 3.0;

/// The sigma, device pixels, a hard fill drawn as a shadow takes (a plain
/// fill under its own difference clip, `cutout_shadow`, which divides it by
/// the map's scale into local units): a quarter-pixel blur, an edge ramp no
/// wider than MSAA's, so the shadow program's division by the sigma stays
/// finite.
pub const HARD_SHADOW_SIGMA: f32 = 0.25;

/// The smallest map scale `cutout_shadow` divides HARD_SHADOW_SIGMA by, so
/// a map that collapses an axis cannot divide by zero (its draw covers
/// nothing anyway).
const HARD_SHADOW_SCALE_MIN: f32 = 1e-6;

/// The tile modes, as `Instance::persp`'s last float and a batch's or a
/// mesh draw's `uGradMeta` carry them. The `const int TILE_*`
/// declarations in exec.rs's GRADIENT_COMMON must match them.
pub const TILE_CLAMP: f32 = 0.0;
pub const TILE_REPEAT: f32 = 1.0;
pub const TILE_MIRROR: f32 = 2.0;
pub const TILE_DECAL: f32 = 3.0;

/// The program a batch draws through, by the class of its instances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BatchProgram {
  /// Plain rect fills only (see `plain_fill`): the fill program, no
  /// texture.
  Fill,
  /// Rounded fills only (see `rounded_fill`): untextured, unstroked rounded
  /// rects and plain rects under a rounded clip, through the rounded
  /// program, no texture.
  Rounded,
  /// Texture fills only (see `texture_fill`): unstroked texture quads of
  /// one texture and sampling, the first of at least FILL_FOLD_AREA, through
  /// the layer program.
  Texture,
  /// Every other shape and texture quad, and the small plain, rounded and
  /// texture fills that ride along with them: the shape program.
  Shape,
  /// Glyph runs: the glyph program.
  Glyph,
  /// One paint shader draw: the program of the batch's `paint` shader.
  Paint,
  /// Analytic shadows only (`push_shadow`): the shadow program, no texture,
  /// source-over.
  Shadow,
  /// One path mesh: the `Walked::mesh_draws` entry at the batch's start,
  /// drawn through the mesh program (its gradient or textured variant by
  /// the draw's `gradient` and `texture`).
  Mesh,
  /// One stencil clip draw: the `Walked::clip_draws` entry at the batch's
  /// start, its quad through the fill program or its mesh through the
  /// solid mesh program, the color writes off.
  Clip,
  /// A layer opens: the `Walked::layers` entry at the batch's start, count
  /// 0. The batches up to the matching `LayerEnd` draw into the layer's own
  /// target, their stencil depths counted from 0.
  LayerBegin,
  /// The layer at the batch's start closes: its composite draws into the
  /// target the layer opened on, testing the stencil at the batch's
  /// `stencil`. Count 0; `texture` None (the executor binds the layer's).
  LayerEnd,
}

/// What the executor needs for a paint batch beside its one instance: the
/// shader, its params and inputs, and `resolution`, the quad's size in
/// device pixels (`iResolution`). Equal when it holds the same handle and
/// the same shared slices, and the same resolution.
#[derive(Clone)]
pub struct PaintDraw {
  pub shader: PaintShader,
  pub params: Arc<[ShaderParam]>,
  pub inputs: Arc<[ShaderInput]>,
  pub resolution: [f32; 2],
}

impl PartialEq for PaintDraw {
  fn eq(&self, other: &PaintDraw) -> bool {
    self.shader == other.shader
      && Arc::ptr_eq(&self.params, &other.params)
      && Arc::ptr_eq(&self.inputs, &other.inputs)
      && self.resolution == other.resolution
  }
}

impl std::fmt::Debug for PaintDraw {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("PaintDraw")
      .field("shader", &self.shader)
      .field("params", &self.params)
      .field("inputs", &self.inputs.len())
      .field("resolution", &self.resolution)
      .finish()
  }
}

/// A gradient as its instances and mesh draws draw it: the gradient,
/// shared with the op that carries it, `rows`, which map the space the
/// program evaluates the gradient in (a quad's local space, a path's space)
/// to the gradient's parameter space, and `row`, the ramp atlas row its
/// ramp sits in (`RampTable`). For a shape, a glyph run and a path op that
/// space is the op's space and the rows are the gradient's own; a line's
/// quad lives in its segment's frame, so its rows compose with the frame
/// map. Equal when it holds the same gradient, the same rows and the same
/// row.
#[derive(Clone)]
pub struct GradientInstance {
  pub gradient: Arc<RampGradient>,
  pub rows: Affine,
  pub row: u16,
}

impl PartialEq for GradientInstance {
  fn eq(&self, other: &GradientInstance) -> bool {
    Arc::ptr_eq(&self.gradient, &other.gradient) && self.rows == other.rows && self.row == other.row
  }
}

impl std::fmt::Debug for GradientInstance {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("GradientInstance")
      .field("kind", &self.gradient.kind)
      .field("tile", &self.gradient.tile)
      .field("rows", &self.rows)
      .field("row", &self.row)
      .finish()
  }
}

/// What a fill, rounded or shape batch of gradient instances holds
/// throughout, its batch key: the gradient kind and the tile mode, as
/// `GradientInstance::kind()` and `tile()` give them, which the batch sets
/// as its program's `uGradMeta` uniform (exec.rs GRADIENT_BATCH). Each
/// instance still carries its own rows and ramp row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientClass {
  pub kind: f32,
  pub tile: f32,
}

impl GradientInstance {
  /// The batch key this gradient draws under: its kind and its tile.
  pub fn class(&self) -> GradientClass {
    GradientClass { kind: self.kind(), tile: self.tile() }
  }

  /// The kind as `Instance::grad_y`'s last float carries it:
  /// `GradientKind`'s discriminant, never 0.
  pub fn kind(&self) -> f32 {
    self.gradient.kind as i32 as f32
  }

  /// The tile mode as `Instance::persp`'s last float carries it: a
  /// `TILE_*`.
  pub fn tile(&self) -> f32 {
    tile_value(self.gradient.tile)
  }
}

// The tile mode as the instance carries it.
fn tile_value(tile: TileMode) -> f32 {
  match tile {
    TileMode::Clamp => TILE_CLAMP,
    TileMode::Repeat => TILE_REPEAT,
    TileMode::Mirror => TILE_MIRROR,
    TileMode::Decal => TILE_DECAL,
  }
}

/// A run of consecutive instances one draw issues, of one class: plain
/// rect fills (untextured, unstroked, under no rounded clip), rounded fills
/// (untextured, unstroked rounded rects, and plain rects under a rounded
/// clip), shapes (the shape instances before any texture, or every shape
/// that shares one texture and sampling, small solid plain and rounded
/// fills among them) or glyphs (one atlas and one coverage policy, solid
/// and gradient runs alike). The classes draw through different programs,
/// so a run never mixes them, except that the shape program also draws the
/// plain and rounded fills a solid shape run takes. A fill, a rounded or a
/// shape run is gradient or solid throughout: a gradient one draws through its
/// class's gradient variant and holds one gradient kind and tile mode
/// throughout (`gradient`), its instances still carrying their own rows and
/// ramp row. A paint shader draw is a run of its own, one
/// instance. A path mesh is a run of its own too, one
/// draw call per path op: its map, color, clips and source are the mesh
/// program's uniforms (`MeshDraw`). An instance may be placed before a later
/// batch's run when its device box meets none of that batch's instances
/// (`Walked::push`).
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
  /// The run's first instance and its instance count for the quad
  /// programs; for `Mesh`, its index into `Walked::mesh_draws` and 1.
  pub start: usize,
  pub count: usize,
  /// The program the run draws through. `Glyph` exactly when `policy` is
  /// set; a `Fill` or a `Rounded` run has no texture.
  pub program: BatchProgram,
  /// The texture bound for the run, with its sampling; None for a run of
  /// fills, or of shapes that sample nothing. A mesh batch carries its
  /// draw's.
  pub texture: Option<(glow::NativeTexture, TextureSampling)>,
  /// Set exactly when the run is glyphs (`program` is `Glyph`): the policy
  /// their coverage is turned into color with.
  pub policy: Option<CoveragePolicy>,
  /// Set on a fill, rounded or shape run of gradient instances, which draws
  /// through its program's gradient variant: the one kind and tile mode
  /// every instance of the run has, set per batch as a uniform; each
  /// instance carries its own rows and ramp row. A mesh batch carries its
  /// draw's class (the draw's uniforms set the program's). None for every
  /// other run (a glyph run's instances carry their gradient, kind and tile
  /// whichever they are).
  pub gradient: Option<GradientClass>,
  /// Set exactly when the run is a paint shader draw (`program` is
  /// `Paint`); `texture` is then None, the inputs bind their own units.
  pub paint: Option<PaintDraw>,
  /// The stencil depth the run's draws test against: they draw only where
  /// the stencil equals it, inside every stencil clip in effect. 0 turns
  /// the test off (no stencil clip is in effect). A run takes a draw only
  /// at its own depth. 0 and unread on a `Clip` batch, whose draw carries
  /// its own test.
  pub stencil: u8,
  /// The fixed-function blend mode the run draws by (blend.rs
  /// `gl_factors`), a key like `stencil`: a run takes a draw only of its
  /// own mode. A quad run's is its ops' paint's, a mesh run's its draw's;
  /// source-over for every paint shader, shadow, clip and marker batch.
  /// Never a shader mode: an op under one draws source-over inside a layer of its
  /// own (`Layer::blend`).
  pub blend: BlendMode,
}

/// One path op's mesh draw: the retained mesh by handle and what the mesh
/// program's uniforms take for it. The mesh stays in the path's space; the
/// GPU maps it.
#[derive(Clone, Debug)]
pub struct MeshDraw {
  pub mesh: Arc<Mesh>,
  /// The path's space to device pixels, homogeneous: the state's map.
  pub map: Projective,
  /// Premultiplied; under a source, the paint's alpha in all four
  /// channels.
  pub color: Premultiplied,
  /// The clip in device pixels: x0, y0, x1, y1. Tested per fragment.
  pub clip: [f32; 4],
  /// The rounded clip in effect, if any.
  pub rounded: Option<RoundedClip>,
  /// A gradient source's draw, its rows over the path's space: the
  /// gradient's own.
  pub gradient: Option<GradientInstance>,
  /// An image source's texture, with its sampling.
  pub texture: Option<(glow::NativeTexture, TextureSampling)>,
  /// An image source's map from the path's space to the normalized texel
  /// (`normalized_texel`).
  pub texel: Option<Affine>,
  /// The fixed-function blend mode the draw blends by, its batch's;
  /// source-over for a clip shape's mesh, whose color writes are off.
  pub blend: BlendMode,
}

/// What a stencil clip draw covers: a rect under its map as one
/// `KIND_RECT` fill instance (its edges are MSAA's), or a rounded rect or an
/// oval as its tessellated mesh in the clip's own space under the map (a
/// mesh draw of the solid mesh program; its color and clips are unread, the
/// color writes being off). Under MSAA the stencil is per sample, so either
/// edge is antialiased.
#[derive(Clone, Debug)]
pub enum ClipShape {
  Quad(Instance),
  Mesh(MeshDraw),
}

/// One draw into the stencil, with the color writes off. Depth-counting, as
/// Impeller and Skia clip: inside every stencil clip in effect the stencil
/// holds the depth, the count of those clips, and a draw tests for it.
#[derive(Clone, Debug)]
pub enum ClipDraw {
  /// Where the stencil equals `reference`, increment it: an intersect
  /// clip's shape, or a difference clip's box before its `Lower`.
  Raise { reference: u8, shape: ClipShape },
  /// Where the stencil equals `reference`, decrement it: a difference
  /// clip's shape, cut back out of the box its `Raise` raised.
  Lower { reference: u8, shape: ClipShape },
  /// Where the stencil is above `to`, set it to `to`: a restore that drops
  /// the depth, over `area`, a device rect quad under the identity map
  /// covering every raise since the depth was `to` (`State::raised`).
  Restore { to: u8, area: Instance },
}

/// One layer of a walk: a group drawn offscreen and composited as one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
  /// The layer's device rect, whole pixels, within the opening clip box and
  /// the target: what its composite covers. Empty when the content drew
  /// nothing visible (and, for a backdrop layer, its bounds lie outside the
  /// clip): the executor then skips to the end marker.
  pub rect: Box2D<i32>,
  /// The rect the content draws into, whole pixels of the layer's own
  /// pixel grid: device pixels over 2^`prescale`. The executor sizes the
  /// layer's storage and places its frame by it. `rect` when `prescale` is
  /// 0; empty when `rect` is.
  pub drawn: Box2D<i32>,
  /// The levels the content draws prescaled by (`masked`): the layer's
  /// grid is device pixels over 2^`prescale`, in place of that many
  /// halvings of its blur. 0 for every layer but the implicit layer of a
  /// mask-blurred op whose blur halves (blur.rs `blur_levels`).
  pub prescale: u32,
  /// The composite: one textured `KIND_RECT` instance over `rect` (identity
  /// map) whose texel rows map a device point to the unit square over
  /// `drawn` (scaled up to device pixels by 2^`prescale`; v flipped, see
  /// `close_layer`), which the executor rescales to the storage it draws
  /// the layer into, so a `rect` the clip cut samples a sub-square of it;
  /// color [alpha; 4]; the clip and the rounded clip of the state that
  /// opened the layer. Drawn through the shape program at `stencil`.
  pub composite: Instance,
  /// The stencil depth the composite tests at: the opening state's.
  pub stencil: u8,
  /// The alpha was folded into the content's colors and no layer is drawn:
  /// no marker batch refers to this entry.
  pub folded: bool,
  /// How the composite blends with the destination: the paint's mode for a
  /// `save_layer`; source-over for a nested list's opacity and a backdrop;
  /// for the implicit layer around one op (`layered`, alpha 1), the op's mode: a shader mode (blend.rs
  /// `shader_mode`), composited by the composite program against a copy of
  /// the destination under `rect`, or, around an op whose paint has a color
  /// filter or a mask blur (`masked`), any fixed-function mode, which the
  /// composite blends by. A layer
  /// of any mode but source-over never folds.
  pub blend: BlendMode,
  /// The layer starts from the target's pixels under `rect` (a
  /// `save_backdrop_layer`) instead of transparent. Never folds.
  pub backdrop: bool,
  /// The blur its pixels run through before the composite, in pixels of
  /// the layer's grid: the device blur, or for a prescaled layer the device
  /// blur over 2^`prescale`, which the executor's passes run with no
  /// halving. Never folds.
  pub blur: Option<DeviceBlur>,
  /// The color matrix the composite applies to its pixels (straight alpha,
  /// before the alpha fades them). For a matrix whose alpha row is the
  /// identity with no alpha offset (every one the rendertree builds) that
  /// equals Skia's order, alpha before the filter. Never folds.
  pub matrix: Option<ColorMatrix>,
  /// Under a `Clamp` blur, the content's own device rect within `rect`
  /// (the union before the reach inflated it, whole pixels): the first
  /// blur pass clamps its reads to it, so the content's edge color fills
  /// the margin. None for no blur, a `Decal` blur and a backdrop layer, so
  /// for every prescaled layer (`masked` blurs `Decal`).
  pub clamp: Option<Box2D<i32>>,
}

/// What a walk produces: the instances, the path mesh draws and the
/// stencil clip draws in painter's order and the batches over them, back
/// to back and covering every instance, every mesh draw and every clip
/// draw, and the layers the marker batches refer to.
#[derive(Default)]
pub struct Walked {
  pub instances: Vec<Instance>,
  /// The path mesh draws, one per path op drawn, each its own batch.
  pub mesh_draws: Vec<MeshDraw>,
  /// The stencil clip draws, each its own `Clip` batch.
  pub clip_draws: Vec<ClipDraw>,
  pub batches: Vec<Batch>,
  /// The layers, in the order they opened, each referred to by a
  /// `LayerBegin` and a `LayerEnd` batch unless it folded.
  pub layers: Vec<Layer>,
  /// The path ops drawn: one mesh each.
  pub meshes: u32,
  /// The meshes tessellated by this walk: the path caches' misses, a clip
  /// shape's among them.
  pub tessellated: u32,
  /// The union of the emitted instances', meshes' and layer composites'
  /// device clip boxes, rounded outward to whole pixels: nothing draws outside it, so the
  /// executor scissors its clear and its draws to it. None when nothing
  /// was emitted. A prescaled layer's content (`grid`) is not among them:
  /// its clips are in the layer's grid, and its composite's clip bounds it.
  pub scissor: Option<Box2D<i32>>,
  /// The instances and the mesh draws of each prescaled layer's content
  /// (`Layer::prescale`), whose clips and boxes are in the layer's own
  /// pixel grid, not device pixels: `scissor` and an enclosing layer's
  /// union (`close_layer`) leave them out. Pushed at the close, after the
  /// flush: a later splice of pending fills lands after the layer's
  /// markers, so the ranges hold. Ascending and disjoint: a prescaled layer
  /// holds one op and never another layer (`masked`).
  grid: Vec<(Range<usize>, Range<usize>)>,
  /// The device box of each instance, parallel to `instances` (for a
  /// prescaled layer's content, `grid`, its box in that layer's grid): its quad's
  /// bounds under its map within its device clip rounded outward to whole
  /// pixels (`device_box`). None when the walk cannot bound it (a corner
  /// behind the eye), which counts as meeting everything; an empty box (the
  /// quad outside its clip) draws nothing and meets nothing. For `push`'s
  /// join test.
  boxes: Vec<Option<Box2D<f32>>>,
  /// The fills `join_before_last` credited to the batch before the last one
  /// while the last one stays open, with their device boxes, in push order:
  /// they belong in front of the last batch's run and go there in one
  /// splice when a batch opens or the walk ends (`flush`), not one move per
  /// join. While it is not empty the batches count it in (`len`): the last
  /// batch's run is `instances[last.start - pending.len()..]`, and its
  /// boxes are `boxes`' same range.
  pending: Vec<(Instance, Option<Box2D<f32>>)>,
  /// The last batch takes no further instance: a paint shader draw ended
  /// it.
  sealed: bool,
  /// One glyph op's surviving instances while the op is walked
  /// (`push_glyphs`), empty between ops: scratch kept so a run does not
  /// allocate its own vector.
  glyphs: Vec<Instance>,
  /// The premultiplied color the executor clears the target to, in place
  /// of transparent black: the color of an opaque plain rect fill that
  /// covered the whole target as the walk's first draw (`clear_color`),
  /// for which the walk emitted no instance. Its pixels are the clear's.
  /// `scissor` then covers the whole target, and the executor keeps the
  /// scissor test on to it for the clear: `glClear` ignores the viewport,
  /// so an unscissored clear would color the framebuffer's storage outside
  /// the target too, where the storage is larger (the rect never drew
  /// there). None for every other walk.
  pub clear: Option<[f32; 4]>,
}

/// How far, in device pixels, a folded rect's edge or the clip's may stop
/// short of the target's edge and still count as covering it
/// (`clear_color`): the float noise of a logical size scaled to device
/// pixels. Far below the distance from a pixel's edge to its center. The
/// engine asks for 4 samples (alloy's `gl::rig::MSAA_SAMPLES`, for the
/// rig, the window and so the layers), or fewer where the driver's
/// `MAX_SAMPLES` is lower; GL leaves the sample positions to the driver,
/// and the standard 2x and 4x patterns put every sample at least 1/8 pixel
/// inside its pixel, so a rect this short still covers every sample there.
/// A count above 4 is not asked for, and its pattern may hold a sample on
/// the pixel's edge.
const COVER_TOLERANCE: f32 = 1.0 / 64.0;

// The clear fold's switch (`set_clear_fold`), on unless a test turned it
// off. A shipped build has no switch: the fold is always on.
#[cfg(feature = "oplog")]
static CLEAR_FOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Turn the clear fold (`Walked::clear`) off or back on, for the whole
/// process: what a pixel test draws its unfolded reference with. Only with
/// the `oplog` feature, which tests alone enable.
#[cfg(feature = "oplog")]
pub fn set_clear_fold(enabled: bool) {
  CLEAR_FOLD.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(feature = "oplog")]
fn clear_fold() -> bool {
  CLEAR_FOLD.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(feature = "oplog"))]
fn clear_fold() -> bool {
  true
}

/// The most bytes a vector of a kept `Walked` holds on to between draws
/// (`Walked::recycle`): about 21,800 instances. A frame that needed more
/// gives the rest back after its draw, so one huge frame does not pin its
/// memory for the life of the renderer.
pub(crate) const RETAINED_BYTES_MAX: usize = 4 << 20;

// Empty `v`, keeping its capacity up to RETAINED_BYTES_MAX.
fn recycle_vec<T>(v: &mut Vec<T>) {
  v.clear();
  let keep = RETAINED_BYTES_MAX / std::mem::size_of::<T>().max(1);
  if v.capacity() > keep {
    v.shrink_to(keep);
  }
}

// The one list of a `Walked`'s vectors, the private ones included: an
// array of `$each(vector)` for every one of them, in field order, from a
// `Walked` or a reference to one (`$each` takes the vector as the
// reference that gives). `recycle` and the retained walk's test
// (`vectors`) both read it. The pattern names every field and has no
// `..`, so a field added to `Walked` does not compile until it is named
// here; that is all the compiler enforces. Its author still decides: a
// vector goes among the vectors, and anything else goes in as `name: _`
// with its reset written in `recycle` by hand, which nothing checks.
macro_rules! each_vector {
  ($walked:expr, $each:ident) => {{
    let Walked {
      instances,
      mesh_draws,
      clip_draws,
      batches,
      layers,
      grid,
      boxes,
      pending,
      glyphs,
      meshes: _,
      tessellated: _,
      scissor: _,
      sealed: _,
      clear: _,
    } = $walked;
    [
      $each(instances),
      $each(mesh_draws),
      $each(clip_draws),
      $each(batches),
      $each(layers),
      $each(grid),
      $each(boxes),
      $each(pending),
      $each(glyphs),
    ]
  }};
}

impl Walked {
  /// Empty the walk for the next one, every vector keeping its capacity up
  /// to RETAINED_BYTES_MAX: what `walk_into` starts from, and what the
  /// executor does once its draw is done, so no frame's meshes, gradients
  /// and paint shaders outlive the draw in a kept `Walked`.
  pub fn recycle(&mut self) {
    each_vector!(self, recycle_vec);
    self.meshes = 0;
    self.tessellated = 0;
    self.scissor = None;
    self.sealed = false;
    self.clear = None;
  }

  /// Every vector's length, capacity and element size, the private ones
  /// included, in field order (`each_vector`): what the retained walk's
  /// test reads (tests/retained_walk.rs).
  #[cfg(test)]
  pub(crate) fn vectors(&self) -> Vec<(usize, usize, usize)> {
    fn of<T>(v: &Vec<T>) -> (usize, usize, usize) {
      (v.len(), v.capacity(), std::mem::size_of::<T>())
    }
    each_vector!(self, of).to_vec()
  }

  /// The device pixels the batch at `index` may write, rounded out to whole
  /// pixels: a quad or paint batch's instances' device boxes (`device_box`)
  /// joined, a mesh batch's mesh bounds under its map cut to its clip.
  /// None when a box is unbounded (a corner behind the eye), which counts
  /// as everything. Empty for a batch that writes no color: a stencil clip
  /// and a layer's two markers (a layer's composite writes its rect, which
  /// `Layer::rect` holds). For the schedule's backdrop groups.
  pub(crate) fn batch_bounds(&self, index: usize) -> Option<Box2D<i32>> {
    let batch = &self.batches[index];
    match batch.program {
      BatchProgram::Clip | BatchProgram::LayerBegin | BatchProgram::LayerEnd => Some(Box2D::zero()),
      BatchProgram::Mesh => {
        let d = &self.mesh_draws[batch.start];
        let [x0, y0, x1, y1] = d.clip;
        let bounds = d.map.bounds(&d.mesh.bounds.to_rect())?;
        let cut = bounds.intersection_unchecked(&Box2D::new(Point2D::new(x0, y0), Point2D::new(x1, y1)));
        Some(if cut.is_empty() { Box2D::zero() } else { cut.round_out().to_i32() })
      }
      _ => {
        let boxes = &self.boxes[batch.start..batch.start + batch.count];
        let mut union: Option<Box2D<f32>> = None;
        for b in boxes {
          let b = (*b)?;
          if b.is_empty() {
            continue;
          }
          union = Some(union.map_or(b, |u| u.union(&b)));
        }
        Some(union.map_or(Box2D::zero(), |u| u.round_out().to_i32()))
      }
    }
  }

  // Append the shape `instance` to the current batch when it can share its
  // draw, else open a new batch. `gradient`, the instance's gradient kind
  // and tile mode (None for a solid one), is a class key like the program:
  // a gradient instance joins only a batch of its kind and tile, whose
  // program reads them from a uniform, a solid one only a solid batch, so
  // the fill program stays lean for solids. A plain fill (see
  // `plain_fill`) joins an open fill batch of its gradient class, or, when
  // solid, an open solid shape batch while its device area is below
  // FILL_FOLD_AREA (the shape program draws a rect too, and one draw call
  // fewer where rects and other shapes interleave); otherwise it opens a
  // fill batch. A rounded fill (see `rounded_fill`) follows the same rules
  // with its own class: it joins an open rounded batch of its gradient class,
  // or, when solid, rides along in an open solid shape batch below the same
  // FILL_FOLD_AREA (the shape program draws a rounded rect and a rounded
  // clip too, one draw call fewer where rounded rects and other shapes
  // interleave), except a rim piece of a split rounded rect, which the shape
  // program cannot draw (it measures a rounded rect from its quad, the piece,
  // not from the whole quad in `tex`); otherwise it opens a rounded batch.
  // Any other shape shares only an open shape batch of its gradient class
  // (the shader branches on the kind; a bound sampler it never reads costs
  // nothing), so a texture change, a sampling change, a fill or rounded run
  // or a glyph run ends a run. A texture fill (see `texture_fill`) joins an
  // open texture batch of its texture and sampling; one of at least
  // FILL_FOLD_AREA device pixels opens a texture batch otherwise, and a
  // smaller one draws as any other shape (an icon among shapes stays in
  // their batch, as before the class). It never joins the batch before the
  // last. `stencil` is a key too: a batch
  // takes only an instance of its own stencil depth. So is `blend`, the op's
  // fixed-function blend mode: a batch takes only an instance of its own
  // mode, and an instance under any mode but source-over takes no plain or
  // rounded class (it draws through the shape program, which discards where
  // the clip, the coverage or the rounded clip reject a fragment; the lean
  // programs write a zero fragment there, which only source-over and the
  // modes like it leave the target unchanged by). A texture fill takes its
  // class under every mode that keeps the destination at a zero source
  // (`keeps_destination`: source-over and plus among them), as an additive
  // full-window overlay is a common texture draw. A
  // plain or rounded fill that joins neither way tries the batch before the
  // last one (`join_before_last`) before it opens a batch: when that batch is
  // of its program, gradient class, stencil depth and blend mode, the last
  // batch is a quad batch of its blend mode with at most JOIN_SCAN_LIMIT
  // instances, and the fill's device box meets none of theirs, it is drawn
  // before them (held in `pending` until the last batch ends). Painter's
  // order between two draws whose device footprints are disjoint changes no
  // pixel, and no stencil write lies between the two batches (the last one is
  // not a `Clip` batch), so the fill tests the same stencil there.
  fn push(
    &mut self,
    instance: Instance,
    texture: Option<(glow::NativeTexture, TextureSampling)>,
    gradient: Option<GradientClass>,
    stencil: u8,
    blend: BlendMode,
  ) {
    let start = self.len();
    let sealed = self.sealed;
    let last = self.batches.last_mut().filter(|last| !sealed && last.stencil == stencil && last.blend == blend);
    let batch =
      |program| Batch { start, count: 1, program, texture, policy: None, gradient, paint: None, stencil, blend };
    if texture_fill(&instance) && keeps_destination(blend) {
      let joins = last.as_ref().is_some_and(|last| last.program == BatchProgram::Texture && last.texture == texture);
      if joins || device_area(&instance) >= FILL_FOLD_AREA {
        match last {
          Some(last) if joins => last.count += 1,
          _ => self.open(batch(BatchProgram::Texture)),
        }
        self.boxes.push(device_box(&instance));
        self.instances.push(instance);
        return;
      }
    }
    // The two lean classes; an instance is at most one of them, and under a
    // mode other than source-over neither.
    let lean = if blend != BlendMode::SourceOver {
      None
    } else if plain_fill(&instance) {
      Some(BatchProgram::Fill)
    } else if rounded_fill(&instance) {
      Some(BatchProgram::Rounded)
    } else {
      None
    };
    if let Some(own) = lean {
      match last {
        Some(last) if last.program == own && last.gradient == gradient => last.count += 1,
        Some(last)
          if gradient.is_none()
            && last.gradient.is_none()
            && last.program == BatchProgram::Shape
            && device_area(&instance) < FILL_FOLD_AREA
            && !rounded_piece(&instance) =>
        {
          last.count += 1
        }
        _ => {
          if self.join_before_last(&instance, own, gradient, stencil, blend) {
            return;
          }
          self.open(Batch { texture: None, ..batch(own) })
        }
      }
      self.boxes.push(device_box(&instance));
      self.instances.push(instance);
      return;
    }
    match last.filter(|last| last.program == BatchProgram::Shape && last.gradient == gradient) {
      None => self.open(batch(BatchProgram::Shape)),
      Some(last) if texture.is_none() || last.texture == texture => last.count += 1,
      // The shapes before it do not care which sampler is bound.
      Some(last) if last.texture.is_none() => {
        last.texture = texture;
        last.count += 1;
      }
      Some(_) => self.open(batch(BatchProgram::Shape)),
    }
    self.boxes.push(device_box(&instance));
    self.instances.push(instance);
  }

  // Put the lean fill `instance` (of the program `own`, the gradient class
  // `gradient`, at the stencil depth `stencil`, under the blend mode
  // `blend`) into the batch before the last one, in front of the last
  // batch's run, when that changes no pixel (see `push`); false, changing
  // nothing, when it may. Both batches must be of the fill's blend mode: a
  // simplification kept for clarity, not a painter's-order necessity (a
  // fill disjoint from the last batch's run could join before a batch of
  // another mode safely).
  fn join_before_last(
    &mut self,
    instance: &Instance,
    own: BatchProgram,
    gradient: Option<GradientClass>,
    stencil: u8,
    blend: BlendMode,
  ) -> bool {
    let n = self.batches.len();
    if self.sealed || n < 2 {
      return false;
    }
    let (before, after) = self.batches.split_at_mut(n - 1);
    let (prev, last) = (&mut before[n - 2], &mut after[0]);
    let quad = matches!(
      last.program,
      BatchProgram::Fill
        | BatchProgram::Rounded
        | BatchProgram::Texture
        | BatchProgram::Shape
        | BatchProgram::Glyph
        | BatchProgram::Shadow
    );
    if !quad || last.blend != blend {
      return false;
    }
    debug_assert_eq!(last.start + last.count, self.instances.len() + self.pending.len());
    // The stencil compare is defensive: a depth change always emits a `Clip`
    // batch between two quad batches.
    if prev.program != own || prev.gradient != gradient || prev.stencil != stencil || prev.blend != blend {
      return false;
    }
    // A fill or rounded batch directly before a quad batch: the two runs are
    // adjacent.
    debug_assert_eq!(prev.start + prev.count, last.start);
    if last.count > JOIN_SCAN_LIMIT {
      return false;
    }
    let own_box = device_box(instance);
    // An empty box draws nothing and meets nothing: every fragment centre
    // fails the clip test, the clip is a factor, not a discard, and under
    // the premultiplied over blend a zero fragment changes no pixel (a lean
    // fill is always source-over, see `push`). An unbounded box (None) may
    // meet anything. `intersects` is strict: boxes that only share an
    // edge are disjoint, as a sample on that edge falls in exactly one of the
    // two quads (a split's plain pieces share their edges with its rim
    // pieces).
    let meets = |b: &Option<Box2D<f32>>| match (own_box, *b) {
      (Some(a), Some(b)) => !a.is_empty() && !b.is_empty() && a.intersects(&b),
      (Some(a), None) | (None, Some(a)) => !a.is_empty(),
      (None, None) => true,
    };
    let run = last.start - self.pending.len();
    if self.boxes[run..].iter().any(meets) {
      return false;
    }
    self.pending.push((*instance, own_box));
    prev.count += 1;
    last.start += 1;
    true
  }

  // The instances the batches count: the pushed ones and the pending ones.
  fn len(&self) -> usize {
    self.instances.len() + self.pending.len()
  }

  // Put the pending fills in front of the last batch's run, in one splice
  // into `instances` and `boxes` each.
  fn flush(&mut self) {
    if self.pending.is_empty() {
      return;
    }
    let last = self.batches.last().expect("a pending fill waits in front of the last batch");
    let at = last.start - self.pending.len();
    self.instances.splice(at..at, self.pending.iter().map(|(instance, _)| *instance));
    self.boxes.splice(at..at, self.pending.iter().map(|(_, b)| *b));
    self.pending.clear();
  }

  // Append one glyph op's surviving `instances` over the atlas `atlas`
  // (sampled linearly) under `policy`. The run joins the current batch
  // when that batch is a glyph run over the same atlas under the same
  // policy at the same stencil depth and in the same blend mode, whatever
  // either's gradient: the glyph program reads the gradient per instance.
  fn push_glyphs(
    &mut self,
    instances: &[Instance],
    atlas: glow::NativeTexture,
    policy: CoveragePolicy,
    stencil: u8,
    blend: BlendMode,
  ) {
    if instances.is_empty() {
      return;
    }
    let start = self.len();
    let count = instances.len();
    let texture = Some((atlas, TextureSampling::Linear));
    let joins = |last: &Batch| {
      last.program == BatchProgram::Glyph
        && last.texture == texture
        && last.policy == Some(policy)
        && last.stencil == stencil
        && last.blend == blend
    };
    let sealed = self.sealed;
    match self.batches.last_mut().filter(|last| !sealed && joins(last)) {
      Some(last) => last.count += count,
      None => self.open(Batch {
        start,
        count,
        program: BatchProgram::Glyph,
        texture,
        policy: Some(policy),
        gradient: None,
        paint: None,
        stencil,
        blend,
      }),
    }
    self.boxes.extend(instances.iter().map(device_box));
    self.instances.extend_from_slice(instances);
  }

  // Append a paint shader's one `instance` as a batch of its own, sealed
  // after it: the program is the shader's, so nothing before or after it
  // shares its draw.
  fn push_paint(&mut self, instance: Instance, paint: PaintDraw, stencil: u8) {
    let start = self.len();
    self.open(Batch {
      start,
      count: 1,
      program: BatchProgram::Paint,
      texture: None,
      policy: None,
      gradient: None,
      paint: Some(paint),
      stencil,
      blend: BlendMode::SourceOver,
    });
    self.sealed = true;
    self.boxes.push(device_box(&instance));
    self.instances.push(instance);
  }

  // Append one analytic shadow `instance` (`push_shadow`) at the stencil
  // depth `stencil`: it joins an open shadow batch at that depth, else opens
  // one; never a lean or shape batch (their programs have no shadow arm),
  // and no lean fill rides along in it. Always source-over.
  fn push_shadow(&mut self, instance: Instance, stencil: u8) {
    let start = self.len();
    let sealed = self.sealed;
    let joins = |last: &Batch| last.program == BatchProgram::Shadow && last.stencil == stencil;
    match self.batches.last_mut().filter(|last| !sealed && joins(last)) {
      Some(last) => last.count += 1,
      None => self.open(Batch {
        start,
        count: 1,
        program: BatchProgram::Shadow,
        texture: None,
        policy: None,
        gradient: None,
        paint: None,
        stencil,
        blend: BlendMode::SourceOver,
      }),
    }
    self.boxes.push(device_box(&instance));
    self.instances.push(instance);
  }

  // Append one path op's mesh `draw` as a batch of its own: its map,
  // color, clips and source are the mesh program's uniforms, so no other
  // path or quad shares its draw call; it tests the stencil at `stencil`
  // and blends by the draw's mode.
  fn push_mesh(&mut self, draw: MeshDraw, stencil: u8) {
    let start = self.mesh_draws.len();
    self.open(Batch {
      start,
      count: 1,
      program: BatchProgram::Mesh,
      texture: draw.texture,
      policy: None,
      gradient: draw.gradient.as_ref().map(GradientInstance::class),
      paint: None,
      stencil,
      blend: draw.blend,
    });
    self.mesh_draws.push(draw);
  }

  // Append one stencil clip `draw` as a batch of its own. No quad batch
  // takes an instance after it (`push` and `push_glyphs` join only their
  // own programs), so it needs no seal.
  fn push_clip(&mut self, draw: ClipDraw) {
    let start = self.clip_draws.len();
    self.open(Batch {
      start,
      count: 1,
      program: BatchProgram::Clip,
      texture: None,
      policy: None,
      gradient: None,
      paint: None,
      stencil: 0,
      blend: BlendMode::SourceOver,
    });
    self.clip_draws.push(draw);
  }

  // Open `batch` as the current one, which takes instances again, after the
  // pending fills go in front of the run it ends.
  fn open(&mut self, batch: Batch) {
    self.flush();
    self.batches.push(batch);
    self.sealed = false;
  }
}

/// The transform and the clips in effect, as `Save` pushes them.
#[derive(Clone, Copy)]
struct State {
  matrix: Matrix,
  /// Device pixels. Empty (max below min) once two clips are disjoint,
  /// which rejects every draw until the enclosing restore. A rounded clip
  /// and an intersect stencil clip narrow it to their bounds too, so
  /// rejection and the box test hold.
  clip: Box2D<f32>,
  /// The one per-instance rounded clip in effect, if any; a further one
  /// clips through the stencil.
  rounded: Option<RoundedClip>,
  /// The stencil clips in effect: the stencil depth every draw tests
  /// against, 0 for none.
  depth: u8,
  /// The device area every stencil raise of the clips in effect may have
  /// touched, within the target; None while none was made. A restore that
  /// drops the depth resets the stencil over it.
  raised: Option<Box2D<f32>>,
  /// The target, device pixels: the area of a raise whose bounds are
  /// unknown (a corner behind the eye).
  target: Box2D<f32>,
}

/// One entry of the save stack: the state `Save` pushed, and when the save
/// opened a layer, what its restore needs to close it.
struct Saved {
  state: State,
  layer: Option<Open>,
}

/// What a layer does to its content: the alpha, the blend mode
/// (`Layer::blend`), the color matrix, the blur (in device pixels as
/// `masked` and `walk_ops` make it; `open_layer` keeps it in the layer's
/// grid, the device blur over 2^`prescale`, in `Open::effect`), for a
/// backdrop layer the bounds it starts from, in the space of the op that
/// opened it, the levels its content draws prescaled by
/// (`Layer::prescale`, `masked`'s alone), and whether it is a layer even
/// when it changes nothing (`save_isolated_layer`).
#[derive(Clone, Copy)]
struct Effect {
  alpha: f32,
  blend: BlendMode,
  matrix: Option<ColorMatrix>,
  blur: Option<DeviceBlur>,
  backdrop: Option<Rect>,
  prescale: u32,
  isolated: bool,
}

impl Effect {
  // A group's opacity alone.
  fn opacity(alpha: f32) -> Effect {
    Effect {
      alpha,
      blend: BlendMode::SourceOver,
      matrix: None,
      blur: None,
      backdrop: None,
      prescale: 0,
      isolated: false,
    }
  }

  // Whether the layer would composite its content back unchanged: alpha 1,
  // source-over, no matrix, no blur. A backdrop layer then composites the
  // target's own pixels back, which changes nothing either. An isolated
  // one keeps its content's own modes off the target: never an identity
  // (it folds when its content is source-over, `fold_layer`).
  fn is_identity(&self) -> bool {
    !self.isolated
      && self.alpha >= 1.0
      && self.blend == BlendMode::SourceOver
      && self.matrix.is_none()
      && self.blur.is_none()
  }
}

/// `blur`, local units under the map `m`, in device pixels: each sigma
/// times the length of its axis's vector under the map (the 2D part's,
/// so under perspective an approximation, as it is under a rotation, whose
/// device blur stays axis-aligned). None when neither sigma reaches
/// BLUR_SIGMA_MIN: no pass would draw. A sigma that is not finite is zero.
fn device_blur(m: &Matrix, blur: &Blur) -> Option<DeviceBlur> {
  let clean = |s: f32| if s.is_finite() { s.max(0.0) } else { 0.0 };
  let sigma_x = clean(blur.sigma_x * m.m11.hypot(m.m12));
  let sigma_y = clean(blur.sigma_y * m.m21.hypot(m.m22));
  (sigma_x >= BLUR_SIGMA_MIN || sigma_y >= BLUR_SIGMA_MIN).then_some(DeviceBlur { sigma_x, sigma_y, tile: blur.tile })
}

/// An open layer: its `Walked::layers` index, its effect, a backdrop
/// layer's device rect (its bounds under the opening map, cut to the
/// opening clip box), its `LayerBegin` batch, and where its content starts
/// in the instances, the mesh draws and the batches (a clip draw inside is
/// a batch too, which blocks the fold, and bounds nothing).
struct Open {
  index: usize,
  effect: Effect,
  backdrop: Option<Box2D<f32>>,
  begin_batch: usize,
  instances_from: usize,
  meshes_from: usize,
  batches_from: usize,
}

/// An axis-aligned rounded clip, in device pixels: its rect and its corner
/// radii in CSS order, at least one of them non-zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedClip {
  pub rect: Box2D<f32>,
  pub radii: Radii,
}

/// `walk_into` a fresh `Walked`: what the tests read a list's walk from.
#[cfg(any(test, feature = "oplog"))]
pub fn walk(list: &DisplayList, size: ISize, ramps: &mut RampTable) -> Walked {
  let mut out = Walked::default();
  walk_into(list, size, ramps, &mut out);
  out
}

/// The instances a list draws into a target of `size` device pixels, in
/// painter's order, with every op's state applied: the transform stack,
/// the device-space clip, and the rejection of draws that fall outside it.
/// Every stage 1 shape draws: rect and oval fills and strokes, lines with
/// their caps, and texture quads; stage 2 adds rounded rects, one rounded
/// clip in device space, shapes filled with an image, and glyph runs;
/// stage 4 adds gradients and paths, a path as its mesh's device-space
/// triangles (`push_path`); stage 5 draws every quad under a perspective
/// map, its projective row on the instance, and every clip (rect, rounded
/// rect and oval, intersect and difference, under any map, nested to any
/// depth), those the box and the per-instance rounded clip cannot take
/// through the stencil (`clip`). A stroke expands its quad by
/// half the width on every side so it covers the band, which the fragment
/// stage keeps from the quad's local coordinates. There is no hairline
/// rule: a width of zero or below draws nothing, and a width under one
/// device pixel draws thin, covering only some of the MSAA samples it
/// crosses. Every gradient op takes a row of `ramps` for its ramp; past the
/// table's rows it draws its paint's color.
///
/// The walk fills `out`, a `Walked` the caller keeps across draws: it is
/// emptied first (`Walked::recycle`), so its vectors' capacity carries
/// over and a frame does not grow them from nothing.
pub fn walk_into(list: &DisplayList, size: ISize, ramps: &mut RampTable, out: &mut Walked) {
  out.recycle();
  // The target rect, not an infinite one: every instance's clip stays
  // finite (a highp float holds 1e7 but not INFINITY reliably), the
  // rejection culls offscreen content, and the rendertree's "infinite"
  // overflow extents (composite.rs, CLIP_INF) intersect down to the target.
  let target = Box2D::from_size(size.to_f32());
  let mut state = State { matrix: Matrix::identity(), clip: target, rounded: None, depth: 0, raised: None, target };
  let mut stack = Vec::new();
  walk_ops(list.executable(), &mut state, &mut stack, ramps, out);
  // A layer the list left open closes at its end.
  unwind(&mut stack, 0, &mut state, out);
  out.flush();
  out.scissor = scissor(&out.instances, &out.mesh_draws, &out.layers, &out.grid);
  // The folded rect covered the whole target: so does what bounds the
  // executor's clear and draws.
  if out.clear.is_some() {
    out.scissor = Some(target.round_out().to_i32());
  }
}

// The union of `instances`', the mesh draws' and the drawn layers'
// composite device clips, rounded outward to whole pixels; None for none.
// A composite is not among the instances (it lives in its layer), and a
// layer with an empty rect draws none. The content of a prescaled layer
// (`grid`'s ranges) is left out: its clips are in the layer's grid, and its
// composite's device clip bounds what it shows. Every clip is already
// intersected with the target and finite (see `walk`), so the union lies
// inside the target.
fn scissor(
  instances: &[Instance],
  mesh_draws: &[MeshDraw],
  layers: &[Layer],
  grid: &[(Range<usize>, Range<usize>)],
) -> Option<Box2D<i32>> {
  let composites = layers.iter().filter(|l| !l.folded && !l.rect.is_empty()).map(|l| &l.composite.clip);
  let instances = outside_grid(0..instances.len(), grid.iter().map(|g| g.0.clone())).map(|i| &instances[i].clip);
  let meshes = outside_grid(0..mesh_draws.len(), grid.iter().map(|g| g.1.clone())).map(|i| &mesh_draws[i].clip);
  let clips = instances.chain(meshes).chain(composites);
  let union = clips.map(|c| Box2D::new(Point2D::new(c[0], c[1]), Point2D::new(c[2], c[3])));
  union.reduce(|a, b| a.union(&b)).map(|b| b.round_out().to_i32())
}

// The indices of `span` that no range of `covered` holds, in order, by one
// merge pass: `covered` ascending and disjoint (`Walked::grid`'s instance
// or mesh ranges), so the cost is the span's length and the ranges' count.
fn outside_grid(span: Range<usize>, covered: impl Iterator<Item = Range<usize>>) -> impl Iterator<Item = usize> {
  let mut gaps = Vec::new();
  let mut at = span.start;
  for r in covered {
    let (start, end) = (r.start.max(at), r.end.min(span.end));
    if start >= end {
      continue;
    }
    gaps.push(at..start);
    at = end;
  }
  gaps.push(at..span.end.max(at));
  gaps.into_iter().flatten()
}

// The clear color `op` stands for (`Walked::clear`): Some for a plain
// rect fill (no stroke, image, gradient, color filter, mask blur or corner
// radii) whose premultiplied alpha is exactly 1, under source-over, drawn
// as the walk's first draw (nothing emitted before it and no clear taken)
// at the root (no layer open, no stencil clip, no rounded clip), whose
// device rect under an axis-aligned map with no perspective, cut by the
// clip box, covers the whole target (within COVER_TOLERANCE). Its pixels
// are then exactly the clear's: the fill program writes the color at
// coverage 1 wherever the rect covers a sample and the clip box holds the
// fragment, which is every sample of the target, over transparent black at
// alpha 1. A save, a transform or a clip before it changes nothing here as
// long as these hold. None while a test turned the fold off.
fn clear_color(op: &Op, state: &State, stack: &[Saved], out: &Walked) -> Option<[f32; 4]> {
  let Op::DrawRect { rect, radii, color, stroke, source, blend, matrix, mask_blur } = op else {
    return None;
  };
  // `masked`'s own test: NaN blurs nothing.
  let blurred = *mask_blur > 0.0;
  let plain = stroke.is_none()
    && source.is_none()
    && matrix.is_none()
    && *blend == BlendMode::SourceOver
    && !blurred
    && radii.iter().all(|r| *r == 0.0)
    && !rect.is_empty();
  let opaque = color[3] == 1.0 && color.iter().all(|c| c.is_finite());
  let first = out.clear.is_none()
    && out.instances.is_empty()
    && out.pending.is_empty()
    && out.mesh_draws.is_empty()
    && out.clip_draws.is_empty()
    && out.layers.is_empty()
    && out.batches.is_empty();
  let root = state.depth == 0 && state.rounded.is_none() && stack.iter().all(|s| s.layer.is_none());
  if !(plain && opaque && first && root && clear_fold()) {
    return None;
  }
  let m = &state.matrix;
  if m.m12 != 0.0 || m.m21 != 0.0 || m.m14 != 0.0 || m.m24 != 0.0 || m.m44 != 1.0 {
    return None;
  }
  // Under an axis-aligned map the rect's device image is the box of its
  // mapped corners.
  let (x0, x1) = (rect.min_x() * m.m11 + m.m41, rect.max_x() * m.m11 + m.m41);
  let (y0, y1) = (rect.min_y() * m.m22 + m.m42, rect.max_y() * m.m22 + m.m42);
  let device = Box2D::new(Point2D::new(x0.min(x1), y0.min(y1)), Point2D::new(x0.max(x1), y0.max(y1)));
  let covered = device.intersection_unchecked(&state.clip);
  let target = &state.target;
  let covers = covered.min.x <= target.min.x + COVER_TOLERANCE
    && covered.min.y <= target.min.y + COVER_TOLERANCE
    && covered.max.x >= target.max.x - COVER_TOLERANCE
    && covered.max.y >= target.max.y - COVER_TOLERANCE;
  covers.then_some(*color)
}

// One list's ops. A restore pops only what this list saved (a restore with
// nothing saved does nothing, as `oplog::walk` treats it), so a nested
// list with an extra restore cannot pop its parent's save.
fn walk_ops(ops: &[Op], state: &mut State, stack: &mut Vec<Saved>, ramps: &mut RampTable, out: &mut Walked) {
  let base = stack.len();
  let mut rest = ops.iter();
  while let Some(op) = rest.next() {
    // A difference clip over exactly one plain rect fill and its restore
    // is a shadow's casting-box cutout: one shadow instance, no stencil.
    if stack.len() > base && cutout_shadow(op, rest.as_slice(), state, out) {
      rest.next();
      continue;
    }
    match op {
      Op::Save => stack.push(Saved { state: *state, layer: None }),
      Op::SaveLayer { alpha, blend, matrix, blur, isolated } => {
        let blur = blur.as_ref().and_then(|b| device_blur(&state.matrix, b));
        let effect = Effect { blend: *blend, matrix: *matrix, blur, isolated: *isolated, ..Effect::opacity(*alpha) };
        open_layer(effect, state, stack, out)
      }
      Op::SaveBackdropLayer { bounds, alpha, matrix, blur } => {
        let blur = blur.as_ref().and_then(|b| device_blur(&state.matrix, b));
        let effect = Effect { matrix: *matrix, blur, backdrop: Some(*bounds), ..Effect::opacity(*alpha) };
        open_layer(effect, state, stack, out)
      }
      Op::Restore => {
        if stack.len() > base {
          let saved = stack.pop().expect("the stack holds more than this list's base");
          match saved.layer {
            Some(open) => close_layer(saved.state, open, state, out),
            None => {
              restore_stencil(state, &saved.state, out);
              *state = saved.state;
            }
          }
        }
      }
      Op::Translate { x, y } => state.matrix = Matrix::translation(*x, *y, 0.0).then(&state.matrix),
      Op::Scale { x, y } => state.matrix = Matrix::scale(*x, *y, 1.0).then(&state.matrix),
      Op::Transform(m) => state.matrix = m.then(&state.matrix),
      Op::ClipRect { rect, op } => clip(state, rect, ClipGeometry::Rect, *op, out),
      Op::ClipRoundedRect { rect, radii, op, path } => {
        let geometry =
          if radii.iter().all(|r| *r == 0.0) { ClipGeometry::Rect } else { ClipGeometry::Rounded(radii, path) };
        clip(state, rect, geometry, *op, out)
      }
      Op::ClipOval { bounds, op, path } => clip(state, bounds, ClipGeometry::Oval(path), *op, out),
      Op::DrawRect { rect, radii, color, stroke, source, blend, matrix, mask_blur } => {
        // An opaque plain fill over the whole target as the first draw is
        // the target's clear color, no instance.
        if let Some(clear) = clear_color(op, state, stack, out) {
          out.clear = Some(clear);
          continue;
        }
        // A plain fill under a mask blur draws analytically; any other
        // masked rect through a layer blur (`masked`).
        let plain = stroke.is_none() && source.is_none() && *blend == BlendMode::SourceOver && matrix.is_none();
        if plain && *mask_blur > 0.0 {
          push_shadow(state, rect, *radii, *color, *mask_blur, None, out);
          continue;
        }
        let kind = if radii.iter().all(|r| *r == 0.0) { KIND_RECT } else { KIND_ROUNDED_RECT };
        let levels = |state: &State| shape_levels(state, rect, *stroke, source.as_ref());
        masked(*mask_blur, levels, *blend, *matrix, state, stack, out, |state, out, blend| {
          push_shape(state, rect, kind, *radii, *color, *stroke, source.as_ref(), blend, ramps, out)
        })
      }
      Op::DrawOval { bounds, color, stroke, source, blend, matrix, mask_blur } => {
        let levels = |state: &State| shape_levels(state, bounds, *stroke, source.as_ref());
        masked(*mask_blur, levels, *blend, *matrix, state, stack, out, |state, out, blend| {
          push_shape(state, bounds, KIND_OVAL, [0.0; 4], *color, *stroke, source.as_ref(), blend, ramps, out)
        })
      }
      Op::DrawLine { from, to, color, width, cap, gradient, blend, matrix, mask_blur } => {
        let levels = |state: &State| line_levels(state, *from, *to, *width, *cap);
        masked(*mask_blur, levels, *blend, *matrix, state, stack, out, |state, out, blend| {
          push_line(state, *from, *to, *color, *width, *cap, gradient.as_ref(), blend, ramps, out)
        })
      }
      Op::DrawTexture { texture, src, dst, sampling, alpha, blend, matrix } => {
        blended(*blend, *matrix, state, stack, out, |state, out, blend| {
          push_texture(state, texture, src, dst, *sampling, *alpha, blend, out)
        })
      }
      Op::DrawGlyphs { atlas, run, color, policy, gradient, blend } => {
        blended(*blend, None, state, stack, out, |state, out, blend| {
          push_glyphs(state, atlas, run.quads(), &run.bounds(), *color, *policy, gradient.as_ref(), blend, ramps, out)
        })
      }
      Op::DrawShader { rect, shader, params, inputs } => push_paint(state, rect, shader, params, inputs, out),
      Op::DrawPath { path, style, color, source, blend, matrix, mask_blur } => {
        let stroke = match style {
          MeshStyle::Fill => None,
          MeshStyle::Stroke { width, .. } => Some(*width),
        };
        // A path is measured by its control-point box alone.
        let levels = |state: &State| match path.bounds() {
          Some(bounds) => shape_levels(state, &bounds.to_rect(), stroke, source.as_ref()),
          None => 0,
        };
        masked(*mask_blur, levels, *blend, *matrix, state, stack, out, |state, out, blend| {
          push_path(state, path, *style, *color, source.as_ref(), blend, ramps, out)
        })
      }
      Op::DrawList { list, opacity } => {
        // A group faded to nothing draws nothing; NaN draws in full. (A
        // `save_layer` at alpha 0 has no list to skip: `open_layer` culls
        // its content through an empty clip box instead.)
        if *opacity <= 0.0 {
          continue;
        }
        // Below 1 the nested list is a layer, closed as its restore would.
        let layered = *opacity < 1.0;
        let saved = *state;
        if layered {
          open_layer(Effect::opacity(*opacity), state, stack, out);
        }
        // Whatever the nested list leaves on the stack or in the state
        // ends with it, the stencil clips it left in effect and the layers
        // it left open among it.
        let depth = stack.len();
        walk_ops(list.executable(), state, stack, ramps, out);
        unwind(stack, depth, state, out);
        if layered {
          let own = stack.pop().expect("the nested list's layer is on the stack");
          let open = own.layer.expect("the entry the nested list's layer pushed opens a layer");
          close_layer(own.state, open, state, out);
        } else {
          restore_stencil(state, &saved, out);
          *state = saved;
        }
      }
    }
  }
}

// The cutout peephole: true when `op` is a `ClipRect` or `ClipRoundedRect`
// with `ClipOperation::Difference` whose `next` two ops are exactly a plain
// `DrawRect` fill (no stroke, no source, source-over, no color matrix, any
// mask blur, none included) and a `Restore`. The draw is then pushed as one
// analytic shadow carrying the clip's rect and radii as its cutout
// (`push_shadow`; a hard fill at HARD_SHADOW_SIGMA), with no clip draw and
// no change to the state, and the caller consumes the draw op; the
// `Restore` is walked as usual. No op lies between the clip and the draw,
// so both are in the same local space and the cutout is exact under any
// affine map. A hard fill's sigma is HARD_SHADOW_SIGMA over the map's
// larger axis scale (as `device_blur` measures them), a quarter device
// pixel at any scale. False, changing nothing, for anything else: the clip
// then takes its usual path (`clip`). The caller asks only when this list
// has a save to pop: a `Restore` that pops nothing (a nested list's restore
// without its save) does not end the clip's scope, so the stencil takes it.
fn cutout_shadow(op: &Op, next: &[Op], state: &State, out: &mut Walked) -> bool {
  let (cut, cut_radii) = match op {
    Op::ClipRect { rect, op: ClipOperation::Difference } => (rect, [0.0; 4]),
    Op::ClipRoundedRect { rect, radii, op: ClipOperation::Difference, .. } => (rect, *radii),
    _ => return false,
  };
  let [Op::DrawRect { rect, radii, color, stroke: None, source: None, blend, matrix: None, mask_blur }, Op::Restore, ..] =
    next
  else {
    return false;
  };
  if *blend != BlendMode::SourceOver {
    return false;
  }
  let sigma = if *mask_blur > 0.0 {
    *mask_blur
  } else {
    let m = &state.matrix;
    let scale = m.m11.hypot(m.m12).max(m.m21.hypot(m.m22));
    let scale = if scale.is_finite() { scale.max(HARD_SHADOW_SCALE_MIN) } else { 1.0 };
    HARD_SHADOW_SIGMA / scale
  };
  push_shadow(state, rect, *radii, *color, sigma, Some((cut, cut_radii)), out);
  true
}

// One op that takes a paint, drawn by `draw` (given the state, the output
// and the blend mode it pushes at) under the paint's `blend` and color
// filter `matrix`: nothing for Destination, which leaves the target as it
// is; with no matrix, the op at its mode for a fixed-function mode
// (blend.rs `gl_factors`), which its batch sets; for a shader mode, or
// under a matrix whatever the mode, the op drawn source-over inside an
// implicit layer of its own at alpha 1 whose composite applies the matrix
// to the op's color and then blends by the mode (`Layer::blend`), as Skia
// applies a paint's color filter before its blend (`layered`).
fn blended(
  blend: BlendMode,
  matrix: Option<ColorMatrix>,
  state: &mut State,
  stack: &mut Vec<Saved>,
  out: &mut Walked,
  draw: impl FnOnce(&State, &mut Walked, BlendMode),
) {
  if blend == BlendMode::Destination {
    return;
  }
  if matrix.is_none() && gl_factors(blend).is_some() {
    draw(state, out, blend);
    return;
  }
  layered(Effect { blend, matrix, ..Effect::opacity(1.0) }, state, stack, out, draw);
}

// One op that takes a paint under a mask blur of `sigma` (local units, 0 for
// none) and does not draw as an analytic shadow (`push_shadow`: a plain
// rect or rounded rect fill): an oval, a line, a path, a stroked rect, a
// rect with a source, a blend other than source-over or a color matrix.
// With no blur, `blended`. With one, the op drawn hard and source-over
// inside an implicit layer at alpha 1 (`layered`) whose pixels run through
// a `Decal` gaussian of the sigma on both axes (scaled to device pixels as
// a layer's blur is, `device_blur`) and whose composite then applies the
// paint's matrix and blends by its mode: one layer for the blur and the
// blend, the blur first. Blurring the hard op's layer is the convolution a
// mask filter runs on its coverage. The layer's rect is the op's device box
// grown by the blur's reach (`close_layer`), and it never folds. A blur
// that would halve its content L times first (blur.rs `blur_levels`) draws
// the op prescaled instead (`Layer::prescale`, `open_layer`): straight into
// a grid of device pixels over 2^L, whose blur is the device blur over 2^L,
// as Skia and Impeller draw a large blur's input. A halving is a box filter
// of the same grid, so the picture is the same up to the resolve's rounding
// while the op's measured extents span enough grid pixels: L is capped by
// `levels`, which the op computes from the state only when the blur draws
// (`shape_levels`, `line_levels`, `feature_levels`): a stroke's device
// width, a line's width and its length with its caps (at least
// PRESCALE_STROKE_MIN grid pixels), a rect's, oval's or rounded rect's
// box's narrower width under the map, a path fill's control-point box's
// (at least PRESCALE_FILL_MIN), each under the map's Jacobian at the box's
// corners (exact under rotation, scale and skew, and under perspective
// where the device scale is least), and
// the op's device box within the clip box, against the op's own minimum (a
// clip strip under a grid pixel holds no pixel center to draw on). A path
// fill's thin parts inside a wide box are not measured. An op with an image
// source is not prescaled: at 1/2^L it would be point-sampled with no
// mipmaps where the full-resolution draw and the halvings box-filter it;
// nor is a box with a corner behind the eye. anvil has no hairline (every
// width is the op's own in local units under the map, `walk`), so no width
// is fixed in device pixels. Nothing for Destination; a sigma whose device
// blur no pass would draw (below BLUR_SIGMA_MIN) draws the op hard, as
// `blended`.
#[allow(clippy::too_many_arguments)]
fn masked(
  sigma: f32,
  levels: impl FnOnce(&State) -> u32,
  blend: BlendMode,
  matrix: Option<ColorMatrix>,
  state: &mut State,
  stack: &mut Vec<Saved>,
  out: &mut Walked,
  draw: impl FnOnce(&State, &mut Walked, BlendMode),
) {
  let mask = Blur { sigma_x: sigma, sigma_y: sigma, tile: TileMode::Decal };
  let blur = if sigma > 0.0 { device_blur(&state.matrix, &mask) } else { None };
  let Some(blur) = blur else {
    blended(blend, matrix, state, stack, out, draw);
    return;
  };
  if blend == BlendMode::Destination {
    return;
  }
  let prescale = blur_levels(blur.sigma_x, blur.sigma_y);
  let prescale = if prescale > 0 { prescale.min(levels(state)) } else { 0 };
  layered(Effect { blend, matrix, blur: Some(blur), prescale, ..Effect::opacity(1.0) }, state, stack, out, draw);
}

// The most levels an op may draw prescaled by under `state` (`masked`):
// floor(log2(feature / `minimum`)), at least 0, the feature being the
// smaller of the op's narrowest device extent and the smaller side of its
// local box `local`'s device bounds within the clip box. The extent is
// `measure` of the map's local-to-device Jacobian (the images of the local
// x and y unit vectors, `jacobian`), taken at each corner of `local` and
// the narrowest kept: under perspective the device scale changes over the
// box, falling like 1 / w'^2 along the w' gradient, and a corner is where
// it is least. 0 when a corner lies at or behind the eye, when the box
// misses the clip, or for a feature that is not finite.
fn feature_levels(state: &State, local: &Rect, measure: impl Fn([f32; 2], [f32; 2]) -> f32, minimum: f32) -> u32 {
  let m = &state.matrix;
  let corners =
    [local.min(), Point::new(local.max_x(), local.min_y()), local.max(), Point::new(local.min_x(), local.max_y())];
  let mut extent = f32::INFINITY;
  for c in corners {
    let Some((a, b)) = jacobian(m, c) else { return 0 };
    extent = extent.min(measure(a, b));
  }
  let Some(device) = Projective::from_matrix(m).bounds(local) else { return 0 };
  let clipped = device.intersection_unchecked(&state.clip);
  if clipped.is_empty() {
    return 0;
  }
  let feature = extent.min(clipped.width()).min(clipped.height());
  let ratio = feature / minimum;
  if ratio.is_finite() && ratio >= 1.0 {
    ratio.log2().floor() as u32
  } else {
    0
  }
}

// The Jacobian of `m`'s map from local to device pixels at the local point
// `p`: the images of the local x and y unit vectors there. In euclid's
// row-vector convention x' = x m11 + y m21 + m41, y' = x m12 + y m22 + m42,
// w' = x m14 + y m24 + m44 and the device point is (X, Y) = (x', y') / w',
// so d(X, Y)/dx = (m11 - X m14, m12 - Y m14) / w' and d(X, Y)/dy = (m21 - X
// m24, m22 - Y m24) / w'. None at or behind the eye (w' <= 0).
fn jacobian(m: &Matrix, p: Point) -> Option<([f32; 2], [f32; 2])> {
  let w = p.x * m.m14 + p.y * m.m24 + m.m44;
  if w.is_nan() || w <= 0.0 {
    return None;
  }
  let x = (p.x * m.m11 + p.y * m.m21 + m.m41) / w;
  let y = (p.x * m.m12 + p.y * m.m22 + m.m42) / w;
  let a = [(m.m11 - x * m.m14) / w, (m.m12 - y * m.m14) / w];
  let b = [(m.m21 - x * m.m24) / w, (m.m22 - y * m.m24) / w];
  Some((a, b))
}

// The smallest singular value of the linear map with columns `a` and `b`
// (`jacobian`): the least a unit length becomes in any direction, so a
// stroke of width s is at least s times it wide on the device under any
// rotation, scale or skew. |det| over the largest singular value, which is
// sqrt((S + sqrt((|a|^2 - |b|^2)^2 + 4 (a.b)^2)) / 2), S = |a|^2 + |b|^2.
fn smallest_scale(a: [f32; 2], b: [f32; 2]) -> f32 {
  let (aa, bb, ab) = (a[0] * a[0] + a[1] * a[1], b[0] * b[0] + b[1] * b[1], a[0] * b[0] + a[1] * b[1]);
  let det = (a[0] * b[1] - a[1] * b[0]).abs();
  let largest = ((aa + bb + ((aa - bb) * (aa - bb) + 4.0 * ab * ab).sqrt()) * 0.5).sqrt();
  if largest > 0.0 {
    det / largest
  } else {
    0.0
  }
}

// The narrower of the two widths of the parallelogram a local `w` x `h`
// rect becomes under the linear map with columns `a` and `b`: the distance
// between its sides along `a` is its area over their length, w h |det| /
// (w |a|) = h |det| / |a|, and between the others w |det| / |b|. Exact
// under any rotation, scale or skew.
fn parallelogram_width(a: [f32; 2], b: [f32; 2], w: f32, h: f32) -> f32 {
  let det = (a[0] * b[1] - a[1] * b[0]).abs();
  let (la, lb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
  if la > 0.0 && lb > 0.0 {
    (h * det / la).min(w * det / lb)
  } else {
    0.0
  }
}

// The prescale cap of a rect, rounded rect, oval or path of local box
// `bounds` (`feature_levels`): stroked, its local width times the map's
// smallest scale (`smallest_scale`) over its box grown by half the width,
// at least PRESCALE_STROKE_MIN; filled, the narrower width of the
// parallelogram its box becomes (`parallelogram_width`), at least
// PRESCALE_FILL_MIN. 0 for an image `source`.
fn shape_levels(state: &State, bounds: &Rect, stroke: Option<f32>, source: Option<&Source>) -> u32 {
  if matches!(source, Some(Source::Image(_))) {
    return 0;
  }
  match stroke {
    Some(width) => {
      let local = bounds.inflate(width * 0.5, width * 0.5);
      feature_levels(state, &local, |a, b| width * smallest_scale(a, b), PRESCALE_STROKE_MIN)
    }
    None => {
      let (w, h) = (bounds.width(), bounds.height());
      feature_levels(state, bounds, |a, b| parallelogram_width(a, b, w, h), PRESCALE_FILL_MIN)
    }
  }
}

// The prescale cap of a line (`feature_levels`): the smaller of its width
// and its length with its caps' extension (`push_line`), times the map's
// smallest scale (`smallest_scale`), over the endpoints' box grown by half
// the width, at least PRESCALE_STROKE_MIN.
fn line_levels(state: &State, from: Point, to: Point, width: f32, cap: StrokeCap) -> u32 {
  let ext = match cap {
    StrokeCap::Butt => 0.0,
    StrokeCap::Square | StrokeCap::Round => width,
  };
  let extent = width.min((to - from).length() + ext);
  let half = width * 0.5;
  let local = Rect::from_points([from, to]).inflate(half, half);
  feature_levels(state, &local, |a, b| extent * smallest_scale(a, b), PRESCALE_STROKE_MIN)
}

// The op `draw` pushes (at source-over) inside an implicit layer of its own
// with `effect`, which is never the identity (`blended`'s shader mode or
// matrix, `masked`'s blur). The layer's rect is the op's device box, grown
// by a blur's reach (`close_layer`). An op that pushes nothing (culled by
// the clip, transparent, of zero width) opens no layer: its markers and its
// table entry are taken back and the batch it found open takes instances
// again, so it neither emits markers nor splits the lean run around it. The
// walk's placement is each push function's own, so the check is on what the
// op pushed, not a second copy of the clip test.
fn layered(
  effect: Effect,
  state: &mut State,
  stack: &mut Vec<Saved>,
  out: &mut Walked,
  draw: impl FnOnce(&State, &mut Walked, BlendMode),
) {
  let sealed = out.sealed;
  open_layer(effect, state, stack, out);
  draw(state, out, BlendMode::SourceOver);
  let own = stack.pop().expect("the implicit layer is on the stack");
  let open = own.layer.expect("the implicit layer's entry opens a layer");
  if out.batches.len() == open.begin_batch + 1 {
    // Nothing drawn: the `LayerBegin` is the last batch and the entry the
    // last layer. `open` flushed the pending fills, which changes no run.
    out.batches.pop();
    out.layers.pop();
    out.sealed = sealed;
    *state = own.state;
    return;
  }
  close_layer(own.state, open, state, out);
}

// Pop the save stack down to `base`, closing every layer an entry above it
// opened (a plain entry needs nothing: the caller restores the state it
// returns to, and a layer's close restores its opening state).
fn unwind(stack: &mut Vec<Saved>, base: usize, state: &mut State, out: &mut Walked) {
  while stack.len() > base {
    let saved = stack.pop().expect("the stack holds more than the base");
    if let Some(open) = saved.layer {
      close_layer(saved.state, open, state, out);
    }
  }
}

// Open a layer with `effect` over `state`: the state saved with the
// layer's bookkeeping, a `LayerBegin` batch, a placeholder table entry
// (filled at the close), and the inner state. The clip box stays: it cuts
// the content and bounds the layer. The rounded clip and the stencil clips
// apply at the composite, not inside (a group is clipped after its effect,
// as CSS clips), so the layer's own stencil starts at zero. A backdrop
// layer's device rect is known here: its bounds under the map
// (`Projective::bounds`), the clip box for a corner behind the eye, cut to
// the clip box (which lies within the target). At alpha 0 (a group faded
// to nothing, as a nested list at opacity 0 is skipped in `walk_ops`; under
// a mode that clears the destination it still composites), and under
// Destination at any alpha, no
// layer opens: a plain save whose inner clip box is empty, so every draw
// inside is culled, and the matching restore pops it as a plain save. An
// effect that changes nothing (`Effect::is_identity`, a backdrop with no
// blur, no matrix and alpha 1 among it) opens no layer either: a plain
// save. A prescaled layer (`Effect::prescale` L above 0, `masked`) draws
// its content in its own pixel grid, device pixels over k = 2^L: the inner
// state's map is followed by a uniform scale by 1/k about the device
// origin (under perspective, of the projected point), its clip box and its
// target are the opening ones over k, fractional (`to_grid`), and the
// layer's blur is the device blur over k.
fn open_layer(effect: Effect, state: &mut State, stack: &mut Vec<Saved>, out: &mut Walked) {
  let draws_nothing = effect.alpha <= 0.0 && keeps_destination(effect.blend);
  if draws_nothing || effect.blend == BlendMode::Destination {
    stack.push(Saved { state: *state, layer: None });
    state.clip = Box2D::zero();
    return;
  }
  if effect.is_identity() {
    stack.push(Saved { state: *state, layer: None });
    return;
  }
  let backdrop = effect.backdrop.map(|bounds| {
    let device = Projective::from_matrix(&state.matrix).bounds(&bounds).unwrap_or(state.clip);
    device.intersection_unchecked(&state.clip)
  });
  debug_assert!(effect.prescale == 0 || backdrop.is_none(), "a backdrop layer is never prescaled");
  let prescale = effect.prescale;
  let effect = Effect {
    blur: effect.blur.map(|b| {
      let (sigma_x, sigma_y) = level_sigmas(b.sigma_x, b.sigma_y, prescale);
      DeviceBlur { sigma_x, sigma_y, ..b }
    }),
    ..effect
  };
  let index = out.layers.len();
  out.open(Batch {
    start: index,
    count: 0,
    program: BatchProgram::LayerBegin,
    texture: None,
    policy: None,
    gradient: None,
    paint: None,
    stencil: 0,
    blend: BlendMode::SourceOver,
  });
  let begin_batch = out.batches.len() - 1;
  let zeroed = clip_quad(&Projective::from_matrix(&Matrix::identity()), &Rect::zero(), [0.0; 4]);
  out.layers.push(Layer {
    rect: Box2D::zero(),
    drawn: Box2D::zero(),
    prescale,
    composite: zeroed,
    stencil: 0,
    folded: false,
    blend: effect.blend,
    backdrop: backdrop.is_some(),
    blur: effect.blur,
    matrix: effect.matrix,
    clamp: None,
  });
  // `open` flushed the pending fills: the content's instances start here.
  let open = Open {
    index,
    effect,
    backdrop,
    begin_batch,
    instances_from: out.instances.len(),
    meshes_from: out.mesh_draws.len(),
    batches_from: begin_batch + 1,
  };
  stack.push(Saved { state: *state, layer: Some(open) });
  state.rounded = None;
  state.depth = 0;
  state.raised = None;
  if prescale > 0 {
    let s = grid_scale(prescale);
    state.matrix = state.matrix.then(&Matrix::scale(s, s, 1.0));
    // Fractional: the clip box is tested per fragment at pixel centers, so
    // clip / k cuts the content where the device clip would, to within the
    // grid's pixel-center test, with no whole grid pixel past its edge.
    state.clip = to_grid(state.clip, prescale);
    state.target = to_grid(state.target, prescale);
  }
}

// The scale from device pixels to the grid of a layer prescaled `prescale`
// levels: 1 / 2^prescale, a halving per level (as blur.rs `level_sigmas`
// scales a sigma).
fn grid_scale(prescale: u32) -> f32 {
  0.5f32.powi(prescale as i32)
}

// The device box `b` in the grid of a layer prescaled `prescale` levels:
// over 2^prescale, not rounded (an empty box stays empty); `b` itself at 0.
fn to_grid(b: Box2D<f32>, prescale: u32) -> Box2D<f32> {
  if prescale == 0 {
    return b;
  }
  let s = grid_scale(prescale);
  b.scale(s, s)
}

// Close the layer `open`, opened over `popped`, and restore `popped` into
// `state`. No stencil reset: whatever the content left raised is in the
// layer's own stencil, which is thrown away, and the target's was never
// touched by the content. The layer's rect is its content's device boxes
// (an instance's `device_box`, the clip box for one behind the eye; a mesh
// draw's bounds under its map within its clip; a drawn inner layer's rect)
// and a backdrop layer's own rect, inflated under a blur by its reach per
// axis (`blur_reach`), as Skia outsets a blur's output bounds, cut to the
// opening clip box, rounded out to whole pixels within the target. Under
// `Decal` the content draws nothing in the margin, so the blur falls off to
// transparent there; under `Clamp` the first pass clamps its reads to the
// content's own rect (`Layer::clamp`), so the edge color extends into the
// margin. A backdrop layer is never inflated: it blurs the pixels under its
// rect and clamps at its edge, whichever the tile mode. Then either the alpha folds into the content (`fold_layer`)
// and no layer draws, or the entry takes its rect and composite and a
// `LayerEnd` batch closes it.
//
// A prescaled layer (`Layer::prescale` L, k = 2^L, `open_layer`) does all
// of that in its grid: the content's boxes are there, inflated by the
// reach of its blur there (the device blur over k), cut to the opening clip
// box in the grid (`to_grid`, fractional), rounded out, cut to the target
// in the grid rounded out (the storage is whole pixels): that is `drawn`.
// An enclosing layer's union leaves a prescaled layer's content out
// (`Walked::grid`: its boxes are in the grid); the inner layer's `rect`
// enters it instead.
// Its `rect` is `drawn` times k cut to the opening clip box and target,
// rounded out, and its composite's rows map a device point x to the grid
// first (x / k), so a `rect` the clip cut samples the texels it covers.
// For every other layer `drawn` is `rect`.
fn close_layer(popped: State, open: Open, state: &mut State, out: &mut Walked) {
  out.flush();
  let prescale = open.effect.prescale;
  let clip = to_grid(popped.clip, prescale);
  let target = to_grid(popped.target, prescale).round_out();
  // The content drawn in this layer's own space: every instance and mesh
  // draw since the open but a prescaled inner layer's (`Walked::grid`).
  let grid = &out.grid[out.grid.partition_point(|(i, m)| i.end <= open.instances_from && m.end <= open.meshes_from)..];
  let instances = outside_grid(open.instances_from..out.instances.len(), grid.iter().map(|g| g.0.clone()));
  let meshes = outside_grid(open.meshes_from..out.mesh_draws.len(), grid.iter().map(|g| g.1.clone()));
  let instance_boxes = instances.map(|i| out.boxes[i].unwrap_or(clip));
  let mesh_boxes = meshes.map(|i| &out.mesh_draws[i]).map(|d| {
    let [x0, y0, x1, y1] = d.clip;
    let bounds = d.map.bounds(&d.mesh.bounds.to_rect()).unwrap_or(clip);
    bounds.intersection_unchecked(&Box2D::new(Point2D::new(x0, y0), Point2D::new(x1, y1)))
  });
  let inner = out.layers[open.index + 1..].iter().filter(|l| !l.folded && !l.rect.is_empty()).map(|l| l.rect.to_f32());
  let union = instance_boxes
    .chain(mesh_boxes)
    .chain(inner)
    .chain(open.backdrop)
    .filter(|b| !b.is_empty())
    .reduce(|a, b| a.union(&b));
  // The content's rect, whole pixels within the clip box and the target
  // (the grid's, for a prescaled layer).
  let whole = |u: Box2D<f32>| {
    let r = u.intersection_unchecked(&clip).round_out().intersection_unchecked(&target);
    (!r.is_empty()).then(|| r.to_i32())
  };
  let inflated = open.effect.blur.filter(|_| open.backdrop.is_none());
  let clamp = inflated.filter(|b| b.tile == TileMode::Clamp).and_then(|_| union.and_then(whole));
  debug_assert!(prescale == 0 || clamp.is_none(), "a prescaled layer blurs `Decal` (`masked`)");
  let union = match inflated {
    Some(b) => union.map(|u| u.inflate(blur_reach(b.sigma_x), blur_reach(b.sigma_y))),
    None => union,
  };
  let drawn = union.and_then(whole).unwrap_or(Box2D::zero());
  // The scale from the grid to device pixels: k = 2^L, 1 for no prescale.
  let k = 1.0 / grid_scale(prescale);
  let rect = if prescale == 0 {
    drawn
  } else {
    let device = drawn.to_f32().scale(k, k).intersection_unchecked(&popped.clip).round_out();
    let r = device.intersection_unchecked(&popped.target);
    if r.is_empty() {
      Box2D::zero()
    } else {
      r.to_i32()
    }
  };
  let drawn = if rect.is_empty() { Box2D::zero() } else { drawn };
  if fold_layer(&popped, &open, out) {
    *state = popped;
    return;
  }
  if prescale > 0 {
    out.grid.push((open.instances_from..out.instances.len(), open.meshes_from..out.mesh_draws.len()));
  }
  let (ox, oy) = (drawn.min.x as f32, drawn.min.y as f32);
  let (w, h) = (drawn.width() as f32, drawn.height() as f32);
  // The one place the layer's orientation is decided. The layer is drawn
  // with the target's clip-space mapping (device y down, logical (0, 0) at
  // clip y = +1), so its top row, grid y = oy, lands at GL window y = H,
  // the LAST texel row, and texel row 0 is its bottom, as GL counts rows:
  // u = (x / k - ox) / W, v = 1 - (y / k - oy) / H over the composite's
  // device space (its local space under the identity map), (ox, oy) and
  // W x H the origin and the size of `drawn` (`rect` for k = 1). An empty
  // rect draws no composite; its rows stay zero.
  let u = |x: f32| (x / k - ox) / w;
  let v = |y: f32| 1.0 - (y / k - oy) / h;
  let rows =
    if rect.is_empty() { [[0.0; 3]; 2] } else { [[1.0 / (k * w), 0.0, -ox / w], [0.0, -1.0 / (k * h), 1.0 + oy / h]] };
  // The corner texels, (u, v) at the top-left and the bottom-right: [0, 1,
  // 1, 0] unless the clip cut a prescaled layer's rect.
  let (x0, y0, x1, y1) = (rect.min.x as f32, rect.min.y as f32, rect.max.x as f32, rect.max.y as f32);
  let tex = if rect.is_empty() { [0.0, 1.0, 1.0, 0.0] } else { [u(x0), v(y0), u(x1), v(y1)] };
  let quad = Quad {
    rect: rect.to_f32().to_rect(),
    kind: KIND_RECT + KIND_TEXTURED,
    stroke: 0.0,
    // The texel is premultiplied: the alpha in all four channels fades it.
    color: [open.effect.alpha; 4],
    tex,
    radii: [0.0; 4],
    rows: texel_rows(rows),
  };
  let identity = Projective::from_matrix(&Matrix::identity());
  let composite = instance_under(popped.rounded, &identity, box_array(&popped.clip), quad);
  out.layers[open.index] = Layer { rect, drawn, composite, stencil: popped.depth, clamp, ..out.layers[open.index] };
  out.open(Batch {
    start: open.index,
    count: 0,
    program: BatchProgram::LayerEnd,
    texture: None,
    policy: None,
    gradient: None,
    paint: None,
    stencil: popped.depth,
    blend: BlendMode::SourceOver,
  });
  *state = popped;
}

// The alpha fold: when the layer `open` (opened over `popped`) is a
// source-over one (a shader-mode layer composites against the destination,
// which no color can fold) with no blur, color matrix or backdrop (each
// reads the layer's pixels as a whole) and holds only source-over quad
// batches (an analytic shadow's among them: a quad whose box is its blur's
// reach; no mesh, paint or clip draw, no inner layer that did not fold itself, no
// fixed-function mode other than source-over, which would blend with the
// target where it blended with the layer's transparent pixels), at most
// FOLD_SCAN_LIMIT instances whose device boxes are
// pairwise disjoint, under no rounded clip, its alpha multiplies into its
// instances' colors (all four channels of a premultiplied one, the alpha
// alone of a glyph's straight one), its batches take the opening stencil
// depth (they were recorded at 0, with no clip draw inside), and its
// `LayerBegin` batch goes; true when it folded. Exact: in painter's order,
// draws over disjoint footprints are a sum of non-overlapping
// premultiplied colors, and (sum) * alpha is the sum of (each * alpha). An
// empty box draws nothing and meets nothing; a box behind the eye (None)
// meets everything, so it folds only alone. False, changing nothing,
// otherwise.
fn fold_layer(popped: &State, open: &Open, out: &mut Walked) -> bool {
  let effect = &open.effect;
  let effects = effect.blur.is_some() || effect.matrix.is_some() || open.backdrop.is_some();
  if effect.blend != BlendMode::SourceOver || effects || popped.rounded.is_some() {
    return false;
  }
  let quads = out.batches[open.batches_from..].iter().all(|b| {
    let quad = matches!(
      b.program,
      BatchProgram::Fill
        | BatchProgram::Rounded
        | BatchProgram::Texture
        | BatchProgram::Shape
        | BatchProgram::Glyph
        | BatchProgram::Shadow
    );
    quad && b.blend == BlendMode::SourceOver
  });
  let boxes = &out.boxes[open.instances_from..];
  if !quads || boxes.len() > FOLD_SCAN_LIMIT {
    return false;
  }
  let meets = |a: &Option<Box2D<f32>>, b: &Option<Box2D<f32>>| match (a, b) {
    (Some(a), Some(b)) => !a.is_empty() && !b.is_empty() && a.intersects(b),
    (Some(a), None) | (None, Some(a)) => !a.is_empty(),
    (None, None) => true,
  };
  for (i, a) in boxes.iter().enumerate() {
    if boxes[i + 1..].iter().any(|b| meets(a, b)) {
      return false;
    }
  }
  let alpha = effect.alpha;
  for instance in &mut out.instances[open.instances_from..] {
    if instance.offset_kind_stroke[2] == KIND_GLYPH {
      instance.color[3] *= alpha;
    } else {
      instance.color = instance.color.map(|c| c * alpha);
    }
  }
  for batch in &mut out.batches[open.batches_from..] {
    batch.stencil = popped.depth;
  }
  // No index into the instances, meshes, clips or layers shifts; only the
  // later batches' positions do, which nothing stores.
  out.batches.remove(open.begin_batch);
  // The content's first batch now follows the batch before the layer: one
  // draw when both draw alike (the same program, gradient class, stencil,
  // texture, policy and blend mode; a quad batch's run is then adjacent to
  // its own).
  let at = open.begin_batch;
  if at > 0 && at < out.batches.len() {
    let (before, after) = out.batches.split_at_mut(at);
    let (prev, first) = (&mut before[at - 1], &after[0]);
    let alike = prev.program == first.program
      && prev.gradient == first.gradient
      && prev.stencil == first.stencil
      && prev.texture == first.texture
      && prev.policy == first.policy
      && prev.blend == first.blend;
    if alike {
      debug_assert_eq!(prev.start + prev.count, first.start);
      prev.count += first.count;
      out.batches.remove(at);
    }
  }
  out.layers[open.index].folded = true;
  true
}

/// A map from a draw's local space to device pixels as the instance
/// carries it: the 3x3 of a `Matrix` with z = 0, in euclid's row-vector
/// convention, x' = x * m11 + y * m21 + m41, y' = x * m12 + y * m22 + m42,
/// w' = x * m14 + y * m24 + m44, and the device point (x' / w', y' / w').
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projective {
  /// m11, m12, m21, m22.
  pub linear: [f32; 4],
  /// m41, m42.
  pub offset: [f32; 2],
  /// m14, m24, m44: [0, 0, 1] for a 2D map.
  pub persp: [f32; 3],
}

impl Projective {
  /// The map `m` takes the z = 0 plane through.
  pub fn from_matrix(m: &Matrix) -> Projective {
    Projective { linear: [m.m11, m.m12, m.m21, m.m22], offset: [m.m41, m.m42], persp: [m.m14, m.m24, m.m44] }
  }

  /// Whether the map is 2D: w' is 1 everywhere.
  pub fn is_affine(&self) -> bool {
    self.persp == [0.0, 0.0, 1.0]
  }

  // Whether the map keeps a rect axis-aligned: 2D, no rotation or skew.
  fn is_axis_aligned(&self) -> bool {
    self.is_affine() && self.linear[1] == 0.0 && self.linear[2] == 0.0
  }

  /// The device point `p` maps to; None when it lies at or behind the
  /// eye (w' <= 0).
  pub fn project(&self, p: Point) -> Option<Point> {
    let [m11, m12, m21, m22] = self.linear;
    let x = p.x * m11 + p.y * m21 + self.offset[0];
    let y = p.x * m12 + p.y * m22 + self.offset[1];
    if self.is_affine() {
      return Some(Point::new(x, y));
    }
    let [p1, p2, p3] = self.persp;
    let w = p.x * p1 + p.y * p2 + p3;
    // A NaN w' has no device point either.
    if w <= 0.0 || w.is_nan() {
      return None;
    }
    Some(Point::new(x / w, y / w))
  }

  /// The device box of `rect`'s four projected corners; None when any
  /// corner lies at or behind the eye. w' is affine in (x, y), so all of
  /// the rect is in front of the eye exactly when its corners are.
  pub fn bounds(&self, rect: &Rect) -> Option<Box2D<f32>> {
    let corners = [
      rect.origin,
      Point::new(rect.max_x(), rect.min_y()),
      Point::new(rect.min_x(), rect.max_y()),
      Point::new(rect.max_x(), rect.max_y()),
    ];
    let mut projected = [Point::zero(); 4];
    for (out, corner) in projected.iter_mut().zip(corners) {
      *out = self.project(corner)?;
    }
    Some(Box2D::from_points(projected))
  }

  // The 2D part of the map: exact for a 2D map, and under perspective the
  // linear part a mesh's scale bucket reads.
  fn affine_part(&self) -> Transform2D<f32> {
    let [m11, m12, m21, m22] = self.linear;
    Transform2D::new(m11, m12, m21, m22, self.offset[0], self.offset[1])
  }
}

/// The deepest the stencil counts: an 8-bit stencil buffer, every target's
/// (DEPTH24_STENCIL8).
const MAX_STENCIL_DEPTH: u8 = u8::MAX;

/// A clip op's shape: a plain rect, a rounded rect with its (clamped,
/// local) radii, or an oval in its bounds; the rounded rect and the oval
/// with the op's path slot, which their geometry is built into once, so a
/// retained list keeps the path, its mesh cache and its GPU buffers.
#[derive(Clone, Copy)]
enum ClipGeometry<'a> {
  Rect,
  Rounded(&'a Radii, &'a OnceLock<Path>),
  Oval(&'a OnceLock<Path>),
}

// A clip to `rect` (`geometry` in it) combined by `op` with the clips in
// effect, the first of these that takes it:
//   1. an intersect of a plain rect under an axis-aligned map: the device
//      box;
//   2. an intersect of a rounded rect under an axis-aligned uniform-scale
//      map with no rounded clip in effect: the box and the per-instance
//      rounded clip (`clip_rounded`);
//   3. anything else: a stencil clip (`clip_stencil`).
fn clip(state: &mut State, rect: &Rect, geometry: ClipGeometry, op: ClipOperation, out: &mut Walked) {
  let p = Projective::from_matrix(&state.matrix);
  if op == ClipOperation::Intersect && p.is_axis_aligned() {
    match geometry {
      ClipGeometry::Rect => {
        // A 2D map: every corner is in front of the eye.
        if let Some(device) = p.bounds(rect) {
          state.clip = state.clip.intersection_unchecked(&device);
        }
        return;
      }
      // False when the scale is not uniform: the stencil takes it.
      ClipGeometry::Rounded(radii, _) if state.rounded.is_none() && clip_rounded(state, &p, rect, radii) => return,
      _ => {}
    }
  }
  clip_stencil(state, &p, rect, geometry, op, out);
}

// An intersect clip to `rect` with the corner `radii` (local, CSS order,
// clamped) under the axis-aligned map `p`, as the per-instance rounded clip
// in device space: the device box narrows the clip box, the device radii
// ride on the instances. False, changing nothing, when the map's two axis
// scales differ: the corners would be elliptical in device space, which the
// stencil takes.
fn clip_rounded(state: &mut State, p: &Projective, rect: &Rect, radii: &Radii) -> bool {
  let [m11, _, _, m22] = p.linear;
  let (sx, sy) = (m11.abs(), m22.abs());
  if (sx - sy).abs() > UNIFORM_SCALE_EPSILON {
    return false;
  }
  // A 2D map: every corner is in front of the eye.
  let Some(device) = p.bounds(rect) else { return false };
  state.clip = state.clip.intersection_unchecked(&device);
  let scale = sx.min(sy);
  let [tl, tr, br, bl] = radii.map(|r| r * scale);
  // A mirrored axis swaps the corners: local top-left lands on device
  // top-right under a negative x scale, on bottom-left under a negative y.
  let [tl, tr, br, bl] = if m11 < 0.0 { [tr, tl, bl, br] } else { [tl, tr, br, bl] };
  let device_radii = if m22 < 0.0 { [bl, br, tr, tl] } else { [tl, tr, br, bl] };
  if device_radii.iter().any(|r| *r > 0.0) {
    state.rounded = Some(RoundedClip { rect: device, radii: device_radii });
  }
  true
}

// A clip to `rect` (`geometry` in it) under `p` through the stencil. An
// intersect raises its shape where the stencil holds the depth, and an
// intersect also narrows the box to the shape's projected bounds when
// they exist (a corner behind the eye leaves the box as it was: the
// shape still draws, homogeneously, and the GPU clips it). A difference
// raises the box, then lowers its shape back where the box raised: outside
// the shape the stencil reads the new depth, inside it the old one, which
// a draw at the new depth rejects; it never narrows the box. Either way the
// depth then counts one more. A shape that covers nothing (a map that
// collapses it, an empty rounded rect or oval) keeps nothing under an
// intersect and cuts nothing under a difference. Nothing is raised once
// the box is empty (every draw is rejected anyway), an intersect whose
// bounds empty the box among it, or past MAX_STENCIL_DEPTH, where an
// intersect degrades to its box and a difference is dropped, warned once.
fn clip_stencil(
  state: &mut State,
  p: &Projective,
  rect: &Rect,
  geometry: ClipGeometry,
  op: ClipOperation,
  out: &mut Walked,
) {
  if state.clip.is_empty() {
    return;
  }
  let bounds = p.bounds(rect);
  if state.depth == MAX_STENCIL_DEPTH {
    match op {
      ClipOperation::Intersect => {
        unsupported!("stencil clips nested past 255 deep", "an intersect is its bounding box");
        if let Some(bounds) = bounds {
          state.clip = state.clip.intersection_unchecked(&bounds);
        }
      }
      ClipOperation::Difference => {
        unsupported!("stencil clips nested past 255 deep", "a difference is ignored");
      }
    }
    return;
  }
  let clip = box_array(&state.clip);
  let shape = match geometry {
    ClipGeometry::Rect => Some(ClipShape::Quad(clip_quad(p, rect, clip))),
    ClipGeometry::Rounded(radii, path) => clip_mesh(p, path.get_or_init(|| rounded_path(rect, radii)), clip, out),
    ClipGeometry::Oval(path) => clip_mesh(p, path.get_or_init(|| oval_path(rect)), clip, out),
  };
  let depth = state.depth;
  match op {
    ClipOperation::Intersect => {
      let Some(shape) = shape else {
        state.clip = Box2D::zero();
        return;
      };
      if let Some(b) = bounds {
        state.clip = state.clip.intersection_unchecked(&b);
      }
      // A shape whose bounds miss the box keeps nothing: every later draw
      // is rejected by the empty box, so the raise would cost a stencil
      // draw for none.
      if state.clip.is_empty() {
        return;
      }
      out.push_clip(ClipDraw::Raise { reference: depth, shape });
      // The raise is not held to the box (the fill program does not discard;
      // the mesh program discards outside its clip box, which only narrows
      // the raise), so its area is the shape's bounds within the target, or
      // the whole target.
      let area = match bounds {
        Some(b) => b.intersection(&state.target),
        None => Some(state.target),
      };
      raise(state, area);
    }
    ClipOperation::Difference => {
      let Some(shape) = shape else { return };
      let identity = Projective::from_matrix(&Matrix::identity());
      let area = clip_quad(&identity, &state.clip.to_rect(), clip);
      out.push_clip(ClipDraw::Raise { reference: depth, shape: ClipShape::Quad(area) });
      out.push_clip(ClipDraw::Lower { reference: depth + 1, shape });
      // The box raise covers the box exactly; the lower only takes back
      // what it raised.
      let area = Some(state.clip);
      raise(state, area);
    }
  }
}

// Count one stencil clip more in `state`, whose raise touched `area`.
fn raise(state: &mut State, area: Option<Box2D<f32>>) {
  state.raised = match (state.raised, area) {
    (Some(a), Some(b)) => Some(a.union(&b)),
    (a, b) => a.or(b),
  };
  state.depth += 1;
}

// The stencil reset of a restore from `popped` to `saved`: when the depth
// drops, one `Restore` to the saved depth over every area `popped` raised
// (`State::raised`). Its test passes only where the stencil is above the
// saved depth, and only a raise since the depth was there left it so, so
// an area larger than those raises (`raised` holds the saved state's own
// too) changes nothing more. The raised area, not the popping state's clip
// box: an intersect raise is not held to the box it was made in (the fill
// program does not discard), so a raise of a shape reaching past an outer clip's
// box would outlive a restore over the box and reject the parent's later
// draws there.
fn restore_stencil(popped: &State, saved: &State, out: &mut Walked) {
  if popped.depth <= saved.depth {
    return;
  }
  // Rounded outward to whole pixels: a raise's rasterized edge covers the
  // samples inside its shape, which may reach a sub-pixel past its float
  // bounds' edge under MSAA, never past the whole pixel. LESS passes only
  // where a raise left the stencil above `to`, so the larger area changes
  // nothing more. Within the target still: `raised` is, and the target's
  // edges are whole pixels.
  let Some(raised) = popped.raised.map(|r| r.round_out()) else { return };
  let identity = Projective::from_matrix(&Matrix::identity());
  let area = clip_quad(&identity, &raised.to_rect(), box_array(&raised));
  out.push_clip(ClipDraw::Restore { to: saved.depth, area });
}

// `b` as an instance's clip carries it: x0, y0, x1, y1.
fn box_array(b: &Box2D<f32>) -> [f32; 4] {
  [b.min.x, b.min.y, b.max.x, b.max.y]
}

// A clip quad: `rect` under `p` as a plain `KIND_RECT` fill instance with
// the device clip `clip`, no color (the stencil draws write none) and no
// rounded clip.
fn clip_quad(p: &Projective, rect: &Rect, clip: [f32; 4]) -> Instance {
  let [p1, p2, p3] = p.persp;
  Instance {
    rect: [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height],
    linear: p.linear,
    offset_kind_stroke: [p.offset[0], p.offset[1], KIND_RECT, 0.0],
    color: [0.0; 4],
    tex: [0.0; 4],
    clip,
    radii: [0.0; 4],
    rclip: [0.0; 4],
    rclip_radii: [0.0; 4],
    persp: [p1, p2, p3, 0.0],
    grad_x: [0.0; 4],
    grad_y: [0.0; 4],
  }
}

// A clip shape's mesh: `path`'s fill at the scale bucket of `p`'s 2D part
// (under perspective an approximation, as for a path op), tessellated on a
// cache miss, drawn by handle in the clip's own space under `p`. None when
// the map collapses it or the path covers nothing.
fn clip_mesh(p: &Projective, path: &Path, clip: [f32; 4], out: &mut Walked) -> Option<ClipShape> {
  let bucket = scale_bucket(&p.affine_part())?;
  let (mesh, missed) = path.mesh(MeshStyle::Fill, bucket);
  out.tessellated += missed as u32;
  let mesh = mesh?;
  Some(ClipShape::Mesh(MeshDraw {
    mesh,
    map: *p,
    color: [0.0; 4],
    clip,
    rounded: None,
    gradient: None,
    texture: None,
    texel: None,
    blend: BlendMode::SourceOver,
  }))
}

// The rounded rect `rect` with the corner `radii` (CSS order) as a path.
fn rounded_path(rect: &Rect, radii: &Radii) -> Path {
  let [top_left, top_right, bottom_right, bottom_left] = *radii;
  let radii = BorderRadii { top_left, top_right, bottom_left, bottom_right };
  let mut builder = lyon_path::Path::builder();
  builder.add_rounded_rectangle(&rect.to_box2d(), &radii, Winding::Positive);
  Path::from_geometry(builder.build(), FillType::NonZero)
}

// The oval in `bounds` as a path.
fn oval_path(bounds: &Rect) -> Path {
  let radii = euclid::default::Vector2D::new(bounds.size.width * 0.5, bounds.size.height * 0.5);
  let mut builder = lyon_path::Path::builder();
  builder.add_ellipse(bounds.center(), radii, Angle::zero(), Winding::Positive);
  Path::from_geometry(builder.build(), FillType::NonZero)
}

// `gradient` drawn with `rows` from the quad's local space, at the ramp row
// `ramps` gives it; None, warned once, when every row is taken this frame,
// and the draw then takes its solid color, faded by the gradient's mean
// alpha (`stand_in`).
fn gradient_instance(ramps: &mut RampTable, gradient: &Arc<RampGradient>, rows: Affine) -> Option<GradientInstance> {
  let Some(row) = ramps.row(gradient) else {
    warn_once!(
      "[anvil] Renderer: more than {RAMP_ROWS} distinct gradients in one frame; the rest draw their paint's color"
    );
    return None;
  };
  Some(GradientInstance { gradient: gradient.clone(), rows, row })
}

// The premultiplied `color` a draw takes in place of `gradient`.
fn stand_in(color: Premultiplied, gradient: &RampGradient) -> Premultiplied {
  let alpha = gradient.mean_alpha();
  color.map(|c| c * alpha)
}

// The map and the device clip of a draw covering `rect` under the current
// state; None when the clip rejects it.
fn placed(state: &State, rect: &Rect) -> Option<(Projective, [f32; 4])> {
  let p = Projective::from_matrix(&state.matrix);
  placed_under(state, &p, rect).map(|clip| (p, clip))
}

// The device clip of a draw covering `rect` under the map `p` (the
// state's, or a line's own composed onto it); None when the clip rejects
// it. A rect with a corner behind the eye has no device bounds and is not
// culled.
fn placed_under(state: &State, p: &Projective, rect: &Rect) -> Option<[f32; 4]> {
  if state.clip.is_empty() {
    return None;
  }
  if let Some(bounds) = p.bounds(rect) {
    if !bounds.intersects(&state.clip) {
      return None;
    }
  }
  let clip = state.clip;
  Some([clip.min.x, clip.min.y, clip.max.x, clip.max.y])
}

/// What one draw puts on its instance beside the state's map and clips.
struct Quad {
  /// The quad in local space.
  rect: Rect,
  /// A `KIND_*`, with `KIND_TEXTURED` added when it samples.
  kind: f32,
  /// The stroke width; 0 fills.
  stroke: f32,
  color: Premultiplied,
  tex: [f32; 4],
  /// The shape's corner radii; zero for the kinds without corners.
  radii: Radii,
  /// `grad_x`, `grad_y` and the tile in `persp`'s last float: a
  /// gradient's (`gradient_rows`), a textured instance's texel rows
  /// (`texel_rows`), a shadow's cutout rect and radii with no tile
  /// (`push_shadow`), zeros otherwise.
  rows: Rows,
}

/// What an instance's gradient slots carry: `grad_x`, `grad_y` and the
/// tile mode that goes into `persp`'s spare last float.
#[derive(Clone, Copy)]
struct Rows {
  x: [f32; 4],
  y: [f32; 4],
  tile: f32,
}

/// The slots of an instance without a gradient or texel rows: zeros.
const NO_ROWS: Rows = Rows { x: [0.0; 4], y: [0.0; 4], tile: 0.0 };

// A gradient's rows, ramp row, kind and tile, as `grad_x`, `grad_y` and
// `persp`'s last float carry them, the kind and the tile apart; zeros for
// none.
fn gradient_rows(gradient: Option<&GradientInstance>) -> Rows {
  match gradient {
    Some(g) => {
      let [[x0, x1, x2], [y0, y1, y2]] = g.rows;
      Rows { x: [x0, x1, x2, g.row as f32], y: [y0, y1, y2, g.kind()], tile: g.tile() }
    }
    None => NO_ROWS,
  }
}

// A textured instance's map from its local space to the normalized texel,
// as `grad_x` and `grad_y` carry it: the kind 0, no gradient.
fn texel_rows(rows: Affine) -> Rows {
  let [[u0, u1, u2], [v0, v1, v2]] = rows;
  Rows { x: [u0, u1, u2, 0.0], y: [v0, v1, v2, 0.0], tile: 0.0 }
}

// The one place an instance's fields are set: `quad` under the map `p`
// with the device clip `clip` (from `placed`), and the state's rounded
// clip, zeros when none is in effect.
fn instance(state: &State, p: &Projective, clip: [f32; 4], quad: Quad) -> Instance {
  instance_under(state.rounded, p, clip, quad)
}

// `instance` under the rounded clip `rounded` in place of the state's: None
// for a plain piece of a split rounded fill, whose coverage under the
// state's clip is 1 by construction (`split_rounded`).
fn instance_under(rounded: Option<RoundedClip>, p: &Projective, clip: [f32; 4], quad: Quad) -> Instance {
  let (rclip, rclip_radii) = match rounded {
    Some(r) => ([r.rect.min.x, r.rect.min.y, r.rect.max.x, r.rect.max.y], r.radii),
    None => ([0.0; 4], [0.0; 4]),
  };
  let rect = quad.rect;
  let [p1, p2, p3] = p.persp;
  Instance {
    rect: [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height],
    linear: p.linear,
    offset_kind_stroke: [p.offset[0], p.offset[1], quad.kind, quad.stroke],
    color: quad.color,
    tex: quad.tex,
    clip,
    radii: quad.radii,
    rclip,
    rclip_radii,
    persp: [p1, p2, p3, quad.rows.tile],
    grad_x: quad.rows.x,
    grad_y: quad.rows.y,
  }
}

// A rect, a rounded rect or an oval (`kind`) under the current state,
// filled or stroked `stroke` wide centered on its edge, unless the clip
// rejects it or it is fully transparent. A stroke's quad is the shape's box
// grown by half the width on every side, so it covers the outer half of
// the band; a rounded rect's grows by `ROUNDED_QUAD_PAD` more, so its
// analytic edge never lies on the quad's. With an image `source` the
// instance samples it: coverage times texel, faded by the color's alpha
// (the paint's RGB is not used for an image, as Impeller did not use it),
// the uv through the image's inverse map from the quad's local space. With
// a gradient `source` it keeps its kind and takes the gradient's color,
// faded the same way, in a batch of its gradient's kind and tile
// (`Walked::push`); past the ramp table's rows it draws its solid color. A
// rounded fill under a 2D axis-aligned map whose device area reaches
// ROUNDED_SPLIT_AREA splits (`split_rounded`, against the shape's rounded
// rect and the rounded clip in local space): its rim pieces keep the kind,
// the radii, the rounded clip and the whole quad in `tex`, and draw through
// the rounded program; its plain pieces are plain rect fills with no
// rounded clip, the fill program's. Color, rows and the device clip are the
// op's on every piece. Under `blend`, a fixed-function mode, which its
// batch takes as a key: a transparent shape still draws where the mode
// clears the destination under a zero source (blend.rs
// `keeps_destination`), and a rounded fill under a mode other than
// source-over does not split, since it never draws through the lean
// programs (`Walked::push`).
#[allow(clippy::too_many_arguments)]
fn push_shape(
  state: &State,
  rect: &Rect,
  kind: f32,
  radii: Radii,
  color: Premultiplied,
  stroke: Option<f32>,
  source: Option<&Source>,
  blend: BlendMode,
  ramps: &mut RampTable,
  out: &mut Walked,
) {
  let s = stroke.unwrap_or(0.0);
  let pad = if kind == KIND_ROUNDED_RECT { ROUNDED_QUAD_PAD } else { 0.0 };
  let grow = s * 0.5 + pad;
  let quad = rect.inflate(grow, grow);
  let Some((p, clip)) = placed(state, &quad) else { return };
  if color[3] == 0.0 && keeps_destination(blend) {
    return;
  }
  // The local space is the op's: the gradient's own rows.
  let gradient = match source {
    Some(Source::Gradient(g)) => gradient_instance(ramps, g, [g.x_row, g.y_row]),
    _ => None,
  };
  let color = match source {
    Some(Source::Gradient(g)) if gradient.is_none() => stand_in(color, g),
    _ => color,
  };
  let image = match source {
    Some(Source::Image(image)) => Some(image),
    _ => None,
  };
  let (kind, color, tex, texture, rows) = match image {
    // The ramp sample is premultiplied in the program: the alpha in all
    // four channels fades it, as for an image.
    None if gradient.is_some() => (kind, [color[3]; 4], [0.0; 4], None, gradient_rows(gradient.as_ref())),
    None => (kind, color, [0.0; 4], None, NO_ROWS),
    Some(image) => {
      // A texture's size is never zero (see `push_texture`).
      let size = image.texture.size();
      let (w, h) = (size.width as f32, size.height as f32);
      let t0 = image.to_texel.transform_point(quad.min());
      let t1 = image.to_texel.transform_point(quad.max());
      // The texel is premultiplied: the alpha in all four channels fades it.
      let faded = [color[3]; 4];
      (
        kind + KIND_TEXTURED,
        faded,
        [t0.x / w, t0.y / h, t1.x / w, t1.y / h],
        Some((image.texture.name(), image.sampling)),
        texel_rows(normalized_texel(image)),
      )
    }
  };
  let class = gradient.as_ref().map(GradientInstance::class);
  // A rounded fill (`rounded_fill`): untextured (the kind has no
  // KIND_TEXTURED added), unstroked, a rounded rect or a plain rect under
  // the rounded clip. It carries its whole quad in `tex`, which the rounded
  // program measures the shape from.
  let fill = s == 0.0 && (kind == KIND_ROUNDED_RECT || (kind == KIND_RECT && state.rounded.is_some()));
  let tex = if fill { rect_array(&quad) } else { tex };
  let shape = instance(state, &p, clip, Quad { rect: quad, kind, stroke: s, color, tex, radii, rows });
  debug_assert_eq!(fill, rounded_fill(&shape));
  let splits = blend == BlendMode::SourceOver && p.is_axis_aligned() && device_area(&shape) >= ROUNDED_SPLIT_AREA;
  if fill && splits {
    let [m11, _, _, m22] = p.linear;
    // Non-zero: the device area is.
    let scale = m11.abs().min(m22.abs());
    let margin = ROUNDED_QUAD_PAD + ROUNDED_SPLIT_MARGIN / scale;
    let mut regions = Vec::with_capacity(2);
    if kind == KIND_ROUNDED_RECT {
      regions.push((*rect, radii));
    }
    if let Some(r) = state.rounded {
      regions.push(local_rounded(&p, &r));
    }
    let pieces = split_rounded(&quad, &regions, margin);
    // Without a plain piece (a pill, a near-circle: every cell is rim) the
    // split saves no fragment and only adds instances: the fill stays one
    // rounded instance, whose coverage on the dropped cells is 0 anyway.
    if !pieces.iter().any(|(_, plain)| *plain) {
      out.push(shape, texture, class, state.depth, blend);
      return;
    }
    // The rim first, then the plain pieces, which join the fill batch before
    // the rounded one through `push`'s join rule (they meet no rim piece,
    // only share its edges), so a grid of panels draws its rims and its
    // plain pieces in two batches. The pieces do not overlap, so their
    // order within the op changes no pixel.
    // A piece the clip rejects (a panel cut by the target's edge) is not
    // pushed.
    for (piece, _) in pieces.iter().filter(|(_, plain)| !plain) {
      let Some(clip) = placed_under(state, &p, piece) else { continue };
      let rim = Quad { rect: *piece, kind, stroke: 0.0, color, tex, radii, rows };
      out.push(instance(state, &p, clip, rim), None, class, state.depth, blend);
    }
    for (piece, _) in pieces.iter().filter(|(_, plain)| *plain) {
      let Some(clip) = placed_under(state, &p, piece) else { continue };
      let plain = Quad { rect: *piece, kind: KIND_RECT, stroke: 0.0, color, tex: [0.0; 4], radii: [0.0; 4], rows };
      out.push(instance_under(None, &p, clip, plain), None, class, state.depth, blend);
    }
    return;
  }
  out.push(shape, texture, class, state.depth, blend);
}

// `r` as `Instance::tex` carries a quad: x, y, w, h.
fn rect_array(r: &Rect) -> [f32; 4] {
  [r.origin.x, r.origin.y, r.size.width, r.size.height]
}

// The device rounded clip `r` in the local space of the axis-aligned 2D map
// `p`, whose axis scales are non-zero: its rect through the inverse map and
// its radii over the smaller scale (the larger local radius under a
// non-uniform scale, which only grows the rim), the corners swapped back
// under a mirrored axis, the mirror of `clip_rounded`.
fn local_rounded(p: &Projective, r: &RoundedClip) -> (Rect, Radii) {
  let [m11, _, _, m22] = p.linear;
  let [tx, ty] = p.offset;
  let local = |d: Point2D<f32>| Point::new((d.x - tx) / m11, (d.y - ty) / m22);
  let rect = Box2D::from_points([local(r.rect.min), local(r.rect.max)]).to_rect();
  let scale = m11.abs().min(m22.abs());
  let [tl, tr, br, bl] = r.radii.map(|radius| radius / scale);
  // Each swap is its own inverse, and the two commute.
  let [tl, tr, br, bl] = if m11 < 0.0 { [tr, tl, bl, br] } else { [tl, tr, br, bl] };
  let radii = if m22 < 0.0 { [bl, br, tr, tl] } else { [tl, tr, br, bl] };
  (rect, radii)
}

/// What a cell of a split rounded fill is, against one rounded region or
/// all of them.
#[derive(Clone, Copy, PartialEq)]
enum Cell {
  /// Coverage 0: dropped.
  Outside,
  /// Coverage exactly 1: a plain rect fill.
  Plain,
  /// Anything between: the rounded program.
  Rim,
}

// What the point `c` is against the rounded region `q` with the corner
// `radii` (CSS order) and the margin `m`: outside beyond `q` grown by `m` on
// any side; plain inside the region's plain cross, `q` inset by `m` less the
// four corner squares (the top-left one [q.left, q.left + tl + m] x [q.top,
// q.top + tl + m], and so on); the rim otherwise.
fn cell_of(c: Point, q: &Rect, radii: &Radii, m: f32) -> Cell {
  let (l, t, r, b) = (q.min_x(), q.min_y(), q.max_x(), q.max_y());
  if c.x < l - m || c.x > r + m || c.y < t - m || c.y > b + m {
    return Cell::Outside;
  }
  let [tl, tr, br, bl] = *radii;
  let inset = c.x > l + m && c.x < r - m && c.y > t + m && c.y < b - m;
  let corner = (c.x < l + tl + m && c.y < t + tl + m)
    || (c.x > r - tr - m && c.y < t + tr + m)
    || (c.x > r - br - m && c.y > b - br - m)
    || (c.x < l + bl + m && c.y > b - bl - m);
  if inset && !corner {
    Cell::Plain
  } else {
    Cell::Rim
  }
}

// The cuts one region adds per axis: its two edges less and plus the
// margin, and its two corners' extents at each end.
const CUTS_PER_REGION: usize = 8;

/// The rounded fill whose quad is `fill` (local space) split into pieces
/// against the rounded `regions` (each a rect and its corner radii in CSS
/// order, local space: the shape's own and the rounded clip's), with the
/// margin `m` in local units: each piece a rect and whether it is plain.
/// `fill` is cut at every region's x = left - m, left + m, left + tl + m,
/// left + bl + m, right - tr - m, right - br - m, right - m and right + m
/// that falls strictly inside it, and the same in y, into a grid whose
/// every line is an edge of some region's classes (`cell_of`), so a cell's
/// centre classifies all of it: plain when plain for every region, dropped
/// when outside any, the rim otherwise. Runs of one class along a row merge
/// into one piece; the dropped cells give none. The pieces tile `fill` less
/// the dropped cells, without overlap, in row order.
pub fn split_rounded(fill: &Rect, regions: &[(Rect, Radii)], m: f32) -> Vec<(Rect, bool)> {
  let mut xs = Vec::with_capacity(2 + CUTS_PER_REGION * regions.len());
  let mut ys = Vec::with_capacity(2 + CUTS_PER_REGION * regions.len());
  for (q, [tl, tr, br, bl]) in regions {
    let (l, t, r, b) = (q.min_x(), q.min_y(), q.max_x(), q.max_y());
    xs.extend([l - m, l + m, l + tl + m, l + bl + m, r - tr - m, r - br - m, r - m, r + m]);
    ys.extend([t - m, t + m, t + tl + m, t + tr + m, b - bl - m, b - br - m, b - m, b + m]);
  }
  let xs = grid_lines(xs, fill.min_x(), fill.max_x());
  let ys = grid_lines(ys, fill.min_y(), fill.max_y());
  let mut pieces = Vec::new();
  for row in ys.windows(2) {
    let (y0, y1) = (row[0], row[1]);
    // The current run: its left edge and its class.
    let mut run: Option<(f32, Cell)> = None;
    for column in xs.windows(2) {
      let (x0, x1) = (column[0], column[1]);
      let centre = Point::new((x0 + x1) * 0.5, (y0 + y1) * 0.5);
      let classes = regions.iter().map(|(q, radii)| cell_of(centre, q, radii, m));
      let cell = classes.fold(Cell::Plain, |all, one| match (all, one) {
        (Cell::Outside, _) | (_, Cell::Outside) => Cell::Outside,
        (Cell::Rim, _) | (_, Cell::Rim) => Cell::Rim,
        _ => Cell::Plain,
      });
      match run {
        Some((_, class)) if class == cell => {}
        _ => {
          if let Some((start, class)) = run {
            push_piece(&mut pieces, start, x0, y0, y1, class);
          }
          run = Some((x0, cell));
        }
      }
    }
    if let Some((start, class)) = run {
      push_piece(&mut pieces, start, fill.max_x(), y0, y1, class);
    }
  }
  pieces
}

// The sorted, distinct `cuts` strictly between `lo` and `hi`, with `lo` and
// `hi` at the ends.
fn grid_lines(mut cuts: Vec<f32>, lo: f32, hi: f32) -> Vec<f32> {
  cuts.retain(|c| *c > lo && *c < hi);
  cuts.push(lo);
  cuts.push(hi);
  cuts.sort_by(f32::total_cmp);
  cuts.dedup();
  cuts
}

// One merged run [x0, x1] x [y0, y1] of `class` into `pieces`, none for a
// dropped one.
fn push_piece(pieces: &mut Vec<(Rect, bool)>, x0: f32, x1: f32, y0: f32, y1: f32, class: Cell) {
  if class != Cell::Outside {
    pieces.push((Rect::new(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0)), class == Cell::Plain));
  }
}

/// The hole of a cutout shadow (`push_shadow`): the part of the cutout `cut`
/// (local space, with its clamped corner radii `radii` in CSS order) where
/// its coverage is exactly 1, so the shadow's is exactly 0. It is `cut` inset
/// on each side by the larger of that side's two corner radii and by the
/// margin `m` (local units, a full coverage ramp), so no corner arc and no
/// edge ramp reaches it. Empty (a width or height not above 0) when the
/// radii and the margin leave nothing, as for a pill.
pub fn shadow_hole(cut: &Rect, radii: Radii, m: f32) -> Rect {
  let [tl, tr, br, bl] = radii;
  let x0 = cut.min_x() + tl.max(bl) + m;
  let x1 = cut.max_x() - tr.max(br) - m;
  let y0 = cut.min_y() + tl.max(tr) + m;
  let y1 = cut.max_y() - bl.max(br) - m;
  Rect::new(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0))
}

/// The shadow quad `quad` less its `hole` (local space, the hole inside the
/// quad), as up to four strips: the top [quad left, quad right] x [quad top,
/// hole top], the bottom [quad left, quad right] x [hole bottom, quad
/// bottom], the left [quad left, hole left] x [hole top, hole bottom] and the
/// right [hole right, quad right] x [hole top, hole bottom], in that order. A
/// strip of no width or height (the hole on the quad's edge) is left out.
/// The strips are built from the same edge values, so they share their edges
/// exactly and do not overlap.
pub fn shadow_ring(quad: &Rect, hole: &Rect) -> Vec<Rect> {
  let (qx0, qy0, qx1, qy1) = (quad.min_x(), quad.min_y(), quad.max_x(), quad.max_y());
  let (hx0, hy0, hx1, hy1) = (hole.min_x(), hole.min_y(), hole.max_x(), hole.max_y());
  let strips = [(qx0, qy0, qx1, hy0), (qx0, hy1, qx1, qy1), (qx0, hy0, hx0, hy1), (hx1, hy0, qx1, hy1)];
  strips
    .into_iter()
    .filter(|(x0, y0, x1, y1)| x1 > x0 && y1 > y0)
    .map(|(x0, y0, x1, y1)| Rect::new(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0)))
    .collect()
}

// `image`'s map from the op's space to the normalized texel: its own map
// over the texture's size.
fn normalized_texel(image: &super::ops::Image) -> Affine {
  // A texture's size is never zero (see `push_texture`).
  let size = image.texture.size();
  let normalize = [[1.0 / size.width as f32, 0.0, 0.0], [0.0, 1.0 / size.height as f32, 0.0]];
  affine::compose(normalize, affine::of_2d(&image.to_texel))
}

// Whether `instance` is a plain rect fill, which the fill program draws:
// a rect, not textured, not stroked, under no rounded clip. Its coverage
// is 1 inside the quad, whose edges are MSAA's.
fn plain_fill(instance: &Instance) -> bool {
  let [_, _, kind, stroke] = instance.offset_kind_stroke;
  kind == KIND_RECT && stroke == 0.0 && instance.rclip_radii == [0.0; 4]
}

// Whether `instance` is a texture fill, which the layer program draws: a
// texture quad (a rect, textured), not stroked, under any rounded clip.
// Its coverage is 1 inside the quad, whose edges are MSAA's, so the shape
// program's result for it is the texel times its alpha under the clip box
// and the rounded clip, which is the layer program's (exec.rs
// LAYER_FRAGMENT).
fn texture_fill(instance: &Instance) -> bool {
  let [_, _, kind, stroke] = instance.offset_kind_stroke;
  kind == KIND_RECT + KIND_TEXTURED && stroke == 0.0
}

// Whether `instance` is a rounded fill, which the rounded program draws:
// not textured, not stroked, and either a rounded rect or a plain rect
// under a rounded clip (which `plain_fill` refuses). Its coverage is the
// rounded-box distance's, of the shape, of the clip, or both.
fn rounded_fill(instance: &Instance) -> bool {
  let [_, _, kind, stroke] = instance.offset_kind_stroke;
  let rect_under_clip = kind == KIND_RECT && instance.rclip_radii != [0.0; 4];
  stroke == 0.0 && (kind == KIND_ROUNDED_RECT || rect_under_clip)
}

// Whether `instance` is a rim piece of a split rounded rect: a rounded fill
// of the rounded rect kind whose quad is not its whole shape quad (`tex`).
// Only the rounded program measures the shape from `tex`.
fn rounded_piece(instance: &Instance) -> bool {
  instance.offset_kind_stroke[2] == KIND_ROUNDED_RECT && rounded_fill(instance) && instance.rect != instance.tex
}

// The device pixels `instance`'s quad covers, unclipped: under a 2D map its
// local area times the absolute determinant of the map, under perspective
// the area of its projected bounds, 0 when a corner is behind the eye.
fn device_area(instance: &Instance) -> f32 {
  let [x, y, w, h] = instance.rect;
  let [m11, m12, m21, m22] = instance.linear;
  let p = projective(instance);
  if p.is_affine() {
    return (m11 * m22 - m12 * m21).abs() * w * h;
  }
  p.bounds(&Rect::new(Point::new(x, y), Size::new(w, h))).map_or(0.0, |b| b.area())
}

// The map `instance` carries, local to device.
fn projective(instance: &Instance) -> Projective {
  let [p1, p2, p3, _] = instance.persp;
  Projective {
    linear: instance.linear,
    offset: [instance.offset_kind_stroke[0], instance.offset_kind_stroke[1]],
    persp: [p1, p2, p3],
  }
}

// The device box `instance` can draw in: its quad's bounds under its map
// within its device clip rounded outward to whole pixels (the fragment
// stage tests the clip at the fragment's centre, and a fragment that passes
// writes samples across its whole pixel, past a fractional clip edge). Empty
// when the quad lies outside the clip; None when a corner is behind the eye.
fn device_box(instance: &Instance) -> Option<Box2D<f32>> {
  let [x, y, w, h] = instance.rect;
  let bounds = projective(instance).bounds(&Rect::new(Point::new(x, y), Size::new(w, h)))?;
  let [x0, y0, x1, y1] = instance.clip;
  let clip = Box2D::new(Point2D::new(x0, y0), Point2D::new(x1, y1)).round_out();
  Some(bounds.intersection_unchecked(&clip))
}

// A rect or rounded rect fill (`radii` clamped, all zero for a rect) under a
// mask blur of `sigma` (local units, above zero) as one analytic shadow
// instance under the current state, unless the clip rejects it, it is fully
// transparent or the rect is empty: a `KIND_SHADOW` quad over `rect` grown by
// SHADOW_REACH_SIGMAS * sigma on every side, the shape's own rect in `tex`
// and the sigma in the stroke slot, its color premultiplied, the clip and
// the rounded clip as any instance's, in a shadow batch (`Walked::push_shadow`).
// A `cutout` (a rect in the shape's local space and its clamped corner
// radii, `cutout_shadow`) is the region the shadow is not drawn in: its
// rect relative to the shape rect's origin in `grad_x`, its radii in
// `grad_y`, all zero for none; the program multiplies the mask by the
// cutout's outside coverage, a one-pixel analytic ramp at its edge.
// Under a 2D axis-aligned map, a cutout whose hole (`shadow_hole`, within
// the quad) reaches SHADOW_RING_AREA device pixels splits the quad into up
// to four strips around the hole (`shadow_ring`), so the hole's fragments,
// whose shadow is exactly 0 and blends to no change, are not drawn: each
// strip is a shadow instance of the same shape, sigma, color and cutout,
// in the same shadow batch, and a strip the clip rejects is not pushed. The
// strips do not overlap, so the pixels are the one quad's.
// The shadow program evaluates the gaussian-blurred rounded box at the
// fragment's local point (exec.rs SHADOW_FRAGMENT): the shape blurred in its
// own space and then mapped, which is exact under any affine map (what a
// transformed element's CSS shadow is: the blur turns and scales with it);
// under perspective it is the approximation every per-instance quad makes,
// the blur's sigma fixed in local units across the quad.
fn push_shadow(
  state: &State,
  rect: &Rect,
  radii: Radii,
  color: Premultiplied,
  sigma: f32,
  cutout: Option<(&Rect, Radii)>,
  out: &mut Walked,
) {
  if color[3] == 0.0 || rect.is_empty() {
    return;
  }
  let reach = SHADOW_REACH_SIGMAS * sigma;
  let quad = rect.inflate(reach, reach);
  let Some((p, clip)) = placed(state, &quad) else { return };
  let rows = match cutout {
    Some((cut, cut_radii)) => {
      let x = [cut.origin.x - rect.origin.x, cut.origin.y - rect.origin.y, cut.size.width, cut.size.height];
      Rows { x, y: cut_radii, tile: 0.0 }
    }
    None => NO_ROWS,
  };
  let shadow = Quad { rect: quad, kind: KIND_SHADOW, stroke: sigma, color, tex: rect_array(rect), radii, rows };
  let hole = cutout.filter(|_| p.is_axis_aligned()).and_then(|(cut, cut_radii)| {
    let [m11, _, _, m22] = p.linear;
    // A zero scale makes the margin infinite and the hole empty.
    let scale = m11.abs().min(m22.abs());
    let hole = shadow_hole(cut, cut_radii, ROUNDED_SPLIT_MARGIN / scale);
    if hole.is_empty() {
      return None;
    }
    let hole = hole.intersection(&quad)?;
    let area = (m11 * m22).abs() * hole.size.width * hole.size.height;
    (area >= SHADOW_RING_AREA).then_some(hole)
  });
  let Some(hole) = hole else {
    out.push_shadow(instance(state, &p, clip, shadow), state.depth);
    return;
  };
  for piece in shadow_ring(&quad, &hole) {
    let Some(clip) = placed_under(state, &p, &piece) else { continue };
    let strip = Quad { rect: piece, ..shadow };
    out.push_shadow(instance(state, &p, clip, strip), state.depth);
  }
}

// A segment stroked `width` wide under the current state, unless it has no
// width, the clip rejects it or it is fully transparent. The quad lives in
// the segment's own frame: x from `from` along the segment, y across it,
// extended by half the width at both ends for square and round caps. A
// zero-length segment is a width-square dot for those caps and nothing
// for butt caps, as Skia and Impeller draw it. A `gradient` is in the op's
// space, not the segment's frame, so its rows compose with the frame map
// (quad frame to op space); the line then takes the gradient's color in a
// batch of its gradient's kind and tile, its solid color past the ramp
// table's rows. Under `blend` as a shape is (`push_shape`): a transparent
// line still draws where the mode clears under a zero source.
#[allow(clippy::too_many_arguments)]
fn push_line(
  state: &State,
  from: Point,
  to: Point,
  color: Premultiplied,
  width: f32,
  cap: StrokeCap,
  gradient: Option<&Arc<RampGradient>>,
  blend: BlendMode,
  ramps: &mut RampTable,
  out: &mut Walked,
) {
  if width <= 0.0 || (color[3] == 0.0 && keeps_destination(blend)) {
    return;
  }
  let (dx, dy) = (to.x - from.x, to.y - from.y);
  let len = (dx * dx + dy * dy).sqrt();
  let ext = match cap {
    StrokeCap::Butt => 0.0,
    StrokeCap::Square | StrokeCap::Round => width * 0.5,
  };
  let local = Rect::new(Point::new(-ext, -width * 0.5), Size::new(len + 2.0 * ext, width));
  // Row vectors: local (len, 0) rotates onto (dx, dy), then moves to `from`,
  // then takes the state's map.
  let line_map = Transform2D::rotation(Angle::radians(dy.atan2(dx))).then(&Transform2D::translation(from.x, from.y));
  let p = Projective::from_matrix(&line_map.to_3d().then(&state.matrix));
  let Some(clip) = placed_under(state, &p, &local) else { return };
  let tex = [cap_value(cap), len, 0.0, 0.0];
  let source = gradient;
  let gradient =
    source.and_then(|g| gradient_instance(ramps, g, affine::compose([g.x_row, g.y_row], affine::of_2d(&line_map))));
  let color = match (source, &gradient) {
    (Some(g), None) => stand_in(color, g),
    // The ramp sample is premultiplied in the program: the alpha fades it.
    (_, Some(_)) => [color[3]; 4],
    (None, None) => color,
  };
  let rows = gradient_rows(gradient.as_ref());
  let quad = Quad { rect: local, kind: KIND_LINE, stroke: width, color, tex, radii: [0.0; 4], rows };
  let class = gradient.as_ref().map(GradientInstance::class);
  out.push(instance(state, &p, clip, quad), None, class, state.depth, blend);
}

// The cap as the instance carries it.
fn cap_value(cap: StrokeCap) -> f32 {
  match cap {
    StrokeCap::Butt => CAP_BUTT,
    StrokeCap::Square => CAP_SQUARE,
    StrokeCap::Round => CAP_ROUND,
  }
}

// The texel rect `src` of `texture` mapped onto `dst` under the current
// state, faded by `alpha`, unless the clip rejects it or it is fully
// transparent. Texel row 0 is the top of `src` (offscreen lists are
// pre-flipped for it, a text layer's among them), so v is not flipped:
// the top edge of `dst` samples `src.min_y()`. Under `blend` as a shape is
// (`push_shape`): faded to nothing it still draws where the mode clears
// under a zero source.
#[allow(clippy::too_many_arguments)]
fn push_texture(
  state: &State,
  texture: &Texture,
  src: &Rect,
  dst: &Rect,
  sampling: TextureSampling,
  alpha: f32,
  blend: BlendMode,
  out: &mut Walked,
) {
  let Some((p, clip)) = placed(state, dst) else { return };
  if alpha <= 0.0 && keeps_destination(blend) {
    return;
  }
  // Faded to nothing (a mode that clears under a zero source still draws).
  let alpha = if alpha < 0.0 { 0.0 } else { alpha };
  // A texture's size is never zero: the registry refuses one, and a layer
  // is at least one texel.
  let size = texture.size();
  let (w, h) = (size.width as f32, size.height as f32);
  let tex = [src.min_x() / w, src.min_y() / h, src.max_x() / w, src.max_y() / h];
  // dst onto src, over the size: u = u0 + (x - dst.x) * (u1 - u0) / dst.w.
  let (su, sv) = ((tex[2] - tex[0]) / dst.size.width, (tex[3] - tex[1]) / dst.size.height);
  let rows = [[su, 0.0, tex[0] - dst.min_x() * su], [0.0, sv, tex[1] - dst.min_y() * sv]];
  let quad = Quad {
    rect: *dst,
    // A rect fill's coverage is 1 inside the quad: the texel as it is.
    kind: KIND_RECT + KIND_TEXTURED,
    stroke: 0.0,
    // The texel is premultiplied, so scaling all four channels by the
    // alpha fades it as a whole (the fragment stage multiplies).
    color: [alpha; 4],
    tex,
    radii: [0.0; 4],
    rows: texel_rows(rows),
  };
  out.push(instance(state, &p, clip, quad), Some((texture.name(), sampling)), None, state.depth, blend);
}

// One glyph run under the current state: rejected whole when its alpha is
// zero or its `bounds` fall outside the clip, else one `KIND_GLYPH`
// instance per quad the clip keeps. A quad's rect is its `dst`, its uv its
// `src` over the atlas's size (v grows downward with the texel rows, as for
// a texture quad), its color the run's `color`, straight alpha. A
// `gradient` takes one ramp row per run and its own rows on every quad
// (the quads are in the op's space); past the ramp table's rows the run
// draws its solid color. `blend` is a fixed-function mode that keeps the
// destination under a zero source (`draw_glyphs`), so a transparent run
// draws nothing under every mode it can have.
#[allow(clippy::too_many_arguments)]
fn push_glyphs(
  state: &State,
  atlas: &Texture,
  quads: &[GlyphQuad],
  bounds: &Rect,
  color: [f32; 4],
  policy: CoveragePolicy,
  gradient: Option<&Arc<RampGradient>>,
  blend: BlendMode,
  ramps: &mut RampTable,
  out: &mut Walked,
) {
  if quads.is_empty() || color[3] == 0.0 || placed(state, bounds).is_none() {
    return;
  }
  let source = gradient;
  let gradient = source.and_then(|g| gradient_instance(ramps, g, [g.x_row, g.y_row]));
  let color = match (source, &gradient) {
    (Some(g), None) => [color[0], color[1], color[2], color[3] * g.mean_alpha()],
    _ => color,
  };
  let rows = gradient_rows(gradient.as_ref());
  // An atlas's size is never zero, as for any texture (see `push_texture`).
  let size = atlas.size();
  let (w, h) = (size.width as f32, size.height as f32);
  // The walk's glyph scratch, empty between ops (`Walked::glyphs`).
  let mut instances = std::mem::take(&mut out.glyphs);
  for q in quads {
    let dst = Rect::new(Point::new(q.dst[0], q.dst[1]), Size::new(q.dst[2], q.dst[3]));
    let Some((p, clip)) = placed(state, &dst) else { continue };
    let [sx, sy, sw, sh] = q.src;
    let quad = Quad {
      rect: dst,
      kind: KIND_GLYPH,
      stroke: 0.0,
      color,
      tex: [sx / w, sy / h, (sx + sw) / w, (sy + sh) / h],
      radii: [0.0; 4],
      rows,
    };
    instances.push(instance(state, &p, clip, quad));
  }
  out.push_glyphs(&instances, atlas.name(), policy, state.depth, blend);
  instances.clear();
  out.glyphs = instances;
}

// A paint shader's quad over `rect` under the current state, unless the
// clip rejects it: one `KIND_PAINT` instance whose `tex` is the unit square
// (the program's `vUV` is the quad's corner, not read from it), in a batch
// of its own that carries the shader, its params and inputs, and the quad's
// device size: the device lengths of the rect's x and y edges under the
// map's linear part (under perspective an approximation).
fn push_paint(
  state: &State,
  rect: &Rect,
  shader: &PaintShader,
  params: &Arc<[ShaderParam]>,
  inputs: &Arc<[ShaderInput]>,
  out: &mut Walked,
) {
  let Some((p, clip)) = placed(state, rect) else { return };
  let [m11, m12, m21, m22] = p.linear;
  let resolution = [rect.size.width * m11.hypot(m12), rect.size.height * m21.hypot(m22)];
  let quad = Quad {
    rect: *rect,
    kind: KIND_PAINT,
    stroke: 0.0,
    // Unread: the program writes its own color.
    color: [1.0; 4],
    tex: [0.0, 0.0, 1.0, 1.0],
    radii: [0.0; 4],
    rows: NO_ROWS,
  };
  let paint = PaintDraw { shader: shader.clone(), params: params.clone(), inputs: inputs.clone(), resolution };
  out.push_paint(instance(state, &p, clip, quad), paint, state.depth);
}

// A path's mesh under `style` and the current state, unless the map
// collapses it, the clip rejects it or it is fully transparent. Rejected
// twice: before the mesh exists by the path's control-point box outset by
// the stroke's reach (half the width times the larger of the miter limit
// and sqrt 2: a miter's tip, or a square cap's corner), after by the
// mesh's own box; a box with a corner behind the eye is not culled (the
// GPU clips the homogeneous vertices) and takes the state's clip box. The
// mesh comes from the path's cache at the scale bucket of the map's 2D
// part (mesh.rs; under perspective an approximation), tessellated on a
// miss, and is drawn by handle in the path's space under the state's map,
// one draw of its own. An image `source` carries its texture and the
// path-space-to-texel rows, a gradient `source` its own rows over the
// path's space; either fades by the color's alpha (in all four channels),
// a gradient past the ramp table's rows draws the solid color. The draw
// blends by `blend`, a fixed-function mode; a transparent path still draws
// where the mode clears under a zero source (`push_shape`).
#[allow(clippy::too_many_arguments)]
fn push_path(
  state: &State,
  path: &Path,
  style: MeshStyle,
  color: Premultiplied,
  source: Option<&Source>,
  blend: BlendMode,
  ramps: &mut RampTable,
  out: &mut Walked,
) {
  let p = Projective::from_matrix(&state.matrix);
  let Some(bucket) = scale_bucket(&p.affine_part()) else { return };
  let Some(bounds) = path.bounds() else { return };
  let reach = match style {
    MeshStyle::Fill => 0.0,
    MeshStyle::Stroke { width, miter, .. } => width * 0.5 * miter.max(SQRT_2),
  };
  if placed_under(state, &p, &bounds.inflate(reach, reach).to_rect()).is_none() {
    return;
  }
  if color[3] == 0.0 && keeps_destination(blend) {
    return;
  }
  let (mesh, missed) = path.mesh(style, bucket);
  out.tessellated += missed as u32;
  let Some(mesh) = mesh else { return };
  let Some(clip) = placed_under(state, &p, &mesh.bounds.to_rect()) else { return };
  let mut texture = None;
  let mut texel = None;
  let mut gradient = None;
  let color = match source {
    Some(Source::Image(image)) => {
      texture = Some((image.texture.name(), image.sampling));
      texel = Some(normalized_texel(image));
      // The texel is premultiplied: the alpha in all four channels fades it.
      [color[3]; 4]
    }
    // The path's space is the op's: the gradient's own rows.
    Some(Source::Gradient(g)) => match gradient_instance(ramps, g, [g.x_row, g.y_row]) {
      Some(draw) => {
        gradient = Some(draw);
        // The ramp sample is premultiplied in the program: the alpha fades it.
        [color[3]; 4]
      }
      None => stand_in(color, g),
    },
    None => color,
  };
  let draw = MeshDraw { mesh, map: p, color, clip, rounded: state.rounded, gradient, texture, texel, blend };
  out.push_mesh(draw, state.depth);
  out.meshes += 1;
}
