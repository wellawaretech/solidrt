import {
  callRef,
  createMemo,
  createSignal,
  createVirtualizer,
  focusedNode,
  For,
  getNodePath,
  omit,
  onCleanup,
  Show,
  untrack,
} from "@solidrt/core"
import type {
  Accessor,
  BoxResizeEvent,
  Scroll,
  ScrollOffset,
  VirtualRow,
  Virtualizer,
  VirtualizerState,
} from "@solidrt/core"
import { $TRACK } from "@solidjs/signals"
import { ScrollView } from "./scroll-view"
import type { ScrollViewProps } from "./scroll-view"

interface VirtualListBaseProps<T> extends Omit<ScrollViewProps, "children"> {
  /** The data. The same key in the next data is the same row: it keeps its
   * nodes, its state and its size. */
  each: readonly T[] | undefined | null | false
  /** Shown in place of the rows while there are none. */
  fallback?: any
  /** Scrolls with the rows, ahead of the first one. */
  header?: any
  /** Scrolls with the rows, behind the last one. */
  footer?: any
  /** Known sizes along the axis, px: the rows get them and are not measured.
   * What a function reads is not tracked. */
  itemSize?: number | ((index: number) => number)
  /** The size of a row before its first measurement, px. Leave it out, for the
   * mean of the measured rows, unless it is near the real sizes. */
  estimatedItemSize?: number | ((index: number) => number)
  /** How far beyond the viewport rows are mounted, px. Default 250. */
  overscan?: number
  /** Where the list was (`state()` of the last virtualizer). */
  initialState?: VirtualizerState
  /** Receives the virtualizer: the ranges, scrollToIndex, state. Called during
   * mount, outside any reactive scope. */
  virtualizerRef?: (virtualizer: Virtualizer) => void
}

/** The three forms of `keyed` and the row function, as `<For>` has them: a row
 * is its item, its index, or a key of the item. */
interface ByItem<T> {
  keyed?: true
  children: (item: T, index: Accessor<number>) => any
}
interface ByIndex<T> {
  keyed: false
  children: (item: Accessor<T>, index: number) => any
}
interface ByKey<T> {
  keyed: (item: T) => unknown
  children: (item: Accessor<T>, index: Accessor<number>) => any
}

export type VirtualListProps<T> = VirtualListBaseProps<T> & (ByItem<T> | ByIndex<T> | ByKey<T>)

type AnyRow = (item: unknown, index: unknown) => any

/** What a mounted row reads: the same object for as long as the row stays, with
 * a signal for each thing that can change under it. */
type Entry<T> = ReturnType<typeof createEntry<T>>

/** The mounted rows with what each of them reads. */
type Mounted<T> = { rows: readonly VirtualRow[]; entries: Entry<T>[] }

// Written by the memo that makes them, as <For> writes the index of a row.
const FROM_MEMO = { ownedWrite: true }

function createEntry<T>({ key, index: at, gap: ahead }: VirtualRow, first: T) {
  let [index, setIndex] = createSignal(at, FROM_MEMO)
  let [gap, setGap] = createSignal(ahead, FROM_MEMO)
  // In an object: an item can be a function.
  let [item, setItem] = createSignal({ item: first }, FROM_MEMO)
  return { key, index, setIndex, gap, setGap, item, setItem }
}

const LIST_PROPS = [
  "each",
  "keyed",
  "children",
  "fallback",
  "header",
  "footer",
  "itemSize",
  "estimatedItemSize",
  "overscan",
  "initialState",
  "virtualizerRef",
  "scrollRef",
  "onScroll",
] as const

// A <For> in a ScrollView that mounts the rows in and near the viewport. The
// rows are laid out in flow, each in a wrapper that reports its size, so a row
// is as tall as its content and rows never overlap. The rows that are not
// mounted are the margin ahead of the next mounted one, and a spacer behind
// the last. Which rows, and what keeps them in place, is core's
// createVirtualizer.
export function VirtualList<T>(props: VirtualListBaseProps<T> & ByItem<T>): any
export function VirtualList<T>(props: VirtualListBaseProps<T> & ByIndex<T>): any
export function VirtualList<T>(props: VirtualListBaseProps<T> & ByKey<T>): any
export function VirtualList<T>(props: VirtualListProps<T>) {
  let scroll: Scroll
  let virtualizer: Virtualizer | undefined
  return (
    <ScrollView
      {...omit(
        props as VirtualListBaseProps<T> & { keyed?: unknown; children: unknown },
        ...LIST_PROPS,
      )}
      scrollRef={(handle: Scroll) => {
        scroll = handle
        callRef(() => props.scrollRef, handle)
      }}
      onScroll={(offset: ScrollOffset) => {
        virtualizer?.scrolled(offset)
        props.onScroll?.(offset)
      }}
    >
      <Rows list={props} scroll={scroll!} virtualizerRef={(made) => (virtualizer = made)} />
    </ScrollView>
  )
}

