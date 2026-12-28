# Performance model (JS is the slow lane)

Read this before writing any per-frame code, any animation, or anything that
writes properties in a loop.

The JS engine is interpreted and every property write crosses an FFI boundary
into the runtime, so per-frame JS work is the expensive path while GPU work is
nearly free. That holds on desktop and on current mobile hardware; "Where GPU
work stops being free" below is where it does not. The design answer is not
"write less JS" but "keep JS off the per-frame path": the platform animates
(transitions), caches (repaint boundaries), shades (GPU) and computes
(isolates, wasm) natively, and JS stays the coordinator that sets targets.
Rules, in order of leverage:

1. Motion between states (position, size, opacity, transform components,
   solid colors, enter/exit) belongs in a native transition, never in
   per-frame JS. Declare `transition` on the element and keep writing
   targets the ordinary way; the runtime interpolates every frame on the
   Rust side, so JS runs only when a target changes and the running
   animation costs no JS and no property writes per frame, however many
   elements move. Flat spec, ms durations, kind inferred:
   `{ duration }` / `{ duration, bounce }` is a spring (the default kind;
   springs carry velocity, so a retarget mid-flight stays continuous -
   use them for anything interactive), `{ duration, curve }` is a tween
   (`linear | ease | ease-in | ease-out | ease-in-out` or a cubic-bezier
   array; tweens restart from the current value on retarget, CSS
   semantics). A write of the value a property already moves to starts
   nothing again. Keys are the animatable property names (the
   TransitionPropName set: opacity, transform components, color, shadow,
   and x/y/w/h on the detached primitives), `all` as catch-all, and
   `layout`: a layout property (width, height, padding, flex, order)
   never takes an entry of its own; whatever layout does to the
   element's box animates through `layout`, which slides it from its
   painted box to its new one. A string
   is shorthand (`transition="300ms ease-out"`); `delay` holds each
   write, `from` animates the first attach in (enter), `exit` animates
   removal out before the node frees, `stagger` on a parent cascades its
   children's enters/exits, and `onTransitionEnd` fires per settled
   property. The initial value never animates without `from`; a write to
   a property without a transition snaps, as always. A JS tween loop or
   animation library pushing interpolated values through signals pays the
   whole write path per element per frame - port it to this.
