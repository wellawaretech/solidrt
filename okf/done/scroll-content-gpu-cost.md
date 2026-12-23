---
title: A scrolled column of rich text misses presents on the SM-T500
description: Done 2026-12-23 - the misses came from the stats bookkeeping walking the whole mounted tree on every rebuilt frame (2 ms of UI thread at 2800 nodes), not from the GPU redrawing glyphs; without that walk the column misses no present on the tablet; no tile cache; an opaque full-target first rect became the frame's clear color (a fifth off the GPU time), a snapshot boundary over the texture limit paints as if it had none, snapshot textures are in the inventory, and engine threads keep their names on Android.
created: 2026-12-23
completed: 2026-12-23
---


# A scrolled column of rich text misses presents on the SM-T500

## Symptom

A `ScrollView` holding a long chat log: about 30 messages of mixed
paragraphs, lists, bold runs and inline code, in a 760 pt column inside a
1077 x 531 pt viewport. Release client on the SM-T500 (Android 12,
Adreno 610, 2000 x 1200, scale 1.5). One gesture, read with `get_stats`
(window 5 s, user input muted): two slow 400 pt drags down and up, then two
quick flicks.

| content | nodes | painted / frame | draws / frame | GPU ms / frame | missed presents |
|---|---|---|---|---|---|
| one `<text>` per paragraph, messages in rounded cards | 455 | 49 | 16 | 16.1 | 0 |
| rich text (a view per block, spans for styles), full width | 2935 | 100-145 | 18 | 15.6 | 39 |
| rich text, 760 pt column | 3126 | 130-164 | 17 | 13.4-15.0 | 11-12 |
| the same plus 8 vector icons | 3146 | 115-160 | 34-41 | 14.1-14.3 | 26-27 |

In every row the JS critical path is small (p50 1.7-4 ms, p95 3.9-7 ms, no
slow frames) and `gpuFrameExecMsPerFrame` is 13-16 ms of the 16.7 ms
period. Missed presents vary a lot between runs of the same content, but
never reach 0 once the text is split into many nodes. The swipe visibly
hitches.

`paintOps` during the scroll: `glyphsPlaced` 0 and `textRasters` 0 on most
frames (the glyph runs are reused), `draws` 36-46, `clips` 3, no blends,
gradients or save layers; `damagePx` is the whole viewport every frame. The
CPU side reuses what it can. The GPU still draws every visible glyph quad
(about 1500-2200 instances) and every fill, each frame the content moves.

This is the work of a chat log, a document, a feed or a code view on
exactly the class of device the engine targets. With the GPU at 85-95
percent of the frame on plain text, any extra node, icon or effect turns
into visible hitches.

## What we already know, and what does not fit

- [text-rasterizer-findings](../notes/text-rasterizer-findings.md): a field
  of 40 lines of 16 px prose (1622 glyph quads) held 60 fps on this tablet,
  moved or scrolled, boundary or not. That read was before the own renderer
  and with far fewer nodes. The symptom above draws about as many quads
  and is at the edge of the period. Either a cost came in with anvil, or
  the glyph count is not the cost.
- [lit-list-cost](../notes/lit-list-cost.md): a scrolled list of flat rows
  (a fill, an oval, two texts) ran at 36 fps on this tablet with 16.0 ms of
  GPU. The same symptom with little text: full-screen fill on the
  Adreno 610 is a candidate.
- [android-raster-thread-cpu-per-frame](../notes/android-raster-thread-cpu-per-frame.md):
  a one-rectangle fullscreen frame on this tablet already costs about 8 ms
  of raster-thread CPU, most of it in `eglSwapBuffers`.
- [cadence-hold-capacity](../notes/cadence-hold-capacity.md) and
  [cadence-hold-dvfs-lock-in](../done/cadence-hold-dvfs-lock-in.md): the
  hold lowers the tablet's GPU clock, and the GPU time read under it is
  honest work at the lower clock. A GPU figure near the period can be a
  clock the governor chose, not a cost.
- [paint-viewport-culling](../done/paint-viewport-culling.md) parked its
  stage 3 as "maybe never": a recording boundary inside a long scroller
  that remembers the cull it was recorded with and re-records when the new
  cull is not a subset. It is half of a tiled scroller, and it belongs in
  this item.
- [gpu-target-damage-window](../done/gpu-target-damage-window.md) and
  [draw-order-and-culling](../design/draw-order-and-culling.md): a moved or
  scrolled boundary keeps its cache and damages where it shows now. A tile
  cache builds on that.

## Prior art

