# GPU

`@solidrt/core/gpu` is the programmable half of rendering: textures you
upload, shader passes that render into textures, and pipelines that draw
your own geometry into them. Everything it produces is a texture id, and a
texture id goes anywhere a texture goes: `<texture src={id} />` to display
it, a `textures` binding to sample it from another pass, `readTexture` to
bake it.

The imperative primitives (`uploadTexture`, `setTargetParams`, `addDraw`,
`destroyTexture`, ...) are the `flux:gpu` module and are documented in the
[runtime reference](/runtime/gui/gpu/). This page is the reactive layer
over them and the contracts that hold across both.

## The model

A target is retained, not redrawn. Creating one renders it once; after that
it re-renders exactly when something it depends on changes - a param, a
bound texture, a buffer it draws from, its size - and never otherwise. A
static shader costs zero passes per frame.

Sampler bindings are live dependencies. A target bound as another's
`textures` input re-renders its consumer whenever it re-renders itself, in
topological order, so a chain (a plasma pass feeding a mesh pipeline) is
driven by writing only the first target's uniforms. A cycle throws.

Targets whose pass is state rather than a function of its inputs
(accumulation, feedback, simulation) opt out with `render: "manual"`: the
runtime never renders them, only `renderTarget(id)` does, in call order,
normally from `onFrame`.

## Three layers

- **Fused.** `createShaderTexture` compiles a fragment source and renders it
  fullscreen; `createPipelineTexture` does the same over your own vertex
  buffer. One call, one texture, program and target sharing a lifetime. The
  shader-toy shape. Each fused create is its raw spelling in one engine
  call. `createShaderTexture` is
  `createShaderTarget(createRenderPipeline(compileFragmentProgram(src)))`.
  The target owns the program and the pipeline, and the inventory shows
  no `programId` for it.
- **Raw.** `compileShader`, `linkProgram`, `createRenderPipeline`, then
  `createShaderTarget` per target. A pipeline (program plus draw state:
  attribute layout, topology, blend, cull, depth) backs any number of targets
  and compiles nothing per target. Reach for it when programs are shared or
  lifetimes differ. `compileFragmentProgram` is the shorthand for one
  fragment body over the runtime's covering triangle. It gives an ordinary
  program for `createRenderPipeline`, `<window shader>` and `<view shader>`.
  An attributeless pipeline draws 3 vertices when `vertexCount` is absent,
  so a fullscreen pass needs no draw range.
- **Draw list.** `createDrawTarget` renders many entries in one pass, each
  entry its own pipeline, buffer, params and textures, added and removed with
  `addDraw` / `removeDraw` and sorted with `setDrawOrder`. A scene, in one
  texture.

`@solidrt/3d` builds its scene graph on the third layer; nothing there is
hidden from this one.

Each call that compiles has an async twin: `compileShaderAsync`,
`linkProgramAsync`, `compileFragmentProgramAsync`,
`createShaderTextureAsync`, `createPipelineTextureAsync` and
`createPaintShaderAsync`. A twin takes the same arguments and returns a
promise of the same id. Use a twin for a compile while the app animates,
for example in a shader editor. Use the sync form at startup. A mistake
that the call can find (a bad header, an unknown id, a size over a limit)
throws at the call. A compile or link error rejects the promise with the
message of the sync form. The promise settles at the start of a later
frame. Where `limits.parallelShaderCompile` is true, the compile does not
stop a frame.

## Creating

Every `create*` helper frees its resource when the reactive owner that
created it is disposed. Created outside a reactive scope (after an `await`,
in an event handler with no owner) nothing is registered and the matching
`destroy*` is yours to call; `{ autoFree: false }` opts out of the auto-free
inside a scope for resources rebuilt by hand. `label` names the resource in
the dev tooling's GPU inventory and in engine log messages.

{{ decl packages/core/src/gpu.ts createTexture }}

{{ decl packages/core/src/gpu.ts createCubeTexture }}

{{ decl packages/core/src/gpu.ts createTexture3D }}

{{ decl packages/core/src/gpu.ts createArrayTexture }}

{{ decl packages/core/src/gpu.ts createMutableTexture }}

{{ decl packages/core/src/gpu.ts createShaderTexture }}

{{ decl packages/core/src/gpu.ts createPipelineTexture }}

{{ decl packages/core/src/gpu.ts createShaderTarget }}

