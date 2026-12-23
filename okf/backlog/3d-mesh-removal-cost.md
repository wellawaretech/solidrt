---
title: Removing many meshes from a 3d scene at once is slow enough to be interrupted
description: Destroying a group of 10,000 meshes in one call was interrupted on a debug client; the scene's detach does a linear splice of its mesh list per mesh and tears down each mesh's view and scene draw entries one by one, and which of these costs the time is not measured yet.
created: 2026-12-23
---

# Removing many meshes from a 3d scene at once is slow enough to be interrupted

## Symptom

A debug command that destroyed a group holding 10,000 meshes (`destroy`
on the group, children first in creation order) failed on a debug
client with `Error: interrupted`, thrown from `_detach` in
`packages/3d/src/scene.ts`. Seen while checking the measurement probe
`packages/3d/examples/sprite-writes.tsx`, which now tears its
populations down in slices of 1,000 meshes a frame to stay clear of it.
An app that clears a level, swaps a scene's content or unloads a
streamed region pays the same cost in one frame.

## What the code does

`_detach` (`scene.ts`, the scene's `SceneHooks`) per mesh:

- `detachView` for every view of the scene and `detachScene`: each
  unbinds the mesh's draw sink in the spatial core and removes its draw
  entry from the target (`removeDraw`), and unbinds its curve params;
- `spatial.setShape(node, null)` and `spatial.setBounds(node, null)`;
- `meshes.indexOf(mesh)` and `meshes.splice(i, 1)` on the scene's list
  of every mesh.

Destroyed in creation order, `indexOf` finds the mesh at index 0, so the
list costs one `splice` of O(N) per mesh, O(N^2) for the population. The
per-mesh entry teardown (one or more native calls and a draw-list
removal per view) may be the larger cost. Which one is behind the
interrupted command is not known.

## Done looks like

- Removing N meshes from a scene in one call costs O(N) in JS, and the
  native calls per mesh are the only per-mesh cost left; a 10,000-mesh
  group destroys in one call on a debug client without an interrupt.
- A measurement before and after on a release client, on the probe or a
  test of its own.

## Steps

1. Measure first: time a 10,000-mesh `destroy` on a release client, and
   split it between the `meshes` splice, `detachView`/`detachScene`
   (with `removeDraw` and the core unbinds) and the core's bound and
   shape clears. Read how `removeDraw` and the target's entry list
   scale with the entry count.
2. Fix what the measurement names: for the list, an index per mesh
   (swap-remove, or a set) where the order of `meshes` is not relied on,
   after checking what reads that order; for the entry teardown, a batch
   form if the per-call cost dominates.
