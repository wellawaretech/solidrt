---
title: Record on Android devices that have no VP9 encoder
description: On an Android device whose codec list offers no VP9 encoder (hardware or software, by type or by name, though the software one is on disk), `record()` rejects with "no video/x-vnd.on2.vp9 encoder" while `Flux.capabilities` lists "video-encode"; add VP8 as a second codec (the platform encoder on Android, libvpx and MediaCodec decoding, `V_VP8` in WebM) behind a `codec` knob and observable, verify it on such a device, and report the no-encoder case as `Flux.availability("video-encode")`.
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
- **The VP9 software encoder is on disk, but the platform does not
  offer it.** The updatable media APEX holds `libcodec2_soft_vp9enc.so`
  and `libvpx.so`, and the vendor's `media_codecs_google_c2_video.xml`
  lists `c2.android.vp9.encoder` (no variant, not disabled). A reading
  of the files alone therefore suggests that VP9 encode is present. It
  is not: `adb shell screenrecord --codec-name c2.android.vp9.encoder`
  fails with "unable to create c2.android.vp9.encoder codec instance"
  before any Codec2 allocation is logged. So the name is not in the
  codec list either, and creating the encoder by name is no way around.
  Why the list leaves it out is not known. It is not the APEX's
  `variant="!slow-cpu"` on that entry: slow-cpu is disabled by default
  there, and `c2.android.hevc.encoder`, with the same variant, is listed.
  Codec2InfoBuilder lists only the components that the software store
  offers, so the store most likely does not load this one.
- **The VP8 software encoder works.** The same screenrecord test with
  `c2.android.vp8.encoder` creates the component, configures it and
  encodes frames. It fails only at the muxer, because screenrecord
  writes MP4, which cannot carry VP8.

A colour-format fix (YUV420Flexible) changes nothing here: no codec is
created at all.

## What to do

VP8 is the goal, not a decision to take: every Android device offers the
platform's software VP8 encoder, and this one creates and runs it. The
order below puts the codec first, because it is what makes the tablet
record; the availability fact comes after, since with VP8 in, a device
with no video encoder at all is the rare case it reports.

1. **VP8 as a second codec, on every platform.**
   - Encoder: `forge/src/video/mediacodec/encode.rs` takes the mime from
     the chosen codec (`video/x-vnd.on2.vp8` beside `MIME_VP9`); the
     buffer-mode path is the same. libvpx's encoder stays VP9 only off
     Android: the desktop always has VP9.
   - WebM: `V_VP8` beside `CODEC_VP9` in `forge/src/video/webm/ids.rs`;
     the writer puts the chosen id on the track, and the reader
     (`forge/src/video/webm.rs`) accepts a video track with either id and
     hands the codec down. The VP9 profile read from the stream does not
     apply to VP8.
   - Desktop decoding: libvpx is built with `--disable-vp8`
     (`forge/build.rs`); build the VP8 decoder (`--enable-vp8
     --disable-vp8-encoder`) and accept the binary growth, measured.
     `forge/src/video/vpx/mod.rs` is wired to `vpx_codec_vp9_dx` and
     splits VP9 superframes (Annex B); it takes the codec as a parameter,
     binds `vpx_codec_vp8_dx` in `ffi.rs`, and skips the superframe walk
     for VP8, which has none.
   - Android decoding: `forge/src/video/mediacodec/mod.rs` hard-codes the
     VP9 mime; it takes the codec from the track. The TV decodes VP8 in
     hardware (MTK), like VP9.
   - The contract, per the API rule: a `codec` option on `RecordOptions`
     (`"vp9" | "vp8"`), default "VP9 if this platform has an encoder for
     it, else VP8", and a `codec` field on `Recording` saying which one
     was taken. Never a silent fallback. The player needs nothing from
     the app: the container names the codec. The MCP bridge and
     `@solidrt/test` surface the chosen codec where they surface the
     recording.
   - Also correct the error text: a creation failure reports itself,
     outside the colour-format loop.
2. **Verify on the tablet.** Record 720p30 and 540p30 through
   `c2.android.vp8.encoder` with `codec: "vp8"` and the default. Record
   here the frames per second the encoder holds, the CPU time, and the
   achieved bitrate against the asked one (the VP9 undershoot item is
   VP9 specific; VP8 may undershoot too). The clip plays on desktop, on
   the Pixel 7 and on the TV, and live mode works end to end.
