---
title: Count a culled view's full-render threshold per view, not per layer
description: A culled view renders in full once more than 64 records change on its layer in one frame, wherever they are, so a view that draws 10 changed records pays a full render for 55 changes no view shows; the count should be the touched records in that view's own list.
created: 2026-12-09
completed: 2026-12-09
---

# Count a culled view's full-render threshold per view

## Symptom

One record layer (`createRecordLayer`, `cull: true`) with several views
from `layer.createView`, each a still camera over its own part of the
world. Under a still camera a write re-renders only its damage
rectangles (D8 of
[draw-order-and-culling](../design/draw-order-and-culling.md)), and more
than 64 changed records re-render the view in full. The 64 counts the
whole layer, not the view. Two 512 x 512 views A and B far apart, and a
patch of records neither sees; one frame of writes each, read from each
target's `fullRenders` / `damageRenders`:

| records changed this frame | view A | view B |
|---|---|---|
| 64 in A | damage | - |
| 65 in A | full | - |
| 32 in A, 32 in B | damage | damage |
| 33 in A, 32 in B | full | full |
| 10 in A, 54 seen by no view | damage | - |
| 10 in A, 55 seen by no view | full | - |
| 100 seen by no view | - | - |

A view with no changed record in its list does not render, which is
right. A view with at least one renders in full as soon as the layer
total passes 64, however few of the changes it draws.

Why it matters: views are the 2d cache primitive (split screen, a
minimap, a world painted in fixed-camera chunk views that a drag slides
instead of re-rendering). A burst anywhere on the layer (particles, a
wave of sprites changing look, off-screen sprites snapping to a new
state) sends every view holding one changed record to a full render.

## Cause

`ListDamage::dirt` (alloy/src/gpu/damage.rs) compares `MAX_DAMAGE_SLOTS`
against every slot touched on the layer's shared buffer (`touched`,
plus the population change). It does this before any box is projected
into the view, so slots outside the view count toward the limit.

## Done when

- The limit counts only the touched slots whose box before or after
  the write is in the view's cells (the boxes the view would project).
  The box maths stays bounded: the count stops at the limit, as it does
  today.
- Tests in `packages/2d/tests/target-damage.test.tsx`: 10 in A plus 55
  unseen is a damage render of A; 65 in A is full; 33 in A plus 32 in B
  is a damage render of both.
- The Cost paragraph in `packages/2d/agents/views.md` ("more than 64
  sprites written at once") says the count is per view.

## Resolution

The per-view count landed first: `ListDamage::dirt` counted only the
touched slots whose box before or after reaches the view, by the cull's
own test. Then the slot cap itself went. The decision that matters, "is
this a bulk change", is the half-area rule (`DAMAGE_FULL_RATIO`, half the
target), and `dirt` now applies it as the rectangles accumulate: a bulk
change stops projecting once its damage covers half the target. A touched
slot the view shows neither before nor after costs a plane test and no
projection.

This supersedes the "65 in A is full" expectation above: 65 compact
sprites in A are a damage render, and a write spread over A so that its
damage covers more than half of A is full. The tests in
`packages/2d/tests/target-damage.test.tsx` check a compact patch in A
beside an unseen patch, a compact patch in each of A and B, and a spread
write over A.
