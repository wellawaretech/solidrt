// The headless virtualizer: which rows of a long list are mounted for the
// offset its scroller is painted at, and what keeps the rows in place while
// their sizes become known. The skin (VirtualList in @solidrt/components)
// renders the rows and reports two events; the sums are in
// virtualizer-table.ts.
//
// The rows are not computed in the graph of the app's data. A change of the
// data is taken in by an effect, when it has landed, and the list takes a step:
// ahead of a frame's layout, in each of its post-layout rounds
// (okf/design/frame-timing.md D11), and once it is at rest. A step reads what
// there is as plain values, and gives the rows to the graph in a flush of their
// own. So data that is loading does not keep the list from mounting the rows of
// the data it has, and a new row that waits holds back the rows and nothing
// else.
//
// The step ahead of the layout has the offset of a view that takes it at once
// (a finger, a jump). Where the view glides to an offset (the wheel, a fling, a
// smooth scroll), onScroll says in the first round where it is. The round
// behind the layout of new rows has their sizes, from onResize. The rows in
// view stay where they are for them: when a size moves the anchor, the row the
// user looks at, the offset is shifted by as much, and when the rows come out so
// small that they leave the window open, more are mounted, with a round of
// their own. Sizes that do neither change nothing in the frame.

import {
  createEffect,
  createMemo,
  createSignal,
  flush,
  getObserver,
  onCleanup,
  untrack,
} from "@solidjs/signals"
import type { Scroll, ScrollBehavior } from "./scroll"
import type { ScrollOffset } from "./types"
import { warnOnce } from "./warn"
import { isLastLayoutRound, onBeforeRender, onLayout, requestFrame } from "./window"
import {
  anchorRow,
  anchorShift,
  createSizeTable,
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
  sizesOf,
  visibleRows,
} from "./virtualizer-table"
import type {
  IndexRange,
  RowMoves,
  RowSize,
  SizeTable,
  SizeTableOptions,
} from "./virtualizer-table"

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
   * `count` reads or a size option changes, and not tracked itself. Give each
   * row a key of its own; rows that share one are told apart by their order. */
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

// A list that moves brings in one row in a frame while this much of the
// overscan is there.
const OVERSCAN_KEPT = 0.5

// How far the mean of the measured rows leaves the estimate before the list
// takes it, as a part of the estimate. Below it a new estimate would lay out
// the list again for a scroll bar that nobody sees move.
const ESTIMATE_DRIFT = 0.1

// How long the offset has to stand before the list counts as at rest, ms:
// longer than a finger pauses in the middle of a drag.
const REST_MS = 200

const ALIGNS = ["start", "center", "end", "nearest"]

/** What the app says of the list, with where row 0 starts and the overscan. */
type Input = { data: SizeTableOptions; lead: number; ahead: number }

/** The mounted rows with what they were made for. */
type View = Input & {
  /** Changed in place by a measurement; other data has another one. */
  table: SizeTable
  /** Where the rows are in it that were on the screen as it was made. */
  moves: RowMoves
  window: Window
  /** The key of a row that is mounted wherever the window is. */
  pinned: unknown
  /** What the space of the rows that are not mounted rests on, and how many
   * measurements there were. */
  estimate: number
  sized: number
  rows: Row[]
  tail: number
}

/** The rows from `start` to `end`; `short` when more are to come in, one in a
 * frame. */
type Window = IndexRange & { short?: boolean }

const UNMOVED: RowMoves = { to: (index) => index, some: true }

class Row implements VirtualRow {
  /** Its index in the table on the screen, -1 while it is not there. */
  on = -1
  size: number | undefined
  /** The last frame had it in view. */
  seen = false
  private readonly indexSignal
  private readonly gapSignal

  /** `at` and `space` are the index and the gap ahead of the signals, which
   * wait with the rows. */
  constructor(
    public at: number,
    readonly key: unknown,
    private space: number,
  ) {
    this.indexSignal = createSignal(at)
    this.gapSignal = createSignal(space)
  }

  get index() {
    return this.indexSignal[0]()
  }

  get gap() {
    return this.gapSignal[0]()
  }

