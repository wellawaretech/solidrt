import {
  callRef,
  createEffect,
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

type Data<T> = { items: readonly T[]; count: number }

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
// Any of them, for a component that hands its props on.
export function VirtualList<T>(props: VirtualListProps<T>): any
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
  // Written by onResize, in a layout round.
  let [leading, setLeading] = createSignal(0)
  let [trailing, setTrailing] = createSignal(0)

  // A new object for each change, that of a store's array in place too: of a
  // store the shape is tracked and the items are read as they are needed,
  // where reading them tracked would take a node for each item of the data.
  let data = createMemo<Data<T>>(() => {
    let items = list.each || []
    void (items as unknown as Record<symbol, unknown>)[$TRACK]
    return { items, count: untrack(() => items.length) }
  })
  // The data as the last change that landed has it: what the rows are made
  // from, also while the next one is loading.
  let [latest, setLatest] = createSignal<Data<T>>()
  let landed = () => latest() ?? data()
  createEffect(data, (now) => void setLatest(now))

  // The row that holds the focus stays, wherever the list is scrolled, with the
  // rows beside it: the focus navigation finds the next control from it.
  let wrappers = new Map<number, unknown>()
  // Told for each move of the focus, also from one control of a row to the next.
  let pinned = createMemo(
    () => {
      let node = focusedNode()
      let inRow = node === null ? undefined : getNodePath(node).find((id) => wrappers.has(id))
      return inRow === undefined ? undefined : wrappers.get(inRow)
    },
    { equals: false },
  )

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

  // The item of a row, where the row function takes it as an accessor: the row
  // can get another one. While the rows wait, its index is still that of the
  // data before, and a row that is about to go has none: both keep their item.
  let itemOf = (row: VirtualRow, first: T) => {
    let keyed = untrack(() => list.keyed) as false | ((item: T) => unknown)
    // In an object: an item can be a function.
    let item = createMemo((last: { item: T } = { item: first }) => {
      let { items, count } = landed()
      let { index } = row
      return untrack(() => {
        if (index >= count) return last
        let item = items[index]!
        if (Object.is(item, last.item)) return last
        return keyed && !Object.is(keyed(item), keyed(last.item)) ? last : { item }
      })
    })
    return () => item().item
  }

  let row = (row: VirtualRow) => {
    let { key } = row
    let child = untrack(() => list.children) as AnyRow
    let keyed = untrack(() => list.keyed)
    let index = () => row.index
    let first = untrack(() => landed().items[row.index] as T)
    // Made here, as in a <For>: what it throws is the boundary's.
    let content = child(
      keyed === undefined || keyed === true ? first : itemOf(row, first),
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
        marginLeft={horizontal ? row.gap : undefined}
        marginTop={horizontal ? undefined : row.gap}
        width={horizontal ? itemSize() : undefined}
        height={horizontal ? undefined : itemSize()}
      >
        {content}
      </view>
    )
  }

  // Until the first rows are there, also when they wait.
  let empty = createMemo(
    (was?: boolean) => landed().count === 0 || (was === true && virtualizer.rows().length === 0),
  )

  return (
    <>
      <view flexShrink={0} flexDirection={direction} onResize={(size) => setLeading(along(size))}>
        {list.header}
      </view>
      <Show when={empty()}>{list.fallback}</Show>
      <For each={virtualizer.rows()}>{row}</For>
      <view
        flexShrink={0}
        width={horizontal ? virtualizer.tail() : undefined}
        height={horizontal ? undefined : virtualizer.tail()}
      />
      <view flexShrink={0} flexDirection={direction} onResize={(size) => setTrailing(along(size))}>
        {list.footer}
      </view>
    </>
  )
}
