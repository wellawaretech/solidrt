---
title: Make a test's window size land reliably
description: An app test with { size } sometimes mounts at the run's window (1280x720) instead of the size it set; seen four times in CI on "a size alone keeps scale 1", while the same commit passes on rerun.
created: 2026-11-04
completed: 2026-12-28
---

# Make a test's window size land reliably

## Symptom

`packages/test/tests/app.test.tsx`, "a size alone keeps scale 1"
(`{ size: [500, 400] }`), fails in CI on Linux some of the time:

```
Expected: an object matching {width: 500, height: 400}
Received: {x: 0, y: 0, width: 1280, height: 720}
Outline:
  window 0,0 1280x720
    text "narrow" 0,0 1280x27.24
```

The mount waited for the window, and the window it got was the run's. The
"narrow" text shows that the app saw a narrow window at some point and
then laid out at 1280x720. The test before it (`{ scale: 2 }`) passed.

Seen in CI four times, always on this test; the same code passed on a
rerun.

## Cause

Not the order of the commands, which this item first suspected: lattice
sends `EmitInitEvents` before it evaluates the test file, and it is the only
sender, so the run's resize always comes before the test's.

The gap between the two is the cause. Core draws its first frame on the
first resize it hears (`packages/core/src/window.ts`). The body of a test ran
at once, and `mount` waited for the test's size only after it had rendered.
When the app got a turn between the two resizes, it drew frame 0 at the run's
size. The second resize then reached the signals (the "narrow" text) and
native layout's window size and asked for a frame, but a stepped app gets its
frames from the test, and the test had not run one yet.

Any test with a size or a scale could fail so. Under a CPU limit, 6 of 6300
sized tests failed, and none of 6300 that waited for the window before the
mount.

A test without a size had the mild form: its body started before any resize,
so `windowSize()` read 0 x 0 on the first line, and an app mounted there
rendered at that size first. Only a file with an `await` at its top level
could have the size in time.

## Decision

`test()` in `@solidrt/test` waits for the window before it runs the body: for
the run's size, and then for the size the test sets. The body, and the app it
mounts, see one window from the first line, as on a display, where lattice
replays the geometry before the first render.

The tests for it are in `packages/test/tests/app.test.tsx`: two read the
window on the first line, before a mount, and one counts the resizes an app
hears. Each fails without its wait.
