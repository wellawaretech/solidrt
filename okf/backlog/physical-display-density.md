---
title: Touch thresholds from the platform, and a physical density where the OS knows it
description: core's gesture slops and swipe limits are logical-pixel constants that are the same on a phone and a monitor, and env has nothing physical; wanted the platform's own touch tuning in core's runtimePolicies (Android's ViewConfiguration, UIKit's points, logical pixels for a mouse) with override and read-back, and separately env.pointsPerMm as a pure fact, null where the OS does not know, no nominal fallback anywhere.
tags: [core, environment, input, ore]
created: 2026-12-09
---

# Touch thresholds from the platform, and a physical density where the OS knows it

## Symptom

Core's gesture thresholds are logical-pixel constants: `TAP_SLOP`
(gesture.ts), `PAN_SLOP` (pan.ts), `SLOP` (transform.ts), `DOUBLE_TAP_SLOP`
(double-tap.ts), `SWIPE_MIN_DISTANCE` and `SWIPE_MIN_VELOCITY` (swipe.ts).
A logical pixel is a different physical size on every platform (and on
Android on every device), so one constant cannot match what the OS's own
toolkit does, and `packages/core/docs/input.md` describes pointer
coordinates only as "logical points" without saying what one measures.

Separately, an app sometimes wants a physical size: a zoomable view that
stops zooming out before its targets get smaller than a finger (about 7 mm).
`env` has `displayScale` and the window size, nothing physical.

## The decision

No guessing. A first version of this item converted the thresholds to
millimetres through a per-platform nominal density where the real one is
unknown; that is a guess dressed as a measurement, always used on iOS and
on desktop touch, and on Android it would make our slop differ from every
other app on the device. Instead:

- The thresholds are the platform's own answer, in the platform's own unit.
  Android publishes them; iOS behaves in points; a mouse is tuned in logical
  pixels. Where the platform has nothing, today's constants stay, named as
  the fallback.
- Physical density is a fact or `null`. No model table, no nominal. An app
  that needs millimetres handles `null` itself, explicitly.

The two halves are independent. The thresholds come first; the density can
wait for an app that needs it.

## Before the compatibility freeze

Backwards compatibility freezes the surface, not the glue: the env fields,
the override, the test-window options, and whatever core exports today. The
platform code only changes the values behind that surface. So the core half
lands before the freeze, with every source reporting the fallback:

- the gesture-metrics module, `runtimePolicies.touch` with `source`, the
  override and the read-back, the six sites reading it, the test-window
  option;
- `env.pointsPerMm`, always `null` for now, so the name and the `null`
  contract are fixed and no app learns to live without it;
- the exported `TAP_SLOP` in gesture.ts retired behind
  `runtimePolicies.touch`, so it does not freeze as public API.

The Android ViewConfiguration glue and the density sources follow after the
freeze with no API change.

The touch tuning moves into the policy surface before the freeze
(okf/backlog/runtime-policy-registry.md, decided 2026-12-09): `env.touch`
becomes `runtimePolicies.touch` and the source value `"fallback"` becomes
`"runtime"`. Read `env.touch` and `source: "fallback"` below as those
names; `env.pointsPerMm` stays on env, a fact with no setter.

## What done looks like

### Thresholds

- `runtimePolicies.touch`: the touch tuning in effect, in logical points
  and points per second: `tapSlop`, `panSlop`, `doubleTapSlop`,
  `swipeMinDistance`, `swipeMinVelocity`, plus `source: "platform" |
  "runtime" | "app"` (`"runtime"`: the fallback constants).
  Reactive: it follows the display scale (Android reports device pixels).
- Mouse and pen keep the logical-pixel constants: slop for a mouse is about
  pointer jitter, not fingers. The six sites pick by pointer type.
- The app can override any field (`setTouch`) and read back what is in effect
  (API rule: no hidden policy).
- Headless and tests: the fallback values; the test window takes a `touch`
  override next to `size` and `scale`.
- The docs say what each platform supplies and what the fallback is.

### Density

- `env.pointsPerMm`: logical points per millimetre on the window's display,
  one number (the mean of x and y), `null` where the OS does not know or
  reports an implausible value. Not "dpi": Windows calls 96 x scale its
  "logical DPI", which is exactly the non-physical number this is not.
