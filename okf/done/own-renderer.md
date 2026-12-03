---
title: Replace Impeller with an own renderer, in stages
description: An own renderer (anvil) behind the renderer seam, built on a branch that deletes Impeller outright, staged so minimal apps run on it first (rects, ovals, lines, texture quads, text through its layers, transforms, rect clips) and the binary size is measured against main at the first commit; then batching and rounded shapes, shaders drawn straight into the frame, paths, full clips, layers and effects, and parity. The end state draws text and generator shaders straight into the frame and keeps offscreen passes only where a pass reads its own input.
created: 2026-11-17
---

# Replace Impeller with an own renderer, in stages

## Why

[replacing-impeller](../notes/replacing-impeller.md) has the analysis: what
Impeller still does for us, the sizing, the parity tail, and the iOS
arithmetic. Two things have changed since it was written:

- The renderer seam landed ([renderer-seam](../done/renderer-seam.md)).
  A second renderer is a module beside `alloy/src/renderer/impeller.rs`
  that implements `contract.rs`. Nothing outside `renderer/` changes.
- Text is ours ([text-own-rasterizer](../done/text-own-rasterizer.md)).
  The note's largest row, the text engine, is built. A `<text>` reaches
  Impeller as one `draw_texture_rect` of its layer.

The performance case is
[display-list-op-cost](../done/display-list-op-cost.md): about 30 us of
Impeller's CPU per op on the armv7 TV, paid even for ops the clip rejects,
so 800 ops miss the 20 ms budget at 50 Hz. The quality case is the
`upstream/impeller-*` defects nobody can fix for us.

## The end state

- The own renderer is the only renderer, on every platform. Impeller and
  `impellers` are gone.
- Everything that can draw straight into the frame does: shapes, paths,
  images, text (glyph quads from the shared atlas, no layer per text), and
  generator shaders (a program drawn as a quad under the frame's clip).
- An offscreen pass exists only where a pass reads its own input: a node
  shader that samples `uSource` or `uPrevious`, group opacity, filters,
  blur, backdrop capture, snapshot boundaries.
- The dense-field mover probe runs locked at 50 fps on the TV.

Stages 1 and 2 reach the end state's shape for minimal apps. The text
layers and the offscreen node shaders are interim mechanisms, kept because
they work through `draw_texture_rect` with no extra renderer work.

## How the stages run

- **One renderer, on a branch.** The work happens on the `own-renderer`
  branch, which deletes Impeller outright: `alloy/src/renderer/impeller.rs`
  goes, the `impellers` entries leave `alloy/Cargo.toml` (all four target
  tables, with the armv7 live-bindgen case and the SDK download), and the
  aliases in `renderer/mod.rs` point at the new module,
  `alloy/src/renderer/anvil.rs`. No cargo feature, no passthrough, no
  switch: a build holds exactly one renderer, as the seam intended. The
  Android staging step in `packages/cli/runtime/runtime.mk` that copies
  `libimpeller.so` into the APK is removed when the branch first builds
  Android. `make renderer-seam-check` goes with the module it checked.
  The constraint this buys: the branch cannot merge before stage 7. If it
  must land earlier, the feature switch is reintroduced then, not now.
- **The whole contract compiles from stage 1.** `mod.rs` checks at compile
  time that the renderer implements every trait. A method a stage does
  not support yet records nothing and warns once per process, naming the
  op ("Renderer: clip_oval is not supported yet; the clip is ignored").
  The content draws as if the op were absent, or as the nearest supported
  op where one exists (a rounded rect as a rect), so a screen degrades and
  does not break. The dev client's player uses components, which fade
  through group opacity, so its start screen shows wrong until stage 6;
  `sol render` and `sol test` do not go through the player.
- **The binary size is measured at the first commit.** A stub module that
  implements every trait as a warn already builds a client without
  Impeller, and the finished renderer adds a few hundred kilobytes at
  most, so the number does not wait for pixels. Main and the branch are
  built the same way, `PROFILE=release-opt` (fat LTO, stripped): the plain
  release build keeps symbols and would hide the delta. The branch builds
  into its own target dir (`GO_TARGET_DIR`) so both binaries stay on
  disk. Expected from [replacing-impeller](../notes/replacing-impeller.md):
  Impeller and its deps were 4.5 MB of symbol bytes in a 41 MB stripped
  Linux binary; on Android the APK loses the 8.7 MB `libimpeller.so`.
  Linux first; the APK number needs the runtime.mk edit.
- **Pixels are diffed against main's binary.** `sol render --settle` is
  deterministic, so the same app renders under main's client and the
  branch's, and the frames are compared. There is no PNG diff tool in the
  tree yet: stage 1 adds a small alloy example over the `image` crate it
  already has as a dev-dependency, printing the count of differing pixels
  and writing a diff image. As in the text plan, the diff is reported, not
  asserted: Impeller is the reference for "nothing moved", not for
  correctness. The contract test (`alloy/src/tests/renderer.rs`) and the
  op log (`renderer/oplog.rs`) run against the new renderer unchanged.
- **The TV is measured from stage 2.** The dense and sparse mover probes
  (`probes/damage-probe.tsx`, `probes/damage-probe-sparse.tsx`), release
  builds only. The text bench the text plan measured with
  (`probes/text-draw-bench.tsx`) is no longer on disk; stage 2 rebuilds it
  from the description in
  [text-rasterizer-findings](../notes/text-rasterizer-findings.md).

The contract's conventions stay as they are, so callers do not change:
logical pixels, y down; framebuffers drawn bottom-up, with the caller
pre-flipping (`raster::offscreen::flip_for_fbo`); `Renderer::draw` clears
the target first; anti-aliasing is the caller's (MSAA storage plus a
resolve) for every edge a quad provides. The edges the fragment stage
decides (an oval's rim, a stroke band's inner edge, a round cap) get
analytic coverage in the shape shader, because under GLES 3.0 MSAA the
fragment stage runs once per pixel and a discard keeps or drops all of
its samples (decided in stage 1, see Findings); coverage AA as a
replacement for MSAA stays out of scope. Two conventions
the contract leaves implicit, pinned here because the first pixels depend
on them:

- A target's logical (0, 0) maps to clip space (-1, +1), the top of the
  window. A sampled texture's texel row 0 is the top of `src`: the glyph
  pass writes its layers that way (`gl/glyphs.rs`), and snapshots are
  pre-flipped for it.
- Textures hold premultiplied color, so the blend is `ONE,
  ONE_MINUS_SRC_ALPHA`, and blending happens in sRGB with no linear step,
  as Impeller's does on an RGBA8 target.

## Stage 1: minimal apps

Goal: an app built from core elements (views with backgrounds and
borders, text, images, scrolling) renders correctly. No radii, no
opacity, no filters, no shadows, no paths. Hello-world itself needs only
translate, save and restore, an axis-aligned intersect clip, and one
texture quad per text; the other core-only examples (drag, recurse, spin,
text-flow, audio) add solid rects, ovals and strokes.

**Recording.** An own `DisplayList`: a plain op enum recorded on the UI
thread into a `Vec`, shared behind an `Arc` (a list is cloned and crosses
threads); a nested list is held by its `Arc`. The cull rect of
`DisplayListBuilder::new` is ignored: the executor's clip rejection covers
it. In a test build the recording types keep the op log beside the real
recording, one `cfg(test)` statement per forwarder, exactly as
`impeller.rs` did: the executable op carries texture handles and
premultiplied colors, the log carries paint fields and path segments, and
folding the two is cleverness the stage does not need.

**Execution.** One executor on the raster thread. Every draw is an
instanced quad through one program: per instance its quad, a 2x3 affine
transform, a shape kind (rect, oval, line, texture), fill or stroke
width, color (premultiplied), a texture rect, and a clip rect. Instances
go up in a VBO with instanced attributes under one VAO the executor owns
(glow 0.17 has the GLES 3.0 instancing calls), rather than the glyph
pass's float-texture trick, so stage 2's batching is a wider buffer write
and not a rewrite. Stage 1 may issue one draw per op, but the instance
layout is the one stage 2 merges.

- Shapes are evaluated in the fragment stage from local coordinates, fill
  and stroke alike. This covers `draw_rect`, `draw_oval` and `draw_line`
  (butt and square caps; round caps if they come free with the line's
  distance function). `draw_rounded_rect` draws the plain rect and warns;
  `clip_rounded_rect` clips to the plain rect and warns. Rounded shapes
  are stage 2: leaving them out drops the per-corner radii from the
  instance and the rounded distance function from the shader, and the
  `<texture>` with radii (`kinds/texture.rs`, an image color source over
  a rounded rect) then stays with the other warned color sources.
- `draw_texture_rect` with linear and nearest sampling. With a paint,
  only its alpha applies (a `<texture>`'s opacity is an alpha per op, not
  a group). Text arrives here as its layer.
- `adopt_texture` wraps a GL name and a size, and the RGBA8-only limit
  goes, so the `unadopted` path in `raster/targets.rs` is never taken.
  The handle owns the name, but it must not delete it on drop: the last
  clone can drop on the UI thread (lists cross threads, textures ride in
  the context-restored event), and deletion needs the raster thread with
  the context current. Impeller's reactor did this quietly. The handle's
  drop pushes the name onto a queue shared with the renderer, the
  executor drains the queue at the start of every `draw`, and the queue
  is discarded when the renderer is recreated after a context loss
  (`raster/recover.rs`), so a stale name is never deleted on a fresh
  context.
- `save`, `restore`, `translate`, `scale`, `transform`. The vertex stage
  takes the full affine, so a rotated draw costs nothing. Perspective
  warns and draws with the affine part.
- `clip_rect` with intersect, as the instance's clip rect, tested in the
  fragment stage, so a clip change never ends a batch. The clip is
  intersected in device space after the transform, not stored as the
  local rect; the overflow clip's "infinite" extent on an unclipped axis
  (`composite.rs`, `CLIP_INF`) is fine in a highp float. An op whose
  bounds fall outside the clip is dropped at execution before any GL
  work. A clip under a transform that is not translate plus scale warns
  and clips to the rotated rect's bounding box.
- `draw_display_list` at opacity 1 executes the nested list in place.
  Below 1 it draws at full opacity and warns: group opacity needs an
  offscreen target, which is stage 6. No shortcut that multiplies the
  opacity into each child, because overlapping children would show
  through.
- Solid color only, blend mode source-over only. Gradients, image
  sources, filters and other blend modes warn. A rect shadow without its
  own layer (`kinds/shadow.rs`) therefore draws hard-edged; one with a
  layer draws flat.
- The program compiles at context creation, like the glyph program.
- GL state: the executor sets every piece of state it uses on each draw
  and restores what `run_pass` and the other alloy passes expect. There
  is no hidden state cache shared with anything else. The rig's
  depth-stencil attachment stays: stage 1 does not use it, stage 5 does.

**What a minimal app may not use yet.** Core sets no opacity on its own.
The components do: a disabled `Item` is 0.5 (`item.tsx`), popups, modals,
selects and dismissibles fade, and checkbox and switch marks fade in
(`motion.tsx`). Under stage 1 these show at full opacity at once. Stage 1
test apps use core elements.

**Order.** Each step leaves the client running.

1. Branch. Delete `impeller.rs` and the `impellers` manifest entries, add
   `anvil.rs` as a complete stub (every method warns once), point the
   aliases at it. The client boots to a cleared window. Take the Linux
   `release-opt` size against main here.
2. State ops, the solid rect, the clip. The recurse and drag examples
   render.
3. Adoption with the deferred deletion queue, the textured instance.
   Hello-world and text-flow render with text.
4. Oval, stroke, line. The remaining core examples render.
5. The PNG diff example, the diff against main's binary over the core
   examples, the findings into this plan.

**Done.** `examples/hello-world` and the core-only examples render under
anvil with a reported diff against main's binary of edge pixels only,
beyond the rounded corners stage 2 brings and the stroke-and-fill strokes
main never painted. The
contract test passes, and each unsupported op warns once. The size of
both `release-opt` Linux clients is recorded in Findings.

## Stage 2: batching, and text straight into the frame

Goal: the per-op cost and the per-draw cost are both gone for minimal
apps, and the core elements draw in full.

**Rounded shapes.** `draw_rounded_rect` and the axis-aligned
`clip_rounded_rect` as a rounded distance function in the shape program,
with per-corner radii on the instance. The `<texture>` with radii follows
as the one image color source: shape coverage times the texture sample,
clamp tiling, one multiply in the fragment stage. First TV read of the
mover probes once these are in.

**Batching.** Adjacent instances that share a program and textures merge
into one instanced draw. Painter's order is kept: only adjacent ops merge.
Reordering across non-overlapping ops is a later option, taken only if a
measurement asks for it.

**Text straight into the frame.** The glyph pass's quads (`gpu::GlyphQuad`)
join the frame's instance stream. They sample the shared text atlas, and
the coverage policy and gradient ramp move into the frame's program. All
text on a screen then batches over one texture, and under the new
renderer the text layers and their retention machinery are not used.
The Impeller build keeps them until stage 7.

The open design question of this stage. A text layer holds pixels, never
atlas cells, so the atlas may grow, repack or evict under it
(`text_atlas.rs`, "a cache, not a store"). A direct draw holds cell
placements, and a cached recording replays them frames later. Two ways
out, to be decided at the start of the stage:

- Record glyph keys, not placements, and resolve them against the atlas
  at execution on the raster thread. The atlas then needs a raster-side
  view, and a miss at execution has no synchronous path to fill it.
- Record placements, and invalidate every recording that references a
  cell the atlas moved or evicted, as cells landing damage text nodes
  today (`RenderTree::note_text_layer`).

The scale policy carries over from the layer to the cells: at a moving
scale the quads stretch cells made at the last rest scale, within
`LAYER_SCALE_MOTION_BOUND`, and the cells are remade hinted at rest.

**Textures.** Images and the remaining texture quads still end a batch at
each texture change. Binding several textures per batch with an index per
instance is an option to measure. GLSL ES 3.00 indexes sampler arrays only
with constant expressions, so it is a switch over the index.

**Done.** The TV's dense mover probe and the text bench run locked at 50
fps under the new renderer. A screen of prose draws in a few batches.

## Stage 3: shaders straight into the frame

Pulled ahead of paths on 2026-11-18: it is the end state's remaining
structural piece for minimal apps (a shader panel costs one render pass
and one texture today), and it decides the shape of the per-draw program
path the mesh program of stage 4 will reuse.

Goal: a generator shader (a fragment program whose output depends on
position, time and uniforms alone) draws as a quad in the frame, under
the frame's transform and clip and into its MSAA target, with no
offscreen texture. Before, the shader drew into an offscreen texture and
that texture was drawn; now the shader draws. Shaders that sample
`uSource` or keep `uPrevious`, multi-pass chains, mesh pipelines,
render-once-sample-many targets, readback and every non-shader texture
stay with shader targets and `<texture>`, unchanged.

**The API (decided 2026-11-18).** A draw primitive beside `<rect>` and
`<texture>`, over a handle from `@solidrt/core/gpu`:

```tsx
let plasma = createPaintShader(glsl`
  uniform float uTime;
  void main() {
    vec2 p = vUV * 2.0 - 1.0;
    fragColor = vec4(vec3(0.5 + 0.5 * sin(p.x * 6.0 + uTime)), 1.0);
  }
`)
<shader src={plasma} params={{ uTime: t() }} textures={{ uNoise: noise }} width={240} height={160} />
```

The fragment contract is `createShaderTexture`'s, so a source written for
a shader texture works unchanged: `vUV` 0..1 over the element's box with
a top-left origin, `iResolution` the box in device pixels, `fragColor`
premultiplied, params and sampler inputs by name (a number drives a
scalar, a flat array the declared type; a texture binding takes an id or
`{ id, filter?, wrap? }`). The handle is source text, not a compiled stage
id: the program cannot reuse `linkProgram`'s programs, whose vertex stage
is the covering triangle, and anvil has to add an epilogue to the
fragment stage, which a compiled stage object does not allow.
`destroyPaintShader` frees it; the `create*` owner-scoped auto-free
applies. `<shader>` takes the layout props, `params`, `textures`, and
`radius` (its own rounded corners through the instance's rounded-clip
slot while no rounded clip is in effect; under one it warns once and
draws square).

**In anvil.** `Renderer::create_paint_shader(fragment_src)` compiles and
links on the raster thread: anvil's vertex stage (`VERTEX_COMMON` plus a
`vUV` output from the quad's corner) and a fragment stage made of anvil's
preamble (`vUV`, `iResolution`, `fragColor`, the clip inputs), the app's
source with its `main` renamed by macro, and an epilogue that calls it and
multiplies `fragColor` by the clip factor (the box and the rounded clip,
as the glyph program applies them). Uniforms are reflected at link time
into a name to (location, kind, count) table the handle keeps, and the
reflected table is returned so alloy validates params on the UI thread as
it does for `linkProgram`. The handle is `Arc`-shared and `Send + Sync`;
its drop pushes the GL program onto a deletion queue beside the texture
one, drained at the start of every draw, discarded with the renderer on a
context loss. `DisplayListBuilder::draw_shader(rect, shader, params,
textures)` records one op whose params and inputs are shared slices
(the element keeps them and re-records by reference). The walk emits one
instance (the rect, the map, the clips, `tex` the unit square) in a batch
of its own with a `Paint` program kind; the executor uses the program,
sets `iResolution` from the quad's device size and the params by the
table, binds the inputs on units 0.. through sampler objects per (filter,
wrap) it creates as it meets them, and draws. A direct draw ends the
batch before it and the one after it.

**In alloy.** `Context::create_paint_shader` and `destroy_paint_shader`
over a blocking RPC (`RasterCmd::CreatePaintShader`, `DestroyPaintShader`),
a UI-side registry of handles like the texture registry, the source kept
on the raster side so recovery relinks and the context-restored event
carries the new handles, a `Shader` element kind (`kinds/shader.rs`) that
records `draw_shader` from the registry's handle and the texture
registry's handles for its inputs (a missing id warns and the input is
skipped, as a node shader's does), and a row in the resource inventory.
Params and texture writes are paint damage on the node.

**In flux and core.** The `shader` tag and its props in `alloy_plugins`
and `types.d.ts`; `createPaintShader`, `destroyPaintShader` in `gpu.ts`;
`packages/core/examples/paint-shader.tsx`; `docs/shaders.md` gains a
"Paint" section stating which programs are a `<shader>` and which stay a
shader texture, `docs/drawing.md` the element.

**Measure.** A probe with a grid of shader panels, once through
`createShaderTexture` plus `<texture>` and once through `<shader>`, on
the desktop and the TV: GPU time per frame, draw calls, the resource
inventory. Into Findings.

**Done.** The example renders; a GL example diffs a direct draw against
the same source through a shader texture at the same size (identical but
for the 1/255 rounding class); the paint shader draws under a rect clip,
a rounded clip and a rotation; params and inputs validate as
`linkProgram`'s do; a destroyed handle held by a retained recording keeps
drawing until the recording is dropped and the program is deleted after;
context recovery relinks; the probe's numbers are in Findings.

## Stage 4: paths, lines and gradients

Started 2026-11-19, after stage 3 closed.

Goal: every `draw_path` the rendertree records draws (fills under both
fill rules, strokes with their caps, joins and miter limit, the dashed
paths the walker makes), and a paint's linear or radial gradient paints
every shape it is set on, as Impeller drew them. A path's mesh is
tessellated once and redrawn from a cache while its geometry, its stroke
and its scale hold. Lines keep their quad (`draw_line`); polylines and
dashes go through `draw_path` as they do today. The recording API the
rendertree calls does not change; the rendertree stops building a lyon
path of its own beside the renderer's.

**Gradients (step 1, anvil and the text resolver).**

- One gradient type in anvil, `RampGradient`: stage 2's `GlyphGradient`
  renamed, since it serves every draw now. It holds the kind, the tile
  mode, the ramp (`RAMP_WIDTH` straight-alpha sRGB texels) and two affine
  rows mapping the op's space to the gradient's parameter space. anvil
  owns the ramp sampler (`RampGradient::ramp(colors, stops)`: the stops
  interpolated in straight-alpha sRGB, the first color before the first
  stop and the last after the last, as the text resolver does today) and
  the small affine toolkit (compose, invert, the 2D part of a `Matrix`)
  that `rendertree/text/gradient.rs` carries; the text resolver keeps its
  box-units and layer-scale logic and calls anvil for both.
- Record time: `set_color_source` with a gradient no longer warns.
  `draw_rect`, `draw_rounded_rect`, `draw_oval` and `draw_line` resolve
  the paint's gradient to a `RampGradient` (`gradient_of`, beside
  `image_of`): the inverse of the source's transform composed with the
  linear projection (`t = ((q - start) . d) / |d|^2`) or the radial
  normalization (translate by minus the center, scale by one over the
  radius), exactly the text resolver's arithmetic. A degenerate source (a
  zero-length axis, a non-positive radius, a singular transform, no stops)
  warns once and the shape draws the paint's color. The shape ops carry
  `source: Option<Source>`, `Source::Image` or
  `Source::Gradient(Arc<RampGradient>)`; a line takes a gradient and keeps
  its image warning.
- Evaluation is in device space. A batch carries
  `GradientDraw { gradient: Arc<RampGradient>, rows: Affine }`, the rows
  mapping a device pixel to the parameter space: the op's rows composed
  with the inverse of the instance's device map, computed in the walk per
  op (two 2x3 products; the ramp is shared by `Arc`, never copied). Every
  program then reads a position it already has, `vDevice`, and none grows
  a varying for it: the glyph program drops `vPos` and evaluates its
  gradient the same way, a line's gradient is right although its quad
  lives in the segment's frame, and a gradient under a rotation or a
  nested transform is right everywhere. A singular device map draws the
  op's solid color.
