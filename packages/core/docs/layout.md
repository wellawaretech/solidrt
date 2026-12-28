# Layout

The layout gives each element a box. It is flexbox, plus a part of CSS grid.
The prop names are the names of CSS, and they have the same meaning.

```tsx picture=layout size=380x150
<view
  width={340}
  height={110}
  padding={12}
  gap={12}
  flexDirection="row"
>
  <d-rect color="#1b2440" radius={12} />
  <view width={80}>
    <d-rect color="#3b82f6" radius={8} />
  </view>
  <view flex={1} gap={12}>
    <view flex={1}>
      <d-rect color="tomato" radius={8} />
    </view>
    <view flex={1}>
      <d-rect color="#facc15" radius={8} />
    </view>
  </view>
</view>
```

![A row with a fixed column and a column that fills the space](/images/core/layout@2x.png)

`<window>`, `<view>`, and the layout form of all other elements take these
props. The [detached](/core/detached/) forms and `<span>` do not take them.

These defaults are different from the defaults of a web page:

- A `<view>` and the `<window>` are flex containers, and their children are in a
  column.
- `width` and `height` include the padding, as with `box-sizing: border-box`.
- `position` is `"relative"`.

## Units

A number is pixels: logical pixels, which do not depend on the density of the
screen. `pct(50)` is 50 percent. The string `"50%"` is also permitted.

{{ decl packages/core/src/types.d.ts Dimension }}

{{ decl packages/core/src/types.d.ts LengthPercentage }}

`pct` comes from `@solidrt/core`. A percentage applies to the box of the
parent, as in CSS.

## Box

