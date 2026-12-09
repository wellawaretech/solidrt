---
title: Async shader compile and readback
description: "Planned 2026-12-09: an Async twin beside every call that compiles (compileShaderAsync, linkProgramAsync, createShaderTextureAsync, createPipelineTextureAsync, createPaintShaderAsync) and readTextureAsync, over KHR_parallel_shader_compile and a pixel-pack buffer plus fence on the raster thread; the sync forms stay, undeprecated; additive except createShaderTextureMemo, whose rebuilds go async by default."
created: 2026-07-31
---

# Async shader compile and readback

From [gpu-review](../notes/gpu-review.md) (lesson 11), filed 2026-07-31
when the review's shortlist closed and this was one of two ranked lessons
with no home. Recorded together because they are the same observation twice:
these are the two calls on the GPU surface whose cost class is different from
everything around them, and both standards refused a synchronous form for
exactly that reason.

Not urgent on either half. The point of filing is that the cost is invisible
today for a reason that expires.

## Compile and link

WebGPU added `createRenderPipelineAsync` for one reason: driver shader
compilation takes tens to hundreds of milliseconds, and blocking on it drops
frames.

solidrt's `compileShader`/`linkProgram`/the fused creates go through a
blocking RPC that stalls both the JS thread and the raster thread - the frame
loop. That is invisible today because compiles happen at startup, before
anything is animating. It stops being invisible for the shader-editor /
live-coding workload that `createShaderMemo`'s error reporting was built for:
exactly the case where a compile happens while the app is rendering, once per
keystroke.

Note the blocking RPC is also what buys the review's item 2 in
"where solidrt beats both" - a bad shader throws on the line that wrote it,
where WebGPU can only report asynchronously. Any async form must not give
that up: the shape would be an additional async entry point, not a change to
the existing one.

## Readback

Both standards refused a synchronous readback too: WebGPU has *only*
`mapAsync`, and WebGL2 grew the PBO + fence pattern, because `glReadPixels`
drains the whole GPU pipeline before returning.

`readTexture` is that stall, deliberately: it is documented as the bake path,
not a rendering path, and for one-shot bakes a stall is fine. What matters is
that the async shape already exists in the surface - `captureSnapshot`
returns a Promise - so if a live readback consumer ever appears (pixel
picking, GPU histograms, per-frame analysis), the precedent is set and the
sync form does not need to grow into it.

Adjacent, already filed: [[capture-pixels-round-trip]] (both capture
consumers only ever wanted pixels, so the texture round-trip doubles the sync
points) and stage 2 of [[angle-cross-context-impeller-textures]]
(non-blocking creates and readbacks). If any of these three is picked up, it
is worth looking at all of them at once - they share the blocking-RPC
boundary.

## Plan (2026-12-09)

### Decision

Add an `Async` twin beside each call that compiles and beside
`readTexture`. A twin takes the same arguments and resolves the same id or
result. The sync forms stay as they are and are not deprecated: they are
the right shape for startup compiles, one-shot bakes and every test that
reads pixels after a render (about 25 test files call `readTexture`), and
they keep gpu-review's rule 2 (a bad shader throws on the line that wrote
it). The async forms are the knob for work that happens while the app is
animating. Nothing needs to go before the freeze except one default:
`createShaderTextureMemo` rebuilds asynchronously (see below), because
that memo exists for live coding and flipping its default later would be
the break.

Prior art agrees on "both forms, suffix `Async`": three.js keeps
`compile` and `readRenderTargetPixels` beside `compileAsync` (over
`KHR_parallel_shader_compile`) and `readRenderTargetPixelsAsync` (PBO plus
fence); Godot 4 keeps `texture_get_data` beside `texture_get_data_async`;
Unity keeps `ReadPixels` beside `AsyncGPUReadback.Request`; WebGPU has
`createRenderPipeline` beside `createRenderPipelineAsync`. Only WebGPU and
Flutter dropped sync readback, both behind a process boundary solidrt does
not have.

### API (flux:gpu, re-exported by @solidrt/core/gpu)

```ts
export function compileShaderAsync(stage: "vertex" | "fragment", source: string, opts?: { header?: boolean }): Promise<ShaderStageId>
export function linkProgramAsync(vertexShader: ShaderStageId, fragmentShader: ShaderStageId, opts?: LabelOption): Promise<ProgramId>
export function createShaderTextureAsync(/* createShaderTexture's arguments */): Promise<TextureId>
export function createPipelineTextureAsync(/* createPipelineTexture's arguments */): Promise<TextureId>
export function createPaintShaderAsync(fragmentSrc: string, opts?: LabelOption): Promise<PaintShaderId>
export function readTextureAsync(id: TextureId): Promise<{ width: number; height: number; data: Uint8Array }>
export let limits: { /* ... */ parallelShaderCompile: boolean }
```

