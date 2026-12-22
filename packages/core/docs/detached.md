# Detached elements

Every painting element has a detached twin: `d-view`, `d-rect`, `d-oval`,
`d-line`, `d-path`, `d-text`, `d-texture`. A detached element has no layout
box. It is not part of the layout at all, and instead owns its geometry in
paint-space pixels, positioned in the coordinate system of its parent.

That is the whole idea, and the reason to reach for one:

```tsx
let [x, setX] = createSignal(0)
onFrame((now) => setX(Math.sin(now / 500) * 100))

<view width={pct(100)} height={200}>
  <d-rect x={x()} y={20} w={40} h={40} color="tomato" />
</view>
```

Moving that rect writes one number to one native property. Nothing reflows,
because there is nothing in the layout to reflow. The same content as a
laid-out `<rect>` with `left={x()}` would put the layout engine on the path of
every frame.

**The layout form is the default: most of a screen - structure, panels,
labels, anything a flex or grid arrangement should place - is laid-out
elements.** Reach for the detached form for anything that moves at animation
frequency, and for free-form geometry drawn at coordinates - a chart's marks,
a diagram, an svg drawing, a particle field. A `designSize` view is not such
a reason: laid-out children resolve in design units too, so even a
fixed-design screen is built from laid-out elements, with detached geometry
only where content is genuinely drawn rather than arranged.

## What changes

A detached element composes exactly the same paint, text and pointer props as
its layout twin. One thing is swapped: the [layout](/core/layout/)
props are replaced by geometry props.

| | Layout form | Detached form |
| --- | --- | --- |
| Position | flex or grid placement, `top`/`left`, margins | `x`, `y` in the parent's coordinates |
| Size | `width`/`height` and the box it is given | `w`, `h`, defaulting to the inherited box |
| Costs a reflow | yes | no |

`d-view` is the container case: it composes `ViewOwnProps` directly (see
[elements](/core/elements/)), so it still transforms, clips and
takes input, but a layout prop on it is dropped with a one-time warning
rather than silently ignored.

`<span>` has no detached form, since an inline run never has a box of its own
to detach from.

## Geometry

Detached geometry is paint-space pixels and never affects layout. The
reverse holds too: a laid-out tile holding only detached geometry must not
be allowed to flex-shrink (wrap the row, or give it `flexShrink={0}`),
since the box shrinks and the geometry does not.

{{ decl packages/core/src/types.d.ts PositionProps }}

Most primitives add a size, defaulting to the box they inherit from their
ancestor, so a `d-rect` with only `x`/`y` still has something to draw:

{{ decl packages/core/src/types.d.ts GeometryProps }}

`d-oval` measures its box rather than a radius:

{{ decl packages/core/src/types.d.ts OvalGeometryProps }}

### The anchor

`d-rect`, `d-oval`, `d-texture` and `d-shader` place their box by its
top-left corner unless told otherwise. `anchorX`/`anchorY` name another
point of the box, as a fraction of it, to sit on `x`/`y`: the box's origin
is `(x - anchorX * w, y - anchorY * h)`. Paint, hit testing and bounds all
use the placed box, and a texture's `fit` maps its pixels inside it.

{{ decl packages/core/src/types.d.ts AnchorProps }}

The anchor is a fact about the drawing: the shoulder of an arm part, the
feet of a character. A cut-out figure is a tree of joints, one `d-view`
per joint, each part at `0, 0` with its anchor, so the part sits on the
joint and turns about it with no offset arithmetic (a `d-view`'s origin is
its own `0, 0`):

```tsx
// Each part: its rect in the sheet, its size, and where its joint is.
const PARTS = {
  upper: { srcX: 0, srcY: 0, srcW: 60, srcH: 20, w: 60, h: 20, anchorX: 0.1, anchorY: 0.5 },
  lower: { srcX: 0, srcY: 20, srcW: 50, srcH: 16, w: 50, h: 16, anchorX: 0.1, anchorY: 0.5 },
}
const ELBOW = 48

<d-view x={shoulderX} y={shoulderY} rotate={shoulder()}>
  <d-texture src={sheet} {...PARTS.upper} />
  <d-view x={ELBOW} rotate={elbow()}>
    <d-texture src={sheet} {...PARTS.lower} />
  </d-view>
</d-view>
```

A frame a sheet packer cropped (trimmed) is drawn from its crop: pass the
crop as `srcX`/`srcY`/`srcW`/`srcH` and `w`/`h`, and an anchor relative to
the crop. With the frame's anchor `frameAnchorX` over its untrimmed
`sourceW`, and the crop `cropW` wide at `offsetX` inside it:
`anchorX = (frameAnchorX * sourceW - offsetX) / cropW`, and the same on y.
Core knows no frames; `@solidrt/2d` applies trims itself.

`d-text` is boxed or anchored. Boxed, it wraps at `w` or at the inherited
box, and `textAlign` aligns lines inside that width. Anchored (`anchorX`
set to `"start"`, `"middle"` or `"end"`), `x` is a point on the line (SVG's
`text-anchor`) and the text does not wrap unless given a `w`; that is the
form for labels. Text's anchor takes keywords, not fractions: its
references are its lines, not a box. Its reported bounds are the laid-out
paragraph, with `w`/`h` overriding a side each:

{{ decl packages/core/src/types.d.ts TextGeometryProps }}

`d-path` takes only a position, since its size is whatever its `d` string
draws. `d-line` has no width and height either: its geometry is its two
endpoints (or, as a polyline, its `points`), offset as a whole by `x`/`y`,
which is what makes it the primitive to reach for when the geometry moves.
Both report their bounds
(getBoundingBox, the tree, a capture) as that geometry plus the stroke, not
the inherited box:

{{ decl packages/core/src/types.d.ts LineGeometryProps }}

## The other x and y

`x` and `y` also appear on [transform](/core/transforms/) props,
where they mean a post-layout subtree translation and exist on laid-out views
too. The two never collide on one element: on a `d-*` primitive `x`/`y` is
where the geometry is drawn, and on a `view` or `d-view` it is a translation
applied to the whole subtree. Both are cheap; neither triggers layout.
