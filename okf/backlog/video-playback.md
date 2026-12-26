---
title: Video playback
description: The texture video path plays VP9 and Opus in WebM on every platform, in sync, with seek; open are loop, rate and frame step on both players in flux:audio's shape (loop and setLoop, rate and setRate) and the YUV planes exposed to app shaders; the settled design moves to okf/design/video.md, and native decoders and real planes off Android are a horizon direction.
created: 2026-08-12
---

# Video playback

## Decided (2026-12-19)

The section below holds the outcome of the 2026-12-19 review of the parked items, as the maintainer accepted it. Where it and the older text disagree, it wins. This is an engine: the item is decided on its merits, not on demand (GUARDRAILS.md section 1).

The old description was stale: the audio-clock frame drop and the missing
seek were fixed by okf/done/video-texture-off-frame-loop.md, and `seek(seconds)`
exists (packages/flux-types/gui/video.d.ts).

Scope:
- Transport, designed once for both players, with flux:audio's names and shape
  (GUARDRAILS.md "Look sideways before you add"): `loop` and `rate` options at
  open, `setLoop` and `setRate`; `step()` releases one frame while paused
  (Unity's VideoPlayer `StepForward`); the rate is a slope on the worker's
  anchor, as this item designs it. Above 1x the audio drops out, documented;
  time-stretching is a separate question.
- `present: "plane"` off Android keeps its honest "no-plane" error. An
  emulation would be a hidden policy at a low level.
- Tier 2 joins the item: the plane ids and color constants exposed to app
  shaders. Plan it beside
  [shader-input-content-change-rebuilds](shader-input-content-change-rebuilds.md).
- The settled design and the measurements move to okf/design/video.md (the
  numbers to okf/notes/), the history to the done records. Native decoders and
  real planes per platform are the direction
  [video-native-decoders-and-planes](../horizon/video-native-decoders-and-planes.md).

Done looks like: loop, rate and step on both players with one shape with
audio, forge worker tests (the anchor slope, a step while paused, a loop across
the end) and the d.ts; the plane ids reachable from an app shader, with a
test; the design document in place; this item moved to done/.


Designed 2026-08-12 in discussion; decisions below are settled, the module
internals wait on one on-device probe.

Build gate: the whole stack sits behind the `video` cargo feature (forge
owns it, flux and lattice pass through), which is not a cargo default so a
plain `cargo build` needs neither the vendor submodules nor nasm. Every
lattice make goal enables it, dist and release builds included (default on
since 2026-09-23; `VIDEO=0` leaves the decoder, the `flux:video` module and
the `video` capability out). Before that, 2026-08-16 to 2026-09-23, it was
opt-in and dist builds forced it off while the stack was incomplete.

Codec: VP9 (2026-09-12, user decision, replacing H.264; see the dated
section below). The `video` feature builds the vendored libvpx submodule
(`forge/vendor/libvpx`, needs `nasm` on x86), so every desktop platform
decodes; Android decodes through MediaCodec, which has hardware VP9 on the
target TV. The earlier "no software decoder ships at all" rule (also
2026-09-12, openh264 removed) was an H.264 licensing stance and is moot for
a royalty-free codec. The player tests still cover the selection logic
through the `pub(crate) open_with(path, factory)` seam with a stub decoder,
and now also run the real libvpx decoder end to end on the host.

## Goal and scope

Video playback as a SolidRT capability, fluent on ALL devices including the
weakest connected target: the Philips TPM171E Android TV. Format scope:
VP9 + Opus in WebM (decided 2026-09-12; VP9 + AAC in MP4 until that lands,
H.264 before that, see below). Breadth later; the pipeline shape is
codec-agnostic.

## Target device facts (probed via adb, read-only, 2026-08-12)

Philips TPM171E, MediaTek MT5891, Android 8.0, API 26 (exactly the minimum
for the native AImageReader/AHardwareBuffer path), ARMv7 4-core, Mali-T860.
Hardware decoders (media_codecs.xml): AVC, HEVC, VP9, VP8, MPEG2, MJPEG +
a DSP full of audio codecs (AAC, AC3, DTS, ...). UI composits at 50 fps
after the MSAA fix, see [[android-surface-swap-latency]].

## Pipeline decision: one pipeline everywhere, buffer mode

Decode produces timestamped planar YUV frames as plain CPU bytes; alloy
uploads the planes as textures and converts YUV to RGB in a fragment
shader. Identical on every platform - software decoders on desktop and
MediaCodec on Android are just two producers of the same YUV frames.
Hardware decode is what makes the TV fluent; the upload is ~3 MB/frame at
1080p YUV420 (vs 8 MB RGBA), well inside the TV's budget on the Kodi
precedent below.

Read as "one DECODE pipeline everywhere, several sinks" since 2026-09-12. The
sink described here - upload, convert, composite into our own frame - is the
texture contract, and its fluency is capped by the UI's, because a shared
surface is a shared clock: video whose pixels land in our composited frame is
presented when that frame is presented. That cap, not a missing optimization,
is why "well inside the TV's budget" turned out wrong for 1080p (the
2026-09-12 measurements below) and why fullscreen gets a sink of its own.
Demux, decode, the player and the audio clock are shared by both.

Rejected and settled, except where noted:

- Surface punch-through (decoder output composited by SurfaceFlinger under
  the UI, Kodi's "MediaCodec (Surface)" mode): REVERSED 2026-09-12 (user
  decision), for FULLSCREEN playback only, as a path of its own beside this
  one: [[android-video-punch-through]]. It was rejected 2026-08-12 because
  it breaks video-as-texture composability, is an Android-only special path
  against the single-rendering-path principle, and needs JNI plus meddling
  with SDL's Android view - all three still true, and now paid deliberately
  for the case they buy: fullscreen 1080p on the TV never became fluent
  through this pipeline (the measurements below), and punch-through deletes
  the entire per-frame chain that made it not fit rather than shortening
  it. The texture pipeline stays exactly as it is for video in a UI, video
  on a mesh, and every non-fullscreen use.
- Zero-copy surface import (AImageReader -> AHardwareBuffer -> EGLImage ->
  external-OES texture): not built now. If measurement ever demands it, it
  is a per-player OPT-IN rung, never the default, and lands in alloy (it is
  GL). It forfeits the postprocessing tiers below - external-OES samplers
  are invisible to the renderer (it samples through sampler2D) and app
  shaders.

Field evidence for buffer-mode viability on exactly this device class:
Kodi's non-surface "MediaCodec" toggle (hardware decode into its GL YUV
renderer) was the documented working configuration on these TVs (the FAQ's
"video will still be hardware decoded" path, required for its GL scalers),
while the documented Philips bugs (pink/purple color corruption) were in
SURFACE mode, and ExoPlayer carries MTK-specific surface workarounds
(codecNeedsSetOutputSurfaceWorkaround). On this platform the buffer path
was the reliable one.