- **Errors.** Everything the UI side can check (an unknown id, a wrong
  stage kind, a float or depth or sampler-only texture, a bad vocabulary
  word, a size over a limit, a buffer range) throws synchronously at the
  call, with the sync form's message under the twin's name. Only what the
  driver decides (the compile or link log, a GPU loss during the job)
  rejects, with the same message the sync form throws. Inside an `async`
  function both arrive as one rejection; at a bare call site the rule 2
  part survives. The web's "a promise-returning call never throws" comes
  from its process boundary, which solidrt does not have.
- **Ordering.** A twin takes its place in the one command order like
  every GPU call. `readTextureAsync` reads the pixels as of its call: a
  `renderTarget`/`copyTexture`/upload issued before is included, one
  issued after is not (the WebGL2 PBO semantics), with the same flush of
  pending runtime-driven renders the sync read does. Only the delivery is
  later.
- **Delivery.** A result arrives at the start of a later frame (the
  `captureSnapshot` route); the job requests that frame when it completes,
  so an idle app is not kept drawing while it waits. Each pending job
  holds the engine `in_flight` ("gpu compile", "gpu readback"), so
  `settle` and the dev server's `/settle` wait for it.
- **No cancel.** GL cannot cancel a compile. A caller that no longer wants
  a result destroys it when it arrives (the memo does this for superseded
  rebuilds).
- **Observable.** `limits.parallelShaderCompile` is true where the driver
  exposes `GL_KHR_parallel_shader_compile`: there the compile runs off
  the raster thread and no frame drops. Where it is false, an async compile
  still frees the JS thread (input and layout run on), but the raster
  thread compiles inline and a frame can drop. The pending jobs also show
  in the `/settle` report by kind.
- **Core.** `compileShaderAsync`, `linkProgramAsync` and `readTextureAsync`
  are re-exported raw, like their sync forms. `createShaderTextureAsync`,
  `createPipelineTextureAsync` and `createPaintShaderAsync` get the same
  owner-scoped wrappers as their sync forms (`autoFree`, `label`): the
  owner is read at the call; if it is disposed before the result arrives,
  the result is destroyed on arrival and the promise rejects
  ("<name>: owner disposed before the compile finished").
- **`createShaderTextureMemo`** gains `compile?: "async" | "sync"`,
  default `"async"`. The initial compile stays sync (it throws at the call
  site, as today). A rebuild (new source, new sampler bindings) runs
  `createShaderTextureAsync`; the current id, size and params stay live
  until it resolves, then the accessor swaps and the old id is destroyed
  (keep-last-good, unchanged). A newer rebuild supersedes an older one in
  flight: the older result is destroyed on arrival, and only the latest
  spec ever becomes current. Size and params changes during a rebuild
  apply to the current id and are replayed onto the new id at the swap.
  `onError` receives the rejection. `"sync"` keeps today's behaviour
  exactly.

### Breaking or additive

Additive, except the memo's default: after a source change the accessor
now updates when the compile lands instead of in the same effect run,
and `onError` is called from a promise. The one in-repo caller
(`packages/3d/examples/scene-post-effect.tsx`) changes only its size and
params, which stay id-stable, so it does not notice. Migration for a
caller that needs the old timing: `compile: "sync"`.

### Engine shape

- **alloy raster thread: a job table.** New `RasterCmd` variants
  (`CompileStageAsync`, `LinkProgramAsync`, `CreateShaderTextureAsync`,
  `CreatePipelineTextureAsync`, `CreatePaintShaderAsync`,
  `ReadTextureAsync`) carry the job's reserved id and a completion sender
  instead of a blocking reply. With the extension the raster thread issues
  `glCompileShader`/`glLinkProgram` and parks the job; without it, it does
  the blocking work at the command and completes at once.
  `window_tap_pending()` in `alloy/src/raster/mod.rs` `run` generalizes to
  "taps or jobs pending", so the existing bounded `recv_timeout` wait
  polls jobs too; each pass checks `get_shader_completion_status` /
  `get_program_completion_status` (glow 0.17 has both) and, for a
  readback, `glClientWaitSync(fence, 0, 0)`.
