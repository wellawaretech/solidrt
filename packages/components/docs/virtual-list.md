# VirtualList

A `<For>` in a `ScrollView` that mounts only the rows in and near the viewport, for a list of hundreds of rows or more. It takes the data and the row function of `<For>`, and it scrolls as `ScrollView` does. A row is as tall as its content: the list measures each row that it mounts. The rows on the screen stay in place when a row ahead of them is measured, resized, inserted or removed.

```tsx
import { Text, View, VirtualList } from "@solidrt/components"

;<VirtualList
  each={messages()}
  keyed={(message) => message.id}
  header={<Text>{`${messages().length} messages`}</Text>}
  fallback={<Text>No messages</Text>}
  layout={{ flex: 1 }}
>
  {(message, index) => (
    <View layout={{ padding: 12 }}>
      <Text>{`${index() + 1}. ${message().text}`}</Text>
    </View>
  )}
</VirtualList>
```

The list needs a size along its axis, as a `ScrollView` does: a height, or `flex: 1` in a parent that has a height.

**When to use it.** A `<For>` in a `ScrollView` mounts every row, and each row costs time and memory. With a thousand rows the time to the first frame is visible to the user. Use a `<For>` for a list that stays below a hundred rows. A `VirtualList` mounts the same few rows for any length of the data.

**The data and the rows.**

| Prop               | Signature                                    | Semantics                                                                                             |
| ------------------ | -------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| `each`             | `readonly T[] \| undefined \| null \| false` | The data. A store array works too: an insert, a removal or a replaced item in place updates the list. |
| `keyed`            | `true` (default)                             | A row is its item. `children` is `(item: T, index: () => number) => JSX`.                             |
|                    | `(item: T) => unknown`                       | A row is the key of its item. `children` is `(item: () => T, index: () => number) => JSX`.            |
|                    | `false`                                      | A row is its index. `children` is `(item: () => T, index: number) => JSX`.                            |
| `fallback`         | JSX                                          | Shows between the header and the footer while there are no rows.                                      |
| `header`, `footer` | JSX                                          | Scroll with the rows, ahead of the first row and behind the last row.                                 |

While `each` is an asynchronous value that loads, the list keeps the rows of the data before, and it scrolls through all of them.

A row that is the same in the next data keeps its nodes, its state and its size. Give each item a key of its own. The list keeps two items with the same key apart by their order. With `keyed={false}` an insert moves the items through the rows, and nothing shifts.

The list reads `keyed` and `children` one time for each row, when it mounts the row. Another `children` function applies to the rows that the list mounts after the change. Another `keyed` gives the rows other keys. A row whose key is the same stays. The list mounts all other rows again and measures them again, and the offset stays. A change to or from `keyed={false}` mounts all rows again.

**Sizes.** All sizes are in px along the axis of the list.

| Prop                | Signature                               | Semantics                                                                                     |
| ------------------- | --------------------------------------- | --------------------------------------------------------------------------------------------- |
| `horizontal`        | `boolean`                               | The rows are in a line and scroll sideways. The list reads it one time, at creation.          |
| `itemSize`          | `number \| ((index: number) => number)` | Known sizes. The rows get this size, and the list does not measure them.                      |
| `estimatedItemSize` | `number \| ((index: number) => number)` | The size of a row before its first measurement. The default is the mean of the measured rows. |
| `overscan`          | `number`                                | The list mounts the rows up to this distance outside the viewport. The default is 250.        |

A size must be a finite number above zero. The list calls a size function for each row when the data changes. It does not track what the function reads.

Leave `estimatedItemSize` out, or give a function that is near the real sizes. The list learns the mean from the first rows that it measures. The mean stays the same while the list moves. When the list is at rest and the mean of the measured rows is more than 10 % away, the list takes the new mean. The size of the scroll range changes then, and the rows on the screen stay in place.

When you take `itemSize` away, the list measures the rows from then on. The first row in the viewport stays in place.

A moving list mounts one row in a frame at each end, while half of the overscan is there. When less is there, it mounts all rows that are necessary. The list mounts the other rows 200 ms after the movement stops.

After a jump, the list mounts rows for the estimate and measures them. When they are smaller than the estimate, it mounts more rows in the same frame. The number of layout steps in a frame has a limit. A blank band can show for one frame when these three conditions are true: the overscan is 20 px or less, one frame scrolls by more than the overscan, and the new rows in each step are much smaller than the rows of the step before. Use the default overscan to prevent this.

**Handles and state.**

