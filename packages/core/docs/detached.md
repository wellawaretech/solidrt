# Detached elements

Each element that paints has a detached form: `d-rect`, `d-oval`, `d-line`,
`d-path`, `d-text`, `d-texture` and `d-shader`. A `view` has one too:
`d-view`. A detached element has no layout box, and it is not part of the
layout. It has its own geometry, in pixels of the paint space. The coordinate
system of its parent gives its position.

This is the reason to use one:

```tsx nocheck
let [x, setX] = createSignal(0)
onFrame((now) => setX(Math.sin(now / 500) * 100))

<view width={pct(100)} height={200}>
  <d-rect x={x()} y={20} w={40} h={40} color="tomato" />
</view>
```

To move this rect, the app writes one number to one native property. No
layout pass starts, because the rect is not in the layout. With a laid-out
`<rect>` and `left={x()}`, each frame would start a layout pass.

**The layout form is the default.** Use laid-out elements for most of a
screen: the structure, the panels and the labels. Use them for all that a
flex or grid arrangement places.

Use the detached form for these things:

- All that moves in each frame.
- Free geometry that you draw at coordinates: the marks of a chart, a
  diagram, an SVG drawing, a particle field.

A `designSize` view is not a reason to use the detached form. The laid-out
children of that view also resolve in design units. Thus, you build a screen
with a fixed design from laid-out elements too. Use detached geometry only
for content that you draw, not for content that you arrange.

## What changes

A detached element takes the same paint, text and pointer props as its layout
form. Only one thing is different: geometry props replace the
[layout](/core/layout/) props.

| | Layout form | Detached form |
| --- | --- | --- |
| Position | flex or grid placement, `top`/`left`, margins | `x`, `y` in the coordinates of the parent |
| Size | `width`/`height` and the box that it gets | `w`, `h`, with the inherited box as the default |
| A change starts a layout pass | yes | no |

`d-view` is the container. It takes `ViewOwnProps` directly (refer to
[elements](/core/elements/)). Thus, it transforms, clips and takes input as a
`view` does. A `d-view` drops a layout prop and gives a warning one time.

`<span>` has no detached form. A run in a line never has a box of its own,
thus it has nothing to detach from.

## Geometry

Detached geometry is in pixels of the paint space, and it never has an effect
on the layout.

When a laid-out tile contains only detached geometry, do not let the tile
shrink in a flex row. The box shrinks, but the geometry does not. Wrap the
row, or give the tile `flexShrink={0}`.

{{ decl packages/core/src/types.d.ts PositionProps }}

Most of the elements add a size. The default size is the box that the element
inherits from its ancestor. Thus, a `d-rect` with only `x`/`y` still has a
size to draw:

{{ decl packages/core/src/types.d.ts GeometryProps }}

`d-oval` takes the size of its box, not a radius:

{{ decl packages/core/src/types.d.ts OvalGeometryProps }}

### The anchor

By default, the top-left corner of the box of a `d-rect`, `d-oval`,
`d-texture` or `d-shader` is at `x`/`y`. `anchorX`/`anchorY` select a
different point of the box to put there. Give them as a fraction of the box.
The origin of the box is then `(x - anchorX * w, y - anchorY * h)`. The paint,
the hit test and the bounds all use this box. The `fit` of a texture maps its
pixels in this box.

{{ decl packages/core/src/types.d.ts AnchorProps }}

The anchor is a property of the drawing, for example the shoulder of an arm
part, or the feet of a character. A cut-out figure is a tree of joints, with
one `d-view` for each joint. Each part is at `0, 0` with its anchor. Thus, the
part sits on the joint and turns about it. You do not calculate an offset,
because the origin of a `d-view` is its own `0, 0`:

```tsx nocheck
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

A sheet packer can crop (trim) a frame. Draw such a frame from its crop:

1. Give the crop as `srcX`/`srcY`/`srcW`/`srcH` and `w`/`h`.
2. Give an anchor that is relative to the crop.

To calculate that anchor, use these values:

- `frameAnchorX`: the anchor of the frame, as a fraction of its untrimmed
  width `sourceW`.
- `cropW`: the width of the crop.
- `offsetX`: the position of the crop in the untrimmed frame.

The anchor is `anchorX = (frameAnchorX * sourceW - offsetX) / cropW`. Do the
same on y. Core does not know frames. `@solidrt/2d` applies the trim itself.

### Text

`d-text` has a box or an anchor:

| Form | Position | Wrap | Alignment |
| --- | --- | --- | --- |
| With a box (no `anchorX`) | `x`/`y` is the corner of the box. | At `w`, or at the inherited box. | `textAlign` aligns the lines in that width. |
| With an anchor (`anchorX` is `"start"`, `"middle"` or `"end"`) | `x` is a point on the line, as `text-anchor` in SVG. | No wrap, unless you give a `w`. | Without a `w`, `textAlign` defaults to the side of the anchor. |

Use the form with an anchor for labels. The anchor of a text takes keywords,
not fractions. It refers to the lines of the text, not to a box. The bounds
that a `d-text` reports are those of the laid-out paragraph. `w` and `h` each
replace one side of the bounds:

{{ decl packages/core/src/types.d.ts TextGeometryProps }}

### Paths and lines

`d-path` takes only a position. Its `d` string gives its size.

`d-line` also has no width and height. Its geometry is its two endpoints, or
the `points` of a polyline. `x`/`y` moves all of it. Thus, use a `d-line` for
geometry that moves.

A `d-path` and a `d-line` report this geometry plus the stroke as their
bounds, not the inherited box. This applies to `getBoundingBox`, to the tree
and to a capture:

{{ decl packages/core/src/types.d.ts LineGeometryProps }}

## The other x and y

`x` and `y` are also [transform](/core/transforms/) props. There, they move
the full subtree after the layout, and laid-out views have them too. The two
meanings are never on the same element:

- On a `d-*` element that paints, `x`/`y` is the position where it draws its
  geometry.
- On a `view` or a `d-view`, `x`/`y` moves the full subtree.

Both are fast. They do not start a layout pass.
