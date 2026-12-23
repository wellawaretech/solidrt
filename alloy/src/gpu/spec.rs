//! The command-channel shapes: everything a create carries from the UI thread
//! to the raster thread in one owned value, serving both the public Context
//! API and the RasterCmd payloads.

use super::order::InstanceOrder;
use super::vocab::{BufferIds, DrawRange, IndexFormat, ParamValue, PipelineDesc, TextureBinding};
use crate::gpu::SamplerState;

/// What depth storage a draw target owns (`create_draw_target`'s `depth`
/// option). `Buffer` is a private renderbuffer: tested and written by the
/// entries, sampleable by nothing. `Texture` is a depth texture with a
/// registry id of its own (`Context::depth_texture`), so another pass can
/// sample the target's depth - shadow maps, depth-of-field, SSAO. Both are
/// cleared once per render; the choice is creation state like `samples`,
/// and `Texture` is rejected with `samples >= 2` (a multisampled depth
/// texture is not sampleable, and a resolve would be a blit).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DepthStorage {
  #[default]
  None,
  Buffer,
  Texture,
}

impl DepthStorage {
  pub fn is_some(self) -> bool {
    self != DepthStorage::None
  }
}

/// The per-target half of a mesh target create: output size, clear, sampling,
/// render mode, load op. What is drawn into the target is the entry half
/// (`DrawSpec`) - one entry for the single-draw creates, a mutable ordered
/// list for draw targets. Owned, so the one struct serves both the public API
/// and the raster channel.
pub struct TargetSpec {
  pub width: u32,
  pub height: u32,
  pub clear_color: [f32; 4],
  /// How the target's output is sampled everywhere (shader inputs, display).
  pub sampler: SamplerState,
  /// Render mode. False (the default): the dirty flush renders the target
  /// whenever its inputs change, which requires the pass to be a pure
  /// function of them. True: the flush never renders it - only an explicit
  /// `render_target` does, in call order - which is what makes
  /// non-idempotent passes (accumulation, feedback) legal. Creation and
  /// resize clear a manual target instead of rendering it.
  pub manual: bool,
  /// Color load op. False (the default, loadOp "clear"): every render clears
  /// to `clear_color` first. True (loadOp "load"): the draws land over the
  /// previous contents - single-target accumulation. Requires `manual`
  /// (Context rejects the combination otherwise): on a flush-rendered target
  /// the output would depend on how often the flush ran. Depth is per-render
  /// scratch and always clears. Creation and resize still clear, so a load
  /// target starts (and restarts) at `clear_color`.
  pub load: bool,
  /// Multisample count for the mesh-target creates (1 = single-sample, the
  /// default). Storage only: the target texture stays single-sample and the
  /// id keeps meaning the resolved output. Clamped to the device maximum;
  /// a configuration the driver refuses falls back to single-sample with a
  /// warning (see `ShaderTexture::samples` for the effective value).
  /// Rejected together with `load`: ES 3.0 cannot blit single-sample
  /// contents back into multisampled storage, so "draw over the previous
  /// contents" has no implementation there.
  pub samples: u32,
  /// Free-form debug name for the target's texture (WebGPU's label),
  /// surfaced in the resource inventory and raster-side messages.
  pub label: Option<String>,
}

/// One draw entry of a mesh target: the pipeline it draws with and everything
/// bound to this entry - the concrete buffers, draw range, uniform values,
/// and sampler inputs. The single-draw creates carry exactly one;
/// `add_draw` appends one to a draw target's ordered list. The default is
/// attributeless: no pipeline, no buffers, the whole-buffer draw range.
#[derive(Default)]
pub struct DrawSpec {
  /// Registry id of the render pipeline; 0 only on the fused create path,
  /// whose pipeline is anonymous and travels as `PipelineSpec::pipeline`.
  pub pipeline: u64,
  /// Registry ids of the buffers the pipeline's layouts describe, one per
  /// layout in declaration order (0 = none at that index); the buffer at
  /// index i is read at `PipelineDesc::buffers[i]`'s step and stride.
  /// Required exactly for the declared layouts. All zero = attributeless
  /// rendering via gl_VertexID.
  pub buffers: [u64; super::vocab::MAX_BUFFERS],
  /// Index binding: (index buffer registry id, element format). Present =
  /// the entry draws indexed (glDrawElements): `draw` then counts indices
  /// into this buffer, and vertices are fetched through their values. One
  /// buffer kind serves both roles (as in WebGPU and WebGL) - any
  /// `create_gpu_buffer` result works here.
  pub index: Option<(u64, IndexFormat)>,
  /// Which vertices (or, indexed, which indices) to draw and how many
  /// instances (see `DrawRange`). A negative count here means "the rest of
  /// the buffer"; Context resolves it (`resolve_draw_range`) before the
  /// spec crosses to the raster thread.
  pub draw: DrawRange,
  pub params: Vec<(String, ParamValue)>,
  pub textures: Vec<TextureBinding>,
  /// The entry's declared instance order (see `InstanceOrder`): records of
  /// its instance-step buffers draw in key order, gathered at each lease
  /// publish. UI-side state only - Context takes it before the spec crosses
  /// the channel; the raster thread receives already-gathered blocks and
  /// never sees this field.
  pub order: Option<InstanceOrder>,
  /// Debug name of the entry, reported beside it in the resource
  /// inventory (`GpuDrawInfo::label`) so a draw is found by what it draws
  /// (a model part's name) rather than by matching counts. Free-form; the
  /// GPU never sees it.
  pub label: Option<String>,
  /// Present = the entry is a stand-in (see `StandIn`): it draws in place
  /// of one record of another entry of the same target.
  pub stand_in: Option<StandIn>,
}

