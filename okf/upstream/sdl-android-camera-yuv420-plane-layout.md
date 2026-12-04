---
title: SDL's Android camera backend copies YUV_420_888 chroma as if it were interleaved U,V
description: ANDROIDCAMERA_AcquireFrame turns a YUV_420_888 AImage into NV12 by memcpy'ing the U plane as an interleaved U,V stream, never reading the pixel stride, the plane order or the crop rect; on a V-first buffer the last V of every chroma row comes from the row padding, which paints a 2-pixel orange column along the frame's right edge.
project: SDL (github.com/libsdl-org/SDL)
versions: SDL 3.4.18 and 3.4.22; the function is identical in both and on main as of 2026-12-04
status: unfiled
link:
created: 2026-12-04
---

# SDL's Android camera backend copies YUV_420_888 chroma as if it were interleaved U,V

## Symptom

On an Android tablet the back camera's frames carry a 2-pixel column of
the wrong colour (orange over dark areas) along their right edge. It does
not depend on the scene, it shows at every capture size tried (640x480,
1280x720, 1920x1080), and it is absent in the frame's last two rows. The
column is in the pixels SDL hands out: the raw surface bytes show it before
any conversion of ours.

## The measured bytes

The surface SDL returns from `SDL_AcquireCameraFrame`: format NV12,
rotation 0, and a row pitch wider than the width.

| w    | pitch |
| ---- | ----- |
| 640  | 1024  |
| 1280 | 1536  |
| 1920 | 2048  |

The luma plane is correct everywhere. The interleaved chroma plane starts
at `pitch * h`, with the same pitch. In a uniformly grey scene it reads 128
(neutral) in every byte below `w`, except byte `w - 1` of every chroma row,
which is 0. Bytes `w..pitch` of each row are 0 (padding). In the last
chroma row byte `w - 1` is whatever the fresh allocation held (128 in the
dump): nothing wrote it.

Byte `w - 1` is the V of the row's last U,V pair, which covers the last two
pixel columns. V = 0 against U = 128 is strongly negative red-difference,
and after the clamp in the YUV to RGB conversion it shows as orange.

## Cause

`src/camera/android/SDL_camera_android.c`, `ANDROIDCAMERA_AcquireFrame`
(line 299 in 3.4.22). `AIMAGE_FORMAT_YUV_420_888` is mapped to
`SDL_PIXELFORMAT_NV12` (lines 261 and 283). The copy then makes four
assumptions that `YUV_420_888` does not promise:

1. **Pixel stride and plane order (lines 327-329, 358-363).** With three
   planes and NV12 it drops plane 2 ("treat the interleaved planes as
   one") and memcpy's plane 1, the U plane, as the whole interleaved
   chroma. That is right only when the chroma pixel stride is 2 and U
   comes first (U pointer + 1 == V pointer). It never calls
   `AImage_getPlanePixelStride` and never compares the U and V pointers.
   This camera's buffer is V-first (V,U,V,U; the U pointer is the V
   pointer + 1), so reading from U yields `U0 V1 U1 V2 ...`: every pair's
   V is the next pair's, and the last pair of each row takes its V from
   byte `w` of the V row, which is padding. On a fully planar buffer
   (pixel stride 1) the copy is wrong everywhere.
2. **One byte short in the last row (lines 338, 356, 363).** It copies
   `SDL_min(expected, datalen)`. A V-first U plane ends one byte before
   the V plane does, so its `datalen` is one byte short of a full
   interleaved plane, and the last V of the last row is never written. It
   keeps whatever `SDL_aligned_alloc` (line 343) left there.
3. **Chroma row stride only asserted (lines 360-362).** The chroma row
   stride is read and checked with `SDL_assert(row_stride ==
   frame->pitch)`, which is compiled out of a release build. A camera with
   a different chroma row stride would be copied with the wrong one.
4. **Crop ignored.** `AImage_getCropRect` is never called. A buffer whose
   visible area is smaller than its width and height would show its
   padding or its border as image.

## Proposed fix

Copy the chroma row by row, using each plane's own row stride and pixel
stride, instead of one memcpy. Keep the existing whole-plane memcpy for the
RGB formats, and keep NV12 as the reported format: the format is fixed at
enumeration (`format_android_to_sdl`) and the conversion is chosen at open
(`SDL_camera.c`), while the U/V order is only known per image and
`YUV_420_888` does not guarantee one. Reporting NV21 would hard-code one
vendor layout and break U-first and planar devices.

