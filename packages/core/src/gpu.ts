// GPU textures and shaders, reactive (SolidJS) layer: the create* helpers free
// their texture automatically when the reactive owner is disposed. Drive a
// target's uniforms declaratively with `<texture src={id} params={{...}} />`
// (see TextureProps) - the preferred way, deferred to the next real repaint so
// a fast-changing signal stays paced to actual frames; the prop means "the
// target's params" on every kind (on a draw target, its shared params).
// setTargetParams is the imperative exception: reach for it only when there
// is no `<texture>` element to hold a params prop, e.g. a target that only
// feeds another shader as a sampler2D input. The imperative primitives
// (uploadTexture, setTargetParams, destroyTexture, ...) live in the
// `flux:gpu` module.
//
// Sampling is a per-texture property declared at creation: `filter`
// ("linear" default | "nearest"), `wrap` ("clamp" default | "repeat"),
// `mipmap` (default false), `anisotropy` (default 1 = off; pair it with
// mipmap) and `baseLevel` (default 0, the first level sampled; needs
// mipmap) on every create* helper, and every axis but the chain changes
// later through `setTextureSampling`. One state for every
// consumer - `<texture>` display and shader sampling both follow it - so a
// nearest texture upscales with hard pixels everywhere (the retro/pixel-art
// path: render small, display big). `mipmap: true` keeps a mip chain the
// runtime regenerates after every upload or render, so shader sampling of a
// minified texture (3d surfaces at distance, a supersampled target) does
// not alias; the display draw samples the full-size level only.
//
// Combining several passes is a render-tree job, not a shader one: stack
// `<texture>` elements and set their `blendMode` (e.g. `blendMode="plus"` for
// an additive pass over a base pass) instead of writing a pass that samples
// both. WITHIN one pipeline draw, `blend: "add"` accumulates overlapping
// geometry additively and `blend: "multiply"` scales it (both
// order-independent, no sorting); `blend: "alpha"` composites over in
// draw-list order (order-dependent: the app or a scene layer sorts); anything
// else draws with GL blending disabled and overwrites.
//
// The pixel contract. Three facts hold for every texture and target:
//
// - Clip space is y-down. `gl_Position` y = -1 is the top of the target, +1
//   the bottom (GL's row 0 is clip y = -1, and the renderer samples row 0 as
//   the top). A vertex stage carrying camera-up geometry must negate y, or fold
//   the flip into its projection, or it draws upside down: Vulkan's
//   convention, not desktop GL's. The runtime's vertex stage absorbs the same
//   flip already, so `vUV` is 0..1 with top-left origin and a fragment body
//   never sees it.
// - Color is premultiplied alpha. A target's RGB is expected already
//   multiplied by its A - `vec4(rgb * a, a)`, not `vec4(rgb, a)`, which
//   composites as opaque. That is what the renderer composites and what
//   `<texture blendMode>` blends; `clearColor` is premultiplied too, so the
//   default transparent black needs no thought. Uploaded pixels follow the
//   same rule: `decodeImage` premultiplies at the codec boundary (image
//   files store straight alpha) and `encodeImage` undoes it, so pixels
//   inside the app are premultiplied everywhere.
// - Values are non-linear RGBA8, with no color-space concept. Every texture
//   and target holds 8-bit RGBA UNORM exactly as written; nothing converts to
//   or from linear light. `filter: "linear"` averages and the `blend` modes
//   accumulate non-linear values - the usual approximation, stated so
//   shaders written today stay correct. The one exception is opt-in: an
//   "rgba8-srgb" texture decodes to linear light when a shader samples it
//   (and "rgba16f" holds linear HDR values), which is how a linear-space
//   renderer such as `@solidrt/3d` reads its inputs before encoding its
//   output back into this contract.

import { createEffect, createSignal, getOwner, onCleanup, untrack } from "@solidjs/signals"
import * as gpu from "flux:gpu"
import { registerStat } from "sol:dev"
import { createResourcePool as createPool, poolStats } from "./pool.ts"
import type { ResourcePool, ResourcePoolOptions } from "./pool.ts"

// The create* helpers accept { autoFree: false } to opt out of the
// owner-scoped auto-free, for resources whose lifetime is managed by hand
// (rebuilt on signal changes inside a long-lived component, handed across
// owners, ...). Without the opt-out, each rebuild would stack another
// onCleanup on the component owner: a leak until unmount, then a double-free
// against the by-hand destroys.
// `label` is a free-form debug name (WebGPU's label): surfaced by the dev
// tooling's GPU inventory and engine log messages, never interpreted, kept
// across id-stable resizes.
export type CreateOptions = { autoFree?: boolean; label?: string }

// Sampling options every texture-producing create* helper accepts, applied at
// creation as a property of the texture id; `setTextureSampling` changes
// every axis but the mip chain later (SamplerUpdate).
export type SamplerOptions = { filter?: gpu.FilterMode; wrap?: gpu.WrapMode; mipmap?: boolean; anisotropy?: number; baseLevel?: number }
export type { FilterMode, SamplerUpdate, WrapMode, TextureBinding, TextureBindings } from "flux:gpu"

// Pixel format option for the pixel-upload creates (createTexture,
// createCubeTexture, createTexture3D, createArrayTexture,
// createMutableTexture), fixed for the id's lifetime like
// the sampler state. "rgba8" (default), "rgba8-srgb" (decodes to linear
// light on sample), "r8", the float data-texture formats "r32f"/"rgba32f"
// (Float32Array payload, nearest/texelFetch sampling only, no readback), the
// HDR image format "rgba16f" (Float32Array payload packed to half float,
// filterable), the integer data-texture formats "rgba32ui" (Uint32Array
// payload, a uvec4 per texel through a usampler2D) and "r8ui"/"rg8ui"/
// "rgba8ui" (Uint8Array payload, the bytes as plain integers through a
// usampler2D; all nearest/texelFetch only)
// and the block-compressed formats "etc2-rgba8"/"etc2-rgba8-srgb" (GLES 3.0
// core, every device) and "bc7-rgba8"/"bc7-rgba8-srgb" (desktops, behind
// limits.bc7Textures): raw 4x4 blocks, the full mip chain when mipmap is
// set, create-once and sample-only - see TextureFormat in flux:gpu for each
// format's contract. Draw targets (createDrawTarget, createCubeDrawTarget)
// take the renderable subset: "rgba8", "rgba8-srgb", "rgba16f".
export type TextureFormatOptions = { format?: gpu.TextureFormat }
export type { TextureFormat } from "flux:gpu"

// The branded id types, one per id space (see flux:gpu): plain numbers at
// runtime, distinct types to the checker, so a cross-space slip like
// destroyBuffer(textureId) fails to compile. Exported so apps can annotate
// storage (`let ids: TextureId[]`).
export type { BufferId, DrawId, PaintShaderId, ProgramId, RenderPipelineId, ShaderStageId, TextureBox, TextureId, TextureRect } from "flux:gpu"

// Re-exported so callers that depend on @solidrt/core -- like @solidrt/components
// -- need not import flux directly: destroyTexture for the manual-cleanup path
// (textures made outside a reactive scope, e.g. after an await, are not
// auto-freed), uploadTexture to push new pixels into a mutable texture, and
// the target-level verbs. setTargetParams writes a target's params on ANY
// target kind - the non-reactive exception described above, so prefer
// `<texture params={...}>` when a `<texture>` element is already in the
// tree. On a single-program target (fragment texture, pipeline target) the
// names validate strictly against its one program; on a draw target they are
// the SHARED params every entry reads (a camera's view-projection: one write
// per camera move instead of one per mesh), applied before each entry's own
// params so an entry naming the same uniform overrides the shared value, and
// a name only some entries' programs declare applies where declared.
// setTargetTextures is its sampler analog: retarget sampler2D inputs without
// recompiling (on a draw target, shared sources every entry reads - an
// environment map, a LUT - bound where an entry's program declares the name
// and its own bindings do not override it). resizeTexture and setTargetSize
// resize in place at a stable id (so `<texture src>` and sampler bindings
// stay valid); because the id survives, the owner-scoped auto-free
// registered at creation keeps working and no re-registration is needed.
// depthTexture(target) names a draw target's sampleable depth (created with
// `depth: "texture"`): a sampler-only id bound like any texture, owned by
// the target - no auto-free of its own, it dies with the target's.
export {
  depthTexture,
  destroyTexture,
  endBufferWrite,
  resizeTexture,
  setTargetParams,
  setTargetRect,
  setTargetSamples,
  setTargetSize,
  setTextureSampling,
  setTargetTextures,
  uploadTexture,
} from "flux:gpu"

