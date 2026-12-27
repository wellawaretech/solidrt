# `<shader>`

Also available as `<d-shader>`, the [detached](/core/detached/) form.

A `<shader>` fills its box with the output of a GPU program: a moving gradient,
noise, a glow. The program is a paint shader. It draws directly into the
frame, and it uses no texture.

```tsx picture=shader size=380x150
import { createPaintShader, glsl } from "@solidrt/core/gpu"

let waves = createPaintShader(glsl`
  uniform float uTime;
  void main() {
    float wave = sin(vUV.x * 12.0 + uTime) * 0.15 + 0.5;
    float light = smoothstep(0.25, 0.0, abs(vUV.y - wave));
    vec3 night = vec3(0.07, 0.1, 0.2);
    vec3 glow = vec3(1.0, 0.45, 0.35);
    fragColor = vec4(mix(night, glow, light), 1.0);
  }
`)

<shader src={waves} params={{ uTime: 1 }} height={110} radius={16} />
```

![A glowing wave in a box with round corners](/images/core/shader@2x.png)

To animate the picture, write a signal to `params`. Only this element paints
again:

```tsx nocheck
let [time, setTime] = createSignal(0)
onFrame((ms) => setTime(ms / 1000))

<shader src={waves} params={{ uTime: time() }} height={110} />
```

Without a size, a `<d-shader>` fills the view that it is in. Use it as a
background:

```tsx nocheck
<view padding={24}>
  <d-shader src={waves} params={{ uTime: time() }} />
  <text color="white">In front of the waves</text>
</view>
```

## Props

{{ element shader d-shader }}

| Prop | Default | Description |
| --- | --- | --- |
| `src` | none | The paint shader id from `createPaintShader`. Without it, the element draws nothing. |
| `params` | none | The values of the uniforms, by name. An unknown name throws an error. |
| `textures` | none | The textures of the `sampler2D` inputs, by name. |
| `radius` | `0` | Cuts the corners round. An array gives each corner: top left, top right, bottom right, bottom left. |

The two forms also take these props:

- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` can animate `radius`. It
  cannot animate `params`.

The program writes the pixels. Thus, a `<shader>` does not take `color` or the
other paint props.

A value in `params` agrees with the type of the uniform:

| Type in GLSL | Value |
| --- | --- |
| `float`, `int` | A number. |
| `vec2`, `vec3`, `vec4` | An array of 2, 3 or 4 numbers. |
| `mat4` | An array of 16 numbers, in column-major order. |

The runtime checks the names when the element has a `src`. Without a `src`, the
element holds `params` and `textures`, and checks them when the `src` arrives.

After a change of `src`, the element keeps its `params` and `textures`. The new
program ignores a name that it does not have, and a value that does not agree
with its type. When `params` or `textures` changes together with `src`, put
`src` first in the JSX. The runtime writes the props in that order, and it
checks each name against the current program.

## Position and size

A `<shader>` gets its box from the [layout](/core/layout/). It has no content.
Thus, give it a size, or let the parent stretch it.

A `<d-shader>` takes its position and its size as props, in the coordinates of
its parent:

{{ element d-shader }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | The position of the anchor point of the box. |
| `w` | [inherited](/core/detached/#inherited-box) | The width. |
| `h` | [inherited](/core/detached/#inherited-box) | The height. |
| `anchorX`, `anchorY` | `0` | The [anchor](/core/detached/#anchor): which point of the box is at `x`, `y`. `0.5` is the center. |

## The program

You write the body of a fragment shader. The runtime adds the header with
these names:

| Name | What it is |
| --- | --- |
| `vUV` | The position in the box, from 0 to 1. The origin is the top left. |
| `iResolution` | The size of the box, in device pixels. |
| `fragColor` | The output. Multiply the color by its alpha: `vec4(rgb * a, a)`. |

Do not read `gl_FragCoord`. It is the position in the window, not in the box.

`createPaintShader` throws an error when the program does not compile. When
you call it in a component, the runtime frees the program with the component.
Outside a component, call `destroyPaintShader` to free it.

Use a [shader texture](/core/gpu/) in place of a paint shader in these cases:

- A different program samples the output.
- The program samples its own previous output.

[Shaders](/core/shaders/) describes the shader of a view and of the window.