- **GL split.** `alloy/src/gl/program.rs` `compile_stage` and
  `link_program`, `ShaderProgram::from_stages` (via
  `alloy/src/raster/resources.rs` `link_program`) each split into a
  `begin_*` that issues and a `finish_*` that reads status, the log and
  the reflection. The sync forms call both back to back, so one code path
  serves both. The paint shader's link is anvil's
  (`anvil/src/renderer/exec.rs` `link_program`, reached through
  `create_paint_shader`), so the same split goes through the renderer
  seam. The extension is detected once with the `GpuLimits` query
  (`alloy/src/gpu/limits.rs`, new `parallel_shader_compile`); the thread
  count stays the driver's default (`glMaxShaderCompilerThreadsKHR` is not
  called: a purely internal choice).
- **Readback.** `alloy/src/gl/readback.rs` gains the async read: the
  texture on a temporary framebuffer, `glReadPixels` into a pixel-pack
  buffer of exactly `w * h * 4` bytes (`PACK_ALIGNMENT` 4,
  `PACK_ROW_LENGTH` 0, so RGBA8 rows carry no padding), a fence, then at
  completion `glMapBufferRange` and a copy out in top-to-bottom row
  order. The pack-buffer and fence handling follows `alloy/src/gl/tap.rs`,
  which already does this for window taps; pack buffers are pooled by
  size, an internal bound.
- **alloy UI side.** `alloy/src/context/program.rs` and `capture.rs` get
  the twins: validate as the sync form does, reserve the id at issue
  (bump `next_stage_id` and friends at once; a failed job leaves a gap),
  send, and return. Completions land in a mailbox the raster thread fills
  (it latches the frame request and wakes the loop, as the YUV sink does
  through `frame_wake`); `Context::deliver_gpu_jobs`, called beside
  `deliver_captures`, updates the mirrors (`stage_kinds`,
  `program_uniforms`, `program_attributes`, the texture registry, paint
  uniform tables) and runs each job's UI-thread callback. A pending job
  reports through a `has_pending_gpu_jobs` like `has_pending_captures`.
