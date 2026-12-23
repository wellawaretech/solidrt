//! Introspection DTOs: a point-in-time inventory of the GPU bookkeeping, for
//! resource introspection (the dev server's gpu query). Plain data only, so
//! consumers stay free of GL types.

use super::vocab::{ParamValue, TextureBinding};
use super::SamplerState;

/// What a context recovery could not bring back (okf/done/gpu-context-loss.md):
/// the ids whose content only the app holds, reported to it once the engine
/// has rebuilt everything else behind the same ids. `textures` are the
/// uploaded ones (every shape), now undefined; `buffers` are zeroed;
/// `targets` are the manual render targets, now cleared, whose next render
/// is the app's to issue. Flush-rendered targets re-render themselves, and
/// the engine refills what it owns (the text atlas, camera and video
/// textures, snapshot boundaries).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LostContent {
  pub textures: Vec<u64>,
  pub buffers: Vec<u64>,
  pub targets: Vec<u64>,
}

#[derive(Default)]
pub struct GpuResources {
  pub textures: Vec<GpuTextureInfo>,
  pub buffers: Vec<GpuBufferInfo>,
  pub pipelines: Vec<GpuPipelineInfo>,
  pub render_pipelines: Vec<GpuRenderPipelineInfo>,
  pub programs: Vec<GpuProgramInfo>,
  pub paint_shaders: Vec<GpuPaintShaderInfo>,
  pub window_shader: Option<GpuWindowShaderInfo>,
}

/// The active window shader: its program and the retained layer's pixel size
/// (0x0 until the first shaded frame allocates it).
pub struct GpuWindowShaderInfo {
  pub program_id: u64,
  pub width: u32,
  pub height: u32,
  /// The `uPrevious` history layer is declared AND allocated.
  pub previous: bool,
  /// Shaded frames that skipped the tree raster and ran only the pass over
  /// the retained layer (the clean-tree fast path), cumulative for this
  /// raster thread.
  pub pass_only_frames: u64,
}

pub struct GpuTextureInfo {
  /// The registry id; None for a snapshot boundary's texture no id was
  /// vended for (`node` names whose it is).
  pub id: Option<u64>,
  /// For a snapshot boundary's texture (labelled SNAPSHOT_LABEL), the
  /// boundary's node id; None for every other texture.
  pub node: Option<u64>,
  pub width: u32,
  pub height: u32,
  /// The slices of a 3D texture or the layers of an array; 1 otherwise.
  pub depth: u32,
  /// A shader or pipeline renders into this texture (vs a sampled upload).
  pub target: bool,
  /// Pixel format name: "rgba8" or "r8" for uploads, "rgba8" for a target's
  /// color, "depth24" for a draw target's depth texture id.
  pub format: &'static str,
  /// "2d", "cube", "3d" or "2d-array" (see `TextureShape`).
  pub shape: &'static str,
  /// The id's declared sampling (filter, wrap, mip chain, anisotropy): the
  /// other creation-time state beside `format`, so a soft or aliased map
  /// can be diagnosed from the inventory instead of the create call.
  pub sampler: SamplerState,
  /// The texel storage at the declared format, in bytes: every level of the
  /// mip chain when the sampling keeps one, all six faces of a cube map,
  /// every slice or layer of a volume (`TextureShape::storage_byte_len`).
  /// What the id costs in GPU memory as declared (a driver that expands a
  /// compressed format it lacks in hardware holds more; multisample and
  /// depth attachments of a target are not part of it).
  pub byte_length: usize,
  /// The create's debug label, when one was given.
  pub label: Option<String>,
}

/// The label the GPU inventory gives a snapshot boundary's textures
/// (`GpuResources::add_snapshot_textures`).
pub const SNAPSHOT_LABEL: &str = "snapshot";

/// A texture a snapshot boundary holds (`RenderTree::snapshot_textures`):
/// its raster, or with a boundary shader the pass output and its history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotTextureInfo {
  /// The boundary's node id.
  pub node: u64,
  /// The registry id the raster is vended under (`snapshotTexture`), when
  /// the registry holds it: the inventory and the registry's count already
  /// list it. None for a texture no registry holds.
  pub id: Option<u64>,
  pub width: u32,
  pub height: u32,
}