// Pipeline plumbing re-exported raw: setDraw re-renders a pipeline with an
// updated draw range (vertexCount after its buffer gained or lost dynamic
// geometry, firstVertex for a different window of a shared buffer,
// instanceCount for an instanced population; absent keys keep their current
// value, like params) and/or swapped buffers (an instance buffer pointed at a
// larger buffer once a population outgrows the old one - the growth
// primitive; replace-only, the range is rechecked); destroyBuffer is the manual
// cleanup path for buffers created outside a reactive scope. renderTarget is
// the explicit render verb for `render: "manual"` targets - targets whose
// pass is state (accumulation, feedback) rather than a pure function of its
// inputs, which the runtime therefore never renders on its own; the app
// steps them, usually from onFrame.
// copyTexture overwrites a manual target with another texture's pixels
// GPU-side (exact, same size): seed a loadOp "load" accumulator, snapshot a
// ping-pong buffer, reset state to a known image.
export { copyTexture, destroyBuffer, renderTarget, setDraw } from "flux:gpu"
export type { BlendMode, BufferUpdate, CullMode, DrawRange, HeaderOption, IndexBinding, IndexFormat, IndexRange, InstanceCells, InstanceOrder, OrderUpdate, PackedPosition, RecordKey, RenderPipelineOptions, RenderPipelineState, ShaderParams, ShaderTargetOptions, ShaderTargetState, Topology, VertexAttribute, VertexBufferLayout, VertexFormat } from "flux:gpu"

// The vertex vocabulary as data (vertex.ts): the format codecs, the
// arithmetic over an attribute list and the record accessors that the 3d
// geometry layouts, the 3d instance streams and the 2d material style
// streams all run on.
export { attributeAccess, checkLayout, encodeRecord, formatFeeds, isFloatFormat, isFloatLayout, layoutBytes, layoutComponents, layoutFields, layoutKey, layoutSlot, layoutStride, layoutView, writeRecord, VERTEX_FORMATS } from "./vertex.ts"
export type { AttributeAccess, FormatCodec, FormatKind } from "./vertex.ts"

// The draw-list verbs, re-exported raw: entries live and die with their draw
// target (see createDrawTarget below), so there is no per-entry lifetime to
// wrap. addDraw adds an entry (appended, or inserted via opts.before) and
// returns its stable DrawId; removeDraw drops one; setDrawParams /
// setDrawTextures / setDrawRange / setDrawBuffers are the per-entry forms of
// setTargetParams / setTargetTextures / setDraw (its range and buffer halves),
// taking (target, draw, value) with identical merge and validation semantics. The per-object hot path is setDrawParams (a
// moved mesh = one call with its new matrix); the per-target one is
// setTargetParams (exported above), which on a draw target writes the SHARED
// params every entry reads. setDrawOrder replaces the whole
// list order with a full permutation of the live ids - the sorting verb
// (opaque front-to-back, transparent back-to-front, re-issued when the
// camera moves). That orders ENTRIES; ordering the instance RECORDS within
// one entry is the instanceOrder creation option (see InstanceOrder), with
// view culling by the cells option beside it (see InstanceCells); their
// view updates ride setDraw/setDrawRange as view (the model-to-clip matrix
// the spatial core feeds: a position key's direction, a culled entry's
// view, a packed population's culling and thinning) or orderDirection.
//
// Heavy draws and the submission budget: the engine keeps every GPU
// submission under about half a second (a quarter of the hang timeout at
// which Android's and Windows' drivers fault the context, 2 s) by issuing
// an entry whose measured cost exceeds it as several submissions - an
// instanced draw by instance ranges, a plain one by vertex ranges - with
// the same pixels. Nothing to call; on a fast GPU the cost is a handful of
// flushes on an entry's first render, then one draw call. The one
// contract: a vertex stage that reads gl_InstanceID cannot be cut by
// instances (the id restarts per slice), so such a draw is cut over its
// vertex range, a bounded division - a large population reads its records
// through instance attributes. The inventory reports `slices` and
// `submissionMs` per entry (get_gpu_resources).
export { addDraw, removeDraw, setDrawBuffers, setDrawOrder, setDrawParams, setDrawRange, setDrawTextures } from "flux:gpu"

// The resource pool (pool.ts): GPU ids a residency handler frees on a leave
// and takes again on the next enter instead of destroying and creating -
// one JS free list over bare ids, classed by the consumer's `kind:detail`
// string (a target's pipeline, a buffer's byte size) with the destroyer
// per kind registered by the consumer on the pool it uses (destroyWith),
// LRU past its cap, drained with its owner. The 2d tile layer's chunks and
// a 3d region's geometry both go through it, a shared pool needs nothing
// from its maker, and no consumer keeps a free list of its own.
export { poolStats }
export type { ResourcePool, ResourcePoolOptions }

/**
 * Frames whose GPU work has completed, as a count: every frame numbered
 * below it (the `frame` an onFrame callback receives) has retired. A frame
 * in flight still samples the textures and reads the buffers it was drawn
 * with, and writing one of those (an upload, a render into a target, a
 * resize) before it retires makes a tiled driver drain its queue first:
 * 27 ms per write measured on an Adreno 610
 * (okf/backlog/2d-tile-world-frame-hitches.md). The rule: a resource is
 * free to write once every frame submitted before its release has
 * retired, `retiredFrames() >= submittedFrames()` as of the release.
 * Published by the raster thread as its present fences signal (headless,
 * after each frame's own bounded wait); a frame the GPU is still on, a
 * fence that timed out, advances nothing.
 */
export function retiredFrames(): number {
  return gpu.retiredFrames()
}

/**
 * Frames handed to the GPU so far, as a count (a frame the demand gate
 * skipped submits nothing). `submittedFrames() - retiredFrames()` is the
 * frames in flight; zero means the GPU is done with everything.
 */
export function submittedFrames(): number {
  return gpu.submittedFrames()
}

/**
 * A resource pool over this runtime's GPU ids (pool.ts): `take` hands out
 * only ids whose release every frame submitted before it has retired
 * (`retire` on `submittedFrames` and `retiredFrames`, overridable by the
 * options). Everything else is pool.ts's.
 */
export function createResourcePool(opts: ResourcePoolOptions): ResourcePool {
  return createPool({ retire: { submitted: submittedFrames, retired: retiredFrames }, ...opts })
}
// The pools' traffic in the stats query's `app` block (sol:dev
// registerStat), summed over every pool: a world's reuse rate as one
// number. Registered once per engine, here, since the pool module itself
// stays pure (its test runs on bare flux).
registerStat("poolHits", () => poolStats().hits)
registerStat("poolMisses", () => poolStats().misses)
registerStat("poolHeld", () => poolStats().held)

// The device ceilings (max texture/target size, sampler inputs per pass,
// vertex attributes per pipeline), queried once at startup. Creates and binds
// validate against them and throw naming the limit; read these to size within
// the device instead (e.g. clamp a supersampled target to maxTextureSize).
export { limits } from "flux:gpu"

