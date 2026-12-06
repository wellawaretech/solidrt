// flux:font eviction: at its `maxSide` a font's atlas evicts the cells
// nobody holds instead of failing new glyphs, counts the repack in
// `moves` (the size stays), and tells each glyph's state. A held cell is
// never evicted; with every cell held a new glyph fails as full. GPU state
// (the atlas texture), so this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createFont, destroyFont, fontAtlas, glyphCells, holdGlyphs, prepareText, releaseGlyphs, requestGlyphs } from "flux:font"
import type { FontId, GlyphCells } from "flux:font"

// The mask font's pixel size.
const FONT_PX = 32
// The atlas cap: a square that holds a handful of FONT_PX cells.
const MAX_SIDE = 64
// Frames run after a request lands, past the one-frame eviction grace a
// fresh cell has, so the next request may evict it.
const PAST_GRACE = 2
// The glyphs asked for: more than the cap holds.
const LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
// The `state` column's values (see flux:font GlyphCells).
const ABSENT = 0
const READY = 1
const PENDING = 2
const FULL = 4
// A character the stock mono face lacks and sans covers: the "fi"
// ligature as a code point of its own.
const LACKED = "\ufb01"
// The most frames a request may stay in flight in the landing check.
const MAX_FLIGHT_FRAMES = 1000
// Glyph ids asked for in the cancel check: many chunks of work.
const LARGE_REQUEST = 600

// The font's own glyph ids of `text`, one per character.
function ids(font: FontId, text: string): number[] {
  let table = prepareText(font, text).glyphs
  for (let face of table.face) expect(face).toBe(0)
  return Array.from(table.id)
}

// Request the glyphs `glyphs` of face 0, wait for them, then run frames
// past the grace.
async function request(app: TestApp, font: FontId, glyphs: number[]): Promise<GlyphCells> {
  let pending = requestGlyphs(font, glyphs.map(() => 0), glyphs)
  await app.settle()
  let cells = await pending
  await app.frame(PAST_GRACE)
  return cells
}

function capped(): FontId {
  return createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask", maxSide: MAX_SIDE })
}

test("a full atlas evicts what nobody holds and keeps what is held", async app => {
  await app.mount(() => <view />)
  let font = capped()
  let start = fontAtlas(font)
  expect(start.maxSide).toBe(MAX_SIDE)
  expect(start.moves).toBe(0)
  let letters = ids(font, LETTERS)
  let held = letters.slice(0, 2)
  holdGlyphs(font, [0, 0], held)
  // Asked for, not made yet: pending.
  let first = requestGlyphs(font, [0, 0], held)
  expect(Array.from(glyphCells(font, [0, 0], held).state)).toEqual([PENDING, PENDING])
  await app.settle()
  expect(Array.from((await first).state)).toEqual([READY, READY])
  await app.frame(PAST_GRACE)
  // One glyph a request: each lands ready, evicting older unheld cells
  // once the cap is full.
  for (let glyph of letters.slice(2)) {
    let cells = await request(app, font, [glyph])
    expect(cells.state[0]).toBe(READY)
  }
  let atlas = fontAtlas(font)
  expect(atlas.moves).toBeGreaterThan(0)
  expect([atlas.width, atlas.height]).toEqual([MAX_SIDE, MAX_SIDE])
  // The held glyphs stayed through every eviction.
  expect(Array.from(glyphCells(font, [0, 0], held).ready)).toEqual([1, 1])
  // The first unheld ones went: not ready, absent.
  let early = letters.slice(2, 4)
  let gone = glyphCells(font, [0, 0], early)
  expect(Array.from(gone.state)).toEqual([ABSENT, ABSENT])
  expect(Array.from(gone.ready)).toEqual([0, 0])
  // A new request makes an evicted glyph again.
  let again = await request(app, font, [early[0]!])
  expect(again.state[0]).toBe(READY)
  expect(again.ready[0]).toBe(1)
  destroyFont(font)
})

