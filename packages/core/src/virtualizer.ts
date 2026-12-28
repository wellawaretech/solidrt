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
import { onBeforeRender, onLayout, requestFrame } from "./window"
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

/** What the app says of the rows: its functions are called for all of them. */
type Data = SizeTableOptions

/** The data with where row 0 starts. */
type Input = { data: Data; lead: number }

/** The mounted rows with what they were made for. The table is changed in place
 * by a measurement, and is another one for other data. */
type View = {
  input: Input
  table: SizeTable
  /** Where row 0 starts. */
  lead: number
  window: Window
  /** The key of a row that is mounted wherever the window is. */
  pinned: unknown
  /** What the space of the rows that are not mounted rests on. */
  estimate: number
  rows: Row[]
  tail: number
  /** For another input: the way there from the view on the screen. */
  change: Change | undefined
}

/** The rows from `start` to `end`; `short` when more are to come in, one in a
 * frame. */
type Window = IndexRange & { short?: boolean }

type Change = {
  /** Where the rows on the screen are in the table. */
  moves: RowMoves
  /** The number of measurements (`sized`) that the table has. */
  sized: number
  /** What keeps the rows on the screen in place. */
  shift: number
  /** The rows in view are gone, and the list ends before their place does. */
  pastEnd: boolean
}

const UNMOVED: RowMoves = { to: (index) => index, some: true }

class Row implements VirtualRow {
  /** Its index in the table on the screen, -1 while it is not there. */
  on = -1
  size: number | undefined
  /** What the last frame had of it (AnchorRow). */
  seen = false
  painted = false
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