- Programs: one GLSL snippet, `GRADIENT_COMMON` (the uniforms `uRamp`,
  `uGradient`, `uGradientX`, `uGradientY`, `uTile`, and
  `vec4 gradientAt(vec2 device)`: the straight-alpha ramp color, the decal
  mode's outside as alpha 0), used by the glyph program and by a gradient
  variant of the fill and of the shape program (`fill_gradient`,
  `shape_gradient`: the same sources with `#define GRADIENT` ahead; the
  color is then the premultiplied ramp sample times `vColor`, which the
  walk sets to the paint's alpha in all four channels, as it does for an
  image). Five programs link at `new`. A gradient draw is a batch of its
  own, sealed, as a glyph gradient run is: it rewrites the one ramp
  texture and sets the rows. `BatchProgram` keeps its classes; the
  executor picks the variant from `Batch.gradient`.
- A plain rect with a gradient (the common gradient: a background, a
  sheen face) draws through `fill_gradient`: the fill program's rule, in
  a sealed batch.

**Paths (step 2, anvil).**

- `anvil::Path` is an `Arc` over a `lyon_path::Path`, its fill rule, its
  control-point bounds and a mesh cache. `PathBuilder` wraps lyon's
  builder and tolerates the contract's walks (a segment before any
  `move_to` begins at the current point; a `close` with nothing open is
  nothing). `Path::geometry()` hands the lyon path out for the
  rendertree's bounds, hit test and dash walk: an inherent method on the
  concrete type, not a contract method. New pins in `anvil/Cargo.toml`:
  `lyon_path = "=1.0.19"` (alloy's pin) and `lyon_tessellation =
  "=1.0.23"` (the release that requires lyon_path 1.0.19). The fill rule,
  the caps, the joins and the miter limit are lyon's.
- Tessellation (`renderer/mesh.rs`, pure, tested without GL): a `Mesh` is
  positions in the path's space, `u32` indices and the vertex bounds. A
  fill tessellates with lyon's `FillTessellator` under the path's rule, a
  stroke with the `StrokeTessellator` under the paint's width, cap, join
  and miter limit, both at a tolerance of `MESH_TOLERANCE` device pixels
  (0.25, the dash walker's figure; a tuning value) divided by the scale.
  The scale is the larger axis stretch of the instance's device map,
  rounded up to a power of two (the scale bucket), so a smooth zoom
  retessellates only when it crosses a power of two and a mesh is never
  coarser than the tolerance. A tessellation error logs once and draws
  nothing for that op.
- The cache is on the path: up to `MESH_CACHE_ENTRIES` (4) meshes, keyed
  on the style (fill, or stroke with its width, cap, join and miter) and
  the scale bucket, the oldest replaced. The element's `Path` and every
  recording's clone share the one `Arc`, so a retained list redraws from
  the cache and an element whose stroke animates retessellates only that
  key. Tessellation runs in the walk, on the raster thread, where the
  scale is known; its count is reported.
- A `DrawPath` op carries the path, the style (fill, or stroke with its
  metrics), the premultiplied color and the source (image or gradient),
  one op per style: a stroke-and-fill records a fill op and a stroke op,
  so the stroke covers the fill as Skia's does. Before tessellating, the
  walk rejects an op whose control-point bounds, outset by the stroke's
  reach (half the width times the larger of the miter limit and sqrt 2),
  miss the clip; after, by the mesh's own bounds.
- Meshes draw through a mesh program and batch like quads. The walk
  transforms a mesh's vertices into device space on the CPU (cheap next
  to the tessellation it skipped) and appends them to a mesh vertex
  buffer, `MeshVertex { device: [f32; 2], color: [f32; 4] premultiplied,
  clip: [f32; 4] }`, with the indices rebased; a mesh batch is a range of
  indices, drawn by `glDrawElements` from a second VAO over the mesh
  buffers, uploaded once per draw beside the instances. Consecutive path
  ops share a batch while their texture, their gradient (none, or one
  sealed batch) and their rounded clip agree. The rounded clip is a
  per-batch uniform pair (`uRClip`, `uRClipRadii`), the one state that is
  not per vertex, because a path under a rounded clip is rare and the
  alternative is eight more floats a vertex. Per-vertex color and clip,
  40 bytes a vertex, are the deliberate minimum that batches across paths
  with different colors and clips; a slot table or retained GPU meshes
  are the next step if the TV read says the upload is the cost.
- The mesh program's fragment stage is the fill program's: the clip box
  as a factor, no discard, no derivative, `roundedClip()` from the
  uniforms with its early return. Variants as the quads': `mesh`,
  `mesh_gradient` (`gradientAt(vDevice)`), `mesh_textured` (an image
  source: the uv from `vDevice` through a per-batch device-to-texel map,
  composed at walk time from the source's map and the instance's inverse,
  so no vertex carries a uv). Eight programs in all; each stays minimal.
- `DrawReport` gains `meshes` (path ops drawn) and `tessellated` (cache
  misses this draw); alloy sums them into the raster stats beside
  instances and draw calls, so `/stats` shows whether the cache holds.
- Batches interleave in painter's order: the executor binds the instance
  VAO or the mesh VAO per batch. The scissor is the union of the quad
  clips and the mesh clips.

**In alloy (step 3).** `kinds/path.rs` drops its own lyon builder and
reads the geometry from the drawn path (`Path::geometry()`): bounds,
stroke shape, dash pieces and the hit test over the one path. The raster
stats carry the two new counts. `alloy/examples/path_mesh.rs` on the real
GL path: a nonzero and an even-odd star, a stroke's miter tip against a
bevel, round caps, a dashed curve, a gradient rect against CPU-evaluated
expected colors, a gradient and an image-filled path, each under a rect
clip, a rounded clip and a rotation; and a second draw of the same list
reports no tessellation while a doubled scale reports one.

**Measure.** The branch's own output before and after step 1 for the
gradient text example (a refactor: zero, or the 1/255 class), and the
path examples (`line-points`, `parse-svg`, `on-layout-connect`, the
gallery's icons) against main's reference client, reported. A probe,
`probes/path-bench.tsx`: a grid of stroked polylines (sparklines of N
points; `route=live` rewrites the points every frame, `route=static`
retains them) and gradient panels; the frame rate, the GPU time, the draw
calls, the mesh and tessellation counts and the raster thread's CPU on
the desktop and the TV. Into Findings.

**Done.** Every `draw_path` the rendertree records draws: fills under
both rules, strokes with caps, joins and the miter limit, dashes;
gradients on rects, rounded rects, ovals, lines, paths and text through
one ramp path; the example's checks hold; a retained list's redraw
tessellates nothing; the walk tests cover the batch rules, the rows
composition, the cache key and the scale bucket; the probe's numbers are
in Findings.

## Stage 5: full transforms and clips

Goal: every transform and clip the contract takes draws. The costs the
stage 4 TV read found in the mesh upload, the ramp rewrite and the shape
program are paid here too, because their fixes change the same instance
layout, vertex format and program set that perspective and the clips
change. They are items of their own beside this plan, and the stage is
not done until each item's "Done looks like" holds.

**Transforms (step 1).** The instance layout and the mesh format are
designed once, for perspective, retained meshes and merged gradients
together.

- Perspective for draws: a quad's device map and a mesh's map are the
  full 3x3, so the varyings interpolate perspective-correct.
- [retained-mesh-buffers](../done/retained-mesh-buffers.md): a mesh stays on the
  GPU in the path's space and draws with its map as a uniform, in place
  of the device positions the walk writes every frame. Perspective needs
  a new vertex format anyway; this is that format. The item's cheap check
  comes first: orphan the stream buffers and read the TV.
- [gradient-ramp-atlas](../done/gradient-ramp-atlas.md): one ramp row per
  gradient in the frame, the row and the gradient's device map on the
  instance, so gradient batches merge. Under perspective that map is 3x3,
  which sets the instance layout's size.
- The dash, stroke and gradient cases under these transforms that the
  parity tail lists in the note.

**Clips (step 2).**

- `clip_rounded_rect`, `clip_oval`, the difference op, and every clip
  under rotation and perspective. An axis-aligned rounded clip stays per
  instance (a distance test in the fragment stage). The general case uses
  the stencil buffer.
- [rounded-rect-fill-program](../done/rounded-rect-fill-program.md): a lean
  program for a rounded rect fill and for a plain fill under an
  axis-aligned rounded clip, which is the same rounded-box distance. It
  is written against step 1's instance layout, with its gradient variant.
- [rounded-clip-cost-android](../done/rounded-clip-cost-android.md) closes on the
  tablet read after the lean program lands.

**The text atlas (step 3).** [text-atlas-cap](../done/text-atlas-cap.md): a
fixed cap on the atlas side, set by lattice, with the existing eviction
running at the cap. It is independent of steps 1 and 2.

**Measure.** The path bench's routes on the TV (live and static, with
`radius`, `gradient`, `points` and the veil) against stage 4's figures
in Findings; the rounded clip item's tablet read (ten panes under
rounded clips, sliding and resizing on a layout transition); the item's churn probe for the atlas, on the desktop and
the TV. Into Findings.

**Done.** The contract's transforms and clips draw, with no "not
supported yet" warning left for them; the five items' "Done looks like"
hold; the stage 4 examples' pixels are unchanged against the branch's
output before the stage (zero diff), except where a draw is new.

## Stage 6: layers and effects

Goal: every layer and effect the contract takes draws, with no "not
supported yet" warning left for `save_layer`, `save_backdrop_layer`,
`draw_display_list` below opacity 1, the blend modes and the three paint
filters. The stage keeps the effects only the compositor can provide: a
group fade, a shadow under a shape, the pixels beneath a view, a blend
against the frame. An effect over a view's own pixels is the app's: a
snapshot boundary (`repaintBoundary="snapshot"`) with `shader` or
`snapshotTexture(ref)` already rasterizes a subtree into a texture the
app samples, so the renderer carries no image filter of its own.

**The design.** A layer lives inside anvil's one `draw`. The walk emits a
begin and an end marker in the batch sequence and a layer table (the
device rect, the paint's alpha and color matrix, a blur, a blend mode).
A layer's device rect is the union of its content's device boxes
(`device_box`, which the stage 5 join already computes per instance),
inflated by the blur reach where a blur applies, cut to the clip in
effect and the target: never the `save_layer` bounds, which the
rendertree passes as an infinite rect, so a fading card gets a
card-sized layer. The executor keeps a pool of layer targets by 64 px
bucket, each a color attachment and a depth-stencil at the sample count
of the target being drawn (one `GL_SAMPLES` query per draw), in tile
memory through `EXT_multisampled_render_to_texture` where present (anvil
loads the two entry points itself through the proc address it already
receives, as alloy's rig does). A layer is drawn with the viewport
shifted by the layer's origin and a `uFrag` uniform added in
`device()`, so no instance, mesh map or clip is rewritten for it. The
clips in effect at `save_layer` (the device box, the rounded clip, the
stencil depth) apply at the composite quad, so the layer's own stencil
starts at zero and its inner clips count up from there. The composite is
one program: the layer texture, the alpha, a 4x5 color matrix in
straight alpha, and optionally a destination copy with a shader blend
mode. One separable gaussian program blurs a layer in two passes,
downsampled when the kernel radius would exceed a fixed cap; `Decal`
comes from the layer being inflated by the reach and drawing nothing
there, `Clamp` from the sampler. The rig and `gl/draw.rs` stay in alloy
for this stage; the Findings record what the pool answers to the open
question in "Where anvil lives".

**Blend modes** split by what GL's fixed-function blend stage expresses
on premultiplied color, not by separability: the twelve Porter-Duff
modes, `Plus`, `Modulate` and `Screen` are a batch key and a
`glBlendFuncSeparate` per batch; `Overlay`, `Darken`, `Lighten`,
`ColorDodge`, `ColorBurn`, `HardLight`, `SoftLight`, `Difference`,
`Exclusion`, `Multiply`, `Hue`, `Saturation`, `Color` and `Luminosity`
draw as an implicit layer around the op, composited with a copy of the
destination under the layer's rect and the blend evaluated in the
composite program (Skia's non-coherent blends). A transparent source
leaves the destination unchanged under every formula, so the composite
quad covers the layer rect.

**Shadows.** A mask-blurred rect or rounded rect (what `kinds/rect.rs`
records for a shadow) draws through a shadow program of its own over the
rounded vertex stage: the gaussian of a rounded box evaluated
analytically, the quad inflated by three sigma. A mask-blurred oval or
path draws through the layer blur. `needs_own_layer`, `to_layer_paint`
and `to_hard_paint` in `kinds/shadow.rs` go: they worked around
Impeller's opacity peephole refusing a mask-blurred draw, and in anvil a
blurred shadow is an instance like any other, so every shadow draws
through `to_paint` and a glass card's shadow costs no layer.

**Two peepholes** the pure walk can afford. A layer whose paint is alpha
alone, source-over, and whose instances are quads with pairwise disjoint
device boxes, with no mesh, paint or clip draw inside, folds the alpha
into its colors and opens no layer (Impeller's opacity peephole, done
once, in one place). A shadow under its casting box's difference clip
(three stencil draws and a batch break per shadow since stage 5's step
2a) can take the cutout as a per-instance rounded box in the shadow
program; this one is a measured follow-up, after the TV read, not a
first step.

**Steps**, one commit each:

1. Remove the subtree `filter` prop: `View::filter` and its decode in
   flux, `filter` on core's view props (`FilterProps` stays for
   `backdropFilter`), `effect_paint`'s filter (alpha only from here),
   the cull's filtered root and `blurs_subtree`, the painting doc's
   bullet, the "blur" wrap case of `packages/2d/tests/target-damage.test.tsx`.
   Nothing in core, the components or the examples uses it. A built-in
   blur or grade can return later as a bundled shader source in the GPU
   layer, not as a renderer filter.
2. Layers with opacity: the markers and the layer table, the pool, the
   viewport shift and `uFrag`, the composite program with alpha,
   `save_layer` and `draw_display_list` below 1, the alpha fold. The
   components' fades and the player's start screen work from here.
3. Blend modes: the fifteen fixed-function modes as a batch key, the
   fourteen shader modes as an implicit layer with a destination copy.
   `plus` for stacked GPU passes (`packages/core/examples/gpu-texture-blend.tsx`)
   and `destination-out` are the cases the examples emit.
4. Blur and the backdrop: the gaussian program, `save_backdrop_layer`
   capturing by a blit from the target (a resolve where the target is
   multisampled, a tile flush on a tiler, as Impeller's capture was),
   the color matrix in the composite, an image filter on a `save_layer`
   paint through the same blur (no caller in the tree after step 1, but
   the contract keeps it). The components' glass works from here.
5. Shadows: the shadow program for rects and rounded rects, the layer
   blur for ovals and paths, the three Impeller workarounds in
   `kinds/shadow.rs` removed.
6. Measure and close.

Step 5b, added after step 5's desktop read: the shadow's casting-box
cutout as a per-instance field of the shadow program, in place of the
three stencil draws the rendertree's difference clip costs per card.

Step 6b, added after the device reads (a render-pass break per layer on
a tiler: 40 ms of GPU per frame on the TV's fade route, the tablet's
raster thread at 63 percent): every layer but a backdrop layer is drawn
before the main pass, in the order the layers close (children before
parents), into storage held until its composite; the window is then
bound, cleared and drawn once, a drawn-ahead layer contributing only its
composite. A backdrop layer stays inline in its parent's pass (it reads
the pixels drawn so far), and a shader blend mode's composite still
copies its destination where it draws. The pool's trim between draws
keeps what the previous draw held instead of a fixed 16. One flush sits
between the drawn-ahead layers and the main pass, in place of one per
layer; the flush after an inline layer stays. The stats count the
layers drawn ahead per frame. Done when the reference renders and the
four stage 6 probes diff at zero against the inline order, and the
maintainer has seen the routes draw on the tablet first (Skia stops
this reordering on Adreno 620 and 640 GL drivers below 571; the
tablet's Adreno 610 runs 502,
[gpu-driver-faults](../backlog/gpu-driver-faults.md)), then on the TV,
with the timed reads in Findings. If the Adreno misbehaves under it,
drawing ahead is switched off there as a named entry of that register;
the inline path stays for backdrop layers anyway.

Steps 2 and 3's fixed-function half are independent; 4 needs 2; 5's
layer half needs 4.

**Measure.** On the desktop and the TV: a grid of fading groups (cards
with a background and text under a `draw_display_list` opacity, the
components' fade), the glass (ten frosted panes over moving content,
the components' glass idiom), and a shadow grid (rounded cards with a
blurred shadow, with and without the cutout peephole); the tablet's
glass read. The stage 5 thread still open, the `ROUNDED_SPLIT_AREA`
sweep, rides the TV session. Into Findings, with draw calls, layers per
frame, GPU ms and the raster thread. A device read counts only after
the maintainer has looked at the device running each route, told what
to look for (flicker, black or foreign frames, a layer missing or
black): the frame counters count presents, not correct pictures, and
the tablet's first reads were taken on a client that presented the
drawn frame once in three ([gpu-driver-faults](../backlog/gpu-driver-faults.md)).
The tablet rows read before 99e1f2a1 are retaken.

**Done.** The contract's layers, blend modes and filters draw, with no
"not supported yet" warning left for them; the seventeen reference
renders diff at zero against the renders of 0e6ab617 except where a
draw is new (a fade, a blend, a shadow); the TV reads are in Findings;
the maintainer has seen every route draw correctly on the TV and the
tablet.

## Stage 7: parity, platforms, merge

- The pixel diff over every example and the `sol test` suite, with the
  differences explained one by one. One is known already:
  `packages/core/tests/pixel-snap-motion.test.tsx`, "a letter ends its
  motion with no step under pixelSnap={false}", fails on the branch: the
  last frame of the motion steps 0.073 px against the test's 0.05 bound.
  It failed before the text cleanup (1a90d625) and after it, and still
  fails on 2026-11-19. Explained 2026-11-26: the bound was fitted to
  Impeller. The tail's two larger steps (0.073 and 0.097 px) are not
  re-rasters (the raster count stays zero) and move the snapped and the
  free letter alike: the letter's glyph quads are resampled under the
  transform each frame, and as the rotate track ends their edge columns
  change by a few hundred alpha levels, a tenth of a pixel of centre,
  where Impeller's one text-layer texture resampled smoother. A tenth
  of a pixel is no rounding (half a pixel), so the test's smoothness
  bound widened to 0.12 and its settle bound carries the same
  allowance; pixel parity with Impeller is not a goal. A second one,
  `packages/test/tests/readers.test.tsx`, "gpu is the inventory the
  control API reports": the inventory has carried a `paintShaders` key
  since stage 3 and the test's key list did not; the list is updated.
  Both were the suite's only failures on 2026-11-20 after stage 6's
  step 4 (1173 passed); both pass on 2026-11-26.
- Before the diff runs: main's reference client in `target/main-ref/`
  rebuilt from a main checkout built whole (its own core), since the
  2026-11-18 copy predates stage 3's `flux:gpu` exports and refuses a
  bundle built from today's core; and the alloy examples the branch broke
  made whole. `texture_paint.rs` panicked at its half-alpha precheck (127
  against 128, the unorm8 tie rounding) and has a tolerance of one
  level, the same rule the renders get (2026-11-26). `glyph_run.rs` lost
  its per-mode pixel checks with the GL glyph pass and has a CPU remap
  per coverage mode, checked for a light and a dark word (2026-11-26;
  every mode matches within the example's three levels). `text_layer.rs`
  (untracked) drew through the retired glyph pass and is rewritten over
  `draw_glyphs` or deleted.
- [repaint-patch-union](../done/repaint-patch-union.md) first: the mover
  probes' repaint patch was a third of the window under both renderers, so
  every mover read so far measured that patch, not the mover. Closed
  2026-11-26: the partner of the union was the dev session's badge overlay
  at the top right, in every frame's damage; the overlay now draws only
  inside the frame's patch and a changed overlay folds its own rectangle
  in. The desktop mover probe draws about 100 instances a frame where it
  drew 570. Then damage and partial repaint on the rig path and buffer
  age, re-verified against the new renderer's output; the TV mover reads
  are retaken on the device.
- The end state's TV read: the dense mover probe locked at 50 fps, with
  the patch fixed. [display-list-op-cost](../done/display-list-op-cost.md), the
  performance case this plan started from, closes on it. Read 2026-12-01
  (Findings, "Stage 7: the device reads after the grouping"): 499 and 500
  frames per 10 s, 0 missed. Done: the maintainer looked the same day,
  and display-list-op-cost is closed.
- The layer atlas, measured in stage 6 (Findings, "Step 6b on the
  TV"): on the TV's Mali-T860 each layer drawn ahead costs about 2.5 ms
  of fixed render-pass overhead (the fade route holds 50 fps at one and
  three cards, 39.5 at six, 25 at twelve; neither the window's pass
  breaks, nor MSAA, nor the timer queries explain it). The drawn-ahead
  layers of one nesting level share one atlas storage, each in its own
  region under its own viewport offset and scissor, its stencil cleared
  per region, drawn in one pass; each nesting level gets its own atlas
  (a parent cannot sample the atlas it draws into), the inner level
  first. Blurred layers, backdrops and layers too large for an atlas
  stay as they are. Landed on the desktop 2026-11-26 (Findings, "Stage
  7: the layer atlas"): the fade route draws its twelve layers in one
  pass, and `rendererLayerPasses` counts the passes. Done when the TV's
  fade route at twelve cards is read against 25 fps, with the device
  look. Done: the TV's fade route reads 38 fps (379 to 383 frames per
  10 s, fa4b3d48 onward), and the maintainer looked. The glass route's cost on the TV
  is the same per-pass overhead (stage 6 Findings, "The glass stall on
  the TV": twelve coupled panes run 55 blur passes and twelve captures a
  frame): the panes' blur passes share atlas passes the same way, and
  captures of panes whose read regions do not depend on each other group
  into one. Landed on the desktop 2026-12-01 (Findings, "Stage 7: the
  grouped backdrops"): the glass route's panes capture once a frame and
  share three blur passes. Done: the TV reads 182 to 190 frames per
  10 s against its 2 fps (the badge says 8 to 9; that mismatch is not
  looked at), the Pixel 7 its full 90 Hz, and the maintainer looked at
  both with the badge off.
- A card's shadow as a ring, measured in stage 6: the shadow quad
  reaches three sigmas past the card and most of it lies under the card,
  where the cutout now skips the integral but the quad is still
  rasterized and blended (the TV's shadow route reads 34.5 fps; with
  the shadow fragment flat, about 42, against 50 with no shadow).
  Drawing the shadow as a frame around its cutout leaves the area under
  the card undrawn. Landed on the desktop 2026-12-01 (Findings, "Stage
  7: the shadow ring"): the walk emits four strips around the hole, same
  batch, same program. The TV read is open, and its baseline moved: the
  atlas-era table of b7957e96 reads the shadow route at 43 to 45 fps
  (the repaint patch fix), so the ring is read against that, with the
  maintainer's look for a seam or a missing strip at a card's side.
  Done: 45 to 46 fps on the TV, the maintainer's look found no seam, and
  frozen-clock screencaps show no step at a strip's edge.
- Android, Windows and macOS, and the TV again. Android and the TV are
  done: the TV (Mali-T860), the tablet (Adreno) and the Pixel 7
  (Mali-G710) were read in this stage, with the maintainer's look at the
  TV and the Pixel. Windows is done (Findings, "Stage 7: the Windows
  read, headless", with the windowed read and the maintainer's look);
  macOS moved to a follow-up at the merge
  ([macos-renderer-read](../backlog/macos-renderer-read.md)). Before each platform's
  read, its GPUs are checked against the driver faults
  ([gpu-driver-faults](../backlog/gpu-driver-faults.md)), and the read
  includes the maintainer's look at the device (with the presented-frame
  check from that item where it exists by then).
- The branch merges: merged into main on 2026-12-03, fast-forward. Impeller left at stage 1; what goes here is the
  interim machinery it left behind: the adoption bookkeeping
  (`unadopted` in `raster/targets.rs`), gone 2026-12-01 (4bb330b5:
  every 2D texture is adopted, so an rgba8-srgb or rgba16f draw target
  now displays and binds like any 2D texture; `TextureEntry::handle`
  stays an `Option` for the non-2D shapes).
  The glyph vocabulary and the old GL glyph pass were dealt with early,
  after stage 2 (the vocabulary lives in the `anvil` crate, the pass is
  gone; see Findings, "Where anvil lives").
  The Impeller mentions in `alloy/CLAUDE.md`, the root CLAUDE.md and the
  `impeller-*` upstream notes are updated or closed (done, 30b44259 and
  7421daea). The arm64 Android APK packed a stale `libimpeller.so` (7 MB),
  left in `dist/android/arm64-v8a/` by a main build; the stage dir is
  cleared before staging since 30b44259, and the APK of 2026-12-01 is
  63.7 MB with no `libimpeller.so`.

## Not in scope

- Vulkan or Metal backends. GLES stays the one backend
  ([graphics-backend-strategy](../notes/graphics-backend-strategy.md)).
- Coverage AA as a replacement for MSAA.
- Changes to the recording API the rendertree calls, beyond the stage 3
  shader declaration.

## Findings

### Binary size without Impeller (2026-11-18, stage 1 step 1)

Linux x86_64, `make client`, both from the same tree: main at `4922b6f4`,
the branch at its first commit (the anvil stub, which draws nothing, so
the delta is Impeller alone; the finished renderer adds a few hundred
kilobytes at most).

| Profile | main | own-renderer | delta |
|---|---|---|---|
| `release-opt` (fat LTO, stripped) | 69,074,264 | 65,106,360 | -3,967,904 (-5.7%) |
| `release` (symbols kept) | 99,947,992 | 94,419,224 | -5,528,768 (-5.5%) |

The stripped delta is 4.0 MB, a little under the 4.5 MB of symbol bytes
[replacing-impeller](../notes/replacing-impeller.md) counted: LTO had
already dropped part of Impeller's dependencies.

Android, armeabi-v7a (the TV's ABI), the branch's first Android build on
2026-11-18, a debug player APK (`make android-client ANDROID_ABI=armeabi-v7a`):
48,531,181 bytes, carrying `libmain.so` (38,537,708), `libSDL3.so` and
`libc++_shared.so` and no `libimpeller.so`; main's 32-bit APK carried a
4,987,340 byte `libimpeller.so` beside them. One trap: Gradle packages
every library under `dist/android/<abi>/`, so a `libimpeller.so` staged
there by an earlier main build rides into the branch's APK until it is
deleted (the first build here did exactly that).

### Stage 1 diff against main (2026-11-18)

The six core-only examples were rendered twice from the same staged
bundle at 1280x720: by `sol render` under the anvil client, and by main's
`release` client at `4922b6f4` with the arguments `sol render` passes.
The resting examples (hello-world, text-flow, drag) ran with `--settle
--duration 0.1 --fps 10`, one frame; the animated ones (recurse, spin,
audio) with `--duration 0.5 --fps 10`, five frames. The frames were
compared with `alloy/examples/png_diff.rs`, the diff tool stage 1 added,
at tolerance 0. The diff is reported, not asserted: Impeller is the
reference for "nothing moved", not for correctness.

| Example | Frames | Differing pixels (frame 0) | Of | Max channel difference | Explanation |
|---|---|---|---|---|---|
| hello-world | 1 | 0 | 921600 | 0 | identical |
| text-flow | 1 | 657 | 921600 | 18 | the circle's rim (644), the 1/255 rounding class (13) |
| drag | 1 | 3438 | 921600 | 204 | rounded corners drawn square, the card outlines' edges, a few quad edge pixels |
| recurse | 5 | 114640 (114028 to 114640) | 921600 | 255 | rounded corners drawn square, a few quad edge pixels |
| spin | 5 | 4244 (4244 on every frame) | 921600 | 102 | the stroke-and-fill outline main never painted, rounded corners drawn square |
| audio | 5 | 106 (106 to 110) | 921600 | 22 (22 to 61) | the dot's rim |

**Rounded corners drawn square** (drag, recurse, spin; stage 2). The
diff images mark the corner fan of every rounded rect: drag's surface
(radius 16) and cards (radius 10, fill and outline), recurse's 25 nested
squares (radius a quarter of the side) and its two pause pills, spin's
four buttons (radius 20). In drag, a tolerance of 16 leaves 1204
differing pixels, all of them in the corners. In recurse the nested
squares shade to red in steps of about ten levels, so a corner anvil
fills with a square's color differs from main's (the parent's color) by
one step; a tolerance of 16 leaves 30958 pixels, the corners of the
outer squares. These carry the large maxima (204, 255, 163).

**Edges decided in the fragment stage, and quad edges under MSAA**
(text-flow, audio, drag, recurse). Anvil gives the oval rim and a stroke
band's inner edge analytic coverage; Impeller tessellates and resolves
4x MSAA. The ramps differ by a few levels: text-flow's circle by at most
18 (at (412, 220): anvil `#E2C897`, main `#DFC189`), audio's dot by 22 on
frame 0. Audio's frame 4 reaches 61 in four pixels of the dot's leftmost
column, at the tangent point where the analytic edge meets the quad
edge (anvil `#0B6B97`, main `#0596D4`): the double attenuation stage 1
accepted. Drag's 1 px card outlines on the rotated surface differ along
their whole length by at most 16 (`#0586BEE8` against `#067EB1E9`).
Quad edges, MSAA under both, differ only in single pixels by one sample
of four: recurse's straight edges by 2 to 3 levels (`#110000` against
`#140000`), drag's translucent surface edge by an alpha of 16 (0 against
`0x10`, a quarter of its 0.25 alpha).

