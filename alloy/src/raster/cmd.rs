//! The raster command protocol: everything the UI thread can ask the raster
//! thread to do, over the one ordered channel (see the module doc). This is
//! the enum every new GPU feature extends first; the calling conventions
//! (fire-and-forget vs blocking RPC) are documented on the module.

use crate::gpu::jobs::{GpuJobMode, JobSender};
use crate::renderer::{DisplayList, PaintShader, Texture};
use std::sync::mpsc;

use crate::gpu::{
  AttributeTable, BufferIds, DepthStorage, DrawPlacement, DrawRange, DrawSpec, GpuLimits, GpuResources, NodeShader,
  ParamValue, PipelineDesc, PipelineSpec, ShaderStage, TargetDirt, TargetSpec, TextureBinding, UniformTable,
  WindowShader,
};

/// The adopted handles a draw target create or resize replies with: the
/// color output, and the depth texture when the target has one
/// (`DepthStorage::Texture`). The UI side registers each under its own id.
pub struct TargetHandles {
  pub color: Texture,
  pub depth: Option<Texture>,
}
use crate::gpu::{SamplerState, TextureBox, TextureFormat, TextureRect, TextureShape};

// Outset applied when converting logical damage to physical pixels: absorbs
// the logical->physical scale rounding at the patch edges.
const DAMAGE_PAD_PX: i32 = 1;

/// The test switch behind `Context::set_patch_headless_window`: how a
/// headless frame reaches the window target. `Off` (the default) redraws
/// the whole window every frame. `Rig` redraws only the frame's damage
/// over the target's last frame, through the rig, as a single-sample
/// window patches its back buffer. `Layer` does the same through the patch
/// layer, as a multisampled window does (`WindowRoute::PatchLayer`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeadlessPatch {
  #[default]
  Off,
  Rig,
  Layer,
}

/// An integer damage rectangle in physical pixels, top-left origin,
/// non-empty by construction (width/height >= 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageRect {
  pub x: i32,
  pub y: i32,
  pub width: i32,
  pub height: i32,
}

impl DamageRect {
  pub fn union(self, other: DamageRect) -> DamageRect {
    let x0 = self.x.min(other.x);
    let y0 = self.y.min(other.y);
    let x1 = (self.x + self.width).max(other.x + other.width);
    let y1 = (self.y + self.height).max(other.y + other.height);
    DamageRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
  }

  /// Cut to a `width` x `height` surface; None when nothing remains.
  pub fn clamped(self, width: i32, height: i32) -> Option<DamageRect> {
    let x0 = self.x.max(0);
    let y0 = self.y.max(0);
    let x1 = (self.x + self.width).min(width);
    let y1 = (self.y + self.height).min(height);
    if x1 <= x0 || y1 <= y0 {
      return None;
    }
    Some(DamageRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
  }

  /// The part of the rect inside `other`; None when they do not overlap.
  pub fn clamped_to(self, other: DamageRect) -> Option<DamageRect> {
    let x0 = self.x.max(other.x);
    let y0 = self.y.max(other.y);
    let x1 = (self.x + self.width).min(other.x + other.width);
    let y1 = (self.y + self.height).min(other.y + other.height);
    if x1 <= x0 || y1 <= y0 {
      return None;
    }
    Some(DamageRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
  }

  /// True when the rect covers the whole `width` x `height` surface.
  pub fn covers(self, width: i32, height: i32) -> bool {
    self.x <= 0 && self.y <= 0 && self.x + self.width >= width && self.y + self.height >= height
  }

  /// A logical rect in physical pixels: scaled by `scale`, rounded out
  /// and padded by `DAMAGE_PAD_PX`.
  fn from_logical(r: crate::renderer::Rect, scale: f32) -> DamageRect {
    let x = (r.origin.x * scale).floor() as i32 - DAMAGE_PAD_PX;
    let y = (r.origin.y * scale).floor() as i32 - DAMAGE_PAD_PX;
    let x1 = ((r.origin.x + r.size.width) * scale).ceil() as i32 + DAMAGE_PAD_PX;
    let y1 = ((r.origin.y + r.size.height) * scale).ceil() as i32 + DAMAGE_PAD_PX;
    DamageRect { x, y, width: x1 - x, height: y1 - y }
  }

  /// The window pixels each backdrop pane of a frame reads, in physical
  /// pixels: the pane's box grown by its blur reach, scaled and rounded
  /// out as `PresentDamage::from_frame` does; None for a pane the paint
  /// walk could not map (see `rendertree::BackdropRegion`). The raster
  /// widens a frame's final patch by them (`repaint::expand_for_backdrops`).
  /// Empty, with no allocation, for a tree without panes.
  pub fn backdrop_reads(regions: &[crate::rendertree::BackdropRegion], scale: f32) -> Vec<Option<DamageRect>> {
    regions
      .iter()
      .map(|region| region.map(|(rect, reach)| DamageRect::from_logical(rect.inflate(reach, reach), scale)))
      .collect()
  }
}

/// Screen damage carried with a frame: what its content changed relative to
/// the previous submitted frame, in physical pixels (converted from the
/// rendertree's logical FrameDamage at submit, see okf/plans/
/// partial-repaint.md). `Full` claims nothing and always redraws the whole
/// window; `None` still presents - the union with older frames' damage may
/// have to repair an aged back buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PresentDamage {
  None,
  Rect(DamageRect),
  Full,
}

impl PresentDamage {
  pub fn union(self, other: PresentDamage) -> PresentDamage {
    match (self, other) {
      (PresentDamage::Full, _) | (_, PresentDamage::Full) => PresentDamage::Full,
      (PresentDamage::None, d) | (d, PresentDamage::None) => d,
      (PresentDamage::Rect(a), PresentDamage::Rect(b)) => PresentDamage::Rect(a.union(b)),
    }
  }