impl GpuResources {
  /// Join the snapshot boundaries' textures to the inventory, labelled
  /// SNAPSHOT_LABEL with their node: one vended under an id marks that
  /// entry (adopted unlabelled), every other one is an entry of its own
  /// with no id, an rgba8 2D texture of its size.
  pub fn add_snapshot_textures(&mut self, snapshots: &[SnapshotTextureInfo]) {
    for snapshot in snapshots {
      if let Some(id) = snapshot.id {
        if let Some(entry) = self.textures.iter_mut().find(|t| t.id == Some(id)) {
          entry.node = Some(snapshot.node);
          entry.label.get_or_insert_with(|| SNAPSHOT_LABEL.to_string());
        }
        continue;
      }
      let (width, height) = (snapshot.width, snapshot.height);
      self.textures.push(GpuTextureInfo {
        id: None,
        node: Some(snapshot.node),
        width,
        height,
        depth: 1,
        target: false,
        format: super::TextureFormat::Rgba8.name(),
        shape: super::TextureShape::D2.name(),
        sampler: SamplerState::default(),
        byte_length: super::TextureShape::D2.storage_byte_len(super::TextureFormat::Rgba8, width, height, 1, false),
        label: Some(SNAPSHOT_LABEL.to_string()),
      });
    }
  }
}

pub struct GpuBufferInfo {
  pub id: u64,
  pub byte_length: usize,
  /// The create's debug label, when one was given.
  pub label: Option<String>,
}

pub struct GpuProgramInfo {
  pub id: u64,
  /// The create's debug label, when one was given.
  pub label: Option<String>,
}

/// A registered paint shader (`Context::create_paint_shader`): a fragment
/// program a `<shader>` element draws straight into the frame.
pub struct GpuPaintShaderInfo {
  pub id: u64,
  /// The create's debug label, when one was given.
  pub label: Option<String>,
}

/// A registered render pipeline: a program paired with the draw state its
/// targets share.
pub struct GpuRenderPipelineInfo {
  pub id: u64,
  pub program_id: u64,
  /// The create's debug label, when one was given.
  pub label: Option<String>,
  pub topology: &'static str,
  /// "none", "add", "multiply" or "alpha".
  pub blend: &'static str,
  /// "none", "back", or "front".
  pub cull: &'static str,
  pub depth: bool,
  pub depth_write: bool,
  /// The declared buffer layouts in binding order; empty for an
  /// attributeless pipeline.
  pub buffers: Vec<GpuBufferLayoutInfo>,
}

/// One declared buffer layout, as reported: its step ("vertex" or
/// "instance"), record stride, and (name, format string, byte offset) per
/// attribute.
pub struct GpuBufferLayoutInfo {
  pub step: &'static str,
  pub stride: i32,
  pub attributes: Vec<(String, String, i32)>,
}

/// A sub-target's place, as reported in `GpuPipelineInfo::region`: the
/// parent it renders into and its rectangle there (top-left origin).
pub struct GpuRegionInfo {
  pub parent: u64,
  pub x: i32,
  pub y: i32,
  pub width: u32,
  pub height: u32,
}

/// What a draw list did, as the inventory reports it per entry: the
/// population it draws from, the records its view last drew, how often it
/// rebuilt, how often a write patched it in place, and what its last
/// rebuild cost (cull, sort and gather) in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DrawListFacts {
  pub population: usize,
  pub visible: usize,
  pub rebuilds: u64,
  pub patches: u64,
  pub build_ms: f32,
}

/// One entry of a draw target's ordered list, as reported in
/// `GpuPipelineInfo::draws`.
pub struct GpuDrawInfo {
  /// The entry's stable draw id (target-scoped, UI-allocated).
  pub id: u64,
  /// The registered pipeline this entry draws with.
  pub pipeline_id: Option<u64>,
  /// The entry's bound buffers in layout order; empty when its pipeline
  /// declares no layouts.
  pub buffer_ids: Vec<u64>,
  /// The entry's index buffer; present = it draws indexed, and the range
  /// fields below count indices.
  pub index_buffer_id: Option<u64>,
  /// "uint16" or "uint32", present with `index_buffer_id`.
  pub index_format: Option<&'static str>,
  pub topology: &'static str,
  /// "none", "add", "multiply" or "alpha".
  pub blend: &'static str,
  /// "none", "back", or "front".
  pub cull: &'static str,
  /// Whether this entry's draw writes depth.
  pub depth_write: bool,
  pub first_vertex: i32,
  pub vertex_count: i32,
  pub instance_count: i32,
  /// The entry's draw list, when it draws one (an entry with an instance
  /// order over records the app writes); its `instance_count` is then the
  /// list's visible count.
  pub list: Option<DrawListFacts>,
  /// The float uniforms applied on the entry's most recent render.
  pub params: Vec<(String, ParamValue)>,
  /// sampler2D uniform name -> source texture id.
  pub textures: Vec<TextureBinding>,
  /// The entry's debug label, when the add gave one (`DrawSpec::label`).
  pub label: Option<String>,
  /// How many submissions the entry's last render was issued as under the
  /// submission budget (gl::slicing): 1 = one draw call; 0 = not rendered
  /// yet, or under the work floor and never measured.
  pub slices: u32,
  /// The longest submission of that render, microseconds: the slowest
  /// slice, or the bound a one-slice render read (0 = unmeasured).
  pub submission_micros: u64,
}

