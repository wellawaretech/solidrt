---
title: Move the audio mixer and barcode decoding from alloy to forge
description: The last of alloy's migration (okf/design/platform-layering.md) - the mixer to forge::audio::mixer, which opens ore's playback device itself, and barcode.rs to forge::barcode behind a `barcode` feature - with no alloy -> forge dependency: the halves meet on plain values in flux, which keeps one mixer per JS thread.
created: 2026-12-06
completed: 2026-12-06
---

# Move the audio mixer and barcode decoding from alloy to forge

The mixer (`alloy/src/audio/`) and the QR decoder (`alloy/src/barcode.rs`)
were portable code left in alloy. They now live in forge:
`forge/src/audio/mixer/` and `forge/src/barcode.rs`.

## Decisions

1. **No alloy -> forge dependency.** alloy cannot call the mixer or the
   decoder. The halves meet on plain values in flux `alloy_plugins/`, the
   one crate naming both:
   - Spatial audio: `Context::spatial_flush` takes the voice-ended test
     and returns a list of `EmitterWrite`s (voice, the pass's output, the
     ramp). flux's spatial glue applies each as `SpatialParams` through
     `set_audio_spatial` and calls `unbind_emitter` for a voice that has
     ended or a write that fails. The ramp constants stay in alloy; the
     emitter pass owns its own `OPEN_CUTOFF_HZ`.
   - QR scanning: alloy hands out the session's `FrameTap`
     (`camera_session_tap`). flux runs the `sol-qr` thread, which waits on
     the tap and hands frames to `forge::barcode::StreamScan`; the session
     side reads the shared `StreamScanner` (`take`, `pending`).
2. **forge opens ore's audio device itself.** `device.rs` moved with the
   mixer and calls `ore::audio::Playback::open` on first use. ore does not
   depend on forge.
3. **One mixer per JS thread, held by flux.** `forge::audio::mixer::Mixer`
   is a plain `!Send` type with no global in forge. flux keeps it in a
   `thread_local!` (`alloy_plugins::audio::mixer()`), so the device
   outlives the engines that run on that thread one after another. The
   audio plugin's teardown (stop the engine's voices, free its sounds,
   reset its buses and master gain) is unchanged. The precondition holds:
   lattice runs one GUI engine at a time, all on `sol-ui`, and isolates
   have no GUI plugins. `flux::gui::audio_stats()` reads the calling
   thread's mixer for the stats queries, which run on the JS thread.

The mixer sits under forge's `audio` feature, which flux's `gui` turns on;
the decoder under a new `barcode` feature (`dep:rxing`), which flux's
`gui` turns on too. `flux:audio` stays in `alloy_plugins/` for now:
okf/backlog/flux-audio-headless.md moves it so headless `flux` plays
sound.

The mixer's own `Pcm` and `ClipSource`/`ClipFormat` went: it plays
`forge::audio::Pcm` and streams a `forge::audio::AudioDecoder` directly,
so the adapters in the audio plugin are gone too.