- https://kodi.wiki/view/Archive:Android_FAQ
- https://forum.kodi.tv/showthread.php?tid=353073
- https://github.com/google/ExoPlayer/issues/3445

## Layering

No new crate edges: alloy does not depend on forge and still will not.

- `forge::video` - the capability core, engine-free (YUV planes as plain
  bytes, no GL/SDL types). The WebM demuxer and Opus decode are shared
  with [[android-video-punch-through]] (decided 2026-09-12). One playback
  worker (`worker.rs`) over a `Presenter`: libvpx (vendored, hand-bound)
  off Android, AMediaCodec buffer mode via the ndk crate under
  cfg(android) for textures (platform-specific code in forge has
  precedent: subprocess, p2p), the surface-mode codec for the plane. The
  worker owns the clock anchor, the release policy, seek, buffering and
  the audio track; a texture presenter pushes each decoded frame with its
  due time to a `FrameSink` the caller provides
  ([[video-texture-off-frame-loop]], 2026-09-22). Nothing runs on the
  caller's thread.
- alloy - a video-agnostic texture-system feature: planar YUV textures in
  the TextureRegistry plus a YUV-to-RGB conversion pass in the raster
  path, with color metadata (BT.601/709 matrix, limited/full range) as
  uniforms, and the LATCH: a producer pushes frames with due times on
  alloy's clock through a `YuvFrameSink`, and the raster thread shows the
  newest due frame at each frame's presentation deadline. Camera could
  later use the same path and drop its CPU conversion. Rendertree
  untouched.
- flux `alloy_plugins/video.rs` - thin marshal: opens the reader, the
  texture (or the plane), the sinks and the worker, and binds the player
  object. No per-frame hook; the draw gate reads alloy's standing demand
  and peeks the latch for content damage.
- `@solidrt/core/video` - createVideo() -> reactive stream over the
  `flux:video` player (texture id, dims, duration, currentTime,
  play/pause, close; auto-closed with the owner). NO video primitive
  (user decision 2026-08-12): `<texture>`/`<d-texture>` are the display
  targets (d-* first for animation-frequency content), matching the
  no-image-primitive texture-id currency. The player exposes its handles
  so a richer Video component composes in a higher layer, not core.

A/V sync: the audio position is the master clock; video frames are
dropped/duplicated against it by the forge player. Video PCM goes out
through a NEW streaming sink in alloy audio built directly on an SDL3
audio stream (SDL3 mixes all bound streams natively), deliberately NOT
through SDL3_mixer - this sink doubles as the pilot for the later mixer
replacement (staging item 6).

## Postprocessing tiers

1. Free by construction: the converted video texture is an ordinary
   texture id - custom fragment shaders, offscreen targets, and subtree
   effects apply unchanged.
2. Designed-for extension: expose the Y/UV plane textures as registry ids
   plus the color-metadata uniforms, so an app shader fuses conversion
   with grading/tone-mapping/LUTs in a single pass. This is why the plane
   textures live in the registry rather than as raster-internal scratch.
   Build when a consumer exists.
3. (Sugar over 2, unplanned): the built-in conversion pass accepting a
   replacement fragment shader.

## PROBED 2026-08-12: buffer mode emits honest NV12 at 3x realtime