  move(index: number, gap: number) {
    if (index !== this.at) this.indexSignal[1]((this.at = index))
    if (gap !== this.space) this.gapSignal[1]((this.space = gap))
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
   * writes, which may not be on the screen. */
  fresh: boolean
}

// The key that a row goes by whose own is taken by another mounted row.
class RepeatedKey {
  constructor(readonly key: unknown) {}
}

let ownKey = (key: unknown) => (key instanceof RepeatedKey ? key.key : key)

let sameRange = (a: IndexRange, b: IndexRange) => a.start === b.start && a.end === b.end

/** Something that changed for whoever reads it reactively: written only while
 * somebody does. */
function createNews() {
  let read = false
  let [news, setNews] = createSignal(0, { unobserved: () => void (read = false) })
  return {
    track: () => {
      if (!getObserver()) return
      read = true
      news()
    },
    tell: () => {
      if (read) setNews((n) => n + 1)
    },
  }
}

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
  let heading = () => along(untrack(scroll.offset))
  let position = () => along(untrack(scroll.position))
  let viewport = () => {
    let { width, height } = untrack(scroll.viewportSize)
    return horizontal ? width : height
  }
  let trailing = () => untrack(() => options.trailing?.() ?? 0)

  // ---- What the app says ----

  let data = createMemo<SizeTableOptions>(() => {
    let count = options.count()
    if (!(Number.isInteger(count) && count >= 0)) {
      throw new RangeError(`count must be a whole number, zero or more, got ${count}`)
    }
    let { key, size, estimatedSize } = options
    return untrack(() => ({
      count,
      keys: key && Array.from({ length: count }, (_, i) => key(i)),
      size: sizesOf(count, size, "size"),
      estimatedSize: sizesOf(count, estimatedSize, "estimatedSize"),
    }))
  })
  let given = createMemo<Input>(() => {
    let ahead = options.overscan?.() ?? DEFAULT_OVERSCAN
    if (!(ahead >= 0 && Number.isFinite(ahead))) {
      throw new RangeError(`overscan must be a finite number, zero or more, got ${ahead}`)
    }
    return { data: data(), lead: options.leading?.() ?? 0, ahead }
  })
  // Another object each time that the app says which row is pinned, the one it
  // was too.
  let pin = createMemo(() => ({ key: options.pinned?.() }))

  // ---- What there is ----

  let initial = options.initialState
  let recalled = false
  let restored = !initial || initial.offset <= 0
  // As the last change that landed has them.
  let input!: Input
  let pinned: unknown
  let pinnedNow = false
  // The offset the list is painted at, in the content on the screen.
  let at = initial?.offset ?? 0
  // The offset the scroller was last seen to head for.
  let headed = 0
  // Whether the painted offset moved since the last frame.
  let moving = false
  let target: Target | undefined

  // The rows that are on the screen, and the last ones that were made: others
  // while one of them waits.
  let shown: View | undefined
  let made: View | undefined
  let byKey = new Map<unknown, Row>()
  let reported = new Map<Row, number>()
  let sized = 0

  // How many rounds of this frame measured rows, and the rows they measured, by
  // their index on the screen.
  let batches = 0
  let measuredNow = new Set<number>()
  // Whether the row of a list that moves came in, one in a frame.
  let cameIn = false

  // For what only an app reads: the painted offset, and the rows with their
  // sizes.
  let place = createNews()
  let sizes = createNews()
  let toldAt = at

  // ---- The table ----

  /** Gives the first rows the sizes they had when the state was taken. */
  let recall = (table: SizeTable) => {
    if (recalled || !initial || initial.sizes.size === 0) return
    for (let i = 0; i < table.count; i++) {
      let known = initial.sizes.get(table.keys ? table.keys[i] : i)
      if (known !== undefined) measureRow(table, i, known)
    }
    learnEstimate(table)
  }

