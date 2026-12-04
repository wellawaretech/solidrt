---
title: Remove the orange column at the right edge of the Android camera texture
description: On the Android test tablet a back camera texture carried a 2-pixel orange column along its right edge, in the uploaded pixels; SDL's Android backend copies YUV_420_888 chroma as interleaved U,V from the U pointer, so on a V-first buffer the last V of each chroma row came from the row padding; ore mends that byte until SDL is fixed.
created: 2026-12-04
completed: 2026-12-04
---

# Remove the orange column at the right edge of the Android camera texture

## Symptom

On the Android test tablet, `createCamera({ facing: "back", width: 1280,
height: 720 })` gives a texture with an orange column along its
right edge. A plain `<texture src>` preview shows it. `readTexture` output
shows it too. Desktop cameras do not show it (not yet checked on other
Android devices).

`readTexture` reads the texture's own texels, so the column is in the
uploaded pixels. Sampling, filtering and the preview's layout are not the
cause.

## Where the pixels pass

1. SDL's Android camera backend hands a frame as an SDL surface (format,
   `w`, `h`, `pitch`, and the plane layout for a YUV format).
2. `ore::camera::Frame::rgba` (`ore/src/camera.rs`) converts a non-RGBA32
   frame with `SDL_ConvertPixels`, using the surface's own `w`, `h` and
   `pitch`, into tightly packed RGBA.
3. `upright_into` (`alloy/src/camera/producer.rs`) rotates and repacks
   by `frame.width()` and the pitch from step 2.
4. The upright frame uploads to the texture.

Orange is what a YUV to RGB conversion makes of a wrong chroma sample (a
low U with a high V) at mid luma. That points at the chroma plane, so the
likely suspects, in order:

- The chroma plane offset or pitch in SDL's surface for the Android
  `AImage` (an NV12/NV21 or YUV_420_888 frame whose row stride is wider
  than 1280, or whose UV plane does not start at `pitch * h`), so the last
  column reads chroma from the padding.
- A crop rectangle the camera reports that SDL does not apply, so the
  buffer is wider than 1280 and the last visible column is a padding
  column.
- `frame.width()` in step 3 differs from `surface.w` in step 2.

## What done looks like

- The right column of a 1280x720 back camera texture on the tablet matches
  its neighbour column (no colour step), in `readTexture` output.
- The fix sits where the fault is: in ore if our conversion call is wrong,
  or as an `upstream/` write-up of SDL's Android camera backend with an ore
  workaround that names it.
- A test in `ore/src/tests/camera.rs` or `alloy/src/tests/camera_upright.rs`
  covers the case, if the fault is in our code.

## First step

Log the delivered surface once on the tablet: format, `w`, `h`, `pitch`,
`frame.width()`, `frame.height()` and the rotation. Then dump the last
three columns of a few rows before and after `SDL_ConvertPixels`. That
tells whether the bad texel arrives from SDL or comes from our conversion
or repack. Try 640x480 and 1920x1080 too: a column that comes and goes
with the width is a stride or crop fault.

## Cause found (2026-12-04)

The raw dump settled it, and the column is 2 pixels wide, not one: SDL's
Android backend copies the `YUV_420_888` chroma as if it were interleaved
U,V from the U pointer, and this camera's buffer is V-first, so the last V
of every chroma row comes from the row padding (0). The surface pitch is
wider than the width at every size (640/1024, 1280/1536, 1920/2048), which
is why the colour is constant and not the scene's. Luma is correct; V = 0
at dark luma is what the conversion turns into orange. Our conversion and
repack were cleared: SDL_ConvertPixels on a synthetic NV12 frame is clean
on both its SSE and its C path.

Write-up and the proposed SDL fix:
[sdl-android-camera-yuv420-plane-layout](../upstream/sdl-android-camera-yuv420-plane-layout.md).
The ore workaround is `mend_last_chroma_column` in `ore/src/camera.rs`,
with tests in `ore/src/tests/camera.rs`.

## Result

On the tablet, the back camera texture read back at 640x480, 1280x720 and
1920x1080 has no colour step at its right edge: the mean step between the
last columns is 0.0 to 0.1 (summed over R, G and B), where it was about
345 before.

Not fixed here, on purpose: on a V-first buffer every V is still one
chroma sample (2 pixels) late, which is not visible, and planar or cropped
buffers are not handled. Both belong to the SDL fix, tracked in the
upstream write-up.