// The raw shading layer, re-exported as-is - no reactive wrapper, the app
// owns these lifetimes. compileShader compiles one stage from complete GLSL
// ES (or with the standard header via { header: true }); linkProgram links a
// vertex and a fragment stage into a program handle; compileFragmentProgram
// is the one shorthand, a fragment body (header by default) linked with the
// runtime's covering-triangle vertex stage into an ordinary program handle,
// the one `<window shader>`, `<view shader>` and an attributeless
// createRenderPipeline take without a vertex stage of the app's own; every
// compile entry states its header (`header`), the source is never sniffed
// (see flux:gpu's HeaderOption); createRenderPipeline
// pairs a program with draw state (vertex layout, topology, blend, depth -
// how it draws) into a pipeline handle that backs any number of
// createShaderTarget calls (and compiles nothing per pipeline or target);
// destroyShader / destroyProgram / destroyRenderPipeline free by id space,
// any order safe against live users. createShaderTexture/createPipelineTexture
// remain the fused conveniences on top, each defined as its raw spelling in
// one engine call. createPaintShader stands beside them,
// not on this layer: a fragment program with no target, which a `<shader>`
// element draws straight into the frame (owner-scoped like the create*
// helpers); destroyPaintShader frees one by hand.
// compileShaderAsync / linkProgramAsync / compileFragmentProgramAsync are
// the async twins, re-exported raw like their sync forms: what the call can
// check throws at the call, the compile runs as a job, and the promise
// settles at the start of a later frame (the sync form's message on a
// failure). Reach for them for compiles while the app animates (a shader
// editor, live coding); `limits.parallelShaderCompile` says whether the
// render thread compiles off its frames too.
export {
  compileFragmentProgram,
  compileFragmentProgramAsync,
  compileShader,
  compileShaderAsync,
  createRenderPipeline,
  destroyProgram,
  destroyRenderPipeline,
  destroyShader,
  destroyPaintShader,
  linkProgram,
  linkProgramAsync,
  programAttributes,
} from "flux:gpu"

/**
 * Links a paint shader: a fragment program that a `<shader src={id}>`
 * element draws as a quad straight into the frame, with no offscreen
 * texture. The fragment contract is `createShaderTexture`'s, so a source
 * written for a shader texture works unchanged: `vUV` is 0..1 over the
 * element's box with a top-left origin, `iResolution` the box in device
 * pixels, `fragColor` premultiplied, and the element's `params` and
 * `textures` drive the uniforms and `sampler2D` inputs by name. The source
 * has no `#version` line; the runtime supplies the header.
 *
 * A program that only generates the pixels of one box is a paint shader. A
 * program whose output something else samples, or that samples its own
 * output, stays a shader texture (`createShaderTexture` and `<texture>`).
 *
 * Link errors throw here. When called inside a reactive scope the shader
 * is freed when that owner is disposed (opt out with `{ autoFree: false }`
 * and call `destroyPaintShader`); create outside any reactive scope for an
 * app-lifetime shader.
 */
export function createPaintShader(fragmentSrc: string, opts?: CreateOptions): gpu.PaintShaderId {
  let id = gpu.createPaintShader(fragmentSrc, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyPaintShader(id))
  return id
}

/**
 * The async twin of {@link createPaintShader}: a source with a `#version`
 * line throws here; the link runs as a job off this thread and the promise
 * resolves the paint shader id at the start of a later frame, or rejects
 * with the sync form's error. For a live-coded `<shader>`: swap its `src`
 * when the promise resolves, and the old shader keeps drawing until then.
 * Owner-scoped like {@link createShaderTextureAsync} (the rejection names
 * createPaintShaderAsync).
 */
export function createPaintShaderAsync(fragmentSrc: string, opts?: CreateOptions): Promise<gpu.PaintShaderId> {
  let made = gpu.createPaintShaderAsync(fragmentSrc, opts)
  return ownedAsync("createPaintShaderAsync", opts, made, gpu.destroyPaintShader)
}

// The tag, and the screen-size clamp both sprite renderers share: the
// GLSL function a vertex stage pastes in, its JS twin for the picker, and
// the validation of a [minScreenPx, maxScreenPx] pair. Both live in the
// pure shaders.ts so headless tests and pure modules can reach them.
export { checkScreenSize, glsl, SCREEN_SIZE_GLSL, screenSizeScale, SKIN_DECLS, SKIN_MATRIX, UNREACHED_CEILING_PX } from "./shaders.ts"

// captureSnapshot renders a node to pixels and readTexture reads any
// texture's bytes back; both resolve the same { width, height, data } shape.
// A laid-out node captures its layout box; a `d-*` node captures its painted
// box - its own w/h when set, else the nearest laid-out ancestor's box, its
// x/y offset mapped to the texture origin. A capture creates no texture and
// nothing needs freeing; to display or sample the result, upload it with
// createTexture.
//
// This is the one-shot bake path: draw something only the engine can produce
// (shaped text, an SVG, a themed view), capture it and process the pixels on
// the CPU - baking a glyph atlas is the worked example. Not a rendering path:
// a capture rasterizes the subtree offscreen and reads it back to the CPU,
// costing a readback stall and a paint pass of latency every call. Batch
// captures (one paint pass services many), never run them per frame, and do
// not use them to feed live screen content into a shader - for that the
// source has to update in place (another pipeline's target, a camera texture).
// readTexture stalls until the GPU is done; readTextureAsync is the live
// read (picking, a histogram, per-frame analysis): the pixels as of the
// call, read without the stall and resolved at the start of a later frame.
export { captureSnapshot, readTexture, readTextureAsync } from "flux:gpu"

/**
 * Uploads raw pixels to an immutable GPU texture and returns its id (use it
 * as `<texture src={id} />`). `data` must be exactly `width * height` pixels
 * at the declared format's size, in the view type matching the format
 * (Uint8Array for "rgba8"/"rgba8-srgb"/"r8", Float32Array for "r32f"/
 * "rgba32f"/"rgba16f"); a mismatch throws. RGBA data is uploaded verbatim and composited
 * as premultiplied alpha, like every texture: `decodeImage` and the readback
 * calls already deliver that, and hand-built pixels must too (`rgb * a`). For pixels you intend to mutate and
 * re-upload, use `createMutableTexture` instead. When called inside a
 * reactive scope the texture is freed automatically once that owner is
 * disposed; when called outside one (e.g. after an `await`, where the owner
 * is no longer current) nothing is registered and you must call
 * `destroyTexture` (from flux:gpu) yourself. Pass `{ autoFree: false }` to
 * skip the auto-free and own the disposal yourself even inside a reactive
 * scope.
 */
