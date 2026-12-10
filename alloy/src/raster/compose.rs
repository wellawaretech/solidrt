//! Window composition: the window framebuffer (FBO 0 for a window, an owned
//! target headless), routing the frame draw through the window shader's
//! retained layer (with its clean-tree pass-only fast path and uPrevious
//! history rotation) or straight to the window framebuffer, and the stats
//! overlay composited over the finished frame. The layer/overlay state
//! structs live with RasterState in the parent module.

use crate::renderer::{DisplayList, ISize};

use super::offscreen::flip_for_fbo;
use super::repaint::WindowRoute;
use super::{
  ensure_copy_program, DamageRect, LayerTarget, OverlayState, PresentDamage, RasterState, WindowShaderState,
};
use crate::gl;
use crate::gl::release_program;
use crate::gl::PassInput;
use crate::gpu::WindowShader;

impl RasterState {
  /// The window framebuffer at `size`: None for a window (FBO 0, sized by
  /// the surface), Some for the headless window target, allocated here at
  /// `size` and reallocated when a frame or a readback comes at another
  /// size, which is how a headless host changes its window between engines
  /// (the main thread publishes the size, this thread picks it up; see
  /// stepped.rs). The EGL surface beneath is never drawn to headless: its
  /// size does not matter and its content is never read. Color only, like
  /// the window shader's layer: every frame reaches it as a rig resolve or
  /// a pass, never as a direct renderer draw, so the rig carries the depth
  /// and stencil. A fresh target starts cleared, so a readback before any
  /// frame is defined, and holds no frame a patch could land on
  /// (`window_target_held`).
  pub(super) fn window_framebuffer(&mut self, size: ISize) -> Result<Option<glow::NativeFramebuffer>, String> {
    if !self.sink.headless() {
      return Ok(None);
    }
    let (width, height) = (size.width.max(0) as u32, size.height.max(0) as u32);
    if self.window_target.as_ref().is_none_or(|t| t.width != width || t.height != height) {
      if let Some(old) = self.window_target.take() {
        unsafe {
          glow::HasContext::delete_framebuffer(&self.gl, old.fbo);
          glow::HasContext::delete_texture(&self.gl, old.tex);
        }
      }
      let (tex, fbo) = crate::gl::create_layer_target(&self.gl, width, height, [0.0, 0.0, 0.0, 0.0])
        .map_err(|e| format!("headless window target {width}x{height}: {e}"))?;
      self.window_target = Some(LayerTarget { tex, fbo, width, height });
      self.window_target_held = false;
    }
    Ok(self.window_target.as_ref().map(|t| t.fbo))
  }

  /// Draw the display list to the window framebuffer (`window`, see
  /// `window_framebuffer`) along `route`; true when a frame reached it.
  /// False skips the frame (a zero-sized minimized window, or a failed
  /// draw); the caller notifies the main loop all the same.
  pub(super) fn draw_to_window(
    &mut self,
    dl: &DisplayList,
    size: ISize,
    route: WindowRoute,
    window: Option<glow::NativeFramebuffer>,
  ) -> bool {
    // Resize-race diagnostics: geometry transitions as this thread sees them,
    // once per size.
    if self.last_size.width != size.width || self.last_size.height != size.height {
      log::info!(
        "[alloy] frame size {}x{} -> {}x{}",
        self.last_size.width,
        self.last_size.height,
        size.width,
        size.height
      );
      self.last_size = size;
    }
    if size.width <= 0 || size.height <= 0 {
      return false;
    }
    if self.window_shader.is_some() {
      match self.draw_to_window_shaded(dl, size, window) {
        Ok(()) => return true,
        // Fall back to the plain path so the app stays visible; the layer or
        // pass failure is a diagnostic, not a black window.
        Err(e) => log::warn!("[alloy] window shader pass failed: {e}; drawing without it"),
      }
    }
    // The patch layer is this state's; the fast path and the rig are the
    // window draw's.
    if let WindowRoute::PatchLayer(patch) = route {
      return match self.draw_window_patch(dl, size, patch, window) {
        Ok(()) => true,
        Err(e) => {
          log::warn!("[alloy] window patch draw failed: {e}; skipping frame");
          false
        }
      };
    }
    match gl::render_display_list_to_window(
      &self.gl,
      &mut self.renderer,
      &mut self.offscreen_rig,
      dl,
      size,
      route,
      window,
    ) {
      Ok(report) => {
        self.stats.note_draw(report);
        true
      }
      Err(e) => {
        log::warn!("[alloy] frame draw failed at {}x{}: {e}; skipping frame", size.width, size.height);
        false
      }
    }
  }

