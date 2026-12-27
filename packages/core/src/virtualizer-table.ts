// The pure half of the virtualizer (virtualizer.ts): the size of every row of
// a list, where each row starts, which rows an offset needs, and how far the
// offset has to move so that a change of the sizes or of the data leaves the
// rows on the screen where they are. No runtime imports, so it is tested on
// the bare flux binary.
//
// A row has a size of its own (measured, or given by the app) or takes the
// estimate that all the others share. Two Fenwick trees hold the sum and the
// number of the own sizes, so a position, a search and a new size cost the
// logarithm of the count, and a new estimate costs nothing.
//
// Positions are sums in 64 bits, but the runtime keeps an offset in 32. Every
// position is rounded to 32 bits before it is compared with one: a jump to the
// start of a row would else land a hair ahead of it or behind it, and the row
// before would count as the first one in view.

/** A size for every row, or one per row. */
export type RowSize = number | ((index: number) => number)

/** Rows from `start` up to `end`, which is not in the range. */
export type IndexRange = { start: number; end: number }

export type SizeTableOptions = {
  count: number
  /** The identity of each row; without it a row is its index. */
  keys?: readonly unknown[]
  /** Known sizes: no row is measured. */
  size?: RowSize
  /** The size of a row before its first measurement; without it the mean of
   * the measured rows. */
  estimatedSize?: RowSize
}

// Where the size of a row comes from: the shared estimate, a function of the
// app, or a measurement.
const SHARED = 0
const GIVEN = 1
const MEASURED = 2

export type SizeTable = {
  readonly count: number
  readonly keys: readonly unknown[] | undefined
  /** The app knows the sizes: `measure` changes nothing. */
  readonly fixed: boolean
  /** The estimate follows the measured rows. */
  readonly learns: boolean
  /** The size of every row without one of its own. */
  estimate: number
  /** The estimate is a mean, and no longer the first guess. */
  learned: boolean
  /** By row: its own size and where that comes from. */
  readonly sizes: Float32Array
  readonly source: Uint8Array
  /** The Fenwick trees, from 1: the sum and the number of the own sizes. */
  readonly sums: Float64Array
  readonly owned: Uint32Array
  measuredSum: number
  measuredCount: number
}

// The estimate until the first row is measured, px: a line of text with some
// padding. It decides how many rows the first layout round mounts, and holds
// for no longer than that round.
const SEED_ESTIMATE = 48

// The least a mean may be, px. Rows that all measured zero would give an
// estimate that no number of rows can fill a viewport with.
const MIN_ESTIMATE = 1

function checked(size: number, name: string, index?: number): number {
  if (!(size > 0 && Number.isFinite(size))) {
    let at = index === undefined ? "" : ` for row ${index}`
    throw new RangeError(`${name} must be a finite number above zero, got ${size}${at}`)
  }
  return Math.fround(size)
}

export function createSizeTable(options: SizeTableOptions): SizeTable {
  return rebuildSizeTable(undefined, options).table
}

/** Where the rows of a table are in the one that replaced it. */
export type RowMoves = {
  /** The new index of a row, or -1 when it is gone. */
  to(index: number): number
  /** Whether any row is in both. */
  some: boolean
}

const NO_MOVES: RowMoves = { to: () => -1, some: false }

/**
 * The table for changed data, with the measured sizes of the rows that are
 * still there. The rows ahead of the first difference and behind the last one
 * are found by one pass over the keys, without a map, which is all that an
 * insert or a removal takes. A key that occurs more than once is matched in
 * order.
 */
export function rebuildSizeTable(
  old: SizeTable | undefined,
  options: SizeTableOptions,
): { table: SizeTable; moves: RowMoves } {
  let { count, keys, size, estimatedSize } = options
  let fixed = size !== undefined
  let given = size ?? estimatedSize
  let name = fixed ? "size" : "estimatedSize"
  let table: SizeTable = {
    count,
    keys,
    fixed,
    learns: given === undefined,
    estimate: typeof given === "number" ? checked(given, name) : SEED_ESTIMATE,
    learned: false,
    sizes: new Float32Array(count),
    source: new Uint8Array(count),
    sums: new Float64Array(count + 1),
    owned: new Uint32Array(count + 1),
    measuredSum: 0,
    measuredCount: 0,
  }
  let moves = old ? matchRows(old, table) : NO_MOVES
  if (old && !fixed && old.measuredCount > 0) {
    for (let from = 0; from < old.count; from++) {
      if (old.source[from] !== MEASURED) continue
      let to = moves.to(from)
      if (to < 0) continue
      table.sizes[to] = old.sizes[from]!
      table.source[to] = MEASURED
      table.measuredSum += old.sizes[from]!
      table.measuredCount++
    }
  }
  if (typeof given === "function") {
    for (let i = 0; i < count; i++) {
      if (table.source[i] === MEASURED) continue
      table.sizes[i] = checked(given(i), name, i)
      table.source[i] = GIVEN
    }
  }
  if (typeof given === "function" || table.measuredCount > 0) fillTrees(table)
  // The rows that went keep their say in the mean, or a list whose data is
  // replaced would start from the seed again.
  if (table.learns && old?.learns) {
    table.estimate = old.estimate
    table.learned = old.learned
  }
  return { table, moves }
}