  /// Physical-pixel form of the paint walk's logical damage, padded and
  /// rounded out.
  pub fn from_frame(damage: crate::rendertree::FrameDamage, scale: f32) -> PresentDamage {
    match damage {
      crate::rendertree::FrameDamage::None => PresentDamage::None,
      crate::rendertree::FrameDamage::Full => PresentDamage::Full,
      crate::rendertree::FrameDamage::Rect(r) => PresentDamage::Rect(DamageRect::from_logical(r, scale)),
    }
  }
}

/// One write into a draw list's own buffer (`RasterCmd::WriteDrawList`):
/// owned bytes at an offset (a patch), or the front of a leased staging
/// block (a rebuild's gather) that moves across the channel and returns to
/// the UI-side pool through `recycle`, as `RasterCmd::WriteBufferLease`
/// does.
pub(crate) enum ListWrite {
  Bytes { id: u64, data: Vec<u8>, byte_offset: usize },
  Lease { id: u64, block: Vec<u8>, len: usize, recycle: mpsc::Sender<(u64, Vec<u8>)> },
}

pub(crate) enum RasterCmd {
  /// Draw a frame: presented (interactive) or left in the offscreen surface
  /// for a readback (headless). In interactive mode, when several frames
  /// are queued only the newest is drawn (load shedding; a shed frame's
  /// `damage` is unioned into the one that draws); headless every frame
  /// draws, in order (see `FrameSink`). `tree_clean` marks a
  /// present-only resubmit of the previous frame's unchanged display list
  /// (see `Context::submit_clean`). `present_at` is when the frame is
  /// expected to reach the screen: the deadline video frames are latched
  /// against (see yuv.rs). `frame` is the number of the UI frame that built
  /// the list (the present index the frame loop stamped it with), what the
  /// frame's completion is published under (see `RasterStats::retired_frames`).
  /// `backdrops` are the frame's backdrop panes' read rects (see
  /// `DamageRect::backdrop_reads`): the drawing frame's widen its final
  /// patch, a shed frame's are superseded by them (its tree is older).
  Frame {
    dl: DisplayList,
    tree_clean: bool,
    damage: PresentDamage,
    backdrops: Vec<Option<DamageRect>>,
    present_at: std::time::Instant,
    frame: u64,
  },
  /// The YUV textures something samples from here on (see
  /// `Context::sync_shown_video`): an unshown one parks its frames instead
  /// of uploading them, and one that becomes shown uploads its parked frame
  /// at once, so every pixel observer after this command sees it current.
  ShowVideo {
    shown: std::collections::HashSet<u64>,
  },
  /// Register the UI-side frame-request latch for missed-present (jank)
  /// accounting: the raster thread samples it (never consumes) at present
  /// time to tell a demanded gap from an idle one. Forwarded by the platform
  /// loop from AlloyCommand::SetFrameRequestLatch, once at startup.
  SetDemandLatch {
    latch: std::sync::Arc<std::sync::atomic::AtomicBool>,
  },
  /// Re-run make-current so the context binds the window's current EGL
  /// surface. Android destroys the surface on background and SDL creates a
  /// fresh one on resume, but this thread's binding still points at the dead
  /// one, so every swap would fail with EGL_BAD_SURFACE. Sent on
  /// return-to-visible, ahead of the resume repaint's Frame on this ordered
  /// channel.
  RebindWindowSurface,
  /// The nudge behind a GPU gate close (gpu_gate.rs): wakes an idle raster
  /// thread so it reaches the checkpoint; executes as nothing.
  GpuPause,
  /// Create (or replace, same id) a sampleable pixel texture (RGBA8 or R8)
  /// and adopt it into the renderer. Replies with the adopted handle for UI-side
  /// registration.
  CreateTexture {
    id: u64,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    sampler: SamplerState,
    format: TextureFormat,
    /// Debug label; None on a replace-at-id (an id-stable resize) keeps the
    /// existing entry's label.
    label: Option<String>,
    reply: mpsc::Sender<Result<Texture, String>>,
  },
  /// Create a cube map at `id` from six `size` x `size` faces in GL order
  /// (+X, -X, +Y, -Y, +Z, -Z), or from an explicit mip chain (the full
  /// chain level-major, `check_cube_faces`). Never adopted by the renderer (a cube name
  /// has no 2D adoption), so the reply is bare: the UI side registers the
  /// entry without a handle.
  CreateCubeTexture {
    id: u64,
    size: u32,
    faces: Vec<Vec<u8>>,
    sampler: SamplerState,
    format: TextureFormat,
    label: Option<String>,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Create a volume at `id` (`shape` D3 or D2Array): `depth` slices or
  /// layers of `width` x `height`, `pixels` the whole volume slice-major.
  /// Never adopted by the renderer like a cube map, so the reply is bare.
  CreateVolumeTexture {
    id: u64,
    shape: TextureShape,
    width: u32,
    height: u32,
    depth: u32,
    pixels: Vec<u8>,
    sampler: SamplerState,
    format: TextureFormat,
    label: Option<String>,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Re-upload pixels into an existing texture; `pixels` is exactly one
  /// frame, or one whole volume (the UI side slices multi-frame buffers
  /// before sending).
  UpdateTexture {
    id: u64,
    pixels: Vec<u8>,
  },
  /// Upload rects into an existing texture (validated UI-side), the mip
  /// chain regenerated once after the lot.
  UpdateTextureRects {
    id: u64,
    rects: Vec<TextureRect>,
  },
  /// Upload a box into an existing volume (validated UI-side), the mip
  /// chain regenerated after it.
  UpdateTextureBox {
    id: u64,
    box_: TextureBox,
  },
  /// Give a YUV output `id` its latch (see yuv.rs) and its two plane sets,
  /// each plane as (uniform name, texture id, byte offset in a packed frame
  /// of `frame_size` bytes). From here the raster thread takes the due frame
  /// at each `Frame`, uploads it into the back set and rebinds `id` to it.
  AttachYuvLatch {
    id: u64,
    latch: std::sync::Arc<crate::yuv::YuvLatchShared>,
    sets: [Vec<(&'static str, u64, usize)>; 2],
    frame_size: usize,
  },
  /// Give the stream texture `id` of a camera its tap (see camera/tap.rs):
  /// from here the raster thread reads the slot at each `Frame` and uploads
  /// the frame when its seq advanced past `uploaded_seq` (one below the
  /// frame the create was sized from, so that frame is the first upload)
  /// and its size matches the texture.
  AttachCameraTap {
    id: u64,
    tap: crate::camera::FrameTap,
    uploaded_seq: u64,
  },
  /// Attach a window tap `id` (see raster/window_tap.rs): from here every
  /// drawn frame's `rect` (None = the whole window) is read back, scaled
  /// to `size` resolved against the source, into `tap`. The reply carries
  /// the resolved size, which the consumer configures its encoder from.
  AttachWindowTap {
    id: u64,
    tap: crate::camera::FrameTap,
    rect: Option<crate::gl::TapRect>,
    size: super::window_tap::TapSize,
    reply: mpsc::Sender<Result<(u32, u32), String>>,
  },
  /// Move window tap `id`'s cut-out; the next frame reads the new rect.
  SetWindowTapRect {
    id: u64,
    rect: Option<crate::gl::TapRect>,
  },
  /// Detach window tap `id`: its pending frame completes, its GL objects
  /// are freed and the tap closes (every waiter on it ends).
  DetachWindowTap {
    id: u64,
  },
  /// Compile a fragment body with `header`, link it with the runtime vertex
  /// stage, wrap it in a default pipeline and build the fixed target over
  /// it: `CompileFragmentProgram` + `CreateRenderPipeline` +
  /// `CreateShaderTarget` in one command, the program and pipeline owned by
  /// the target. The first render happens at the next dirty flush. Compile
  /// and validation errors must reach JS, hence the reply, which also
  /// carries the program's reflected uniform table for the UI-side
  /// validation mirror (the program is anonymous, so only this reply can
  /// deliver it).
  CreateShaderTexture {
    id: u64,
    width: u32,
    height: u32,
    fragment_src: String,
    header: bool,
    params: Vec<(String, ParamValue)>,
    textures: Vec<TextureBinding>,
    sampler: SamplerState,
    label: Option<String>,
    reply: mpsc::Sender<Result<(Texture, UniformTable), String>>,
  },
  /// The async twin of `CreateShaderTexture` (raster/jobs.rs): the compile
  /// and link issued at the command, the bound textures' shapes read there,
  /// the target half built and registered at the job's finish, completed
  /// through `done`.
  CreateShaderTextureAsync {
    id: u64,
    width: u32,
    height: u32,
    fragment_src: String,
    header: bool,
    params: Vec<(String, ParamValue)>,
    textures: Vec<TextureBinding>,
    sampler: SamplerState,
    label: Option<String>,
    done: JobSender,
  },
  /// Compile a vertex+fragment pipeline into a new target texture and adopt
  /// it; first render at the next dirty flush. Like CreateShaderTexture, the
  /// reply carries the anonymous program's uniform table for the UI mirror.
  CreatePipelineTexture {
    id: u64,
    spec: PipelineSpec,
    reply: mpsc::Sender<Result<(Texture, UniformTable), String>>,
  },
  /// The async twin of `CreatePipelineTexture`: as
  /// `CreateShaderTextureAsync`, with the buffers resolved at the command.
  CreatePipelineTextureAsync {
    id: u64,
    spec: PipelineSpec,
    done: JobSender,
  },
  /// Compile a single raw stage into the stage registry: a complete GLSL ES
  /// source, or one that explicitly asked for the standard header. Compile
  /// errors must reach JS, hence the reply.
  CompileStage {
    id: u64,
    stage: ShaderStage,
    source: String,
    header: bool,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Link two compiled stages into a program in the program registry. The
  /// stages remain usable for further links. Link errors reach JS via the
  /// reply; success carries the reflected uniform table for the UI-side
  /// validation mirror.
  LinkProgram {
    id: u64,
    vertex: u64,
    fragment: u64,
    label: Option<String>,
    reply: mpsc::Sender<Result<(UniformTable, AttributeTable), String>>,
  },
  /// Compile a fragment body under the fragment contract, link it with the
  /// runtime's covering-triangle vertex stage and register the program
  /// (program id space, attributeless). Compile and link errors reach JS via
  /// the reply; success carries the uniform table for the UI-side mirror
  /// (the attribute table is empty by construction).
  CompileFragmentProgram {
    id: u64,
    source: String,
    header: bool,
    label: Option<String>,
    reply: mpsc::Sender<Result<UniformTable, String>>,
  },
  /// The async twins of `CompileStage`, `LinkProgram` and
  /// `CompileFragmentProgram` (raster/jobs.rs): the same work under a
  /// reserved id, completed through `done` instead of a blocking reply. A
  /// job is parked where the driver compiles in parallel and finished at
  /// the command elsewhere; its result is registered when it finishes.
  CompileStageAsync {
    id: u64,
    stage: ShaderStage,
    source: String,
    header: bool,
    done: JobSender,
  },
  LinkProgramAsync {
    id: u64,
    vertex: u64,
    fragment: u64,
    label: Option<String>,
    done: JobSender,
  },
  CompileFragmentProgramAsync {
    id: u64,
    source: String,
    header: bool,
    label: Option<String>,
    done: JobSender,
  },
  /// The test seam behind `Context::test_gpu_job_mode` (see `GpuJobMode`).
  SetGpuJobMode {
    mode: GpuJobMode,
  },
  /// Delete a compiled stage. Programs linked from it are unaffected (a
  /// linked program keeps its own compiled copies). An id whose async
  /// compile is still parked marks the job, which frees its stage.
  DestroyStage {
    id: u64,
  },
  /// Pair a registered program with draw state in the pipeline registry.
  /// Attribute coverage errors reach JS via the reply.
  CreateRenderPipeline {
    id: u64,
    program: u64,
    desc: PipelineDesc,
    label: Option<String>,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Drop a pipeline from the registry. Targets created from it keep it alive
  /// (and keep rendering); GL resources are freed when the last user goes.
  DestroyRenderPipeline {
    id: u64,
  },
  /// Create a fixed single-entry target over a registered pipeline
  /// (`entry.pipeline`) and adopt it (first render at the next dirty flush).
  /// Many targets may share one pipeline.
  CreateShaderTarget {
    id: u64,
    spec: TargetSpec,
    entry: DrawSpec,
    reply: mpsc::Sender<Result<Texture, String>>,
  },
  /// Create a draw target - a mesh target with an empty, mutable ordered
  /// draw list and optional target-owned depth storage - and adopt it.
  /// Entries arrive via AddDraw; a render is clear + entries in list order.
  /// `depth_id` is the UI-allocated id for the depth texture, present
  /// exactly when `depth` is `Texture`.
  CreateDrawTarget {
    id: u64,
    depth_id: Option<u64>,
    spec: TargetSpec,
    depth: DepthStorage,
    format: TextureFormat,
    reply: mpsc::Sender<Result<TargetHandles, String>>,
  },
  /// Create a cube draw target at `id`: a `size` x `size` cube map as the
  /// color of a manual draw target rendered face by face (RenderTarget
  /// with a face), over one shared depth renderbuffer. Never adopted by the
  /// renderer (cube maps are sampler-only), so the reply is bare and the
  /// raster side deletes the name on destroy, as for uploaded cube maps.
  CreateCubeDrawTarget {
    id: u64,
    size: u32,
    spec: TargetSpec,
    depth: DepthStorage,
    /// rgba8 or rgba8-srgb (validated UI-side).
    format: TextureFormat,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Create a sub-target: a draw target rendering into the `spec`-sized
  /// rectangle at `(x, y)` (top-left origin) of draw target `parent`'s
  /// storage, registered under `id` in the shader map only (it has no
  /// texture of its own). Validated UI-side (parent kind and mode, tile
  /// options); the reply carries a raster-side failure.
  CreateSubTarget {
    id: u64,
    parent: u64,
    x: i32,
    y: i32,
    spec: TargetSpec,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Move and resize sub-target `id`'s rectangle (top-left origin,
  /// validated UI-side). Marks the parent dirty: its next render is a full
  /// one, which is what clears the rectangle the tile left.
  SetTargetRect {
    id: u64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
  },
  /// Add entry `draw` (a UI-allocated, target-scoped id) to a draw target's
  /// list: appended, or inserted immediately before entry `before` when
  /// given. Validated UI-side against the mirrors, so this is
  /// fire-and-forget like every other write; a raster-side failure warns and
  /// the entry is skipped. Marks the target dirty (manual targets fold only).
  AddDraw {
    target: u64,
    draw: u64,
    entry: DrawSpec,
    before: Option<u64>,
  },
  /// Remove entry `draw` from a draw target's list, releasing its VAO and
  /// its uses of the pipeline and buffer. Fire-and-forget; marks dirty.
  RemoveDraw {
    target: u64,
    draw: u64,
  },
  /// Fold new params into one draw entry's record and mark the target dirty;
  /// values apply at the next render (flush, or explicit for manual).
  UpdateDrawParams {
    target: u64,
    draw: u64,
    params: Vec<(String, ParamValue)>,
  },
  /// A spatial flush's placements on one draw target: each listed entry's
  /// fresh `uModel`/`uNormal`/`uLodFade` (see `DrawPlacement`), folded into
  /// the entries' records in list order, the target marked dirty. One
  /// command per target per flush however many entries moved: the batched
  /// form of `UpdateDrawParams` for the spatial core's fixed vocabulary,
  /// which is what keeps a whole-scene move from costing a message, a
  /// string and two vectors per entry. Validated UI-side like every entry
  /// write (see `spatial::SinkWriter::write_params`). Fire-and-forget.
  PlaceDraws {
    target: u64,
    placements: Vec<DrawPlacement>,
  },
  /// Add `delta` to the translation column (components 12..15) of the
  /// mat4 param `name` on each listed entry of a draw target: the spatial
  /// core's render-origin shift, one command for every entry it wrote
  /// under the old origin (see `spatial::SinkWriter::shift_params`).
  /// Fire-and-forget; marks dirty.
  ShiftDrawParams {
    target: u64,
    draws: Vec<u64>,
    name: String,
    delta: [f32; 3],
  },
  /// Fold new params into a draw target's shared (target-level) record and
  /// mark the target dirty. Shared params apply per entry before the entry's
  /// own params, so an entry naming the same uniform overrides them.
  UpdateTargetParams {
    target: u64,
    params: Vec<(String, ParamValue)>,
  },
  /// Fold sampler rebinds into a draw target's shared (target-level) record
  /// and mark the target dirty. Each entry gets the shared names its program
  /// declares and its own bindings do not override; unnamed shared bindings
  /// keep their current source.
  UpdateTargetTextures {
    target: u64,
    textures: Vec<TextureBinding>,
  },
  /// Rebind one draw entry's sampler2D inputs by uniform name and mark the
  /// target dirty. Unnamed bindings keep their current source.
  UpdateDrawTextures {
    target: u64,
    draw: u64,
    textures: Vec<TextureBinding>,
  },
  /// Set one draw entry's range (resolved and validated UI-side) and mark
  /// the target dirty.
  SetDrawRange {
    target: u64,
    draw: u64,
    range: DrawRange,
  },
  /// Swap an entry's buffers for `ids` (validated and bounds-checked
  /// UI-side; `draw` None = the single-draw kinds' entry 0): the VAO is
  /// rebuilt against the new buffers and the replaced ones released. Marks
  /// the target dirty.
  SetDrawBuffers {
    target: u64,
    draw: Option<u64>,
    ids: BufferIds,
  },
  /// Where a host entry's stand-ins draw: `breaks` are (position in the
  /// host's drawn order, stand-in id), sorted (`gpu::stand_in_breaks`).
  /// Sent by the UI side whenever they change (a stand-in added or
  /// removed, the host's list rebuilt, its range changed). Marks dirty.
  SetStandIns {
    target: u64,
    host: u64,
    breaks: Vec<(u32, u64)>,
    /// What the change leaves on the target: the boxes of the records a
    /// stand-in came to or left (a list's own rebuild carries the rest).
    dirt: TargetDirt,
  },
  /// Re-render `target` inside `dirt` at the next flush: a stand-in's own
  /// write (its params, range, buffers, a texture it samples), whose dirt
  /// is its host record's box in the list that draws it (none when the
  /// list culls the record; full on a host drawn without a list).
  DamageTarget {
    target: u64,
    dirt: TargetDirt,
  },
  /// Reorder a draw target's list to `order`: a full permutation of the
  /// current entry ids that are not stand-ins (validated UI-side), list
  /// order being draw order.
  /// The sorting verb - opaque front-to-back, transparent back-to-front.
  SetDrawOrder {
    target: u64,
    order: Vec<u64>,
  },
  /// Drop a program from the registry. Pipelines created from it keep it
  /// alive (and keep rendering); the GL program is deleted when the last user
  /// goes. An id whose async link is still parked marks the job.
  DestroyProgram {
    id: u64,
  },
  /// Link a paint shader (`Context::create_paint_shader`): the fragment
  /// source behind the renderer's own vertex stage, kept with its label so
  /// a context recovery links it again. Link errors reach JS via the reply;
  /// success carries the renderer's handle, for the UI-side registry the
  /// element draws from, and the reflected uniform table for the
  /// validation mirror.
  CreatePaintShader {
    id: u64,
    source: String,
    label: Option<String>,
    reply: mpsc::Sender<Result<(PaintShader, UniformTable), String>>,
  },
  /// The async twin of `CreatePaintShader` (raster/jobs.rs): the
  /// renderer's compiles and link issued at the command, the record
  /// registered at the job's finish, completed through `done`.
  CreatePaintShaderAsync {
    id: u64,
    source: String,
    label: Option<String>,
    done: JobSender,
  },
  /// Drop a paint shader's record. The GL program goes when the last handle
  /// drops: a retained recording that drew it keeps it until then. An id
  /// whose async link is still parked marks the job.
  DestroyPaintShader {
    id: u64,
  },
  /// Declare (Some) or clear (None) the window shader. Fire-and-forget on
  /// this ordered channel, so it applies exactly between two frames. The
  /// declared program is held by Rc while active; the layer texture is
  /// allocated lazily by the first shaded frame and freed on clear.
  SetWindowShader {
    shader: Option<WindowShader>,
  },
  /// Install (Some) or clear (None) the overlay: a small diagnostics
  /// quad composited over every subsequent frame, after the window shader
  /// pass. The declaration's display list is rasterized into a small
  /// retained layer (a renderer draw always clears its target, so
  /// it can never draw straight onto the finished frame) and blended over
  /// FBO 0 each frame. Retained here because it changes on its own cadence
  /// (once per second), decoupled from frames; fire-and-forget on this
  /// ordered channel, so an update shows from exactly the next frame.
  SetOverlay {
    overlay: Option<crate::context::Overlay>,
  },
  /// Fold new params into an existing shader/pipeline target's record and
  /// mark it dirty; it re-renders at the next flush.
  UpdateShaderParams {
    id: u64,
    params: Vec<(String, ParamValue)>,
  },
  /// Rebind an existing shader/pipeline target's sampler2D inputs by uniform
  /// name and mark it dirty. Unnamed bindings keep their current source.
  UpdateShaderTextures {
    id: u64,
    textures: Vec<TextureBinding>,
  },
  /// Recreate a shader/pipeline target at a new size (same compiled program,
  /// params, and bindings) and adopt the new target; it re-renders at the
  /// next flush. Replies with the adopted handle(s) so the UI side
  /// re-registers them under the same ids (the depth texture, when the
  /// target has one, gets a fresh name too).
  /// `samples` Some = new multisample storage at that count as well
  /// (`set_target_samples`; a mesh target only), None keeps the current.
  ResizeShaderTexture {
    id: u64,
    width: u32,
    height: u32,
    samples: Option<u32>,
    reply: mpsc::Sender<Result<TargetHandles, String>>,
  },
  /// Change a texture's declared sampling in place (validated UI-side, see
  /// `Context::set_texture_sampling`): the state passes resolve at bind, the
  /// base level on the object, and a target's declared output sampling when
  /// the id is one. Fire-and-forget; marks the id's dependents dirty.
  SetTextureSampling {
    id: u64,
    sampler: SamplerState,
  },
  /// Set a pipeline target's draw range (resolved and validated UI-side, see
  /// `Context::set_draw`) and mark it dirty.
  SetDraw {
    id: u64,
    range: DrawRange,
  },
  /// Render a manual target once, now (see `TargetSpec::manual`): flush
  /// pending pure-target writes first so the pass samples fresh inputs, run
  /// the pass, and mark the target's output changed so targets sampling it
  /// re-render at the next flush. Fire-and-forget on this ordered channel, so
  /// renders land in call order and a readback issued after one observes it.
  /// `face` names the face of a cube draw target (validated UI-side: Some
  /// exactly for cube targets), `level` the mip level of that face to
  /// render into (UI-side: within a mipmapped cube target's chain; None
  /// is level 0 plus the chain regeneration).
  RenderTarget {
    id: u64,
    face: Option<u32>,
    level: Option<u32>,
  },
  /// Overwrite manual target `dst` with the current pixels of texture `src`
  /// (same size, validated UI-side): the GPU-side seed/history write, the
  /// copyTexture analog of uploadTexture. Flushes first (it observes src),
  /// draws src over dst via the shared copy program (a sampling draw, never
  /// a blit), and marks dst's output changed. Fire-and-forget, so copies
  /// land in call order like renders.
  CopyTexture {
    src: u64,
    dst: u64,
  },
  /// Drop raster-side bookkeeping for a texture id (and destroy its shader
  /// program/FBO when the id is a shader target). The GL name itself is owned
  /// by the adopted renderer Texture and dies with the UI side's last handle.
  DestroyTexture {
    id: u64,
  },
  /// Register an already-adopted renderer texture (a snapshot boundary's
  /// retained rasterization) under a registry id so shader passes can
  /// sample it by id, and mark the id's content changed so targets sampling
  /// it re-render at the next flush. Sent after every rasterization of a
  /// boundary whose texture has been vended (`snapshotTexture`): the name
  /// stays renderer-owned, so the raster side only mirrors it. Ordered
  /// behind the rasterization that produced it and ahead of the frame.
  AdoptTexture {
    id: u64,
    texture: Texture,
    width: u32,
    height: u32,
  },
  /// Create an interleaved vertex buffer from raw bytes.
  CreateBuffer {
    id: u64,
    data: Vec<u8>,
    label: Option<String>,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Overwrite part of a vertex buffer and mark pipelines drawing from it
  /// dirty (in full).
  WriteBuffer {
    id: u64,
    data: Vec<u8>,
    byte_offset: usize,
  },
  /// Overwrite the front of a vertex buffer from a leased staging block: the
  /// block MOVES across the channel (no copy, like UpdateYuv) and returns to
  /// the UI-side pool via `recycle` once the GL write is issued. `len` is
  /// the published prefix; the block itself is always full buffer size.
  WriteBufferLease {
    id: u64,
    block: Vec<u8>,
    len: usize,
    recycle: mpsc::Sender<(u64, Vec<u8>)>,
  },
  /// A draw list's rebuild point for entry (`target`, `draw`; draw 0 is a
  /// fixed-kind target's single entry): the `writes` into the list's own
  /// buffers, the new draw range when the list was rebuilt, and the dirt
  /// they leave on `target` - full, or rectangles in the target's own
  /// pixels (a sub-target's own space). The writes and the range land
  /// without dirtying anything; then `target` alone takes `dirt` (a manual
  /// target only folds, as every entry write). Sound because a list's own
  /// buffers are read by its own entry alone, so no other target's pixels
  /// depend on them. A lease block returns to its pool even when its write
  /// fails. One command per list per point; a per-entry range for a damage
  /// group would be one more field here, the writes unchanged.
  WriteDrawList {
    target: u64,
    draw: u64,
    writes: Vec<ListWrite>,
    range: Option<DrawRange>,
    dirt: TargetDirt,
  },
  /// The debug switch behind `Context::set_force_full_renders`: while on,
  /// every owner (target or sub-target) that has dirt renders in full,
  /// whatever rectangles that dirt holds; a clean tile in a partial pass
  /// stays clean.
  SetForceFullRenders {
    on: bool,
  },
  /// The test switch behind `Context::set_patch_headless_window`: while not
  /// `Off`, a headless frame redraws only its damage over the window
  /// target's last frame, as a windowed frame does over a back buffer of
  /// age 1, along the route the switch names.
  SetPatchHeadlessWindow {
    patch: HeadlessPatch,
  },
  /// Forget a draw entry's submission-budget measurement (gl::slicing):
  /// sent by the order registry when an index-stream entry's first real
  /// order lands over the sentinel seed, so a probe that measured a draw of
  /// culled instances does not plan the first real one.
  ResetDrawGauge {
    target: u64,
    draw: u64,
  },
  /// Read back part of a vertex buffer.
  ReadBuffer {
    id: u64,
    byte_offset: usize,
    len: usize,
    reply: mpsc::Sender<Result<Vec<u8>, String>>,
  },
  /// Free a vertex buffer.
  DestroyBuffer {
    id: u64,
  },
  /// Rasterize a display list into a new adopted texture (snapshot repaint
  /// boundaries). Storage is exactly `width` x `height`. The handle goes
  /// back to the UI thread, which draws it. `aa: false` skips the
  /// multisampled rig (a snapshot boundary with `antialias={false}`).
  RasterizeDl {
    dl: DisplayList,
    width: u32,
    height: u32,
    aa: bool,
    reply: mpsc::Sender<Result<Texture, String>>,
  },
  /// Re-rasterize into an existing adopted texture, reusing its storage
  /// (snapshot boundary at unchanged dimensions). The texture's backing must
  /// be exactly `width` x `height`; the UI thread only reuses at an exact
  /// match.
  RasterizeDlInto {
    dl: DisplayList,
    texture: Texture,
    width: u32,
    height: u32,
    aa: bool,
    reply: mpsc::Sender<Result<(), String>>,
  },
  /// Rasterize a shaded snapshot boundary and run its node shader pass in
  /// one trip: the display list renders into the source texture, then
  /// `shader.program` draws one fullscreen pass over it into the output,
  /// which the boundary composites in place of the raw snapshot. With
  /// `shader.previous`, `history` binds as `uPrevious` (created transparent
  /// when None). Some(texture) reuses storage (the UI side guarantees an
  /// exact dimension match); None allocates and adopts. Replies with every
  /// handle for the boundary's paint cache - the UI side owns the
  /// source/history role rotation across calls.
  RasterizeDlShaded {
    dl: DisplayList,
    width: u32,
    height: u32,
    aa: bool,
    shader: NodeShader,
    source: Option<Texture>,
    output: Option<Texture>,
    history: Option<Texture>,
    reply: mpsc::Sender<Result<(Texture, Texture, Option<Texture>), String>>,
  },
  /// Re-run a node shader pass in place over an existing source/output pair
  /// (plus the history binding while `previous` is declared): the
  /// declaration changed while the boundary's content stayed valid.
  /// Fire-and-forget on this ordered channel, so the refreshed pixels land
  /// ahead of the frame that composites `output`.
  RerunNodeShader {
    shader: NodeShader,
    source: Texture,
    output: Texture,
    history: Option<Texture>,
    width: u32,
    height: u32,
  },
  /// Rasterize + read back `width` x `height` pixels in one trip (node
  /// captures). The intermediate texture never crosses threads.
  RasterizeReadback {
    dl: DisplayList,
    width: u32,
    height: u32,
    reply: mpsc::Sender<Result<Vec<u8>, String>>,
  },
  /// The test seam behind `Context::test_draw_in_storage`: draw `dl` with
  /// a target of `target` pixels into fresh framebuffer storage of
  /// `storage` pixels, cleared to `base` first, and read the whole storage
  /// back.
  TestDrawInStorage {
    dl: DisplayList,
    target: (u32, u32),
    storage: (u32, u32),
    base: [f32; 4],
    aa: bool,
    reply: mpsc::Sender<Result<Vec<u8>, String>>,
  },
  /// Read back a texture's RGBA8 pixels by handle.
  ReadTexture {
    texture: Texture,
    width: u32,
    height: u32,
    reply: mpsc::Sender<Result<Vec<u8>, String>>,
  },
  /// The async twin of `ReadTexture` (raster/jobs.rs): the pixels as of
  /// this command, read into a pack buffer behind a fence and completed
  /// through `done` once the fence signals.
  ReadTextureAsync {
    texture: Texture,
    width: u32,
    height: u32,
    done: JobSender,
  },
  /// Read back the window's backbuffer (the surface as the last frame left
  /// it) with its size: a headless host's way to the frame it stepped.
  ReadWindow {
    reply: mpsc::Sender<Result<(u32, u32, Vec<u8>), String>>,
  },
  /// Inventory textures, buffers, and shader/pipeline targets.
  Resources {
    reply: mpsc::Sender<GpuResources>,
  },
  /// The device ceilings, queried once at thread startup (see `GpuLimits`).
  /// The Context caches the reply, so this crosses once per process.
  Limits {
    reply: mpsc::Sender<GpuLimits>,
  },
  /// The UI thread has taken the restored context's handles (see
  /// `FrameOutput::ContextRestored`): frames and handle-carrying commands
  /// run again from here on. Until it arrives after a recovery they are
  /// refused, since what they carry belongs to the dead context
  /// (okf/done/gpu-context-loss.md).
  Resync,
  /// Lose the context on purpose: through GL_CHROMIUM_lose_context (ANGLE's
  /// test hook) where the driver has it, so the next presented frame finds
  /// a guilty reset; simulated elsewhere, so the next drawn frame reports
  /// the loss without a reset. Either way the raster thread recovers. The
  /// reply says whether the loss was forced (true) or simulated (false).
  LoseContext {
    reply: mpsc::Sender<bool>,
  },
  /// Stop the thread: reached (commands execute in order) when everything
  /// queued before it has executed and nothing is drawing, it answers and
  /// parks for the rest of the process. See threads::stop_raster.
  Stop {
    reply: mpsc::Sender<()>,
  },
}

impl RasterCmd {
  /// Whether executing this command can change what a resolved frame samples
  /// (texture uploads, target renders, program changes, ...), invalidating
  /// the clean-tree fast path until the next real resolve. The exemptions:
  /// Frame itself, window shader redeclarations (the very writes the fast
  /// path exists for), the overlay (drawn post-pass into FBO 0, never
  /// sampled by the frame), and the stop, which touches nothing. A
  /// shader *program* change still invalidates through its cleared layer.
  pub(crate) fn invalidates_resolved_content(&self) -> bool {
    !matches!(
      self,
      RasterCmd::Frame { .. }
        | RasterCmd::SetWindowShader { .. }
        | RasterCmd::SetOverlay { .. }
        | RasterCmd::Stop { .. }
        | RasterCmd::Resync
        | RasterCmd::GpuPause
        | RasterCmd::LoseContext { .. }
        | RasterCmd::AttachWindowTap { .. }
        | RasterCmd::SetWindowTapRect { .. }
        | RasterCmd::DetachWindowTap { .. }
        | RasterCmd::SetGpuJobMode { .. }
    )
  }

  /// Whether this command observes pixels: its raster arm flushes the
  /// dirty set and then samples or reads textures (a frame, a target
  /// render, a copy, a rasterize, a node shader pass, a readback). The UI
  /// side brings the shown video set up to date ahead of each one (see
  /// `Context::sync_shown_video`).
  pub(crate) fn observes_pixels(&self) -> bool {
    matches!(
      self,
      RasterCmd::Frame { .. }
        | RasterCmd::RenderTarget { .. }
        | RasterCmd::CopyTexture { .. }
        | RasterCmd::RasterizeDl { .. }
        | RasterCmd::RasterizeDlInto { .. }
        | RasterCmd::RasterizeDlShaded { .. }
        | RasterCmd::RerunNodeShader { .. }
        | RasterCmd::RasterizeReadback { .. }
        | RasterCmd::TestDrawInStorage { .. }
        | RasterCmd::ReadTexture { .. }
        | RasterCmd::ReadTextureAsync { .. }
    )
  }

  /// Whether this command carries a renderer handle or a display list of
  /// the UI thread's making: what a recovered context must refuse until the
  /// UI thread has resynced to it (see `Resync`). Everything else works by
  /// registry id, which recovery keeps.
  pub(crate) fn carries_handles(&self) -> bool {
    matches!(
      self,
      RasterCmd::Frame { .. }
        | RasterCmd::SetOverlay { .. }
        | RasterCmd::AdoptTexture { .. }
        | RasterCmd::RasterizeDl { .. }
        | RasterCmd::RasterizeDlInto { .. }
        | RasterCmd::RasterizeDlShaded { .. }
        | RasterCmd::RerunNodeShader { .. }
        | RasterCmd::RasterizeReadback { .. }
        | RasterCmd::TestDrawInStorage { .. }
        | RasterCmd::ReadTexture { .. }
        | RasterCmd::ReadTextureAsync { .. }
    )
  }

  /// Answer a refused command's reply, where it has one, with `error`: the
  /// requester is blocked on it (an async job's completes with it). Every
  /// reply-carrying command is answered
  /// (a refusal by the awaiting-resync path or the stop's drain,
  /// gpu_gate.rs), so no requester hangs on a command that will not run.
  /// `Resources` answers an empty inventory and `LoseContext` "not forced"
  /// (both reply with plain values, not results); `Limits` and `Stop` are
  /// not refused here: the stop's drain answers the limits from the
  /// thread's cache and stops on Stop. Fire-and-forget commands have
  /// nothing to answer; a refused frame folds its damage into the next (the
  /// caller's job, since the damage is the frame's).
  pub(crate) fn refuse(self, error: &str) {
    let error = || error.to_string();
    match self {
      RasterCmd::CreateTexture { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::CreateCubeTexture { reply, .. }
      | RasterCmd::CreateVolumeTexture { reply, .. }
      | RasterCmd::CompileStage { reply, .. }
      | RasterCmd::CreateRenderPipeline { reply, .. }
      | RasterCmd::CreateCubeDrawTarget { reply, .. }
      | RasterCmd::CreateSubTarget { reply, .. }
      | RasterCmd::CreateBuffer { reply, .. }
      | RasterCmd::RasterizeDlInto { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::AttachWindowTap { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::CreateShaderTexture { reply, .. } | RasterCmd::CreatePipelineTexture { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::LinkProgram { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::CompileFragmentProgram { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::CreateShaderTarget { reply, .. } | RasterCmd::RasterizeDl { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::CreateDrawTarget { reply, .. } | RasterCmd::ResizeShaderTexture { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::CreatePaintShader { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::CompileStageAsync { done, .. }
      | RasterCmd::LinkProgramAsync { done, .. }
      | RasterCmd::CompileFragmentProgramAsync { done, .. }
      | RasterCmd::ReadTextureAsync { done, .. }
      | RasterCmd::CreateShaderTextureAsync { done, .. }
      | RasterCmd::CreatePipelineTextureAsync { done, .. }
      | RasterCmd::CreatePaintShaderAsync { done, .. } => {
        done.complete(Err(error()));
      }
      RasterCmd::RasterizeDlShaded { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::ReadBuffer { reply, .. }
      | RasterCmd::RasterizeReadback { reply, .. }
      | RasterCmd::TestDrawInStorage { reply, .. }
      | RasterCmd::ReadTexture { reply, .. } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::ReadWindow { reply } => {
        reply.send(Err(error())).ok();
      }
      RasterCmd::Resources { reply } => {
        reply.send(crate::gpu::GpuResources::default()).ok();
      }
      RasterCmd::LoseContext { reply } => {
        reply.send(false).ok();
      }
      _ => {}
    }
  }
}