```c
static inline void InterleaveUV(Uint8 *dst, const Uint8 *u, const Uint8 *v, int cw, int ps)
{
    for (int x = 0; x < cw; x++) {
        dst[2 * x] = u[x * ps];
        dst[2 * x + 1] = v[x * ps];
    }
}

/* in AcquireFrame, for device->spec.format == NV12 && num_planes == 3 */
const int w = frame->w, h = frame->h, cw = (w + 1) / 2, ch = (h + 1) / 2;
int32_t ystride, ustride, vstride, ups, vps, ylen, ulen, vlen;
uint8_t *y, *u, *v;
/* read all of the above; any call != AMEDIA_OK: delete the image, return SDL_CAMERA_FRAME_SKIP */
const int uvpitch = 2 * ((ystride + 1) / 2);              /* what GetYUVPlanes in SDL_yuv.c expects */
const int32_t ylast = (h - 1) * ystride + w;              /* bytes the luma plane must hold */
const int32_t uvlast = (ch - 1) * ustride + (cw - 1) * ups + 1;
if (ups != vps || ustride != vstride || ylen < ylast || ulen < uvlast || vlen < uvlast) {
    /* delete the image, return SDL_CAMERA_FRAME_SKIP */
}
frame->pitch = ystride;
frame->pixels = SDL_aligned_alloc(SDL_GetSIMDAlignment(), (size_t)ystride * h + (size_t)uvpitch * ch);
SDL_memcpy(frame->pixels, y, SDL_min(ystride * h, ylen));
Uint8 *dst = (Uint8 *)frame->pixels + (size_t)ystride * h;
for (int r = 0; r < ch; r++, dst += uvpitch, u += ustride, v += vstride) {
    if (ups == 2) {
        InterleaveUV(dst, u, v, cw, 2);    /* a constant stride vectorises */
    } else if (ups == 1) {
        InterleaveUV(dst, u, v, cw, 1);
    } else {
        InterleaveUV(dst, u, v, cw, ups);
    }
}
```

Notes on the sketch:

- It is correct for V-first, U-first and fully planar (pixel stride 1)
  buffers alike, and odd widths and heights. The highest byte it reads is
  `(ch - 1) * ustride + (cw - 1) * ups`, which fits the one-byte-short
  `datalen` of a semi-planar plane, so it never reads padding or past a
  plane. Planar chroma (pixel stride 1, chroma row stride about half the
  luma one) is common on the Android emulator; the current code is wrong
  everywhere on it.
- The `AImage_getPlane*` results are checked once per frame; today they
  are not checked at all.
- Destination chroma rows are `uvpitch` apart, what SDL's NV12 reader
  expects. The current buffer size, `frame->pitch * (frame->h + 1) / 2`
  (lines 340 and 357), parses as `(pitch * (h + 1)) / 2`: half a row too
  much for an even `h`, and the wrong layout for an odd luma stride.
- The `SDL_assert` on the chroma row stride (line 362) goes; it is false
  for planar buffers anyway.
- Branching on the pixel stride and passing it as a constant lets clang
  vectorise the loop for aarch64 and armv7 (`ld1` with `st2` for stride
  2, `st2` for stride 1). With a stride known only at run time it stays
  scalar for stride 2. A separate memcpy path for U-first buffers saves
  little over the vectorised loop and has a trap: the last row needs
  `2 * cw` bytes, but the U plane's `datalen` covers `2 * cw - 1`.
- The destination's chroma padding (`2 * cw .. uvpitch`) stays unwritten.
  The converter never reads it, but without a conversion the app gets the
  buffer as it is; a tight pitch or a fill with 128 avoids handing out
  uninitialised bytes. A tight luma copy (`frame->pitch = w`, row by row)
  would also cut the luma bytes copied, but is a larger change than the
  fix needs.

Cost: the copy runs under the device lock on the image reader's callback
thread; the conversion runs after the lock is released. The chroma step
touches about 0.9 MB per frame at 1280x720 (read plus write, no padding)
against 0.55 MB for today's memcpy, and about 2.1 MB against 1.1 MB at
1920x1080. On a desktop core the scalar loop measured 0.09 ms (720p) and
0.20 ms (1080p). Scaled to a mid-range ARM core that is an estimate of
0.4 to 0.6 ms (720p) and 1.0 to 1.4 ms (1080p) scalar, and about the cost
of today's memcpy vectorised: well under 5% of the NV12 to RGBA
conversion that follows, which has no NEON path in `SDL_yuv.c` and runs
scalar on ARM.

Crop (`AImage_getCropRect`) is a follow-up: the surface `w` and `h` come
from the spec at open, and `AcquireFrame` can only set `pixels` and
`pitch`. For camera `YUV_420_888` the crop is normally the full image. At
most, skip the frame when `AImage_getWidth`/`AImage_getHeight` differ from
`frame->w`/`frame->h`.

## Our workaround

`ore/src/camera.rs`, `mend_last_chroma_column`, called from `Frame::rgba`
on Android for an NV12 frame before `SDL_ConvertPixels`. It sets the last
V of every chroma row to the V of the pair before it. That hides the
column on a V-first buffer. On a U-first buffer it repeats one real edge
sample, which is invisible, so it needs no plane-order detection. It
writes into the per-frame copy SDL allocated in `AcquireFrame` and frees
at release. It does not fix the one-pair shift of every V on a V-first
buffer (each pair's V is its right neighbour's, half a chroma sample off),
which is not visible in practice, nor a planar or cropped buffer. Remove
it once a fixed SDL is in our tree.
