---
title: anvil on tiled GPUs - the window's sample count, buffer deletion, double clears, instance and uniform traffic
description: anvil reads GL_SAMPLES on the window framebuffer where Adreno reports none, deletes mesh buffers while the previous frame may still read them on Mali, walks into the dropped-clear-across-invalidate pattern, uploads a 192-byte instance per glyph, sets a frame uniform on thirteen programs at every frame switch, and evicts path meshes first-in-first-out; fix each, with tablet and TV reads.
created: 2026-12-19
---

# anvil on tiled GPUs - the window's sample count, buffer deletion, double clears, instance and uniform traffic

Read [okf/notes/gpu-driver-faults.md](../notes/gpu-driver-faults.md)
first; three findings are its entries. Findings from the anvil review of
2026-12-10 ([okf/review/anvil.md](../review/anvil.md)), cited by defect
number; spot-checked on 2026-12-19.

## Findings

1. **The layer sample count comes from `GL_SAMPLES` on FBO 0** (1,
   medium). `exec.rs` queries `glow::SAMPLES` with the target bound. On
   Android alloy hands anvil the window framebuffer, where Adreno reports
   no sample buffers on a multisampled window (the register's msaa find).
   alloy answers that with `window_samples`; anvil cannot see EGL and
   guesses. A faded group of cards draws single-sampled inside a 4x
   window: edges inside the group alias, and the switch shows on a fade.
2. **Mesh buffers deleted at the start of the next draw** (4).
   `reclaim` runs `glDeleteBuffers` before the draw's own work, while the
   previous frame's mesh draw can still be in flight on a tiler; the
   register lists Mali going wrong on a buffer deleted in flight.
3. **Two clears across an invalidate, same value** (5). `LayerPool::finish`
   invalidates after the resolve and the next pass clears the reused
   storage to the same transparent black: the register's "clear dropped
   across an invalidate" shape on Mali and older Adreno. Nothing guards it.
4. **One 192-byte instance for every kind** (6). A glyph uses six of
   twelve vec4s; 10,000 glyphs upload 1.9 MB per draw through
   `STREAM_DRAW`, bandwidth the TV does not have.
5. **`uFrag` set on thirteen programs at every frame switch** (7).
   `set_frame` binds every program for a two-float uniform at each
   `Open`, `AtlasBegin`, `Target` and dirty `Composite`: about 800 binds a
   frame for thirty backdrop panes.
6. **Path meshes evicted first-in-first-out, four entries** (8). A path
   under a zoom that crosses three buckets per second retessellates every
   frame; `RampTable` already evicts by last use.

## Done looks like

- `contract::Target` carries the sample count; alloy fills it from
  `window_samples` for FBO 0 and from the rig otherwise; the `GL_SAMPLES`
  query is gone. Read on the tablet: a faded group over a line grid has
  the same edges inside and out.
- `Freed::Buffers` waits two draws (or a fence) before deletion. Read on
  the TV with paths mounting and unmounting.
- The double-clear check from the register runs on the TV and the tablet.
  Its entry moves to "Our finds" either way, with a workaround if it shows.
- Glyphs draw from a smaller instance layout, and `uFrag` comes from one
  uniform buffer or is set only on the next batch's program. The TV's
  text and backdrop routes are read before and after.
- Path meshes evict by last use.
- Each workaround names its register entry in code.
