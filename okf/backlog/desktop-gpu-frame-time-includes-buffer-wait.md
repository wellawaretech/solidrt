---
title: Desktop GPU frame time reads the refresh period on a light scene
description: On a discrete desktop GPU under Wayland at 60 Hz, gpuFrameExecMsPerFrame reads 15-16 ms for a light scene that misses no present; the desktop timer query around the window draw likely counts the wait for the back buffer (the Adreno fault the EGL timestamps fixed on Android), and the same figure feeds the cadence hold.
created: 2026-12-21
---

# Desktop GPU frame time reads the refresh period on a light scene

## Symptom

A light scene (about a hundred draws, a few gradients, a few dozen small
tessellated paths) on a discrete NVIDIA GPU under a Wayland compositor at
60 Hz reports `gpuFrameExecMsPerFrame` of 15-16 ms, with no missed present
and no fence timeout. The debugging guide
(`packages/cli/agents/debugging.md`) says a figure near `periodMs` means
the GPU is the bottleneck. Nothing else agrees with that here.

## What the code does

Off Android, the frame's GPU time is one `TIME_ELAPSED` query around the
window draw (`alloy/src/raster/frame.rs`, `pass_timer.begin` before
`draw_to_window`, `end(Timed::Frame)` after). The swap is outside the
span. But on a stack with implicit sync, the first command that touches
the window's back buffer can wait on the GPU until the compositor
releases that buffer. That wait is inside the query, so the span reads the
refresh interval instead of the work.

This is the fault already found on Adreno and fixed there with
`EGL_ANDROID_get_frame_timestamps` (`alloy/src/frame_timestamps.rs`,
[android-frame-gpu-time-from-egl-timestamps](../done/android-frame-gpu-time-from-egl-timestamps.md)).
The desktop path has no such replacement.

## Why it matters beyond the stat

The same figure is the GPU term of the cadence controller
(`alloy/src/app.rs`, `gpu_micros` into `on_present`; `alloy/src/cadence.rs`
reads `max(cpu, gpu)` as the frame's cost and, under a pipelined chain,
as evidence for a rise). A GPU term that reads one period can hold a
light app at half rate where the hold is `Auto`. Related, not the same:
[3d-low-end-gpu-performance](3d-low-end-gpu-performance.md) records
erratic `gpuFrameExecMs` on Android;
[stats-present-interval-jank](stats-present-interval-jank.md) is about
averages hiding spikes.

## Work

1. Probe on this desktop (NVIDIA RTX 3070, Hyprland, 60 Hz): a light
   scene, the frame query as it is, and beside it a `TIMESTAMP` query
   pair (GL_EXT_disjoint_timer_query / ARB_timer_query) placed after the
   first window-buffer command and at the end of the draw. Compare both
   against the frame-count delta over a `timeMs` delta. Repeat under X11
   or a non-NVIDIA GPU if one is reachable, and on Windows and macOS (the
   design must fit every target).
2. Fix the measurement so the span counts work, not the buffer wait, on
   every desktop stack the probe shows the fault on. Read
   `okf/notes/gpu-driver-faults.md` first; the fix names its entry there.
3. Correct the guide's sentence on `periodMs`: say what the figure spans
   on each path.

## Done looks like

On the desktop above, a light scene reads a GPU frame time well below the
period, consistent with the frame-count delta; a scene made GPU-bound on
purpose still reads near the period. The cadence hold does not rise on
the light scene. A test covers the span selection.
