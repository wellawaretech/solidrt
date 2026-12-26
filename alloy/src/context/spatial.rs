use crate::gpu::{validate_params, DrawPlacement, DrawUpdate, OrderView, ParamValue, TextureFormat};
use crate::raster::RasterCmd;
use std::collections::HashMap;
use std::time::Instant;

use crate::spatial::{
  DrawSink, EmitterOutput, EmitterRamp, InstanceRecordSink, Mat4f, NodeId, SharedSlotSink, SinkWriter, Spatial,
  TextureSlotSink, WeightsSlotSink,
};

use super::mirror::entry_mirror;
use super::Context;

/// Context's `SinkWriter`: each write resolves against the target/draw
/// mirrors and goes down the raster channel. A write that no longer lands
/// (its entry or target removed since bind time) drops with a warning and
/// reports false, on which the core releases the binding - so a dead
/// binding warns once, not once per frame - bind-time validation covered
/// everything else. `wrote` reports whether anything went out, so the
/// caller knows to request a frame; a dropped write is not a reason to
/// draw.
///
/// The per-entry placements (`write_params`, `write_fade`) are the one
/// write a flush issues per moved node, so they do not go down the channel
/// one by one: the writer collects them per target and `finish` sends one
/// `PlaceDraws` per target, fixed-size records and no string per entry.
/// Writes to a target still land in call order: a write that must follow
/// the pending placements (`shift_params`, on the same `uModel`) sends
/// them first. Every writer ends in `finish`.
///
/// Emitter writes do not leave alloy: they collect in `emitters` for the
/// flush's caller, which owns the mixer and applies them.
struct Writer<'a> {
  ctx: &'a Context,
  wrote: bool,
  /// What a placed voice glides over to this flush's values: the wall
  /// interval since the previous flush, clamped (below).
  frame_ramp_ms: f64,
  /// This pass's placements so far, per target, each validated against
  /// the mirror when it was collected (see `finish`).
  placements: HashMap<u64, Vec<DrawPlacement>>,
  /// Where this pass's emitter writes go; None for a pass that writes no
  /// emitters (`spatial_set_count`).
  emitters: Option<&'a mut Vec<EmitterWrite>>,
}

/// One emitter placement from a flush, for the caller to apply to its
/// mixer: the voice, what the pass computed for it, and the interval its
/// values ramp over. A caller whose voice has ended (or whose write fails)
/// releases the binding with `Spatial::unbind_emitter`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmitterWrite {
  pub voice: u64,
  pub output: EmitterOutput,
  pub ramp_ms: f64,
}

/// A placed voice reaches each flush's values over the interval since the
/// previous flush, so its pan, gain and rate trace a continuous line
/// between frames instead of stepping. Clamped: a stall must not smear a
/// value over a second, a burst of flushes must not click.
const EMITTER_RAMP_MIN_MS: f64 = 4.0;
const EMITTER_RAMP_MAX_MS: f64 = 100.0;
/// How long an occlusion change takes to settle: a wall coming between
/// listener and emitter dims the sound over this rather than clicking it,
/// and a segment flickering at an edge hovers rather than stutters.
const OCCLUSION_RAMP_MS: f64 = 150.0;

impl<'a> Writer<'a> {
  fn new(ctx: &'a Context, frame_ramp_ms: f64, emitters: Option<&'a mut Vec<EmitterWrite>>) -> Self {
    Writer { ctx, wrote: false, frame_ramp_ms, placements: HashMap::new(), emitters }
  }

  fn landed(&mut self, result: Result<(), String>) -> bool {
    match result {
      Ok(()) => {
        self.wrote = true;
        true
      }
      Err(e) => {
        log::warn!("[spatial] sink write dropped, binding released: {e}");
        false
      }
    }
  }

  /// Collect one entry's placement for `finish`, validated against the
  /// mirror now so a gone entry releases its binding at this write, as
  /// every other write does.
  fn place(&mut self, target: u64, placement: DrawPlacement) -> bool {
    let known = entry_mirror(&self.ctx.targets.borrow(), target, placement.draw).map(|_| ());
    if known.is_ok() {
      self.placements.entry(target).or_default().push(placement);
    }
    self.landed(known)
  }

