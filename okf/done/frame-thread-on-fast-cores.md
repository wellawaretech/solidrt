---
title: The frame-building thread runs on the slow cores, and a fling stutters
description: On an Android tablet with fast and slow cores the UI thread spends a fling on the slow ones while the fast ones idle, so frames are late, and the cadence hold then drops to 20 frames per second; pinned to the fast cores the same flings run at 46 to 57 frames per second. The default becomes high performance (the frame threads on the fast cores), an app can choose low power; the mechanism is a pin to the fast cores.
created: 2026-12-28
completed: 2026-12-28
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
  The hold is not the cause: one recording without the pin and with the hold off
  ran at 36 frames per second, with 14 gaps of more than 60 ms.
- The maintainer flung the list by hand in both: "a HUGE difference". The
  comparison was a mail app, which skips a frame now and then and nothing more.
- One gap of 65 to 88 ms is left in most pinned recordings (explained below).

### Pin and hold apart (2026-12-28, the second reading)

The same list, bundle and player, three synthetic swipes for each recording, six
recordings for each row in an interleaved order. "Pin" is `sol-ui` and
`sol-raster`. The clocks and the cores were sampled about every 15 ms.

| Placement | Hold | Frames per second | `sol-ui` on a fast core | `sol-ui` run time |
|---|---|---|---|---|
| OS | auto | 50, 49, 49, 49, 50, 51 | 46% | 1,668 ms |
| OS | off | 38, 45, 47, 48, 45, 41 | 36% | 1,454 ms |
| pin | auto | 57, 58, 56, 57, 58, 58 | 100% | 1,246 ms |
| pin | off | 57, 59, 58, 58, 57, 58 | 100% | 1,143 ms |

- The placement is the cause. The hold did not rise in any of the 24 recordings,
  so it plays no part here; in the first reading it made slow recordings slower.
- The mean clock of the fast cores is the same in all four rows (1,116 to
  1,133 MHz of 2,016). The pin does not raise it.
- An OS recording has 5 to 17 frames of more than 40 ms, a pinned one 1 or 2.
- The inheritance is confirmed: in the pinned process `alloy-text-cell`,
  `flux-glyph-cell` and a second `sol-ui` thread have the affinity 4 to 7.
- **The gap that is left is a garbage collection.** Each of the 12 pinned
  recordings has exactly one gap of more than 60 ms (66 to 84), all in the third
  swipe or its fling. `sol-ui` runs for 60 to 78 ms of it and waits for 0 to 1,
  so it is not the clock, the input or the scheduler. A CPU profile of one gap
  has `JS_RunGC`, `mark_children`, `gc_decref_child` and `js_free_rt` on top.
  QuickJS collects in one pass, when the heap has grown by half since the last
  one. The pin cannot remove it.
- In five of the 12 the collection fell 114 to 143 ms after the swipe began, and
  in those five, and only those, the fling was lost (about 500 px of travel, not
  2,400). Likely cause, not proven: no position arrives in the block, and the
  velocity tracker takes a gap of more than 40 ms as a stop
  (`VELOCITY_STOP_GAP_MS`). It happened in two of the 12 OS recordings too.

## What is known

- Android refuses `sched_setattr` with a utilization floor to apps, and nice
  moves nothing (sort-thread-core-placement). A hard affinity works, does not
  survive a move between cpusets, and has to be made again after the app was in
  the background. `ore::threads::place_burst_worker` does all of this for the
  sort worker.
- The performance hint API is what Android offers for frame threads: from API 31
  in Java, from API 33 in the NDK (`APerformanceHint`). It needs a target and a
  measured duration for each frame, and a device can refuse a session. The A7
  (Android 12) has the Java route at most.
- Flutter pins its UI and raster threads to every core above the lowest maximum
  clock, and does nothing on a uniform CPU (`fml/cpu_affinity.cc`,
  `android_shell_holder.cc`). That is the set `performance_cores` in
  `ore/src/threads.rs` returns. Google advises against an affinity in general,
  for the battery and the heat
  (developer.android.com/agi/sys-trace/threads-scheduling).
