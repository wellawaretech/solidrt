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

import {
  createEffect,
  createMemo,
  createSignal,
  flush,
  getObserver,
  latest,
  onCleanup,
  untrack,
} from "@solidjs/signals"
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
  neededRows,
  rebuildSizeTable,
  rowPast,
  rowSize,
  sizeBefore,
  sizeKnown,
  visibleRows,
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

/** A mounted row, the same object for as long as it is mounted: its key, its
 * index, and the space ahead of it that the rows not mounted take, px. The
 * index and the gap are reactive. */
export type VirtualRow = { readonly key: unknown; readonly index: number; readonly gap: number }

export type ScrollToIndexOptions = {
  /** Where the row lands in the viewport, as `block` of the web's
   * scrollIntoView. "nearest", the default, scrolls as little as shows the
   * row, and not at all for one in view. */
  align?: "start" | "center" | "end" | "nearest"
  behavior?: ScrollBehavior
}

export type Virtualizer = {
  /** The mounted rows in order, for a `<For>`. Reactive: another array when a
   * row comes in or goes, or when their order changes. */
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
// batch the viewport is enough, and the next frame does the rest. A list that
// moves brings in one row in a frame while this much is there.
const OVERSCAN_KEPT = 0.5

// The post-layout rounds of a frame (lattice, POST_LAYOUT_ROUNDS). What the
// last one changes is laid out and painted, and measured in the next frame.
const LAST_ROUND = 4

// How far the mean of the measured rows leaves the estimate before the list
// takes it, as a part of the estimate. Below it a new estimate would lay out
// the list again for a scroll bar that nobody sees move.
const ESTIMATE_DRIFT = 0.1

// How long the offset has to stand before the list counts as at rest, ms:
// longer than a finger pauses in the middle of a drag.
const REST_MS = 200

const ALIGNS = ["start", "center", "end", "nearest"]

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
  /** The frame of the first change that is not in use. */
  since: number
}

const UNMOVED: RowMoves = { to: (index) => index, some: true }

/** What is known of a row in the tree: its index in the basis in use, and
 * `seen` once a frame has painted it in the window: one that is only pinned
 * says nothing about what the user looks at. */
type MountedRow = { index: number; size: number | undefined; seen: boolean }

// Written by the memo that says which rows are mounted.
const FROM_MEMO = { ownedWrite: true }

class Row implements VirtualRow {
  readonly tree: MountedRow
  private readonly indexSignal
  private readonly gapSignal

  constructor(
    index: number,
    readonly key: unknown,
    gap: number,
  ) {
    this.tree = { index, size: undefined, seen: false }
    this.indexSignal = createSignal(index, FROM_MEMO)
    this.gapSignal = createSignal(gap, FROM_MEMO)
  }

  get index() {
    return this.indexSignal[0]()
  }

  get gap() {
    return this.gapSignal[0]()
  }

