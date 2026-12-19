# Review: anvil

Reviewed at commit 7410b84f (working tree, 2026-12-10) with rustc 1.96.0.
Scope: `anvil/src/**` (every module, the GLSL sources embedded in
`anvil/src/renderer/exec.rs`, the tests in `anvil/src/tests/`),
`anvil/Cargo.toml`, read against the root CLAUDE.md, okf/notes/gpu-driver-faults.md,
okf/done/own-renderer.md, okf/done/renderer-seam.md and the anvil backlog
notes. The crate has no README. No source file was modified.

Verification run:

- `cargo test -p anvil`: 269 passed, 0 failed, 1 doc-test ignored (the
  `ignore`d prelude example in `lib.rs`).
- `cargo clippy -p anvil --all-targets`: clean, no warnings.
- `grep -rnP '[^\x00-\x7F]' anvil/`: no hit. No bare `.unwrap()` outside
  `anvil/src/tests/`.

## Verdict

anvil is a serious, well-reasoned GLES 3.0 UI renderer, not a sketch: the
recording and drawing halves are cleanly split, every GL state it touches
is set per draw and documented, premultiplied alpha is handled correctly
end to end (record-time premultiply, `ONE, ONE_MINUS_SRC_ALPHA`, straight
alpha only where a policy needs it), the batching is unusually careful
(lean programs for the common cases, a provable-safe reorder of disjoint
fills, alpha folding for faded groups), the layer scheduler draws groups
ahead into shared atlases to spare tiler passes, and the driver workarounds
each name their register entry. The pure walk is tested to a depth most
renderers never reach (269 tests, no GL). It is engine-level quality for
the scope it claims. The gaps are of two kinds: a handful of robustness
defects at the renderer boundary (the layer sample count queried where
Adreno lies, stale handles after a context loss, buffer deletion timing on
Mali, a clear that is narrower than the contract says) and a feature
surface that is a UI toolkit's, not a Skia-class canvas: no path clip, no
mipmaps, no tiled images, no sweep gradient, no color glyphs, no hairline,
clip rects hard at fractional edges, sRGB-only color. For SolidRT's own
components it is complete; for a 2D game or an app that leans on canvas
effects it is not yet.

## Strengths

- Recording and drawing are separate halves with a plain-data boundary
  (`anvil/src/contract.rs:6-10`, `anvil/src/renderer/record.rs`,
  `anvil/src/renderer/ops.rs`): a list records on any thread with no GL,
  the executor draws on the raster thread. Colors are premultiplied once at
  record time (`anvil/src/renderer/ops.rs:18-27`) and every program blends
  `ONE, ONE_MINUS_SRC_ALPHA` (`anvil/src/renderer/exec.rs:2516`); the glyph
  program alone carries straight alpha, because its coverage policy reads
  luminance and alpha apart, and premultiplies after
  (`anvil/src/renderer/exec.rs:1013-1014`). The color matrix is applied in
  straight alpha and re-premultiplied (`anvil/src/renderer/exec.rs:1304-1307`).
- GL state discipline: `draw` sets every piece of state it relies on and
  caches nothing across draws (`anvil/src/renderer/exec.rs:2512-2523`,
  including `RASTERIZER_DISCARD` and `SAMPLE_COVERAGE`, which would
  silently kill every draw), binds samplers rather than trusting texture
  parameter state (`anvil/src/renderer/exec.rs:1489-1495`), and leaves a
  documented state on return (`anvil/src/renderer/exec.rs:3166-3191`).
- Batching is the crate's best work. Four lean programs for the shapes
  that dominate a UI (plain fills, rounded fills, texture fills, layer
  composites) with the general shape program for the rest
  (`anvil/src/renderer/exec.rs:710-811`); a fill may be placed before the
  open batch when its device box meets none of that batch's instances,
  bounded by `JOIN_SCAN_LIMIT` (`anvil/src/renderer/walk.rs:798-858`); a
  large rounded fill splits into plain pieces and a rim so the rounded
  program runs only on the corners (`anvil/src/renderer/walk.rs:2578-2629`);
  a faded group folds its alpha into its instances when their footprints
  are pairwise disjoint, so no layer draws (`anvil/src/renderer/walk.rs:1868-1936`).
  Each rule states why it changes no pixel.
