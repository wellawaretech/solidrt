---
title: The AMediaCodec decoder and encoder move from forge to ore
description: Moves forge's Android codec code into a new ore facility, `ore::video_codec` (a decoder that lends its output buffers or releases them to the video plane, an encoder that takes I420 and hands out packets, one contract on every target and `Unsupported` where there is no codec), leaves forge the portable half (the feed step, the presenters, the pixel packing) behind a crate-private port with a host test double, moves the release clock to ore, and removes every Android name and every `cfg(target_os)` from forge's video module and from the flux video plugin.
created: 2026-12-22
completed: 2026-12-23
---

# The AMediaCodec decoder and encoder move from forge to ore

Maintainer decision of 2026-12-22: OS code still in forge moves to ore now
(the same decision moved `forge::tty` to `ore::tty`, commit 3afc8d49).
Planned for [wave-sprites-and-frame-time](../plans/wave-sprites-and-frame-time.md),
lane `platform`.

## Symptom

forge is "the same code on every platform", yet its video module names
Android's codec API directly and is compiled in two shapes:

- `forge/src/video/mediacodec/mod.rs` (372 lines, decode) and
  `mediacodec/encode.rs` (282 lines) use `ndk::media::media_codec`,
  `MediaFormat`, `NativeWindow` and `ndk_sys` flag constants.
- `forge/src/video/plane.rs` holds an `ndk` `MediaCodec`, `OutputBuffer` and
  `NativeWindow` (lines 19-20).
- 26 `cfg(target_os = "android")` lines select code in `video/mod.rs` (7),
  `video/encode.rs` (6) and `video/texture.rs` (13), and the flux plugin over
  it has 15 more (`flux/src/alloy_plugins/video.rs`).
- `forge/src/lib.rs:18-22` and `ore/src/video_encode.rs:1-7` both say this
  code "moves when a feature touches it"; CLAUDE.md says "now".

None of the Android half has a host test: it compiles only for Android, and
CI does not build Android (`.github/workflows/ci.yml` has no Android job;
only `release.yml` cross-compiles).

## What exists (checked in the code)

### The Android codec code in forge

| What | Where | Kind |
|---|---|---|
| mime strings, `AMEDIACODEC_BUFFER_FLAG_*` | `mediacodec/mod.rs:37-42`, `encode.rs:25` | OS |
| create, configure, start a decoder, with or without a surface | `mediacodec/mod.rs:77-94` (`open_codec`) | OS |
| clip-handover retry, 10 attempts 50 ms apart | `mediacodec/mod.rs:49-66` (`create_with_retry`) | policy, portable |
| input step: look at the reader, dequeue an input buffer, copy, queue, or queue the end | `mediacodec/mod.rs:102-156` (`feed_codec`) | portable logic over 3 OS calls |
| output geometry from the output format keys (`color-format`, `stride`, `slice-height`, `crop-*`) | `mediacodec/mod.rs:166-174`, `303-322` | OS (Android key names and numbers) |
| repack of the padded buffer into packed NV12 (one `Vec`, one copy per frame) | `mediacodec/mod.rs:327-372` | pixel math, portable |
| buffer-mode presenter over a `FrameSink` | `mediacodec/mod.rs:181-301` | portable over the codec |
| surface presenter: an output held until `release_output_buffer_at_time` | `plane.rs` (`SurfaceHost`, `SurfacePresenter`) | portable over the codec |
| encoder: colour format try order 19 then 21, format keys, bitrate mode, priority, input wait 20 x 50 ms, flush 20 x 100 ms, `request-sync`, `video-bitrate`, stop on drop | `mediacodec/encode.rs:30-48`, `73-103`, `107-162`, `166-235`, `245-270` | OS |
| `unsafe impl Send for MediaCodecEncoder` | `mediacodec/encode.rs:65` | an invariant in a comment |
| encoder choice, the "video-encode" fact, the probe thread | `video/encode.rs:59-69`, `88-111`, `129-144` | portable rule over one OS call |

Facts that shape the design:

- The worker thread is forge's and does every wait: `Presenter::next(wait)`
  with `OUTPUT_WAIT` 10 ms (`worker.rs:46`, `:704`), input dequeue with a
  zero wait (`mediacodec/mod.rs:108`), `INPUT_STALL` 2 s (`worker.rs:53`).
  The presenter is built on the worker (`PresenterFactory`, `worker.rs:179`)
  because a codec handle is not `Send`.
- `ndk` 0.9.0's `MediaCodec` has no `Send` impl; its `OutputBuffer<'a>` and
  `InputBuffer<'a>` borrow the codec and keep their index private
  (`ndk-0.9.0/src/media/media_codec.rs:535-587`). The `_by_index` calls
  exist, but an index can only come from a raw `ffi` dequeue.
- The recorder creates its encoder on its own thread and never moves it
  (`record.rs:654` in `open_tracks`, called from `run`), so nothing needs
  the `Send` bound on `VideoEncoder` (`video/encode.rs:50`).
- `decoded_layout()` (`video/mod.rs:252-258`) is `cfg!(target_os =
  "android")`: flux sizes the YUV texture with it before the decoder exists
  (`flux/src/alloy_plugins/video.rs:644-647`).
- libvpx is built and linked off Android only (`forge/build.rs:146-148`).
- The release clock is `monotonic_ns` (`video/transport.rs:128-141`,
  `cfg(unix)` over `rustix`), "the clock Android's
  `releaseOutputBufferAtTime` takes".

### ore today

- `ore/src/video_encode.rs` (20 lines): only the "video-encode" availability
  fact, `availability()` and `report(found)`; forge calls `report` at
  `video/encode.rs:94-106`, `:131`, `:138`.
- `ore/src/video_plane.rs` (211 lines): the SurfaceView plane. Every type and
  function but `active()` is `cfg(target_os = "android")`; `VideoPlane::
  native_window()` hands the `NativeWindow` out; flux clones it and passes it
  with the plane as `Box<dyn Any + Send>` to `forge::video::open_plane`
  (`flux/src/alloy_plugins/video.rs:682-707`). alloy reads `active()`
  (`alloy/src/raster/frame.rs:525`); lattice's JNI exports call `set_lost`
  and `set_vsync_ns` (`lattice/src/lib.rs:325`, `:368`).
- `ore/src/camera.rs` is the model for handing frames out: `Camera::acquire()`
  returns a `Frame<'c>` borrowed from the camera, polled by the caller, no
  ore thread, and `Frame::rgba(scratch)` converts into the caller's buffer.
- ore pins `ndk = "=0.9.0"` with `default-features = false` and no `media`
  feature, `ndk-sys = "=0.6.0"`, `jni = "=0.22.4"`, `ndk-context = "=0.1.1"`
  (`ore/Cargo.toml:24-33`), `libc = "=0.2.191"` and `rustix = "=1.1.6"` with
  `termios`, `process` on unix (`:147`, `:156`), `windows-sys = "=0.61.2"`
  (`:139`). (Lines at b8d6fb2a: the `intl` merge moved them.)
