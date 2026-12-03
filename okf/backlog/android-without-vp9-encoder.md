---
title: Record on Android devices that have no VP9 encoder
description: On a slow-cpu Android device the platform hides its software VP9 encoder (`variant="!slow-cpu"`), so `record()` rejects with "no video/x-vnd.on2.vp9 encoder" while `Flux.capabilities` lists "video-encode"; report the fact as `Flux.availability("video-encode")`, measure the platform VP8 encoder on such a device, and decide on VP8 as a second codec in the player contract.
created: 2026-12-03
---

# Record on Android devices that have no VP9 encoder

## Symptom

On the SM-T500 tablet (Snapdragon 662, Android 12),
`record({ video: { texture } }, {})` rejects with:

```
record: no VP9 encoder takes a planar or semi-planar input: no video/x-vnd.on2.vp9 encoder on this device
```

`Flux.capabilities` lists "video-encode" (a build fact), so an app finds
out only by calling `record()`. The error text is also wrong:
`MediaCodec::from_encoder_type` returned None
(`forge/src/video/mediacodec/encode.rs`, `configure`), so no colour
format was ever tried. The "takes a planar or semi-planar input" prefix
comes from the colour-format loop that wraps the creation.

## What the device has

Read on 2026-12-03 with `adb shell dumpsys media.player` and the codec
XML files:

- **Hardware video encoders:** H.264 and HEVC (Qualcomm) only. No
  hardware VP8, VP9 or AV1.
- **The listed software video encoders:** VP8 (`c2.android.vp8.encoder`,
  alias `OMX.google.vp8.encoder`), H.264, HEVC, MPEG-4, H.263. No VP9
  encoder appears under `video/x-vnd.on2.vp9`, only decoders.
- **The VP9 software encoder is installed, but hidden.** The updatable
  media APEX holds `libcodec2_soft_vp9enc.so` and `libvpx.so`. Its
  `/apex/com.android.media.swcodec/etc/media_codecs.xml` declares
  `c2.android.vp9.encoder` with `variant="!slow-cpu"`, and the platform
  puts this device in the slow-cpu class. So the codec list leaves it
  out on purpose. The vendor's `media_codecs_google_c2_video.xml` still
  lists it, without the variant, which is why a reading of the vendor
  files alone suggests that VP9 encode is present.

A colour-format fix (YUV420Flexible) changes nothing here: no codec is
created at all.

## What to do

1. **An availability fact.** Add `Facility::VideoEncode` ("video-encode")
   to `ore/src/availability.rs`. It is "available" off Android (libvpx
   is linked). On Android it is "unknown" until a probe settles it: a
   one-time creation of the encoder by type (create only, no configure)
   on a short thread of its own, started when `flux:video` loads. The
   probe does not run at engine init, so an app that does not record
   pays nothing. A `record()` that cannot create an encoder records
   "unavailable", and one that opens records "available", as the
   availability contract asks. `availability::set` is `pub(crate)`, so
   ore needs a small `report(found)` entry for forge to call. Add the
   name to every availability name list (flux-types, `AvailabilityMap`,
   core's environment, the MCP bridge, `@solidrt/test`, the agents
   docs and `docs/runtime/index.md`). Also correct the error text: a
   creation failure reports itself, outside the colour-format loop.
2. **Measure the platform VP8 encoder on the tablet.** Encode
   720p30 and 540p30 with `c2.android.vp8.encoder` through MediaCodec
   (the same buffer-mode path as VP9, with another mime). Read the
   frames per second the encoder holds, the CPU time and the bitrate.
3. **Decide on VP8 as a second codec**, with the numbers from step 2.
   The encoder side is cheap on Android (no libvpx to ship). The cost is
   the player contract on every platform:
   - Desktop decoding: libvpx is built without VP8 today
     (`forge/build.rs`, "VP8 is not built"). Android decodes VP8 through
     MediaCodec.
   - WebM: the muxer and the demuxer need `V_VP8` beside `CODEC_VP9`
     (`forge/src/video/webm/ids.rs`).
   - The encoder choice: VP9 first, else VP8. Per the API rule, this
     needs an explicit knob (force one codec) and an observable (the
     codec `record()` chose), never a silent fallback.

Not pursued:

- **Creating the VP9 encoder by name** (`c2.android.vp9.encoder`). It
  goes around a deliberate platform exclusion. It is the same libvpx
  code as the next item, on a CPU the platform calls slow, and VP8
  costs less CPU than VP9.
- **Shipping libvpx's encoder in the Android build** (about 1.28 MB,
  `forge/build.rs`). It gives the same speed as the platform's software
  encoder, and the platform's VP8 encoder makes it unnecessary.

## Done when

- `Flux.availability("video-encode")` reads "unavailable" on the tablet
  before any `record()`, and "available" on a device with a VP9 encoder
  (the Pixel 7) and on desktop.
- The VP8 numbers from the tablet are recorded here, and the VP8
  decision is taken. If yes: `record()` on the tablet produces a clip
  that plays back on desktop and on Android, and live mode works.

## Related

- `okf/done/video-encode.md`: the encoder as it landed.
- `okf/backlog/mediacodec-vp9-bitrate-undershoot.md`: the other
  MediaCodec VP9 encoder item.
- `okf/backlog/camera-frame-tap.md`: feeding an encoder from the
  camera's own frames instead of a texture readback.
