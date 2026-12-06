// flux:font's fallback chain: a font names the faces a character its own
// face lacks is borrowed from, reads the chain back as `faces`, and every
// prepared glyph is a (face, id) pair its cells are asked for by. No chain
// by default; "registered" is the chain a <text> uses. An unknown family
// throws instead of turning into sans. GPU state (the atlas texture), so
// this is an app test.

import { test, expect } from "@solidrt/test"
import { readTexture } from "@solidrt/core/gpu"
import { createFont, destroyFont, fontAtlas, glyphCells, prepareText, requestGlyphs } from "flux:font"
import type { FontId, GlyphCells } from "flux:font"

// The mask fonts' pixel size.
const FONT_PX = 32
// A character the stock mono face lacks and the sans and serif faces
// cover: the "fi" ligature as a code point of its own.
const LACKED = "\ufb01"

// The (face, id) pairs `text` prepares to on `font`.
function pairs(font: FontId, text: string): [number, number][] {
  let table = prepareText(font, text).glyphs
  return Array.from(table.id, (id, k) => [table.face[k]!, id])
}

// Alpha summed over cell `i`'s rect of the font's atlas.
function inkIn(font: FontId, cells: GlyphCells, i: number): number {
  let { width, data } = readTexture(fontAtlas(font).texture)
  let [x0, y0] = [cells.x[i]!, cells.y[i]!]
  let sum = 0
  for (let y = y0; y < y0 + cells.height[i]!; y++) {
    for (let x = x0; x < x0 + cells.width[i]!; x++) sum += data[(y * width + x) * 4 + 3]!
  }
  return sum
}

test("a chain lends the character the face lacks, and its cell has ink", async app => {
  await app.mount(() => <view />)
  let font = createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask", fallback: ["sans"] })
  expect(fontAtlas(font).faces.length).toBe(2)
  let [letter, borrowed] = pairs(font, `a${LACKED}`)
  expect(letter![0]).toBe(0)
  expect(borrowed![0]).toBe(1)
  expect(borrowed![1]).toBeGreaterThan(0)
  // One request over both faces: one job per face, one promise.
  let request = requestGlyphs(font, [0, 1], [letter![1], borrowed![1]])
  await app.settle()
  let cells = await request
  // Columns parallel to the pairs asked for: both cells are in.
  expect(Array.from(cells.ready)).toEqual([1, 1])
  expect(inkIn(font, cells, 0)).toBeGreaterThan(0)
  expect(inkIn(font, cells, 1)).toBeGreaterThan(0)
  // The borrowed pair reads back synchronously now, from typed arrays as
  // from plain ones.
  let again = glyphCells(font, Uint16Array.of(1), Uint16Array.of(borrowed![1]))
  let columns = ["ready", "x", "y", "width", "height", "left", "top"] as const
  for (let column of columns) expect(again[column][0]).toBe(cells[column][1])
  // A pair not asked for is not ready, every column 0.
  let absent = glyphCells(font, [1], [borrowed![1] + 1])
  expect(columns.map(column => absent[column][0])).toEqual(columns.map(() => 0))
  destroyFont(font)
})

test("with no chain the character is the face's missing glyph", () => {
  let font = createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask" })
  expect(fontAtlas(font).faces.length).toBe(1)
  expect(pairs(font, LACKED)).toEqual([[0, 0]])
  destroyFont(font)
})

test("a \"registered\" chain borrows the character the face lacks", () => {
  let font = createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask", fallback: "registered" })
  expect(fontAtlas(font).faces.length).toBeGreaterThan(1)
  let [face, id] = pairs(font, LACKED)[0]!
  expect(face).toBeGreaterThan(0)
  expect(id).toBeGreaterThan(0)
  destroyFont(font)
})

test("unknown families and bad pairs throw", () => {
  expect(() => createFont({ fontFamily: "mono" }, { cells: "mask", fallback: ["No Such Font"] })).toThrow()
  expect(() => createFont({ fontFamily: "No Such Font" }, { cells: "mask" })).toThrow()
  let font = createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask", fallback: ["sans"] })
  expect(() => glyphCells(font, [0, 0], [1])).toThrow()
  expect(() => glyphCells(font, [2], [1])).toThrow()
  expect(() => glyphCells(font, [0.5], [1])).toThrow()
  expect(() => glyphCells(font, [0], [-1])).toThrow()
  expect(() => requestGlyphs(font, [0], [70000])).toThrow()
  destroyFont(font)
})

test("destroying a font rejects the request still in flight", async app => {
  await app.mount(() => <view />)
  let font = createFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask" })
  let [, id] = pairs(font, "a")[0]!
  let outcome = requestGlyphs(font, [0], [id]).then(
    () => "resolved",
    (error: unknown) => String(error),
  )
  destroyFont(font)
  await app.settle()
  expect(await outcome).toContain("the font was destroyed")
})
