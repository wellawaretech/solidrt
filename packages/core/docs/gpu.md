# GPU

`@solidrt/core/gpu` is the programmable part of the rendering:

- Textures that you upload.
- Shader passes that render into textures.
- Pipelines that draw your own geometry into textures.

All that it makes is a texture id. You can use a texture id in each place that
takes a texture:

- `<texture src={id} />` shows it.
- A `textures` binding samples it in a different pass.
- `readTexture` reads its pixels.

The imperative functions (`uploadTexture`, `setTargetParams`, `addDraw`,
`destroyTexture`, ...) are in the `flux:gpu` module. The
[runtime reference](/runtime/gui/gpu/) documents them. This page is about the
reactive layer over them, and about the contracts that apply to both.

## The model

A target keeps its content. The runtime does not draw it again in each frame.
When you create a target, the runtime renders it one time. After that, it
renders the target again only when something that the target uses changes:

- A param.
- A bound texture.
- A buffer that it draws from.
- Its size.

Thus, a static shader costs no passes per frame.

Sampler bindings are live dependencies. When a target renders again, each
target that has it in its `textures` also renders again. The runtime does this
in topological order. For a chain, for example a plasma pass that feeds a mesh
pipeline, you write only the uniforms of the first target. A cycle between
targets that the runtime renders causes an error.

Some passes are state, and not a function of their inputs: accumulation,
feedback, simulation. For these, use `render: "manual"`. The runtime never
renders such a target. Only `renderTarget(id)` renders it, in the order of the
calls. Usually, you call it from `onFrame`. A cycle through a manual target is
permitted.

## Three layers

- **Fused.** One call gives one texture. The program and the target have the
  same lifetime. `createShaderTexture` compiles a fragment source and renders
  it over the full target. `createPipelineTexture` does the same over your own
  vertex buffer.
- **Raw.** You call `compileShader`, `linkProgram` and `createRenderPipeline`,
  and then `createShaderTarget` for each target.
- **Draw list.** `createDrawTarget` renders many entries in one pass. This is
  a scene in one texture.

### The fused layer

Each fused create is the same as its raw calls, in one engine call.
`createShaderTexture` is
`createShaderTarget(createRenderPipeline(compileFragmentProgram(src)))`. The
target owns the program and the pipeline. The inventory shows no `programId`
for it.

### The raw layer

A pipeline is a program plus the draw state: the attribute layout, the
topology, the blend, the cull and the depth. One pipeline can be the base of
any number of targets, and a target compiles nothing. Use this layer when
targets share a program, or when the lifetimes are different.

`compileFragmentProgram` is the short form for one fragment body over the
triangle of the runtime that covers the target. It gives a normal program for
`createRenderPipeline`, `<window shader>` and `<view shader>`. A pipeline
without attributes draws 3 vertices when `vertexCount` is absent. Thus, a pass
over the full target needs no draw range.

### The draw list

Each entry has its own pipeline, buffer, params and textures. `addDraw` adds
an entry, `removeDraw` removes it, and `setDrawOrder` sorts the entries.

`@solidrt/3d` builds its scene graph on this layer. It uses nothing that this
layer does not give to you.

### Async compiles

Each call that compiles has an async form: `compileShaderAsync`,
`linkProgramAsync`, `compileFragmentProgramAsync`,
`createShaderTextureAsync`, `createPipelineTextureAsync` and
`createPaintShaderAsync`. The async form takes the same arguments and returns
a promise of the same id. Use it for a compile while the app animates, for
example in a shader editor. Use the sync form at startup.

A mistake that the call can find (a bad header, an unknown id, a size over a
limit) throws at the call. A compile or link error rejects the promise with
the message of the sync form. The promise settles at the start of a later
frame. Where `limits.parallelShaderCompile` is true, the compile does not
stop a frame.

## Creating

Each `create*` helper frees its resource when the reactive owner that created
it is disposed. Outside a reactive scope there is no owner, for example after an
`await` or in an event handler. Then the helper registers nothing, and you
must call the related `destroy*` function. In a reactive scope,
`{ autoFree: false }` stops the automatic free. Use it for resources that you build again in your own code.

`label` names the resource in the GPU inventory of the dev tools and in the
log messages of the engine.

### Textures from pixels

`createTexture` uploads an image one time. RGBA pixels are premultiplied, as
`decodeImage` gives them. An array with the wrong length throws an error.

{{ decl packages/core/src/gpu.ts createTexture }}

`createMutableTexture` makes a texture that you change later with
`uploadTexture(id, data)`. With `null`, it only reserves the memory. Write the
pixels before you use such a texture.

{{ decl packages/core/src/gpu.ts createMutableTexture }}

