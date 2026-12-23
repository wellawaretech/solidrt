use crate::renderer::DisplayList;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Instant;

use crate::camera::CameraRegistry;
use crate::gpu::{
  AttributeTable, DirtySet, GpuLimits, GpuResources, ShaderStage, TextureRegistry, UniformTable, WriteLeases,
};
use crate::microphone::MicrophoneRegistry;
use crate::raster::{RasterCmd, RasterCounters, RasterSender, RasterStats};
use crate::spatial::Spatial;

mod buffer;
mod capture;
pub(crate) mod content;
mod draw_list;
mod gpu_jobs;
mod mirror;
mod order;
mod paint_shader;
mod program;
mod spatial;
mod target;
mod texture;
mod window_tap;

pub use capture::{CaptureDone, CaptureInfo};
pub use paint_shader::{PaintShaderEntry, PaintShaderRegistry};
pub use spatial::EmitterWrite;
pub use texture::YuvFrameSink;

#[cfg(test)]
pub(crate) use draw_list::{rebuild_point, ListEntry, Refresh};
use mirror::{PipelineMirror, SubTargetMirror, TargetMirror};
use order::InstanceOrders;
#[cfg(test)]
pub(crate) use order::Mirror;
use texture::YuvGroup;
pub use window_tap::WindowTap;

// All GL work - texture uploads, shader passes, offscreen rasterization,
// compositing, present - runs on the raster thread, which owns the process's
// single GL context and single renderer (see raster.rs for why).
// Context is the UI thread's handle on it: methods marshal into RasterCmds,
// either fire-and-forget sends or blocking RPCs. The UI side keeps just enough
// bookkeeping (texture dims, shader kinds, buffer sizes) to validate ids and
// answer size queries without a round trip.
//
// The impl is split by concern across this module's files, named to pair
// with the raster-side gpu/ files where one exists: mirror.rs (the UI-side
// validation mirrors), texture.rs (pixel textures, YUV, destroy/reclaim),
// buffer.rs (vertex buffers and write leases), program.rs (stages,
// programs, pipelines), paint_shader.rs (paint shaders and their registry),
// gpu_jobs.rs (the async twins' job table and their delivery),
// target.rs (render targets, draw lists,
// params/bindings/range updates), capture.rs (node captures and readbacks),
// spatial.rs (the spatial core's sink writer), content.rs (content-change
// tracking and the sampler-graph walks). This file holds the struct and the
// raster-channel plumbing.