- Reactive: changes on a move to another display (also at the same scale,
  with no pixel size change), on a display scale change, and on Android
  when the user's display-size setting changes the dp.
- Headless and tests: `null` by default; the test window takes a density.
- The docs say millimetres mean nothing on a TV (a 10-foot UI) or for a
  mouse, and that `null` is a normal answer the app must handle.

## What it involves

### Thresholds

ore, behind the `window` feature, answers per platform:

- Android: `ViewConfiguration.get(context)` through the existing JNI glue:
  `getScaledTouchSlop`, `getScaledPagingTouchSlop`, `getScaledDoubleTapSlop`,
  `getScaledMinimumFlingVelocity` (device pixels and px/s; the shared code
  divides by `display_scale`). `getScaledTouchSlop` serves tap, pan and
  transform; swipe distance stays the fallback constant (Android has no
  swipe distance, only the fling velocity). Check the remaining getters
  (`getScaledMinimumScalingSpan`, the timeouts) before planning, and take
  what maps onto a site we have.
- iOS: no public API. UIKit's behaviour in points is what every iOS app
  matches, so the values are points constants in ore's iOS module, named as
  such, not a density conversion.
- Desktop (Windows, macOS, Linux): `None`; touch on a desktop is rare and
  the OS toolkits do not publish a touch slop. The fallback applies.

A `PlatformEvent::TouchMetrics`, built like `DisplayRefreshRate` in
`platform/watch.rs`: sent at init, recomputed on `DisplayScaleChanged`,
emitted on change. alloy, lattice and flux pass it through (`AlloyEvent`,
the init bundles, `alloy_plugins/events.rs`, the stepped host, the test
window).

packages/core: one gesture-metrics module holding the fallback constants
(the six values that exist today, with the comment that they are logical
pixels), the per-pointer-type selection, the override and the read-back;
the six sites use it. `packages/core/docs/input.md` gets a section on
logical pixels per platform and where the touch tuning comes from.
`AGENTS.md` gets the trap: a constant in logical pixels is not a physical
size, read `runtimePolicies.touch`.

### Density

ore, behind the `window` feature: each platform answers the display's
physical pixels per mm or `None`; one shared formula divides by the
window's `display_scale`; one plausibility range (named constants) turns
garbage into `None` (Android OEMs that report the density bucket instead of
the panel, EDIDs with 0 or an aspect-ratio code in the size bytes,
projectors).

- Android: `DisplayMetrics.xdpi/ydpi` of the window's display, via JNI.
- Windows: `GetDpiForMonitor` with `MDT_RAW_DPI` on the window's monitor
  (the `Win32_UI_HiDpi` feature of the pinned `windows` crate).
- macOS: `CGDisplayScreenSize` (mm) over the display's pixel width
  (`objc2-core-graphics`, a new crate of the objc2 family already in the
  graph).
- Linux, Wayland: SDL owns the `wl_output` listener and does not expose its
  geometry. Read the EDID from `/sys/class/drm/*/edid`, matched by connector
  name (a Wayland output's name is its DRM connector name). No new crate.
- Linux, X11: output names do not reliably match the DRM connectors: `None`.
- iOS: `None`. `UIScreen.nativeScale` is pixels per point, not physical,
  and a model table is a guess with a maintenance bill.

SDL does not help: SDL 3 removed SDL 2's `SDL_GetDisplayDPI` on purpose
(unreliable), so nothing physical comes from SDL, `sdl3::sys` included.

A `PlatformEvent::DisplayDensity`, built like `DisplayRefreshRate`: sent at
init, recomputed on `WindowEvent::DisplayChanged`, `DisplayScaleChanged` and
`PixelSizeChanged` (ore translates the first two nowhere today), emitted on
change. Not a field of `Resize`: `Resize` fires on `PixelSizeChanged` only,
so a move between two monitors at the same scale would never report the
new density. Pass-through in alloy, lattice and flux as above;
`env.pointsPerMm` beside `displayScale` in `window.ts`; the test window
option and `src/test/docs.md` in packages/cli.

## Open decisions

- The iOS points constants: which values, and from where (UIKit's observed
  behaviour; no documentation exists).
- Density: in this item after the thresholds, or a follow-up once an app
  needs it.