3. **An availability fact.** Add `Facility::VideoEncode` ("video-encode")
   to `ore/src/availability.rs`. It is "available" off Android (libvpx
   is linked). On Android it is "unknown" until a probe settles it: a
   one-time creation of an encoder by type (VP9, then VP8; create only,
   no configure) on a short thread of its own, started when `flux:video`
   loads. The probe does not run at engine init, so an app that does not
   record pays nothing. A `record()` that cannot create an encoder
   records "unavailable", and one that opens records "available", as the
   availability contract asks. `availability::set` is `pub(crate)`, so
   ore needs a small `report(found)` entry for forge to call. Add the
   name to every availability name list (flux-types, `AvailabilityMap`,
   core's environment, the MCP bridge, `@solidrt/test`, the agents docs
   and `docs/runtime/index.md`). The fact says "some video encoder"; the
   codec an app gets is the `codec` observable above.

Not pursued:

- **Creating the VP9 encoder by name** (`c2.android.vp9.encoder`). The
  device refuses it (see above).
- **Shipping libvpx's encoder in the Android build** (about 1.28 MB,
  `forge/build.rs`). It gives the same speed as the platform's software
  encoder, and the platform's VP8 encoder makes it unnecessary.
- **A per-codec availability fact.** The `codec` field on the recording
  says what was taken; an app that must know before recording can ask
  for `codec: "vp9"` and read the rejection.

## Done when

- `record()` on the tablet, with no `codec` given, produces a VP8 clip
  whose `codec` reads "vp8"; the same call on the Pixel 7 and on desktop
  reads "vp9". `codec: "vp8"` on desktop produces a VP8 clip, so the
  mux and decode path is tested without a device.
- A VP8 clip plays back on desktop (libvpx), on Android (MediaCodec) and
  on the TV, and live mode carries it.
- Headless tests: the WebM reader on a `V_VP8` track, and a `record()`
  test forcing each codec on desktop.
- The tablet numbers (fps held, CPU time, achieved bitrate at 720p30 and
  540p30) are recorded here.
- `Flux.availability("video-encode")` reads "available" on the tablet,
  the Pixel 7 and desktop once the probe or a `record()` has run, and
  "unavailable" on a device with neither encoder.

## Related

- `okf/done/video-encode.md`: the encoder as it landed.
- `okf/backlog/mediacodec-vp9-bitrate-undershoot.md`: the other
  MediaCodec VP9 encoder item.
- `okf/backlog/camera-frame-tap.md`: feeding an encoder from the
  camera's own frames instead of a texture readback.

## Landed (steps 1 and 3)

2026-12-04, on `own-renderer`.

The desktop got libvpx's VP8 encoder too, not only its decoder. The
"Done when" above asks that `codec: "vp8"` on desktop produce a VP8
clip, and that a `record()` test force each codec on desktop; neither
works without a desktop VP8 encoder. So `forge/build.rs` configures
libvpx with `--enable-vp8` (the decoder always, the encoder under
`video-encode`, as for VP9). The default off Android stays VP9.

Binary growth, measured x86_64 2026-12-04 with `make client` (release)
before and after, recorded in the `forge/build.rs` header too:

| | before | after | growth |
|---|---|---|---|
| `solidrt-go` (staged client) | 92794 KiB | 93268 KiB | 473 KiB (0.5%) |
| `libvpx-enc/libvpx.a` (the archive with the encoders) | 2623 KiB | 3440 KiB | 817 KiB |

libvpx configures once per build directory: after this change a stale
`config.mk` is reused silently and `vpx_codec_vp8_dx` comes out as an
undefined symbol at link time. `cargo clean -p forge` clears the
workspace target; for a runtime's own target remove its
`build/forge-*` (e.g. `runtime/target/go/release/build/forge-*`).

The names:

- `forge::video::VideoCodec { Vp8, Vp9 }` (not feature-gated; `name()`,
  `from_name()`, `PREFERRED` = VP9 then VP8), on `MediaInfo.codec` and
  `WebmVideoTrack.codec`. WebM ids `V_VP8` and `V_VP9`
  (`webm/ids.rs`: `video_codec`, `codec_id`); MediaCodec mimes
  `video/x-vnd.on2.vp8` and `video/x-vnd.on2.vp9` (`mediacodec::mime`).
