---
title: Refactor the fused creates over the raw shading layer
description: Planned 2026-12-09 for the freeze - one fragment-program shorthand (compileFragmentProgram, the fragment contract with the runtime vertex stage, usable as window/view shader and under createShaderTarget), the fused creates kept as single engine calls defined as exactly that raw spelling (the fragment-kind target path retires), and an explicit header option on every compile entry instead of the #version sniff (breaking for complete sources on the fused creates). Names and iTime were resolved 2026-07-31.
created: 2026-07-27
completed: 2026-12-10
---

# Refactor the fused creates over the raw shading layer

The raw layer landed 2026-07-27: `compileShader(stage, source, { header? })`,
`linkProgram(vs, fs)`, `createShaderTarget(program, w, h, opts)`,
`destroyShader`, `destroyProgram`. The fused creates were deliberately left
as-is (decided 2026-07-27): they predate the split, compile+link inside
`ShaderTexture::new`/`new_pipeline`, and carry the conditional preamble
("inject unless the source starts with #version") that the raw layer replaced
with an explicit `header` opt-in.

## Resolved 2026-07-31: the names and iTime

Both naming findings from [gpu-review](../notes/gpu-review.md) landed as
one hard rename (no aliases, no compat, matching the setDrawCount -> setDraw
precedent):

- `createShader` -> **`createShaderTexture`**, `createPipeline` ->
  **`createPipelineTexture`** - the names the engine already used internally
  (`Context::create_shader_texture`, `create_pipeline_texture`), saying what
  comes back. `createShaderMemo` -> **`createShaderTextureMemo`** for the
  same reason. `createShaderTarget` keeps its name: a target IS the retained
  object, and gpu-review praised that collapse.
- **`iTime` is gone from all three preambles**, not filled and not declared.
  The rule that replaced it: **the preamble declares exactly what the runtime
  provides** (version, precision, `vUV` on the fragment path, `fragColor`,
  `iResolution`); anything app-driven is the source's own declaration, driven
  through params like any other uniform, so forgetting to drive it is a
  compile error instead of a silent t=0. An auto-filled iTime was considered
  and rejected: under the pull-based dirty model it would make every
  iTime-reading target a hidden per-frame pass - 0.5-0.7 ms each on TV-class
  hardware (see the gpu-review verification section). An opt-in declare flag
  was rejected too: it buys one GLSL line and keeps the trap. The Shadertoy
  complete-source dialect is unaffected (nothing was ever injected there).
  Examples now drive `uTime`, their own declaration.

Touched: alloy gpu/program.rs preambles, flux plugin exports + error strings,
flux-types, core gpu.ts, packages/core/docs/reference/gpu.md,
both AGENTS.md files, all GPU
examples, gpu_split.rs.

## Still to look into

- **Make the fused paths compositions of the raw layer.** Engine-side this is
  mostly done (`new`/`new_pipeline` are already thin wrappers over
  `from_fragment_program`/`from_pipeline_program`); the JS-visible question
  is whether `createShaderTexture`/`createPipelineTexture` should literally
  be compile + link + target over registered ids (visible in gpu resources,
  uniform destruction semantics) instead of an anonymous program dying with
  its target.
- **The conditional preamble.** The raw layer made the header explicit; the
  fused paths still sniff for `#version`. Aligning them (an explicit
  `header`/`raw` option, defaulting to the current behavior) would leave one
  preamble story instead of two. (What the preamble contains is now settled -
  see above - this is only about how a source opts in or out.)
- **A mid-level program shorthand.** The window effect
  (okf/plans/root-layer-effects.md stage 2) wants a one-liner for "fragment
  program over the standard fullscreen vertex stage". Raw spelling is ~5
  lines incl. writing the covering triangle. Whether that deserves a
  shorthand (a `compileProgram(fragmentSrc)`-style convenience, or a core
  helper) and what it is named was deferred when the raw layer was chosen
  over the earlier mid-level `compileShader(fragmentSrc)` draft.
- **`createShaderTextureMemo`** composes over `createShaderTexture` today; if
  specs get a program handle field, the memo's rebuild rule ("new source =
  new id") changes shape.

The fragment-kind program (fullscreen triangle draw path, no mesh state) is
currently only reachable through fused `createShaderTexture`; every
raw-linked program is pipeline-kind. A shorthand that produces fragment-kind
handles would make the two kinds symmetric across layers.

