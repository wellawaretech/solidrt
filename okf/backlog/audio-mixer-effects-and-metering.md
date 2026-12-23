---
title: The mixer has one effect and no meters - a per-bus effect chain, levels out, a tap on the mix
description: The mixer has clips, streams, sinks, buses, fades, pan, rate, spatial parameters and a low-pass for occlusion, but no other effect (reverb, EQ, compressor), no level meter per voice or bus, and no tap on the mix for recording or analysis; the recorder's taps live in alloy.
created: 2026-12-23
---

# The mixer has one effect and no meters - a per-bus effect chain, levels out, a tap on the mix

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
Missing 7. Filed by the triage of 2026-12-23. No commit touched
`forge/src/audio` between the review and that day. The mixer's loose ends
are [audio-unification-followups](audio-unification-followups.md); the
spatial work in flight is okf/plans/spatial-audio-emitters.md, which this
item must not cross: plan it after that lands.

## Findings

1. **Effects.** The low-pass for occlusion is the only one. A game wants
   a reverb send per bus and a compressor or limiter on the master so a
   loud moment does not clip; a music or voice app wants EQ.
2. **Metering.** No peak or RMS level per voice, bus or master. An app
   cannot draw a VU meter, duck by level, or show that the microphone
   works.
3. **A tap on the mix.** The recorder's taps live in alloy. A tap on a
   bus (PCM out to a sink, a recorder or an analyser) belongs to the
   mixer, and would let the recorder and an FFT visualiser share it.
4. **Audio session policy** (ducking under a call, interruption, route
   change) is ore's, and has no item; it is not part of this one.

## Prior art

Web Audio (`BiquadFilterNode`, `ConvolverNode`, `DynamicsCompressorNode`,
`AnalyserNode`), Unity's and Godot's bus effect chains with per-bus
meters, FMOD and Wwise sends.

## What it involves

- An effect chain per bus, processed in the mix callback: no allocation,
  no lock, parameters through the same lock-free path the fades use
  ([no-blocking-on-foreign-threads](no-blocking-on-foreign-threads.md)
  finding 3 is the lock to fix first).
- A first set with Web Audio's names and parameters: biquad (the low-pass
  becomes one of its types), compressor, a small algorithmic reverb.
  Convolution is a second step.
- Levels latched per block and read without touching the callback's lock.
- A tap as a PCM sink on a bus.

## Done looks like

- A bus takes an ordered list of effects whose parameters ramp without
  clicks.
- `level()` on a voice, a bus and the master, as peak and RMS.
- The recorder reads the master through the mixer's tap.
- The mix callback's worst-case time on the TV before and after, on the
  release build, with the effect set at its documented cost.