- forge pins `ndk = "=0.9.0"` with `media`, `api-level-26`, optional, and
  `ndk-sys = "=0.6.0"` optional, both behind `video` (`forge/Cargo.toml:30`,
  `:336-338`); `rustix = "=1.1.6"` with `time` on unix (`:352-353`); `libc
  = "=0.2.191"` on linux-gnu (`:357-358`); `windows-sys = "=0.61.2"` on
  Windows (`:364-365`). `forge/build.rs` emits no Android link line:
  `libmediandk` comes from `ndk-sys`'s `media` feature
  (`ndk-sys-0.6.0/src/lib.rs:47-48`).

### Inventory: OS code in forge

By grep for `cfg(target_os`, `cfg(unix)`, `cfg(windows)`, `cfg(target_vendor`
(no hit), `std::os::`, and the crates `ndk`, `ndk_sys`, `jni` (no hit),
`libc`, `windows_sys`, `objc` (no hit), `nix` (no hit), `rustix`, over
`forge/src` and `forge/build.rs`, tests left out; run again in the
wave's plan review at b8d6fb2a, which found the `intl/zone.rs` row.
CLAUDE.md's "the AMediaCodec decoder and encoder" is not the whole list.

| Site | What | Disposition |
|---|---|---|
| `video/mediacodec/` (both files), `video/plane.rs:19-20` | `ndk`, `ndk_sys` | moves in this item |
| `video/mod.rs` 7, `video/encode.rs` 6, `video/texture.rs` 13 `cfg(target_os)` lines; `video/mod.rs:254` `cfg!`; `video/audio.rs:137,143,156` `cfg_attr` | which decoder and encoder is compiled | gone in this item: the choice is a call to ore plus a build fact (decision 7) |
| `video/transport.rs:128-141` | `CLOCK_MONOTONIC` through `rustix`, `cfg(unix)` | moves in this item to `ore::time::monotonic_ns` (it is the codec's release clock) |
| `subprocess.rs:159-162`, `:194`, `:312-339` | process group, `CREATE_NEW_PROCESS_GROUP`, exit signal names | subprocess-process-group (it redesigns exactly this) |
| `process.rs:258-283` | glibc `mallopt` through `libc` | subprocess-process-group, as `ore::heap` |
| `process.rs:291-294`, `process/crash.rs:124-199` | the Windows crash filter through `windows-sys` | subprocess-process-group, as `ore::crash` |
| `intl/zone.rs:56-66` | `cfg(windows)`: one sample of the zone's offset, because the C library's offset ignores the date there | subprocess-process-group, as the fact `ore::timezone::offset_follows_date` |
| `p2p/endpoint.rs:1526-1530` | no GSO on Android, a workaround for a dependency's defect with a removal condition (`okf/upstream/noq-udp-android-gso-eio-first-call-stall.md`) | stays, see maintainer decision 3 |
| `net.rs:623` | `set_reuse_port` under `cfg(unix)` | stays: socket2 has the call only on unix; a portable crate's own gate |
| `path.rs:59` | `cfg!(windows)` in `is_separator` | stays: path syntax, the same rule as `std::path::is_separator` |
| `video/vpx/ffi.rs:278-281` | struct size asserts under `target_pointer_width` | stays: an ABI check, not an OS |
| `wasm/mod.rs:49-55` `cfg(wasm_native)`, `build.rs:162-177` | which wasm engine links | stays: a build fact from build.rs, no OS call |
| `build.rs` (`target_os` strings), `forge/src/tests/*` | build scripts and tests | stays: allowed by `scripts/audit.ts:41` |

After this item forge names no Android API and its video module has no
`cfg(target_os)`. "forge has no OS code" is reached with
subprocess-process-group, which lands the `subprocess.rs`, `process.rs`
and `intl/zone.rs` rows and merges before this item; what is left then is
the "stays" rows, each with its reason, recorded in platform-layering.md.
`bun scripts/audit.ts --all` reports "Platform cfg sites outside ore, the
migration remainder: 101" today (run again at b8d6fb2a); this item removes
41 (26 in forge video, 15 in the flux plugin) and subprocess-process-group
2 (`process.rs:258`, `:276`; its other sites are `cfg(unix)` and
`cfg(windows)`, which the script does not match).

## Prior art

Read at the source on 2026-12-23.

- **Chrome**, `media/base/android/media_codec_bridge.h`: the seam is an
  interface over the OS codec with exactly these calls:
  `DequeueInputBuffer(timeout, &index)`, `QueueInputBuffer(index, data,
  pts)`, `QueueEOS(index)`, `DequeueOutputBuffer(timeout, &index, &offset,
  &size, &pts, &eos, &key_frame)`, `ReleaseOutputBuffer(index, render)`,
  `CopyFromOutputBuffer`, `Flush` ("the codec takes ownership of all input
  and output buffers previously dequeued"), `GetOutputSizeAndCropRect`
  ("valid after ... OUTPUT_FORMAT_CHANGED"). The portable driver is
  `media_codec_loop.h`: single threaded, it polls with a zero timeout
  (`kNoWaitTimeout`, `media_codec_loop.cc:14`, `:111`, `:206`) and "does not
  construct a MediaCodec". Above it, `media/base/video_decoder.h` and
  `video_encoder.h` are the codec-neutral interfaces: `Decode(buffer)`,
  `Reset`; `Encode(frame, EncodeOptions{key_frame})`, `ChangeOptions`
  (bitrate), `Flush` (drain), output through a callback.
- **FFmpeg**, `libavcodec/mediacodec_wrapper.h`: a function table with the
  same calls (`dequeueInputBuffer`, `queueInputBuffer`, `dequeueOutputBuffer`,
  `getOutputFormat`, `releaseOutputBuffer`, `releaseOutputBufferAtTime`,
  `flush`, the three flag getters). `mediacodecdec_common.c` waits on the
  caller's thread with timeouts (8000 us, lines 86-88) and reads `stride`,
  `slice-height`, `color-format`, `crop-*` with the same fallbacks as ours
  (lines 576-629). The stride and slice-height copy is a separate file,
  `mediacodec_sw_buffer.h`. For a surface, `mediacodec.h` hands the app a
  held buffer: `av_mediacodec_release_buffer(buffer, render)` and
  `av_mediacodec_render_buffer_at_time(buffer, time)`.
- **Media3 / ExoPlayer**, `MediaCodecAdapter.java`: the interface between
  the OS codec and the portable `MediaCodecRenderer`:
  `dequeueInputBufferIndex()`, `queueInputBuffer`, `dequeueOutputBufferIndex
  (bufferInfo)`, `getOutputFormat()`, `releaseOutputBuffer(index, render)`,
  `releaseOutputBuffer(index, renderTimeStampNs)`, `flush()`,
  `setParameters`, `setOutputSurface`.
- **GStreamer**, `sys/androidmedia/gstamc-codec.h`: a vtable with
  `dequeue_input_buffer`, `queue_input_buffer`, `dequeue_output_buffer`,
  `release_output_buffer`, `get_output_format`, `flush`,
  `request_key_frame`, `set_dynamic_bitrate`.
- **The `ndk` crate** 0.9.0 (the pinned source): the safe API is the same
  two-step shape with borrowed `InputBuffer<'a>` and `OutputBuffer<'a>`.
- **SDL**: wraps no codec. A grep of the vendored SDL 3.4.22 source for
  `MediaCodec`, `VTDecompression` and `IMFTransform` has no hit.

The shape all five share: a free input slot or "try again", data queued
with a timestamp, an output taken with a timeout that is then released
(shown, shown at a time, or dropped), format changes read from the codec,
flush voids what is held, and the caller's thread does the waiting. The ore
contract is that shape with the indices replaced by borrowed values.

The other platforms, for the fit (direction in
`okf/horizon/video-native-decoders-and-planes.md`; none is built here):

- **VideoToolbox** (Apple's documentation data): `VTDecompressionSession
  DecodeFrame(session, sampleBuffer, ...)` takes input at any time and
  answers through `VTDecompressionOutputCallback(..., CVImageBuffer?,
  CMTime, CMTime)` on its own thread; planes are separate addresses with
  their own stride (`CVPixelBufferGetBaseAddressOfPlane`,
  `CVPixelBufferGetBytesPerRowOfPlane`). `VTCompressionSessionEncodeFrame`
  takes a `CVImageBuffer` and `kVTEncodeFrameOptionKey_ForceKeyFrame`.
  `VTRegisterSupplementalVideoDecoderIfAvailable` is how a VP9 decoder is
  asked for (macOS 11.0, iOS 26.2). Fit: `input` always has room; the
  callback only puts the picture into a bounded queue inside ore and
  `output(wait)` takes from it; `planes()` gives one slice per plane, which
  is why `Planes` holds a slice and a stride per plane and not one buffer
  with offsets.
- **Media Foundation** (Microsoft's sdk-api docs): `IMFTransform::
  ProcessInput` returns `MF_E_NOTACCEPTING` (the `None` of `input`),
  `ProcessOutput` returns `MF_E_TRANSFORM_NEED_MORE_INPUT` (the `None` of
  `output`) and `MF_E_TRANSFORM_STREAM_CHANGE` (the format change ore
  absorbs).
- **VA-API** (`va/va.h`): `vaEndPicture`, `vaSyncSurface`, `vaDeriveImage`
  with `VAImage.pitches[]` and `offsets[]`: a view with a stride per plane.

## Decisions

1. **One ore facility, `ore::video_codec`, for decode and encode.** One
   module with the contract and one backend file per OS
   (`video_codec/android.rs`). Rejected: two modules `video_decode` and
   `video_encode`. Android, Media Foundation and VA-API each have one codec
   object for both directions, and the mime table, the flags and the error
   type are shared. `ore/src/video_encode.rs` is removed; its two functions
   become `video_codec::encoder_availability()` and
   `video_codec::report_encoder(found)`. The fact keeps its name,
   "video-encode" (`Facility::VideoEncode`).
2. **The hardest requirement: a decoded picture crosses the seam with no
   copy and without the codec's type crossing with it.** Mechanism: ore
   hands out `Output<'d>`, borrowed from its `Decoder`; in buffer mode
   `Output::planes()` lends the codec's own buffer as one slice and one
   stride per plane, and forge packs it into its `YuvFrame` (the one `Vec`
   and the one copy there are today); in plane mode `Output::release_at(ns)`
   gives the picture to the surface. Rejected: (a) ore packs and returns an
   owned frame: pixel packing is the same on every platform, so it is
   forge's by placement question 4, and it would be untestable on a host;
   (b) an index-based interface without lifetimes (Chrome's shape): `ndk`'s
   safe API hides the index, so it needs raw `ffi` calls beneath a crate we
   trust, which CLAUDE.md forbids; (c) a self-referential holder with an
   extended lifetime: unsafe for nothing. The borrow is also the invariant
   in a type: an output cannot outlive its codec.
3. **ore owns no thread and no queue for the codec.** Every call is a poll
   on the caller's thread with the wait as an argument (`input(wait)`,
   `output(wait)`) or bounded by a named default with a knob (the encoder's
   `stall_timeout` and `flush_timeout`). forge's worker and recorder threads
   stay the owners, as today. Rejected: an ore reader thread with a channel
   of frames (GStreamer's shape): a second thread and a queue per player for
   no gain, and one more frame of latency. `Decoder` and `Encoder` are not
   `Send`, on every target, so "used on the thread that opened it" is in the
   type.
4. **Errors come back as `Result<_, CodecError>` from the call that met
   them; a format change is absorbed in `output()`.** `CodecError` is a kind
   (`Unsupported`, `Failed`) and the message; the messages are today's
   texts, word for word, because they reach the app as
   `VideoError.message`. ore reads the output geometry at the format-changed
   event, or on demand for a codec that skips it (as today), and each
   `Planes` carries the current size. A geometry that cannot be read fails
   `output()` (the stream fails, as today); a buffer that does not fit it
   fails `planes()` (forge skips the frame, as today).
5. **`Planes` carries no colour.** The matrix and the range are the
   stream's and come from the container (`MediaInfo.bt709`, `full_range`),
   as today. Rejected: reading the codec's `color-standard` and
   `color-range`: a second source for a fact the app already has, and a
   behaviour change.
6. **The encoder takes packed I420 and hands packets to a closure.** ore
   fills the codec's input in the layout the codec configured with (the NV12
   interleave moves with it: filling a codec's input buffer is the backend's
   job on every platform, a `CVPixelBuffer` has strides too). `encode(...,
   out: impl FnMut(Packet<'_>))` lends each packet's bytes; forge's adapter
   copies them into its `EncodedFrame` (the one copy there is today).
   Rejected: returning `Vec<Packet>` (a second packet type that owns, and a
   second `Vec` per frame).
7. **forge chooses its decoder and encoder by asking ore, and keys the
   libvpx code on a build fact.** `ore::video_codec::decoder_supported()` and
   `encoder_supported()` (true on Android, false elsewhere today) pick the
   platform codec; `decoded_layout()` uses the same predicate, so the
   texture's layout and the decoder agree by construction. Where libvpx is
   linked is decided in one place, `forge/build.rs`, which emits `cfg(vpx)`
   beside the build, the way it emits `cfg(wasm_native)`. Rejected: a cargo
   feature every dependent sets per target (the decision spread over three
   manifests and the Makefiles); linking libvpx on Android (+448 KiB decoder,
   +1.28 MB encoder, `okf/notes/video-encode-measurements.md`); trying ore
   and falling back on an error (the texture is sized before the decoder
   opens). When a second platform gets a codec
   (`okf/horizon/video-native-decoders-and-planes.md`), that item decides the
   preference where both exist.
8. **forge keeps the portable half behind a crate-private port.**
   `forge/src/video/platform_codec.rs` holds the feed step, the buffer
   presenter, `pack`, the handover retry, and three `pub(crate)` traits
   (`PlatformDecoder`, `PlatformInput`, `PlatformOutput`) implemented for
   ore's types and for a fake in forge's tests. The presenters are generic
   over the port. This is not the forbidden shape: the trait is private to
   forge, has no global, and ore neither sees nor implements it. Rejected:
   presenters over ore's concrete types only (no host test, the state today).
9. **`ore::video_plane` becomes one contract on every target, and the plane
   goes to the decoder as a value of ore's.** `VideoPlane`, `PlaneFit`,
   `lost()`, `vsync_ns()` and a new `supported()` exist everywhere;
   `VideoPlane::create` answers an error off Android. `native_window()`
   becomes `pub(crate)`: forge passes the `VideoPlane` to
   `Decoder::open(.., DecodeTarget::Plane(Rc<VideoPlane>))`, and the decoder
   holds it after its codec, so "the codec releases the surface before the
   view goes" is a field order inside one ore type and no longer a comment
   in forge. Rejected: forge keeps naming `NativeWindow` (an Android API).
10. **The flux plugin loses its 15 `cfg(target_os)` lines in the same
    item.** `forge::video::open_plane` changes its signature anyway, and
    with decision 9 both twins of `open_plane_player`, `plane_unavailable`
    and `plane_lost` compile everywhere. The JS surface and the "no-plane"
    message do not change.
11. **`monotonic_ns` moves to `ore::time`.** It is the clock
    `Output::release_at` and `video_plane::vsync_ns` are on. forge drops
    `rustix`; ore adds the `time` feature to its `rustix` pin.
12. **`VideoEncoder` loses its `Send` bound; the `unsafe impl Send` on the
    Android encoder is not moved.** The encoder is made and used on the
    recorder thread (`record.rs:654`). `VpxEncoder` keeps its own impl.
13. **`Output` gives its buffer back when dropped unreleased.** `ndk`'s has
    no `Drop`, so an early return leaks a buffer until the next flush. The
    only sequence it changes is a seek on the plane: release-unshown then
    flush, where today it is flush alone; both are legal and the device run
    seeks. `Input` cannot do this (a dequeued input has no way back) and
    keeps today's rule: look before you take.
14. **The handover retry stays forge's policy** (`DECODER_ATTEMPTS`,
    `DECODER_RETRY_MS`), one ore `open` per attempt, on the worker.
15. **Names.** `VideoCodec` (`Vp8`, `Vp9`) in ore, in forge and as
    `VideoCodec = "vp9" | "vp8"` in `packages/flux-types/gui/video.d.ts`.
    forge maps its enum to ore's with a `From` (the way `forge::fs` maps
    `ore::content`'s types). `Decoder::flush` discards (MediaCodec's and
    `Presenter::flush`'s meaning); `Encoder::flush` drains (Chrome's
    `VideoEncoder::Flush` and forge's `VideoEncoder::flush`); `release_at`
    and `discard` are the `Presenter` names. ore's `RateControl { Variable,
    Constant }` is what forge's `EncodeMode { Recording, Live }` maps to.
16. **ore's codec code is feature-free**, like the camera and the audio
    devices: on Android it always compiles and links `libmediandk` (a system
    library since API 21; the floor is 26).
17. **This item owns forge's video OS code and the record of what
    stays.** The allocator setting, the crash filter and the
    `cfg(windows)` of `intl/zone.rs` are subprocess-process-group's
    (`ore::heap`, `ore::crash`, a fact in `ore::timezone`); that lane
    merges first. This item names the five exceptions (maintainer
    decision 3), and writes the final sentence on what is left in forge
    in the crate doc, CLAUDE.md and the layering note. Rejected taking
    `process.rs` here: it needs the Windows run the other lane has.
18. **The moved clock is tested on Windows before the final review**
    (`cargo test -p ore --lib time` on the Windows PC), not left to CI,
    which runs only at the wave's push.
19. **The handover retry stops on `Unsupported`.** Maintainer decision of
    2026-12-23 (raised by the review): `open_with_retry` returns at once
    when ore answers `CodecErrorKind::Unsupported` (no decoder of the
    kind: no handover will free one), with ore's message and no attempts
    suffix. Every other failure retries as before (10 attempts, 50 ms
    apart, "(after 10 attempts)").
20. **A missing decoder is `unsupported`.** Maintainer decision of
    2026-12-23: when ore answers `CodecErrorKind::Unsupported` (no decoder
    for the stream's codec), the texture and the plane decoder opens fail
    the stream with kind `unsupported`, as a build with no decoder at all
    does; `open_with_retry` returns the stream error with its kind. A
    `Failed` after the retries stays `decode`, with the attempts suffix.
    The failure arrives on the worker after `open` resolved, through
    `error()` and `failed`, and video.d.ts says so. The rest of the error
    surface (an encoder that exists and does not open is `unsupported`
    on the record side) is okf/backlog/video-open-error-kinds.md.

## Decisions that need the maintainer

1. **The scope is wider than the title.** The done line is "forge names no
   Android API". To get there `forge::video::open_plane` must stop taking a
   `NativeWindow`, which needs `ore::video_plane` to exist on every target
   (decision 9), and then the flux plugin's 15 conditionals
   (`flux/src/alloy_plugins/video.rs:89-874`) are dead twins (decision 10).
   The release clock moves too (decision 11). Recommendation: do all three
   here; the other choice leaves forge with a `cfg(target_os)` export and
   flux with two copies of four functions. The plan goes ahead so.
2. **The allocator setting and the Windows crash filter are not this
   item's.** `forge::process::return_large_allocations` (`process.rs:258-283`,
   `libc`) and `report_crashes` (`process.rs:291-294`, `process/crash.rs`,
   `windows-sys`) are OS code with no portable half, and not video.
   subprocess-process-group takes them (its maintainer question 6), as
   `ore::heap` and `ore::crash`, with the `cfg(windows)` of
   `intl/zone.rs`; that lane has the Windows run. This item does not touch
   `process.rs`. Nothing to decide here.
3. **Five conditionals stay in forge, as named exceptions.** The Android
   GSO workaround (`p2p/endpoint.rs:1526`): it configures a forge dependency
   around an upstream defect and goes when the upstream fix is released; an
   ore fact for it would be an API made to be deleted. `set_reuse_port`
   under `cfg(unix)` (`net.rs:623`): socket2's own gate. `cfg!(windows)` in
   `path::is_separator` (`path.rs:59`): path syntax, the rule of
   `std::path::is_separator`, no OS call. The struct size asserts under
   `target_pointer_width` (`video/vpx/ffi.rs:278-281`): an ABI check.
   `cfg(vpx)` and `cfg(wasm_native)`: build facts from `build.rs`. Strictly,
   placement question 2 says "any `cfg(target_os)`" is ore's.
   Recommendation: accept the five and list them under a new "Exceptions"
   heading in platform-layering.md, so the audit's remainder has a written
   floor.
4. **CLAUDE.md, the exact text.** In the ore entry, after "the video
   plane," add "the video codecs (the platform's decoders and encoders:
   MediaCodec on Android),". In the forge entry, replace "Its remaining OS
   code (the AMediaCodec decoder and encoder) moves to ore next
   (okf/done/mediacodec-into-ore.md)" with "The conditionals it keeps are
   the named exceptions of okf/design/platform-layering.md"
   (subprocess-process-group merges before this item and leaves the
   sentence to it). In the placement text, "a NativeWindow" in "a location
   string, a NativeWindow, decoded PCM" becomes "a borrowed plane of
   pixels". Recommendation: these.
5. **Three texts change.** The line `[forge::video] vp9 encoder opened: WxH,
   input colour format 19` is logged by ore and reads `[ore] video/x-vnd.
   on2.vp9 encoder opened: ...`; the flush warning `[forge::video] vp9
   encoder did not finish its stream in time; ...` is logged by ore too and
   reads `[ore] video/x-vnd.on2.vp9 encoder did not finish its stream in
   time; ...` (found in the implementation: the warning moved with the
   flush); and the stall error "the encoder stalled: no input buffer freed
   in a second" reads "... freed in 1000 ms" because the bound is now a
   knob. No other message changes. Recommendation: accept.
   On the plane, an output with the CODEC_CONFIG flag now counts as empty
   (it was size 0 alone; decoders emit none, so no stream changes).
   With decisions 19 and 20, a device with no decoder for the stream's
   codec fails the player with kind "unsupported" and "no
   video/x-vnd.on2.vp9 decoder on this device" at once, where it gave kind
   "decode" and "... on this device (after 10 attempts)" after nine waits
   of 50 ms.
6. **Devices.** See "Device runs". Recommendation: the tablet (SM-T500) for
   about 45 minutes before and 45 minutes after, unattended but for one look
   at the plane; the Pixel 7 for 15 minutes after, if it is free, for the
   hardware VP9 encoder.
7. **The audit sees `cfg(unix)` and `cfg(windows)`.** `scripts/audit.ts:110`
   matches `target_os` only, so of forge's OS code today it counts the
   Android and glibc sites and passes `subprocess.rs`, `net.rs`,
   `transport.rs`, `crash.rs` and `intl/zone.rs`. Scenario: after this wave
   a new `#[cfg(windows)]` in forge or flux passes the check that exists to
   stop it. A change to an audit rule is the maintainer's. Recommendation:
   in this item's last step the pattern also matches `unix`, `windows`,
   `target_family`, `target_env` and `target_vendor` in a `cfg`, the
   exceptions of decision 3 are an allow list in the script (path and
   reason, as the "Exceptions" heading has them), and the remainder is
   counted again; a planted `#[cfg(windows)]` in forge is seen to fail
   first. If the answer is no, the done line of both ore items is checked
   by grep alone and the report says so.

## Design

### ore/src/video_codec.rs (placement: reaches the OS, question 2)

The contract, the same on every target. `video_codec/android.rs` is the
backend; elsewhere a private `absent` backend of uninhabited types answers
`Unsupported` from every constructor.

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoCodec { Vp8, Vp9 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecErrorKind {
  /// No codec facility on this platform, or no codec of the kind asked.
  Unsupported,
  /// The codec exists and the call failed.
  Failed,
}
#[derive(Clone, Debug)]
pub struct CodecError { pub kind: CodecErrorKind, pub message: String }

/// Whether this platform has decoders (encoders) behind this facility.
pub fn decoder_supported() -> bool;
pub fn encoder_supported() -> bool;
/// Whether an encoder for `codec` can be created (create only). May take
/// tens of milliseconds: not for a UI thread.
pub fn has_encoder(codec: VideoCodec) -> bool;
pub fn encoder_availability() -> Availability;
pub fn report_encoder(found: bool);

pub enum DecodeTarget {
  /// Pictures are read through `Output::planes`.
  Buffers,
  /// Pictures go to the plane through `Output::release_at`. The decoder
  /// holds the plane until its codec is gone.
  Plane(std::rc::Rc<crate::video_plane::VideoPlane>),
}

/// Not Send: used on the thread that opened it.
pub struct Decoder { /* backend */ }
impl Decoder {
  /// One attempt. `Unsupported` without a decoder for `codec`; `Failed`
  /// when it does not configure or start (instances are limited).
  pub fn open(codec: VideoCodec, width: u32, height: u32, target: DecodeTarget) -> Result<Decoder, CodecError>;
  /// A free input slot within `wait`; None when the codec holds all it can.
  /// A slot dropped unqueued is lost until `flush`: take one only with data
  /// in hand.
  pub fn input(&self, wait: Duration) -> Result<Option<Input<'_>>, CodecError>;
  /// The next output within `wait`; None when none is ready.
  pub fn output(&self, wait: Duration) -> Result<Option<Output<'_>>, CodecError>;
  /// Forget everything queued or in flight (a seek).
  pub fn flush(&self) -> Result<(), CodecError>;
}

pub struct Input<'d> { /* backend */ }
impl Input<'_> {
  pub fn capacity(&self) -> usize;
  /// Copy `data` in and queue it. `Failed` when it exceeds `capacity`.
  pub fn queue(self, data: &[u8], pts_us: i64) -> Result<(), CodecError>;
  /// Queue the end of the stream.
  pub fn end(self) -> Result<(), CodecError>;
}

/// One output, the codec's until released. Dropped unreleased, it goes
/// back unshown.
pub struct Output<'d> { /* backend */ }
impl Output<'_> {
  pub fn pts_us(&self) -> i64;
  pub fn end_of_stream(&self) -> bool;
  /// False for a bare end-of-stream marker.
  pub fn has_picture(&self) -> bool;
  /// The picture, lent from the codec's buffer (`DecodeTarget::Buffers`).
  pub fn planes(&self) -> Result<Planes<'_>, CodecError>;
  /// Show the picture on the plane at `at_ns` on `time::monotonic_ns`.
  pub fn release_at(self, at_ns: i64) -> Result<(), CodecError>;
  pub fn discard(self) -> Result<(), CodecError>;
}

