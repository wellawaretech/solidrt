---
title: Large images - upload at the size drawn, with a priority and a cancel, and a filter for minified draws
description: A 2D image uploads whole and at full resolution through the UI thread's command channel, with no downscale, no priority and no cancel, and anvil samples level 0 bilinear only, so a photo drawn at a third of its size shimmers under motion; give the upload a target size, an order and a way out, and drawn textures a minification filter.
created: 2026-12-23
---

# Large images - upload at the size drawn, with a priority and a cancel, and a filter for minified draws

From the crate reviews of 2026-12-10 in [okf/review/](../review/): alloy
Missing 6, anvil Missing 2 (the mipmap half) and recommendation 6. Filed by
the triage of 2026-12-23. The tile modes of the same anvil entry are
[texture-tile-mode](texture-tile-mode.md); the per-frame copies of live
producers are [texture-upload-leases](texture-upload-leases.md); the
queue's bound is [reload-drain-raster-queue](reload-drain-raster-queue.md).

## Problem

- The upload of a decoded image is whole and synchronous into a
  `RasterCmd`. A gallery of photos on a phone uploads every image at full
  resolution through the UI thread's channel, with no downscale, no
  priority and no cancel (the review's reading; the upload path is to be
  re-read at the plan).
- anvil's samplers are single-level, bilinear at level 0
  (`anvil/src/renderer/exec.rs`). A texture drawn well below its size
  aliases, and shimmers when it moves.

## Prior art

Flutter's `cacheWidth`/`cacheHeight` (decode at the drawn size) and its
image cache priorities, Android's `inSampleSize` and Glide's request
cancel on recycle, Skia's `SkSamplingOptions` with mipmaps, Chrome's
decode-to-scale for JPEG.

## What it involves

- A target size on the image request, so the decode (forge) answers a
  texture no larger than what is drawn times the device scale. Where the
  decoder can scale while it decodes (JPEG can, by its format), use that
  instead of a resize after.
- An order for pending uploads (in view before out of view) and a cancel
  when the element leaves the tree before its upload starts.
- A mip chain for textures drawn minified: generated at upload
  (`glGenerateMipmap`) under a named size threshold, and a trilinear
  sampler in anvil for those. Read
  [gpu-driver-faults](../notes/gpu-driver-faults.md) first.

## Done looks like

- An image element with a known box uploads at that size, and says in
  `/gpu` what it holds.
- Scrolling a long list of large images uploads the visible ones first and
  none that left before their turn.
- A texture drawn at a third of its size is stable under a slow pan
  (a frame check against a supersampled reference).
- Release measurements before and after on the low-end device: upload
  bytes and frame time while the list scrolls.
