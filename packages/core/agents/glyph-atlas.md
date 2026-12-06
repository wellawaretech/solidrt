# Glyph atlas (text the app lays out itself)

Read before drawing text the app lays out itself: a terminal grid, a code
editor, thousands of cells that change every frame.

## Why

One `<text>` per cell, or per row, is too slow for a grid that changes
every frame. Draw the grid in one shader pass over a glyph atlas instead,
the way terminals and code editors do. Do not build that atlas from
`captureSnapshot` of `<text>` cells: a capture is a paint pass and a GPU
readback per call, at the wrong pixel size, with no hinting. The runtime's
glyph rasterizer is `flux:font`, and its mask cells are what the grid
wants: coverage at the exact pixel size, hinting control, cells made on a
worker thread into an atlas texture your shader samples.

## The pattern

```ts
import { env } from "@solidrt/core"
import { createFont, fontAtlas, glyphCells, holdGlyphs, prepareText, releaseGlyphs, requestGlyphs } from "flux:font"
import type { GlyphCells } from "flux:font"

let fontSize = 14
let font = createFont(
  { fontFamily: "mono", fontSize },
  { cells: "mask", size: fontSize * env.displayScale, hint: "full", fallback: "registered" },
)
// Each distinct cell content, shaped once and kept.
type Shaped = { face: Uint16Array; id: Uint16Array; advance: Float32Array; cells: GlyphCells }
let cache = new Map<string, Shaped>()
let { moves } = fontAtlas(font)

function shaped(content: string): Shaped {
  let hit = cache.get(content)
  if (hit) return hit
  let { face, id, advance } = prepareText(font, content).glyphs
  // The cache draws these cells: hold them, so the atlas never evicts them.
  holdGlyphs(font, face, id)
  let entry: Shaped = { face, id, advance, cells: glyphCells(font, face, id) }
  cache.set(content, entry)
  let missing = Array.from(entry.cells.ready, (ready, k) => (ready ? -1 : k)).filter(k => k >= 0)
  if (missing.length > 0) {
    // Draw the missing cells as nothing; redraw when they land.
    void requestGlyphs(font, missing.map(k => face[k]!), missing.map(k => id[k]!)).then(() => {
      let atlas = fontAtlas(font)
      if (atlas.moves !== moves) {
        // The cells moved (a growth or an eviction): re-read every entry.
        moves = atlas.moves
        for (let kept of cache.values()) kept.cells = glyphCells(font, kept.face, kept.id)
      } else {
        entry.cells = glyphCells(font, face, id)
      }
    })
  }
  return entry
}

// Drop an entry: release its cells, so the atlas may evict them.
function forget(content: string) {
  let entry = cache.get(content)
  if (!entry) return
  cache.delete(content)
  releaseGlyphs(font, entry.face, entry.id)
}
```

- `createFont(face, { cells: "mask", size: fontSize * env.displayScale,
  hint: "full" })`: the cells are made in device pixels, and text shapes
  at the face's `fontSize` in logical pixels. `hint: "full"` snaps stems
  to whole pixels, which a grid drawn at whole pixels wants.
- `prepareText(font, text)` gives every unit's glyphs as columns:
  `glyphs.face[k]` and `glyphs.id[k]` name glyph k, `x`/`y`/`advance` place
  it.
- `glyphCells(font, faces, ids)` gives the cells as columns parallel to
  the pairs: `ready` (1 where the cell is in the atlas), `state` (where
  the cell stands, see below), the atlas rect
  (`x`, `y`, `width`, `height`, texels) and `left`/`top` (the cell's offset
  from the glyph origin). Feed them to one shader pass over
  `fontAtlas(font).texture`. The texture is premultiplied white: tint it in
  the shader.
- Draw a cell that is not ready as nothing. Call `requestGlyphs` for the
  missing pairs, then redraw when it resolves.
- `holdGlyphs(font, faces, ids)` when an entry is cached,
  `releaseGlyphs` with the same pairs when it is dropped. Holds are
  counted per glyph. A request holds its own glyphs until it settles.
- Re-read every cell when `fontAtlas(font).moves` changes: the atlas grew
  or evicted, and every cell moved. The size does not tell: an eviction
  repack keeps it.
- `state` tells a wait from a failure: 0 absent (not asked for, or
  evicted: request it again), 1 ready, 2 pending (wait), 3 missing
  (nothing to make), 4 full (nothing could be evicted: every cell is held
  or landed within the last frame), 5 stale (the registered fonts
  changed). A full glyph is retried after the cells move: wait for
  `moves` to change, then it reads absent and a new request makes it.
- Cells land per request, in the frame that settles it. So check `moves`
  when a request settles, as the pattern does.

## Per frame

Prepare each distinct cell content once and keep the result: its face,
id and advance columns and its cell columns. A frame reads the kept
entries. It calls the engine only for content it has not seen, not for
every row on every frame.

## Limits

- Display scale: there is no `scale` option. `size` is texels per em, so
  pass `fontSize * env.displayScale` and draw the cells at
  `1 / displayScale`. A new display scale or size is a new font.
- One sub-pixel phase: a cell is made at one phase. A grid drawn at whole
  pixels with `hint: "full"` does not need more; proportional text drawn
  this way would.
- Async only: there is no synchronous call and no CPU coverage bytes.
  `requestGlyphs` resolves once the cells are in the atlas.
- One style per font: regular, bold, italic and bold italic are four
  fonts, each with its own atlas texture to bind.
- Atlas size: the atlas grows up to `maxSide` texels a side (a
  `createFont` option). The default is the device's texture size limit or
  65535, whichever is smaller. A larger value clamps to that.
  `fontAtlas(font).maxSide` gives the side in force.

## Fallback is a chain you name

A font has no fallback unless you give it one: a character its face lacks
is the face's missing glyph. `fallback: ["sans", "serif"]` borrows from
those faces in that order; `fallback: "registered"` is the chain a
`<text>` uses. `fontAtlas(font).faces` reads the chain back (`faces[0]` is
the font's own face), and `glyphs.face[k]` says which face glyph k came
from. A borrowed glyph's advance is its own face's, so it may differ from
the grid's cell width: place it in its cell, do not advance the grid by it.

## Traps

- An unknown `fontFamily`, or a chain name nothing registered, throws at
  `createFont`. Nothing turns into sans silently.
- Color glyphs (emoji): the mask atlas holds coverage only. When a face of
  the chain maps the character, its cell comes back not ready (`ready`
  0) from `requestGlyphs`. When no face maps it, it prepares to (0, 0), the
  font's missing glyph, which is what the stock fonts give.
- The atlas evicts the cells nobody holds when it is full at its
  `maxSide`, so hold what you draw. An unheld cell you keep a placement of
  can go, and then you draw another glyph's texels. When nothing can be
  evicted (every cell is held or landed within the last frame), a new
  glyph comes back not ready with `state` 4 (full). Release what you do
  not draw, wait for `moves` to change, and request it again.
- A font is made over the runtime's registered fonts. When they change
  (the app's fonts change with the app), `prepareText` on an old font
  throws: create the font again.
- Matching `<text>`: a mask cell equals the cell a `<text>` makes when the
  face, size, weight, stretch, italic and hinting match, at phase 0 and no
  stem darkening. The pixels on screen still differ on purpose: a `<text>`
  applies its coverage policy in its glyph pass, uses three sub-pixel
  phases unless its hinting is "full", and picks hinting and darkening by
  display scale.