function fillTrees(table: SizeTable) {
  let { count, sizes, source, sums, owned } = table
  for (let i = 1; i <= count; i++) {
    if (source[i - 1] !== SHARED) {
      sums[i]! += sizes[i - 1]!
      owned[i]! += 1
    }
    let parent = i + (i & -i)
    if (parent <= count) {
      sums[parent]! += sums[i]!
      owned[parent]! += owned[i]!
    }
  }
}

function matchRows(old: SizeTable, next: SizeTable): RowMoves {
  let a = old.keys
  let b = next.keys
  let shorter = Math.min(old.count, next.count)
  if (!a || !b) {
    if (a || b) return NO_MOVES
    return { to: (index) => (index < next.count ? index : -1), some: shorter > 0 }
  }
  let head = 0
  while (head < shorter && a[head] === b[head]) head++
  let tail = 0
  while (tail < shorter - head && a[old.count - 1 - tail] === b[next.count - 1 - tail]) tail++
  let oldEnd = old.count - tail
  let newEnd = next.count - tail
  // What is left between them: rows that moved, came or went.
  let between: Int32Array | undefined
  let found = 0
  if (head < oldEnd && head < newEnd) {
    between = new Int32Array(oldEnd - head).fill(-1)
    // The first row of each key, and behind it the next one of the same key.
    let first = new Map<unknown, number>()
    let after: Map<number, number> | undefined
    for (let i = oldEnd - 1; i >= head; i--) {
      let same = first.get(a[i])
      if (same !== undefined) (after ??= new Map()).set(i, same)
      first.set(a[i], i)
    }
    for (let i = head; i < newEnd; i++) {
      let from = first.get(b[i])
      if (from === undefined) continue
      between[from - head] = i
      found++
      let same = after?.get(from)
      if (same === undefined) first.delete(b[i])
      else first.set(b[i], same)
    }
  }
  return {
    to: (index) => {
      if (index < head) return index
      if (index >= oldEnd) return index - old.count + next.count
      return between ? between[index - head]! : -1
    },
    some: head + tail + found > 0,
  }
}

/**
 * Takes the measured size of a row, and answers whether it is news. The
 * estimate stays: `learnEstimate` has the measurements of a round count at
 * once.
 */
export function measureRow(table: SizeTable, index: number, size: number): boolean {
  let { count, sizes, source, sums, owned, fixed } = table
  if (fixed) return false
  let was = source[index]!
  let old = sizes[index]!
  size = Math.fround(size)
  if (was === MEASURED && old === size) return false
  sizes[index] = size
  source[index] = MEASURED
  let more = was === SHARED ? size : size - old
  let one = was === SHARED ? 1 : 0
  for (let i = index + 1; i <= count; i += i & -i) {
    sums[i]! += more
    owned[i]! += one
  }
  table.measuredSum += was === MEASURED ? size - old : size
  if (was !== MEASURED) table.measuredCount++
  return true
}

export let measuredMean = (table: SizeTable) =>
  Math.max(MIN_ESTIMATE, Math.fround(table.measuredSum / table.measuredCount))

/** Sets the estimate to the mean of the measured rows, where the app gives
 * none. It moves every row that rests on it. */
export function learnEstimate(table: SizeTable) {
  if (!table.learns || table.measuredCount === 0) return
  table.estimate = measuredMean(table)
  table.learned = true
}

/** Whether the mean of the measured rows left the learned estimate by more
 * than `ratio` of it. */
export function estimateDrifted(table: SizeTable, ratio: number): boolean {
  if (!table.learned || table.measuredCount === 0) return false
  return Math.abs(measuredMean(table) - table.estimate) > ratio * table.estimate
}

export function rowSize(table: SizeTable, index: number): number {
  return table.source[index] === SHARED ? table.estimate : table.sizes[index]!
}

/** Whether the size of a row is known and not an estimate. */
export function sizeKnown(table: SizeTable, index: number): boolean {
  return table.fixed || table.source[index] === MEASURED
}

/** The size of the rows ahead of `index`; at the count, of all rows. */
export function sizeBefore(table: SizeTable, index: number, estimate = table.estimate): number {
  let { sums, owned } = table
  let sum = 0
  let own = 0
  for (let i = index; i > 0; i -= i & -i) {
    sum += sums[i]!
    own += owned[i]!
  }
  return sum + (index - own) * estimate
}

// How many rows end at or ahead of `offset` in content where row 0 starts at
// `lead`; with `strict`, only ahead of it.
function rowsBefore(table: SizeTable, lead: number, offset: number, strict: boolean): number {
  let { count, sums, owned, estimate } = table
  let rows = 0
  let end = 0
  for (let step = count > 0 ? 1 << (31 - Math.clz32(count)) : 0; step > 0; step >>= 1) {
    let to = rows + step
    if (to > count) continue
    let next = end + sums[to]! + (step - owned[to]!) * estimate
    let at = Math.fround(lead + next)
    if (strict ? at < offset : at <= offset) {
      rows = to
      end = next
    }
  }
  return rows
}