  /** The table for the input, from the one on the screen, and where its rows
   * are in it. */
  let rebuild = ({ data, table: old, rows }: View): { table: SizeTable; moves: RowMoves } => {
    if (data === input.data) return { table: old, moves: UNMOVED }
    let next = rebuildSizeTable(old, input.data)
    let { table, moves } = next
    // The sizes that the app gave are not measured ones; the rows that keep
    // theirs do not report it again.
    if (old.fixed && !table.fixed) {
      for (let { on, size } of rows) {
        let index = moves.to(on)
        if (index >= 0 && size !== undefined) measureRow(table, index, size)
      }
      learnEstimate(table)
    }
    if (old.count === 0) recall(table)
    return next
  }

  /** How far the offset has to move for the rows on the screen to stay in place
   * in another table; `pastEnd` when they are gone, and the list ends ahead of
   * where they were. */
  let shiftTo = (to: SizeTable, moves: RowMoves): { shift: number; pastEnd: boolean } => {
    let { table, lead, ahead, rows } = shown!
    // What is ahead of the rows moves them only while it is out of view: a
    // header that grows under the user's eyes is not pushed away.
    let before = at > 0 && at >= lead ? input.lead - lead : 0
    if (to === table && before === 0) return { shift: 0, pastEnd: false }
    let anchor = anchorRow(table, lead, at, viewport() + ahead, rows)
    let from = anchor < 0 ? 0 : lead + sizeBefore(table, anchor)
    let by = to === table ? before : before + anchorShift(table, to, moves, anchor)
    let shift = Math.fround(from + by) - Math.fround(from)
    let content = input.lead + sizeBefore(to, to.count) + trailing()
    let gone = anchor >= 0 && moves.to(anchor) < 0
    return { shift, pastEnd: gone && at + shift > Math.max(0, content - viewport()) }
  }

  // ---- The window ----

  /** Whether the rows of the window fill the viewport, as far as the list goes. */
  let covered = ({ table, lead, window: { start, end } }: View) => {
    let above = start === 0 || Math.fround(lead + sizeBefore(table, start)) <= at
    let to = at + viewport()
    return above && (end === table.count || Math.fround(lead + sizeBefore(table, end)) >= to)
  }

  /** The rows to mount for the offset, from those on the screen. */
  let nextWindow = (): Window => {
    let { table, lead, ahead, window: had } = shown!
    let room = viewport()
    if (batches > 0) {
      // In a round that measured rows; the frame that follows does the rest.
      if (covered(shown!)) return had
      let fresh = (index: number) => measuredNow.has(index)
      let next = fillWindow(table, lead, had, fresh, at, room, ahead, batches)
      // A row of another size than its estimate would push the others away, and
      // no round is left to bring them back.
      if (isLastLayoutRound()) next.start = Math.max(next.start, had.start)
      return next
    }
    let needs = neededRows(table, lead, at, room, ahead)
    let apart = needs.start >= had.end || needs.end <= had.start
    let more = cameIn ? 0 : 1
    let few = needs.start >= had.start - more && needs.end <= had.end + more
    if (!moving || apart || few) return needs
    let least = neededRows(table, lead, at, room, ahead * OVERSCAN_KEPT)
    return {
      start: Math.max(needs.start, Math.min(least.start, had.start - more)),
      end: Math.min(needs.end, Math.max(least.end, had.end + more)),
      short: true,
    }
  }

  // ---- The rows ----

  /** A row that comes in beside those of `kept`. One that is on the screen, or
   * waits to be, is that row; a key that is taken is told apart. */
  let enter = (index: number, gap: number, kept: (Row | undefined)[], came: Row[]): Row => {
    let { keys } = input.data
    let key = keys ? keys[index] : index
    let row = byKey.get(key)
    if (row && (kept.includes(row) || came.includes(row))) {
      row = undefined
      key = new RepeatedKey(key)
    }
    if (row) row.move(index, gap)
    else byKey.set(key, (row = new Row(index, key, gap)))
    came.push(row)
    return row
  }

  /** The rows of a window that overlaps the one on the screen, the usual step of
   * a scroll: some come in at one end, and some go at the other. */
  let slide = ({ start, end }: IndexRange): Row[] => {
    let { table, window: was, rows } = shown!
    let from = Math.max(start, was.start)
    let to = Math.min(end, was.end)
    let kept = rows.slice(from - was.start, to - was.start)
    let came: Row[] = []
    // Only the first row of all has a gap ahead of it.
    let gap = (index: number) => (index === start ? sizeBefore(table, start) : 0)
    for (let i = start; i < from; i++) enter(i, gap(i), kept, came)
    let first = came.length
    kept.forEach((row, k) => row.move(from + k, gap(from + k)))
    for (let i = to; i < end; i++) enter(i, 0, kept, came)
    return came.slice(0, first).concat(kept, came.slice(first))
  }

