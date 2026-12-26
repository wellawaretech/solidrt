# Layout

The layout is flexbox, plus a line-based subset of CSS grid. It applies to the
full element tree. The prop names are the CSS names. Thus, `flexDirection`,
`alignItems`, `justifyContent`, `gap`, `padding` and `width` have the meaning
that you know.

These props are on `window`, on `view`, and on the layout form of all the
drawing and text elements. They are not on the
[detached](/core/detached/) forms, which have their own geometry.

## Units

A number is pixels. A percentage is `pct(50)`, which is a branded value and
not a string to parse. The string form `"50%"` is also permitted, so that CSS
that you paste continues to work.

```tsx nocheck
<view flexDirection="row" gap={8} padding={16}>
  <view width={pct(50)} />
</view>
```

{{ decl packages/core/src/types.d.ts Dimension }}

{{ decl packages/core/src/types.d.ts LengthPercentage }}

## The box

{{ decl packages/core/src/types.d.ts LayoutProps }}

Two parts are different from CSS:

- **`position`** has only two values: `relative` and `absolute`. An absolute
  element does not become a containing block. It resolves against the nearest
  ancestor with `position="relative"`.
- **`float` and `clear`** are not for page layout. They apply to an element
  that is a child of a `<text>`. There, the element is an inline atom, and the
  lines wrap around it.

## Flexbox

{{ decl packages/core/src/types.d.ts FlexboxProps }}

## Grid

{{ decl packages/core/src/types.d.ts GridProps }}

## Measuring

Get a position from the engine. Do not calculate it again in your code. Two
functions read the most recent layout:

| Function | What it returns |
| --- | --- |
| `getBoundingBox(node)` | The box as `{ x, y, width, height }`, with all transforms applied. It is relative to the nearest ancestor with `position="relative"`, or to the window if there is no such ancestor. Before the first layout, it returns `null`. |
| `getBoundingBoxViewport(node)` | The same box, but always relative to the window. The `clientX`/`clientY` of a pointer event use the same space. |

The two functions read a snapshot. They are not reactive.

Read them in `onLayout(fn)`. This function runs after the layout and before
the paint. Thus, a measurement can still change what the current frame draws.
Use it for a connector between two laid-out cards, or for a note that is
attached to a bar in the layout.

Obey these two rules:

- Write the result to something that has no effect on the layout: detached
  geometry, a `d` string, or a transform. If you write a layout prop in
  `onLayout`, the frame needs one more layout pass.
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