- `VpxDecoder::new(codec, w, h)` and `VpxEncoder::new(config, codec)`
  (were `Vp9Decoder` and `Vp9Encoder`); VP8 skips the superframe walk and
  the `VP9E_*` controls, and runs at `VP8_CPU_USED` -6 (fixed speed 6).
  `MediaCodecEncoder::new(config, codec)`, with creation split out of the
  colour-format loop: a device with no encoder now reports
  "no video/x-vnd.on2.vp9 encoder on this device" as it is.
- `EncoderConfig.codec: Option<VideoCodec>`; None resolves in
  `encode::open_encoder` through `default_codec()` (the first of
  `PREFERRED` that `has_encoder`). An asked codec the platform lacks
  rejects "unsupported", never falls back. `Recorder::codec()`.
- JS: `RecordOptions.codec?: "vp9" | "vp8"` (another value throws a
  TypeError), `Recording.codec` (absent on an audio-only recording).
- `ore::availability::Facility::VideoEncode` ("video-encode", last in
  the table), set only through `ore::video_encode::report(found)`.
  `forge::video::probe_availability()` runs when `flux:video` loads:
  off Android it reports available at once; on Android a once-per-process
  thread `sol-video-encode-probe` creates an encoder by type (VP9, then
  VP8) and reports. Every `record()` corrects the fact through
  `open_encoder`. Added to every name list (flux-types, `AvailabilityMap`,
  core, `@solidrt/test`, the MCP bridge, the agents docs,
  `docs/runtime/index.md`). Neither the MCP bridge nor `@solidrt/test`
  has a recording surface, so they carry the name only.

Tests that landed:

- forge: `encode::vp8_round_trips_through_the_decoder` (beside the VP9
  one, one `round_trips(codec)`), `webm_writer::a_vp8_file_reads_back_with_its_codec`,
  `webm::a_vp8_track_opens_with_its_codec_and_decodes` (the new fixture
  `forge/src/tests/data/video_vp8.webm`, ffmpeg's muxer),
  `webm::a_vp9_stream_labelled_vp8_is_refused`,
  `record::each_codec_records_and_names_itself`.
- ore: `availability::a_video_encoder_report_sets_the_fact`, and the
  name in `every_facility_has_its_name`.
- JS: `packages/core/tests/record.test.tsx` "a recording names its codec
  and takes the one asked" (desktop default "vp9", `codec: "vp8"` reads
  "vp8" and the clip plays back, `Flux.availability("video-encode")`
  "available"), a bad `codec` throwing in the bad-argument test, and
  `flux/tests/availability.test.ts` "video-encode is a facility name".

### Tablet (step 2), 2026-12-04

The SM-T500 (Android 12, 60 Hz), the dev player in a release build of
this change, over `adb reverse`, launched with
`SOLIDRT_CADENCE_HOLD=off`, on mains power, battery 78%, brightness 10
(of 255), the first thermal zone at 37 C before and after the runs. A
probe app records its own window (a box sweeping across a flat
background, redrawn every frame, no audio) for 20 s wall clock per run,
driven by debug commands.

`Flux.availability("video-encode")`: "unknown" at connect (before the
app loaded `flux:video`), "available" once it loaded (the probe thread:
VP8 exists), still "available" after the `codec: "vp9"` rejection and
after every recording.

`codec: "vp9"` rejects with the corrected text, no colour-format prefix:

```
record: no video/x-vnd.on2.vp9 encoder on this device
```

The runs. All took `c2.android.vp8.encoder` with input colour format 19
(I420). CPU is utime + stime of the app process and of
`media.swcodec` (where the Codec2 software encoder runs) over the run,
divided by the wall time between the two reads. The idle reading (the
same probe, box moving, no recording) is 0.78 cores in the app and 0 in
`media.swcodec`. Asked is the default budget, 0.1 bit per pixel per
frame at 30 fps; achieved is clip bytes x 8 / the clip's duration.

