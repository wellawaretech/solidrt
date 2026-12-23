---
title: Findings of the 2d group axis scale item
description: What building per-axis group scale showed and would hold without the item: the pose decomposition and its sign rule, the relative test for a frame that covers no area, why the screen floor needs the sprite's own size beside its pose.
created: 2026-12-23
---

# Findings of the 2d group axis scale item

From [2d-group-axis-scale](../done/2d-group-axis-scale.md).

Found while implementing (2026-12-23), true of the code whatever the plan.

- A pose record "collapsed" was a zero axis length (`sx == 0 || sy ==
  0` in `stage_pose`). A turned child under a group of scale `[0, 1]`
  keeps both axis lengths and has a zero 2x2 determinant, so it staged a
  cull box and drew a zero-area quad. The rule is now the 2x2
  determinant (`plane_det` in `alloy/src/spatial/mod.rs`), which covers
  both.
- The singular-matrix rule of 3d-billboard-bound-in-core makes a node
  with no inverse a miss only where a query carries its input into the
  node's frame (rays, the solid contact, a shaped node). A box's faces
  still answer the overlap, sweep and mover surface tests as triangles,
  exact for a flat box. So a 2d sprite under a group of scale `[0, 1]`
  is a flat wall in the index: `pick` and `raycast` miss it, and an
  `overlap` whose volume crosses the collapsed line touches it. The
  plan's test line "`overlap` answers nothing" holds for a volume off
  that line; `group-scale.test.tsx` asserts that, and says why.
- (Review round 1.) "Covers no area" was an exact `== 0` on a
  determinant made of float products, at three sites (`inverse_affine`,
  `stage_pose`'s collapse, `pointInPlacedBox`). Under a turned frame
  above a scale of 0 the determinant is float noise (about 1e-16 of the
  product of the axis lengths), so the sprite drew nothing yet answered
  `pick`. The rule is now relative: `math::SINGULAR_RATIO` (1e-10) of the
  product of the axis lengths, the same value in `@solidrt/2d`'s
  `planeSingular`; measured margin: noise at most 1.1e-16, a scale of
  1e-6 at least 2e-6.
- (Decision 16's mechanism.) The clamp's measure needs the sprite's own
  width and height beside the pose, which no stage had: the pose record
  carried only the products (own size times the frames' scale), and 3d's
  billboard stage read the same product from `uModel`. Built as decision
  16 says: the core, which knows the node's local scale, stages the side.
