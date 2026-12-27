# `<oval>`

Also available as `<d-oval>`, the [detached](/core/detached/) form.

An `<oval>` draws an ellipse that fills its box. In a square box, it is a
circle.

```tsx picture=oval size=380x130
<view flexDirection="row" gap={15}>
  <oval width={90} height={90} color="tomato" />
  <oval width={130} height={90} color="#3b82f6" />
  <oval
    width={90} height={90} color="#e5e7eb" drawStyle="stroke"
    strokeWidth={6}
  />
</view>
```

![A circle, an ellipse and a ring](/images/core/oval@2x.png)

Use `<d-oval>` for a point that you draw at a position, for example in a chart.
With an anchor of `0.5`, the center of the circle is at `x`, `y`:

```tsx picture=d-oval size=380x130
import { For } from "@solidrt/core"

const POINTS = [
  { x: 20, y: 70 },
  { x: 120, y: 20 },
  { x: 220, y: 50 },
  { x: 320, y: 10 },
]

<view height={90}>
  <d-line
    points={POINTS.flatMap((p) => [p.x, p.y])}
    color="#64748b"
    strokeWidth={2}
  />
  <For each={POINTS}>
    {(p) => (
      <d-oval
        x={p.x} y={p.y} w={14} h={14}
        anchorX={0.5} anchorY={0.5}
        color="tomato"
      />
    )}
  </For>
</view>
```

![A line chart with four points](/images/core/d-oval@2x.png)

## Props

{{ element oval d-oval }}

| Prop | Default | Description |
| --- | --- | --- |
| `color` | gray | The color or the gradient of the fill and the stroke. |
| `shadow` | none | One shadow below the shape. Refer to [Shadow](/core/paint/#shadow). |
| `drawStyle` | `"fill"` | Selects the fill, the stroke, or both. |
| `strokeWidth` | `1` | The width of the stroke. The stroke is inside the box, as a CSS border is. |

The two forms also take these props:

- [Paint](/core/paint/): blend modes, and dashes for the stroke.
- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` animates a change of a prop.

## Position and size

An `<oval>` gets its box from the [layout](/core/layout/). It has no content.
Thus, give it a size with `width` and `height`, or let the parent stretch it.

A `<d-oval>` takes its position and its size as props, in the coordinates of its
parent:

{{ element d-oval }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | The position of the anchor point of the box. |
| `w` | [inherited](/core/detached/#inherited-box) | The width of the box. This is the diameter, not the radius. |
| `h` | [inherited](/core/detached/#inherited-box) | The height of the box. |
| `anchorX`, `anchorY` | `0` | The [anchor](/core/detached/#anchor): which point of the box is at `x`, `y`. `0.5` is the center. |

## Dashes

The dash pattern of an `<oval>` starts at 3 o'clock and runs clockwise. A part
of a ring is a dash with a gap that is longer than the ring. Use it for a
progress ring:

```tsx picture=oval-progress size=380x130
<view alignItems="center">
  <view width={90} height={90}>
    <d-oval color="#334155" drawStyle="stroke" strokeWidth={10} />
    <d-oval
      color="tomato" drawStyle="stroke" strokeWidth={10}
      pathLength={1}
      onLength={0.7} offLength={1}
    />
  </view>
</view>
```

![A ring that is filled for 70 percent](/images/core/oval-progress@2x.png)

Refer to [Dashes](/core/paint/#dashes) for the props.