  /** The index of the pinned row, -1 without one. */
  let pinnedIndex = (): number => {
    let { keys, count } = input.data
    let key = ownKey(pinned)
    if (keys) return keys.indexOf(key)
    return Number.isInteger(key) && (key as number) < count ? (key as number) : -1
  }

  /** The rows of any window, for changed data and with a pinned row. `there`
   * has the ones that are mounted, by their index. */
  let gather = (table: SizeTable, there: Map<number, Row>, { start, end }: IndexRange): Row[] => {
    let index = -1
    if (pinned !== undefined) {
      for (let [i, { key }] of there) if (key === pinned) index = i
      if (index < 0) index = pinnedIndex()
    }
    let indexes: number[] = []
    let pinnedRows = (from: number, to: number) => {
      if (index < 0) return
      for (let i = Math.max(from, index - 1); i < Math.min(to, index + 2); i++) indexes.push(i)
    }
    pinnedRows(0, start)
    for (let i = start; i < end; i++) indexes.push(i)
    pinnedRows(end, table.count)
    let kept = indexes.map((i) => there.get(i))
    let came: Row[] = []
    let last = 0
    return kept.map((row, k) => {
      let i = indexes[k]!
      let gap = i === last ? 0 : sizeBefore(table, i) - sizeBefore(table, last)
      last = i + 1
      if (!row) return enter(i, gap, kept, came)
      row.move(i, gap)
      return row
    })
  }

  let viewOf = (table: SizeTable, moves: RowMoves, window: Window, rows: Row[]): View => {
    let last = rows.length === 0 ? 0 : rows.at(-1)!.at + 1
    let { count, estimate } = table
    let tail = last === count ? 0 : sizeBefore(table, count) - sizeBefore(table, last)
    return { ...input, table, moves, window, pinned, estimate, sized, rows, tail }
  }

  /** The first rows: with the scope that the list is made in, as a `<For>` has
   * them, so that what waits or throws in them is the boundary's. */
  let first = (): View => {
    input = given()
    pinned = untrack(pin).key
    byKey = new Map()
    let table = createSizeTable(input.data)
    recall(table)
    let window = neededRows(table, input.lead, at, viewport(), input.ahead)
    return (made = viewOf(table, UNMOVED, window, gather(table, new Map(), window)))
  }
  // Made again for what the app writes while they wait: nobody has seen them, so
  // the list starts at its first row.
  let start = createMemo((was?: View) => (was && shown ? was : first()))
  let [latest, setView] = createSignal<View>()
  let view = () => latest() ?? start()
  let rowList = createMemo(() => view().rows)

  createEffect(given, {
    effect: (now) => {
      if (now === input) return
      input = now
      requestFrame()
    },
    // The boundary's too.
    error: (error) => {
      throw error
    },
  })
  createEffect(
    pin,
    (now) => {
      pinned = now.key
      pinnedNow = true
      requestFrame()
    },
    { defer: true },
  )

  /** Whether a view is of what the app says now. */
  let current = ({ data, lead, ahead }: View) =>
    data === input.data && lead === input.lead && ahead === input.ahead

