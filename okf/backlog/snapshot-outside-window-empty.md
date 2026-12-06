---
title: A captureSnapshot of a node outside the window comes back empty
description: Reported: a laid-out node placed outside the window captures as blank pixels with no error, so a bake has to mount its cells in batches that fit the screen; the paint walk suspends culling while a capture is pending, so the code intends this to work, and no test covers it.
created: 2026-12-04
---

# A captureSnapshot of a node outside the window comes back empty

## Symptom

Reported, not yet reproduced here. An app bakes many small cells: a grid
of laid-out `<view>` cells, each holding a `<text detached>`, with
`captureSnapshot(id)` on every cell once its ref arrives. A cell that
falls outside the window comes back with the right size and no ink. The
promise resolves and nothing is logged. The app mounts the cells in
batches small enough to fit a phone screen in portrait and steps through
them across frames.

## What the code intends

Off-screen capture is meant to work:

- The child walk in `alloy/src/rendertree/composite.rs` skips the
  viewport cull while `has_pending_captures()`: "captures are serviced
  by the walk reaching their node, on screen or not."
- `service_captures` records the node through `isolated_walk`, which
  takes the cull rect away for the subtree.
- `snapshot_node` likewise drops the cull for a boundary raster.

So the empty result comes from something else. Candidates, unchecked:

- A clip on an ancestor (an `overflow` clip, a scroll container) that
  still applies, or a cull that one path does not lift.
- The text inside: its glyph cells or its shaping deferred for a text
  that is not on screen, so the capture paints before they exist.
- The raster budget deferring the capture's text, with the capture
  taken before the deferred work lands.

No test calls `captureSnapshot` on a node outside the window.

## Done looks like

- A test in `tests/` (an app test on the headless client) that captures a
  laid-out `<text>` placed fully outside the window and asserts ink,
  next to the same text on screen for comparison.
- Either the capture holds the ink, or, if off-screen capture is
  deliberately not supported, the promise rejects with a reason and the
  `captureSnapshot` doc comment says so. A blank result with no error is
  not acceptable either way.

## Related

- [font-handle-fallback-and-discovery](../done/font-handle-fallback-and-discovery.md):
  the glyph bake that hit this should use `flux:font` instead, but other
  bakes (an SVG, a themed view) take the same route.