- A thread inherits the affinity of the thread that starts it. `sol-ui` starts
  workers at any time (the order worker, the glyph worker, forge's), so with the
  pin they are on the fast cores too, and a release of `sol-ui` does not release
  them. The pinned readings above have this in them.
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

## The plan in short

ore can place a thread of the process on the fast cores or give it all cores back,
by its thread id. alloy keeps the ids of `sol-ui` and `sol-raster` and places both.
lattice owns the choice, as a runtime policy. The default is the fast cores.

## Public API

```ts
type PowerPreference = "high-performance" | "low-power"

interface PowerPreferenceState {
  mode: PowerPreference
  /** What the runtime did on this device. */
  placement: "fastCores" | "os"
  source: "runtime" | "app" | "env"
}

powerPreference(): PowerPreferenceState
setPowerPreference(mode: PowerPreference | null): void
```

| Mode | What it does |
|---|---|
| `"high-performance"` (default) | The frame threads stay on the fast cores |
| `"low-power"` | The OS places them; they are never forced onto the slow cores |

- `runtimePolicies.powerPreference` is the member. The env override is
  `SOLIDRT_POWER_PREFERENCE`, with the same two values.
- `placement` is `"os"` in both modes where nothing is placed: a CPU of one kind of
  core, a device without the `cpu_capacity` files (the TV box), Windows, macOS and
  iOS (the two Apple systems place by the QoS that `raise` sets).
- Deviation from the web: there `powerPreference` chooses a GPU adapter. The names
  are the ones a web developer knows for this question.

## Mechanism

1. **ore, `threads.rs`.** `ThreadRef`, the id of the thread that asks for it
   (`ThreadRef::current()`), with `place(Cores::Fast | Cores::All) -> bool`. It is
   `sched_setaffinity` with a thread id, so any thread of the process can place
   another one, and no message goes through a busy frame thread. The fast cores are
   what `performance_cores` returns now, read once. `Cores::All` names every core
   that the process was started on, so a `taskset` on Linux holds; the kernel keeps
   those that the cpuset allows. `place_burst_worker` moves onto
   the same functions.
2. **alloy, a new `frame_threads.rs`.** One process-wide record: a slot for each of
   the two threads, and the placement in force. `sol-ui` registers at its start,
   `sol-raster` after the GL context stands, so that the threads a GL driver starts
   with it are not pinned. A slot is free again when its thread ends, and a new
   launch in the same Android process takes it over: the kernel gives the id of a
   thread that ended to another one. A thread that registers late gets the
   placement in force. `place_frame_threads(placement)` answers where they run.
3. **The pin comes back by one rule.** Android rewrites the affinity when the app
   changes its group (the background, a dialog over it). The main loop places both
   threads again when input arrives or a frame was shown and the last placement is
   `REPLACE_INTERVAL` (500 ms) old, or was refused. That covers the start of a
   motion, the return from the background and a change in the middle of an
   animation. It is two system calls for each half second with frames, and none at
   rest; while the OS refuses, it is two for each frame and each batch of input.
   When the outcome changes, `AlloyEvent::FramePlacement` tells lattice, and the
   app's `placement` follows. The event has no value, and lattice reads the policies
   when the engine runs the emit: a setter called while either waits in a queue must
   not be overwritten.
4. **A thread does not inherit the pin.** `ore::threads::spawn_worker(name, work)`
   starts a thread on all cores, and every worker of the workspace starts with it;
   a thread with a need of its own (an engine's stack size) calls `release()`
   first. The tokio runtimes of the hosts call it in `on_thread_start`. The sort
   worker keeps its own placement. A child process and a thread that a library
   starts (SDL's audio and camera devices) inherit too: `released(...)` gives the
   calling thread all cores for the time of that call.
5. **lattice, `policy.rs`.** A `Layered<PowerPreference>`, applied at once as the
   snapshot raster budget is. The snapshot carries the mode, the placement and the
   source. `plugins/app.rs` gets the setter and the member of the event.
6. **core, `policy.ts`.** The reader, the setter and the getter, as for the frame
   pacing.

## Decisions

By the maintainer, 2026-12-28:

- An app is smooth out of the box: the default is `"high-performance"`. The
  battery reading does not decide it. An app can switch while it runs.
- No over-engineering.

After the review of the item, the same day:

- The pin, without Android's hint session. The pin is needed anyway where there is
  no session, and a session is a second controller beside the cadence hold.
- Both frame threads, and no other thread.
- The names above. The cadence hold stays a policy of its own and does not change:
  it did not rise in a fling with the pin.

In this plan:

- Place by thread id from one place. Rejected: each frame thread places itself,
  which needs a message to each and waits for a busy one.
- Place again on a clock while frames flow. Rejected: on the return to the
  foreground, as it is not known if Android has moved the app by then, and it
  misses the other moves.
- `spawn_worker`, one function for every worker. Rejected: a `release()` written in
  each, which the next worker would forget.
- Release each thread we start. Rejected: accept the inheritance, as
  `"low-power"` would then leave the workers pinned.
- The nice value that a worker inherits stays as it is.

Rejected before: leave the default to the OS (that is the stutter), and raise the
threads only around an interaction (rules for its start and end, for a saving
nobody has read).

## Steps

1. ore: `ThreadRef`, `Cores`, `release`, `released`, `spawn_worker`, the burst worker
   on them, the child spawn, the audio and camera devices.
2. alloy: `frame_threads.rs`, the registration, the interval in the main loop.
3. The release in every thread of point 4, in alloy, forge, flux and lattice.
4. lattice: the policy, the env override, the setter and the event.
5. core and flux-types: the reader, the setter, the types, `runtimePolicies`.
6. Docs: `packages/core/agents/runtime-policies.md`, `agents/performance.md`,
   `docs/guides/performance.md`, `okf/design/frame-timing.md`,
   `packages/cli/agents/debugging.md` and the text of `get_policies`.

## Tests

| Where | What |
|---|---|
| ore, Linux | A thread placed by its id from another thread reads back that affinity; `release` gives all cores back; a child process does not inherit |
| ore | The choice of the fast cores from a list of capacities: three clusters, two, one, none |
| alloy | A late registration gets the placement in force; the interval places again, and not earlier |
| lattice | The layers, the env override over the app, the reload back to the default |
| core | The reader, the setter, `null`, and the TypeError |

A desktop CPU has one kind of core as a rule, so the tests place on a set of cores
that the test names. The real choice is read on the devices.

## Measurements, after the review of the code

| Device | Reading | Time |
|---|---|---|
| Tablet | The harness of the second reading in both modes, six recordings each; the affinity of every thread; the same after HOME and back | 10 min |
| Tablet | The maintainer flings the example with a finger | 2 min |
| Tablet, unplugged | A still app and a steady 60 Hz animation in both modes: battery current, temperature, frames per second at the start and the end | 30 min |
| Pixel 7 | Flings in both modes; the affinity after HOME and back | 15 min |

## Findings

The readings of the built version are in
[frame-thread-findings](../notes/frame-thread-findings.md).

## Open points

None. The gap that a garbage collection leaves is an item of its own:
[garbage-collection-pauses-a-fling](../backlog/garbage-collection-pauses-a-fling.md).

## Done looks like

- The flings of the example `packages/components/examples/virtual-list.tsx` run
  at more than 55 frames per second on the tablet, flung with a finger, with no
  series of late frames. One garbage collection in a recording does not count.
- An app at rest uses no more power than now, within the noise of the reading,
  and the cost of a steady 60 Hz animation is known and in the docs.
- `"high-performance"` is the default, and the app can read the policy and choose.
