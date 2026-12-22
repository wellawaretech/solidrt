---
title: The core keeps a billboard's bound
description: A 3d sprite's index bound is a JS-kept local box recomputed on the sprite's own scale writes, which costs every setTransform scale write and misses a non-uniformly scaled ancestor, a scale the core animates and a z scale of 0; the core derives a billboard bound at flush from the world columns instead.
created: 2026-12-22
---

# The core keeps a billboard's bound

From the review of texture-anchor-and-frame-pivot (wave-asset-conversion,
maintainer decision of 2026-12-22, "split"): planned for
[wave-sprites-and-frame-time](wave-sprites-and-frame-time.md), beside
[2d-group-axis-scale](2d-group-axis-scale.md), which changes the same core
pose path.

## Symptom

A 3d sprite faces the camera, so its drawn quad turns while its node does
not. Its index bound (culling, `scene.pick` candidates, raycast, volume
queries, collisions) is a local box that `@solidrt/3d` recomputes in JS on
the sprite's own scale writes (`SceneHooks._rescaled` from `setTransform`).
That costs every scale write (measured: +19% for any node, +78 to +97% for
sprites, 10,000 writes per frame) and misses what JS does not see: a
non-uniformly scaled ancestor, a scale the core animates (a transition, a
clip, a spring) between two aspects, and a z scale of 0 (the box goes flat
while the quad still draws).

## Work

- alloy spatial core: a billboard bound form on a node (anchor fractions
  `mx`, `my`), derived at the flush from the world columns 0 and 1: the
  sphere of radius `hypot(mx * |c0|, my * |c1|)` about the world position.
- flux:spatial: the binding (the name is decided in this item's plan; e.g.
  `setBillboardBounds(node, mx, my)`).
- `@solidrt/3d`: sprites use it; the `_rescaled` hook and the JS box go;
  the docs drop the three limits.
- Measurements, release, before and after: setTransform scale writes on
  plain meshes and sprites; pick and culling cost.

## Done looks like

A sprite under a non-uniformly scaled group, under an animated scale and
with a z scale of 0 draws, culls and picks right; setTransform costs what
it did before texture-anchor-and-frame-pivot.
