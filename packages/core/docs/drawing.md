# Drawing

These elements put pixels on the screen: `rect`, `oval`, `line`, `path`,
`shader` and `texture`. They share the same paint props, and only their
geometry is different. The `shader` element is the exception. Its program
writes the pixels, thus it takes no paint props.

In the layout form, these elements have no props for their position and size
in the paint space. A shape gets its geometry from the layout box that it is
in. Thus, a `rect` with no props fills its parent. A `path` and a `line` with
`points` get their geometry from their own data. To place a shape freely, use
the [detached form](/core/detached/).

## Paint

All the drawing elements except `shader` share the props for the fill, the
stroke and the blend:

{{ decl packages/core/src/types.d.ts PaintProps }}

`color` takes a CSS color string, or a gradient from `createLinearGradient` or
`createRadialGradient`. `drawStyle` selects the fill, the stroke, or both. The
stroke props apply to the part with the stroke.

The position of the stroke is different for each element, on purpose:

- **`rect` and `oval`** paint the stroke *inside* the box, as a CSS border
  does. No part of the stroke is outside the box, where a clip could cut it.
- **`line` and `path`** paint the stroke with its center on the geometry.
  There, the geometry is the stroke itself, not a box.

## Dashing

`rect`, `oval`, `line` and `path` can have a dash pattern on their stroke:

{{ decl packages/core/src/types.d.ts DashProps }}

The pattern follows the geometry:

- On a polyline, it goes through the vertices.
- On a path, it goes along the curves. It starts again at each subpath.
- On a rect or an oval, it goes around the inset outline. This outline is
  inside the box, as the solid stroke is.

`dashOffset` moves the pattern. For dashes that move continuously, write it in
each frame. For one move, use a transition. Each dash has the caps of the
stroke. A path with `stroke-and-fill` dashes only the stroke.

`pathLength` sets the length that the geometry counts as. You can then write
the pattern in fractions of that length. With `pathLength={1}`,
`onLength={0.77} offLength={1}` draws the first 77%. A transition of
`onLength` from 0 to 1 draws the geometry from its start to its end. This is
the known SVG method to animate a line drawing, but you do not have to know
the length.

## rect

{{ decl packages/core/src/types.d.ts RectProps }}

For a dashed rect, for example a selection rectangle or a drop zone, put the
dash props on the rect. Refer to Dashing above. The pattern starts on the top
edge, after the top-left corner, and runs clockwise.

## oval

{{ decl packages/core/src/types.d.ts OvalProps }}

An oval dashes as a rect does. The pattern starts at 3 o'clock and runs
clockwise.

## line

{{ decl packages/core/src/types.d.ts LineProps }}

A laid-out `<line>` without `points` draws a diagonal of its box, from the
top left to the bottom right. In practice, it is a horizontal or vertical
rule: give it a thin box. Only the detached form has endpoints. Thus, use
`d-line` for connectors and for lines at an angle.

With `points`, the laid-out form and the detached form both draw a polyline. It is a flat array
`[x0, y0, x1, y1, ...]` or a `Float32Array`, and `closed` is optional. To
animate a polyline, write a new array. The runtime parses nothing. For curves,
use a path.

## path

{{ decl packages/core/src/types.d.ts PathProps }}

`d` is an SVG path string. When the geometry is numbers that animate, use a
`line`: its endpoints, or the `points` of a polyline. To animate a path, you
build its `d` string again. To animate a line, you write one number or one
array.

A path dashes as a line does (refer to Dashing above). The pattern starts
again at each subpath. A write to a dash prop changes only the paint. The
runtime does not parse the `d` again.

## shader

A paint shader that draws directly into the frame, over the box of the
element. `src` is a paint shader id from `createPaintShader`. The program
writes the pixels. It uses no offscreen texture. Refer to
[Shaders](/core/shaders/) for the contract, and for the programs that stay a
shader texture.

{{ decl packages/core/src/types.d.ts ShaderProps }}

## texture

A GPU texture: a decoded image, a camera frame, a video frame, or a render
target of a shader. `src` is a texture id, never a URL. Thus, all the sources
of pixels have the same type of id.

{{ decl packages/core/src/types.d.ts TextureProps }}

## Logo

`Logo` is the SolidRT brand mark as a component. It is the puzzle of seven
segments that the welcome screen of a new project and the player draw. It is a
square `view` of `size` pixels. Each segment is a `d-path` with a gradient
fill.

{{ decl packages/core/src/logo.tsx LogoProps }}

By default, the logo is static and requests no frames. `"once"` and `"loop"`
fade the segments one after the other through `onFrame`. These forms request
frames only while they run. `"once"` stops its requests when the last segment
is visible.
