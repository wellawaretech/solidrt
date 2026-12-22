// Tests for the text layout (text-layout.ts): glyph placements from
// hand-built prepared columns (what a sprite font's prepare returns),
// pinning the greedy breaking against core's layoutNextLine rules, the
// alignment and anchors and the throws. Pure-module input only, so it
// runs headless on flux: `sol test packages/2d`.

import { expect, test } from "flux:test"
import type { FontPreparedText } from "flux:font"
import { layoutText } from "../src/text-layout.ts"

// A monospace stand-in: every glyph advances by ADVANCE, a unit's width is
// its glyph count times that, a trailing space adds one more advance.
const ADVANCE = 10
const ASCENT = 8
const DESCENT = 2
// The last ASCII code point: a character past it stands for one the
// primary face lacks.
const ASCII_LAST = 0x7e

// One hand-built unit: its range, metrics, flags and glyphs.
type Unit = { start: number; end: number; advance: number; width: number; hardBreak: boolean; glyphs: Glyph[] }
// One hand-built glyph: the (face, id) pair and its pen x.
type Glyph = { face: number; id: number; x: number }

// Units as the columns a sprite font's prepare returns.
function columns(text: string, units: Unit[]): FontPreparedText {
  let first: number[] = []
  let glyphs: Glyph[] = []
  for (let unit of units) {
    first.push(glyphs.length)
    glyphs.push(...unit.glyphs)
  }
  first.push(glyphs.length)
  return {
    text,
    length: units.length,
    start: Uint32Array.from(units.map(u => u.start)),
    end: Uint32Array.from(units.map(u => u.end)),
    advance: Float32Array.from(units.map(u => u.advance)),
    width: Float32Array.from(units.map(u => u.width)),
    ascent: Float32Array.from(units.map(() => ASCENT)),
    descent: Float32Array.from(units.map(() => DESCENT)),
    hardBreak: Uint8Array.from(units.map(u => (u.hardBreak ? 1 : 0))),
    glue: new Uint8Array(units.length),
    glyphs: {
      first: Uint32Array.from(first),
      face: Uint16Array.from(glyphs.map(g => g.face)),
      id: Uint16Array.from(glyphs.map(g => g.id)),
      x: Float32Array.from(glyphs.map(g => g.x)),
      y: new Float32Array(glyphs.length),
      advance: Float32Array.from(glyphs.map(() => ADVANCE)),
    },
  }
}

// `text` as units: words split at spaces, each unit's advance including
// its trailing space, glyph ids the char codes, pen positions per glyph;
// a character past ASCII is borrowed from face 1, as a font's fallback
// chain would.
function prepare(text: string): FontPreparedText {
  let units: Unit[] = []
  let at = 0
  for (let line of text.split("\n")) {
    let words = line.split(" ")
    for (let [i, word] of words.entries()) {
      let last = i === words.length - 1
      let glyphs = [...word].map((ch, j) => ({ face: ch.charCodeAt(0) > ASCII_LAST ? 1 : 0, id: ch.charCodeAt(0), x: j * ADVANCE }))
      let width = word.length * ADVANCE
      let advance = width + (last ? 0 : ADVANCE)
      let end = at + word.length + (last ? 0 : 1)
      units.push({ start: at, end, advance, width, hardBreak: last, glyphs })
      at = end
    }
    at += 1
  }
  // The last unit's hard break is the text's end, not a break.
  units[units.length - 1]!.hardBreak = false
  return columns(text, units)
}

test("a single line places every glyph at its pen position on one baseline", () => {
  let layout = layoutText(prepare("ab cd"))
  expect(layout.lines.length).toBe(1)
  expect(layout.glyphs.map(g => g.x)).toEqual([0, 10, 30, 40])
  expect(layout.glyphs.every(g => g.y === ASCENT)).toBe(true)
  expect(layout.width).toBe(50)
  expect(layout.height).toBe(ASCENT + DESCENT)
  expect(layout.ascent).toBe(ASCENT)
})

test("a placement carries its glyph's face and id", () => {
  let layout = layoutText(prepare("a\u00e9 b"))
  expect(layout.glyphs.map(g => [g.face, g.id])).toEqual([
    [0, 0x61],
    [1, 0xe9],
    [0, 0x62],
  ])
})

