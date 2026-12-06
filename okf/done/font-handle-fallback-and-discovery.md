---
title: A glyph atlas app cannot reach fallback faces or find the glyph engine
description: flux:font mask cells are the runtime's glyph rasterizer for an app-drawn grid, but a font handle is one face with fallback off and an unknown family silently becomes sans, so CJK and emoji draw as notdef; and nothing an app author reads points at flux:font, so an app rebuilds glyph rasterization out of element snapshots.
created: 2026-12-04
completed: 2026-12-06
---

# A glyph atlas app cannot reach fallback faces or find the glyph engine

## Symptom

An app draws a large monospace grid (thousands of cells changed every
frame) in one shader pass over a glyph atlas, the way terminals and code
editors do. One `<text>` per cell or per row is too slow for this.

Two problems, seen together:

1. **Discovery.** The app did not find `flux:font`. It built the atlas
   from the UI renderer: a grid of `<text detached>` glyphs at N times the
   target size, `captureSnapshot` per cell, a box downsample and a
   sub-pixel phase search in JS (a stand-in for hinting), mounted in
   batches that fit the window (see
   [snapshot-outside-window-empty](../backlog/snapshot-outside-window-empty.md)).
   The result was slow enough to need a disk cache, so the glyph set was
   fixed up front and a size or display scale change meant a full rebake.
   Our own docs send apps this way: the `captureSnapshot` doc comment
   (`packages/flux-types/gui/gpu.d.ts`) calls "baking a glyph atlas by
   laying out cells, capturing them and keeping the coverage channel"
   its worked example.
2. **Fallback.** With `flux:font` the grid still cannot draw arbitrary
   Unicode. A font handle is one face with one atlas
   (`packages/flux-types/gui/font.d.ts`). `prepareText` shapes with
   `Fallback::None` (`flux/src/alloy_plugins/font.rs`), so a character
   the face lacks is glyph 0, the notdef. A `<text>` with the same
   string borrows the glyph from the next registered face
   (`Fallback::Registered`, `alloy/src/rendertree/text/glyphs/shape.rs`).
   An unknown `fontFamily` falls back to sans and nothing reports it.

## What exists

`createFont(face, { cells: "mask", hint })` is the rasterizer the app
wanted: coverage cells at the face's exact pixel size, hinting control,
cells made lazily on the worker thread (`requestGlyphs`), placements and
bearings from `glyphCells`, and an atlas texture a custom shader samples.
It removes the snapshot path, the batching, the phase search and the disk
cache. A size or scale change is a new font handle.

## Limits kept

Things the app asked for that `flux:font` answers differently, on purpose:

- **Display scale.** No `scale` option: `size` is texels per em, so the
  app passes `fontSize * displayScale` and draws the cells at
  `1 / displayScale`.
- **Sub-pixel phase.** No `subpixelX`: a cell is made at one phase. A grid
  drawn at whole pixels with `hint: "full"` does not need more. Proportional
  text drawn this way would; that is a new request, not this item.
- **Async only.** No synchronous call and no CPU coverage bytes:
  `requestGlyphs` resolves once the cells are in the atlas, which is what
  an atlas app draws from. The documented pattern is to draw the missing
  glyphs as nothing until they land, as the sprite font does.

## Done looks like

- **Discovery.** The `captureSnapshot` doc comment drops the glyph atlas
  worked example and points at `flux:font` mask cells for glyphs.
  `packages/core/AGENTS.md` (or a core `agents/` topic) names `flux:font`
  mask cells as the way to draw text an app lays out itself, with the
  shader-pass pattern and the limits above.
- **Fallback.** A glyph-atlas app can draw a character the primary face
  lacks from the face a `<text>` would use, and can see that it did.
  The engine already does the work: under `Fallback::Registered` every
  shaped glyph carries the face it came from.
- **Silent family.** A missing family or alias shows at creation instead
  of as wrong ink: `createFont` throws on it, and `fontAtlas().faces[0]`
  names the face a known family resolved to.

## Open questions, as asked

Each is answered under "What was done".

- The fallback shape. Either one handle whose atlas holds cells from
  several faces (glyph ids are per face, so the cell key becomes
  face plus glyph and a prepared glyph carries its face), or the app
  opens one handle per fallback face and `prepareText` tells it which
  handle each glyph belongs to. The first is simpler for the app; the
  second keeps one face per atlas. Answer: the first.
- Emoji: color glyphs need an `rgba8` cell next to the coverage cells,
  which the mask atlas does not have. Answer: out of scope, a backlog
  item of its own.