- The layer scheduler (`anvil/src/renderer/schedule.rs`) is tiler-aware:
  layers whose content does not read the frame draw ahead of the target's
  pass, one nesting level per atlas storage, so twelve fading cards cost
  one pass instead of twelve round trips; backdrop panes are captured and
  blurred as a group when their captures are independent, with the
  dependency test spelled out (`anvil/src/renderer/schedule.rs:404-421`).
- Anti-aliasing is reasoned per edge: quad edges are MSAA's, the edges the
  fragment stage decides get analytic coverage through the gradient-length
  footprint, not `fwidth` (`anvil/src/renderer/exec.rs:409-427`), and the
  derivative hazards (discard before a derivative, non-flat branches) are
  named and avoided (`anvil/src/renderer/exec.rs:576-585`,
  `anvil/src/renderer/exec.rs:643-659`). Rounded clip and rounded shape
  compose by minimum, not product, so a card under a same-radius clip has
  no light rim (`anvil/src/renderer/exec.rs:649-656`).
- Perspective is handled properly: quads are placed homogeneously and the
  rasterizer divides, so varyings interpolate perspective-correct
  (`anvil/src/renderer/exec.rs:177-181`, `exec.rs:227-236`); the device
  position comes from `gl_FragCoord`, which is right where an interpolated
  position would not be (`anvil/src/renderer/exec.rs:393-400`); a corner
  behind the eye is treated as unbounded everywhere the walk culls or
  folds (`anvil/src/renderer/walk.rs:1986-2001`, `walk.rs:845-849`).
- The analytic shadow (`anvil/src/renderer/exec.rs:813-939`) generalizes
  Wallace's rounded-box shadow to per-corner radii with an exact
  corner-reach argument, carries a cutout so a card's shadow is not drawn
  under the card, and splits into strips around a large hole
  (`anvil/src/renderer/walk.rs:2766-2835`). A mask blur the analytic path
  cannot take draws prescaled instead of downsampling a full-resolution
  layer, with the prescale capped by the op's narrowest device feature
  under the map's Jacobian (`anvil/src/renderer/walk.rs:1441-1558`).
- Driver workarounds are tied to the register as the rule asks: the
  Adreno flush (`anvil/src/renderer/exec.rs:2691-2699`, `exec.rs:2904-2907`),
  the scissor-off before the explicit resolve (`anvil/src/renderer/layers.rs:316-326`),
  the single-sample latch (`anvil/src/renderer/layers.rs:198-202`), and
  the three switches `DRAW_AHEAD`, `ATLAS`, `GROUP_BACKDROPS` with the
  entry each would answer (`anvil/src/renderer/exec.rs:73-94`).
- Resource lifetime is explicit: handles never delete, a drop pushes onto
  the creating renderer's queue, a dead renderer's queue is drained by
  nobody (`anvil/src/renderer.rs:6-21`, `renderer.rs:97-128`); path meshes
  know which renderer owns their buffers (`anvil/src/renderer/mesh.rs:98-108`).
- Testing: 269 pure tests over the walk, the schedule, the batches, the
  layers, the blends, the shadows, the splits and the prescale, each
  reading the instances and batches a list produces. Every structural
  claim of the batching rules has a test behind it (`anvil/src/tests/`).

## Defects

Each with severity and a concrete scenario.

