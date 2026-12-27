# Elements

A SolidRT app is a tree of elements. There is no DOM: each JSX element is a
node in the native render tree. There are ten:

| Element | What it is for | Detached form |
| --- | --- | --- |
| [`<window>`](/core/window/) | The window of the app. It is the root of the tree. | none |
| [`<view>`](/core/view/) | A box that arranges, moves and clips other elements. | `<d-view>` |
| [`<text>`](/core/text/) | A paragraph. | `<d-text>` |
| [`<span>`](/core/text/#span) | A part of a text with its own style. | none |
| [`<rect>`](/core/rect/) | A rectangle: a background, a border, a bar. | `<d-rect>` |
| [`<oval>`](/core/oval/) | A circle or an ellipse. | `<d-oval>` |
| [`<line>`](/core/line/) | A segment, or a polyline through many points. | `<d-line>` |
| [`<path>`](/core/path/) | A free shape, from an SVG path string. | `<d-path>` |
| [`<texture>`](/core/texture/) | An image, a camera, a video, or the output of a shader. | `<d-texture>` |
| [`<shader>`](/core/shader/) | A box that a GPU program fills. | `<d-shader>` |

The layout places the elements in the first column. A
[detached](/core/detached/) element has its own position.

The pictures on these pages show the result of the code above them, on a dark
background.

## Shared props

Many elements take the same props. Each group has its own page:

| Group | On these elements |
| --- | --- |
| [Layout](/core/layout/) | All elements, but not the detached forms and `<span>`. |
| [Paint](/core/paint/) | `<text>`, `<rect>`, `<oval>`, `<line>`, `<path>`, `<texture>`, and their detached forms. |
| [Transforms](/core/transforms/) | `<view>` and `<d-view>`. |
| [Transitions](/core/transitions/) | All elements, but not `<span>`. |
| [Input](/core/input/) | All elements. |

To turn or to scale a shape, put it in a `<d-view>`. The shapes have no
transforms of their own.

## ref

All elements take a `ref`. It gives you the node, for example to measure it or
to move the focus to it:

```tsx
import { setFocus } from "@solidrt/core"

function Field() {
  let node!: { id: number }
  return (
    <view
      ref={node}
      height={40}
      onPointerDown={() => setFocus(node.id)}
    >
      <d-rect color="#1b2440" radius={8} />
    </view>
  )
}
```

A `ref` can also be a function. It gets the node.

## Clear a prop

To set a prop back to its default, write `undefined` or `null` to it. Thus, a
prop can come from a value that is not always there:

```tsx nocheck
<view scale={style()?.scale}>
```

These props are the exceptions. They must have a value:

- The `d` of a `<path>`.
- The `title` and the `fullscreen` of a `<window>`.

The `params` of a `<texture>` and a `<shader>` have no default. A cleared
`params` keeps its last values.

A value of the wrong type throws an error.

## Logo

`Logo` is not an element, but a component of Core. It draws the SolidRT logo:

```tsx picture=logo size=380x130
import { Logo } from "@solidrt/core"

<Logo size={90} />
```

![The SolidRT logo](/images/core/logo@2x.png)

{{ fields packages/core/src/logo.tsx LogoProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `size` | `100` | The width and the height, in pixels. |
| `animation` | `"none"` | `"once"` shows the parts one after the other. `"loop"` repeats this. |