**Text** (every example). The text layers draw identically: hello-world
differs in no pixel, and the labels of drag, spin and audio and the
lines and the per-glyph headline of text-flow differ in none, except 13
pixels of text-flow's final "l" (x 591, y 464 to 475, `#827D75` against
`#817C74`). Those are the 1/255 rounding class: a bilinear blend of two
texels whose highp result rounds to the other unorm8 level under anvil.
The translucent cards of drag match main to the unit inside (`#029CDCE3`
under both), so premultiplied color blended in sRGB is the same
convention.

**Spin's stroke-and-fill.** Spin's buttons are `drawStyle="stroke-and-fill"`,
`strokeWidth={2}`, in the translucent `rgba(60,70,90,0.4)`. Main
(Impeller) paints only the fill: apps that used the style saw a fill.
Anvil follows the contract and paints the stroke too, so each button
grows by a pixel all round (the 4244 pixels above, the outline's outer
band at alpha `0x66` where main has `0x00`, plus the corners). The first
cut pushed the stroke as a second instance on top of the fill, and the
stroke's inner half blended a translucent color a second time (alpha
`0xA3` where main had `0x66`); a stroke-and-fill now records one fill of
the shape outset by half the stroke width (`shape_ops` in
`alloy/src/renderer/anvil/record.rs`), the union of the fill and the
stroke covered once, as Skia covers it. A rounded rect's radii join the
outset in stage 2. Spin draws no other difference: its ring is ovals that
pointer input adds, empty in a render, so its five frames are identical
under both binaries.

The unsupported ops each example still hits, one warn line each:

- hello-world, text-flow, audio: none.
- drag, recurse, spin: `[alloy] Renderer: draw_rounded_rect is not
  supported yet; the rect draws with square corners`.

The animated renders are deterministic across the two binaries: recurse
and audio move between frames (recurse's frame 0 and frame 4 differ in
167232 pixels under main), and every frame pair differs only in the
classes above, with the moving bounding boxes in step.

ImageMagick was not enough for this: `magick compare -metric AE` on
ImageMagick 7.1 here prints a weighted fraction, not a pixel count, which
is what made an own tool worth writing. To rerun a diff:
`cargo run -p alloy --example png_diff -- <a> <b> [diff] [--tolerance N]`,
where `a` and `b` are two PNGs or two `sol render` output directories
(frames paired by name), and `diff` a diff image or a directory of them.

### What stage 1 taught

- Fragment-decided edges get no MSAA. Under GLES 3.0 the fragment stage
  runs once per pixel and a discard keeps or drops all samples together,
  so an oval rim, a stroke band's inner edge and a round cap came out
  stair-stepped while the quad edges were smooth. Those edges now get
  analytic coverage, a one-pixel ramp over the signed distance divided
  by `fwidth`, so scaled and anisotropic transforms stay right
  (`alloy/src/renderer/anvil/exec.rs`); MSAA keeps the quad edges. Where
  an analytic edge meets a quad edge (an oval's four tangent pixels, a
  round cap's two junction pixels) the coverage is attenuated twice; the
  diff shows it as audio's 61.
- The per-fragment clip discard is hard-edged under MSAA, where shape
  edges are antialiased. Stage 5's general clips must decide whether it
  stays.
- The instance layout held at 24 floats (six vec4 attributes, 96 bytes,
  `INSTANCE_FLOATS` in `alloy/src/renderer/anvil/walk.rs`) to the end of
  stage 1. A stroke expands the quad by half its width at walk time and
  the fragment stage recovers the inner shape from the width; a line's
  cap and length ride in the texture slot, which shapes do not use.
  Stage 2's per-corner radii need a seventh attribute or the unused
  texture rect of a rect.
- Rect strokes use the Chebyshev inner test (sharp miter corners), not
  the Euclidean offset of the distance, which would round the outer
  corners. Ovals use the gradient-normalized ellipse distance, exact to
  first order and a few percent off for thick strokes on eccentric
  ovals. A stroke width of zero or less draws nothing (the rendertree
  never asks for a hairline); sub-pixel widths draw thin.
- Batches split only at a texture or sampling change; a shape instance
  joins any run. A screen of rects and text layers is one draw per
  text-layer change, which stage 2's text into the frame removes. Anvil
  owns two sampler objects (linear and nearest, clamped, no mipmaps) and
  binds them per batch, so texture-object state stays untouched.
- A nested list's restore pops only what that list saved, and the
  parent's state comes back after the nested walk regardless: stricter
  than Impeller, and an unbalanced nested recording cannot leak state.
- The initial device clip is the target rect, so every instance's clip
  is finite and offscreen draws are rejected before GL; the rendertree's
  "infinite" clip extents of 1e7 intersect down to the target.
- Each draw disables `RASTERIZER_DISCARD` and `SAMPLE_COVERAGE` as well
  as the usual states: both silently kill draws when a shared context
  leaves them on.
- Colors are premultiplied at record time and blended in sRGB, and the
  text layers are sampled upright under anvil's window mapping with no
  flip: drag's translucent cards match main to the unit and hello-world
  differs in no pixel. `raster::offscreen::flip_for_fbo` and its callers
  stayed unchanged.
- The 1/255 rounding class: anvil writes 0.5 from a highp float and the
  driver's unorm8 conversion rounds the 127.5 tie down to 127, where
  Impeller produced 128. It shows in 13 pixels of text-flow and fails
  the strict precheck of `alloy/examples/texture_paint.rs` (a white rect
  at alpha 0.5); that example's other cases pass under anvil except the
  plus blend mode (stage 6). Stage 7's parity pass decides its
  tolerance.
- Main never painted the stroke of a stroke-and-fill draw, so apps that
  used the style saw a fill. Anvil paints it, as one fill outset by half
  the stroke width, so a translucent color covers the union once.
- `half` is a reserved word in GLSL ES 3.00.
- The warn-once macro (`unsupported!` in
  `alloy/src/renderer/anvil/mod.rs`) guards with a relaxed load before
  the swap, so an op that stays partial costs a plain read per record.
  Hello-world records only seven distinct ops.
- `packages/cli/runtime/runtime.mk` keeps the armv7
  `BINDGEN_EXTRA_CLANG_ARGS` variables: rquickjs-sys runs bindgen for any
  non-host target, so they were never Impeller's alone.
- `alloy/examples/pixel_snap.rs` passes its coverage assertions under
  anvil; its snapshot re-make count at 1.5x fails identically on main, a
  stale expectation of the example.

### Stage 2: rounded shapes (2026-11-18)

A rounded rect is its own kind in the shape program (`KIND_ROUNDED_RECT`
in `alloy/src/renderer/anvil/walk.rs`): fill and stroke band are both
analytic over the per-quadrant rounded-box distance, and the plain rect
keeps its exact on-grid path, which `alloy/examples/pixel_snap.rs`
checks. The quad is padded one local pixel past the edge
(`ROUNDED_QUAD_PAD`) so a straight run is not attenuated by MSAA and the
ramp both. Radii are circular, in CSS order, clamped at record time as
CSS clamps them (the rendertree does not clamp for drawing); an
elliptical corner warns once and draws with its x radius; a
stroke-and-fill grows its non-zero radii by the outset. The axis-aligned
`clip_rounded_rect` rides on the instance in device space, one deep (the
device rect and its device radii, eight floats); a nested, a rotated or a
non-uniformly scaled rounded clip degrades to the box with one warning
each, and a mirrored transform swaps the corner radii. Any rect, rounded
rect or oval whose paint has an image color source draws its coverage
times the texel (the `KIND_TEXTURED` flag, the uv from the inverse image
transform at the padded quad's corners; scale-plus-translate maps and
clamp tiling only, the rest warns and draws the solid color); the plain
texture quad is the same path with a rect. The instance is 36 floats in
nine vec4 attributes.

Two edge-quality decisions followed the first renders. The coverage ramp
divided the distance by `fwidth`, an L1 norm, so a diagonal edge ramped
over about 1.4 device pixels and read softer than the quad edges' 4x
MSAA; the gradient's length makes every ramp one pixel wide, and
axis-aligned edges are unchanged. A rounded shape under a rounded clip of
the same radius (the overflow-hidden card) multiplied two ramps on the
shared edge and showed a light rim, 0.6 where main has 1.0; the clip now
composes as the minimum, which is the per-sample AND a stencil clip
gives on a shared edge (0.87 at that pixel, the single ramp against four
samples remains) and errs toward opaque by at most one pixel where two
independent edges cross. Impeller clipped rounded rects through the
stencil under MSAA; anvil's per-instance clip is hard-edged only where it
is a plain box.

| example | after stage 1 | rounded shapes | the two edge fixes | class |
|---|---|---|---|---|
| recurse | 114640 | 17294 (1452 at tolerance 16) | 15065 | rim ramps of 25 nested rounded squares |
| drag | 3438 | 7034 (1177 at tolerance 16) | 5808 | the rotated rounded outlines' rims |
| spin | 4244 | 3180 | 3180 | the stroke-and-fill outline main never painted |
| hello-world | 0 | 0 | 0 | identical |
| text-flow | 657 | 657 | 657 | unchanged |
| audio | 106 | 106 | 106 | unchanged |

Drag's raw count rose because the straight runs of its rotated rounded
rects moved from MSAA to the ramp; at tolerance 16 it fell. Known
limits: under a shrinking transform (a scale below 0.5) the pad covers
less than the ramp's outer half pixel and a sliver of double attenuation
returns (the pad should scale by the inverse axis scale); the rounded-box
distance is continuous only while each radius is at most half the box,
and CSS clamping admits an asymmetric pair (one corner at the full side,
its neighbour at one pixel) that would show a seam on the axis; no render
hits it.

### Stage 2: text straight into the frame (2026-11-18)

**The decision.** Recordings hold atlas cell placements, not glyph keys.
The text atlas takes a new GL texture name on every repack (an eviction
repack now goes through the same replace-at-id path a growth always
took), so a retained recording keeps drawing from the texture it
recorded against until it re-records, and the old name is freed by the
deletion queue when its last handle drops. A move (a growth, an
eviction, a font invalidation) bumps the atlas generation, which damages
the text nodes and requests a frame. Keys were rejected because they
need a raster-side cell table, a hash lookup per glyph per frame on the
TV's weak thread, and a miss path that breaks the complete-frame rule.

**The contract** gained one method, `draw_glyphs`: a run of quads from a
mask atlas under a coverage policy, with an optional gradient, the quads
and the gradient passed as shared `Arc`s so nothing is copied per frame.
The glyph vocabulary stays in `alloy/src/gpu/glyphs.rs` until stage 7
moves it. A `<text>` records its runs under a save, a translate to the
layer origin and a scale by the inverse raster density, so at rest a
glyph samples the atlas texels the layer sampled, once; the scale policy
(the raster density, the stretch while a scale moves, the hinted remake
at rest) is unchanged. The glyph pass and `Text::rasterize` stay for the
stats overlay's own text.

**In anvil** a glyph instance is `KIND_GLYPH` (slot 3; the rounded rect
is 4): the atlas's red channel as coverage, straight-alpha color
premultiplied in the fragment stage, the glyph pass's five coverage
modes and the gradient ramp (four tile modes) ported, the ramp texture
on a second unit rewritten per gradient batch. Batches key on the atlas,
the policy and the gradient; a gradient run is its own batch.
`alloy/examples/glyph_run.rs` draws a word through it and matches the
old glyph pass within 3 levels per channel in every mode. A glyph's
alpha multiplies the rounded clip's coverage (a texel under a stencil
clip scales by the sample fraction), where a shape composes with the
minimum.

**Renders.** hello-world is identical to main on all 60 frames.
text-flow's 13 rounding pixels became 7 (one fewer 8-bit rounding: no
rgba8 layer stands between the atlas and the frame). drag's rotated
labels differ by up to 50 levels because the coverage policy now applies
to bilinearly sampled atlas coverage per device pixel instead of to layer
pixels that were then resampled: one resampling fewer, the intended end
state. Text ink past the layer box is no longer clipped (the layer
clipped at its box plus one line of slack; CSS overflow is visible; no
example relied on it). Under atlas churn (a scratch app stepping its
font size every frame for 120 frames) no stale cell was ever drawn; the
atlas grew from 1024 square to 16384 by 8192 R8 under the device cap of
32768 (the pre-existing growth policy; eviction never happens on the
desktop), and for one frame the old texture lived beside the new one. A
static label differed by at most 2 levels after a growth past 8192 wide
(cell re-make or phase noise). An animating app's frames vary run to run
by up to 2 levels because the glyph worker lands cells at frame
boundaries on its own thread; `sol render --settle` is deterministic
because rest implies every cell has landed.

**The per-text run cache.** Without the layer's currency check every
build re-ran the per-glyph quad work; on `probes/text-prose-bench.tsx`
(40 lines, no repaint boundary, every frame rebuilt) the UI thread's
`paintMs` read 0.74 ms under anvil against 0.05 under main. A text now
keeps its recorded runs with the atlas generation and, while the layer's
old currency key and the generation hold, re-records them by reference
with no per-glyph work; a moving scale reuses the kept runs under the
composite transform; the run styles and line runs are built only when
the record is remade. The 120-frame raster release sweep is gone: the
record owns no texture, and a released text inside a standing recording
would have pinned an old atlas, since a later move never damaged it. An
eviction counts as a move (the packer repacks after evicting even when
it still answers full), so a cached text that no longer touches its
cells is refreshed with everything else and settles within two frames.

| prose bench, desktop, 60 fps | paintMs | UI p50 | p95 | cpu % |
|---|---|---|---|---|
| anvil, before the cache | 0.74 | 0.81 | 0.93 | 7.6 |
| anvil, with the cache | 0.09 | 0.13 | 0.17 | 3.4 |
| main | 0.05 | 0.12 | 0.14 | 4.6 |

Pixel output did not change with the cache (hello-world 0, text-flow
587, drag 7411, spin 3060 differing pixels against main).
`paintOps.draws` reads 38 for the bench under all three; `textLayers`
reads 0 under both renderers and tells nothing now (stage 7 retires or
renames it; re-aimed as `textRasters`, the texts whose runs were
remade, on 2026-11-19, okf/done/text-after-direct-draw.md); `/gpu` lists
resources, not per-frame draw calls, which is
why the measurement added its own counters.

**The glyph fill cost.** On the TV (Mali-T860, 1920x1080, scale 2) with
the window patch off, so every frame is a full render, the prose bench's
1646 glyph instances in one draw call cost 53.8 ms of GPU per frame
(186 frames per 10 s, 313 missed) where the dense mover's 801 rects cost
9.1 ms and Impeller's 27 text-layer quads cost 6.2 ms. On-device
experiments settled the cause: a dedicated minimal glyph program (five
attributes, two varyings, the atlas sample times the alpha,
premultiply, no discard, no branches) draws the same frame in 7.4 ms,
identical at mediump and highp; the same plus the full DirectWrite
coverage math in 12.0 ms. About 0.85 million glyph fragments a frame:
some 53 ns each through the one shape program, fifty times under the
fill rate; under 2 ns through the dedicated one; the DirectWrite math
adds about 5 ns. The cause is the shape program as the Midgard compiler
sees it, nine flat vec4 and four smooth varyings read per fragment, the
kind branches, a discard in both paths and the derivatives in
`footprint()`, which set the fragment thread occupancy; the glyphs are
the one draw with the area to show it. Glyph batches therefore draw
through their own program, which clips by multiplication and never
discards, with the coverage modes and the gradient ramp as one GLSL text
both programs share; a glyph run no longer shares a batch with shapes.
After it the prose bench's full frame costs 31.8 ms on the TV (the text
itself 7.6 ms, locked at 50 on its own; the remaining 24 ms is the
bench's full-window background and chrome through the shape program,
whose per-fragment cost on this GPU is the next thing to trim: a plain
rect fill pays for discards and derivatives it never uses), and the
desktop prose screen draws in two to three draw calls, text and the
shapes between it alternating.

### Stage 2: the measurement (2026-11-18)

**Counters.** `Renderer::draw` returns a `DrawReport` (instances written,
instanced draw calls issued); the raster thread sums the reports into
two cumulative counters beside the pass counters, and `/stats` reports
`rendererInstances` and `rendererDrawCalls` at the top level and
`rendererInstancesPerFrame` and `rendererDrawCallsPerFrame` in the
window block; the overlay shows an INST/DC line. Under the window's
partial repaint a frame's figure counts the patch the frame drew (a
mover is two quads in one call); the whole screen is read as the
cumulative delta around a root `/snapshot`, or on a multisampled window
such as the TV's with `SOLIDRT_WINDOW_PATCH=off`.

**Desktop** (release clients, 60 Hz, 1280x720, scale 1; main is the
reference client of `4922b6f4`; three reads of 10 s each, the mover
probes at clock scale 6, muted).

| probe | client | frames / 10 s | missed | paintMs | GPU ms / frame | inst / frame | dc / frame | cpu % |
|---|---|---|---|---|---|---|---|---|
| dense, 800 rects | anvil | 598 | 0 | 0.01 | 0.6 to 2.1 (low), 14.5 to 15.0 (high) | 546 | 1.0 | 3.8 |
| dense | main | 600 | 0 | 0.01 | 0.5 to 1.6 (low), 12.6 to 15.3 (high) | - | - | 16.5 |
| sparse, 50 rects | anvil | 599 | 0 | 0.01 | 0.6 to 2.6 (low), 5.2 to 5.5 (high) | 30 | 1.0 | 3.1 |
| sparse | main | 599 | 0 | 0.01 | 0.9 to 1.1 (low), 14.8 to 15.7 (high) | - | - | 4.1 |
| prose bench | anvil | 600 | 0 | 0.04 | 15.3 | 2.0 | 1.0 | 3.4 |
| prose bench | main | 599 | 0 | 0.05 | 15.2 | - | - | 4.8 |
| grid of 36 textures | anvil | 599 | 0 | 0.03 | 1.0 to 1.1 | 29.8 | 28.8 | 3.4 |
| grid | main | 600 | 0 | 0.04 | 1.0 to 1.1 | - | - | 4.4 |

The desktop's GPU timer falls into two groups for both clients: a high
group near the 60 Hz period, where the timer counts a wait for a free
window buffer rather than draw work, and a low group that is the work;
the prose bench reads 15.3 under both because its `onFrame` demands
every refresh. The mover rows measure a patch of about 1100 by 300
pixels, not the 20 px mover: the partial-repaint route builds the patch
as the union of this frame's damage with the ring of the last age-1
frames' damage, and on these probes the union reaches from the mover's
older left edge to the window's right edge and from the top of the
window to the mover's bottom, under both renderers (the stats' second
`damagePx` reads about 494,000 under main too). The 546 and 30 instances
per frame are the grid rects inside it; a regression test pins that the
walk itself rejects everything outside a patch clip. Why the union
reaches the top-right corner is an open partial-repaint question
(`alloy/src/raster/repaint.rs`, the route's fold of the ring; a fold of
an empty rect with a non-zero origin is the suspect), not an anvil one.

Whole screen, as the cumulative delta around a root `/snapshot`: the
dense probe is 801 quads in 1 draw call, the sparse one 51 in 1, the
prose bench about 2212 in 1, the grid one call per texture (36). The
UI thread is unchanged on every probe (`paintMs`, p95, 0 missed
presents), and anvil's process CPU is below main's everywhere.

