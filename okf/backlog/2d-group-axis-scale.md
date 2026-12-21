---
title: 2d groups scale per axis, negative included, to mirror a subtree
description: A 2d group takes one uniform scale, so a character whose left half is its right half mirrored cannot be one mirrored group; take scale as number or [x, y] as 3d does, negative allowed, since the spatial core already keeps a mirroring pose.
created: 2026-12-21
---

# 2d groups scale per axis, negative included

## Symptom

`GroupOptions.scale` in `packages/2d/src/layer.ts` is one number, and the
group transform is written with the same value on both axes
(`fillTransform(..., group._scale, group._scale)`). A cut-out character
whose left limbs are its right limbs mirrored cannot be built as one
group with `scaleX = -1`: each sprite's position and rotation must be
mirrored by hand. Sprite `flipX` does not help: it is a UV swap about the
sprite's own center, not a mirror of a subtree. Core does it in one node
(`<d-view scaleX={-1}>`), which pushes such an app off 2d.

The spatial core already keeps a negative determinant through the 2d
pose projection
([2d-spatial-citizenship](../done/2d-spatial-citizenship.md), tested in
`alloy/src/tests/spatial.rs`). The gap is the 2d API.

## Shape

One concept, one interface: 3d takes `scale?: Vec3 | number`
(`packages/3d/src/math.ts`), core views take `scale` plus
`scaleX`/`scaleY`. The plan picks the shape that matches both (likely
`scale?: number | [number, number]` on groups, as 3d) and records it.

## Work

- Group scale per axis, negative allowed; the group's scale transition
  (`SpriteTransitionSpec`, today `from: s` for groups) takes the same
  form, interpolating per axis.
- Everything that reads a group's pose handles a mirror: picking,
  culling, the screen-size clamp, rotation direction under a mirror,
  physics bodies under a mirrored group (reject or support, decided in
  the plan), text runs (a group subtree).
- Sprite `flipX`/`flipY` stay as they are: a frame mirror, not a
  transform.
- 2d AGENTS.md: how to mirror a subtree.

## Done looks like

A subtree under a group with scale `[-1, 1]` draws, picks and culls as the
mirror of the same subtree under scale 1, rotations included. A per-axis
scale transition runs native. Tests cover drawing, picking and the
transition.
