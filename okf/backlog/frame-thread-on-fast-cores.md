---
title: The frame-building thread runs on the slow cores, and a fling stutters
description: On an Android tablet with fast and slow cores the UI thread spends a fling on the slow ones while the fast ones idle, so frames are late, and the cadence hold then drops to 20 frames per second; pinned to the fast cores the same flings run at 46 to 57 frames per second. Find the placement policy for the frame threads, with its knob and observable, and what the hold should do in a short motion.
created: 2026-12-28
---

# The frame-building thread runs on the slow cores, and a fling stutters

Found on 2026-12-28 with [virtualized-list](../done/virtualized-list.md) on the
SM-T500 (Android 12; cores 0 to 3 small, 4 to 7 big). It is about every app
there, not about lists: any frame of 8 to 20 ms of JS and layout is late.

## What was read

Release player, production bundle, a `VirtualList` of messages, three real
swipes for each recording, the clock and the painted offset taken in each frame.

- `sol-ui` was on a fast core in 2 of 70 samples (`sol-raster` in 1), and the
  fast cluster stood at its lowest clock (1,056 of 2,016 MHz). Both threads have
  the nice value of `ore::threads::raise` and may run on all cores: the
  scheduler places them by their average load, which is low.
- Frames per second while the list moved, six recordings each:

  | Placement | Frames per second |
  |---|---|
  | as it is | 54, 18, 43, 26, 45, 22 |
  | `sol-ui` pinned to the cores above the smallest capacity | 57, 56, 55, 52, 57, 46 |

  With `sol-raster` pinned too: 58 and 57, two recordings.
- As it is, a fling has series of frames of 65 to 134 ms. The motion goes on by
  the clock, so the next frame has more to build and is late again.
- In a slow recording the cadence hold (`"auto"`, the default without a mouse)
  went to 3, so 20 frames per second for the rest of the fling. In the pinned
  recordings that were looked at it stayed at 1.
- The maintainer flung the list by hand in both: "a HUGE difference". The
  comparison was a mail app, which skips a frame now and then and nothing more.
- One gap of 65 to 88 ms is left in most pinned recordings, at the start of a
  swipe. It may be the process that the synthetic swipe starts. Not checked.

## What is known

- Android refuses `sched_setattr` with a utilization floor to apps, and nice
  moves nothing (sort-thread-core-placement). A hard affinity works, does not
  survive a move between cpusets, and has to be made again after the app was in
  the background. `ore::threads::place_burst_worker` does all of this for the
  sort worker.
- The performance hint API (`APerformanceHint`, API 31) is what Android offers
  for frame threads. The A7 is said not to have it at Android 12
  (cadence-hold-app-control): check it on the device, as the API can answer
  "not supported".

- The same was read before for a text append: the work took about 2.5 times
  longer in short, sparse frames, which ran on the small cores, than in long ones
  (text-append-relayout, Findings, "Core and clock").
- The Pixel 7 shows it too
  ([cadence-hold-capacity](../notes/cadence-hold-capacity.md)): at hold 1 the UI
  thread was on a mid or big core in 26 of 40 samples, at hold 3 on a little one
  in 31 of 40. A hold makes the threads look lighter, so it moves them to slower
  cores. The little cores there have 158 of 1,024 of the capacity, 572 on the
  SM-T500.
- A comparison of two builds on such a device can be off: the build with the
  shorter frames may run on slower cores (seen in text-append-relayout).

## Open points

1. **The mechanism.** The hint session where the device has it, the pin where
   not? The pin has to be right on a CPU with three clusters, on a uniform one
   and in a cpuset without fast cores. Read what other engines do (Swappy, Unity,
   Godot).
2. **When.** Only while frames are demanded, or always? The battery is the cost:
   read the power of a still app, of a steady animation and of a video, with and
   without it.
   Read the start of a motion on its own: how long from the finger down to the
   first frame in time, with the switch made at the finger down, and with the
   threads always on the fast cores. The move of a thread should be far below a
   frame; the clock of the fast cores, which stand at their lowest at rest, may
   take several. The gap at the start of a swipe, seen with the threads pinned
   all the time, may be that: then the pin alone does not make a start fluent.
3. **Which threads.** `sol-ui` alone gave nearly all of it.
4. **The policy.** It is a runtime policy by the convention (reader with
   `source`, setter, env override). The maintainer's idea: the app says whether it
   needs speed or low power, and can switch while it runs. Proposal, not decided:
   the names of the web's `powerPreference` (`"high-performance"`, `"low-power"`),
   and `null` for the runtime's choice, which is the fast cores only while
   something moves or a finger is down. The default has to be right without a
   hint, as most apps will not give one. Decide if the same choice sets the
   cadence hold, or if the two stay apart.
5. **The cadence hold in a short motion.** 20 frames per second for the rest of a
   fling is worse to look at than a skipped frame. Read what the hold does once
   the placement is right, then decide if it may act in a motion of a second.
6. Read a phone with three clusters and the TV too, and the measurements of the
   last months that were taken on slow cores without anybody knowing.

## Done looks like

- The flings of the example `packages/components/examples/virtual-list.tsx` run
  at more than 55 frames per second on the tablet, with no series of late frames.
- An app at rest and a steady 60 Hz animation use no more power than now, within
  the noise of the reading, or the cost is known and the maintainer accepts it.
- The app can read the policy and choose.