  /** Makes the rows for what there is now, where they are other ones. */
  let compose = () => {
    let old = shown!
    let waits = made !== old
    // Rows that wait are of a table that does not take the sizes measured since.
    let stands = waits && current(made!) && (made!.table === old.table || made!.sized === sized)
    let same = current(old)
    let { table, moves } = stands ? made! : rebuild(old)
    let { start, end } = old.window
    let window: Window = same
      ? nextWindow()
      : neededRows(table, input.lead, at + shiftTo(table, moves).shift, viewport(), input.ahead)
    // The steps of a scroll go on once they are there, or out of reach.
    let outside = ({ on, at }: Row) => on < 0 && (at < window.start || at >= window.end)
    if (stands && (window === old.window || !made!.rows.some(outside))) return
    same &&= pinned === old.pinned
    if (same && !waits && table.estimate === old.estimate && sameRange(window, old.window)) return
    let rows: Row[]
    if (same && pinned === undefined && window.start < end && window.end > start) {
      rows = slide(window)
    } else {
      // Rows that go by their index are others than those that go by a key.
      if (!table.keys !== !old.table.keys) byKey = new Map()
      let there = new Map<number, Row>()
      for (let row of old.rows) {
        let index = moves.to(row.on)
        if (index >= 0) there.set(index, row)
      }
      rows = gather(table, there, window)
    }
    if (rows.length === old.rows.length && rows.every((row, i) => row === old.rows[i])) {
      rows = old.rows
    }
    made = viewOf(table, moves, window, rows)
    if (window.short) {
      cameIn = true
      atRest()
    }
    setView(made)
    flush()
  }

  // The rows are on the screen: at once, or when the last one that waited has
  // what it waited for.
  createEffect(view, (now) => {
    let was = shown
    let other = was !== undefined && (was.data !== now.data || was.lead !== now.lead)
    // For what is in view by now.
    let { shift, pastEnd } = other ? shiftTo(now.table, now.moves) : { shift: 0, pastEnd: false }
    shown = now
    if (was?.rows !== now.rows || was.table !== now.table) {
      for (let row of was?.rows ?? []) row.on = -1
      for (let row of now.rows) row.on = row.at
      // The ones that went, and those that were made and never came.
      byKey.forEach(({ on }, key) => {
        if (on < 0) byKey.delete(key)
      })
    }
    // Made ahead of a measurement: the space of the rows that are not mounted
    // is counted again.
    if (now.sized !== sized) now.estimate = NaN
    sizes.tell()
    recalled ||= now.table.count > 0
    if (!other) return
    measuredNow.clear()
    if (shift !== 0) {
      scroll.shiftBy(offsetOf(shift))
      at = position()
    }
    if (target && !target.fresh && target.index < Infinity) {
      let row = Math.min(target.index, was!.table.count - 1)
      target.index = row < 0 ? row : now.moves.to(row)
      if (target.index < 0) target = undefined
    }
    // As the scroller clamps to a shorter range, and until the rows at the end
    // have their sizes.
    if (pastEnd && !target && now.table.count > 0) target = atEnd()
    aim()
  })

  // ---- The offset ----

  let moveTo = (offset: number): boolean => {
    if (offset === at) return false
    moving = true
    at = offset
    return true
  }

  /** Takes in where the scroller heads. Answers whether the list is painted at
   * another offset for it. */
  let follow = (): boolean => {
    let offset = heading()
    let focused = pinnedNow
    pinnedNow = false
    if (offset === headed) return false
    let forward = offset > headed
    headed = offset
    // Another scroll than the target's own, a finger's or the app's, takes
    // over.
    if (target && target.asked.length > 0 && !ownOffset(target, offset)) target = undefined
    // An offset that the view glides to is painted somewhere else in this
    // frame, and the scroll event says where.
    if (position() !== offset) {
      if (focused) target ??= toPinned(offset)
      return false
    }
    let moved = moveTo(offset)
    // The end is another offset once the rows there are measured. A clamp to a
    // shorter range comes from behind it, and a finger stays on its row.
    if (!target && forward && offset === along(untrack(scroll.range))) {
      target = atEnd()
      target.asked.push(offset)
    }
    return moved
  }

  let warnOfWait = warnOnce()
  /** Says why a list goes blank whose rows cannot come in. */
  let warnWaiting = () => {
    if (made === shown || covered(shown!)) return
    warnOfWait(
      "A virtualized list scrolled past its mounted rows while a new row waits for asynchronous data: " +
        "the list mounts no row until that one is ready, and shows a blank band. " +
        "Put a <Loading> in the row, around what reads the data.",
    )
  }