  /// Shader-active frame: rasterize the display list - flipped, so the layer
  /// reads top-left origin like every sampled texture - through the rig into
  /// the retained layer, then draw the window shader program over it straight
  /// into the window framebuffer (no intermediate target, no closing blit).
  /// The program's vertex stage is what flips back to window orientation:
  /// a raw program's own stage, or the runtime vertex stage of a
  /// `compile_fragment_program` program through its orientation uniform,
  /// which this pass alone sets (`render_program_to_window`).
  /// `spec.previous` retains last frame's resolve as a second layer bound as
  /// `uPrevious`.
  fn draw_to_window_shaded(
    &mut self,
    dl: &DisplayList,
    size: ISize,
    window: Option<glow::NativeFramebuffer>,
  ) -> Result<(), String> {
    let (width, height) = (size.width as u32, size.height as u32);
    let state = self.window_shader.as_mut().expect("shaded draw requires a declared window shader");

    // The clean-tree fast path: the submit declared the display list
    // unchanged (see Context::submit_clean), nothing content-bearing arrived
    // since the last resolve, and the retained layer matches the window - so
    // the layer already holds this frame's pixels and only the pass needs to
    // run. History frames never skip: uPrevious must track the last frame,
    // and a skipped resolve would freeze it on stale content.
    let skip_resolve = !self.content_dirty
      && !state.spec.previous
      && state.layer.as_ref().is_some_and(|l| l.width == width && l.height == height);
    if skip_resolve {
      self.pass_only_frames += 1;
    } else {
      if state.spec.previous {
        // Rotate the history before resolving: the current layer becomes
        // uPrevious and last frame's history buffer is resolved over. On the
        // first shaded frame the fresh history layer samples opaque black (its
        // creation clear).
        std::mem::swap(&mut state.layer, &mut state.prev_layer);
        if state.prev_layer.is_none() {
          let (tex, fbo) = crate::gl::create_layer_target(&self.gl, width, height, [0.0, 0.0, 0.0, 1.0])?;
          state.prev_layer = Some(LayerTarget { tex, fbo, width, height });
        }
      } else if let Some(old) = state.prev_layer.take() {
        unsafe {
          glow::HasContext::delete_framebuffer(&self.gl, old.fbo);
          glow::HasContext::delete_texture(&self.gl, old.tex);
        }
      }

      let flipped = flip_for_fbo(dl, height)?;

      // (Re)allocate the layer at the window's pixel size. A resize drops and
      // recreates it: that is resize-frequency churn, not the per-frame kind
      // the rig exists to avoid.
      if state.layer.as_ref().is_none_or(|l| l.width != width || l.height != height) {
        if let Some(old) = state.layer.take() {
          unsafe {
            glow::HasContext::delete_framebuffer(&self.gl, old.fbo);
            glow::HasContext::delete_texture(&self.gl, old.tex);
          }
        }
        let (tex, fbo) = crate::gl::create_layer_target(&self.gl, width, height, [0.0, 0.0, 0.0, 1.0])?;
        state.layer = Some(LayerTarget { tex, fbo, width, height });
      }
      let layer = state.layer.as_ref().expect("layer allocated above");

      let report = gl::render_display_list_to_layer(
        &self.gl,
        &mut self.renderer,
        &mut self.offscreen_rig,
        &flipped,
        size,
        layer.fbo,
      )?;
      self.stats.note_draw(report);
      self.content_dirty = false;
    }
    let layer = state.layer.as_ref().expect("resolved or retained above");

    // The layer binds as uSource, the history layer (when declared and live)
    // as uPrevious - internal textures, no sampler object (their linear/clamp
    // object state stands; the renderer never draws them). Extra declared inputs
    // resolve through the registry by id with their declared sampling, a
    // missing id dropping to unbound (samples black), the same contract as
    // shader targets.
    let mut textures: Vec<PassInput> = vec![PassInput::d2("uSource", layer.tex, None)];
    if state.spec.previous {
      if let Some(prev) = &state.prev_layer {
        textures.push(PassInput::d2("uPrevious", prev.tex, None));
      }
    }
    for b in &state.spec.textures {
      match self.textures.get(&b.id) {
        Some(gpu) => textures.push(PassInput {
          name: b.name.clone(),
          texture: gpu.gl_texture,
          sampler: Some(self.samplers.get(gpu.sampler.overridden(&b.sampler))),
          shape: gpu.shape,
        }),
        None => log::warn!("[alloy] window shader input '{}': texture {} not found", b.name, b.id),
      }
    }
    crate::gl::render_program_to_window(
      &self.gl,
      &state.program,
      window,
      width,
      height,
      &state.spec.params,
      &textures,
      state.spec.vertex_count,
    );
    Ok(())
  }

