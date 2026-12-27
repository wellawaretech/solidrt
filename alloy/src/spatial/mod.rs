// The spatial core: a transform hierarchy whose flush recomputes only what
// changed and hands fresh world matrices to sinks. Generic on purpose - no
// camera, no mesh, no lights - so any consumer with a tree of transforms
// (the 3d package first, a 2D sprite scene or a skeleton just as well) gets
// the interpreter-hostile part of a scene graph in native code. Lives on
// the main thread beside `Context`, which turns sink writes into raster
// commands; the raster thread is untouched. Engine independent: native
// types in and out, no scripting references (rendertree rules).
//
// Cost model: a write marks one node and queues it; the flush recomputes
// the subtrees under the queued nodes that have no queued ancestor, so a
// moved node costs its own subtree and nothing else, however big the tree.
// Node ids carry a generation and are never reused.

mod bound;
mod bvh;
mod clips;
mod collide;
mod cull;
mod emitters;
mod ik;
pub(crate) mod math;
mod mover;
mod normals;
mod occlusion;
mod pick;
mod residency;
mod rig;
mod springs;
mod transitions;

use std::collections::{HashMap, HashSet};

pub use bound::{clamp_side, Billboard, BillboardMode, Bound};
pub use bvh::{ray_box_distance, Box3};
pub use collide::{Impact, Overlap, Volume};
pub use emitters::{
  DistanceModel, EmitterOutput, EmitterParams, EmitterRamp, EmitterSource, EmitterStats, ListenerId, ListenerSource,
  OPEN_CUTOFF_HZ, SPEED_OF_SOUND,
};
pub use ik::{
  ChainMethod, ChainSpec, FeetSpec, IkId, IkLimit, IkPoint, IkSolverSpec, IkTarget, IkTick, IkUp, LegSpec, LookAtBone,
  LookAtLimit, LookAtSpec, TwoBoneSpec,
};
pub use math::{
  compose, inverse_affine, invert_affine, multiply, narrow, normal_matrix, relative, relative_view, shifted,
  transform_point, transform_vector, IDENTITY,
};
pub use mover::{MoveOptions, MoveResult};
pub use normals::{vertex_normals, write_channel};
pub use occlusion::{
  Occluder, OccluderAudio, OCCLUDER_TRIANGLE_BUDGET, OCCLUSION_AUDIO_CUTOFF_HZ, OCCLUSION_AUDIO_GAIN,
  OCCLUSION_BUFFER_WIDTH,
};
pub use pick::{Hit, Shape, ShapeId};
// The per-triangle narrowphase, for tests: the brute-force oracle the
// indexed volume queries are checked against.
#[cfg(test)]
pub(crate) use collide::{segment_triangle, Query};
// The linear narrowphase and the indexing threshold, for tests: the
// brute-force path is the oracle the BVH path is checked against.
pub use clips::{ChannelInterpolation, ChannelPath, ClipChannel, ClipId, ClipMarker, MarkerPhase};
#[cfg(test)]
#[cfg(test)]
pub(crate) use pick::{ray_shape, BVH_MIN_TRIANGLES};
pub use residency::{
  GridId, GridSpec, Lattice, RegionEvent, RegionMargins, RegionRef, RegionSpec, RegionState, ResidencyStats,
  DEFAULT_RESIDENCY_BUDGET, VIEW_KEY_BASE,
};
pub use rig::{
  AdditiveReference, ClipEvent, GroupId, LayerMode, LayerSpec, LayerUpdate, MaskId, PlayerId, PlayerSpec, PlayerUpdate,
  PlayersTick, RestPose, RigId, RootMotion, SyncMode,
};
pub use springs::{
  SpringCollider, SpringId, SpringJoint, SpringJointUpdate, SpringShape, SpringsTick, SPRING_REFERENCE_STEP,
};
// The flow's pure step, for the frame-rate tests.
#[cfg(test)]
pub(crate) use springs::flow_step;
// The damped limit clamp, for the look-at tests.
#[cfg(test)]
pub(crate) use ik::clamp_damped_for_test;
// The pure sampler, the marker walk and the rig's pure pieces, for the
// tests.
#[cfg(test)]
pub(crate) use clips::{crossings as marker_crossings, sample as sample_channel};
#[cfg(test)]
pub(crate) use rig::{inertial_offset_for_test, sequence_for_test, step_time_for_test};
pub use transitions::{
  Component, Lanes, MotionState, NodeEndpoint, NodeMotion, NodeTransitionConfig, NodeTransitionEntry,
};

use crate::gpu::{CellBox, CELL_BOX_FLOATS};
use crate::motion::TrackStart;
use bvh::Bvh;
use cull::{shift_box, union, world_box, Frustum};
use transitions::{lanes3, targets_match, NodeTransitions, PendingWeights, PendingWrite, COMPONENTS};

pub type Mat4 = [f64; 16];
/// The GPU's matrix: what a sink uploads (see `math::narrow`).
pub type Mat4f = [f32; 16];

/// A stable node handle: arena index in the low 32 bits, generation in the
/// high 32 - a destroyed node's id never resolves again.
pub type NodeId = u64;

/// What one query (raycast, overlap, sweep, move_and_slide) admits, on top
/// of "shown with bounds": only nodes under `root` (the consumer's own
/// subtree in an arena shared by every scene and layer), whose `layers`
/// intersect the mask, and, with `nodes`, only those listed. The default
/// admits everything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryFilter {
  pub root: Option<NodeId>,
  /// A layer mask; None admits every mask (a node's `layers` of 0 is then
  /// still admitted, so a caller that wants the mask rule passes one).
  pub layers: Option<u32>,
  pub nodes: Option<Vec<NodeId>>,
  /// A draw target: the query then sees the LOD levels that target draws
  /// (a node under a level the target has switched off is skipped like a
  /// hidden one). None sees every level.
  pub target: Option<u64>,
}

/// Where a node's fresh world matrix goes: the `uModel` (+ `uNormal`) params
/// of one draw entry, plus the entry's instance count as its visibility
/// switch (`count` is what "shown" restores: 1 for a plain mesh, the record
/// count for an instanced one). A node carries one draw sink PER TARGET
/// (a mesh drawn by the scene and by each of its views), all fed by the
/// same flush.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawSink {
  pub target: u64,
  pub draw: u64,
  pub normal: bool,
  pub count: u32,
  /// The entry's program takes `uLodFade`: the LOD pass writes the
  /// cross-fade band position there (see `write_fade`). Without it the
  /// entry switches hard at the band's midpoint.
  pub fade: bool,
  /// The entry's program takes `uClampSide`: while the node clamps (a
  /// screen floor or ceiling, `set_screen_clamp`), the flush writes its
  /// clamp side (`clamp_side`, world units) there with its `uModel`, what
  /// a billboard stage's screen-size clamp measures. A node that does not
  /// clamp gets no write: its entry keeps its last side, which a clamp
  /// with both bounds off ignores. Needs `params`
  /// (`bind_sink` refuses it without): the side rides the matrix write.
  pub side: bool,
  /// The entry's program takes `uModel`: the flush writes the node's
  /// world matrix there (and `uNormal` under `normal`). False binds an
  /// entry for its visibility switch and its place in the draw sort
  /// alone - a background pinned to the scene root.
  pub params: bool,
  /// Where the entry sorts on a target ordering its entries
  /// (`set_draw_sort`); ignored elsewhere.
  pub order: DrawOrder,
  /// Feed the entry its view from the target's: the node's model-to-clip
  /// matrix (`write_view`), under the gates `ViewFeed` names. None feeds
  /// nothing. The consumer never computes a direction itself.
  pub view_feed: Option<ViewFeed>,
}

/// What a draw sink's view feed serves (`DrawSink::view_feed`), which
/// picks when the matrix is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewFeed {
  /// A depth order (a position-keyed instance order; a packed population
  /// also culls and thins its runs under the matrix): written when the
  /// view direction turned past `ORDER_DIRECTION_EPS_COS` (the re-sort
  /// gate), the eye moved past `ORDER_VIEW_MOVE_FRACTION` of its distance
  /// to the node's box, or the projection changed (the re-selection
  /// gates).
  Order,
  /// View culling (an instance order with cells and cull on): written on
  /// every change of the matrix, since the entry's draw list follows the
  /// view and the gates' eye distance means nothing under a 2d pan.
  Cull,
}

/// The queue a draw entry sorts in on a sorted target, drawn in this
/// order: the background (a sky, a full-screen backdrop: pinned before
/// everything, whatever its distance), then opaques front-to-back, then
/// cutouts (an alpha-tested fragment discards, which defeats early-z, so
/// the solids fill the depth first) front-to-back the same way, then
/// transparents back-to-front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum DrawQueue {
  Background,
  #[default]
  Opaque,
  Cutout,
  Transparent,
}

/// A draw entry's place in a sorted target (`Spatial::set_draw_sort`):
/// its queue above all, `render_order` (ascending) above the depth term
/// inside the queue, and equal keys keep bind order. Depth is measured
/// at the center of the node's world box, or its origin without one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawOrder {
  pub queue: DrawQueue,
  pub render_order: i32,
}

/// A bound draw sink and its per-entry flush state.
#[derive(Clone, Copy)]
struct BoundSink {
  sink: DrawSink,
  /// Bind order across the tree: the sort's final tiebreak.
  seq: u64,
  /// The entry is switched on (instance count = `sink.count`).
  entry_on: bool,
  /// The entry owes a params write at the next shown flush: newly bound,
  /// or the node moved while hidden. Only a sink that takes params
  /// (`DrawSink::params`) is ever fresh: a params-free entry owes
  /// nothing, so neither a bind nor a hidden move marks it, and no pass
  /// writes it a placement.
  fresh: bool,
  /// The `uLodFade` value last written (the solid `[1, 1]` until a band
  /// is entered; entries are created solid).
  fade: [f64; 2],
  /// What an order feed last wrote (`ViewFeed::Order`): the unit
  /// direction (zeros before the first write, so the first pass always
  /// feeds), the eye and the projection's focal factor and kind.
  fed: [f64; 3],
  fed_eye: [f64; 3],
  fed_focal: f64,
  fed_ortho: bool,
  /// The matrix a cull feed last wrote (`ViewFeed::Cull`).
  fed_clip: [f32; 16],
  /// Why the entry is off, or that it is on, as of the last cull pass
  /// that decided it (`cull_state`).
  gate: CullState,
}

/// What the cull pass decided for a draw sink: on, or the first gate
/// that switched it off, in the order the gates are tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CullState {
  On,
  /// The node or an ancestor is invisible (before the first flush too).
  Hidden,
  /// Its box lies wholly outside the target's frustum.
  Frustum,
  /// Its box lies wholly behind the target's occluders.
  Occluded,
  /// Its LOD level is not the one the target draws.
  Lod,
}

impl CullState {
  pub fn name(self) -> &'static str {
    match self {
      CullState::On => "on",
      CullState::Hidden => "hidden",
      CullState::Frustum => "frustum",
      CullState::Occluded => "occluded",
      CullState::Lod => "lod",
    }
  }
}

/// Occlusion culling's figures over every target (`occlusion_stats`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OcclusionStats {
  /// Targets with occlusion on.
  pub targets: usize,
  /// Live nodes carrying an occluder.
  pub occluders: usize,
  /// Occluder triangles the latest build of every target took (the
  /// shown occluders' triangles within the budget, clipped or not).
  pub triangles: usize,
  /// Of those, the triangles that reached the raster: inside the view
  /// volume at least in part. Zero with every occluder behind the camera.
  pub drawn: usize,
  /// Occluder triangles the latest builds skipped past the budget.
  pub skipped: usize,
  /// Buffer builds so far.
  pub builds: u64,
  /// The latest build's time, and the slowest, in milliseconds.
  pub build_ms: f64,
  pub build_max_ms: f64,
  /// Draw sinks off because occluded, as of the last cull pass.
  pub occluded: usize,
}

/// A target's occlusion state (`set_occlusion`): its buffer and the
/// builds' figures.
#[derive(Default)]
struct OcclusionTarget {
  /// The buffer needs a build: the view moved, or occlusion was just
  /// turned on.
  dirty: bool,
  buffer: occlusion::DepthBuffer,
  skipped: usize,
  builds: u64,
  build_ms: f64,
  build_max_ms: f64,
}

/// The consumer of sink writes, one method per write kind, called in flush
/// order. The core's entire output contract: everything a flush produces
/// goes through this trait, and the core never sees where it lands (alloy's
/// Context resolves the ids against its draw entries and forwards down the
/// raster channel; tests record). Arguments are borrowed from core state -
/// an implementation copies what it keeps.
///
/// Every write returns whether it landed. False means the resource is gone
/// (a destroyed target, buffer or texture; ids are never reused, so it is
/// gone for good), and the core releases the binding that produced the
/// write: the draw sink, or the slot/record/palette group. A dead binding
/// thus costs one write, not one per frame.
pub trait SinkWriter {
  /// A shown entry's fresh world transform: `uModel`, plus `uNormal` when
  /// the sink asked for it, plus `uClampSide` when the sink takes it and
  /// its node clamps (`DrawSink::side`).
  fn write_params(&mut self, target: u64, draw: u64, model: &Mat4f, normal: Option<&Mat4f>, side: Option<f32>) -> bool;
  /// An entry's instance count - the visibility switch (0 = hidden, the
  /// sink's count = shown).
  fn write_count(&mut self, target: u64, draw: u64, count: u32) -> bool;
  /// An entry's `uLodFade` (threshold, side): inside a LOD cross-fade
  /// band the nearer level keeps the fragments whose screen hash is below
  /// the threshold (side 1) and the farther level the rest (side -1);
  /// `[1, 1]` is solid. Written only for sinks bound with `fade`.
  fn write_fade(&mut self, target: u64, draw: u64, fade: [f32; 2]) -> bool;
  /// A target's render origin moved (`set_origin`): add `delta` to the
  /// `uModel` translation of every listed entry, the entries the core
  /// wrote under the old origin. One write per target per change, however
  /// many entries it holds, in place of a params write each: what keeps a
  /// camera crossing an origin cell from costing a frame. Entries still
  /// owing their first write are not listed; the flush writes those under
  /// the new origin. False releases nothing: a target that is gone has
  /// no entries to shift.
  fn shift_params(&mut self, target: u64, draws: &[u64], delta: [f32; 3]) -> bool;
  /// A sorted target's bound entries in draw order (`set_draw_sort`).
  /// Entries the core does not bind keep their places, so the writer
  /// composes the target's full permutation around these. False means
  /// the order did not land; nothing is released over it.
  fn write_order(&mut self, target: u64, order: &[u64]) -> bool;
  /// An entry's fresh view (`DrawSink::view_feed`): the node's
  /// model-to-clip matrix, column-major, the target's view-projection
  /// over the node's world transform relative to the target's render
  /// origin - what the entry's vertex stage projects with. False stops
  /// that sink's feed (the entry has no instance order to steer); the
  /// draw sink itself stays bound.
  fn write_view(&mut self, target: u64, draw: u64, clip: [f32; 16]) -> bool;
  /// A shared-slot group's array param, rewritten whole (slot sinks share
  /// one array value; see `SharedSlotSink`).
  fn write_shared(&mut self, target: u64, name: &str, values: &[f32]) -> bool;
  /// A rig curve's fresh value into a scalar param: of draw entry `draw`
  /// on `target`, or a target-level param without one (see
  /// `Spatial::bind_curve_param`). False drops the binding (the entry or
  /// target is gone).
  fn write_param(&mut self, target: u64, draw: Option<u64>, name: &str, value: f32) -> bool;
  /// One buffer's staged instance records: the coalesced dirty float range
  /// `[lo, hi)` plus `values`, the WHOLE staging mirror, of which a writer
  /// takes the range. At most one write per buffer per flush, however many
  /// nodes moved (see `InstanceRecordSink`). `boxes` are the slots' cull
  /// boxes, whole (`CELL_BOX_FLOATS` per slot), on a buffer that keeps
  /// them (`set_instance_boxes`): what a draw list culling the records
  /// culls by.
  fn write_instances(&mut self, buffer: u64, lo: u32, hi: u32, values: &[f32], boxes: Option<&[f32]>) -> bool;
  /// A float texture's fresh rows, whole: 16 floats (one column-major mat4,
  /// one row of a 4-texel-wide rgba32f texture) per bound slot. At most one
  /// write per texture per flush (see `TextureSlotSink`).
  fn write_texture(&mut self, texture: u64, values: &[f32]) -> bool;
  /// A placed voice's fresh spatial parameters (`bind_emitter`): its pan,
  /// the gain and rate multipliers under its own, the low-pass cutoff.
  /// `ramp` says how to glide there: over the frame interval (something
  /// moved) or the occlusion smoothing time (the ray's answer flipped).
  /// False means the voice is gone, and the core releases the emitter.
  fn write_emitter(&mut self, voice: u64, output: &EmitterOutput, ramp: EmitterRamp) -> bool;
}

/// How a shared-slot sink projects the node's world transform into its
/// three floats. `Direction` is `normalize(worldRotation * v)` (zeros for
/// a degenerate result); `Position` is the world translation - the pair a
/// positional light needs (a spot light feeds both arrays of one target).
#[derive(Clone, Debug, PartialEq)]
pub enum Projection {
  /// The world direction of this LOCAL vector.
  Direction([f64; 3]),
  /// The node's world position.
  Position,
}

/// Routes a projection of the node's world transform to one vec3 slot of
/// a target shared param: floats [index*3, index*3+3) of the `len`-float
/// array param `name`, shared by every sink naming it - the whole array
/// is one param value, re-sent when any slot changes, absent slots zero.
/// The generic form of "a scene's light directions follow the node tree":
/// the consumer picks the param name and packs non-spatial data (colors,
/// counts) itself - core never learns what the slots mean. A node carries
/// one slot sink per (target, param name), so one node may feed several
/// arrays of one target (a spot light: its direction and its position).
#[derive(Clone, Debug, PartialEq)]
pub struct SharedSlotSink {
  pub target: u64,
  pub name: String,
  /// Total floats of the array param (a multiple of 3).
  pub len: u32,
  /// vec3 slot index within it.
  pub index: u32,
  pub projection: Projection,
}

/// One shared-param array and the sinks feeding it.
struct SharedGroup {
  /// The array as the GPU takes it (f32); staged from the f64 walk.
  values: Vec<f32>,
  refs: u32,
  dirty: bool,
}

/// One level of a LOD group (`set_lod`): the node drawn at this level (a
/// direct child of the group), or None for a population level (the
/// instance nodes under the group carry one record sink per level and
/// pick among them), and `size` - the projected size (the group's
/// bounding sphere's diameter as a fraction of the viewport height) BELOW
/// which the level hands over to the next. Levels are listed nearest
/// first, sizes strictly descending; the last level's size is the cull
/// threshold, 0 for never culled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodLevel {
  pub node: Option<NodeId>,
  pub size: f64,
}

/// What a target measures projected size with, derived from its view and
/// projection (`set_view`): the eye position, the projection's vertical
/// focal factor (`1 / tan(fov / 2)` for a perspective projection, `2 /
/// (top - bottom)` for an orthographic one, `ortho` telling which), and a
/// bias every measured size is multiplied by (`set_lod_bias`, a quality
/// knob: below 1 switches sooner).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodView {
  pub eye: [f64; 3],
  /// The unit view direction: what the draw sort measures transparent
  /// depth along (`set_draw_sort`).
  pub forward: [f64; 3],
  pub focal: f64,
  pub ortho: bool,
  pub bias: f64,
}

/// The one-sided hysteresis band of a hard LOD switch, as a fraction of
/// the level size: a level is left when the size falls below its
/// threshold and re-entered only once the size climbs above the threshold
/// times (1 + this), so a boundary never flickers frame to frame.
pub const LOD_HYSTERESIS: f64 = 0.1;

/// Below this eye distance the measured size is capped (a group at the
/// eye would otherwise divide by zero).
const LOD_MIN_DISTANCE: f64 = 1e-6;

/// Opaque entries sort by a logarithmic bucket of their center's distance
/// to the eye, this many buckets per doubling: early-z only needs near
/// layers drawn before far ones, and a coarse key keeps the order (and the
/// bind-order grouping within a bucket) stable while the camera moves.
const ORDER_BUCKETS_PER_DOUBLING: f64 = 4.0;
/// Distances at or below this share the nearest bucket (a center at the
/// eye); also keeps the log finite.
const ORDER_DISTANCE_FLOOR: f64 = 1e-3;
/// The bucket of ORDER_DISTANCE_FLOOR, so bucket terms start at 0.
const ORDER_BUCKET_BASE: i32 = -40;
/// The fraction of the nearest bucketed distance a camera may move without
/// any bucketed center leaving its bucket (1 - 2^(-1 / buckets per
/// doubling)): the bucket edge below a center is at most this close, so a
/// shorter move skips the keying.
const ORDER_BUCKET_MARGIN: f64 = 0.1591;
/// The render_order magnitude the packed key holds; beyond it values
/// clamp and tie.
const ORDER_RENDER_LIMIT: i32 = 1 << 20;
/// The order feed's re-key gate (`ViewFeed::Order`), the
/// cosine of the angle a sink's fed direction must turn by before a new
/// one is written (~2 degrees): each write re-sorts a record population
/// (an indexed one whole, a draw list its visible records), so the gate
/// trades a bounded mis-order in motion against sort time and upload
/// bandwidth.
/// Set by feel; revisit against the splat-scale measurements
/// (okf/plans/gaussian-splats.md).
const ORDER_DIRECTION_EPS_COS: f64 = 0.99939;
/// The order feed's re-selection gate on the eye: the fraction of the
/// eye's distance to the node's box (its half diagonal when inside) the
/// eye must move before the view is fed again, so a packed population
/// re-culls and re-thins its runs. A move under it changes which runs
/// are in view and how big they project by less than the gate's share;
/// set by feel, measured on the Pixel 7 with the splat ladder
/// (okf/plans/splat-order-and-chunks.md).
const ORDER_VIEW_MOVE_FRACTION: f64 = 0.05;

/// A sorted target's state between flushes (`Spatial::set_draw_sort`).
#[derive(Default)]
struct DrawSort {
  /// The bound entries in the order last written; empty before the first.
  last: Vec<u64>,
  /// The eye and forward the last keying measured from, and the nearest
  /// bucketed (opaque or cutout) center's distance to the eye then.
  eye: [f64; 3],
  forward: [f64; 3],
  nearest: f64,
  /// A transparent entry was among the keyed: exact depth, so every view
  /// move re-keys.
  transparent: bool,
  /// A bound entry changed (bound, unbound, re-keyed, or its node
  /// touched): re-key whatever the view did.
  dirty: bool,
  /// The target's LOD view changed since the last keying.
  view_moved: bool,
}

/// The distance from `p` to the nearest point of the world-axis box (0
/// inside).
fn point_box_distance(p: [f64; 3], b: &Box3) -> f64 {
  let mut d2 = 0.0;
  for k in 0..3 {
    let gap = if p[k] < b[k] {
      b[k] - p[k]
    } else if p[k] > b[k + 3] {
      p[k] - b[k + 3]
    } else {
      0.0
    };
    d2 += gap * gap;
  }
  d2.sqrt()
}

/// Half the box's diagonal: the reach a move is measured against from
/// inside it.
fn box_half_diagonal(b: &Box3) -> f64 {
  let dx = b[3] - b[0];
  let dy = b[4] - b[1];
  let dz = b[5] - b[2];
  0.5 * (dx * dx + dy * dy + dz * dz).sqrt()
}

/// The total order of an f32 as unsigned bits (negative values below
/// positive, ascending both ways): the key's 32-bit depth term, which a
/// sort needs no more precision for.
fn ordered_bits(f: f32) -> u32 {
  let b = f.to_bits();
  if b & 0x8000_0000 != 0 {
    !b
  } else {
    b | 0x8000_0000
  }
}

/// An entry's packed sort key and its distance to the eye: the queue
/// above all, then render_order, then the depth term - the opaque and
/// cutout distance bucket ascending (front-to-back; the forward depth
/// under an orthographic view, where distance to the eye means nothing),
/// or the transparent forward depth descending (back-to-front). Bind
/// order breaks the ties.
fn draw_key(order: DrawOrder, center: [f64; 3], view: &LodView) -> (u64, f64) {
  let dx = center[0] - view.eye[0];
  let dy = center[1] - view.eye[1];
  let dz = center[2] - view.eye[2];
  let depth = dx * view.forward[0] + dy * view.forward[1] + dz * view.forward[2];
  let distance = if view.ortho { depth.abs() } else { (dx * dx + dy * dy + dz * dz).sqrt() };
  let term = if order.queue == DrawQueue::Transparent {
    !ordered_bits(depth as f32)
  } else {
    let bucket = (distance.max(ORDER_DISTANCE_FLOOR).log2() * ORDER_BUCKETS_PER_DOUBLING).floor() as i32;
    (bucket - ORDER_BUCKET_BASE).max(0) as u32
  };
  let ro = (order.render_order.clamp(-ORDER_RENDER_LIMIT, ORDER_RENDER_LIMIT) + ORDER_RENDER_LIMIT) as u64;
  (((order.queue as u64) << 53) | (ro << 32) | term as u64, distance)
}

/// A fade band's position is quantized to this many steps: the dither
/// hash is continuous, so 64 levels read as a smooth dissolve, and an
/// entry inside a band is rewritten only when its step changes instead
/// of every frame the camera moves.
const LOD_FADE_STEPS: f64 = 64.0;

/// A LOD group's configuration and its per-target choice.
struct LodGroup {
  levels: Vec<LodLevel>,
  /// The cross-fade band as a fraction of each threshold (0 = a hard
  /// switch with hysteresis).
  fade: f64,
  /// The target whose view population levels (record sinks) pick by;
  /// node levels pick per target and ignore it.
  reference: Option<u64>,
  /// One per target that has a view, in the order they were first met.
  states: Vec<LodState>,
}

/// A LOD group's choice on one target: the level drawn (`levels.len()` =
/// culled) and the band position - 1 = solid; below 1 the level keeps
/// that fraction of the pixels and the next level the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LodState {
  target: u64,
  level: u32,
  weight: f64,
}

/// The state a group holds on a target before its first evaluation:
/// unlike any computed one, so the first evaluation always publishes.
const LOD_UNSET: LodState = LodState { target: 0, level: u32::MAX, weight: 1.0 };

