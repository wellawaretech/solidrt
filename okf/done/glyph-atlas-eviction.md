---
title: The sprite font's side of glyph atlas eviction
description: flux:font evicts the cells nobody holds at its cap; holdGlyphs/releaseGlyphs say what is drawn, fontAtlas reports moves and maxSide, glyphCells a state per glyph, requests land whole in chunked and cancellable jobs, and @solidrt/2d holds what its runs draw and re-frames on a move.
created: 2026-10-06
completed: 2026-12-06
---

# The sprite font's side of glyph atlas eviction

## What landed

The `flux:font` atlas evicts at its cap. The handle
(alloy/src/rendertree/text/glyphs/font_handle.rs) turns on the packer's
eviction with a one-frame grace (`EVICT_GRACE_FRAMES`), so a batch
landing in one tick cannot evict its siblings; past that only a hold
keeps a cell. The surface:

- Holds. `AtlasPacker::hold`/`release` count holds per key, and an
  eviction skips a held cell; a hold may precede its cell. `flux:font`
  exports `holdGlyphs(font, faces, glyphs)` and
  `releaseGlyphs(font, faces, glyphs)`. A `requestGlyphs` holds its own
  glyphs from submit until it settles, so a cell cannot go between
  landing and its promise.
- Moves. `fontAtlas(font).moves` grows on every move of the cells, a
  growth or an eviction repack (the size stays then), counted once per
  insert. An evicted glyph is forgotten as requested, so a later request
  makes it again.
- State. `glyphCells` (and a request's result) carries a `state` column:
  0 absent, 1 ready, 2 pending, 3 missing, 4 full, 5 stale.
- The cap. `createFont`'s `maxSide` option, clamped to the device's
  limit or 65535; `fontAtlas(font).maxSide` reads it back.
- Full is not latched. A refusal is stamped with `moves`: after the next
  move the glyph reads absent and a request makes it again, while a
  request already waiting on it still settles.
- Per-request landing. The plugin keeps a request's batches until its
  last job is done and lands them in one tick, which settles it, so
  every move is reported by a request settling in the same frame.
- A growth that still does not fit is a move. `InsertOutcome::Full`
  carries `moved`, set when a growth or an eviction repacked on the way
  to the refusal; the handle's `moves` and the text atlas's generation
  both count it.
- Chunks and cancel. A request is jobs of at most `REQUEST_CHUNK`
  (the text atlas's `WARM_CHUNK`) glyphs of one face. `CellWorker::
  cancel_owners` drops queued jobs unmade (their `done` still runs), and
  `destroyFont` cancels its font's jobs; dropping the worker drops every
  queued job. A destroy or a teardown waits for one chunk at most.

`@solidrt/2d`'s sprite font re-reads its placements and re-frames its
runs when `moves` changed, drops evicted glyphs from what it asked for,
and a text run holds the glyphs it draws (the new set before releasing
the old). Destroying the run or its group (directly, with an enclosing
group, or with the layer) releases the rest at once, through the group's
internal `_onDestroy`. The warm-up ASCII set is not held.