2. Continuous effects (snow, particles, animated backgrounds) belong in a
   fragment shader: ``createPaintShader(glsl`...`)`` (both from
   @solidrt/core/gpu; every inline source takes the tag) + `<shader
   params={{ uTime }}>` draws the program straight into the frame at the
   element's box, with no texture and no extra pass; createShaderTexture +
   `<texture params={{ uTime }}>` is the same program rendered to a texture
   first, for when something else samples the output (the shader declares
   `uniform float uTime;` itself - the header declares only what the
   runtime fills). The whole effect then
   costs one setProperty per frame - the uTime write - regardless of visual
   complexity. Shader output
   must be premultiplied alpha (white flakes are `vec4(vec3(a), a)`);
   straight alpha (`vec4(1,1,1,a)`) composites as opaque white. A complete
   source (one that starts with `#version 300 es`) passes `header: false` to
   createShaderTexture and is compiled exactly as written - no header is
   prepended, though the runtime's vertex stage still supplies `vUV` - so a
   shader ported from elsewhere keeps its own uniform names without dropping
   to compileShader/linkProgram. The source is never sniffed: the wrong
   `header` throws with the fix in the message. Params drive any uniform type: a number
   fills a `float`/`int` scalar, a flat number array fills `vec2`/`vec3`/
   `vec4` (2/3/4 numbers) or `mat4` (16, column-major), dispatched by the
   shader's own declaration - a ported shader's `vec2 uCenter` or
   `vec3 iResolution` needs no splitting into scalars. To combine several
   GPU passes, stack `<texture>` elements and set `blendMode` (e.g. a base
   pass plus an additive `blendMode="plus"` pass) rather than writing a
   compositing shader. Within one pipeline draw, createPipelineTexture's
   `blend: "add"` accumulates overlapping geometry additively (soft point
   splats, glow) - pair it with `depthWrite: false` when depth-tested;
   neither option implies the other. A pipeline's own vertex stage writes
   into a y-down clip space: `gl_Position` y = -1 is the top row of the
   target and +1 the bottom, so camera-up geometry must negate y (or fold
   the flip into its projection) or it draws upside down. Sampling is a
   create-time option on every texture: `{ filter: "nearest" }` for
   hard-pixel upscaling (render a small target, display it big - the
   retro/pixel-art path), `{ wrap: "repeat" }` to tile outside 0..1 in
   shaders, and `{ mipmap: true }` wherever a shader samples the texture
   smaller than it is (a 3d surface receding into the distance, a target
   read at a fraction of its size): without a mip chain minification skips
   texels and aliases. The chain is regenerated by the runtime after every
   upload and every target render, nothing to schedule, but it is one GPU
   pass each time, so a per-frame texture pays it per frame. Add
   `anisotropy: 8` (any level; the device clamps) beside `mipmap: true` on a
   tiled surface seen at a grazing angle - a road or floor receding to the
   horizon - where trilinear alone smears the far half into the mip its
   long axis chose; it does nothing without the chain. The defaults
   are linear, clamp, no mips and anisotropy 1; the choice is fixed at creation (a change
   means a new id) and applies both on screen and to shaders sampling the
   texture, except that the `<texture>` display draw samples the full-size
   level only, so mips never help a texture merely shown smaller.
   A compile while the app animates (a shader editor, live coding, a
   shader picked at runtime) uses the async twins (compileShaderAsync,
   compileFragmentProgramAsync, createShaderTextureAsync,
   createPaintShaderAsync, ...; createShaderTextureMemo rebuilds through
   them by default): the sync forms stall the render thread and the app's
   thread for the whole compile, tens to hundreds of milliseconds. Check
   `limits.parallelShaderCompile` before promising no dropped frame: where
   it is false the app's thread stays free but the render thread still
   compiles inline. A per-frame readback is readTextureAsync, never
   readTexture, which waits for the GPU to drain.
3. Reduce setProperty calls wherever possible: one path string rebuilt per
   frame beats N elements with N animated positions; a shader beats the path
   string. get_stats' setPropsPerFrame is the counter to watch. Compiled JSX
   attribute expressions diff before writing, so a per-frame expression that
   returns an unchanged value costs no property write - setPropsPerFrame
   counts values that actually changed, not expressions re-run.
4. Never leave onFrame registered while nothing animates: a pending onFrame
   is a standing frame request, so the runtime renders and presents every
   vsync even when the callback body does nothing - an invisible 60fps GPU
   burn that also drags the OS compositor along with it. Tweens and
   springs need no pump at all - that is rule 1, and the runtime requests
   frames only while tracks run. For genuinely procedural per-frame motion,
   use a self-rechaining one-shot requestAnimationFrame that stops
   re-requesting when its work list empties. A loop that should run only
   while a condition holds is an effect returning it:
   `createEffect(() => active(), on => { if (!on) return; return onFrame(...) })`
   - the apply phase has no owner, so onFrame registers nothing there and
   the returned cleanup is the handle the effect disposes. A loop that
   follows time but changes the picture only now and then (a clip stepping
   at 8 fps, a clock face) registers with `onFrame(fn, { demand: false })`:
   it is called on every frame the runtime runs, requests none itself, and
   the app presents only when the body writes something. `frameTime()`
   reads the current frame's tick with no callback at all, and
   `requestFrame()` asks for one more frame with no callback either, for
   work deferred to the next frame that no write of this one stands for.