pub struct Context {
  raster_tx: RasterSender,
  // Shared live counters (queue depth, idle ticks, fence timeouts, pass
  // count/time), exposed through the accessors below for diagnostics. See
  // RasterStats for what each one means.
  stats: Arc<RasterStats>,
  // Frames submitted so far, as a count (see `submitted_frames`).
  submitted_frames: std::sync::atomic::AtomicU64,
  pub textures: TextureRegistry,
  /// The paint shaders by id (see context/paint_shader.rs): the handles a
  /// `<shader>` element draws with and their uniform tables.
  pub paint_shaders: PaintShaderRegistry,
  next_paint_shader_id: Cell<u64>,
  // UI-side mirror of the raster thread's shader map (see TargetMirror):
  // enough to validate the fire-and-forget updates - params, sampler
  // rebinds, draw counts - synchronously at the call site, without an RPC.
  targets: RefCell<HashMap<u64, TargetMirror>>,
  // UI-side mirror of each shader target's sampler graph: target id ->
  // ((draw entry id, uniform name) -> source texture id). The entry id keys
  // per-entry bindings apart - two entries may bind the same uniform name to
  // different sources - and key 0 is the TARGET-LEVEL slot on every kind:
  // the single pass of the fixed kinds, the shared bindings of a draw
  // target (whose entry ids start at 1). One meaning, which is what lets
  // set_target_textures route by kind over one record shape. Lets
  // the bind paths reject sampling cycles synchronously; the raster thread
  // walks the same edges (unioned per target) to propagate re-renders
  // through target chains, and a cycle there would under-render, so it must
  // never form. Recorded bindings are real: a rebind naming anything but an
  // active sampler2D is rejected against the right uniform table before it
  // is recorded or sent.
  shader_sources: content::ShaderSources,
  // Every stand-in entry (`StandIn`), (target, draw) -> (host, record):
  // what a stand-in's writes and the textures it samples damage (its host
  // record's box, `damage_stand_in`), looked up without a target borrow.
  stand_ins: RefCell<HashMap<(u64, u64), (u64, u32)>>,
  // UI-side mirror of which shader targets are manual (TargetSpec::manual):
  // validates render_target synchronously, and relaxes the sampling-cycle
  // test - the flush never renders a manual target, so a cycle is only a
  // hazard when every member is flush-rendered (see set_target_textures).
  manual_targets: RefCell<HashSet<u64>>,
  // Sub-target id -> its parent and rectangle (see `SubTargetMirror`); a
  // tile is in `targets` like any draw target but never in the texture
  // registry.
  sub_targets: RefCell<HashMap<u64, SubTargetMirror>>,
  // Depth texture id -> the draw target owning it (create_draw_target with
  // DepthStorage::Texture). A depth id is a registered, sampler-only id:
  // for every graph question (edges, cycles, content propagation,
  // reclamation) it stands for its owner (see source_of), and the paths
  // that would treat it as a texture of its own (destroy, readback, copy)
  // consult this map to refuse.
  depth_ids: RefCell<HashMap<u64, u64>>,
  // Texture ids whose pixels changed (or will, at the next dirty flush)
  // behind an unchanged id since the last drain: target mutations, uploads,
  // copies, and everything downstream through the sampler graph (see
  // note_content). GPU writes produce no rendertree damage of their own, and
  // baked snapshot boundaries are the one consumer that goes stale for it -
  // the frame build drains this set (take_content_changes) and turns it into
  // exactly that damage (RenderTree::texture_content_changed). Each id
  // carries its dirt, full or the rectangles a draw list's write stayed
  // inside (the model the raster thread renders from, gpu/dirt.rs), which
  // the tree maps through the nodes showing the texture into window damage.
  // A per-frame write burst on one target costs one probe per write.
  content_changes: RefCell<DirtySet>,
  // UI-side mirror of the raster thread's program registry: program id ->
  // active uniforms (from the LinkProgram reply). Programs are their own id
  // space (like buffers), separate from texture ids.
  program_uniforms: RefCell<HashMap<u64, Rc<UniformTable>>>,
  /// Per linked program: its active vertex attributes, mirrored from the
  /// link reply so `program_attributes` answers without a raster round trip.
  program_attributes: RefCell<HashMap<u64, Rc<AttributeTable>>>,
  next_program_id: Cell<u64>,
  // UI-side mirror of the raster thread's render pipeline registry (its own
  // id space again): per pipeline, its program's uniforms and vertex stride,
  // for deriving target mirrors without an RPC.
  pipeline_mirrors: RefCell<HashMap<u64, PipelineMirror>>,
  next_pipeline_id: Cell<u64>,
  // UI-side mirror of the raster thread's raw stage registry: id -> stage,
  // for validating link_program's arguments without an RPC.
  stage_kinds: RefCell<HashMap<u64, ShaderStage>>,
  // The vertex stages and the programs over them whose vertex stage reads
  // `gl_InstanceID` (`gl::reads_instance_id`): a draw over one takes no
  // stand-in, whose runs restart the id at 0.
  instance_id_stages: RefCell<HashSet<u64>>,
  instance_id_programs: RefCell<HashSet<u64>>,
  next_stage_id: Cell<u64>,
  // UI-side mirror of the raster thread's buffer sizes, for bounds validation
  // and gpu_buffer_len.
  buffer_sizes: RefCell<HashMap<u64, usize>>,
  next_buffer_id: Cell<u64>,
  // Staging blocks for the zero-copy buffer write path (begin_buffer_write /
  // end_buffer_write): open leases and the recycled-block pool, plus the
  // channel the raster thread returns published blocks on. Drained lazily at
  // the next begin - there is no other party to wake.
  write_leases: RefCell<WriteLeases>,
  block_recycle_tx: mpsc::Sender<(u64, Vec<u8>)>,
  block_recycle_rx: mpsc::Receiver<(u64, Vec<u8>)>,
  // Entries that declared an instance order, the buffers they order and
  // the records those hold (see context/order.rs and context/draw_list.rs);
  // every write to an ordered buffer lands there.
  orders: RefCell<InstanceOrders>,
  // UI-side cache of the device ceilings (see gpu_limits): fetched over one
  // blocking RPC on first use, then a plain read on every validation site.
  limits: Cell<Option<GpuLimits>>,
  pub(crate) cameras: CameraRegistry,
  pub(crate) microphones: MicrophoneRegistry,
  // Open window taps' id allocation (see context/window_tap.rs).
  window_taps: window_tap::WindowTapRegistry,
  // The async GPU jobs issued and not yet delivered, and the mailbox the
  // raster thread completes them into (see context/gpu_jobs.rs).
  gpu_jobs: RefCell<gpu_jobs::GpuJobTable>,
  // On-demand node captures (captureSnapshot, dev-server snapshot). Requests are
  // keyed by node id (many requests may target one node) and drained by the
  // paint walk when it visits that node; each carries its own completion
  // callback. Serviced outcomes wait in `capture_ready` and are delivered once,
  // after the walk, by `deliver_captures`. The callback is a plain `FnOnce` - no
  // engine types - so each consumer (a JS-promise settler, a dev-server reply)
  // supplies its own and the rendertree stays engine-independent.
  capture_requests: RefCell<HashMap<u64, Vec<CaptureDone>>>,
  capture_ready: RefCell<Vec<(CaptureDone, Result<CaptureInfo, String>)>>,
  // Ids handed to destroy_texture, awaiting reclamation. Actual destruction
  // happens in reclaim_destroyed, once the live render tree no longer
  // references the id (see destroy_texture for why deferral is the contract).
  pending_destroys: RefCell<Vec<u64>>,
  // Ids vended for runtime-owned textures (snapshot boundary rasterizations,
  // see `borrow_texture_id`). The app reads them like any id but does not own
  // them: `destroy_texture` on one is a caller error, and the owner releases
  // the id when it goes away.
  borrowed: RefCell<HashSet<u64>>,
  // Planar YUV textures (see yuv.rs): app-visible output id -> its latch
  // (the draw gate peeks it, sinks push into it) and its plane ids, for
  // destroy_texture to take the planes down with the output.
  yuv_groups: RefCell<HashMap<u64, YuvGroup>>,
  // The YUV textures the raster thread last heard are shown (see
  // `sync_shown_video`), and the texture ids the last paint walk found the
  // tree sampling (`note_shown_video`), one half of what decides it.
  shown_video: RefCell<HashSet<u64>>,
  tree_textures: RefCell<HashSet<u64>>,
  // Wakes the main loop's event wait so a pushed video frame gets its frame
  // built now rather than at the wait's timeout (the raster thread's own
  // post-present wake); None headless, where the host steps every frame
  // itself.
  frame_wake: Option<Arc<dyn Fn() + Send + Sync>>,
  /// The spatial core (transform hierarchy + sinks); see `crate::spatial`.
  /// Its draw sinks resolve to this context's draw entries.
  spatial: RefCell<Spatial>,
  /// When the spatial core last flushed: the interval a placed voice
  /// glides over to the next flush's values (context/spatial.rs).
  spatial_flushed_at: Cell<Option<Instant>>,
  /// The damage debug switch as last sent (`set_force_full_renders`).
  force_full_renders: Cell<bool>,
  /// The headless patch switch as last sent (`set_patch_headless_window`).
  patch_headless_window: Cell<crate::raster::HeadlessPatch>,
}