test("with every cell held a new glyph fails as full, and is made again after a move", async app => {
  await app.mount(() => <view />)
  let font = capped()
  let letters = ids(font, LETTERS)
  let refused: number | undefined
  let placed: number[] = []
  for (let glyph of letters) {
    holdGlyphs(font, [0], [glyph])
    let cells = await request(app, font, [glyph])
    if (cells.state[0] === FULL) {
      refused = glyph
      break
    }
    expect(cells.state[0]).toBe(READY)
    placed.push(glyph)
  }
  expect(refused).not.toBe(undefined)
  expect(placed.length).toBeGreaterThan(1)
  // Nothing could go: every held cell is still in, the refused one is not.
  expect(Array.from(glyphCells(font, placed.map(() => 0), placed).ready)).toEqual(placed.map(() => 1))
  let full = glyphCells(font, [0], [refused!])
  expect(full.state[0]).toBe(FULL)
  expect(full.ready[0]).toBe(0)
  // Released, the held cells go for another glyph: a move, after which the
  // refused glyph is absent and a request makes it.
  releaseGlyphs(font, placed.map(() => 0), placed)
  releaseGlyphs(font, [0], [refused!])
  let moves = fontAtlas(font).moves
  let other = letters.find(glyph => glyph !== refused && !placed.includes(glyph))!
  expect((await request(app, font, [other])).state[0]).toBe(READY)
  expect(fontAtlas(font).moves).toBeGreaterThan(moves)
  expect(glyphCells(font, [0], [refused!]).state[0]).toBe(ABSENT)
  let again = await request(app, font, [refused!])
  expect(again.state[0]).toBe(READY)
  destroyFont(font)
})

test("maxSide must be a positive integer and clamps to the device", () => {
  let face = { fontFamily: "mono", fontSize: FONT_PX }
  for (let bad of [0, -64, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
    expect(() => createFont(face, { cells: "mask", maxSide: bad })).toThrow("maxSide must be a positive integer")
  }
  let font = createFont(face, { cells: "mask", maxSide: Number.MAX_SAFE_INTEGER })
  let { maxSide } = fontAtlas(font)
  expect(maxSide).toBeLessThanOrEqual(0xffff)
  let plain = createFont(face, { cells: "mask" })
  expect(maxSide).toBe(fontAtlas(plain).maxSide)
  destroyFont(font)
  destroyFont(plain)
})

test("a request over two faces lands in one frame, which reports the move it made", async app => {
  await app.mount(() => <view />)
  let font = createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask", maxSide: MAX_SIDE, fallback: ["sans"] })
  // Fill the atlas in one request: one frame, so nothing evicts and what
  // does not fit fails full.
  let filled = await request(app, font, ids(font, LETTERS))
  expect(Array.from(filled.state)).toContain(FULL)
  // Every cell in it is unheld and past the grace: a request over both
  // faces evicts on landing.
  let lent = prepareText(font, LACKED).glyphs
  expect(lent.face[0]).toBe(1)
  let faces = [0, 1]
  let glyphs = [ids(font, "a")[0]!, lent.id[0]!]
  let before = fontAtlas(font).moves
  let settled: { moves: number; cells: GlyphCells; fresh: GlyphCells } | undefined
  void requestGlyphs(font, faces, glyphs).then(cells => {
    settled = { moves: fontAtlas(font).moves, cells, fresh: glyphCells(font, faces, glyphs) }
  })
  // Frame by frame: no move is seen before the frame that settles it.
  let frames = 0
  while (settled === undefined) {
    expect(fontAtlas(font).moves).toBe(before)
    await app.frame()
    frames++
    expect(frames).toBeLessThan(MAX_FLIGHT_FRAMES)
  }
  expect(settled.moves).toBeGreaterThan(before)
  expect(Array.from(settled.cells.state)).toEqual([READY, READY])
  for (let column of ["state", "ready", "x", "y", "width", "height", "left", "top"] as const) {
    expect(Array.from(settled.cells[column])).toEqual(Array.from(settled.fresh[column]))
  }
  destroyFont(font)
})

test("destroying a font cancels its queued cells: the request rejects and the engine settles", async app => {
  await app.mount(() => <view />)
  let font = createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "msdf" })
  let glyphs = Array.from({ length: LARGE_REQUEST }, (_, k) => k + 1)
  let outcome = requestGlyphs(font, glyphs.map(() => 0), glyphs).then(
    () => "resolved",
    (error: unknown) => String(error),
  )
  destroyFont(font)
  // The queued chunks are dropped unmade, their holds end, and the next
  // frame rejects the request.
  await app.settle()
  expect(await outcome).toContain("the font was destroyed")
})