pub struct GpuPipelineInfo {
  /// The registry id its output texture is sampleable under.
  pub texture_id: u64,
  /// The create's debug label, when one was given (held by the target's
  /// texture entry, same id).
  pub label: Option<String>,
  /// "pipeline" (a fixed single-entry target: the split create, or a fused
  /// one - createShaderTexture, createPipelineTexture - which reports
  /// `program_id` None) or "draws" (a draw target: ordered entry list, see
  /// `draws`).
  pub kind: &'static str,
  /// The shared program behind this target's pipeline; None when it was
  /// created through a fused path and owns its program alone.
  pub program_id: Option<u64>,
  /// The registered pipeline this target was created from; None for the
  /// fused paths.
  pub pipeline_id: Option<u64>,
  /// The first entry's bound buffers in layout order; empty when its
  /// pipeline declares no layouts.
  pub buffer_ids: Vec<u64>,
  /// The first entry's index buffer; present = it draws indexed, and the
  /// range fields below count indices.
  pub index_buffer_id: Option<u64>,
  /// "uint16" or "uint32", present with `index_buffer_id`.
  pub index_format: Option<&'static str>,
  pub topology: Option<&'static str>,
  /// The vertex count of the target's draw range (3 for a fused shader
  /// texture: the covering triangle); None on a draw target, like the two
  /// range fields below.
  pub draw_count: Option<i32>,
  /// First vertex of the draw range (0 = the buffer's start).
  pub first_vertex: Option<i32>,
  /// Instances the range is drawn as (1 = the plain non-instanced draw, 0 =
  /// draws nothing).
  pub instance_count: Option<i32>,
  pub depth: bool,
  /// Effective multisample count (1 = single-sample).
  pub samples: u32,
  /// Whether the draw writes depth; None on a draw target.
  pub depth_write: Option<bool>,
  /// "none", "add", "multiply" or "alpha"; None on a draw target.
  pub blend: Option<&'static str>,
  /// "none", "back", or "front"; None on a draw target.
  pub cull: Option<&'static str>,
  /// The first entry's declared buffer layouts (see
  /// `GpuBufferLayoutInfo`); empty for attributeless pipelines and draw
  /// targets (whose layouts live per entry's pipeline).
  pub buffers: Vec<GpuBufferLayoutInfo>,
  /// sampler2D uniform name -> source texture id; for a draw target (kind
  /// "draws"), its shared (target-level) bindings - per-entry bindings live
  /// in `draws`.
  pub textures: Vec<TextureBinding>,
  /// The float uniforms applied on the most recent render; for a draw target
  /// (kind "draws"), its shared (target-level) params - per-entry params live
  /// in `draws`.
  pub params: Vec<(String, ParamValue)>,
  /// A draw target's ordered entry list (kind "draws"); empty for the fixed
  /// kinds, whose one pass lives in the flat fields above.
  pub draws: Vec<GpuDrawInfo>,
  /// The one pass's draw list, on a fixed kind whose entry draws one (see
  /// `GpuDrawInfo::list`).
  pub list: Option<DrawListFacts>,
  /// Manual render mode: rendered only by an explicit render, never by the
  /// dirty flush (see `TargetSpec::manual`).
  pub manual: bool,
  /// Color load op (see `TargetSpec::load`): true = loadOp "load", the draw
  /// lands over the previous contents instead of a clear.
  pub load: bool,
  /// Cumulative passes rendered into this target.
  pub passes: u64,
  /// Cumulative raster-thread wall time those passes took, in microseconds
  /// (occupancy, not GPU-side duration; see raster::RasterStats).
  pub pass_issue_micros: u64,
  /// Cumulative GPU-side execution time of those passes, in microseconds
  /// (timer queries; 0 when the context has none).
  pub pass_exec_micros: u64,
  /// Cumulative vertices (indices on an indexed draw) those passes
  /// submitted, from the draw ranges at issue: a big instance count beside
  /// a small index count as one number, before any timer is read.
  pub vertices: u64,
  /// Cumulative renders of this target (or sub-target) in full: its whole
  /// rectangle wiped and redrawn, in a full pass or as a whole tile of a
  /// partial one.
  pub full_renders: u64,
  /// Cumulative renders from damage rectangles: only the pixels inside
  /// the rectangles its dirt held were wiped and redrawn, the rest kept.
  pub damage_renders: u64,
  /// The pixels those damage renders covered, summed: the area of every
  /// rectangle rendered.
  pub damaged_pixels: u64,
  /// Some = a sub-target: it renders into a rectangle of another draw
  /// target's storage and has no texture entry of its own (its passes are
  /// counted on the parent).
  pub region: Option<GpuRegionInfo>,
}
