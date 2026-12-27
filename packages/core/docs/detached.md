# Detached elements

Each element that draws has two forms. The layout form, for example `<rect>`, is
a part of the [layout](/core/layout/). The detached form, for example
`<d-rect>`, is not. It has a position of its own, and the layout ignores it.

The page of each element describes its two forms.

## When to use them

**The layout form is the default.** Use it for the structure of a screen and
for panels and labels. Use it for all that is in rows, columns or a grid.

Use the detached form for these things:

- **A background.** A `<d-rect>` without a size fills the view that it is in.
- **All that moves in each frame.** A change of a detached element does not
  start a layout pass.
- **A drawing.** The marks of a chart, a diagram or an SVG image are at
  coordinates. They are not in rows and columns.

```tsx nocheck
let [x, setX] = createSignal(0)
onFrame((now) => setX(Math.sin(now / 500) * 100))

<view height={200}>
  <d-rect x={x()} y={20} w={40} h={40} color="tomato" />
</view>
```

To move this rectangle, the app writes one number. With a `<rect>` and
`left={x()}`, each frame starts a layout pass.

A view with a [designSize](/core/view/#designsize) is not a reason to use the
detached form. Rows and columns also work in it.

## What is different

A detached element takes the same props for the paint, the text and the input
as its layout form. Only the position and the size are different:

| | Layout form | Detached form |
| --- | --- | --- |
| Position | Row, column or grid, `top` and `left`, margins | `x` and `y`, in the coordinates of the parent |
| Size | `width`, `height` and the space that it gets | `w` and `h` |
| A change starts a layout pass | Yes | No |

A `<d-view>` has only a position. `<d-path>` and `<d-line>` get their size from
their shape. `<window>` and `<span>` have no detached form.

## Where they can be

A detached element can be in every view. But a detached element can contain
only detached elements. A `<view>` in a `<d-view>` throws an error.

The layout does not see a detached element. Thus, a view that contains only
detached elements has no size of its own. Give it a `height`, or the space that
is left with `flexGrow`. In a row, also set `flexShrink={0}`: a view that
becomes smaller does not make its drawing smaller.

## Inherited box

A `<d-rect>` without `w` and `h` has the size of the box that it inherits. This
is the box of the nearest layout element around it, and not of a `<d-view>`. In
a view with a `designSize`, it is the design size.

## Anchor

By default, the top left of a `<d-rect>`, `<d-oval>`, `<d-texture>` or
`<d-shader>` is at `x`, `y`. `anchorX` and `anchorY` put a different point of
the box there. Give them as a fraction of the box:

```tsx picture=detached-anchor size=380x130
<view height={90}>
  <d-rect x={60} y={45} w={60} h={40} color="#3b82f6" />
  <d-rect
    x={190} y={45} w={60} h={40} anchorX={0.5} anchorY={0.5}
    color="#3b82f6"
  />
  <d-rect
    x={320} y={45} w={60} h={40}
    anchorX={1} anchorY={1} color="#3b82f6"
  />
  <d-oval
    x={60} y={45} w={8} h={8}
    anchorX={0.5} anchorY={0.5} color="tomato"
  />
  <d-oval
    x={190} y={45} w={8} h={8} anchorX={0.5} anchorY={0.5}
    color="tomato"
  />
  <d-oval
    x={320} y={45} w={8} h={8} anchorX={0.5} anchorY={0.5}
    color="tomato"
  />
</view>
```

![A red point at the top left, the center and the bottom right of a rectangle](/images/core/detached-anchor@2x.png)

| Anchor | The point that is at `x`, `y` |
| --- | --- |
| `0`, `0` | The top left. This is the default. |
| `0.5`, `0.5` | The center. |
| `0.5`, `1` | The middle of the bottom side: the feet of a character. |
| `1`, `1` | The bottom right. |

A value below 0 or above 1 is a point outside the box. The anchor of a
[`<d-text>`](/core/text/) is different. It is a word: `"start"`, `"middle"` or
`"end"`.

Use an anchor for a part that turns. Put the part in a `<d-view>`, and put its
anchor on the joint. The `<d-view>` turns about its own `0, 0`. Thus, the part
turns about the joint:

```tsx nocheck
<d-view x={shoulderX} y={shoulderY} rotate={shoulder()}>
  <d-texture
    src={upperArm} w={60} h={20} anchorX={0.1} anchorY={0.5}
  />
  <d-view x={48} rotate={elbow()}>
    <d-texture
      src={lowerArm} w={50} h={16} anchorX={0.1} anchorY={0.5}
    />
  </d-view>
</d-view>
```

## The two meanings of x and y

- On a `<d-*>` element that draws, `x` and `y` are the position of the shape.
- On a `<view>` and a `<d-view>`, `x` and `y` are
  [transforms](/core/transforms/). They move the view with all that is in it.

Both are fast, because they do not start a layout pass.