- Whether mask cells match what a `<text>` draws pixel for pixel at the
  same family, size, weight and hinting. Not yet checked; an app mixing
  both on one screen notices a difference. Answer: the cells match under
  stated conditions; the on-screen pixels differ on purpose.

## What was done

- **Fallback is an explicit chain the app passes, none by default.**
  `createFont(face, { fallback })` takes a list of role aliases or
  registered family names, tried in order, or `"registered"`: the chain a
  `<text>` uses (`FontSet::fallback_chain`, role-aliased faces first, then
  the rest, in registration order), expanded once at creation. Only the
  faces of the chain are reachable. A name that is not registered, names
  the primary or repeats a face throws.
- **An unknown primary family throws** at `createFont`: no silent
  substitution, so no `familySubstituted` field. `fontAtlas().faces[0]`
  reports the face name it resolved to, the rest the chain.
- **A glyph is an explicit (face, glyph) pair** in parallel arrays: the
  face an index into `faces`, the id that face's own glyph id, no packed
  id. `prepareText` adds `glyphs.face`; `requestGlyphs` and `glyphCells`
  take `(font, faces, glyphs)`, a Uint16Array read in place. A cluster no
  face of the chain covers is (0, 0), the primary's notdef.
- **Cells come back as columns**, parallel to the pairs asked for, as
  `prepareText` does ([prepare-text-bulk-result](prepare-text-bulk-result.md)):
  `ready` (Uint8Array), the atlas rect `x`/`y`/`width`/`height`
  (Uint16Array, the atlas side capped at 65536 so they are exact) and the
  bearings `left`/`top` (Int32Array). No object per glyph and no
  `face`/`glyph` echo: a grid of thousands of cells is seven allocations.
  `requestGlyphs` resolves with the same shape.
- **A stale handle errs instead of panicking.** lattice replaces the
  registered fonts at an app switch or a Stop, after the app's eval is
  dropped but while its engine still exists, which renumbers the faces.
  A handle keeps each face's bytes and checks them: `prepareText` on a
  stale handle throws ("create the font again"), and a request for a face
  no longer held settles as failed. A full atlas is logged once per
  handle.
- **The handle moved into alloy** as `FontHandle`
  (`alloy/src/rendertree/text/glyphs/font_handle.rs`): the chain, the
  atlas keyed on (face, glyph), the requests per face, landing and
  placements. The plugin forwards: one worker job per face of a request,
  mapped back to its font and face at `tick`. Its mask cells are made with
  the text atlas's own recipe (`text_atlas::request`, phase 0, no
  darkening), so they equal a `<text>`'s cells of the same face, size,
  weight, stretch, italic and hinting.
- Shaping takes `Fallback::Faces(&[FaceId])` beside `Registered`; the
  empty list replaced `Fallback::None`. The word cache keys on an owned
  copy of the list, so a word shaped on one chain is never another
  chain's or a `<text>`'s.
- **@solidrt/2d's sprite font defaults to `fallback: "registered"`**;
  `fallback: []` opts out. Its glyphs and runs carry the pair.
- **Discovery.** The `captureSnapshot` doc comment no longer calls the
  glyph atlas bake its worked example and points at `flux:font` mask cells
  for glyphs. `packages/core/agents/glyph-atlas.md` carries the shader
  pass pattern, the limits above and the fallback chain, indexed from
  `packages/core/AGENTS.md`.

Deliberate non-goals:

- **On-screen pixels differ from `<text>` on purpose.** A cell is the same
  cell under the matching conditions, but a `<text>` applies its coverage
  policy in its glyph pass, places glyphs at three sub-pixel phases unless
  its hinting is "full", and picks its hinting and darkening by display
  scale. A handle makes one phase with the hinting the app chose.
- **Emoji and color glyphs** stay out: a glyph with no outline fails, so
  `requestGlyphs` returns it not ready. See
  [color-glyph-cells](../backlog/color-glyph-cells.md).

## Related

- [font-styles-share-one-atlas](../backlog/font-styles-share-one-atlas.md):
  a grid in four styles needs four handles, so four atlas textures.

- [glyph-atlas-eviction](../backlog/glyph-atlas-eviction.md): a long-running grid
  turns over more glyphs than the atlas holds; `flux:font` does not evict
  yet.
- [2d-atlas-runtime-packing](../backlog/2d-atlas-runtime-packing.md): the
  destination-rect texture upload, needed only by an app that packs its
  own atlas instead of using `flux:font`.
