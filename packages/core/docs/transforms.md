# Transforms

Transform props apply after layout, at composite time. Nothing re-records and
nothing reflows, on a laid-out `view` as much as on a `d-view`, so these are
the props to animate.

They live on `ViewOwnProps`, which means both `view` and `d-view` have them;
see [elements](/core/elements/).

{{ decl packages/core/src/types.d.ts TransformProps }}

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
box's own coordinates, with the top-left at (0,0). This is SVG's `transform`
on a `<g>`.

Use it to turn an authored group about its authored origin. You do not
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
with the frame. For a rigid turn in the parent's space, put the rotating view
in a view that holds the frame:

```tsx nocheck
<d-view transform={m()}>
  <d-view rotate={angle()}>...</d-view>
</d-view>
```

`transform` takes exactly six finite numbers. `null` sets it back to the
identity. Any other value throws an error. You cannot animate it. Animate the
scalar props in it.

## Origin

`originX` and `originY` are the point rotation and scale pivot around, split
per axis to match the engine's `x`/`y` prop convention.

{{ decl packages/core/src/types.d.ts OriginX }}

{{ decl packages/core/src/types.d.ts OriginY }}

A percentage origin tracks the layout size with no reactive wiring of your
own. On a `d-view` there is no box, so the origin defaults to the view's local
`(0,0)` - the origin its children's coordinates are authored against - and
`pct()` or keyword origins resolve against the inherited box, which is rarely
what you want. Pivot a `d-view` around its content by setting the origin in
pixels.

## Opacity

`opacity` is group opacity: the children composite together and then fade as a
whole, like CSS. It costs a compositing layer while below 1, unless the view
is a `repaintBoundary`, where it is hoisted to composite time for free.

To fade a single primitive, put the alpha in its `color` instead. Paint alpha
costs nothing.