/** The first row whose end is past `offset`; the count when none is. `lead`
 * is where row 0 starts. */
export function rowPast(table: SizeTable, lead: number, offset: number): number {
  return rowsBefore(table, lead, offset, false)
}

/** The first row that starts at `offset` or behind it; the count when none does. */
function rowFrom(table: SizeTable, lead: number, offset: number): number {
  if (Math.fround(lead) >= offset) return 0
  return Math.min(table.count, rowsBefore(table, lead, offset, true) + 1)
}

/** The rows that intersect the viewport. */
export function visibleRows(
  table: SizeTable,
  lead: number,
  offset: number,
  viewport: number,
): IndexRange {
  let start = rowPast(table, lead, offset)
  return { start, end: Math.max(start, rowFrom(table, lead, offset + viewport)) }
}

/**
 * The rows that an offset needs: those in the viewport and `overscan` px on
 * both sides of it. No more of them than the pixels they have to fill, so that
 * a run of rows without a size does not mount the whole list.
 */
export function neededRows(
  table: SizeTable,
  lead: number,
  offset: number,
  viewport: number,
  overscan: number,
): IndexRange {
  let start = rowPast(table, lead, offset - overscan)
  let end = Math.max(start, rowFrom(table, lead, offset + viewport + overscan))
  // An offset between two pixels reaches into one more.
  let most = Math.ceil(viewport + 2 * overscan) + 1
  if (end - start > most) {
    start = Math.max(start, rowPast(table, lead, offset) - Math.floor(overscan))
    end = Math.min(end, start + most)
  }
  return { start, end }
}

/**
 * The rows to go on with when those of `had` were measured and leave a part of
 * `from` to `to` open that `needs` fills by the estimate. Rows are like their
 * neighbours (the short ones of a section, the tall ones of the next), so an
 * open end takes as many as rows of the mean of those beside it fill it with:
 * the ones that this frame measured there (`fresh`), or all of `had` without
 * one. Never fewer than `needs`, and none for rows whose size is known.
 */
export function fillWindow(
  table: SizeTable,
  lead: number,
  had: IndexRange,
  fresh: (index: number) => boolean,
  needs: IndexRange,
  from: number,
  to: number,
): IndexRange {
  let { count, source } = table
  if (needs.start >= had.end || needs.end <= had.start) return needs
  let mean = (from: number, to: number) => {
    if (from === to) return mean(had.start, had.end)
    let px = sizeBefore(table, to) - sizeBefore(table, from)
    return Math.max(MIN_ESTIMATE, px / (to - from))
  }
  let { start, end } = needs
  if (start < had.start && source[had.start - 1] === SHARED) {
    let beside = had.start
    while (beside < had.end && fresh(beside)) beside++
    let open = lead + sizeBefore(table, had.start) - from
    start = Math.min(start, Math.max(0, had.start - Math.ceil(open / mean(had.start, beside))))
  }
  if (end > had.end && source[had.end] === SHARED) {
    let beside = had.end
    while (beside > had.start && fresh(beside - 1)) beside--
    let open = to - lead - sizeBefore(table, had.end)
    end = Math.max(end, Math.min(count, had.end + Math.ceil(open / mean(beside, had.end))))
  }
  return { start, end }
}

/** A mounted row as the anchor rule sees it: `seen` once a frame has painted it. */
export type AnchorRow = { index: number; seen: boolean }

/**
 * The row that a correction keeps in place: the first one whose end is past
 * the offset among the rows of `window` that an earlier frame painted. A row
 * that this frame mounted stands between the offset and the rows that the user
 * looks at, and one that is mounted outside the window (it has the focus) says
 * nothing about them. With no such row, the first one past the offset. -1 when
 * no row is past it.
 */
export function anchorRow(
  table: SizeTable,
  lead: number,
  offset: number,
  rows: Iterable<AnchorRow>,
  window: IndexRange,
): number {
  let first = rowPast(table, lead, offset)
  if (first === table.count) return -1
  let anchor = -1
  for (let { index, seen } of rows) {
    if (!seen || index < first || index < window.start || index >= window.end) continue
    if (anchor < 0 || index < anchor) anchor = index
  }
  return anchor < 0 ? first : anchor
}

/**
 * How far the content ahead of the anchor moved it from one table to the next,
 * which is what the offset has to move by. For an anchor that is gone, the
 * rows that were ahead of it count, so that what follows takes its place. Zero
 * when no row is in both tables: the data is another one, and its offset means
 * nothing here.
 */
export function anchorShift(
  from: SizeTable,
  to: SizeTable,
  moves: RowMoves,
  anchor: number,
): number {
  if (anchor < 0 || !moves.some) return 0
  let was = sizeBefore(from, anchor)
  let index = moves.to(anchor)
  if (index >= 0) return sizeBefore(to, index) - was
  for (let ahead = anchor - 1; ahead >= 0; ahead--) {
    index = moves.to(ahead)
    if (index >= 0) return sizeBefore(to, index + 1) - was
  }
  return -was
}
