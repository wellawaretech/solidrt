---
title: A codec that does not open is "decode" when playing and "unsupported" when recording
description: The same fact reaches the app under two error kinds. A decoder that exists and does not open fails a player with "decode"; an encoder that exists and does not open (a hardware encoder whose instances are taken, a configure error) rejects `record` with "unsupported", because the recorder maps every encoder open error to that kind. The same split holds for libvpx on desktop. `open_encoder` loses the kind as a string, the `record` docs list no rejection for it, and decoding has no availability fact where encoding has "video-encode". Give each fact one kind on both sides and state it in the .d.ts.
created: 2026-12-23
---

# A codec that does not open is "decode" when playing and "unsupported" when recording

## Symptom

An app that keys on `VideoError.kind` gets two kinds for one fact, "a codec
of this kind exists here and did not open":

- **Playing.** A platform decoder that does not open after the handover
  retry fails the player with "decode" ("configure ... decoder: ... (after
  10 attempts)"; `forge/src/video/platform_codec.rs`, `open_with_retry`).
  libvpx that does not open (`VpxDecoder::new`) is "decode" too
  (`forge/src/video/texture/software.rs`).
- **Recording.** `forge/src/video/record.rs` maps every `open_encoder` error
  to "unsupported" (`open_encoder(cfg).map_err(StreamError::unsupported)`),
  `Failed` included: a hardware encoder whose instances are taken, a
  configure or start error, a zero size. `VpxEncoder::new` on desktop takes
  the same path, so libvpx shows the split as well.

What makes it hard to fix in place:

- `forge::video::open_encoder` returns `Result<_, String>`, so the kind ore
  gives (`ore::video_codec::CodecErrorKind`) is lost before the recorder
  sees it.
- The `record` docs (`packages/flux-types/gui/video.d.ts`) list
  "unsupported" and "network" rejections only; a "decode" rejection of
  `record` would be new surface.
- Encoding has an availability fact ("video-encode",
  `ore::video_codec::encoder_availability`), so an app can ask before it
  records. Decoding has none, so an app learns that a device has no decoder
  for a codec only from a failed player, after `open` resolved.

A device without the codec at all is already one kind on both sides:
"unsupported" (a player since the maintainer decision of 2026-12-23 in
okf/plans/mediacodec-into-ore.md, `record` before it).

## Done looks like

- One kind per fact on both sides: "no codec of this kind here" is
  "unsupported", and "the codec exists and did not open" is one named kind,
  the same for a player and a recording, for the platform codecs and
  libvpx alike.
- `open_encoder` keeps the kind to the recorder.
- The `.d.ts` of `open`, `error()` and `record` states each kind and when it
  arrives (a rejection, or through `error()` and `failed`).
- Decide whether decoding gets an availability fact beside "video-encode";
  if it does, it follows the availability model of
  `ore/src/availability.rs`.
- Tests on the host over the fakes for both sides.

## Roughly what it involves

forge's `encode.rs` and `record.rs` (the kind through `open_encoder`), the
`.d.ts`, and the maintainer's choice of the kind for "exists and did not
open" (a visible change on the record side either way).
