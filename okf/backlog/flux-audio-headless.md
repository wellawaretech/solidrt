---
title: Play sound from headless flux
description: The mixer is forge's now (okf/done/mixer-and-barcode-to-forge.md), but flux:audio is still a gui module in alloy_plugins/, so a headless flux script cannot play a clip, a bus or a fade; move it to forge_plugins/ behind a flux `audio` feature and keep only the scene half (attach, detach, the emitter option, createListener) on the gui side.
created: 2026-12-06
---

# Play sound from headless flux

`forge::audio::mixer` plays clips, streams, sinks, buses and fades with
no window, and it opens ore's playback device itself. The JS surface over
it, `flux:audio`, is still registered by `alloy_plugins/audio.rs`, behind
the `gui` feature. So the `flux` binary and every headless host cannot
play a sound, though nothing in the mixer needs a window.

Done looks like: a `flux` script (no gui) imports `flux:audio`, plays a
clip, sets a bus gain and fades it out; with the gui, the same module
also places a playback at a spatial node.

## What it involves

- A flux `audio` feature (`forge/audio`), which `gui` implies, and the
  module and its thread-local mixer in `forge_plugins/`.
- The `audio` capability out of `GUI_CAPABILITIES` into the base set,
  behind the new feature.
- The scene half split off to `alloy_plugins/`: `playback.attach`,
  `playback.detach`, the `emitter` play option and `createListener` need
  alloy's spatial core. The gui half adds them to the module (or the
  playback handle) when the gui is installed; the spatial flush glue
  already reads the same thread-local mixer.
- `packages/flux-types`: the `audio.d.ts` declarations move from `gui/`
  to `modules/`, with the scene half marked as gui-only.
- `docs/runtime/index.md`: the module list names `flux:audio` with the
  modules, not with the gui ones.

## Open

- One device per isolate thread: each JS thread that plays sound gets a
  mixer of its own, and each mixer opens the device. Decide whether an
  isolate may play sound at all, or shares the main thread's mixer
  through a handle.
- CI boxes have no audio device: the module tests must pass where the
  device open fails (the mixer's errors say so), as the forge sink test
  skips today.
