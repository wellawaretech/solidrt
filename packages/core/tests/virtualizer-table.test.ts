// The virtualizer's table (virtualizer-table.ts): positions against a plain
// loop, the window of an offset, the anchor and the shift of a change, the
// match of the rows after a change of the data. A pure module, so it runs
// headless on flux.

import { expect, test } from "flux:test"
import {
  anchorRow,
  anchorShift,
  createSizeTable,
  fillWindow,
  learnEstimate,
  measureRow,
  neededRows,
  rebuildSizeTable,
  rowPast,
  rowSize,
  sizeBefore,
  sizeKnown,
  visibleRows,
} from "../src/virtualizer-table.ts"
import type { AnchorRow, SizeTable, SizeTableOptions } from "../src/virtualizer-table.ts"

/** Numbers from 0 to 1, the same ones in every run. */
function random(seed: number): () => number {
  return () => {
    seed = (seed * 1103515245 + 12345) % 2147483648
    return seed / 2147483648
  }
}

let f32 = Math.fround

/** The table's answers beside those of a loop over the sizes. */
function expectLoop(table: SizeTable, lead: number) {
  let starts = [0]
  for (let i = 0; i < table.count; i++) starts.push(starts[i]! + rowSize(table, i))
  for (let i = 0; i <= table.count; i++) expect(sizeBefore(table, i)).toBe(starts[i]!)
  let past = (y: number) => {
    let i = 0
    while (i < table.count && f32(lead + starts[i + 1]!) <= y) i++
    return i
  }
  let end = lead + starts[table.count]!
  for (let part = -0.1; part <= 1.1; part += 0.05) {
    let y = f32(end * part)
    expect([y, rowPast(table, lead, y)]).toEqual([y, past(y)])
  }
  for (let i = 0; i < table.count; i++) {
    let y = f32(lead + starts[i]!)
    expect([i, rowPast(table, lead, y)]).toEqual([i, past(y)])
  }
}

test("positions are those of a plain loop, through random measurements", () => {
  let next = random(7)
  for (let count of [0, 1, 2, 3, 31, 32, 33, 100]) {
    for (let estimatedSize of [undefined, 41.37, (i: number) => 10 + (i % 7)]) {
      let table = createSizeTable({ count, estimatedSize })
      expectLoop(table, 0)
      for (let round = 0; round < 6 && count > 0; round++) {
        for (let k = 0; k < 10; k++) {
          // A row without a size now and then.
          let size = next() < 0.2 ? 0 : 5 + 90 * next()
          measureRow(table, Math.floor(next() * count), size)
        }
        learnEstimate(table)
        expectLoop(table, round * 13.7)
      }
    }
  }
})

test("a measurement answers whether it is news, and the estimate is the mean of the measured rows", () => {
  let table = createSizeTable({ count: 100 })
  expect(sizeKnown(table, 3)).toBe(false)
  expect(measureRow(table, 3, 20)).toBe(true)
  expect(measureRow(table, 3, 20)).toBe(false)
  expect(measureRow(table, 4, 40)).toBe(true)
  expect(measureRow(table, 4, 50)).toBe(true)
  // Not in the middle of a round's measurements.
  let seed = rowSize(table, 5)
  learnEstimate(table)
  expect(rowSize(table, 5)).toBe(35)
  expect(seed).not.toBe(35)
  expect([rowSize(table, 3), sizeKnown(table, 3), sizeKnown(table, 5)]).toEqual([20, true, false])

  let told = createSizeTable({ count: 10, estimatedSize: 60 })
  measureRow(told, 0, 20)
  learnEstimate(told)
  expect(rowSize(told, 1)).toBe(60)

  let known = createSizeTable({ count: 10, size: 60 })
  expect(measureRow(known, 0, 20)).toBe(false)
  expect([rowSize(known, 0), sizeKnown(known, 0)]).toEqual([60, true])
})

test("rows that all measure zero leave an estimate above zero", () => {
  let table = createSizeTable({ count: 10 })
  measureRow(table, 0, 0)
  measureRow(table, 1, 0)
  learnEstimate(table)
  expect(rowSize(table, 5)).toBeGreaterThan(0)
})

test("a size that is not above zero throws, with the row it is for", () => {
  for (let size of [0, -1, NaN, Infinity]) {
    expect(() => createSizeTable({ count: 1, size })).toThrow("size must be")
    expect(() => createSizeTable({ count: 1, estimatedSize: size })).toThrow(
      "estimatedSize must be",
    )
    expect(() => createSizeTable({ count: 4, size: (i) => (i === 2 ? size : 1) })).toThrow("row 2")
  }
})

