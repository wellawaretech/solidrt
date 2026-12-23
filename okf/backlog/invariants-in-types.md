---
title: Invariants live in types - thread affinity, surface lifetimes, handles across a context loss
description: alloy marks Rc and RefCell holders Send and Sync on a thread convention nothing checks and keeps two per-process GL statics, ore's GlSurface is Send over raw pointers with no tie to its window and a failed recreate leaves every later call to panic, ore leaks a render closure per audio open, and anvil binds texture and paint-shader names with no check that the drawing renderer made them; make the types carry each invariant.
created: 2026-12-19
---

# Invariants live in types - thread affinity, surface lifetimes, handles across a context loss

The rule: GUARDRAILS.md section 2, "Invariants live in types, not
comments". Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/), cited as review and defect number; spot-checked
on 2026-12-19.

## Findings

1. **`unsafe impl Send/Sync` by convention** (alloy 4). `Context` (over
   `Rc<UniformTable>` and `RefCell` maps), `PlatformContext` (over a
   `RefCell<WordCache>` holding `Rc`), `RenderTree`, `InputState` and the
   headless EGL holder are marked `Send` or `Sync` because only the UI
   thread touches them. The glyph worker and the sort worker already run
   on other threads; a future call from one of them is a data race the
   compiler accepts.
2. **Per-process GL statics** (alloy 12). `MSRTT` and `WINDOW_SAMPLES`
   (`alloy/src/gl/rig.rs`) are probed once per process and kept across a
   recovery, and two `transmute`s there carry no type annotation.
3. **`GlSurface` is `Send` with no lifetime tie** (ore 5). The surface
   holds the raw window and context; `recreate_gl` destroys the old window
   and hands out a new surface, so a stale surface on the raster thread
   points at freed memory. A failed `recreate_gl` leaves `window: None`,
   and every later call panics through `expect(WINDOW_HELD)`.
4. **A render closure leaked per audio open** (ore 4). `Playback::open`
   leaks an `Arc<Inner>` "for the process"; forge opens a device per
   engine, so every reload leaks one, plus what the mixer's closure
   captured. `SDL_DestroyAudioStream` already waits for a running callback,
   so the Arc can be reclaimed after it.
5. **Handles with no renderer identity** (anvil 3). A mesh checks which
   renderer owns its buffers; a `Texture` and a `PaintShader` hold a raw
   GL name and bind it unchecked. After a context loss a retained list
   binds a name that is invalid on the new context, or that names an
   unrelated texture: a black quad or the wrong image.
   `PendingPaintShader`, added after the review (64794951,
   `anvil/src/renderer.rs`), is the same class: plain GL names with no
   renderer identity, never deleted on drop, correct only by its doc
   comment ("every one is finished, or dropped with the context it was
   issued on"). alloy keeps that rule today; the type does not.

## Done looks like

- `Context` and the other UI-thread holders are `!Send`, behind a
  thread-checked handle, with the genuinely shared parts (`RasterSender`,
  `RasterStats`, the frame latch, the wake) in an `Arc` of `Send + Sync`
  state. No `unsafe impl Send` stands on a comment alone.
- The GL probe results live on the context, not in statics.
- A `GlSurface` cannot outlive its window (a generation checked by
  `make_current` and `swap`, or a shared owner), and a failed
  `recreate_gl` returns a typed error and keeps the old window.
- `Playback::drop` reclaims the closure after the stream is destroyed.
- anvil compares a texture's and a paint shader's queue with the drawing
  renderer's, as `gpu_slot` does, and skips the draw with one warning on a
  mismatch. A pending paint shader carries the same identity: a finish on
  another renderer is refused, and a drop on a live context deletes its
  names.
- Tests: a stale surface after a recreate, a stale texture after a
  simulated context loss, and repeated audio opens with no growth.