function Rows<T>(props: {
  list: VirtualListProps<T>
  scroll: Scroll
  virtualizerRef: (virtualizer: Virtualizer) => void
}) {
  let list = untrack(() => props.list)
  let horizontal = untrack(() => list.horizontal === true)
  // What stands in a wrapper is stretched across the axis, as a child of the
  // scroller would be.
  let direction = horizontal ? ("row" as const) : ("column" as const)
  let along = (size: BoxResizeEvent) => (horizontal ? size.width : size.height)
  let extent = (size: number) => (horizontal ? { width: size } : { height: size })
  // Written by onResize, in a layout round.
  let [leading, setLeading] = createSignal(0)
  let [trailing, setTrailing] = createSignal(0)

  // A new object for each change, that of a store's array in place too: of a
  // store the shape is tracked and the items are read as they are needed,
  // where reading them tracked would take a node for each item of the data.
  let data = createMemo(() => {
    let items = list.each || []
    void (items as unknown as Record<symbol, unknown>)[$TRACK]
    return { items, count: untrack(() => items.length) }
  })

  // The row that holds the focus stays, wherever the list is scrolled, with the
  // rows beside it: the focus navigation finds the next control from it.
  let wrappers = new Map<number, unknown>()
  let pinned = createMemo(() => {
    let node = focusedNode()
    let inRow = node === null ? undefined : getNodePath(node).find((id) => wrappers.has(id))
    return inRow === undefined ? undefined : wrappers.get(inRow)
  })

  let virtualizer = createVirtualizer(
    untrack(() => props.scroll),
    {
      axis: horizontal ? "horizontal" : "vertical",
      count: () => data().count,
      get key() {
        let keyed = list.keyed ?? true
        if (keyed === false) return undefined
        let { items } = data()
        return typeof keyed === "function"
          ? (index: number) => keyed(items[index]!)
          : (index: number) => items[index]
      },
      get size() {
        return list.itemSize
      },
      get estimatedSize() {
        return list.estimatedItemSize
      },
      get overscan() {
        let px = list.overscan
        return px === undefined ? undefined : () => px
      },
      pinned,
      leading,
      trailing,
      initialState: untrack(() => list.initialState),
    },
  )
  untrack(() => props.virtualizerRef(virtualizer))
  callRef(() => list.virtualizerRef, virtualizer)

  let entries = createMemo<Mounted<T>>((old) => {
    let { items } = data()
    let rows = virtualizer.rows()
    // The rows mostly stay in order: look on from the last one found.
    let next = 0
    let find = (key: unknown) => {
      let was = old?.rows ?? []
      let i = next
      while (i < was.length && was[i]!.key !== key) i++
      if (i === was.length) i = was.findIndex((row) => row.key === key)
      else next = i + 1
      return i
    }
    let entries = rows.map((row) => {
      let item = untrack(() => items[row.index] as T)
      let i = find(row.key)
      let entry = old?.entries[i]
      if (!entry) return createEntry(row, item)
      if (old!.rows[i] !== row) {
        entry.setIndex(row.index)
        entry.setGap(row.gap)
      }
      entry.setItem((was) => (Object.is(was.item, item) ? was : { item }))
      return entry
    })
    return { rows, entries }
  })

  let row = (entry: Entry<T>) => {
    let { key, index, gap } = entry
    let child = untrack(() => list.children) as AnyRow
    let keyed = untrack(() => list.keyed)
    let item = () => entry.item().item
    // Made here, as in a <For>: what it throws is the boundary's.
    let content = child(
      keyed === undefined || keyed === true ? untrack(item) : item,
      keyed === false ? untrack(index) : index,
    )
    let itemSize = () => {
      let size = list.itemSize
      if (typeof size !== "function") return size
      let at = index()
      return untrack(() => size(at))
    }
    let node: number
    onCleanup(() => wrappers.delete(node))
    return (
      <view
        ref={(wrapper: { id: number }) => {
          node = wrapper.id
          wrappers.set(node, key)
        }}
        flexShrink={0}
        flexDirection={direction}
        onResize={(size) => virtualizer.resized(key, along(size))}
        marginLeft={horizontal ? gap() : undefined}
        marginTop={horizontal ? undefined : gap()}
        width={horizontal ? itemSize() : undefined}
        height={horizontal ? undefined : itemSize()}
      >
        {content}
      </view>
    )
  }

  return (
    <>
      <view flexShrink={0} flexDirection={direction} onResize={(size) => setLeading(along(size))}>
        {list.header}
      </view>
      <Show when={data().count === 0}>{list.fallback}</Show>
      <For each={entries().entries}>{row}</For>
      <view flexShrink={0} {...extent(virtualizer.tail())} />
      <view flexShrink={0} flexDirection={direction} onResize={(size) => setTrailing(along(size))}>
        {list.footer}
      </view>
    </>
  )
}