/// An overlay declaration (see `Context::set_overlay`): the
/// overlay's display list, drawn with its content at the origin, plus the
/// window-space rectangle it composites into - physical pixels, top-left
/// origin, `width` x `height` also being the rasterized layer's size.
pub struct Overlay {
  pub dl: DisplayList,
  pub x: i32,
  pub y: i32,
  pub width: u32,
  pub height: u32,
}

// Safety: Context is asserted Send + Sync (its Arc crosses into the closure
// the UI thread runs), but its interior (Rc entries, RefCell maps) is only
// ever accessed from the UI thread. The raster thread shares nothing with
// this struct beyond the command channel, whose Sender is Send.
unsafe impl Send for Context {}
unsafe impl Sync for Context {}

impl Context {
  pub(crate) fn new(
    raster_tx: RasterSender,
    stats: Arc<RasterStats>,
    frame_wake: Option<Arc<dyn Fn() + Send + Sync>>,
  ) -> Self {
    let (recycle_tx, recycle_rx) = mpsc::channel();
    let gpu_jobs = gpu_jobs::GpuJobTable::new(frame_wake.clone());
    Context {
      raster_tx,
      stats,
      submitted_frames: std::sync::atomic::AtomicU64::new(0),
      textures: TextureRegistry::new(),
      paint_shaders: PaintShaderRegistry::new(),
      next_paint_shader_id: Cell::new(1),
      targets: RefCell::new(HashMap::new()),
      shader_sources: content::ShaderSources::new(),
      stand_ins: RefCell::new(HashMap::new()),
      manual_targets: RefCell::new(HashSet::new()),
      sub_targets: RefCell::new(HashMap::new()),
      depth_ids: RefCell::new(HashMap::new()),
      content_changes: RefCell::new(DirtySet::new()),
      program_uniforms: RefCell::new(HashMap::new()),
      program_attributes: RefCell::new(HashMap::new()),
      next_program_id: Cell::new(1),
      pipeline_mirrors: RefCell::new(HashMap::new()),
      next_pipeline_id: Cell::new(1),
      stage_kinds: RefCell::new(HashMap::new()),
      instance_id_stages: RefCell::new(HashSet::new()),
      instance_id_programs: RefCell::new(HashSet::new()),
      next_stage_id: Cell::new(1),
      buffer_sizes: RefCell::new(HashMap::new()),
      next_buffer_id: Cell::new(1),
      write_leases: RefCell::new(WriteLeases::new()),
      block_recycle_tx: recycle_tx,
      block_recycle_rx: recycle_rx,
      orders: RefCell::new(InstanceOrders::new()),
      limits: Cell::new(None),
      cameras: CameraRegistry::default(),
      microphones: MicrophoneRegistry::default(),
      window_taps: window_tap::WindowTapRegistry::default(),
      gpu_jobs: RefCell::new(gpu_jobs),
      capture_requests: RefCell::new(HashMap::new()),
      capture_ready: RefCell::new(Vec::new()),
      pending_destroys: RefCell::new(Vec::new()),
      borrowed: RefCell::new(HashSet::new()),
      yuv_groups: RefCell::new(HashMap::new()),
      shown_video: RefCell::new(HashSet::new()),
      tree_textures: RefCell::new(HashSet::new()),
      frame_wake,
      spatial: RefCell::new(Spatial::new()),
      spatial_flushed_at: Cell::new(None),
      force_full_renders: Cell::new(false),
      patch_headless_window: Cell::new(crate::raster::HeadlessPatch::Off),
    }
  }

