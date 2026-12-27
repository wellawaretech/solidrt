# `<line>`

Also available as `<d-line>`, the [detached](/core/detached/) form.

A line draws a segment, or a polyline through many points. Its geometry is
numbers. Thus, it is the fastest shape for a drawing that moves. For curves,
use a [`<path>`](/core/path/).

Use `<d-line>` for a segment between two points:

```tsx picture=d-line size=380x130
<view height={90}>
  <d-line
    x1={10} y1={80} x2={130} y2={10} color="tomato" strokeWidth={4}
  />
  <d-line
    points={[170, 70, 210, 20, 250, 60, 290, 10, 330, 50]}
    color="#3b82f6"
    strokeWidth={4}
    strokeCap="round"
    strokeJoin="round"
  />
</view>
```

![A segment, and a polyline through five points](/images/core/d-line@2x.png)

Use the layout form with `points` for a small drawing in a row, for example a
sparkline. The points set the size of its box:

```tsx picture=line size=380x90
<view flexDirection="row" gap={16} alignItems="center">
  <text color="white">Visitors</text>
  <line
    points={[0, 30, 30, 18, 60, 24, 90, 4, 120, 12]} color="#4ade80"
    strokeWidth={3}
  />
</view>
```

![A label with a small line chart beside it](/images/core/line@2x.png)

## Props

{{ element line d-line }}

| Prop | Default | Description |
| --- | --- | --- |
| `points` | none | The points of a polyline: `[x0, y0, x1, y1, ...]`. It replaces the segment. An odd number of values throws an error. |
| `closed` | `false` | Adds the segment from the last point to the first point. |
| `color` | gray | The color or the gradient of the line. |
| `strokeWidth` | `1` | The width of the line. The points are in the center of it. |
| `drawStyle` | `"stroke"` | With `"fill"`, a polyline is a filled polygon. A segment has no interior, thus it has no fill. |

A line gets pointer events only near its stroke, not in all of its box. The
limit is half of `strokeWidth`, but at least 2 points. The gaps between dashes
also get the events. A filled polyline gets them in its polygon too.

The two forms also take these props:

- [Paint](/core/paint/): the ends and the corners of the stroke, dashes, and
  blend modes.
- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` animates a change of a prop.

## Position and size

A `<line>` with `points` gets the size of its box from the points. The runtime
does not scale them to a different box.

The coordinates start at the top left of the box. Thus, begin the shape at 0. A
shape that begins at a larger number goes out of its box.

A `<line>` without `points` goes from the top left to the bottom right of its
[layout](/core/layout/) box. For a separator, use a [`<rect>`](/core/rect/) with
a height of 1. For a segment at an angle, use `<d-line>`.

A `<d-line>` takes these props, in the coordinates of its parent:

{{ element d-line }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | Moves the full line: the two ends, or all points. |
| `x1`, `y1` | `0` | The start of the segment. |
| `x2` | [inherited](/core/detached/#inherited-box) | The end of the segment, on x. |
| `y2` | [inherited](/core/detached/#inherited-box) | The end of the segment, on y. |

The bounds of a line are its geometry plus the stroke. `getBoundingBox` and a
capture use these bounds, not the box of the parent.

## Animation

A `transition` can animate `x`, `y`, the two ends, `strokeWidth` and `color`.
It cannot animate `points`. To animate a polyline, write a new array in each
frame. The runtime parses nothing.

To draw a line from its start to its end, animate its dash. Refer to
[Dashes](/core/paint/#dashes).
