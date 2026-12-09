---
title: Read the texture-fill and prescaled mask-blur changes on every device
description: Two anvil changes of 2026-12-09 (5b6629a9, 15eaa3b0) run on every platform but were read on the Adreno 610 tablet only. Diff the reference set on the desktop, read the TV and Windows, then the Pixel 7; two costs on the tablet stay open (the layer flush beside per-frame shader textures, the analytic shadow's fill cost).
created: 2026-12-09
---

# Read the texture-fill and prescaled mask-blur changes on every device

A window drawn from a few window-sized textures, an additive overlay and a
card with a soft path shadow ran at a quarter to half its earlier frame rate
on the Adreno 610 tablet after the move to anvil. Two changes fixed most of
it. Both live in anvil's shared draw path, so they apply on every platform,
but only the tablet has read them.

## The two changes

- **5b6629a9, texture fills.** An unstroked texture quad of at least
  `FILL_FOLD_AREA` device pixels draws through the layer program (the lean
  composite program) instead of the shape program (walk.rs `texture_fill`,
  the `Texture` batch class). It applies under every blend mode that keeps
  the destination at a zero source. Smaller texture quads batch as before.
  - Pixels: the same by construction. `alloy/tests/texture_paint.rs` draws
    its cases at 1x and at 4x, and the 4x pass takes the new program.
  - Tablet: five full-window texture quads went from 43 to 20 ms of GPU a
    frame.
- **15eaa3b0, prescaled mask blur.** A mask-blurred op that draws through a
  layer (a path, an oval, a line, a stroked rect: walk.rs `masked`) draws
  its layer at 1/2^L of device scale, L the blur's halvings. Its blur then
  runs at sigma / 2^L with no halvings. `Layer::drawn` is the storage grid;
  `Layer::rect` stays the composite's device footprint.
  - L is capped so the op's narrowest device feature stays at least
    `PRESCALE_STROKE_MIN` (strokes, lines) or `PRESCALE_FILL_MIN` (fills)
    grid pixels. The feature is measured under the map's Jacobian at the
    box's corners and cut to the clip.
  - Image-sourced ops are never prescaled.
  - Pixels: they change slightly on every device. On a grid-aligned box the
    result is identical to before. Off the grid it is within one level of
    the analytic shadow along a row (`alloy/tests/mask_blur.rs`). Rect and
    rounded-rect shadows (the analytic shadow program) do not change.

## What applies from the register

Read [gpu-driver-faults](../notes/gpu-driver-faults.md) first. No new GL
path came in: the same layer pool, atlas, passes and composites run at
smaller sizes. These entries were checked and still apply:

- The Adreno 610 flush after the layers drawn ahead. Removing it was tried
  on 2026-12-09 and the fade route stuttered, so the flush stays.
- The explicit-resolve scissor (`LayerPool::finish`): Windows and macOS
  take that path.
- The multisampled-storage rejection latch.
- The clear of every new or reused target.

## Done looks like

1. **Desktop reference set.** Render the settling reference set on Linux
   with a client built before 5b6629a9 and one built at 15eaa3b0, and diff
   them per entry.
   - The set: `sol render --settle` of hello-world (`--project`), every
     packages/core and packages/components example (`--file`), and the
     shadow probes in probes/. Entries that never settle (gpu-*, shaders,
     frame-animation, gamepad) fall outside it.
   - The diff: alloy's `png_diff` example.
   - Render the baseline twice first, to see the noise.
   - Explain every difference: only path, oval or line shadows and glows
     should move.
2. **The TV (Mali-T860, armeabi-v7a).** This is the most fragile GPU, and
   it has a fixed cost per layer pass.
   - Read the probe below in full, and with `shadow=0` and `overlay=0`.
   - Read the effects bench (`probes/stage6-effects-bench.tsx`): route=fade
     and route=shadow at 12 cards.
   - The maintainer looks at the path shadow (soft, not blocky), at the
     full-window textures, and at the fade route's sweeping bar (it must
     move smoothly).