{{ decl packages/core/src/gpu.ts createDrawTarget }}

{{ decl packages/core/src/gpu.ts createShaderTextureMemo }}

{{ decl packages/core/src/gpu.ts ShaderSpec }}

## Buffers

{{ decl packages/core/src/gpu.ts createBuffer }}

{{ decl packages/core/src/gpu.ts beginBufferWrite }}

{{ decl packages/core/src/gpu.ts writeBuffer }}

A buffer's size is fixed at creation, an entry's buffers are not: `setDraw`
(single-draw targets) and `setDrawBuffers` (draw-list entries) re-point a
role the entry already fills - `buffer`, `indexBuffer` + `indexFormat`,
`instanceBuffer` - at another buffer. That is how a population grows past
its reservation: create a larger buffer, write it, swap, destroy the old.
The swap is replace-only (roles are pipeline layout state) and keeps the
entry's draw range, rechecked against the new sizes.

## Uniforms

Uniforms are driven by name. Declaratively, `<texture src={id}
params={{ uTime: t() }} />` writes the target's params paced to the next real
repaint, which is the preferred form; `setTargetParams` and `setDrawParams`
are the imperative forms for targets no element holds. A number drives a
scalar, a flat number array drives the declared type (2, 3, 4 for `vec2`,
`vec3`, `vec4`, 16 column-major for `mat4`, element size times length for
arrays). `textures` binds `sampler2D` uniforms to texture ids the same way.

Every write is validated at the call site against the linked program:

- a name the program never declares throws, listing the active uniforms;
- a value whose length does not fit the declared type throws;
- a `sampler2D` named in `params` (or a non-sampler named in `textures`)
  throws;
- a name the source declares but the compiler optimized out is accepted
  with a warning and skipped, so one param object can drive several shader
  variants that do not all read every uniform.