  /** Brings the list to what the app, the scroller and the sizes say now. */
  let step = () => {
    if (!shown) return
    // What was written up to here is not held back by a new row that waits.
    flush()
    let was = shown
    follow()
    compose()
    let shifted = shown.data !== was.data || shown.lead !== was.lead
    // The index is of the data that the app wrote with it, or of what is on the
    // screen while that waits.
    if (target?.fresh) {
      shifted = true
      target.fresh = false
      aim()
      // Nothing to do: there may be no frame that would say so. A clamp does not
      // count yet: the range is that of the last layout, without the rows that
      // came in with this scroll. A list without a size keeps its target.
      if (viewport() > 0 && (target.asked.length === 0 || landed(target))) target = undefined
      flush()
    }
    if (shifted && follow()) compose()
    warnWaiting()
    if (at !== toldAt) place.tell()
    toldAt = at
  }

  // ---- The sizes ----

  /** Runs a change of the sizes in the table, and has the anchor stay where it
   * is on the screen. A target is aimed at again. */
  let stayWhile = (change: () => void) => {
    let { table, lead, ahead, rows } = shown!
    let anchor = anchorRow(table, lead, at, viewport() + ahead, rows)
    // As the runtime holds an offset.
    let start = () => (anchor < 0 ? 0 : Math.fround(lead + sizeBefore(table, anchor)))
    let was = start()
    change()
    let shift = start() - was
    if (shift !== 0) {
      scroll.shiftBy(offsetOf(shift))
      at = position()
    }
    aim()
  }