test("a hard break starts a new line one line box down", () => {
  let layout = layoutText(prepare("ab\ncd"))
  expect(layout.lines.length).toBe(2)
  expect(layout.lines[1]!.y).toBe(2 * ASCENT + DESCENT)
  expect(layout.glyphs.map(g => [g.x, g.y])).toEqual([
    [0, ASCENT],
    [10, ASCENT],
    [0, 2 * ASCENT + DESCENT],
    [10, 2 * ASCENT + DESCENT],
  ])
  expect(layout.height).toBe(2 * (ASCENT + DESCENT))
})

test("maxWidth wraps greedily at unit boundaries, an overlong unit goes whole", () => {
  // "aaa bb c": the inks are 30, 20 and 10 with a 10 px space after the
  // first two, so "aaa bb" is 60 wide and the whole line 80.
  let layout = layoutText(prepare("aaa bb c"), { maxWidth: 65 })
  expect(layout.lines.map(l => [l.from, l.to])).toEqual([
    [0, 2],
    [2, 3],
  ])
  expect(layout.lines[0]!.width).toBe(60)
  // One pixel less than "aaa bb" needs breaks after the first unit.
  expect(layoutText(prepare("aaa bb c"), { maxWidth: 59 }).lines.map(l => [l.from, l.to])).toEqual([
    [0, 1],
    [1, 3],
  ])
  // A unit wider than the line is placed whole and overflows.
  let wide = layoutText(prepare("abcdefgh"), { maxWidth: 30 })
  expect(wide.lines.length).toBe(1)
  expect(wide.width).toBe(80)
})

test("a width a hair under the line's ink still fits, a visible shortfall breaks", () => {
  // "aaa bb" is 60 wide. A width that came back from a layout box is a float
  // ulp off the width the text measured, so the fit carries a slack far
  // below a pixel; a tenth of a pixel short is a real shortfall and breaks.
  expect(layoutText(prepare("aaa bb c"), { maxWidth: 59.99 }).lines.map(l => [l.from, l.to])).toEqual([
    [0, 2],
    [2, 3],
  ])
  expect(layoutText(prepare("aaa bb c"), { maxWidth: 59.9 }).lines.map(l => [l.from, l.to])).toEqual([
    [0, 1],
    [1, 3],
  ])
})

test("lines align inside the run's width", () => {
  let right = layoutText(prepare("abcd\nab"), { align: "right" })
  expect(right.lines[1]!.x).toBe(20)
  expect(right.glyphs[4]!.x).toBe(20)
  let center = layoutText(prepare("abcd\nab"), { align: "center" })
  expect(center.lines[1]!.x).toBe(10)
})

test("anchors shift the whole run", () => {
  let text = prepare("abcd")
  expect(layoutText(text, { anchorX: "middle" }).glyphs[0]!.x).toBe(-20)
  expect(layoutText(text, { anchorX: "end" }).glyphs[0]!.x).toBe(-40)
  expect(layoutText(text, { anchorY: "baseline" }).glyphs[0]!.y).toBe(0)
  expect(layoutText(text, { anchorY: "middle" }).glyphs[0]!.y).toBe(ASCENT - (ASCENT + DESCENT) / 2)
  expect(layoutText(text, { anchorY: "bottom" }).glyphs[0]!.y).toBe(-DESCENT)
})

test("an explicit line height sets the baseline step", () => {
  let layout = layoutText(prepare("a\nb\nc"), { lineHeight: 30 })
  expect(layout.lines.map(l => l.y)).toEqual([ASCENT, ASCENT + 30, ASCENT + 60])
  expect(layout.height).toBe(90)
})

test("a non-positive wrap width throws", () => {
  expect(() => layoutText(prepare("ab"), { maxWidth: 0 })).toThrow()
})

test("an empty text is one empty line of no size", () => {
  let layout = layoutText(columns("", []))
  expect(layout.glyphs.length).toBe(0)
  expect(layout.lines.length).toBe(1)
  expect([layout.width, layout.height]).toEqual([0, 0])
})