  /// Apply a SetOverlay command: adopt the new declaration, keeping the
  /// rasterized layer's storage when the size is unchanged (the once-per-
  /// second figure refresh redraws into it), and mark it stale so the next
  /// frame re-rasterizes. None frees everything. The old and the new
  /// rectangle fold in as damage here, where the backdrop panes are not
  /// known: the route widens the patch by the drawing frame's panes
  /// (`DamageTracker::route`), so a repair beside a pane redraws the pane
  /// whole.
  pub(super) fn set_overlay(&mut self, overlay: Option<crate::context::Overlay>) {
    let old = self.overlay.as_ref().map(|o| overlay_rect(&o.decl));
    if let Some(repair) = overlay_repair(old, overlay.as_ref().map(overlay_rect)) {
      self.damage.fold(repair);
    }
    let mut layer = self.overlay.take().and_then(|old| old.layer);
    // Free the retained layer on clear, and on a size change (reallocated at
    // the next frame's rasterize); a same-size redeclaration redraws into it.
    let free_layer = match &overlay {
      None => layer.is_some(),
      Some(decl) => layer.as_ref().is_some_and(|l| l.width != decl.width || l.height != decl.height),
    };
    if free_layer {
      let old = layer.take().expect("checked above");
      unsafe {
        glow::HasContext::delete_framebuffer(&self.gl, old.fbo);
        glow::HasContext::delete_texture(&self.gl, old.tex);
      }
    }
    if let Some(decl) = overlay {
      self.overlay = Some(OverlayState { decl, layer, stale: true });
    }
  }

  /// Composite the installed overlay over the finished frame in the window
  /// framebuffer (`window`, see `window_framebuffer`; `size` the window's),
  /// inside `patch` where the frame redrew a patch of the window (None: the
  /// whole window). The overlay is blended, so it lands once on every
  /// pixel: the pixels the frame redrew take it now, and the pixels
  /// outside the patch keep the composite an earlier frame left, which
  /// stays right while the declaration stands (a new declaration folds its
  /// rectangle in as damage, `set_overlay`, so the frame that applies it
  /// redraws every pixel under it). A patch that misses the overlay's
  /// rectangle draws nothing.
  /// A stale declaration is rasterized into the retained layer first - drawn
  /// UNFLIPPED on purpose: the wrapped layer FBO is a bottom-up window
  /// target, so its rows come out in the window framebuffer's own convention
  /// and the plain copy draw (vUV = p, see the fullscreen vertex stage) lands
  /// the overlay upright with no flip anywhere. The composite is a
  /// premultiplied-alpha blended draw at the declared window rectangle
  /// (converted here to GL's bottom-up viewport origin). Failures warn and
  /// skip: a lost overlay frame must never cost the app frame.
  pub(super) fn draw_overlay(
    &mut self,
    size: ISize,
    window: Option<glow::NativeFramebuffer>,
    patch: Option<DamageRect>,
  ) {
    let Some(ov) = &mut self.overlay else { return };
    let (width, height) = (ov.decl.width, ov.decl.height);
    if width == 0 || height == 0 {
      return;
    }
    // The part of the overlay the frame redrew, as the composite's scissor
    // in GL's bottom-up coordinates; None of it, nothing to draw.
    let window_height = size.height as i32;
    let scissor = match patch {
      None => None,
      Some(patch) => match overlay_rect(&ov.decl).clamped_to(patch) {
        None => return,
        Some(shown) => Some((shown.x, window_height - (shown.y + shown.height), shown.width, shown.height)),
      },
    };
    if ov.stale || ov.layer.is_none() {
      if ov.layer.is_none() {
        match crate::gl::create_layer_target(&self.gl, width, height, [0.0, 0.0, 0.0, 0.0]) {
          Ok((tex, fbo)) => ov.layer = Some(LayerTarget { tex, fbo, width, height }),
          Err(e) => {
            log::warn!("[alloy] overlay layer: {e}");
            return;
          }
        }
      }
      let layer = ov.layer.as_ref().expect("layer ensured above");
      let size = ISize::new(width as i64, height as i64);
      match gl::render_display_list_to_layer(
        &self.gl,
        &mut self.renderer,
        &mut self.offscreen_rig,
        &ov.decl.dl,
        size,
        layer.fbo,
      ) {
        Ok(report) => self.stats.note_draw(report),
        Err(e) => {
          log::warn!("[alloy] overlay rasterize failed: {e}");
          return;
        }
      }
      ov.stale = false;
    }
    let program = match ensure_copy_program(&self.gl, &mut self.copy_program) {
      Ok(program) => program,
      Err(e) => {
        log::warn!("[alloy] overlay copy program: {e}");
        return;
      }
    };
    let layer = ov.layer.as_ref().expect("rasterized above");
    let origin = (ov.decl.x, window_height - (ov.decl.y + height as i32));
    let input = PassInput::d2("uSrc", layer.tex, None);
    crate::gl::composite_program_over_window(&self.gl, &program, window, origin, (width, height), scissor, &[input]);
  }