**The scissor.** Impeller set a GL scissor from the list's clip, so a
patch frame paid GPU only inside the patch; anvil applied the clip per
fragment and cleared and drew the whole MSAA target. The walk now
reports the union of the emitted instances' device clip boxes and the
executor scissors its clear and its draws to it, leaving the scissor
test off afterwards as the callers expect. On the desktop the dense
probe's patch frame fell from 11 to 16 ms of GPU to main's level (0.6 to
2.1); on the TV it stayed at 8.9 ms against 8.7 before, since there the
fragments of the rects inside the patch are the cost, not the area
outside it (the full frame reads 9.1).

**Sampler array.** Not needed on the desktop: the 36-texture grid costs
anvil 1.0 to 1.1 ms of GPU and 1.1 to 1.5 ms of frame work, the same as
main, at one draw call per texture. The TV threshold the plan set (more
than 2 ms of raster time per frame on the grid) was not read on the TV;
the option stays open with its design ready.

**TV** (Philips TPM171E, Mali-T860, 1920x1080 at 50 Hz, armeabi-v7a,
the branch client of `64e51022`, cadence hold off, window patch on, 100 s
idle then three reads of 10 s). The device's installed client of
2026-11-12 predates `flux:haptics` in core and could not load today's
bundles, so main's figures are the recorded ones read on this TV with
these probes (2026-10-20 and 2026-10-08).

| probe | main (recorded) | required | anvil, three reads | GPU ms | inst / frame | dc / frame |
|---|---|---|---|---|---|---|
| dense mover, 800 rects, clock x5 | 264 / 10 s | 495 to 500, 0 missed | 496, 499, 495; 0 missed | 8.7 | 665 | 1.02 |
| sparse mover, clock x5 | 500 / 10 s | 500, 0 missed | 500, 500, 500; 0 missed | 3.4 | 40 | 1.01 |
| prose bench | 50 locked, GPU 6.2 ms | 500, 0 missed, dc at most 3 | 500, 500, 500; 0 missed | 0.37 | 2 | 1.01 |

The dense probe's `frameWorkMeanMs` sits around the 20 ms budget (17.8
to 24.6) while every refresh presents, since the figure includes the
raster thread's wait on the GPU; the raster thread uses 18 to 21 % of one
core, the UI thread 10 to 13 %. The prose bench's cold field
(`POST /debug?name=cold`) peaks at 9.3 ms of frame work where Impeller's
27 layers peaked at 83 ms. With the window patch off (every frame a full
render) the dense probe holds 499 frames at 9.1 ms of GPU with 801
instances in one call, and the prose bench drops to 186 frames at 53.8 ms
with 1646 instances in one call: the glyph fill cost above. No drift
across the three reads of any probe; no same-day main APK was needed
(the dense probe is locked, not in the 27 to 49 fps band).

Tool defects met on the TV: `sol android --census` matches no
SurfaceFlinger layer for `com.solidrt.player.dev` although it lists the
layer; `cadenceHold` reads 1 in `/stats` although `SOLIDRT_CADENCE_HOLD=off`
was passed in `sol_env` (throughput was read from the frame counts);
this Android 8's `top -H` prints only the main thread, so the per-thread
CPU came from `/proc`. The TV's dev client is the branch's from
2026-11-18 on.

### What stage 2 taught

- A wide fragment program costs every fragment on Midgard. The one shape
  program read nine flat vec4 and four smooth varyings per fragment,
  branched on the kind, discarded in both paths and took derivatives;
  on the Mali-T860 that put a glyph fragment at about 53 ns where a
  dedicated program spends under 2 ns, fifty times under the fill rate,
  and only the glyphs had the area to show it. Glyph batches now have
  their own program; trimming the shape program's varyings is the next
  read (its full frame of 801 rects is 9.1 ms against a floor near 6).
- A per-fragment clip is not a scissor. Impeller scissored its GL work
  to the list's clip; anvil cleared and drew the whole MSAA target per
  patch frame until the walk reported the union of its clip boxes. The
  desktop paid for it, the TV did not: there the fragments inside the
  patch are the cost.
- The partial-repaint patch on the mover probes is a third of the window
  under both renderers; the route's union of the damage ring is the
  place to look, and the mover rows of any measurement measure that
  patch.
- Under partial repaint the per-frame instance and draw-call figures
  count the patch; the whole screen is the cumulative delta around a
  root snapshot, or a patch-off run on a multisampled window.
- Stage 1's removal of Impeller missed the bare library name in the
  Android activity's loader list (`getLibraries()` in
  `lattice/android/app/src/main/java/com/solidrt/app/SolidRTActivity.java`):
  SDL's loader stopped at the missing `libimpeller.so`, `libmain.so`
  never loaded and the first JNI call killed the process. A grep for
  the crate name does not find a library name in Java.
- Gradle packages every library under `dist/android/<abi>/`, so a
  `libimpeller.so` staged by an earlier main build rode into the
  branch's first APK until it was deleted.
- A network `adb install` to the TV can stall for good; `adb
  kill-server` then `adb connect`, and a `timeout` per install, make the
  retry safe.
- The TV's installed client is only as new as its last install: a
  client that predates a core module (`flux:haptics`) shows an error
  screen on today's bundles, and a same-day baseline of main on the
  device needs main's own APK.
- Recordings over atlas placements are sound as long as the atlas never
  reuses a GL name while a recording may still draw from it; a new name
  per repack plus a generation that damages the text nodes gives that
  with no per-glyph work on the raster thread.
- The desktop's GPU timer counts a wait for a free window buffer on
  frames that demand every refresh; reads split into a high group near
  the frame period and a low group that is the work, and only the low
  group compares renderers.

### Stage 2: the fill program (2026-11-18)

Plain rect fills (kind rect, untextured, no stroke, no rounded clip) draw
through a third program, `fill`: it reads `vDevice`, `vColor` and `vClip`,
applies the clip box as a factor and never discards, as the glyph program
already did; no derivatives, no kind branch. A batch carries its program
(`BatchProgram` in `walk.rs`: fill, shape, glyph). A plain rect joins an
open fill batch, or rides along in an open shape batch when its device
area is below `FILL_FOLD_AREA` (65,536 device pixels, a tuning value to
re-read on the TV), so a list that interleaves rects with other shapes
does not multiply its draw calls; a large rect, or one with no shape
batch open (every app background), opens a fill batch. The area is the
unclipped quad's. Pixel output is identical: the six core examples
differ in no pixel from the branch's output before the change, and the
shape program's rect arm computed coverage 1 with the same clip
predicate, so discard against writing zero is the same under
premultiplied source-over. One case draws in two calls where it drew in
one: rects first, then a texture, then a rect (the leading rects are a
fill batch now).

TV (Philips TPM171E, Mali-T860, 1920x1080 at 50 Hz, release client of
the fill-program tree over `aed5ba5a`, cadence hold off, clock x5 on the
mover, three reads of 10 s after a 100 s idle; "before" is the stage 2
measurement above):

| probe | before: GPU ms / frame | after: GPU ms / frame | frames / 10 s | missed | inst / frame | dc / frame | frameWorkMean ms |
|---|---|---|---|---|---|---|---|
| prose bench, window patch off | 31.8 (186 frames) | 13.3 | 500, 500, 500 | 0 | 1646 | 2.0 | 22.4 |
| dense mover, patch on | 8.7 | 4.2 | 500, 500, 500 | 0 | 665 | 1.03 | 8.8 |
| dense mover, patch off | 9.1 | 3.4 | 500, 500, 500 | 0 | 801 | 1.02 | 6.9 |

The prose bench's full frame is now the text's 7.6 ms plus about 5.7 ms
of fills and compositor; the dense mover's full frame of 801 rects in one
call is 3.4 ms, below the patch-on frame's 4.2 (the patch route's resolve
and copy). The desktop is unchanged (zero pixel diff; draw calls per
frame as before but for the case above).

**Stage 2 is done.** Its Done criteria hold under the default partial
repaint and with the window patch off: the dense mover and the prose
bench run locked at 50 fps on the TV, and a screen of prose draws in two
or three batches. Open from the stage, into the backlog or later stages:
the partial-repaint patch that is a third of the window on the mover
probes under both renderers (`okf/done/repaint-patch-union.md`); the
sampler-array TV read, not taken (its design is above); `FILL_FOLD_AREA`
not yet re-read on the TV.

### What the fill program taught

- The fragment program's shape, not the instance count, set the Mali's
  cost: the same 801 rects in the same single draw call went from 9.1 ms
  to 3.4 ms by dropping discards, derivatives and unused varyings from
  the program they draw through. The mesh program and the direct
  shaders should start minimal and grow, not share an uber-shader.
- A batch's program is a property of the batch, and a cheap-program
  instance may ride along in an expensive-program batch (the shape
  program draws a rect correctly) when that saves a draw call: the
  decision is an area threshold, because the saving is per fragment and
  the cost is per call.
- The reference for a refactor that must not move pixels is the branch's
  own output before the change, not main: a zero diff at tolerance 0 is
  a stronger check than any diff against Impeller.

### Stage 3: the paint shader, and the desktop measurement (2026-11-19)

Steps 1 to 3 landed on 2026-11-18 and 19 (06dc74f5 anvil, 2010a13a
alloy, 799a07c6 flux and core, a026ebcd guides and backlog), each
reviewed before its commit. What the implementation settled beyond the
design above:

- The app's `main` is renamed by macro (`#define main solidrt_paint_main`)
  under `#line 1`, so a compile error reports the app's own line, and the
  epilogue multiplies `fragColor` by the clip factor (box and rounded
  clip), never discards. A source with a `#version` directive (the
  directive, not the word in a comment) is refused; a source without a
  `main` gets an error that says so instead of the GL log's hidden symbol.
- `uSize` and `iResolution` are set after the params, so a param cannot
  displace them; `uSize` is left out of the UI-side uniform table, and
  declared-but-inactive names get inactive slots, so params validate as
  `linkProgram`'s do. An input must be an active `sampler2D` over a 2D
  color texture the renderer holds a handle for; an unknown id throws as a
  shader target's binding does.
- The deletion queue holds textures and programs; a retained recording
  keeps its program alive past `destroyPaintShader`, and the example
  checks a list recorded before the destroy still draws. A paint shader
  the new context refuses on recovery is culled from the UI registry, so
  no stale program name is ever recorded.
- Sampler objects are per (filter, wrap), created on first use; a paint
  batch binds its inputs on units 0.. and the gradient ramp is rebound
  after it when the frame has glyph runs.
- `alloy/examples/paint_shader.rs`: the direct draw equals the same
  source through a shader texture at 128x128 with a largest channel
  difference of 0, and the rect clip, the rounded clip, a 45 degree
  rotation and the retained list behave.
- A `<shader>` whose input texture changes every frame re-records its
  node and the recordings above it (`Damage::Paint`), where `<texture>`
  takes the present-only path: accepted for the stage, in
  `okf/backlog/shader-input-content-change-rebuilds.md`.

**Desktop** (`probes/paint-shader-bench.tsx`, `route=paint|texture`,
36 animated 160x90 panels driven by `uTime` every frame; release client
of 799a07c6 at 60 Hz, 1280x720, scale 1; three reads of 10 s each after
15 s; `probes/paint-shader-bench.sh` is the runner):

| route | frames / 10 s | missed | draw calls / frame | offscreen passes / frame | pass GPU ms / frame | process CPU % |
|---|---|---|---|---|---|---|
| `<shader>` | 599 to 600 | 0 | 37 | 0 | 0 | 8.7 to 10.0 |
| shader texture + `<texture>` | 599 to 600 | 0 | 37 | 36 | 0.68 | 10.9 to 11.8 |

Both routes lock at 60 with 36 panels, so the desktop separates them
only structurally: the texture route runs 36 offscreen passes per frame
(0.68 ms of GPU in the pass timer, 0.29 ms of raster-thread issue time)
and holds 37 textures and 36 pipelines in `/gpu` against one paint
shader and one texture; the paint route's process CPU is about two
points lower. The desktop's GPU frame timer is bimodal here as the stage
2 measurement found (one run's paint read sat in the low group at 4.8 to
5.1 ms per frame, the next in the high group at 15.4 with the texture
route), so it does not compare the routes.

**TV** (Philips TPM171E, Mali-T860, 1920x1080 at 50 Hz, a 960x540
logical window at scale 2, armeabi-v7a; the branch client of 799a07c6,
cadence hold off; 100 s idle then three reads of about 13 s, the second
and third below as per-frame deltas; per-thread CPU from `/proc`, percent
of one core). The probe's default seven columns are 1184 logical pixels,
wider than the TV's window, so the TV read runs `columns=5 panels=30`:
every panel on screen, both routes drawing the same 30 (the last row
clipped by the window's bottom edge alike). With the default grid the
paint route culls the five off-screen panels while the texture route
still renders their 36 passes, so that read is kept only as a check.

| route | frames / s | missed / read | draw calls / frame | passes / frame | frame GPU ms | pass GPU ms | pass issue ms | frame work ms | raster thread | UI thread | process CPU | textures, programs |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `<shader>`, 30 | 50.0, 50.0 | 0, 0 | 31 | 0 | 14.3 | 0 | 0 | 24.7 to 26.1 | 14.7 % | 38 % | 51 % | 1 texture (the glyph atlas), 1 paint shader |
| shader texture + `<texture>`, 30 | 25.2, 25.2 | 345, 346 | 31 | 30 | 29.9 | 6.5 to 6.7 | 34.6 | 67.0 to 67.3 | 54.8 % | 20 % | 81 % | 31 textures, 30 pipelines |
| `<shader>`, 36 default grid (31 drawn) | 50.0, 50.0 | 0, 0 | 32 | 0 | 14.8 | 0 | 0 | 24.2 | 15.2 % | 44 % | 56 % | 1, 1 |
| texture, 36 default grid (31 drawn) | 22.8, 22.8 | 376, 380 | 32 | 36 | 31.4 | 9.3 | 38.7 | 72.0 to 72.3 | 56.8 % | 21 % | 86 % | 37, 36 |

The TV separates the routes where the desktop could not. The paint route
holds the refresh with 0 missed presents across the reads (4 in the first
100 s, the start-up); the texture route presents every other refresh:
its raster thread spends 34.6 ms per frame issuing the 30 offscreen
passes (about 1.15 ms of driver time per pass on this Mali, with 6.6 ms
of GPU behind them) and is the bottleneck, not the GPU. The paint route's
14.3 ms of frame GPU is near the full-frame floor stage 2 estimated
(about 6 ms) plus the plasma fragments themselves (the texture route
renders the same 1.73 million fragments in 6.6 ms of pass time), with
about 1.7 ms left for the 4x MSAA window target's own work on those
pixels; no per-pass cost shows. The UI thread's share is the 30 `params`
writes per frame on both routes (38 % at 50 frames per second against
20 % at 25, about the same per frame). Both routes hold their numbers
across the reads; memory sits at 102 MB against 126 MB. The 36-panel check reads the same way with the five culled
panels discounted.

### What stage 3 taught

- A shader panel's cost was never the shader: on the TV, 30 offscreen
  passes cost 34.6 ms of raster-thread issue time for 6.6 ms of GPU. The
  per-pass driver work (target bind, clear, program and uniform setup,
  the pass's own submission) is what the direct draw removes; the
  fragments cost about the same on both routes (shaded into the 4x MSAA
  window target on one, into rgba8 targets on the other).
- Culling by the window changes what a probe compares. A grid wider
  than the device's logical window drops panels on the direct route and
  keeps their passes on the offscreen one; a probe for two routes has to
  put the same work on screen for both (`columns=`), and the tree
  (`/tree`) is the check that it did.
- The GPU frame timer compares routes on the Mali where it does not on
  the desktop: the paint frame reads as floor plus fragments, with no
  bimodal split.

**Stage 3 is done.** Its Done criteria hold: the example renders; the GL
example diffs the direct draw against the shader texture with a largest
channel difference of 0; the rect clip, the rounded clip and a rotation
draw; params and inputs validate as `linkProgram`'s do; a retained
recording keeps a destroyed handle's program alive until it is dropped
and the program is deleted after; recovery relinks and culls a refused
shader from the registry; the probe's numbers are above for the desktop
and the TV. Open from the stage, into the backlog: a `<shader>` whose
input texture changes every frame rebuilds its recordings
(`okf/backlog/shader-input-content-change-rebuilds.md`).

### Stage 4: paths and gradients, and the desktop measurement (2026-11-19)

Steps 1 to 3 landed on 2026-11-19 (69d2a662 gradients, c20a7903 the
anvil half of paths, 7b90528e the alloy half), each reviewed before its
commit. What the implementation settled beyond the design above:

- A gradient's device rows compose with the inverse of the state's map
  for every op, a line's included: the gradient lives in the op's space,
  and the line's quad reaches device space through its own frame map and
  then the state's, so the state's inverse alone sends a device pixel
  back to where the gradient is defined. The brief had said the line's
  composed map; the review and the walk test (a line starting at x = 20
  reads t = 0.5 at device x = 50) settled it.
- A degenerate gradient source (a zero-length axis, a non-positive
  radius, a singular transform, no stops) warns once through a
  `warn_once!` beside `unsupported!`, since it is not a missing feature,
  and the shape draws its color. The miter limit is clamped to lyon's
  minimum of 1 once at record time, so the cache key, the walk's reach
  and the tessellator see one value (a NaN limit lands on 1 too).
- A tessellation error, and a path that yields no triangle, are cached
  as an empty mesh: the tessellator is deterministic, so the costly case
  is not repeated every frame; the miss flag still counts the run.
- The GL examples are two: `alloy/examples/gradient_fill.rs` (eight
  gradient cases against CPU-evaluated colors, the line case starting
  inside the target so a frame-space evaluation would fail it) and
  `alloy/examples/path_mesh.rs` (both fill rules, the miter tip against a
  bevel and a round join, the three caps, a dashed curve, gradient and
  image fills under a rect clip, a rounded clip and a rotation, a
  stroke-and-fill star, and the cache's 1/0/1 tessellations across a
  redraw and a doubled scale).
- The first desktop read of the static route tessellated 28.75 meshes
  per frame against the expected 0: a polyline (`kinds/line.rs`) built a
  fresh path on every rebuild of its list, and any repaint in the list
  rebuilt every polyline in it, so the mesh cache on the path never saw a
  second frame. The line kind now keeps its drawn paths (the fill's and
  the stroke's) across builds, cleared when the points or `closed`
  change, as the path kind keeps its `d`'s; the dashed path is still
  built per build, as a moving pattern is new geometry. After it the
  static route reads 0.
- A two-point line resolved its box gradient against no box and drew the
  stops' average: it now resolves against its endpoints' extent, a zero
  side grown by half the stroke width on each end.
- The pixel diff against main's reference client could not run: the
  reference binary in `target/main-ref/` predates stage 3's `flux:gpu`
  exports and refuses a bundle built from today's core. The reference
  needs rebuilding from a main checkout with its own core before stage
  7's diff; the path examples were checked by eye (`parse-svg`,
  `on-layout-connect`, `line-points`: every icon, curve, trace, dash and
  cap draws, no `[anvil]` warning), and every refactor step diffed at
  zero against the branch's own previous output.

**Desktop** (`probes/path-bench.tsx`, 30 panels in 5 columns, each a
stroked polyline of N points over a gradient rounded rect; `route=live`
rewrites every polyline each frame, `route=static` keeps them and
flickers a full-window veil so every frame repaints the whole window;
release client of 7b90528e at 60 Hz, 1280x720, scale 1; three reads of
10 s each after 15 s; `probes/path-bench.sh` is the runner):

| route | points | frames / 10 s | missed | draw calls / frame | meshes / frame | tessellated / frame | UI frame p50 ms | process CPU % |
|---|---|---|---|---|---|---|---|---|
| live | 64 | 600 | 0 | 61 | 30 | 30 | 1.42 | 15.5 to 16.4 |
| live, stroke-and-fill | 64 | 599 to 600 | 0 | 61 | 60 | 60 | 1.4 | 18.7 to 20.1 |
| live | 256 | 599 to 600 | 0 | 61 | 30 | 30 | 3.18 | 32.4 to 33.2 |
| static | 64 | 573 to 575 | 0 | 62 | 30 | 0 (28.75 before the line cache) | 0.23 | 7.4 to 8.3 (9.0 to 10.0 before) |
| static | 256 | 574 | 0 | 62 | 30 | 0 | 0.23 | 11.2 to 12.6 (15.3 to 16.3 before) |

Every route holds 60 with 0 missed presents. The desktop's GPU frame
timer sat in its high group (15.6 ms, the wait for a window buffer) on
every read and compares nothing. The process CPU is the figure that
moves: tessellating 30 strokes of 256 points per frame at 60 Hz costs
about 22 points of a core over the static route, about 0.12 ms per
stroke on this desktop, paid on the raster thread where the scale is
known; the static route's remaining cost is the per-frame transform and
upload of the cached meshes (30 strokes of 256 points are about 15,000
vertices, 600 KB a frame at 40 bytes each). The static route's 573 to
575 frames are the veil's 16 ms flicker coalescing with the refresh. The
61 draw calls are 30 sealed gradient batches alternating with 30 mesh
batches over the background: a gradient draw is a batch of its own (the
one ramp texture is rewritten per batch), so a grid of gradient panels
with content between them cannot merge; a ramp atlas would let gradient
batches join (`okf/plans/gradient-ramp-atlas.md`).

**TV** (Philips TPM171E, Mali-T860, 1920x1080 at 50 Hz, a 960x540 logical
window at scale 2, armeabi-v7a; the branch client of 7b90528e, cadence
hold off; `panels=30 columns=5`, every panel on screen; 100 s idle then
three reads of 10 s; per-thread CPU from `/proc`, percent of one core;
`probes/path-bench-tv.sh` is the runner). The static route repaints
through the veil, whose 16 ms flicker coalesces with the 50 Hz refresh,
so its frame counts read against 375, not 500, and missed presents are
its rate signal:

| route | panel | points | frames / 10 s | missed / 10 s | draw calls | tessellated / frame | frame GPU ms | UI frame p50 ms | UI thread | raster thread |
|---|---|---|---|---|---|---|---|---|---|---|
| live | rounded, gradient | 64 | 259 | 240 | 61 | 30 | 38.6 | 21.0 | 65 % | 40 % |
| live | plain, gradient | 64 | 289 to 294 | 204 to 211 | 61 | 30 | 15.6 | 20.3 | 72 % | 40 % |
| live | plain, solid | 64 | 494 to 500 | 0 to 6 | 60 | 30 | 14.1 | 19.3 | 115 to 118 % | 63 to 69 % |
| live | plain, solid | 256 | 181 | 316 to 318 | 60 | 30 | 15.9 | 54.4 | 117 % | 60 % |
| static | rounded, gradient | 64 | 124 | 253 | 54 | 0 | 33.5 | 3.2 | 6 % | 24 % |
| static | plain, gradient | 64 | 345 to 352 | 29 to 30 | 62 | 0 | 21.3 | 3.2 | 16 % | 51 % |
| static | plain, solid | 64 | 375 | 0 | 61 | 0 | 19.9 | 1.4 | 9 % | 40 % |
| static | plain, solid | 16 | 375 | 0 | 61 | 0 | 19.6 | 1.3 | 8 % | 26 % |
| static | plain, solid | 256 | 233 to 297 | 84 to 136 | 61 | 0 | 22.3 | 1.7 | 8 % | 85 to 91 % |

The static solid rows are the renderer's own cost with the cache holding
(0 tessellations): the veil's full-window fill (about 2 million device
fragments through the fill program) sets the GPU floor near 20 ms, and
the raster thread's share grows with the vertex count, from 26 percent at
16 points per stroke to 40 at 64 and 85 to 91 at 256: about 7 ms a frame
of base work (the walk, 61 draw calls, the present) plus about 1.5
microseconds per vertex for the per-frame transform and upload of the
cached meshes, 29 ms a frame for the 15,000 vertices of the 256-point
case, which no longer holds the refresh. That is the case the design
named: a slot table or retained GPU meshes
(`okf/plans/retained-mesh-buffers.md`). Tessellation itself is cheap
beside it: the live solid rows add 30 tessellations a frame for about 3
ms of raster thread at 64 points, and the GPU time is the same.

Gradients cost twice over on this Mali. The gradient itself is 1.5 ms
of GPU (plain gradient against plain solid, 15.6 against 14.1), but the
per-batch rewrite of the one ramp texture stalls the pipeline: the live
plain gradient row presents 289 frames with 204 missed where the solid
row presents 494 with 0 to 6, at the same GPU time and the same thread
shares, and the static plain gradient row misses 29 to 30 presents where
the solid one misses none. A ramp atlas uploaded once per draw removes
the rewrite (`okf/plans/gradient-ramp-atlas.md`, raised by this read);
glyph gradient runs have rewritten the ramp the same way since stage 2.
The rounded corners cost more than either: thirty rounded gradient
panels of 320x180 device pixels (1.7 million fragments) through the
shape program's gradient variant cost 33.5 ms of GPU against 21.3 as
plain gradient rects, the shape program's per-fragment price stage 2
measured, now on the most common UI shape
(`okf/plans/rounded-rect-fill-program.md`).

The live rows are bound on the UI thread before anything the renderer
does: rewriting thirty polylines' points a frame costs 19 to 21 ms of UI
time at 64 points and 54 ms at 256 (115 to 118 percent of a core counts
a second thread of the same name), about 7 to 10 microseconds per point
on this armv7, where the desktop spends 1.4 and 3.2 ms. That is the
rendertree's points write path (the marshal, the polyline's path build,
the list rebuild), not anvil's; the live solid row still holds 50 fps at
64 points because the raster thread and the GPU keep up with it
(`okf/backlog/polyline-points-write-cost.md`).