On a draw target, target-level `params` and `textures` are the shared set
every entry reads (a camera's view-projection written once per move), applied
before each entry's own, and a shared name only some entries declare applies
where declared.

The header declares exactly what the runtime provides: `#version 300 es`,
precision, `vUV` (fragment contract only), `fragColor`, and `iResolution`,
filled with the target size in physical pixels. Anything app-driven - a time
uniform - is the source's own declaration, driven like any other uniform, so
forgetting to drive it is a compile error rather than a value stuck at zero.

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

`filter` (`"linear"` default, `"nearest"`), `wrap` (`"clamp"` default,
`"repeat"`) and `mipmap` (`false` default) are declared at creation and are
a property of the texture id: `<texture>` display and shader sampling follow
the same state, so a nearest texture upscales with hard pixels everywhere.
Changing any of them means a new id.

Without a mip chain, shader sampling of a minified texture skips texels and
aliases (3d surfaces at distance, a target sampled at a fraction of its
size). `mipmap: true` keeps the chain on the id and the runtime rebuilds it
after every upload (data textures) and every render (targets) - there is
nothing to schedule. Shader sampling then minifies through it (trilinear
for `"linear"`, per-level nearest for `"nearest"`). The `<texture>` display
draw samples the full-size level only, so a supersampled target shown
through `<texture>` should stay at 2x. Rebuilding is one GPU pass per
upload or render; a per-frame texture pays it per frame.

One binding can deviate: a `textures` value may be `{ id, filter?, wrap? }`
instead of a bare id, sampling that texture with a different filter or
wrap in this binding only - blur a `"nearest"` atlas linearly, tile a
clamped target in one consumer. The texture's own state stays what
`<texture>` paints and what every other binding uses. `mipmap` is not
overridable: the chain either exists on the id or it does not.

A cube map (`createCubeTexture`) is the same id currency with a different
sampler: declare `uniform samplerCube` and look it up by direction. The
declared sampler type is what a binding is checked against - a cube map on
a `sampler2D` throws, as does a 2D texture on a `samplerCube` - and a cube
map is sampler-only: nothing displays, reads back, copies or re-uploads it.
`wrap` does not apply to it (cube filtering is seamless across faces);
`filter`, `mipmap` and `anisotropy` do.

A 3D texture (`createTexture3D`) and an array texture
(`createArrayTexture`) follow the same rule with `sampler3D` and
`sampler2DArray`: the declared sampler type is checked at the bind, both
ways, and both are sampler-only. They differ in what the third coordinate
means. A 3D texture is sampled by position - `texture(uVolume, p)` with
`p` in 0..1 on all three axes - and `"linear"` filters across all three
(hardware trilinear), so a value stored once per texel reads smoothly
between slices: a brick pool, a color LUT (map the input `v` to
`(v * (size - 1) + 0.5) / size` to land on texel centres), a density
field. An array texture is sampled by layer - `texture(uLayers, vec3(uv,
layer))` with `layer` an unnormalized index, rounded and clamped, never
divided by the count - and filters within a layer only: many equal-size
maps behind one sampler with no bleeding between them, which an atlas
cannot promise. Both are mutable: `uploadTexture(id, data)` rewrites the
whole volume, and a box `{ x, y, z, width, height, depth }` as the third
argument writes one brick or one layer in place (`z` is the slice or the
layer). The 3D ceiling is its own and low - `limits.max3DTextureSize` is
guaranteed only 256 per axis, and a 256^3 `rgba8` volume is 64 MB - so
size volumes to the limit, not to the 2D one.

## Blending

Combining passes is a render-tree job: stack `<texture>` elements and set
`blendMode` on them. Within one pipeline draw, `blend` on the pipeline
decides how overlapping geometry combines: `"add"` and `"multiply"` are
order-independent (glows, shadows); `"alpha"` composites over in draw-list
order with premultiplied output, normally after the opaques with
`depthWrite: false`, and nothing sorts for you (`setDrawOrder` does, or a
scene layer above). Anything else overwrites.

## The pixel contract

Three facts hold for every texture and target:

- **Clip space is y-down.** `gl_Position` y = -1 is the top of the target.
  A vertex stage carrying camera-up geometry negates y or folds the flip into
  its projection. The fragment path absorbs the flip, so `vUV` is 0..1 with
  a top-left origin.
- **Color is premultiplied alpha.** A target's RGB is already multiplied by
  its A: write `vec4(rgb * a, a)`. `vec4(rgb, a)` composites as opaque.
  `clearColor` is premultiplied too, and so are uploaded pixels:
  `decodeImage` premultiplies at the codec boundary (image files store
  straight alpha) and `encodeImage` converts back, so pixels inside the app
  are premultiplied everywhere.
- **Values are non-linear RGBA8** (or `"r8"` for single-channel data), with
  no color-space conversion anywhere. Filtering and blending operate on the
  stored values.

## UI as a texture

`snapshotTexture(ref)` (from `@solidrt/core`) is the texture id behind a
`repaintBoundary="snapshot"` view: the subtree's rasterized pixels, usable
wherever a texture id is - a `<texture>`, a shader or draw target binding,
a 3d material. The id is allocated on first call and stable for the node's
lifetime; the runtime re-points it after every re-rasterization, which
happens when the subtree or its box changes and when its scale moves (past
a ratio of 1.5, and once at rest), never because a consumer animates, so a
static panel sampled by an animated consumer costs no repaint. While the
boundary is switched off
(`repaintBoundary={false}`) the id keeps the last raster, and on a frozen
view (`freeze`) it shows the held picture. Premultiplied, top-left origin,
cropped to the layout box. Empty until the boundary's first paint. The
boundary owns it: `destroyTexture` on it throws, and unmounting the
boundary releases it on the deferred-destroy path (a consumer still
sampling it keeps the last pixels). A boundary showing its own texture is
not a feedback loop: its
rasterization is the change, so it does not re-invalidate itself.

## Readback

`captureSnapshot` renders a render-tree node to pixels and `readTexture`
reads any texture back; both resolve `{ width, height, data }`. This is the
one-shot bake path (a glyph atlas, a processed image), paid for with a
readback stall and a paint pass of latency per call. Never per frame; to
feed live content into a shader, bind a texture that updates in place
instead - for a UI subtree, `snapshotTexture`.

For a live read (picking, a histogram, a per-frame analysis), use
`readTextureAsync`. It reads the pixels as they are at the call, without
the stall, and its promise resolves the same shape at the start of a later
frame. A `renderTarget`, `copyTexture` or upload before the call is in the
pixels. One after the call is not.

## Limits

`limits` holds the device ceilings queried at startup: maximum texture and
target size, cube map face size, 3D texture size per axis and array
texture layer count (both guaranteed only 256 in GLES 3.0), sampler
inputs per pass, vertex attributes per pipeline. Creates
and binds validate against them and throw naming the limit; read them to
size within the device instead.
