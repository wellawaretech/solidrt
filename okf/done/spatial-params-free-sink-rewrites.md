---
title: Stop a params-free draw sink from taking a placement on every bind
description: Creating or disposing one view of a culled 2d layer re-renders every other view of that layer in full, because the spatial core keeps re-placing draw sinks bound with params false whenever their node is queued; with 80 views one new view costs 80 full renders.
created: 2026-12-09
completed: 2026-12-09
---

# Stop a params-free draw sink from taking a placement on every bind

## Symptom

A culled record layer with many views (`layer.createView`), each a fixed
camera over its own patch, used as a cache: a view renders when its
camera is set and afterwards only the damage of its records. Any frame
that creates or disposes a view of the layer renders every other view
in full once. That includes views whose camera, size and records never
changed, and a 1 x 1 view far from every record:

| in one frame | an untouched view's fullRenders |
|---|---|
| nothing | +0 |
| create 1 view | +1 |
| create and dispose 1 view | +1 |
| create and dispose 5 views | +1 |
| set another view's camera | +0 |

With 80 views, a frame that makes one view is 80 full renders, which
shows as a hitch on a low-end tablet. A cache that streams views as the
camera roams pays this on every new view. The only workaround is a
fixed set of views made once and re-pointed with `setCamera`.

## Cause

In the spatial core, not in the 2d package. Each view binds its entry to
the layer's frame node with `bindDraw(..., { params: false, viewFeed:
"cull" })` (packages/2d/src/views.ts). A new `BoundSink` starts with
`fresh: true`. `cull_pass` (alloy/src/spatial/mod.rs) clears `fresh` only
where it writes params, and only when `sink.params` is true, so a
params-free sink stays fresh for good. `bind_sink` and `unbind_sink`
queue the node, and the next flush's `recompute` runs, on every sink:

    if staying_on && (changed || b.fresh) { out.write_params(...) }

It does not check `sink.params`. Every existing view gets a
`PlaceDraws`, and `Writer::send_placements` (alloy/src/context/spatial.rs)
marks each target fully dirty with `note_target_content`. One flush
queues the node once, which is why five new views cost the same as one.

## Resolution

A params-free sink is never `fresh`: `fresh` means "owes a params
write", which only a sink with `params` can owe. `bind_sink` starts it at
`sink.params`, and `recompute` skips a params-free sink entirely (no
write, no owed write on a hidden move), so a queued node costs its
params-free sinks nothing. The cull pass and the origin pass already
matched. Both tests below landed; every row of the table is +0.

## Done when

- `recompute` writes params only to a sink that takes them
  (`staying_on && b.sink.params && (changed || b.fresh)`). A temporary
  patch with exactly this gate took every row above to +0.
- Check the other writers of `fresh` and placements for the same gap
  (the cull pass already checks `sink.params`).
- A test in `packages/2d/tests/target-damage.test.tsx`: create, dispose,
  and create several views of a culled layer in one frame, and expect
  the other views' `fullRenders` to stay the same.
- A spatial unit test in alloy: a node with a params-free sink, then a
  second sink bound and unbound, issues no placement for the first.
