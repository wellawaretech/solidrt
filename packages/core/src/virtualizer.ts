// The headless virtualizer: which rows of a long list are mounted for the
// offset its scroller is painted at, and what keeps the rows in place while
// their sizes become known. The skin (VirtualList in @solidrt/components)
// renders the rows and reports two events; the sums are in
// virtualizer-table.ts.
//
// The window follows the painted offset, by one of two ways. An offset that the
// view takes at once (a finger, a jump) is the painted one as soon as it is
// written: the rows that come in are mounted in the same step, ahead of the
// frame's layout. Where the view glides to an offset (the wheel, a fling, a
// smooth scroll), onScroll says in the first of the frame's post-layout rounds
// (okf/design/frame-timing.md D11) where it is, and the flush of that round
// mounts the rows.
//
// The round behind the layout of new rows has their sizes, from onResize. The
// rows in view stay where they are for them: when a size moves the anchor, the
// row the user looks at, the offset is shifted by as much, and when the rows
// come out so small that they leave the window open, more are mounted, with a
// round of their own. Sizes that do neither change nothing in the frame.

import { createEffect, createMemo, createSignal, onCleanup, untrack } from "@solidjs/signals"
import type { Scroll, ScrollBehavior } from "./scroll"
import type { ScrollOffset } from "./types"
import { onLayout } from "./window"
import {
  anchorRow,
  anchorShift,
  estimateDrifted,
  fillWindow,
  learnEstimate,
  measuredMean,
  measureRow,
  rebuildSizeTable,
  rowPast,
  rowSize,
  rowWindow,
  sizeBefore,
  sizeKnown,
} from "./virtualizer-table"
import type { IndexRange, RowMoves, RowSize, SizeTable } from "./virtualizer-table"

export type { IndexRange }

/** Where a list was, to mount it there again: the size of every row that was
 * measured, by its key, and the offset, with the mean of these sizes for the
 * rows that were not. */
export type VirtualizerState = { offset: number; sizes: Map<unknown, number> }

/** The options are read when they are used: a getter over a signal makes one
 * reactive, `axis` and `initialState` aside. */
export type VirtualizerOptions = {
  /** The number of rows. Tracked: read in it whatever says that the data
   * changed. */
  count: () => number
  /** The identity of a row, the index by default: what its size and its nodes
   * stay with when the data changes. Read for every row each time that what
   * `count` reads changes, and not tracked itself. Give each row a key of its
   * own; rows that share one are told apart by their order. */
  key?: (index: number) => unknown
  /** Default "vertical". */
  axis?: "vertical" | "horizontal"
  /** Known sizes, px: the rows are not measured. A function is called for
   * every row each time that the data or the function changes, and what it
   * reads is not tracked. */
  size?: RowSize
  /** Unknown sizes: the size of a row before its first measurement, px. The
   * default, the mean of the measured rows, is better than a constant that is
   * far from the real sizes. */
  estimatedSize?: RowSize
  /** How far beyond the viewport rows are mounted, px. Default 250. */
  overscan?: () => number
  /** The key of a row that stays mounted wherever the list is scrolled, with
   * the row before it and the one after it; undefined for none. */
  pinned?: () => unknown
  /** The extent of what scrolls ahead of row 0 (a header) and behind the last
   * row (a footer), px. */
  leading?: () => number
  trailing?: () => number
  /** Where the list was (`state()` of the last one). */
  initialState?: VirtualizerState
}

/** A mounted row: its index, its key, and the space ahead of it that the rows
 * not mounted take, px. */
export type VirtualRow = { index: number; key: unknown; gap: number }

export type ScrollToIndexOptions = {
  /** Where the row lands in the viewport, as `block` of the web's
   * scrollIntoView. "nearest", the default, scrolls as little as shows the
   * row, and not at all for one in view. */
  align?: "start" | "center" | "end" | "nearest"
  behavior?: ScrollBehavior
}

