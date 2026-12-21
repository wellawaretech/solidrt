// Prepared text: prepareText's columns, and breakLines on the <text>
// breaker against layoutNextLine's one-line-at-a-time loop (the same greedy
// rule, so the same lines).

import { test, expect } from "@solidrt/test"
import { breakLines, layoutNextLine, measureText, prepareText } from "@solidrt/core"
import { createFont, destroyFont, prepareText as prepareOnFont } from "flux:font"
import type { MeasureTextOptions, PreparedText } from "@solidrt/core"

const FONT: MeasureTextOptions = { fontSize: 16, lineHeight: 1.3 }
const PARAGRAPH =
  "Measure every word once, then decide where the lines go by arithmetic.\n" +
  "A compositor does not reshape a letter when the column narrows; only the breaks move. " +
  "Antidisestablishmentarianism overflows a narrow line on its own.\n\n" +
  "A blank line above, and a last line without a break."
// Widths that wrap the paragraph differently: narrower than its longest
// word, a few words, most of a line, and no wrapping at all.
const WIDTHS = [40, 97, 180, 333.3, Infinity]

// The lines layoutNextLine gives for the whole text at one width.
function loop(prepared: PreparedText, width: number) {
  let lines = []
  let cursor = 0
  let line
  while ((line = layoutNextLine(prepared, cursor, width))) {
    lines.push(line)
    cursor = line.cursor
  }
  return lines
}

test("prepareText returns one column per unit field", () => {
  let prepared = prepareText("two words\nthree", FONT)
  expect(prepared.length).toBe(3)
  expect(Array.from(prepared.start)).toEqual([0, 4, 10])
  expect(Array.from(prepared.end)).toEqual([4, 10, 15])
  expect(Array.from(prepared.hardBreak)).toEqual([0, 1, 0])
  expect(Array.from(prepared.glue)).toEqual([0, 0, 0])
  expect(prepared.advance[0]!).toBeGreaterThan(prepared.width[0]!)
  expect(prepared.run).toBe(undefined)
  expect(prepared.carets).toBe(undefined)
})

test("runs add the run column and glue pieces of a unit that crosses one", () => {
  let text = "plain bolder tail"
  let prepared = prepareText(text, { ...FONT, runs: [{ start: 6, end: 10, fontWeight: 700 }] })
  // "bold" is the run, "er " continues its wrap unit in the base font.
  expect(Array.from(prepared.run!)).toEqual([-1, 0, -1, -1])
  expect(Array.from(prepared.glue)).toEqual([0, 0, 1, 0])
})

test("carets are one table indexed per unit", () => {
  let prepared = prepareText("ab cd", { ...FONT, carets: true })
  let { first, offset, x } = prepared.carets!
  expect(Array.from(first)).toEqual([0, 4, 7])
  // "ab ": a stop at each grapheme boundary, absolute offsets.
  expect(Array.from(offset)).toEqual([0, 1, 2, 3, 3, 4, 5])
  expect(x[0]).toBe(0)
  expect(x[3]).toBeCloseTo(prepared.advance[0]!, 4)
})

test("breakLines breaks where layoutNextLine does", () => {
  let prepared = prepareText(PARAGRAPH, FONT)
  for (let width of WIDTHS) {
    let expected = loop(prepared, width)
    let lines = breakLines(prepared, width)
    expect(lines.length).toBe(expected.length)
    expect(Array.from(lines.from)).toEqual(expected.map(l => l.from))
    expect(Array.from(lines.to)).toEqual(expected.map(l => l.to))
    expect(Array.from(lines.hardBreak)).toEqual(expected.map(l => (l.hardBreak ? 1 : 0)))
    expect(Array.from(lines.width)).toBeCloseTo(expected.map(l => l.width), 3)
    expect(Array.from(lines.height)).toBeCloseTo(expected.map(l => l.height), 3)
    expect(Array.from(lines.ascent)).toBeCloseTo(expected.map(l => l.ascent), 3)
    let top = 0
    let tops = expected.map(l => {
      let y = top
      top += l.height
      return y
    })
    expect(Array.from(lines.y)).toBeCloseTo(tops, 3)
    expect(lines.totalHeight).toBeCloseTo(top, 3)
  }
})

test("breakLines balances on request, keeping the line count", () => {
  let prepared = prepareText("one two three four five six seven", FONT)
  let width = breakLines(prepared, Infinity).width[0]! * 0.7
  let greedy = breakLines(prepared, width)
  let balanced = breakLines(prepared, width, { textWrap: "balance" })
  expect(balanced.length).toBe(greedy.length)
  let widest = (lines: { width: Float32Array }) => Math.max(...lines.width)
  expect(widest(balanced)).toBeLessThan(widest(greedy))
})

