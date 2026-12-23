---
title: Masks and forward filters - an alpha mask on a subtree, a filter on a subtree, and the filter cases anvil drops with a warning
description: Clips are rects, rounded rects and ovals and the only subtree filter is the backdrop's, so an app cannot fade a list's edge through a gradient mask or blur a card rather than what is behind it; anvil also warns and drops an image filter on a draw's paint and a mask filter on a texture draw, has no inner shadow, clamps mirror and repeat blur edges and uses the x radius for elliptical corners.
created: 2026-12-23
---

# Masks and forward filters - an alpha mask on a subtree, a filter on a subtree, and the filter cases anvil drops with a warning

From the crate reviews of 2026-12-10 in [okf/review/](../review/): alloy
Missing 7, anvil Missing 7. Filed by the triage of 2026-12-23. The path
clip of the same alloy entry is
[parse-svg-clip-path](parse-svg-clip-path.md); the blur reads are
[anvil-texture-and-mask-blur-reads](anvil-texture-and-mask-blur-reads.md).

## Problem

- alloy's view holds `backdrop_filter` only
  (`alloy/src/rendertree/kinds/view.rs`). There is no filter on a subtree's
  own picture (blur a card, not its backdrop) and no alpha mask node.
- anvil, each with a warn today (`anvil/src/renderer/record.rs`): an image
  filter on a draw's paint rather than on a layer; a mask filter on a
  texture draw; `Mirror` and `Repeat` blur edge modes, which clamp;
  elliptical corner radii, which use the x radius. No inner shadow.
- Not in this item, by size: morphology, displacement, lighting, offset and
  compose filters, and a runtime-effect filter over a layer. They go to
  the horizon if someone makes the case.

## Prior art

CSS `mask-image`, `filter` against `backdrop-filter`, and inset
`box-shadow`; Skia's `saveLayer` with an image filter and `SkMaskFilter`;
Flutter's `ShaderMask` and `ImageFiltered`. The CSS names and shapes are
the ones to keep (GUARDRAILS, "Start from prior art").

## What it involves

- anvil: a layer already takes a blur and a color matrix. The mask is a
  second layer multiplied in at composite; the forward filter is the
  existing layer filter reached from a view.
- alloy: `filter` and `mask` on the view kinds that take `backdrop_filter`
  today, with the same damage and snapshot rules.
- core: the props, matched across the packages that have the concept
  (look sideways: what 2d and 3d views do).
- The four warn cases either draw correctly or become a documented
  left-out with the warn kept.

## Done looks like

- A view with `filter: blur` blurs its own subtree; a view with a gradient
  mask fades its content; both under a transform and a clip.
- An inset shadow on a rounded rect.
- Each of the four warn cases is drawn or documented, none silent.
- Pixel tests in alloy for each, and the pass count read on the TV.