export type Virtualizer = {
  /** The mounted rows in order. Reactive; a row that did not change is the
   * same object. */
  rows(): readonly VirtualRow[]
  /** The space behind the last mounted row that the rows not mounted take, px.
   * Reactive. */
  tail(): number
  /** The window of mounted rows; a pinned row outside it is not counted.
   * Reactive. */
  mounted(): IndexRange
  /** The rows that intersect the viewport. Reactive. */
  visible(): IndexRange
  /** The size of all rows together, measured or estimated, px. Reactive. */
  size(): number
  /** Where a row starts, in the units of the scroll offset, and its size;
   * `measured` is false while they rest on an estimate of the row. Reactive.
   * Throws a RangeError for an index without a row. */
  rowBox(index: number): { start: number; size: number; measured: boolean }
  /** Scrolls to a row, mounted or not. The row is kept as the target until the
   * scroll arrives, so it lands there whatever the rows on the way measure; a
   * gesture or another scroll takes over. An index past the end is the last
   * row. */
  scrollToIndex(index: number, options?: ScrollToIndexOptions): void
  /** A copy of the measured sizes and of the painted offset among them, for
   * `initialState`. */
  state(): VirtualizerState
  /** For the skin: the viewport's onScroll event. */
  scrolled(offset: ScrollOffset): void
  /** For the skin: the size of a mounted row along the axis, from its onResize
   * event. The sizes of a round count together, at its end. */
  resized(key: unknown, size: number): void
}

// How far beyond the viewport rows are mounted by default, px. Two or three
// rows of text: enough that focus finds a next row past the edge, and that a
// slow scroll mounts a row before it shows.
const DEFAULT_OVERSCAN = 250

// How much of the overscan has to be there once rows of this frame were
// measured. The first batch fills all of it by the estimate and comes out a
// little short or long; making up for that row by row takes a layout round
// each time, of which a frame has few (POST_LAYOUT_ROUNDS). After a second
// batch the viewport is enough, and the next frame does the rest.
const OVERSCAN_KEPT = 0.5

// How far the mean of the measured rows leaves the estimate before the list
// takes it, as a part of the estimate. Below it a new estimate would lay out
// the list again for a scroll bar that nobody sees move.
const ESTIMATE_DRIFT = 0.1

// How long the offset has to stand before the list counts as at rest, ms:
// longer than a finger pauses in the middle of a drag.
const REST_MS = 200

/** The data the table was made for. */
type Data = { count: number; keys: unknown[] | undefined }

/** The table with where its rows start: what an offset and an index refer to. */
type Basis = {
  data: Data
  size: RowSize | undefined
  estimatedSize: RowSize | undefined
  table: SizeTable
  lead: number
  /** What brings the offset from the last basis in use to this one. */
  shift: number
  /** The rows in view are gone, and the list ends before their place does. */
  pastEnd: boolean
  /** The basis this one replaces, until it is in use, and where its rows went. */
  from: Basis | undefined
  moves: RowMoves
  /** Where the rows of the last basis in use went, over all changes since. */
  movesInUse: RowMoves
}

const UNMOVED: RowMoves = { to: (index) => index, some: true }

/** A row in the tree: `seen` once a frame has painted it. */
type MountedRow = { index: number; size: number | undefined; seen: boolean }

type Target = {
  /** Infinity: the end of the content, a footer included. */
  index: number
  align: NonNullable<ScrollToIndexOptions["align"]>
  /** What "nearest" comes to, decided when the scroll starts. A number: the
   * row lands that far from the start of the viewport, px. */
  edge: "start" | "center" | "end" | number | undefined
  behavior: ScrollBehavior
  /** The offsets it asked for: another one in the scroller is not its own. */
  asked: number[]
  /** In the step that asked for it: the index is of the data that this step
   * writes, which the table may not have yet. */
  fresh: boolean
}

// The key that a row goes by whose own is taken by another mounted row.
class RepeatedKey {
  constructor(readonly key: unknown) {}
}