The risk was proprietary ByteBuffer formats (MediaTek has tiled YUV
layouts at the kernel level, and NDK AMediaCodec lacks the Java API's
getOutputImage normalization - raw bytes plus format keys only). Probed
on the TV with user go-ahead: a standalone Rust probe (ndk crate 0.9,
media + api-level-26 features, armv7, run from /data/local/tmp) fed a
200-frame 1080p high-profile Annex-B H.264 stream (x264, AUDs for AU
splitting, in-band + csd SPS/PPS) to the platform video/avc decoder.

Buffer tap (the chosen path) - WORKS, format is honest:
- color-format=21 (COLOR_FormatYUV420SemiPlanar, NV12), stride=1920,
  slice-height=1088, buffer = 1920x1088x1.5 bytes exactly; crop keys and
  color-standard/range absent (assume BT.709/limited for HD content).
- Frame 60 pulled and reconstructed as plain NV12: pixel-perfect. No
  tiling, the reported format is the real layout.
- Throughput: 200 frames in 2.69 s = 74 fps at 1080p, ~3x realtime for
  25 fps content, decode-and-copy-out included.

AImageReader tap (the would-be fallback) - NOT AVAILABLE on this device:
AMediaCodec_start fails (ErrorUnknown) when configured with a
YUV_420_888 AImageReader window as output surface, with or without
CPU_READ_OFTEN usage. Old vendor HAL limitation: this decoder outputs to
composable surfaces or ByteBuffers, not CPU-readable gralloc consumers.
Fine - the primary tap needs no fallback here, but production code must
treat surface-attached taps as per-device-untrustworthy (consistent with
the Kodi/ExoPlayer surface-mode findings above).

Implementation notes from the probe: NV12 means the alloy YUV path
should take semi-planar (Y + interleaved UV) as a first-class layout,
which is also the single-texture-pair fast case (one R8 + one RG8
texture). slice-height (1088) != height: the UV plane starts at
stride*slice_height, and the bottom 8 rows are cropped by display size.
Absent color-standard keys mean the player defaults the matrix by
resolution (BT.709 for HD) unless the container says otherwise.

- https://developer.android.com/reference/android/media/MediaCodec
- https://lkml.iu.edu/hypermail/linux/kernel/2412.1/09112.html

## Decoder decision (2026-08-12): openh264 is the PoC, hardware per platform ships

SUPERSEDED 2026-09-12 by the VP9 section below for everything that was
about H.264 licensing; the platform-hardware rungs remain the optimization
path they were, on top of a software decoder that now ships everywhere.

openh264 is pure software decode and exists to prove the pipeline with the
smallest possible producer; it does not ship as the release path. Per
platform, the shipped decoder is the hardware one:

- Android: AMediaCodec buffer mode (probed, staging 2).
- Desktop Linux: VA-API - a STATELESS API, so the app owns bitstream
  parsing and DPB management; use the `cros-codecs` crate (ChromeOS's
  pure-Rust stateless decoder layer over cros-libva, BSD) rather than
  writing that ourselves.
- Pi 4: V4L2 stateful m2m (feed AUs, kernel codec parses -
  MediaCodec-like). Pi 5 dropped H.264 hardware decode entirely (HEVC
  only), so it runs the software fallback for H.264 regardless.
- macOS: VideoToolbox. Windows: Media Foundation.

Probed 2026-08-12 (scratchpad, before adoption): openh264's DECODER has no
B-slice support - it hard-errors on every B-frame (42/50 samples of a
default x264 encode; 50/50 with `-bf 0`). PoC/dev content must be encoded
without B-frames; real-world MP4s virtually always have them, which the
hardware decoders handle - one more reason they are the shipped path.
Also probed: symphonia's isomp4 reader DOES deliver H.264 sample packets
with timing, but does NOT surface the avcC extra data (SPS/PPS live only
there in MP4), so the `mp4` crate does demux (avcC, sync flags, per-track
timescales, AAC config) and symphonia is used purely as the AAC decoder
(ASC synthesized from the mp4 config; 88 packets -> exactly 88x1024 PCM
frames in the probe).

This also settles the H.264 patent question for desktop distribution:
Cisco's royalty-free scheme covers only their prebuilt binary, not
from-source builds, and MIT grants no patent rights - a bundled software
codec would put downstream commercial apps in the uncovered position.
Hardware/platform decoders carry the vendor's licensing (the Flutter
precedent: bundle no codec). openh264 stays a dev/examples fallback;
AV1/VP9 recommended for app-bundled content on codec-less devices.

## 2026-09-12: codec is VP9, decoder is libvpx off Android