  let known = createMemo(() => {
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
  let data = createMemo<Data>(() => {
    let { count, keys } = known()
    let { size, estimatedSize } = options
    return untrack(() => ({
      count,
      keys,
      size: sizesOf(count, size, "size"),
      estimatedSize: sizesOf(count, estimatedSize, "estimatedSize"),
    }))
  })
  let given = createMemo<Input>(() => ({ data: data(), lead: options.leading?.() ?? 0 }))
  let overscan = createMemo(() => {
    let px = options.overscan?.() ?? DEFAULT_OVERSCAN
    if (!(px >= 0 && Number.isFinite(px))) {
      throw new RangeError(`overscan must be a finite number, zero or more, got ${px}`)
    }
    return px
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
  let ahead = 0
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

  // Whether a frame has painted the list: until then there is nothing to keep
  // in place.
  let painted = false
  let round = 0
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

  /** The table for the input, from the one on the screen. */
  let rebuild = ({ input: was, table: old, rows }: View): { table: SizeTable; moves: RowMoves } => {
    let { data } = input
    if (data === was.data) return { table: old, moves: UNMOVED }
    let next = rebuildSizeTable(old, data)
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

  /** Has a change bring the offset to where the rows on the screen stay in
   * place. */
  let keepInPlace = (change: Change, to: SizeTable) => {
    change.shift = 0
    change.pastEnd = false
    if (!painted) return
    let { table, input: was, rows } = shown!
    // What is ahead of the rows moves them only while it is out of view: a
    // header that grows under the user's eyes is not pushed away.
    let before = at > 0 && at >= was.lead ? input.lead - was.lead : 0
    if (to === table && before === 0) return
    let anchor = anchorRow(table, was.lead, at, rows)
    let from = anchor < 0 ? 0 : was.lead + sizeBefore(table, anchor)
    let by = to === table ? before : before + anchorShift(table, to, change.moves, anchor)
    change.shift = Math.fround(from + by) - Math.fround(from)
    if (anchor < 0 || change.moves.to(anchor) >= 0) return
    // The rows in view are gone, and nothing on the screen says where to stay.
    let content = input.lead + sizeBefore(to, to.count) + trailing()
    change.pastEnd = at + change.shift > Math.max(0, content - viewport())
  }

  // ---- The window ----

  /** Whether the rows of the window fill the viewport and `px` on both sides
   * of it, as far as the list goes. */
  let reaches = ({ table, lead, window: { start, end } }: View, offset: number, px: number) => {
    let ahead = start === 0 || Math.fround(lead + sizeBefore(table, start)) <= offset - px
    let to = offset + viewport() + px
    return ahead && (end === table.count || Math.fround(lead + sizeBefore(table, end)) >= to)
  }
  /** Whether they are enough for this frame, once some of them were measured. */
  let covered = (view: View, offset: number) =>
    reaches(view, offset, batches > 1 ? 0 : ahead * OVERSCAN_KEPT)

  /** The rows to mount for the offset, where those of `old` are. */
  let nextWindow = (old: View, offset: number): Window => {
    let { table, lead, window: had } = old
    let room = viewport()
    if (batches > 0) {
      // In a round that measured rows; the frame that follows does the rest.
      if (covered(old, offset)) return had
      let fresh = (index: number) => measuredNow.has(index)
      let next = fillWindow(table, lead, had, fresh, offset, room, ahead, batches)
      // A row of another size than its estimate would push the others away, and
      // no round is left to bring them back.
      if (round === LAST_ROUND) next.start = Math.max(next.start, had.start)
      return next
    }
    let needs = neededRows(table, lead, offset, room, ahead)
    let apart = needs.start >= had.end || needs.end <= had.start
    let more = cameIn ? 0 : 1
    let few = needs.start >= had.start - more && needs.end <= had.end + more
    if (!moving || apart || few) return needs
    let least = neededRows(table, lead, offset, room, ahead * OVERSCAN_KEPT)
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

  /** The rows of a window that overlaps the last one, the usual step of a
   * scroll: some come in at one end, and some go at the other. */
  let slide = (
    table: SizeTable,
    { window: was, rows }: View,
    { start, end }: IndexRange,
  ): Row[] => {
    let from = Math.max(start, was.start)
    let to = Math.min(end, was.end)
    let kept = rows.slice(from - was.start, to - was.start)
    let came: Row[] = []
    // Only the first row of all has a gap ahead of it.
    let gap = sizeBefore(table, start)
    kept[0]!.move(from, from === start ? gap : 0)
    for (let i = start; i < from; i++) enter(i, i === start ? gap : 0, kept, came)
    let first = came.length
    for (let i = to; i < end; i++) enter(i, 0, kept, came)
    return came.slice(0, first).concat(kept, came.slice(first))
  }

  let pinnedAt = { data: undefined as Data | undefined, key: undefined as unknown, index: -1 }
  /** The index of the pinned row, looked up once for a key and the data. */
  let pinnedIndex = (): number => {
    let key = ownKey(pinned)
    let { data } = input
    if (pinnedAt.data !== data || pinnedAt.key !== key) {
      let index = data.keys ? data.keys.indexOf(key) : (key as number)
      if (!(Number.isInteger(index) && index >= 0 && index < data.count)) index = -1
      pinnedAt = { data, key, index }
    }
    return pinnedAt.index
  }

  /** The rows of any window, for changed data and with a pinned row. `there`
   * has the ones that are mounted, by their index. */
  let gather = (table: SizeTable, there: Map<number, Row>, { start, end }: IndexRange): Row[] => {
    let index = pinned === undefined ? -1 : pinnedIndex()
    if (pinned !== undefined) for (let [i, { key }] of there) if (key === pinned) index = i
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

  let viewOf = (table: SizeTable, window: Window, rows: Row[], change?: Change): View => {
    let last = rows.length === 0 ? 0 : rows.at(-1)!.at + 1
    let { count, estimate } = table
    let tail = last === count ? 0 : sizeBefore(table, count) - sizeBefore(table, last)
    return { input, table, lead: input.lead, window, pinned, estimate, rows, tail, change }
  }

  /** The first rows: with the scope that the list is made in, as a `<For>` has
   * them, so that what waits or throws in them is the boundary's. */
  let first = (): View => {
    input = given()
    ahead = overscan()
    pinned = untrack(pin).key
    let table = createSizeTable(input.data)
    recall(table)
    let window = neededRows(table, input.lead, at, viewport(), ahead)
    return (made = viewOf(table, window, gather(table, new Map(), window)))
  }
  let start = createMemo((was?: View) => (was && shown ? was : first()))
  // Once they are on the screen, nothing that the app writes makes them wait.
  let [latest, setView] = createSignal<View>()
  let view = () => latest() ?? start()
  let rowList = createMemo(() => view().rows)

  // What throws in them is the boundary's too.
  let error = (error: unknown) => {
    throw error
  }
  createEffect(given, {
    effect: (now) => {
      if (now === input) return
      input = now
      requestFrame()
    },
    error,
  })
  createEffect(overscan, {
    effect: (now) => {
      if (now === ahead) return
      ahead = now
      requestFrame()
    },
    error,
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

  /** Makes the rows for what there is now, where they are other ones. */
  let compose = () => {
    let old = made!
    let { table, change } = old
    if (old === shown) change = undefined
    let other = input !== old.input || (change !== undefined && change.sized !== sized)
    if (other) {
      let next = rebuild(shown!)
      table = next.table
      // Rows that go by their index are others than those that go by a key.
      if (!table.keys !== !old.table.keys) byKey = new Map()
      change = { moves: next.moves, sized, shift: 0, pastEnd: false }
    }
    if (change) keepInPlace(change, table)
    let offset = at + (change?.shift ?? 0)
    let window: Window = other
      ? neededRows(table, input.lead, offset, viewport(), ahead)
      : nextWindow(old, offset)
    let same = !other && pinned === old.pinned
    if (same && table.estimate === old.estimate && sameRange(window, old.window)) return
    let rows: Row[]
    let { start, end } = old.window
    if (same && pinned === undefined && window.start < end && window.end > start) {
      rows = slide(table, old, window)
    } else {
      let there = new Map<number, Row>()
      for (let row of other ? shown!.rows : old.rows) {
        let index = other ? change!.moves.to(row.on) : row.at
        if (index >= 0) there.set(index, row)
      }
      rows = gather(table, there, window)
    }
    // Rows that waited, and are not wanted any more.
    if (old !== shown) for (let row of old.rows) if (row.on < 0 && !rows.includes(row)) drop(row)
    if (rows.length === old.rows.length && rows.every((row, i) => row === old.rows[i])) {
      rows = old.rows
    }
    made = viewOf(table, window, rows, change)
    if (window.short) {
      cameIn = true
      atRest()
    }
    setView(made)
    flush()
  }

  let drop = (row: Row) => {
    if (byKey.get(row.key) === row) byKey.delete(row.key)
  }

  // The rows are on the screen: at once, or when the last one that waited has
  // what it waited for.
  createEffect(view, (now) => {
    let was = shown
    if (!was) setView(now)
    // For what is in view by now.
    if (was && now.input !== was.input) keepInPlace(now.change!, now.table)
    shown = now
    if (was?.rows !== now.rows || was.table !== now.table) {
      for (let row of was?.rows ?? []) row.on = -1
      for (let row of now.rows) row.on = row.at
      for (let row of was?.rows ?? []) if (row.on < 0) drop(row)
    }
    sizes.tell()
    recalled ||= now.table.count > 0
    if (!was || now.input === was.input) return
    measuredNow.clear()
    let { shift, pastEnd, moves } = now.change!
    let to = heading()
    if (shift !== 0) {
      scroll.shiftBy(offsetOf(shift))
      placeAt(position())
    }
    if (target && !target.fresh && target.index < Infinity) {
      let row = Math.min(target.index, was.table.count - 1)
      target.index = row < 0 ? row : moves.to(row)
      if (target.index < 0) target = undefined
    }
    // As the scroller clamps to a shorter range, and until the rows at the end
    // have their sizes.
    if (pastEnd && !target && now.table.count > 0) target = atEnd()
    // The shift is in the scroller, and not in what it tells before the flush.
    aim(to + shift)
  })

  // ---- The offset ----

  /** The offset that the list is painted at from now on. */
  let placeAt = (offset: number) => {
    at = offset
    if (!shown) return
    let { table, lead, window, rows } = shown
    let start = lead + sizeBefore(table, window.start)
    let end = lead + sizeBefore(table, window.end)
    if (start < at + viewport() + ahead && end > at - ahead) return
    // Away from all that was there: no row in view has a place to keep, and the
    // window is made anew around the offset.
    for (let row of rows) row.seen = row.painted = false
  }

  let moveTo = (offset: number): boolean => {
    if (offset === at) return false
    moving = true
    placeAt(offset)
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
    if (
      !target &&
      forward &&
      untrack(scroll.behavior) === "instant" &&
      offset === along(untrack(scroll.range))
    ) {
      target = atEnd()
      target.asked.push(offset)
    }
    return moved
  }

  let warnOfWait = warnOnce()
  /** Says why a list goes blank whose rows cannot come in. */
  let warnWaiting = () => {
    if (made === shown || reaches(shown!, at, 0)) return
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
    let was = shown.input
    follow()
    compose()
    let shifted = shown.input !== was
    // The index is of the data that the app wrote with it, or of what is on the
    // screen while that waits.
    if (target?.fresh) {
      shifted = true
      target.fresh = false
      aim()
      // Nothing to do: there may be no frame that would say so.
      if (arrived(target)) target = undefined
      flush()
    }
    if (shifted && follow()) compose()
    warnWaiting()
    if (at !== toldAt) place.tell()
    toldAt = at
  }

  // ---- The sizes ----

  /** The target of an instant scroll that has reached it. */
  let targetInPlace = (): Target | undefined => {
    if (target?.behavior !== "instant" || target.asked.length === 0) return undefined
    return heading() === goalOf(target) ? target : undefined
  }

  /** Runs a change of the sizes in the table, and has what is on the screen
   * stay there: the target in its place, the anchor without one. A target that
   * is still to be reached is aimed at again. Answers whether the offset had to
   * move for what stays. */
  let stayWhile = (change: () => void): boolean => {
    let { table, lead, rows } = shown!
    let goal = targetInPlace()
    let anchor = goal ? -1 : anchorRow(table, lead, at, rows)
    // As the runtime holds an offset.
    let from = () =>
      goal ? goalOf(goal) : anchor < 0 ? 0 : Math.fround(lead + sizeBefore(table, anchor))
    let was = from()
    change()
    let shift = from() - was
    if (shift !== 0) {
      if (goal) goal.asked.push(from())
      scroll.shiftBy(offsetOf(shift))
      placeAt(position())
    }
    // A scroll is held to the range of this layout, which does not have the
    // spacers that come of the sizes. A shift is not.
    if (!goal) aim()
    return shift !== 0
  }

  /** Takes the sizes of a round. */
  let measure = () => {
    let { table } = shown!
    let news = false
    let first = false
    let moved = stayWhile(() => {
      for (let [row, size] of reported) {
        row.size = size
        measuredNow.add(row.on)
        if (measureRow(table, row.on, size)) news = true
      }
      reported.clear()
      // The first sizes that there are. From then on the estimate stands while
      // the list moves: a new one lays out the space of the rows that are not
      // mounted, and moves every row and a far target with it.
      first = news && table.learns && !table.learned
      if (first) learnEstimate(table)
    })
    if (!news) return
    sized++
    batches++
    // Sizes that moved nothing in view are told behind the frame, which is not
    // laid out again for whoever shows them.
    if (moved || first) sizes.tell()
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

  /** Has the scroller head for the target. `from` is where it heads now. */
  let aim = (from = heading()) => {
    if (!target || target.fresh) return
    let { table, lead } = shown!
    let room = viewport()
    if (table.count === 0 || room === 0) return
    if (target.edge === undefined && target.align !== "nearest") target.edge = target.align
    if (target.edge === undefined) {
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

  /** Whether the scroll to the target is over. */
  let arrived = (target: Target) => {
    if (viewport() === 0) return false
    if (target.asked.length === 0) return true
    let offset = heading()
    return position() === offset && ownOffset(target, offset)
  }

  // ---- The rounds and the end of a frame ----

  let expected = false
  // The microtasks of a frame run behind its paint, and ahead of any other
  // code of the app that an event starts.
  let afterFrame = () => {
    expected = false
    let view = shown!
    painted = true
    round = 0
    measuredNow.clear()
    let { start, end } = view.window
    let inView = visibleRows(view.table, view.lead, at, viewport())
    for (let row of view.rows) {
      row.painted = row.on >= start && row.on < end
      row.seen = row.on >= inView.start && row.on < inView.end
    }
    let measured = batches > 0
    batches = 0
    cameIn = false
    // The next step of a scroll fills the window anyway.
    let fill = measured && (!moving || !covered(view, at))
    moving = false
    if (target && arrived(target)) target = undefined
    if (!measured) return
    sizes.tell()
    atRest()
    if (fill) step()
  }
  onLayout(() => {
    if (!shown) return
    round++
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
      if (made && input !== made.input) step()
    },
    { publish: true },
  )

  // ---- What an app reads ----

  /** The view on the screen; before there is one, the first. */
  let current = () => shown ?? untrack(view)
  let range = (compute: () => IndexRange) => {
    let memo = createMemo(compute, { equals: sameRange, lazy: true })
    return () => (getObserver() ? memo() : compute())
  }
  return {
    rows: rowList,
    tail: () => view().tail,
    mounted: range(() => {
      sizes.track()
      let { start, end } = current().window
      return { start, end }
    }),
    visible: range(() => {
      sizes.track()
      place.track()
      void scroll.viewportSize()
      let { table, lead, window } = current()
      let { start, end } = visibleRows(table, lead, at, viewport())
      return { start, end: Math.max(start, Math.min(end, window.end)) }
    }),
    size: () => {
      sizes.track()
      let { table } = current()
      return sizeBefore(table, table.count)
    },
    rowBox: (index) => {
      sizes.track()
      let { table, lead } = current()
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
      let { table, lead } = current()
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
