---
title: Clip nested 3D views at each eye when painting
description: With two nested 3D views, a point behind the eye of both is still painted, because the GPU clips on the composed w alone, where the hit test and the inspection walk drop it at each level; making paint agree needs a clip per level in the renderer.
created: 2026-12-27
---

# Clip nested 3D views at each eye when painting

Left over by decision from
[tap-aims-at-visible-box](../done/tap-aims-at-visible-box.md), which made paint,
the hit test and the geometry walk carry a 3D view into its parent's plane the
same way.

## What is there

Each view's matrix is flat, so nested 3D views compose as projections of
planes. The three users of that chain differ in one case:

- The hit test and the geometry walk cut at every level: a point behind the
  eye of a view (its w at most `NEAR_W`) is gone for everything above it.
- Paint hands the GPU one composed matrix, and the GPU clips on its w. For a
  point behind the eye at two levels the two signs cancel, so w comes out
  positive and the point is drawn.

So a part of a view can show where it takes no pointer, and where `/tree` and
the tests say nothing is. The strip between w = 0 and `NEAR_W` is a smaller
form of the same: drawn, far out past the window, and taken by nothing. The
`perspective` doc and the `/tree` docs state the limit.

## When an app reaches it

Two nested views, each with a `perspective` and each turned or enlarged so far
that a part of it passes its own eye, and the same part in both. A card that
tilts or flips stays well in front of its eye.

## Done looks like

- A point behind the eye of any view on its chain is not painted, so what
  shows is what takes the pointer and what `/tree` reports, with no exception.
- The strip between w = 0 and `NEAR_W` is gone too: one near plane for paint,
  hit and geometry.
- An app test samples the snapshot of two nested views that both pass their
  eye, as `packages/core/tests/transform-3d.test.tsx` does for the ordinary
  case.
- The sentences about the limit leave the `perspective` and `/tree` docs.
- A tree with no 3D view, or with one that stays in front of its eye, records
  and draws what it did.

## Involved

Two mechanisms, to choose between in the plan:

- A clip polygon in the recording: the content of a 3D view that reaches its
  own near plane is clipped there before the parent's matrix applies. Only a
  view that nears its eye pays for it.
- A layer per such view: a texture per level, and text in it is resampled.

A clip distance per level in the shaders would need a driver feature that
GLES 3 does not promise. Read
[gpu-driver-faults](../notes/gpu-driver-faults.md) before the choice.