User decision: replace H.264 by VP9 and make video work on all platforms.
VP9 is royalty-free (Google's VP8/VP9 patent grant), so the whole reason
the H.264 era bundled no software decoder - and hence decoded on Android
only - is gone. Encoding is wanted later, which shaped the decoder pick.

What stayed: the MP4 container and the demuxer shape. The `mp4` crate
reads VP9 natively (`vp09` sample entry with its `vpcC` box,
`MediaType::VP9`), and VP9 samples are coded frames exactly as a decoder
wants them - no Annex-B rewrite, no out-of-band parameter sets - so
`avcc_to_annexb` and `parameter_sets()` are simply gone. A superframe
(hidden ALT-REF packed with its shown frame) is one sample and every VP9
decoder splits it itself; VP9 never reorders samples, so pts are monotonic
in decode order. `vpcC` also carries facts the H.264 path never had:
profile/bit depth/chroma layout (the demuxer rejects anything but 8-bit
4:2:0, profile 0, at `open`) and the range flag (honored; the matrix is
honored when set, but ffmpeg writes it unspecified, so the resolution
default BT.709-from-720-lines stays as the fallback).

Decoder: libvpx, Google's reference implementation (Chrome, Firefox,
ffmpeg), vendored as a git submodule at `forge/vendor/libvpx` pinned to
v1.17.0 and built out of tree by `forge/build.rs` (configure + make,
VP9 decoder AND encoder, no VP8/examples/tools/docs; `cargo clean -p
forge` after a submodule bump that changes configure options). Bound BY
HAND in `forge/src/video/vpx/ffi.rs`: eight functions, three structs,
`VPX_DECODER_ABI_VERSION` pinned (3 + 4 + 5 for v1.17.0; init fails
loudly on a mismatch). Reasoning, now a CLAUDE.md rule: reliability
decides a dependency. A 0.1.1 pure-Rust VP9 crate was probed first
(decoded correctly, 1080p at 150 fps single-threaded, but one publisher
and months old) and every libvpx wrapper crate was either pkg-config-only,
0.2.x, or a canary that git-clones at build time; none is battle-tested,
libvpx is, and ~150 lines of `extern "C"` we own is the smaller risk.
The encoder joins the same ffi block later (`vpx_codec_vp9_cx`, the
vpx_encoder.h entry points); the library is already built with it.

Per platform: Android keeps MediaCodec, mime `video/x-vnd.on2.vp9`, no
csd. The TV has `OMX.MTK.VIDEO.DECODER.VP9` (4096x2304, vendor-measured
110-200 fps at 1080p) and every Android device has at least the platform
software VP9 decoder behind that mime, so no fallback is needed there
and libvpx is not built for Android at all (no NDK cross-build). One new
fact: the TV allows `concurrent-instances max=2` for VP9 where AVC
allowed more, so the clip-handover retry in the Android factory matters
more, not less. `decoded_layout()` is now per platform: NV12 on Android
(MediaCodec's native buffer), I420 elsewhere (libvpx's native planes);
alloy already had both shaders, so neither path repacks.

Windows (MSVC) since 2026-09-23: libvpx's make only generates a Visual
Studio solution there (`configure --target=x86_64-win64-vs<N>`, N from the
installed Visual Studio), so `build.rs` runs configure + make under MSYS2
and then msbuild on the `vpx` project. Three traps, each handled in
`build.rs`: configure needs its path with forward slashes; the Release
projects compile /GL, whose LTCG objects carry no COFF symbols once rustc
bundles the archive, so msbuild gets `-p:WholeProgramOptimization=false`;
and the CRT must follow the Rust target (`--enable-static-msvcrt` ->
vpxmt.lib under crt-static). libopus had the same CRT trap: its
CMakeLists sets `CMAKE_MSVC_RUNTIME_LIBRARY` itself (DLL CRT, debug CRT in
Debug), so on MSVC it gets `OPUS_STATIC_RUNTIME` from crt-static and
always the Release config. Verified on the Windows box: the release client
links with both archives /MT only (LIBCMT), the forge video tests pass
(libvpx decode, opus, seek), and examples/video plays the clip in real
time with correct colours.

Assets: every clip under examples/video/assets and the forge fixture are
re-encoded to VP9 (`ffmpeg -c:v libvpx-vp9 -c:a aac`); the `-bf 0`
constraint died with openh264.

## 2026-09-12: container is WebM, audio is Opus

Decided together with the plane path (the container section of
[[android-video-punch-through]]): WebM replaces MP4 for files and live, and
Opus replaces AAC. AAC is patent-pooled where VP9 and Opus are royalty-free,
the same problem H.264 had; WebM carries Opus or Vorbis, never AAC, and Opus
is the newer, better and lower-latency of the two. One container for files
and live is one demuxer, and both paths share it.

Landed 2026-09-12 with the plane path's audio round: the `mp4` crate and
symphonia's AAC decoder left `forge::video`, and the texture player reads
the WebM reader (`forge/src/video/webm.rs`, ours) and decodes Opus through
the vendored libopus like the plane player; its sync (`advance(clock_pos)`)
is untouched, the stream's pre-skip samples are dropped in the worker. The
clips under examples/video/assets and the forge fixtures moved to WebM: the
VP9 streams remuxed as they were, AAC tracks re-encoded to Opus.

## Open on this path (2026-09-12, revised 2026-09-22)

