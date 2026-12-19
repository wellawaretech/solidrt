---
title: Touch thresholds from the platform, and a physical density where the OS knows it
description: Landed 2026-12-18 and read on Android and Windows - Android's ViewConfiguration feeds runtimePolicies.touch (source "platform"), env.pointsPerMm reads Android's xdpi/ydpi, Windows' raw DPI, macOS' CGDisplayScreenSize and the EDID of the one display on Wayland, null elsewhere; both are replayed into a new engine so the first frame has them. Android's display-size setting is followed live (density in configChanges, ore owning the scale SDL reads once). Left - a TV read.
tags: [core, environment, input, ore]
created: 2026-12-09
---

# Touch thresholds from the platform, and a physical density where the OS knows it

## Symptom

Core's gesture thresholds were logical-pixel constants. A logical pixel is
a different physical size on every platform (and on Android on every
device), so one constant cannot match what the OS's own toolkit does.
Separately, an app sometimes wants a physical size: a zoomable view that
stops zooming out before its targets get smaller than a finger (about
7 mm). `env` had `displayScale` and the window size, nothing physical.

## The decision

No guessing. The thresholds are the platform's own answer, in the
platform's own unit; where the platform has nothing, the runtime's
constants stay, named as the fallback. Physical density is a fact or
`null`: no model table, no nominal value. An app that needs millimetres
handles `null` itself.

## Landed

The core surface (2026-12-09, 2026-12-10; 446640a1, 1c2f3558,
[runtime-policy-registry](../done/runtime-policy-registry.md)):
`runtimePolicies.touch` with `setTouch` and the read-back, `env.pointsPerMm`,
the test window's `touch` and `pointsPerMm` options.

The native glue (2026-12-18):

- ore, behind `window`: `Window::touch_metrics` (`window/touch_tuning.rs`)
  and `Window::points_per_mm` (`window/density.rs`), and the events
  `PlatformEvent::TouchMetrics` and `PlatformEvent::DisplayDensity`. The
  watch re-queries both on the SDL events after which they can differ (a
  display added, removed, its mode or content scale changed, the window on
  another display or at another scale) and emits on change.
  `PixelSizeChanged` is not among them: a window resize changes no
  density, a mode change does. The window's display-scale event has no
  sdl3 crate variant and arrives as `Unknown` (on Wayland it is the
  surface's preferred scale, which moves apart from the output's events).
- alloy passes both through (`AlloyEvent`, the init bundle) and reads them
  before its loop (`App::display_facts`, `alloy::DisplayFacts`). lattice
  tracks the last delivered values and replays them into every engine it
  builds, beside the geometry: alloy's init bundle reaches an engine after
  its entry module has run, so without the replay the first frame read the
  fallbacks (seen on the tablet: density one frame late).
- Android's display-size setting, live: `density` is in the activity's
  `configChanges` (before, a change recreated the activity and the runtime
  quit). SDL reads the density once, at video init, and drops every later
  push (`Android_ScreenDensity`, SDL_androidvideo.c), with no public call to
  set a display's content scale; so `SolidRTActivity.onConfigurationChanged`
  reports `densityDpi` to ore (`window/reported_scale.rs`), whose
  `Window::display_scale` reads it in place of SDL's from then on, and the
  watch reports a resize and the display facts when the scale moves.
- flux emits the sticky `touchMetrics` (`metrics`: only the published
  fields, or null) and `displayDensity` (`pointsPerMm`, or null); core
  subscribes to `displayDensity` with the first read of `pointsPerMm()`,
  and to `touchMetrics` when the app starts (`environment.ts`: `touch.ts`
  is on the runtime-free `@solidrt/core/input` entry, which imports no
  runtime module).

Per platform:

- Thresholds. Android: `ViewConfiguration` of the activity over the
  display scale; `getScaledTouchSlop` for tap and pan,
  `getScaledDoubleTapSlop`, `getScaledMinimumFlingVelocity` for the swipe
  velocity; no swipe distance (the fallback). Left out:
  `getScaledPagingTouchSlop` and `getScaledMinimumScalingSpan` (no site
  takes them), and the timeouts (they map onto `DOUBLE_TAP_MS` and the
  long press, but would add fields to `TouchMetrics`). iOS: nothing; UIKit
  publishes no values and the fallback is in iOS points. The desktops:
  nothing.