### What stage 4 taught

- A cache on the geometry only helps when the element keeps the geometry:
  the renderer's mesh cache was correct from the first commit and useless
  for polylines until the line kind kept its path across rebuilds. The
  count the stats carry (`rendererTessellatedPerFrame`) is what made it
  visible; a bench that repaints without rebuilding (the veil) is what
  reads the retained case at all, since a static screen demands no frame.
- Evaluating a gradient in device space, through rows composed in the
  walk, removed a varying from every program and made lines, rotations
  and nested transforms right for free; the composition is two 2x3
  products per op. The op's space, not the quad's frame, is where a
  gradient is defined, and the map to invert is the state's.
- Clamp a value once where it enters (the miter at record time), not in
  each consumer: a key that holds the unclamped value misses the cache on
  every animated frame and never matches a NaN.
- The TV reads a cost the desktop hides three times over: the per-frame
  upload of cached meshes (invisible at 9 percent of a desktop core, 29
  ms a frame on the Mali), the per-batch ramp rewrite (a stall the
  desktop's driver absorbs), and the shape program on rounded rects. A
  mesh cache is the first half of a retained path; the second half is
  the GPU buffer.
- A bench must isolate the renderer from the app: the live route is
  UI-bound on the TV, and only the static route with plain solid panels
  reads the mesh program alone. Every variant the probe takes
  (`radius`, `gradient`, `points`, the veil) exists because one read
  could not say which thread or which program paid.
- A reference binary ages: main's client could not load today's bundle
  two stages later. The reference for a refactor is the branch's own
  previous output (zero diffs at every step here); the reference for
  parity needs a main checkout built whole.

**Stage 4 is done.** Its Done criteria hold: every
`draw_path` the rendertree records draws (both fill rules, caps, joins,
the miter limit, dashes); gradients draw on rects, rounded rects, ovals,
lines, paths and text through one ramp path; both examples' checks hold;
a retained list's redraw tessellates nothing; the walk tests cover the
batch rules, the rows composition, the cache key and the scale bucket;
the desktop and TV numbers are above. Open, into the backlog: retained
GPU meshes (the TV's per-frame upload), the ramp atlas (the per-batch
stall and the merged gradient batches), a lean rounded rect fill program,
the polyline points write cost on the UI thread, and the main reference
client's rebuild for stage 7's diff (tiny). On 2026-11-19 the renderer
items were folded back into the plan: the meshes, the ramp atlas and the
rounded program into stage 5, the reference client into stage 7. The
polyline write cost is UI-thread work, not the renderer's, and stays in
the backlog.

### Stage 5: the text atlas cap, and the instance layout (2026-11-19)

Step 3 landed first (5098212e), independent of the renderer: the text
atlas side is capped by a lattice policy (`TEXT_ATLAS_MAX_SIDE`, 4096, set
in `apply_paint_policy`), the device limit only lowering it, and the
existing two-second eviction runs at the cap; `/stats` reports
`textAtlasWidth` and `textAtlasHeight`. The churn probe
(`probes/text-atlas-churn.tsx`) reads it on the desktop and the TV at the
stage's measurement.

Step 1a landed as 59baf506. What the implementation settled beyond the
design above:

- The device position no longer travels as a varying: every fragment
  stage computes it from `gl_FragCoord` (`device()`), which equals the
  old `vDevice` at pixel centres exactly, and is right under perspective
  where a linearly interpolated position would not be (GLSL ES 3.00 has no
  `noperspective`). The pre-stage renders of 17 entries diff at zero
  pixels, except six pixels at one level on the paint shader example.
- Gradients are evaluated in the quad's local space from a `vOp` varying,
  through rows the instance carries, which reverses stage 4's device-space
  rows on purpose: the device-to-op map is projective under perspective,
  and one smooth vec2 varying costs less than a 3x3 and a divide per
  fragment. No inverse remains for quads; a line composes the gradient's
  rows with its own frame. A singular map no longer has a special case.
- The two-corner `tex` interpolation is separable, so it cannot carry a
  rotated image map: textured shapes and texture quads carry affine texel
  rows in the gradient slots instead (packed kind 0), evaluated at the
  quad's corner in the vertex stage, and an image source now draws under
  any invertible 2D affine. `tex` stays filled because the glyph program
  and the tests read it.
- The ramp atlas is a 256-row texture behind a pure `RampTable`: rows by
  the gradient's `Arc`, LRU over rows unused this draw, only newly
  assigned rows uploaded, once per draw before any batch. A row is
  reassigned only when a draw holds more distinct gradients than the table
  has free rows, and that upload may wait on the previous draw; past 256
  distinct gradients in one draw the rest draw their paint's color, warned
  once. Gradient quads now join a batch of their class (`graded` is a
  class key like the texture), glyph runs join whatever their gradient,
  and the fill program stays untouched for solids.
- Path meshes kept device-space vertices in this step, their gradient
  and texel rows over homogeneous device pixels divided by a projective
  denominator row, so a gradient stroke draws under perspective before
  step 1b retains the meshes in path space; a mesh with a box corner
  behind the eye was not drawn until then.

Step 1b landed as 1a3855dd: a mesh keeps a vertex and an index buffer on
the GPU in the path's space, uploaded at its first draw (`STATIC_DRAW`)
and returned to the deletion queue when its `Arc` drops; a slot whose
queue is not the drawing renderer's belongs to a renderer that died with
its context and is replaced, the old names going onto the old queue that
nobody drains. One draw call per path op, with the 3x3 map (a column-major
mat3 of euclid's rows), color, clip, rounded clip, gradient rows and texel
rows as uniforms; the mesh program places the vertex homogeneously as the
quads do and evaluates a gradient or an image from a path-space varying,
so no inverse and no denominator remain anywhere, and a mesh with a corner
behind the eye is drawn and clipped by the rasterizer. The mesh VAO keeps
the last mesh's buffers bound after a draw, which keeps a deleted buffer
alive until the next mesh draw rebinds (GL's rule, noted in `draw`). A
stroke-and-fill path is now two draw calls where it was one batch. The
desktop static route (30 panels, release client, 60 Hz) after it, process
CPU percent of one core, three reads: 64 points 7.0 to 7.9 (stage 4: 7.4
to 8.3), 256 points 6.9 to 8.0 (stage 4: 11.2 to 12.6), both 574 frames,
0 missed, 62 draw calls, 0 tessellated: the vertex count no longer costs
the raster thread on the desktop. The pre-stage renders diff at zero
pixels after both steps (the paint shader example's six pixels aside).

Step 2a landed as eb5e5740: every clip draws. The axis-aligned rect box
and the single axis-aligned rounded clip per instance stay the fast
paths; everything else (rotation, skew, non-uniform scale, perspective,
a rounded clip inside another, every oval clip, every difference op) goes
through the stencil by depth counting: an intersect raises its shape
(EQUAL, INCR), a difference raises the clip box and lowers the shape back
(DECR), a restore replaces everything above the popped depth (LESS,
REPLACE), and every draw batch carries the depth it tests at. What the
implementation settled beyond the design above:

- A restore covers the area the raises could have touched, not the
  popping state's clip box: no clip draw is held to the box (neither the
  fill nor the mesh program discards), so an intersect shape reaching
  past the parent's box would leave its depth outside the box and cut
  the parent's later draws there. `State.raised` carries the union, and a
  larger area is harmless under LESS.
- A rect clip is a quad through the fill program under its full map; a
  rounded rect or an oval is a lyon path built once into the op
  (`OnceLock<Path>`), tessellated through the mesh cache and retained on
  the GPU as a path is, so a retained list keeps its clip meshes. With
  the color mask off under MSAA the stencil edge is per sample, which is
  the antialiasing Impeller's tessellated clips had.
- The clip draws are not in the walk's scissor union, which is safe: a
  draw tests the stencil only inside its box, which is inside the union,
  and the next draw's scissored clear covers everything it will read.
- Every rect and oval with a shadow records a difference clip, ignored
  before this step and now three stencil draws per shadow and a batch
  break; a shadow probe under a translucent rect, rounded rect and oval
  differs from the pre-stage render by 135,277 pixels, the cutouts. The
  reference set (no shadows) still diffs at zero.
- Past stencil depth 255 a clip warns once and degrades to its box.

Step 2b landed as 2f6fc29f: a `Rounded` batch class and program for a
rounded rect fill and for a plain rect fill under an axis-aligned rounded
clip (the rounded-box distance and its coverage, the rounded clip as the
same minimum the shape program takes, the clip box as a factor, no
texture, no kind branch, no discard; a gradient variant), with the fill
program's fold rule under `FILL_FOLD_AREA` for a small one in an open
solid shape batch. The pre-stage renders diff at zero except
`layout-slide`: 32 pixels on the top row of rounded corners under a
same-radius rounded clip, where the new program reads the analytic
coverage (0.38, 0.68, 0.88, 0.98 at the four pixel centres) and the shape
program had written a hard step. The maintainer's rule: pixel identity
with the previous output is not the goal; a difference is explained, and
a right one is kept. The cause, found in the review: the shape program's
leading box-clip discard ends its lane of the 2x2 derivative quad, so on
an edge row whose clip edge lies at an odd device coordinate the inside
fragments lose their neighbour, `footprint()` falls to its floor and the
corner coverage collapses to a step; the rounded program has no discard
before its derivatives. The shape program got the same fix after the
step: the box clip as a factor, the one discard after every derivative.

**Desktop after the five steps** (`probes/path-bench.tsx`, 30 panels in 5
columns, release client of 2f6fc29f at 60 Hz, 1280x720, three reads of
10 s each after 15 s; `probes/path-bench.sh`):

| route | points | variant | frames / 10 s | missed | draw calls / frame | meshes | tessellated | process CPU % |
|---|---|---|---|---|---|---|---|---|
| live | 64 | | 599 to 600 | 0 | 61 | 30 | 30 | 15.6 to 16.5 (stage 4: 15.5 to 16.4) |
| live | 256 | | 599 to 600 | 0 | 61 | 30 | 30 | 29.9 to 30.5 (32.4 to 33.2) |
| live | 64 | gradient=0 | 599 to 600 | 0 | 61 | 30 | 30 | 15.0 to 15.9 |
| live | 64 | radius=0 | 599 to 600 | 0 | 61 | 30 | 30 | 15.9 to 16.8 |
| static | 64 | | 574 | 0 | 62 | 30 | 0 | 7.5 to 9.0 (7.4 to 8.3) |
| static | 256 | | 573 to 574 | 0 | 62 | 30 | 0 | 6.7 to 7.6 (11.2 to 12.6) |
| static | 64 | lines=0 | 574 | 0 | 3 | 0 | 0 | 5.8 to 6.8 |
| static | 64 | lines=0 radius=0 | 573 to 575 | 0 | 3 | 0 | 0 | 5.8 to 6.8 |

The static route no longer pays per vertex (256 points reads as 64), and
the gradient grid alone draws in three calls (the background, one merged
batch of thirty gradient rounded panels, the veil) where stage 4 sealed a
batch per gradient. The live route is bound on the UI thread's points
write as before. The 61 calls with sparklines are painter's order: a
panel, its path, the next panel.

**Tablet** (Galaxy Tab A7, Adreno 610, the release client of 2f6fc29f;
`probes/rounded-clip-panes.tsx`: ten panes of `<view overflow="hidden"
clipRadius={16}>` with a plain fill and a 128 px texture slice under the
clip, every pane sliding between 300x140 and 520x220 on a 2 s layout
transition; SurfaceFlinger present timestamps of the player's BLAST layer
over the slide, GPU span frameReady minus queue time, the client's
per-thread CPU from /proc over 3 s):

| panes | presents in the slide | interval p50 / p90 | GPU span p50 | raster thread |
|---|---|---|---|---|
| rounded, with the slice | 124 | 16.6 / 17.2 ms | 16.1 ms | 32 % |
| plain (radius 0), with the slice | 124 | 16.7 / 17.1 ms | 12.5 ms | 32 % |
| rounded, flat fill only | 122 | 16.7 / 17.3 ms | 13.8 ms | 31 % |

Every row holds 60 fps where the item's table under Impeller read 50 /
66 ms with ten rounded panes reflowing. The rounded clip's own cost is
the GPU span's difference, about 3.5 ms with the slice under it and 1.3
without, which is the per-fragment price of the rounded-box distance on
every instance under the clip (the slice draws through the shape program,
the fill through the rounded program), no longer a per-frame path or
stencil. Adding or removing a pane at the end of the grid moves no other
pane, so those commands slide nothing in this probe; the toggle is the
reflow the item measures.

**The text atlas churn** (`probes/text-atlas-churn.tsx`, a text stepping
its font size by one every frame from 12 to 96, at one and at four
styles, desktop release client, 90 s): the atlas reads 4096 x 4096 from
the first sample and stays there, the client's resident memory flat at
about 217 MB, 300 frames per 5 s window, 0 missed. Under the old cap the
same churn took the atlas to 16384 x 8192 (okf/plans/text-atlas-cap.md).
On the TV (four styles, 90 s) the atlas reads 4096 x 4096 throughout,
resident memory flat at 141 MB, 250 frames per 5 s, 0 missed, 8.5 ms of
GPU a frame. The item is done.

**TV after the five steps** (Philips TPM171E, Mali-T860, 1920x1080 at 50
Hz, a 960x540 logical window at scale 2, armeabi-v7a; the client of
2f6fc29f, cadence hold off; `panels=30 columns=5`; 100 s idle then three
reads of 10 s; per-thread CPU from `/proc`; `probes/path-bench-tv.sh`).
The static route repaints through the veil, so its frame counts read
against 375 and its missed presents are its rate signal; `lines=0` draws
the panels alone, so the per-program cost reads against the plain solid
row's floor, which is the veil's full-window fill:

| route | panel | points | variant | frames / 10 s | missed / 10 s | draw calls | tessellated / frame | frame GPU ms | raster thread | stage 4 |
|---|---|---|---|---|---|---|---|---|---|---|
| live | rounded, gradient | 64 | | 280 to 281 | 218 to 220 | 61 | 30 | 35.7 | 45 % | 259 / 240 / 38.6 ms / 40 % |
| live | rounded, solid | 64 | gradient=0 | 372 | 128 to 129 | 61 | 30 | 26.9 | 51 % | |
| live | plain, solid | 64 | gradient=0 radius=0 | 371 to 498 | 2 to 129 | 60 | 30 | 13.3 | 68 to 73 % | 494 to 500 / 0 to 6 / 14.1 / 63 to 69 % |
| live | plain, solid | 256 | gradient=0 radius=0 | 163 to 180 | 317 to 335 | 60 | 30 | 13.9 | 57 to 64 % | 181 / 316 to 318 / 15.9 / 60 % |
| static | rounded, gradient | 64 | | 124 to 125 | 256 | 57.5 | 0 | 37.4 | 13 % | 124 / 253 / 33.5 / 24 % |
| static | rounded, solid | 64 | gradient=0 | 207 | 178 to 180 | 57.2 | 0 | 28.3 | 14 to 17 % | |
| static | plain, solid | 64 | gradient=0 radius=0 | 375 | 0 | 61 | 0 | 19.7 | 21 % | 375 / 0 / 19.9 / 40 % |
| static | plain, solid | 256 | gradient=0 radius=0 | 375 | 0 | 61 | 0 | 19.9 | 21 % | 233 to 297 / 84 to 136 / 22.3 / 85 to 91 % |
| static | rounded, gradient | 64 | lines=0 | 124 to 126 | 249 to 252 | 3 | 0 | 38.5 | 8 to 9 % | |
| static | rounded, solid | 64 | lines=0 gradient=0 | 251 to 252 | 172 | 3 | 0 | 29.2 | 8 % | |
| static | plain, gradient | 64 | lines=0 radius=0 | 256 to 264 | 94 to 96 | 3 | 0 | 24.6 | 15 to 18 % | |
| static | plain, solid | 64 | lines=0 gradient=0 radius=0 | 375 | 0 | 1 | 0 | 18.6 | 11 % | |

Three things the read says:

- Retained meshes hold. The static solid route at 256 points reads as
  the 64-point one: 375 frames, 0 missed, the raster thread at 21
  percent where stage 4 read 85 to 91 and missed 84 to 136 presents; the
  live solid route at 256 points is unchanged (UI-bound, 30 tessellations
  a frame). The item's "under 20 percent" reads 20.5 to 21.3; the
  remaining share is the walk, the 61 draw calls and the present. The UI
  thread's share did not resolve in this read (no thread above the
  raster's stood out in `/proc`; stage 4's column came from the same
  runner), which is a gap to close when the live route is next read.
- The ramp atlas removed the stall but the per-instance gradient costs
  more per fragment: the thirty plain gradient panels alone cost 6.0 ms
  of GPU over the solid floor (24.6 against 18.6) where stage 4's uniform
  rows cost 1.4 (21.3 against 19.9), and the batch merge the atlas bought
  (three calls for the grid) does not pay it back on this GPU. The fill
  gradient program gained two flat vec4 varyings (the rows) and a smooth
  vec2 (`vOp`) over the uniform path, and unpacks the kind and tile from
  a float with an integer division per fragment; by stage 2's measure
  (about 1.2 ms per varying per 1.7 million fragments on this Mali) that
  is the whole difference.
- The lean rounded program is not lean on this GPU: thirty solid rounded
  panels alone cost 10.6 ms over the solid floor (29.2 against 18.6),
  where the shape program's rounded gradient panels cost about 12 over
  it in stage 4 (33.5 against 21.3, the gradient's 1.4 taken out). The
  branches, the texture and the discard were not the price; the program
  reuses the shape vertex stage and reads its thirteen varyings, and the
  rounded-box distance with its derivatives runs on every one of the 1.7
  million fragments of panels whose corners cover a few thousand.

So two of the stage's items do not meet their "Done looks like" on the
TV, and the fix for each is a design change, not a tuning:

1. The gradient's parameter belongs in the vertex stage: a linear
   gradient's t and a radial one's (x', y') are affine in the op's space,
   so the vertex stage maps the quad's corner through the rows and the
   fragment reads one smooth vec2 (perspective-correct, exact), plus one
   flat vec4 for the ramp row, the kind and the tile as separate floats.
   That removes `vGradX`, `vGradY`, `vOp` and the integer unpack from
   every gradient fragment; the rows stay on the instance, so the batches
   still merge. The mesh program does the same from its uniforms.
2. A rounded rect's analytic fragments must be few: the walk emits a
   rounded rect fill as a plain fill of its inner rect and its four edge
   bands (the fill program, coverage 1) and four corner quads through the
   rounded program (nine instances, the analytic distance on a few
   thousand fragments), the same split for a plain fill under a rounded
   clip; and the rounded program gets a vertex stage of its own that
   emits only what it reads. Below a size where nine instances cost more
   than the fragments (a chip, a small button) the rect stays one rounded
   instance; that threshold is a named constant read on the TV.

Neither is in the stage as planned; both fold into it (stage 5 step 2c
and 2d) rather than into new backlog items, pending the maintainer's go.

Step 2c landed as c4481ee3 (the maintainer's go, 2d held for the
question whether a segment split is standard: it is WebRender's segments
and Skia's rrect fill op, Impeller tessellates instead). The TV, the same
method, the client of c4481ee3:

| route | panel | variant | frames / 10 s | missed / 10 s | draw calls | frame GPU ms | before 2c | stage 4 |
|---|---|---|---|---|---|---|---|---|
| static | plain, gradient | lines=0 radius=0 | 305 to 306 | 65 | 3 | 23.0 | 24.6 | |
| static | rounded, gradient | lines=0 | 155 to 157 | 217 to 218 | 3 | 33.6 | 38.5 | |
| static | plain, gradient | radius=0 | 289 | 87 | 62 | 24.2 | | 345 to 352 / 29 to 30 / 21.3 |
| live | rounded, gradient | | 309 to 312 | 188 to 190 | 61 | 32.1 | 35.7 | 259 / 240 / 38.6 |

The gradient fragment's one varying fewer and no integer division are
worth 1.6 ms on the plain grid and 5 on the rounded one, and the live
rounded gradient route now beats stage 4; but the plain gradient panels
still cost 4.4 ms over the solid floor against stage 4's 1.4, and the
static plain gradient row misses 87 presents where stage 4 missed 30.
What is left between the two programs: one flat vec4 (`vGradMeta`) the
old program did not read, and the kind and tile branches, which were on
uniforms (free: the compiler specialises them) and are now on a flat
varying, which the compiler cannot treat as uniform. The way back to the
old count is to make the kind and the tile batch keys again (a uniform
per batch; gradients of one kind and tile still merge, which is every
grid) and carry the ramp row as a third smooth component of `vGrad`
(constant per quad, so its interpolation is exact): the fill gradient
program then reads vColor, vClip and vGrad, the three the stage 4
program read, with uniform branches. A small step, 2c-bis, if the
maintainer wants the item's criterion met before 2d.

Step 2c-bis landed as e9b2d2c3: the kind and the tile are batch keys
again (`GradientClass`, beside the program and the stencil depth), set
per batch as the `uGradMeta` uniform the mesh program already took, and
the ramp row rides as the third component of the smooth `vGrad`; only the
glyph program, whose runs join whatever their gradient, still reads the
kind and the tile per instance (`vGradMeta`, a vec2). The fill gradient
program reads vColor, vClip and vGrad, as stage 4's did, and branches on
uniforms. Step 2d landed as 2937bcb6: the walk splits a rounded fill (a
rounded rect, a plain rect under the per-instance rounded clip, or both)
under an axis-aligned 2D map at or above `ROUNDED_SPLIT_AREA` (16,384
device pixels, 128 x 128) into a grid cut at every corner's extent plus a
margin of the quad pad and one device pixel; cells whose coverage is 1
merge row-wise into plain rect fills through the fill program, the cells
along the edges and in the corners into rim pieces through the rounded
program, cells beyond the clip's margin are dropped, and a split with no
plain piece (a pill) stays one instance. A rim piece carries the whole
shape quad in `tex` and the rounded program's own vertex stage places
vLocal and vShape from it, so a piece evaluates the distance the unsplit
quad evaluated, over the same points; a rim piece never folds into a
shape batch, whose program measures the shape from the drawn quad. For
the bench's 160 x 90 panel at radius 6 a split is 8 rim and 3 plain
pieces, and a plain rect well inside a rounded clip is one plain fill, so
a clipped card's contents leave the rounded program. The cuts are per
corner, not per side: with unequal radii a cell can straddle a corner's
square while its centre lies outside it. Step 2c-ter landed as f7619a58:
the ramp row's texel-centre v is computed in the vertex stage (exact, 256
rows), so a gradient fragment does no divide; the atlas height is then a
vertex-stage uniform in every program over the shared vertex stage, the
paint shaders among them, and alloy's paint uniform table leaves it out
beside the target size. The seventeen reference renders diff at zero
pixels after each of the three steps, but six on `view-layout`'s
right-edge corner arcs after 2d, one level in one channel at equal alpha:
a rim piece interpolates vLocal over its own quad, and the noise crosses
a rounding boundary where the unsplit quad did not.

**TV after the three steps** (the same machine and method as the tables
above; three windows of 10 s; frames and missed presents per 10 s are
here the deltas of the stats counters over each window, which reads the
frames column higher than the earlier tables did for the static route;
missed presents, draw calls and GPU ms are comparable throughout):

| client | route | panel | variant | frames / 10 s | missed / 10 s | draw calls | frame GPU ms | before | stage 4 |
|---|---|---|---|---|---|---|---|---|---|
| 2c-bis e9b2d2c3 | static | plain, gradient | lines=0 radius=0 | 447 to 448 | 53 | 3 | 22.4 | 2c 23.0 | |
| 2c-bis | static | plain, gradient | radius=0 | 426 to 429 | 71 to 74 | 62 | 23.3 | 2c 24.2 | 21.3 |
| 2c-bis | static | rounded, gradient | lines=0 | 279 to 280 | 220 to 221 | 3 | 33.5 | 2c 33.6 | |
| 2c-bis | live | rounded, gradient | | 306 to 307 | 193 to 194 | 61 | 32.6 | 2c 32.1 | 38.6 |
| 2d 2937bcb6 | static | plain, solid | lines=0 gradient=0 radius=0 | 500 | 0 | 1 | 18.6 | 2b 18.6 | |
| 2d | static | rounded, solid | lines=0 gradient=0 | 459 to 460 | 40 | 61 | 21.8 | 2b 29.2 | |
| 2d | static | rounded, gradient | lines=0 | 375 | 125 | 62 | 26.6 | 2c-bis 33.5 | |
| 2d | static | plain, gradient | lines=0 radius=0 | 439 to 447 | 52 to 61 | 3 | 22.4 | 2c-bis 22.4 | |
| 2d | static | rounded, gradient | | 374 to 375 | 125 to 126 | 87 | 24.5 | 2b 37.4 | 33.5 |
| 2d | live | rounded, gradient | | 424 to 425 | 75 to 76 | 91 | 21.7 | 2c-bis 32.6 | 38.6 |
| 2c-ter f7619a58 | static | plain, gradient | lines=0 radius=0 | 455 to 459 | 41 to 45 | 3 | 21.8 | 2d 22.4 | |
| 2c-ter | static | plain, gradient | radius=0 | 439 to 440 | 60 to 61 | 62 | 22.8 | 2c-bis 23.3 | 21.3 |
| 2c-ter | static | rounded, gradient | lines=0 | 384 to 386 | 115 to 116 | 62 | 25.9 | 2d 26.6 | |
| 2c-ter | live | rounded, gradient | | 429 to 434 | 66 to 72 | 91 | 21.0 | 2d 21.7 | 38.6 |

The raster thread reads 11 percent on the floor row, 17 to 24 on the
plain gradient grid, 21 to 25 on the rounded rows and 77 to 79 on the
live route (2c-bis: 49 to 50). What the read says:

- The rounded program's item holds. Thirty solid rounded panels cost 3.2
  ms of GPU over the plain solid floor (10.6 before the split), rounded
  gradient panels 4.1 ms over the plain gradient grid (11.1 before), and
  with the sparklines the rounded gradient route reads 24.5 ms against
  the plain gradient route's 22.8, 1.7 apart, where stage 4 read 33.5
  against 21.3. The live route misses 66 to 76 presents where stage 4
  missed 240 and 2c-bis 193. Only about 7 percent of a panel's
  fragments go through the rounded program now (the corners of radius 6
  plus a 1.5 local pixel band), so most of what remains over the floor
  is the draw calls: the grid draws in 61 calls, not 3, because a
  panel's rim batch and plain batch alternate, and the raster thread
  doubles against the floor row for it.
- The ramp atlas's item holds on its criteria (one atlas upload per
  draw, merged batches, zero diff): the plain gradient grid draws in 3
  calls at 21.8 ms where stage 4 sealed a batch per gradient and read
  21.3 with the sparklines (now 22.8). The 1.5 ms left against stage 4
  is not the varying count (three, as then) nor a branch or a divide
  (none per fragment); what differs is the atlas sample (a 256-row
  texture, one row read, where stage 4 sampled a one-row ramp) and two
  more vec4 attributes per vertex. It is recorded, not chased.
- The one follow-up worth its own step: a plain piece could join the
  fill batch that precedes the open rounded batch when its device box
  meets none of that batch's instances (a bounded overlap test against
  the last batch alone, which is what Skia's op chaining does), so a
  grid of cards draws its plain and rim pieces in two batches, not two
  per card. Done the next day; see "Stage 5 follow-up" below. The `ROUNDED_SPLIT_AREA` threshold was not swept on the TV;
  16,384 is the brief's starting value and the bench's panels (57,600
  device pixels) are well above it. The tablet re-read of the rounded
  clip panes under the split did not happen: the tablet dropped off adb
  when the machine restarted mid-session. The 2b tablet read already
  held 60 fps and the split only moves a clipped card's fills to the
  fill program.

**Stage 5 is done.** Every transform and clip the contract takes draws
with no "not supported yet" warning left for them; the five items'
"Done looks like" hold (retained-mesh-buffers, rounded-clip-cost-android
and text-atlas-cap closed at 4b62a341, gradient-ramp-atlas and
rounded-rect-fill-program at this commit, each with its TV residue
recorded above); the stage 4 examples' pixels are unchanged against the
branch's output before the stage except where a draw is new (the shadow
cutouts of step 2a) or where the analytic coverage is now right (32
pixels of `layout-slide` at step 2b, six of `view-layout` at 2d).

### Stage 5 follow-up: a fill joins the batch before the open one (2026-11-20)

The one follow-up the stage left open, done as its own step. A plain or
rounded fill that can join neither the last batch nor an open solid
shape batch tries the batch before the last one (`Walked::join_before_last`):
when that batch is of its program, gradient class and stencil depth, the
last batch is a quad batch (fills, rounded fills, shapes or glyphs, never
a mesh, a clip draw or a paint draw) of at most `JOIN_SCAN_LIMIT` (1024)
instances, and the fill's device box meets none of theirs, it is drawn
before them. Painter's order between two draws whose device footprints
are disjoint changes no pixel, and no stencil write lies between two
adjacent quad batches, so the fill tests the same stencil there. The
lookback is one batch, Skia's op chaining with a chain of one. What the
implementation settled:

- The device box of an instance (`device_box`, cached per instance in
  `Walked::boxes`) is its quad's bounds under its map, cut to its device
  clip rounded outward to whole pixels. The rounding is the review's
  finding: the fragment stage tests the clip per fragment centre while a
  passing fragment writes every sample of its pixel, so a box cut to a
  fractional clip edge would read disjoint from a quad starting at that
  edge while both write the same pixel. A box behind the eye (bounds
  None) meets anything; an empty box meets nothing (every fragment
  centre fails the clip, the clip is a factor, and under the
  premultiplied over blend a zero fragment changes no pixel, which another
  blend mode would have to revisit). Boxes that only share an edge are
  disjoint: a sample on the edge falls in exactly one of the two quads,
  and a split's plain pieces share their edges with its rim pieces.
- A joined fill is not inserted into the instance stream (a memmove of
  the whole open run per join, quadratic in a grid): it waits in
  `Walked::pending`, credited to its batch, and one splice puts the
  pending fills in front of the open run when the next batch opens or
  the walk ends. `JOIN_SCAN_LIMIT` bounds the box compares only; past it
  the join stops and a grid falls back to a batch per card.
- The split's pieces outside the clip are no longer pushed: the TV's
  bottom row of panels is cut by the window, its outside pieces reached
  the stream with empty boxes, and the first build treated an empty box
  as meeting everything, so the grid drew in 14 calls, not 4. Each piece
  now goes through `placed_under` and is dropped when its bounds miss
  the clip; the pieces that stay carry the op's clip as before.
- The stencil compare in the join is defensive: a depth change always
  emits a Clip batch between two quad batches, so two adjacent quad
  batches and the fill share one depth.

The seventeen reference renders (the six core examples, eleven package
examples and probes with rounded fills, clips and shadows among them)
diff at zero pixels against the renders of 579886a9. Unit tests cover
two panels merging into two batches, the edge-sharing join of a card's
plain pieces, an overlapping fill staying in painter's order, a fill
inside a stencil clip, the scan bound at exactly 1024 and 1025 instances,
the outside pieces, and the TV grid's shape (four batches).

**TV** (the same machine, probe and method as the stage 5 tables; the
client of this commit against a client of 579886a9 built and read the
same morning, so the two rows of a pair share the TV's state; frames and
missed presents per 10 s as counter deltas). Corrected after the fact:
the samples of this table sat about 16.3 s apart, not 10 (frames plus
missed presents summed to about 815, where 10 s at 50 Hz is 500), so its
missed presents read about 1.6 times high and its thread shares about
1.2 times high. Each pair was read the same way, so the comparisons
hold; the absolute figures do not.

| client | route | panel | variant | missed / 10 s | draw calls | instances | frame GPU ms | raster thread |
|---|---|---|---|---|---|---|---|---|
| 579886a9 | static | rounded, gradient | lines=0 | 190 to 235 | 62 | 332 | 26.1 to 29.4 | 22 to 24 % |
| this commit | static | rounded, gradient | lines=0 | 184 to 213 | 4 | 307 to 312 | 25.5 to 28.2 | 18 to 20 % |
| 579886a9 | static | rounded, solid | lines=0 gradient=0 | 64 to 66 | 61 | 332 | 21.8 | 21 % |
| this commit | static | rounded, solid | lines=0 gradient=0 | 38 | 3 | 312 | 21.0 | 16 % |
| this commit | static | plain, gradient | lines=0 radius=0 | 66 to 68 | 3 | 32 | 21.8 | 17 to 18 % |
| this commit | static | rounded, gradient | | 204 | 91 | 309 | 26.3 to 26.5 | 28 to 29 % |
| this commit | live | rounded, gradient | | 121 | 91 | 311 | 20.9 to 21.0 | 80 to 81 % |

The missed presents of the gradient rows read far above yesterday's table
(115 for the rounded gradient grid at 2c-ter, 41 to 45 for the plain
one) with both clients, so the TV's state moved between the days and
only the same-day pairs compare: the rounded gradient grid drops from
62 draw calls to 4 and the raster thread from 22 to 24 percent to 18 to
20, the solid one from 61 calls to 3, its missed presents from 64 to 38
and the raster thread from 21 percent to 16, at the same GPU time, and
the solid rounded grid now draws in the plain grid's three calls. The
instance count falls from 332 to 312 because the cut bottom row's
outside pieces are no longer pushed.

With the sparklines nothing changes (91 calls on both routes, as before):
a path mesh is its own batch between one card's rims and the next
card's, and the lookback is one batch, so neither the rims nor the plain
pieces of the next card reach a batch of their class. A deeper lookback
(Skia's is ten) or a mesh-aware skip would merge those too; recorded, not
done, as the live route is bound on the UI thread's points write.

**Tablet** (Galaxy Tab A7, Adreno 610, the client of this commit;
`probes/rounded-clip-panes.tsx`, ten panes, one 2 s slide per sample,
three samples; SurfaceFlinger present timestamps of the player's BLAST
layer over the slide, GPU span frameReady minus queue time, the raster
thread's CPU from /proc over 3 s):

| panes | presents in the slide | interval p50 / p90 | GPU span p50 | raster thread | draw calls at rest |
|---|---|---|---|---|---|
| rounded, with the slice | 122 | 16.7 / 17.1 to 17.3 ms | 13.2 to 16.2 ms | 28 to 32 % | 5 |
| plain (radius 0), with the slice | 120 to 123 | 16.7 / 17.2 to 17.3 ms | 10.8 to 15.7 ms | 31 % | 2 |
| rounded, flat fill only | 121 to 122 | 16.7 / 17.1 to 17.2 ms | 12.1 to 14.0 ms | 32 to 33 % | 3 |

Every row holds 60 fps through the slide, as the 2b read did; this is
the tablet re-read under the split that stage 5 left open. The GPU
span's spread is the 3 s window mixing slide and rest frames. The ten
rounded panes with their contents draw in 5 calls at rest (the
background, the panes' rims, their plain pieces and the slices).

Still open from the stage: the `ROUNDED_SPLIT_AREA` sweep on the TV.

### Stage 6: layers, blends, blur and the backdrop (2026-11-20)

Step 1 landed as 82f8af23: the subtree `filter` prop went (the view field
and its decode, the composite and boundary paint sites, the cull's
filtered root, the tree's blur reach, five alloy test files and the 2d
damage test's blur case); `backdropFilter` keeps `FilterState` and its
machinery unchanged. Nothing in core, the components or the examples
used it.

Step 2 landed as e4883d0b. What the implementation settled beyond the
design above:

- The viewport trick holds exactly: a layer at device origin (ox, oy) of
  content size (Wl, Hl) is drawn with `glViewport(-ox, Hl + oy - H, W, H)`
  under the target's `uSize`, so its content lands in the bottom-left
  corner of its allocation and `device()` adds `uFrag = (ox, oy + Hl)`;
  the composite's texel rows flip v (GL's row 0 is the bottom) and are
  rescaled to the 64 px bucket the storage was allocated in. Nearest
  sampling is then exact at every pixel centre.
- The clips in effect at `save_layer` apply at the composite alone; the
  layer's stencil starts at zero. A stencil clip left raised inside a
  layer needs no reset: the layer's stencil is thrown away.
- The alpha fold (`FOLD_SCAN_LIMIT` 64 instances, pairwise disjoint
  device boxes, quad batches only, no rounded clip at the opening) is
  exact under premultiplied over; the review added the merge of the
  batch before a folded layer with its first inner batch, an alpha-0
  layer that culls its content without a layer, and the pool's cap as a
  retention policy (a full pool grows and trims free entries by LRU at
  the next draw) after the first build's fallback drew a layer's content
  in place without the parent's clips.
- The eight cases of a group-opacity probe (overlapping rects, one rect,
  glyphs, a nested group, a rounded clip, a repaint boundary, two
  disjoint rects, a rotated clip) match the expected arithmetic exactly
  and main's Impeller client to the pixel except on the rounded and
  rotated clip edges (anti-aliasing); the 20 reference renders diff at
  zero against the renders of 0e6ab617.

Step 3 landed as c445f5a2. The implementer found the rule that shaped
the destination copy: under GLES 3.0 a blit that reads a multisampled
framebuffer must use identical source and destination bounds, and the
rig's targets are multisampled on every path. So the executor keeps one
single-sample scratch at the target's size, `resolve_region` blits the
layer's rect into it at the parent's window coordinates, and the
composite reads the backdrop with `texelFetch` at `gl_FragCoord`, which
is that coordinate. A fully transparent op is skipped only under the
modes that keep the destination (`blend::keeps_destination`); the
analytic coverage multiplied into the source under the seven modes that
clear on a zero source differs from a coverage lerp on rim pixels, exact
for every other mode (the result is affine in the premultiplied source).
A probe of all 29 modes against main's Impeller client differs at most
one channel level, on the shader-evaluated modes' cells; the
gpu-texture-blend example (Plus) matches it exactly.

Step 4 landed as ee56040a: a second GLES rule, a blit whose draw framebuffer is
multisampled is refused, so no blit touches a layer storage: the
backdrop fill, the halving downsamples and the two gaussian passes are
all draws of one blur program (one tap under LINEAR sampling halves a
2x2 block). Both tile modes inflate the layer by the reach; a Clamp
blur's first pass clamps its reads to the content's own rect, so the
edge color fills the margin as Skia's clamp does, while a Decal blur
falls off into the transparent margin; a backdrop is never inflated.
The alpha applies after the matrix, which for every matrix the
rendertree builds equals Skia's order. Against main's
Impeller client a glass probe (frosted panes, a grayscale backdrop, a
large downsampled blur, a pane at opacity, a shadow through the layer
blur, a pane in a fading group, a rotated pane) matches the color-only
pane exactly and the blurred ones to within a few levels away from the
stripe transitions, where the two kernels differ.

Step 5 landed as 473ea417. The shadow program evaluates the gaussian of
a rounded box in the shape's local space (Wallace's method: the x
integral in erf per row, four samples over y within three sigma), with
the row's corner chosen by the arc that holds the row rather than the
row's half of the box: a radius above half a side is legal after the
CSS clamp, and the half rule errs by 0.26 there where the arc rule errs
by 0.04 (the implementer's and the reviewer's brute-force convolutions
agree: about 0.01 on rounded corners, 0.03 to 0.04 near a circle, 8
samples halving that; `SHADOW_SAMPLES` is the knob). The shadow probe
(a rounded card, a hard shadow, a large spread blur, a transparent-filled
card, an oval, a path, a card in a fading group, a rotated card) matches
main's Impeller client to the pixel away from the falloffs and within
the two blurs' difference inside them; the components' lit example is
the one reference entry that changes (its cards' shadows blur now).
`needs_own_layer`, `to_layer_paint` and `to_hard_paint` are gone.

The desktop read of the effects bench (12 cards at 60 Hz, 1280x720, a
bar sweeping under them every frame; `probes/stage6-effects-bench.tsx`
and `stage6-bench.sh`): the fade route repaints the whole window every
frame and draws 12 layers per frame (a card's background and text
overlap, so none folds) in 61 calls at 580 instances; the glass route
8.5 layers and 34 blur passes per frame (the bar damages a column of
panes at a time, each a capture copy, a halving and two gaussian passes);
the shadow route 0 layers in 62 calls with 36 stencil clip draws per
frame, the three of each card's cutout. Every route holds 60 fps with
no missed present. A false lead, recorded so nobody follows it again:
`gpuFrameExecMs` read 16 ms per frame on the shadow routes and 5.6 on
the fade route, but one fading card alone reads the same 15.4 ms, so on
the desktop's vsync-paced client that timer spans about the frame period
for a light frame and less for a heavy one; it is not a per-frame GPU
cost there (the TV's missed presents and raster thread are the measure,
as in every stage before). Step 5b, the cutout per instance, was built
on that lead and kept on its own merits: the shadow route draws in 26
calls instead of 62 with no stencil draw, and a faded card with a shadow
can fold.

**The `ROUNDED_SPLIT_AREA` sweep** (the thread stage 5 left open; the
TV, `probes/path-bench.tsx` static route, 30 rounded gradient panels in
5 columns, lines=0, clients of 33947beb built with the constant at each
value; the 16,384 row is the read of 0e6ab617 in the stage 5
follow-up). Corrected after the fact: these reads came from a script
that snapshots the threads between its stats reads, so the samples sat
about 16.3 s apart, not 10 (frames plus missed presents summed to about
815, where 10 s at 50 Hz is 500). The figures below are scaled to the
time that passed; the thread shares are divided by it.

| threshold | what splits | draw calls | instances | missed / 10 s | frame GPU ms | raster thread |
|---|---|---|---|---|---|---|
| 65,536 | nothing (a TV panel is 57,600 device px) | 3 | 31 | about 230 to 240 | 36.2 to 37.4 | about 8 % |
| 16,384 (kept) | every panel | 4 | 307 to 312 | about 113 to 131 | 25.5 to 28.2 | about 15 to 16 % |
| 4,096 | every panel | 4 | 312 | about 110 | 25.6 | about 16 % |

The split halves the missed presents and takes a third off the GPU
time for twice the raster thread's share, which is the trade the
stage 5 design made; below 16,384 nothing more splits on this grid
(the 4,096 and 16,384 rows agree), and the desktop's 14,400 px panels
would start to, for no measured reason. 16,384 stays.

**Device reads** (2026-11-20, the effects bench with 12 cards, counters
as deltas between samples, two windows each; the TV at 50 Hz through the
rig with `EXT_multisampled_render_to_texture`, clients of 33947beb; the
tablet at 60 Hz on its multisampled window, the client of 99e1f2a1 with
the flush, every route seen drawing correctly by the maintainer first).
Corrected after the fact: the bench scripts snapshot the threads between
the stats reads, so the samples sat 16 to 17 s apart where the first
summary divided by 10 s; the first version of this table read every
count about 1.6 times high (the TV's fade at "411 frames per 10 s", 41
fps, where it drew 25) and the thread shares about 1.2 times high. The
figures below are scaled to the time that passed, and the scripts now
write each sample's time beside it. The TV rows are from the client
before the flush and nobody had looked at its pictures yet; the
tablet's first rows, read on the flickering client, are dropped.

| device | route | fps | missed / 10 s | draw calls | instances | layers / frame | blur passes / frame | frame GPU ms | raster thread |
|---|---|---|---|---|---|---|---|---|---|
| TV | fade | 25 | 250 | 60 | 463 | 11.7 | 0 | 40.0 | 22 to 23 % |
| TV | glass | 2.0 to 2.8 | 460 to 490 | 63 to 83 | 329 | 8.9 to 11.7 | 44 to 58 | 138 (frames of 673 ms) | 8 to 9 % |
| TV | glass, 1 pane | 46 to 47 | 31 to 41 | 2.4 | 19 | 0.2 | 1.0 | 6.5 | 14 to 15 % |
| TV | glass, 4 panes | 19 | 300 to 310 | 18 | | 2.7 | 13 | 32 (frames of 211 ms) | 19 to 25 % |
| TV | glass, 12 panes, no blur (the matrix alone) | 10 to 13 | 380 to 390 | 22 to 26 | 73 | 3.4 to 3.9 | 3.4 to 3.9 | 53 | 12 % |
| TV | shadow | 29 to 30 | 200 to 210 | 14 to 15 | 61 | 0 | 0 | 19.6 | 10 % |
| tablet | fade | 13 | 465 to 475 | 60 to 61 | 576 to 581 | 11.8 to 11.9 | 0 | | 63 % |
| tablet | glass | 26 to 27 | 330 to 340 | 30 to 36 | 184 to 224 | 4.4 to 5.2 | 22 to 26 | | 62 to 65 % |
| tablet | shadow | 52 to 54 | 58 to 75 | 24 to 30 | 205 to 260 | 0 | 0 | | 42 % |

The maintainer then saw every route draw correctly on the TV too, on the
client of 74ca2b12 (with the flush), and the TV's three routes were read
again on it with the timed scripts: fade 23 to 25 fps at 40 to 44 ms of
GPU per frame, glass 2.1 to 3.0 fps at 139 to 191 ms, shadow 28.5 to 31
fps at 19 to 22 ms, the rows above within noise. The flush costs nothing
measurable on the Mali either. The pane-count rows stay those of
33947beb. On the TV the bench's grid (1212 px) is wider than the 960 px
window, so its fourth column is cut off; every TV read has that layout.

A check that would have caught the timing: frames plus missed presents
over a window is the refresh rate times the window (500 per 10 s at 50
Hz); the first table's TV fade row summed to 821, its one-pane glass
row read 759 frames per 10 s on a 50 Hz panel.

What the reads say, against the figures before this stage
([backdrop-filter-cost](../notes/backdrop-filter-cost.md): under Impeller
the TV held one frosted pane at 13 ms of GPU and dropped to 22 fps with
280 missed presents at four, the tablet the same at four):

- A layer is a render pass of its own, and on a tiler every pass break
  stores and reloads the parent's tiles. The fade route pays it twelve
  times per frame: 40 ms of GPU on the TV (25 fps) and, on the tablet,
  the raster thread at 63 percent (13 fps), the driver's share of the
  same breaks. The shadow route, which draws no layer since step 5b,
  holds 29 to 30 fps on the TV and 52 to 54 on the tablet on the bar's
  strip alone.
- A backdrop capture is a resolve of the whole multisampled frame: about
  15 ms of GPU each on the TV, linear in the captures (3.4 per frame at
  53 ms, one pane at 6.5), which is Impeller's price too. Twelve panes
  re-filtering every frame (the blur's reach makes every pane's region
  damaged by its neighbour's) are beyond the TV under either renderer,
  but the frames of 670 ms with 140 to 200 ms of GPU and a raster thread
  near idle looked like a wait this read did not explain (not the layer
  pool's churn: a build that never deleted storage within a draw changed
  nothing and was dropped). Explained later the same day (below, "The
  glass stall on the TV"): the TV's GPU timer reads frame pacing, not
  GPU work, and the frames are GPU-bound.
- The tablet's fade route flickered: its presented frames cycled the
  drawn frame, a black buffer and the player's start screen (a period of
  three, the window's buffer count), and a card's layer could composite
  black. Forced full renders flickered the same, so partial repaint is
  not the cause. The Adreno 610 draws straight into its multisampled
  window, and a frame that leaves the window's framebuffer for a layer
  and comes back loses its work there; a `glFlush` after each layer's
  passes stops both faults (checked by eye on the tablet; the layer pool
  as committed, its storage reused within a draw). GL does not require
  the flush: it is anvil's first driver workaround, of the kind Impeller
  absorbed for us. The tablet rows of the table above are
  the reads of the client with the flush (the flickering client's reads
  matched them within noise: the flush costs nothing measurable). The
  device frame counters count presents, not correct pictures; the
  bench reads now need a look at the device.

**Step 6b on the desktop** (2026-11-20): the schedule
(`anvil/src/renderer/schedule.rs`, pure, its order tested on walks) draws
the fade route's 12 layers ahead, `rendererLayersAhead` 12 of 12 per
frame, at 60 fps. The 20 reference renders and the fade, blend and shadow
probes are identical to the inline order. The glass probe differs on 61
pixels by one level, in its two cells where a rounded pane's backdrop
composites under a rounded stencil clip and its content then composites
as a group at 0.5. Traced: the group's image and the window before the
group's composite are byte-identical in both orders; a resolve read of
the window inserted before that composite makes the drawn-ahead order
render the inline result exactly. So the data is the same and the
desktop GPU (NVIDIA RTX 3070, NVIDIA's driver) blends the composite one
level differently on partially covered MSAA pixels after a mid-pass
resolve than in an uninterrupted pass, which GL's precision allows. Pixel
diffs across a change of pass structure on this machine carry that
noise; it is recorded in
[gpu-driver-faults](../backlog/gpu-driver-faults.md). `sol test`: the
two failures known before the stage, 1173 passed.

**Step 6b on the tablet** (client of 76b9151b): the maintainer saw the
fade, glass and shadow routes draw with no flicker, and a screen capture
of the fade probe matches the expected arithmetic at every cell checked
(the overlaps blue only at half strength, the nested group at a quarter,
the rounded group). The Adreno 610 shows none of the reordering fault
Skia records for the 620 and 640. Timed reads (frames plus missed
presents equal 60 Hz times the window):

| route | fps before (99e1f2a1) | fps | missed / 10 s | layers / frame, ahead | raster thread |
|---|---|---|---|---|---|
| fade | 13 | 50 to 58 | 21 to 104 | 11.8, 11.8 | 60 % |
| glass | 26 to 27 | 26 to 28 | 325 to 345 | 4.2 to 5.3, 0 | 63 % |
| shadow | 52 to 54 | 53 to 54 | 58 to 72 | 0 | 43 % |

The fade route went from 13 to 50 to 58 fps; the raster thread's share
stayed, at four times the frames. Glass and shadow draw nothing ahead
and read as before.

**Step 6b on the TV** (client of 76b9151b): the fade probe's screen
capture matches the arithmetic at every cell checked, and the
maintainer saw the three routes draw with no flicker. The timed reads
match the inline ones: fade 25.0 fps (11.7 layers per frame, all drawn
ahead), glass 2.1 to 2.2, shadow 29.5 to 29.9. A client with every layer
single-sample read the fade route the same (23 to 25 fps). So on the
Mali-T860 neither the window's pass breaks nor the layers' MSAA is the
fade route's cost. The TV's `gpuFrameExecMs` reads whole vsync periods
here (20.0, 40.0), frame pacing rather than GPU work, as the desktop's
did.

The bench cut down on the TV (switches stripes=0, cards=0, text=0,
bar=0, shadow=0, chip=0 in `probes/stage6-effects-bench.tsx`; frames per
second over a timed 10 s, the frames-plus-missed check passing) shows
two separate costs, not one ceiling:

| variant | fps |
|---|---|
| stripes and bar, no cards | 50 |
| cards without shadow (background, text, chip) | 50 |
| card backgrounds only | 50 |
| no stripes, cards without shadow | 50 |
| fade route: the same cards, each in an opacity layer | 25 |
| shadow route, blur 0 / 4 / 16 / 32 | 34 / 33 / 28 to 30 / 25 |
| shadow route, no stripes | 12 |

The twelve layers cost the fade route 50 to 25 fps: with the pass
breaks and MSAA ruled out, most likely the fixed cost of twelve small
render passes on this Mali, for which packing the layers into one
storage drawn in one pass is the usual answer. The analytic shadow
program costs the shadow route 50 to about 30 even unblurred, and
forcing every frame to redraw whole changed it little (30 to 28), which
points at a fixed cost per shadow draw rather than per pixel; not yet
explained, nor is the drop to 12 without the stripes. SurfaceFlinger
sends the window straight to the hardware composer in every variant.

The shadow program's cost, cut further on the TV: a client whose shadow
fragment skips the mask (a flat 0.5) reads the shadow route at 42 fps
(no stripes: 34), so the y integral is most of the cost and filling and
blending the inflated quads the rest. Most of a card's shadow quad lies
under the card, where the cutout zeroes the mask after the integral is
computed; the shader now takes the cutout first and skips the integral
where it covers the fragment whole, pixel-identical on the desktop (the
shadow, glass and shadow-cutout probes, lit, theme-toggle) and seen
correct on the TV by the maintainer. The shadow route at blur 16 goes
from 28 to 30 fps to 34.5, at blur 0 from 34 to 41, without the stripes
from 12 to 19.

The layers' cost on the TV, by count (the fade route, the whole window
redrawn every frame in each run): one card 50 fps, three 50, six 39.5,
twelve 25, so about 2.5 ms per layer from six to twelve. A layer here is
about 576 by 320 device pixels with a handful of draws, a fraction of a
millisecond of fill on this GPU: the rest is the fixed cost of a render
pass. Packing the layers drawn ahead into one atlas pass is recorded in
stage 7, as is drawing a card's shadow as a ring.

**The glass stall on the TV.** The glass route by pane count (blur 16):

| panes | fps | layers / frame | blur passes / frame | partial presents / frame |
|---|---|---|---|---|
| 1 | 45.5 | 0.2 | 1.2 | 0.75 |
| 2 | 38 | 0.3 | 1.7 | 0.83 |
| 4 | 20.5 | 2.6 | 13 | 0.69 |
| 6 | 16 | 3.0 | 15 | 0.75 |
| 8 | 9.7 | 3.9 | 19.6 | 0.68 |
| 12 | 2.2 | 11.1 | 55.5 | 0.09 |

Up to eight panes a frame redraws the panes the bar's damage reaches;
at twelve almost every frame re-filters all of them: eleven layers, 55
blur passes and twelve captures, each capture a store and reload of the
1080p window, at about 2.5 ms of fixed cost per pass on this Mali. The
client's slow-frame log reads "paint 383.7 ms" with the UI thread near
idle and `rasterQueue` 1: paint waits on the raster thread, which waits
on the GPU. So the stall is GPU work, not a wait; the first table's
"140 to 200 ms of GPU" was the TV's timer reading pacing. All twelve
re-filter because the panes are coupled: a pane drawn later reads the
one before it within the blur's reach, so `expand_damage_for_backdrops`
(alloy/src/rendertree/damage.rs) grows the damage pane by pane, and on
the TV's 960 by 540 window the twelve panes cover about 90 percent of
it, so the grown damage passes the half-window full-frame threshold on
most frames; the desktop's 1280 by 720 window redraws 5 to 9 of twelve
panes a frame, and a column straddling its edge (five columns) does not
change that. Not explained: on the TV blur 8 stays mostly partial (12.3
fps, 4.1 layers a frame) where blur 4 and 16 go full (1.5 and 2.2 fps).
The remedy is the stage 7 atlas's: fewer passes (the panes' blur passes
sharing atlas passes, the captures grouped). With this, stage 6 has no
open item but its close.

### What stage 6 taught

- On a tiler the unit of cost is the render pass, not the pixel. Twelve
  card-sized layers cost the TV 40 ms of GPU and the tablet 63 percent
  of its raster thread, where the same cards drawn flat cost nothing
  measurable. Drawing the layers ahead of the frame removed the parent's
  store and reload per layer (the tablet's fade route from 13 to 50 to 58
  fps) and left the Mali's fixed cost per pass, about 2.5 ms; packing the
  layers into one pass is the move left, and it is stage 7's.
- Which pass a draw lands in is the executor's decision, not the walk's.
  The viewport shift with `uFrag` kept every instance, mesh map and clip
  as recorded, and the schedule reorders passes without touching the
  batch sequence; the walk (what to draw) and `schedule.rs` (in which
  pass) are both pure and tested apart, which is why step 6b was a
  one-day change verified at zero diffs.
- Read GLES 3.0's restrictions before designing around a copy. A blit
  that reads a multisampled framebuffer needs identical bounds (so the
  destination copy is one single-sample scratch at the target's size, read
  by `texelFetch` at the fragment's own coordinate), and a blit into a
  multisampled framebuffer is refused (so the backdrop fill, the
  downsamples and the gaussian passes are all draws of one program).
- The GPU timer lied on two of the three devices: on the desktop's
  vsync-paced client `gpuFrameExecMs` spans the frame period, on the
  Mali-T860 it reads whole vsync periods. Step 5b was built on that lead
  and survives on its own merits. The measures that held are missed
  presents, draw calls, layers and passes per frame, and the raster
  thread's share; and frames plus missed presents over a window must sum
  to the refresh rate times the window, the check that caught the reads
  scaled 1.6 times high.
- Counters count presents, not pictures. The tablet's first reads came
  from a client that presented the drawn frame once in three; a device
  read counts only after the maintainer's look at the device, and the
  workaround (a `glFlush` after each layer's passes on the Adreno 610) is
  a named entry of the driver faults register, anvil's first.
- A peephole done once, in one place, replaces workarounds spread over
  the tree: the alpha fold in the walk stands in for Impeller's opacity
  peephole, and the cutout as a field of the shadow program replaced
  three stencil draws per card and the three `kinds/shadow.rs` workarounds
  with them. The pure walk can afford peepholes the retained-state
  renderer could not.
- Explain a stall from the thread that waits, not from a timer: the glass
  route's 700 ms frames read as a wait until the slow-frame log showed
  paint waiting on raster and raster on the GPU, with twelve coupled
  backdrop panes re-filtering as one because each lies within the next
  one's blur reach. The damage of a coupled effect grows across the
  coupling, and that is a property of the scene the renderer cannot
  undo; fewer passes per pane is what it can do.

**Stage 6 is done** (2026-11-20, closed 2026-11-26). Its Done criteria
hold: `save_layer`, `save_backdrop_layer`, `draw_display_list` below
opacity 1, the 29 blend modes and the three paint filters draw with no
"not supported yet" warning left; the reference renders diff at zero
against the renders of 0e6ab617 except the lit example, whose shadows
blur now; the TV and tablet reads are above; the maintainer has seen the
fade, glass and shadow routes draw correctly on both devices on the
client of 76b9151b and the TV on e9cff7cf. What the reads opened, the
layer atlas and the shadow ring, is written into stage 7.

### Stage 7: the layer atlas (2026-11-26)

The schedule (`anvil/src/renderer/schedule.rs`, pure) now groups the
layers drawn ahead by nesting level and packs the plain ones of each
level into atlases: shelf packing in the layers' close order into a
storage the target's bucket in size (`pack`), another atlas when a row
does not fit, the deepest level first, so a layer samples the atlas its
inner layers drew into and nothing samples the atlas it draws into. A
blurred layer keeps storage of its own (its blur passes read the storage
whole), a backdrop stays inline, and both still take a pass each. A
region draws under the viewport moved by its offset (`Frame::offset`:
`uFrag` moves with it, so no instance changes), scissored to its own
rectangle, its color, depth and stencil cleared through that scissor; its
composite's texel rows are placed in the atlas before the upload
(`rescale_composite` with an offset), and `blit_rect` adds the offset for
a backdrop or a destination copy inside a region. The atlas is finished
(resolved where MSAA is explicit, its depth-stencil invalidated) once at
its end and released when the draw ends. `DrawReport::layer_passes`
counts the passes the layers took, through `rendererLayerPasses` and
`window.rendererLayerPassesPerFrame` in the stats, so the TV read has a
number to read the layers' cost by. `ATLAS` in exec.rs is the switch,
beside `DRAW_AHEAD`, for a driver that misdraws the scissored regions.

Register entries named for this step (okf/notes/gpu-driver-faults.md):
scissored clears (fbo, Skia's color clears as draws on ANGLE D3D11, where
partial clears "clear too much"; the device check is the fade probe's
cell arithmetic on Windows), the clear dedup across an invalidate on Mali
and Adreno 6xx (fbo, one invalidate per atlas now where there was one
per layer), the 4k render-target preference on Mali-G71 (the atlas is
the target's bucket, never larger), and the open check on work reordered
across targets on Adreno 620 and 640 (fewer targets now).

Desktop reads (NVIDIA RTX 3070, 1280x720 at 60 Hz, the effects bench
with 12 cards, 120-frame windows):

| route | layers / frame | ahead | passes / frame | blur passes | draw calls | missed |
|---|---|---|---|---|---|---|
| fade | 12 | 12 | 1 | 0 | 61 | 0 |
| glass | 10.7 | 0 | 10.7 | 42.8 | 75.8 | 0 |
| shadow | 0 | 0 | 0 | 0 | 14.6 | 0 |

The fade route's twelve layers take one pass where they took twelve;
glass and shadow are unchanged (a backdrop is inline, a pass of its own,
by design). The reference set (hello-world, 31 core and components
examples that settle, the fade, blend, glass and shadow probes and the
shadow-cutout probe, 61 frames each) renders identical to the client
before the atlas, after two renders of the same client showed the set
deterministic to the pixel; the examples that never settle (the GPU
API's, the shaders, the frame animation) are outside the set. `sol
test` passes whole.

**The atlas on the TV** (client b7957e96, armeabi-v7a, read by an agent
the same day; the pictures checked by screen capture against the probes'
arithmetic, not by eye: every cell of the fade probe within two levels of
its expected value, A to G, the nested group at a quarter, the rounded
clip's corner the background, and the bench's twelve cards each white at
one alpha over the stripe beneath, the alphas symmetric around 0.5 for
cards half a period apart; no `[anvil]` or `[alloy]` line in any log).
Timed reads, 12 cards, frames plus missed presents 500 per 10 s:

| route | fps | before | missed / 10 s | draw calls | layers | ahead | passes | blur passes | raster thread |
|---|---|---|---|---|---|---|---|---|---|
| fade | 23.3 | 25 | 267 | 60.2 | 11.7 | 11.7 | 1.0 | 0 | 13 % |
| glass | about 2.0 | 2.1 to 2.2 | 445 to 491 | about 80 | 11.4 | 0 | 11.4 | about 57 | 8 to 9 % |
| shadow | 43 to 45 | 34.5 | 48 to 71 | 9 to 11 | 0 | 0 | 0 | 0 | 11 % |

The fade ladder by card count, against stage 6 (passes per frame 1.0 at
every count now):

| cards | fps before | fps | missed / 10 s | draw calls | layers |
|---|---|---|---|---|---|
| 1 | 50 | 50 | 0 | 6.0 | 1.0 |
| 3 | 50 | 45.2 | 48 | 15.9 | 2.9 |
| 6 | 39.5 | 34.4 | 156 | 30.6 | 5.9 |
| 12 | 25 | 23.3 | 267 | 60.2 | 11.7 |

So the atlas does what it was built to do, twelve passes to one, and the
TV's fade route is no faster: the fixed cost per pass was not this GPU's
cost. What the ladder tracks is the draw calls, about five per card (its
background, its text, its chip, each a batch of its own inside its layer,
and the layer's composite), from 6 at one card to 60 at twelve; the stage 5
follow-up saw the same lever on this GPU (its grid from 62 calls to 4
took the missed presents from 64 to 38 per 10 s and the raster thread
from 22 to 18 percent). Whether the calls or the layers' fill is the
cost is the next read's question. The shadow route's gain is not the atlas's either (it draws no
layer): it is the repaint patch, which the dev badge overlay no longer
widens to the window's right edge ([repaint-patch-union](../done/repaint-patch-union.md)),
so the route repaints the bar's strip alone. The glass route is unchanged,
by design (a backdrop is inline, a pass each). Odd, recorded: the glass
route's frame counter (63 then 35 per window) does not match its render
rate (the layers and blur passes per window are steady, frameMs 492), and
`cadenceHold` reads 1 under `SOLIDRT_CADENCE_HOLD=off`.

**The atlas on the tablet** (client b7957e96, arm64-v8a, adb over wifi, the
same day, battery at 28 percent and charging, no thermal throttling
reported; the pictures by capture: all thirty points of the fade probe
exact, H's rotated clip among them, the bench's cards each white at their
own alpha, no `[anvil]` line). Frames plus missed presents 600 per 10 s:

| route | fps | stage 6 | missed / 10 s | draw calls | layers | ahead | passes | blur passes | raster thread |
|---|---|---|---|---|---|---|---|---|---|
| fade | 38 to 39 | 50 to 58 | 212 to 223 | 60.6 | 11.8 | 11.8 | 1.0 | 0 | 55 to 57 % |
| glass | 25 to 28 | 26 to 28 | 324 to 349 | 24 to 35 | 3.4 to 5.0 | 0 | 3.4 to 5.0 | 17 to 25 | 53 to 55 % |
| shadow | 57 | 53 to 54 | 32 to 34 | 11 to 13 | 0 | 0 | 0 | 0 | 34 to 37 % |

The fade ladder: 1 card 58 to 59 fps, 3 cards 60, 6 cards 60, 12 cards 38
to 39 (stage 6b: 50 to 58 at twelve), one pass at every count. So the
tablet reads the fade route slower than stage 6b did, on a device in a
different state (low battery, days later) and a client with the overlay
change too. Rather than compare across days, the atlas is read A/B on
each device, the same commit with `ATLAS` on and off alternated within
one session; below.

**The TV's fade route cut down** (the atlased client, 12 cards, agent
runs the same afternoon; frames plus missed 500 per 10 s in each):

| variant | fps | missed / 10 s | draw calls | layers | passes | instances |
|---|---|---|---|---|---|---|
| text=0 chip=0 (a card is its background alone: the alpha folds, no layer) | 50.0 | 0 | 24.5 | 0 | 0 | 149 |
| text=0 (a layer per card, few draws inside) | 23.3 | 268 | 48.4 | 11.7 | 1.0 | 161 |
| bar=0 stripes=0 (no moving background) | 27.4 | 225 | 59.5 | 11.8 | 1.0 | 436 |
| columns=3 (every card inside the 960 px window) | 22.7 | 274 | 57.2 | 11.7 | 1.0 | 466 |

The first row folds and draws no layer: 50 fps. The second keeps a layer
per card with half the draw calls and a third of the instances of the
full route: 23 fps, the full route's. So neither the draw calls nor the
instances nor the pass count is this GPU's cost; a layer costs about 2
ms whatever it holds and however it is passed. What part of a layer
(its region's clear, the content drawn into the atlas, the composite
that samples it) is read next with a diagnostic build that switches each
part off, and the atlas-off A/B; below.

**The atlas A/B on the tablet** (the same commit, `ATLAS` off and on,
alternated within fourteen minutes, the fade route at 12 cards, battery
29 to 33 percent on AC; the Adreno 610's GPU timer is real):

| run | build | fps | missed / 10 s | draw calls | layers | passes | GPU ms / frame | raster thread |
|---|---|---|---|---|---|---|---|---|
| 1 | atlas off | 56 to 58 | 19 to 37 | 60.5 | 11.8 | 11.8 | 14.0 to 14.6 | 57 to 58 % |
| 2 | atlas | 37 to 38 | 219 to 225 | 60.5 | 11.8 | 1.0 | 18.6 to 18.8 | 50 to 56 % |
| 3 | atlas off | 50 to 56 | 42 to 102 | 60.5 | 11.8 | 11.8 | 13.2 to 13.4 | 56 to 58 % |
| 4 | atlas | 37 to 38 | 215 to 227 | 60.5 | 11.8 | 1.0 | 18.2 to 18.3 | 57 to 58 % |

Each build repeats its own numbers, so the gap is the atlas's, not the
device's: on the Adreno 610 the atlas costs about 4.5 ms of GPU per frame
for the same draws, instances and layers, and takes the route from 56 to
38 fps. The first suspect is the clear: the first build cleared each
region's color, depth and stencil through its scissor, twelve scissored
clears inside one pass, where the regions never overlap and one clear of
the whole atlas at the pass's start gives every region a transparent
start and a zero stencil (the clear a tiler does for free at a pass's
start, where a scissored clear mid-pass is a draw, or a pass break). The
atlas now clears once at its begin and no region clears; the probes
render identical on the desktop. Its A/B on the tablet, the same
afternoon (battery 35 to 38 percent on AC):

| run | build | fps | missed / 10 s | passes | GPU ms / frame | raster thread |
|---|---|---|---|---|---|---|
| 1 | atlas off | 50 to 57 | 33 to 101 | 11.8 | 13.4 to 14.1 | 58 % |
| 2 | atlas, one clear | 59 to 60 | 5 to 10 | 1.0 | 14.5 to 15.2 | 56 to 58 % |
| 3 | atlas off | 46 to 58 | 21 to 144 | 11.8 | 14.5 | 57 to 58 % |
| 4 | atlas, one clear | 59 to 60 | 1 to 8 | 1.0 | 15.6 to 15.8 | 55 to 56 % |

The scissored clears were the Adreno's cost: with one clear per atlas the
atlas build holds 60 fps where the atlas-off build drops to 46 to 50 in
its second windows (its GPU time per frame does not move when it drops,
so those drops are pacing, twelve pass boundaries a frame), at about 1 ms
more GPU per frame than twelve small storages (the whole atlas is written
back where twelve card-sized storages were). Kept. The entry for the
register: a scissored clear inside a pass on the Adreno 610 costs about
0.4 ms each (4.5 ms for twelve), on the Mali-T860 nothing measurable.

**What a layer costs the TV** (a diagnostic build of the per-region-clear
atlas with an environment switch that leaves one part of the layer work
out; the fade route at 12 cards, seven runs in a row, frames plus missed
500 per 10 s, the baseline repeated at the end with no drift):

| run | build, switch | fps | missed / 10 s | passes | raster thread |
|---|---|---|---|---|---|
| 1 | atlas off | 23 to 25 | 251 to 269 | 11.7 | 21 % |
| 2 | atlas | 23.3 | 266 | 1.0 | 14 % |
| 3 | atlas, no depth-stencil clear per region | 24.4 | 256 | 1.0 | 14 % |
| 4 | atlas, no clear per region at all | 24.0 | 260 | 1.0 | 13 % |
| 5 | atlas, layers drawn but never composited | 50 | 2 to 3 | 1.0 | 25 % |
| 6 | atlas, regions left empty, composites drawn | 28.6 | 215 | 1.0 | 12 % |
| 7 | atlas (the baseline again) | 23.3 | 266 | 1.0 | 13 % |

The composites are the Mali's cost: twelve card-sized textured quads,
about one window of fill, take the route from 50 to 23 fps, where
drawing the layers' content costs 6 fps and the clears nothing. A plain
composite drew through the shape program, the uber-program with the kind
branches, the oval and line arms, the discard and thirteen varyings,
whose per-fragment price on this GPU stage 2 and stage 5 already paid for
twice (the fill program, the rounded program). The plain composite now
has a lean program of its own (`LAYER_FRAGMENT`: the texel times the
alpha under the clip box and the rounded clip, no branch, no discard, a
derivative only under a rounded clip), pixel-identical on the desktop
(the five probes, the lit and theme-toggle examples, hello-world). Its
A/B on both devices, the same afternoon, the control the one-clear atlas
with the shape-program composites, alternated twice (frames plus missed
500 and 600 per 10 s throughout):

| device | build | fps | missed / 10 s | passes | GPU ms / frame | raster thread |
|---|---|---|---|---|---|---|
| TV | shape-program composites | 23.3, 23.3 | 267, 266 | 1.0 | (timer not real) | 13 to 14 % |
| TV | layer program | 38.4, 38.4 | 116, 116 | 1.0 | | 21 % |
| tablet | shape-program composites | 59.6 to 59.9, 58.5 to 59.9 | 0 to 15 | 1.0 | 12.1 to 16.1 | 55 to 59 % |
| tablet | layer program | 56.3 to 59.2, 58.8 to 59.0 | 8 to 37 | 1.0 | 14.7 to 15.1 | 55 to 56 % |

On the Mali the lean composite takes the fade route from 23 to 38 fps,
repeatable to the frame; on the Adreno both builds hold 60 fps and the
difference is inside the drift between two runs of one build. Kept. The
fade probe's capture on the TV with this build is exact in every cell.
What remains of the TV's 50 is still the composites' fill (twelve
card-sized quads, about a window of textured blended fill, 12 ms at this
GPU's rate); the fade route is now bound by that, and by nothing in the
layer machinery.

### Stage 7: the shadow ring (2026-12-01)

A shadow with a cutout (a card's box shadow, the components' cards) drew
as one quad three sigmas past the card, and under the card the fragment
wrote `vColor * 0`: the cutout's integral skip (e9cff7cf) saved the
arithmetic, not the fill. The walk (`push_shadow`, walk.rs) now emits the
quad as up to four strips (top and bottom the quad's width, left and
right between them) around a hole, through `shadow_hole` and
`shadow_ring`, pure and tested without GL in `tests/ring.rs`. The hole
is the cutout inset per side by the larger of that side's two radii
plus the coverage ramp's width (`ROUNDED_SPLIT_MARGIN` over the map's
smaller axis scale, so the inset is at least one device pixel on either
axis), then cut to the quad: a hard offset shadow whose card lies mostly
outside its quad rings only where the hole meets the quad. Inside the
hole the fragment's `outside` was exactly 0, so the mask was 0 and
source-over of a zero source left the destination as it was; a strip's
edge fragment under MSAA evaluates `vLocal` at the pixel centre, at most
half a pixel into the hole, still at least half a pixel inside the
cutout's edge where coverage is exactly 1. The strips are built from the
same edge values, so a sample falls in exactly one of them (the rule
`split_rounded` relies on), and they join the same shadow batch: draw
calls are unchanged, `rendererInstances` rises by three per ringed
shadow. The ring applies under an axis-aligned map when the hole's
device area reaches `SHADOW_RING_AREA` (64 by 64 device pixels, a
tuning value the TV read sets); a rotated shadow, a pill (no hole) or a
small card stays one quad. Ovals and paths blur through a layer and are
not touched. A side effect, pixel-exact: an instance lying wholly inside
the hole no longer meets the shadow, so a faded group with a glyph
centred on its card folds where it opened a layer before.

Desktop (NVIDIA RTX 3070): the reference set (hello-world, the 29
settling core and components examples, the fade, blend, glass, shadow
and shadow-cutout probes, 60 frames each; two renders of the client
before the change diff at zero on every entry, so the set is
deterministic) renders identical to the client before the change but
for one pixel per frame of the shadow probe, one channel level, at one
spot inside case C's shadow (blur 40, spread 8) seven pixels right of
the card and away from any strip edge: `vLocal` interpolated from a
different quad's vertices lands on the other side of a rounding step.
Not a hole error, not the register's MSAA edge noise; accepted at one
level like the texture_paint example's tie. `cargo test -p anvil` 236
passed (9 new), `sol test` 1175 passed. The shadow route at 12 cards
reads 10.8 draw calls and 49 instances a frame at 60 fps with no missed
present (the patch repaints the bar's strip, so a frame redraws the
cards the strip reaches, not all twelve).

Register entries named for this step (okf/notes/gpu-driver-faults.md):
the instanced draw cap (Adreno 3xx, PowerVR Rogue; shadow instance
counts quadruple and stay far below it), gl_VertexID reflection on the
Adreno 610 (no shader change), the one-level MSAA edge difference (the
explanation to reach for if a device diff shows a level at a strip's
edge), and the open check on a draw from a nonzero first vertex (anvil
draws from 0). The TV read waits for the device and the maintainer's
look: the shadow probe and the shadow-cutout probe for a seam or a
missing strip at a card's side, then `probes/stage6-bench-tv.sh shadow`
at 12 cards against the b7957e96 row (43 to 45 fps).

### Stage 7: the grouped backdrops (2026-12-01)

Two commits. 614e0998: a frosted pane's layer has no content (the
components emit the backdrop and restore at once; the pane's children
draw after its composite), so the pane no longer takes a layer pass to
copy its capture into a storage. The schedule emits a Capture step (the
resolve of the pane's rect into the scratch) and a Blur step, whose
ladder's first stage reads the scratch at the pane's rect with its taps
clamped there. A backdrop reads exactly its device rect: no pixel
outside it enters the result, so the blur's reach couples panes only in
alloy's damage, not in the schedule. Blur passes are now counted by the
executor as render passes, and `rendererCaptures` counts the resolves.

c1edceeb: walking one pass, a group opens at its first pane, its block
anchored just before that pane's composite. A later pane joins when
nothing the pass wrote since the anchor (a batch's device box, a
composite's rect) meets the pane's rect and its blur has the group's
ladder shape. Each stage packs the group's panes into one storage. A
pane whose content uses the resolve scratch closes its group. Known
limits: overlapping panes and mixed blur shapes split the group.
`GROUP_BACKDROPS` (exec.rs) is the switch for a driver that misorders
work across the stage storages (register, Open checks: work reordered
across targets).

Desktop (NVIDIA RTX 3070), glass route at 12 cards, per frame:

| build | layers | layer passes | blur passes | captures |
| --- | --- | --- | --- | --- |
| 614e0998 | 8.1 | 0 | 24.4 | 8.1 |
| c1edceeb | 8.1 | 0 | 2.0 | 0.7 |

All at 60 fps with no missed present. The last row is three blur passes
and one capture on a frame that redraws panes; the partial repaint
leaves about a third of the frames with no pane. The fade route is
unchanged (12 layers, 1 layer pass). The reference set renders identical
after each commit (zero differing pixels). `cargo test -p anvil` 245,
alloy lib 1121, `sol test` 1175 passed.

The TV read waits for the device and the maintainer's look: the glass
probe for a pane that shows a neighbour's pixels or a black composite
(register: the Adreno 610 stale buffer, covered by a flush after the
ladder), then `probes/stage6-bench-tv.sh glass` at 12 cards against
2 fps. Read 2026-12-01, below.

### Stage 7: the device reads after the grouping (2026-12-01)

Clients built from e8c608b9 (release): the TV (Mali-T860) took the
armeabi-v7a APK and the Pixel 7 (Mali-G710, 90 Hz) the arm64 one. The
stage 6 bench routes at 12 cards, three windows of 10 s after the
settle; the figures are frames per 10 s from `stage6-sum.py`.

| route | TV before | TV now | Pixel 7 now |
| --- | --- | --- | --- |
| fade | 384 (fa4b3d48) | 379 to 383 | 900, 1 missed |
| glass | 20 to 30 (stage 6) | 182 to 190 | 876 to 888, 13 to 23 missed |
| shadow | 430 to 450 (b7957e96) | 449 to 459 | 898, 2 to 3 missed |

On the TV the glass route draws 4.2 layers, 1.6 blur passes and 0.4
captures a frame and still misses about 310 presents per 10 s: the
grouping is worth four times the frames, and the route is still GPU
bound. The badge and the stats' `fps` field read 8 to 9 where the frame
count gives 18 to 19 a second; the two measures disagree here and the
cause is not looked at. An A/B client with `GROUP_BACKDROPS` off read 2
on the badge on the same screen, so the gain is the grouping's. The shadow ring moved the TV
from 43 to 45 fps to 45 to 46: the ring's saved fill is small next to
the rest of the frame. The fade route is the control and did not move.

The end state's mover read: `probes/damage-probe.tsx` on the TV, cadence
hold off, clock x5, 100 s idle: 499 and 500 frames per 10 s, 0 missed
presents, 1.0 draw call and 16 to 24 instances a frame (the stage 2 read
drew 665 instances a frame in the window-wide patch). Locked at 50 fps.

The arm64 APK is 63.7 MB and packs `libmain.so`, `libSDL3.so` and
`libc++_shared.so` only: no `libimpeller.so` (the stage dir is cleared
before staging since 30b44259).

The maintainer looked at the TV and the Pixel the same day and saw
nothing odd; the Pixel ran in portrait, so the bench showed about two of
its four columns there. A second look on clients of 1f235e0c, with the
dev badge off (`POST /stats?badge=false`) and the Pixel turned to
landscape (three columns): the glass route right on both, the Pixel at
its full frame rate, the TV slower; the shadow route right on the TV, no
seam or missing strip seen. The bar crossing a shadow was checked in
still frames instead (the TV's clock frozen with `/clock?scale=0`, the
bar stepped across card 1's right edge and the gap below it): over the
bar, the stripes and the corner where two strips meet, neighbouring
pixels differ by at most three levels, the shadow's own falloff, with no
step at a strip's edge. Screen captures (`adb exec-out screencap`),
checked by Claude: the panes on both devices blur the stripes and the
bench's dark sweeping bar under them, with no black composite and no
neighbour's pixels. One defect, in dev sessions only, and older than the
grouping (the A/B client shows it too): when the dev badge changes width,
`set_overlay` (alloy raster compose.rs) folds the badge's rectangle into
the raster's damage, and that fold never passes through
`expand_damage_for_backdrops` (rendertree damage.rs), which grows the
UI's damage to every pane it touches. A pane under the badge's old
rectangle is then redrawn inside that small patch from a capture cut to
it: a hard-edged, unblurred patch of the stripe (seen as 48 by 88 px
left of the badge on the TV). Fixed on 2026-12-03 (next section).

### Stage 7: the patch widened on the raster side, and a quiet badge (2026-12-03)

The badge's fold was one case of a wider gap. The raster merges damage
as bounding boxes after the UI has widened it by the panes: the folds of
load-shed frames, of frames refused while awaiting a context resync, and
the buffer-age ring's union of the frames an aged buffer missed. The box
around two widened rectangles can cut a pane neither touched, on any
device with buffer age, in any app with a backdrop pane. A Fable review
of the first plan (fold the badge's repair on the UI side) found this.

74c08e67: `RasterCmd::Frame` carries the frame's backdrop read
rectangles in physical pixels (`DamageRect::backdrop_reads`: a region
grown by its reach, through the same scale, rounding and pad as
`PresentDamage::from_frame`; `None` for an unmappable pane, which makes
any patch whole). `DamageTracker::route` widens the final union (the
frame's own damage, the overlay and shed folds, the aged ring entries)
by them with `expand_for_backdrops`, the twin of the UI's
`expand_damage_for_backdrops`. The ring still records unwidened damage:
the route widens by the panes of the frame it draws. bdabd27c: on the
multisampled window and the headless patch layer, the patch grows to
whole 64 px steps after the widening, and that growth could reach a pane
again; stepping and widening now repeat until neither grows the patch,
at most once per pane plus one, else the frame draws whole. Route tests
cover a badge repair beside a pane, a ring union at age 3 that cuts a
pane no frame touched, and a step that reaches a pane; each fails
without its fix. Desktop check: the glass probe with the stats HUD on
(the overlay changes size), screen captures of the top right against a
fresh paint differ only inside the overlay's own box.

61cb6098: the dev badge shows only `MUTED` and `INSTALLING`, the states
that explain an app that ignores input or seems to hang; no `CONN`, and
the fps figure only with the stats HUD on. A connected idle app no
longer draws a frame each second for the badge. `POST /stats?badge=false`
still hides the badge.

Known and left: a rootless tree returns from `paint_phase` early
(rendertree composite.rs) and the frame still submits the last resolved
damage, so an overlay change on such a frame repairs one frame late.
Harmless: a rootless tree draws nothing a pane could blur.

`sol test` 1175 passed, alloy lib 1126, lattice lib 60. The reference
set (30 renders) is pixel-identical between c1edceeb and d3826cef, the
head before these commits.

### Stage 7: the Windows read, headless (2026-12-03)

The machine: Windows 11 Home, AMD Ryzen 5 3600, GeForce GTX 1650 (driver
30.0.15.1252), reached by ssh into a WSL session. The client builds
natively there (MSVC 14.44 Build Tools, MSYS2, rustup, bun; the checkout
and toolchains on D:, `D:\dev\env.sh` sets the MSYS2 shell up) in 11
minutes from cold, and draws through ANGLE 2.1.28027 (Electron v43.8.0)
over Direct3D 11, GLES 3.0. ANGLE lists no
`EXT_multisampled_render_to_texture` there, so anvil's layers resolve
explicitly, a path no device read had taken.

The reference set (`sol render --settle`, 30 entries) rendered on the PC
against Linux: 27 within GPU rounding, three wrong. The fade probe lost
the five cells drawn through opacity layers, the blend probe the source
of every non-separable mode but the last, the glass probe the faded
pane's frost, corners and label. A/B clients on the device: `ATLAS` or
`DRAW_AHEAD` off cleared all three, `GROUP_BACKDROPS` off changed
nothing, a flush at each region's close changed nothing, and the region
scissor off cleared all three. A Fable read of the code and ANGLE's D3D11
source found that only the last region of each atlas survived. The
cause is ours: `glBlitFramebuffer` honours the scissor test, the explicit
resolve in `LayerPool::finish` assumed the scissor off inside a layer,
and an atlas ends with its last region's scissor on, so the resolve kept
that region alone. Fixed by turning the scissor test off before the
resolve; `alloy/src/tests/layer_resolve.rs` reproduces it on Linux by
hiding the extension's entry points (two faded groups in one atlas; the
first read red 0 before the fix). The register has the entry under
"Our finds" and the in-tile open check its Windows answer.

After the fix the three probes match Linux within 2 levels. The largest
remaining differences are thin anti-aliased strokes (the text-flow
circle's 1 px outline, 850 pixels above 3 levels; the lit example's 1 px
input borders at their corners, 95; a 100 by 30 strip in gestures, 44):
the two GPUs' MSAA sample positions, not the renderer. Linux after the
fix: the 30 renders identical, `sol test` 1175, alloy lib 1127, anvil 245.

The windowed read the same evening: the client on the PC's desktop
connected over the LAN to a server-only dev server here, the stage 6 bench
at 12 cards, windows of 10 s (`stage6-sum.py`):

| route | frames / 10 s | missed | per frame |
| --- | --- | --- | --- |
| fade | 600 to 601 | 0 | 12 layers ahead, 1 layer pass |
| glass | 600 to 601 | 0 | 3 blur passes, 1 capture |
| shadow | 600 | 0 | 61 draw calls, frame work 2 ms |
| mover (`damage-probe.tsx`, clock x5) | 561 to 562 | 0 | 1 draw call, 801 instances |

Locked at the 60 Hz display on every route. ANGLE offers neither
`EGL_EXT_buffer_age` nor `EGL_KHR_partial_update` on this PC, so every
frame draws whole (`partialPresents` 0, logged once at startup): correct,
without the partial-repaint saving. The maintainer looked at the glass and
fade routes on the PC's screen: right on both. The shadow route was read
by its numbers only.
From the review of the fix: alloy's readback and tap blits
(`alloy/src/gl/readback.rs`, `alloy/src/gl/tap.rs`) leave the scissor as
they find it, so they were checked for the same class of fault. None: no
path leaves the scissor test on for them. anvil's draw turns it off at its
end (exec.rs, after the steps) and its one early return comes before any
scissor; the GPU pass turns its group scissor off on exit and re-enables
the test only where it found it on (`alloy/src/gl/pass.rs`); the storage
and target copies save and restore it; `gl/draw.rs` and the window prime
turn it off.

### Where anvil lives (2026-11-18)

anvil is a module behind the seam, `alloy/src/renderer/anvil/` (the plan
named `anvil.rs`; it grew into a folder). Its name and Impeller's
precedent point at a renderer of its own, outside alloy, owning more
than Impeller did, not less. Three scopes are in play:

1. **anvil today** owns less than Impeller: the recording and the
   execution of one list. Impeller also owned its surfaces and render
   targets; for anvil those sit in `alloy/src/gl/`.
2. **Impeller's scope plus the GL toolkit.** anvil takes the renderer
   work below and the toolkit, and alloy's own GL code builds on that
   toolkit. That is more than Impeller, which never offered a GL layer
   for alloy's code to use.
3. **All of `gl/`.** Scope 2 plus the host work below.

The proposal is scope 2, with the open items below decided case by
case.

**Renderer work**, into anvil:

- `gl/draw.rs` and `gl/rig.rs`: a list drawn into a texture, a retained
  layer or the window, through the MSAA rig (Impeller's surface and
  render-target role).
- `gl/glyphs.rs`, the old glyph pass. Stage 2 ported it into anvil
  (`draw_glyphs`, `KIND_GLYPH`), so a `<text>` no longer uses it; it
  stays only because the stats overlay draws its text through it and
  `Text::rasterize`. Nothing in the plan removes it yet: the overlay
  moves to `draw_glyphs` and the pass goes. Stage 7 moves the glyph
  vocabulary out of `alloy/src/gpu/glyphs.rs` but does not say where;
  with the pass gone, its home is anvil.
- The GL toolkit anvil already leans on: texture creation and the
  sampler cache (`texture.rs`), upload staging (`staging.rs`), stage
  compile (`program.rs`), target readback (`readback.rs`).

**Host work**, staying in alloy:

- Context bootstrap over ore's GL surface and EGL (`context.rs`,
  `egl_headless.rs`): a renderer crate does not depend on ore.
- Robustness and context-loss recovery (`robustness.rs`): what to do on
  a reset is a policy, and policy is the host's.

**Open:**

- The app-facing `gpu` protocol executors, about 5000 lines: programs,
  passes, targets, buffers, storage, slicing, entry, timing. They carry
  out a plain vocabulary over GL with no policy of their own, and stage
  3 draws app programs straight into anvil's frame, so anvil is a
  defensible home, maybe the cleaner one. If they stay in alloy, they
  build on anvil's toolkit, never the other way round.
- The window tap (`tap.rs`): either side.

**The links that point the wrong way** for a cut today: `gl/draw.rs`
imports `raster::{DamageRect, WindowRoute}`, `gl/rig.rs` reads `backend`
and `egl_headless` for its probes, and anvil imports `gpu`'s glyph
types (`GlyphQuad`, `CoveragePolicy`, `GlyphGradient`, `RAMP_WIDTH`).
Each becomes a plain value passed in or a type that moves with anvil.

**Timing.** Not inside stage 2, whose rect fast path is next. Each of
the later stages adds code that reaches into `gl/`, so the cut is cheapest
before them: first a top-level `alloy/src/anvil/` with no `crate::`
import back into alloy (the contract, the vocabulary and the toolkit as
its surface), then the crate split, which by then is mechanical. Not
decided yet.

**Decided (2026-11-18).** anvil becomes a crate, `anvil/`, holding what
the seam holds today: the contract, the vocabulary, the op log (a cargo
feature, `oplog`, that alloy enables for its tests only, since
`cfg(test)` does not cross a crate boundary), the recording and the
execution, and the glyph vocabulary from `gpu/glyphs.rs`. It depends on
glow, euclid and log, nothing of ours. `alloy/src/renderer/mod.rs` stays
as a re-export so nothing outside it changes. Two corrections to the
section above led there: anvil uses none of the "toolkit" (`texture.rs`,
`staging.rs`, `program.rs`, `readback.rs`): its executor compiles its own
programs, owns its samplers and uploads its instance buffer itself; and
`program.rs` and `texture.rs` are not a neutral GL layer but the gpu
protocol's halves, built on `gpu::vocab` and `gpu::texture`, so pulling
them into anvil would make the renderer depend on the app-facing
protocol, the wrong direction. Scope 2 as written is therefore not a
cut that exists. `draw.rs` and `rig.rs` (the surface role, the MSAA
target) stay in alloy until stage 6's target pool gives anvil a target
abstraction of its own; that is when the question is asked again, with
`gl/draw.rs`'s `WindowRoute` and `DamageRect` as the values to pass in.
The old glyph pass goes now, not at stage 7: its one consumer, the stats
HUD's text (`Text::rasterize`), records its runs through `draw_glyphs`
like the tree walk and rasterizes the list through the general
list-to-texture path, and `GlyphGroup`, `RasterCmd::RasterizeGlyphs` and
`gl/glyphs.rs` leave with it. The app-facing gpu executors stay in alloy
(they carry out what lattice chooses, alloy's role).
