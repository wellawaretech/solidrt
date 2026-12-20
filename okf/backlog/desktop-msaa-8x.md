---
title: Desktop MSAA at 8x
description: Measure first: whether 8x MSAA on a 1x desktop display is visibly better than 4x for thick diagonal strokes and curves, and what it costs on an iGPU; build an app knob with a scale-based default (8 below scale 2, 4 on tilers) only if the look and the cost say so.
created: 2026-08-27
---

# Desktop MSAA at 8x

## Next: measure first (2026-12-19)

The section below holds the outcome of the 2026-12-19 review of the parked items, as the maintainer accepted it. Where it and the older text disagree, it wins. This is an engine: the item is decided on its merits, not on demand (GUARDRAILS.md section 1).

Still true: `MSAA_SAMPLES = 4` (alloy/src/gl/rig.rs), and anvil has no coverage
AA for paths (anvil/src/contract.rs). No sample-count knob exists for the
window.

Measure:
- A release client at 4x and at 8x (a local edit of the constant).
- The laptop's Intel iGPU and the Windows box, each on a 1x display at 1080p.
- Objective check: a scale-1 `/texture` read of the line-points tile holds 5
  colours at 4x and should hold 9 at 8x.
- Cost: frame GPU time from `/stats` for line-points and for a full-window UI
  (the components gallery), 60 s each; `GL_MAX_SAMPLES` per driver.
- The maintainer's look, side by side at 1x, at thick diagonal strokes and
  curves.

Decision rule: build if the look says visibly better and the frame GPU time
grows by less than 1 ms (or 10 percent) at 1080p on the iGPU; otherwise close
with the numbers in a note. If built: the default follows the display scale
(8 below scale 2, 4 at 2 and above), 4 stays on every tiler (Android, iOS), and
the count gets an app knob with that default, per the API design rule. Prior
art: Chromium picks a recommended sample count by display density; Godot
(`msaa_2d`) and Unity (`QualitySettings.antiAliasing`) expose the count.


Observed 2026-08-27 on a 1x desktop display: solid 8 px yellow polyline
strokes (line-points example) look "a little bit jagged". A scale-1
capture of the tile holds exactly five colours: background, the stroke, and
coverage at 25%, 50% and 75%. That is the 4x MSAA every rig rasterization
runs at (`MSAA_SAMPLES = 4`, alloy/src/gl/rig.rs). The observation was
made on Impeller; anvil keeps the same shape for paths: a path draws as a
lyon mesh (anvil/src/renderer/mesh.rs) with no analytic anti-aliasing and
relies on the multisampled target (the shape program's rounded rects and
ovals have analytic edges; a plain rect's edges are MSAA's too), so a
path's edge pixel takes at most four intermediate values. It applies to fills,
solid strokes and dashes alike (the dash walker's curve pieces are not
involved, see [path-dashing](../done/path-dashing.md)).

Lever: the sample count. On desktop the window is single-sample and each
frame rasterizes into the multisampled offscreen rig, resolved into FBO 0
(alloy/src/gl/context.rs, `render_display_list_to_window`); the rig already
clamps to `GL_MAX_SAMPLES` (alloy/src/gl/draw.rs). Going to 8x is one
constant for desktop: eight coverage levels, at the price of doubling the
rig's multisample storage and fill bandwidth for a window-sized target
(the resolve stays one pass). Android must keep 4x: its backbuffer is
multisampled in-tile at swap and 4x is the count that class of GPU runs at
full rate ([android-surface-swap-latency](../done/android-surface-swap-latency.md)),
so the constant becomes per-platform.

Parked by the user on 2026-08-27 ("leave it"). If picked up: split the
constant (desktop 8, Android 4), rebuild, judge by eye on a 1x display and
read the paint cost from `/stats`; revert the line if not worth it.
Analytic coverage AA (Skia quality) would need a different rasterizer and
is out of scope.
