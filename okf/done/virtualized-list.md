---
title: A virtualized list for long scrolling content
description: A long list mounts a node tree for every row, because the only shape is a For in a ScrollView. The plan - first the runtime parts (the live scroll offset, a shift of a running scroll track, element resize and scroll events, post-layout rounds), then a headless virtualizer in core and a VirtualList in components that composes ScrollView; rows are measured and the offset is corrected in the frame that mounts them. Approved 2026-12-27; the components' Text gets cheaper to mount first.
created: 2026-12-27
completed: 2026-12-28
---

# A virtualized list for long scrolling content

Built on `lane/virtual-list`, approved by the maintainer on 2026-12-27. The
readings and the look are at the end of "Findings". What a fling still lacked
on the tablet was not in the list:
[frame-thread-on-fast-cores](../backlog/frame-thread-on-fast-cores.md).

## Problem

An app that shows a long list (messages, a log, search results, a file
tree) has one shape for it: a `<For>` inside a `<ScrollView>`. That mounts
every row, on screen or not.

Paint is not the problem.
[paint-viewport-culling](../done/paint-viewport-culling.md) skips the
subtrees outside the viewport (`alloy/src/rendertree/cull.rs`). What still
grows with the length of the list:

- the mount: the component run, the signals and one FFI write per prop, for
  each row, before the first frame of the screen;
- a full layout when something changes the width of every row;
- the memory of the nodes, the shaped text and the reactive graph.

None of the three is measured for a list. The gap is known: priority 5 in
[the August project review](../notes/project-review-2026-08.md), and "No
virtualized list" in `docs/guides/coming-from-react-native.md`.

## What the item had wrong

The backlog item was checked against the code. These points changed.

1. **Element tracks do not step before the frame's callbacks.** The item
   said that native motion steps before the callbacks, so that a read in a
   frame callback gives the value the frame draws. That holds for the
   spatial arena only (`frame::advance` in
   `flux/src/alloy_plugins/frame.rs`). The tracks of the render tree, and
   `scrollX`/`scrollY` is one of them, step in `tree::tick`, which
   `frame::draw` calls. That is inside `renderFrame()`: after `onFrame`,
   the reactive flush and `onBeforeRender`, and before the layout. A
   headless probe confirmed it: during a tween, a read in `onFrame` and in
   `onBeforeRender` gives the value of the frame before, and a read in
   `onLayout` gives the value of this frame. So the first entry of JS that
   can know the offset a frame draws is the post-layout entry.
2. **JS already runs in every frame of a scroll.** The item said that no JS
   runs per frame. The gestures do not, but `createScroll` registers an
   `onLayout` handler, and the runtime emits `postLayout` in every frame
   that rebuilds. The handler reads two boxes per scroller per frame. The
   list adds to a JS entry that exists; it does not open one.
3. **The hardest requirement was not named.** The item named the live offset
   and the shift of a running track. Both are small (see below). The hard
   part is the order measure, correct, lay out again, before the paint: a
   row that mounts in the post-layout flush is measured by the layout pass
   inside the paint, and no JS runs between that pass and the paint.
4. **A write of the same destination restarts a tween.**
   `Transitions::retarget` restarts a tween on every write, also when the
   written value is the destination the track already has. A shift
   operation alone is not enough: the offset signal that follows the shift
   writes the prop again and restarts the fling.
5. **The range event is not built.** The item recommended a native event
   that fires when the offset leaves a range the list set. The plan uses
   the standard shape (a scroll event per frame in which the offset
   changed), which a scrollbar and a collapsing header need too. A
   reactive live offset is not built either: it would cost a flush per
   frame for every scroller.
6. **`<Repeat>` against `<For>` is not a choice.** One keyed `<For>` over
   the mounted rows gives the three key modes of `<For>` (identity, a key
   function, index).
7. **Missing requirements**: a header and a footer that scroll with the
   rows; the neighbours of the focused row (focus navigation walks over
   mounted rows only); a state the router can keep; a bound on the mounted
   rows when rows measure zero; the limit of 32-bit layout coordinates;
   `createScroll` measures with transformed boxes.
8. **The probe is two probes.** What a `<For>` of 10,000 rows costs gives
   the number for the docs. It decides no mechanism. What one row costs to
   mount decides one: node reuse. Only the second must be read before the
   approval; one probe app takes both.

## Done looks like

- `VirtualList` in `@solidrt/components` takes the data and a row function,
  and mounts only the rows near the viewport. The mount time and the node
  count do not grow with the length of the data.
- Rows can have different sizes that the app does not know in advance. An
  app that does know them says so (`itemSize`), and then no row is
  measured.
- The first visible row does not move when a row before it is measured,
  inserted, removed or resized. This holds in every frame, also during a
  wheel spring and a fling, and the motion keeps its velocity.
- No blank area during a wheel burst, a drag, a fling or a jump: the rows
  a frame needs are mounted and measured in that frame. A fast scroll
  costs frame time, not a blank area. `overscan` is the knob for how far
  beyond the viewport rows are mounted.
- `scrollToIndex` works for a row that was never mounted, and lands on the
  row also when the rows on the way have other sizes than estimated.
- An app can read which rows are mounted and which are visible. "Load more
  near the end" is written against that.
- Vertical and horizontal, as `ScrollView`. The gestures are
  `ScrollView`'s own code, not a copy.
- Focus navigation (a TV remote, Tab) walks past the edge of the window.
  The focused row and its neighbours stay mounted when they scroll away.
- The React Native guide, the core and components AGENTS files and the
  docs describe it. An example shows it with 10,000 rows and moves on its
  own.
- Release measurements against the probe's figures.

## The hardest requirement

**A row's real size is known only after a layout pass, and the correction
must be in the paint of the same frame.**

The frame today, read in `lattice/src/plugins/draw.rs`,
`flux/src/alloy_plugins/frame.rs` and `packages/core/src/window.ts`:

| Step | Where | What |
|---|---|---|
| 1 | `frame::advance` | Stamps the clock. Steps the spatial arena. |
| 2 | `runFrame` | `onFrame` callbacks, reactive flush, `startTransitions`, `onBeforeRender`, flush, publish. |
| 3 | `frame::draw`, `tree::tick` | Steps the element tracks: the scroll offset of this frame exists from here. Emits `transitionEnd`. |
| 4 | `Build::layout` | Layout pass 1. |
| 5 | `postLayout` | `onLayout` handlers, reactive flush, publish. |
| 6 | `Build::paint` | Layout pass 2 (absorbs the writes of step 5), then the paint walk. |

The list learns the offset in step 5 and mounts rows in the flush of step
5. Pass 2 gives them their size. Then the frame paints. A row that enters
before the first visible row with a size other than its estimate moves the
visible rows by the difference in this frame. The correction can only come
in step 5 of the next frame. That is a jump of one frame for every row that
enters from above.

### The mechanism: post-layout rounds

Steps 4 and 5 become a loop with a bound:

```
layout
round = 0
loop:
  observations = sizes and scroll offsets that differ from the last report
  stop when round > 0, the layout did not run again and there are none
  stop when round == POST_LAYOUT_ROUNDS   (they stay pending; a frame is requested)
  deliver the observations as events, then postLayout (handlers, flush, publish)
  round += 1
  layout again when the handlers made the layout dirty
paint
```

Round 1 is what every frame has today. A later round runs only when a
handler changed the layout or an observed value changed. The list uses the
rounds as follows:

| Round | Input | What the list does |
|---|---|---|
| 1 | scroll event: the offset of this frame | computes the rows to mount; the flush mounts them |
| 2 | resize events: the sizes of the new rows | stores the sizes; shifts the scroll offset by the change before the first visible row; mounts more rows when the estimate was too large |
| 3 | scroll event of the shift; sizes of rows from round 2 | nothing, or one more correction |

The paint then shows mounted, measured and corrected rows.

Prior art, all the same shape (measure, correct, lay out again, before the
paint, with a bound):

- The web platform: `ResizeObserver` delivers after layout and before
  paint, and the browser runs layout again, in a loop bounded by depth.
- Flutter: a sliver reports `scrollOffsetCorrection` during layout, the
  viewport runs the layout again (bounded), and `ScrollPosition.correctBy`
  changes the offset without a notification.
- FlashList 2: measures in a layout effect and corrects before the paint.
- TanStack Virtual: measures with `ResizeObserver` and adjusts the scroll
  offset for an item before the scroll offset. It skips the adjustment
  during a smooth scroll, because the browser gives it no shift of a
  running animation. That is the gap the shift below closes.

`POST_LAYOUT_ROUNDS` is 4: mount, measure, the correction of a changed
estimate, and one round of slack for a list inside a row. It is a private
ceiling in lattice with an observable: the frame record carries the round
count, `/stats` shows it, and a frame that stops at the bound logs one
rate-limited warning. Work that is left continues in the next frame.

### The shift of a running track