  /// Send `target`'s pending placements now: one command, one content
  /// note. For a write that must land after them, and for `finish`.
  fn send_placements(&mut self, target: u64) {
    let Some(placements) = self.placements.remove(&target) else { return };
    self.ctx.send(RasterCmd::PlaceDraws { target, placements });
    self.ctx.note_target_content(target);
  }

  /// The end of the writer's pass: every target's pending placements go
  /// out, one command each. Returns whether anything was written.
  fn finish(mut self) -> bool {
    let targets: Vec<u64> = self.placements.keys().copied().collect();
    for target in targets {
      self.send_placements(target);
    }
    self.wrote
  }
}

impl SinkWriter for Writer<'_> {
  fn write_params(&mut self, target: u64, draw: u64, model: &Mat4f, normal: Option<&Mat4f>, side: Option<f32>) -> bool {
    self.place(target, DrawPlacement { draw, model: Some(*model), normal: normal.copied(), fade: None, side })
  }

  fn write_count(&mut self, target: u64, draw: u64, count: u32) -> bool {
    let update = DrawUpdate { instance_count: Some(count as i32), ..DrawUpdate::default() };
    self.landed(self.ctx.update_draw(target, Some(draw), update))
  }

  fn write_fade(&mut self, target: u64, draw: u64, fade: [f32; 2]) -> bool {
    self.place(target, DrawPlacement { draw, model: None, normal: None, fade: Some(fade), side: None })
  }

  // A render-origin shift of a target's core-bound entries: one command,
  // the raster adds the delta to each listed entry's uModel translation.
  // Placements pending on the target go first, so the target's writes keep
  // their call order (the core shifts before it writes; the writer does not
  // lean on that). Dropping one releases nothing: a target that is gone has
  // no entries.
  fn shift_params(&mut self, target: u64, draws: &[u64], delta: [f32; 3]) -> bool {
    if !self.ctx.targets.borrow().contains_key(&target) {
      return self.landed(Err(format!("shader texture {target} not found")));
    }
    self.send_placements(target);
    let name = DrawPlacement::MODEL.to_string();
    self.ctx.send(RasterCmd::ShiftDrawParams { target, draws: draws.to_vec(), name, delta });
    self.ctx.note_target_content(target);
    self.landed(Ok(()))
  }

  // A sorted target's draw order, composed into the target's full
  // permutation. Dropping one releases nothing: a stale order is
  // harmless, and the next change writes again.
  fn write_order(&mut self, target: u64, order: &[u64]) -> bool {
    match self.ctx.compose_draw_order(target, order).and_then(|full| self.ctx.set_draw_order(target, &full)) {
      Ok(()) => {
        self.wrote = true;
        true
      }
      Err(e) => {
        log::warn!("[spatial] draw order dropped: {e}");
        false
      }
    }
  }

  // An ordered entry's fresh view: the view update, plus an indexed
  // order's re-sort when its inputs changed (a draw list rebuilds at the
  // rebuild point). Runs with no target borrow held, which the re-sort's
  // note_buffer_content needs.
  fn write_view(&mut self, target: u64, draw: u64, clip: [f32; 16]) -> bool {
    match self.ctx.set_instance_order_view(target, draw, OrderView { clip }) {
      Ok(reorder) => {
        self.wrote = true;
        if reorder {
          self.ctx.rematerialize_retained_order(target, draw);
        }
        true
      }
      Err(e) => {
        log::warn!("[spatial] order view dropped: {e}");
        false
      }
    }
  }

  // A shared-slot group's array, whole, through the ordinary shared
  // channel (draw targets store unknown names until a declaring
  // material arrives, so this validates like any setTargetParams).
  fn write_shared(&mut self, target: u64, name: &str, values: &[f32]) -> bool {
    self.landed(self.ctx.set_target_params(target, &[(name.to_string(), ParamValue::Array(values.to_vec()))]))
  }

  // A rig curve into a scalar param: an entry's, or the target's own.
  fn write_param(&mut self, target: u64, draw: Option<u64>, name: &str, value: f32) -> bool {
    let params = [(name.to_string(), ParamValue::Scalar(value))];
    match draw {
      Some(d) => self.landed(self.ctx.set_draw_params(target, d, &params)),
      None => self.landed(self.ctx.set_target_params(target, &params)),
    }
  }

  // An instance-record staging publish: the dirty range through the
  // ordinary partial write (bounds-checked there against the buffer's
  // size). A buffer a draw list reads takes it into its mirror, with the
  // slots' cull boxes, and on to the GPU only when an entry also draws it
  // directly.
  fn write_instances(&mut self, buffer: u64, lo: u32, hi: u32, values: &[f32], boxes: Option<&[f32]>) -> bool {
    if let Err(e) = self.ctx.check_indexed_publish(buffer) {
      return self.landed(Err(e));
    }
    match self.ctx.list_write_instances(buffer, lo as usize, hi as usize, values, boxes) {
      Some(false) => return self.landed(Ok(())),
      Some(true) | None => {}
    }
    let range = &values[lo as usize..hi as usize];
    let mut data = Vec::with_capacity(range.len() * 4);
    for v in range {
      data.extend_from_slice(&v.to_ne_bytes());
    }
    self.landed(self.ctx.write_gpu_buffer(buffer, &data, lo as usize * 4))
  }

  // A palette publish: the staged rows as one whole-texture upload (the
  // ordinary content-damage path; a palette is a few KB). The upload pads
  // to the full frame, so rows above the bound extent read zero.
  fn write_texture(&mut self, texture: u64, values: &[f32]) -> bool {
    let Some(entry) = self.ctx.textures.get(texture) else {
      return self.landed(Err(format!("texture {texture} not found")));
    };
    let frame = entry.format.byte_len(entry.width(), entry.height());
    let mut data = Vec::with_capacity(frame.max(values.len() * 4));
    for v in values {
      data.extend_from_slice(&v.to_ne_bytes());
    }
    if data.len() < frame {
      data.resize(frame, 0);
    }
    self.landed(self.ctx.update_texture(texture, &data, 0))
  }

  // A spatial placement for the mixer, collected for the flush's caller.
  // Not a paint: `wrote` stays. The binding stays until the caller finds
  // the voice gone and releases it.
  fn write_emitter(&mut self, voice: u64, output: &EmitterOutput, ramp: EmitterRamp) -> bool {
    let ramp_ms = match ramp {
      EmitterRamp::Frame => self.frame_ramp_ms,
      EmitterRamp::Occlusion => OCCLUSION_RAMP_MS,
    };
    if let Some(emitters) = self.emitters.as_deref_mut() {
      emitters.push(EmitterWrite { voice, output: *output, ramp_ms });
    }
    true
  }
}

