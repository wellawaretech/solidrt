---
title: Zero-copy texture upload leases
description: Measure first: the per-frame copies (the UI-thread copy into the command plus the raster copy into staging) for a 720p video in a UI, the camera and a per-frame 720p updateTexture on the TV and the tablet; build the producer lease for any producer over 10 percent of the frame, otherwise close with the numbers.
created: 2026-09-12
---

# Zero-copy texture upload leases

## Next: measure first (2026-12-19)

The section below holds the outcome of the 2026-12-19 review of the parked items, as the maintainer accepted it. Where it and the older text disagree, it wins. This is an engine: the item is decided on its merits, not on demand (GUARDRAILS.md section 1).

Its urgent consumer left when fullscreen video moved to punch-through. The item
also misses a copy: `update_texture` copies the upload into the command on the
UI thread (alloy/src/context/texture.rs) before the raster thread copies it
into the mapped buffer, so a wasm or JS framebuffer upload costs two copies on
our side. It also absorbs the wasm-framebuffer trigger of the closed
gpu-stream-buffers item.

Measure:
- The release client on the TV and the SM-T500.
- Three producers: a 720p VP9 clip in a UI node (the texture player); the
  camera at its default size on the tablet; a JS `updateTexture` of 1280x720
  RGBA8 every frame (a wasm-shaped producer).
- Per frame: the UI-thread copy, the raster memcpy into staging, map and unmap,
  the upload (the raster phase trace at debug).

Decision rule: build the lease for a producer whose copies (UI side plus raster
side) exceed 10 percent of the frame period on either device (2 ms at 50 Hz);
close the item with the numbers otherwise. If built, `updateTexture` gets the
guest-facing begin and end pair.


Split out of [[texture-upload-staging]], whose stages 1+2 landed in August
and whose stage 3 was deferred until measured necessary. It was measured
necessary on 2026-09-11 and the GL half of it is now done; this item is the
rest.

## What landed (2026-09-11)

`alloy/src/gl/staging.rs`: a ring of three pixel-unpack buffers that
per-frame uploads above 256 KiB stage through - map, memcpy, unmap, then a
`glTexSubImage2D` whose source is GPU memory.

Measured on the Philips TV, per 1 MB plane:

| | direct | staged |
|---|---|---|
| total | 13.4 ms | 4.3 ms |
| of which the GL upload | 13.4 ms | 0.5 ms |
| of which our memcpy | - | 2.8 ms |
| of which map + unmap | - | 1.0 ms |

Per 1080p NV12 frame (two planes) that is 27.5 ms of raster thread down to
10.4 ms. The driver's copy out of client memory was the entire cost; it
moves at ~78 MB/s there, while a memcpy into mapped storage moves at ~530
MB/s and the DMA upload is effectively free.

Map flags make no difference on this driver: invalidate-buffer,
invalidate-range and plain reuse all measured within noise of each other
(map ~0.3 ms, copy identical), so the ring keeps the flag that states the
intent.

## Scope changed 2026-09-12

The case that made this measured-necessary was fullscreen 1080p video on
the TV, and that case left: fullscreen playback goes to
[[android-video-punch-through]], which uploads nothing. What remains is
camera frames (`alloy/src/camera/mod.rs` uploads through the same path), the
JS `updateTexture` API, and the original wasm/JS motivation below - all
real, none of them yet measured against a budget the way video was. Worth
re-checking who the consumer is before building this, rather than
inheriting video's urgency. The numbers above stay valid; they are facts
about the upload path, not about video.

## What is left

The ~2.8 ms per plane we still spend copying is on the raster thread, and
it is a copy of bytes the producer had just finished writing somewhere
else. The original design: leases flowing caller -> player -> decode
worker, so the decoder's stride-repack writes directly into GPU-visible
staging and the raster side becomes unmap + upload.

- alloy: a `Send` lease over the mapped range, with map/unmap staying on
  sol-raster (the GL contract), plus the command shape that returns a
  lease and the one that consumes it.
- forge: `VideoDecoder` gains decode-into-borrowed-buffer, still
  engine-free - a plain `&mut [u8]` destination instead of a returned
  `Vec`.
- flux: request a lease, hand it to the player, hand it back filled.

Worth ~5.6 ms per 1080p frame on the TV, on the thread that is the
bottleneck. Note this alone does not make 1080p fit the TV's 20 ms budget:
the window draw is 11-13.5 ms of the same budget and that is
[[live-texture-content-damage]], which is the larger item.

Stage 4 of the original note also rides this machinery: the JS
`beginTextureUpload` / `endTextureUpload` pair for a guest (wasm or JS)
rendering straight into memory the GPU path reads.

## Done looks like

A 1080p video frame costs the raster thread the unmap and the upload only,
with no per-frame copy on it, and `cmd_micros` at 1080p is within a few ms
of the 360p figure.

Related: [[texture-upload-staging]], [[video-playback]],
[[live-texture-content-damage]], [[flux-wasm-memory-access]].