3. **Windows through ANGLE** (`ssh evelien`, setup in the own-renderer
   Findings). Layers resolve explicitly there. Read the same probe and
   bench in a window, and the maintainer looks at them.
4. **The Pixel 7.** The same reads, at lower risk.
5. **macOS.** Fold it into [macos-renderer-read](macos-renderer-read.md).
6. Record what the reads find in the register and here.

## The probe

`probes/window-composite-bench.tsx` is gitignored and local to the
maintainer's checkout. It builds the scene from neutral parts, back to
front:

- a 256x256 shader texture stretched over the window;
- a window-sized shader texture at 1.5x, re-rendered every frame;
- a gradient header with two text rows;
- a 384x384 shader texture over everything with `blendMode="plus"`;
- a 700x500 card holding a path outline with `shadow={{ y: 18, blur: 60 }}`.

Every part has a switch, `<part>=0`, for `backdrop`, `view`, `hud`,
`overlay`, `card`, `shadow`, `path` and `anim`. `blur=<r>` sets the shadow's
blur. `stack=<n> kind=texture|fill|rounded` adds n window-sized quads.

`probes/window-composite-bench-tablet.sh <tag> [probe args...]` (also
gitignored) takes one tablet read: adb reverse, a server-only dev server,
`am start` of the dev player, and two `/stats?window=5000` reads into
`$BENCH_OUT`. The figures below are `fps` and
`window.gpuFrameExecMsPerFrame` from the second read. For the TV, use the
host's LAN address instead of adb reverse.

## Tablet baseline (SM-T500, Adreno 610, 2000x1200)

| read | before | after both |
|---|---|---|
| full scene | 23 fps, 43 ms GPU | 36 fps, 26 ms |
| card alone | 39 fps | 58 fps |
| without the card | 30 fps | 58 fps |

## Still open on the tablet

- **The flush beside per-frame shader textures.** The path shadow still
  costs about 9 ms a frame in the full scene. About 6.5 ms of that is the
  flush before the window's pass: a measurement build without it ran the
  scene at 45 fps. On the fade bench the same flush costs nothing and keeps
  the pacing. The scenes differ in the shader textures re-rendered every
  frame, which submit their own GPU passes before anvil's frame. Why the
  flush is expensive next to them is not known.
- **The analytic shadow's fill cost.** A rounded-rect card of the same size
  with the same shadow costs about 6.5 ms a frame (full scene 54 fps to
  40). That is the shadow program over a card-sized quad inflated by its
  reach.
- **Keeping the blurred shadow between frames.** A static card would then
  draw no layer and no flush at all. This helps only while nothing about
  the shadow changes.

## The next step, and the order

The work was planned in three steps: texture fills (done), the prescaled
mask (done), and keeping the blurred shadow between frames (step 3). Step 3
was the fallback in case step 2 did not remove enough. The measurements
change the order:

1. **Find out why the flush is expensive beside per-frame shader
   textures.** Do this first: it is the larger cost, and it hits every
   layer drawn ahead in such a frame, not only a shadow.
   - Use the probe on the tablet. Compare `anim=0` (the view texture no
     longer re-renders each frame; the backdrop animates instead), the
     overlay on and off, and a measurement build without the flush.
   - Look at where in the frame the shader textures' passes are submitted
     and what the flush splits.
   - The fade bench is the guard: without the flush it missed presents
     and its bar stuttered, and the maintainer saw it.
   - Any change to the flush is a driver workaround. Record it in the
     register, and the maintainer looks at the fade bench and this probe
     on the tablet before it lands.
2. **Then decide on step 3, the shadow kept between frames.** The
   composite would sample last frame's image while the path, its map, the
   blur and the color are unchanged. A static card would draw no layer and
   no flush at all. It does nothing for an animated shadow, and it adds a
   cache with invalidation. Do it only if the flush work leaves a static
   shadow costing too much.
3. **The analytic shadow's fill cost** comes after both. It is a separate
   program (exec.rs `SHADOW_FRAGMENT`) and a separate measurement.

The device reads under "Done looks like" do not wait for this: they check
the two landed changes and can run first.