- **Context loss.** A compile job pending at a loss is issued again on
  the new context from its source (the record `recompile`/`relink`
  already keep). A readback pending at a loss rejects ("GPU context lost
  before the readback finished"): the texture's pixels are gone.
- **flux.** `flux/src/alloy_plugins/gpu.rs` marshals the six twins as
  free fns in the existing binding style. Each takes its `in_flight` hold
  at the call, tracks the reserved id in `created_*` at once (so a reload
  during a job still frees what the job makes) and drops it again on a
  reject. The settle queue generalizes `capture_settle`, drained by the
  existing `tick`. `limits` gains `parallelShaderCompile`.

### Driver register entries that apply (okf/notes/gpu-driver-faults.md)

- ours, sync: on ANGLE over D3D11 a fence reaches the GPU late unless
  flushed; flush right after the readback fence (as `tap.rs` does).
- chromium 409 (flush_before_create_fence, freedreno): flush before the
  fence as well.
- chromium 93 (disable_async_readpixels, Android emulator VMware/Gallium):
  PBO readback is broken there; `readTextureAsync` falls back to the
  inline read at the command, still delivered as a promise.
- chromium 216 / skia pack_parameters_workaround_with_pack_buffer (NVIDIA
  Android): pack state is misapplied with a pack buffer bound; tight rows
  with default pack state avoid it.
- chromium 503 (check_graphics_reset_status_after_readback, Mali): a
  readback cut by a reset delivers unwritten memory; check the reset
  status (`alloy/src/gl/robustness.rs`) before resolving and reject
  instead.
- angle packLastRowSeparately* (Apple, NVIDIA, Mali): triggered by row
  padding; tight RGBA8 rows into an exactly sized buffer do not reach it.
- angle disableNativeParallelCompile: TSAN builds on NVIDIA Linux only;
  does not apply.
- threads, chromium 31: a second context for background compiles is
  unreliable on Android, which is why the plan uses the extension on the
  one context instead.

### Steps

1. alloy: the job table and the bounded poll in `raster/mod.rs`; the
   `begin_*`/`finish_*` split in `gl/program.rs` and
   `raster/resources.rs`; `GpuLimits::parallel_shader_compile`;
   `CompileStageAsync` and `LinkProgramAsync`; the mailbox and
   `deliver_gpu_jobs` in `context/`; a hidden test seam that forces the
   inline path.
2. flux + types: `compileShaderAsync`, `linkProgramAsync`,
   `limits.parallelShaderCompile` in `alloy_plugins/gpu.rs` and
   `packages/flux-types/gui/gpu.d.ts`; core re-exports in
   `packages/core/src/gpu.ts`.
3. Readback: `gl/readback.rs` async read, `ReadTextureAsync`,
   `readTextureAsync` through flux, types and core. Point the sync
   `readTexture` doc at it for live readback.
4. Fused twins: `createShaderTextureAsync` and
   `createPipelineTextureAsync` (alloy `create_*_texture` split), with
   the core owner-scoped wrappers.
5. `createShaderTextureMemo`: the `compile` option and the async rebuild.
   This is the step the freeze waits for.
6. `createPaintShaderAsync`: the anvil link split behind the renderer
   seam, then alloy, flux, types, core.

Size: medium. About 600 to 800 lines of Rust over alloy, anvil and flux,
150 of types and core, the memo rewrite, and the tests below.

### Tests

- `alloy/tests/gpu_async_jobs.rs` (GL test, `harness = false`): compile,
  link and read jobs complete with and without the extension (the seam
  forces the inline path, so CI covers both whatever Mesa exposes); a bad
  source completes with the sync form's message; a readback issued before
  a render does not see it, one issued after does.
- `packages/core/tests/gpu-async.test.tsx` (headless client):
  `compileShaderAsync` + `linkProgramAsync` feed `createRenderPipeline`;
  a rejection carries the sync message; validation throws synchronously;
  `readTextureAsync` after `renderTarget` equals `readTexture`; `settle`
  waits for a pending job; a reload during a job leaves no leaked id in
  the resource inventory; owner disposal destroys a late fused result.
- `packages/core/tests/shader-memo.test.tsx`: a source change keeps the
  old id until the rebuild lands; two quick changes end on the latest
  source and destroy the superseded result; a bad source calls `onError`
  and keeps the last good id; `compile: "sync"` swaps in the same effect.

### Docs

- `packages/flux-types/gui/gpu.d.ts`: each twin, the error and ordering
  rule once in the header comment, `limits.parallelShaderCompile`.
- `packages/core/src/gpu.ts`: the raw-layer and readback comment blocks,
  the memo doc (the `compile` option, the async swap).
- `packages/core/docs/gpu.md`: "Readback" names `readTextureAsync` for
  live reads; the raw layer list names the twins. `packages/core/docs/shaders.md`:
  live coding uses the memo's async rebuild.
- `packages/core/agents/performance.md`: compiles while animating use the
  async twins; check `limits.parallelShaderCompile` before promising no
  dropped frame.
- `okf/notes/gpu-driver-faults.md` paths list: `KHR_parallel_shader_compile`
  under shader, the readback fence under sync.

### Rejected

- **Make the existing calls async.** Breaks every caller and throws away
  rule 2 for the startup and bake cases that do not need async at all.
- **Deprecate the sync forms.** Their stall is the right trade at startup
  and for tests that read after a render; three.js, Godot and Unity keep
  both for the same reason.
- **An `{ async: true }` option.** One function with two return types
  reads badly at the call site and types worse than a twin.
- **One `createProgramAsync(sources)` instead of compile + link twins.**
  Saves one frame of latency on the raw path but adds a third program
  concept beside GL's stage/program model; the fused twins already give
  the one-call form. Revisit with the mid-level program shorthand in
  [gpu-fused-create-refactor](gpu-fused-create-refactor.md).
- **A second GL context compiling on a worker.** Breaks the one-context
  rule of the raster thread and is unreliable on Android (chromium 31).
- **Return the id at once and make it usable while pending.** Every
  consumer (`createRenderPipeline`, targets, `<shader>`) would need a
  pending state; the promise keeps "an id is always ready".
- **Reject on validation errors too (the web convention).** Moves a
  mistake the UI side knows at the call into a later rejection, which is
  what rule 2 is against.
- **An `AbortSignal`.** GL cannot cancel a compile; destroying a late
  result is the whole of it.

### Open questions for the maintainer

1. The memo default: `"async"` (recommended, its purpose is live coding)
   means step 5, and so steps 1, 2 and 4 under it, land before the
   freeze. The alternative is to ship the memo with `"sync"` as default
   and the knob after the freeze, keeping the per-keystroke hitch as the
   default behaviour.
2. `createPaintShaderAsync` needs the anvil link split. Keep it in this
   item (recommended: a `<shader>` element is the likeliest live-coding
   target), or drop it until a caller asks.