The audio-clocked frame drop, the missing seek and the missing transport
(buffering, URLs, a real `error()`) were closed by
[[video-texture-off-frame-loop]]: the texture player shares the plane's
worker, audio corrects the anchor instead of selecting frames, and the
frames are latched by the raster thread against the frame's deadline. What
stays open on this path:

- Rate, step and settable `currentTime`, on either player, designed once
  for both: `rate` as a slope on the worker's anchor (keyframe-only trick
  play above 2x; audio above 1x drops out unless time-stretched), `step` as
  one release while paused.
- `present: "plane"` off Android: the texture player presented fullscreen
  behind the UI, so an app written for the plane runs everywhere.
- Fullscreen 1080p on the TV is outside the UI clock's budget by
  construction ([[android-video-punch-through]] explains why no rung here
  lifts it); 720p is the ceiling on that device through this path.
- A coded frame larger than MediaCodec's input slot is skipped, and when no
  further frame is read yet, the slot is lost until the next flush
  (`feed` in `forge/src/video/platform_codec.rs`). Enough of them stall the
  decoder. An empty buffer would give the slot back; whether the devices'
  codecs take one is to be probed.
- The upload question is answered: staged uploads landed
  ([[texture-upload-leases]]) and the window draw, not the upload, is the
  remaining per-frame cost ([[live-texture-content-damage]]).

## Frame scheduling (2026-08-13): timeline clock + standing demand, behind `video-timeline-pacing`

Session findings on the TV (rebased on the [[frame-pacing-fluency]] fix,
SwapPaced active), traced with examples/video/src/probe/pacing.tsx (rebuilt
this session: 50fps/25fps synthetic bar clips, remote dpad switching via
gamepads() - the TV remote is joystick-classified, onKeyDown never sees it -
plus "pump"/"cadence" debug commands):

- Baseline: a 640x360 50fps clip on the 50Hz panel missed ~11% of present
  slots (SF census: mean 22.5ms with exact-40ms holes; engine: fps 42,
  skippedPerSec 19, 61 signals/s). Two stacked causes.
- Cause 1, demand: video produced frames only on its own uploads, so the
  loop free-ran off the vsync grid (ticks faster than 50/s with idle-tick
  gaps). Proven by a standing onFrame ("pump"): presents snapped to
  20.02ms / 0.04% drops - but content still stuttered.
- Cause 2, clock: the silent-stream master clock was Instant::now() read
  inside the tick. The tick's JS work executes at bursty wall moments
  (7.4% of gaps >30ms, pairs ~0ms apart; runtime frame counter never
  skips) even when presents are metronomic, so pts<=clock selection
  inherited the jitter: 11% held + 9% double-stepped frames measured by
  per-tick currentTime() sampling while presents were clean.
- Fix shipped behind `video-timeline-pacing` (flux feature, lattice
  passthrough, default OFF): silent streams clock on the engine timeline
  (flux::Clock = paced frame clock; new timeline_now_ms in
  standards/time.rs), selection gets a half-period lookahead (play()
  anchors the pts grid in phase with the tick grid; without the offset
  every comparison sits on a boundary where sub-ms timeline noise flips
  it), and video::tick returns VideoTick{uploaded, playing} so lattice
  keeps a standing frame request while any player is mid-playback
  (playing && !finished; a finished clip stops demanding). PacedClock
  gained period_ms(). Audio-clocked streams untouched (sink position
  stays master; needs the same treatment later - see below).
- Measured with the flag on: presents 20.05ms / 0.13% drops (from 11%);
  content steps per vsync 98.2% exact-20ms in a restart-free window.