| Prop             | Signature                                    | Semantics                                             |
| ---------------- | -------------------------------------------- | ----------------------------------------------------- |
| `scrollRef`      | `(scroll: Scroll) => void`                   | The scroll handle, as on `ScrollView`.                |
| `virtualizerRef` | `(virtualizer: Virtualizer) => void`         | The virtualizer: see the table below.                 |
| `onScroll`       | `(offset: { x: number; y: number }) => void` | The painted offset, as on `ScrollView`.               |
| `initialState`   | `VirtualizerState`                           | Where the list starts: the `state()` of the last one. |

The props `ref`, `layout`, `style`, `transition`, `onTransitionEnd`, `pixelSnap` and the pointer handlers are those of `ScrollView`.

| Member of `Virtualizer` | Signature                                                                                                                              | Semantics                                                                                                             |
| ----------------------- | -------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `visible`               | `() => { start: number; end: number }`                                                                                                 | The rows that are in the viewport. `end` is not in the range. Reactive.                                               |
| `mounted`               | `() => { start: number; end: number }`                                                                                                 | The range of rows that are mounted for the offset. A row that stays only for the focus is not in the range. Reactive. |
| `size`                  | `() => number`                                                                                                                         | The size of all rows, measured or estimated. Reactive.                                                                |
| `rowBox`                | `(index: number) => { start: number; size: number; measured: boolean }`                                                                | The place of a row in the units of the scroll offset. Reactive.                                                       |
| `scrollToIndex`         | `(index: number, options?: { align?: "start" \| "center" \| "end" \| "nearest"; behavior?: "auto" \| "smooth" \| "instant" }) => void` | Scrolls to a row, mounted or not. `align` is `block` of the web's `scrollIntoView`; the default is `"nearest"`.       |
| `state`                 | `() => { offset: number; sizes: Map<unknown, number> }`                                                                                | A copy of the measured sizes and of the painted offset among them, for `initialState`.                                |

`visible`, `size` and `rowBox` give new sizes to their readers after the frame that measured the rows.

The `offset` of `state()` is for a list whose other rows have the mean of these sizes. Thus it can be different from `scroll.offset()`. The next list shows the same rows at the same place.

`scrollToIndex` throws a `TypeError` for an `align` that is not in the table. It throws a `RangeError` for an index that is not a whole number, zero or more. It keeps its row as the target until the scroll arrives. Thus the row lands in its place, whatever the rows on the way measure. A gesture or another scroll takes over.

To load more data near the end, or to follow new rows at the end, write the policy in an effect:

```tsx
let [list, setList] = createSignal<Virtualizer>()
createEffect(
  () => (list()?.visible().end ?? 0) > items().length - 20,
  (near) => {
    if (near) loadMore()
  },
)
<VirtualList each={items()} virtualizerRef={setList}>...</VirtualList>
```

To go back to a list screen, keep the state when the screen goes away and give it to the next list:

```tsx
let saved: VirtualizerState | undefined

function Messages() {
  let list!: Virtualizer
  onCleanup(() => (saved = list.state()))
  return (
    <VirtualList each={messages()} initialState={saved} virtualizerRef={(v) => (list = v)}>
      ...
    </VirtualList>
  )
}
```

**What a row must know.**

- A row unmounts when it is more than the overscan outside the viewport, and its local state goes with it. Keep state that must stay in the data.
- Put a `<Loading>` in a row that reads asynchronous data. Without it, a new row that waits holds back all changes of the rows: the list keeps the rows that it has. When the list scrolls past these rows, a blank band shows, and the console shows a warning one time. The list continues when the row is ready, or when the row is out of the viewport and the overscan again.
- The row that holds the focus stays mounted, with the row before it and the row after it, wherever the list scrolls. Thus a `TextInput` keeps its text, and focus navigation goes on from the focused row.
- A row pads itself. There is no gap prop and no separator prop.
- An enter animation of a row plays when the row mounts. Usually this is outside the viewport.
- A row that scrolls away has no exit that shows: an exit plays at the place that the row had in the content.
- A template string costs less than mixed text in a row: ``{`Row ${n}`}`` makes one text node, and `Row {n}` makes more.

**Limits.**

- With an overscan smaller than the default, one frame can scroll all rows in the viewport past the overscan. When the new rows are much smaller than their estimate, rows that left the viewport can come back into it.
- A fling that is clamped at an end can stop before that end, when the rows on the way are larger than their estimate. Another fling completes it. `scrollToIndex` and an instant scroll to the end always arrive.
- Layout positions are 32-bit numbers. In content longer than 2^24 px (about 260,000 rows of 64 px) they lose whole pixels.
- Many rows in sequence that measure zero can leave the viewport blank. Filter such items out of the data.

The virtualizer without the view is `createVirtualizer` in `@solidrt/core`, for a list with another skin.