impl Context {
  /// The spatial core, for node create/move/destroy. Sink binding and the
  /// flush go through the methods below, which resolve sinks against this
  /// context's draw entries.
  pub fn spatial(&self) -> std::cell::RefMut<'_, Spatial> {
    self.spatial.borrow_mut()
  }

  /// Drop the whole spatial core: every node, sink, clip and player. The
  /// core is one engine's scene, emptied by the owner that filled it (the
  /// spatial plugin, when its engine is torn down): the dying app's GPU
  /// resources go with its engine, and a sink or looping player left behind
  /// would write into nothing every frame, forever.
  pub fn reset_spatial(&self) {
    *self.spatial.borrow_mut() = Spatial::new();
  }

  /// Bind a node's draw sink on the sink's target (replacing the one it
  /// had there). Validated like the entry path: the target/draw must
  /// exist and the entry's program must take `uModel` (and `uNormal` when
  /// `normal`, `uLodFade` when `fade`, `uClampSide` when `side`), so a bad binding throws at its
  /// call site instead of failing silently at every flush.
  pub fn spatial_bind(&self, node: NodeId, sink: DrawSink) -> Result<(), String> {
    {
      let targets = self.targets.borrow();
      let entry = entry_mirror(&targets, sink.target, sink.draw)?;
      let identity = ParamValue::Array(crate::spatial::narrow(&crate::spatial::IDENTITY).to_vec());
      let mut probe = Vec::new();
      if sink.params {
        probe.push((DrawPlacement::MODEL.to_string(), identity.clone()));
      }
      if sink.normal {
        probe.push((DrawPlacement::NORMAL.to_string(), identity));
      }
      if sink.fade {
        probe.push((DrawPlacement::FADE.to_string(), ParamValue::Array(vec![1.0, 1.0])));
      }
      if sink.side {
        probe.push((DrawPlacement::CLAMP_SIDE.to_string(), ParamValue::Scalar(0.0)));
      }
      validate_params(&entry.uniforms, &probe)?;
    }
    self.spatial.borrow_mut().bind_sink(node, sink)
  }

  /// Remove a node's draw sink on `target`, or every draw sink with None.
  pub fn spatial_unbind(&self, node: NodeId, target: Option<u64>) -> Result<(), String> {
    self.spatial.borrow_mut().unbind_sink(node, target)
  }

  /// Bind a node's shared-slot sink on the sink's target; validated
  /// against the target (it must exist and be a draw target, whose shared
  /// params accept any name).
  pub fn spatial_bind_slot(&self, node: NodeId, sink: SharedSlotSink) -> Result<(), String> {
    {
      let targets = self.targets.borrow();
      let mirror = targets.get(&sink.target).ok_or_else(|| format!("shader texture {} not found", sink.target))?;
      if mirror.entries.is_none() {
        return Err(format!("target {} is not a draw target (create it with createDrawTarget)", sink.target));
      }
    }
    self.spatial.borrow_mut().bind_shared_slot(node, sink)
  }

  /// Remove a node's slot sink on `target`, or every slot sink with None.
  pub fn spatial_unbind_slot(&self, node: NodeId, target: Option<u64>) -> Result<(), String> {
    self.spatial.borrow_mut().unbind_shared_slot(node, target)
  }

  /// Bind a node's texture slot; validated here so a bad binding throws at
  /// its call site: the texture must exist as an uploadable rgba32f matrix
  /// palette (4 texels wide, one mat4 per row) with `row` inside it.
  pub fn spatial_bind_texture_slot(
    &self,
    node: NodeId,
    sink: TextureSlotSink,
    anchor: Option<NodeId>,
  ) -> Result<(), String> {
    {
      let entry = self.textures.get(sink.texture).ok_or_else(|| format!("texture {} not found", sink.texture))?;
      if entry.format != TextureFormat::Rgba32f {
        return Err(format!("texture {} is {}, matrix rows need rgba32f", sink.texture, entry.format.name()));
      }
      // One column-major mat4 per row: exactly four rgba32f texels.
      if entry.width() != 4 {
        return Err(format!("texture {} is {} texels wide, matrix rows need 4", sink.texture, entry.width()));
      }
      if sink.row >= entry.height() {
        return Err(format!("row {} is outside texture {} ({} rows)", sink.row, sink.texture, entry.height()));
      }
      if self.depth_owner(sink.texture).is_some() || self.targets.borrow().contains_key(&sink.texture) {
        return Err(format!("texture {} is render-written, not uploadable", sink.texture));
      }
    }
    self.spatial.borrow_mut().bind_texture_slot(node, sink, anchor)
  }

  /// Remove a node's texture slot on `texture`, or every texture slot with
  /// None.
  /// Bind a node's weights register to row `row` of `texture` (see
  /// `WeightsSlotSink`): an uploadable rgba32f texture, the row inside it;
  /// the row width is the texture's (four weights per texel).
  pub fn spatial_bind_weights_slot(&self, node: NodeId, texture: u64, row: u32) -> Result<(), String> {
    let row_floats = {
      let entry = self.textures.get(texture).ok_or_else(|| format!("texture {texture} not found"))?;
      if entry.format != TextureFormat::Rgba32f {
        return Err(format!("texture {} is {}, weights rows need rgba32f", texture, entry.format.name()));
      }
      if row >= entry.height() {
        return Err(format!("row {} is outside texture {} ({} rows)", row, texture, entry.height()));
      }
      if self.depth_owner(texture).is_some() || self.targets.borrow().contains_key(&texture) {
        return Err(format!("texture {texture} is render-written, not uploadable"));
      }
      entry.width() * 4
    };
    self.spatial.borrow_mut().bind_weights_slot(node, WeightsSlotSink { texture, row, row_floats })
  }

  /// Remove a node's weights slot on `texture`, or every weights slot
  /// with None.
  pub fn spatial_unbind_weights_slot(&self, node: NodeId, texture: Option<u64>) -> Result<(), String> {
    self.spatial.borrow_mut().unbind_weights_slot(node, texture)
  }

  pub fn spatial_unbind_texture_slot(&self, node: NodeId, texture: Option<u64>) -> Result<(), String> {
    self.spatial.borrow_mut().unbind_texture_slot(node, texture)
  }

  /// Bind (or with an empty list unbind) a node's instance-record sinks -
  /// one per LOD level, one for a plain population - relative to `anchor`
  /// when given (see `Spatial::set_instance_records`). Validated at bind
  /// time like the draw path: every buffer must exist and the slot must
  /// fit its byte size, so a bad binding throws at its call site.
  pub fn spatial_bind_records(
    &self,
    node: NodeId,
    sinks: Vec<InstanceRecordSink>,
    anchor: Option<NodeId>,
  ) -> Result<(), String> {
    for sink in &sinks {
      let size = self.gpu_buffer_len(sink.buffer)?;
      let stride = sink.projection.floats() as usize;
      let need = sink.extent() * stride * 4;
      if need > size {
        return Err(format!(
          "instance record slot {} ends at byte {need}, buffer {} has {size}",
          sink.extent() - 1,
          sink.buffer
        ));
      }
    }
    self.spatial.borrow_mut().set_instance_records(node, sinks, anchor)
  }

  /// Move every record sink on buffer `old` to buffer `new` (the growth
  /// swap; see `Spatial::retarget_records`). Validated here: `new` must
  /// exist and hold every bound slot. The republish lands at the next
  /// flush, which requests the frame.
  pub fn spatial_retarget_records(&self, old: u64, new: u64) -> Result<(), String> {
    let mut spatial = self.spatial.borrow_mut();
    let Some(extent) = spatial.records_extent(old) else {
      return Err(format!("no instance records are bound to buffer {old}"));
    };
    let size = self.gpu_buffer_len(new)?;
    if extent * 4 > size {
      return Err(format!("instance records need {} bytes, buffer {new} has {size}", extent * 4));
    }
    spatial.retarget_records(old, new)
  }

  /// Change a sink's "on" instance count; written at once if the entry is
  /// on. The caller must request a frame when this returns true.
  pub fn spatial_set_count(&self, node: NodeId, count: u32) -> Result<bool, String> {
    let mut writer = Writer::new(self, EMITTER_RAMP_MIN_MS, None);
    let written = self.spatial.borrow_mut().set_sink_count(node, count, &mut writer);
    writer.finish();
    written
  }

  /// Recompute every changed subtree and write the sinks. Returns whether
  /// anything was written (the caller requests a frame if so). Voices for
  /// which `voice_ended` says true free their emitters before the pass;
  /// the pass's emitter writes are appended to `writes` for the caller to
  /// apply to its mixer.
  pub fn spatial_flush(&self, voice_ended: impl FnMut(u64) -> bool, writes: &mut Vec<EmitterWrite>) -> bool {
    let now = Instant::now();
    let frame_ramp_ms = match self.spatial_flushed_at.replace(Some(now)) {
      Some(last) => {
        (now.saturating_duration_since(last).as_secs_f64() * 1000.0).clamp(EMITTER_RAMP_MIN_MS, EMITTER_RAMP_MAX_MS)
      }
      None => EMITTER_RAMP_MIN_MS,
    };
    // Voices that ended free their emitters before the pass, by the
    // mixer's word (the core never learns a voice's state otherwise).
    self.spatial.borrow_mut().release_emitters(voice_ended);
    let mut writer = Writer::new(self, frame_ramp_ms, Some(writes));
    self.spatial.borrow_mut().flush(&mut writer);
    writer.finish()
  }
}