`createCubeTexture` takes six square faces, in this order: +X, -X, +Y, -Y, +Z,
-Z. You can also give all mip levels, as an array of six faces for each level.
Refer to [Cube maps](#cube-maps).

{{ decl packages/core/src/gpu.ts createCubeTexture }}

`createTexture3D` takes all slices in one array, slice 0 first.
`createArrayTexture` does the same for its layers. Refer to
[3D textures and array textures](#3d-textures-and-array-textures).

{{ decl packages/core/src/gpu.ts createTexture3D }}

{{ decl packages/core/src/gpu.ts createArrayTexture }}

### Textures from a shader

`createShaderTexture` compiles a fragment shader and renders it into a texture.
`params` sets the first values of the uniforms.

{{ decl packages/core/src/gpu.ts createShaderTexture }}

`createShaderTextureMemo` does the same for a shader that changes. `spec` is a
function that reads signals. A change of the size or the params keeps the id. A
change of the source compiles a new texture, and the accessor then gives its
id. With `onError`, the last good texture stays when the new source has an
error.

{{ decl packages/core/src/gpu.ts createShaderTextureMemo }}

{{ decl packages/core/src/gpu.ts ShaderSpec }}

### Textures from geometry

`createPipelineTexture` draws your own vertices with your own two shaders. The
`buffers` option gives the layout of the vertices and their buffer.

{{ decl packages/core/src/gpu.ts createPipelineTexture }}

`createShaderTarget` makes a target over a pipeline that you already have. It
compiles nothing.

{{ decl packages/core/src/gpu.ts createShaderTarget }}

`createDrawTarget` makes a target for a list of draws. Add them with `addDraw`.
With `depth: true`, all the draws share one depth buffer. With
`depth: "texture"`, a shader can also sample that depth, for example for
shadows.

{{ decl packages/core/src/gpu.ts createDrawTarget }}

These options apply to the targets:

| Option | Default | Description |
| --- | --- | --- |
| `render` | `"auto"` | With `"manual"`, only `renderTarget(id)` renders the target. |
| `loadOp` | `"clear"` | With `"load"`, a manual target keeps its last picture below the new one. |
| `clearColor` | transparent | The color of the target before the first draw. |
| `samples` | `1` | Smooth edges: 2, 4 or 8 samples for each pixel. Not with `loadOp: "load"` or `depth: "texture"`. |

## Buffers

`createBuffer` makes a buffer from an array, or an empty buffer of a number of
bytes:

{{ decl packages/core/src/gpu.ts createBuffer }}

`writeBuffer` replaces a part of it, from `byteOffset`. All targets that draw
from the buffer render again:

{{ decl packages/core/src/gpu.ts writeBuffer }}

`beginBufferWrite` is faster for a buffer that changes in each frame. It gives an
array over the memory of the runtime. Write all the values, and then call
`endBufferWrite(id)`. The array has old content at the start, and it is empty
after the end:

{{ decl packages/core/src/gpu.ts beginBufferWrite }}

The size of a buffer is fixed when you create it. The buffers of an entry are
not fixed. `setDraw` (for a target with one draw) and `setDrawBuffers` (for an
entry of a draw list) give a role a different buffer. The roles are `buffer`,
`indexBuffer` with `indexFormat`, and `instanceBuffer`.

Use this when a population needs more space than its buffer has:

1. Create a larger buffer.
2. Write it.
3. Set it on the entry.
4. Destroy the old buffer.

You can only replace a buffer in a role that the entry already has, because
the roles are part of the pipeline. The entry keeps its draw range. The
runtime checks this range again against the new sizes.

## Uniforms

You set a uniform by its name. There are two forms:

| Form | Use it for |
| --- | --- |
| `<texture src={id} params={{ uTime: t() }} />` | The usual case. It writes the params of the target at the next real repaint. |
| `setTargetParams`, `setDrawParams` | A target that no element holds. |

The value agrees with the declared type:

| Type | Value |
| --- | --- |
| scalar | a number |
| `vec2`, `vec3`, `vec4` | a flat array of 2, 3 or 4 numbers |
| `mat4` | a flat array of 16 numbers, in column-major order |
| an array | a flat array of the element size times the length |

`textures` binds `sampler2D` uniforms to texture ids in the same way.

Each write is checked at the call against the linked program:

- A name that the program does not declare throws an error. The error lists
  the active uniforms.
- A value with a length that does not agree with the declared type throws.
- A `sampler2D` in `params` throws. A uniform that is not a sampler throws in
  `textures`.
- The compiler can remove a uniform that the source declares. A write to it
  gives a warning, and the runtime skips it. Thus, one param object can drive
  more than one shader variant, and each variant can use different uniforms.

On a draw target, the `params` and `textures` of the target are the set that
all entries share. For example, you write the view-projection of a camera one
time for each move. The runtime applies the shared set before the set of each
entry. When only some entries declare a shared name, it applies only to them.

### The header

The header declares exactly what the runtime supplies:

- `#version 300 es` and the precision.
- `vUV` (in the fragment contract only).
- `fragColor`.
- `iResolution`. The runtime fills it with the target size in physical pixels.

The source declares all that the app drives, for example a time uniform. It is
a uniform as all others. Thus, if you do not declare it, you get a compile
error, and not a value that stays at zero.

Each compile entry has a `header` option. The call sets it. The runtime
never examines the source to decide.

| Entry | Default | Header text |
| --- | --- | --- |
| `compileShader` | false | stage header (no `vUV`) |
| `compileFragmentProgram` | true | fragment contract (`vUV`) |
| `createShaderTexture`, `ShaderSpec` | true | fragment contract |
| `createPipelineTexture` (both stages) | true | stage headers |
| `createPaintShader` | always (no option) | the paint header |

With `header: true`, the runtime adds the header before the source. If the
first directive of the source is `#version`, the call throws "this source
has its own #version line: pass header: false". Blank lines and comments
before the directive do not count. With `header: false`, the runtime
compiles the source as written. If the first directive is not `#version`,
the call throws "a complete source starts with #version 300 es, or pass
header: true". The defaults differ because of who owns the vertex stage.
The rule is the same for all entries.

## Sampling

You set the sampling when you create a texture:

| Option | Values | Default |
| --- | --- | --- |
| `filter` | `"linear"`, `"nearest"` | `"linear"` |
| `wrap` | `"clamp"`, `"repeat"` | `"clamp"` |
| `mipmap` | `true`, `false` | `false` |
| `anisotropy` | A number, 1 or more. It keeps a surface sharp that you see at a small angle. It needs `mipmap: true`. | `1` (off) |
| `baseLevel` | The first mip level that a shader samples. It needs `mipmap: true`. A target refuses it. | `0` |

The sampling is a property of the texture id. The `<texture>` element and the
shaders use the same state. Thus, a `"nearest"` texture shows hard pixels
everywhere when it is larger than its source. The 32-bit float formats and the
integer formats can only use `"nearest"`.

`setTextureSampling` changes all of these options but `mipmap` later, on the
same id. For a different `mipmap`, create a new texture.

### Mip chains

Without a mip chain, a shader that samples a texture at a small size skips
texels, and the result aliases. This occurs on 3d surfaces that are far away,
and on a target that you sample at a fraction of its size.

`mipmap: true` keeps a mip chain on the id. The runtime builds it again after
each upload (data textures) and after each render (targets). You do not have
to schedule this. A shader then samples a small texture through the chain:
trilinear for `"linear"`, and nearest in each level for `"nearest"`.

The `<texture>` element samples only the full-size level. Thus, keep a
supersampled target that you show through `<texture>` at 2x. The
runtime uses one GPU pass to build the chain, for each upload or render. A texture that changes in each
frame pays this in each frame.

### One binding with different sampling

A value in `textures` can be `{ id, filter?, wrap? }` in place of an id. Then
only this binding samples the texture with a different filter or wrap. For
example, blur a `"nearest"` atlas linearly, or tile a clamped target in one
consumer. The state of the texture stays the same for `<texture>` and for all
other bindings. You cannot override `mipmap`: the chain is on the id, or it
is not.

### Cube maps

A cube map (`createCubeTexture`) also has a texture id, but its sampler is
different. Declare `uniform samplerCube`, and read it by direction. The
runtime checks a binding against the declared sampler type. A cube map on a
`sampler2D` throws, and a 2D texture on a `samplerCube` throws too.

You can only sample a cube map. You cannot show it, read it back, copy it or
upload to it again. `wrap` does not apply to it, because its filter has no
seams between the faces. `filter`, `mipmap` and `anisotropy` apply.

### 3D textures and array textures

A 3D texture (`createTexture3D`) uses `sampler3D`. An array texture
(`createArrayTexture`) uses `sampler2DArray`. The same rule applies: the
runtime checks the sampler type at the bind, in both directions. You can only
sample these textures.

The difference is the meaning of the third coordinate:

| | 3D texture | Array texture |
| --- | --- | --- |
| Sampled by | position: `texture(uVolume, p)`, with `p` in 0..1 on all three axes | layer: `texture(uLayers, vec3(uv, layer))` |
| Third coordinate | a position in the volume | an index that is not normalized. The runtime rounds and clamps it. Do not divide it by the count. |
| `"linear"` filters | across all three axes (trilinear in hardware) | in one layer only |
| Use it for | a brick pool, a color LUT, a density field | many maps of the same size behind one sampler |

In a 3D texture, a value that you store one time for each texel reads smoothly
between the slices. For a color LUT, map the input `v` to
`(v * (size - 1) + 0.5) / size`, to get the centers of the texels.

In an array texture, no color comes from one layer into a different layer. An
atlas cannot promise this.

You can change the content of both types. `uploadTexture(id, data)` writes the
full volume again. A box `{ x, y, z, width, height, depth }` as the third
argument writes one brick or one layer. `z` is the slice or the layer.

The size limit of a 3D texture is its own, and it is low. A device must
support only 256 for each axis (`limits.max3DTextureSize`). A 256^3 `rgba8`
volume is 64 MB. Thus, calculate the size of a volume from this limit, and not
from the 2D limit.

## Blending

To combine passes, use the render tree: put `<texture>` elements on top of
each other, and set `blendMode` on them.

In one pipeline draw, the `blend` of the pipeline decides how geometry that
overlaps combines:

| `blend` | What it does |
| --- | --- |
| `"add"`, `"multiply"` | The order has no effect. Use them for glows and shadows. |
| `"alpha"` | Composites over, in the order of the draw list, with premultiplied output. Usually, draw these entries after the opaque entries, with `depthWrite: false`. |
| `"none"` | The new pixels replace the old pixels. |

The runtime does not sort the entries for you. Use `setDrawOrder`, or a scene
layer above it.

## The pixel contract

These facts apply to all textures and targets:

- **Clip space is y-down.** `gl_Position` y = -1 is the top of the target.
  When the geometry in a vertex stage is y-up, negate y, or put the flip in
  its projection. The fragment path does the flip itself. Thus, `vUV` is 0..1,
  and its origin is the top-left corner.
- **Color is premultiplied alpha.** The RGB of a target is already multiplied
  by its A: write `vec4(rgb * a, a)`. `vec4(rgb, a)` composites as opaque.
  `clearColor` and the pixels that you upload are premultiplied too. Image
  files contain straight alpha. `decodeImage` premultiplies it, and
  `encodeImage` converts it back. Thus, the pixels in the app are
  premultiplied everywhere.
- **Values are non-linear RGBA8** by default, or `"r8"` for data with one
  channel. The filter and the blend work on the values as they are. There is
  no conversion of the color space. The exception is each format with `-srgb`
  in its name: a shader that samples it gets linear light. The `format`
  option also selects formats for HDR images, data and compressed textures.

## UI as a texture

`snapshotTexture(ref)` (from `@solidrt/core`) is the texture id of a
`repaintBoundary="snapshot"` view. It contains the rasterized pixels of the
subtree. Use it in each place that takes a texture id: a `<texture>`, the
binding of a shader or a draw target, or a 3d material.

The first call makes the id. The id stays the same for the lifetime of the
node. The runtime gives it the new pixels each time it rasterizes the subtree.
This occurs in these conditions:

- The subtree or its box changes.
- The scale changes past a ratio of 1.5.
- The scale stops at a new value. Then it occurs one time.

It never occurs because a consumer animates. Thus, a static panel that an
animated consumer samples costs no repaint.

The texture has these properties:

- It is premultiplied, its origin is the top-left corner, and it is cropped
  to the layout box.
- It is empty until the first paint of the boundary.
- While the boundary is off (`repaintBoundary={false}`), it keeps the last
  pixels.
- On a frozen view (`freeze`), it shows the held picture.

The boundary owns the texture. `destroyTexture` on it throws. When the
boundary unmounts, the runtime releases the texture later: a consumer that
still samples it keeps the last pixels.

A boundary can show its own texture. This does not cause a loop. The new
raster is the change, thus it does not make the boundary invalid again.

## Readback

Two functions give you pixels, as `{ width, height, data }`:

- `captureSnapshot` renders a node of the render tree to pixels. It returns a
  promise, and the pixels come after the next paint pass.
- `readTexture` reads the pixels of a texture and returns them directly. It
  throws for a texture that you can only sample: a cube map, a 3D or array
  texture, or a format such as `"rgba16f"`.

Use them to make something one time, for example a glyph atlas or a processed
image. The app stops until the GPU is done. Never call them in each frame. To
read pixels while the app animates, use `readTextureAsync`. To give live content to a shader, bind a
texture that changes in place. For a subtree of the UI, that is
`snapshotTexture`.

For a live read (picking, a histogram, an analysis in each frame), use
`readTextureAsync`. It reads the pixels as they are at the call, and it does
not stop the app. Its promise resolves to the same shape at the start of a
later frame. A `renderTarget`, `copyTexture` or upload before the call is in
the pixels. One after the call is not.

## Limits

`limits` contains the limits of the device. The runtime reads them at startup:

- The maximum size of a texture and of a target.
- The face size of a cube map.
- The size of a 3D texture on each axis, and the number of layers of an array
  texture. GLES 3.0 promises only 256 for each of the two.
- The number of sampler inputs for each pass.
- The number of vertex attributes for each pipeline.

Each create and each bind checks its values against these limits. An error
names the limit. To stay in the limits of the device, read them first.