/// Pick the level for a measured size `c` (see `LodLevel`), given the
/// level currently held (`u32::MAX` for none yet). Hard switches keep the
/// current level inside its hysteresis band; a fade instead widens each
/// threshold `s` into the band `[s, s * (1 + fade))`, over which the
/// weight runs from 0 (all of the next level) to 1 (all of this one).
fn select_level(levels: &[LodLevel], fade: f64, current: u32, c: f64) -> (u32, f64) {
  let n = levels.len() as u32;
  let plain = |c: f64| levels.iter().position(|l| c >= l.size).map(|p| p as u32).unwrap_or(n);
  if fade > 0.0 {
    let level = plain(c);
    if level < n {
      let s = levels[level as usize].size;
      let top = s * (1.0 + fade);
      if s > 0.0 && c < top {
        let t = ((c - s) / (top - s)).clamp(0.0, 1.0);
        return (level, (t * LOD_FADE_STEPS).round() / LOD_FADE_STEPS);
      }
    }
    return (level, 1.0);
  }
  if current < n {
    let above_floor = c >= levels[current as usize].size;
    let below_ceiling = current == 0 || c < levels[current as usize - 1].size * (1.0 + LOD_HYSTERESIS);
    if above_floor && below_ceiling {
      return (current, 1.0);
    }
  } else if current == n && n > 0 && c < levels[n as usize - 1].size * (1.0 + LOD_HYSTERESIS) {
    return (n, 1.0);
  }
  (plain(c), 1.0)
}

/// The projected size of a sphere: its diameter as a fraction of the
/// viewport height under `view`.
fn projected_size(view: &LodView, center: [f64; 3], radius: f64) -> f64 {
  let d = if view.ortho {
    1.0
  } else {
    let dx = center[0] - view.eye[0];
    let dy = center[1] - view.eye[1];
    let dz = center[2] - view.eye[2];
    (dx * dx + dy * dy + dz * dz).sqrt().max(LOD_MIN_DISTANCE)
  };
  view.bias * radius * view.focal / d
}

/// The LOD view of a target seeing through `view` (world to camera, a
/// rigid transform) and `proj` (camera to clip), both column-major: the
/// eye is the view's inverse translation, the forward its negated z row
/// (the camera looks down -z), the focal factor the magnitude of
/// `proj[5]` (positive whatever clip flip the projection bakes in), and
/// an orthographic projection is told by its constant w (`proj[15]`).
pub(crate) fn derive_lod_view(view: &Mat4, proj: &Mat4, bias: f64, origin: [f64; 3]) -> LodView {
  // The eye is the camera's world position, the inverse view's
  // translation, and forward its -z axis there: exact for any invertible
  // view, a 2d camera whose view matrix carries its zoom as a scale
  // included (the transpose shortcut for a rigid view put that eye a
  // zoom's worth short of the camera, 10^6 px off for a world 10^7 px
  // out, and a grid enumerated the gap). A singular view keeps the rigid
  // reading rather than no eye at all.
  let v = view;
  let (eye, forward) = match math::invert(view) {
    Some(inv) => {
      let f = [-inv[8], -inv[9], -inv[10]];
      let len = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
      let forward = if len > 0.0 { [f[0] / len, f[1] / len, f[2] / len] } else { f };
      ([inv[12], inv[13], inv[14]], forward)
    }
    None => (
      [
        -(v[0] * v[12] + v[1] * v[13] + v[2] * v[14]),
        -(v[4] * v[12] + v[5] * v[13] + v[6] * v[14]),
        -(v[8] * v[12] + v[9] * v[13] + v[10] * v[14]),
      ],
      [-v[2], -v[6], -v[10]],
    ),
  };
  // The view is in the target's origin space; the eye is wanted in the
  // world the nodes live in.
  let eye = [eye[0] + origin[0], eye[1] + origin[1], eye[2] + origin[2]];
  LodView { eye, forward, focal: proj[5].abs(), ortho: proj[15] != 0.0, bias }
}

/// The level a target draws for a sink without fade support: the band's
/// majority side.
fn dominant_level(state: &LodState) -> u32 {
  // The band midpoint: below it the next level holds most of the pixels.
  const HALF: f64 = 0.5;
  if state.weight >= HALF {
    state.level
  } else {
    state.level + 1
  }
}

/// How an instance-record sink projects the node's transform into its
/// slot's floats. `Pose2D` is `[x, y, angle, sx, sy, skew, side]`: xy
/// translation, the rotation of the local x axis in the xy plane
/// (`atan2(m[1], m[0])`; the y axis' turn less a quarter when the x axis
/// has length 0), the xy axis lengths, `sy` negated when the
/// matrix mirrors (negative 2x2 determinant) so handedness survives the
/// round trip, and the turn of the y axis away from a right angle (0
/// without shear; a per-axis scale over a turned child gives one): the
/// plane's 2x2 is rebuilt exactly as column 0 `sx * (cos angle, sin
/// angle)` and column 1 `sy * (-sin(angle + skew), cos(angle + skew))`,
/// Godot's rotation, scale, skew decomposition, a collapsed axis
/// included. `side` is the node's clamp side (`clamp_side`, in the
/// record's frame) while it clamps (`Spatial::set_screen_clamp`), else 0,
/// which a clamp with both bounds off ignores: what a screen-size floor
/// or ceiling measures the
/// sprite by, which the pose alone cannot give (a 20 x 10 sprite under a
/// frame of `[0.1, 1]` and a 2 x 10 one under `[1, 1]` have the same
/// axes). A pose that covers no area (`math::plane_singular`) draws
/// nothing and stages the empty cull box. `Matrix` is the
/// whole matrix, 16 floats column-major: the per-instance model matrix a
/// vertex stage reads as four vec4 columns. Both project the WORLD
/// matrix, or, when the buffer's group carries an anchor (see
/// `set_instance_record`), the world matrix relative to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceProjection {
  Pose2D,
  Matrix,
}

/// How deep a node's ancestor chain `world_of` keeps on the stack: deeper
/// than any scene graph a frame recomposes in practice (a sprite under a
/// few groups, a long bone chain), so a pending world costs no allocation.
const WORLD_CHAIN_INLINE: usize = 64;

/// A hidden `Matrix` slot: zero scale with the translation's w kept at 1,
/// so the instance's vertices collapse to one point and its zero-area
/// triangles draw nothing. An all-zero matrix would leave w = 0, a
/// homogeneous point the clipper need not reject.
const HIDDEN_MATRIX: [f32; 16] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
/// Floats per `Pose2D` record slot: the decomposition (`pose2d`) and the
/// clamp side.
const POSE2D_FLOATS: usize = 7;
/// The decomposition's share of a `Pose2D` record: [x, y, angle, sx, sy,
/// skew].
const POSE2D_SHAPE_FLOATS: usize = 6;
/// A hidden `Pose2D` slot: zero scale collapses the quad.
const HIDDEN_POSE2D: [f32; POSE2D_FLOATS] = [0.0; POSE2D_FLOATS];

impl InstanceProjection {
  /// Floats per record slot.
  pub fn floats(&self) -> u32 {
    match self {
      InstanceProjection::Pose2D => POSE2D_FLOATS as u32,
      InstanceProjection::Matrix => 16,
    }
  }

  /// The slot of a hidden, unbound or destroyed node: draws nothing.
  fn hidden(&self) -> &'static [f32] {
    match self {
      InstanceProjection::Pose2D => &HIDDEN_POSE2D,
      InstanceProjection::Matrix => &HIDDEN_MATRIX,
    }
  }
}

/// Routes a projection of the node's world transform to slot `index` of a
/// vertex buffer used as an instance buffer: floats [index*stride,
/// (index+1)*stride) where stride is the projection's float count. The
/// bridge between the transform hierarchy and instanced rendering - one
/// node per drawn instance, the draw itself untouched. Writes batch: the
/// flush accumulates every slot into a staging mirror and publishes one
/// coalesced dirty range per buffer, so a thousand nodes moved by one
/// producer step cost one buffer write. A hidden node's slot takes the
/// projection's hidden record (zero scale collapses the instance); so
/// does an unbound or destroyed node's. `twin` is a second slot of the same
/// buffer that takes the same record and the same cull box: one node drawn
/// twice, at two places of the draw order (a glyph's outline under its run's
/// letters).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstanceRecordSink {
  pub buffer: u64,
  pub index: u32,
  pub twin: Option<u32>,
  pub projection: InstanceProjection,
}

impl InstanceRecordSink {
  /// The slots the record goes to.
  pub fn slots(&self) -> impl Iterator<Item = usize> {
    [Some(self.index), self.twin].into_iter().flatten().map(|slot| slot as usize)
  }

  /// How many slots the buffer needs to hold the record.
  pub fn extent(&self) -> usize {
    self.index.max(self.twin.unwrap_or(0)) as usize + 1
  }
}

/// Routes the node's world matrix, post-multiplied by a constant matrix,
/// to row `row` of a float texture: 16 floats (one column-major mat4, the
/// four rgba32f texels of that row) at `values[row*16, (row+1)*16)`. The
/// bridge between the transform hierarchy and matrix palettes a vertex
/// shader texelFetches - a skin's bone palette is joint nodes bound row by
/// row with `post` the joint's inverse bind. Writes batch like instance
/// records: the flush stages every changed row and publishes each dirty
/// texture once, whole. A node carries one texture slot per texture.
///
/// The texture's group may carry an ANCHOR node: published rows are then
/// `inverse(anchorWorld) * nodeWorld * post`, making the palette local to
/// the anchor (a model root keeps its skin palette in model space, so the
/// mesh's own `uModel` still places it). The anchor must be an ANCESTOR of
/// every bound node - only then does an anchor move restage every row (its
/// whole subtree recomputes); this is the consumer's contract, unchecked.
/// Rows update while hidden (a palette feeds a mesh whose own sink handles
/// visibility), and an unbound or destroyed node's row keeps its last
/// value (a zeroed bone matrix would collapse the vertices weighted to it;
/// teardown destroys the texture in the same batch anyway).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureSlotSink {
  pub texture: u64,
  pub row: u32,
  pub post: Mat4,
}

/// The palette sink's second row kind: the node's WEIGHTS register (a
/// mesh's morph target weights, `set_weights`) published as row `row` of
/// an rgba32f texture `row_floats / 4` texels wide - four weights per
/// texel, the register padded with zeros to the row (or cut to it). A
/// texture holds one kind of row: matrix rows or weights rows, never
/// both. Weights rows stage from the register, not the transform walk,
/// so a weights write costs no matrix recompute; the publish batches like
/// the matrix palettes - one whole-texture write per texture per flush.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeightsSlotSink {
  pub texture: u64,
  pub row: u32,
  pub row_floats: u32,
}

/// One palette texture's staging mirror and the sinks feeding it. For
/// matrix rows `values` holds `inverse(anchorWorld) * nodeWorld * post`
/// per row (16 floats), relativized in f64 as the row stages (the anchor
/// is an ancestor, so its world is fresh by then; `anchor_inv` caches the
/// inverse per flush like an instance group's); for weights rows it holds
/// the registers, `row_floats` per row. Both publish as they are, in the
/// GPU's f32.
struct PaletteGroup {
  anchor: Option<NodeId>,
  /// `inverse(anchorWorld)` as of flush `inv_flush`.
  anchor_inv: Mat4,
  inv_flush: u64,
  values: Vec<f32>,
  refs: u32,
  dirty: bool,
  row_floats: usize,
  weights: bool,
}

/// One instance buffer's staging mirror and the sinks feeding it: one
/// projection (so one stride) and one anchor per buffer.
struct InstanceGroup {
  projection: InstanceProjection,
  /// The node whose frame the records are relative to; None = world.
  anchor: Option<NodeId>,
  /// Without an anchor, the point the records are relative to
  /// (`set_instance_origin`; zero = plain world records): a consumer
  /// whose one buffer serves views far from the world's zero keeps the
  /// f32 records exact around here.
  origin: [f64; 3],
  /// `inverse(anchorWorld)` as of flush `inv_flush` (see `anchored`).
  anchor_inv: Mat4,
  inv_flush: u64,
  /// The records as the GPU takes them (f32); staged from the f64 walk,
  /// relative to the anchor.
  values: Vec<f32>,
  refs: u32,
  /// Dirty float range [lo, hi) into `values`; None = clean.
  dirty: Option<(usize, usize)>,
  /// Each slot's cull box in the record frame (`CELL_BOX_FLOATS` per
  /// slot), on a buffer that keeps them (`set_instance_boxes`); None
  /// otherwise.
  boxes: Option<Vec<f32>>,
}

impl InstanceGroup {
  fn stride(&self) -> usize {
    self.projection.floats() as usize
  }

  fn mark(&mut self, lo: usize, hi: usize) {
    self.dirty = match self.dirty {
      Some((a, b)) => Some((a.min(lo), b.max(hi))),
      None => Some((lo, hi)),
    };
  }

  /// Grow the mirror to hold `slots` records; a new slot starts hidden,
  /// so a gap between bound slots never publishes as raw zeros.
  fn reserve(&mut self, slots: usize) {
    let need = slots * self.stride();
    while self.values.len() < need {
      self.values.extend_from_slice(self.projection.hidden());
    }
    if let Some(boxes) = &mut self.boxes {
      while boxes.len() < slots * CELL_BOX_FLOATS {
        boxes.extend_from_slice(&CellBox::EMPTY.floats());
      }
    }
  }

  /// Stage slot `index`'s record; a no-op when it is unchanged.
  fn stage(&mut self, index: usize, values: &[f32]) {
    let at = index * self.stride();
    let slot = &mut self.values[at..at + values.len()];
    if slot != values {
      slot.copy_from_slice(values);
      self.mark(at, at + values.len());
    }
  }

  /// Stage slot `index`'s cull box; marks the slot dirty when it changed,
  /// so a box-only change publishes too.
  fn stage_box(&mut self, index: usize, cell: CellBox) {
    let stride = self.stride();
    let Some(boxes) = &mut self.boxes else { return };
    let at = index * CELL_BOX_FLOATS;
    let floats = cell.floats();
    if boxes[at..at + CELL_BOX_FLOATS] != floats {
      boxes[at..at + CELL_BOX_FLOATS].copy_from_slice(&floats);
      self.mark(index * stride, (index + 1) * stride);
    }
  }
}

/// A cull box's half extent on an axis it does not bound (a node without
/// bounds, or with culling off): far beyond any view, yet finite, so the
/// plane arithmetic stays exact.
const CULL_UNBOUNDED: f32 = 1e30;

/// The cosine of the angle between a pose's columns below which the pose
/// counts as unsheared (skew 0): a skew of 1e-12 radians moves no drawn
/// point by any amount a float vertex holds, and float noise in a turned,
/// uniformly scaled frame sits near 1e-16.
const SKEW_FREE: f64 = 1e-12;

/// The `Pose2D` decomposition of a world matrix (see `InstanceProjection`),
/// and whether it covers no area.
/// The skew is the y column's direction (with the mirror's sign taken
/// out) less the angle, wrapped to (-pi, pi]; the sign rule puts the sign
/// of the determinant on `sy`, so the skew's cosine is not negative and
/// the wrapped value lies in [-pi/2, pi/2]. A zero x axis takes its angle
/// from the y axis (skew 0), and a zero y axis has no skew, so the record
/// rebuilds the 2x2 for a collapsed axis as well.
fn pose2d(m: &Mat4) -> ([f64; POSE2D_SHAPE_FLOATS], bool) {
  let sx = (m[0] * m[0] + m[1] * m[1]).sqrt();
  let sy = (m[4] * m[4] + m[5] * m[5]).sqrt();
  let det = m[0] * m[5] - m[1] * m[4];
  // The collapse rule from the lengths at hand (`math::plane_singular`).
  let singular = math::singular_by(det, sx * sy);
  if sx == 0.0 {
    // Column 0 is zero, so the determinant is too and the sign is +1:
    // column 1 is sy * (-sin angle, cos angle).
    return ([m[12], m[13], (-m[4]).atan2(m[5]), 0.0, sy, 0.0], singular);
  }
  let sign = if det < 0.0 { -1.0 } else { 1.0 };
  let angle = m[1].atan2(m[0]);
  // Column 1 against column 0's direction and its perpendicular: its turn
  // away from the right angle is atan2(-sign * (c0 . c1), |det|), in
  // [-pi/2, pi/2] with no wrap. Columns at a right angle (no shear, the
  // common pose) skip the arc tangent.
  let dot = m[0] * m[4] + m[1] * m[5];
  let skew = if sy == 0.0 || dot.abs() <= SKEW_FREE * sx * sy { 0.0 } else { (-sign * dot).atan2(det.abs()) };
  ([m[12], m[13], angle, sx, sign * sy, skew], singular)
}

/// Hand `visit` every world-space triangle of a node that can touch the
/// world box `aabb`: its shape's, through the shape BVH walked with the
/// box in the node's frame (none when `world` has no inverse: a
/// collapsed node is a miss), or the twelve of its posed box carried by
/// `world` without one (exact for a flat box too: no inverse needed).
fn node_triangles(
  shapes: &mut pick::Shapes,
  shape: Option<ShapeId>,
  bounds: &Box3,
  world: &Mat4,
  aabb: &Box3,
  visit: &mut dyn FnMut([[f64; 3]; 3]),
) {
  let carry = |tri: [[f64; 3]; 3]| {
    [transform_point(world, tri[0]), transform_point(world, tri[1]), transform_point(world, tri[2])]
  };
  match shape {
    Some(sid) => {
      let Some(inv) = inverse_affine(world) else {
        return;
      };
      let local = world_box(aabb, &inv);
      shapes.visit_box(sid, &local, &mut |tri| visit(carry(tri)));
    }
    None => {
      for tri in box_triangles(bounds) {
        visit(carry(tri));
      }
    }
  }
}

/// The largest screen reach `floor_reach` answers, view pixels: far past
/// any display, so it never cuts a reach a quad on screen has, and finite,
/// so a reach over a denormal axis length (a quotient that overflows)
/// stays a number in a cell box and in a picker's candidate box.
const SCREEN_REACH_LIMIT: f64 = 1e7;

/// How far, in view pixels, a node with screen floor `floor` draws from
/// its pose position while the floor is in force: the furthest plane
/// corner of its posed box `b` from the origin of `frame`, the frame that
/// carries the box (the pose itself for a local box, the translation to
/// the position for a billboard), through the frame's 2x2, at the clamp
/// scale that puts the clamp side `side` (`clamp_side`, what the vertex
/// stage's clamp measures) on the floor: `floor / side`. The clamp scales
/// the quad about the pose position, the frame's origin, so an off-center
/// box needs no second rule, and the 2x2 carries any per-axis scale,
/// mirror or shear. 0 for a side of 0; at most `SCREEN_REACH_LIMIT`, which
/// only a node's own size going to 0 can reach.
fn floor_reach(floor: f64, b: &Box3, frame: &Mat4, side: f64) -> f64 {
  if side.is_nan() || side <= 0.0 {
    return 0.0;
  }
  let mut far = 0.0f64;
  for x in [b[0], b[3]] {
    for y in [b[1], b[4]] {
      far = far.max((frame[0] * x + frame[4] * y).hypot(frame[1] * x + frame[5] * y));
    }
  }
  (far * floor / side).min(SCREEN_REACH_LIMIT)
}

/// A floored node's screen reach (`floor_reach`) in its record frame:
/// `m` is its pose there, `own` its own scale, and `to_record` carries a
/// world matrix into the frame. A local box rides `m`; a billboard is
/// posed in the world and its frame carried into the record frame, as
/// `stage_pose` poses its cull box. The side is measured on `m`, the
/// matrix the record carries. 0 without a floor.
fn bound_reach(
  floor: f64,
  bound: &Bound,
  world: &Mat4,
  m: &Mat4,
  own: [f64; 3],
  mut to_record: impl FnMut(&Mat4) -> Mat4,
) -> f64 {
  if floor == 0.0 {
    return 0.0;
  }
  let (b, frame) = match bound {
    Bound::Box(b) => (*b, *m),
    Bound::Billboard(_) => {
      let (b, frame) = bound.posed(world);
      (b, to_record(&frame))
    }
  };
  floor_reach(floor, &b, &frame, clamp_side(m, own))
}

/// The top ancestor of node `i`: the root its world is named by.
fn top_of(nodes: &[Node], mut i: u32) -> u32 {
  while let Some(p) = nodes[i as usize].parent {
    i = p;
  }
  i
}

/// The twelve triangles of a local box, two per face; every test they
/// feed is two-sided, so the winding is immaterial.
fn box_triangles(bounds: &Box3) -> [[[f64; 3]; 3]; 12] {
  // Corner i has bit 0 = max x, bit 1 = max y, bit 2 = max z.
  let corner = |i: usize| -> [f64; 3] {
    [
      if i & 1 != 0 { bounds[3] } else { bounds[0] },
      if i & 2 != 0 { bounds[4] } else { bounds[1] },
      if i & 4 != 0 { bounds[5] } else { bounds[2] },
    ]
  };
  const FACES: [[usize; 4]; 6] = [[0, 2, 6, 4], [1, 3, 7, 5], [0, 1, 5, 4], [2, 3, 7, 6], [0, 1, 3, 2], [4, 5, 7, 6]];
  let mut out = [[[0.0; 3]; 3]; 12];
  for (f, face) in FACES.iter().enumerate() {
    out[f * 2] = [corner(face[0]), corner(face[1]), corner(face[2])];
    out[f * 2 + 1] = [corner(face[0]), corner(face[2]), corner(face[3])];
  }
  out
}

/// The nearest of a local box's twelve triangles along the local ray:
/// (t, unnormalized local normal), or None.
fn ray_box(bounds: &Box3, o: [f64; 3], d: [f64; 3]) -> Option<(f64, [f64; 3])> {
  let mut best: Option<(f64, [f64; 3])> = None;
  for [a, b, c] in box_triangles(bounds) {
    if let Some((t, _, _, n)) = pick::ray_points(a, b, c, o, d) {
      if best.is_none_or(|(bt, _)| t < bt) {
        best = Some((t, n));
      }
    }
  }
  best
}

