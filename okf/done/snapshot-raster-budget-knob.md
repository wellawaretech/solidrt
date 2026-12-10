---
title: An app's knob for the snapshot raster budget
description: The runtime defers snapshot re-rasters made for density past a time budget of 4 ms per frame, which lattice sets and an app cannot change; a budget decides when a tile turns sharp, so by the API design rule an app needs a way to set it or turn it off. Shape decided by the runtime-policy convention - setSnapshotRasterBudget(ms | null) and snapshotRasterBudget() with its source, app-wide, Infinity for no budget.
created: 2026-11-17
completed: 2026-12-10
---

# An app's knob for the snapshot raster budget

## Problem

Snapshots under one ancestor scale pass the motion bound, or come to
rest, in the same frame. The runtime spreads their re-rasters over
frames: each paint walk re-rasters at least one, and as many as fit a
time budget, the most stretched first
([boundary-cache-under-js-written-scale](../done/boundary-cache-under-js-written-scale.md),
"Part 3 as decided").

Alloy holds the mechanism only
(`PlatformContext::set_snapshot_raster_budget`, unset by default).
Lattice sets the default, `SNAPSHOT_RASTER_BUDGET` of 4 ms, in
`apply_paint_policy`. The observable is there: `snapshotsDeferred` in
the paint stats, the overlay and the control API's stats.

What is missing is the app's knob. A budget changes when a tile turns
sharp after a zoom, and it trades a steady frame rate against one long
frame. That is behaviour an app reasons about. The API design rule says
a runtime behaviour never ships as a hidden policy alone.

Measured on a desktop release client, 40 tiles with 200 text labels
each, under a scale written every frame: without a budget 40 fps with
frames of up to 367 ms, with 4 ms a steady 31.6 fps with no frame over
50 ms. An app that prefers the first cannot ask for it today.

## Decided (by [[runtime-policy-registry]])

The budget is a member of the runtime-policy convention, not a
`<window>` prop:

```ts
setSnapshotRasterBudget(ms: number | null): void
snapshotRasterBudget(): { ms: number; source: "runtime" | "app" }
```

- `ms` is milliseconds of deferrable re-rasters per paint walk, finite
  and zero or more, or `Infinity`. `0` is one per walk (the walk always
  makes at least one). `Infinity` is no budget: every due snapshot
  re-rasters in the frame it is due (alloy's `None`). `null` hands the
  choice back to lattice's `SNAPSHOT_RASTER_BUDGET` (4 ms). Anything
  else throws a TypeError.
- A duration, not a choice between "spread" and "all at once": `0` and
  `Infinity` are those two behaviours, and the values between are the
  trade.
- App-wide: an app has one window, and a prop carries no read-back of
  what the runtime chose. A top-level call applies before the first
  frame; the choice ends with the app.
- The write path is `sol:app` (lattice, like `setCadenceHold`), not a
  flux window property: lattice owns the layers (its default, the app's
  choice) in a `Layered<Option<Duration>>` and applies the value in force
  to the `PlatformContext` (`set_snapshot_raster_budget`). The read comes
  back on lattice's `runtimePolicies` sticky event. The observable of the
  effect stays `snapshotsDeferred` in the paint stats.

## Done looks like

- An app can set the budget and turn it off, and the typings say what
  each value does.
- `packages/core/agents/performance.md` rule 5 names the knob where it
  describes the budget.
- A lattice test (`lattice/src/tests/paint_policy.rs`) that the default
  applies without an app choice, that the app's choice applies and that
  `null` and a reload return to the default; a core test of the round
  trip and the validation.

## Involves

`apply_paint_policy` and the policy layers in `lattice/src/lib.rs` and
`lattice/src/policy.rs`, the `sol:app` export in
`lattice/src/plugins/app.rs` and `packages/flux-types/lattice/app.d.ts`,
`packages/core/src/policy.ts`. Steps 1 to 3 of the
[[runtime-policy-registry]] plan carry it.