{{ fields packages/core/src/types.d.ts LayoutProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `width`, `height` | `"auto"` | The size of the box. |
| `minWidth`, `minHeight` | `"auto"` | The smallest size. |
| `maxWidth`, `maxHeight` | `"auto"` | The largest size. |
| `aspectRatio` | none | The width divided by the height. It sets the side that has no size. |
| `padding` | `0` | The space between the edge of the box and its content. |
| `paddingTop`, `paddingRight`, `paddingBottom`, `paddingLeft` | from `padding` | The space on one side. |
| `margin` | `0` | The space around the box. `"auto"` takes the space that is left. |
| `marginTop`, `marginRight`, `marginBottom`, `marginLeft` | from `margin` | The space on one side. |
| `display` | `"flex"` | How a `<view>` arranges its children. `"none"` removes the element from the screen and from the layout. |
| `position` | `"relative"` | `"absolute"` takes the element out of the row or the column. Refer to [Position](#position). |
| `top`, `right`, `bottom`, `left` | `"auto"` | The distance to the sides of the box that the element is positioned in. |
| `overflow` | `"visible"` | What happens to content that is larger than the box. All other values clip it. |
| `overflowX`, `overflowY` | from `overflow` | The same, for one axis. |
| `contain` | none | `"size"` makes the box independent of its content. Refer to [contain](#contain). |
| `float` | none | Only for an element in a `<text>`: puts it at one side. Refer to [Text](#text). |
| `clear` | none | Only for an element in a `<text>`: puts it below the floats of that side. |

`"scroll"` clips the content, but it does not scroll it. To scroll, change
[scrollX and scrollY](/core/transforms/), or use the `ScrollView` of
[Components](/extensions/components/).

## Position

An absolute element is positioned in its parent. `top`, `left`, `right` and
`bottom` are distances from the sides of the parent, and a percentage is a part
of the size of the parent. This is simpler than CSS, where the `position` of
the parent has an effect.

There is no `"fixed"` and no `"sticky"`. For a layer above the app, use the
`Portal` of [Components](/extensions/components/).

## Flexbox

{{ fields packages/core/src/types.d.ts FlexboxProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `flexDirection` | `"column"` | The main axis: the direction of the children. |
| `flexWrap` | `"nowrap"` | If children that do not fit go to a next line. |
| `justifyContent` | start | The position of the children on the main axis. |
| `alignItems` | `"stretch"` | The position of the children on the other axis. |
| `alignContent` | `"stretch"` | The position of the lines, when the children wrap. |
| `alignSelf` | from `alignItems` | The position of this child on the other axis. |
| `gap` | `0` | The space between the children. |
| `rowGap`, `columnGap` | from `gap` | The space between the lines, and between the columns. |
| `flex` | none | The short form of the next three props. `flex={1}` takes the space that is left. |
| `flexGrow` | `0` | The part of the space that is left that this child takes. |
| `flexShrink` | `1` | How much this child gives when there is too little space. |
| `flexBasis` | `"auto"` | The size before the child grows or shrinks. |

## Grid

Set `display="grid"`. The grid has lines with numbers. A track is a number,
`"100px"`, `"1fr"` or `"auto"`. Percentages, `repeat()`, `minmax()`, named lines
and areas are not there.

```tsx picture=layout-grid size=380x150
<view
  display="grid"
  gridTemplateColumns="1fr 1fr 1fr"
  gap={10}
  height={110}
>
  <view gridColumnStart={1} gridColumnEnd={3}>
    <d-rect color="#3b82f6" radius={8} />
  </view>
  <view>
    <d-rect color="tomato" radius={8} />
  </view>
  <view>
    <d-rect color="#facc15" radius={8} />
  </view>
  <view gridColumnStart={2} gridColumnEnd={4}>
    <d-rect color="#4ade80" radius={8} />
  </view>
</view>
```

![A grid of three columns with two cells that are two columns wide](/images/core/layout-grid@2x.png)

{{ fields packages/core/src/types.d.ts GridProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `gridTemplateColumns`, `gridTemplateRows` | none | The sizes of the tracks, for example `"1fr 2fr"`. |
| `gridAutoColumns`, `gridAutoRows` | from the content | The size of the tracks that the template does not have, in pixels. |
| `gridAutoFlow` | `"row"` | The order in which children without a position fill the grid. |
| `gridColumnStart`, `gridColumnEnd` | next cell | The vertical lines where the child starts and ends. |
| `gridRowStart`, `gridRowEnd` | next cell | The horizontal lines where the child starts and ends. |

## contain

With `contain="size"`, the content of an element does not make its box larger.
The box has only the size that its props and its parent give it.

Use it for an element that must fill the space that is left, but whose content
can be larger. On the web, `minHeight: 0` has this function.

## Text

`float` and `clear` are only for an element in a `<text>`. The element goes to
one side, and the lines wrap around it. `clear` starts a new line below the
floats.

```tsx picture=layout-float size=380x150
<text color="#e5e7eb" fontSize={16} lineHeight={1.35}>
  <view float="left" width={64} height={64} marginRight={12}>
    <d-rect color="tomato" radius={8} />
  </view>
  The lines of this paragraph go around the picture on the left. Below
  the picture, they use the full width of the box again.
</text>
```

![A paragraph that goes around a square](/images/core/layout-float@2x.png)

## Measuring

Get a position from the engine. Do not calculate it again in your code. These
functions read the most recent layout:

| Function | What it returns |
| --- | --- |
| `getBoundingBox(node)` | The box as `{ x, y, width, height }`, with all transforms applied. It is relative to the nearest ancestor on which the app set `position="relative"`. If there is no such ancestor, it is relative to the window. Before the first layout, it returns `null`. |
| `getBoundingBoxViewport(node)` | The same box, but always relative to the window. The `clientX`/`clientY` of a pointer event use the same space. |
| `getLayoutBox(node)` | The box in the frame of the parent, before any transform. It is `null` for a detached node, before the first layout, and while the node is hidden. |
| `getScrollOffset(node)` | The scroll offset `{ x, y }` at which the runtime paints a `<view>`. While a `scrollX` or `scrollY` transition runs, it is the animated value, not the destination. It is `null` for a node that is not a view. |

The functions read a snapshot. They are not reactive.

The runtime moves a scroll transition after the frame callbacks and before the
layout. Thus, in `onFrame` and in an event handler, `getScrollOffset` gives the
offset of the last frame. In `onLayout`, it gives the offset of this frame.

### Events of one element

Two props tell you when there is something to measure. All elements in the
layout take `onResize`:

{{ fields packages/core/src/types.d.ts ResizeProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `onResize` | none | Runs when the layout gave the element a different size. The first layout is also a change. |

A move or a transform is not a change of size. A hidden element gets no event.
The event has the size of the box:

{{ fields packages/core/src/types.d.ts BoxResizeEvent }}

| Field | Description |
| --- | --- |
| `width`, `height` | The same size as in `getLayoutBox`. |

A `<view>` also takes [`onScroll`](/core/view/#props). It runs when the scroll
offset at which the runtime paints the view changed. Each step of a transition
is a change. The event has the new offset:

{{ fields packages/core/src/types.d.ts ScrollOffset }}

| Field | Description |
| --- | --- |
| `x`, `y` | The same offset as in `getScrollOffset`. |

The event goes to that element only. It does not go up to the parent.

The two props run after the layout and before the paint. Thus, what they write
is in the current frame:

```tsx nocheck
<view onResize={(e) => setColumns(Math.floor(e.width / 240))}>
```

`onResize` is also the name of a function in `@solidrt/core`. The function is
for the size of the window.

### After each layout

`onLayout(fn)` runs after the layout and before the paint. Thus, a measurement
can still change what the current frame draws. Use it when you must read more
than one box, for example for a connector between two laid-out cards, or for a
note that is attached to a bar in the layout.

Obey these two rules:

- Write the result to something that has no effect on the layout: detached
  geometry, a `d` string, or a transform. If you write a layout prop, the
  layout and the handlers run again in the same frame.
- Call `flush()` after the write. Then the write is complete before the
  runtime builds the display list.

```tsx nocheck
onLayout(() => {
  let a = getBoundingBox(boxA)
  let b = getBoundingBox(boxB)
  if (!a || !b) return
  setD(`M ${a.x + a.width / 2} ${a.y + a.height / 2} L ${b.x} ${b.y}`)
  flush()
})
```

### Rounds

A handler of `onLayout`, `onResize` or `onScroll` can change the layout. Then
the runtime does the layout again, and it runs the handlers again. Each time is
a round. A frame has a maximum of four rounds. Thus, sizes that are related to
each other are correct in the frame in which they change.

A handler must be able to run more than one time in a frame. Write only a value
that is different. If the handlers change the layout in each round, the runtime
stops after the fourth round and paints the frame. It writes a warning to the
log, and it continues in the next frame.