let ownKey = (key: unknown) => (key instanceof RepeatedKey ? key.key : key)

/** Where a row starts, as the runtime holds an offset. */
let startOf = ({ table, lead }: Basis, index: number) =>
  Math.fround(lead + sizeBefore(table, index))

let sameRange = (a: IndexRange, b: IndexRange) => a.start === b.start && a.end === b.end

/**
 * Mounts only the rows of a list that its scroller needs. `scroll` is the
 * handle of the scroller (createScroll) that the rows are the content of.
 * Render `rows()` in order, each behind its `gap`, and a spacer of `tail()`
 * behind them; report the viewport's onScroll to `scrolled` and each row's
 * onResize to `resized`. Call it in an owned scope.
 *
 * The rows on the screen stay where they are when a row ahead of them is
 * measured, resized, inserted or removed: the offset and the motion in flight
 * move with the content (`scroll.shiftBy`), in the same frame.
 */
export function createVirtualizer(scroll: Scroll, options: VirtualizerOptions): Virtualizer {
  let horizontal = options.axis === "horizontal"
  let along = (at: ScrollOffset) => (horizontal ? at.x : at.y)
  let offsetOf = (at: number) => (horizontal ? { x: at } : { y: at })
  let viewport = () => {
    let { width, height } = scroll.viewportSize()
    return horizontal ? width : height
  }
  let leading = () => options.leading?.() ?? 0
  let trailing = () => options.trailing?.() ?? 0
  let overscan = () => {
    let px = options.overscan?.() ?? DEFAULT_OVERSCAN
    if (!(px >= 0 && Number.isFinite(px))) {
      throw new RangeError(`overscan must be a finite number, zero or more, got ${px}`)
    }
    return px
  }

  let initial = options.initialState
  // The offset the list is painted at and the basis it refers to. The signal
  // is for the memos, the fields for code that wrote it in the same step.
  let at = initial?.offset ?? 0
  let inUse: Basis | undefined
  let placedIn: Basis | undefined
  let [place, setPlace] = createSignal<{ at: number; basis: Basis | undefined }>(
    { at, basis: undefined },
    { ownedWrite: true },
  )
  let moveTo = (offset: number) => {
    if (offset === at && placedIn === inUse) return
    at = offset
    placedIn = inUse
    setPlace({ at, basis: inUse })
  }
  // The table is changed in place by a measurement: `measured` says so. The
  // rows not mounted keep their sizes then, so the space that they take is
  // another one only when the estimate is: `learned` says that.
  let [measured, setMeasured] = createSignal(0, { ownedWrite: true })
  let tableChanged = () => setMeasured((n) => n + 1)
  let [learned, setLearned] = createSignal(0, { ownedWrite: true })
  let learn = (table: SizeTable) => {
    learnEstimate(table)
    setLearned((n) => n + 1)
  }

  // The rows in the tree, by the key they go by.
  let inTree = new Map<unknown, MountedRow>()
  let inWindow: IndexRange = { start: 0, end: 0 }
  // Whether a frame has painted the list: until then there is nothing to keep
  // in place.
  let painted = false
  // How many rounds of this frame measured rows.
  let batches = 0
  let target: Target | undefined

  // ---- What there is ----

  let data = createMemo<Data>(() => {
    let count = options.count()
    if (!(Number.isInteger(count) && count >= 0)) {
      throw new RangeError(`count must be a whole number, zero or more, got ${count}`)
    }
    let { key } = options
    let keys: unknown[] | undefined
    if (key) {
      untrack(() => {
        keys = new Array(count)
        for (let i = 0; i < count; i++) keys[i] = key(i)
      })
    }
    return { count, keys }
  })

  /** Gives the first rows the sizes they had when the state was taken. */
  let recall = (table: SizeTable, keys: unknown[] | undefined) => {
    if (!initial || initial.sizes.size === 0) return
    for (let i = 0; i < table.count; i++) {
      let known = initial.sizes.get(keys ? keys[i] : i)
      if (known !== undefined) measureRow(table, i, known)
    }
    learnEstimate(table)
  }

  // Made anew for changed data and never changed by a memo, so that a change
  // that is computed ahead and held back leaves the one in use alone.
  let basis = createMemo<Basis>((from) => {
    let now = data()
    let lead = leading()
    let { size, estimatedSize } = options
    let { count, keys } = now
    if (!from) {
      let { table } = untrack(() =>
        rebuildSizeTable(undefined, { count, keys, size, estimatedSize }),
      )
      recall(table, keys)
      let still = { shift: 0, pastEnd: false, from, moves: UNMOVED, movesInUse: UNMOVED }
      return { data: now, size, estimatedSize, table, lead, ...still }
    }
    let { table, moves } = from
    if (now !== from.data || size !== from.size || estimatedSize !== from.estimatedSize) {
      let next = untrack(() => rebuildSizeTable(from.table, { count, keys, size, estimatedSize }))
      table = next.table
      moves = next.moves
      if (from.table.count === 0) recall(table, keys)
    } else moves = UNMOVED
    let shift = 0
    let movesInUse = moves
    if (from !== inUse) {
      let { movesInUse: before } = from
      shift = from.shift
      movesInUse = {
        to: (index) => {
          let then = before.to(index)
          return then < 0 ? then : moves.to(then)
        },
        some: before.some && moves.some,
      }
    }
    let next = { data: now, size, estimatedSize, table, lead, shift, pastEnd: false }
    if (painted) keepInPlace(from, next, moves)
    return { ...next, from, moves, movesInUse }
  })

  /** Adds to the shift of a basis what keeps the rows in place. */
  let keepInPlace = (
    from: Basis,
    to: Pick<Basis, "table" | "lead" | "shift" | "pastEnd">,
    moves: RowMoves,
  ) => {
    let offset = at + to.shift
    // What is ahead of the rows moves them only while it is out of view: a
    // header that grows under the user's eyes is not pushed away.
    let ahead = offset > 0 && offset >= from.lead ? to.lead - from.lead : 0
    let replaced = to.table !== from.table
    if (!replaced && ahead === 0) return
    // The rows in the tree are those of the basis in use.
    let known = from === inUse ? inTree.values() : []
    let anchor = anchorRow(from.table, from.lead, offset, known, inWindow)
    let was = anchor < 0 ? 0 : from.lead + sizeBefore(from.table, anchor)
    let by = replaced ? ahead + anchorShift(from.table, to.table, moves, anchor) : ahead
    to.shift += Math.fround(was + by) - Math.fround(was)
    if (anchor < 0 || moves.to(anchor) >= 0) return
    // The rows in view are gone, and nothing on the screen says where to stay.
    let content = to.lead + sizeBefore(to.table, to.table.count) + untrack(trailing)
    let end = Math.max(0, content - untrack(viewport))
    to.pastEnd = at + to.shift > end
  }

  // ---- What of it is mounted ----

  type Window = {
    basis: Basis
    mounted: IndexRange
    visible: IndexRange
  }

  /** Whether the rows of `had` are enough for this frame, once some of them
   * were measured. */
  let covered = ({ table, lead }: Basis, had: IndexRange, offset: number) => {
    let covers = (px: number) => {
      let { mounted: least } = rowWindow(table, lead, offset, viewport(), px)
      return had.start <= least.start && had.end >= least.end
    }
    return covers(overscan() * OVERSCAN_KEPT) || (batches > 1 && covers(0))
  }

  let window = createMemo<Window>((old) => {
    measured()
    let now = basis()
    let { table, lead, shift } = now
    let from = place()
    let offset = from.basis === now ? from.at : from.at + shift
    let room = viewport()
    let ahead = overscan()
    let next = rowWindow(table, lead, offset, room, ahead)
    if (batches === 0 || old?.basis !== now) return { basis: now, ...next }
    // In a round that measured rows; the frame that follows does the rest.
    let had = old.mounted
    if (covered(now, had, offset)) next.mounted = had
    else {
      let from = offset - ahead
      let to = offset + room + ahead
      next.mounted = fillWindow(table, lead, had, next.mounted, from, to)
    }
    return { basis: now, ...next }
  })
  let mounted = createMemo(() => window().mounted, { equals: sameRange })
  let visible = createMemo(() => window().visible, { equals: sameRange })

  // Looked up once for a key and the data: the rows change in every frame.
  let pinnedIndex = createMemo(() => {
    let key = ownKey(options.pinned?.())
    let { count, keys } = data()
    if (key === undefined) return -1
    if (keys) return keys.indexOf(key)
    let index = key as number
    return Number.isInteger(index) && index >= 0 && index < count ? index : -1
  })
  let pinnedRow = (stay: Map<number, VirtualRow>) => {
    let key = options.pinned?.()
    if (key !== undefined) for (let [index, row] of stay) if (row.key === key) return index
    return pinnedIndex()
  }

  type Rows = { basis: Basis; window: IndexRange; rows: VirtualRow[]; tail: number }

  /** The rows that were mounted, by the index they have in `now`. */
  let stayed = (old: Rows | undefined, now: Basis): Map<number, VirtualRow> => {
    let rows = old?.rows ?? []
    if (old?.basis === now) return new Map(rows.map((row) => [row.index, row]))
    let { count, keys } = now.data
    let stay = new Map<number, VirtualRow>()
    for (let row of rows) {
      let index = row.index
      if (old!.basis === now.from) index = now.moves.to(index)
      else index = keys ? keys.indexOf(ownKey(row.key)) : index
      if (index >= 0 && index < count && !stay.has(index)) stay.set(index, row)
    }
    return stay
  }

  let rows = createMemo<Rows>((old) => {
    learned()
    let now = basis()
    let { table } = now
    let { count, keys } = now.data
    let window = mounted()
    let { start, end } = window
    let stay = stayed(old, now)
    let pin = pinnedRow(stay)

    let indexes: number[] = []
    let pinnedRows = (from: number, to: number) => {
      if (pin < 0) return
      for (let i = Math.max(from, pin - 1); i < Math.min(to, pin + 2); i++) indexes.push(i)
    }
    pinnedRows(0, start)
    for (let i = start; i < end; i++) indexes.push(i)
    pinnedRows(end, count)

    let next = indexes.map((index) => stay.get(index))
    let taken: Set<unknown> | undefined
    let newKey = (index: number) => {
      if (!keys) return index
      if (!taken) {
        taken = new Set()
        for (let row of next) if (row) taken.add(row.key)
      }
      let key = keys[index]
      if (taken.has(key)) key = new RepeatedKey(key)
      taken.add(key)
      return key
    }
    let last = 0
    let same = next.length === old?.rows.length
    let list = next.map((row, i) => {
      let index = indexes[i]!
      let gap = index === last ? 0 : sizeBefore(table, index) - sizeBefore(table, last)
      last = index + 1
      if (row?.index !== index || row.gap !== gap) {
        row = { index, key: row ? row.key : newKey(index), gap }
      }
      if (same && row !== old!.rows[i]) same = false
      return row
    })
    return {
      basis: now,
      window,
      rows: same ? old!.rows : list,
      tail: last === count ? 0 : sizeBefore(table, count) - sizeBefore(table, last),
    }
  })
  let rowList = createMemo(() => rows().rows)
  let tail = createMemo(() => rows().tail)
  let size = createMemo(() => {
    measured()
    let { table } = basis()
    return sizeBefore(table, table.count)
  })

  // ---- Taking it into use ----

  let listed: VirtualRow[] | undefined
  createEffect(rows, ({ basis: next, window, rows }) => {
    inWindow = window
    if (rows !== listed) {
      listed = rows
      let now = new Map<unknown, MountedRow>()
      for (let { key, index } of rows) {
        let row = inTree.get(key)
        if (row) row.index = index
        else row = { index, size: undefined, seen: false }
        now.set(key, row)
      }
      inTree = now
    }
    if (next === inUse) return
    let rowsBefore = inUse?.table.count ?? 0
    inUse = next
    // A change that was held back does not know what was measured meanwhile.
    let late = false
    for (let { index, size } of inTree.values()) {
      if (size !== undefined && measureRow(next.table, index, size)) late = true
    }
    if (late) tableChanged()
    if (next.shift !== 0) {
      scroll.shiftBy(offsetOf(next.shift))
      moveTo(along(untrack(scroll.position)))
    } else moveTo(at)
    if (target?.fresh) target.edge = undefined
    else if (target && target.index < Infinity) {
      let row = Math.min(target.index, rowsBefore - 1)
      target.index = row < 0 ? row : next.movesInUse.to(row)
      if (target.index < 0) target = undefined
    }
    // As the scroller clamps to a shorter range, and until the rows at the end
    // have their sizes.
    if (next.pastEnd && !target && next.table.count > 0) target = atEnd()
    next.from = undefined
    aim()
  })

  // The offset a list starts from can be set once a layout has put its rows
  // in the scroller, which knows its range from then on.
  let [laidOut, setLaidOut] = createSignal(false, { ownedWrite: true })
  let restored = !initial || initial.offset <= 0
  createEffect(
    () => laidOut() && viewport() > 0,
    (ready) => {
      if (!ready || restored) return
      restored = true
      let offset = Math.fround(Math.min(initial!.offset, along(untrack(scroll.range))))
      scroll.scrollTo({ ...offsetOf(offset), behavior: "instant" })
      moveTo(offset)
    },
  )

  // ---- The sizes ----

  let reported = new Map<MountedRow, number>()

  /** The target of an instant scroll that has reached it. */
  let targetInPlace = (): Target | undefined => {
    if (target?.behavior !== "instant" || target.asked.length === 0) return undefined
    return along(untrack(scroll.offset)) === goalOf(target) ? target : undefined
  }

  /** Runs a change of the sizes in the table, and has what is on the screen
   * stay there: the target in its place, the anchor without one. Answers
   * whether the offset had to move for it. */
  let stayWhile = (goal: Target | undefined, change: () => void): boolean => {
    let { table, lead } = inUse!
    let offset = along(untrack(scroll.position))
    let anchor = goal ? -1 : anchorRow(table, lead, offset, inTree.values(), inWindow)
    let place = () => (goal ? goalOf(goal) : anchor < 0 ? 0 : startOf(inUse!, anchor))
    let was = place()
    change()
    let shift = place() - was
    if (shift === 0) return false
    if (goal) goal.asked.push(place())
    scroll.shiftBy(offsetOf(shift))
    moveTo(along(untrack(scroll.position)))
    return true
  }

  /** Takes the sizes of a round. */
  let measure = (goal: Target | undefined) => {
    let { table } = inUse!
    let news = false
    let first = false
    let moved = stayWhile(goal, () => {
      for (let [row, size] of reported) {
        row.size = size
        if (measureRow(table, row.index, size)) news = true
      }
      reported.clear()
      // The first sizes that there are. From then on the estimate stands while
      // the list moves: a new one lays out the space of the rows that are not
      // mounted, and moves every row and a far target with it.
      first = news && table.learns && !table.learned
      if (first) learn(table)
    })
    if (!news) return
    batches++
    // Rows that moved nothing in view and are enough leave the layout as it
    // is; the window takes their sizes behind the frame (`afterFrame`).
    if (moved || first || !untrack(() => covered(inUse!, inWindow, at))) tableChanged()
  }

  let resting: ReturnType<typeof setTimeout> | undefined
  /** Takes the mean of the measured rows for the estimate, once the list is at
   * rest and the estimate is far from it. */
  let learnAtRest = () => {
    if (resting !== undefined || !inUse || !estimateDrifted(inUse.table, ESTIMATE_DRIFT)) return
    let since = at
    resting = setTimeout(() => {
      resting = undefined
      if (at !== since || target) return learnAtRest()
      let { table } = inUse!
      if (!estimateDrifted(table, ESTIMATE_DRIFT)) return
      stayWhile(undefined, () => learn(table))
      tableChanged()
    }, REST_MS)
  }
  onCleanup(() => clearTimeout(resting))

  // ---- The target of scrollToIndex ----

  let atEnd = (): Target => ({
    index: Infinity,
    align: "end",
    edge: "end",
    behavior: "instant",
    asked: [],
    fresh: false,
  })

  /** The offset that puts the target in its place, as the table has it now. */
  let goalOf = ({ index, edge }: Target): number => {
    let { table, lead } = inUse!
    let room = untrack(viewport)
    let end = lead + sizeBefore(table, table.count) + untrack(trailing) - room
    let to = end
    if (index < Infinity) {
      let row = Math.min(index, table.count - 1)
      let slack = room - rowSize(table, row)
      let before = edge === "start" ? 0 : edge === "end" ? slack : slack / 2
      if (typeof edge === "number") before = edge
      to = Math.min(lead + sizeBefore(table, row) - before, end)
    }
    return Math.fround(Math.max(0, to))
  }

  /** Has the scroller head for the target. */
  let aim = () => {
    let count = inUse?.table.count ?? 0
    let room = untrack(viewport)
    if (!target || count === 0 || room === 0) return
    if (target.edge === undefined && target.align !== "nearest") target.edge = target.align
    if (target.edge === undefined) {
      let row = Math.min(target.index, count - 1)
      let start = startOf(inUse!, row)
      let size = rowSize(inUse!.table, row)
      let from = along(untrack(scroll.offset))
      let ahead = start < from
      let behind = Math.fround(start + size) > Math.fround(from + room)
      // Both or neither: the row fills the viewport, or it is all in view.
      if (ahead === behind) return
      target.edge = ahead === size <= room ? "start" : "end"
    }
    let to = goalOf(target)
    if (!target.asked.includes(to)) target.asked.push(to)
    scroll.scrollTo({ ...offsetOf(to), behavior: target.behavior })
  }

  /** Whether the scroller is where the target sent it, its clamp included. */
  let ownOffset = (target: Target, offset: number, end: number) =>
    target.asked.some((to) => offset === to || (offset === end && to > end))

  /** The target of a glide to where the pinned row is in view: the focus went
   * there from a place far away, and the rows between are not measured. */
  let toPinned = (offset: number): Target | undefined => {
    let index = untrack(pinnedIndex)
    let { table } = inUse!
    if (index < 0 || index >= table.count) return undefined
    if (index >= inWindow.start && index < inWindow.end) return undefined
    let edge = startOf(inUse!, index) - offset
    if (edge >= untrack(viewport) || edge + rowSize(table, index) <= 0) return undefined
    let behavior = untrack(scroll.behavior)
    return { index, align: "nearest", edge, behavior, asked: [offset], fresh: false }
  }

  let lastOffset = 0
  createEffect(
    () => along(scroll.offset()),
    (offset) => {
      if (offset === lastOffset) return
      let forward = offset > lastOffset
      lastOffset = offset
      let end = along(untrack(scroll.range))
      // Another scroll than the target's own, a finger's or the app's, takes
      // over.
      if (target && target.asked.length > 0 && !ownOffset(target, offset, end)) target = undefined
      // The view has the write already. One that it glides to is painted
      // somewhere else in this frame, and the scroll event says where.
      if (!inUse) return
      if (along(untrack(scroll.position)) !== offset) {
        target ??= toPinned(offset)
        return
      }
      // The rows are there by the first layout of the frame then, with a round
      // more for their sizes than the scroll event leaves them.
      moveTo(offset)
      // The end is another offset once the rows there are measured. A clamp to
      // a shorter range comes from behind it, and a finger stays on its row.
      if (!target && forward && offset === end && untrack(scroll.behavior) === "instant") {
        target = atEnd()
        target.asked.push(offset)
      }
    },
  )

  /** Whether the scroll to the target is over. */
  let arrived = (target: Target) => {
    if (untrack(viewport) === 0) return false
    if (target.asked.length === 0) return true
    let offset = along(untrack(scroll.offset))
    if (along(untrack(scroll.position)) !== offset) return false
    if (!ownOffset(target, offset, along(untrack(scroll.range)))) return false
    if (inUse!.table.fixed) return true
    for (let { size } of inTree.values()) if (size === undefined) return false
    return true
  }

  // ---- The rounds and the end of a frame ----

  let disposed = false
  let waiting = false
  // The microtasks of a frame run behind its paint, and ahead of any other
  // code of the app that an event starts.
  let afterFrame = () => {
    waiting = false
    if (disposed) return
    painted = true
    for (let row of inTree.values()) row.seen = true
    if (batches > 0) {
      batches = 0
      tableChanged()
      learnAtRest()
    }
    if (target && arrived(target)) target = undefined
    else if (target) target.asked.splice(0, target.asked.length - 1)
  }
  let expectPaint = () => {
    if (waiting) return
    waiting = true
    queueMicrotask(afterFrame)
  }
  onLayout(() => {
    if (!inUse) return
    let inPlace = targetInPlace()
    let sizes = reported.size > 0
    if (sizes) measure(inPlace)
    // A scroll is held to the range of this layout, which does not have the
    // spacers that come of the sizes. A shift is not.
    if (!sizes || !inPlace) aim()
    if (!restored && inUse.table.count > 0) setLaidOut(true)
    expectPaint()
  })
  onCleanup(() => void (disposed = true))

  return {
    rows: rowList,
    tail,
    mounted,
    visible,
    size,
    rowBox: (index) => {
      measured()
      let now = basis()
      let { table } = now
      if (!(Number.isInteger(index) && index >= 0 && index < table.count)) {
        throw new RangeError(`rowBox: no row ${index} in ${table.count} rows`)
      }
      return {
        start: startOf(now, index),
        size: rowSize(table, index),
        measured: sizeKnown(table, index),
      }
    },
    scrollToIndex: (index, { align = "nearest", behavior = "auto" } = {}) => {
      if (!(Number.isInteger(index) && index >= 0)) {
        throw new RangeError(
          `scrollToIndex: the index must be a whole number, zero or more, got ${index}`,
        )
      }
      let asked: Target = { index, align, edge: undefined, behavior, asked: [], fresh: true }
      target = asked
      aim()
      // Behind the flush of this step.
      queueMicrotask(() => {
        asked.fresh = false
        // Nothing to do: there may be no frame that would say so.
        if (target === asked && arrived(asked)) target = undefined
      })
    },
    state: () => {
      let sizes = new Map<unknown, number>()
      let { table } = inUse ?? untrack(basis)
      for (let i = 0; i < table.count && !table.fixed; i++) {
        if (sizeKnown(table, i)) sizes.set(table.keys ? table.keys[i] : i, rowSize(table, i))
      }
      // The next list has the mean of these sizes for its estimate, where this
      // one may still have an earlier one: the offset is that of the same row.
      let offset = at
      if (table.learns && sizes.size > 0) {
        let row = rowPast(table, inUse?.lead ?? 0, at)
        offset += sizeBefore(table, row, measuredMean(table)) - sizeBefore(table, row)
      }
      return { offset, sizes }
    },
    scrolled: (offset) => moveTo(along(offset)),
    resized: (key, size) => {
      if (!(size >= 0 && Number.isFinite(size))) {
        throw new RangeError(`resized: the size must be a finite number, zero or more, got ${size}`)
      }
      let row = inTree.get(key)
      if (!row || !inUse) return
      // For the day that the app takes its sizes away: the rows that keep the
      // size they have do not report it again.
      if (inUse.table.fixed) row.size = size
      else reported.set(row, size)
    },
  }
}