  /// Fire-and-forget command. A send after the raster thread exited (engine
  /// shutdown) is dropped silently; `submit` is where shutdown is detected.
  fn send(&self, cmd: RasterCmd) {
    if cmd.observes_pixels() {
      self.sync_shown_video();
    }
    self.raster_tx.send(cmd).ok();
  }

  /// `send` itself, for the lib tests of what reaches the raster channel
  /// ahead of a fire-and-forget observer (a manual target's render, a copy).
  #[cfg(test)]
  pub(crate) fn send_for_test(&self, cmd: RasterCmd) {
    self.send(cmd);
  }

  /// The UI side of a context recovery (okf/done/gpu-context-loss.md),
  /// from the `ContextRestored` event: take the raster thread's new
  /// adoptions into the texture registry (the entries' old handles belong
  /// to the dead context), mark every target's content changed (its pixels
  /// are new, so a baked snapshot over one re-bakes), and tell the raster
  /// thread the handles it refuses frames over are gone (`RasterCmd::Resync`).
  /// The paint shaders linked again take their new handles the same way.
  /// The async jobs that finished before the loss and wait for delivery
  /// carry the dead context's handles, so they are delivered first and
  /// their handles replaced with the rest. The caller drops the render
  /// tree's paint caches and the text atlas's GPU side around this, then
  /// requests a frame.
  pub fn restore_handles(
    &self,
    handles: Vec<(u64, crate::renderer::Texture)>,
    paint_shaders: Vec<(u64, crate::renderer::PaintShader)>,
  ) {
    self.deliver_gpu_jobs();
    for (id, handle) in handles {
      self.textures.replace_handle(id, handle);
    }
    let restored: std::collections::HashSet<u64> = paint_shaders.iter().map(|(id, _)| *id).collect();
    for (id, handle) in paint_shaders {
      self.paint_shaders.replace_handle(id, handle);
    }
    // A shader the new context refused keeps no stale handle (its program
    // died with the old context and its name may be reused).
    self.paint_shaders.retain_restored(&restored);
    let targets: Vec<u64> = self.targets.borrow().keys().copied().collect();
    self.content_changes.borrow_mut().extend(targets);
    self.send(RasterCmd::Resync);
  }

