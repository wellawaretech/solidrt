# Transforms

The runtime applies the transform props after the layout, when it composites
the frame. A change does not record the content again, and it does not start a
layout pass. This is true for a laid-out `view` and for a `d-view`. Thus,
these are the props to animate.

They are part of `ViewOwnProps`, thus `view` and `d-view` both have them.
Refer to [elements](/core/elements/).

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
about. There is one prop for each axis, as for `x` and `y`.

{{ decl packages/core/src/types.d.ts OriginX }}

{{ decl packages/core/src/types.d.ts OriginY }}

An origin in percent follows the size of the layout box. You write no
reactive code for it.

A `d-view` has no box. Thus, its default origin is its local `(0,0)`. This is
also the origin of the coordinates of its children. On a `d-view`, `pct()` and
the keywords resolve against the inherited box, which is usually not what you
want. To turn a `d-view` about its content, set the origin in pixels.

## Opacity

`opacity` is the opacity of the group, as in CSS. The runtime composites the
children together, and then fades them as one. While the value is below 1,
this needs an extra compositing layer. A `repaintBoundary` view is the
exception: the runtime applies the opacity when it composites the view, at no
extra cost.

To fade only one element, put the alpha in its `color`. The alpha of a paint
costs nothing.