// ---- The window ----

test("the rows in view, and those needed within the overscan", () => {
  let table = createSizeTable({ count: 100, size: 10 })
  expect(visibleRows(table, 0, 200, 50)).toEqual({ start: 20, end: 25 })
  expect(neededRows(table, 0, 200, 50, 30)).toEqual({ start: 17, end: 28 })
  // Parts of rows count, and the ends of the data are the ends.
  expect(visibleRows(table, 0, 205, 50)).toEqual({ start: 20, end: 26 })
  expect(neededRows(table, 0, 0, 50, 30)).toEqual({ start: 0, end: 8 })
  expect(neededRows(table, 0, 950, 50, 30)).toEqual({ start: 92, end: 100 })
  // What stands ahead of the rows moves them.
  expect(visibleRows(table, 25, 0, 50)).toEqual({ start: 0, end: 3 })
  expect(neededRows(table, 100, 0, 50, 30)).toEqual({ start: 0, end: 0 })
  // Past the end of the data nothing is in view.
  expect(visibleRows(table, 0, 1010, 50)).toEqual({ start: 100, end: 100 })
  expect(neededRows(table, 0, 1010, 50, 30)).toEqual({ start: 98, end: 100 })
  let empty = createSizeTable({ count: 0 })
  expect(visibleRows(empty, 0, 0, 50)).toEqual({ start: 0, end: 0 })
  expect(neededRows(empty, 0, 0, 50, 30)).toEqual({ start: 0, end: 0 })
})

test("rows without a size do not mount the whole list, and the viewport comes ahead of the overscan", () => {
  let viewport = 40
  let overscan = 30
  let table = createSizeTable({ count: 10_000, estimatedSize: 10 })
  for (let i = 0; i < 5_000; i++) measureRow(table, i, 0)
  let visible = visibleRows(table, 0, 0, viewport)
  let needed = neededRows(table, 0, 0, viewport, overscan)
  // The first row past offset 0 is the first one with a size.
  expect(visible).toEqual({ start: 5_000, end: 5_004 })
  expect(needed.start).toBe(5_000 - overscan)
  expect(needed.end).toBeGreaterThanOrEqual(visible.end)
  expect(needed.end - needed.start).toBeLessThanOrEqual(viewport + 2 * overscan + 1)

  // Rows of a pixel, at an offset between two of them: as many as the
  // viewport can show, plus one.
  let fine = createSizeTable({ count: 10_000, size: 1 })
  expect(neededRows(fine, 0, 100.5, viewport, 0)).toEqual({ start: 100, end: 141 })
})

// ---- The anchor ----

test("the anchor is the first row past the offset that the last frame showed", () => {
  let table = createSizeTable({ count: 100, estimatedSize: 10 })
  let rows = (from: number, to: number, seen: (index: number) => boolean): AnchorRow[] =>
    Array.from({ length: to - from }, (_, i) => ({ on: from + i, seen: seen(from + i) }))
  let anchor = (rows: AnchorRow[], offset = 200) => anchorRow(table, 0, offset, 100, rows)
  let all = () => true
  expect(anchor(rows(15, 35, all))).toBe(20)
  // Rows 15 to 22 are of this frame, or come into view in it: they are past the
  // offset, and the user looks at 23 and what follows.
  expect(anchor(rows(15, 35, (i) => i >= 23))).toBe(23)
  expect(anchor(rows(15, 35, (i) => i >= 23).reverse())).toBe(23)
  // What was in view is all ahead of the offset, or out of reach, or there is
  // nothing.
  expect(anchor(rows(15, 35, (i) => i < 18))).toBe(20)
  expect(anchor(rows(15, 35, (i) => i >= 30))).toBe(20)
  expect(anchor([])).toBe(20)
  expect(anchor(rows(15, 35, all), 1000)).toBe(-1)
})

/** The shift after the sizes of some rows changed under one table. */
function shiftOf(table: SizeTable, anchor: number, change: () => void): number {
  let was = sizeBefore(table, anchor)
  change()
  return sizeBefore(table, anchor) - was
}

test("a size that changes ahead of the anchor moves it, and one at it or behind it does not", () => {
  let table = createSizeTable({ count: 100, estimatedSize: 10 })
  expect(shiftOf(table, 20, () => measureRow(table, 19, 25))).toBe(15)
  expect(shiftOf(table, 20, () => measureRow(table, 20, 25))).toBe(0)
  expect(shiftOf(table, 20, () => measureRow(table, 21, 25))).toBe(0)
})