  /// A patch-layer frame (`WindowRoute::PatchLayer`): draw the part of
  /// `dl` inside `patch` into the patch layer (through the rig, at the
  /// patch's size, into the layer's bottom-left corner; the layer is kept
  /// between frames, at least the patch's size, bounded by
  /// `repaint::patch_layer_fit`) and replace the
  /// pixels of the window framebuffer (`window`, see `window_framebuffer`)
  /// there with it. Every stage follows the patch, and nothing is rendered
  /// into the window outside it: the copy is scissored to the patch. The
  /// layer is drawn unflipped, in the window's own bottom-up convention,
  /// as the overlay's is. An empty patch draws nothing.
  fn draw_window_patch(
    &mut self,
    dl: &DisplayList,
    size: ISize,
    patch: DamageRect,
    window: Option<glow::NativeFramebuffer>,
  ) -> Result<(), String> {
    if patch.width <= 0 || patch.height <= 0 {
      return Ok(());
    }
    let (width, height) = (patch.width as u32, patch.height as u32);
    // A patch that fits draws into the corner of the layer there is, so
    // patches alternating between sizes reallocate nothing once the layer
    // holds the larger; a layer far larger than its patches for a run of
    // frames is allocated again at the patch's size.
    let (fit, oversized) = super::repaint::patch_layer_fit(
      self.patch_layer.as_ref().map(|l| (l.width, l.height)),
      (width, height),
      self.patch_layer_oversized,
    );
    self.patch_layer_oversized = oversized;
    if let super::repaint::LayerFit::Allocate(layer_width, layer_height) = fit {
      if let Some(old) = self.patch_layer.take() {
        unsafe {
          glow::HasContext::delete_framebuffer(&self.gl, old.fbo);
          glow::HasContext::delete_texture(&self.gl, old.tex);
        }
      }
      let (tex, fbo) = crate::gl::create_layer_target(&self.gl, layer_width, layer_height, [0.0, 0.0, 0.0, 0.0])
        .map_err(|e| format!("patch layer {layer_width}x{layer_height}: {e}"))?;
      self.patch_layer = Some(LayerTarget { tex, fbo, width: layer_width, height: layer_height });
    }
    let layer = self.patch_layer.as_ref().expect("layer ensured above");
    // The layer's old pixels are dead: the resolve below writes every pixel
    // of its patch-sized corner (the in-tile copy's covering triangle and
    // the explicit blit both span the corner whole), and the copy into the
    // window samples the corner only (it is scissored to the patch). The
    // invalidate lets a tiler skip loading and storing the rest.
    if crate::gl::supports_invalidate(&self.gl) {
      unsafe {
        let prev_fbo = glow::HasContext::get_parameter_i32(&self.gl, glow::FRAMEBUFFER_BINDING);
        glow::HasContext::bind_framebuffer(&self.gl, glow::FRAMEBUFFER, Some(layer.fbo));
        glow::HasContext::invalidate_framebuffer(&self.gl, glow::FRAMEBUFFER, &[glow::COLOR_ATTACHMENT0]);
        glow::HasContext::bind_framebuffer(
          &self.gl,
          glow::FRAMEBUFFER,
          std::num::NonZeroU32::new(prev_fbo as u32).map(glow::NativeFramebuffer),
        );
      }
    }
    use crate::renderer::prelude::*;
    let mut moved = crate::renderer::DisplayListBuilder::new(None);
    moved.translate(-(patch.x as f32), -(patch.y as f32));
    moved.draw_display_list(dl, 1.0);
    let moved = moved.build().ok_or_else(|| "empty patch display list".to_string())?;
    let report = gl::render_display_list_to_layer(
      &self.gl,
      &mut self.renderer,
      &mut self.offscreen_rig,
      &moved,
      ISize::new(width as i64, height as i64),
      layer.fbo,
    )?;
    self.stats.note_draw(report);
    let program = ensure_copy_program(&self.gl, &mut self.copy_program)?;
    // The whole layer lands with its corner on the patch, 1:1; the scissor
    // keeps the copy to the patch itself.
    let origin = (patch.x, size.height as i32 - (patch.y + patch.height));
    let scissor = (origin.0, origin.1, patch.width, patch.height);
    let input = PassInput::d2("uSrc", layer.tex, None);
    crate::gl::copy_program_into_window(
      &self.gl,
      &program,
      window,
      origin,
      (layer.width, layer.height),
      scissor,
      &[input],
    );
    Ok(())
  }

