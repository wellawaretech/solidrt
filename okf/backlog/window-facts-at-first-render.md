---
title: Give a new engine every window fact before its entry runs
description: On a display the window's size reaches a new engine before its entry evaluates (a replay queued at the build), but the other init facts (refresh rate, theme, input devices, orientation, gamepads, pointer lock, cadence hold) still arrive through alloy's EmitInitEvents answer, which loses the race to the entry, so the first render reads their defaults. A stepped run (a test, a render) has no replay at all. Several core readers of sticky facts still write the replay into a fresh signal, so their first read outside a flush reads the default even when the fact is there.
created: 2026-12-14
---

# Give a new engine every window fact before its entry runs

## Symptom

A new engine learns the window through alloy's EmitInitEvents answer. That
answer runs in lattice's event task, behind the engine's build, while the
entry module evaluates first: closures queued on the engine between its
build and the evaluation drain ahead of it (flux's engine run), events
from the event task do not. So the app's first render reads defaults for
every fact it has not been given yet:

- The refresh rate reads 60 until the real rate lands.
- The system theme and the display orientation read "unknown".
- The input devices read their defaults, and so do the policies derived
  from them (frame pacing, the cadence hold) until the InputDevices event.
- Gamepads, the pointer lock and the cadence hold read their defaults.

A first render that branches on one of these (a dark theme, a layout for
landscape, a hint for touch) renders once with the default and again with
the fact, one frame later.

The window's size had the same gap (a first render read 0 x 0, and a
`fontSize` from the width threw) and is fixed on a display: lattice seeds
a cell with `App::window_geometry`, read on the main thread before alloy's
loop starts, keeps it current from the Resize arm, and replays it into
every engine built while the app is visible, beside the visibility
(lattice `ui_thread`).
Core's `windowSize()`, `safeArea()` and `displayScale()` take the sticky
replay as their signals' initial values (`ensureResizeState`,
`packages/core/src/window.ts`), so their first read is the real window.
(The throw itself is gone everywhere: a `fontSize` of 0 draws nothing.)

Three gaps remain around the size:

- An engine built while the app is hidden (Android: a dev push or a
  player navigation in the background) is not replayed. The size would
  start core's first frame, and a frame while hidden can block the UI
  thread until the return: a whole text atlas upload (after an app
  switch's font reset) is a blocking GPU call, and the GPU gate is closed
  in the background (alloy `gpu_gate.rs`). Such an engine reads 0 x 0
  until alloy's resize, as before.

- A stepped run (a test, a render) is not replayed. A test sets its own
  window (`setWindow`) after the engine's build, through alloy's command
  channel, and the resize that answers it arrives through the event task.
  A replayed base size made core's first frame (bootstrapped on the
  first resize, `packages/core/src/window.ts`) run at the base size before
  the test's size landed, and `mount` returned on that layout. So a
  test's first render reads 0 x 0, as before.
- A test with `{ size }` (or `{ scale }`) has no way to have its own
  window at its first render.

A replayed fact is no help to a core reader that writes the replay into
the signal it just created: `on()` replays a sticky value synchronously,
and a Solid 2.0 write is not visible to a read in the same pass, so the
first read outside a flush (a render's JSX, a module's top level) reads
the signal's default. `ensureVisibilityState`, `ensureResizeState` and
the cadence hold (`cadence.ts`) seed their signals from the replay; these
readers of sticky events still write after creation:

- `ensureDevicesState` (`inputDevices`), `ensureSystemThemeState`
  (`systemTheme`), `ensureOrientationState` (`displayOrientation`),
  `ensureAvailabilityState` (`availability`) and `ensurePermissionState`
  (`permission`), in `packages/core/src/environment.ts`.
- `pointerLocked()` (`pointerLock`), in `packages/core/src/window.ts`.
- `gamepads()` (`gamepads`), in `packages/core/src/gamepad.ts`.

The refresh rate is a plain variable in `window.ts` (`refreshRate`, set
from `displayRefreshRate` by the frame subscription), not a signal: it
reads 60 until the event reaches it, a replay gap rather than this one.

## Done looks like

Every fact the EmitInitEvents answer carries is in the engine before the
entry evaluates, read where alloy reads it now, with the same values the
answer sends later (duplicates are harmless: the facts are sticky and core
dedupes), and core's readers return them at their first read. A test's
own size and scale are in place at its first render.

## Involves

- alloy has the readers: `current_system_theme_event`,
  `current_input_devices_event`, `current_orientation_event`, the
  refresh rate the loop holds, the gamepads snapshot, the window's pointer
  lock and the cadence state. Most are main-thread reads, so the values
  are read before `App::run` (as `window_geometry` is) or kept in lattice
  from the events, as the size cell is.
- lattice replays them at the engine build, next to the size and the
  visibility, and folds the InputDevices replay into the policy defaults
  the same way the event arm does.
- core: seed the readers listed above from the sticky value rather than
  a write, as `ensureResizeState` and `ensureVisibilityState` do.
- For a test's size: deliver `setWindow`'s resize to the engine
  synchronously, or seed the test engine with the test's window before its
  file evaluates; then the replay can cover stepped runs too.
