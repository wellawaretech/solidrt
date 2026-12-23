---
title: Media a user brings does not open - no MP3 or FLAC, no EXIF orientation, only the first frame of an animated image
description: Audio clips are WAV and Opus only, so a user's own music does not play; image decode ignores EXIF orientation, so a phone photo shows on its side, and reads only the first frame of a GIF or animated WebP; add the royalty-free audio formats, apply orientation and expose frames.
created: 2026-12-23
---

# Media a user brings does not open - no MP3 or FLAC, no EXIF orientation, only the first frame of an animated image

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
Missing 6. Filed by the triage of 2026-12-23. AVIF is
[avif-decode](avif-decode.md); H.264, HEVC and the platform decoders are
the direction in
[video-native-decoders-and-planes](../horizon/video-native-decoders-and-planes.md).

## Findings

1. **Audio**: `forge/src/audio/mod.rs` decodes WAV and Opus and names
   Vorbis only to refuse it. No MP3, FLAC or Vorbis. AAC is under the same
   royalty decision as H.264 and stays with the horizon note.
2. **EXIF orientation** is not applied (`forge/src/image.rs` has no
   orientation handling). Every phone camera writes it; browsers apply it
   by default (`image-orientation: from-image`).
3. **Animation**: decode answers one frame. An animated GIF, WebP or APNG
   is a still.
4. **Resize at decode** is part of
   [large-image-upload-and-minification](large-image-upload-and-minification.md).

## What it involves

- Audio decoders by the dependency rule: a proven C library behind our own
  thin FFI (as opus and ogg are vendored today), or a battle-tested safe
  crate. Name the candidates with their maintenance state in the plan; do
  not adopt on "pure Rust".
- Orientation: read the tag and rotate at decode, so the texture is
  upright and the reported size is the displayed one; an option to keep
  the stored orientation.
- Frames: a frame iterator with delays, bounded (a named cap on frames and
  on total bytes, per "Bound everything that comes from outside"), and an
  element or texture that plays them on the frame clock.

## Done looks like

- An MP3, a FLAC and an Ogg Vorbis file play as clips and as streams, with
  the header-bound tests the WAV path gets.
- A portrait phone JPEG shows upright with the right `width` and `height`.
- An animated GIF and WebP play at their delays and stop with the clock
  frozen; a file past the cap ends in an error that names the cap.
- The runtime size delta on the release build, recorded.