A correction moves the content and the offset together by `d`. The track in
flight keeps its curve: its present value, its start (a tween's `from`, a
spring's position) and its destination move by `d`; elapsed time and
velocity stay. A held (delayed) write moves its destination too. Prior
art: Chrome's compositor, `ScrollOffsetAnimationCurve::ApplyAdjustment`,
adds the adjustment to the initial and the target value.

The offset signal in JS then holds the new destination, and its prop write
follows in the same flush. So that this write does not restart the track,
a write that equals the destination of the running track leaves the track
as it is. That is what CSS does: a declaration that does not change the
value starts no transition. The shift returns the new destination from the
runtime, so the value JS writes back is bit-equal.

### Each kind of motion

All four go the same way: the list derives the rows from the scroll event
only. There is no second path for writes that JS made itself.

| Motion | Where the offset of the frame comes from | Round 1 | Shift |
|---|---|---|---|
| Drag | the pan handler writes it; the flush of step 2 applies it without a transition | scroll event with the written value | the value moves; the next pan delta is relative, so the finger keeps its row |
| Wheel spring | `tree::tick` steps the spring | scroll event with the stepped value | position and destination move, velocity stays |
| Fling | `tree::tick` steps the tween | scroll event with the stepped value | `from` and destination move, elapsed time stays |
| Instant write, `scrollToIndex` | the flush of step 2, or of a round | scroll event with the written value | the value moves |

A finger that lands on a moving list reads the offset with the new
`getScrollOffset` (step 3 of the last frame, which is what the user sees)
instead of the two bounding boxes `hold` reads today.

Rejected:

- **Native scroll anchoring (CSS `overflow-anchor`) in the layout pass.**
  It corrects without JS, also in pass 2. But the runtime then changes a
  value that JS owns, the anchor is picked by a heuristic, and the list
  still needs every size for its own table. Two owners of one offset.
- **Step the element tracks before the frame's JS, as the spatial arena
  does.** Rows would mount before pass 1. It changes the write order of
  every transition in every app, and the list would need a frame callback
  in every frame of a scroll. Not needed once the rounds exist.
- **Absolute row positions from JS (TanStack's shape).** A wrong estimate
  then overlaps rows instead of moving them, and the fix is one frame
  late: visible when a row first shows inside the viewport (a fast fling,
  a jump).
- **Polling the box of every mounted row in `onLayout`.** One FFI read per
  mounted row per frame, also in frames where nothing changed.

## Public API

### core: elements

| Prop | On | Signature | Semantics |
|---|---|---|---|
| `onResize` | every laid-out element | `(event: BoxResizeEvent) => void` | Fires after a layout pass gave the element another layout box size, the first layout included. `BoxResizeEvent` is `{ width: number; height: number }` in `getLayoutBox` units. Delivered before the `onLayout` handlers of that pass; a write made in the handler is in this frame. |
| `onScroll` | `<view>` | `(event: ScrollOffset) => void` | Fires in a frame in which the offset the view is painted at changed: a step of a transition, a write, a shift. The value is the painted offset, not the destination. Delivered as `onResize` is. |

Deviations from the web: an element prop and not an observer object, as
the other element events here; `onScroll` carries the offset (React
Native's `contentOffset`). The name `onResize` is also the name of the
window function `onResize(fn)`, as `onPointerMove` is both a function and a
prop.

### core: functions

| Function | Signature | Semantics |
|---|---|---|
| `getScrollOffset` | `(node: { id: number }) => ScrollOffset \| null` | The scroll offset the view is painted at now. Under a transition it is the animated value. A snapshot read, as `getLayoutBox`. In a frame callback it is the value of the last frame; in `onLayout` and `onScroll` it is the value of this frame. `null` for a node that is gone or is not a view. |

`onLayout(fn)` keeps its signature. Its contract changes: after the
handlers' writes the layout runs again and the handlers run again, up to
`POST_LAYOUT_ROUNDS` rounds in a frame. Today: one extra pass, and the
handlers do not see its result.

### core: `Scroll` (from `createScroll`)

| Member | Signature | Semantics |
|---|---|---|
| `position` | `() => ScrollOffset` | Where the content is drawn now (`getScrollOffset` of the viewport). Differs from `offset()` while the skin's motion runs. A snapshot, not reactive. |
| `viewportSize` | `() => { width: number; height: number }` | The viewport's size, reactive, refreshed in every layout round. |
| `shiftBy` | `(delta: { x?: number; y?: number }) => void` | Moves the offset and any motion in flight by the delta, velocity kept. For a correction when content before the viewport changed size. Does not change `behavior()`. Only the destination stops at 0: motion that a shift moves past the start is painted there until it arrives. |

`createScroll` measures with `getLayoutBox` instead of `getBoundingBox`, so
that the range is in the units of the offset also under a scale or a
`designSize` fit.

### core: the headless virtualizer

```ts
function createVirtualizer(scroll: Scroll, options: VirtualizerOptions): Virtualizer

type VirtualizerOptions = {
  count: () => number
  /** The identity of a row. Default: the index. Keys must be unique. */
  key?: (index: number) => unknown
  axis?: "vertical" | "horizontal"            // default "vertical"
  /** Known sizes: the rows get this size and are not measured. */
  size?: number | ((index: number) => number)
  /** Unknown sizes: the size of a row before its first measurement.
   *  Default: the mean of the measured rows. */
  estimatedSize?: number | ((index: number) => number)
  /** How far beyond the viewport rows are mounted, px. Default 250. */
  overscan?: () => number
  /** The key of a row that stays mounted, with the row before and after. */
  pinned?: () => unknown
  /** The extent before row 0 and after the last row (a header, a footer). */
  leading?: () => number
  trailing?: () => number
  initialState?: VirtualizerState
}

type IndexRange = { start: number; end: number }     // end is exclusive
// The same object while the row is mounted; index and gap are reactive.
type VirtualRow = { readonly key: unknown; readonly index: number; readonly gap: number }
type VirtualizerState = { offset: number; sizes: Map<unknown, number> }
type ScrollToIndexOptions = {
  align?: "start" | "center" | "end" | "nearest"     // default "nearest"
  behavior?: ScrollBehavior
}

type Virtualizer = {
  /** The mounted rows in order; `gap` is the space before the row that the
   *  rows not mounted take. Reactive. */
  rows(): readonly VirtualRow[]
  /** The space after the last mounted row. Reactive. */
  tail(): number
  /** The window of mounted rows, pinned rows aside. Reactive. */
  mounted(): IndexRange
  /** The rows that intersect the viewport. Reactive. */
  visible(): IndexRange
  /** The size of all rows, measured or estimated. Reactive. */
  size(): number
  /** Position and size of a row; `measured` is false for an estimate. */
  rowBox(index: number): { start: number; size: number; measured: boolean }
  scrollToIndex(index: number, options?: ScrollToIndexOptions): void
  /** A copy of the offset and the known sizes, to mount the list again
   *  where it was (`initialState`). */
  state(): VirtualizerState
  /** The skin reports the scroll event and each row's resize event. */
  scrolled(offset: ScrollOffset): void
  resized(key: unknown, size: number): void
}
```

Semantics:

- **Sizes** are kept per key. The last known size of a row is its estimate
  when it is not mounted, and every mount measures again. So a width
  change needs no invalidation: the mounted rows report their new sizes in
  the same round, and the others report when they mount. This is what CSS
  `contain-intrinsic-size: auto` does for `content-visibility: auto`.
- **The anchor** is the first row whose end is past the painted offset among
  the rows of the window that were mounted and laid out in an earlier frame. A
  row kept mounted outside the window (focus) does not count. When no such row
  is past the offset (a frame that moved past every row of the window, in
  either direction), the anchor is the first row whose end is past the offset.
  A size change of a row before the anchor, an insert or a removal before it,
  shifts the offset by the change (`scroll.shiftBy`). A change of the anchor
  or after it shifts nothing.
  This is the rule of CSS `overflow-anchor`, with the anchor picked by index
  and not by a heuristic. A row that this frame mounted cannot be the
  anchor: the user has not seen it, and it stands between the offset and the
  rows that the user looks at when a frame moves further than the overscan
  (see "Decided during the work").
- **`scrollToIndex`** writes the offset from the table. While its motion
  runs, the target is kept as index and alignment, and a size change aims
  the motion again with an ordinary write: a spring keeps its velocity, a
  tween starts again from where it is. A gesture or another scroll write
  drops the target. TanStack Virtual reconciles an index target the same
  way. `align` takes the values of the web's `scrollIntoView` `block`.
- **Bounds**: the table holds at most one size per item. The window holds
  at most `(viewport + 2 * overscan)` rows, one per pixel, so rows that
  measure zero cannot mount the whole data. `size` and `estimatedSize`
  must be finite and above zero; another value throws.
- The pure part (prefix sums over a Fenwick tree, the window, the anchor
  and its correction, the rebuild on a data change) is a module without
  runtime imports, tested on the `flux` binary without a window.

### components

```ts
interface VirtualListProps<T> extends InputProps, TransitionProps<...> {   // the transition props of ScrollView
  /** The data and the row function, as <For>: `each`, `keyed`, `fallback`
   *  and the three child signatures of <For>. */
  each: readonly T[] | undefined | null | false
  keyed?: true | false | ((item: T) => unknown)
  children: (item, index) => JSX
  fallback?: any
  /** Scroll with the rows, before the first and after the last. */
  header?: any
  footer?: any
  horizontal?: boolean
  itemSize?: number | ((index: number) => number)
  estimatedItemSize?: number | ((index: number) => number)
  overscan?: number
  initialState?: VirtualizerState
  ref?: (node: { id: number }) => void
  layout?: LayoutProps
  style?: StyleProps
  scrollRef?: (scroll: Scroll) => void
  virtualizerRef?: (virtualizer: Virtualizer) => void
  onScroll?: (offset: ScrollOffset) => void
}
```

`ScrollView` gets `onScroll?: (offset: ScrollOffset) => void`, the
viewport's event.

Deviations and their reasons:

| Prior art | Here | Reason |
|---|---|---|
| `FlatList` `data`, `renderItem`, `keyExtractor` | `each`, `keyed`, children | The list is a `<For>` that mounts a window. One concept, one interface. |
| The name `FlatList` | `VirtualList` | A standard name keeps the standard's contract, and this is not React Native's. `List` does not say what differs from a `<For>`. |
| `getItemLayout`, Flutter `itemExtent` | `itemSize` | One prop for a constant and a function. |
| TanStack `estimateSize` required; FlashList 2 has none | `estimatedItemSize` optional | Default is the mean of the measured rows. A seed constant holds only inside the first frame's rounds. |
| `overscan` in items (TanStack), in viewports (`windowSize`) | px (Flutter `cacheExtent`, default 250) | Rows have different sizes; a distance says what is mounted. |
| `onEndReached`, `onViewableItemsChanged` | `visible()` and `mounted()` | An app writes the policy in an effect, as scroll policies are written against `range()`. |
| `maintainVisibleContentPosition`, TanStack `anchorTo`, `followOnAppend` | The anchor rule is always on. "Stay at the end" is a policy against `scroll.range()` | The rounds put a policy's write in the same frame. |
| `ItemSeparatorComponent`, `gap` | none | A row pads itself. |
| `inverted`, columns, sticky headers | not in this item | The table is one-dimensional and `pinned` keeps a row mounted; neither rules them out. |
| Node reuse (FlashList) | not built | It leaks the state of one row into another, and the probe showed that it does not meet the threshold either (see "Findings"). |

### alloy, flux, lattice

| Crate | Addition |
|---|---|
| alloy (`rendertree`) | `Transitions::shift(node, prop, delta, floor) -> Option<f32>`; `RenderTree::shift_scroll(id, delta) -> Option<Vector>`; `RenderTree::scroll_offset(id) -> Option<Vector>`; `Transitions::already_headed`, by which a write equal to the running destination returns without a change; `EventInterest::RESIZE` and `SCROLL`; `RenderTree::observations() -> Vec<Observation>` and `report_observation(&Observation) -> bool` (`Observation::Resize { node, size }`, `Observation::Scroll { node, offset }`), computed over the observed nodes only; `RenderTree::layout_dirty() -> bool`; `FrameBuilder::carry_over()` and `PendingFrame::resume()`; `RenderTree::start_enters()`, for the paint pass. Native types only. |
| flux (`alloy_plugins/tree.rs`) | `getScrollOffset(id)`, `shiftScroll(id, dx, dy)` and the two interest bits in `sol:tree` (`packages/flux-types/gui/rendertree.d.ts`); `deliver_observations(ctx)`, which emits the bus events `nodeResize` and `nodeScroll`. Marshalling only. |
| lattice (`plugins/draw.rs`) | The round loop, `POST_LAYOUT_ROUNDS`, the round count in the frame record and `/stats`, the warning. |

No GPU work: no new pass, target or shader, so no entry of
`okf/notes/gpu-driver-faults.md` applies. No OS code: nothing goes to ore.

## Placement

| Thing | Where | Placement question |
|---|---|---|
| Shift, equal-destination rule, offset read, observations, layout-dirty | alloy `rendertree` | 3: the scene; facts and their execution. No JavaScript. |
| `getScrollOffset`, `shiftScroll`, event emit | flux `alloy_plugins` | 1: converts values. |
| Rounds and their bound | lattice | 5: a policy over alloy's facts, in the host's frame sequence. |
| `onResize`, `onScroll` dispatch, `getScrollOffset`, `Scroll` additions | `packages/core` | core's elements and scroll primitive. |
| `virtualizer-table.ts` (pure), `virtualizer.ts` (`createVirtualizer`) | `packages/core` | Shared logic lives in core, beside `createScroll`. |
| `VirtualList`, `ScrollView` `onScroll` | `packages/components` | The skin. |

## How the cases are handled

| Case | Handling |
|---|---|
| Sharing `ScrollView`'s gestures | `VirtualList` renders a `<ScrollView>` and passes the rows as its children. It needs `scrollRef` (there), `onScroll` (new) and `Scroll.viewportSize()` (new). No code of `ScrollView` is copied or moved. |
| Layout of the rows | In flow: each row is in a wrapper `<view>` with `onResize` (as `FlatList`'s cell). The space of rows not mounted is the leading margin of the next mounted row's wrapper, and a spacer after the last mounted row. Flow layout never overlaps rows. |
| Row identity, an insert above | The rows are one keyed `<For>` over `rows()`. With the default (identity) or a key function, a row keeps its nodes and state, its size stays with its key, and the anchor rule shifts the offset by the size of what came in before the anchor. With `keyed={false}` a row belongs to its index, as in `<For>`, and nothing shifts. |
| Focus | `pinned` is the row that holds `focusedNode()`. It and its two neighbours stay mounted, so `createFocusNav` finds the next row from a focused row that scrolled away, and Tab reaches it. Overscan mounts the row past the viewport edge, `revealInScrollViews` scrolls, the window follows. `focus-nav.ts` needs no change. A `TextInput` in a row keeps its text while it is scrolled away. |
| Data shrinks | The table is rebuilt by key. The anchor rule shifts for what left before the anchor. `createScroll` clamps the offset to the new range with the viewport's motion, as today. When no row in view is left and the list ends before their place, the list is at its end in the same frame. |
| Data replaced | No key survives, so nothing shifts; the offset stays, clamped. An app that wants the top calls `scrollTo({ y: 0 })`. |
| Empty list | `fallback` shows in the content, as `<For>`. No rows, size 0. |
| Width change | Every mounted row reports its new size in the round; one shift keeps the anchor. Unmounted rows keep the old size as estimate. |
| Horizontal | `horizontal` picks the axis, as `ScrollView` (set at creation). Sizes are widths. |
| Nested scrollers | Each list is its own `ScrollView`; the pan recognizers already share by axis. A list in a row of another list needs up to two more rounds in the frame it mounts; past the bound it finishes in the next frame. A list as tall as its content inside a `ScrollView` is not virtualized by the outer scroller: the list is the scroller. Its `header` and `footer` are how other content scrolls with it. |
| Zero-height rows | Allowed. The window bound holds. More than a window of zero rows in a row is a documented limit: filter them out of the data. |
| The view resizes | `viewportSize()` changes in the round; the window follows in the same frame. |
| Very long content | Layout coordinates are 32-bit. Past 2^24 px (about 260,000 rows of 64 px) positions lose whole pixels, for any content. Documented as a limit of the layout engine; the list does not rebase its coordinates. |
| Back to a list screen | `virtualizer.state()` and `initialState` carry the offset and the sizes. [router-per-entry-retention](../backlog/router-per-entry-retention.md) only has to store the value. |

## Steps

Two stages on the lane branch. Stage A is the runtime; it is reviewed
before stage B builds on it. One commit per step.

Every test below is proven able to fail: the implementer breaks the named
behaviour, sees the test fail, and restores it.

**A0. A cheaper `Text`.** Profile what a components `Text` costs to mount
against a raw `<text>`, and remove what is not needed, with no change to its
props or its behaviour. No node reuse (see the answers, point 4).
Tests: the existing `Text` tests, and one for each behaviour the change
could lose. Release measurement before and after with
`list-cost-probe-kinds.tsx`, on the desktop and the tablet.

**A1. The live offset.** `RenderTree::scroll_offset`, `getScrollOffset`,
`Scroll.position()`, `Scroll.viewportSize()`. `ScrollView`'s `hold` uses
`position()`. `createScroll` measures with `getLayoutBox`.
Tests: an app test pins the frame order (in a tween, `onFrame` reads the
last frame's offset and `onLayout` this frame's); a finger on a moving
list under `scale={2}` holds within half a pixel. Break: read `offset()`
in `hold`.

**A2. The shift.** `Transitions::shift`, the equal-destination rule,
`RenderTree::shift_scroll`, `shiftScroll`, `Scroll.shiftBy`.
Tests: alloy unit tests (after a shift by `d` at any time, every later
value of a tween and of a spring equals the unshifted run plus `d`; a held
write moves; an equal write leaves `elapsed_ms`); an app test (a fling and
a wheel spring shifted mid-flight give the unshifted run plus `d` in each
frame, and one `onTransitionEnd`). Break: drop the equal-destination rule;
the fling test shows a restart.

**A3. Observations and rounds.** `EventInterest` bits,
`take_observations`, `layout_dirty`, the bus events, `onResize`,
`onScroll`, the loop in lattice, the stat and the warning, `ScrollView`
`onScroll`. Read every `onLayout` user in `packages/`, `apps/` and `examples/`
(19 call sites outside the tests) for a handler that must not run twice in
a frame.
Tests: `onResize` fires at the first layout and on a change, not on a
move; a chain of three dependent sizes lands in one frame; a handler that
dirties the layout forever stops at the bound, the frame paints, the stat
counts it; `onScroll` during a tween carries this frame's offset. Break:
set the bound to 1; the chain test needs three frames.
Release measurement before and after: a `ScrollView` of 200 rows under a
fling and under a drag, and a screen whose `onLayout` handler writes a
size in every frame (the case that now runs its handlers twice).

**B1. The table.** `virtualizer-table.ts`. Flux tests: prefix sums against
a plain loop over random updates; the window for an offset; the anchor
correction for a change before, at and after the anchor; the anchor of an
offset with rows of this frame past it (the first row laid out before, not
the first row; break: drop that condition), with only a row outside the
window past it, and with no other row past it; a rebuild after an insert, a
removal and a replace; zero sizes and the bound; invalid sizes throw.
A row ends past the offset when `Math.fround` of its end is greater than the
offset. `scrollToIndex` keeps its target by index as well: an app that calls
`scrollTo({ y: rowBox(i).start })` itself has no index, so only the compare
covers it. Evidence: a jump to `top(1000)` at an estimate of 41.37 painted row
1000 at -8.4, because the 64-bit sum and the 32-bit offset disagreed about
which row ends past the offset. Test: a jump to the start of a row at a
fractional estimate leaves that row at 0 when the rows get their sizes (break:
compare in 64 bits).

**B2. The virtualizer and the list.** `createVirtualizer`, `VirtualList`.
App tests, one per row of "How the cases are handled", and:
- 10,000 rows mount in the first frame with a node count that 100 rows
  also give;
- in every frame of a drag, a wheel burst, a fling and an instant jump,
  the mounted rows cover the viewport (break: derive the window from
  `offset()`; the fling shows a gap);
- two runs of one motion, one with exact estimates and one with wrong ones:
  every row on the screen in two frames in a row moves by what the motion
  moved, in every frame. The motions are a wheel burst, a fling, a drag, an
  instant scroll of nearly a viewport and a smooth one of several, each
  upward and downward: the rows that turn out to have another size mount
  before the offset in one direction and after it in the other. Two frames
  with no row in common have nothing to compare, so the test also checks that
  every motion had frames to compare (breaks: skip the shift; take a row of this
  frame as the anchor, which fails the last two by up to 84 px);
- `scrollToIndex` to row 9,000 with each alignment lands on it within half
  a pixel, instant and animated.

**B3. Focus.** The pin. Tests in `focus-nav.test.tsx`: a held "down" walks
300 rows; Tab leaves the last focusable of a row for the next row; focus a
row, wheel away, press "down", and the row after the focused one takes
focus; a `TextInput` keeps its text and focus when scrolled away.

**B4. Docs and example.** See below.

**B5. Measurements and the look.** See below.

## Docs to update

- `packages/core/src/types.d.ts`, `packages/flux-types/gui/rendertree.d.ts`.
- `packages/core/AGENTS.md`: `onResize`, `onScroll`, `getScrollOffset`, the
  `onLayout` rounds, the `Scroll` members, the virtualizer.
  `packages/core/agents/performance.md`: long lists.
- The list's page also has the two limits of "Decided during the work": the
  constant estimate and the clamped fling.
- `packages/components/AGENTS.md` and `docs/virtual-list.md`,
  `docs/scroll-view.md` (`onScroll`); the generated README.
- `docs/guides/coming-from-react-native.md`: the `FlatList` row and the
  "No virtualized list" line, with the number from the probe.
- `packages/cli/agents/debugging.md`: the round count in `/stats`, and the
  sentence on windowing.
- `okf/design/frame-timing.md`: the rounds in the frame's order.
- `packages/components/examples/virtual-list.tsx`: 10,000 rows of mixed
  heights; it scrolls on its own (a glide over some screens, a jump to an
  index, an insert above; a touch ends the tour) and shows `mounted()` and
  `visible()`.

## Measurements

Release builds only. Desktop, the tablet and the TV.

| Reading | Against |
|---|---|
| First frame, node count and memory of `VirtualList` with 100, 1,000 and 10,000 rows | the probe's `rows` figures |
| Relayout after a width change | the probe's `width` figure |
| Frames during a fling and a wheel burst: critical path p50, p95, missed presents, rounds per frame | the same on the plain `<For>` |
| The frame of a jump to an unmounted index | the frame budget |
| Step A3, before and after | see A3 |

After the picture check, one look by the maintainer on the tablet: a fling
up through unmeasured rows of mixed heights. What to look for: a row that
jumps, a blank band at an edge.

If the frames with a row change spend more in the second layout pass than
the mount itself, the list may mount for a written (not animated) offset in
the flush before pass 1. That is a second path for the same result; it is
added only on that reading, in this item.

## Probes before the approval

The probes are in the lane's scratch directory
(`../virtual-list-scratch/probe/`).

**Frame order (done).** `frame-order.test.tsx`, an app test on the headless
dev client. Reading: during a 200 ms linear tween to 400, frame 5 reads
66.67 in `onFrame` and `onBeforeRender` and 100 in `onLayout`. It decided
point 1 of "What the item had wrong". Step A1 keeps it as a test.

**The cost of a row (done on the desktop and the tablet).** `list-cost-probe.tsx`: copy it to the root
of a checkout and run `bun run sol run list-cost-probe.tsx --project
--port 34899` on a release client, on the desktop, the tablet and the TV.
Its commands, through `POST /debug?name=<cmd>`:

| Command | Body | Reading |
|---|---|---|
| `rows` | `{"count": 100}`, then 1000, then 10000 | `mountJsMs` in the answer; then `/stats?frames=1` for the frame's `layoutMs` and `paintMs`, `nodes` and `memBytes` |
| `width` | `{"inset": 40}` | `/stats?frames=1`: `layoutMs` of a full relayout |
| `idle` | none | unmounts; read `memBytes` again |
| `window` | `{"size": 24, "step": 2, "frames": 120}`, then `step` 8 and 24 | `jsMsPerRow` and `worstMoveJsMs` in the answer; `/stats?frames=120` for the frames |

A drag at speed on the mounted 10,000 rows (`POST /input`) gives the frames
of a fling on the plain list.

What the reading decides:

- `rows` and `width` give the number of rows from which an app needs the
  list. It goes in the docs. It decides no mechanism.
- `window` decides node reuse. A fling of 8,000 px/s over rows of 64 px
  brings in two rows per frame. If two rows (the JS of the move plus the
  rise of `layoutMs` and `paintMs` over a frame without a move) take at
  most a quarter of the frame period on the tablet and on the TV, rows
  mount and unmount by key, as planned. If they take more, the plan gets a
  reuse mode (rows as slots that take another item) before the approval.
- `step` 24 is a jump or a fast animated scroll: a whole window per frame.
  Its reading is the documented cost of that frame.

## Decisions

Chosen, and what was rejected:

1. Post-layout rounds with a bound of 4. Rejected: native scroll
   anchoring, stepping tracks before the frame's JS, absolute row
   positions, a correction one frame late.
2. A shift of the running track, with the destination returned. Rejected:
   a write (restarts a tween), skipping the correction during motion
   (TanStack).
3. A write equal to the running destination keeps the track. This changes
   every transition: today such a write restarts a tween. Rejected: a
   flag on the write.
4. `onResize` and `onScroll` as element events over one observation pass.
   Rejected: polling boxes, a native range event, a reactive live offset.
5. One path from the scroll event to the rows. Rejected for now: a second
   path for written offsets (see "Measurements").
6. `VirtualList` composes `ScrollView`. Rejected: an option on
   `ScrollView`, a copy of its gestures, a shared internal module.
7. The API of `<For>` (`each`, `keyed`, children, `fallback`). Rejected:
   `data`/`renderItem`, a `<Repeat>` over a range.
8. Rows in flow with spacers and margins. Rejected: absolute positions.
9. Last known size as the estimate, measured on every mount. Rejected: a
   cache invalidation on a width change.
10. The anchor is the first row whose end is past the painted offset among
    the rows of the window that were mounted and laid out in an earlier frame.
    A row kept mounted outside the window (focus) does not count. When no such
    row is past the offset (a frame that moved past every row of the window,
    in either direction), the anchor is the first row whose end is past the
    offset. Always on. Rejected: the first visible row whether it was seen or
    not, an opt-in prop, an anchor at the end as a mode.
11. Focus keeps the focused row and its neighbours mounted. Rejected: a
    change to `focus-nav.ts`.
12. `overscan` in px, default 250. `estimatedItemSize` optional; the default
    (the mean of the measured rows) is better than a constant that is far
    off, and the docs say so.
13. `header`, `footer`, `state()` and `initialState` are in. Node reuse,
    columns, sticky headers, `inverted` and separators are out.
14. `createScroll` measures layout boxes. A fix beside the change.
15. The 2^24 px limit is documented, not worked around.

## Answers of the maintainer

All five recommendations were accepted on 2026-12-27.

1. **The name `onResize` for the element event.** The window function has
   the same name with another payload. Recommendation: keep `onResize`,
   with the payload type `BoxResizeEvent`; `onPointerMove` is the
   precedent. The other candidate is `onBoxResize`.
2. **Decision 3 changes a visible behaviour of every app**: a prop written
   again with the value it already animates to no longer restarts a tween.
   Recommendation: yes; it is CSS's rule and nothing in the tree relies on
   the restart as far as the code shows. The transition tests say for sure
   in step A2.
3. **The `onLayout` contract changes**: handlers can run up to four times
   in a frame. Recommendation: yes.
4. **What to do about the cost of a row.** The threshold (a quarter of the
   frame period for two rows) was read on the tablet. Rows that mount fail
   it, and reused rows fail it too; most of the cost is the components'
   `Text` (see "Findings"). Recommendation: no node reuse. Make `Text`
   cheaper to mount, as the first step of this lane, with a reading before
   and after. `lane/components` changes `text.tsx` too and is not merged.
5. **Two stages in one lane**, the runtime parts reviewed first.
   Recommendation: yes. Stage A is of use without the list.

## Findings

Appended during the work.

- **The cost of a row, read 2026-12-27, before `lane/components` was merged
  and before step A0** (both changed `Text`), on release clients with the
  production bundle, cadence hold off. A window of 24 rows moves by two rows
  per frame and the scroll offset follows it, so the new rows are painted
  (in the first form of the probe they were off screen, and paint skipped
  them). Medians of 60 frames, two runs, in ms:

  | Row | Tablet, JS of the move | Tablet, whole frame | Desktop, JS | Desktop, frame |
  |---|---|---|---|---|
  | none moves (baseline) | 0.7 to 0.8 | 2.5 to 3.1 | 0.05 | 0.14 |
  | mounts, two `Text` | 25 to 26 | 31 | 1.2 | 1.5 |
  | reused, two `Text` | 8 | 15 | 0.5 | 0.8 |
  | mounts, two raw `<text>` | 7 to 8.5 | 13 to 17 | 0.45 | 0.7 |

  The limit of the rule is 4.2 ms at 60 Hz. Two `Text` are about two thirds
  of what a row costs to mount. A row of core elements mounts for what a
  reused row costs to update. Why `Text` costs this is in the step A0
  findings below. The development bundle is about 15 percent slower
  and gives the same order.
- **Step A0: why a `Text` costs what it does**, on main with
  `lane/components` in it. A synchronous mount of 20 texts per variant, one
  part taken out at a time, production bundle, release clients, medians in
  ms per text. The parts are of a `Text` with one hole in its children
  (`row {n}`), which is what the row probe mounts; they were measured one by
  one, so they do not add up exactly.

  | Part | Tablet | Desktop | Share |
  |---|---|---|---|
  | The whole `Text` | 0.68 | 0.157 | |
  | Raw `<text>`, same children (its own hole included), two static props | 0.18 | 0.038 | 26 % |
  | The wrapper view with its 19 forwarded props and the memo for the layout | 0.19 | 0.046 | 27 % |
  | of which the view alone, with no props | 0.02 | 0.004 | 3 % |
  | The hole in the children: a memo, a second effect, two more text nodes | 0.14 | 0.035 | 20 % |
  | Theme reads (about 12 reads through the store proxies) | 0.08 | 0.019 | 12 % |
  | `policy.textScale` and `policy.motion`: the whole resolver, twice | 0.07 | 0.012 | 11 % |
  | `splitTransition` run twice | 0.01 | 0.001 | 1 % |

  Unit costs on the tablet: a node 0.018, an effect 0.038, a memo 0.036, a
  text node of a hole about 0.03, a tracked signal read 0.004, a read of a
  theme value about 0.015. Core's own part is small: the error guard around
  an effect adds 0.004 and `spread` 0.009 over a bare effect, so core did
  not change.

  The policy reads had a second cost. The resolver reads the window size and
  the gamepads, so every mounted `Text`, and every other component that reads
  a policy, ran again on each gamepad snapshot and each step of a window
  resize. Four resize steps ran one `Text` four times; now none.
- **Step A0: what changed.** The default resolver's policies are one shared
  memo each, and so are the theme's half of a type-scale role and the default
  color fade (`shared-memo.ts`). The root view of `Text`, `View`, `Image`,
  `ScrollView` and `Pressable` takes one spread source that names only the
  props that are set (`root-props.ts`). An app's own resolver still runs on
  every read, because it may read state that is not reactive.

  The built-in transitions are shared objects too (`colorFade`,
  `scaleFeedback`, `elevationMotion`, `faceMotion`), and
  `withTransitionDefaults` returns the default itself when the caller
  declares nothing for that node. So a node gets a built-in transition
  once, and not again with every change of another prop.

  The shared memos are made at module level, when the package is imported.
  That is about 18 small memos, the listeners of `inputDevices` and
  `gamepads`, and 2 KB in the bundle of an app that uses one component. The
  time of it is not measured.

  The row probe again, two rows per frame, five interleaved runs of 40
  frames each, JS of the move in ms, median and range:

  | Row | Window | Tablet before | Tablet after | Desktop before | Desktop after |
  |---|---|---|---|---|---|
  | mounts, two `Text` | core | 25.4 (8.0 to 27.0) | 17.0 (9.7 to 19.0) | 1.28 (1.26 to 1.30) | 1.03 (0.95 to 1.13) |
  | mounts, two `Text` | components | 26.5 (26.4 to 27.9) | 19.6 (6.3 to 22.0) | 1.34 (1.26 to 1.44) | 1.06 (0.99 to 1.07) |
  | reused, two `Text` | core | 7.3 (6.5 to 8.3) | 6.3 (4.3 to 7.2) | 0.56 (0.52 to 0.64) | 0.54 (0.44 to 0.73) |
  | reused, two `Text` | components | 7.8 (6.4 to 8.4) | 7.7 (6.8 to 8.2) | 0.54 (0.46 to 0.57) | 0.52 (0.43 to 0.54) |
  | mounts, two raw `<text>` | core | 6.5 (5.5 to 7.5) | 6.6 (6.3 to 7.2) | 0.48 (0.44 to 0.53) | 0.47 (0.44 to 0.67) |
  | mounts, two raw `<text>` | components | 8.0 (5.6 to 8.4) | 6.8 (6.4 to 7.6) | 0.52 (0.51 to 0.66) | 0.49 (0.47 to 0.53) |

  The whole frame of a mounted row went from 31.1 to 23.5 ms and from 32.3 to
  26.6 ms on the tablet. The low ends of the tablet's ranges are single runs
  with the JS thread on a big core. Raw `<text>` did not change, so its
  difference is the noise of the method.

  One component mounted on its own, tablet, ms: `Text` 0.74 to 0.54, `Text`
  with a plain string 0.60 to 0.40, `View` 0.54 to 0.45, `Pressable` 1.07 to
  0.91 (tenth percentiles: its median flips between two clocks),
  `ScrollView` 0.88 to 0.81, `Switch` 9.6 to 8.8.
- **Step A0: what was rejected.**
  - A shared memo made at its first read. Made under no owner, it throws in
    dev when that read is in the callback of an effect
    (`PRIMITIVE_IN_EFFECT_CALLBACK`). Made under one module-level owner, it
    warns when one shared memo reads another for the first time. In both
    forms a memo first made while an action holds its source has no committed
    value, and a plain read of it throws `NotReadyError`.
  - A caller's own `transition` and `onTransitionEnd` written only when they
    change. They are written again with each change of a root prop, as
    before. The write has no visible effect, and to stop it costs every
    component a memo.
  - Memos over an app's own resolver: one that reads plain state would freeze.
  - Every forwarded key in the source, set or not: 0.04 ms more per
    component, and nothing gained. An unset prop has no transition target, so
    the write order of a cleared prop does not matter.
  - The text node's props as one spread source: slower than the attributes.
  - Shared memos that hold the policies too: an app's own resolver would run
    for each font prop of a `Text`, where it runs twice in all now.
- **Step A0: what is left.** Two rows still cost more
  than four times the limit of 4.2 ms on the tablet.
  - The hole in the children is now about a quarter of a `Text`. Core's
    `insert` can join the strings of a text's children to one text node: 0.04
    ms less per text in a probe. It changes the shaping where two runs meet (kerning
    in `({n})`) and the number of text nodes, so it was not done. An app
    avoids the whole cost with a template string: `{`Row ${n}`}`.
  - The wrapper view. A `Text` without one is another tree: the `ref`, the
    transform and the flex layout of the box go to the text node.

  Both change something an app sees. The recommendation is to do neither.
- **Stage A, before and after**, release clients and production bundles,
  cadence hold off, 120 frames a pass, the clients in turn. The median of the
  critical path of a frame, in ms (the range over the runs' medians):

  | Reading | Tablet before | Tablet after | Desktop before | Desktop after |
  |---|---|---|---|---|
  | glide over 200 mounted rows | 2.6 | 2.3 to 2.4 | 0.15 | 0.14 to 0.17 |
  | drag over 200 mounted rows | 3.4 | 2.9 to 3.2 | 0.16 to 0.26 | 0.17 to 0.18 |
  | an `onLayout` handler that writes a size in every frame | 11.5 to 12.6 | 11.3 to 12.6 | 0.54 to 0.65 | 0.56 to 0.58 |

  No reading is slower by more than the noise. A glide and a drag take one
  round. The third reading runs its handlers twice in a frame and takes two
  rounds, as designed. The tablet's picture was checked during a glide. The
  tablet ran bb23d260, the desktop 5b7ef653.
- One early pass on a freshly started tablet client read 9.7 ms of JS for
  two mounted rows, and every later one 24 to 30 ms. The JS thread moves
  between the cores and the big ones stood at 1.06 of 2.0 GHz. Not explained
  further.
- **A plain `<For>`** (development bundle):

  | Rows | Tablet, mount JS | Tablet, first frame | Desktop, mount JS | Desktop, first frame |
  |---|---|---|---|---|
  | 100 | 0.28 to 0.29 s | 14 ms | 0.05 s | 3 ms |
  | 1,000 | 2.3 s | 164 ms | 0.54 to 0.64 s | 36 to 42 ms |
  | 10,000 | not run | not run | 7.0 s | 492 ms |

  A width change of 1,000 rows costs a frame of 89 ms on the tablet and
  18 ms on the desktop. 10,000 rows took 1.1 GB on the desktop, and the
  process still held 956 MB after they were unmounted. A glide over 1,000
  mounted rows holds the refresh on both.
- The element tracks step after the frame's JS; the spatial arena's motion
  steps before it. `onBeforeRender`'s doc says "native motion" for the
  second only. A follow of an animated `<view>` written in `onBeforeRender`
  is one frame behind; in `onLayout` or `onScroll` it is not.
- **Step A2: where the equal-destination rule sits.** In the write path
  (`transition_write`), not in `retarget`: an enter, an exit and a layout
  slide start the motion they declare also when it ends where the property
  is. The rule covers a held write too: one equal to it does not hold it
  longer, and a write back to the running destination drops it. No code and
  no test relied on a tween that starts again on an equal write.
- **Step A2: a shift at the ends.** Where the floor stops the destination,
  the start of the tween is solved again so that the present value still
  moves by the whole delta. Within the last thousandths of a curve there is
  no start to solve for, and the tween starts again from the present value.
- **Step A2: writes of one batch add up.** A signal does not answer with a
  write before the flush, so a second `scrollBy` of a batch replaced the
  first. `createScroll` keeps the offset it wrote last beside the signal.
- **Step A3: the bound needs a frame that is a build.** The frame that stops
  at the bound has laid everything out, so the next one would present the
  retained display list and the handlers would never run again.
  `FrameBuilder::carry_over` marks the work, and the next frame that takes it
  up (`PendingFrame::resume`, the runner's) is a build.
- **Step A3: a report is counted when it is delivered.** A handler may take
  out a node whose own report is next. JS frees it only at the end of the
  tick, so its handler would still be called. The tree gives the list
  (`observations`) and is asked again ahead of each one
  (`report_observation`).
- **Step A3: the props do not repeat a value.** The renderer writes a prop
  when its value differs from the one it wrote last. After a shift the view
  heads elsewhere than that value, so a scroll back to it in the same batch
  (or the clamp of a shift past the end) wrote nothing, and the view stayed
  where the shift had put it while `offset()` said otherwise. An instant
  scroll to where a glide was heading did not jump, for the same reason.
  `createScroll` looks at the view in the publish pass and writes what the
  props left out.
- **Step A3: a transition that starts in the paint asks for its frames
  there.** The demand gate is ahead of the layout, so a layout slide on an app
  at rest was asked for by nobody: the runtime's idle tick ran it, and
  `app.settle()` returned before it.
- **A detached node keeps its box.** `layout_box` answers with the last one,
  and `observe()` counts it as told. So a node that is attached again at the
  size it had reports nothing, and at another size it does; the same for a
  handler that is added while the node is out.

- **Stage B: what a row costs in a drag**, for each frame that brings one row
  in and lets one go. Before the fix round, after it, and a plain `<For>` that
  swaps one row:

  | | Before | After | Plain swap |
  |---|---|---|---|
  | rounds, forward, default estimate | 3 | 1 | 1 |
  | `shiftBy`, forward | 1 | 0 | - |
  | runs of the window and the rows | 2 and 2 | 1 (one memo) | - |
  | layout nodes dirtied | 11.2 | 5.2 | 4 |
  | layout cache reads | 277.7 | 142 | 77 |

  Backward with an estimate that is off, a frame has 2 rounds and 1 shift: the
  row is ahead of the anchor. With `itemSize` the layout cache reads are 97.
  On the desktop with release clients the JS of a frame went from 0.86 to
  0.69 ms and the frame from 1.55 to 0.95 ms (medians), where the plain swap
  has 0.48 and 0.69 ms. A window slid by hand, with a wrapper per row and two
  spacers, has 0.56 and 0.75 ms: that much is the shape of a list. The goal of
  the round, 1.25 times the JS of the plain swap, is not met: it is 1.4 times,
  and 1.27 times in instructions of the process. What is left is the scroll
  itself (the props of the view, its effect), the memo of the window and the
  write of the sizes.
- **Stage B: a cut of the offset is forgotten when its frame stops at the
  round bound.** The next frame starts from what the clamp left. The bound is
  not told to the JS side, so `createScroll` cannot know that the frame was
  not finished. It was not seen in 4,200 frames of changes at the end of a
  list, of which one stops at the bound now.
- **Stage B: a fuzz of the reviewer** (random scrolls, drags, resizes, inserts
  and removals against a list with known sizes) found what the tests now hold:
  the pinned anchor, the removal in the step of a scroll, the holes at the
  bound.
- **Stage B, after the redesign of the centre: what a row costs in a drag.**
  Release clients on the desktop, one row in and one out in every frame, before
  and after, and the plain `<For>` that swaps one row. Instructions are those of
  the UI thread; they repeat to half a percent, where the frame times spread by
  five.

  | | Before | After | Plain swap |
  |---|---|---|---|
  | instructions, thousands, forward / backward | 4,884 / 4,675 | 4,698 / 4,692 | 3,828 |
  | against the plain swap | 1.25 | 1.23 | 1 |
  | frame, median ms, forward / backward | 0.93 / 0.89 | 0.89 / 0.86 | 0.68 |
  | rounds, layout nodes dirtied | 1 and 5 | 1 and 5 | 1 and 4 |

  The goal, 1.15 to 1.2 times the frame, is not met: the frame is at 1.3, as it
  was. A window slid by hand, with a wrapper per row and two spacers, is at 1.13
  in instructions, so a tenth of the frame is the list's own and no single part
  of it is large. What pays, each against the list without it: the rows of a
  slide taken over from the last ones (1.5 percent), and telling nobody of the
  sizes while nobody reads them (1.5). Taken out again, at less than half a
  percent each: signals of a row that are made when they are read, no effect for
  `itemSize`, one margin prop, the row's props read once for the list. A spacer
  ahead of the rows instead of the margin of the first one saves 1.8 percent, and
  needs a second spacer beside a pinned row; it was left out.
- **Stage B: mutants.** 103 changes of one rule each in the virtualizer, its
  table, the skin and the scroll handle, against the tests: 101 are found. The
  two that are not are the two of the point above that change the cost alone.

- **Step B5: the readings.** Release players, production bundle, rows of two
  texts in mixed heights that nobody tells the list. A drag brings one row in
  and lets one go about every sixth frame.

  | Reading | Tablet | TV |
  |---|---|---|
  | `VirtualList` mounts 100 / 1,000 / 10,000 rows, JS, ms | 35 / 39 / 47 | - / 30 / 40 |
  | a plain `<For>` mounts 1,000 rows, JS, ms | 1,167 | 4,020 |
  | nodes, at any length / plain at 1,000 | 143 / 10,008 | 121 / 10,008 |
  | relayout for a new width, list / plain at 1,000, ms | 15 / 89 | 7 / 287 |
  | drag, frame p95, list, ms | 16.3 to 17.8 | 7.8 to 8.9 |
  | the same rows swapped in a plain list, frame p95, ms | 14.2 to 15.5 | 6.8 to 7.7 |
  | the drag before the two fix rounds, frame p95, ms | 32 to 35 | 19 to 20 |
  | drag, missed presents, list / plain swap | 7 to 10 of 86 / 4 to 5 of 88 | 0 / 0 |
  | 130 px per frame, frame p95, ms | 16.8 | 14.6 |

  A jump to a row far away takes about 0.1 s on the tablet by the clock, before
  and after the redesign. The frame shows it only since the redesign: before,
  the same work ran ahead of the frame.
- **Step B5: the look.** The maintainer saw no jumping row and no blank band to
  report, but much stutter in a fast fling on the tablet. The thread that builds
  the frames was on a fast core in 2 of 70 samples. Kept on the fast cores by a
  throwaway build, the same flings ran at 46 to 57 frames per second against 18
  to 54, and the maintainer called the difference huge. That is a change for
  every app and an item of its own (see the top).

## Decided during the work

After the review of stage A.

- **An element is at its `from` in the first frame that paints it, wherever
  in the frame it was mounted**, as CSS `@starting-style` does for an element
  that a `ResizeObserver` callback inserts. The paint pass starts the enters
  that are left, ahead of its layout; the advance starts its own, as before.
  Evidence: a fade in from 0 over 200 ms, mounted in a post-layout round,
  painted 255, 0, 21, 42; now 0, 21, 42, 64. Every row of the list mounts in a
  round, so every row with an enter animation showed it. Rejected: a pass at
  the end of each round, in lattice. It leaves out a mount in
  `onTransitionEnd`, a frame that stops at the bound and flux's `render()`, and
  it starts a node that a later round takes out. The scene nodes of 2d and
  3d had the same fault; their start pass runs after each round. Two things
  follow. A track that starts in the paint asks for the next frame. An
  element that was never painted has no exit: a row that round 1 mounts and
  round 2 takes out showed its exit from the full value. For the scene nodes
  of 2d and 3d the rule is the same: a node let go of before its first start
  pass was in no frame, and is freed at once. One half stays with the
  elements: an element that was in frames but never on the screen (mounted
  outside the window) has no exit either. The render tree knows what it
  painted. The arena does not know what was drawn, so there a node that was
  in a frame plays its exit.
- **The anchor is a row of the window that was laid out in an earlier
  frame.** The plan took the first row whose end is past the painted offset.
  Evidence: the reviewer's list over the
  stage A parts, wrong estimates (40 for rows of 30 to 89) against exact ones.
  With the plan's rule a wheel burst, a fling and a drag are exact, but a frame
  that moves further than the overscan (a jump, a page key, a fast spring)
  takes a row that it has just mounted as the anchor, and pushes the rows the
  user looks at by up to 42 px (instant) and 84 px (smooth). With the new
  rule all five read 0.00 px. Rejected: the plan's rule; a larger overscan,
  which moves the distance at which it fails. After a frame that moved past
  every row of the window, in either direction, no row of the window is from an
  earlier frame, and one that the focus keeps mounted far away says nothing
  about what the user looks at. The first row past the offset is the anchor
  then.
- **A constant `estimatedItemSize` that is far off stops at the bound.**
  Evidence: 300 for rows of 30 to 89 mounts too few rows in each round of a
  jump; six frames stopped at the bound, with blank bands. The default, the
  mean of the measured rows, stays, and the docs say that a constant must be
  near the real size or be left out. Rejected: a higher bound, which every
  handler that never settles then pays in every frame.
- **A fling keeps the distance it was released with.** When its destination
  was clamped at an end and the rows on the way are larger than estimated, it
  stops short of that end. Evidence: a fling to the start from row 60, with an
  estimate of 40, was heading for 67 and came to rest at 850, at row 14.
  Accepted, as a documented limit: the user flings again. Rejected: aiming it
  at the end again, which starts the tween again and shows as a change of
  speed.
- **Offsets are the runtime's 32-bit floats.** `createScroll` rounds what it
  writes, so `offset()`, `position()` and `range()` agree to the last bit at
  rest, and a chain of shifts writes back the destination the runtime
  answered. Evidence: two shifts of 100 and 14.001953126 in one round differed
  from it in the last bit, and the write restarted the fling: 53.5 px off, and
  four frames late. Rejected: a tolerance in the equal-destination rule, which
  would swallow a small write.
- **A shift does not depend on the order of the handlers.** `createScroll`
  clamps in an `onLayout` handler of its own, so another handler shifts before
  or after it. After it, a shift past the end stayed there, at rest (range 200,
  offset 250), because a shift lays nothing out and no round followed; and a
  row that shrank at the end was corrected twice, by the clamp and by its
  shift. Now a shift counts from the offset ahead of the round's clamp. The
  measurement of the round it is made in does not clamp it: the handler that
  shifts may have put in the rows it shifts for, and only the next round lays
  them out. When a shift leaves the range and nothing else asks for a round,
  the primitive asks for one (`requestLayout` of `flux:rendertree`). Rejected:
  a clamp in `shiftBy` against the range just measured, which cuts short a
  shift for rows of the same handler; a rule that a shift has to come from
  `onResize`, which leaves the two faults to the app.
- **An exit asks for its frames.** `exitNode` started a motion and requested
  no frame. Evidence: a sprite destroyed in an app at rest was still leaving,
  at its start, when `app.settle()` returned.
- **NaN is refused at the source.** `scrollTo`, `scrollBy` and `shiftBy` throw,
  and so do the `scrollX` and `scrollY` props, as the other props that take
  every finite number. In the observations a value equals itself, whatever it
  is. Evidence: an offset of NaN was reported four times in every frame, and
  the app never came to rest. Rejected: taking it as 0, which hides the
  mistake.

After B2.

- **The header moves the rows only while it is in view.** A change of the
  leading extent shifts the offset when the painted offset is at or past the
  end of the header. A header in view that grows pushes the rows down, as
  layout does. Rejected: always shifting, which scrolls a header that the user
  looks at away.
- **For an anchor that is gone, what follows takes its place.** The rows
  ahead of it count for the shift, so the next row that is left starts where
  the anchor did. Rejected: no shift, which moves every row in view by what
  left above.
- **Two rows with one key are told apart by their order.** The second one that
  is mounted goes by a key object of its own while it is mounted, in
  `VirtualRow.key` and in `resized`. Rejected: throwing, which `<For>` does not
  do either; one record for both, which gives each the size of the other.
- **After a batch the window grows by rows like the ones just measured**, not
  by the mean of the list (`fillWindow`), and only when less than half of the
  overscan is left; after a second batch only when the viewport is open. The
  next frame mounts the rest. Evidence: 200 jumps in a list with sections of
  20 px and 200 px rows. With the mean 9 frames had a blank band (up to 98 px)
  and 55 stopped at the bound; now none.
- **An instant scroll that ends at the end of the content stays at the end**
  until the rows there have their sizes, as `scrollToIndex` keeps its row.
  Evidence: `scrollTo({ y: Infinity })` came to rest up to 100 px short of the
  end. A fling and a wheel are as decided above.
- **A target in its place moves by a shift, not by a scroll.** `scrollTo` is
  held to the range of the last layout, which does not have the spacers of the
  sizes just taken; a shift is not. Rejected: a scroll in each round, which
  took two more rounds near the end.
- **A spring settles far from zero** (alloy, a commit of its own). It kept its
  position as a 32-bit value. Past 16,384 px the steps of such a value are
  wider than the settle threshold, and the last step to the destination rounded
  away in every frame: a plain `ScrollView` demanded frames forever at rest. It
  now keeps the distance that is left. Rejected: a wider threshold by the size
  of the value, because a slow spring at a high refresh rate loses more than
  one step.
- **What the row function throws reaches the `Errored` boundary**, as in
  `<For>`: the row's content is made before its wrapper. Inside the wrapper the
  renderer contains the error in that element.
- **A row that scrolls away plays its `exit` out of flow, at its place in the
  content.** It shows only when the user scrolls back to it within the exit.
  A row that was never on the screen has none. An enter animation plays when
  the row mounts, in the overscan. Nothing is built for either.
- **No row reports a size twice with a rounding difference in one frame.**
  Checked with text at fractional widths, with a child sized from its row's
  `onResize`, and with 300 multiline fields that wrap: 22,000 reports, none.
  Nothing changed in the observer.
- **A 2d or 3d node that is mounted behind the start pass is in that frame**,
  its exit included: the draw runs the pass again. Two tests in `packages/2d`
  hold it; they fail on a client without that second pass.
- **The pin is found from the row wrappers.** The list keeps the node of each
  mounted wrapper with its key, and walks up from `focusedNode()` to the first
  one it knows. A list in a row of a list pins its own row and the outer one.
  Rejected: a `tracked` focus state per row, which is a computation for each
  row on every change of the focus.

After the review of stage B and its device readings: a row that came in during
a drag cost twice what it does in a plain list.

- **The estimate stands while the list moves.** The mean is learned from the
  first rows that are measured, and again only at rest (no movement for
  200 ms), when it is off by more than a tenth. Evidence: each new row moved
  the mean, and with it the space ahead of the window and the offset, so a
  forward drag with the default estimate took 3 rounds and a shift for one
  row. Prior art: virtua learns once and keeps it. Rejected: learning once in
  every frame, as decided after B2 to hold a far target still. A target is
  held still by this rule too.
- **What the view does with a write decides which way the window follows it.**
  After the props are written, an offset that is also the painted one was
  taken at once (a finger, an instant scroll), and its rows mount ahead of the
  frame's layout. An offset that the view glides to is followed from
  `onScroll`. Rejected: `behavior()` "instant" alone, which leaves the drag a
  round late; a rule by who wrote the offset, which the list cannot see.
- **A measurement that shifts nothing and leaves the window covered lays
  nothing out in its frame.** The table and the tail take it behind the frame.
  A row ahead of the anchor is still corrected in the frame. Rejected: taking
  the tail along in the frame, a second layout for a spacer out of view.
- **A moving list brings in one row in a frame at each end** while half of the
  overscan is there, and the rest 200 ms after it came to rest. Rejected: all
  that are missing at once, which puts two rows in one frame and none in the
  next.
- **The rows are the same objects while they are mounted.** `VirtualRow` has a
  reactive `index` and `gap`, so a `<For>` over `rows()` needs no key and runs
  nothing for the rows that stay. One memo computes the window and its rows.
  Rejected: a new record per row in each change, which the skin has to map
  again.
- **The last round of a frame mounts nothing ahead of the anchor.** What it
  mounts is painted and not measured, so a wrong estimate would push the rows
  in view. A blank band is left in one case: each batch of rows comes out much
  smaller than the one before it. It was seen only with `overscan` 0, and the
  docs say so.
- **A shift behind a cut stays in the range of its layout** (`createScroll`, a
  commit of its own). Rows removed at the end cut the offset, rows ahead of
  the view measured in the same round shift it, and the sum counted from
  before the cut lay past the range: that round, and the frame when it was the
  last one, showed the space behind the list. The sum is held to the range
  now. The clamp that was rejected after A2 lost the rest of the shift; here
  the cut has it for the next round. A glide is left alone, because it would
  start again.
- **A glide that starts as a row takes the focus holds that row as its
  target**, when the destination shows the row. The rows between are not
  measured, and an offset alone would miss it now that the estimate stands.
- **A change of the data that waits for a new row does not stop the list.**
  What is written together with a signal that a waiting change depends on waits
  too, so a row that was measured meanwhile held the scroll offset back: the
  list did not scroll until the data was there. While a change waits, the
  offset goes in a flush of its own, and what is measured goes in both tables,
  the one on the screen and the waiting one. When the change is taken into use,
  its shift is counted by where the rows are then. The same path keeps the
  first row in place when `itemSize` is taken away. A range that is read
  outside of tracking is computed, so that it is of now and does not throw.
  One limit stays: rows that come into the window come from the same memo as
  the new row, so they wait with it while that row is in the window. A scroll
  further than the overscan shows a blank band then. A `<Loading>` in the row
  avoids all of it, and the docs say so. Rejected: two chains of memos, one for
  the data on the screen and one for the next, in every list for this case.
- **Only a row that a frame painted in the window can be the anchor.** A row
  that the focus kept mounted far away counted as one once a jump brought it
  into the window, and pushed the row that the jump went to.
- **`state()` gives the offset among the sizes that it gives.** The next list
  starts from the mean of these sizes, where this one can have an earlier
  estimate. Rejected: the estimate in `VirtualizerState`, a new public field.
- **A pure append is matched as any other change.** The virtualizer sees a
  count and a key function, so it cannot tell an append from a replaced row
  without a key per row. Matching skips the equal head and tail, and no row
  that is mounted runs.
- **The example glides where the plan had a fling.** Only a finger flings; an
  app has no call for it, and a synthetic gesture does not belong in an
  example. The flings are in the tests.

After the second review of stage B. Where one of these differs from a point
above, this one holds.

- **The rows are made from the data that has landed, outside the graph of the
  data.** The mounted rows were a memo over the app's data. While `each` waited
  for its next page, no row could mount, and the list scrolled into a blank
  band. Now effects take in what has landed (the data, the header, the overscan,
  the pinned key) as plain values, and a step makes the rows from them: ahead of
  the layout, in each post-layout round, and at rest. The rows go to the graph
  in a flush of their own, so a new row that waits holds back the rows and
  nothing else. The skin reads its items from the same landed data. The first
  rows are made in a memo in the scope of the list, so what waits or throws in
  them is the boundary's. Gone with it: the second table for a waiting change,
  the composed moves, the offset that was kept per table, and the flush of the
  offset apart. Evidence: a list whose data is an async memo scrolled 1,600 px
  during a load; it was blank after the overscan, and now it is full, in a
  `<Loading>` and without one, for the three forms of `keyed`. Rejected: a
  signal with a compute function for the first rows. It re-inserted nodes that
  were freed when the first data was pending.
- **The anchor is a row that the last frame had in view.** With none in reach,
  it is the first row past the offset. A row in the overscan that resizes in the
  frame that scrolls it in pushed the rows below it for a frame. Rejected: a
  second flag for rows that were painted in the overscan. No test and no random
  run needed it.
  One limit stays, as before: when a frame scrolls all that was in view past the
  overscan, and the rows it brings in are much smaller than their estimate, the
  rows that just left can come back into view at its end. Rejected for it: an
  anchor that is not mounted any more. The distance of the scroll is right then,
  but in random lists without an overscan the frames at the round bound went from
  66 to 83 and the holes from 2 to 4, and a glide from tall rows into short ones
  stopped at the bound at the default overscan too.
- **After a batch the viewport is enough.** The rule was half of the overscan
  after the first batch, and the viewport after the second. Evidence: 300 random
  lists had the same number of holes (none) and fewer rounds with one rule.
- **Each batch of a frame doubts the mean more.** `fillWindow` divides the mean
  of the fresh rows by the square of the number of the batch. When none of the
  mounted rows is needed any more, it counts from the offset to both sides, by
  the mean of the fresh rows. Evidence: smooth scrolls over rows of 0 to 900 px
  in random order. Before, holes of up to 400 px at the default overscan. Now
  none in 90,000 frames with an overscan of 100 px or more, and 2 in 30,000 with
  20 px. Rejected: the mean of a fixed number of neighbours (more frames at the
  bound).
- **The runtime says which round is the last.** `postLayout` carries it, so the
  bound of the rounds is in one place, in lattice. The rule that needs it stays:
  without it, a row mounted ahead of the view in the last round is painted
  before it is measured, and pushed the whole view out for a frame.
- **What shows the sizes is told behind the frame that measured them.** Nothing
  is told, and nothing flushed, while nobody reads `size`, `visible` or
  `rowBox`.
- **A target needs no rule of its own while it is in place.** The anchor holds
  the rows, and the target is aimed at again. The rule for it, above, had no
  effect left.
- **Rows that wait stand until they are out of reach.** They are made again only
  for other data, for sizes that their table does not have, or when the scroll
  leaves one of them behind. So a row without a `<Loading>` is created once.
  Rows that wait can have written gaps that never came: the next step sets the
  gap of each row that stays. When the view runs out of rows meanwhile, one
  warning names the cause and the `<Loading>` that avoids it.
- **A scroll that somebody asks for ends a fling.** `ScrollView` gives out a
  handle whose `scrollTo` and `scrollBy` end the fling first, so a smooth scroll
  glides at its own pace. It took the tween of the fling before: 295 frames for
  a scroll that takes 30. A shift is not such a scroll, and the fling goes on.
- **`initialState.sizes` counts for the first rows only**, and not for data that
  fills an empty list again.

After the third review of stage B.

- **A clamp does not end a target before the layout.** `scrollToIndex` in the
  step that appends its row aims past the range of the last layout. The clamp to
  that range was taken for the arrival, and a list at its end did not follow a
  new row. Ahead of the layout only an offset that was asked for is an arrival.
- **The first rows are made again for data that changes while they wait.** The
  rows of the data before are dropped, so nothing writes to them, and the list
  starts at its first row. Rejected: to make them once and take the change in
  later. Rows inserted ahead then stand above the view, though nobody has seen
  the rows that they were inserted ahead of.
- **A wheel in a fling counts from where the content is**, as a finger does and
  as browsers do. It counted from the destination of the fling, so a wheel
  backward went on forward. `scrollBy` still counts from `offset()`, as its docs
  say.

Older than this item and the same without a virtual list: content that gets
shorter under a glide leaves the painted offset past the range
([scroll-range-shrinks-in-motion](../backlog/scroll-range-shrinks-in-motion.md)).

After the look of the maintainer.

- **Rows of unknown height stay**, decided by the maintainer. A list of known
  heights only would be much shorter, and it would mount its rows at the same
  cost.
- **No reused rows, read again.** A throwaway version, whose rows took other
  items in place, showed the right rows in the right places and made 14 rows in
  340 frames. Real flings over the example ran at 46 and 47 frames per second
  with it and at 38, 45 and 48 without it. The gain of a reused row (1 to 2 ms
  of JS against 4 to 8) is lost in the frame of a fling. A larger overscan (600
  to 2,400 px) did not mend the fling either.

## Related

- [router-per-entry-retention](../backlog/router-per-entry-retention.md):
  takes `state()` and `initialState`.
- [ffi-write-batching](../backlog/ffi-write-batching.md): what one row
  costs to mount; the probe's `window` reading belongs there too.
- [pixel-snap-scroll-and-js-motion](../backlog/pixel-snap-scroll-and-js-motion.md):
  the same scroll tracks. A shift can be a fraction of a pixel; the offset
  rounds at draw as it does today.
- [lit-list-cost](../notes/lit-list-cost.md): what the visible rows cost to
  draw. The list does not change that figure.