test("a jump to the start of a row makes that row the anchor, whatever the sizes add up to", () => {
  // Sums that 32 bits cannot hold: the 64-bit end of the row before is past
  // the 32-bit offset in some of them.
  for (let estimatedSize of [41.37, 33.3, 0.1, 47.123, 61.7]) {
    let table = createSizeTable({ count: 3000, estimatedSize })
    for (let i = 0; i < table.count; i += 7) {
      let y = f32(12.3 + sizeBefore(table, i))
      expect([estimatedSize, i, rowPast(table, 12.3, y)]).toEqual([estimatedSize, i, i])
      expect(anchorRow(table, 12.3, y, 100, [])).toBe(i)
    }
  }
})

// ---- The data ----

let letters = (text: string) => text.split("")

/** A table with a size for every row: its key's code. */
function measured(keys: readonly string[], options: Partial<SizeTableOptions> = {}): SizeTable {
  let table = createSizeTable({ count: keys.length, keys, ...options })
  keys.forEach((key, i) => measureRow(table, i, key.charCodeAt(0)))
  learnEstimate(table)
  return table
}

test("a rebuild keeps the size of each row that is still there, and says where it is", () => {
  let changes: [from: string, to: string, moves: number[]][] = [
    ["abcd", "abcd", [0, 1, 2, 3]],
    ["abcd", "xyabcd", [2, 3, 4, 5]],
    ["abcd", "abcdxy", [0, 1, 2, 3]],
    ["abcd", "abxcd", [0, 1, 3, 4]],
    ["abcd", "ad", [0, -1, -1, 1]],
    ["abcd", "", [-1, -1, -1, -1]],
    ["abcd", "wxyz", [-1, -1, -1, -1]],
    ["abcd", "dcba", [3, 2, 1, 0]],
    ["abcd", "axdbz", [0, 3, -1, 2]],
    // The same key more than once: in order.
    ["aaa", "aa", [0, 1, -1]],
    ["xaazw", "yabab", [-1, 1, 3, -1, -1]],
    ["xabab", "ybaab", [-1, 2, 1, 3, 4]],
  ]
  for (let [from, to, want] of changes) {
    let old = measured(letters(from))
    let { table, moves } = rebuildSizeTable(old, { count: to.length, keys: letters(to) })
    expect([from, to, letters(from).map((_, i) => moves.to(i))]).toEqual([from, to, want])
    expect(moves.some).toBe(want.some((i) => i >= 0))
    letters(to).forEach((key, i) => {
      let kept = want.includes(i)
      expect([from, to, i, sizeKnown(table, i)]).toEqual([from, to, i, kept])
      expect(rowSize(table, i)).toBe(kept ? key.charCodeAt(0) : old.estimate)
    })
    expectLoop(table, 0)
  }
})

test("without keys a row is its index", () => {
  let old = createSizeTable({ count: 4 })
  for (let i = 0; i < 4; i++) measureRow(old, i, 10 + i)
  let { table, moves } = rebuildSizeTable(old, { count: 3 })
  expect([0, 1, 2, 3].map(moves.to)).toEqual([0, 1, 2, -1])
  expect([0, 1, 2].map((i) => rowSize(table, i))).toEqual([10, 11, 12])
})

test("a rebuild takes the new estimate and the new known sizes", () => {
  let keys = letters("abcd")
  let old = measured(keys.slice(0, 2), {})
  let wider = rebuildSizeTable(old, { count: 4, keys, estimatedSize: (i) => 10 * (i + 1) }).table
  expect([0, 1, 2, 3].map((i) => rowSize(wider, i))).toEqual([97, 98, 30, 40])
  let known = rebuildSizeTable(wider, { count: 4, keys, size: 5 }).table
  expect(sizeBefore(known, 4)).toBe(20)
  expect(rebuildSizeTable(known, { count: 4, keys }).table.measuredCount).toBe(0)
})