  /// Lose the context on purpose, so the next drawn frame recovers: forced
  /// through GL_CHROMIUM_lose_context (ANGLE's test hook, a real guilty
  /// reset) where the driver has it, Ok(true); simulated without a reset
  /// elsewhere (every driver but ANGLE), Ok(false). Err when the raster
  /// thread is gone.
  pub fn lose_context(&self) -> Result<bool, String> {
    self.rpc(|reply| RasterCmd::LoseContext { reply })
  }

  /// The damage debug switch (D8 of okf/design/draw-order-and-culling.md):
  /// while on, every owner (target or sub-target) that has dirt renders in
  /// full, whatever damage rectangles that dirt holds (a clean tile in a
  /// partial pass stays clean); off (the default) a draw list's write
  /// renders only the rectangles it damaged. Stale pixels that go away
  /// under it name a wrong rectangle: a vertex stage drawing past its
  /// declared cull margin. Fire-and-forget on the ordered channel, so it
  /// applies from the next flush.
  pub fn set_force_full_renders(&self, on: bool) {
    self.force_full_renders.set(on);
    self.send(RasterCmd::SetForceFullRenders { on });
  }

  /// The stand-in entries the context routes content notes and damage
  /// for, over every live target: 0 is the content notes' fast path. The
  /// resource inventory reports it (`standIns`).
  pub fn stand_in_count(&self) -> usize {
    self.stand_ins.borrow().len()
  }

  /// The damage debug switch as this context last sent it
  /// (`set_force_full_renders`); off until set.
  pub fn force_full_renders(&self) -> bool {
    self.force_full_renders.get()
  }

  /// The headless patch switch, for tests of window damage: while not
  /// `Off`, a headless frame reaches the window target the way a windowed
  /// frame reaches a back buffer, redrawing only its damage and keeping the
  /// rest of the last frame's pixels; the target is a back buffer of age 1.
  /// `Rig` patches through the rig, as a single-sample window does; `Layer`
  /// through the patch layer, as a multisampled window does (its patch
  /// grown to whole size steps, a patch over the size threshold drawn
  /// whole). A resize, a fresh target, a full damage, a window shader and
  /// anything else uncertain still redraw the whole window, as the windowed
  /// route decides. `Off` (the default), every headless frame redraws the
  /// whole window, which any reader of a headless window counts on. A wrong
  /// damage rectangle then shows in the window's pixels (`read_window`):
  /// the same steps with the switch off give the reference. Fire-and-forget
  /// on the ordered channel, so it applies from the next frame.
  pub fn set_patch_headless_window(&self, patch: crate::raster::HeadlessPatch) {
    self.patch_headless_window.set(patch);
    self.send(RasterCmd::SetPatchHeadlessWindow { patch });
  }