/// A 4:2:0 picture at display size. Row `r` of a plane is
/// `data[r * stride..][..row_bytes]`; `data` holds every row.
pub struct Planes<'a> { pub width: u32, pub height: u32, pub y: Plane<'a>, pub chroma: Chroma<'a> }
pub struct Plane<'a> { pub data: &'a [u8], pub stride: usize }
pub enum Chroma<'a> {
  /// One plane of U, V pairs (NV12).
  Interleaved(Plane<'a>),
  /// A U plane and a V plane (I420).
  Planar { u: Plane<'a>, v: Plane<'a> },
}

pub enum RateControl { Variable, Constant }
pub const ENCODER_STALL_TIMEOUT: Duration = Duration::from_millis(1000);
pub const ENCODER_FLUSH_TIMEOUT: Duration = Duration::from_millis(2000);
pub struct EncoderConfig {
  pub width: u32, pub height: u32, pub frame_rate: u32, pub bitrate_bps: u32,
  pub keyframe_interval_us: i64, pub rate_control: RateControl,
  /// How long `encode` waits for the codec to take a frame.
  pub stall_timeout: Duration,
  /// How long `flush` waits for the end of the stream.
  pub flush_timeout: Duration,
}
pub struct Packet<'a> { pub pts_us: i64, pub keyframe: bool, pub data: &'a [u8] }

