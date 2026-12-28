---
title: Frame threads on the fast cores, the readings
description: The readings behind the power preference of 2026-12-28 (flings on an SM-T500 and a Pixel 7 in both modes and with a finger, the affinity of every thread, the CPU power of both modes from the Pixel's rail meters, the desktop test runs), and how to read the power of an app on a phone over USB.
created: 2026-12-28
---

# Frame threads on the fast cores: the readings

The item is [frame-thread-on-fast-cores](../done/frame-thread-on-fast-cores.md).

## The built version on the SM-T500 (2026-12-28)

The harness of the second reading, a release player of the finished code, six
recordings each, in an interleaved order, the hold on `"auto"`.

| Mode | Frames per second | Frames of more than 40 ms |
|---|---|---|
| `"low-power"` | 51, 34, 53, 52, 48, 51 | 4 to 28 |
| `"high-performance"` | 58, 58, 57, 58, 58, 58 | 2 or 3 |

- The hold rose to 3 in the slowest `"low-power"` recording, and in no
  `"high-performance"` one.
- By default `sol-ui` and `sol-raster` have the affinity 4 to 7, and every other
  thread 0 to 7: the glyph workers, `sol-events`, tokio's, and, while a sound
  plays, SDL's audio thread and `AudioTrack`.
- `"low-power"` while the app runs gives both threads 0 to 7; `null` pins them
  again. `placement` follows.
- In the background every thread of the process has 0 to 3. 0.4 s after the return
  both frame threads are on 4 to 7 again.
- A second thread named `sol-raster`, which the GL driver starts late, inherits
  what `sol-raster` has at that moment. Nothing of ours can release it.
- A second start of the activity got a new process here, so the takeover of the
  slots in one process is covered by the unit test only.

## The Pixel 7 (2026-12-28)

Three sizes of core (capacities 158, 763 and 1024), 90 Hz, the same player and
harness.

- Flings, six recordings each: 87 to 89 frames per second in `"low-power"`, 89 in
  `"high-performance"`, at most one frame of more than 40 ms in each. The hold
  stayed at 1. The OS spreads `sol-ui` over all eight cores by itself here; this
  phone does not need the pin, and does not lose by it.
- The affinities, the switch at runtime, the audio threads, the background and the
  return: as on the tablet. `mali-compiler`, a thread the GL driver starts late
  from `sol-raster`, inherits the pin.
- Power, from the phone's own rail meters (perfetto, `android.power` with
  `collect_power_rails`; they also work with USB connected), 6 to 8 s each, the
  modes in alternating order. The sum of the three CPU rails, mean:

| App | `"low-power"` | `"high-performance"` | Readings each |
|---|---|---|---|
| At rest, no frames | 41 mW (27 to 63) | 41 mW (30 to 69) | 8 |
| One moving rectangle, 90 frames per second | 89 mW (85 to 96) | 101 mW (96 to 108) | 3 |
| A list flung without a pause, 83 frames per second | 334 mW (212 to 412) | 319 mW (214 to 375) | 3 |

  All rails together read 350 to 760 mW with the rectangle or at rest, so the 12 mW
  are about 2%.
- This replaces the planned reading on the unplugged tablet: the tablet has no
  meter that the shell can read, and its battery gauge is too coarse for 12 mW.

## macOS and Windows (2026-12-28)

The library tests of ore, alloy, forge, flux and lattice. One alloy test failed: a
`ThreadRef` was an empty type off Linux, so every two threads were equal, and the
end of an old frame thread emptied the slot of the new one. It places nothing on
those platforms, so no app saw it. A `ThreadRef` now holds the standard library's
thread id there, and `two_running_threads_are_never_equal` guards it. With that,
all five suites pass on both, and ore compiles for iOS.

## With a finger, on the SM-T500 (2026-12-28)

The maintainer flung the same list for 39 s of motion: "sometimes a big stutter,
most of the time flawless". The recording: 58.8 frames per second, the hold at 1,
no series of late frames, and ten single gaps of 66 to 84 ms (four more of 48 to
50, three of them right after one of the ten). Their length is that of the garbage
collections profiled before; this recording was not profiled. That is
[garbage-collection-pauses-a-fling](../backlog/garbage-collection-pauses-a-fling.md).