test("the shift of a change of the data is what came or went ahead of the anchor", () => {
  let size = 10
  let shift = (from: string, to: string, anchor: string) => {
    let old = createSizeTable({ count: from.length, keys: letters(from), size })
    let { table, moves } = rebuildSizeTable(old, { count: to.length, keys: letters(to), size })
    return anchorShift(old, table, moves, from.indexOf(anchor))
  }
  expect(shift("abcd", "xxabcd", "c")).toBe(20)
  expect(shift("abcd", "bcd", "c")).toBe(-10)
  expect(shift("abcd", "abcxd", "c")).toBe(0)
  expect(shift("abcd", "cabd", "c")).toBe(-20)
  // The anchor itself: what follows takes its place.
  expect(shift("abcd", "abd", "c")).toBe(0)
  expect(shift("abcd", "xabd", "c")).toBe(10)
  expect(shift("abcd", "d", "c")).toBe(-20)
  expect(shift("abcd", "abxd", "c")).toBe(0)
  // Other data, and no anchor.
  expect(shift("abcd", "wxyz", "c")).toBe(0)
  expect(shift("abcd", "xabcd", "-")).toBe(0)
})

test("fillWindow goes on with rows like the measured ones beside them", () => {
  let table = createSizeTable({ count: 1000, estimatedSize: 100 })
  // Four rows of 20 px where the estimate had 400.
  for (let i = 500; i < 504; i++) measureRow(table, i, 20)
  let had = { start: 500, end: 504 }
  let from = 50_000
  let all = () => true
  let fill = (from: number, to: number, batch = 1) =>
    fillWindow(table, 0, had, all, from, to - from, 0, batch)
  // 320 px left: 4 rows by the estimate, 16 by their neighbours.
  expect(fill(from, from + 400)).toEqual({ start: 500, end: 520 })
  // The next ones of a frame leave less to the guess.
  expect(fill(from, from + 400, 2)).toEqual({ start: 500, end: 568 })
  // At both ends, and within the list.
  expect(fill(from - 200, from + 100)).toEqual({ start: 490, end: 505 })
  expect(fill(from, 1e6)).toEqual({ start: 500, end: 1000 })
  // Never fewer than the estimate says.
  for (let i = 500; i < 504; i++) measureRow(table, i, 300)
  expect(fill(from, from + 1500)).toEqual({ start: 500, end: 507 })
  // A row whose size is known needs no guess.
  for (let i = 500; i < 504; i++) measureRow(table, i, 20)
  measureRow(table, 504, 90)
  expect(fill(from, from + 400)).toEqual({ start: 500, end: 517 })
  // Rows that measured nothing: one for each pixel.
  let flat = createSizeTable({ count: 1000, estimatedSize: 100 })
  for (let i = 500; i < 504; i++) measureRow(flat, i, 0)
  expect(fillWindow(flat, 0, had, all, from, 400, 0, 1).end).toBe(904)
})

test("fillWindow counts rows like the measured ones also where none of them is needed", () => {
  // Rows of 10 px where 200 were guessed: they are all ahead of the offset, or
  // behind the view.
  for (let had of [
    { start: 480, end: 483 },
    { start: 503, end: 506 },
  ]) {
    let table = createSizeTable({ count: 1000, estimatedSize: 200 })
    for (let i = had.start; i < had.end; i++) measureRow(table, i, 10)
    let offset = sizeBefore(table, 500)
    let { start, end } = fillWindow(table, 0, had, () => true, offset, 400, 100, 1)
    expect({ had, start, end }).toEqual({ had, start: 490, end: 550 })
  }
})

test("fillWindow takes no more rows than there are pixels left", () => {
  let table = createSizeTable({ count: 100_000, estimatedSize: 100 })
  for (let i = 500; i < 504; i++) measureRow(table, i, 0)
  let from = sizeBefore(table, 500)
  let { start, end } = fillWindow(table, 0, { start: 500, end: 504 }, () => true, from, 400, 100, 4)
  expect({ start, end }).toEqual({ start: 400, end: 1004 })
})

test("fillWindow goes by the rows that this frame measured at the open end", () => {
  let table = createSizeTable({ count: 1000, estimatedSize: 600 })
  // Tall rows that were there, and short ones that came in on both sides.
  for (let i = 500; i < 510; i++) measureRow(table, i, i < 502 || i >= 508 ? 12 : 600)
  let had = { start: 500, end: 510 }
  let fresh = (index: number) => index < 502 || index >= 508
  let top = sizeBefore(table, 500)
  let bottom = sizeBefore(table, 510)
  let fill = (fresh: (index: number) => boolean) =>
    fillWindow(table, 0, had, fresh, top - 120, bottom - top + 360, 0, 1)
  expect(fill(fresh)).toEqual({ start: 490, end: 530 })
  // Without one of them the mean of all there are is the best guess.
  expect(fill(() => false)).toEqual({ start: 499, end: 511 })
})