/// A stand-in entry's host: the entry draws in place of record `record`
/// of entry `draw` on the same target, at that record's place in the
/// host's instance order (slot order, key order, a culled list), once,
/// with the host's instance-step buffers bound at that record and an
/// instance count of 1. The host skips its own vertices for that record,
/// and a record the host does not draw (culled, past its instance count)
/// draws no stand-in. The stand-in's pipeline declares the host
/// pipeline's instance-step layouts at the same buffer indices with the
/// same strides; its own buffers hold the vertex-step ones. It is not
/// part of `set_draw_order`'s permutation; removing it gives the record
/// back to the host, and removing the host removes its stand-ins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StandIn {
  pub draw: u64,
  pub record: u32,
}

impl DrawSpec {
  /// The entry's buffer ids by role (see `BufferIds`).
  pub fn buffer_ids(&self) -> BufferIds {
    BufferIds { buffers: self.buffers, index: self.index }
  }
}

/// Everything `create_pipeline_texture` (the fused convenience) needs:
/// sources to compile, the draw state they run with, and the target plus the
/// one draw entry - the same halves the split API takes separately.
/// `entry.pipeline` is 0: the compiled pipeline is anonymous.
pub struct PipelineSpec {
  pub vertex_src: String,
  pub fragment_src: String,
  /// Prepend the stage headers, one flag for both stages (the header rule,
  /// `gl::program::apply_header`).
  pub header: bool,
  pub pipeline: PipelineDesc,
  pub target: TargetSpec,
  pub entry: DrawSpec,
}

/// The window shader declaration: a linked program drawn over the window's
/// finished frame as the last step before present. The frame resolves into a
/// runtime-owned layer texture the program samples as `uniform sampler2D
/// uSource` (top-left origin, like every sampled texture); `iResolution` is
/// the window in physical pixels. Drawn attributeless as triangles at
/// `vertex_count` vertices (3 = the covering triangle).
#[derive(Clone, Debug, PartialEq)]
pub struct WindowShader {
  /// Registered program handle (see `link_shader_program` and
  /// `compile_fragment_program`).
  pub program: u64,
  /// Float uniforms filled by name.
  pub params: Vec<(String, ParamValue)>,
  /// Extra sampler2D inputs: uniform name -> texture registry id.
  pub textures: Vec<TextureBinding>,
  pub vertex_count: i32,
  /// Retain a second layer holding the last resolved frame, exposed to the
  /// program as `uniform sampler2D uPrevious` (one-frame history: motion
  /// echo, frame differencing). Costs one extra window-sized texture while
  /// declared. A fresh history layer samples opaque black until the second
  /// shaded frame.
  pub previous: bool,
}

/// A shader declared on a snapshot repaint boundary: one fullscreen pass of a
/// linked program over the boundary's rasterized subtree, composited in its
/// place (see `rendertree::boundary::snapshot_node`). The rasterization
/// binds as `uniform sampler2D uSource` (top-left origin, like every sampled
/// texture); `iResolution` is the boundary in physical pixels. The program
/// contract matches shader targets, not the window pass: offscreen in,
/// offscreen out.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeShader {
  /// Registered program handle (see `link_shader_program` and
  /// `compile_fragment_program`).
  pub program: u64,
  /// Float uniforms filled by name.
  pub params: Vec<(String, ParamValue)>,
  /// Extra sampler2D inputs: uniform name -> texture registry id.
  pub textures: Vec<TextureBinding>,
  /// Transparent margin in logical px on every side of the layout box, for
  /// the effect to write into (glow, shadow, bleeding blur). Composite-side
  /// geometry only: it grows the rasterized canvas and the composited quad,
  /// while the subtree's own paint stays clipped to the layout box; the pass
  /// itself never reads it (declare an app uniform to know the margin in the
  /// program).
  pub outset: f32,
  /// Retain the prior rasterization of the subtree, exposed to the program
  /// as `uniform sampler2D uPrevious`. Source history, not output history:
  /// it rotates when the content actually re-rasterizes, not per frame - so
  /// for a static subtree with animated params uPrevious equals uSource,
  /// and on a content change it holds exactly the old look (transition
  /// material: cross-dissolve old into new). Feedback/accumulation is not
  /// this; that stays with manual targets. Costs one extra canvas-sized
  /// texture while declared; transparent until the first rotation, and
  /// reset to transparent by a canvas resize.
  pub previous: bool,
}
