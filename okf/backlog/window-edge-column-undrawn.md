---
title: The last pixel column of the window is not drawn where the surface is not a whole number of points wide
description: On the SM-T500 (2000 px wide at display scale 1.5) the rightmost column of the glass is black under every app - alloy derives the surface size by truncating the integer logical size times the scale (1333 x 1.5 = 1999), so the renderer's target and viewport are one column short of the surface, and the logical width itself (1333 pt) is half a device pixel short of it.
created: 2026-12-23
---

# The last pixel column of the window is not drawn

## Symptom

On the SM-T500 (window surface 2000 x 1092 px, display scale 1.5) the
rightmost pixel column of the app's surface, x 1999 over its full height,
is black (0,0,0) under a window whose background fills it, on every
client read (a `screencap` of the glass; the renderer's own offscreen
target, read through `/snapshot` at 2000 px wide, holds the background
color in that column). Found in the picture check of
[scroll-content-read](../notes/scroll-content-read.md), where a change of
what the frame's clear wrote made the column visible.

Any display whose pixel width or height is not a whole number of logical
points has it: 2000 / 1.5 is 1333.33.

## Cause

Two losses of the same fraction:

- `alloy/src/app.rs`, `apply_main_thread_effects`: on a `Resize` event the
  surface size the raster thread draws at is `(size.width as f32 *
  display_scale) as u32`, from the integer logical size: 1333 x 1.5 =
  1999.5, cut to 1999. The renderer's target and viewport are then 1999 px
  wide on a 2000 px surface, and no draw reaches the last column; it keeps
  the transparent black of the frame's first clear. `recover_gl` in the
  same file reads `window.size_in_pixels()` instead, so after a context
  recovery the size is the surface's.
- The logical size is whole points (ore's window contract, from SDL): 1333
  pt is 1999.5 px, so a root box laid out at the logical size ends half a
  device pixel before the surface's edge even when the target is right.
  With the first loss fixed alone, the last column is half covered.

## Done looks like

- On the SM-T500 the window background reaches the last pixel column of
  the glass (a `screencap` reads the background color at x 1999), and the
  window tap, `/snapshot` of the window root and the glass agree on the
  window's pixel size.
- The renderer's target is the surface's pixel size on every platform,
  read from the window, never recomputed from the logical size.
- A test covers a surface whose pixel size is not a whole number of
  points (the headless window at a fractional scale).

## What it involves

`alloy/src/app.rs` (the resize path, beside `recover_gl`), the stepped
loop's own publish of the size (`stepped.rs`), and a decision on the
logical size: whether the window's logical size the tree lays out at is
the pixel size over the scale as a float (1333.33), with the root box
snapped to the surface, or stays whole points with the root box grown to
the surface. Prior art: a browser's layout viewport is fractional CSS
pixels at a fractional device pixel ratio, and its root background covers
the canvas whatever the viewport's box. Hit testing, the safe area and
the pointer coordinates are in logical points and follow the choice.

While this is open, the renderer's clear fold
(`anvil/src/renderer/walk.rs`, `clear_color`) clears under a scissor
that is one column short of the surface on such a display. On the
SM-T500 an empty scroller then reads 3.2 ms of GPU busy time per frame,
where the same clear with no scissor read 2.2 and the background drawn
as a rect 8.0 ([scroll-content-read](../notes/scroll-content-read.md)).
