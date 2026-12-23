---
title: Findings of the desktop GPU frame time item
description: What timing the frame as one span found - a pass's end closed whatever span was open, a TIME_ELAPSED query cannot be reused as a TIMESTAMP one, slowFrames does not agree with a GPU-bound frame, SDL's x11 driver opens no window on the NVIDIA desktop, and on Windows a display that is off halves the present rate.
created: 2026-12-23
---

# Findings of the desktop GPU frame time item

From [desktop-gpu-frame-time-includes-buffer-wait](../done/desktop-gpu-frame-time-includes-buffer-wait.md). The tables
per stack are in
[desktop-gpu-frame-time-probe](desktop-gpu-frame-time-probe.md).

- Before this item a pass's `end` closed whatever span was open: a pass
  inside the frame's span (its `begin` declined) ended the frame's query
  and booked it as the pass, and under `hold` its `end` released the
  hold, so the passes after it in the frame were timed. With `Span`
  (`alloy/src/gl/timing.rs`) a pass's end closes nothing while a frame
  span is open or held, and a frame's end closes nothing while a pass is
  open. A pass inside a pass still ends the outer one (`pass_ends` from
  `Pass`); no site nests passes.
- SDL's x11 driver opens no window here: a backlog item of its own,
  [x11-driver-window-fails-nvidia-egl](../backlog/x11-driver-window-fails-nvidia-egl.md).
- A `TIME_ELAPSED` query object cannot be reused as a `TIMESTAMP` one (a
  query keeps the target of its first use; the begin is
  `GL_INVALID_OPERATION`): the probe keeps two pools. The product issues
  no `TIMESTAMP` query (decision 2).
- `slowFrames` counts frames whose JS-thread critical path ran over the
  period, so it does not agree with a GPU-bound frame; the tool
  description and the guide name `missedPresents` with
  `fenceTimeoutsPerSec` as the figures that do.
- On the Windows PC a display that turned itself off (10 minutes without
  input) makes every window present at 32.9 per second on a 60 Hz mode,
  with missed presents to match. A read taken there with nobody at the
  screen holds the display on first (a process holding
  `ES_DISPLAY_REQUIRED`) and checks the present rate before it reads
  anything else.
- On ANGLE over D3D11 `TIMESTAMP` answers no although
  `GL_EXT_disjoint_timer_query` is listed, so the probe's S2-S1 column is
  empty there.