export function createTexture(
  data: Uint8Array | Float32Array | Uint32Array,
  width: number,
  height: number,
  opts?: CreateOptions & SamplerOptions & TextureFormatOptions,
): gpu.TextureId {
  let id = gpu.createTexture(data, width, height, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * Uploads a cube map: six square faces of `size * size` pixels in GL order
 * (+X, -X, +Y, -Y, +Z, -Z), each in the view type matching the declared
 * format like `createTexture`, and returns its id. A cube map is sampled by
 * DIRECTION from a `uniform samplerCube` in a shader (`texture(uEnv, dir)`;
 * `textureLod` for an explicit mip level, `mipmap: true` builds the chain
 * from the faces) - the skybox, reflection and environment-lighting
 * primitive. `faces` may instead be an explicit mip chain - an array of
 * six-face arrays, level 0 first, halving down to the 1x1 level (the full
 * chain) - uploaded as given: prefiltered environment levels, with no
 * generated chain and so no renderability requirement on the format (an
 * "rgba16f" chain works on every device). Explicit levels imply `mipmap:
 * true`. Sampler-only: the id binds through `textures` like any other,
 * but `<texture src>` cannot display it and `readTexture`, `copyTexture`,
 * `uploadTexture` and `resizeTexture` throw (it is create-once). `wrap` has
 * no effect - cube filtering is seamless across faces. Binding a cube map
 * to a `sampler2D`, or a 2D texture to a `samplerCube`, throws at the bind.
 * Note GL's cube convention: each face is what a lookup in that direction
 * returns, the cube as seen from OUTSIDE, so a face set authored the Three
 * way (each face as seen from inside) reads mirrored on x unless each
 * image is mirrored at load. Freed like `createTexture` (auto-free under a
 * reactive owner, `{ autoFree: false }` or `destroyTexture` otherwise).
 */
export function createCubeTexture(
  faces: (Uint8Array | Float32Array | Uint32Array)[] | (Uint8Array | Float32Array | Uint32Array)[][],
  size: number,
  opts?: CreateOptions & SamplerOptions & TextureFormatOptions,
): gpu.TextureId {
  let id = gpu.createCubeTexture(faces, size, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * Uploads a 3D texture: `depth` slices of `width * height` texels, `data`
 * the whole volume slice-major (texel (x, y, z) at `(z * height + y) *
 * width + x`, rows top-down, slice 0 first) in the view type matching the
 * declared format like `createTexture` (uncompressed formats only), and
 * returns its id. Sampled by POSITION from a `uniform sampler3D` in a
 * shader (`texture(uVolume, p)`, p in 0..1 on all three axes) and
 * filtered across all three - hardware trilinear with `filter: "linear"` -
 * the primitive behind a sparse brick pool for painting, a 3D color LUT,
 * a density or fog field. Texel i's centre sits at `(i + 0.5) / size` on
 * each axis (a LUT maps its input v to `(v * (size - 1) + 0.5) / size`).
 * `wrap` applies on all three axes; `mipmap: true` generates a chain that
 * halves depth with the other axes. Mutable: `uploadTexture(id, data)`
 * (from flux:gpu) rewrites the whole volume, `uploadTexture(id, brick,
 * { x, y, z, width, height, depth })` one box of it without re-sending the
 * rest. Sampler-only: `<texture src>` cannot display it, and
 * `readTexture`, `copyTexture` and `resizeTexture` throw. Every axis is
 * bounded by `limits.max3DTextureSize`, whose GLES 3.0 floor is 256; a
 * 256^3 "rgba8" volume is 64 MB (plus a seventh for its chain), so size
 * volumes deliberately. Freed like `createTexture` (auto-free under a
 * reactive owner, `{ autoFree: false }` or `destroyTexture` otherwise).
 */
export function createTexture3D(
  data: Uint8Array | Float32Array | Uint32Array,
  width: number,
  height: number,
  depth: number,
  opts?: CreateOptions & SamplerOptions & TextureFormatOptions,
): gpu.TextureId {
  let id = gpu.createTexture3D(data, width, height, depth, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * Uploads an array texture: `layers` same-size layers of `width * height`
 * texels, `data` every layer back to back (layer 0 first, each laid out
 * like a 2D upload) in the view type matching the declared format
 * (uncompressed formats only), and returns its id. Sampled by LAYER from a
 * `uniform sampler2DArray` in a shader: `texture(uLayers, vec3(uv,
 * layer))`, where `layer` is an unnormalized index (0, 1, 2, ... rounded
 * to the nearest layer and clamped - never divided by the count), and
 * filtering, `wrap` and the mip chain apply within a layer only: no
 * bleeding between layers as an atlas has, and no blending across them as
 * a 3D texture does. Many equal-size maps behind one sampler and one draw:
 * terrain splat sets, decal and sprite sheets. Mutable like a 3D texture:
 * `uploadTexture(id, data)` rewrites the whole array, `uploadTexture(id,
 * layer, { x: 0, y: 0, z: i, width, height, depth: 1 })` one layer.
 * Sampler-only like a 3D texture. A layer is bounded by
 * `limits.maxTextureSize`, the layer count by
 * `limits.maxArrayTextureLayers` (floor 256). Freed like `createTexture`.
 */
export function createArrayTexture(
  data: Uint8Array | Float32Array | Uint32Array,
  width: number,
  height: number,
  layers: number,
  opts?: CreateOptions & SamplerOptions & TextureFormatOptions,
): gpu.TextureId {
  let id = gpu.createArrayTexture(data, width, height, layers, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * Creates a GPU texture you intend to update over time: seed it with `data`,
 * then call `uploadTexture(id, data)` (from flux:gpu) to push new pixels, or
 * `uploadTexture(id, cell, { x, y, width, height })` to write one rect of it
 * (a runtime atlas placing a cell without re-sending the sheet).
 * `data` must hold at least `width * height` pixels at the declared format's
 * size, in the view type matching the format (Uint8Array for "rgba8"/
 * "rgba8-srgb"/"r8", Float32Array for "r32f"/"rgba32f"/"rgba16f"); it may
 * hold several frames. A `null` seed allocates the storage alone, its
 * contents unspecified until written: fill it with `uploadTexture` before
 * anything samples it (a large data block uploaded in row bands straight
 * from its source view, a stream whose producer writes the first frame).
 * Like `createTexture`, the texture is freed automatically when the
 * reactive owner is disposed (opt out with `{ autoFree: false }`); created
 * outside a reactive scope you must call `destroyTexture` (from flux:gpu)
 * yourself.
 */
export function createMutableTexture(
  data: Uint8Array | Float32Array | Uint32Array | null,
  width: number,
  height: number,
  opts?: CreateOptions & SamplerOptions & TextureFormatOptions,
): gpu.TextureId {
  let id = gpu.createMutableTexture(data, width, height, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * Compiles a GLSL ES 3.00 fragment shader and renders it into a texture,
 * returning the texture id (usable anywhere a normal texture id is, e.g.
 * `<texture src>`) - hence the name: what comes back is a texture, not a
 * shader object. The fragment body may reference `vUV` (0..1, top-left
 * origin), `iResolution`, and any uniform it declares (`float`/`int`
 * scalars from a number, `vec2`/`vec3`/`vec4`/`mat4` from a flat number
 * array); drive their values with `<texture src={id} params={{...}} />`
 * (preferred) or, when there is no `<texture>` element for it, imperatively
 * with `setTargetParams`. `params` is its own argument - it seeds the same
 * live channel those two drive - and takes `null` (or nothing) for a shader
 * without uniforms. A time-driven shader declares its own time uniform
 * (`uniform float uTime;`) and the app drives it like any other value.
 * `opts.textures` binds each declared `uniform sampler2D` to an existing texture id
 * (e.g. a camera or decoded image, or another shader/pipeline target) so the
 * shader can read it; bound inputs are live dependencies, so the shader
 * re-renders whenever a source changes - including a sampled target
 * re-rendering, transitively through chains. Frees the
 * texture and shader program when the reactive owner is disposed (opt out
 * with `{ autoFree: false }`); create outside any reactive scope for
 * app-lifetime shaders. For a shader whose source or inputs change
 * reactively, use {@link createShaderTextureMemo} instead.
 *
 * It is exactly `createShaderTarget(createRenderPipeline(
 * compileFragmentProgram(fragmentSrc, { header })), width, height, params,
 * opts)` in one engine call, the program and pipeline owned by the target
 * (no `programId` in the inventory). A stateful or shared fullscreen
 * pass (`render: "manual"`, `loadOp`, `clearColor`, one compile across
 * targets) is that spelling written out.
 *
 * `opts.header` (default true) prepends the fragment contract header
 * (`#version 300 es`, precision, `vUV`, `iResolution`, `fragColor`), which
 * declares exactly what the runtime provides - nothing app-driven. A source
 * with its own `#version` line throws unless it passes `header: false`;
 * then it compiles exactly as written, so a shader carrying its own uniform
 * names - one ported from elsewhere - runs unchanged here without dropping
 * to compileShader / linkProgram. The runtime's vertex stage still supplies
 * `vUV`; declare `in vec2 vUV;` yourself to read it. `header: false` on a
 * source without `#version` throws too: the source is never sniffed, the
 * call states it. One naming trap: GLSL ES reserves `packed` as a keyword,
 * so `vec4 packed = texture(...)` fails with a syntax error that does not
 * name the identifier - pick another name.
 *
 * A bad source is a runtime failure, not one `sol check` catches: the compile
 * throws at this call, so a shader created in a component body takes the app
 * to the error window unless an `<Errored>` closer in the tree claims it.
 */
export function createShaderTexture(
  fragmentSrc: string,
  width: number,
  height: number,
  params?: gpu.ShaderParams | null,
  opts?: CreateOptions & SamplerOptions & gpu.HeaderOption & { textures?: gpu.TextureBindings },
): gpu.TextureId {
  let id = gpu.createShaderTexture(fragmentSrc, width, height, params, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * The async twin of {@link createShaderTexture}: the same arguments, and
 * what the call can check (the header rule, the size and sampling against
 * the limits) throws here. The compile runs as a job off this thread; the
 * promise resolves the texture id at the start of a later frame, or rejects
 * with the sync form's error (the compile log, a param the shader does not
 * declare, a sampler binding it does not take). For compiles while the app
 * animates: a live-coded source rebuilds through
 * {@link createShaderTextureMemo}, which uses this. Freed like the sync
 * form: the owner is read at the call, the texture freed when it is
 * disposed (opt out with `{ autoFree: false }`); an owner disposed before
 * the result arrives destroys the result on arrival and rejects the
 * promise ("createShaderTextureAsync: owner disposed before the compile
 * finished").
 */
export function createShaderTextureAsync(
  fragmentSrc: string,
  width: number,
  height: number,
  params?: gpu.ShaderParams | null,
  opts?: CreateOptions & SamplerOptions & gpu.HeaderOption & { textures?: gpu.TextureBindings },
): Promise<gpu.TextureId> {
  let made = gpu.createShaderTextureAsync(fragmentSrc, width, height, params, opts)
  return ownedAsync("createShaderTextureAsync", opts, made, gpu.destroyTexture)
}

// The owner-scoped auto-free of an async create (`autoFree` as on the sync
// forms): the owner is read at the call, and one cleanup registered there
// destroys the id once it has arrived. A result arriving after the owner's
// disposal is destroyed on arrival and the promise rejects, naming `api`.
function ownedAsync<T extends number>(
  api: string,
  opts: CreateOptions | undefined,
  made: Promise<T>,
  destroy: (id: T) => void,
): Promise<T> {
  if (opts?.autoFree === false || !getOwner()) return made
  let disposed = false
  let arrived: T | undefined
  onCleanup(() => {
    disposed = true
    if (arrived !== undefined) destroy(arrived)
  })
  return made.then(id => {
    if (disposed) {
      destroy(id)
      throw new Error(`${api}: owner disposed before the compile finished`)
    }
    arrived = id
    return id
  })
}

/**
 * Creates a render target over a pipeline from `createRenderPipeline` and
 * renders it once, returning the texture id (usable anywhere a normal
 * texture id is, e.g. `<texture src>`; resize with `setTargetSize`, drive
 * uniforms with `<texture params>` or `setTargetParams`). Many targets may
 * share one pipeline, and creating a target compiles nothing. The target
 * brings the per-target half: size, the concrete `buffers` the pipeline's
 * layouts describe (one id per layout, in declaration order), the draw
 * range (`vertexCount` defaults to the rest of the tightest vertex-step
 * buffer from `firstVertex` on, `instanceCount` repeats it as instances
 * told apart by `gl_InstanceID` and defaults to one per record of the
 * tightest instance-step buffer; over an attributeless pipeline, such as
 * one over a `compileFragmentProgram` program, `vertexCount` defaults to 3,
 * the covering triangle), uniforms, and `clearColor`. An `indexBuffer` + `indexFormat` pair makes
 * the draw indexed (shared vertices stored once), with the range in
 * `firstIndex`/`indexCount` spelling - see IndexBinding/IndexRange. Draw
 * state (`topology`, `blend`, `cull`, `depth`, `depthWrite`) lives on the
 * pipeline and throws here. Frees the target when the reactive owner is disposed (opt
 * out with `autoFree: false`); the pipeline is yours and outlives it.
 *
 * `render: "manual"` makes it a manual target: the runtime never renders it
 * (it starts cleared to `clearColor`), only an explicit `renderTarget(id)`
 * does, in call order - which is what legalizes feedback state stepped by
 * the app. `loadOp: "load"` (manual-only, throws otherwise) keeps the
 * previous contents under each draw - single-target accumulation - while
 * the default `"clear"` clears to `clearColor` per render; state that must
 * read its own pixels (decay, blur, simulation) still ping-pongs across two
 * manual targets, and `copyTexture` seeds either shape.
 *
 * `samples` (2, 4 or 8) multisamples the target's storage so filled
 * geometry gets anti-aliased edges; the texture id still names a
 * single-sample image, so nothing downstream changes. Clamped to the device
 * maximum, falls back to single-sample (with a warning) where the driver
 * refuses, and throws with `loadOp: "load"`.
 */
export function createShaderTarget(
  pipeline: gpu.RenderPipelineId,
  width: number,
  height: number,
  params?: gpu.ShaderParams | null,
  opts?: gpu.ShaderTargetOptions & CreateOptions,
): gpu.TextureId {
  let id = gpu.createShaderTarget(pipeline, width, height, params, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * Creates a draw target: a render target holding an ordered, MUTABLE list of
 * draws, rendered as one pass - clear once (color, and depth when declared),
 * then every entry in list order into the same storage. This is the
 * multi-pass primitive (N meshes x N pipelines sharing one depth buffer -
 * what every 3D API calls a render pass), retained: build the list with
 * `addDraw`, prune it with `removeDraw`, and drive per-entry state with
 * `setDrawParams` / `setDrawTextures` / `setDrawRange`. `depth: true` gives
 * the target the depth storage all entries share (cross-entry occlusion);
 * whether an entry tests/writes it stays pipeline state, and a depth-testing
 * pipeline into a depthless target throws at `addDraw`. `depth: "texture"`
 * makes that storage a sampleable depth texture with its own id,
 * `depthTexture(target)` - the shadow-map / depth-effect input; not with
 * `samples`.
 *
 * `params` seeds the target's SHARED params - values every entry reads,
 * written once per target instead of once per entry (a camera's
 * view-projection is the motivating case: one `setTargetParams` per camera
 * move instead of one `setDrawParams` per mesh). Shared values apply before
 * each entry's own params, so an entry naming the same uniform overrides
 * the shared value; a name only some entries' programs declare is applied
 * where declared and skipped elsewhere. They are target state: entry
 * add/remove/rebuild cannot lose them. `opts.textures` is the sampler
 * analog - shared sources every entry reads (an environment map, a LUT),
 * driven later with `setTargetTextures`, same precedence and coverage
 * rules.
 *
 * `format` is the color storage: "rgba8" (default), "rgba8-srgb" (encodes
 * what a pass writes, decodes on sample) or "rgba16f" (half float, keeps
 * the range - an HDR view or bake; where `limits.halfFloatRenderable`,
 * else it throws). A target of either non-default format draws and binds
 * as a paint input like any 2D texture (sampled as sampler2D, so a half
 * float clamps on the rgba8 window), but is never read back or copied
 * (render it through a pass into an rgba8 target for those).
 *
 * `into` makes a sub-target: a draw target rendering into the rectangle at
 * `x`/`y` (top-left origin) of draw target `into`'s storage, so N views or
 * N shadow maps share one texture and ONE pass; the id is a draw target to
 * every verb but not a texture (display and sample the parent, with
 * `srcX`/`srcY` on the leaf), and `setTargetRect` moves it. Auto-free works
 * the same way; destroying the parent takes its tiles.
 *
 * The render contract is unchanged: the list is input data, so an ordinary
 * (`render: "auto"`) draw target re-renders exactly when its entries or
 * their inputs change - a static scene costs zero passes, and one render is
 * one pass regardless of entry count. A record write to a culled entry
 * (`cells` with `cull`) under a view that held still re-renders only the
 * rectangles its records' cull boxes covered before and after, every other
 * pixel kept (a multisampled target renders in full). That asks the entry's
 * view (`setDrawRange` `view`, or the spatial core's cull feed) to be exactly
 * the matrix its vertex stage projects with, clip y down per the pixel
 * contract, and its records to draw inside their cull boxes plus the cells'
 * `margin`; a stage drawing past them leaves stale pixels, which the dev
 * tools' force-full switch (`/force-full-renders`) tells apart.
 * `render: "manual"` and `loadOp` work as on `createShaderTarget`. Returns
 * the texture id; frees on owner disposal (opt out with `autoFree: false`),
 * taking its entries with it - the entries' pipelines and buffers are yours
 * and outlive it.
 */
export function createDrawTarget(
  width: number,
  height: number,
  params?: gpu.ShaderParams | null,
  opts?: {
    depth?: boolean | "texture"
    format?: "rgba8" | "rgba8-srgb" | "rgba16f"
    textures?: gpu.TextureBindings
    clearColor?: [number, number, number, number]
    render?: "auto" | "manual"
    loadOp?: "clear" | "load"
    samples?: 1 | 2 | 4 | 8
    into?: gpu.TextureId
    x?: number
    y?: number
  } & CreateOptions &
    SamplerOptions,
): gpu.TextureId {
  let id = gpu.createDrawTarget(width, height, params, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * Creates a cube draw target: a draw target whose output is a `size` x
 * `size` cube map, rendered one face at a time with `renderTarget(id,
 * face)` (0 +X, 1 -X, 2 +Y, 3 -Y, 4 +Z, 5 -Z) - the reflection-probe
 * primitive (`@solidrt/3d`'s `scene.createReflectionProbe` drives it).
 * Manual by contract, one depth renderbuffer for the six faces (`depth:
 * true`), no samples or tiles; `format` rgba8, rgba8-srgb (encodes on
 * write, decodes on sample) or rgba16f (half float, the HDR probe format,
 * where `limits.halfFloatRenderable`); `mipmap: true` allocates the chain and
 * `renderTarget(id, face, level)` renders one level of it (a face render
 * without a level regenerates the chain instead) - the prefiltered
 * environment path. The id binds to a `samplerCube`
 * and cannot be displayed, read back, copied or resized. Each face pass
 * inverts the front-face rule (a GL cube face is the x mirror of a 2D
 * target's image), so render the faces through an x-mirrored projection;
 * see flux:gpu's createCubeDrawTarget. Freed like every target.
 */
export function createCubeDrawTarget(
  size: number,
  params?: gpu.ShaderParams | null,
  opts?: {
    depth?: boolean
    format?: "rgba8" | "rgba8-srgb" | "rgba16f"
    textures?: gpu.TextureBindings
    clearColor?: [number, number, number, number]
    render?: "manual"
    loadOp?: "clear" | "load"
  } & CreateOptions &
    SamplerOptions,
): gpu.TextureId {
  let id = gpu.createCubeDrawTarget(size, params, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/** The reactive shader description `createShaderTextureMemo` builds from.
 * Sampling (`filter`/`wrap`/`mipmap`) is creation-time state, so changing it rebuilds
 * at a fresh id, like a fragment-source or sampler-binding change. */
export type ShaderSpec = {
  fragmentSrc: string
  width: number
  height: number
  params?: gpu.ShaderParams
  textures?: gpu.TextureBindings
  /** Prepend the fragment contract header (default true; see
   * createShaderTexture). A change rebuilds like a source change. */
  header?: boolean
} & SamplerOptions

// Shallow name->value equality for params/textures records; treats undefined
// as the empty record. A param value may be a number or a flat number list
// (typed uniforms: a number[] or a Float32Array/Float64Array), so lists
// compare elementwise; a texture binding may be an `{ id, filter?, wrap? }`
// override, compared field by field.
type RecordValue = number | number[] | Float32Array | Float64Array | gpu.TextureBinding
function isNumberList(v: RecordValue | undefined): v is number[] | Float32Array | Float64Array {
  return Array.isArray(v) || v instanceof Float32Array || v instanceof Float64Array
}
function sameValue(a: RecordValue | undefined, b: RecordValue | undefined): boolean {
  if (a === b) return true
  if (isNumberList(a) && isNumberList(b)) {
    if (a.length !== b.length) return false
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
    return true
  }
  if (typeof a === "object" && typeof b === "object" && !isNumberList(a) && !isNumberList(b)) {
    return a.id === b.id && a.filter === b.filter && a.wrap === b.wrap
  }
  return false
}

function sameRecord(a: Record<string, RecordValue> | undefined, b: Record<string, RecordValue> | undefined): boolean {
  if (a === b) return true
  let ka = a ? Object.keys(a) : []
  let kb = b ? Object.keys(b) : []
  return ka.length === kb.length && ka.every(k => sameValue(a![k], b![k]))
}

// Whether two specs compile the same program over the same inputs: what
// keeps a change in place at a stable id (a size or params change) rather
// than rebuilding at a fresh one.
function sameProgram(a: ShaderSpec, b: ShaderSpec): boolean {
  return (
    a.fragmentSrc === b.fragmentSrc &&
    a.header === b.header &&
    sameRecord(a.textures, b.textures) &&
    a.filter === b.filter &&
    a.wrap === b.wrap &&
    a.mipmap === b.mipmap
  )
}

// Params on a memo's current id while a rebuild compiles: the old program
// skips a name it does not declare (one only the new source has) without a
// report. The swap replays every param onto the new id, where a refusal is
// reported.
function setParamsLeniently(id: gpu.TextureId, params: gpu.ShaderParams): void {
  try {
    gpu.setTargetParams(id, params)
    return
  } catch {
    // Some name is not the old program's: write them one by one.
  }
  for (let [name, value] of Object.entries(params)) {
    try {
      gpu.setTargetParams(id, { [name]: value })
    } catch {
      // The old program does not take it; the new one gets it at the swap.
    }
  }
}

/**
 * A fragment shader whose spec is reactive: returns an accessor for the
 * current texture id (use it as `<texture src={id()} />`) and keeps the GPU
 * resource in step with `spec` from then on. Changes that keep the compiled
 * program valid mutate in place at a stable id - a size change routes to
 * `setTargetSize`, a params change to `setTargetParams` - while a change to
 * the fragment source, `header`, the sampler bindings or the sampling
 * (`filter`, `wrap`, `mipmap`) rebuilds at a fresh id, updates the
 * accessor, and destroys the old id. That destroy is frame-safe (the
 * runtime reclaims an id only once the render tree no longer references it),
 * so the swap never paints a blank frame. The current id is freed when the
 * owning scope is disposed. Data textures need no analog: `uploadTexture` and
 * `resizeTexture` already cover their reactive changes id-stably.
 *
 * A rebuild compiles off the app's thread (`compile: "async"`, the
 * default, through {@link createShaderTextureAsync}): the current id, size
 * and params stay live while it compiles, and the accessor swaps when the
 * compile lands, at the start of a later frame - so a keystroke in a
 * shader editor drops no frame where `limits.parallelShaderCompile` holds.
 * A newer rebuild supersedes one still compiling: the older result is
 * destroyed when it arrives, and only the latest spec ever becomes current.
 * Size and params changes during a rebuild apply to the current id at once
 * (a param the old program does not declare is skipped there), and the
 * latest ones are applied to the new id at the swap. `compile: "sync"`
 * rebuilds inside the effect instead, so the accessor swaps in the same
 * effect run, at the cost of a compile stall on the app's thread.
 *
 * `onError` makes a failed rebuild survivable. Without it a shader that does
 * not compile throws where no caller can catch it (from the effect with
 * `"sync"`, as an unhandled rejection with `"async"`); with it the error is
 * handed to you and the last shader that DID compile stays current - id,
 * size, params and accessor all unchanged - so the app keeps drawing the
 * previous frame's shader instead of tearing down. That is the normal case
 * whenever the source is not known-good: a shader editor, live coding, or a
 * dialect ported from elsewhere. A superseded rebuild's failure is not
 * reported (only the latest spec counts), and neither is one that lands
 * after the owner was disposed. The initial compile is not covered: it is
 * always synchronous and throws at the call site, where an ordinary
 * try/catch works and there is no previous shader to fall back to.
 */
export function createShaderTextureMemo(
  spec: () => ShaderSpec,
  opts?: { onError?: (error: unknown) => void; compile?: "async" | "sync" },
): () => gpu.TextureId {
  let compile = opts?.compile ?? "async"
  if (compile !== "async" && compile !== "sync") {
    throw new TypeError(`createShaderTextureMemo: compile must be "async" or "sync", got ${String(compile)}`)
  }
  let options = (s: ShaderSpec) => ({
    textures: s.textures,
    header: s.header,
    filter: s.filter,
    wrap: s.wrap,
    mipmap: s.mipmap,
  })
  let make = (s: ShaderSpec) => gpu.createShaderTexture(s.fragmentSrc, s.width, s.height, s.params, options(s))
  let current = untrack(spec)
  let currentId = make(current)
  let [id, setId] = createSignal(currentId)
  // The rebuild compiling now (async): a newer one replaces it, and a
  // result that arrives for one no longer here is destroyed.
  let rebuild: { spec: ShaderSpec } | undefined
  // The latest spec of the program compiling: its size and params are
  // replayed onto the new id at the swap.
  let wanted = current
  let disposed = false
  let report = (error: unknown) => {
    if (!opts?.onError) throw error
    opts.onError(error)
  }
  // Size and params onto the current id. `lenient` while a rebuild
  // compiles: the old program then skips a param it does not declare.
  let applyInPlace = (next: ShaderSpec, lenient: boolean) => {
    if (next.width !== current.width || next.height !== current.height) {
      gpu.setTargetSize(currentId, next.width, next.height)
    }
    if (!sameRecord(next.params, current.params) && next.params) {
      if (lenient) setParamsLeniently(currentId, next.params)
      else gpu.setTargetParams(currentId, next.params)
    }
    current = { ...current, width: next.width, height: next.height, params: next.params }
  }
  let land = (issued: { spec: ShaderSpec }, made: gpu.TextureId) => {
    if (disposed || rebuild !== issued) {
      gpu.destroyTexture(made)
      return
    }
    rebuild = undefined
    try {
      if (wanted.width !== issued.spec.width || wanted.height !== issued.spec.height) {
        gpu.setTargetSize(made, wanted.width, wanted.height)
      }
      if (!sameRecord(wanted.params, issued.spec.params) && wanted.params) {
        gpu.setTargetParams(made, wanted.params)
      }
    } catch (error) {
      gpu.destroyTexture(made)
      report(error)
      return
    }
    let old = currentId
    current = wanted
    currentId = made
    setId(made)
    gpu.destroyTexture(old)
  }
  let fail = (issued: { spec: ShaderSpec }, error: unknown) => {
    if (disposed || rebuild !== issued) return
    rebuild = undefined
    report(error)
  }
  createEffect(spec, next => {
    try {
      if (sameProgram(next, current)) {
        // Program and inputs unchanged: mutate in place, the id stays
        // stable; a rebuild still compiling is no longer wanted.
        rebuild = undefined
        applyInPlace(next, false)
        current = next
        return
      }
      if (compile === "sync") {
        // Compile before touching any state: a throw here must leave
        // `current`, `currentId` and the accessor all still pointing at the
        // last shader that worked, which is what makes onError's
        // keep-last-good real.
        let rebuilt = make(next)
        let old = currentId
        current = next
        currentId = rebuilt
        setId(rebuilt)
        gpu.destroyTexture(old)
        return
      }
      wanted = next
      if (rebuild !== undefined && sameProgram(next, rebuild.spec)) {
        // This program is compiling already: the change applies to the
        // current id now and to the new one at the swap.
        applyInPlace(next, true)
        return
      }
      // A new program. A throw at the call (a header mismatch, a size over
      // the limit) leaves no rebuild compiling, as a failed sync compile
      // leaves the last good shader.
      rebuild = undefined
      let compiling = gpu.createShaderTextureAsync(next.fragmentSrc, next.width, next.height, next.params, options(next))
      let issued = { spec: next }
      rebuild = issued
      applyInPlace(next, true)
      compiling.then(
        made => land(issued, made),
        error => fail(issued, error),
      )
    } catch (error) {
      report(error)
    }
  })
  if (getOwner()) {
    onCleanup(() => {
      disposed = true
      gpu.destroyTexture(currentId)
    })
  }
  return id
}

// View any TypedArray or ArrayBuffer as a Uint8Array over the same memory,
// without copying, so vertex data can be authored as Float32Array.
function toUint8(data: ArrayBuffer | ArrayBufferView): Uint8Array {
  if (data instanceof Uint8Array) return data
  if (data instanceof ArrayBuffer) return new Uint8Array(data)
  return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
}

/**
 * Compiles a GLSL ES 3.00 vertex+fragment pipeline and renders it into a
 * texture, returning the texture id (usable anywhere a normal texture id is,
 * e.g. `<texture src>`) - named, like `createShaderTexture`, for what comes
 * back. It is exactly `compileShader` x2 + `linkProgram` +
 * `createRenderPipeline` + `createShaderTarget` in one engine call, the
 * program and pipeline owned by the target. `opts.header` (default true,
 * one flag for both stages) prepends the stage headers; a complete source
 * passes `header: false` (see flux:gpu's HeaderOption). Unlike
 * `createShaderTexture` the vertex stage is yours:
 * declare `in` attributes matching `opts.buffers` (each layout with the
 * {@link createBuffer} id it reads) and your own varyings toward the
 * fragment stage. Clip space is y-down: `gl_Position` y = -1 is the top
 * row of the target and +1 the bottom, so camera-up geometry must negate y
 * (or fold the flip into its projection) to display up. Both sources may
 * reference `iResolution` and any uniform they declare (`float`/`int`
 * scalars from a number, `vec2`/`vec3`/`vec4`/`mat4` from a flat number
 * array); drive values with `<texture src={id} params={{...}} />` or
 * `setTargetParams`, exactly like a fragment shader.
 * `opts.depth` attaches a private depth buffer (cleared + tested per render);
 * `opts.depthWrite: false` (requires depth) keeps the test but stops the
 * draw from writing depth. `opts.blend: "add"` makes the draw accumulate
 * overlapping geometry additively and `"multiply"` makes it scale (darken)
 * what is already there, both order-independent (no sorting) instead of
 * overwriting; `"alpha"` composites over in draw-list order (premultiplied
 * output, back-to-front is the caller's job). A depth-tested blended pass is
 * `{ depth: true, blend: "add", depthWrite: false }` - each option only does
 * what it says, neither implies the other. The draw range (`firstVertex`, `vertexCount`, `instanceCount` -
 * see DrawRange) defaults to the whole buffer drawn once (3 vertices, the
 * covering triangle, when the pipeline fetches none) and can be changed
 * later with `setDraw`; `instanceCount` is the standard answer to particles
 * and repeated meshes, N copies of the range told apart by `gl_InstanceID`
 * in the vertex stage. A layout with `stepMode: "instance"` gives each
 * instance its own interleaved record - real per-instance state instead of
 * `gl_InstanceID` arithmetic - and `instanceCount` then defaults to one
 * instance per record. An
 * `indexBuffer` + `indexFormat` pair makes the draw
 * indexed (shared vertices stored once), with the range in
 * `firstIndex`/`indexCount` spelling; `opts.cull` discards one face set by
 * winding (counter-clockwise as displayed = front). `opts.render: "manual"` and
 * `opts.loadOp` behave exactly as on {@link createShaderTarget}: step the
 * target with `renderTarget(id)`, and `loadOp: "load"` (manual-only) keeps
 * the previous contents under each draw. Frees the texture and GL program when the reactive
 * owner is disposed (opt out with `autoFree: false`); create outside any reactive
 * scope for app-lifetime pipelines.
 */
export function createPipelineTexture(
  vertexSrc: string,
  fragmentSrc: string,
  width: number,
  height: number,
  params?: gpu.ShaderParams | null,
  opts?: gpu.RenderPipelineState &
    gpu.ShaderTargetState & {
      /** The pipeline's layouts, each with the buffer it reads. */
      buffers?: (gpu.VertexBufferLayout & { buffer: gpu.BufferId })[]
    } & gpu.HeaderOption &
    CreateOptions,
): gpu.TextureId {
  let id = gpu.createPipelineTexture(vertexSrc, fragmentSrc, width, height, params, opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyTexture(id))
  return id
}

/**
 * The async twin of {@link createPipelineTexture}: the same arguments, and
 * what the call can check (the header rule, the draw-state vocabulary, the
 * buffers and draw range, the limits) throws here. The compile runs as a
 * job off this thread; the promise resolves the texture id at the start of
 * a later frame, or rejects with the sync form's error. Owner-scoped like
 * {@link createShaderTextureAsync}.
 */
export function createPipelineTextureAsync(
  vertexSrc: string,
  fragmentSrc: string,
  width: number,
  height: number,
  params?: gpu.ShaderParams | null,
  opts?: gpu.RenderPipelineState &
    gpu.ShaderTargetState & {
      /** The pipeline's layouts, each with the buffer it reads. */
      buffers?: (gpu.VertexBufferLayout & { buffer: gpu.BufferId })[]
    } & gpu.HeaderOption &
    CreateOptions,
): Promise<gpu.TextureId> {
  let made = gpu.createPipelineTextureAsync(vertexSrc, fragmentSrc, width, height, params, opts)
  return ownedAsync("createPipelineTextureAsync", opts, made, gpu.destroyTexture)
}

/**
 * Creates a vertex buffer for pipeline attributes from raw data (typically a
 * Float32Array laid out to match the pipeline's interleaved attribute list).
 * Update it later with {@link writeBuffer}; the buffer's byte size is fixed at
 * creation, so reserve room up front for dynamic geometry. Freed automatically
 * when the reactive owner is disposed (opt out with `{ autoFree: false }`);
 * created outside a reactive scope you must call `destroyBuffer` yourself.
 * (Destruction order relative to pipelines does not matter.)
 */
export function createBuffer(data: ArrayBuffer | ArrayBufferView | number, opts?: CreateOptions): gpu.BufferId {
  let id = gpu.createBuffer(typeof data === "number" ? data : toUint8(data), opts)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => gpu.destroyBuffer(id))
  return id
}

/**
 * Opens a zero-copy write into a vertex buffer: returns a Float32Array over
 * runtime-owned memory spanning the whole buffer. Write records in place,
 * then publish with {@link endBufferWrite} - the bytes move to the GPU with
 * no copy on the CPU path, which is the per-frame streaming path (instanced
 * sprites, dynamic geometry). Reach other element types through `.buffer`.
 *
 * Contents are UNSPECIFIED at begin (a recycled block holds what was
 * published the time before last): fill everything you publish. One open
 * write per buffer at a time. The view is detached at end/destroy - retained
 * references become zero-length, so a stale write is inert, never a race.
 */
export function beginBufferWrite(id: gpu.BufferId): Float32Array {
  let ab = gpu.beginBufferWrite(id)
  return new Float32Array(ab, 0, (ab.byteLength / 4) | 0)
}

/**
 * Overwrites part of a vertex buffer at `byteOffset` (default 0). Every
 * pipeline drawing from the buffer re-renders with its last-applied params,
 * so geometry-only changes reach the screen without a params update.
 */
export function writeBuffer(id: gpu.BufferId, data: ArrayBuffer | ArrayBufferView, byteOffset?: number): void {
  gpu.writeBuffer(id, toUint8(data), byteOffset)
}

/**
 * A stream of fixed-size records with a GPU buffer, a CPU mirror and a
 * dirty range: the publish model shared by every JS-stepped population
 * (a 2d sprite layer's records, a 3d mesh's instance streams). Write the
 * mirror, `mark` the records written, then `publish` at the flush: the
 * dirty range goes out as one `writeBuffer` at its byte offset, also on a
 * buffer an entry culls or orders (the engine keeps its records in slot
 * order and draws each view from its own draw list). Growth replaces the
 * buffer and the mirror (never a resize) and marks what the mirror held,
 * so the next publish fills the replacement; the old buffer is the
 * caller's to destroy once nothing binds it. Read `buffer` and `bytes` at
 * use time: both are replaced by growth.
 */
export type RecordStream = {
  /** The GPU buffer the records publish to; replaced by `grow`. */
  readonly buffer: gpu.BufferId
  /** The mirror, `capacity * stride` bytes; replaced by `grow`. View it as
   * the record layout wants (a Float32Array over it for an all-float
   * record). */
  readonly bytes: Uint8Array<ArrayBuffer>
  /** Bytes per record. */
  readonly stride: number
  /** Records the mirror and the buffer hold. */
  readonly capacity: number
  /** Whether any record is marked since the last publish. */
  readonly dirty: boolean
  /** Extend the dirty range over records [first, last). */
  mark(first: number, last: number): void
  /** Send what is dirty and clear the mark. `whole`: the first `limit`
   * records go out through the lease regardless of the range (a
   * replacement buffer's first fill); otherwise the
   * dirty range, clipped to `limit` records (the live sprites, or the
   * capacity when records are written ahead of their count). Nothing is
   * sent for an empty range or a zero `limit`. */
  publish(whole: boolean, limit: number): void
  /** Replace the buffer and the mirror with room for `capacity` records,
   * the old contents copied over and marked whole; returns the OLD buffer
   * for the caller to destroy once its draws point at the new one. */
  grow(capacity: number): gpu.BufferId
  /** Free the buffer. Safe to call more than once. */
  destroy(): void
}

/**
 * Creates a record stream of `capacity` records of `stride` bytes (see
 * {@link RecordStream}): a sized, unwritten GPU buffer and a zeroed
 * mirror. Freed with the reactive owner like a buffer (opt out with
 * `{ autoFree: false }` and call `destroy`).
 */
export function createRecordStream(stride: number, capacity: number, opts?: CreateOptions): RecordStream {
  if (!(Number.isInteger(stride) && stride > 0)) throw new Error("createRecordStream: stride must be a positive integer, got " + stride)
  if (!(Number.isInteger(capacity) && capacity > 0)) throw new Error("createRecordStream: capacity must be a positive integer, got " + capacity)
  let buffer = createBuffer(capacity * stride, { label: opts?.label, autoFree: false })
  let bytes = new Uint8Array(capacity * stride)
  let dirty: [number, number] | null = null
  let destroyed = false
  let stream: RecordStream = {
    get buffer() {
      return buffer
    },
    get bytes() {
      return bytes
    },
    stride,
    get capacity() {
      return bytes.length / stride
    },
    get dirty() {
      return dirty !== null
    },
    mark(first, last) {
      let capacity = bytes.length / stride
      if (!Number.isInteger(first) || !Number.isInteger(last) || first < 0 || last > capacity || first > last) {
        throw new Error("RecordStream.mark: range [" + first + ", " + last + ") is outside the stream's " + capacity + " records")
      }
      if (first === last) return
      if (dirty === null) dirty = [first, last]
      else {
        if (first < dirty[0]) dirty[0] = first
        if (last > dirty[1]) dirty[1] = last
      }
    },
    publish(whole, limit) {
      let range = dirty
      dirty = null
      if (whole) {
        let byteLength = Math.min(limit, bytes.length / stride) * stride
        if (byteLength <= 0) return
        let out = beginBufferWrite(buffer)
        new Uint8Array(out.buffer, 0, byteLength).set(bytes.subarray(0, byteLength))
        gpu.endBufferWrite(buffer, byteLength)
        return
      }
      if (range === null) return
      let lo = range[0]
      let hi = Math.min(range[1], limit)
      if (hi > lo) writeBuffer(buffer, bytes.subarray(lo * stride, hi * stride), lo * stride)
    },
    grow(next) {
      let previous = bytes.length / stride
      if (!(Number.isInteger(next) && next > previous)) {
        throw new Error("RecordStream.grow: capacity must be an integer above the current " + previous + ", got " + next)
      }
      let old = buffer
      buffer = createBuffer(next * stride, { label: opts?.label, autoFree: false })
      let grown = new Uint8Array(next * stride)
      grown.set(bytes)
      bytes = grown
      dirty = [0, previous]
      return old
    },
    destroy() {
      if (destroyed) return
      destroyed = true
      gpu.destroyBuffer(buffer)
    },
  }
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => stream.destroy())
  return stream
}

/**
 * Hands an ordered instance buffer's full record set to the engine - the
 * write-once form: the engine keeps the one CPU copy and sorts,
 * republishes and count-dials from it on its own; the caller keeps
 * nothing and partial rewrites are off the table. With a `key` (the
 * record's byte stride and the key's float offset) the engine keeps the
 * records' key column only - the index form, whose sort reads nothing
 * else; a packed position key brings its run table (boxes, starts and
 * importance ramps), the unit the engine culls and thins by. Hand off
 * before the entry attaches over the buffer. See
 * `transferRecords` in flux:gpu for the full contract.
 */
export function transferRecords(id: gpu.BufferId, records: ArrayBuffer | ArrayBufferView, key?: gpu.RecordKey): void {
  gpu.transferRecords(id, toUint8(records), key)
}