- **Chrome (cc)**: the page is rasterized into tiles (about 256 px,
  prioritized by distance to the viewport); a scroll frame draws a handful
  of textured quads, and only invalidated tiles re-raster. Fixed and
  sticky content goes on layers of its own.
- **Safari / Core Animation**: a `UIScrollView` moves layers with backing
  stores; large content uses `CATiledLayer`.
- **Android HWUI**: does not tile. It replays each view's display list
  (`RenderNode`) every frame and caches only what a view asks for
  (`LAYER_TYPE_HARDWARE`). Its `RenderNode` is our recording boundary.
- **Flutter**: replays the scene every frame, with a raster cache that
  keeps a picture once it has been stable for a few frames and is complex
  enough; `RepaintBoundary` is the app's hint.

The browsers tile; the native toolkits replay and leave the cache to the
app. Which of the two this item takes is decided by the read below.

## The work as it was shaped

Kept as written before the read; the mechanism it expects is not the one
the read picked.

1. **The read.** A probe, built from scratch with neutral content, that
   reproduces the shape above: a scroller of about 30 blocks of mixed rich
   text in a column, driven by a frame loop at a fixed speed (not by hand),
   on a release client. Read on the SM-T500, then the TV and the desktop:
   - the probe against the 40-line field of text-rasterizer-findings on
     the same build, to find whether anvil changed the cost of a glyph
     quad;
   - the same frames with the text hidden (fills and draws only) and with
     the fills hidden (glyphs only), to split fill from glyphs;
   - one `<text>` per block against a node per span, at the same glyph
     count, to cost the draw count alone;
   - the cadence hold on and off, and the GPU clock read from sysfs where
     the tablet exposes it, to answer whether the figure is clock-bound;
   - the content under one `repaintBoundary="snapshot"` per message, to
     price the cache an app can already ask for.
   The pictures are checked before the numbers count (GUARDRAILS 10).
2. **The mechanism, from the read.** If the cost is redrawing the same
   content every frame, a scroller caches its content: tiles of the
   scrolled content, rasterized once, composited at the scroll offset, and
   re-rasterized only where content damage lands, with paint-viewport-culling's
   stage 3 as part of it. It is explicit by the API rule: an option on the
   scroller with an observable (tiles held, tiles rastered per frame in
   `get_stats`), and a default the read justifies. If the cost is a
   regression in anvil, or the fill of the full window, the fix goes there
   instead and this item changes to say so.
3. **The guidance.** What content to put under a snapshot boundary in a
   long scroller (a finished message, a code block), in
   `packages/components/AGENTS.md` or its scroll topic, given what a
   boundary taller than the GPU's texture limit does today (to be read,
   with the limit each device reports in `/gpu`).

The tile mode must interact cleanly with
[pixel-snap-scroll-and-js-motion](../backlog/pixel-snap-scroll-and-js-motion.md): a
tile composited at a scroll offset is rounded the way the scroll is.

## Done looked like, as shaped

- The probe and its read are in `notes/`, with the cost split into fill,
  glyphs, draw count and clock on the tablet, the TV and the desktop.
- The scroll of the shape above holds the refresh rate on the SM-T500 with
  no missed presents across three runs, through the mechanism the read
  picked, and its picture checked.
- The mechanism has its knob, its observable in `get_stats`, tests in CI,
  and the components docs and AGENTS files describe it.

## What the read found

The read is [scroll-content-read](../notes/scroll-content-read.md): the
probe, the method, every run and what each batch says. In short:

- The GPU time per frame on the SM-T500 is the governor's operating
  point, 11 to 13 ms for 3 snapshot quads, for 1531 instances and for
  twice that. Drawing less does not lower it, and a cache of the content
  does not.
- The missed presents followed the mounted node count: every row over
  the 2783-node tree missed, every row over a few hundred nodes did not.
  The cause was the frame record's stats bookkeeping, which walked the
  whole mounted tree (and every residency grid cell) on every rebuilt
  frame for counters it could read in constant time: about 1.7 ms of UI
  thread per frame at 2783 nodes on the tablet, outside every measured
  phase.
- Frame pacing was not the cause: the same rows under `swapPaced` miss
  more.

## What was done

1. **The per-frame walks are out of the frame record**
   (`lattice/src/plugins/draw.rs`, `flux::gui::tree::node_total`,
   `Spatial::region_traffic`). This is the fix for the symptom.
2. **anvil keeps its walk's buffers between draws** (`Walked` owned by
   the executor, `recycle`, a retained-capacity ceiling). It halves the
   raster thread's page faults on the desktop and shows nothing on the
   tablet.