  /// The headless patch switch as this context last sent it
  /// (`set_patch_headless_window`); `Off` until set.
  pub fn patch_headless_window(&self) -> crate::raster::HeadlessPatch {
    self.patch_headless_window.get()
  }

  /// Blocking RPC: send a command carrying a reply sender and wait for the
  /// reply. Err only when the raster thread is gone (engine shutdown).
  fn rpc<T>(&self, make: impl FnOnce(mpsc::Sender<T>) -> RasterCmd) -> Result<T, String> {
    let (reply_tx, reply_rx) = mpsc::channel();
    let cmd = make(reply_tx);
    if cmd.observes_pixels() {
      self.sync_shown_video();
    }
    self.raster_tx.send(cmd).map_err(|_| "raster thread exited".to_string())?;
    reply_rx.recv().map_err(|_| "raster thread exited".to_string())
  }

  /// The device ceilings (see `GpuLimits`), fetched from the raster thread on
  /// first use and cached: one blocking RPC per process - at module-import
  /// time in practice, when the queue is empty - then a plain read on every
  /// validation site. After the raster thread exits (engine shutdown) the ES
  /// 3.0 floors come back.
  /// The main loop's wake, for a producer on another thread that latched
  /// a frame request (`PlatformContext::frame_request_handle`) and needs
  /// the loop to notice before its next event: what a YUV sink and the
  /// glyph worker call after their work lands. None before the loop runs.
  pub fn frame_wake(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
    self.frame_wake.clone()
  }

  pub fn gpu_limits(&self) -> GpuLimits {
    if let Some(limits) = self.limits.get() {
      return limits;
    }
    let limits = self.rpc(|reply| RasterCmd::Limits { reply }).unwrap_or(GpuLimits::FLOOR);
    self.limits.set(Some(limits));
    limits
  }

  /// The GL tests' seams onto the GPU gate (gpu_gate.rs, tests/gpu_pause.rs),
  /// doing what the platform loop does. This one, at WILL_ENTER_BACKGROUND:
  /// frames stop. Not API: a stepped run has no lifecycle.
  #[doc(hidden)]
  pub fn test_gpu_frames_off(&self) {
    crate::gpu_gate::stop_frames();
  }

  /// At DID_ENTER_BACKGROUND: close the gate and nudge the raster thread to
  /// its checkpoint. Whether the gate moved to Closing.
  #[doc(hidden)]
  pub fn test_gpu_pause(&self) -> bool {
    let closing = crate::gpu_gate::close();
    self.raster_tx.send(RasterCmd::GpuPause).ok();
    closing
  }

  /// The other half, what the platform loop does at
  /// DID_ENTER_FOREGROUND: open the gate and queue the rebind liveness
  /// sends, which opens it for frames.
  #[doc(hidden)]
  pub fn test_gpu_resume(&self) {
    crate::gpu_gate::open();
    self.raster_tx.send(RasterCmd::RebindWindowSurface).ok();
  }

  /// The raster thread's live counters (see RasterCounters), read at this
  /// instant rather than from any frame-latched snapshot: a backlogged
  /// raster thread produces no frames, so a latch goes stale exactly when
  /// these matter.
  pub fn raster_counters(&self) -> RasterCounters {
    self.stats.sample()
  }

  /// Frames whose GPU work has completed, as a count: every frame numbered
  /// below it has retired (see `RasterStats::retired_frames`). A live read,
  /// published by the raster thread as its fences signal.
  pub fn retired_frames(&self) -> u64 {
    self.stats.retired_frames.load(std::sync::atomic::Ordering::Acquire)
  }

  /// Frames handed to the raster thread so far, as a count: one past the
  /// highest frame number any `submit` carried (0 before the first). With
  /// `retired_frames` it says whether the GPU is done with everything
  /// submitted: it is once the two counts are equal. What a resource's
  /// release is stamped with (the resource pool's `retire`): the frames
  /// that may still read it are the ones submitted before the release.
  pub fn submitted_frames(&self) -> u64 {
    self.submitted_frames.load(std::sync::atomic::Ordering::Acquire)
  }

