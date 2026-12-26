# Shaders

Three places take a shader:

- The `shader` prop on `window` runs a program over the finished frame.
- The `shader` prop on `view` runs a program over the rasterized subtree of
  the view.
- The `shader` element draws a paint shader into the frame.

All three are declarative. The shader draws while it is declared. When you
remove it, its resources go away.

The window and view programs come from the raw shading layer in
`@solidrt/core/gpu`. Use `compileFragmentProgram` for a fragment body. Use
`compileShader` and `linkProgram` for a vertex stage of your own. The
`shader` element takes a paint shader from `createPaintShader` (refer to
Paint below).

## The fragment contract

One fragment contract applies to `createShaderTexture`, `createPaintShader`
and `compileFragmentProgram`. A fragment body for one of them runs without
changes in the other two, and as a window or view program:

- `vUV` is 0..1 over the output. Its origin is the top-left corner. This is
  also true for the window.
- `iResolution` is the output size in physical pixels.
- `fragColor` is the output, premultiplied.
- The header declares these names. The runtime adds it by default. A complete
  source with its own `#version` line sets `header: false`.
  `createPaintShader` has no such option: it always adds the header.

A raw window program has its own vertex stage. That vertex stage must flip
the v coordinate, because the window framebuffer is y-up. A raw view
program does not flip.

## The glsl tag

Write each inline GLSL source with the `glsl` tag. Use the tag for a full
shader and for a piece that you put into a shader. The tag returns the source
unchanged. Editors use the tag to highlight GLSL. A production build removes
the comments from a tagged source. An untagged string keeps its comments.

| Import from | Use it in |
| --- | --- |
| `@solidrt/core/gpu` | Code that also makes shaders or textures. |
| `@solidrt/core/shaders` | A module that must not import the GPU or the UI, for example a module that a flux test loads. |

## Live coding

For a source that changes while the app runs, use
`createShaderTextureMemo`. When the source changes, the memo compiles the
new source in the background. The current texture stays on the screen until
the compile is complete. Then the accessor changes to the new texture. If
the compile fails, `onError` gets the error and the last good texture stays.
To change the texture in the same effect run, set `compile: "sync"`. This
stops the app for the time of the compile.

For a window, view or paint shader, compile the new source with
`compileFragmentProgramAsync` or `createPaintShaderAsync`. Change the prop
when the promise resolves.

## The shared contract

The window pass and the view pass bind their input as
`uniform sampler2D uSource`. Its origin is the top-left corner, as for each
sampled texture in the engine. The two passes fill `iResolution` by name, with
the size of the pass in physical pixels.

The two passes also fill the uniforms from `params` by name, at the next real
repaint:

- A number sets a scalar.
- A flat array of numbers sets the declared GLSL type. A `vec2`, `vec3` or
  `vec4` takes 2, 3 or 4 numbers. A `mat4` takes 16 numbers, in column-major
  order.

## Window

{{ decl packages/core/src/types.d.ts WindowShaderProps }}

The window pass draws triangles without attributes. The vertex stage finds
each vertex from `gl_VertexID`. `vertexCount` is the number of vertices. The
default is one triangle that covers the window.

## View

The shader of a view needs a snapshot boundary
(`repaintBoundary="snapshot"`). The costs are thus the costs of a snapshot.
This requirement is explicit on purpose. Without the boundary, the runtime
ignores the shader and gives a warning.

{{ decl packages/core/src/types.d.ts ViewShaderProps }}

The pass is separate from the change of the content. When you animate `params`
over a static subtree, only the pass runs again, on the stored snapshot. The
runtime does not rasterize the subtree again.

The effect samples only the pixels of the subtree. You can change the colors
of a panel, warp it or dissolve it. You cannot use the pixels that are
*behind* the panel. The hit test uses the geometry of the layout. Thus, a
distortion moves the pixels, but not the hit targets.

`outset` adds a transparent margin on each side of the rasterized canvas. Use
it for an effect that writes outside the edge, for example a glow or a drop
shadow.

## Paint

A paint shader is a fragment program that a `shader` element draws directly
into the frame. It draws as one quad over the box of the element. It draws
under the transform and the clips of the frame. It uses no offscreen texture.

Make the program with `createPaintShader`. Give the id to `src`.

```tsx nocheck
import { createPaintShader, glsl } from "@solidrt/core/gpu"

let plasma = createPaintShader(glsl`
  uniform float uTime;
  void main() {
    vec2 p = vUV * 2.0 - 1.0;
    fragColor = vec4(vec3(0.5 + 0.5 * sin(p.x * 6.0 + uTime)), 1.0);
  }
`)

<shader src={plasma} params={{ uTime: t() }} width={240} height={160} />
```

The fragment contract is the contract of `createShaderTexture`. Thus a source
for a shader texture works without changes:

- `vUV` is 0..1 over the box. Its origin is the top-left corner.
- `iResolution` is the box in device pixels.
- `fragColor` is premultiplied. The runtime composites it source-over.
- `params` sets the uniforms by name. `textures` sets the `sampler2D` inputs
  by name.
- The source has no `#version` line. The runtime supplies the header.
- Read the position from `vUV` or `vUV * iResolution`. Do not read
  `gl_FragCoord`: in the frame it is the window pixel, not the box pixel.

{{ decl packages/core/src/types.d.ts ShaderProps }}

Use the correct route for each program:

- A program that only generates the pixels of one box is a `shader` element.
- A program whose output something else samples is a shader texture.
- A program that samples its own output (`uSource`, `uPrevious`, a feedback
  pass) is a shader texture.

A shader texture draws into a texture first, and a `texture` element then
draws that texture. A paint shader removes these costs: one render pass and
one texture for each panel, and the resampling of that texture. It draws at
the resolution of the box.

`destroyPaintShader` frees a paint shader. In a reactive scope,
`createPaintShader` frees it when the owner is disposed.