1. **Layer sample count read from `GL_SAMPLES` on FBO 0** (medium).
   `anvil/src/renderer/exec.rs:2628` queries `gl.get_parameter_i32(glow::SAMPLES)`
   with the target bound. alloy's Android fast path hands anvil
   `Target { framebuffer: None }` (`alloy/src/gl/draw.rs:337`), and the
   register's own find says Adreno reports no sample buffers on FBO 0 of a
   multisampled window surface (okf/notes/gpu-driver-faults.md, "Our
   finds", msaa). alloy answers that with `window_samples`, which falls
   back to the EGL config (`alloy/src/gl/rig.rs:333-347`); anvil does not,
   and cannot (it must not see EGL). Scenario: on the tablet, a faded group
   of cards (any `save_layer` with alpha below 1, any mask-blurred oval or
   path) draws its content into a single-sample layer while the window is
   4x: the rect and line edges inside the group alias, the same edges
   outside it are smooth, and the switch is visible on a fade. Fix: the
   sample count is the caller's knowledge; add it to `Target`
   (`anvil/src/contract.rs:31-34`) and have alloy pass `window_samples`.
2. **The clear is narrower than the contract states** (low, a contract
   mismatch). `contract.rs:107-113` says `draw` replaces the target's
   contents, cleared first. The clear is scissored to the walk's union
   (`anvil/src/renderer/exec.rs:2487-2494`, `exec.rs:2612`, `exec.rs:2700-2701`)
   on the stated assumption that every caller in `gl/draw.rs` cleared the
   full target before (`alloy/src/gl/draw.rs:333-335` does). Scenario: a
   new caller (a snapshot path, a test) passes a reused FBO holding last
   frame's picture and a list whose draws cover one corner; the other
   three corners keep the old frame. Either clear the whole target (one
   extra clear is cheap outside a tiler pass break) or make the contract
   say "within the list's device footprint".
3. **Texture and paint-shader handles carry no renderer identity**
   (medium, robustness after a context loss). A mesh checks its buffers'
   owning queue and re-uploads when the renderer changed
   (`anvil/src/renderer/mesh.rs:98-108`, `exec.rs:3468-3481`). A `Texture`
   (`anvil/src/renderer.rs:218-247`) and a `PaintShader`
   (`renderer.rs:279-305`) hold a raw GL name and the queue they drop onto,
   and `draw` binds the name unchecked (`exec.rs:3151`, `exec.rs:3350`,
   `exec.rs:3376`). Scenario: a context loss (alloy `raster/recover.rs`)
   while a repaint boundary's retained list still holds a texture adopted
   by the dead renderer; the next draw binds a name that on the new context
   is either invalid (GL error, black quad) or a fresh unrelated texture
   (the wrong image). alloy's restored event is meant to re-adopt, but
   anvil has the information to refuse: compare the handle's queue with the
   drawing renderer's as `gpu_slot` does, skip the draw and warn once.
4. **Mesh buffers deleted at the start of the next draw** (low to medium,
   device-dependent). `reclaim` runs `glDeleteBuffers` before the draw's
   own GL work (`anvil/src/renderer.rs:152-157`, `exec.rs:2407-2418`).
   The register lists Mali going wrong on a buffer deleted while the GPU
   still reads it (okf/notes/gpu-driver-faults.md, "Open checks", "Buffers
   deleted in flight", angle deferGlDeleteBuffers), and the previous
   frame's mesh draw can still be in flight on a tiler when the next
   `draw` begins. Scenario: a path element unmounts; frame N drew its mesh,
   frame N+1 deletes the buffers as its first call; on the TV's Mali the
   path corrupts or the context faults. Textures are safe by the spec's
   deferred-storage rule; buffers are the entry's subject. Defer `Freed::Buffers`
   by a draw or two, or behind a fence.
5. **Two clears across an invalidate, same value** (low, an untested open
   check the layer pool walks into). `LayerPool::finish` invalidates the
   color attachment after the resolve (`anvil/src/renderer/layers.rs:332-339`),
   and the next pass clears the reused storage to the same transparent
   black (`exec.rs:2723`, `exec.rs:2890`). That is the shape of angle
   doubleClearForRobustInit (register, "A clear dropped across an
   invalidate, on Mali and Adreno 6xx or older"): a pooled layer showing
   last frame's picture. The register names it as the symptom to look
   for; nothing in anvil guards it. Worth a device read before a
   workaround.
6. **Instance layout is one size for every kind** (low, performance
   design). `Instance` is twelve vec4s, 192 bytes (`anvil/src/renderer/walk.rs:48-116`),
   and a glyph uses `rect`, `color`, `tex`, `clip` and the two gradient
   slots. A screen of 10,000 glyphs uploads 1.9 MB per draw through a
   `STREAM_DRAW` `buffer_data` (`exec.rs:2615`) and the vertex stage reads
   twelve attributes per corner. On the armv7 TV this is bandwidth the
   batching saved elsewhere. A per-program layout (glyphs at 64 bytes)
   or a 16-bit pack of the clip and radii would halve it.
7. **`uFrag` set on thirteen programs at every frame switch** (low,
   performance design). `set_frame` loops over every program with
   `use_program` and `uniform_2_f32` (`anvil/src/renderer/exec.rs:3203-3214`)
   and runs at every `Open`, `AtlasBegin`, `Target` and dirty `Composite`.
   A scene of thirty inline backdrop panes binds programs about 800 times
   per frame for a two-float uniform. GLES 3.0 has uniform buffers; one
   UBO with the frame offset, or setting `uFrag` only on the program the
   next batch uses, removes the loop.
8. **Mesh cache evicts FIFO, four entries** (low). `Path::mesh` drops the
   oldest inserted entry (`anvil/src/renderer/mesh.rs:227-230`), not the
   least recently used. Scenario: a stroked-and-filled path under a zoom
   that crosses three power-of-two buckets per second alternates six keys
   through four slots and retessellates every frame (`tessellated` in the
   report shows it). LRU by frame, as `RampTable` already does
   (`anvil/src/renderer/ramps.rs:293-317`), is the matching fix.
9. **Oval stroke distance is first-order** (low, documented). The
   stroke band of an eccentric oval is off by a few percent near the long
   axis (`anvil/src/renderer/exec.rs:619-629`). A thick stroke on a wide
   ellipse reads thinner at the ends than at the sides. Acceptable for
   UI; a Skia-class renderer tessellates or iterates.

Checked and found correct (worth recording so the next reviewer does not
redo them): the fixed-function factor table for all fifteen modes on
premultiplied color and `keeps_destination` (`anvil/src/renderer/blend.rs:373-446`);
the W3C separable and non-separable formulas with guarded divisions
(`exec.rs:1142-1253`); the stencil depth counting, difference as raise
box then lower shape, and the `LESS`/`REPLACE` restore over the raised
area (`walk.rs:2094-2200`, `exec.rs:3529-3540`); the layer orientation
and composite texel rows (`walk.rs:1806-1821`, `layers.rs:107-126`); the
viewport and `uFrag` derivation for a region of an atlas (`exec.rs:1513-1535`);
the `join_before_last` painter's-order argument (`walk.rs:836-857`); the
`Instance` byte view (`repr(C)`, all f32, size asserted, `walk.rs:114-116`,
`exec.rs:3569-3574`); poisoned-lock handling everywhere a mutex is taken.

## Layering and style

- **Dependency statement is stale.** The root CLAUDE.md says anvil
  "depends on glow and euclid only, nothing of ours". `anvil/Cargo.toml:13-26`
  also pins `log`, `lyon_path` and `lyon_tessellation`, and lyon is part of
  anvil's public surface: `Path::geometry` returns `&lyon_path::Path`
  (`anvil/src/renderer/path.rs:259-261`) for the rendertree to measure and
  hit-test. Both are defensible (lyon is the tessellator the plan chose;
  the rendertree already parses SVG into it), but the rule text should
  name them. "Nothing of ours" holds: no alloy, ore or forge import.
- **Engine-independence holds.** No SDL, no QuickJS, no platform `cfg`;
  the one extension load goes through the caller's proc address
  (`anvil/src/renderer/layers.rs:56-75`), and `supports_invalidate`
  duplicates alloy's rule rather than importing it
  (`layers.rs:77-88`), which is the right direction for a leaf crate.
- **Placement.** Everything here is "the scene's rendering" by the root
  CLAUDE.md's question 2. The one item that leans on another layer is
  defect 1: the sample count is an EGL fact alloy has and anvil guesses.
- **Code style rules.** ASCII throughout; no em-dashes; no bare
  `.unwrap()` outside tests, and every `expect` states the invariant
  (`anvil/src/renderer/walk.rs:871`, `exec.rs:2896`, and so on); tuning
  literals are named with a comment on what they tune, in Rust and in
  GLSL alike (`FILL_FOLD_AREA`, `ROUNDED_SPLIT_AREA`, `FOOTPRINT_FLOOR`,
  `OVAL_RADIUS_FLOOR`, `BLEND_EPS`, `SHADOW_SAMPLES`). The erf
  coefficients (`exec.rs:877`) are the cited approximation's constants,
  fine as they are. Messages are sentence-case. The "GLSL const must match
  the Rust const" pairs (`KIND_*`, `CAP_*`, `TILE_*`, `BLEND_*`,
  `ROUNDED_QUAD_PAD`, `SHADOW_REACH`, `BLUR_TAPS_MAX`) are kept by
  comment, not by generation; only `BLUR_TAPS_MAX` is formatted in
  (`exec.rs:1373-1375`). A test that compiles the GLSL cannot run without
  a context, so a build-time `format!` of each const into its shader would
  be the cheap guard.
- **Documentation.** `contract.rs` is a good contract: every method
  states its coordinate convention and what the renderer may leave
  changed. The crate doc (`anvil/src/lib.rs:27-78`) and many shader
  comments are written as a changelog ("Stage 4, step 1 adds", "eleven
  before stage 5 step 2c", `exec.rs:539-543`, `exec.rs:779-782`,
  `exec.rs:1084-1088`): accurate, but a reader learns history before
  state. There is no README. `walk.rs` (3089 lines) and `exec.rs` (3800
  lines, with `Executor::draw` at about 720 lines, `exec.rs:2469-3196`)
  are the two files a new contributor has to hold whole; splitting
  `draw` into the step handlers it already comments as sections would
  cost nothing.
- **Tests.** The crate's tests are pure by design and the GL-backed pixel
  tests live in alloy (38 files under `alloy/tests/` and `alloy/src/tests/`
  record through the builder; `alloy/src/tests/layer_resolve.rs` hides
  the MSRTT entry points to test the explicit resolve). That split is
  right, but anvil alone cannot tell you its shaders compile: a GLSL typo
  surfaces only in alloy's tests or at the first `Renderer::new`. The
  `oplog` feature gate keeps the log out of shipped builds cleanly.

## Missing

Against a production 2D renderer (Skia, Impeller, Vello-class), ordered by
how much SolidRT apps would feel it. "Present" means drawn correctly within
the contract; "partial" means a subset or an approximation with a warn;
"absent" means not in the contract or dropped.

1. **Path clip: absent.** The builder has `clip_rect`, `clip_rounded_rect`
   and `clip_oval` only (`anvil/src/contract.rs:181-183`). The stencil
   mesh path that an oval or rounded clip already takes
   (`anvil/src/renderer/walk.rs:2232-2248`) is the implementation; only
   the op is missing (okf/backlog/parse-svg-clip-path.md).
2. **Image sampling: partial.** Clamp only; `Repeat`, `Mirror` and `Decal`
   on an image source warn and clamp (`anvil/src/renderer/record.rs:158-160`,
   okf/backlog/texture-tile-mode.md). No mipmaps and no minification
   filter beyond bilinear at level 0 (`anvil/src/renderer/exec.rs:3649-3651`),
   so a photo drawn at a third of its size shimmers under motion. No
   anisotropy. Nine-patch and sprite-sheet draws are the caller's quads.
3. **Anti-aliasing quality: partial.** Curved and analytic edges are
   good; quad and mesh edges are 4x MSAA by the caller, so a thick
   diagonal path stroke shows four coverage levels
   (okf/backlog/desktop-msaa-8x.md). The axis-aligned clip box is tested
   per fragment at pixel centers (`anvil/src/renderer/exec.rs:586-587`,
   `exec.rs:742-743`): a clip edge at a fractional device coordinate is
   hard, and under an animated scale it steps pixel by pixel while the
   content's edges glide. Skia antialiases a rect clip. Coverage AA is
   out of the plan's scope by decision (okf/done/own-renderer.md, "Not in
   scope").
4. **Strokes: partial.** Paths stroke through lyon with every cap, join
   and miter limit (`anvil/src/renderer/mesh.rs:166-175`). Rect and
   rounded-rect strokes are miter-only; round and bevel joins warn and
   draw miter (`anvil/src/renderer/record.rs:226-231`). No hairline: a
   width of zero or below draws nothing (`walk.rs:1122-1125`), where
   Skia's zero width is a one-pixel hairline. Dashing is not anvil's (the
   caller's pen walk emits the dashes). Stroke-and-fill on rects is drawn
   as one outset fill, so a translucent stroke-and-fill is exact where
   Skia double-blends (`record.rs:80-85`).
5. **Gradients: partial.** Linear and radial with every tile mode
   (`anvil/src/gradient.rs`, `exec.rs:472-493`). No sweep (conic), no
   two-point conical, no focal radial. Stops interpolate in straight-alpha
   sRGB into a 256-texel ramp with no dithering; 256 steps are enough for
   an 8-bit target but a long dark gradient bands as any undithered one
   does. Up to 256 distinct gradients per draw; the rest draw solid with a
   warn (`walk.rs:2270-2278`).
6. **Text: partial.** anvil draws mask glyph quads from the caller's atlas
   with five coverage policies including DirectWrite's
   (`anvil/src/glyphs.rs`, `exec.rs:960-1024`). The coverage is the red
   channel alone (`exec.rs:997`): no color bitmap glyphs (emoji) through
   `draw_glyphs`, no LCD subpixel AA, no distance-field mode for text in
   scale motion (okf/backlog/text-zoom-distance-field.md), no stroked or
   outlined text (a path draw is the way, and the caller has the
   outlines).
7. **Filters and effects: partial.** Present: gaussian blur on a layer
   (separable, downsampled past sigma 4, `anvil/src/renderer/blur.rs`),
   backdrop blur grouped across panes, a 4x5 color matrix on a layer or a
   draw, a mask blur (analytic for rect and rounded rect, through a
   prescaled layer otherwise), group opacity. Absent: an image filter on a
   draw's paint rather than a layer (`record.rs:204-209` warns), a mask
   filter on a texture draw (`record.rs:529-531`), inner shadow,
   morphology (dilate, erode), displacement, lighting, offset and compose
   filters, a runtime-effect filter (paint shaders exist as fills,
   `contract.rs:235-241`, not as filters over a layer). `Mirror` and
   `Repeat` blur edge modes clamp (`record.rs:170-183`). Elliptical corner
   radii use the x radius (`record.rs:123-127`).
8. **Blend modes: present.** All 29 of Skia's set (`anvil/src/vocab.rs:131-162`);
   fifteen fixed-function, fourteen in the composite program against a
   resolved copy (`anvil/src/renderer/blend.rs`). The cost model is the
   gap: a shader-mode op is an implicit layer plus a resolve of the
   destination under it (`walk.rs:1362-1378`, `exec.rs:2980-2982`), a
   pass break each. A multiply-blended particle system is a pass per
   particle. Skia's and Impeller's cost there is similar; Vello's is not.
9. **Render targets and offscreen layers: present.** A pooled, bucketed
   layer store at the target's sample count with in-tile MSAA where the
   extension exists (`anvil/src/renderer/layers.rs`), shared atlases per
   nesting level, a resolve scratch for backdrops. Absent at anvil's
   level: drawing a list into a caller-owned texture is alloy's rig, and
   a layer cannot be kept across frames as a cached image (every layer is
   redrawn every draw; a repaint boundary's cache is alloy's).
10. **Texture atlases: present where anvil needs them.** The glyph atlas
    is consumed, the ramp atlas and the layer atlas are anvil's own. A
    general sprite-atlas draw API is not a renderer concern here; the
    caller records texture rects and they batch by texture.
11. **Color management: absent.** Blending is in sRGB with no linear step,
    by decision (okf/done/own-renderer.md, "Textures hold premultiplied
    color... blending happens in sRGB"). No `SRGB8_ALPHA8` target, no
    linear-light blending option, no wide gamut, no HDR, no dithering, no
    output transfer function. Impeller on an RGBA8 target does the same;
    Skia and Vello can blend linearly. The oklab conversions alloy's
    transitions use are planned to move onto `Color`
    (okf/backlog/headless-color-math.md), which would make anvil the owner
    of color math it does not yet apply at draw time.
12. **Precision and limits: present with documented edges.** `highp`
    throughout; stencil depth to 255 then degrade with a warn
    (`walk.rs:2106-2119`); 256 ramp rows; `MAX_PAINT_INPUTS` 16. A clip
    box is kept finite by intersecting with the target (`walk.rs:1128-1132`).
    Nothing here is missing for UI scale; a map viewer at 1e7 device units
    would want doubles on the CPU side, which euclid f32 does not give.

## Recommendations

Prioritized; the first three are the ones a shipping build should not wait
on.

1. **Carry the sample count in `Target`** (defect 1). Add `samples: i32`
   to `contract::Target`, fill it in alloy from `window_samples` for FBO 0
   and from the rig's count otherwise, and drop the `GL_SAMPLES` query at
   `exec.rs:2628`. Read it on the tablet with a faded group over a line
   grid: the inside and outside edges should match.
2. **Give textures and paint shaders a renderer check** (defect 3).
   `TextureInner` and `PaintShaderInner` already hold the creating
   renderer's queue; compare it to the drawing renderer's with
   `Arc::ptr_eq` as `gpu_slot` does, skip the draw and `warn_once!` on a
   mismatch. One line per bind site, and a stale handle after a context
   loss becomes a logged missing image instead of a wrong one.
3. **Defer buffer deletion and read the double-clear check** (defects 4
   and 5). Keep `Freed::Buffers` in a two-draw ring before `glDeleteBuffers`
   (textures and programs can stay immediate), and run the register's
   "pooled layer shows last frame" check on the TV and the tablet. Both
   are named open checks in the register; closing them moves the entries
   to "Our finds" either way.
4. **Make the contract and the clear agree** (defect 2). Either clear the
   full target once (cheapest and honest) or reword `Renderer::draw` to
   "replaces the target within the list's footprint; the caller clears
   the rest". The second is what the code does and what tilers want.
5. **Add `clip_path` to the contract** (missing 1). The stencil mesh path
   exists; the op is `ClipPath { path, op }` through `clip_stencil` with
   `ClipGeometry::Path`. It unblocks SVG clip paths and arbitrary-shape
   masks in one step.
6. **Finish image sampling** (missing 2): honor `Repeat` and `Mirror` on
   an image source (the tile fold the gradient path already does, applied
   to `vUv` in the shape and mesh programs), and add a mipmapped sampler
   variant chosen when the device footprint of a texel is below one
   (`TextureSampling` gains a `LinearMipmap` or the caller marks the
   texture as mipmapped). The second needs the caller to generate mips;
   alloy's texture path already can.
7. **Antialias the clip box edge** (missing 3). Replace the per-fragment
   step `inside` with a coverage ramp of the fragment's distance to the
   box, in the same `coverage()` the shapes use; one line in each program,
   and the fold and join rules are unaffected since the device box is
   already rounded out.
8. **Shrink the instance** (defect 6) and **drop the `uFrag` loop**
   (defect 7) before the next TV read. A glyph-specific instance layout
   and a UBO for the frame offset are the two changes with a measurable
   per-frame return on the Mali.
9. **Generate the shared constants into the GLSL** as `BLUR_TAPS_MAX`
   already is, so `KIND_*`, `CAP_*`, `TILE_*`, `BLEND_*`,
   `ROUNDED_QUAD_PAD` and `SHADOW_REACH` cannot drift from their Rust
   twins.
10. **Rewrite the crate doc as a description of the current renderer**,
    move the stage history to okf, add a README with the program table,
    the instance layout and the coordinate conventions, and split
    `Executor::draw` into its step handlers. Then update the root
    CLAUDE.md's dependency sentence to name lyon and log.
11. **Later, by demand:** sweep gradients, a hairline rule, round and
    bevel joins on rects, color glyphs through a second atlas channel
    policy, an image filter on a draw's paint, inner shadow, and a
    linear-blend option on an `SRGB8_ALPHA8` layer for the apps that
    notice sRGB blending. None of these blocks a UI; each is a day or two
    on the existing shapes.