## Plan (2026-12-09, for the API freeze)

### What the code says today

- Three compile rules live side by side. `compileShader` takes an explicit
  `header` (default false, stage header without `vUV`). The fused creates
  sniff: `with_preamble` in `alloy/src/gl/program.rs` injects unless
  `src.trim_start().starts_with("#version")`. `createPaintShader` always
  injects and refuses a `#version` line, tested in
  `anvil/src/renderer/exec.rs` `paint_fragment_source` as
  `lines().any(..starts_with("#version"))`. Its comment says "the same test
  alloy's preamble injection makes"; it is not: a source opening with a
  comment line and then `#version 300 es` is refused by anvil and gets the
  preamble injected in front of its `#version` by alloy (a compile error
  pointing at the injected text).
- The fragment contract (`vUV` 0..1 top-left over the output, `iResolution`,
  `fragColor`, the runtime's covering-triangle vertex stage) is reachable
  only through `createShaderTexture` (fragment-kind `ShaderProgram`,
  `ShaderTexture::from_fragment_program`) and `createPaintShader`. Every
  raw-linked program is pipeline-kind, so a window or view shader, a manual
  feedback pass, or N targets over one compile all re-type the
  covering-triangle vertex stage: ten files carry
  `(gl_VertexID << 1) & 2` (the core window/view examples, `gpu-raw-program`,
  3d `environment.ts` and `material.ts`, trails, a 2d test). 3d's bloom
  (`packages/3d/src/resolve.ts`) compiles `BLOOM_BLUR` once per blur pass
  through `createShaderTexture` because there is no shared-compile route for
  a fragment body.
- `createShaderTexture` exposes no target options (`render`, `loadOp`,
  `clearColor`), so any stateful fullscreen pass drops to the raw layer and
  its hand-written vertex stage.
- An attributeless, unindexed draw defaults `vertexCount` to 0
  (`resolve_draw_range`, `alloy/src/gpu/vocab.rs`): draws nothing. The
  window and view passes default to 3.
- The window pass draws into FBO 0, which is y-up; every other output is
  y-down per the pixel contract. A raw window program flips `vUV` itself
  (`window-shader.tsx`), a view program does not (`view-shader.tsx`).

### Decision

**1. One shorthand: `compileFragmentProgram`.** In `flux:gpu`, re-exported
as-is from `@solidrt/core/gpu` beside `compileShader`/`linkProgram` (raw
layer: no reactive wrapper, the app owns the handle):

```ts
export function compileFragmentProgram(
  fragmentSrc: string,
  opts?: { header?: boolean } & LabelOption,
): ProgramId
```

It compiles `fragmentSrc` under the fragment contract and links it with the
runtime's covering-triangle vertex stage. Compile and link errors throw here.
The result is an ordinary `ProgramId`: freed with `destroyProgram`, listed
in the inventory like any linked program, accepted by `createRenderPipeline`
(attributeless: no `buffers`), by `<window shader>` and by `<view shader>`.
No new id space and no new program kind visible to JS. `vUV` is 0..1 with a
top-left origin over the output at every use site, the window included: the
runtime's vertex stage reads an internal orientation uniform that only the
window pass sets (hidden from the params table, never app-writable). A raw
window program keeps flipping by itself, as documented today. The same body
runs unchanged in `createShaderTexture`, `createPaintShader` and here: one
fragment contract, three uses.

```ts
let warp = compileFragmentProgram(WARP, { label: "warp" })
<window shader={{ program: warp, params: { uAmount: amount() } }} />

let blur = createRenderPipeline(compileFragmentProgram(BLUR))
let a = createShaderTarget(blur, w, h, { uDir: [1, 0] }, { textures: { uSource: src } })
let b = createShaderTarget(blur, w, h, { uDir: [0, 1] }, { textures: { uSource: a } })
```

**2. The attributeless default draw is the covering triangle.** An
unindexed draw over a pipeline with no buffers defaults `vertexCount` to 3
(was 0) on `createShaderTarget`, `addDraw` and `createPipelineTexture`, the
same default the window and view passes have. Knob: `vertexCount`, as
before. Observable: the inventory's `drawCount`. Not breaking in practice:
the old default drew nothing.

**3. The fused creates stay single engine calls, defined as the raw
spelling.** `createShaderTexture(src, w, h, params, opts)` is exactly
`createShaderTarget(createRenderPipeline(compileFragmentProgram(src,
{ header })), w, h, params, opts)` with the program and pipeline owned by
the target. `createPipelineTexture` is exactly `compileShader` x2 +
`linkProgram` + `createRenderPipeline` + `createShaderTarget`, same
ownership. They are composed inside alloy, in one RPC, not in JS: one
blocking round trip instead of three or four, atomic failure (nothing
registered when a step throws), and no registered ids the app never named.
The observable is unchanged: a fused target reports `programId: null`
("owns its program alone"). The fragment-kind target path
(`ShaderTexture::new`/`from_fragment_program`, inventory kind `"fragment"`)
retires: one draw path for every fullscreen pass. The opts of
`createShaderTexture` do not grow; a stateful or shared fullscreen pass
uses the shorthand plus `createShaderTarget`. To keep the fused opts from
drifting from the split ones, `flux-types` names the two halves
(`RenderPipelineOptions`, `ShaderTargetOptions`) and `createPipelineTexture`'s
opts become their intersection (with `buffers` carrying `buffer`), instead of
a third hand-copied bag.

**4. `createShaderTextureMemo` keeps a source-driven spec.** `ShaderSpec`
gets no program-handle field: the memo exists for sources that change (an
editor, live coding, the `onError` keep-last-good path); a program handle
already composes with `createShaderTarget` and an ordinary memo. `ShaderSpec`
gains `header?: boolean`, a change of which rebuilds like a source change.

**5. One preamble rule: the call states it, the source is never sniffed.**
Every compile entry takes `header?: boolean`:

| Entry | Default | Header text |
| --- | --- | --- |
| `compileShader` | false | stage header (no `vUV`) |
| `compileFragmentProgram` | true | fragment contract (`vUV`) |
| `createShaderTexture`, `ShaderSpec` | true | fragment contract |
| `createPipelineTexture` (both stages) | true | stage headers |
| `createPaintShader` | always (no option) | anvil's paint header |

`header: true` prepends the entry's header; a source whose first directive
(after blank and comment lines, the GLSL rule) is `#version` throws at the
call: "this source has its own #version line: pass header: false". `header:
false` compiles as written; a source without `#version` throws: "a complete
source starts with #version 300 es, or pass header: true". The defaults
differ by who owns the vertex stage, and the rule does not. The two header
texts stay two, by contract: with the runtime's vertex stage the header
declares `vUV`, with yours it does not. The "first directive" check is one
function in alloy and one in anvil (anvil depends on nothing of ours),
pinned to the same case table by a test on each side.

The rule holds above core too. `packages/3d/src/material.ts` has a third
sniff, in JS (`needsHeader`, a `trimStart().startsWith("#version")` that
"mirrors the engine's own preamble rule"), behind `shaderMaterialClass`
and the scene's resolve. It goes: `ShaderMaterialClassOptions` and
`ResolveOptions` (the resolve's object form) gain `header?: boolean` (default true,
one flag for both stages of a material class, as on
`createPipelineTexture`), forwarded to the compile entry, so the two
mismatch errors come from the engine. 2d's `shaderMaterialClass` never
sniffed (always `header: true`); only its doc wording changes.

**Breaking vs additive.** Additive: `compileFragmentProgram`, `header` on
the fused creates and `ShaderSpec`, the named option types, the
`vertexCount` default. Breaking: a complete (`#version`) source passed to
`createShaderTexture`, `createPipelineTexture` or the memo now needs
`header: false`, and throws with that fix-it otherwise. In the repo that is
one call (`RAW_FRAGMENT` in `packages/core/examples/gpu-shader.tsx`). The
same break in @solidrt/3d: a complete source passed to `shaderMaterialClass`
or as a resolve needs `header: false` (no caller in the repo). Dev
tooling: the inventory kind `"fragment"` goes away (`"pipeline"` with
`programId: null`). Also breaking: `compileShader` with `header: false`
(its default) now throws on a source without `#version` (it compiled as
GLSL ES 1.00 before); no caller in the repo.

### Rejected

- **Fused creates as a JS composition in core** over registered ids. Three
  or four blocking RPCs per create (the memo rebuilds through it), partial
  failure to unwind, and inventory entries nobody named. The engine already
  composes; the item's question was the JS-visible shape, and the answer is
  "the documented raw spelling, owned by the target".
- **Dropping the fused creates from `flux:gpu`** (core-only sugar). Saves no
  engine code once alloy composes them, and moves the one-RPC path behind
  three.
- **Keep the sniff as the default, add `header` as an override** (the
  item's first suggestion). Leaves two rules, keeps the alloy/anvil sniff
  disagreement, and contradicts the raw layer's "never sniffed" decision. A
  header that the call states reads the same in every entry.
- **Sniff everywhere** (drop `compileShader`'s flag). Breaks 34 call sites
  to remove an explicit knob.
- **A fragment-kind `ProgramId` or a new id space** for the shorthand. Every
  consumer (pipeline, window, view) already takes an attributeless
  pipeline-kind program; a second kind would be a distinction with no use.
- **Returning a `RenderPipelineId` from the shorthand.** The window and view
  props take a program; `createRenderPipeline(program)` is one call.
- **Growing `createShaderTexture` opts with `render`/`loadOp`/`clearColor`.**
  The shorthand plus `createShaderTarget` gives all of them without a second
  copy of the target opts.
- **Fixing the window pass to y-down for raw programs.** Only possible with a
  flip pass (a window-sized blit per frame) or by rewriting the app's vertex
  stage; the shorthand's runtime-owned vertex stage covers it for the common
  case.

### Steps

1. **Header rule (alloy, anvil).** `alloy/src/gl/program.rs`: replace
   `with_preamble` with `apply_header(src, preamble, header) ->
   Result<String, String>` and a `first_directive_is_version(src)` helper;
   `compile_stage`, `ShaderProgram::new_fragment` and `new_pipeline` take
   `header: bool`. `anvil/src/renderer/exec.rs` `paint_fragment_source`: the
   same first-directive test (fix its comment). Unit tests: a new
   `alloy/src/tests/program.rs` and an anvil test (`anvil/src/tests/`),
   same cases (leading comment, leading blank lines, `#version`
   in a comment, no `#version`).
2. **The shorthand (alloy).** `VERTEX_SRC` gains the internal orientation
   uniform; `new_fragment` links pipeline-kind (attributeless, a
   `runtime_vertex` flag on `ShaderProgram`). New
   `RasterCmd::CompileFragmentProgram` (`alloy/src/raster/cmd.rs`,
   `raster/mod.rs`) registering into the program registry;
   `Context::compile_fragment_program(source, header, label)` in
   `alloy/src/context/program.rs` (the engine carries the JS name, as the
   2026-07-31 renames settled). The window pass
   (`alloy/src/raster/compose.rs` / `gl/pass.rs`) sets the orientation
   uniform for a `runtime_vertex` program; the view and target passes leave
   it 0.
3. **The default draw.** `resolve_draw_range` in `alloy/src/gpu/vocab.rs`:
   `None` fetch with no index -> 3. Update the `DrawRange` doc.
4. **Fused creates over the split path (alloy).** `create_shader_texture`
   (context `target.rs` and its raster handler) builds the program via step
   2, a default `PipelineDesc`, and the `create_shader_target` constructor;
   `create_pipeline_texture` takes `header`. Delete
   `ShaderTexture::new`/`from_fragment_program` and the `"fragment"` kind in
   `alloy/src/gpu/resources.rs`; check `packages/cli/src/mcp/main.ts` and
   `agents/debugging.md` for the kind string. Context loss: the
   `runtime_vertex` program relinks from `ProgramSources` like any other
   (`alloy/src/tests/context_loss.rs`).
5. **flux.** `flux/src/alloy_plugins/gpu.rs`: export
   `compileFragmentProgram`; parse `header` on `createShaderTexture` and
   `createPipelineTexture`; error prefixes per call.
6. **Types and core.** `packages/flux-types/gui/gpu.d.ts`: the new
   function, `header` on both fused creates, `RenderPipelineOptions` and
   `ShaderTargetOptions` with `createRenderPipeline`, `createShaderTarget`
   and `createPipelineTexture` typed from them, the preamble paragraphs
   rewritten to the one rule. `packages/core/src/gpu.ts`: re-export
   `compileFragmentProgram`, `header` on the fused wrappers and
   `ShaderSpec` (memo rebuild on change), the docs for the fused creates
   stated as their raw spelling. `packages/core/src/types.d.ts`:
   `WindowShaderProps`/`ViewShaderProps.program` from `linkProgram` or
   `compileFragmentProgram`, the window flip note scoped to raw programs.
7. **Callers.** `gpu-shader.tsx` (`RAW_FRAGMENT` gets `header: false`; the
   two-dialect comment becomes the one rule); `window-shader.tsx`,
   `window-shader-history.tsx`, `view-shader.tsx`, `view-shader-history.tsx`
   and `examples/trails` move to the shorthand; `gpu-raw-program.tsx` stays
   the raw showcase; 3d `resolve.ts` bloom shares one program per fragment
   across its passes; 3d `environment.ts` `FACE_VERTEX` and `material.ts`
   `RESOLVE_VERTEX` move where they are plain covering triangles
   (`BACKGROUND_VERTEX` keeps its ray varying). 3d `material.ts`:
   `needsHeader` is deleted; `shaderMaterialClass` passes `opts.header ??
   true` to both `compileShader` calls; `resolvePipeline` takes `header`
   and becomes `compileFragmentProgram(header ? resolveFragment(fragment)
   : fragment, { header, label })` (the fragment contract header is the
   text of `RESOLVE_FRAGMENT_PREAMBLE`, which goes). `header` on
   `ShaderMaterialClassOptions` and on `ResolveOptions`, the object form
   of the resolve input (`packages/3d/src/resolve.ts`); the "no `#version` line means the
   standard preamble" doc lines in 3d `scene.ts`, `material.ts`,
   `agents/materials.md`, `agents/environment.md` and 2d `material.ts`
   restated as the one rule.
8. **Docs.** `packages/core/docs/gpu.md` ("Three layers": the shorthand
   under Raw, the fused creates as its one-call spelling; the header table);
   `packages/core/docs/shaders.md` (window and view programs may come from
   `compileFragmentProgram`; the fragment contract stated once and shared);
   `packages/core/agents/painting.md`, `agents/performance.md`; the scaffold
   `packages/cli/src/init/scaffold/AGENTS.md` if it names the dialects. STE
   for `docs/`.

### Tests

- alloy GL test (`alloy/tests/`): `createShaderTexture` pixel-matches the
  shorthand + `createRenderPipeline` + `createShaderTarget` (defaults
  `vertexCount` 3); a complete source with `header: false` with
  `vec3 iResolution` still fills `(w, h, 1)`.
- alloy GL test: a window shader from `compileFragmentProgram` presents
  upright (an asymmetric source, read back through the capture path); a view
  shader from it matches the raw spelling.
- core app test (a new `packages/core/tests/gpu-fragment-program.test.tsx`
  on the headless client; flux's own tests have no GPU):
  `compileFragmentProgram` returns a program listed in the inventory;
  `header` mismatch messages in both directions on every entry; fused
  targets report `programId: null`; `createShaderTextureMemo` rebuilds on a
  `header` change and keeps the id on a size change.
- The existing `alloy/tests/shader_uniforms.rs`, `paint_shader.rs`,
  `depth_texture.rs`, `target_damage.rs` and `src/tests/context_loss.rs`
  run unchanged over the new fused path.

Size: medium. Alloy carries most of it (program, raster command, fused
path consolidation, window orientation), then one flux export, types, and a
mechanical pass over about a dozen examples and three docs.

### Decided (2026-12-09)

- **The name: `compileFragmentProgram`.** `compileProgram` beside
  `compileShader(stage, ..)` and `linkProgram(vs, fs)` reads as the general
  two-stage compile and would take that name from it; the long name says
  the input is one fragment stage and the output a program. The engine
  names follow it (step 2).
- **The break: `header` is explicit, the sniff goes.** For any source only
  one `header` value can compile, so the break is a throw at the create
  with the fix in the message, never a silent change. It leaves one rule
  on every entry: `compileShader` and `createPaintShader` already behave
  this way, and sniffing at the fused creates only keeps two rules, while
  sniffing at `compileShader` too would inject text at the lowest layer.
  The 3d package's own JS sniff follows the same rule (decision 5,
  step 7).