  /// The per-target pass counters as the raster thread last published them
  /// (see TargetCounters): a shared snapshot, cloned by reference.
  pub fn target_counters(&self) -> std::sync::Arc<Vec<crate::raster::TargetCounters>> {
    self.stats.targets()
  }

  /// Hand the frame's display list to the raster thread, which draws and
  /// presents it (headless: leaves it in the surface) and then notifies the
  /// main loop. Returns immediately; the UI thread is free to build the next
  /// frame while this one is on the GPU. `damage` is what this frame's
  /// content changed relative to the previous submit, in physical pixels
  /// (see PresentDamage); a caller without damage tracking passes
  /// `PresentDamage::Full`, which is always correct. `backdrops` are the
  /// read rects of the frame's backdrop panes, in physical pixels
  /// (`DamageRect::backdrop_reads` of the tree's regions): the raster
  /// widens the patch it draws by them, so no patch cuts a pane; a caller
  /// without panes, or passing `Full`, passes an empty Vec. `present_at`
  /// is the instant the frame is expected to reach the screen (the frame
  /// signal's reference plus the cadence hold; the virtual frame time
  /// headless): the deadline the raster thread latches video frames
  /// against (see yuv.rs). `frame` is the number of the UI frame that
  /// built the list (the present index the frame loop stamped the frame
  /// signal with; a submit outside the frame protocol passes the number of
  /// the frame it repaints): the raster thread publishes the frame's GPU
  /// completion under it (`retired_frames`), so it must never exceed the
  /// number of a UI frame computed after this call. Err means the raster
  /// thread is gone and the engine should shut down.
  pub fn submit(
    &self,
    dl: DisplayList,
    damage: crate::PresentDamage,
    backdrops: Vec<Option<crate::DamageRect>>,
    present_at: Instant,
    frame: u64,
  ) -> Result<(), ()> {
    self.note_submitted(frame);
    self.sync_shown_video();
    self
      .raster_tx
      .send(RasterCmd::Frame { dl, tree_clean: false, damage, backdrops, present_at, frame })
      .map_err(|_| ())
  }

  // The submitted count (see `submitted_frames`), raised ahead of the send
  // so a reader on this thread never sees a frame retire before it was
  // submitted.
  fn note_submitted(&self, frame: u64) {
    self.submitted_frames.fetch_max(frame + 1, std::sync::atomic::Ordering::AcqRel);
  }

  /// Submit a frame whose display list is the same list as the previous
  /// submit, unchanged (the present-only reuse path). While a window shader
  /// is active the raster side may then skip re-rasterizing the tree and run
  /// only the shader pass over the retained layer - unless content-bearing
  /// commands (texture uploads, target renders) arrived since the last
  /// resolve; it tracks that itself. Never send this for a rebuilt list:
  /// a wrong clean claim presents a stale frame. `damage` covers the GPU
  /// content that changed behind the unchanged list (texture nodes showing
  /// fresh uploads). `backdrops`, `present_at` and `frame` as for `submit`.
  pub fn submit_clean(
    &self,
    dl: DisplayList,
    damage: crate::PresentDamage,
    backdrops: Vec<Option<crate::DamageRect>>,
    present_at: Instant,
    frame: u64,
  ) -> Result<(), ()> {
    self.note_submitted(frame);
    self.sync_shown_video();
    self.raster_tx.send(RasterCmd::Frame { dl, tree_clean: true, damage, backdrops, present_at, frame }).map_err(|_| ())
  }

  /// Rebind the raster thread's context to the window's current EGL surface.
  /// Call on return-to-visible, before the resume repaint's frame: Android
  /// destroys the surface on background and the stale binding would fail the
  /// next present with EGL_BAD_SURFACE. Ordered ahead of that frame on the
  /// command channel; harmless when the surface never changed.
  pub fn rebind_window_surface(&self) {
    self.send(RasterCmd::RebindWindowSurface);
  }

