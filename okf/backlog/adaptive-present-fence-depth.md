---
title: Adaptive present-fence depth
description: Measure first: whether present-fence depth 2 ever starts a draw later than depth 1 on a desktop outside a GPU-bound load, read from the raster wait at both depths on Linux and, after angle-present-fence-pacing, on Windows; if a case matters, the answer is a frame-queue knob with an observable, never an adaptive gate.
created: 2026-07-27
---

# Adaptive present-fence depth

## Next: measure first (2026-12-19)

The section below holds the outcome of the 2026-12-19 review of the parked items, as the maintainer accepted it. Where it and the older text disagree, it wins. This is an engine: the item is decided on its merits, not on demand (GUARDRAILS.md section 1).

By the code (`await_present_fence`, alloy/src/raster/frame.rs), a fence gates
a draw only while it is unsignaled. On a desktop whose fences signal within a
few ms, depth 1 delays the next draw by that remainder at most and depth 2 not
at all; the swap queue, not the fence, sets how far ahead of glass the CPU
runs. So depth 2 can only cost latency on a GPU-bound desktop.

Measure:
- Two release clients, `PRESENT_FENCE_DEPTH` 1 and 2 (a local edit).
- The Linux laptop now; the Windows box after
  [angle-present-fence-pacing](angle-present-fence-pacing.md) lands (today the
  wait never blocks there, so the depth means nothing).
- Two loads: a drag over an ordinary UI, and the same drag with a full-window
  shader holding the GPU at 70 to 90 percent of the period.
- At `SOLIDRT_LOG=debug`, the raster line's mean `wait` per frame, and
  `fenceTimeouts` from `/stats`, 60 s each.

Decision rule:
- Depth-1 mean wait under 1 ms on the ordinary drag on both desktops: the
  depths cannot differ there. Close the item; D7 in okf/design/frame-timing.md
  records that the cost exists only on a GPU-bound desktop.
- For the GPU-bound case: never the adaptive gate (a heuristic where prior art
  gives a knob). Build a frame-queue knob with default 2 and an observable, the
  shape of Unity's `QualitySettings.maxQueuedFrames` and Godot's swapchain
  image count.
- Depth-1 waits of several ms on the ordinary drag: read input-to-photon with
  [presentation-feedback](presentation-feedback.md)'s measured times, then
  decide.


`PRESENT_FENCE_DEPTH` in `alloy/src/raster.rs` is 2, unconditionally, since
2026-07-27. The measurement that justified it (see
idle-tick-gpu-backlog-runaway.md): on a saturated 50 Hz TV the depth-1 fence
expired at its 100 ms timeout on every presented frame - ~100 ms of the
~140 ms frame period was capped wait providing no pacing at all - while on
desktop `fenceTimeouts` reads exactly 0 and fence waits are single-digit
milliseconds.

The trade unconditional depth 2 accepts: on fast-GPU desktops the CPU may
run one frame further ahead of glass, which is input-to-photon latency in
exactly the interaction the frame-pacing work (okf/plans/frame-pacing.md)
optimized. The 1000 Hz-mouse drag persona is who would notice. Decision
2026-07-27: ship unconditional, revisit only if this is actually observed.

If it is observed, the fallback is to key the second slot on evidence of an
over-budget GPU rather than granting it always:

- Gate: allow depth 2 only while recent fence waits run long (e.g. the
  previous wait exceeded half a refresh period, or a timeout occurred within
  the last N frames); collapse back to depth 1 when waits return to
  milliseconds. Hysteresis matters - flapping between depths every frame
  would reintroduce pacing jitter.
- The signals already exist: `fenceTimeouts` (cumulative, in get_stats) and
  the per-fence wait time measured in `frame()` (`wait_ms`, already fed to
  FrameTiming).
- Verification: desktop drag latency back to depth-1 behavior (drag examples
  under the instrumented flow of okf/plans/frame-pacing.md), TV throughput
  keeps the depth-2 gain, `fenceTimeouts` still climbing on the TV under
  saturation (waits are capped either way there).

Caveat (2026-08-04): on ANGLE/D3D11 `glClientWaitSync` never blocks, so the
per-fence wait duration this gate keys on is always ~0 there - the gate
signal would need the instant-expired count or a `GetSynciv` spin instead.
See [angle-present-fence-pacing](angle-present-fence-pacing.md).