5. repaintBoundary works like Flutter's: transforms and opacity on the
   boundary node itself (or any ancestor) are hoisted out of the cache and
   applied at composite time, so animating x/y/scale/rotate/opacity of a
   boundary does NOT re-raster it (verified by A/B measurement - the damage
   system classifies these as Compose and keeps the node's own cache).
   Scale keeps the cache too, with one rule for crispness. Under a scale
   animation on the boundary or any ancestor, written from JS every frame
   or run by a transition, the cached raster is composited stretched while
   the scale moves. It is re-made in flight only once the scale has moved
   past a ratio of 1.5 from the scale it was rasterized at, and once when
   the scale comes to rest at a new value, so the content ends sharp at
   the resting size. Every snapshot boundary re-rasterizes at rest at a new
   scale, with or without text; a recording boundary re-records for scale
   only when it holds text or strokes. A scale transition with a known end
   rasters once for that end as it starts; a press scale that returns to
   its value never re-rasters. So the cost of a zoom is each snapshot's
   content rasterized once per crossing of the 1.5 ratio and once at rest,
   and heavy content inside many snapshots (hundreds of texts per tile) is
   what makes a zoom expensive. Snapshots under one ancestor scale cross
   and rest together, so the runtime spreads their re-rasters over frames:
   each frame re-rasters at least one, and as many as fit a small time
   budget (4 ms; `setSnapshotRasterBudget(ms | null)` changes it: `0` is
   one per frame, `Infinity` no budget, `null` the 4 ms again, see
   agents/runtime-policies.md), the most stretched first; the others stay
   stretched and follow in the next frames, so a tile can be soft for a few
   frames after a fast zoom (get_stats' snapshotsDeferred counts them). A
   first raster and a raster for changed content are never deferred. One
   re-raster per frame happens whatever it costs, so a zoom over many tiles
   that each take longer than a frame to raster runs below the display rate
   while they are re-made.
   A relayout that only moves a boundary (a sibling above it grew, an item
   inserted above a list of boundary cards) keeps its cache: it is reused
   at the new place (a snapshot re-rasters once if the move rounds its box
   to another device pixel). A change of its size re-makes it, and so does
   a write to the node's own `left`/`top`: layout props are not for
   animation, so move a node every frame with `x`/`y`.
   What DOES invalidate the cache is any paint or content change inside the
   subtree - colors, path data, text, a Show toggling - so drive animation
   with transforms and keep the cached content itself static. Off a boundary,
   `opacity` on a view is NOT cheap: it wraps the subtree in a compositing
   layer (save_layer) for as long as it is below 1. To fade a single
   primitive, put the alpha in its `color` (`rgba(...)`) - paint alpha is
   free; reserve view `opacity` for fading a genuine group as a whole. A
   `backdropFilter` panel inside a fading group is re-filtered against the
   window ahead of the group each frame of the fade (the glass keeps its
   blur; get_stats' backdropsPrepainted counts them), one extra backdrop
   capture per panel while the opacity is below 1.
   Placement rule for animation-heavy screens: a boundary around a node
   that animates its own paint (a moving d-*, a changing color) is useless
   - its interior is damaged every frame, so the cache never survives. The
   win is a boundary around the static bulk NEXT TO the animators: the
   frame then re-records only the moving nodes and replays the fenced
   content as one cached draw, an order-of-magnitude cut when static
   content dominates the node count. get_stats' nodesPainted shows exactly
   what the paint walk still enters. The exception where a boundary on the
   animator itself pays is transform/opacity animation of the boundary
   node - the hoisting described above.
   Switching the mode is cheap, so a boundary can follow its content.
   Snapshot, off, snapshot with nothing changed inside reuses the texture;
   a change inside while off re-renders once at the switch back, into the
   same storage when the box and scale are unchanged. An off boundary keeps
   its texture for 120 painted frames (about two seconds), then releases
   it. So turn a boundary off (`repaintBoundary={false}`) while its content
   is live - content that changes every frame re-rasterizes a snapshot
   every frame, which costs more than no boundary - and back to "snapshot"
   when it is static.
   Freeze for a gesture over live content (a zoomed-out overview of live
   tiles, a page transition, a heavy card dragged by `x`/`y`): `freeze` on
   a `repaintBoundary="snapshot"` view holds the snapshot's picture while
   the subtree keeps changing, at any scale or box (stretched, never
   re-rastered). The picture is taken at the view's first snapshot
   paint after the write (the state at the end of that frame's writes).
   Writes inside then cost no paint: measured, frozen tiles with a write
   inside every tile every frame cost what a plain translate costs.
   `freeze={false}` repaints that view once when its subtree changed while
   frozen, and nothing otherwise; when the scale or the box moved during
   the freeze, the rules above re-raster it. A frozen picture keeps the
   density it was taken at, so after a zoom, unfreeze and freeze again to
   make it sharp. The live-tile pattern combines the switch and the
   freeze: `repaintBoundary={live() ? false : "snapshot"} freeze={!live()}`.
   Traps: taps still go to the live targets inside, which need not match
   the picture (`pointerEvents="all"` on the frozen view catches them as
   one target, `"none"` passes them through); hover is not re-evaluated
   for motion inside until the pointer moves; a node mounted while frozen
   is not painted until the unfreeze, so a transition written on it snaps;
   a freeze over content that was live pays a raster at that moment (rule
   6); and off a snapshot boundary `freeze` is inert, with a warning.
6. "snapshot" boundaries pay first-frame texture allocation + raster:
   creating many at once (dealing a board of 64 sprites) is a visible
   one-frame hiccup - pool or pre-warm if that moment matters. A freeze
   over content that was live pays the same raster at that moment, for
   every view frozen in that frame at once (freezing many live tiles is one
   hitch), and the allocation too when the boundary was off for longer
   than its texture is kept (rule 5). The texture is sized by the view's
   box: the layout box on a view, the inherited frame on a d-view
   (so a d-view directly under the window snapshots the whole
   window - box it tighter when the content is small).
   Confirm a boundary actually engaged rather than trusting the prop:
   get_render_tree props reads repaintBoundary back (with `antialias:
   false` when antialiasing is off, `freeze: true` when set,
   `snapshotStale: true` while a frozen snapshot's subtree has changed
   since its picture, and `snapshotInline: true` when a snapshot's last
   paint drew it with no texture of its own: a failed raster, a box with
   no texels, or a texture over the GPU's limit (`limits.maxTextureSize`
   of `flux:gpu`, `clients[].gpu.limits` in the control API's `/clients`;
   a long scroller's content under one snapshot passes it). Over the
   limit a snapshot boundary paints as if it had none: no texture, its
   content walked and culled like any subtree, a `shader` not applied,
   `freeze` holding nothing; the log warns once with the size and the
   limit; a vended snapshot texture id of the node keeps the last picture
   it published, and `snapshotInline` is the signal that it no longer
   follows), get_stats' nodesPainted drops when the fenced
   subtree stops being walked, its snapshotsReused, snapshotsRerendered,
   snapshotsRasterized and snapshotsDeferred count the latest walk's
   snapshots drawn from their texture, re-rendered into it, rasterized
   into a new one, and left stretched by the budget, its snapshotRasterMs
   (and window.snapshotRasterMs over a window) is the UI-thread time those
   rasters took, and the dev overlay's BND/SNP lines count boundary reuse
   per frame (SNP with the rasters' time while any, and a DEF count while
   the budget defers).
7. Shading pixels the app already drew is a different mechanism from rule 2's
   generated textures, and both forms are a `shader` prop taking a program
   from compileFragmentProgram (or compileShader/linkProgram for your own
   vertex stage; @solidrt/core/gpu), not a
   createShaderTexture source. On `<window>`, `shader={{ program, params }}`
   runs the finished frame through the program as the last step before it
   reaches the screen: the frame binds as `uniform sampler2D uSource`,
   `iResolution` fills by name, and `previous: true` retains the last frame as
   `uPrevious` for motion echo or frame differencing. On a `<view>` the same
   prop shades that subtree in place and REQUIRES repaintBoundary="snapshot"
   (without it the shader is ignored with a warning); the pass sees only the
   subtree's own pixels - grading, warping or dissolving the panel works,
   anything needing what is behind it does not - and is split from content
   invalidation, so a params-only change re-runs the pass against the cached
   snapshot instead of re-rasterizing. A window shader's output is invisible
   to get_snapshot and every other MCP tool; `bun run sol render` is the only
   way to see it (see @solidrt/cli AGENTS.md).
8. `flux:wasm` compiles a module to machine code on devices that allow it
   (`Flux.capabilities` lists `wasm-native`: desktop, 64-bit Android) and
   interprets it elsewhere (iOS, 32-bit Android). Both lanes are the fast
   lane for compute: measured on a desktop, an arm64 tablet and a 32-bit
   TV, a numeric kernel (typed-array math, tight inner loops, no host calls
   inside the loop) runs 18x to 960x faster than the same loop in
   JavaScript when compiled and 4x to 88x when interpreted, float at the low
   end, integer and SIMD-shaped loops at the high end. So when profiling
   shows such a kernel is where the app spends its time, port it: measure
   the JS loop, port the kernel, measure again, keep whichever wins. The
   boundary is the cost, not the code: a host call out of the module costs
   3x to 7x a plain JavaScript call, two to three hundred iterations of a
   tight loop, so batch at the boundary - one call per frame over a byte
   buffer, never a call per element. What wasm does not do is speed up
   render-path work (rules 1-3 are that leverage). It is also the way to
   ship one compiled module across every target with no native toolchain,
   and it pairs with an isolate when a call runs long enough to block.
9. There is no native-library route from app code. A shared library is
   compiled per platform, so it cannot travel in a portable app payload,
   and Android loads only what arrived inside the APK. Binding one is a
   custom runtime build: the runtime crates with the library registered
   beside the built-in modules. For speed, everything above comes first;
   for a proven library that has a wasm build, rule 8.
10. Text costs shaping, once per word per style, through a shared word cache;
   line breaking is arithmetic over the shaped words. So re-breaking text
   every frame with prepareText + layoutNextLine (a shape that breathes, an
   obstacle that moves, an editor on every keystroke) is cheap - the lines'
   d-texts hit the same cache - while changing a text's font, size or
   weight re-shapes it. Painting costs one paragraph draw per line run of
   same-styled words (the joined line goes through the same cache, so a
   line composition seen before is a lookup): a paragraph draws as its
   lines, not its words, and a re-breaking one shapes only the lines whose
   breaks moved. A justified line or a per-word style change draws per
   word. Animate text with transforms and paint (rule 5), or by
   re-breaking; not by resizing it per frame. The first shaping of a word
   is the cost that does not go away: on the order of 10 us on a desktop
   and 30 us on a mid-range phone, so a long text of thousands of distinct
   words (a document, license notices) prepared in one call is half a
   second or more of JS-thread time on a phone. Prepare it per paragraph
   as the reader reaches it, and break it with `breakLines` (one native
   call for every line at one width). The cache keeps a long text's whole
   vocabulary, so preparing it again costs the lookups only.
   A content change to a `<text>` costs its paragraphs from the one the
   change starts in (a paragraph ends at a `\n`): an append to a chat
   answer, a log or captions prepares and breaks the last paragraph and
   makes the glyphs of the lines it changed, in blocks of 16 lines, and a
   frame draws the blocks near the screen, so a long text costs per frame
   what is on screen. Still linear in the text: one paragraph with no line
   break in it (done whole on every change), a new width or a font change
   (every line broken again), an edit in the middle (from its paragraph to
   the end), the string crossing from JS, and `textWrap="balance"` with
   `balanceMaxLines={Infinity}`. Content split into one `<text>` per block
   under a `<For>` touches only the changed block; each sibling block in
   the same container costs a layout-cache lookup on every change, so keep
   such a container to hundreds of blocks.

11. A long list costs its mount, not its scroll. Paint visits only what the
   viewport shows, but every row of a `<For>` is built once, and with a
   thousand rows the user waits for it. From about a hundred rows on mount
   only the rows near the viewport: `VirtualList` in
   @solidrt/components, or `createVirtualizer` in core under a skin of your
   own. Its cost per frame is that of the rows that come into the window,
   so keep the row itself light: a template string (`` {`Row ${n}`} ``) is
   one text node where `Row {n}` is more, and what a row can leave to a
   later moment (an image decode) should not run at its mount. A constant
   `estimatedSize` far from the real sizes costs more layout rounds and can
   leave a blank band in the frame of a jump; the default, the mean of the
   measured rows, does not.

## Isolates: heavy work off the JS thread

A long synchronous computation (a big parse, a simulation step, a blocking
`flux:wasm` call) freezes rendering and input for its duration.
Move it into an isolate module: a file whose first statement is the
`"use isolate"` directive runs in a second runtime on its own thread, and
main calls its exports as async functions.

```ts
// src/worker.ts
"use isolate"
export function crunch(data: Uint8Array): number { /* ... */ }
```

```ts
// src/index.tsx
import { isolate } from "flux:isolate"
import type * as Worker from "./worker"
let worker = isolate<typeof Worker>("worker")   // id = path from src/, no extension
let n = await worker.crunch(bytes)              // main keeps rendering meanwhile
```

The bundler builds each such module as its own bundle and ships it with the
app (dev pushes and `sol pack` alike). Rules: main may only `import type`
from an isolate module (a value import is a build error); arguments and
results are copies (numbers, strings, byte buffers, arrays, plain objects -
no functions, no class instances); the child has the non-gui `flux:*`
modules only, so it never touches the render tree; module state persists
between calls and each `isolate()` call is its own instance. An
`async function*` export is a stream: `for await (let p of worker.progress())`
pulls one item per step (progress, ticks, a subscription), `break` ends it in
the isolate, and streams never block plain calls. Full contract:
node_modules/@solidrt/flux-types/modules/isolate.d.ts.

## Sliced work: creates spread over frames

A burst of GPU creates in one frame (a region of models, a procedural
chunk's meshes and textures) is a hitch: each create is a blocking call to
the raster thread. `slice(steps)` from `@solidrt/core` queues an iterator
whose every step is one create-sized piece of work and runs as many per
frame as `setSliceBudget(ms)` allows (default 2 ms, measured by the wall
clock, first thing in the frame, every job in the app spending the one
budget), so a generator that `yield`s between creates spreads them over
frames; the handle cancels (the generator closes, its `finally` runs) and
settles. A world streaming by the residency gate builds its regions this
way (`createRegion`/`createRegionGrid` in `@solidrt/core` and the node
forms in @solidrt/3d), with the data prepared in an isolate first.

## Where JS work stops being cheap

The runtime's JavaScript engine is an interpreter (QuickJS, no JIT), so app
code runs one to two orders of magnitude slower than the same code under bun
or a browser, and a phone is several times slower again. Measured on one
desktop, the same code, bun against the runtime:

- building objects (100k of 8 fields): 13x
- regular expressions (a split/replace/test paragraph reflow): 22x
- a tight arithmetic loop: 72x

A mid-range 2020 tablet (Galaxy Tab A7) runs the runtime about 6x slower
than that desktop: the reflow above took 0.75 s there against 5.8 ms under
bun on the desktop, 130x in all. So a frame budget measured under bun is no
budget at all; measure under `sol run` and scale by 5 to 10 for a phone.
What does not fit:

- data an app only reshapes (text reflow, a parse, a lookup table) is baked
  at build time with a `sol tool` script;
- work that must run in the app goes to an isolate (above), or to
  `flux:wasm` for compute (rule 8);
- text goes through the native paths: `prepareText` shapes in native code
  and hands back columns, `breakLines` breaks every line in one call
  (rule 10).

## Where GPU work stops being free

"GPU work is nearly free" is a property of the hardware, not of the engine, and
the spread is wide enough to design against rather than discover late. The same
app - two point-cloud pipelines, 233,600 vertices, one params write each per
onFrame, i.e. exactly what rule 2 recommends - measured 16.7 ms/frame (60 fps,
vsync-locked) on both desktop and a mid-range 2020 tablet, and 120 ms/frame
(8.3 fps) on a 2017 Android TV. Roughly 8x for identical work, with the tablet
indistinguishable from desktop. Measure on a target device if it matters; do
not infer it from the desktop number.

- **On a tiled GPU the budget is primitive count, not pixels.** Every point or
  triangle costs the tiler regardless of how few pixels it covers. On that TV,
  frame time against total vertices with a trivial vertex shader: 20k -> 80 ms,
  35k -> 100 ms, 100k -> 380 ms. Meanwhile `gl_PointSize = 3.0` - nine times
  the fill - measured within one vsync of 1.0, and rendering into a
  quarter-size target measured identical to full size. So for a heavy pass the
  lever is fewer primitives; shrinking the target or the splat usually is not,
  and coverage is far cheaper bought with point size than with more points.
- **A device's compositor can set the frame budget outright**, in which case
  none of the above moves. That TV never presents faster than every 80 ms -
  four refresh periods blocked inside `eglSwapBuffers` - even for a near-empty
  scene, so its ceiling is ~12 fps whatever you draw. Recognise it by a
  content-independent floor: if a trivial scene and a heavy one present at
  nearly the same rate, you are compositor-bound and tuning the scene is
  wasted effort.
- **Some paints cost a frame each on a tiled mobile GPU.** Measured on a
  mid-range 2020 tablet (Adreno 610, on an earlier renderer: the figures are
  due a re-read) with ten panes sliding and resizing on a layout
  transition, each row by subtraction from the compositor's own present
  record (`sol android --census`), against a frame that ran at 60 fps
  with a 13 ms GPU span:
  - a 3-stop linear-gradient fill per pane: +15 ms, 20 fps. A gradient is
    shaded per pixel per frame; the same tint as a flat `d-rect` costs
    nothing, and even a once-rendered 32x32 texture stretched over the pane
    costs +5 ms over the flat fill.
  - a rounded clip (`overflow="hidden"` with `clipRadius`) on a box whose
    size is in flight: ~8 ms for one pane, ~13 ms for ten, most of it when
    an image is under the clip. A static rounded clip is nearly free. Round
    the paint instead (`radius` on `d-rect`, `d-texture` and `<texture>`)
    and keep the clip rectangular.
  - four 16 px draws per pane with `destination-out` and `destination-over`
    blends: +16 ms. Any blend but source-over leaves the fast path,
    whatever the size.
  - seventy small source-over texture draws in place of ten pane-sized
    ones: +10 ms. Draw count costs on its own.
  - five 230-character paragraphs painted per word, 180 paragraph draws:
    20 fps; painted per line run, 30 draws (rule 10, what the runtime does
    now): 60 fps.
  - a laid-out `TextInput` inside a resizing box re-checks its breaks and
    scroll against the box per frame, ~0.2 ms per field on that tablet;
    a fixed box, or a paragraph while not editing, costs nothing per frame.
  `get_stats`' `paintOps` (draws, paragraphs, clips, roundedClips,
  saveLayers, blends, gradients) says which of these a frame carries, per
  rebuild and for the window's worst frame.
- **Per-frame writes are gated on the raster thread, not on vsync**, so a pass
  that costs more than a refresh period does not silently pile up. If
  `rasterQueue` climbs across queries while fps drops the raster thread is
  behind; if `fenceTimeoutsPerSec` (in get_stats' window block) is nonzero,
  the GPU is over its pacing budget right now.

Finding your own numbers: `get_stats` gives fps, frameMs, setPropsPerFrame,
the window summary (worst frame, percentiles, GPU rates), rasterQueue and
fenceTimeouts, and `gpuDrawSlices`, the extra GPU submissions the engine
issued to keep a heavy draw under the driver's hang timeout (nonzero names
a draw whose `submissionMs` in get_gpu_resources is the frame's cost on
that device). When those disagree with what the screen is
visibly doing, ground truth on Android is
`adb shell dumpsys SurfaceFlinger --latency <layer>` for real present
timestamps - engine-reported phase timings can each be honest and still not add
up to the frame period, because work outside the frame call is not in them.

## The cadence hold

A frame that misses the display's refresh is shown for two refreshes, the
next one maybe for one: 40 to 60 fps, uneven, which reads as judder. The
cadence hold shows every frame for the same whole number of refreshes
instead (30 fps steady on a 60 Hz panel), trading frames at the boundary for
a steady cadence. Touch and remote (TV) clients run it automatically by
default; a client with a mouse does not.

- The automatic hold rises only on a sustained need (a third of the recent
  frames late), so a startup burst or one heavy mount does not hold the app.
  It steps down only when it can prove the shorter interval fits, and under a
  hold the device slows down (the GPU clocks down, the frame's threads move
  to the slower cores), so a hold an earlier, heavier phase raised often
  stays at two refreshes. Call `resetCadenceHold()` at a phase start, after
  the phase has loaded, not before its mount.
- Choose the policy when the app knows itself: `setCadenceHold("off")` for
  interactive gameplay that makes the refresh rate, `"auto"` or a fixed
  number of refreshes for continuous motion (a cutscene, a video),
  `null` to hand the choice back. A game sets `"off"` when gameplay
  starts and `null` back on its menu. The choice survives input device
  changes and ends with the app: a reload starts at the runtime's default.
  Anything else throws a TypeError naming the accepted values.
- `cadenceHold()` reads the policy in force, the hold and its `source`
  (`"runtime"`, `"app"` or `"env"`), reactively: for a debug HUD, or to
  lower a phase's work when the hold rises.
- `SOLIDRT_CADENCE_HOLD` (`sol android --env SOLIDRT_CADENCE_HOLD=off`)
  overrides the app's choice for a measurement: it wins, and an app call
  under it logs and waits.

## Frame pacing

Frame pacing is when a finished frame is released. `"vsyncLocked"`
phase-locks the release to the display vsync: the least input-to-glass
latency, and an occasional dropped latch. `"swapPaced"` releases at present
return: metronomic, one to two frames more input latency. The runtime
picks from the touch fact (`inputDevices.touch`): `"vsyncLocked"` with
touch, `"swapPaced"` without. Where the platform has no vsync source (every
platform but Android today) both release at the swap; the read still
reports the mode in force.

- Override it when the app knows its input better than the device class
  does: a drawing app on a touchless screen with a stylus asks
  `setFramePacing("vsyncLocked")` while the stylus is down and
  `setFramePacing(null)` after, handing the choice back. The choice
  applies at once, survives input device changes and ends with the app.
- `framePacing()` reads `{ mode, source }` reactively, after the next
  flush.
- `SOLIDRT_FRAME_PACING` (`vsyncLocked` or `swapPaced`, e.g.
  `sol android --env SOLIDRT_FRAME_PACING=swapPaced`) overrides the app's
  choice for a measurement, as `SOLIDRT_CADENCE_HOLD` does.

## The CPU cores under a frame

On a device with fast and slow CPU cores the runtime keeps the threads that
build and draw frames on the fast ones, so a burst of JavaScript and layout
is done within its frame. This is the `"high-performance"` mode of the
power preference, the default. Without it a list fling on a tablet ran at
38 to 51 frames per second, with it at 56 to 59.

- An app that runs a light animation for hours asks
  `setPowerPreference("low-power")`, which leaves the threads to the OS.
- `powerPreference()` reads `{ mode, placement, source }`; `placement` is
  `"os"` where the device has no fast cores to give.
- Compare two builds in the same mode. In `"low-power"` the build with the
  shorter frames can run on the slower cores.
- `SOLIDRT_POWER_PREFERENCE` (`high-performance` or `low-power`) overrides
  the app's choice for a measurement.

## The garbage collection

A collection is one pause of the JavaScript thread, longer the more objects
the app holds (on a 2020 tablet 51 to 62 ms with 65,000 objects). The runtime
runs it while the app is at rest, and between two frames once the heap grew by
32 MB.

- A pause at rest is no fault. A pause in motion is one of `"headroom"`: the
  app moved without a rest until the heap had grown by the bound. Read
  `gcCount`, `gcLastCause` and `gcMaxMs` in `get_stats` before you suspect
  the garbage collection of a hitch.
- Only objects that refer to each other wait for a collection: a reactive
  scope, an element with its handlers. Pool rows and reuse them
  (`<Virtual>`'s rows, the sprite capacity of a 2d layer) instead of making
  and dropping them each frame.
- An app that never rests, and that has a moment of its own (a level
  change, a menu), calls `collectGarbage()` of `flux:process` there.
  `setGarbageCollection` tunes or takes away the runtime's own moments
  (agents/runtime-policies.md, "Garbage collection").