- RESIDUAL, why the flag defaults OFF: user still sees ~1 hitch/s on the
  TV. Correlates with the known idle-tick oddity ([[frame-pacing-fluency]]
  flagged "~1.1 idle Ticks/s during continuous animation, should never
  happen"): idleTicks climbs ~1.1/s during playback, the loop runs 51-52
  iterations/s on the 50Hz panel (reusedPerSec 52 vs fps 50, cadence
  meanMs 19.69), and each stray idle tick runs an extra loop iteration
  that advances the paced clock one extra period (its one-period-per-call
  model) and presents duplicate content, shoving the next real frame a
  slot late. Invisible to the SF census (latch grid stays 20ms) and to
  position sampling (records a 0-step); visible to the eye.
- SUPERSEDED 2026-09-12 by the session above: shipped unconditionally, the
  flag deleted, and the residual hitch not reproducible. The next step in
  this chain is item (3), audio-clock smoothing, now measured at ~10% of
  frames.
- Next steps, in order: (1) alloy idle-tick gate - no idle tick while a
  standing frame request is in flight (suspect: race between the JS
  executor's request_frame and the loop's idle decision; alloy app.rs /
  vsync.rs). (2) Re-measure with the flag on; if a residual flap remains
  at pts-grid boundary crossings (~0.6% hold/jump pairs from paced-vs-pts
  phase drift), the prepared refinement is a per-player clock that
  advances exactly one period per tick and re-syncs to the timeline only
  when drift exceeds 1.5 periods (one clean slip instead of a flapping
  stretch; also keeps realtime under raster-bound ticking). (3) Stage 3:
  audio-clocked streams - smooth the PCM sink position onto the same
  timeline (it quantizes in audio-callback chunks).
- Measurement traps: the pacing probe's clip-restart remount freezes
  position ~1.3s every 60s (probe artifact, not pipeline); sum-of-steps
  deficit arithmetic is meaningless across a restart; engine stats fps
  and the SF census are both structurally blind to duplicate-content
  presents - only per-tick position sampling or the eye catches them.

### Amendment 2026-08-14: measure first, and make the advance idempotent

Discussion of why this class of bug is expensive, re-reading the code. The
next-steps list above stands, with two changes ahead of it and one
reframing. The harness and deadline halves of the same discussion went to
[[frame-driver-pacing-contract]], since they are frame-driver properties
that outlive video.

1. **Present ledger in alloy, first.** The trap above ("both structurally
   blind to duplicate-content presents") is the reason this trace keeps
   costing device sessions: the only reliable detector is the eye, and
   `reusedPerSec > fps` is an inference. alloy already knows the tuple at
   each present - frame index, the modeled paced timestamp, the raw wall
   reading at present return, and which content generation went out. A
   small lock-free ring of the last N presents, drained on read, makes a
   duplicate-content present a directly readable fact and gives the actual
   1-vs-2 vsync cadence instead of a reconstruction. Lock-free is the
   point, not an optimization: MCP debug calls run on the JS thread and
   cause the very drops being counted ([[diagnostics-off-raster-queue]] is
   the same asymmetry). This is also the assertion surface the harness in
   [[frame-driver-pacing-contract]] needs, so it is built once and used
   from both sides.

2. **Make the timeline advance idempotent, rather than gating the tick.**
   The mechanism, now traced: lattice/src/runtime.rs ticks `PacedClock` for
   idle Ticks as well as for presents, deliberately ("Idle Ticks arrive at
   the refresh cadence, so ticking the paced clock for them preserves its
   one-period-per-call model"). That is correct only while Tick and
   FrameRendered are mutually exclusive at the refresh cadence, which is
   what the gate in alloy/src/app.rs is supposed to guarantee (no Tick
   while `pending_presents > 0`, none while the raster queue is non-empty).
   It does not hold: ~1.1 stray Ticks/s. So the clock's one-period-per-call
   model is load-bearing on an invariant enforced in another crate, and
   every future source of an extra call is another instance of this bug.

   Structural version: `PresentClock::on_present` (alloy/src/present.rs)
   advances by `round((raw_ms - clock) / period)` periods instead of
   exactly one, clamped at zero or more, keeping the GAIN correction and
   the STALL_MS snap as they are. A second call inside the same refresh
   period then advances ~0, a genuinely skipped present advances 2, and
   both are what the timeline wants. The mutual-exclusion invariant stops
   being load-bearing for correctness.

   Risk to settle before shipping it: quantization flap near a boundary
   when the raw reading is noisy (0 / 1 / 0 / 2 instead of a steady 1).
   GAIN smoothing should hold it, but that is precisely a synthetic-vsync
   harness question, not a TV question.

   The idle-tick gate stays worth doing - an idle Tick during continuous
   animation is still wrong, and it costs a wasted loop iteration plus a
   duplicate present - but it becomes an efficiency fix rather than the
   thing correctness rests on. Note also why the symptom is duplicate
   content and not a harmless no-op: with the standing frame request a
   mid-playback player holds, an "idle" tick is never idle. It consumes
   the standing request and paints.

3. Then re-measure with the flag on, and only then the per-player
   quantized clock (item 2 of the list above) and audio-clock smoothing
   (item 3). Both keep their places; the point of the reordering is that
   neither can be evaluated honestly until the ledger exists.

## 2026-09-12: measured on the TV after the summer's frame-pacing work

Re-enabled and re-measured end to end on the TPM171E. What changed since
August: the base frame-loop latency the August probe found (~27 ms
independent of resolution) is GONE - the 360p case now holds the vsync grid
exactly - and the residual ~1/s hitch that kept the frame scheduling behind
a feature flag could not be found at all.

Facts the session established, in the order they matter:

- **The panel is 49.9942 Hz, not 50.** Measured by stitching overlapping
  SurfaceFlinger latency censuses into one continuous series: 4546 presents
  over 91.16 s, single-period intervals averaging 20.00231 ms. A 50.000 fps
  clip therefore cannot be shown 1:1 indefinitely - one repeated frame every
  ~172 s is arithmetic, not a fault. Separately, ~5 of those 4545 intervals
  were longer than one period: one genuinely missed present per ~18 s.
- **360p50 is fluent, provably.** 125 of 125 present intervals at exactly
  one refresh period (19.6-20.4 ms), video position stepping exactly 20 ms
  on 1481 of 1496 ticks.
- **The frame scheduling is no longer optional.** A/B build with and
  without what was `video-timeline-pacing`, both with a standing frame
  request held: 0.07% of content steps held or double-stepped with it,
  2.8% without. Neutral at 1080p, where the limiter is elsewhere. The
  feature flag is deleted and the behavior is the only behavior
  (2026-09-12).
- **Audio-clocked streams drop ~10% of frames, at every resolution.** The
  same 1080p content, same raster load, differing only in whether it has an
  audio track: 22.9 of 25 frames delivered with audio (54-62 frames dropped
  outright per run), 25.0 of 25 silent (2 dropped). The sink position is
  the master clock and it quantizes in audio-callback chunks, so selection
  sees the clock jump a chunk and skips the frame it stepped over. This is
  stage 3 of the frame-scheduling list below, and it is now the single
  biggest quality item in the pipeline.
- **720p is fluent; 1080p is not.** Silent 720p: 124 of 126 present
  intervals at exactly one period, 49.2 presents a second, all 25 frames a
  second delivered, content stepping an even 40 ms. That is the target
  reached for this panel. Silent 1080p: 101 of 125 single, 23 double, 41.7
  a second - every frame delivered, but shown for uneven durations.
- **1080p does not fit the TV's frame budget; 720p does.** Per loop
  iteration at 1080p: window draw 11 ms + present 4.5 ms + ~10 ms of
  upload commands = ~26 ms against a 20 ms period, giving the uneven
  1-vs-2-vsync cadence (97/26/3 at 20/40/60 ms, 40 presents/s). At 720p:
  48.8 presents/s, 123 of 126 intervals single-period, missedPresents 0.
  At 360p: 50.0/s, all single-period.
- **The upload is no longer the bottleneck; the window draw is.** Staged
  uploads cut the 1080p upload from 27.5 to 10.4 ms of raster thread (see
  [[texture-upload-leases]] for the numbers), and the cadence did not
  change - exactly as in August, when a 25% raster saving bought no frames.
  The window draw costs 11-13.5 ms per frame whatever the video's
  resolution, because a texture whose pixels change behind an unchanged id
  produces no damage and the whole 1920x1080 window repaints for a 640x360
  node: [[live-texture-content-damage]].

### Present-on-upload: measured, and it costs more than it saves

Tried the same session, because 25 fps content on a 50 Hz panel presents
every frame twice and each duplicate pays a full window draw. Video asked
for a frame only when it actually uploaded one and took its clock from idle
ticks instead, which on the TV arrive at the refresh cadence with nothing
demanding them (measured: 49.5 idle ticks a second against a static picture
and no onFrame, while one frame a second is presented - note this is NOT
true on desktop, see [[idle-onframe-tick-rate]]).

It halves the presents exactly as intended (1080p: 43.4 -> 25.4 a second,
every frame still delivered) and it looks worse. The presents land wherever
the tick phase has walked to rather than on a grid: at 720p, 27 intervals
of one period, 76 of two, 21 of three, with the ones and threes pairing up,
against 124 of 126 on the grid for standing demand. A duplicate present is
invisible; an early or late one is judder.

So standing demand stays, and the efficiency is only available once frames
are scheduled against a deadline ([[frame-driver-pacing-contract]] stage 2),
which is what would hold the phase. Kept from the attempt: the timeline
advance is now idempotent (alloy `PresentClock::on_present` counts whether a
refresh period has actually passed instead of assuming one per call, capped
at one so the GAIN convergence policy is unchanged). That was the August
amendment's item 2, and the attempt showed why it matters - driving the
clock from every frame signal had it running 10% fast at 55 calls a second
on a 50 Hz panel.

Two bugs fixed the same session, both in the player:

- An MP4's audio track routinely ends a frame before its last video frame,
  and with the sink position as master clock that frame was due at a time
  the clock could never reach. It stayed staged forever: `finished()` never
  went true, so the app held a standing frame request at 50 fps for a
  picture that never changed, and nothing could loop or advance to a next
  clip. `advance` now learns end of stream while a frame is still in hand
  (a staging queue of two, so a receive can always be attempted) and
  releases the tail one frame per call once the clock has stopped moving
  for ~200 ms.
- Opening a player must never block on its decoder. Solid's keyed swap
  builds the incoming branch before disposing the outgoing one, so two
  players briefly coexist; on a device with few AVC instances the new
  codec waits for one the old player has yet to release, and since
  `build_player` runs on the JS thread - the same thread that has to close
  that old player - a blocking construction deadlocks the app. It did, on
  the TV. Decoder construction stays on the worker thread, and the Android
  factory retries across the handover (10 attempts, 50 ms apart).

## Staging

0. DONE 2026-09-12: H.264 -> VP9 (section above). forge: demux accepts
   `MediaType::VP9` + vpcC validation/color, raw samples; `src/video/vpx/`
   (ffi.rs + libvpx Vp9Decoder) off Android; the AMediaCodec decoder
   (ore/src/video_codec/android.rs) on the VP9 mime without csd;
   player.rs without the platform gate; build.rs builds the
   `forge/vendor/libvpx` submodule; tests + fixture re-encoded, with
   real-decoder tests on the host. flux video.rs passes the vpcC range;
   docs (video.d.ts, core video.ts, lattice Makefile, examples/video,
   DEVELOPMENT.md prerequisites: submodule + nasm). Windows (MSVC)
   build of libvpx and libopus landed 2026-09-23.

1. Bare minimum, desktop: forge::video (mp4 demux + openh264 + player),
   alloy YUV plane textures + conversion pass, flux gui/video.rs binding,
   @solidrt/core/video; play/pause only; verified in an example app on
   desktop. IMPLEMENTED 2026-08-12: alloy yuv.rs (NV12/I420 registry
   composition over plane textures + shader target, example
   alloy/tests/yuv_texture.rs), forge/src/video/ (demux/h264/aac/player,
   tests in forge/src/tests/video.rs with a B-frame-free fixture clip),
   alloy PCM sink (plain SDL3 stream in audio.rs, sink position = master
   clock), flux alloy_plugins/video.rs (flux:video, tick in lattice
   runtime.rs), packages/core/src/video.ts (createVideo), flux-types
   gui/video.d.ts, examples/video/.
2. Android producer: implement the AMediaCodec buffer-mode decoder (tap
   probed and verified 2026-08-12, NV12); fluency check at 1080p on the
   TV inside the real runtime. CODE DONE 2026-08-12:
   ore/src/video_codec/android.rs, with its portable half in
   forge/src/video/platform_codec.rs (buffer-mode AMediaCodec behind the
   VideoDecoder trait; SPS/PPS as csd-0/csd-1 plus the demuxer's in-band
   copies - the probed-working combination; stride/slice-height/crop
   repack into the tightly packed contract during copy-out, color-format
   21 consumed natively and 19 interleaved so both emit NV12; EOS-drain
   flush; input dequeue drains ready outputs between attempts so full
   input queues cannot deadlock). Decoder selection is per platform in
   player.rs (no software fallback on Android - openh264 is excluded
   from Android builds entirely, so the C++ build is skipped there);
   forge::video::decoded_layout() replaces the demuxer's layout method
   (the layout is the decoder's fact, not the container's). ndk 0.9
   media + api-level-26 (no 28+ gated calls; crop read as i32 keys).
   armv7-linux-androideabi cross-check clean, desktop suite green.
   TV-VERIFIED 2026-08-12 (release runtime, dev-server flow, MCP stats):
   correctness PASSES - the 1080p25 High-profile B-frame clip
   (examples/video/assets/clip1080.mp4) decodes via MediaCodec buffer
   mode with correct BT.709 colors, upright orientation, and the
   burned-in timecode matching wall clock (A/V sync held; zero
   forge::video warnings, zero crashes over full-clip runs). Decode
   keeps pace: ~26 YUV conversion passes/s = every 25fps frame decoded,
   repacked, and uploaded on time. Fluency at 1080p FALLS SHORT on the
   presentation side: 16-19 fps shown (frameMs 43-59), raster thread
   ~820ms busy per wall second (~33ms/frame; the conversion pass is
   only 1.3ms of that, so the cost is the 3MB/frame upload into a
   texture the GPU sampled last frame plus the 1080p composite on the
   Mali-T860). At 640x360 the same pipeline runs the full 25 fps
   (frameMs ~26). Resolution-scaled raster cost, exactly the load
   [[texture-upload-staging]] anticipated: staging item 5 is now
   MEASURED-NEEDED for 1080p-on-TV, not speculative.
3. POSTPONED (user decision 2026-08-12): hardware decoders per remaining
   platform: VA-API via cros-codecs on desktop Linux, V4L2 stateful on
   Pi 4, VideoToolbox on macOS, Media Foundation on Windows. One rung per
   platform, each behind the same decoder trait. Since 2026-09-12 these
   are optimizations over the libvpx software decoder that ships
   everywhere, not prerequisites for a release (VP9 has no patent
   stance to resolve).
4. Transport on this path: seek (player-side flush and refill over the
   shared demuxer seek from [[android-video-punch-through]]), loop, rate,
   step; plane-texture exposure (tier 2) when something consumes it.
   Designed together with the plane path's transport follow-up, so both
   contracts get one shape.
5. DONE 2026-08-13 / 2026-09-12: staged uploads via
   [[texture-upload-leases]] (owned frame across the raster channel,
   double-buffered plane sets). Raster busy -25%, fps unchanged: the
   limiter was critical-path latency against the vsync grid, and after
   the summer's pacing work, the full-window draw.
6. DONE 2026-09-12: frame scheduling (timeline clock + half-period
   lookahead + standing demand) ships unconditionally; the feature flag is
   deleted. Stage 3 of that chain, audio-clock smoothing, is open (above).
7. Audio unification: DONE 2026-10-15,
   [audio-unification](../done/audio-unification.md). The sketch here
   (symphonia decode, one SDL3 stream per voice, SDL device mixing, pan
   on push) was rejected in shaping: SDL3 streams have gain and ratio
   only, so pan, fades, loops and pause would sit a lookahead behind the
   speaker; the plan renders an own mix in SDL's device callback and
   decodes Opus and WAV in forge with no new crate. Deletes
   sdl3-mixer-sys, puts video audio under the master, and lands
   `setBusGain`, position/duration, setLoop, pause/resume and the JS PCM
   sink.