/// A world box's bounding sphere (center, half diagonal); without a box
/// the matrix's translation at radius 0.
fn sphere_of(b: Option<Box3>, world: &Mat4) -> ([f64; 3], f64) {
  match b {
    Some(b) => {
      let c = [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0];
      let e = [(b[3] - b[0]) / 2.0, (b[4] - b[1]) / 2.0, (b[5] - b[2]) / 2.0];
      (c, (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt())
    }
    None => ([world[12], world[13], world[14]], 0.0),
  }
}

struct Node {
  generation: u32,
  alive: bool,
  parent: Option<u32>,
  children: Vec<u32>,
  position: [f64; 3],
  rotation: [f64; 4],
  scale: [f64; 3],
  local: Mat4,
  world: Mat4,
  /// The local matrix needs recomposing from position/rotation/scale.
  local_dirty: bool,
  /// Queued for the next flush (a transform, visibility or parent change).
  queued: bool,
  /// Recomputed or re-shown by this flush's walk: the cull pass re-tests
  /// every sink (a target's frustum moving re-tests them anyway).
  queued_touch: bool,
  visible: bool,
  /// Effective visibility as of the last flush (every ancestor visible too).
  shown: bool,
  /// On its way out (`exit`): still painted, invisible to every query,
  /// freed when its exit tracks settle and its leaving children are gone.
  leaving: bool,
  /// In a frame, or about to be: a start pass has run since it was created
  /// (`start_enter_transitions`). `exit` frees one that is not at once.
  in_frame: bool,
  /// The node's own time scale, when it declares one (`set_time_scale`):
  /// the rate of its subtree down to the next declaring node.
  time_scale: Option<f64>,
  /// The rate the node's motion runs at: its own declaration, else the
  /// nearest declaring ancestor's, else 1; a leaving node's own
  /// declaration does not count. Kept current by `inherit_rate` on every
  /// declaration, parent change and exit.
  rate: f64,
  /// One per target.
  sinks: Vec<BoundSink>,
  /// What the node is in the index (a local tight box, or a billboard
  /// whose box the pose derives, `Bound::posed`); with one the node has a
  /// leaf in the index.
  bound: Option<Bound>,
  leaf: Option<u32>,
  /// A local box for culling ONLY (a skeleton joint's influence region):
  /// keeps the node out of the picking index while its world box still
  /// follows the flush. Culling reads this, else `bound`.
  cull_bounds: Option<Box3>,
  /// The world-axis box of `cull_bounds`/`bound` as of the last
  /// recompute; None without either.
  world_box: Option<Box3>,
  /// Whether frustums gate this node's draw sinks at all (the per-object
  /// opt-out for geometry a vertex stage moves beyond its box).
  cull: bool,
  /// Whether the node's box is a SOLID to the volume queries (overlap,
  /// sweep, the mover; default true): false keeps a box in the picking
  /// index for rays alone - a record population's box stands for
  /// instances a ray can name but a body should not be walled by.
  collide: bool,
  /// World units the frustum test widens the box by on every side.
  cull_margin: f64,
  /// The node has a screen-size floor or ceiling (`set_screen_clamp`; its
  /// floor and staged reach are in `Spatial::screen_clamps`, off this hot
  /// struct): only then does the core compute its clamp side, for its pose
  /// record and for a draw sink that takes `uClampSide`.
  clamps: bool,
  /// Nodes whose world boxes, united, stand in for this node's own in the
  /// frustum test (a skinned part culled by its joints' boxes, so the box
  /// follows the pose). Empty = the node's own box.
  cull_group: Vec<NodeId>,
  /// Nodes whose cull group this node is in: a move here re-tests them.
  cull_owners: Vec<NodeId>,
  /// The geometry the node stands for: its local box, and the picking
  /// narrowphase when the shape names triangles. None = the bound set by
  /// set_bounds or set_billboard_bounds only.
  shape: Option<ShapeId>,
  /// Layer membership bitmask the queries test against their mask
  /// (default 1, Three's Object3D.layers).
  layers: u32,
  /// One per target.
  slots: Vec<SharedSlotSink>,
  /// One per texture.
  texture_slots: Vec<TextureSlotSink>,
  /// The node's weights register (morph target weights): written by
  /// `set_weights`, published through `weights_slots`.
  weights: Vec<f64>,
  /// One per texture.
  weights_slots: Vec<WeightsSlotSink>,
  /// In `weights_dirty` already.
  weights_queued: bool,
  /// The node's declared rest pose (`set_rest`): what the animation rigs
  /// compose over and the spring chains settle to. None = the pose as
  /// it stands when something first needs a rest.
  rest: Option<RestPose>,
  /// One per LOD level (one for a plain population); `record_level`
  /// names the one holding the pose, the others hold the hidden record.
  records: Vec<InstanceRecordSink>,
  record_level: u32,
  /// The record slot holds this node's shown pose (false = zeroed or
  /// never written; the next shown flush writes it).
  record_on: bool,
  /// The LOD group this node heads (`set_lod`).
  lod: Option<Box<LodGroup>>,
  /// This node is a level of its parent's group: (group index, level).
  lod_level: Option<(u32, u32)>,
  /// The nearest level this node lies under, itself included, as of the
  /// last walk - what the gate tests; inherited like `shown`.
  lod_scope: Option<(u32, u32)>,
  /// Moved this flush: the LOD pass re-measures it (a group, or a node
  /// with population levels).
  lod_check: bool,
  /// The residency region this node is (`set_region`): wanted while
  /// within its margins of a viewer's view volume.
  region: Option<Box<residency::Region>>,
  /// The residency grids this node places (GridSpec::node): while any,
  /// a move sets `grids_moved` for the residency pass.
  placed_grids: u32,
  /// The occluder this node carries (`set_occluder`): its triangles in
  /// node space, rasterized under the node's world matrix while shown.
  occluder: Option<Box<Occluder>>,
  /// Audio emitters and listeners bound to this node (`emitters.rs`):
  /// while any, a move sets `audio_moved` for the emitter pass.
  audio_refs: u32,
  audio_moved: bool,
}

/// A clamping node's screen floor and the reach its record staged last
/// (`Spatial::screen_clamps`).
#[derive(Clone, Copy, Debug, Default)]
struct ScreenClamp {
  /// The floor, view pixels; 0 for a node with a ceiling alone.
  floor: f64,
  /// The reach (`floor_reach`) its floor gives the pose its record staged
  /// last, view pixels; 0 without a floor, a record or an area. What
  /// `screen_reach` answers from, so a pick walks no pose.
  staged_reach: f64,
}

#[derive(Default)]
pub struct Spatial {
  nodes: Vec<Node>,
  free: Vec<u32>,
  queue: Vec<u32>,
  bvh: Bvh,
  pub(crate) shapes: pick::Shapes,
  shared: HashMap<(u64, String), SharedGroup>,
  instances: HashMap<u64, InstanceGroup>,
  palettes: HashMap<u64, PaletteGroup>,
  /// Nodes whose weights register changed since the last flush.
  weights_dirty: Vec<u32>,
  /// The weights tracks' advance buffer, reused across frames.
  weights_scratch: Vec<f64>,
  transitions: NodeTransitions,
  clips: clips::ClipSet,
  rigs: rig::RigSet,
  springs: springs::SpringSet,
  ik: ik::IkSet,
  /// Per target, its view and projection as set (`set_view`), what the
  /// frustum, LOD view and occlusion raster derive from together with
  /// the origin.
  views: HashMap<u64, (Mat4, Mat4)>,
  /// Per target, its render origin (`set_origin`; absent = zero): what
  /// every f32 the target receives is relative to.
  origins: HashMap<u64, [f64; 3]>,
  /// Targets whose origin moved since the last flush, with the summed
  /// difference (old minus new) their written entries shift by.
  origin_shifts: Vec<(u64, [f64; 3])>,
  /// Per buffer, the record origin declared for it (`set_instance_origin`),
  /// kept apart from the group so a declaration before the first bind
  /// holds.
  instance_origins: HashMap<u64, [f64; 3]>,
  /// The buffers whose record slots stage a cull box beside the record
  /// (`set_instance_boxes`), kept apart from the group like the origins.
  instance_boxes: HashSet<u64>,
  /// The nodes that clamp (`set_screen_clamp`: a floor or a ceiling), by
  /// index: their floor and staged reach. What `screen_reach` walks (the
  /// floored ones), so its cost is their count; empty, it costs the flush
  /// nothing. A freed node leaves it.
  screen_clamps: HashMap<u32, ScreenClamp>,
  /// `screen_reach`'s answers per root, kept until something that feeds
  /// them changes (`reach_dirty`).
  reach_cache: HashMap<NodeId, f64>,
  /// A floored node's staged reach, its floor, its visibility, its place
  /// in the tree or its membership changed since `reach_cache` was filled:
  /// the next `screen_reach` refills it.
  reach_dirty: bool,
  /// Per target, the clip volume its draw sinks are gated by, derived
  /// from its view (`set_view`; a target without one never culls).
  frustums: HashMap<u64, Frustum>,
  /// Targets whose frustum changed since the last flush: every sink on
  /// them is re-tested by the cull pass.
  frustum_dirty: Vec<u64>,
  /// Nodes the walk recomputed or re-shown this flush: the cull pass
  /// re-tests their sinks even when no frustum moved.
  touched: Vec<u32>,
  /// Counts flushes: what per-flush caches (an instance group's anchor
  /// inverse) are stamped with.
  flush_id: u64,
  /// Per target, what projected size is measured with, derived from its
  /// view (`set_view`; a target without one draws every group's first
  /// level).
  lod_views: HashMap<u64, LodView>,
  /// Per target, the bias its LOD view carries (`set_lod_bias`; absent =
  /// 1), kept apart so it survives the next view write.
  lod_bias: HashMap<u64, f64>,
  /// Per target, the target whose view its LOD measurement follows
  /// instead of its own (`set_lod_reference`).
  lod_references: HashMap<u64, u64>,
  /// Targets whose LOD groups switch hard whatever band they declare
  /// (`set_lod_fade(target, false)`): no cross-fade draws both levels of a
  /// group there.
  lod_hard: HashSet<u64>,
  /// Targets whose view changed since the last flush: every group is
  /// re-measured on them by the LOD pass.
  lod_dirty: Vec<u64>,
  /// The nodes heading a LOD group (dead ones drop at the next pass).
  lod_groups: Vec<u32>,
  /// The nodes carrying more than one record sink: population members
  /// whose level the LOD pass picks.
  lod_records: Vec<u32>,
  /// Groups and population members the walk moved this flush.
  lod_moved: Vec<u32>,
  /// Per target ordering its bound entries (`set_draw_sort`): the sort's
  /// state between flushes.
  draw_sorts: HashMap<u64, DrawSort>,
  /// The nodes holding at least one order-feed draw sink
  /// (`DrawSink::view_feed`); pruned lazily by the feed pass.
  view_feeds: Vec<u32>,
  /// Bind order counter: every draw sink bound takes the next value.
  bind_seq: u64,
  /// The residency gate: viewers, grids, the pending enters and the
  /// events owed (`residency.rs`).
  residency: residency::Residency,
  /// The nodes carrying a region (dead ones drop at the next pass).
  region_nodes: Vec<u32>,
  /// A region moved or was declared this flush: the pass re-tests it
  /// against every viewer.
  regions_moved: bool,
  /// A node placing a grid moved this flush: the pass re-reads the
  /// placements and re-enumerates the moved grids under every viewer.
  grids_moved: bool,
  /// Per target with occlusion on (`set_occlusion`): its depth buffer.
  occlusion: HashMap<u64, OcclusionTarget>,
  /// Per target with a view: its view-projection and projection, what an
  /// occlusion build rasterizes under.
  view_projs: HashMap<u64, (Mat4, Mat4)>,
  /// The nodes carrying an occluder (dead or cleared ones drop at the
  /// next build).
  occluders: Vec<u32>,
  /// An occluder moved, changed, or was shown or hidden this flush: every
  /// occlusion buffer rebuilds.
  occluders_moved: bool,
  /// Targets whose occlusion buffer was rebuilt or dropped this flush:
  /// every sink on them is re-tested by the cull pass.
  occlusion_retest: Vec<u64>,
  /// Spatial audio: the listeners, the bound voices and the view frames
  /// (`emitters.rs`).
  emitters: emitters::EmitterSet,
}

/// The layer mask a node starts with: layer 0 alone, Three's default.
const DEFAULT_LAYERS: u32 = 1;

fn index(id: NodeId) -> usize {
  (id & 0xffff_ffff) as usize
}

/// `resolve` as a free function over the node table, for the walk's split
/// borrows: the live node `id` names, if it is still that node.
fn node_at(nodes: &[Node], id: NodeId) -> Option<&Node> {
  nodes.get(index(id)).filter(|n| n.alive && n.generation == generation(id))
}

fn generation(id: NodeId) -> u32 {
  (id >> 32) as u32
}

/// The rate of a live node, None for a dead id (`resolve` over a borrowed
/// node list, for the transition pass, which holds the arena's
/// transitions mutably at the same time).
fn rate_in(nodes: &[Node], id: NodeId) -> Option<f64> {
  let n = nodes.get(index(id))?;
  (n.alive && n.generation == generation(id)).then_some(n.rate)
}

impl Spatial {
  pub fn new() -> Self {
    Self::default()
  }

  fn resolve(&self, id: NodeId) -> Result<u32, String> {
    let i = index(id);
    match self.nodes.get(i) {
      Some(n) if n.alive && n.generation == generation(id) => Ok(i as u32),
      _ => Err(format!("spatial node {id} not found")),
    }
  }

  fn enqueue(&mut self, i: u32) {
    let n = &mut self.nodes[i as usize];
    if !n.queued {
      n.queued = true;
      self.queue.push(i);
    }
  }

  /// A new root node with the given local transform; `visible` false hides
  /// its whole subtree. Starts queued, so the first flush computes it.
  pub fn create(&mut self, position: [f64; 3], rotation: [f64; 4], scale: [f64; 3], visible: bool) -> NodeId {
    let fresh = Node {
      generation: 0,
      alive: true,
      parent: None,
      children: Vec::new(),
      position,
      rotation,
      scale,
      local: IDENTITY,
      world: IDENTITY,
      local_dirty: true,
      queued: false,
      queued_touch: false,
      visible,
      shown: false,
      leaving: false,
      in_frame: false,
      time_scale: None,
      rate: 1.0,
      sinks: Vec::new(),
      bound: None,
      leaf: None,
      cull_bounds: None,
      world_box: None,
      cull: true,
      collide: true,
      cull_margin: 0.0,
      clamps: false,
      cull_group: Vec::new(),
      cull_owners: Vec::new(),
      shape: None,
      layers: DEFAULT_LAYERS,
      slots: Vec::new(),
      texture_slots: Vec::new(),
      weights: Vec::new(),
      weights_slots: Vec::new(),
      weights_queued: false,
      rest: None,
      records: Vec::new(),
      record_level: 0,
      record_on: false,
      lod: None,
      lod_level: None,
      lod_scope: None,
      lod_check: false,
      region: None,
      placed_grids: 0,
      occluder: None,
      audio_refs: 0,
      audio_moved: false,
    };
    let i = match self.free.pop() {
      Some(i) => {
        let generation = self.nodes[i as usize].generation.wrapping_add(1);
        self.nodes[i as usize] = Node { generation, ..fresh };
        i
      }
      None => {
        self.nodes.push(fresh);
        (self.nodes.len() - 1) as u32
      }
    };
    self.enqueue(i);
    let id = ((self.nodes[i as usize].generation as u64) << 32) | i as u64;
    // Owed an enter animation at the next advance, should its declaration
    // (set any time before then) carry `from` values.
    self.transitions.entering.push(id);
    id
  }

  /// Free a node NOW, exit or no exit: its children become roots (the
  /// consumer tears a subtree down node by node, so they are usually gone
  /// in the same batch), except leaving ones, which are freed with it - a
  /// corpse never outlives the parent whose frame it was animating in.
  /// Draw sinks are dropped without a write: the entries they pointed at
  /// are the consumer's to remove. On a leaving node this is the cancel
  /// (a re-add, a dispose): the node frees where it stands and lands in
  /// `take_freed` like a settled exit would.
  pub fn destroy(&mut self, id: NodeId) -> Result<(), String> {
    let i = self.resolve(id)?;
    let parent = self.nodes[i as usize].parent;
    self.free_node(i);
    // The parent may have been waiting on this child alone.
    if let Some(p) = parent {
      if self.nodes[p as usize].leaving {
        self.check_exit(p);
      }
    }
    Ok(())
  }

  fn free_node(&mut self, i: u32) {
    let id = self.id_of(i);
    self.node_audio_freed(id);
    if let Some(p) = self.nodes[i as usize].parent {
      self.nodes[p as usize].children.retain(|&c| c != i);
    }
    let children = std::mem::take(&mut self.nodes[i as usize].children);
    for c in children {
      if self.nodes[c as usize].leaving {
        self.nodes[c as usize].parent = None;
        self.free_node(c);
      } else {
        // A root now: its time runs at its own declaration or at 1.
        self.nodes[c as usize].parent = None;
        self.inherit_rate(c);
        self.enqueue(c);
      }
    }
    if let Some(leaf) = self.nodes[i as usize].leaf.take() {
      self.bvh.remove(leaf);
    }
    // A floored node going, or any node whose floored descendants become
    // roots of their own: the cached reaches may name another tree now.
    if !self.screen_clamps.is_empty() {
      self.reach_dirty = true;
    }
    self.screen_clamps.remove(&i);
    for slot in std::mem::take(&mut self.nodes[i as usize].slots) {
      self.release_slot(&slot);
    }
    for slot in std::mem::take(&mut self.nodes[i as usize].texture_slots) {
      self.release_texture_slot(&slot);
    }
    for slot in std::mem::take(&mut self.nodes[i as usize].weights_slots) {
      self.release_weights_slot(&slot);
    }
    for record in std::mem::take(&mut self.nodes[i as usize].records) {
      self.release_record(&record);
    }
    self.clear_lod(i);
    self.residency.end_region(i, &mut self.nodes[i as usize]);
    if self.nodes[i as usize].placed_grids > 0 {
      self.residency.end_placed_grids(i);
      self.nodes[i as usize].placed_grids = 0;
    }
    self.transitions.configs.remove(&id);
    self.transitions.cancel_node(id);
    let n = &mut self.nodes[i as usize];
    if n.leaving {
      self.transitions.freed.push(id);
    }
    n.alive = false;
    n.leaving = false;
    n.parent = None;
    for b in n.sinks.drain(..) {
      if let Some(sort) = self.draw_sorts.get_mut(&b.sink.target) {
        sort.dirty = true;
      }
    }
    n.bound = None;
    n.cull_bounds = None;
    n.world_box = None;
    n.cull_group.clear();
    n.cull_owners.clear();
    n.shape = None;
    if n.occluder.take().is_some() {
      self.occluders_moved = true;
      self.emitters.occluders_changed = true;
    }
    n.lod_level = None;
    n.lod_scope = None;
    n.lod_check = false;
    n.record_level = 0;
    self.free.push(i);
  }

  /// Let go of a node the way its declaration says: every component with
  /// an `exit` animates from where it is now (mid-flight included) to its
  /// exit value, on the exit's own motion, and the node becomes LEAVING -
  /// still painted and flushed, skipped by every query (`collider`),
  /// refused as a parent - until its exit tracks have settled and no
  /// leaving child remains under it, when it frees and lands in
  /// `take_freed`. Children the consumer let go of first are those leaving
  /// children, so a subtree torn down children-first frees root-last, each
  /// corpse in its parent's frame to the end; a child still alive stays
  /// put and becomes a root at the free, as with `destroy`. Returns whether
  /// the node is now leaving: nothing to animate (no exit declared, every
  /// exit value already held, nothing leaving below) frees it at once and
  /// returns false, so the caller can clean up synchronously. No settle
  /// event fires for an exit track, and a second `exit` on a leaving node
  /// changes nothing.
  ///
  /// A node that no start pass has seen yet has been in no frame: created
  /// and let go of between two of them, it has nothing to leave from and
  /// plays no exit. The render tree has the same rule for its elements and
  /// one more, for an element that was in frames and never painted; the
  /// arena does not know what was drawn, so here every node that was in a
  /// frame plays its exit.
  ///
  /// Under a stagger group (an ancestor declaring `stagger_ms`) the exit
  /// does not start here: the node is leaving at once, and the advance
  /// starts every exit let go of under the group this frame in TREE order
  /// (`start_staggered_exits`), so the cascade reads the same whoever tore
  /// the subtree down and in whatever order - a component unmount (Solid
  /// disposes children last-first), an imperative destroy (first-to-last)
  /// and the element tree's own exit walk all leave first-to-last.
  pub fn exit(&mut self, id: NodeId) -> Result<bool, String> {
    let i = self.resolve(id)?;
    if self.nodes[i as usize].leaving {
      return Ok(true);
    }
    // A leaving node is invisible to every query: a floored one stops
    // counting in `screen_reach` now, not at its free.
    if !self.screen_clamps.is_empty() {
      self.reach_dirty = true;
    }
    let now = self.transitions.now_ms;
    let in_frame = self.nodes[i as usize].in_frame;
    let has_exit = in_frame
      && self.transitions.configs.get(&id).is_some_and(|c| COMPONENTS.iter().any(|&component| c.has_exit(component)));
    if has_exit && self.stagger_group_of(i).is_some() {
      self.transitions.staggered_exits.push((id, now));
      self.nodes[i as usize].leaving = true;
      self.inherit_rate(i);
      return Ok(true);
    }
    let started = in_frame && self.start_exit_tracks(i, now, 0.0);
    let waiting = self.nodes[i as usize].children.iter().any(|&c| self.nodes[c as usize].leaving);
    if !started && !waiting {
      self.free_node(i);
      return Ok(false);
    }
    self.nodes[i as usize].leaving = true;
    self.inherit_rate(i);
    Ok(true)
  }

  /// One node's exit tracks: per declared exit, a track from the
  /// component's current value (or a held write, with the exit's delay plus
  /// `stagger_ms`) as of `at_ms`. Returns whether anything started or
  /// waits.
  fn start_exit_tracks(&mut self, i: u32, at_ms: f64, stagger_ms: f64) -> bool {
    let id = self.id_of(i);
    let Some(config) = self.transitions.configs.get(&id).cloned() else {
      return false;
    };
    let n = &self.nodes[i as usize];
    let (cur_p, cur_q, cur_s) = (lanes3(n.position), n.rotation, lanes3(n.scale));
    let ends = [
      (Component::Position, cur_p, config.position.and_then(|e| e.exit.map(|x| (lanes3(x.value), x.motion)))),
      (Component::Scale, cur_s, config.scale.and_then(|e| e.exit.map(|x| (lanes3(x.value), x.motion)))),
      (Component::Rotation, cur_q, config.rotation.and_then(|e| e.exit.map(|x| (x.value, x.motion)))),
    ];
    let mut started = false;
    for (component, current, end) in ends {
      let Some((to, motion)) = end else { continue };
      let delay_ms = motion.delay_ms + stagger_ms;
      if delay_ms > 0.0 {
        self.transitions.schedule(PendingWrite {
          node: id,
          component,
          to,
          spec: motion.spec,
          remaining_ms: delay_ms as f64,
          since_ms: at_ms,
        });
        started = true;
      } else {
        self.transitions.unschedule(id, component);
        started |= self.transitions.apply(id, component, current, to, motion.spec, TrackStart::now(at_ms));
      }
    }
    if let Some(x) = config.weights.and_then(|e| e.exit) {
      let delay_ms = x.motion.delay_ms + stagger_ms;
      if delay_ms > 0.0 {
        self.transitions.schedule_weights(PendingWeights {
          node: id,
          to: x.value,
          spec: x.motion.spec,
          remaining_ms: delay_ms as f64,
          since_ms: at_ms,
        });
        started = true;
      } else {
        self.transitions.unschedule_weights(id);
        let current = self.nodes[i as usize].weights.clone();
        started |= self.transitions.retarget_weights(id, &current, &x.value, x.motion.spec, TrackStart::now(at_ms));
      }
    }
    started
  }

  /// The exits let go of under stagger groups since the last advance,
  /// started now: grouped by their stagger ancestor, each group's members
  /// in pre-order under it (children order, depth first), indexed in that
  /// order. Each runs as of the clock it was let go of at, so a late
  /// advance changes nothing. A member whose group is gone since plays
  /// unstaggered; one that starts nothing (its exit value already held,
  /// index 0) goes to `exit_checks`, which may free it.
  fn start_staggered_exits(&mut self, exit_checks: &mut Vec<NodeId>) {
    let batch = std::mem::take(&mut self.transitions.staggered_exits);
    if batch.is_empty() {
      return;
    }
    let mut groups: Vec<(u32, Vec<(NodeId, f64)>)> = Vec::new();
    for (id, at_ms) in batch {
      let Ok(i) = self.resolve(id) else {
        continue;
      };
      match self.stagger_group_of(i) {
        Some((g, _)) => match groups.iter_mut().find(|(gi, _)| *gi == g) {
          Some((_, members)) => members.push((id, at_ms)),
          None => groups.push((g, vec![(id, at_ms)])),
        },
        None => {
          if !self.start_exit_tracks(i, at_ms, 0.0) {
            exit_checks.push(id);
          }
        }
      }
    }
    for (g, mut members) in groups {
      let ranks = self.preorder_ranks(g);
      members.sort_by_key(|(id, _)| ranks.get(&(index(*id) as u32)).copied().unwrap_or(usize::MAX));
      let gid = self.id_of(g);
      let stagger_ms = self.transitions.configs.get(&gid).and_then(|c| c.stagger_ms).unwrap_or(0.0);
      for (id, at_ms) in members {
        let Ok(i) = self.resolve(id) else {
          continue;
        };
        let stagger = self.transitions.stagger_index(gid, true) as f64 * stagger_ms;
        if !self.start_exit_tracks(i, at_ms, stagger) {
          exit_checks.push(id);
        }
      }
    }
  }

  /// Every node under `root` (itself excluded) by its pre-order rank:
  /// children order, depth first - the order the element tree's exit walk
  /// numbers a cascade in.
  fn preorder_ranks(&self, root: u32) -> HashMap<u32, usize> {
    let mut ranks = HashMap::new();
    let mut stack: Vec<u32> = self.nodes[root as usize].children.iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
      ranks.insert(i, ranks.len());
      stack.extend(self.nodes[i as usize].children.iter().rev().copied());
    }
    ranks
  }

  /// A leaving node's free gate: free it once no declared exit still
  /// runs or waits on it and no leaving child remains, then look at its
  /// parent, which may have been waiting on exactly this child.
  fn check_exit(&mut self, i: u32) {
    let n = &self.nodes[i as usize];
    if !n.alive || !n.leaving {
      return;
    }
    let id = self.id_of(i);
    // An exit still waiting for its place in a cascade has not run yet.
    if self.transitions.staggered_exits.iter().any(|(node, _)| *node == id) {
      return;
    }
    if let Some(config) = self.transitions.configs.get(&id) {
      for component in COMPONENTS {
        if config.has_exit(component) && self.transitions.any_running(id, component) {
          return;
        }
      }
    }
    if n.children.iter().any(|&c| self.nodes[c as usize].leaving) {
      return;
    }
    let parent = n.parent;
    self.free_node(i);
    if let Some(p) = parent {
      self.check_exit(p);
    }
  }

  /// The leaving nodes freed since the last drain (their exits settled, or
  /// a `destroy` cut them short): the consumer's cue to release what it
  /// kept for them (a record slot, a draw entry).
  pub fn take_freed(&mut self) -> Vec<NodeId> {
    std::mem::take(&mut self.transitions.freed)
  }

  /// Whether the node is on its way out (see `exit`).
  pub fn leaving(&self, id: NodeId) -> Result<bool, String> {
    Ok(self.nodes[self.resolve(id)? as usize].leaving)
  }

  /// The motion in force on the node, per component: running tracks and
  /// held writes (the node dump for probing).
  pub fn motion_of(&self, id: NodeId) -> Result<Vec<MotionState>, String> {
    self.resolve(id)?;
    Ok(self.transitions.motion_of(id))
  }

  fn id_of(&self, i: u32) -> NodeId {
    ((self.nodes[i as usize].generation as u64) << 32) | i as u64
  }

  /// Set (or with None clear) the local tight box of a node without a
  /// shape (a shaped node's box is its shape's: refused). With a box the
  /// node is in the index: its leaf follows the world matrix through the
  /// flush, and hidden nodes stay in (skipped at query time, so unhiding
  /// never queries a stale box).
  /// One bound per node: this replaces a billboard set with
  /// `set_billboard_bounds`, and None clears either.
  pub fn set_bounds(&mut self, id: NodeId, bounds: Option<Box3>) -> Result<(), String> {
    let i = self.resolve(id)?;
    if self.nodes[i as usize].shape.is_some() {
      return Err("the node's box comes from its shape".to_string());
    }
    self.put_bounds(i, bounds.map(Bound::Box));
    Ok(())
  }

  /// Bound the node as a billboard (None clears the node's bound, as
  /// `set_bounds(id, None)` does). Refused on a shaped node, and for a
  /// rect that is not four finite numbers with x0 <= x1 and y0 <= y1.
  /// The node's box is derived from its world matrix at every flush that
  /// moves it (`Bound::posed`), so it follows a scaled ancestor and the
  /// core's own motion with no call; one bound per node, as `set_bounds`.
  pub fn set_billboard_bounds(&mut self, id: NodeId, billboard: Option<Billboard>) -> Result<(), String> {
    let i = self.resolve(id)?;
    if self.nodes[i as usize].shape.is_some() {
      return Err("the node's box comes from its shape".to_string());
    }
    if let Some(b) = &billboard {
      b.check()?;
    }
    self.put_bounds(i, billboard.map(Bound::Billboard));
    Ok(())
  }

  fn put_bounds(&mut self, i: u32, bound: Option<Bound>) {
    if bound.is_none() {
      if let Some(leaf) = self.nodes[i as usize].leaf.take() {
        self.bvh.remove(leaf);
      }
    }
    self.nodes[i as usize].bound = bound;
    self.enqueue(i);
  }

  /// What `target` sees: its view (world to camera) and projection
  /// (camera to clip), column-major. The core derives the target's clip
  /// volume (gating every draw sink on it: an entry whose node box, grown
  /// by its margin, falls wholly outside reads instance count 0 exactly
  /// like a hidden node, and comes back with a fresh params write; nodes
  /// without a box, or with culling off, are never gated), its LOD view
  /// (see `LodView`) and the view its draw sort measures depth against.
  /// Read at flush: set it before the flush that should see it. None
  /// forgets the target: its view, its render origin (`set_origin`), its
  /// LOD bias, its LOD reference and its occlusion.
  pub fn set_view(&mut self, target: u64, view: Option<(Mat4, Mat4)>) {
    match view {
      Some(v) => {
        self.views.insert(target, v);
        self.apply_view(target);
      }
      None => {
        self.views.remove(&target);
        self.lod_bias.remove(&target);
        self.lod_references.remove(&target);
        self.lod_hard.remove(&target);
        self.set_occlusion(target, false);
        self.set_origin(target, [0.0; 3]);
        self.origins.remove(&target);
        self.apply_view(target);
      }
    }
  }

  /// The target's RENDER ORIGIN: the world point every f32 the target
  /// receives is relative to - its entries' `uModel` translations, its
  /// Position slots, the occlusion raster - while the arena keeps the
  /// world in f64. The consumer picks it near the target's eye and keeps
  /// it still while the eye stays within reach (a power-of-two cell, so a
  /// camera move stays one shared view write), and the GPU sees small
  /// numbers wherever the scene lies. A change shifts the entries written
  /// under the old origin in one write (`SinkWriter::shift_params`) at
  /// the next flush, and re-derives the frustum, LOD view and occlusion
  /// of the target's view. Zero (the default, and what forgetting the
  /// view restores) is a plain world upload.
  pub fn set_origin(&mut self, target: u64, origin: [f64; 3]) {
    let previous = self.origin_of(target);
    if previous == origin {
      return;
    }
    self.origins.insert(target, origin);
    let delta = [previous[0] - origin[0], previous[1] - origin[1], previous[2] - origin[2]];
    match self.origin_shifts.iter_mut().find(|(t, _)| *t == target) {
      Some((_, sum)) => {
        for (s, d) in sum.iter_mut().zip(delta) {
          *s += d;
        }
      }
      None => self.origin_shifts.push((target, delta)),
    }
    if self.views.contains_key(&target) {
      self.apply_view(target);
    }
  }

  /// The LOD view a target measures with, for the tests.
  #[cfg(test)]
  pub(crate) fn lod_view_for_test(&self, target: u64) -> Option<LodView> {
    self.lod_views.get(&target).copied()
  }

  /// The target's render origin (`set_origin`; zero without one).
  pub fn origin_of(&self, target: u64) -> [f64; 3] {
    self.origins.get(&target).copied().unwrap_or([0.0; 3])
  }

  /// Derive what the target measures with from its view and origin: the
  /// frustum, LOD view and occlusion view-projection in origin space, and
  /// the gate's viewer. Without a view (forgotten) everything clears.
  fn apply_view(&mut self, target: u64) {
    let origin = self.origin_of(target);
    let (frustum, lod, view_proj) = match self.views.get(&target).copied() {
      Some((v, p)) => {
        let bias = self.lod_bias.get(&target).copied().unwrap_or(1.0);
        let vr = relative_view(&v, origin);
        let vp = multiply(p, vr);
        (Some(Frustum::from_view_proj(&vp, origin)), Some(derive_lod_view(&vr, &p, bias, origin)), Some((vp, p)))
      }
      None => (None, None, None),
    };
    let frustum_changed = match frustum {
      Some(f) => self.frustums.insert(target, f) != Some(f),
      None => self.frustums.remove(&target).is_some(),
    };
    if frustum_changed && !self.frustum_dirty.contains(&target) {
      self.frustum_dirty.push(target);
    }
    match view_proj {
      Some(vp) => {
        self.view_projs.insert(target, vp);
      }
      None => {
        self.view_projs.remove(&target);
      }
    }
    // The listeners' camera frame, from the world view (the arena's f64,
    // no origin to undo): a change moves every listener on the target.
    let frame_changed = match self.views.get(&target) {
      Some((v, _)) => {
        let frame = emitters::ViewFrame::from_view(v);
        self.emitters.view_frames.insert(target, frame) != Some(frame)
      }
      None => self.emitters.view_frames.remove(&target).is_some(),
    };
    if frame_changed {
      self.emitters.view_moved(target);
    }
    if frustum_changed {
      if let Some(occ) = self.occlusion.get_mut(&target) {
        occ.dirty = true;
      }
      // The gate's viewer: the same volume, plus the eye the enters are
      // paced by and the matrix a grid enumerates under.
      let viewer = match (view_proj, frustum, lod) {
        (Some((vp, _)), Some(f), Some(l)) => Some((vp, f, l, origin)),
        _ => None,
      };
      self.residency.set_view(target, viewer);
    }
    let lod_changed = match lod {
      Some(v) => self.lod_views.insert(target, v) != Some(v),
      None => self.lod_views.remove(&target).is_some(),
    };
    if lod_changed {
      self.view_moved(target);
    }
  }

  /// The render-origin shifts owed since the last flush (`set_origin`):
  /// every entry written under a target's old origin moves by the
  /// difference, one write per target, and the Position slots on it
  /// restage. Runs before the walk, which then writes whatever moved
  /// under the new origin; a sink still owing its first params (`fresh`)
  /// is left out, since the walk writes it relative to the new origin.
  fn origin_pass(&mut self, out: &mut dyn SinkWriter) {
    for (target, delta) in std::mem::take(&mut self.origin_shifts) {
      let origin = self.origin_of(target);
      let mut draws = Vec::new();
      let mut slots: Vec<(String, usize, [f32; 3])> = Vec::new();
      for n in self.nodes.iter().filter(|n| n.alive) {
        for b in &n.sinks {
          if b.sink.target == target && b.sink.params && !b.fresh {
            draws.push(b.sink.draw);
          }
        }
        for slot in &n.slots {
          if slot.target == target && slot.projection == Projection::Position {
            let v = [n.world[12] - origin[0], n.world[13] - origin[1], n.world[14] - origin[2]];
            slots.push((slot.name.clone(), slot.index as usize * 3, v.map(|x| x as f32)));
          }
        }
      }
      for (name, at, v) in slots {
        if let Some(group) = self.shared.get_mut(&(target, name)) {
          if group.values[at..at + 3] != v {
            group.values[at..at + 3].copy_from_slice(&v);
            group.dirty = true;
          }
        }
      }
      if !draws.is_empty() {
        out.shift_params(target, &draws, [delta[0] as f32, delta[1] as f32, delta[2] as f32]);
      }
    }
  }

  /// The bias every projected size measured on `target` is multiplied by
  /// (1 = none; below 1 switches levels sooner). Kept across view writes;
  /// a target measuring by a reference takes the reference's.
  /// The level a LOD group draws on `target`: the index into its levels,
  /// `levels.len()` when culled past the last threshold, None before the
  /// target measured it (no view yet). Err for a node with no levels.
  pub fn lod_level(&self, id: NodeId, target: u64) -> Result<Option<usize>, String> {
    let i = self.resolve(id)?;
    let group = self.nodes[i as usize].lod.as_ref().ok_or_else(|| format!("node {id} is not a LOD group"))?;
    let level = group.states.iter().find(|st| st.target == target).map(|st| st.level);
    Ok(level.filter(|&l| l != u32::MAX).map(|l| l as usize))
  }

  pub fn set_lod_bias(&mut self, target: u64, bias: f64) {
    self.lod_bias.insert(target, bias);
    if let Some(v) = self.lod_views.get_mut(&target) {
      if v.bias != bias {
        v.bias = bias;
        self.view_moved(target);
      }
    }
  }

  /// Whether `target` cross-fades LOD levels at all (default true): false
  /// makes every group's band 0 there, a hard switch at each threshold -
  /// the quality switch a low tier turns, since inside a fading band both
  /// levels of a group draw. Forgotten with the view (`set_view` None). A
  /// change re-measures the target.
  pub fn set_lod_fade(&mut self, target: u64, enabled: bool) {
    let changed = if enabled { self.lod_hard.remove(&target) } else { self.lod_hard.insert(target) };
    if changed {
      self.view_moved(target);
    }
  }

  /// Make `target` measure projected size by `source`'s view instead of
  /// its own (None: its own again): a shadow tile culls by its light but
  /// draws the level the scene camera sees, so its shadow matches. Only
  /// the LOD measurement follows; culling and the draw sort stay the
  /// target's own.
  pub fn set_lod_reference(&mut self, target: u64, source: Option<u64>) {
    let changed = match source {
      Some(s) => self.lod_references.insert(target, s) != Some(s),
      None => self.lod_references.remove(&target).is_some(),
    };
    if changed {
      self.mark_lod_dirty(target);
    }
  }

  /// `target`'s LOD view changed: it and every target measuring by it
  /// re-measure, and its draw sort re-keys.
  fn view_moved(&mut self, target: u64) {
    self.mark_lod_dirty(target);
    let referrers: Vec<u64> = self.lod_references.iter().filter(|(_, &s)| s == target).map(|(&t, _)| t).collect();
    for t in referrers {
      self.mark_lod_dirty(t);
    }
    if let Some(sort) = self.draw_sorts.get_mut(&target) {
      sort.view_moved = true;
    }
  }

  fn mark_lod_dirty(&mut self, target: u64) {
    if !self.lod_dirty.contains(&target) {
      self.lod_dirty.push(target);
    }
  }

  /// The view `target` measures projected size with: its reference's
  /// when it has one, else its own.
  fn lod_view_of(&self, target: u64) -> Option<LodView> {
    let source = self.lod_references.get(&target).copied().unwrap_or(target);
    self.lod_views.get(&source).copied()
  }

  /// A viewer key for a view with no target of its own (a 2d camera): the
  /// keys count up from `VIEW_KEY_BASE`, above any texture id, so a key
  /// never collides with a target in `set_view`.
  pub fn alloc_view_key(&mut self) -> u64 {
    self.residency.alloc_view_key()
  }

  /// Make the node a residency region (None ends it): its world box (the
  /// box culling carries, `set_cull_bounds` else the bound of `set_bounds`
  /// or `set_billboard_bounds`, so a boxless node is refused) is wanted by a viewer while within `enter` of the
  /// viewer's view volume (every plane pushed out by `enter`, as a cull
  /// margin widens the test) and stays wanted until beyond `leave`
  /// (`leave >= enter`, the hysteresis that keeps a camera on a border from
  /// thrashing). Wanted overall if ANY viewer wants it. The region moves
  /// with the node; ending it, or destroying the node, reports a leave if
  /// its enter had gone out. Visibility is not consulted: the gate gates
  /// memory, and a hidden region still exists. The spec's `weight` is
  /// the estimate the limits admit it by until the handler measures
  /// (`set_region_weight`), its `priority` the order among regions and
  /// grids. See `take_region_events`.
  pub fn set_region(&mut self, id: NodeId, spec: Option<RegionSpec>) -> Result<(), String> {
    let i = self.resolve(id)?;
    let node = &mut self.nodes[i as usize];
    if spec.is_some() && node.bound.is_none() && node.cull_bounds.is_none() {
      return Err("a region needs a box (set_bounds, set_billboard_bounds or set_cull_bounds)".to_string());
    }
    let declared = self.residency.set_region(i, node, spec)?;
    if declared {
      node.region.as_mut().expect("the region was just declared").moved = true;
      self.regions_moved = true;
      if !self.region_nodes.contains(&i) {
        self.region_nodes.push(i);
      }
    }
    Ok(())
  }

  /// A grid of regions (see `GridSpec`): a cell is wanted by a viewer
  /// while within `enter` of the viewer's view volume and kept until
  /// beyond `leave`, where "within m" means reaching into the volume's
  /// side and near planes pushed out by m and lying no deeper than m
  /// along the view direction - the far plane is a draw distance and is
  /// not consulted, so the margins read as load distances in 3d and as
  /// margins around an orthographic 2d view. Cells have no state until
  /// approached; an unbounded or procedural world costs what it has
  /// near a viewer. A grid placed by a node (`GridSpec::node`) lives in
  /// that node's space and ends when the node is freed. Returns the
  /// grid's id.
  pub fn create_grid(&mut self, spec: GridSpec) -> Result<GridId, String> {
    let place = match spec.node {
      Some(node) => Some(self.resolve(node)?),
      None => None,
    };
    let id = self.residency.create_grid(spec, place)?;
    if let Some(i) = place {
      self.nodes[i as usize].placed_grids += 1;
    }
    Ok(id)
  }

  /// End a grid: every cell whose enter went out leaves.
  pub fn destroy_grid(&mut self, id: GridId) -> Result<(), String> {
    if let Some(i) = self.residency.destroy_grid(id)? {
      let n = &mut self.nodes[i as usize];
      n.placed_grids = n.placed_grids.saturating_sub(1);
    }
    Ok(())
  }

  /// The enters delivered per frame scene-wide (default
  /// `DEFAULT_RESIDENCY_BUDGET`): every region form and consumer spends
  /// the one budget, nearest to a viewer's eye first, and the pending set
  /// re-sorts every pass, so a fast camera streams what it is heading for
  /// and a region it turned away from never enters. Leaves are never
  /// budgeted. Counted between two `take_region_events`, so every flush
  /// in a frame spends the same budget.
  pub fn set_residency_budget(&mut self, budget: u32) {
    self.residency.set_budget(budget);
  }

  /// The scene-wide cap on resident weight over every grid (None = none;
  /// see `GridSpec::weight`): past it the most urgent pending cell
  /// displaces the least urgent resident one, urgency being the distance
  /// to the nearest wanting eye in the grid's own `leave`s.
  pub fn set_residency_limit(&mut self, limit: Option<f64>) -> Result<(), String> {
    self.residency.set_limit(limit)
  }

  /// A grid's weight per resident cell (the handler's cost of one cell in
  /// its own unit), re-weighed against the limits at the next pass.
  pub fn set_grid_weight(&mut self, id: GridId, weight: f64) -> Result<(), String> {
    self.residency.set_grid_weight(id, weight)
  }

  /// A grid's own cap on resident weight (None = none), re-weighed at the
  /// next pass.
  pub fn set_grid_limit(&mut self, id: GridId, limit: Option<f64>) -> Result<(), String> {
    self.residency.set_grid_limit(id, limit)
  }

  /// The weight a handler measured for a wanted grid cell once it built
  /// the content: what the limits weigh it by in place of the grid's
  /// estimate (`GridSpec::weight`), re-weighed at the next pass.
  pub fn set_cell_weight(&mut self, id: GridId, cell: [i32; 3], weight: f64) -> Result<(), String> {
    self.residency.set_cell_weight(id, cell, weight)
  }

  /// The weight a handler measured for an explicit region (see
  /// `set_cell_weight`).
  pub fn set_region_weight(&mut self, id: NodeId, weight: f64) -> Result<(), String> {
    let i = self.resolve(id)?;
    self.residency.set_region_weight(&mut self.nodes[i as usize], weight)
  }

  /// Where a grid cell stands (`RegionState`; None when nobody wants it).
  pub fn cell_state(&self, id: GridId, cell: [i32; 3]) -> Result<Option<RegionState>, String> {
    self.residency.cell_state(id, cell)
  }

  /// Where an explicit region stands (None when nobody wants it, or the
  /// node is no region).
  pub fn region_state(&self, id: NodeId) -> Result<Option<RegionState>, String> {
    let i = self.resolve(id)?;
    Ok(residency::Residency::region_state(&self.nodes[i as usize]))
  }

  /// The gate's figures for the stats query (`ResidencyStats`). It walks
  /// every grid's cells, so a per-frame reader takes `region_traffic`.
  pub fn residency_stats(&self) -> ResidencyStats {
    self.residency.stats(&self.nodes, &self.region_nodes)
  }

  /// The region enters and leaves the gate delivered so far, as
  /// `(enters, leaves)`: cumulative, so two reads give the traffic between
  /// them. A read of two counters, for the per-frame record.
  pub fn region_traffic(&self) -> (u64, u64) {
    self.residency.traffic()
  }

  /// The residency changes since the last take, the leaves of a pass
  /// before its enters, and a limit's eviction (a leave of a cell still
  /// wanted) before the enter it made room for, so a handler gives back
  /// before it takes. Taking them starts the next budget window.
  pub fn take_region_events(&mut self) -> Vec<RegionEvent> {
    self.residency.take_events()
  }

  /// Whether the gate wants another flush and delivery: events waiting,
  /// or enters still to pace.
  pub fn residency_demand(&self) -> bool {
    self.residency.demand()
  }

  /// Whether frustums gate the node's draw sinks, and the world-unit
  /// margin the test widens its box by.
  /// Whether the node's box answers the volume queries (see `Node::collide`).
  pub fn set_collide(&mut self, id: NodeId, enabled: bool) -> Result<(), String> {
    let i = self.resolve(id)?;
    self.nodes[i as usize].collide = enabled;
    Ok(())
  }

  /// Scope a viewer to a world for the residency gate: the id of a root
  /// node (a 2d layer's, a 3d scene's), or None for every world. See
  /// `GridSpec::root`.
  pub fn set_view_root(&mut self, target: u64, root: Option<NodeId>) {
    self.residency.set_view_root(target, root);
  }

  pub fn set_cull(&mut self, id: NodeId, enabled: bool, margin: f64) -> Result<(), String> {
    let i = self.resolve(id)?;
    let n = &mut self.nodes[i as usize];
    n.cull = enabled;
    n.cull_margin = margin;
    self.touch(i);
    Ok(())
  }

  /// Hand the node to the next cull pass without a recompute (its boxes
  /// are current; only the gate changed).
  fn touch(&mut self, i: u32) {
    let n = &mut self.nodes[i as usize];
    if !n.queued_touch && !n.sinks.is_empty() {
      n.queued_touch = true;
      self.touched.push(i);
    }
  }

  /// A local box for culling only - the node stays out of the picking
  /// index (`set_bounds` is the indexed one). None falls back to `bounds`.
  pub fn set_cull_bounds(&mut self, id: NodeId, bounds: Option<Box3>) -> Result<(), String> {
    let i = self.resolve(id)?;
    self.nodes[i as usize].cull_bounds = bounds;
    self.enqueue(i);
    Ok(())
  }

  /// Cull the node by the union of these nodes' world boxes instead of
  /// its own (empty restores its own). A member without a box, or gone,
  /// contributes nothing; with no member box at all the node is not culled.
  pub fn set_cull_group(&mut self, id: NodeId, members: &[NodeId]) -> Result<(), String> {
    let i = self.resolve(id)?;
    let mut indices = Vec::with_capacity(members.len());
    for &m in members {
      indices.push(self.resolve(m)?);
    }
    let old = std::mem::replace(&mut self.nodes[i as usize].cull_group, members.to_vec());
    for m in old {
      if let Ok(j) = self.resolve(m) {
        self.nodes[j as usize].cull_owners.retain(|&o| o != id);
      }
    }
    for j in indices {
      self.nodes[j as usize].cull_owners.push(id);
    }
    self.touch(i);
    Ok(())
  }

  /// The node's occluder (None clears it): its triangles in node space,
  /// rasterized into every occlusion buffer under the node's world matrix
  /// while the node is shown. The node may carry draw sinks too (a wall
  /// hidden by a nearer wall): a node never occludes itself, since its
  /// box is never behind its own surface.
  pub fn set_occluder(&mut self, id: NodeId, occluder: Option<Occluder>) -> Result<(), String> {
    let i = self.resolve(id)?;
    let n = &mut self.nodes[i as usize];
    let had = n.occluder.is_some();
    n.occluder = occluder.map(Box::new);
    if n.occluder.is_some() && !had {
      self.occluders.push(i);
    }
    self.emitters.occluders_changed = true;
    self.occluders_moved = true;
    Ok(())
  }

  /// Whether `target` tests its draw sinks against its occluders' depth
  /// buffer (default off; the frustum test alone). On, the buffer builds
  /// at the next flush and whenever the target's view or an occluder
  /// moves, from the shown occluders, and a sink whose box lies wholly
  /// behind it switches off like a frustum-culled one. Off again drops
  /// the buffer and re-tests the target's sinks. Nothing is built while
  /// no occluder is shown.
  pub fn set_occlusion(&mut self, target: u64, enabled: bool) {
    let changed = if enabled {
      let fresh = !self.occlusion.contains_key(&target);
      self.occlusion.entry(target).or_default().dirty = true;
      fresh
    } else {
      self.occlusion.remove(&target).is_some()
    };
    if changed && !self.occlusion_retest.contains(&target) {
      self.occlusion_retest.push(target);
    }
  }

  pub fn occlusion_enabled(&self, target: u64) -> bool {
    self.occlusion.contains_key(&target)
  }

  /// Why the node's draw sink on `target` is off, or that it is on, as the
  /// last cull pass left it; None without a sink there.
  pub fn cull_state(&self, id: NodeId, target: u64) -> Result<Option<CullState>, String> {
    let i = self.resolve(id)?;
    Ok(self.nodes[i as usize].sinks.iter().find(|b| b.sink.target == target).map(|b| b.gate))
  }

  /// Occlusion culling's figures over every target, read live: the
  /// occluded count walks every sink.
  pub fn occlusion_stats(&self) -> OcclusionStats {
    let mut stats = OcclusionStats { targets: self.occlusion.len(), ..OcclusionStats::default() };
    for occ in self.occlusion.values() {
      stats.triangles += occ.buffer.triangles();
      stats.drawn += occ.buffer.drawn();
      stats.skipped += occ.skipped;
      stats.builds += occ.builds;
      stats.build_ms = stats.build_ms.max(occ.build_ms);
      stats.build_max_ms = stats.build_max_ms.max(occ.build_max_ms);
    }
    for n in &self.nodes {
      if !n.alive {
        continue;
      }
      if n.occluder.is_some() {
        stats.occluders += 1;
      }
      stats.occluded += n.sinks.iter().filter(|b| b.gate == CullState::Occluded).count();
    }
    stats
  }

  /// Rebuild the occlusion buffers that need it, after the walk (the
  /// occluders' world matrices fresh): a target whose view moved or was
  /// just turned on, or every target when an occluder moved. A target
  /// without a view, or while no occluder is shown, holds an empty
  /// buffer that hides nothing, at no cost: nothing is cleared, built or
  /// re-tested for it. A rebuilt target's sinks re-test in the cull pass
  /// that follows.
  fn occlusion_pass(&mut self) {
    let moved = std::mem::take(&mut self.occluders_moved);
    if moved {
      let nodes = &self.nodes;
      self.occluders.retain(|&i| nodes[i as usize].alive && nodes[i as usize].occluder.is_some());
    }
    let any_shown = self.occluders.iter().any(|&i| self.nodes[i as usize].shown);
    let origins = &self.origins;
    for (&target, occ) in self.occlusion.iter_mut() {
      if !occ.dirty && !moved {
        continue;
      }
      let origin = origins.get(&target).copied().unwrap_or([0.0; 3]);
      occ.dirty = false;
      let view = if any_shown { self.view_projs.get(&target) } else { None };
      let Some((vp, proj)) = view else {
        // Nothing to hide with: an empty buffer, and a re-test only if
        // the last one could have hidden something.
        if !occ.buffer.is_empty() {
          occ.buffer = occlusion::DepthBuffer::default();
          occ.skipped = 0;
          if !self.occlusion_retest.contains(&target) {
            self.occlusion_retest.push(target);
          }
        }
        continue;
      };
      let start = std::time::Instant::now();
      let mut budget = OCCLUDER_TRIANGLE_BUDGET;
      let mut skipped = 0;
      occ.buffer.begin(*vp, proj);
      for &i in &self.occluders {
        let n = &self.nodes[i as usize];
        if !n.shown {
          continue;
        }
        if let Some(o) = &n.occluder {
          let drawn = occ.buffer.rasterize(&shifted(&n.world, origin), o, &mut budget);
          skipped += o.triangles() - drawn;
        }
      }
      occ.buffer.finish();
      occ.skipped = skipped;
      occ.builds += 1;
      occ.build_ms = start.elapsed().as_secs_f64() * 1000.0;
      occ.build_max_ms = occ.build_max_ms.max(occ.build_ms);
      if !self.occlusion_retest.contains(&target) {
        self.occlusion_retest.push(target);
      }
    }
  }

  /// Whether `target`'s occluders hide node `i`: its cull box wholly
  /// behind the target's buffer. Never for a node with culling off, a
  /// target without occlusion, or an empty buffer.
  fn occluded(&self, i: u32, target: u64) -> bool {
    let n = &self.nodes[i as usize];
    if !n.cull {
      return false;
    }
    let Some(occ) = self.occlusion.get(&target) else {
      return false;
    };
    if occ.buffer.is_empty() {
      return false;
    }
    match self.cull_box(i) {
      Some(b) => occ.buffer.hidden(&shift_box(&b, self.origin_of(target)), n.cull_margin),
      None => false,
    }
  }

  /// The gates a target's view holds over node `i`, in test order: the
  /// frustum, then the occluders. None = the view lets it draw.
  fn view_gate(&self, i: u32, target: u64) -> Option<CullState> {
    if !self.frustum_allows(i, target) {
      Some(CullState::Frustum)
    } else if self.occluded(i, target) {
      Some(CullState::Occluded)
    } else {
      None
    }
  }

  /// The box the frustum test reads for node `i`: its group's union, else
  /// its own world box. None = nothing to test, never culled.
  fn cull_box(&self, i: u32) -> Option<Box3> {
    let n = &self.nodes[i as usize];
    if n.cull_group.is_empty() {
      return n.world_box;
    }
    let mut acc: Option<Box3> = None;
    for &m in &n.cull_group {
      let Ok(j) = self.resolve(m) else {
        continue;
      };
      if let Some(b) = self.nodes[j as usize].world_box {
        acc = Some(match acc {
          Some(a) => union(&a, &b),
          None => b,
        });
      }
    }
    acc
  }

  /// Whether `target`'s frustum lets node `i` draw.
  fn frustum_allows(&self, i: u32, target: u64) -> bool {
    let n = &self.nodes[i as usize];
    if !n.cull {
      return true;
    }
    let Some(f) = self.frustums.get(&target) else {
      return true;
    };
    match self.cull_box(i) {
      Some(b) => f.intersects(&b, n.cull_margin),
      None => true,
    }
  }

  /// The visibility switches, after the walk: every sink of a touched
  /// node, and every sink on a target whose frustum moved, is set to
  /// "shown and inside the frustum". A flip writes the count; a sink
  /// turning on with a stale entry (bound, or moved while off) gets its
  /// params too. A write that does not land releases the sink. Touched
  /// nodes go first, in touch order (a LOD switch hands over its
  /// outgoing level before the incoming one), then the rest of the sinks
  /// on the targets whose frustum moved.
  fn cull_pass(&mut self, out: &mut dyn SinkWriter) {
    let mut dirty = std::mem::take(&mut self.frustum_dirty);
    for t in std::mem::take(&mut self.occlusion_retest) {
      if !dirty.contains(&t) {
        dirty.push(t);
      }
    }
    let mut candidates = std::mem::take(&mut self.touched);
    if !dirty.is_empty() {
      candidates.extend((0..self.nodes.len() as u32).filter(|&i| {
        let n = &self.nodes[i as usize];
        n.alive && !n.sinks.is_empty() && !n.queued_touch
      }));
    }
    for i in candidates {
      let n = &self.nodes[i as usize];
      if !n.alive || n.sinks.is_empty() {
        continue;
      }
      let shown = n.shown;
      let world = n.world;
      // Like the normal matrix: one clamp side however many sinks ask, and
      // none unless a sink takes it and the node clamps (read only then).
      let mut side: Option<f32> = None;
      let every = n.queued_touch;
      let mut sinks = std::mem::take(&mut self.nodes[i as usize].sinks);
      if every {
        for b in &sinks {
          if let Some(sort) = self.draw_sorts.get_mut(&b.sink.target) {
            sort.dirty = true;
          }
        }
      }
      let mut normal: Option<Mat4f> = None;
      sinks.retain_mut(|b| {
        let sink = b.sink;
        if !every && !dirty.contains(&sink.target) {
          return true;
        }
        let gate = if !shown {
          Some(CullState::Hidden)
        } else if let Some(g) = self.view_gate(i, sink.target) {
          Some(g)
        } else if !self.lod_allows(i, sink.target, sink.fade) {
          Some(CullState::Lod)
        } else {
          None
        };
        b.gate = gate.unwrap_or(CullState::On);
        let want = gate.is_none();
        if want != b.entry_on {
          b.entry_on = want;
          if !out.write_count(sink.target, sink.draw, if want { sink.count } else { 0 }) {
            return false;
          }
          if want && b.fresh {
            if sink.normal && normal.is_none() {
              normal = Some(narrow(&normal_matrix(&world)));
            }
            b.fresh = false;
            let model = relative(&world, self.origin_of(sink.target));
            let node = &self.nodes[i as usize];
            let side =
              (sink.side && node.clamps).then(|| *side.get_or_insert_with(|| clamp_side(&world, node.scale) as f32));
            if !out.write_params(sink.target, sink.draw, &model, if sink.normal { normal.as_ref() } else { None }, side)
            {
              return false;
            }
          }
        }
        // The band position while on; solid again when off, so an entry
        // never keeps a band value it is not drawing with.
        if sink.fade {
          let fade = if want { self.lod_fade(i, sink.target) } else { [1.0, 1.0] };
          if fade != b.fade {
            b.fade = fade;
            return out.write_fade(sink.target, sink.draw, [fade[0] as f32, fade[1] as f32]);
          }
        }
        true
      });
      let n = &mut self.nodes[i as usize];
      n.sinks = sinks;
      n.queued_touch = false;
    }
  }

  /// Feed every view-feed sink (`DrawSink::view_feed`) its target's
  /// current view as the node's model-to-clip matrix (the target's
  /// view-projection in origin space over the node's world transform
  /// shifted by the origin: exactly `uViewProj * uModel`). From it the
  /// consumer derives the depth direction its records sort by - with
  /// world matrix W, dot(W p + t, f) = dot(p, W3x3^T f) + const, so the
  /// records' world depth along the view forward f is ordered exactly by
  /// the model-frame direction W3x3^T f, which is the matrix's w row -
  /// and, for a packed population, the frustum and the pixel scale its
  /// runs are culled and thinned by. An order feed is written under
  /// three gates: the direction turned past `ORDER_DIRECTION_EPS_COS`
  /// since the last write (the re-sort gate), the eye moved past
  /// `ORDER_VIEW_MOVE_FRACTION` of its distance to the node's box, or the
  /// projection changed (the re-selection gates); a cull feed on every
  /// change of the matrix. A target without a
  /// view feeds nothing (and keeps the sink's last view); a write that
  /// does not land stops that sink's feed, the sink itself stays.
  fn view_feed_pass(&mut self, out: &mut dyn SinkWriter) {
    if self.view_feeds.is_empty() {
      return;
    }
    let mut feeds = std::mem::take(&mut self.view_feeds);
    feeds.retain(|&i| {
      if !self.nodes[i as usize].alive {
        return false;
      }
      let world = self.nodes[i as usize].world;
      let world_box = self.nodes[i as usize].world_box;
      let mut sinks = std::mem::take(&mut self.nodes[i as usize].sinks);
      for b in sinks.iter_mut() {
        let Some(feed) = b.sink.view_feed else {
          continue;
        };
        let (Some(view), Some(&(vp, _))) = (self.lod_views.get(&b.sink.target), self.view_projs.get(&b.sink.target))
        else {
          continue;
        };
        let origin = self.origins.get(&b.sink.target).copied().unwrap_or([0.0; 3]);
        let model_clip = |world: &Mat4| {
          let mut shifted = *world;
          shifted[12] -= origin[0];
          shifted[13] -= origin[1];
          shifted[14] -= origin[2];
          narrow(&math::multiply(vp, shifted))
        };
        if feed == ViewFeed::Cull {
          let clip32 = model_clip(&world);
          if clip32 == b.fed_clip {
            continue;
          }
          if out.write_view(b.sink.target, b.sink.draw, clip32) {
            b.fed_clip = clip32;
          } else {
            b.sink.view_feed = None;
          }
          continue;
        }
        let f = view.forward;
        // Column i of the world's upper 3x3 dotted with f = (W3x3^T f)_i.
        let d = [
          world[0] * f[0] + world[1] * f[1] + world[2] * f[2],
          world[4] * f[0] + world[5] * f[1] + world[6] * f[2],
          world[8] * f[0] + world[9] * f[1] + world[10] * f[2],
        ];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if !(len > 0.0 && len.is_finite()) {
          continue;
        }
        let d = [d[0] / len, d[1] / len, d[2] / len];
        let turned = d[0] * b.fed[0] + d[1] * b.fed[1] + d[2] * b.fed[2] <= ORDER_DIRECTION_EPS_COS;
        let reach = match world_box {
          Some(bx) => point_box_distance(view.eye, &bx).max(box_half_diagonal(&bx)),
          None => {
            let dx = view.eye[0] - world[12];
            let dy = view.eye[1] - world[13];
            let dz = view.eye[2] - world[14];
            (dx * dx + dy * dy + dz * dz).sqrt()
          }
        };
        let mx = view.eye[0] - b.fed_eye[0];
        let my = view.eye[1] - b.fed_eye[1];
        let mz = view.eye[2] - b.fed_eye[2];
        let moved = (mx * mx + my * my + mz * mz).sqrt() > ORDER_VIEW_MOVE_FRACTION * reach;
        let reprojected = view.focal != b.fed_focal || view.ortho != b.fed_ortho;
        if !(turned || moved || reprojected) {
          continue;
        }
        let clip32 = model_clip(&world);
        if out.write_view(b.sink.target, b.sink.draw, clip32) {
          b.fed = d;
          b.fed_eye = view.eye;
          b.fed_focal = view.focal;
          b.fed_ortho = view.ortho;
        } else {
          b.sink.view_feed = None;
        }
      }
      let keep = sinks.iter().any(|b| b.sink.view_feed.is_some());
      self.nodes[i as usize].sinks = sinks;
      keep
    });
    self.view_feeds = feeds;
  }

  /// The draw order of every sorted target (`set_draw_sort`) whose bound
  /// set or view changed: keys every bound entry from its world box
  /// center against the target's LOD view (see `draw_key`), sorts, and
  /// writes the permutation when it differs from the last written. A
  /// target without a LOD view waits for one. A view move shorter than
  /// the bucket margin of the nearest bucketed center changes no bucketed
  /// key, so with no transparent entry and no other change it is skipped
  /// - unless the view is orthographic and turned, since its bucketed key
  /// is the forward depth.
  fn order_pass(&mut self, out: &mut dyn SinkWriter) {
    let mut sorts = std::mem::take(&mut self.draw_sorts);
    let mut keyed: Vec<(u64, u64, u64)> = Vec::new();
    for (&target, state) in sorts.iter_mut() {
      if !state.dirty && !state.view_moved {
        continue;
      }
      let Some(view) = self.lod_views.get(&target) else {
        continue;
      };
      if !state.dirty && !state.transparent && !(view.ortho && view.forward != state.forward) {
        let dx = view.eye[0] - state.eye[0];
        let dy = view.eye[1] - state.eye[1];
        let dz = view.eye[2] - state.eye[2];
        let limit = ORDER_BUCKET_MARGIN * state.nearest.max(ORDER_DISTANCE_FLOOR);
        if dx * dx + dy * dy + dz * dz < limit * limit {
          state.view_moved = false;
          continue;
        }
      }
      keyed.clear();
      let mut nearest = f64::INFINITY;
      let mut transparent = false;
      for (i, n) in self.nodes.iter().enumerate() {
        if !n.alive || n.sinks.is_empty() {
          continue;
        }
        for b in &n.sinks {
          if b.sink.target != target {
            continue;
          }
          let center = match self.cull_box(i as u32) {
            Some(bx) => [(bx[0] + bx[3]) / 2.0, (bx[1] + bx[4]) / 2.0, (bx[2] + bx[5]) / 2.0],
            None => [n.world[12], n.world[13], n.world[14]],
          };
          let (key, distance) = draw_key(b.sink.order, center, view);
          if b.sink.order.queue == DrawQueue::Transparent {
            transparent = true;
          } else if distance < nearest {
            nearest = distance;
          }
          keyed.push((key, b.seq, b.sink.draw));
        }
      }
      keyed.sort_unstable();
      state.eye = view.eye;
      state.forward = view.forward;
      state.nearest = nearest;
      state.transparent = transparent;
      state.dirty = false;
      state.view_moved = false;
      if keyed.iter().map(|k| k.2).eq(state.last.iter().copied()) {
        continue;
      }
      let order: Vec<u64> = keyed.iter().map(|k| k.2).collect();
      if out.write_order(target, &order) {
        state.last = order;
      }
    }
    self.draw_sorts = sorts;
  }

  /// Whether the core orders `target`'s bound draw entries (see
  /// `DrawOrder`): on, every flush that changed a bound entry or moved the
  /// target's LOD view re-keys them and writes the permutation through
  /// `write_order` when it changed. Off (the default) writes no order: a
  /// shadow tile, an override-material view, a 2d target. Enabling a
  /// target already on re-issues its order at the next flush, changed or
  /// not: the call for an entry the core does not bind joining the
  /// target (such entries draw first, before the background queue).
  pub fn set_draw_sort(&mut self, target: u64, enabled: bool) {
    if enabled {
      let sort = self.draw_sorts.entry(target).or_default();
      sort.dirty = true;
      sort.last.clear();
    } else {
      self.draw_sorts.remove(&target);
    }
  }

  /// Make the node a LOD group (or with an empty list a plain node
  /// again): `levels` nearest first with strictly descending sizes, each
  /// naming a direct child (node levels) or none at all (population
  /// levels, picked per instance node by its record sinks - see
  /// `set_instance_records`); one form per group, never mixed. `fade` is
  /// the cross-fade band as a fraction of each threshold, 0 for a hard
  /// switch with hysteresis. `reference` is the target population levels
  /// measure by (node levels measure per target). The group measures the
  /// sphere around its own box, else around every level's world boxes.
  pub fn set_lod(&mut self, id: NodeId, levels: &[LodLevel], fade: f64, reference: Option<u64>) -> Result<(), String> {
    let i = self.resolve(id)?;
    if !(fade >= 0.0 && fade.is_finite()) {
      return Err(format!("lod fade must be a finite fraction >= 0, got {fade}"));
    }
    let mut members = Vec::with_capacity(levels.len());
    for (k, level) in levels.iter().enumerate() {
      if !(level.size >= 0.0 && level.size.is_finite()) {
        return Err(format!("lod level {k} size must be finite and >= 0, got {}", level.size));
      }
      if k > 0 && level.size >= levels[k - 1].size {
        return Err(format!(
          "lod level sizes must be strictly descending (level {k}: {} after {})",
          level.size,
          levels[k - 1].size
        ));
      }
      if level.node.is_some() != levels[0].node.is_some() {
        return Err("lod levels are all nodes or all population levels, not a mix".to_string());
      }
      if let Some(node) = level.node {
        let j = self.resolve(node)?;
        if self.nodes[j as usize].parent != Some(i) {
          return Err(format!("lod level {k} (node {node}) is not a direct child of node {id}"));
        }
        if members.contains(&j) {
          return Err(format!("lod level {k} names node {node} twice"));
        }
        members.push(j);
      }
    }
    self.clear_lod(i);
    if levels.is_empty() {
      self.enqueue(i);
      return Ok(());
    }
    for (k, &j) in members.iter().enumerate() {
      self.nodes[j as usize].lod_level = Some((i, k as u32));
    }
    self.nodes[i as usize].lod =
      Some(Box::new(LodGroup { levels: levels.to_vec(), fade, reference, states: Vec::new() }));
    if !self.lod_groups.contains(&i) {
      self.lod_groups.push(i);
    }
    // The subtree recomputes (scopes propagate) and the pass re-measures.
    self.enqueue(i);
    Ok(())
  }

  /// Drop the node's group: its levels' membership goes with it, and every
  /// entry under them re-tests (all draw again).
  fn clear_lod(&mut self, i: u32) {
    let Some(group) = self.nodes[i as usize].lod.take() else {
      return;
    };
    for level in &group.levels {
      if let Some(node) = level.node {
        if let Ok(j) = self.resolve(node) {
          self.nodes[j as usize].lod_level = None;
          self.touch_subtree(j);
        }
      }
    }
    self.lod_groups.retain(|&g| g != i);
  }

  /// Hand every sink-carrying node under `i` (itself included) to the
  /// next cull pass.
  fn touch_subtree(&mut self, i: u32) {
    self.touch(i);
    let mut k = 0;
    while k < self.nodes[i as usize].children.len() {
      let c = self.nodes[i as usize].children[k];
      self.touch_subtree(c);
      k += 1;
    }
  }

  /// The box enclosing every world box under `i`, itself included.
  fn subtree_box(&self, i: u32, acc: &mut Option<Box3>) {
    let n = &self.nodes[i as usize];
    if let Some(b) = n.world_box {
      *acc = Some(match acc {
        Some(a) => union(a, &b),
        None => b,
      });
    }
    for &c in &n.children {
      self.subtree_box(c, acc);
    }
  }

  /// The sphere a LOD group is measured by: its own world box, else the
  /// union of its levels' subtrees' boxes, else its position at radius 0.
  fn lod_sphere(&self, g: u32) -> ([f64; 3], f64) {
    let n = &self.nodes[g as usize];
    let mut b = n.world_box;
    if b.is_none() {
      if let Some(group) = &n.lod {
        for level in &group.levels {
          if let Some(node) = level.node {
            if let Ok(j) = self.resolve(node) {
              self.subtree_box(j, &mut b);
            }
          }
        }
      }
    }
    sphere_of(b, &n.world)
  }

  /// Re-measure every group and population member the flush moved, and
  /// all of them on the targets whose view changed: a group whose choice
  /// changed on a target hands the levels involved to the cull pass, a
  /// member whose level changed re-stages its record.
  fn lod_pass(&mut self) {
    let dirty = std::mem::take(&mut self.lod_dirty);
    let moved = std::mem::take(&mut self.lod_moved);
    let mut groups = std::mem::take(&mut self.lod_groups);
    groups.retain(|&g| self.nodes[g as usize].alive && self.nodes[g as usize].lod.is_some());
    // Every target measuring: by its own view, or by its reference's.
    let mut views: Vec<(u64, LodView)> = Vec::with_capacity(self.lod_views.len() + self.lod_references.len());
    for &t in self.lod_views.keys().chain(self.lod_references.keys()) {
      if views.iter().any(|(k, _)| *k == t) {
        continue;
      }
      if let Some(v) = self.lod_view_of(t) {
        views.push((t, v));
      }
    }
    for &g in &groups {
      let check = std::mem::replace(&mut self.nodes[g as usize].lod_check, false);
      let (center, radius) = self.lod_sphere(g);
      for &(target, view) in &views {
        let group = self.nodes[g as usize].lod.as_ref().expect("retained above");
        let known = group.states.iter().position(|st| st.target == target);
        if !(check || known.is_none() || dirty.contains(&target)) {
          continue;
        }
        let old = known.map(|k| group.states[k]).unwrap_or(LodState { target, ..LOD_UNSET });
        let c = projected_size(&view, center, radius);
        let fade = if self.lod_hard.contains(&target) { 0.0 } else { group.fade };
        let (level, weight) = select_level(&group.levels, fade, old.level, c);
        let new = LodState { target, level, weight };
        if new == old {
          continue;
        }
        let group = self.nodes[g as usize].lod.as_mut().expect("retained above");
        match known {
          Some(k) => group.states[k] = new,
          None => group.states.push(new),
        }
        // Every level that was or is drawn on this target re-tests, the
        // outgoing ones first (off before on).
        let mut involved = Vec::with_capacity(4);
        if old.level != u32::MAX {
          involved.push(old.level);
          involved.push(old.level + 1);
        }
        involved.push(new.level);
        involved.push(new.level + 1);
        for level in involved {
          let node =
            self.nodes[g as usize].lod.as_ref().and_then(|group| group.levels.get(level as usize)).and_then(|l| l.node);
          if let Some(node) = node {
            if let Ok(j) = self.resolve(node) {
              self.touch_subtree(j);
            }
          }
        }
      }
    }
    // Lifted views: a target no longer measured draws the first level.
    for &t in &dirty {
      if self.lod_view_of(t).is_some() {
        continue;
      }
      for &g in &groups {
        let group = self.nodes[g as usize].lod.as_mut().expect("retained above");
        if let Some(k) = group.states.iter().position(|st| st.target == t) {
          group.states.remove(k);
          self.touch_subtree(g);
        }
      }
    }
    self.lod_groups = groups;
    let mut records = std::mem::take(&mut self.lod_records);
    records.retain(|&r| self.nodes[r as usize].alive && self.nodes[r as usize].records.len() > 1);
    for &r in &records {
      let check = std::mem::replace(&mut self.nodes[r as usize].lod_check, false);
      let Some(anchor) = self.instances.get(&self.nodes[r as usize].records[0].buffer).and_then(|g| g.anchor) else {
        continue;
      };
      let Ok(a) = self.resolve(anchor) else {
        continue;
      };
      let Some((reference, level_count)) =
        self.nodes[a as usize].lod.as_ref().map(|g| (g.reference, g.levels.len() as u32))
      else {
        continue;
      };
      let Some(target) = reference else {
        continue;
      };
      if !(check || moved.contains(&r) || dirty.contains(&target)) {
        continue;
      }
      let Some(view) = self.lod_view_of(target) else {
        continue;
      };
      let n = &self.nodes[r as usize];
      let (center, radius) = sphere_of(n.world_box, &n.world);
      let current = n.record_level;
      let count = n.records.len() as u32;
      let c = projected_size(&view, center, radius);
      let levels = &self.nodes[a as usize].lod.as_ref().expect("checked above").levels;
      let (mut level, _) = select_level(levels, 0.0, current, c);
      // Fewer sinks than levels: the last sink stands for the rest; a
      // culled level hides the record in every sink.
      let hidden = level >= level_count;
      if level >= count && !hidden {
        level = count - 1;
      }
      if level == current {
        continue;
      }
      let world = self.nodes[r as usize].world;
      let shown = self.nodes[r as usize].shown;
      let record_on = self.nodes[r as usize].record_on;
      if let Some(old) = self.nodes[r as usize].records.get(current as usize).copied() {
        if record_on {
          self.stage_pose(r, &old, None);
        }
      }
      self.nodes[r as usize].record_level = level;
      if hidden {
        self.nodes[r as usize].record_on = false;
        continue;
      }
      let new = self.nodes[r as usize].records[level as usize];
      if shown {
        let m = self.anchored(new.buffer, &world);
        self.stage_pose(r, &new, Some(&m));
        self.nodes[r as usize].record_on = true;
      }
    }
    self.lod_records = records;
  }

  /// Whether the LOD groups above node `i` let it draw on `target`: every
  /// level it lies under (nested groups chain) must be the one that
  /// target picked - or, for a sink that fades, either level of an open
  /// band. A target without a view draws the first level.
  fn lod_allows(&self, i: u32, target: u64, fade: bool) -> bool {
    let mut scope = self.nodes[i as usize].lod_scope;
    while let Some((g, level)) = scope {
      let gn = &self.nodes[g as usize];
      let Some(group) = &gn.lod else {
        break;
      };
      let state = group.states.iter().find(|st| st.target == target).copied().unwrap_or(LodState {
        target,
        level: 0,
        weight: 1.0,
      });
      let drawn = if fade && state.weight < 1.0 {
        level == state.level || level == state.level + 1
      } else {
        level == dominant_level(&state)
      };
      if !drawn {
        return false;
      }
      scope = gn.lod_scope;
    }
    true
  }

  /// The `uLodFade` value node `i` draws with on `target`: the innermost
  /// open band's position and which side of it this level keeps.
  fn lod_fade(&self, i: u32, target: u64) -> [f64; 2] {
    let Some((g, level)) = self.nodes[i as usize].lod_scope else {
      return [1.0, 1.0];
    };
    let Some(group) = &self.nodes[g as usize].lod else {
      return [1.0, 1.0];
    };
    let Some(state) = group.states.iter().find(|st| st.target == target) else {
      return [1.0, 1.0];
    };
    if state.weight >= 1.0 {
      [1.0, 1.0]
    } else if level == state.level {
      [state.weight, 1.0]
    } else if level == state.level + 1 {
      [state.weight, -1.0]
    } else {
      [1.0, 1.0]
    }
  }

  /// Give the node a shape (or with None take it away): its local box is
  /// the shape's from here on, following every update of the shape, and
  /// its triangles are the narrowphase when the shape names any. A shape
  /// with no vertices leaves the node without a box.
  pub fn set_shape(&mut self, id: NodeId, shape: Option<ShapeId>) -> Result<(), String> {
    let i = self.resolve(id)?;
    let bounds = match shape {
      Some(sid) => self.shapes.bounds(sid).ok_or_else(|| format!("spatial shape {sid} not found"))?,
      None => None,
    };
    self.nodes[i as usize].shape = shape;
    self.put_bounds(i, bounds.map(Bound::Box));
    Ok(())
  }

  /// Bind the node's shared-slot sink on the sink's (target, param name),
  /// replacing the one it had there (the abandoned slot zeroes); a sink
  /// on another param of the same target stays. Binding seeds the slot
  /// at the next flush. The caller flushes afterwards (the JS scheduler
  /// always does).
  /// The node's layer mask, what a query's `layers` is tested against.
  /// Query-only: no flush needed.
  pub fn set_layers(&mut self, id: NodeId, layers: u32) -> Result<(), String> {
    let i = self.resolve(id)?;
    self.nodes[i as usize].layers = layers;
    Ok(())
  }

  pub fn bind_shared_slot(&mut self, id: NodeId, sink: SharedSlotSink) -> Result<(), String> {
    let i = self.resolve(id)?;
    if sink.len == 0 || sink.len % 3 != 0 {
      return Err(format!("shared-slot sink len {} is not a multiple of 3", sink.len));
    }
    if (sink.index + 1) * 3 > sink.len {
      return Err(format!("shared-slot sink slot {} does not fit {} floats", sink.index, sink.len));
    }
    let group = self.shared.entry((sink.target, sink.name.clone())).or_insert_with(|| SharedGroup {
      values: vec![0.0; sink.len as usize],
      refs: 0,
      dirty: false,
    });
    if group.values.len() != sink.len as usize {
      return Err(format!(
        "shared param '{}' on target {} is {} floats, not {}",
        sink.name,
        sink.target,
        group.values.len(),
        sink.len
      ));
    }
    group.refs += 1;
    let slots = &mut self.nodes[i as usize].slots;
    let mut released = Vec::new();
    slots.retain(|s| {
      let replaced = s.target == sink.target && s.name == sink.name;
      if replaced {
        released.push(s.clone());
      }
      !replaced
    });
    for slot in &released {
      self.release_slot(slot);
    }
    self.nodes[i as usize].slots.push(sink);
    self.enqueue(i);
    Ok(())
  }

  /// Remove the node's slot sink on `target` (or every slot sink with
  /// None); the abandoned slots zero at the next flush.
  pub fn unbind_shared_slot(&mut self, id: NodeId, target: Option<u64>) -> Result<(), String> {
    let i = self.resolve(id)?;
    let slots = &mut self.nodes[i as usize].slots;
    let mut released = Vec::new();
    slots.retain(|s| {
      let keep = target.is_some_and(|t| t != s.target);
      if !keep {
        released.push(s.clone());
      }
      keep
    });
    for slot in &released {
      self.release_slot(slot);
    }
    self.enqueue(i);
    Ok(())
  }

  /// Bind the node's texture slot on the sink's texture, replacing the one
  /// it had there (a re-bind to another row abandons the old row, which
  /// keeps its last value). Every bind on one texture must name the same
  /// `anchor` (one anchor per palette, like one stride per instance
  /// buffer); the first bind sets it. Fit against the actual texture is
  /// the caller's check (Context validates at bind); the staging mirror
  /// grows to the highest bound row. Binding stages the row at the next
  /// flush - the queued node recomputes unconditionally.
  pub fn bind_texture_slot(&mut self, id: NodeId, sink: TextureSlotSink, anchor: Option<NodeId>) -> Result<(), String> {
    let i = self.resolve(id)?;
    if let Some(a) = anchor {
      // The anchor must be an ancestor (see `anchored`): a row bound across
      // hierarchies would pose in the wrong frame, so it errors here.
      let a = self.resolve(a)?;
      if !self.under(i, a) {
        return Err(format!("spatial node {id} is not under its palette anchor {}", anchor.unwrap_or_default()));
      }
    }
    let group = self.palettes.entry(sink.texture).or_insert_with(|| PaletteGroup {
      anchor,
      anchor_inv: IDENTITY,
      inv_flush: 0,
      values: Vec::new(),
      refs: 0,
      dirty: false,
      row_floats: 16,
      weights: false,
    });
    if group.refs > 0 && group.weights {
      return Err(format!("texture {} holds weights rows, not matrix rows (one row kind per texture)", sink.texture));
    }
    if group.refs > 0 && group.anchor != anchor {
      return Err(format!(
        "texture {} palette is anchored to {:?}, not {:?} (one anchor per texture)",
        sink.texture, group.anchor, anchor
      ));
    }
    group.anchor = anchor;
    if group.refs == 0 {
      // An unreferenced group (released, not yet dropped by the flush)
      // takes the kind of its next bind.
      group.weights = false;
      group.row_floats = 16;
    }
    let need = (sink.row as usize + 1) * 16;
    if group.values.len() < need {
      group.values.resize(need, 0.0);
    }
    group.refs += 1;
    let slots = &mut self.nodes[i as usize].texture_slots;
    let mut released = Vec::new();
    slots.retain(|s| {
      let replaced = s.texture == sink.texture;
      if replaced {
        released.push(*s);
      }
      !replaced
    });
    for slot in &released {
      self.release_texture_slot(slot);
    }
    self.nodes[i as usize].texture_slots.push(sink);
    self.enqueue(i);
    Ok(())
  }

  /// Remove the node's texture slot on `texture` (or every texture slot
  /// with None); the abandoned rows keep their last value.
  pub fn unbind_texture_slot(&mut self, id: NodeId, texture: Option<u64>) -> Result<(), String> {
    let i = self.resolve(id)?;
    let slots = &mut self.nodes[i as usize].texture_slots;
    let mut released = Vec::new();
    slots.retain(|s| {
      let keep = texture.is_some_and(|t| t != s.texture);
      if !keep {
        released.push(*s);
      }
      keep
    });
    for slot in &released {
      self.release_texture_slot(slot);
    }
    Ok(())
  }

  /// Drop one texture slot's claim on its group; the group itself is
  /// dropped at the next flush once unreferenced. The row is NOT zeroed
  /// (see `TextureSlotSink`).
  fn release_texture_slot(&mut self, sink: &TextureSlotSink) {
    if let Some(group) = self.palettes.get_mut(&sink.texture) {
      group.refs = group.refs.saturating_sub(1);
    }
  }

  /// Declare the node's rest pose (None clears it): the pose a rig over
  /// the node composes its layers over and a spring chain on it settles
  /// to. A rig or chain made before the declaration keeps the rest it
  /// resolved at creation.
  pub fn set_rest(&mut self, id: NodeId, rest: Option<RestPose>) -> Result<(), String> {
    let i = self.resolve(id)?;
    if let Some(r) = &rest {
      let finite = r.position.iter().chain(r.rotation.iter()).chain(r.scale.iter()).all(|v| v.is_finite());
      if !finite || r.rotation.iter().map(|v| v * v).sum::<f64>() == 0.0 {
        return Err("the rest pose must be finite with a non-zero rotation".to_string());
      }
    }
    self.nodes[i as usize].rest = rest.map(|r| RestPose { rotation: transitions::quat_normalize(r.rotation), ..r });
    Ok(())
  }

  /// The node's rest pose: its declaration, else the pose as it stands.
  pub fn rest_of(&self, id: NodeId) -> Result<RestPose, String> {
    let n = &self.nodes[self.resolve(id)? as usize];
    Ok(n.rest.unwrap_or(RestPose {
      position: n.position,
      rotation: transitions::quat_normalize(n.rotation),
      scale: n.scale,
    }))
  }

  /// Write the node's weights register (see `WeightsSlotSink`): staged to
  /// its weights rows at the next flush, and what `weights_of` reads back.
  /// An equal write is free.
  pub fn set_weights(&mut self, id: NodeId, weights: &[f64]) -> Result<(), String> {
    let i = self.resolve(id)?;
    let n = &mut self.nodes[i as usize];
    if n.weights.as_slice() == weights {
      return Ok(());
    }
    n.weights.clear();
    n.weights.extend_from_slice(weights);
    self.mark_weights(i);
    Ok(())
  }

  /// Write the weights register THROUGH a motion: `motion` given, the
  /// write animates on it whatever the node declares (a one-off spec on
  /// the write); otherwise the declaration's weights entry (or `all`)
  /// decides, and without one the write snaps, exactly `set_weights`.
  /// A write matching the running track's target, the held write's
  /// target or the register at rest is left alone. Returns whether
  /// anything changed - the caller's frame-demand signal. A raw
  /// `set_weights` never consults or cancels the track: it overwrites at
  /// the next advance (last write wins).
  pub fn write_weights(&mut self, id: NodeId, weights: &[f64], motion: Option<NodeMotion>) -> Result<bool, String> {
    let i = self.resolve(id)?;
    let motion = match motion {
      Some(m) => Some(m),
      None => self.transitions.configs.get(&id).and_then(|c| c.motion_for(Component::Weights)),
    };
    let Some(motion) = motion else {
      if self.nodes[i as usize].weights.as_slice() == weights {
        return Ok(false);
      }
      self.set_weights(id, weights)?;
      return Ok(true);
    };
    let current = self.nodes[i as usize].weights.clone();
    let unchanged = current.as_slice() == weights && !self.transitions.any_running(id, Component::Weights);
    Ok(self.transitions.write_weights(id, &current, weights, motion, unchanged))
  }

  /// The node's weights register as the arena holds it.
  pub fn weights_of(&self, id: NodeId) -> Result<&[f64], String> {
    let i = self.resolve(id)?;
    Ok(&self.nodes[i as usize].weights)
  }

  fn mark_weights(&mut self, i: u32) {
    let n = &mut self.nodes[i as usize];
    if !n.weights_queued {
      n.weights_queued = true;
      self.weights_dirty.push(i);
    }
  }

  /// Bind the node's weights register to row `sink.row` of `sink.texture`
  /// (see `WeightsSlotSink`). Every bind on one texture must carry the
  /// same `row_floats` (one width per texture); fit against the actual
  /// texture is the caller's check (Context validates at bind). The row
  /// is staged at the next flush. Rebinding the same texture replaces the
  /// node's slot there; another texture adds one.
  pub fn bind_weights_slot(&mut self, id: NodeId, sink: WeightsSlotSink) -> Result<(), String> {
    let i = self.resolve(id)?;
    if sink.row_floats == 0 || sink.row_floats % 4 != 0 {
      return Err(format!("weights rows are whole rgba32f texels, not {} floats", sink.row_floats));
    }
    let group = self.palettes.entry(sink.texture).or_insert_with(|| PaletteGroup {
      anchor: None,
      anchor_inv: IDENTITY,
      inv_flush: 0,
      values: Vec::new(),
      refs: 0,
      dirty: false,
      row_floats: sink.row_floats as usize,
      weights: true,
    });
    if group.refs > 0 && !group.weights {
      return Err(format!("texture {} holds matrix rows, not weights rows (one row kind per texture)", sink.texture));
    }
    if group.refs > 0 && group.row_floats != sink.row_floats as usize {
      return Err(format!(
        "texture {} weights rows are {} floats wide, not {} (one width per texture)",
        sink.texture, group.row_floats, sink.row_floats
      ));
    }
    if group.refs == 0 {
      group.weights = true;
      group.row_floats = sink.row_floats as usize;
      group.anchor = None;
    }
    let need = (sink.row as usize + 1) * group.row_floats;
    if group.values.len() < need {
      group.values.resize(need, 0.0);
    }
    group.refs += 1;
    let slots = &mut self.nodes[i as usize].weights_slots;
    let mut released = Vec::new();
    slots.retain(|s| {
      let replaced = s.texture == sink.texture;
      if replaced {
        released.push(*s);
      }
      !replaced
    });
    for slot in &released {
      self.release_weights_slot(slot);
    }
    self.nodes[i as usize].weights_slots.push(sink);
    self.mark_weights(i);
    Ok(())
  }

  /// Remove the node's weights slot on `texture` (or every weights slot
  /// with None); the abandoned rows keep their last value.
  pub fn unbind_weights_slot(&mut self, id: NodeId, texture: Option<u64>) -> Result<(), String> {
    let i = self.resolve(id)?;
    let slots = &mut self.nodes[i as usize].weights_slots;
    let mut released = Vec::new();
    slots.retain(|s| {
      let keep = texture.is_some_and(|t| t != s.texture);
      if !keep {
        released.push(*s);
      }
      keep
    });
    for slot in &released {
      self.release_weights_slot(slot);
    }
    Ok(())
  }

  fn release_weights_slot(&mut self, sink: &WeightsSlotSink) {
    if let Some(group) = self.palettes.get_mut(&sink.texture) {
      group.refs = group.refs.saturating_sub(1);
    }
  }

  /// Stage every changed weights register into its rows: the register
  /// padded with zeros to the row width, or cut to it.
  fn stage_weights(&mut self) {
    if self.weights_dirty.is_empty() {
      return;
    }
    let dirty = std::mem::take(&mut self.weights_dirty);
    for i in dirty {
      let n = &mut self.nodes[i as usize];
      n.weights_queued = false;
      if !n.alive {
        continue;
      }
      for slot in &n.weights_slots {
        let Some(group) = self.palettes.get_mut(&slot.texture) else { continue };
        let width = group.row_floats;
        let at = slot.row as usize * width;
        for k in 0..width {
          let v = n.weights.get(k).copied().unwrap_or(0.0) as f32;
          if group.values[at + k] != v {
            group.values[at + k] = v;
            group.dirty = true;
          }
        }
      }
    }
  }

  /// Bind (or with None unbind) the node's instance-record sink. Binding
  /// writes the slot at the next flush; unbinding hides it there. Every
  /// sink on one buffer must carry the same projection (one stride per
  /// buffer) and name the same `anchor`: the node whose frame the records
  /// are relative to (`inverse(anchorWorld) * world` - a mesh's instances
  /// stay in the mesh's own space, so its uModel still places the whole
  /// population), None for plain world records. The anchor must be an
  /// ANCESTOR of every bound node, so an anchor move restages every slot
  /// (its subtree recomputes): the consumer's contract, unchecked, as for
  /// the palette anchor. Slot fit against the actual GPU buffer is the
  /// caller's check (Context validates at bind); the staging mirror grows
  /// to the highest bound slot.
  pub fn set_instance_record(
    &mut self,
    id: NodeId,
    sink: Option<InstanceRecordSink>,
    anchor: Option<NodeId>,
  ) -> Result<(), String> {
    self.set_instance_records(id, sink.into_iter().collect(), anchor)
  }

  /// The population-level form of `set_instance_record`: one sink per LOD
  /// level of the anchor's group (`set_lod` with population levels), on
  /// distinct buffers sharing one projection. The LOD pass measures the
  /// node's own projected size on the group's reference target and stages
  /// its pose into the level picked, the hidden record into the others.
  /// A node with one sink and no group simply draws that one; an empty
  /// list unbinds.
  pub fn set_instance_records(
    &mut self,
    id: NodeId,
    sinks: Vec<InstanceRecordSink>,
    anchor: Option<NodeId>,
  ) -> Result<(), String> {
    let i = self.resolve(id)?;
    if let Some(a) = anchor {
      if !sinks.is_empty() {
        self.resolve(a)?;
      }
    }
    for (k, sink) in sinks.iter().enumerate() {
      if sinks[..k].iter().any(|other| other.buffer == sink.buffer) {
        return Err(format!("instance buffer {} is bound twice on one node", sink.buffer));
      }
      if sink.twin == Some(sink.index) {
        return Err(format!("instance record slot {} is bound twice on one node", sink.index));
      }
      if sink.projection != sinks[0].projection {
        return Err("instance record levels must share one projection".to_string());
      }
    }
    for sink in &sinks {
      let origins = &self.instance_origins;
      let boxed = self.instance_boxes.contains(&sink.buffer);
      let group = self.instances.entry(sink.buffer).or_insert_with(|| InstanceGroup {
        projection: sink.projection,
        anchor,
        origin: origins.get(&sink.buffer).copied().unwrap_or([0.0; 3]),
        anchor_inv: IDENTITY,
        inv_flush: 0,
        values: Vec::new(),
        refs: 0,
        dirty: None,
        boxes: boxed.then(Vec::new),
      });
      if group.projection != sink.projection {
        return Err(format!(
          "instance buffer {} carries {:?} records, not {:?} (one projection per buffer)",
          sink.buffer, group.projection, sink.projection
        ));
      }
      if group.refs > 0 && group.anchor != anchor {
        return Err(format!(
          "instance buffer {} records are anchored to {:?}, not {:?} (one anchor per buffer)",
          sink.buffer, group.anchor, anchor
        ));
      }
      group.anchor = anchor;
      group.reserve(sink.extent());
      group.refs += 1;
    }
    for old in std::mem::take(&mut self.nodes[i as usize].records) {
      self.release_record(&old);
    }
    let leveled = sinks.len() > 1;
    let n = &mut self.nodes[i as usize];
    n.records = sinks;
    n.record_level = 0;
    n.record_on = false;
    if leveled && !self.lod_records.contains(&i) {
      self.lod_records.push(i);
    }
    self.enqueue(i);
    Ok(())
  }

  /// The floats the record sinks on `buffer` occupy (through the highest
  /// bound slot); None when no sink names the buffer. What the caller
  /// checks a retarget destination's size against.
  pub fn records_extent(&self, buffer: u64) -> Option<usize> {
    self.instances.get(&buffer).map(|group| group.values.len())
  }

  /// Move every record sink on buffer `old` to buffer `new`: the staging
  /// mirror moves with them and the whole used range republishes at the
  /// next flush, so a population outgrowing its buffer swaps in a larger
  /// one with ONE call and ONE bulk write instead of a rebind per node.
  /// Slot indices are untouched. The caller validates that `new` exists
  /// and fits (`records_extent`); `new` must not already carry records.
  pub fn retarget_records(&mut self, old: u64, new: u64) -> Result<(), String> {
    if old == new {
      return Ok(());
    }
    if !self.instances.contains_key(&old) {
      return Err(format!("no instance records are bound to buffer {old}"));
    }
    if self.instances.contains_key(&new) {
      return Err(format!("buffer {new} already carries instance records"));
    }
    let mut group = self.instances.remove(&old).expect("source group checked above");
    if !group.values.is_empty() {
      group.dirty = Some((0, group.values.len()));
    }
    self.instances.insert(new, group);
    if let Some(origin) = self.instance_origins.remove(&old) {
      self.instance_origins.insert(new, origin);
    }
    if self.instance_boxes.remove(&old) {
      self.instance_boxes.insert(new);
    }
    for n in self.nodes.iter_mut() {
      for record in n.records.iter_mut() {
        if record.buffer == old {
          record.buffer = new;
        }
      }
    }
    Ok(())
  }

  /// The point the records on `buffer` are relative to, for a buffer
  /// without an anchor node (an anchored buffer ignores it): the 2d
  /// sprite layer's render origin, one dimension down from a target's
  /// (`set_origin`). A change restages every shown record on the buffer
  /// into the staging mirror, which the next flush publishes as one
  /// coalesced write. Declared before the first bind it holds for the
  /// group that bind creates; a retarget carries it to the new buffer.
  pub fn set_instance_origin(&mut self, buffer: u64, origin: [f64; 3]) {
    let previous = self.instance_origins.insert(buffer, origin).unwrap_or([0.0; 3]);
    if previous == origin {
      return;
    }
    let Some(group) = self.instances.get_mut(&buffer) else {
      return;
    };
    group.origin = origin;
    for i in 0..self.nodes.len() {
      let n = &self.nodes[i];
      if !n.alive || !n.record_on {
        continue;
      }
      let Some(rec) = n.records.get(n.record_level as usize).copied() else {
        continue;
      };
      if rec.buffer != buffer {
        continue;
      }
      let world = n.world;
      let m = self.anchored(buffer, &world);
      self.stage_pose(i as u32, &rec, Some(&m));
    }
  }

  /// Publish `buffer`'s whole instance staging, records and boxes, at the
  /// next flush: a reader that came after the last write (a draw list's
  /// attach) gets every slot, not only the next change. A no-op on a
  /// buffer no record slot is bound to.
  pub fn republish_instances(&mut self, buffer: u64) {
    if let Some(group) = self.instances.get_mut(&buffer) {
      let len = group.values.len();
      if len > 0 {
        group.mark(0, len);
      }
    }
  }

  /// Whether the record slots on `buffer` stage a cull box beside the
  /// record (`CellBox`): the node's box (its local cull box, else its
  /// bound, a billboard's posed in the world; unbounded without either or
  /// with culling off) in the
  /// buffer's record frame, grown by its cull margin, with the screen
  /// reach its floor gives the pose (`set_screen_clamp`), and the empty
  /// box for a hidden, unbound or collapsed slot. The boxes publish whole with every write of the buffer: what a
  /// draw list culling the population keyed on it culls by. Declared before the
  /// first bind it holds for the group that bind creates; a retarget
  /// carries it.
  pub fn set_instance_boxes(&mut self, buffer: u64, enabled: bool) {
    let changed = if enabled { self.instance_boxes.insert(buffer) } else { self.instance_boxes.remove(&buffer) };
    if !changed {
      return;
    }
    let Some(group) = self.instances.get_mut(&buffer) else {
      return;
    };
    if !enabled {
      group.boxes = None;
      return;
    }
    let slots = group.values.len() / group.stride();
    group.boxes = Some(Vec::new());
    group.reserve(slots);
    for i in 0..self.nodes.len() {
      let n = &self.nodes[i];
      if !n.alive || !n.record_on {
        continue;
      }
      let Some(rec) = n.records.get(n.record_level as usize).copied() else {
        continue;
      };
      if rec.buffer == buffer {
        let world = n.world;
        let m = self.anchored(buffer, &world);
        self.stage_pose(i as u32, &rec, Some(&m));
      }
    }
  }

  /// The buffer is destroyed: its declarations (`set_instance_origin`,
  /// `set_instance_boxes`) go with it. A group still bound to it drops at
  /// its next write, which does not land.
  pub fn forget_buffer(&mut self, buffer: u64) {
    self.instance_origins.remove(&buffer);
    self.instance_boxes.remove(&buffer);
  }

  /// The node's screen-size clamp, view pixels: `min_px` its floor and
  /// `max_px` its ceiling, 0 for a bound that is off; both 0 clears it,
  /// and the node no longer clamps. A vertex stage scales the node's drawn
  /// quad about its pose position until its clamp side (`clamp_side`)
  /// covers at least the floor and at most the ceiling. The core computes
  /// the clamp side only for a node that clamps (its pose record and a
  /// draw sink taking `uClampSide`); another node's record stages a side
  /// of 0, and its sink gets no side write, which a clamp with both bounds
  /// off ignores. A stage that clamps by bounds of its own, which the core
  /// does not know (a material uniform), passes a ceiling it never reaches
  /// (the largest finite value), so the side is computed for it. From the floor
  /// the core derives, per staged pose, how far the drawing reaches
  /// (`floor_reach`): the screen reach its record slot's cull box carries
  /// (`set_instance_boxes`, which a cell selection grows by it at each
  /// view's pixel scale), and what `screen_reach` answers. A ceiling only
  /// shrinks the quad, so it reaches nothing. Restages a shown slot at
  /// once.
  pub fn set_screen_clamp(&mut self, id: NodeId, min_px: f64, max_px: f64) -> Result<(), String> {
    if !(min_px.is_finite() && min_px >= 0.0) {
      return Err(format!("a screen floor must be a finite non-negative number of pixels, got {min_px}"));
    }
    if !(max_px.is_finite() && max_px >= 0.0) {
      return Err(format!("a screen ceiling must be a finite non-negative number of pixels, got {max_px}"));
    }
    let i = self.resolve(id)?;
    let clamps = min_px > 0.0 || max_px > 0.0;
    let floor = self.screen_clamps.get(&i).map_or(0.0, |c| c.floor);
    let n = &mut self.nodes[i as usize];
    if floor == min_px && n.clamps == clamps {
      return Ok(());
    }
    let flipped = n.clamps != clamps;
    n.clamps = clamps;
    if clamps {
      self.screen_clamps.entry(i).or_default().floor = min_px;
    } else {
      self.screen_clamps.remove(&i);
    }
    self.reach_dirty = true;
    // A clamp coming on or off: the walk rewrites the draw sinks' params,
    // the clamp side among them.
    if flipped {
      for b in self.nodes[i as usize].sinks.iter_mut() {
        b.fresh = b.sink.params;
      }
      self.enqueue(i);
    }
    let n = &self.nodes[i as usize];
    if !n.record_on {
      return Ok(());
    }
    if let Some(rec) = n.records.get(n.record_level as usize).copied() {
      let world = n.world;
      let m = self.anchored(rec.buffer, &world);
      self.stage_pose(i, &rec, Some(&m));
    }
    Ok(())
  }

  /// The largest screen reach (`set_screen_clamp`) over the nodes under
  /// `root` (itself included) that hold a floor and are shown, view
  /// pixels: each node's reach as its pose record staged it at the last
  /// flush (the pose the queries index; in its record's frame, as its cell
  /// box carries it), a node without a record from its world matrix now.
  /// The radius a picker searches around a point for a floored node drawn
  /// larger than its box, divided by the view's pixels per world unit. 0
  /// when none reaches. A leaving node is invisible to every query and a
  /// collapsed pose record draws nothing, so neither counts.
  ///
  /// The answer is kept per root and costs nothing to read again until
  /// something that feeds it changes: a floored node's staged reach (it
  /// moved and its reach is another, it was hidden or collapsed, its bound
  /// or record changed), its floor, a floored node joining or leaving, or
  /// any visibility or parent change, or a destroy, while floored nodes
  /// exist (each may move a floored node into or out of a root or a hidden
  /// subtree). Then the next read walks the floored nodes and their
  /// ancestors once. A uniform zoom or group scale leaves every reach
  /// where it was (the reach is the drawn size over the clamp side, a
  /// ratio), so a uniform scale transition in flight keeps the answer.
  pub fn screen_reach(&mut self, root: NodeId) -> Result<f64, String> {
    let r = self.resolve(root)?;
    if self.reach_dirty {
      self.reach_cache.clear();
      self.reach_dirty = false;
    }
    if let Some(&best) = self.reach_cache.get(&root) {
      return Ok(best);
    }
    let mut best = 0.0f64;
    // A floored node without a pose record has no staged reach: it is
    // measured from its world matrix now, so an answer that reads one is
    // not kept (its moves mark nothing; the 2d layer's sprites all have
    // records).
    let mut keep = true;
    for (&i, clamp) in &self.screen_clamps {
      if clamp.floor == 0.0 {
        continue;
      }
      let n = &self.nodes[i as usize];
      let Some(bound) = n.bound.filter(|_| n.alive && !n.leaving) else {
        continue;
      };
      let mut under = false;
      let mut shown = true;
      let mut cursor = Some(i);
      while let Some(c) = cursor {
        let cn = &self.nodes[c as usize];
        shown &= cn.visible;
        under |= c == r;
        cursor = cn.parent;
      }
      if !(under && shown) {
        continue;
      }
      let reach = if n.records.is_empty() {
        keep = false;
        let world = self.world_of(i);
        bound_reach(clamp.floor, &bound, &world, &world, n.scale, |w| *w)
      } else {
        clamp.staged_reach
      };
      best = best.max(reach);
    }
    if keep {
      self.reach_cache.insert(root, best);
    }
    Ok(best)
  }

  /// `screen_reach`'s kept answer for `root`, None when the next read
  /// walks (tests only).
  #[cfg(test)]
  pub(crate) fn screen_reach_kept(&self, root: NodeId) -> Option<f64> {
    if self.reach_dirty {
      return None;
    }
    self.reach_cache.get(&root).copied()
  }

  /// Record node `i`'s freshly staged reach; a change marks the cached
  /// `screen_reach` answers stale.
  fn set_staged_reach(&mut self, i: u32, reach: f64) {
    if let Some(c) = self.screen_clamps.get_mut(&i) {
      if c.staged_reach != reach {
        c.staged_reach = reach;
        self.reach_dirty = true;
      }
    }
  }

  /// The node's clamp side now (`clamp_side`: its own smaller side times
  /// the most its frame stretches it), in the WORLD frame (a pose record
  /// stages it in its record's frame: the same value under no anchor or a
  /// translation-only origin), world units: what a screen-size
  /// floor or ceiling measures it by, from its world matrix and its own
  /// scale as the tree stands now, pending writes and this frame's native
  /// motion included (as `world`). What a picker scales a clamped node's
  /// box by, so it copies no formula.
  pub fn clamp_side(&self, id: NodeId) -> Result<f64, String> {
    let i = self.resolve(id)?;
    Ok(clamp_side(&self.world_of(i), self.nodes[i as usize].scale))
  }

  /// Stage node `i`'s record slot `rec`: its pose `m` in the buffer's
  /// record frame (`anchored`), projected, and its cull box on a buffer
  /// that keeps them; None stages the hidden record and the empty box.
  fn stage_pose(&mut self, i: u32, rec: &InstanceRecordSink, m: Option<&Mat4>) {
    let Some(m) = m else {
      self.stage_record(rec, rec.projection.hidden());
      self.stage_cell(rec, CellBox::EMPTY);
      if self.nodes[i as usize].clamps {
        self.set_staged_reach(i, 0.0);
      }
      return;
    };
    let n = &self.nodes[i as usize];
    let (cull_bounds, bound, cull, margin, clamps, world, own, walk_box) =
      (n.cull_bounds, n.bound, n.cull, n.cull_margin, n.clamps, n.world, n.scale, n.world_box);
    // The floor lives off the node, looked up only for one that clamps.
    let floor = if clamps { self.screen_clamps.get(&i).map_or(0.0, |c| c.floor) } else { 0.0 };
    // A pose record that covers no area draws nothing (a 2d sprite
    // collapsed to a line by a zero axis of its own or of a group above
    // it): no box, so no view submits it.
    let collapsed = match rec.projection {
      InstanceProjection::Pose2D => {
        let (pose, singular) = pose2d(m);
        let mut record = [0.0f32; POSE2D_FLOATS];
        for (k, v) in pose.iter().enumerate() {
          record[k] = *v as f32;
        }
        // The clamp side for a node that clamps; another stages 0, which
        // the stage's clamp reads as "no clamp" before it divides.
        if clamps && !singular {
          record[POSE2D_SHAPE_FLOATS] = clamp_side(m, own) as f32;
        }
        self.stage_record(rec, &record);
        singular
      }
      InstanceProjection::Matrix => {
        self.stage_record(rec, &narrow(m));
        false
      }
    };
    // The floor's reach is of what the node draws: its bound (never the
    // cull box), posed as the cull box below poses it. Kept on the node
    // for `screen_reach`.
    let reach = match bound {
      Some(bound) if floor > 0.0 && !collapsed => {
        bound_reach(floor, &bound, &world, m, own, |w| self.anchored(rec.buffer, w))
      }
      _ => 0.0,
    };
    if clamps {
      self.set_staged_reach(i, reach);
    }
    let Some(group) = self.instances.get(&rec.buffer).filter(|g| g.boxes.is_some()) else {
      return;
    };
    if collapsed {
      self.stage_cell(rec, CellBox::EMPTY);
      return;
    }
    // Without an anchor the record frame is the world shifted by the
    // buffer's origin, so the bound's box is the walk's world box shifted
    // (no second box product). Under an anchor a local box rides the
    // record-frame pose `m`; a billboard is posed in the world and its
    // frame carried into the record frame (`anchored`), so the cell box
    // holds under any anchor.
    let shift = group.anchor.is_none().then_some(group.origin);
    let posed = match (cull_bounds, bound) {
      _ if !cull => None,
      (None, Some(_)) if shift.is_some() && walk_box.is_some() => {
        let (w, o) = (walk_box.expect("checked above"), shift.expect("checked above"));
        Some([w[0] - o[0], w[1] - o[1], w[2] - o[2], w[3] - o[0], w[4] - o[1], w[5] - o[2]])
      }
      (Some(b), _) | (None, Some(Bound::Box(b))) => Some(world_box(&b, m)),
      (None, Some(billboard)) => {
        let (b, frame) = billboard.posed(&world);
        Some(world_box(&b, &self.anchored(rec.buffer, &frame)))
      }
      (None, None) => None,
    };
    let bounds = match posed {
      Some(b) => {
        let g = margin;
        [b[0] - g, b[1] - g, b[2] - g, b[3] + g, b[4] + g, b[5] + g].map(|v| v as f32)
      }
      None => [-CULL_UNBOUNDED, -CULL_UNBOUNDED, -CULL_UNBOUNDED, CULL_UNBOUNDED, CULL_UNBOUNDED, CULL_UNBOUNDED],
    };
    let cell = CellBox { bounds, px: reach as f32 };
    self.stage_cell(rec, cell);
  }

  /// Drop one record sink's claim on its group: the slot hides at the
  /// next flush, and the group itself is dropped there once unreferenced.
  fn release_record(&mut self, sink: &InstanceRecordSink) {
    if let Some(group) = self.instances.get_mut(&sink.buffer) {
      let hidden = group.projection.hidden();
      for slot in sink.slots() {
        group.stage(slot, hidden);
        group.stage_box(slot, CellBox::EMPTY);
      }
      group.refs = group.refs.saturating_sub(1);
    }
  }

  /// Stage a record's fresh values in its slots.
  fn stage_record(&mut self, sink: &InstanceRecordSink, values: &[f32]) {
    if let Some(group) = self.instances.get_mut(&sink.buffer) {
      for slot in sink.slots() {
        group.stage(slot, values);
      }
    }
  }

  /// Stage a record's cull box in its slots.
  fn stage_cell(&mut self, sink: &InstanceRecordSink, cell: CellBox) {
    if let Some(group) = self.instances.get_mut(&sink.buffer) {
      for slot in sink.slots() {
        group.stage_box(slot, cell);
      }
    }
  }

  /// `world` in the buffer's record frame: `inverse(anchorWorld) * world`
  /// under an anchor, else `world` relative to the buffer's origin
  /// (`set_instance_origin`; `world` itself at the default zero). The
  /// inverse is taken once per flush per buffer: the walk visits an
  /// anchor before its descendants, so it is fresh by the time a bound
  /// node stages. A dead anchor reads as identity (a consumer tears
  /// instances down before their mesh).
  fn anchored(&mut self, buffer: u64, world: &Mat4) -> Mat4 {
    let (anchor, origin, stale) = match self.instances.get(&buffer) {
      Some(group) => (group.anchor, group.origin, group.inv_flush != self.flush_id),
      None => return *world,
    };
    let Some(anchor) = anchor else { return shifted(world, origin) };
    if stale {
      let inv = match self.resolve(anchor) {
        Ok(a) => invert_affine(&self.nodes[a as usize].world),
        Err(_) => IDENTITY,
      };
      let flush_id = self.flush_id;
      let group = self.instances.get_mut(&buffer).expect("group found above");
      group.anchor_inv = inv;
      group.inv_flush = flush_id;
    }
    multiply(self.instances[&buffer].anchor_inv, *world)
  }

  /// Drop one sink's claim on its group: the slot zeroes at the next
  /// flush, and the group itself is dropped there once unreferenced.
  fn release_slot(&mut self, sink: &SharedSlotSink) {
    if let Some(group) = self.shared.get_mut(&(sink.target, sink.name.clone())) {
      let at = sink.index as usize * 3;
      group.values[at..at + 3].fill(0.0);
      group.dirty = true;
      group.refs = group.refs.saturating_sub(1);
    }
  }

  pub fn create_shape(&mut self, shape: Shape) -> Result<ShapeId, String> {
    self.shapes.create(shape)
  }

  pub fn destroy_shape(&mut self, id: ShapeId) -> Result<(), String> {
    self.shapes.destroy(id)
  }

  /// Rewrite a vertex range of a shape in place (see `Shapes::update`);
  /// the nodes carrying it refit their boxes at the next flush.
  pub fn update_shape(
    &mut self,
    id: ShapeId,
    first: usize,
    positions: &[f32],
    uvs: Option<&[f32]>,
  ) -> Result<(), String> {
    self.shapes.update(id, first, positions, uvs)
  }

  /// Carry the boxes of shapes updated since the last flush onto the
  /// nodes holding them, queued so the walk refits their leaves.
  fn refit_shaped(&mut self) {
    if !self.shapes.any_dirty() {
      return;
    }
    for i in 0..self.nodes.len() as u32 {
      let n = &self.nodes[i as usize];
      if !n.alive {
        continue;
      }
      let Some(bounds) = n.shape.and_then(|sid| self.shapes.dirty_bounds(sid)) else {
        continue;
      };
      self.put_bounds(i, bounds.map(Bound::Box));
    }
    self.shapes.clear_dirty();
  }

  /// The leaf's tight world box from the posed bound carried through its
  /// frame (the standard AABB-of-a-transformed-AABB construction).
  fn refit_leaf(&mut self, i: u32) {
    let n = &self.nodes[i as usize];
    let Some(b) = n.bound else {
      return;
    };
    // Without a cull box the walk's world box is this very box, computed
    // in the same recompute: reused, not computed twice.
    let reuse = if n.cull_bounds.is_none() { n.world_box } else { None };
    let tight = reuse.unwrap_or_else(|| b.posed_world_box(&n.world));
    match n.leaf {
      Some(leaf) => self.bvh.update(leaf, &tight),
      None => {
        let leaf = self.bvh.insert(i, &tight);
        self.nodes[i as usize].leaf = Some(leaf);
      }
    }
  }

  /// Longest root-to-leaf path of the index (tests only).
  #[cfg(test)]
  pub(crate) fn index_depth(&self) -> usize {
    self.bvh.depth()
  }

  /// The node's world-axis box as of the last flush (tests only).
  #[cfg(test)]
  pub(crate) fn world_box_of(&self, id: NodeId) -> Result<Option<Box3>, String> {
    Ok(self.nodes[self.resolve(id)? as usize].world_box)
  }

  /// Every shown node with bounds the ray strikes, nearest first. A node
  /// with a shape is tested per triangle (hit carries `face`, `uv` when the
  /// shape has UVs, and the world-space geometric `normal`); without one
  /// its box's twelve triangles are (a `normal` from the face, no
  /// `face`/`uv`), so a ray from inside meets the far side - the surface
  /// contract of `overlap`/`sweep`. A node whose world matrix has no
  /// inverse (`math::inverse_affine`: a scale of 0 on an axis, through
  /// any turn) answers no ray; a billboard bound
  /// does, its frame being a translation. The first ray reaching a large shape
  /// builds its triangle BVH (see pick.rs), so repeated rays against a
  /// merged scene stay log-cost. `direction` need not be normalized;
  /// distances are world units.
  pub fn raycast(&mut self, origin: [f64; 3], direction: [f64; 3], filter: &QueryFilter) -> Result<Vec<Hit>, String> {
    let len = (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2]).sqrt();
    if len == 0.0 {
      return Ok(Vec::new());
    }
    let root = self.filter_root(filter)?;
    let d = [direction[0] / len, direction[1] / len, direction[2] / len];
    let mut candidates = Vec::new();
    self.bvh.raycast(origin, d, &mut |i| candidates.push(i));
    let mut hits = Vec::new();
    for i in candidates {
      let Some((bounds, world, shape)) = self.collider(i, filter, root, false) else {
        continue;
      };
      // The ray in the node's local frame: an affine map preserves the
      // ray parameter, so with the local direction left unnormalized t
      // stays in world units. A frame with no inverse (a scale of 0 on an
      // axis) is a miss.
      let Some(inv) = inverse_affine(&world) else {
        continue;
      };
      let lo = transform_point(&inv, origin);
      let ld = transform_vector(&inv, d);
      let found = match shape {
        Some(sid) => self.shapes.ray(sid, lo, ld).map(|(t, face, uv, n)| (t, Some(face), uv, n)),
        None => ray_box(&bounds, lo, ld).map(|(t, n)| (t, None, None, n)),
      };
      if let Some((t, face, uv, local_normal)) = found {
        let nm = normal_matrix(&world);
        let wn = transform_vector(&nm, local_normal);
        let l = (wn[0] * wn[0] + wn[1] * wn[1] + wn[2] * wn[2]).sqrt();
        let mut normal = if l > 0.0 { [wn[0] / l, wn[1] / l, wn[2] / l] } else { wn };
        // Face the ray, whichever side was struck.
        if normal[0] * d[0] + normal[1] * d[1] + normal[2] * d[2] > 0.0 {
          normal = [-normal[0], -normal[1], -normal[2]];
        }
        hits.push(Hit {
          node: self.id_of(i),
          distance: t,
          point: [origin[0] + d[0] * t, origin[1] + d[1] * t, origin[2] + d[2] * t],
          normal,
          face,
          uv,
        });
      }
    }
    hits.sort_by(|a, b| a.distance.partial_cmp(&b.distance).unwrap_or(std::cmp::Ordering::Equal));
    Ok(hits)
  }

  /// Every shown node with bounds the volume touches, each with its
  /// deepest contact (point on the node's surface, the direction out of
  /// it, the depth along that direction). A node with a shape is tested
  /// per triangle in world space, so it holds under any transform - a
  /// SURFACE: a volume wholly inside a closed mesh with no triangle in
  /// reach touches nothing, the trimesh contract everywhere (and a shaped
  /// node whose world matrix has no inverse touches nothing). A node
  /// without a shape is its posed box as a SOLID: tested by the box's
  /// twelve triangles from outside, and from inside (the volume's center
  /// within the box, a sprite's column or a bounded group) by the
  /// shortest push that carries the volume clear of it (`Query::
  /// solid_box_contact`: the push a 2d circle over a sprite takes
  /// sideways, never into it). Unordered;
  /// reads the index as of the last flush, like `raycast`.
  pub fn overlap(&mut self, volume: &Volume, filter: &QueryFilter) -> Result<Vec<Overlap>, String> {
    let root = self.filter_root(filter)?;
    let query = collide::Query::new(volume);
    let aabb = query.bounds(None);
    let mut candidates = Vec::new();
    self.bvh.query(&aabb, &mut |i| candidates.push(i));
    let mut out = Vec::new();
    for i in candidates {
      let Some((bounds, world, shape)) = self.collider(i, filter, root, true) else {
        continue;
      };
      let mut best: Option<collide::Contact> = None;
      if shape.is_none() {
        best = query.solid_box_contact(&bounds, &world);
      }
      if best.is_none() {
        node_triangles(&mut self.shapes, shape, &bounds, &world, &aabb, &mut |tri| {
          if let Some(c) = query.overlap_triangle(&tri) {
            if best.is_none_or(|b| c.2 > b.2) {
              best = Some(c);
            }
          }
        });
      }
      if let Some((point, normal, depth)) = best {
        out.push(Overlap { node: self.id_of(i), point, normal, depth });
      }
    }
    Ok(out)
  }

  /// The volume moved by `motion`: every shown node with bounds it
  /// touches on the way, each at its first touch (time as a fraction of
  /// the motion, the touch point, the normal facing the volume), earliest
  /// first. A node already in contact reports time 0 while the motion
  /// closes in, and nothing while it leaves or slides along the contact;
  /// inside a solid box (see `overlap`) the contact is the nearest face,
  /// so a motion deeper in is a touch at 0 and one toward that face is
  /// the leave. Same testing and index contract as `overlap`; a zero
  /// motion touches nothing.
  pub fn sweep(&mut self, volume: &Volume, motion: [f64; 3], filter: &QueryFilter) -> Result<Vec<Impact>, String> {
    let root = self.filter_root(filter)?;
    let query = collide::Query::new(volume);
    let aabb = query.bounds(Some(motion));
    let mut candidates = Vec::new();
    self.bvh.query(&aabb, &mut |i| candidates.push(i));
    let mut out = Vec::new();
    for i in candidates {
      let Some((bounds, world, shape)) = self.collider(i, filter, root, true) else {
        continue;
      };
      let mut first: Option<(f64, [f64; 3], [f64; 3])> = None;
      let mut inside = false;
      if shape.is_none() {
        if let Some((point, normal, _)) = query.solid_box_contact(&bounds, &world) {
          inside = true;
          if pick::dot(motion, normal) < 0.0 {
            first = Some((0.0, point, normal));
          }
        }
      }
      if !inside {
        node_triangles(&mut self.shapes, shape, &bounds, &world, &aabb, &mut |tri| {
          if let Some(h) = query.sweep_triangle(motion, &tri) {
            if first.is_none_or(|f| h.0 < f.0) {
              first = Some(h);
            }
          }
        });
      }
      if let Some((time, point, normal)) = first {
        out.push(Impact { node: self.id_of(i), time, point, normal });
      }
    }
    out.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
  }

  /// The filter's root as an arena index (None without one); a root that
  /// no longer resolves is the caller's error, not an empty answer.
  fn filter_root(&self, filter: &QueryFilter) -> Result<Option<u32>, String> {
    filter.root.map(|id| self.resolve(id)).transpose()
  }

  /// What the queries test a node by: its posed bound (the box and the
  /// frame that carries it, `Bound::posed`: the local box and the world
  /// matrix, or a billboard's world-axis box and the translation to its
  /// position) and (resolvable) shape; None for a node the queries skip - not shown,
  /// leaving (a node animating out is a ghost: painted and nothing else),
  /// no bounds, outside the filter, or (for a `volume` query: overlap,
  /// sweep, the mover) a box with `collide` off, which rays alone test.
  fn collider(
    &self,
    i: u32,
    filter: &QueryFilter,
    root: Option<u32>,
    volume: bool,
  ) -> Option<(Box3, Mat4, Option<ShapeId>)> {
    let n = &self.nodes[i as usize];
    if !n.alive || !n.shown || n.leaving || (volume && !n.collide) {
      return None;
    }
    let bound = n.bound?;
    if filter.layers.is_some_and(|mask| n.layers & mask == 0) {
      return None;
    }
    if root.is_some_and(|r| !self.under(i, r)) {
      return None;
    }
    if filter.nodes.as_ref().is_some_and(|ids| !ids.contains(&self.id_of(i))) {
      return None;
    }
    if filter.target.is_some_and(|t| !self.lod_allows(i, t, false)) {
      return None;
    }
    // A shape id that no longer resolves (destroyed), or one naming no
    // triangles, falls back to the box, like a node that never had one.
    let shape = n.shape.filter(|&sid| self.shapes.has_triangles(sid));
    let (bounds, frame) = bound.posed(&n.world);
    Some((bounds, frame, shape))
  }

  /// Whether `i` is `root` or lies under it (the tree is shallow: a walk
  /// up the parents per candidate, no cached ancestry to keep in step).
  fn under(&self, mut i: u32, root: u32) -> bool {
    loop {
      if i == root {
        return true;
      }
      match self.nodes[i as usize].parent {
        Some(p) => i = p,
        None => return false,
      }
    }
  }

  /// Re-parent a node (None = make it a root). Errs on a cycle.
  pub fn set_parent(&mut self, id: NodeId, parent: Option<NodeId>) -> Result<(), String> {
    let i = self.resolve(id)?;
    // A floored node's root (or an ancestor's) may change.
    if !self.screen_clamps.is_empty() {
      self.reach_dirty = true;
    }
    let p = match parent {
      Some(pid) => Some(self.resolve(pid)?),
      None => None,
    };
    // A corpse is nobody's frame and nobody's child: re-parenting under
    // one would gate its free on a node that never leaves, and moving one
    // would tear it out of the frame its exit plays in.
    if self.nodes[i as usize].leaving {
      return Err(format!("spatial node {id} is leaving"));
    }
    if p.is_some_and(|p| self.nodes[p as usize].leaving) {
      return Err(format!("spatial node {} is leaving", parent.unwrap_or(0)));
    }
    if let Some(p) = p {
      let mut cursor = Some(p);
      while let Some(c) = cursor {
        if c == i {
          return Err(format!("spatial node {id} cannot be its own ancestor"));
        }
        cursor = self.nodes[c as usize].parent;
      }
    }
    if self.nodes[i as usize].parent == p {
      return Ok(());
    }
    if let Some(old) = self.nodes[i as usize].parent {
      self.nodes[old as usize].children.retain(|&c| c != i);
    }
    self.nodes[i as usize].parent = p;
    if let Some(p) = p {
      self.nodes[p as usize].children.push(i);
    }
    self.inherit_rate(i);
    self.enqueue(i);
    Ok(())
  }

  /// Declare (or with None clear) the node's time scale: the rate the
  /// native motion in its subtree runs at - node transitions with their
  /// holds, enters, exits and stagger slots, weight tracks, and the clip
  /// players clocked on a node under it. 0 freezes, 1 is app time, other
  /// values are slow or fast motion. The nearest declaring ancestor wins,
  /// never a product through nesting: a scene root at 0 freezes the world
  /// and a node inside it declaring 1 keeps running (a preview spinning on
  /// a pause screen). Takes effect at the next advance; a frozen subtree
  /// is not frame demand, so the caller requests the frame that resumes
  /// it. A leaving node ignores its own declaration: it leaves at the rate
  /// of the parent it leaves from, so removing a frozen node never strands
  /// it. Returns whether the node's effective rate changed. Negative and
  /// non-finite scales are refused with nothing stored
  /// (`check_time_scale`; reverse playback is a player's `speed`).
  pub fn set_time_scale(&mut self, id: NodeId, scale: Option<f64>) -> Result<bool, String> {
    let i = self.resolve(id)?;
    if let Some(s) = scale {
      crate::motion::check_time_scale(s)?;
    }
    self.nodes[i as usize].time_scale = scale;
    Ok(self.inherit_rate(i))
  }

  /// The rate the node's motion runs at (see `set_time_scale`): its own
  /// scale, else the nearest declaring ancestor's, else 1.
  pub fn time_rate(&self, id: NodeId) -> Result<f64, String> {
    Ok(self.nodes[self.resolve(id)? as usize].rate)
  }

  /// Recompute `rate` for node `i` from its own declaration and its
  /// parent, and carry it down to every descendant up to the next
  /// declaring node that is not leaving (a leaving node's declaration does
  /// not count). Called where the inputs change: a declaration, a parent
  /// change, a free that orphans children, a node starting to leave.
  /// Returns whether `i`'s rate changed.
  fn inherit_rate(&mut self, i: u32) -> bool {
    let inherited = match self.nodes[i as usize].parent {
      Some(p) => self.nodes[p as usize].rate,
      None => 1.0,
    };
    let n = &self.nodes[i as usize];
    let own = if n.leaving { None } else { n.time_scale };
    let rate = own.unwrap_or(inherited);
    if self.nodes[i as usize].rate == rate {
      return false;
    }
    self.nodes[i as usize].rate = rate;
    let mut stack: Vec<u32> = self.nodes[i as usize].children.clone();
    while let Some(c) = stack.pop() {
      let n = &mut self.nodes[c as usize];
      if n.time_scale.is_some() && !n.leaving {
        continue;
      }
      n.rate = rate;
      stack.extend_from_slice(&n.children);
    }
    true
  }

  /// Replace the local transform. The consumer compares before calling; an
  /// unchanged write still queues the node.
  pub fn set_transform(
    &mut self,
    id: NodeId,
    position: [f64; 3],
    rotation: [f64; 4],
    scale: [f64; 3],
  ) -> Result<(), String> {
    let i = self.resolve(id)?;
    let n = &mut self.nodes[i as usize];
    n.position = position;
    n.rotation = rotation;
    n.scale = scale;
    n.local_dirty = true;
    self.enqueue(i);
    Ok(())
  }

  /// Declare (or with None clear) the node's transition config. With one
  /// set, `write_transform` animates instead of snapping. Clearing cancels
  /// the node's running tracks in place: it keeps its mid-flight transform,
  /// no settled events fire, and later writes snap. Replacing a config does
  /// not retroactively affect running tracks (element semantics).
  pub fn set_node_transition(&mut self, id: NodeId, config: Option<NodeTransitionConfig>) -> Result<(), String> {
    let i = self.resolve(id)?;
    match config {
      Some(c) => {
        self.transitions.configs.insert(id, c);
      }
      None => {
        self.transitions.configs.remove(&id);
        self.transitions.cancel_node(id);
      }
    }
    // A leaving node's gate is its declaration's exit set: a change to
    // it (a clear drops the tracks) may have emptied the gate.
    if self.nodes[i as usize].leaving {
      self.transitions.exit_checks.push(id);
    }
    Ok(())
  }

  /// Replace the local transform THROUGH the node's transition declaration:
  /// a component with a declared motion animates toward the written value
  /// (the write is a target; with a `delay` it is held that long first),
  /// one without snaps. Without a declaration the whole write snaps,
  /// exactly `set_transform`. A component matching its running track's
  /// target, its held write's target or its resting value is left alone -
  /// the full-TRS write shape re-sends unchanged components on every call.
  /// Returns whether anything changed (a track started or retargeted, a
  /// write held, or a snap moved the node) - the caller's frame-demand
  /// signal. A raw `set_transform` never consults or cancels tracks: native
  /// motion steps before the frame's JS (`advance_transitions`, like the
  /// clip players), so a raw write made in the frame wins that frame and
  /// the track overwrites it again at the next step (last write wins, the
  /// producer rule - the same for a clip-posed node an `onFrame` adjusts).
  pub fn write_transform(
    &mut self,
    id: NodeId,
    position: [f64; 3],
    rotation: [f64; 4],
    scale: [f64; 3],
  ) -> Result<bool, String> {
    let i = self.resolve(id)?;
    let Some(config) = self.transitions.configs.get(&id).cloned() else {
      let n = &self.nodes[i as usize];
      if n.position == position && n.rotation == rotation && n.scale == scale {
        return Ok(false);
      }
      self.set_transform(id, position, rotation, scale)?;
      return Ok(true);
    };
    let n = &self.nodes[i as usize];
    let writes = [
      (Component::Position, lanes3(n.position), lanes3(position)),
      (Component::Scale, lanes3(n.scale), lanes3(scale)),
      (Component::Rotation, n.rotation, rotation),
    ];
    let mut animated = false;
    let mut snapped = false;
    for (component, current, to) in writes {
      match config.motion_for(component) {
        Some(motion) => {
          let unchanged = targets_match(component, current, to) && !self.transitions.any_running(id, component);
          animated |= self.transitions.write(id, component, current, to, motion, unchanged);
        }
        None => {
          if !targets_match(component, current, to) {
            let n = &mut self.nodes[i as usize];
            match component {
              Component::Position => n.position = position,
              Component::Scale => n.scale = scale,
              Component::Rotation => n.rotation = rotation,
              // The weights register has its own write (`write_weights`).
              Component::Weights => {}
            }
            snapped = true;
          }
        }
      }
    }
    if snapped {
      let n = &mut self.nodes[i as usize];
      n.local_dirty = true;
      self.enqueue(i);
    }
    Ok(animated || snapped)
  }

  /// Stamp the app time (ms, the paced timeline). Stamped once per frame
  /// before any frame work runs, so writes and the advance agree on time;
  /// the dev clock's pause/scale/step semantics ride in with the stamp,
  /// and a node's own `set_time_scale` scales each step on top.
  pub fn set_transition_now(&mut self, now_ms: f64) {
    // The first stamp starts the clock (NodeTransitions::set_now); the clip
    // players' clock starts with it, or their first advance would take the
    // same gap as its step (a one-shot clip started at mount finished on
    // the spot after a reload).
    if self.transitions.set_now(now_ms) {
      self.rigs.last_ms = now_ms;
      self.springs.last_ms = now_ms;
      self.ik.last_ms = now_ms;
      self.emitters.last_ms = now_ms;
    }
  }

  /// The nearest ancestor declaring `stagger_ms` (its arena index and
  /// spacing), None without one.
  fn stagger_group_of(&self, i: u32) -> Option<(u32, f64)> {
    let mut cursor = self.nodes[i as usize].parent;
    while let Some(p) = cursor {
      let pid = self.id_of(p);
      if let Some(stagger_ms) = self.transitions.configs.get(&pid).and_then(|c| c.stagger_ms) {
        return Some((p, stagger_ms));
      }
      cursor = self.nodes[p as usize].parent;
    }
    None
  }

  /// The extra delay a stagger group imposes on this node's lifecycle
  /// event (enter when `exit` is false, exit when true): `index *
  /// stagger_ms` under the nearest ancestor declaring `stagger_ms`, zero
  /// without one. Counting is per group per frame in occurrence order:
  /// creation order for enters (JSX order for template children), tree
  /// order for exits (`start_staggered_exits` assigns those).
  fn stagger_delay_for(&mut self, i: u32, exit: bool) -> f64 {
    match self.stagger_group_of(i) {
      Some((g, stagger_ms)) => self.transitions.stagger_index(self.id_of(g), exit) as f64 * stagger_ms,
      None => 0.0,
    }
  }

  /// Start the lifecycle motion the frame's JS declared: the enters of
  /// nodes created since the last start (`start_enter_transitions`) and
  /// the exits of nodes let go of since (`start_staggered_exits`). Runs
  /// AFTER the frame's callbacks and their reactive flush, the other half
  /// of the frame from `advance_transitions` (which steps before them):
  /// a created node's first flushed transform is its `from`, an exit
  /// starts in the frame that let go, and everything from the frame's
  /// late pass on reads the pose the frame draws. Frees nothing: an exit
  /// that started nothing queues its free gate for `check_exits`, so no
  /// node disappears under the JS still running in the frame. Idempotent
  /// within a frame (the queues drain once), so the draw tick calls it
  /// again for nodes created outside a frame. Returns whether any motion
  /// now runs or waits on a node whose time moves (the demand
  /// `advance_transitions` reports, recomputed over what this started).
  pub fn start_transitions(&mut self) -> bool {
    self.start_enter_transitions();
    let mut exit_checks = std::mem::take(&mut self.transitions.exit_checks);
    self.start_staggered_exits(&mut exit_checks);
    self.transitions.exit_checks = exit_checks;
    let nodes = &self.nodes;
    self.transitions.demand(&|id: NodeId| rate_in(nodes, id))
  }

  /// Run the free gate of every leaving node queued for it (`check_exit`:
  /// a settled exit track from the step, an exit that started nothing, a
  /// config change on a leaving node). Runs in the draw tick, after the
  /// frame's JS and ahead of the flush that carries the freed nodes'
  /// zeroing writes, so a consumer told through `take_freed` after that
  /// flush never races a corpse's last frame. Returns the demand as of
  /// after the gates: a freed node's remaining tracks count no more.
  pub fn check_exits(&mut self) -> bool {
    let mut exit_checks = std::mem::take(&mut self.transitions.exit_checks);
    exit_checks.sort_unstable();
    exit_checks.dedup();
    for id in exit_checks {
      if let Ok(i) = self.resolve(id) {
        self.check_exit(i);
      }
    }
    let nodes = &self.nodes;
    self.transitions.demand(&|id: NodeId| rate_in(nodes, id))
  }

  /// Advance every running track by the app time since the last advance,
  /// each at its node's rate (`set_time_scale`), writing the interpolated
  /// TRS through the ordinary snap path (nodes queue; the next flush
  /// propagates). Held writes whose hold ran out apply first, their tracks
  /// starting as far in as the frame overshot the slot. Settled tracks
  /// land the target exactly and report via `take_settled_transitions`,
  /// except on a leaving node, whose settles queue its free gate for the
  /// next `check_exits` instead (the node stays, leaving, until then).
  /// Tracks of freed nodes drop silently. Runs BEFORE the frame's JS,
  /// beside the clip players (`advance_players`): the frame's JS reads
  /// the stepped pose and may overwrite it, and the frame's write wins
  /// the frame (the producer rule, see `write_transform`). Starting
  /// motion is `start_transitions`' job, after the frame's callbacks. Returns
  /// whether any track still runs or any write still waits on a node
  /// whose time moves - the embedder's signal to keep requesting frames;
  /// a frozen subtree asks for nothing. A repeated call at an unchanged
  /// stamp (the paused path) writes nothing.
  pub fn advance_transitions(&mut self) -> bool {
    let now = self.transitions.now_ms;
    if self.transitions.is_empty() {
      return false;
    }
    let mut exit_checks = Vec::new();
    // Due writes apply exactly as a write this frame would, from the
    // component's present value; state may have shifted during the hold
    // (the node died), and a write that no longer applies is dropped.
    let nodes = &self.nodes;
    let rate_of = |id: NodeId| rate_in(nodes, id);
    let due = self.transitions.take_due(now, &rate_of);
    let due_weights = self.transitions.take_due_weights(now, &rate_of);
    for (w, lead_ms) in due {
      let Ok(i) = self.resolve(w.node) else {
        continue;
      };
      let n = &self.nodes[i as usize];
      let current = match w.component {
        Component::Position => lanes3(n.position),
        Component::Scale => lanes3(n.scale),
        Component::Rotation => n.rotation,
        // Held weights writes live in their own list (take_due_weights).
        Component::Weights => continue,
      };
      let start = TrackStart { since_ms: now, lead_ms };
      let running = self.transitions.apply(w.node, w.component, current, w.to, w.spec, start);
      // A due exit write that starts nothing (the value already there)
      // may have been the last thing keeping its node around.
      if !running && n.leaving {
        exit_checks.push(w.node);
      }
    }
    for (w, lead_ms) in due_weights {
      let Ok(i) = self.resolve(w.node) else {
        continue;
      };
      let current = self.nodes[i as usize].weights.clone();
      let start = TrackStart { since_ms: now, lead_ms };
      let running = self.transitions.retarget_weights(w.node, &current, &w.to, w.spec, start);
      if !running && self.nodes[i as usize].leaving {
        exit_checks.push(w.node);
      }
    }
    let mut linear = std::mem::take(&mut self.transitions.linear);
    linear.retain_mut(|track| {
      let Ok(i) = self.resolve(track.node) else {
        return false;
      };
      let dt = track.elapse(now, self.nodes[i as usize].rate);
      let (value, settled) = track.step(dt);
      let n = &mut self.nodes[i as usize];
      let slot = match track.component {
        Component::Position => &mut n.position,
        Component::Scale => &mut n.scale,
        // Rotation and weights tracks live in their own lists.
        Component::Rotation | Component::Weights => unreachable!("only position and scale tracks are linear"),
      };
      if *slot != value {
        *slot = value;
        n.local_dirty = true;
        self.enqueue(i);
      }
      if settled {
        if self.nodes[i as usize].leaving {
          exit_checks.push(track.node);
        } else {
          self.transitions.settled.push((track.node, track.component));
        }
        return false;
      }
      true
    });
    linear.append(&mut self.transitions.linear);
    self.transitions.linear = linear;
    let mut rotation = std::mem::take(&mut self.transitions.rotation);
    rotation.retain_mut(|track| {
      let Ok(i) = self.resolve(track.node) else {
        return false;
      };
      let dt = track.elapse(now, self.nodes[i as usize].rate);
      let (value, settled) = track.step(dt);
      let n = &mut self.nodes[i as usize];
      if n.rotation != value {
        n.rotation = value;
        n.local_dirty = true;
        self.enqueue(i);
      }
      if settled {
        if self.nodes[i as usize].leaving {
          exit_checks.push(track.node);
        } else {
          self.transitions.settled.push((track.node, Component::Rotation));
        }
        return false;
      }
      true
    });
    rotation.append(&mut self.transitions.rotation);
    self.transitions.rotation = rotation;
    let mut weights = std::mem::take(&mut self.transitions.weights);
    let mut value = std::mem::take(&mut self.weights_scratch);
    weights.retain_mut(|track| {
      let Ok(i) = self.resolve(track.node) else {
        return false;
      };
      let dt = track.elapse(now, self.nodes[i as usize].rate);
      let settled = track.step(dt, &mut value);
      if self.nodes[i as usize].weights != value {
        let n = &mut self.nodes[i as usize];
        n.weights.clear();
        n.weights.extend_from_slice(&value);
        self.mark_weights(i);
      }
      if settled {
        if self.nodes[i as usize].leaving {
          exit_checks.push(track.node);
        } else {
          self.transitions.settled.push((track.node, Component::Weights));
        }
        return false;
      }
      true
    });
    self.weights_scratch = value;
    weights.append(&mut self.transitions.weights);
    self.transitions.weights = weights;
    // A settled exit (or a due exit write that started nothing) queues
    // its node's free gate for `check_exits`, after the frame's JS.
    self.transitions.exit_checks.append(&mut exit_checks);
    let nodes = &self.nodes;
    self.transitions.demand(&|id: NodeId| rate_in(nodes, id))
  }

  /// Enter animations: a node created since the last advance whose
  /// declaration carries `from` endpoints snaps those components to them
  /// and animates (or, with a delay on the endpoint, waits, then animates)
  /// toward the transform it holds now - the created one, or the target of
  /// a write the creating tick already made. Runs first thing in the
  /// advance, so the creating tick may set the declaration and the pose in
  /// any order, and the node's first flushed transform is the `from` one.
  /// Once per node: a freed node is skipped (let go of in its creating
  /// tick, `exit`), so is one that is leaving already, which only waits for
  /// a child under it, and creation is the only way onto the queue. From
  /// here on the node is in a frame, and `exit` plays what it declares.
  fn start_enter_transitions(&mut self) {
    let now = self.transitions.now_ms;
    for id in std::mem::take(&mut self.transitions.entering) {
      let Ok(i) = self.resolve(id) else {
        continue;
      };
      self.nodes[i as usize].in_frame = true;
      if self.nodes[i as usize].leaving {
        continue;
      }
      let Some(config) = self.transitions.configs.get(&id).cloned() else {
        continue;
      };
      let n = &self.nodes[i as usize];
      let enters = [
        (
          Component::Position,
          lanes3(n.position),
          config.position.and_then(|e| e.from.map(|f| (lanes3(f.value), f.motion))),
        ),
        (Component::Scale, lanes3(n.scale), config.scale.and_then(|e| e.from.map(|f| (lanes3(f.value), f.motion)))),
        (Component::Rotation, n.rotation, config.rotation.and_then(|e| e.from.map(|f| (f.value, f.motion)))),
      ];
      let mut snapped = false;
      // One stagger index per node, shared by all its entering components,
      // so a multi-component enter moves as one item of the cascade.
      let mut stagger: Option<f64> = None;
      for (component, held, enter) in enters {
        let Some((from, motion)) = enter else { continue };
        if stagger.is_none() {
          stagger = Some(self.stagger_delay_for(i, false));
        }
        let target = self.transitions.take_target(id, component).unwrap_or(held);
        if targets_match(component, from, target) {
          continue;
        }
        let n = &mut self.nodes[i as usize];
        match component {
          Component::Position => n.position = [from[0], from[1], from[2]],
          Component::Scale => n.scale = [from[0], from[1], from[2]],
          Component::Rotation => n.rotation = from,
          // The weights enter follows below, on its own lanes.
          Component::Weights => {}
        }
        snapped = true;
        let delay_ms = motion.delay_ms + stagger.unwrap_or(0.0);
        if delay_ms > 0.0 {
          self.transitions.schedule(PendingWrite {
            node: id,
            component,
            to: target,
            spec: motion.spec,
            remaining_ms: delay_ms as f64,
            since_ms: now,
          });
        } else {
          self.transitions.apply(id, component, from, target, motion.spec, TrackStart::now(now));
        }
      }
      if snapped {
        self.nodes[i as usize].local_dirty = true;
        self.enqueue(i);
      }
      // The weights register enters the same way: snapped to `from`,
      // animating to what it holds (or a write already heads for).
      if let Some(f) = config.weights.and_then(|e| e.from) {
        if stagger.is_none() {
          stagger = Some(self.stagger_delay_for(i, false));
        }
        let held = self.nodes[i as usize].weights.clone();
        let target = self.transitions.take_weights_target(id).unwrap_or(held);
        let len = f.value.len().max(target.len());
        let mut from = f.value.clone();
        from.resize(len, 0.0);
        let mut target = target;
        target.resize(len, 0.0);
        if from == target {
          continue;
        }
        self.nodes[i as usize].weights = from.clone();
        self.mark_weights(i);
        let delay_ms = f.motion.delay_ms + stagger.unwrap_or(0.0);
        if delay_ms > 0.0 {
          self.transitions.schedule_weights(PendingWeights {
            node: id,
            to: target,
            spec: f.motion.spec,
            remaining_ms: delay_ms as f64,
            since_ms: now,
          });
        } else {
          self.transitions.retarget_weights(id, &from, &target, f.motion.spec, TrackStart::now(now));
        }
      }
    }
  }

  /// The (node, component) pairs whose tracks settled since the last drain
  /// (the onTransitionEnd feed). Cancelled tracks never appear.
  pub fn take_settled_transitions(&mut self) -> Vec<(NodeId, Component)> {
    std::mem::take(&mut self.transitions.settled)
  }

  pub fn set_visible(&mut self, id: NodeId, visible: bool) -> Result<(), String> {
    let i = self.resolve(id)?;
    if self.nodes[i as usize].visible == visible {
      return Ok(());
    }
    self.nodes[i as usize].visible = visible;
    // A floored node shown or hidden, itself or under this node.
    if !self.screen_clamps.is_empty() {
      self.reach_dirty = true;
    }
    self.enqueue(i);
    Ok(())
  }

  /// Attach the node's draw sink on the sink's target, replacing the one
  /// it had there. A new sink's entry is assumed switched OFF (instance
  /// count 0, how the 3d package adds entries); the next flush turns it on
  /// with a params write if the node is shown. The node re-queues, so its
  /// other params sinks get a params rewrite in that flush too (a queued
  /// node recomputes unconditionally, the reparent rule); a params-free
  /// sink (`DrawSink::params` false) is never written over a bind or an
  /// unbind, so a layer with many views, each an entry bound for its
  /// visibility switch, pays nothing for a view coming or going beside it.
  /// A node's draw sinks
  /// share one sort key: a bind keys every sink of the node with its
  /// order, and `set_sink_order` changes them all.
  pub fn bind_sink(&mut self, id: NodeId, sink: DrawSink) -> Result<(), String> {
    // The side is written with the matrix: an entry the core writes no
    // matrix to would never get the side.
    if sink.side && !sink.params {
      return Err("a sink that takes uClampSide (side) needs uModel (params)".to_string());
    }
    let i = self.resolve(id)?;
    self.bind_seq += 1;
    let seq = self.bind_seq;
    let sinks = &mut self.nodes[i as usize].sinks;
    sinks.retain(|b| b.sink.target != sink.target);
    // A node has one sort key: the bind's is it, on every sink.
    let mut rekeyed: Vec<u64> = vec![sink.target];
    for b in sinks.iter_mut() {
      if b.sink.order != sink.order {
        b.sink.order = sink.order;
        rekeyed.push(b.sink.target);
      }
    }
    sinks.push(BoundSink {
      sink,
      seq,
      entry_on: false,
      fresh: sink.params,
      fade: [1.0, 1.0],
      fed: [0.0; 3],
      fed_eye: [0.0; 3],
      fed_focal: 0.0,
      fed_ortho: false,
      fed_clip: [0.0; 16],
      gate: CullState::Hidden,
    });
    for target in rekeyed {
      if let Some(sort) = self.draw_sorts.get_mut(&target) {
        sort.dirty = true;
      }
    }
    if sink.view_feed.is_some() && !self.view_feeds.contains(&i) {
      self.view_feeds.push(i);
    }
    self.enqueue(i);
    Ok(())
  }

  /// Remove the node's draw sink on `target` (or every draw sink with
  /// None). Issues no write: the entries are the consumer's to remove.
  pub fn unbind_sink(&mut self, id: NodeId, target: Option<u64>) -> Result<(), String> {
    let i = self.resolve(id)?;
    let sorts = &mut self.draw_sorts;
    self.nodes[i as usize].sinks.retain(|b| {
      let keep = target.is_some_and(|t| t != b.sink.target);
      if !keep {
        if let Some(sort) = sorts.get_mut(&b.sink.target) {
          sort.dirty = true;
        }
      }
      keep
    });
    self.enqueue(i);
    Ok(())
  }

  /// Re-key every draw sink of the node (a material swap, a render_order
  /// change): its sorted targets re-sort at the next flush.
  pub fn set_sink_order(&mut self, id: NodeId, order: DrawOrder) -> Result<(), String> {
    let i = self.resolve(id)?;
    for b in &mut self.nodes[i as usize].sinks {
      if b.sink.order != order {
        b.sink.order = order;
        if let Some(sort) = self.draw_sorts.get_mut(&b.sink.target) {
          sort.dirty = true;
        }
      }
    }
    Ok(())
  }

  /// Change the "on" count of every draw sink (an instanced mesh's record
  /// count). Entries currently on get the new count through `out` at once;
  /// returns whether any did.
  pub fn set_sink_count(&mut self, id: NodeId, count: u32, out: &mut dyn SinkWriter) -> Result<bool, String> {
    let i = self.resolve(id)?;
    let n = &mut self.nodes[i as usize];
    if n.sinks.is_empty() {
      return Err(format!("spatial node {id} has no draw sink"));
    }
    let mut wrote = false;
    n.sinks.retain_mut(|b| {
      b.sink.count = count;
      if !b.entry_on {
        return true;
      }
      let landed = out.write_count(b.sink.target, b.sink.draw, count);
      wrote |= landed;
      landed
    });
    Ok(wrote)
  }

  /// Effective visibility as of the last flush.
  pub fn shown(&self, id: NodeId) -> Result<bool, String> {
    Ok(self.nodes[self.resolve(id)? as usize].shown)
  }

  /// The node's world matrix as the tree stands NOW, pending writes
  /// included: a dirty chain is composed on the fly without clearing any
  /// flag, so the next flush still sees it. O(depth) when something above
  /// is dirty, a copy otherwise.
  pub fn world(&self, id: NodeId) -> Result<Mat4, String> {
    Ok(self.world_of(self.resolve(id)?))
  }

  /// `world` for a live node index: its stored world when nothing on its
  /// chain is pending, else the chain recomposed from the highest pending
  /// node down, in the flush's order (so the same values). The chain is
  /// kept on the stack up to `WORLD_CHAIN_INLINE` deep, which no allocation
  /// costs; a deeper chain continues on the heap.
  fn world_of(&self, i: u32) -> Mat4 {
    let mut inline = [0u32; WORLD_CHAIN_INLINE];
    let mut deep: Vec<u32> = Vec::new();
    let mut len = 0usize;
    let mut top_dirty = None;
    let mut cursor = Some(i);
    while let Some(c) = cursor {
      let n = &self.nodes[c as usize];
      if n.queued || n.local_dirty {
        top_dirty = Some(len);
      }
      if len < WORLD_CHAIN_INLINE {
        inline[len] = c;
      } else {
        deep.push(c);
      }
      len += 1;
      cursor = n.parent;
    }
    let Some(top) = top_dirty else {
      return self.nodes[i as usize].world;
    };
    let at = |k: usize| if k < WORLD_CHAIN_INLINE { inline[k] } else { deep[k - WORLD_CHAIN_INLINE] };
    let mut world = match self.nodes[at(top) as usize].parent {
      Some(p) => self.nodes[p as usize].world,
      None => IDENTITY,
    };
    for k in (0..=top).rev() {
      let n = &self.nodes[at(k) as usize];
      let local = if n.local_dirty { compose(n.position, n.rotation, n.scale) } else { n.local };
      world = multiply(world, local);
    }
    world
  }

  /// Recompute every queued subtree and hand the sink writes to `out`. A
  /// group whose write did not land is dropped with it (see `SinkWriter`);
  /// the slots still naming it stage nothing, so it never writes again.
  pub fn flush(&mut self, out: &mut dyn SinkWriter) {
    self.flush_id += 1;
    if !self.origin_shifts.is_empty() {
      self.origin_pass(out);
    }
    self.refit_shaped();
    if !self.queue.is_empty() {
      let queue = std::mem::take(&mut self.queue);
      for &i in &queue {
        if !self.nodes[i as usize].alive || self.has_queued_ancestor(i) {
          continue;
        }
        let (parent_world, parent_shown) = match self.nodes[i as usize].parent {
          Some(p) => (self.nodes[p as usize].world, self.nodes[p as usize].shown),
          None => (IDENTITY, true),
        };
        let parent_scope = match self.nodes[i as usize].parent {
          Some(p) => self.nodes[p as usize].lod_scope,
          None => None,
        };
        self.recompute(i, &parent_world, false, parent_shown, parent_scope, out);
      }
      for &i in &queue {
        self.nodes[i as usize].queued = false;
      }
    }
    if !self.lod_dirty.is_empty() || !self.lod_moved.is_empty() {
      self.lod_pass();
    }
    if !self.occlusion.is_empty() || self.occluders_moved {
      self.occlusion_pass();
    }
    if !self.touched.is_empty() || !self.frustum_dirty.is_empty() || !self.occlusion_retest.is_empty() {
      self.cull_pass(out);
    }
    if self.residency.needs_pass(self.regions_moved || self.grids_moved) {
      self.regions_moved = false;
      self.grids_moved = false;
      self.residency.pass(&mut self.nodes, &mut self.region_nodes);
    }
    // After the walk (worlds fresh) and unconditionally: the feed reacts
    // to view writes and node rotations alike, and its own epsilon gate
    // is the cheap early-out.
    self.view_feed_pass(out);
    if self.draw_sorts.values().any(|s| s.dirty || s.view_moved) {
      self.order_pass(out);
    }
    // Shared params changed by the walk, an unbind or a destroy go out
    // once per flush, whole; a group nothing references any more goes
    // with its last write.
    self.shared.retain(|(target, name), group| {
      let mut landed = true;
      if group.dirty {
        group.dirty = false;
        landed = out.write_shared(*target, name, &group.values);
      }
      landed && group.refs > 0
    });
    // The rigs' curve bindings: a changed curve value into its param.
    self.flush_curve_sinks(out);
    // Instance staging publishes the same way: one coalesced dirty range
    // per buffer per flush, a group dropping with its last write. The
    // buffer's declarations outlive its group (the next bind's group
    // takes them) and go with the buffer: a write that did not land.
    let instance_origins = &mut self.instance_origins;
    let instance_boxes = &mut self.instance_boxes;
    self.instances.retain(|buffer, group| {
      let mut landed = true;
      if let Some((lo, hi)) = group.dirty.take() {
        landed = out.write_instances(*buffer, lo as u32, hi as u32, &group.values, group.boxes.as_deref());
      }
      if !landed {
        instance_origins.remove(buffer);
        instance_boxes.remove(buffer);
      }
      landed && group.refs > 0
    });
    // Palette staging publishes whole per texture: the matrix rows the
    // walk staged (anchor-relative already, see `PaletteGroup`) and the
    // weights rows from the registers.
    self.stage_weights();
    if self.palettes.values().any(|g| g.dirty || g.refs == 0) {
      self.palettes.retain(|texture, group| {
        let mut landed = true;
        if group.dirty {
          group.dirty = false;
          landed = out.write_texture(*texture, &group.values);
        }
        landed && group.refs > 0
      });
    }
    // Spatial audio last: the worlds, the view frames and the occluders
    // are all current, and its writes are the mixer's, not a paint's.
    self.emitter_pass(out);
  }

  fn has_queued_ancestor(&self, i: u32) -> bool {
    let mut cursor = self.nodes[i as usize].parent;
    while let Some(c) = cursor {
      if self.nodes[c as usize].queued {
        return true;
      }
      cursor = self.nodes[c as usize].parent;
    }
    false
  }

  fn recompute(
    &mut self,
    i: u32,
    parent_world: &Mat4,
    parent_changed: bool,
    parent_shown: bool,
    parent_scope: Option<(u32, u32)>,
    out: &mut dyn SinkWriter,
  ) {
    let n = &mut self.nodes[i as usize];
    let mut changed = parent_changed;
    if n.local_dirty {
      n.local = compose(n.position, n.rotation, n.scale);
      n.local_dirty = false;
      changed = true;
    }
    // A queued node recomputes unconditionally: a re-parent or a sink
    // change leaves the matrices alone but the subtree still has to be
    // revisited (a new parent means a new world matrix).
    if changed || n.queued {
      n.world = multiply(*parent_world, n.local);
      changed = true;
    }
    let shown = parent_shown && n.visible;
    let scope = n.lod_level.or(parent_scope);
    let touched = changed || shown != n.shown || n.queued || scope != n.lod_scope;
    if n.occluder.is_some() && (changed || shown != n.shown) {
      self.occluders_moved = true;
      self.emitters.occluders_changed = true;
    }
    if changed && n.audio_refs > 0 {
      n.audio_moved = true;
      self.emitters.any_moved = true;
    }
    n.shown = shown;
    n.lod_scope = scope;
    if changed {
      if let Some(r) = n.region.as_mut() {
        r.moved = true;
        self.regions_moved = true;
      }
      if n.placed_grids > 0 {
        self.grids_moved = true;
      }
    }
    if changed && !n.lod_check && (n.lod.is_some() || n.records.len() > 1) {
      n.lod_check = true;
      self.lod_moved.push(i);
    }
    let refit = n.bound.is_some() && (changed || n.leaf.is_none());
    if changed || n.world_box.is_none() {
      n.world_box = match (n.cull_bounds, n.bound) {
        (Some(b), _) => Some(world_box(&b, &n.world)),
        (None, Some(b)) => Some(b.posed_world_box(&n.world)),
        (None, None) => None,
      };
    }

    if changed {
      // Disjoint borrows: the node's slots read (an immutable re-borrow, so
      // a palette anchor's world is readable too), the groups written.
      let n = &self.nodes[i as usize];
      let nodes = &self.nodes;
      let origins = &self.origins;
      let shared = &mut self.shared;
      for slot in &n.slots {
        let v = match slot.projection {
          Projection::Direction(local) => {
            let v = transform_vector(&n.world, local);
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l > 0.0 {
              [v[0] / l, v[1] / l, v[2] / l]
            } else {
              [0.0; 3]
            }
          }
          Projection::Position => {
            let o = origins.get(&slot.target).copied().unwrap_or([0.0; 3]);
            [n.world[12] - o[0], n.world[13] - o[1], n.world[14] - o[2]]
          }
        };
        let v = v.map(|x| x as f32);
        let at = slot.index as usize * 3;
        if let Some(group) = shared.get_mut(&(slot.target, slot.name.clone())) {
          if group.values[at..at + 3] != v {
            group.values[at..at + 3].copy_from_slice(&v);
            group.dirty = true;
          }
        }
      }
      let palettes = &mut self.palettes;
      let flush_id = self.flush_id;
      for slot in &n.texture_slots {
        if let Some(group) = palettes.get_mut(&slot.texture) {
          // The anchor's inverse, once per flush per texture: the anchor
          // is an ancestor, so the walk has its world fresh by now. A dead
          // anchor reads as identity (the consumer tears joints down
          // before their model root, so live sinks never see it).
          if group.inv_flush != flush_id {
            group.inv_flush = flush_id;
            group.anchor_inv = match group.anchor.and_then(|a| node_at(nodes, a)) {
              Some(anchor) => invert_affine(&anchor.world),
              None => IDENTITY,
            };
          }
          let m = narrow(&multiply(group.anchor_inv, multiply(n.world, slot.post)));
          let at = slot.row as usize * 16;
          if group.values[at..at + 16] != m {
            group.values[at..at + 16].copy_from_slice(&m);
            group.dirty = true;
          }
        }
      }
    }
    let world = self.nodes[i as usize].world;
    if changed && !self.nodes[i as usize].cull_owners.is_empty() {
      // A group member moved: the owners re-test against the fresh union.
      let owners = self.nodes[i as usize].cull_owners.clone();
      for o in owners {
        if let Ok(j) = self.resolve(o) {
          self.touch(j);
        }
      }
    }
    if touched && !self.nodes[i as usize].sinks.is_empty() && !self.nodes[i as usize].queued_touch {
      self.nodes[i as usize].queued_touch = true;
      self.touched.push(i);
    }
    // The inverse-transpose is one matrix however many sinks ask for it.
    let mut normal: Option<Mat4f> = None;
    // The clamp side likewise: computed once, and only for a sink that
    // takes it on a node that clamps (the node's clamp flag and own scale
    // are read only then: a node without such a sink touches neither).
    let mut side: Option<f32> = None;
    // Entries that are on AND staying on get their fresh matrix here; the
    // switch itself (visibility and the frustum) is the cull pass's, after
    // the walk, so a group's boxes are all current when it is decided. An
    // entry that is off, or about to go off, remembers it owes a params
    // write for when it turns on (a group member not yet recomputed can
    // make the test here say off while the pass says on: the owed write
    // covers that). A params-free sink takes no part: its entry has no
    // matrix to write, so a queued node (a bind or unbind of a sibling
    // sink) costs it nothing. A sink whose entry is gone (a write that did
    // not land) is released here: the entry was the consumer's to remove,
    // and it did.
    let mut k = 0;
    while k < self.nodes[i as usize].sinks.len() {
      let b = self.nodes[i as usize].sinks[k];
      let staying_on = shown
        && b.entry_on
        && self.view_gate(i, b.sink.target).is_none()
        && self.lod_allows(i, b.sink.target, b.sink.fade);
      let origin = self.origin_of(b.sink.target);
      let writes = staying_on && (changed || b.fresh);
      if writes && b.sink.side && side.is_none() {
        let node = &self.nodes[i as usize];
        if node.clamps {
          side = Some(clamp_side(&world, node.scale) as f32);
        }
      }
      let sinks = &mut self.nodes[i as usize].sinks;
      if !b.sink.params {
        k += 1;
        continue;
      }
      if writes {
        if b.sink.normal && normal.is_none() {
          normal = Some(narrow(&normal_matrix(&world)));
        }
        sinks[k].fresh = false;
        let model = relative(&world, origin);
        if !out.write_params(
          b.sink.target,
          b.sink.draw,
          &model,
          if b.sink.normal { normal.as_ref() } else { None },
          if b.sink.side { side } else { None },
        ) {
          sinks.remove(k);
          continue;
        }
      } else if changed {
        sinks[k].fresh = true;
      }
      k += 1;
    }
    let level = self.nodes[i as usize].record_level as usize;
    let record = self.nodes[i as usize].records.get(level).copied();
    let record_on = self.nodes[i as usize].record_on;
    if let Some(rec) = record {
      if shown && (changed || !record_on) {
        let m = self.anchored(rec.buffer, &world);
        self.stage_pose(i, &rec, Some(&m));
        self.nodes[i as usize].record_on = true;
      } else if !shown && record_on {
        self.stage_pose(i, &rec, None);
        self.nodes[i as usize].record_on = false;
      }
    }
    if refit {
      self.refit_leaf(i);
    }
    let mut k = 0;
    while k < self.nodes[i as usize].children.len() {
      let c = self.nodes[i as usize].children[k];
      self.recompute(c, &world, changed, shown, scope, out);
      k += 1;
    }
  }
}