  /** Takes the sizes of a round. Whoever shows them is told behind the frame,
   * which is not laid out again for it. */
  let measure = () => {
    let { table } = shown!
    let news = false
    stayWhile(() => {
      for (let [row, size] of reported) {
        row.size = size
        measuredNow.add(row.on)
        if (measureRow(table, row.on, size)) news = true
      }
      reported.clear()
      // The first sizes that there are. From then on the estimate stands while
      // the list moves: a new one lays out the space of the rows that are not
      // mounted, and moves every row and a far target with it.
      if (!table.learned) learnEstimate(table)
    })
    if (!news) return
    sized++
    batches++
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
      let { table } = shown!
      if (estimateDrifted(table, ESTIMATE_DRIFT)) {
        stayWhile(() => learnEstimate(table))
        sized++
        sizes.tell()
      }
      step()
    }, REST_MS)
  }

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
    let { table, lead } = shown!
    let room = viewport()
    let end = lead + sizeBefore(table, table.count) + trailing() - room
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
    if (!target || target.fresh) return
    let { table, lead } = shown!
    let room = viewport()
    if (table.count === 0 || room === 0) return
    if (target.edge === undefined && target.align !== "nearest") target.edge = target.align
    if (target.edge === undefined) {
      let from = heading()
      let row = Math.min(target.index, table.count - 1)
      let start = Math.fround(lead + sizeBefore(table, row))
      let size = rowSize(table, row)
      let before = start < from
      let behind = Math.fround(start + size) > Math.fround(from + room)
      // Both or neither: the row fills the viewport, or it is all in view.
      if (before === behind) return
      target.edge = before === size <= room ? "start" : "end"
    }
    let to = goalOf(target)
    if (!target.asked.includes(to)) target.asked.push(to)
    scroll.scrollTo({ ...offsetOf(to), behavior: target.behavior })
  }

  /** Whether the scroller is where the target sent it, its clamp included. */
  let ownOffset = ({ asked }: Target, offset: number) => {
    if (asked.includes(offset)) return true
    return offset === along(untrack(scroll.range)) && asked.some((to) => to > offset)
  }

  /** The target of a glide that starts as a row is pinned, to where that row
   * is in view: the focus went there from a place far away, and the rows
   * between are not measured. */
  let toPinned = (offset: number): Target | undefined => {
    let index = pinnedIndex()
    let { table, lead, window } = shown!
    if (index < 0 || index >= table.count) return undefined
    if (index >= window.start && index < window.end) return undefined
    let edge = Math.fround(lead + sizeBefore(table, index)) - offset
    if (edge >= viewport() || edge + rowSize(table, index) <= 0) return undefined
    let behavior = untrack(scroll.behavior)
    return { index, align: "nearest", edge, behavior, asked: [offset], fresh: false }
  }

  /** Whether the list is painted at an offset that the target asked for. */
  let landed = ({ asked }: Target) => position() === heading() && asked.includes(heading())

  /** Whether the scroll to the target is over, at the end of a frame. */
  let arrived = (target: Target) => {
    if (viewport() === 0) return false
    if (target.asked.length === 0) return true
    return position() === heading() && ownOffset(target, heading())
  }

  // ---- The rounds and the end of a frame ----

  let expected = false
  let disposed = false
  // The microtasks of a frame run behind its paint, and ahead of any other
  // code of the app that an event starts.
  let afterFrame = () => {
    expected = false
    if (disposed) return
    let view = shown!
    measuredNow.clear()
    let { start, end } = visibleRows(view.table, view.lead, at, viewport())
    for (let row of view.rows) {
      row.seen = row.on >= start && row.on < end
    }
    let measured = batches > 0
    batches = 0
    cameIn = false
    moving = false
    if (target && arrived(target)) target = undefined
    if (!measured) return
    sizes.tell()
    atRest()
  }
  onCleanup(() => {
    disposed = true
    clearTimeout(resting)
  })
  onLayout(() => {
    if (!shown) return
    if (reported.size > 0) measure()
    else aim()
    step()
    // The offset a list starts from can be set once a layout has put its rows
    // in the scroller, which knows its range from then on.
    if (!restored && shown.table.count > 0 && viewport() > 0) {
      restored = true
      scroll.scrollTo({ ...offsetOf(initial!.offset), behavior: "instant" })
    }
    if (expected) return
    expected = true
    queueMicrotask(afterFrame)
  })
  onBeforeRender(step)
  // Data that a handler of the round wrote behind this list's.
  onBeforeRender(
    () => {
      if (made && !current(made)) step()
    },
    { publish: true },
  )

  // ---- What an app reads ----

  /** The view on the screen; before there is one, the first. */
  let read = () => shown ?? untrack(view)
  let range = (compute: () => IndexRange) => {
    let memo = createMemo(compute, { equals: sameRange, lazy: true })
    return () => (getObserver() ? memo() : compute())
  }
  return {
    rows: rowList,
    tail: () => view().tail,
    mounted: range(() => {
      sizes.track()
      let { start, end } = read().window
      return { start, end }
    }),
    visible: range(() => {
      sizes.track()
      place.track()
      void scroll.viewportSize()
      let { table, lead, window } = read()
      let { start, end } = visibleRows(table, lead, at, viewport())
      return { start, end: Math.max(start, Math.min(end, window.end)) }
    }),
    size: () => {
      sizes.track()
      let { table } = read()
      return sizeBefore(table, table.count)
    },
    rowBox: (index) => {
      sizes.track()
      let { table, lead } = read()
      if (!(Number.isInteger(index) && index >= 0 && index < table.count)) {
        throw new RangeError(`rowBox: no row ${index} in ${table.count} rows`)
      }
      return {
        start: Math.fround(lead + sizeBefore(table, index)),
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
      target = { index, align, edge: undefined, behavior, asked: [], fresh: true }
      requestFrame()
    },
    state: () => {
      let known = new Map<unknown, number>()
      let { table, lead } = read()
      for (let i = 0; i < table.count && !table.fixed; i++) {
        if (sizeKnown(table, i)) known.set(table.keys ? table.keys[i] : i, rowSize(table, i))
      }
      // The next list has the mean of these sizes for its estimate, where this
      // one may still have an earlier one: the offset is that of the same row.
      let offset = at
      if (table.learns && known.size > 0) {
        let row = rowPast(table, lead, at)
        offset += sizeBefore(table, row, measuredMean(table)) - sizeBefore(table, row)
      }
      return { offset, sizes: known }
    },
    scrolled: (offset) => void moveTo(along(offset)),
    resized: (key, size) => {
      if (!(size >= 0 && Number.isFinite(size))) {
        throw new RangeError(`resized: the size must be a finite number, zero or more, got ${size}`)
      }
      let row = byKey.get(key)
      if (!row || !shown) return
      if (shown.table.fixed) row.size = size
      else reported.set(row, size)
    },
  }
}
