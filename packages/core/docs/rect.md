# `<rect>`

Also available as `<d-rect>`, the [detached](/core/detached/) form.

A `<rect>` draws a rectangle: a card, a button, a border, a bar of a chart. The
corners can be round, and the shape can have a shadow.

```tsx picture=rect size=380x130
<view flexDirection="row" gap={20}>
  <rect width={100} height={90} color="tomato" />
  <rect width={100} height={90} color="#3b82f6" radius={20} />
  <rect
    width={100} height={90} color="#e5e7eb" radius={20}
    drawStyle="stroke" strokeWidth={4}
  />
</view>
```

![Three rectangles: a plain one, one with round corners, and an outline](/images/core/rect@2x.png)

Use `<d-rect>` as the background of a view. Without a size, a `<d-rect>` fills
the view that it is in, and the layout ignores it:

```tsx picture=d-rect size=380x110
<view padding={24} alignItems="center">
  <d-rect
    color="#1b2440" radius={12}
    shadow={{ y: 6, blur: 18, color: "#000a" }}
  />
  <text color="white">The text sets the size</text>
</view>
```

![A dark card with a shadow behind a line of text](/images/core/d-rect@2x.png)

## Props

{{ element rect d-rect }}

| Prop | Default | Description |
| --- | --- | --- |
| `color` | gray | The color or the gradient of the fill and the stroke. |
| `radius` | `0` | The corner radius. An array gives each corner: top left, top right, bottom right, bottom left. |
| `shadow` | none | One shadow below the shape. Refer to [Shadow](/core/paint/#shadow). |
| `drawStyle` | `"fill"` | Selects the fill, the stroke, or both. |
| `strokeWidth` | `1` | The width of the stroke. The stroke is inside the box, as a CSS border is. |

The two forms also take these props:

- [Paint](/core/paint/): blend modes, and dashes for the stroke.
- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` animates a change of a prop.

## Position and size

A `<rect>` gets its box from the [layout](/core/layout/). It has no content.
Thus, give it a size with `width` and `height`, or let the parent stretch it.
Without a size, its box is empty, and it draws nothing.

A `<d-rect>` takes its position and its size as props, in the coordinates of its
parent:

{{ element d-rect }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | The position of the anchor point of the box. |
| `w` | [inherited](/core/detached/#inherited-box) | The width. |
| `h` | [inherited](/core/detached/#inherited-box) | The height. |
| `anchorX`, `anchorY` | `0` | The [anchor](/core/detached/#anchor): which point of the box is at `x`, `y`. `0.5` is the center. |

## Stroke width

The stroke of a `<rect>` that gets its size from a box is a whole number of
device pixels. The runtime rounds the width down, but not below one pixel. On
a display with a scale of 1.5, a stroke of 1 is one device pixel.

## Dashes

A dashed `<rect>` is a selection rectangle or a drop zone. The pattern starts on
the top edge, after the top left corner, and runs clockwise. Refer to
[Dashes](/core/paint/#dashes).
