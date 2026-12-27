# Paint

The elements that draw share the props on this page: [`<text>`](/core/text/),
[`<rect>`](/core/rect/), [`<oval>`](/core/oval/), [`<line>`](/core/line/),
[`<path>`](/core/path/) and [`<texture>`](/core/texture/), with their detached
forms. Each element takes only the props that have an effect on it:

| Element | `color` | `blendMode` | Stroke | Corners of the stroke |
| --- | --- | --- | --- | --- |
| `<rect>`, `<oval>` | yes | yes | yes | no |
| `<line>`, `<path>` | yes | yes | yes | yes |
| `<text>` | yes | [most modes](/core/text/#outline-and-blend-mode) | no, it has an [outline](/core/text/#outline-and-blend-mode) | no |
| `<texture>` | no, it has an [opacity](/core/texture/#props) | yes | no | no |

{{ fields packages/core/src/types.d.ts PaintProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `color` | gray | A [color](#color) or a [gradient](#gradients). |
| `blendMode` | `"source-over"` | How the color combines with the pixels below it. Refer to [Blend modes](#blend-modes). |

These props are for the stroke:

{{ fields packages/core/src/types.d.ts StrokeProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `drawStyle` | `"fill"` | Selects the fill, the stroke, or both. The default of a `<line>` is `"stroke"`. |
| `strokeWidth` | `1` | The width of the stroke, in pixels. `0` draws no stroke. |
| `strokeCap` | `"butt"` | The shape of the ends of a line, and of each dash. |

These props are for the corners of the stroke of a `<line>` and a `<path>`:

{{ fields packages/core/src/types.d.ts StrokeJoinProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `strokeJoin` | `"miter"` | The shape of the corners of a line. |
| `strokeMiter` | `4` | How far a sharp `"miter"` corner can go out, as a multiple of the width. Above this limit, the runtime cuts the corner. |

There is no `fill`, `stroke` or `background` prop. A shape with a fill and a
stroke in different colors is two shapes.

## Color

{{ decl packages/core/src/types.d.ts Color }}

A color is a CSS color string:

| Form | Example |
| --- | --- |
| A name | `"tomato"` |
| Hex, with or without alpha | `"#f00"`, `"#ff0000"`, `"#ff000080"` |
| RGB, HSL, HWB | `"rgb(255 0 0 / 50%)"`, `"hsl(0 100% 50%)"`, `"hwb(0 0% 0%)"` |
| Lab, LCH, Oklab, Oklch | `"lab(50% 40 59)"`, `"lch(50% 71 56)"`, `"oklab(0.6 0.1 0.1)"`, `"oklch(0.6 0.2 30)"` |
| sRGB | `"color(srgb 1 0 0)"` |

`color-mix()` and `currentColor` throw an error. These functions of `@solidrt/core` calculate a color:

| Function | What it returns |
| --- | --- |
| `mixColors(a, b, t)` | The color between `a` and `b`. `t` is from 0 to 1. |
| `withAlpha(color, alpha)` | The same color, with this alpha. |
| `brightness(color)` | How bright the color is. Use it to select black or white text. |

To make one element transparent, use the alpha of its `color`. This costs
nothing. `opacity` on a [`<view>`](/core/transforms/#opacity) needs an extra
layer.

## Gradients

A gradient is a value that you make one time and give to `color`:

```tsx picture=paint-gradients size=380x130
import {
  createLinearGradient,
  createRadialGradient,
} from "@solidrt/core"

let sunset = createLinearGradient(0, 0, 1, 1, [
  { offset: 0, color: "#f97316" },
  { offset: 1, color: "#db2777" },
])
let ball = createRadialGradient(0.35, 0.35, 0.7, [
  { offset: 0, color: "#bae6fd" },
  { offset: 1, color: "#0369a1" },
])

<view flexDirection="row" gap={20} alignItems="center">
  <rect width={130} height={90} radius={16} color={sunset} />
  <oval width={90} height={90} color={ball} />
  <text fontSize={48} fontWeight={700} color={sunset}>Hi</text>
</view>
```

![A gradient in a rectangle, in a circle and in a text](/images/core/paint-gradients@2x.png)

| Function | The gradient |
| --- | --- |
| `createLinearGradient(x0, y0, x1, y1, stops)` | From one point to a different point. |
| `createRadialGradient(cx, cy, r, stops, options?)` | From a center outwards, to the radius `r`. It is an ellipse in a box that is not square. For a circle, give `{ shape: "circle" }`. Then `r` is a part of the shorter side. |

All coordinates are from 0 to 1, in the box of the element. The `offset` of a
stop is also from 0 to 1.

## Stroke

The position of the stroke is different for each shape:

- On a `<rect>` and an `<oval>`, the stroke is inside the box, as a CSS border
  is.
- On a `<line>` and a `<path>`, the center of the stroke is on the geometry.

`strokeCap` and `strokeJoin` apply to a `<line>` and a `<path>`. `strokeCap`
also applies to the [dashes](#dashes) of a `<rect>` and an `<oval>`.

```tsx picture=paint-stroke size=380x150
import { For } from "@solidrt/core"

const STYLES = [
  { cap: "butt", join: "miter" },
  { cap: "round", join: "round" },
  { cap: "square", join: "bevel" },
] as const

<view flexDirection="row" gap={45} justifyContent="center" top={6}>
  <For each={STYLES}>
    {(style) => (
      <view gap={18} alignItems="center">
        <line
          points={[0, 48, 35, 0, 70, 48]}
          color="tomato"
          strokeWidth={16}
          strokeCap={style.cap}
          strokeJoin={style.join}
        />
        <text
          color="white" fontSize={14}
        >
          {`${style.cap}, ${style.join}`}
        </text>
      </view>
    )}
  </For>
</view>
```

![Three lines with different ends and corners](/images/core/paint-stroke@2x.png)

## Dashes

`<rect>`, `<oval>`, `<line>` and `<path>` can have a dashed stroke:

```tsx picture=paint-dashes size=380x130
<view height={90}>
  <d-rect
    w={150} h={90} radius={14} color="#94a3b8" drawStyle="stroke"
    strokeWidth={2} onLength={8} offLength={6}
  />
  <d-line
    x1={180} y1={25} x2={340} y2={25} color="tomato" strokeWidth={6}
    onLength={0} offLength={14} strokeCap="round"
  />
  <d-line
    x1={180} y1={65} x2={340} y2={65} color="#3b82f6" strokeWidth={6}
    onLength={24} offLength={10}
  />
</view>
```

![A dashed rectangle, a line of points and a dashed line](/images/core/paint-dashes@2x.png)

{{ fields packages/core/src/types.d.ts DashProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `onLength` | none | The length of a dash. `0` with round caps draws points. |
| `offLength` | none | The length of a gap. The stroke is dashed only when both lengths are set. |
| `dashOffset` | `0` | Moves the pattern along the shape. |
| `pathLength` | none | The length that the full shape counts as. Refer to the text below. |

For dashes that move all the time, write `dashOffset` in each frame.

With `pathLength={1}`, the lengths are parts of the shape. `onLength={0.7}
offLength={1}` draws the first 70 percent. A [transition](/core/transitions/)
of `onLength` from 0 to 1 then draws the shape from its start to its end:

```tsx nocheck
<d-path
  d={signature}
  color="white"
  drawStyle="stroke"
  strokeWidth={3}
  pathLength={1}
  offLength={1}
  onLength={1}
  transition={{
    onLength: { duration: 900, curve: "ease-in-out", from: 0 },
  }}
/>
```

A path with more than one part starts the pattern again at each part.

## Shadow

`<rect>`, `<oval>` and `<path>` can have one shadow. The fields are the fields
of `box-shadow` in CSS:

```tsx picture=paint-shadow size=380x140
<view flexDirection="row" gap={40} padding={10}>
  <rect
    width={90} height={70} radius={12} color="#f8fafc"
    shadow={{ y: 6, blur: 16, color: "#000" }}
  />
  <rect
    width={90} height={70} radius={12} color="#f8fafc"
    shadow={{ blur: 24, spread: 4, color: "tomato" }}
  />
</view>
```

![A card with a dark shadow and a card with a red glow](/images/core/paint-shadow@2x.png)

{{ fields packages/core/src/types.d.ts ShadowProps }}

| Field | Default | Description |
| --- | --- | --- |
| `color` | required | The color of the shadow. |
| `x`, `y` | `0` | Moves the shadow. |
| `blur` | `0` | How soft the edge is, in pixels. |
| `spread` | `0` | Makes the shadow larger than the shape. A `<path>` cannot have it. |

A transition can animate a `shadow` as one value, also from and to no shadow.

## Blend modes

`blendMode` combines the color of the element with the pixels that are below
it. The names are the names of CSS, plus the compositing modes of the canvas:

{{ values packages/core/src/types.d.ts BlendMode }}

```tsx picture=paint-blend size=380x130
<view height={90}>
  <d-oval x={20} y={0} w={90} h={90} color="#ef4444" />
  <d-oval
    x={75} y={0} w={90} h={90} color="#22c55e" blendMode="screen"
  />
  <d-oval x={200} y={0} w={90} h={90} color="#ef4444" />
  <d-oval
    x={255} y={0} w={90} h={90} color="#22c55e" blendMode="plus"
  />
</view>
```

![Two pairs of circles that mix their colors](/images/core/paint-blend@2x.png)

`"plus"` adds the two colors. It is the best mode for light, for example a glow
or a particle.