| run | 720p30 vp8 | 540p30 vp8 | 720p30 default | 540p30 default |
|---|---|---|---|---|
| size | 1318x720 | 988x540 | 1318x720 | 988x540 |
| `codec` reported | vp8 | vp8 | vp8 | vp8 |
| frames / seconds | 455 / 20.1 | 501 / 20.1 | 444 / 20.0 | 401 / 20.1 |
| fps held | 22.6 | 24.9 | 22.2 | 20.0 |
| dropped by the pump | 0 | 0 | 0 | 0 |
| ms per frame, recorder thread | 14.4 | 10.8 | 14.3 | 13.3 |
| cores, app | 0.72 | 0.69 | 0.71 | 0.73 |
| cores, `media.swcodec` | 0.62 | 0.55 | 0.62 | 0.57 |
| cores, total minus idle | 0.56 | 0.45 | 0.55 | 0.51 |
| asked | 2.85 Mbit/s | 1.60 Mbit/s | 2.85 Mbit/s | 1.60 Mbit/s |
| achieved | 201 kbit/s | 141 kbit/s | 207 kbit/s | 118 kbit/s |
| achieved / asked | 0.071 | 0.088 | 0.073 | 0.073 |
| clip bytes | 504949 | 353089 | 517214 | 294523 |

What the numbers say:

- The encoder is not what limits the frame rate. The pump dropped no
  frame, and the recorder thread spends 11 to 14 ms per frame. While a
  window recording runs, the app itself presents at 25 fps (`/stats`:
  frame work 33 ms mean, against 9 ms and 60 fps without a recording),
  so the clip gets every frame the app draws. The window readback on
  this GPU is the limit, not VP8. The app's own CPU even drops a little
  below idle, because it draws fewer frames.
- The bitrate undershoot (7 to 9% of the budget) is on a flat scene with
  one moving box, which VBR needs few bits for. This reading does not
  tell if the encoder undershoots on busy content. A camera recording
  would tell.

Playback checks:

- ffprobe on each pulled clip: `vp8`, the size above, the frame count
  equal to the recorder's, the duration within 0.15 s of the stop's.
  ffmpeg's own decoder decodes all four with no error.
- Desktop (libvpx): the solidrt player plays the pulled 720p default
  clip: no error, 1318x720, 20.04 s; a snapshot mid-clip shows the box
  and the status text.
- Android (MediaCodec): the tablet plays the 540p VP8 clip through
  `c2.android.vp8.decoder`: no error, 988x540, 20.13 s, the picture
  correct in a snapshot.
- Live mode: the tablet recorded its window live (`record` without `to`,
  720 lines, default codec, so VP8) into a TCP connection through
  `adb reverse` to a desktop player. The desktop player opened the live
  VP8 stream (ready, 1318x720) and showed the moving box.

### Pixel 7, 2026-12-04

The Pixel 7 (Android 17, 90 Hz, portrait), the dev player in a release
build of this change, over `adb reverse`, the same probe app and debug
commands as on the tablet. One short recording per codec, at 720 lines;
the portrait window gives 324x720.

`Flux.availability("video-encode")`: "unknown" at connect, "available"
once the app loaded `flux:video`, still "available" after both
recordings.

- **The default** (no `codec`): `codec` reads "vp9". The encoder is the
  hardware one, `c2.exynos.vp9.encoder`, input colour format 19 (I420).
  ffprobe on the pulled clip: `vp9`, 324x720, the frame count equal to
  the recorder's.
- **`codec: "vp8"`**: `codec` reads "vp8". The encoder is
  `c2.exynos.vp8.encoder`, input colour format 19. ffprobe: `vp8`,
  324x720, the frame count equal to the recorder's.
- **Playback (MediaCodec)**: the tablet's 540p VP8 clip, put in the
  app's data folder, plays through `c2.exynos.vp8.decoder`: no error,
  988x540, 20.13 s, the picture correct in a snapshot (the box and the
  status text).

### TV, 2026-12-04

The TV (Android 8, Mali-T860), the 32-bit dev player in a release build
of this change, over the LAN. A one-file player plays the tablet's 720p
VP8 clip from the app's data folder through `OMX.MTK.VIDEO.DECODER.VP8`,
the MTK hardware decoder: no error, 1318x720, 20.14 s, the picture
correct in a snapshot (the box and the status text). The TV did not
record.

Still open:

- `VP8_CPU_USED` (-6) is not measured on a desktop yet, as `VP9_CPU_USED`
  was (okf/notes/video-encode-measurements.md).

Accepted:

- A device with neither encoder, to see "unavailable": none is at hand.
  The "unavailable" path is covered by the unit tests only
  (`availability::a_video_encoder_report_sets_the_fact`).
