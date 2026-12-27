# `<path>`

Also available as `<d-path>`, the [detached](/core/detached/) form.

A path draws a free shape with curves. You give the shape as an SVG path
string.

```tsx picture=path size=380x130
<view flexDirection="row" gap={40} justifyContent="center">
  <path
    color="tomato"
    d="M45 82 C0 48 0 4 25 4 Q40 4 45 20 Q50 4 65 4 C90 4 90 48 45 82"
  />
  <path
    color="#3b82f6"
    drawStyle="stroke"
    strokeWidth={5}
    strokeCap="round"
    d="M 5 60 C 45 -30 75 140 120 25"
  />
</view>
```

![A filled heart and a curved line](/images/core/path@2x.png)

Use `<d-path>` to put a shape at a position, for example an icon in a drawing:

```tsx picture=d-path size=380x110
<view padding={24} alignItems="center">
  <d-rect color="#1b2440" radius={12} />
  <d-path
    x={20} y={22} d="M 2 14 L 11 23 L 28 4" color="#4ade80"
    drawStyle="stroke" strokeWidth={4}
  />
  <text color="white">Saved</text>
</view>
```

![A check mark in a card](/images/core/d-path@2x.png)

## Props

{{ element path d-path }}

| Prop | Default | Description |
| --- | --- | --- |
| `d` | empty | The shape, as an SVG path string. You cannot clear it with `null`. |
| `fillRule` | `"nonzero"` | Which parts are inside when the outline crosses itself. Use `"evenodd"` for shapes with holes. |
| `color` | gray | The color or the gradient of the fill and the stroke. |
| `drawStyle` | `"fill"` | Selects the fill, the stroke, or both. |
| `strokeWidth` | `1` | The width of the stroke. The outline is in the center of it. |
| `shadow` | none | One [shadow](/core/paint/#shadow) of what the path draws. It cannot have a `spread`. |

The two forms also take these props:

- [Paint](/core/paint/): the ends and the corners of the stroke, dashes, and
  blend modes.
- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` animates a change of a prop.

## Position and size

The string `d` sets the size of a `<path>`. The [layout](/core/layout/) uses
this size for its box. The runtime does not scale the shape to a different box.
To scale a shape, put it in a [`<view>`](/core/view/#designsize) with a
`designSize`.

The coordinates start at the top left of the box. Thus, begin the shape at 0. A
shape that begins at a larger number goes out of its box.

A `<d-path>` takes only a position:

{{ element d-path }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | Moves the shape, in the coordinates of the parent. |

The bounds of a path are its outline plus the stroke. `getBoundingBox` and a
capture use these bounds, not the box of the parent.

## Animation

To animate the shape, you must build the string `d` again, and the runtime
parses it again. For a shape that changes in each frame, use a
[`<line>`](/core/line/) with `points`.

A change of the paint is fast, because the runtime keeps the parsed shape. For
example, animate a dash to draw the path from its start to its end. Refer to
[Dashes](/core/paint/#dashes).

## SVG files

To draw a full SVG document, use `parseSvg`. It returns one tree of detached
elements, with the paths, the colors and the gradients of the document. The
example `packages/core/examples/parse-svg.tsx` shows how to draw this tree.