3. **An opaque rect over the whole target as a frame's first draw is the
   frame's clear color** (`anvil/src/renderer/walk.rs`, `clear_color`),
   the clear scissored to the target. A fifth off the GPU time of the
   rich row on the tablet, the empty scroller from 8.0 to 3.2 ms.
4. **A snapshot boundary over the texture limit paints as if it had no
   boundary** (`alloy/src/rendertree/boundary.rs`): culled, no raster
   attempt, one warning while it lasts, `snapshotInline: true` on the
   tree record.
5. **Snapshot textures are in the inventory**: `/gpu` entries labelled
   `snapshot` with a `node` field, counted in `/stats` `textures`.
6. **An engine thread keeps its name on Android**
   (`ore::threads::keep_name`, called at the start of `sol-raster`,
   `sol-ui` and every thread `flux::engine_thread` spawns).
7. **The guidance** is in `packages/components/docs/scroll-view.md`, the
   over-limit contract in `packages/core/src/types.d.ts`,
   `docs/guides/performance.md`, `packages/core/agents/performance.md`
   and `packages/cli/agents/debugging.md`.

## Decided during the work

After the maintainer's go on the plan (2026-12-23), by the coordinator,
each on a measurement or a review finding:

- **No tile cache, and no stage 3 of paint-viewport-culling.** On the
  read: a snapshot per message trades 1531 instances for fill of the
  same area at the same GPU time and holds 108 MiB for thirty messages.
- **The frame pacing question is closed.** The plan's open question
  proposed that the vsync-locked release's 8 ms start delay left too
  little margin to the compositor's latch. The `swapPaced` rows refuted
  it (9 to 18 misses per window against 5 to 14), so nothing changes in
  frame timing and no pacing item was touched.
- **Not the draw calls.** The raster thread's CPU on the tablet is the
  same for 2, 9 and 19 calls; the batch analysis stays in the note.
- **The folded clear is scissored to the target.** The first review
  found that an unscissored clear colored framebuffer storage outside
  the target (seen as the tablet's last glass column). Rejected: leaving
  it, because the column would flip between black and the background
  whenever a frame does not fold. The column itself is an older defect,
  [window-edge-column-undrawn](../backlog/window-edge-column-undrawn.md),
  about the window's size and not about scrolling, so it is its own
  item.
- **`flux::engine_thread` spawns the thread itself**
  (`engine_thread(name, js_limit, f) -> io::Result<JoinHandle<T>>`), so
  keeping the name is the thread's first statement and a new caller
  cannot forget it. A review finding on three copies of the same call;
  five callers adapted.
- **A test seam on a shipped type**: `Context::test_draw_in_storage`,
  doc-hidden like alloy's other `test_*` seams, because no existing route
  lets a test read framebuffer storage outside a target. Rejected: a
  feature gate, which CI would have to enable for the test to run at
  all.
- **The guidance says less than planned.** With the walk gone, node
  count costs nothing per frame, so "fewer nodes first" is not in it.
- **The on-screen stats overlay counts registered textures only**, while
  `/stats` also counts snapshot textures; counting them per frame would
  need a walk. Documented in `debugging.md`.
- **The viewport of the probe is the whole window**, the heavier case
  than the symptom's.

## Done, against the floor

The final build on the SM-T500, cadence hold off, three windows of 10 s
per run: the rich row misses 0 presents in nine windows over three runs,
at 59.9 to 60.1 fps, with the UI thread at 17 to 18 percent of a core
(26 to 28 before) and 10.4 to 10.6 ms of GPU busy time per frame (11.3
to 12.9 before); the empty scroller 0 in six windows. Four icons per
header 0, 0, 1; two copies of the column 2, 6, 0 at 59.4 to 60 fps
(51 fps and 76 to 91 misses before). Every picture was checked on the
glass, the last pixel column included. The reviews: four rounds, the
last passing; the clear fold also read on Windows over ANGLE and D3D11.

"No missed presents across three runs", as shaped, was read against the
empty scroller, which missed 0 to 2 per window on the first client; on
the final build both read 0.

## Not done here

- The TV read: the TV was not available. A line in `tiny.md`.
- The glass on Windows for the clear fold: the PC's desktop was locked,
  so the window's own framebuffer was read through the window tap
  instead. One look at the PC is owed (the theme-toggle example: the
  background white in light mode, near-black blue-grey in dark mode).
- A second thread that shows as `sol-ui` on Android (a thread spawned
  from the UI thread with no name of its own): a line in `tiny.md`.
- Scroll applied on the raster thread to retained recordings, the part
  of a browser's compositor that would apply here (a scroll that does
  not wait for a busy JS thread): a direction, not shaped, not filed.