/// Not Send.
pub struct Encoder { /* backend */ }
impl Encoder {
  pub fn open(codec: VideoCodec, config: &EncoderConfig) -> Result<Encoder, CodecError>;
  /// One packed I420 frame of the configured size in; every packet that is
  /// ready out.
  pub fn encode(&mut self, i420: &[u8], pts_us: i64, force_keyframe: bool, out: impl FnMut(Packet<'_>)) -> Result<(), CodecError>;
  /// Signal the end and drain, within `flush_timeout`.
  pub fn flush(&mut self, out: impl FnMut(Packet<'_>)) -> Result<(), CodecError>;
  pub fn set_bitrate(&mut self, bitrate_bps: u32) -> Result<(), CodecError>;
}
```

`video_codec/android.rs` is today's code moved: `mime`, the flag and colour
constants, `open_codec`, the dequeue calls, `read_facts`, the encoder's
`create`, `configure`, `queue`, `drain`, the NV12 scratch, `request-sync`,
`video-bitrate`, the stop in `Drop`. The wait steps (`INPUT_WAIT` 50 ms,
`FLUSH_WAIT` 100 ms) stay named constants; the attempt counts become the
two timeouts divided by the step. `Decoder` fields in drop order: the
codec, then the `Rc<VideoPlane>`.

The geometry is two pure functions in `video_codec.rs`, compiled for
Android and for tests (`cfg(any(target_os = "android", test))`):
`Geometry::from_keys(get: impl Fn(&str) -> Option<i32>, configured: (u32,
u32)) -> Result<Geometry, String>` (today's `read_facts`) and
`Geometry::planes(&self, buffer: &[u8], offset: usize) -> Result<Planes<'_>,
String>` (the base, bound and colour-format half of today's `repack`). So
the case that only the TV shows (no crop keys, slice height padded to 1088)
is a host test.

### ore/src/video_plane.rs (placement: question 2)

`VideoPlane`, `PlaneFit`, `lost()`, `vsync_ns()` and `supported()` on every
target; off Android `create` returns "video plane: not on this platform",
`lost()` is false, `vsync_ns()` is None. `native_window()` is
`pub(crate)` and Android-only, for the codec backend. `set_lost` and
`set_vsync_ns` stay Android-only (their callers are lattice's JNI exports).

### ore/src/time.rs (placement: question 2)

`pub fn monotonic_ns() -> i64`, moved as it is from
`forge/src/video/transport.rs:128-141`, with its doc.

### forge/src/video/platform_codec.rs (placement: the same code on every platform, question 4)

Replaces `mediacodec/mod.rs`. Holds:

- the port: `pub(crate) trait PlatformDecoder { type Input<'d>: PlatformInput
  where Self: 'd; type Output<'d>: PlatformOutput where Self: 'd; fn
  input(&self, wait) -> Result<Option<Self::Input<'_>>, String>; fn
  output(&self, wait) -> Result<Option<Self::Output<'_>>, String>; fn
  flush(&self) -> Result<(), String>; }` with the two item traits mirroring
  ore's methods, and the three impls for `ore::video_codec` types (each a
  forward that maps `CodecError` to its message);
- `feed<D: PlatformDecoder>(decoder: &D, reader: &Reader) -> Result<Feed,
  StreamError>`: today's `feed_codec`, line for line, with `input.capacity()`
  for the size check, `input.queue(&au.data, au.pts_us.max(0))` and
  `input.end()`;
- `BufferPresenter<D>`: today's, with `output.planes()` then `pack` then
  `output.discard()`;
- `pub(crate) fn pack(planes: &Planes<'_>, pts_us: i64) -> Result<YuvFrame,
  String>`: the row copies and the U, V interleave of today's `repack`, into
  one `Vec::with_capacity(frame_size)`; it checks each plane's length and
  errs, never indexes past it;
- `open_with_retry` (today's `create_with_retry` and its two constants);
- `impl From<VideoCodec> for ore::video_codec::VideoCodec`.

### forge/src/video/plane.rs (question 4)

`pub fn open(reader, plane: ore::video_plane::VideoPlane, vsync, audio,
lost)`: no `window`, no `Box<dyn Any + Send>`. The factory, on the worker,
wraps the plane in an `Rc` and opens the decoder with retry.
`SurfaceHost<D>` holds the decoder and the vsync grid; `SurfacePresenter<'d,
D>` holds `&'d D` and `Option<D::Output<'d>>`, as today with ore's types.
Compiled on every target.

### forge/src/video/texture.rs, texture/software.rs (question 4)

`make_presenter` is one function: `if ore::video_codec::decoder_supported()`
the platform decoder under `BufferPresenter`, else the software path. The
libvpx presenter (`DecoderPresenter`, `Slot`, `PRESENTER_QUEUE`) moves to
`texture/software.rs` behind one `#[cfg(vpx)] mod software;`. Without libvpx
and without a platform decoder the stream fails "unsupported".

### forge/src/video/encode.rs (question 4)

`has_encoder(codec)`: `if encoder_supported() { ore::video_codec::
has_encoder(codec.into()) } else { cfg!(vpx) }`. `create_encoder`: the
platform encoder behind a private adapter `PlatformEncoder(ore::video_codec::
Encoder)` that implements `VideoEncoder` (maps `EncodeMode` to
`RateControl`, passes ore's two default timeouts, pushes each `Packet` as an
`EncodedFrame`), else `VpxEncoder` under `cfg(vpx)`. `probe_availability`:
one body; without a platform encoder it reports `cfg!(vpx)` at once, with
one it starts the probe thread once, as today. `VideoEncoder` loses `:
Send`. `pub use mediacodec::encode::MediaCodecEncoder` goes.

### forge/src/video/mod.rs, transport.rs, audio.rs; forge/build.rs; forge/Cargo.toml

`mod plane` and `open_plane` without `cfg`; `mod vpx` and its exports under
`cfg(vpx)`; `decoded_layout()` by `decoder_supported()`. `Clock::
monotonic()` calls `ore::time::monotonic_ns`. The three `cfg_attr(..,
allow(dead_code))` in `audio.rs` go (the plane player compiles everywhere).
`build.rs` prints `cargo:rustc-check-cfg=cfg(vpx)` always and
`cargo:rustc-cfg=vpx` where it builds libvpx. `Cargo.toml`: `video =
["audio"]`; the Android target table with `ndk` and `ndk-sys` and the unix
table with `rustix` are removed, the comments at `:22-30` and `:273-282`
rewritten.

### ore/Cargo.toml

`ndk = { version = "=0.9.0", default-features = false, features = ["media",
"api-level-26"] }`; `rustix = { version = "=1.1.6", features = ["termios",
"process", "time"] }`. No version changes.

### flux/src/alloy_plugins/video.rs (placement: marshalling, question 1)

One `open_plane_player` (creates the `VideoPlane`, builds the vsync grid,
passes the plane to forge); `plane_unavailable` first answers "no-plane"
with today's message when `!ore::video_plane::supported()`; `plane_lost`,
`Kind::Plane` and `plane_pending` without `cfg`. No JS-visible change.

### Docs

`forge/src/lib.rs:18-22` (no OS code in `video`; names what ore does),
`ore/src/lib.rs:15-16`, `:44-46` (the codec facility; "moves in as features
touch it" removed), `ore/src/availability.rs:36`, `:130`,
`forge/src/video/mod.rs:1-30`, `forge/build.rs:39`,
`forge/src/video/vpx/mod.rs:6`, `alloy/src/yuv.rs:37` (path only).
`okf/design/platform-layering.md`: the ore list (line 36-43) gains the video
codecs; forge's bullets (lines 50-53, 83-85) lose "a hardware decoder's JNI
side"; "Today" (335-339) and "Migration" step 3 (477-484) say what moved and
what is left; the new "Exceptions" heading (maintainer decision 3); the
sentence "existing code moves when a feature touches it" (463-464) becomes
the decision of 2026-12-22. Open okf files that cite the old path:
`okf/backlog/mediacodec-vp9-bitrate-undershoot.md`,
`okf/notes/android-vp9-encoders.md` (to `ore/src/video_codec/android.rs`).
`scripts/audit.ts:111-112` (the comment "moves to ore when a feature
touches it"; the pattern too if maintainer decision 7 is yes). CLAUDE.md: maintainer decision 4. No `.d.ts`, AGENTS or
`docs/` text changes: the surface is the same.

### What does not change

The JS surface (`packages/flux-types/gui/video.d.ts`), the error kinds and
messages but the two texts in maintainer decision 5, the encoder choice (VP9
where the device has one, else VP8; a named codec the device lacks rejects
with `record: no video/x-vnd.on2.vp9 encoder on this device`), the
"video-encode" fact and when it settles, the format keys and their values
(bitrate, bitrate mode, priority, `i-frame-interval`), the plane's release
path, the retry, the counters (`videoLatched`, `videoSkipped`,
`videoLateLatches`, `missedPresents`), the desktop path (libvpx).

## Overlap with the wave

Agreed in the wave's plan review (2026-12-23).

- **subprocess-process-group**: no shared code file and no base commit.
  Its inventory of forge's OS code and this one agree; it owns
  `subprocess.rs`, `process.rs`, `process/crash.rs` and `intl/zone.rs`
  (as `ore::child`, `ore::heap`, `ore::crash` and a fact in
  `ore::timezone`), this item `video/` with the release clock, and the
  five exceptions are this item's to record. Shared files:
  `ore/Cargo.toml` (it adds `windows-sys` features; this item edits the
  `ndk` and `rustix` lines), `ore/src/lib.rs` (the module list and the
  crate doc), `forge/src/lib.rs:18-22`, `forge/Cargo.toml` (it removes
  the `libc` and `windows-sys` tables; this item removes `ndk`,
  `ndk-sys`, `rustix`), CLAUDE.md (the ore and forge entries) and
  `okf/design/platform-layering.md` "Today" and "Migration". Fixed
  order: that lane merges first and edits only its own clauses; this
  lane rebases on the integration branch and writes the final sentence
  on what is left in forge (crate doc, CLAUDE.md, the layering note),
  the "Exceptions" heading and the audit's comment. ore's module names
  follow one convention, the facility as a noun (`video_plane`,
  `video_codec`, `child`, `heap`, `crash`, `time`, `timezone`).
  `ore/src/time.rs` exists (SDL's tick timeline, `ticks_ns`);
  `monotonic_ns` joins it as the second clock, and its doc says which
  callers want which (the codec's release time and the plane's vsync are
  on `CLOCK_MONOTONIC`, events and camera frames on SDL's ticks).
- **The other five items** (gpu-timing, the three sprites items, skeletal):
  no shared file. `alloy/src/raster/frame.rs:525` reads
  `ore::video_plane::active()`, which does not change.
- Outside the wave: `lane/tap-aim` (uncommitted in its worktree) edits
  `lattice/src/lib.rs`; this item changes nothing there (the JNI exports
  at `:325` and `:368` keep their calls).
- Lane devices: this lane, the sprites lane and the skeletal lane all
  want the tablet, one at a time; the runs here are two blocks of 45
  minutes. The "before" block needs only a client of the wave's start,
  so it can go first, while the other lanes still write code. The
  second block also runs subprocess-process-group's five-minute check
  of its guard script under the device's shell.

## Tests

Moved or new, all in CI's existing jobs (`cargo test -p ore`, `cargo test
-p forge --features video-encode,...`, `cargo test -p flux --lib`):

- ore, host: every constructor of the absent backend answers `Unsupported`
  (`Decoder::open` for both targets, `Encoder::open`), `decoder_supported`,
  `encoder_supported`, `has_encoder` are false, `VideoPlane::create` errs and
  `video_plane::supported()` is false; the fact test moves to
  `report_encoder` (`ore/src/tests/availability.rs:58`); `monotonic_ns` does
  not go back (from `forge/src/tests/video.rs:377`); `Geometry`: NV12 and
  planar with stride and slice height above the size, a crop, no crop keys
  with a padded height (the TV's case), a missing `color-format`, an unknown
  one, a buffer one byte short.
- forge, host, new `forge/src/tests/platform_codec.rs` with a fake
  `PlatformDecoder` (a test double in forge's tests): the feed step looks
  before it takes; `Refused` carries `packet_waiting`; a frame larger than
  the slot is skipped and the next one goes in; the end goes in once; `pack`
  against golden bytes for both chroma shapes and an odd size; a `planes()`
  error skips the frame and the stream goes on; the bare end-of-stream
  output; "a picture is already current"; flush drops the held output (the
  fake counts releases); the surface presenter releases at the snapped time;
  and one run of `Player` over the fake and the `FakeSink` (the harness of
  `forge/src/tests/worker.rs`).
- forge: the existing `cfg(not(target_os = "android"))` test gates become
  `cfg(vpx)`.
- flux and JS: unchanged tests are the guard for the surface:
  `packages/core/tests/record.test.tsx`, `flux/tests/availability.test.ts`,
  `packages/core/tests/video-audio-delay.test.tsx`.
- Android: the code in `video_codec/android.rs` has no host test and CI does
  not build Android. After steps 2, 5 and 6 the implementer builds `make
  android-client PROFILE=debug` for arm64-v8a and armeabi-v7a, and runs
  clippy for the target on `ore`, `forge` and `flux` (`cargo ndk -t
  arm64-v8a clippy ...`; not checked here that cargo-ndk passes `clippy`
  through: `cargo ndk --help` says). The device run is its test.
- `bun scripts/audit.ts` on the staged change, with one planted
  `cfg(target_os)` in forge first to see it fail; `--all` reads 60 in the
  lane and 58 once subprocess-process-group is under it.
- A second desktop OS: the only desktop code that moves is
  `monotonic_ns`, whose two arms are `cfg(unix)` and the rest. CI runs
  ore's and forge's tests on Linux, macOS and Windows, but only at the
  wave's push; before the final review `cargo test -p ore --lib time`
  runs once on the Windows PC, in the session subprocess-process-group
  has there (five minutes).

## Device runs and measurements

Release builds only. Before: a client built from the wave's start in a
worktree. After: the lane's branch. Same device, same clips, mains power,
the same brightness, the thermal zone read before and after each block.

One device, the tablet (SM-T500), two blocks of about 45 minutes,
unattended. It covers buffer-mode decode, the plane, the VP8 encoder and the
"no VP9 encoder" path.

The picture first (GUARDRAILS section 10), then the numbers:

1. Texture player, `examples/video/src/probe/pacing.tsx`, clip `hd` and clip
   `c`: paused, seek to four fixed times, snapshot the texture node; the
   after snapshots equal the before snapshots pixel for pixel, and neither
   is black or one colour. A difference is reported with both images.
2. Plane, `examples/video/src/plane.tsx`: `adb exec-out screencap` at three
   fixed positions, paused; not black, and the same as before. Not checked
   here that screencap shows the plane on this device: if the first capture
   is black under the overlay, this check is one look by the maintainer
   (playing, a seek, the overlay over it), asked at the end of the run.
3. Recording: the pulled clips through ffprobe (codec, size, the frame
   count equal to the recorder's) and played on the desktop with a snapshot
   mid-clip.

Numbers, before and after:

- Decode: 60 s of clip `hd` and of clip `c` with the pump on:
  `videoLatched`, `videoSkipped`, `videoLateLatches`, `missedPresents`, the
  probe's `cadence` histogram, and the CPU time of the thread
  `sol-video-textu` (the name as `/proc/<pid>/task/*/stat` cuts it) per
  latched frame. The per-frame path is the same one copy and one `Vec`; no
  allocation counter exists on a device, so "no allocation added" is by
  construction (the review reads `output`, `planes`, `pack`) and this CPU
  read is its check.
- Plane: 60 s of the 1080p silent clip: position advancing, no error, ten
  close-then-open switches all play (the retry), two seeks (decision 13),
  and the SurfaceFlinger latency census of the video layer as in
  `okf/done/video-texture-off-frame-loop.md`.
- Encode: a 20 s window recording at 720 lines, default codec and `codec:
  "vp8"`: the recorder's own line ("N frames ... at X ms each (convert +
  encode)", `record.rs:737`), frames dropped by the pump, clip bytes over
  duration against the budget; `codec: "vp9"` rejects with the text above;
  `Flux.availability("video-encode")` reads "unknown", then "available".

What the Pixel 7 adds (15 minutes, after only): the hardware VP9 encoder
(`c2.exynos.vp9.encoder`): the default codec reads "vp9", the clip decodes
in libvpx on the desktop (the padding case in
`okf/notes/android-vp9-encoders.md`), and the bitrate is the known
undershoot, not lower.

What the TV adds: the 32-bit build of the moved code, the API 26 floor
(`set_parameters`), the MTK hardware decoders whose output has no crop keys
and a padded slice height, and the two-instance limit the retry exists for.
The geometry case is a host test here; the rest is not covered without it.
If the TV is free: the plane page and the texture probe, 20 minutes.

Added by the reviews:

17. A seek on the plane while a picture is held, ten times: no "voided by
    a flush" line in logcat, and no stall after it.
18. The `Unsupported` path (decision 20) is host-tested only: every Android
    device has the platform's VP8 and VP9 software decoders, so no device
    answers `Unsupported`. The record says so.
19. Decision 19 (no retry on `Unsupported`) cannot be seen on a device for
    the same reason; the ten close-then-open switches on the plane still
    cover the `Failed` retry. The record says so.

Leave the device clean: both clients uninstalled or the maintainer's
restored, `adb reverse` removed, the pulled clips and the worktree gone.

## Done looks like

- `grep -rn "ndk\|NativeWindow\|MediaCodec" forge/src forge/Cargo.toml`
  finds only prose that says where the codec lives; forge's video module
  and the flux video plugin have no `cfg(target_os)`. Done.
- `ore::video_codec` is the one place that names AMediaCodec; ore depends on
  nothing of ours. Done.
- Video playback (texture and plane) and recording on the tablet give the
  same pictures and counters after as before, in the item's record. Owed:
  the device runs (step 8, with step 0's "before" block).
- The portable half has host tests that run in CI. Done
  (`forge/src/tests/platform_codec.rs`, `ore/src/tests/video_codec.rs`,
  `ore/src/tests/time.rs`). Owed: the Windows run of the clock test
  (decision 18, `cargo test -p ore --lib time` on the Windows PC).
- CLAUDE.md, platform-layering.md and the two crate docs say what is true
  (done, with the final texts after subprocess-process-group's merge); the
  item is in `okf/done/` with the index regenerated (owed: after the device
  runs).

## Steps

Each step builds on the host and is one reviewable diff; the Android build
is checked where named.

State on 2026-12-23: steps 1 to 7 are done (the lane's commit, rebased
onto the integration branch after subprocess-process-group, with the final
texts and the audit's allow list). Owed: steps 0 and 8 (the device-run
step) and the Windows run of the clock test (decision 18).

0. Device, before: build the wave-start client in a worktree and take the
   "before" block when the tablet is free. Independent of the steps below.
   Owed (the device-run step).
1. `ore::time::monotonic_ns`; forge's `Clock::monotonic` and tests use it;
   forge drops `rustix`, ore adds the `time` feature.
2. forge: `build.rs` emits `cfg(vpx)`; every `cfg(not(target_os =
   "android"))` that means "libvpx" becomes `cfg(vpx)`, sources and tests;
   the software presenter moves to `texture/software.rs`. No behaviour
   change.
3. ore: `video_codec.rs` with the contract, the absent backend, `Geometry`
   and its tests, and `video_codec/android.rs` (the moved code);
   `video_encode.rs` removed, forge's three `report` calls renamed; ore's
   `ndk` features. forge still uses its own `mediacodec/` here. Android
   build.
4. ore: `video_plane` on every target, with `supported()`.
5. forge: `platform_codec.rs`, `plane.rs` and `encode.rs` over ore;
   `mediacodec/` deleted; `decoded_layout` and the choices by ore's
   predicates; `VideoEncoder` without `Send`; forge's manifest without
   `ndk`; flux's one call of `open_plane` adapted; `native_window()` made
   `pub(crate)`; the fake and its tests. Android build and clippy.
6. flux: the plane conditionals removed from `alloy_plugins/video.rs`.
   Android build.
7. Docs: the crate docs, the manifests' comments, platform-layering.md, the
   two okf path references, the audit script's comment; the CLAUDE.md text
   as the maintainer decided. Done; the audit script's allow list of the
   named exceptions goes to the main checkout's untracked
   scripts/audit.ts (the coordinator copies it).
8. Device, after: the tablet block, the Pixel 7 and the TV if given; the
   record written into the item; `git mv` to `okf/done/`, index
   regenerated. Owed. At the move, the citation of this plan in
   platform-layering.md's Migration step 3 becomes okf/done/.
