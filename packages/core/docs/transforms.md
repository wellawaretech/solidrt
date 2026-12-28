# Transforms

The transform props move, turn and scale a [`<view>`](/core/view/) with all that
is in it. `<view>` and `<d-view>` have them.

```tsx picture=transforms size=380x130
<view flexDirection="row" gap={50} padding={15}>
  <view width={60} height={60} rotate={0.3}>
    <d-rect color="tomato" radius={8} />
  </view>
  <view width={60} height={60} scale={1.3}>
    <d-rect color="#3b82f6" radius={8} />
  </view>
  <view width={60} height={60} rotateY={0.9} perspective={200}>
    <d-rect color="#facc15" radius={8} />
  </view>
</view>
```

![A square that is turned, a larger square, and a square in perspective](/images/core/transforms@2x.png)

The runtime applies them after the layout. A change does not start a layout
pass, and it does not draw the content again. Thus, these are the props to
animate.

{{ fields packages/core/src/types.d.ts TransformProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | Moves the view, in pixels. |
| `rotate` | `0` | Turns the view clockwise, in radians. |
| `scale` | `1` | Scales the view on both axes. |
| `scaleX`, `scaleY` | `1` | Scales the view on one axis. `scaleX={-1}` is a mirror. |
| `rotateX`, `rotateY` | `0` | Turns the view in 3D, in radians. Set `perspective` too, or the view only looks smaller on one axis. |
| `perspective` | none | The distance of the viewer, in pixels. A small number gives a strong effect. It gives no depth to the children: they stay on the plane of the view. |
| `originX` | the center | The point to turn and scale about, on x. Refer to [Origin](#origin). |
| `originY` | the center | The same, on y. |
| `transform` | none | A matrix. Refer to [The transform frame](#the-transform-frame). |
| `opacity` | `1` | Fades the view, from 0 to 1. Refer to [Opacity](#opacity). |
| `scrollX`, `scrollY` | `0` | Moves the content of the view in its box, in pixels. A positive value moves it to the left or up. `onScroll` tells you the offset of each frame. Refer to [Measuring](/core/layout/#measuring). |

## Composition order

The runtime applies the props in this order. A point goes through the steps
from the first to the last.

1. The `designSize` fit (content only).
2. Move the origin to (0,0).
3. `rotate`.
4. Scale by `scale * scaleX` and `scale * scaleY`.
5. `rotateX`, `rotateY`, `perspective`.
6. Move the origin back, then translate by `x`, `y`.
7. `transform`.

`scale` multiplies `scaleX` and `scaleY`. `scale={2} scaleX={-1}` is a
factor of -2 on x and 2 on y, in every write order. A `scale` transition
keeps a `scaleX={-1}` mirror.

## The CSS mapping

| CSS | SolidRT |
| --- | --- |
| `rotate: 10deg` | `rotate={10 * Math.PI / 180}` (radians, clockwise on screen) |
| `scale: 2` | `scale={2}` |
| `scale: 2 1` | `scaleX={2} scaleY={1}` |
| `translate: 10px 20px` | `x={10} y={20}` |
| `transform-origin: 0 50%` | `originX={0} originY={pct(50)}` |
| `perspective` on the parent | `perspective` on the element that rotates |
| `transform: matrix(a, b, c, d, e, f)` | `transform={[a, b, c, d, e, f]}` |

CSS has no `rotateX`, `rotateY`, `scaleX` or `scaleY` properties. SolidRT
keeps one number for each axis, because a transition animates one number.

## The transform frame

`transform` is the frame that the other props work in. It is the last step,
and it is not relative to the origin. The runtime applies the matrix in the
coordinates of the box, with the top-left at (0,0). This is the `transform`
of SVG on a `<g>`.

Use it to turn a group about the origin that its author gave it. You do not
calculate an origin:

```tsx
import type { Component } from "solid-js"

type Sextet = [number, number, number, number, number, number]

let Hand: Component<{ matrix: Sextet; angle: number }> = (props) => (
  <d-view transform={props.matrix} rotate={props.angle}>
    <d-rect x={-2} y={-40} w={4} h={40} color="black" />
  </d-view>
)
```

A `rotate` in a frame that is not uniform, or that is skewed, changes shape
with the frame. For a rigid turn in the space of the parent, put the view
that rotates in a view that holds the frame:

```tsx nocheck
<d-view transform={m()}>
  <d-view rotate={angle()}>...</d-view>
</d-view>
```

`transform` takes exactly six finite numbers. `null` sets it back to the
identity. Any other value throws an error. You cannot animate it. Animate the
scalar props in it.

## Origin

`originX` and `originY` are the point that the rotation and the scale turn
about. A number is pixels, from the top left of the box. `pct(50)` and the words
`"left"`, `"center"`, `"right"`, `"top"` and `"bottom"` follow the size of the
box.

A `<d-view>` has no box. Thus, its default origin is its own `0, 0`, which is
also the origin of its children. To turn a `<d-view>` about a different point,
set the origin in pixels. Do not use `pct()` or a word on a `<d-view>`. They
apply to the [inherited box](/core/detached/#inherited-box).

## Opacity

`opacity` is the opacity of the group, as in CSS. The runtime composites the
children together, and then fades them as one. While the value is below 1,
this needs an extra compositing layer. A `repaintBoundary` view is the
exception: the runtime applies the opacity when it composites the view, at no
extra cost.

To fade only one element, put the alpha in its `color`. The alpha of a paint
costs nothing.