test("breakLines takes columns built by hand", () => {
  let lines = breakLines(
    {
      text: "ab cd",
      length: 2,
      start: Uint32Array.of(0, 3),
      end: Uint32Array.of(3, 5),
      advance: Float32Array.of(30, 20),
      width: Float32Array.of(20, 20),
      ascent: Float32Array.of(8, 8),
      descent: Float32Array.of(2, 2),
      hardBreak: Uint8Array.of(0, 0),
      glue: Uint8Array.of(0, 0),
    },
    45,
  )
  expect(Array.from(lines.to)).toEqual([1, 2])
  expect(Array.from(lines.y)).toEqual([0, 10])
})

test("breakLines throws on a bad width, columns or textWrap", () => {
  let prepared = prepareText("ab cd", FONT)
  expect(() => breakLines(prepared, -1)).toThrow("width")
  expect(() => breakLines(prepared, NaN)).toThrow("width")
  expect(() => breakLines({ ...prepared, advance: new Float32Array(1) }, 10)).toThrow("prepared.advance")
  expect(() => breakLines({ ...prepared, glue: new Float32Array(prepared.length) as never }, 10)).toThrow("prepared.glue")
  expect(() => breakLines(prepared, 10, { textWrap: "even" as never })).toThrow("textWrap")
})

test("prepareText throws on invalid options", () => {
  expect(() => prepareText("a", { fontSize: "big" as never })).toThrow("fontSize")
  expect(() => prepareText("abc", { runs: [{ start: 2, end: 1 }] })).toThrow("runs")
})

test("an empty text prepares and breaks to nothing", () => {
  let prepared = prepareText("", FONT)
  expect(prepared.length).toBe(0)
  expect(breakLines(prepared, 100).length).toBe(0)
})

test("fontSize 0 measures and prepares as nothing, and a negative size throws", () => {
  let zero = { ...FONT, fontSize: 0 }
  expect(measureText("two words", zero)).toEqual({ width: 0, height: 0 })
  let prepared = prepareText("two words", zero)
  expect(prepared.length).toBe(2)
  expect(Array.from(prepared.advance)).toEqual([0, 0])
  expect(Array.from(prepared.width)).toEqual([0, 0])
  // flux:font's own shaping, on a font made at a size, prepared at 0.
  let font = createFont({ fontFamily: "sans", fontSize: FONT.fontSize }, { cells: "mask", label: "prepare-zero" })
  let onFont = prepareOnFont(font, "two words", { fontSize: 0 })
  expect(Array.from(onFont.advance)).toEqual([0, 0])
  expect(Array.from(onFont.glyphs.advance).every(advance => advance === 0)).toBe(true)
  destroyFont(font)
  expect(() => measureText("a", { fontSize: -1 })).toThrow("fontSize must be a non-negative number")
  expect(() => prepareText("a", { fontSize: Number.NaN })).toThrow("fontSize must be a non-negative number")
})

// Seven short paragraphs of seven words: each breaks 6 + 1 greedily at the
// width of six words and balances to 4 + 3.
let paragraphs = (count: number) =>
  Array.from({ length: count }, () => "aa aa aa aa aa aa aa").join("\n")

test("breakLines balances up to balanceMaxLines lines", () => {
  let six = prepareText(paragraphs(3), FONT)
  let width = breakLines(prepareText("aa aa aa aa aa aa", FONT), Infinity).width[0]! + 1
  let firstLine = (lines: { to: Uint32Array }) => lines.to[0]
  let greedy = breakLines(six, width)
  expect(greedy.length).toBe(6)
  expect(firstLine(greedy)).toBe(6)
  // At the default limit (6) a six-line text balances.
  expect(firstLine(breakLines(six, width, { textWrap: "balance" }))).toBe(4)
  let eight = prepareText(paragraphs(4), FONT)
  // Past it the lines are the greedy ones: more lines than the limit says so.
  let past = breakLines(eight, width, { textWrap: "balance" })
  expect(past.length).toBe(8)
  expect(firstLine(past)).toBe(6)
  expect(firstLine(breakLines(eight, width, { textWrap: "balance", balanceMaxLines: 8 }))).toBe(4)
  expect(
    firstLine(breakLines(eight, width, { textWrap: "balance", balanceMaxLines: Infinity })),
  ).toBe(4)
  expect(firstLine(breakLines(eight, width, { textWrap: "balance", balanceMaxLines: null }))).toBe(
    6,
  )
  for (let refused of [0, 2.5, -1, NaN, "6"]) {
    expect(() =>
      breakLines(eight, width, { textWrap: "balance", balanceMaxLines: refused as number }),
    ).toThrow(TypeError)
  }
})