  move(index: number, gap: number) {
    this.indexSignal[1](index)
    this.gapSignal[1](gap)
  }
}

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
  /** Asked for and not aimed at yet: the index is of the data that this step
   * writes, which the basis in use may not have. */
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
    moving ||= offset !== at
    at = offset
    placedIn = inUse
    setPlace({ at, basis: inUse })
  }
  // The table is changed in place by a measurement: `measured` says so. The
  // rows not mounted keep their sizes then, so the space that they take is
  // another one only when the estimate is: `learned` says that.
  let [measured, setMeasured] = createSignal(0, { ownedWrite: true })
  let tableChanged = () => setMeasured((n) => n + 1)
  // Asks for a window for the sizes of now: all of it, or what a frame in
  // which the list moves takes.
  let [asked, ask] = createSignal<{ whole: boolean }>({ whole: true }, { ownedWrite: true })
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
  let frames = 0
  // How many rounds of this frame measured rows.
  let batches = 0
  let round = 0
  // The rows it measured, by the index in the basis in use.
  let measuredNow = new Set<number>()
  // Whether the offset moved in it.
  let moving = false
  // Whether the flush that runs carries an offset that the list wrote itself.
  let correcting = false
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
      let still = {
        shift: 0,
        pastEnd: false,
        from,
        moves: UNMOVED,
        movesInUse: UNMOVED,
        since: frames,
      }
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
    let since = frames
    if (from !== inUse) {
      since = from.since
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
    return { ...next, from, moves, movesInUse, since }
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

  /** Whether the rows of `had` are enough for this frame, once some of them
   * were measured. */
  let covered = ({ table, lead }: Basis, had: IndexRange, offset: number) => {
    let covers = (px: number) => {
      let least = neededRows(table, lead, offset, viewport(), px)
      return had.start <= least.start && had.end >= least.end
    }
    return covers(overscan() * OVERSCAN_KEPT) || (batches > 1 && covers(0))
  }

  /** The painted offset in the content of a basis. */
  let offsetIn = (now: Basis) => {
    let { at, basis } = place()
    return basis === now ? at : at + now.shift
  }
  /** The mounted rows; `short` when more are to come in, one in a frame. */
  type Window = IndexRange & { short?: boolean }

  /** The rows to mount for the offset; `old` says which ones are, and `whole`
   * whether all that are missing come in at once. */
  let nextWindow = (now: Basis, old: Rows | undefined, whole: boolean): Window => {
    let { table, lead } = now
    let offset = offsetIn(now)
    let room = viewport()
    let ahead = overscan()
    let needs = neededRows(table, lead, offset, room, ahead)
    if (old?.basis !== now) return needs
    let had = old.window
    if (batches > 0) {
      // In a round that measured rows; the frame that follows does the rest.
      if (covered(now, had, offset)) return had
      let fresh = (index: number) => measuredNow.has(index)
      let next = fillWindow(table, lead, had, fresh, needs, offset - ahead, offset + room + ahead)
      // A row of another size than its estimate would push the others away, and
      // no round is left to bring them back.
      if (round === LAST_ROUND) next.start = Math.max(next.start, had.start)
      return next
    }
    let apart = needs.start >= had.end || needs.end <= had.start
    let few = needs.start >= had.start - 1 && needs.end <= had.end + 1
    if (whole || apart || few) return needs
    let least = neededRows(table, lead, offset, room, ahead * OVERSCAN_KEPT)
    return {
      start: Math.max(needs.start, Math.min(least.start, had.start - 1)),
      end: Math.min(needs.end, Math.max(least.end, had.end + 1)),
      short: true,
    }
  }

  // Looked up once for a key and the data: the rows change in every frame.
  let pinnedIndex = createMemo(() => {
    let key = ownKey(options.pinned?.())
    let { count, keys } = data()
    if (key === undefined) return -1
    if (keys) return keys.indexOf(key)
    let index = key as number
    return Number.isInteger(index) && index >= 0 && index < count ? index : -1
  })
  type Rows = {
    basis: Basis
    window: Window
    /** The key of a row that is mounted wherever the window is. */
    pinned: unknown
    /** Which estimate the space of the other rows rests on. */
    learned: number
    rows: Row[]
    /** Of the rows, one for one; those of the window when it is left out. */
    indexes: number[] | undefined
    tail: number
    asked: { whole: boolean }
  }

  /** Gives a row that comes in beside `rows` its key. */
  let keyBeside = (rows: (Row | undefined)[], { data: { keys } }: Basis) => {
    let taken: Set<unknown> | undefined
    return (index: number): unknown => {
      if (!keys) return index
      taken ??= new Set(rows.map((row) => row?.key))
      let key = keys[index]
      if (taken.has(key)) key = new RepeatedKey(key)
      taken.add(key)
      return key
    }
  }

  /** The rows of a window that overlaps the last one, the usual step of a
   * scroll: some come in at one end, and some go at the other. */
  let slide = (old: Rows, now: Basis, { start, end }: IndexRange): Row[] => {
    let was = old.window
    let from = Math.max(start, was.start)
    let to = Math.min(end, was.end)
    let kept = old.rows.slice(from - was.start, to - was.start)
    let newKey = keyBeside(kept, now)
    // Only the first row of all has a gap ahead of it.
    let gap = sizeBefore(now.table, start)
    kept[0]!.move(from, from === start ? gap : 0)
    for (let i = to; i < end; i++) kept.push(new Row(i, newKey(i), 0))
    if (from === start) return kept
    let ahead: Row[] = []
    for (let i = start; i < from; i++) ahead.push(new Row(i, newKey(i), i === start ? gap : 0))
    return ahead.concat(kept)
  }

  /** The rows that were mounted, by the index they have in `now`. */
  let stayed = ({ basis: was, window, rows, indexes }: Rows, now: Basis): Map<number, Row> => {
    let { count, keys } = now.data
    let stay = new Map<number, Row>()
    for (let i = 0; i < rows.length; i++) {
      let index = indexes ? indexes[i]! : window.start + i
      if (was === now.from) index = now.moves.to(index)
      else if (was !== now && keys) index = keys.indexOf(ownKey(rows[i]!.key))
      if (index >= 0 && index < count && !stay.has(index)) stay.set(index, rows[i]!)
    }
    return stay
  }

  /** The rows of any window, for changed data and with a pinned row. */
  let gather = (
    old: Rows | undefined,
    now: Basis,
    window: IndexRange,
    pinned: unknown,
  ): { rows: Row[]; indexes: number[] } => {
    let { table } = now
    let { count } = now.data
    let { start, end } = window
    let stay = old ? stayed(old, now) : new Map<number, Row>()
    let pin = pinned === undefined ? -1 : pinnedIndex()
    if (pinned !== undefined) for (let [index, { key }] of stay) if (key === pinned) pin = index

    let indexes: number[] = []
    let pinnedRows = (from: number, to: number) => {
      if (pin < 0) return
      for (let i = Math.max(from, pin - 1); i < Math.min(to, pin + 2); i++) indexes.push(i)
    }
    pinnedRows(0, start)
    for (let i = start; i < end; i++) indexes.push(i)
    pinnedRows(end, count)

    let next = indexes.map((index) => stay.get(index))
    let newKey = keyBeside(next, now)
    let last = 0
    let rows = next.map((row, i) => {
      let index = indexes[i]!
      let gap = index === last ? 0 : sizeBefore(table, index) - sizeBefore(table, last)
      last = index + 1
      if (!row) return new Row(index, newKey(index), gap)
      row.move(index, gap)
      return row
    })
    return { rows, indexes }
  }

  // One memo for the window and its rows, and nothing behind it runs for an
  // offset that brings no row in: this is what a scroll costs in every frame.
  let rows = createMemo<Rows>((old) => {
    let wish = asked()
    let estimate = learned()
    let now = basis()
    let { table } = now
    // A scroll takes a part; another viewport or overscan takes all.
    let window = nextWindow(now, old, wish === old?.asked ? !moving : wish.whole)
    let pinned = options.pinned?.()
    let same = old?.basis === now && old.pinned === pinned
    if (same && old!.learned === estimate && sameRange(old!.window, window)) {
      return wish === old!.asked ? old! : { ...old!, asked: wish }
    }
    let { start, end } = window
    let slides = same && pinned === undefined && start < old!.window.end && end > old!.window.start
    let { rows, indexes } = slides
      ? { rows: slide(old!, now, window), indexes: undefined }
      : gather(old, now, window, pinned)
    let was = old?.rows
    if (was?.length === rows.length && rows.every((row, i) => row === was[i])) rows = was
    let last = indexes ? (indexes.at(-1) ?? -1) + 1 : end
    let tail = last === table.count ? 0 : sizeBefore(table, table.count) - sizeBefore(table, last)
    return { basis: now, window, pinned, learned: estimate, rows, indexes, tail, asked: wish }
  })
  let rowList = createMemo(() => rows().rows)
  // What only an app reads: a memo once something tracks it. A read outside of
  // that computes, as a memo without a value has none to give while a change of
  // the data waits.
  let whenRead = <T>(compute: () => T, equals?: (a: T, b: T) => boolean) => {
    let memo = createMemo(compute, equals ? { equals, lazy: true } : { lazy: true })
    return () => (getObserver() ? memo() : untrack(compute))
  }
  let mounted = whenRead<IndexRange>(() => {
    let { start, end } = rows().window
    return { start, end }
  }, sameRange)
  let visible = whenRead<IndexRange>(() => {
    measured()
    let { basis: now, window } = rows()
    let { start, end } = visibleRows(now.table, now.lead, offsetIn(now), viewport())
    return { start, end: Math.max(start, Math.min(end, window.end)) }
  }, sameRange)
  let size = whenRead(() => {
    measured()
    let { table } = basis()
    return sizeBefore(table, table.count)
  })

  // ---- Taking it into use ----

  /** Counts the shift of a basis anew, by where the rows are now. */
  let reshift = (next: Basis) => {
    next.shift = 0
    next.pastEnd = false
    keepInPlace(inUse!, next, next.movesInUse)
  }

  /** Brings a basis up to date that takes the place of the one in use. The rows
   * can have been measured since it was made: a change of the data waits while
   * a new row does, and sizes that the app gives are not measured ones. Answers
   * whether that changes which rows are to be mounted. */
  let bringUp = (next: Basis, rows: Row[], indexOf: (at: number) => number): boolean => {
    let { table } = next
    let late = false
    for (let i = 0; i < rows.length; i++) {
      let { size } = rows[i]!.tree
      if (size !== undefined && measureRow(table, indexOf(i), size)) late = true
    }
    if (late && table.learns && !table.learned) learn(table)
    // Else the shift is right: it goes by the offset ahead of a scroll that
    // the step of the change made too.
    let waited = next.since !== frames
    if (!inUse || !painted || !(late || waited)) return late
    reshift(next)
    return true
  }

  let listed: Row[] | undefined
  createEffect(rows, ({ basis: next, window, rows, indexes }) => {
    if (window.short) atRest()
    let indexOf = (i: number) => (indexes ? indexes[i]! : window.start + i)
    // Ahead of the new indexes: it goes by where the rows are on the screen.
    let stale = next !== inUse && bringUp(next, rows, indexOf)
    inWindow = window
    if (rows !== listed || next !== inUse) {
      listed = rows
      inTree = new Map()
      for (let i = 0; i < rows.length; i++) {
        let { key, tree } = rows[i]!
        tree.index = indexOf(i)
        inTree.set(key, tree)
      }
    }
    if (next === inUse) return
    measuredNow.clear()
    let rowsBefore = inUse?.table.count ?? 0
    let heading = along(untrack(scroll.offset))
    inUse = next
    if (next.shift !== 0) {
      scroll.shiftBy(offsetOf(next.shift))
      moveTo(along(untrack(scroll.position)))
    } else moveTo(at)
    if (stale) {
      tableChanged()
      ask({ whole: true })
    }
    if (target && !target.fresh && target.index < Infinity) {
      let row = Math.min(target.index, rowsBefore - 1)
      target.index = row < 0 ? row : next.movesInUse.to(row)
      if (target.index < 0) target = undefined
    }
    // As the scroller clamps to a shorter range, and until the rows at the end
    // have their sizes.
    if (next.pastEnd && !target && next.table.count > 0) target = atEnd()
    next.from = undefined
    // The shift is in the scroller, and not in what it tells before the flush.
    aim(heading + next.shift)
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
      scroll.scrollTo({ ...offsetOf(initial!.offset), behavior: "instant" })
    },
  )

  // ---- The sizes ----

  let reported = new Map<MountedRow, number>()

  /** The basis of a change of the data that waits for a new row. */
  let waiting = () => {
    let next = untrack(() => latest(basis))
    return next === inUse ? undefined : next
  }

  /** Writes the offset in a layout round. While a change of the data waits,
   * what is written together with something that the rows depend on waits too,
   * and the list would not scroll: it is a flush of its own then, and the
   * window is told behind it. */
  let writeOffset = (write: () => void) => {
    if (!waiting()) return write()
    // What this round wrote is of the sizes as they were.
    flush()
    write()
    correcting = true
    try {
      flush()
    } finally {
      correcting = false
    }
  }

  /** The target of an instant scroll that has reached it. */
  let targetInPlace = (): Target | undefined => {
    if (target?.behavior !== "instant" || target.asked.length === 0) return undefined
    return along(untrack(scroll.offset)) === goalOf(target) ? target : undefined
  }

  /** Runs a change of the sizes in the table, and has what is on the screen
   * stay there: the target in its place, the anchor without one. A target that
   * is still to be reached is aimed at again. Answers whether the offset had to
   * move for what stays. */
  let stayWhile = (change: () => void): boolean => {
    let to: number | undefined
    writeOffset(() => {
      let { table, lead } = inUse!
      let goal = targetInPlace()
      let offset = along(untrack(scroll.position))
      let anchor = goal ? -1 : anchorRow(table, lead, offset, inTree.values(), inWindow)
      let place = () => (goal ? goalOf(goal) : anchor < 0 ? 0 : startOf(inUse!, anchor))
      let was = place()
      change()
      let shift = place() - was
      if (shift !== 0) {
        if (goal) goal.asked.push(place())
        scroll.shiftBy(offsetOf(shift))
        to = along(untrack(scroll.position))
      }
      // A scroll is held to the range of this layout, which does not have the
      // spacers that come of the sizes. A shift is not.
      if (!goal) aim()
    })
    if (to === undefined) return false
    moveTo(to)
    return true
  }

  /** Takes the sizes of a round. */
  let measure = () => {
    let { table } = inUse!
    let news = false
    let first = false
    let next = waiting()
    let moved = stayWhile(() => {
      for (let [row, size] of reported) {
        row.size = size
        measuredNow.add(row.index)
        if (measureRow(table, row.index, size)) news = true
        let then = next ? next.movesInUse.to(row.index) : -1
        if (then >= 0) measureRow(next!.table, then, size)
      }
      reported.clear()
      // The first sizes that there are. From then on the estimate stands while
      // the list moves: a new one lays out the space of the rows that are not
      // mounted, and moves every row and a far target with it.
      first = news && table.learns && !table.learned
      if (first) learn(table)
    })
    if (!news) return
    if (next) reshift(next)
    batches++
    // Rows that moved nothing in view and are enough leave the layout as it
    // is; the window takes their sizes behind the frame (`afterFrame`).
    if (moved || first || !untrack(() => covered(inUse!, inWindow, at))) {
      tableChanged()
      ask({ whole: true })
    }
  }

  let resting: ReturnType<typeof setTimeout> | undefined
  /** Once the list is at rest: fills the window for the sizes of its rows, and
   * takes their mean for the estimate where that is far from it. */
  let atRest = () => {
    if (resting !== undefined) return
    let since = at
    resting = setTimeout(() => {
      resting = undefined
      if (at !== since) return atRest()
      let { table } = inUse!
      if (estimateDrifted(table, ESTIMATE_DRIFT)) {
        stayWhile(() => learn(table))
        tableChanged()
      }
      ask({ whole: true })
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

  /** Has the scroller head for the target. `from` is where it heads now. */
  let aim = (from = along(untrack(scroll.offset))) => {
    let count = inUse?.table.count ?? 0
    let room = untrack(viewport)
    if (target) target.fresh = false
    if (!target || count === 0 || room === 0) return
    if (target.edge === undefined && target.align !== "nearest") target.edge = target.align
    if (target.edge === undefined) {
      let row = Math.min(target.index, count - 1)
      let start = startOf(inUse!, row)
      let size = rowSize(inUse!.table, row)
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

  // Behind the change of the data that the same step can make.
  let [wanted, want] = createSignal<Target | undefined>(undefined, { ownedWrite: true })
  createEffect(wanted, (asked) => {
    if (!asked || target !== asked) return
    // The new basis aims when it is taken into use, in this flush too.
    if (asked.fresh && untrack(basis) === inUse) aim()
    // Nothing to do: there may be no frame that would say so.
    if (!asked.fresh && arrived(asked)) target = undefined
  })

  /** Whether the scroller is where the target sent it, its clamp included. */
  let ownOffset = ({ asked }: Target, offset: number) => {
    if (asked.includes(offset)) return true
    return offset === along(untrack(scroll.range)) && asked.some((to) => to > offset)
  }

  /** The target of a glide that starts as a row is pinned, to where that row
   * is in view: the focus went there from a place far away, and the rows
   * between are not measured. */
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

  // Another object each time that the app says which row is pinned, the one it
  // was too.
  let pin = createMemo(() => ({ key: options.pinned?.() }))
  let lastPin = untrack(pin)
  let lastOffset = 0
  createEffect(
    () => ({ offset: along(scroll.offset()), pin: pin() }),
    ({ offset, pin }) => {
      let pinnedNow = pin !== lastPin
      lastPin = pin
      if (offset === lastOffset) return
      let forward = offset > lastOffset
      lastOffset = offset
      // Another scroll than the target's own, a finger's or the app's, takes
      // over.
      if (correcting) target?.asked.push(offset)
      if (target && target.asked.length > 0 && !ownOffset(target, offset)) target = undefined
      if (!inUse) return
      // The view has the write already. One that it glides to is painted
      // somewhere else in this frame, and the scroll event says where.
      if (along(untrack(scroll.position)) !== offset) {
        if (pinnedNow) target ??= toPinned(offset)
        return
      }
      // The rows are there by the first layout of the frame then, with a round
      // more for their sizes than the scroll event leaves them.
      moveTo(offset)
      // The end is another offset once the rows there are measured. A clamp to
      // a shorter range comes from behind it, and a finger stays on its row.
      if (
        !target &&
        forward &&
        untrack(scroll.behavior) === "instant" &&
        offset === along(untrack(scroll.range))
      ) {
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
    if (!ownOffset(target, offset)) return false
    if (inUse!.table.fixed) return true
    for (let { size } of inTree.values()) if (size === undefined) return false
    return true
  }

  // ---- The rounds and the end of a frame ----

  let disposed = false
  let expected = false
  // The microtasks of a frame run behind its paint, and ahead of any other
  // code of the app that an event starts.
  let afterFrame = () => {
    expected = false
    if (disposed) return
    painted = true
    frames++
    round = 0
    measuredNow.clear()
    let { start, end } = inWindow
    for (let row of inTree.values()) row.seen = row.index >= start && row.index < end
    if (batches > 0) {
      batches = 0
      tableChanged()
      // The next step of a scroll fills the window anyway.
      if (!moving || !untrack(() => covered(inUse!, inWindow, at))) ask({ whole: !moving })
      atRest()
    }
    moving = false
    if (target && arrived(target)) target = undefined
  }
  let expectPaint = () => {
    if (expected) return
    expected = true
    queueMicrotask(afterFrame)
  }
  onLayout(() => {
    if (!inUse) return
    round++
    if (reported.size > 0) measure()
    else if (target) writeOffset(aim)
    if (!restored && inUse.table.count > 0) setLaidOut(true)
    expectPaint()
  })
  onCleanup(() => void (disposed = true))

  return {
    rows: rowList,
    tail: () => rows().tail,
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
      if (!ALIGNS.includes(align)) {
        let names = ALIGNS.map((name) => `"${name}"`).join(", ")
        throw new TypeError(`scrollToIndex: align must be one of ${names}, got ${String(align)}`)
      }
      let asked: Target = { index, align, edge: undefined, behavior, asked: [], fresh: true }
      target = asked
      want(asked)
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
