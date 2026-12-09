---
title: Expose a physical display density
description: env gives displayScale (device pixels per logical pixel) but nothing physical, and the docs do not say what a logical pixel measures per platform, so an app cannot size touch targets or touch slop in millimetres; wanted a physical density on env, null where unknown.
tags: [core, environment, input, ore]
created: 2026-12-09
---

# Expose a physical display density

## Symptom

An app wants physical sizes: a touch slop that allows a fingertip to land
about 2.5 mm off its aim, or a zoomable view that stops zooming out before
its targets get smaller than a finger can hit (about 7 mm). `env` has
`displayScale` (device pixels per logical pixel) and the window size in
logical pixels, but nothing that gives a logical pixel's physical size: no
dpi, no millimetres per pixel, nothing on `capabilities` either.

So the app has to assume one, and the docs do not help it choose:
`docs/input.md` describes pointer coordinates only as "logical points" that
read the same on a phone as on a desktop monitor. On Android a logical pixel
is probably a dp (1/160 inch); on desktop it is closer to 1/96 inch; a touch
laptop or tablet can be anything. The only physical hint in core is a
comment on the swipe threshold in `src/swipe.ts` ("50 dp/s at the density it
assumes"), and core's own gesture thresholds have the same problem.

## What done looks like

- `env.physicalDensity` (name to settle; logical pixels per inch or
  millimetres per logical pixel), reactive like `displayScale` because a
  window moves between monitors, and `null` where the platform does not
  know.
- The docs say what a logical pixel is on each platform, so an app with
  `null` can still pick a constant per platform.
- Core's own thresholds (swipe velocity, pan slop) say which unit they
  assume, and use the density when it is known.

## What it involves

- ore reports the fact per display. SDL 3 gives the content scale but not
  the physical size everywhere: Android `DisplayMetrics.xdpi/ydpi`, iOS a
  per-model table or `UIScreen.nativeScale`, Windows `GetDpiForMonitor`
  (`MDT_RAW_DPI`), macOS `CGDisplayScreenSize`, Linux the Wayland
  `wl_output` physical size or the X11 EDID size, which is often wrong or
  zero, so `null`.
- lattice carries it next to the display scale; core exposes it in
  environment.ts.
- A docs section on logical pixels per platform.