  /// Apply a SetWindowShader command. A redeclaration with the same program
  /// keeps the retained layer and just adopts the new params/textures/vertex
  /// count (the per-frame params path); a different program releases the old
  /// state and starts fresh. None clears everything.
  pub(super) fn set_window_shader(&mut self, shader: Option<WindowShader>) {
    let Some(spec) = shader else {
      self.clear_window_shader();
      return;
    };
    if let Some(state) = &mut self.window_shader {
      if state.spec.program == spec.program {
        state.spec = spec;
        return;
      }
    }
    let Some(program) = self.programs.get(&spec.program) else {
      // The UI side validated against its mirror; a miss here means the
      // mirrors diverged. Keep whatever was active rather than flashing the
      // unshaded frame.
      log::warn!("[alloy] window shader: program {} not found", spec.program);
      return;
    };
    let program = program.clone();
    self.clear_window_shader();
    self.window_shader = Some(WindowShaderState { spec, program, layer: None, prev_layer: None });
    // Every frame under a shader redraws whole, but the ring records only
    // the tree's delta of each: a new program and its removal fold full
    // damage in, so no aged buffer keeps the other program's pixels.
    self.damage.fold(PresentDamage::Full);
  }

  /// Free the window shader state: the layer's GL objects die here (they were
  /// never adopted or registered), the program only if nothing else holds it.
  /// The back buffers hold shaded frames: full damage folds in.
  fn clear_window_shader(&mut self) {
    if let Some(state) = self.window_shader.take() {
      self.damage.fold(PresentDamage::Full);
      for layer in [state.layer, state.prev_layer].into_iter().flatten() {
        unsafe {
          glow::HasContext::delete_framebuffer(&self.gl, layer.fbo);
          glow::HasContext::delete_texture(&self.gl, layer.tex);
        }
      }
      release_program(&self.gl, state.program);
    }
  }
}

// The window rectangle an overlay is composited over.
fn overlay_rect(overlay: &crate::context::Overlay) -> DamageRect {
  DamageRect { x: overlay.x, y: overlay.y, width: overlay.width as i32, height: overlay.height as i32 }
}

/// The damage an overlay's new declaration folds in, from the rectangle
/// of the one installed (`old`, None before the first) and the new one's
/// (`new`, None for a removal): both. The overlay is blended over the
/// frame only where the frame redraws (`draw_overlay`), so its rectangle
/// is not in any frame's own damage; a declaration that arrives, changes
/// its figures, moves, resizes or leaves is a change of the pixels under
/// its old and its new rectangle, which the ring then carries to every
/// aged buffer. None when there is no overlay on either side.
pub(crate) fn overlay_repair(old: Option<DamageRect>, new: Option<DamageRect>) -> Option<PresentDamage> {
  match (old, new) {
    (None, None) => None,
    (Some(r), None) | (None, Some(r)) => Some(PresentDamage::Rect(r)),
    (Some(a), Some(b)) => Some(PresentDamage::Rect(a.union(b))),
  }
}
