---
title: The AMediaCodec decoder and encoder move from forge to ore
description: forge's video module reaches Android's AMediaCodec directly (forge/src/video/mediacodec, about 650 lines over the ndk crate), which is OS code and belongs in ore; move the codec side into ore behind a plain interface that forge's portable video pipeline calls, so forge names no Android API.
created: 2026-12-22
---

# The AMediaCodec decoder and encoder move from forge to ore

Maintainer decision of 2026-12-22: OS code still in forge moves to ore now,
not "as features touch it" (the same decision moved `forge::tty` to
`ore::tty` in wave-asset-conversion's consolidation). Planned for
[wave-sprites-and-frame-time](wave-sprites-and-frame-time.md).

## Symptom

`forge/src/video/mediacodec/mod.rs` (decode, 372 lines) and `encode.rs`
(282 lines) use `ndk::media::media_codec`, `MediaFormat` and
`NativeWindow` directly; `forge/src/lib.rs` names AMediaCodec among
forge's OS code. CLAUDE.md's placement rules say anything per platform
goes to ore, and forge holds the same code on every platform.

## Work

- Read okf/design/platform-layering.md and CLAUDE.md's ore entry (the
  video plane and the Android context already live in ore).
- ore gains the codec facility (decode to a NativeWindow or a buffer,
  encode from one), with a plain interface of native types; forge's
  `video` pipeline (reader, transport, the vpx path) calls it and keeps
  what is the same on every platform.
- The halves meet on plain values (CLAUDE.md: never a trait one crate
  exposes for another to implement behind a global).
- Tests move with the code; the Android device run (decode and encode on
  the tablet or the Pixel 7, which the maintainer names when it runs)
  checks the picture and the counters before and after.

## Done looks like

forge names no Android API; video playback and recording on Android work
as before, measured on a device before and after; CLAUDE.md's forge
entry no longer lists OS code that moves later.