  /// Install (Some) or clear (None) the overlay: a small diagnostics
  /// quad the raster thread composites over every frame, after the window
  /// shader pass. Never part of the app's display list, so a window shader
  /// cannot warp it and updating it invalidates no retained frame state
  /// (a renderer draw always clears its target, so the overlay is
  /// rasterized into a small retained layer once per declaration and drawn
  /// over FBO 0 as a blended copy pass each frame). Retained raster-side;
  /// send again to refresh the figures. The caller must request a frame for
  /// a visible change.
  pub fn set_overlay(&self, overlay: Option<Overlay>) {
    self.send(RasterCmd::SetOverlay { overlay });
  }

  /// The draw target owning depth texture `id` (create_draw_target with
  /// DepthStorage::Texture); None when `id` is not a depth id. The paths
  /// that must refuse to treat a depth id as a texture of its own (destroy,
  /// readback, copy) consult this.
  pub fn depth_owner(&self, id: u64) -> Option<u64> {
    self.depth_ids.borrow().get(&id).copied()
  }

  /// The depth texture id of draw target `target`, when it has one.
  pub(super) fn depth_of(&self, target: u64) -> Option<u64> {
    self.targets.borrow().get(&target).and_then(|m| m.entries.as_ref()).and_then(|l| l.depth_texture)
  }

  /// What the sampler graph records for a binding to `id`: a depth id
  /// stands for its owner, the target whose render writes it, so every
  /// UI-side walk sees target-to-target edges. The binding itself keeps the
  /// raw id - the raster side resolves that to the depth GL name.
  pub(super) fn source_of(&self, id: u64) -> u64 {
    self.depth_owner(id).unwrap_or(id)
  }

  /// A binding to a depth id may not ask for linear filtering: without a
  /// comparison mode a depth texture is only sampling-complete at NEAREST
  /// (ES 3.0), so the override would read zero everywhere - a silent
  /// all-lit shadow map. Rejected here, at the call site, on every bind
  /// path.
  pub(super) fn check_depth_binding(&self, binding: &crate::gpu::TextureBinding) -> Result<(), String> {
    if binding.sampler.filter == Some(crate::gpu::SamplerFilter::Linear) {
      if let Some(owner) = self.depth_owner(binding.id) {
        return Err(format!(
          "sampler '{}' binds target {owner}'s depth texture with filter \"linear\": depth samples only at nearest (filter in the shader instead)",
          binding.name
        ));
      }
    }
    Ok(())
  }

  /// The shape rules of a binding list (`validate_binding_shapes`: a
  /// `samplerCube` takes a cube map and nothing else does, a
  /// `sampler2DShadow` takes a depth texture) answered from the entry
  /// registry, on every bind path whose program kinds the UI side mirrors;
  /// the fused creates run the same rules raster-side inside their RPC.
  pub(super) fn check_binding_shapes(
    &self,
    uniforms: &crate::gpu::UniformTable,
    textures: &[crate::gpu::TextureBinding],
  ) -> Result<(), String> {
    crate::gpu::validate_binding_shapes(uniforms, textures, |id| {
      self.textures.get(id).map(|e| crate::gpu::BoundTexture { shape: e.shape, format: e.format })
    })
  }

  /// Inventory the GPU resources the raster thread tracks: registered
  /// textures, vertex buffers, and shader/pipeline targets with their
  /// bookkeeping (draw state, layout, bindings, current params - the most
  /// recent writes, which the next flush renders with). Sorted by id for
  /// stable output.
  pub fn gpu_resources(&self) -> GpuResources {
    let mut resources = self.rpc(|reply| RasterCmd::Resources { reply }).unwrap_or_else(|_| GpuResources {
      textures: Vec::new(),
      buffers: Vec::new(),
      pipelines: Vec::new(),
      render_pipelines: Vec::new(),
      programs: Vec::new(),
      paint_shaders: Vec::new(),
      window_shader: None,
    });
    // The draw lists are UI-side: their facts join the raster thread's
    // inventory here.
    for pipeline in &mut resources.pipelines {
      pipeline.list = self.list_facts(pipeline.texture_id, 0);
      for draw in &mut pipeline.draws {
        draw.list = self.list_facts(pipeline.texture_id, draw.id);
      }
    }
    resources
  }
}