- Density. Android: `DisplayMetrics.xdpi/ydpi`, null where both equal
  `densityDpi` (the bucket reported for the panel). Windows: `GetDpiForMonitor`
  with `MDT_RAW_DPI` on SDL's `HMONITOR` (SDL makes the process per-monitor
  v2 aware by default, which the raw value needs). macOS: `CGDisplayScreenSize`
  against the display's bounds in points (`objc2-core-graphics`), null
  where it reports CoreGraphics' own 72 dpi estimate. Linux, Wayland: SDL
  keeps the output's connector name to itself (`wl_output_name`; its
  display name is the description), so the EDID is read only when there is
  exactly one enabled DRM connector with an EDID, SDL sees one display,
  and that display's mode is the EDID's preferred timing's pixels (either
  way round): one display and one connector can still be two screens (a
  nested compositor, waypipe). The size is the preferred timing's, in mm,
  and must agree within 1 cm with the base block's whole centimetres where
  those are given: some EDIDs put centimetres in the timing, which the
  range check misses below about 100 dpi. X11 and iOS: null.
- One plausibility check for all (`points_per_mm`): 0.5 to 40 physical
  pixels per mm, x and y within 1.25 of each other; a display rotated to
  portrait has its mm size turned to match its pixels.

## Reads

- Tablet (SM-T500, 2026-12-18): `touch()` reads `source: "platform"`,
  tap and pan 8, double tap 150, swipe velocity 50 points per second (the
  swipe distance stays 24). `pointsPerMm` 5.913 at scale 1.5, from
  225.8 x 224.8 dpi (a 10.4 inch 2000 x 1200 panel is about 224 ppi). Both
  in the first frame once replayed.
- Tablet, display size 240 to 280 dpi and back (2026-12-18): the app
  lives on and follows: scale 1.75, 1142 x 613 points, `pointsPerMm`
  5.068, the touch tuning re-read (Samsung answers double tap 100 and
  swipe velocity 50.3 there); back to 1.5 and 5.913. The picture lays out
  at the new scale, not stretched.
- Review (2026-12-18, an Opus agent): the EDID cm check, the mode match,
  the window's display-scale event and a touch publish skipped when
  unchanged (each engine build delivers the facts twice) came from it.
- Linux desktop (Hyprland, two monitors): `source: "runtime"` and
  `pointsPerMm` null, as the single-connector rule says. The EDIDs here
  parse to 597 x 336 mm (the compositor's 600 x 340 is the cm bytes).
- Windows PC (a 21.5 inch 1920 x 1080 monitor at scale 1, 2026-12-18):
  `pointsPerMm` 4.0157 in the first frame, that is 102 raw dpi; the panel
  is 1920 pixels over 476 mm, 4.03. Windows reports whole dpi, so the
  value is within about 0.5 percent. `touch()` reads "runtime".
- macOS: builds clean and the unit tests pass on the Mac mini; no runtime
  read (the ssh account has no GUI session, so CoreGraphics lists no
  display). The read is a line in [tiny](../tiny.md).

## Left

- A TV read: Android TVs often report `xdpi`/`ydpi` that are not the
  panel's and differ from `densityDpi`, which passes both the bucket and
  the range check (a TV is a 10-foot UI, where millimetres mean little,
  but the fact must still not be wrong).
- What `MDT_RAW_DPI` answers for a display without a size (a projector,
  a virtual display): the documentation names no fallback, and the PC has
  none to try.
- The crash on exit after an activity destroy: before `density` was in
  `configChanges`, a display-size change destroyed the activity, the
  runtime quit, and this dev build then died with SIGSEGV on an arbitrary
  thread (with the new glue stubbed out too; the installed stock player
  quit cleanly). The density no longer gets there; another destroy
  might.
