//! The GPU protocol layer: the plain-data vocabulary shared by the UI
//! thread's Context mirrors and the raster thread's executors. Draw-state
//! vocabulary and validators (`vocab`), the command/introspection shapes
//! (`spec`, `resources`), device ceilings (`limits`), buffer write leases
//! (`lease`), the async jobs' mailbox (`jobs`), instance ordering
//! (`order`), a target's damage rectangles
//! (`damage`) and the pending dirt they sit in (`dirt`), and the
//! texture/sampling vocabulary plus the UI-side registry (`texture`).
//!
//! No GL here, by design: nothing in this module takes a `glow::Context`,
//! so the "sol-ui has zero GL" thread contract is visible in the module
//! graph. The GL executors these shapes drive - programs, passes, targets,
//! buffers, the sampler cache - live in `gl/`, raster-thread-only.

mod damage;
mod dirt;
mod draw_list;
pub(crate) mod jobs;
mod lease;
mod limits;
mod order;
mod order_worker;
pub(crate) mod resources;
pub(crate) mod spec;
pub(crate) mod texture;
pub(crate) mod vocab;

#[cfg(test)]
pub use damage::MAX_DAMAGE_RECTS;
pub use damage::{project_box, BoxDamage};
pub use damage::{DamageRects, ListDamage, PxRect, TargetDirt, DAMAGE_EDGE_PX};
pub use dirt::{Dirt, DirtySet};
pub use draw_list::{
  check_stand_in_layouts, gather_list, stand_in_breaks, stand_in_segments, CellIndex, DrawList, ListChange, ListOrder,
  StandInStep,
};
// The glyph vocabulary is anvil's, re-exported under its former path.
pub use anvil::{CoverageMode, CoveragePolicy, GlyphQuad, GlyphRun, GradientKind, RampGradient, RAMP_WIDTH};
pub use jobs::{GpuJobDone, GpuJobLanded, GpuJobMode};
pub use lease::WriteLeases;
pub use limits::GpuLimits;
pub(crate) use order::check_direction;
pub use order::{
  materialize_indices, materialize_indices_through, order_packed, order_permutation, CellBox, CellOptions, CellSize,
  InstanceOrder, KeyColumn, KeyOptions, OrderKey, OrderOptions, OrderScratch, OrderView, PackedFormat, PackedKey,
  RecordExtent, RunTable, Selection, CELL_BOX_FLOATS, INDEX_NONE, RUN_RAMP_SAMPLES,
};
pub use order_worker::{OrderCounters, OrderWorker, PackedJob, SortJob};
pub use resources::{
  DrawListFacts, GpuBufferInfo, GpuBufferLayoutInfo, GpuPaintShaderInfo, GpuPipelineInfo, GpuProgramInfo,
  GpuRegionInfo, GpuRenderPipelineInfo, GpuResources, GpuTextureInfo, GpuWindowShaderInfo, LostContent,
  SnapshotTextureInfo, SNAPSHOT_LABEL,
};
pub use spec::{DepthStorage, DrawSpec, NodeShader, PipelineSpec, StandIn, TargetSpec, WindowShader};
pub use texture::{
  check_cube_faces, mip_levels, mip_size, SamplerFilter, SamplerOptions, SamplerOverride, SamplerState, SamplerUpdate,
  SamplerWrap, TextureBox, TextureEntry, TextureFormat, TextureRect, TextureRegistry, TextureShape, CUBE_FACES,
  MIN_ANISOTROPY,
};
#[cfg(test)]
pub use vocab::merge_bindings;
pub use vocab::{
  blend_name, buffer_strides, cull_name, parse_blend, parse_cull, resolve_draw_range, validate_binding_shapes,
  validate_buffers, validate_draw_range, validate_order, validate_param_if_declared, validate_params,
  validate_texture_bindings, AttrFormat, AttributeTable, BlendMode, BoundTexture, BufferBound, BufferIds, BufferLayout,
  BufferStride, BufferUpdate, CullMode, DepthState, DrawBounds, DrawPlacement, DrawRange, DrawUpdate, IndexFormat,
  ParamValue, PipelineDesc, ShaderStage, StepMode, TextureBinding, Topology, UniformKind, UniformSlot, UniformTable,
  VertexAttr, COVERING_TRIANGLE_RANGE, COVERING_TRIANGLE_VERTICES, MAX_BUFFERS,
};
