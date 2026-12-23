---
title: Desktop GPU frame time reads the refresh period on a light scene
description: On a discrete desktop GPU under Wayland at 60 Hz, gpuFrameExecMsPerFrame reads 15-16 ms for a light scene that misses no present, and the same figure feeds the cadence hold; the plan probes three causes on every desktop GL stack (the thread blocks in the span, the span's tail is submitted at the swap, the GPU waits for the back buffer), and times the frame as one span with its tail flushed before the present; the planned split into a content span and a window span was reversed when the probe showed the time it moved belongs to the first command into any other target after a saturated draw.
created: 2026-12-21
---

# Desktop GPU frame time reads the refresh period on a light scene

## Symptom

A light scene (about a hundred draws, a few gradients, a few dozen small
tessellated paths) on a discrete NVIDIA GPU under a Wayland compositor at
60 Hz reports `gpuFrameExecMsPerFrame` of 15-16 ms, with no missed present
and no fence timeout. The debugging guide
(`packages/cli/agents/debugging.md`) says a figure near `periodMs` means
the GPU is the bottleneck. Nothing else agrees with that here.

## What the code does

Off Android, the frame's GPU time is one `TIME_ELAPSED` query around the
window draw (`alloy/src/raster/frame.rs`, `pass_timer.begin` before
`draw_to_window`, `end(Timed::Frame)` after). The swap is outside the
span. But on a stack with implicit sync, the first command that touches
the window's back buffer can wait on the GPU until the compositor
releases that buffer. That wait is inside the query, so the span reads the
refresh interval instead of the work. This is one of three causes the
plan's probe separates; none is measured yet.

This is the fault already found on Adreno and fixed there with
`EGL_ANDROID_get_frame_timestamps` (`alloy/src/frame_timestamps.rs`,
[android-frame-gpu-time-from-egl-timestamps](../done/android-frame-gpu-time-from-egl-timestamps.md)).
The desktop path has no such replacement.

## Why it matters beyond the stat

The same figure is the GPU term of the cadence controller
(`alloy/src/app.rs`, `gpu_micros` into `on_present`; `alloy/src/cadence.rs`
reads `max(cpu, gpu)` as the frame's cost and, under a pipelined chain,
as evidence for a rise). A GPU term that reads one period can hold a
light app at half rate where the hold is `Auto`. Related, not the same:
[3d-low-end-gpu-performance](../backlog/3d-low-end-gpu-performance.md) records
erratic `gpuFrameExecMs` on Android;
[stats-present-interval-jank](../backlog/stats-present-interval-jank.md) is about
averages hiding spikes.

## Facts checked for the plan

- Every target asks for a GLES 3.0 context (`ore/src/window/open.rs`,
  `configure_opengl`). The desktop stacks are: the native GLES driver
  through EGL on Linux (Wayland or X11, NVIDIA or Mesa), ANGLE over D3D11
  on Windows, ANGLE over Metal on macOS (and iOS). A GLES context
  gets its timer from `GL_EXT_disjoint_timer_query`
  (`alloy/src/gl/timing.rs`). Whether ANGLE over Metal lists it, and what
  `gpuFrameExecMs` reads on Windows and macOS today, is not checked; the
  probe prints both.
- On every stack with a single-sample window (all desktops), the frame
  already draws offscreen first and writes into FBO 0 once, last: the rig
  draw and its resolve (`gl/draw.rs`, `draw_and_resolve`), the shader
  layer and the window shader's pass (`raster/compose.rs`,
  `draw_to_window_shaded`), the patch layer and its copy
  (`draw_window_patch`). Only the multisampled fast path (Android) draws
  the content straight into FBO 0.
- The buffer age is asked before the span (`DamageTracker::route`), the
  present fence wait too. The overlay and the swap come after it.
- anvil flushes inside the window draw on every platform when a frame has
  a group pass or an inline layer (`anvil/src/renderer/exec.rs`, three
  `gl.flush()` sites, the Adreno 610 entry). So a frame's `glBeginQuery`
  can reach the GPU at once while its `glEndQuery` waits in the client's
  buffer until the swap.
- The raster thread already measures the CPU side of the span (`draw_ms`
  in the 1/s `[alloy] raster:` debug line).
- glow 0.17.0 has `query_counter` (with the EXT fallback) and
  `get_parameter_i64`; it has no `glGetQueryiv`, so the counter bits of a
  target are not readable through it.
- The hold is `Off` by default where a mouse is present
  (`lattice/src/cadence.rs`, `default_for`), so the desktop harm needs
  `Auto` (an app's choice, a desktop without a mouse, or
  `SOLIDRT_CADENCE_HOLD=auto`). There, after one long interval, a GPU term
  of 15.6 ms at a 16.67 ms period gives an estimate of 2, the hold rises to
  2, and the step down never fits (`15.6 + 2 > 16.67`).
- The sentence "hold against periodMs ... the GPU is the bottleneck" is in
  the `get_stats` tool description (`packages/cli/src/mcp/main.ts`), not
  in `packages/cli/agents/debugging.md`. The guide has the paragraph on
  what the figure spans on Android.
- The same reading exists on the Mali-T860 TV
  (`okf/notes/gpu-driver-faults.md`, open check "Timer queries around
  every pass, on Mali": 20.0 and 40.0 ms, whole periods).

## Prior art

- Chromium (`ui/gl/gpu_timing.cc`): one timer type per context, chosen
  from the extension (`GL_EXT_disjoint_timer_query`) and the counter bits
  (`glGetQueryiv(GL_TIMESTAMP_EXT, GL_QUERY_COUNTER_BITS_EXT)`);
  `TIME_ELAPSED` where the timestamp target has no bits or the context is
  below GLES 3.0; every read is checked against the disjoint flag, after
  its availability. It times passes of the GPU service, never a span over
  the swap or the buffer acquire.
- Android Frame Pacing (Swappy, `games-frame-pacing/opengl/EGL.cpp`): a
  sync fence is inserted before each swap, and a waiter thread's wall
  time on it, from when it starts on that fence (after the previous one
  completed) to its signal, is the frame's GPU time: in effect its
  completion minus `max(fence insert, previous completion)`. The Android
  path here already has this shape (`alloy/src/frame_timestamps.rs`).
- Godot (`servers/rendering/renderer_viewport.cpp`,
  `viewport_get_measured_render_time_gpu`): two GPU timestamps,
  `vp_begin` and `vp_end`, around `_draw_viewport`, the viewport's render
  into its render target; the blit to the screen is issued later
  (`blit_to_screen_list`), outside the measure.
- Three.js (`src/renderers/webgl-fallback/utils/WebGLTimestampQueryPool.js`,
  the GPU timers that replaced `resolveTimestampsAsync`): while a timer
  runs, a `TIME_ELAPSED` query measures the render and compute calls; the
  query restarts at every timer's begin and end, and a timer's time is the
  sum of the queries that ran inside it.
- Unity (Manual, "FrameTimingManager"): `gpuFrameTime` is the span from
  the frame's first submit to a GPU timestamp at its completion; the
  manual lists GPU frame time as unsupported on Linux OpenGL and WebGL,
  and says that on tile-based GPUs it can read larger than the frame time
  under heavy load.

All five were read at their sources on 2026-12-23 (chromium/src main,
gamesdk main, godot master, three.js dev, the Unity 6.7 manual).

The shape they share: time the work the engine issues into its own
targets, and add spans where there are several; Godot leaves the copy to
the screen out, and none of them opens a span across the present.
Deviation: the window write is timed here too, as a span of its own,
because a window shader's pass draws its whole cost into FBO 0 and cannot
be left out.

## The three causes the probe separates

- **H-cpu.** The raster thread blocks inside the span (the first window
  command takes the back buffer). Sign: the span's CPU wall time is near
  its query.
- **H-submit.** The span's tail waits in the client's command buffer until
  the swap, which blocks first. Sign: a `glFlush` after `glEndQuery`
  brings the reading down; a frame with a flush inside the span reads
  long, one without reads short.
- **H-buffer.** The GPU waits at the first window command until the
  compositor releases the buffer (implicit or explicit sync). Sign: the
  GPU timestamps before and after that one command are a wait apart, and
  the CPU did not block.

## Decisions

1. Chose to probe first with a standalone example
   (`alloy/examples/frame_time_probe.rs`) that mirrors the raster frame;
   rejected instrumenting the raster thread, because a probe needs phases
   that the product path must not carry, and the two existing probes
   (`present_fence_probe`, `timer_attribution_probe`) are this shape.
2. Chose `TIME_ELAPSED` spans only in the product; rejected a `TIMESTAMP`
   pair as the measure, because a timestamp pair has the same wait
   between its ends, and a stack may give the timestamp target no bits
   (to be read by the probe), which would make two mechanisms. `TIMESTAMP`
   marks are used in the probe only, to find where the wait is.
3. Chose to time a frame as two spans in sequence, a content span (the
   offscreen draw) and a window span (the write into the window
   framebuffer), added into one figure; rejected one span moved to start
   later, because the content must stay timed and `TIME_ELAPSED` cannot
   pause.
4. Chose to issue the first window command of the frame between the two
   spans, outside both (the "acquire"); rejected issuing it at the frame's
   start, because a frame that touches FBO 0, leaves and comes back costs
   a tiler a load and a store of the window, and is the pattern of the
   Adreno 610 entry.

**Decisions 3 and 4 reversed (2026-12-23).** Their premise, that the GPU
waits for the window's buffer at the first window command, was refuted by
the probe on the NVIDIA desktop (okf/notes/desktop-gpu-frame-time-probe.md,
slot 3): when the GPU is saturated, about 1 ms passes at the first command
into another target after the rig draw, whatever the target. DS's
one-pixel clear of a scratch target carries it (0.965 and 1.054 ms) and
the bind of FBO 0 right after it 0.002 ms; LM's resolve into the layer
carries it (1.026 and 1.017 ms) and its bind of FBO 0 0.002 ms; LE (the
content span ended before that command) reads its reference (20.346 and
20.183 ms) where L1 reads 21.373 and 21.203. The bind (C against D1, CF
against DF: 0.7 to 1.1 ms) changed a reading only by cutting the measure
at that command on the rig route, so the same work read about 1 ms apart
by route (L1 against DF): one concept, two figures. Chose instead: one
span from the frame's first command to the end of its window draw, with
the flush before the present (decisions 5 and 7 stand). Rejected: the bind
on the rig route only (the two figures again); two spans without an
acquire (B and C read the same: 21.209 against 21.215 ms at the over load,
0.508 and 7.822 at light and half). The figure then includes the
saturated GPU's millisecond, as elapsed time does; a CPU wall from finish
to finish (phase G) reads the same or more. The reading that would reopen
the split on another stack: A3's S2-S1 large at the clear of FBO 0 while
DS's stays near zero (the time tied to the window, not to the switch).
5. Chose one `glFlush` after the window span on the routes of a
   single-sample window; rejected it on the multisampled fast path,
   because there a flush before the overlay and the swap splits the
   tiler's window pass. Placed by the second probe slot (2026-12-23):
   after the frame's last window command, directly before the present,
   which read the same as right after the window span on this desktop
   and splits no window pass on a single-sample tiler.
6. Chose to apply the split on every route and every target where the
   query path runs (also Android without armed frame timestamps);
   rejected a per-vendor or per-platform switch, because the fault is
   found by behaviour and the split costs one query. `cfg(target_os)`
   stays out of alloy.
7. Chose to keep an element (the acquire's form, the flush) only when the
   probe shows it changes the reading on at least one stack, in this
   fixed order of preference for the acquire: bind only, a scissored
   one-pixel clear, that clear plus a flush. Rejected shipping all three
   unmeasured.
8. Chose no runtime self-test for this fault; rejected one like
   `attribution_probe`, because a window span that reads one period is
   also what a GPU-bound frame reads, so a startup test cannot tell them
   apart without presenting frames. If the probe finds a stack where no
   placement reads the work, that is a stop (see Steps, step 3).
9. Chose to keep the public stats as they are (`gpuFrameExecMs`,
   `gpuFrameExecMsPerFrame`); the figure is the frame's one span (after
   the reversal of decisions 3 and 4). Rejected a second stat for the
   window span: one concept, one figure, and the Android path has one.
10. Chose that a frame with one span dropped (the wall-clock bound, a
    disjoint event) reports no figure; rejected reporting the rest,
    because a partial sum is a guess.
11. Chose to leave `alloy/src/cadence.rs` and `alloy/src/app.rs`
    unchanged; the controller is right when its GPU term is. A cadence
    test records the scenario.
12. Chose the Android timestamp path unchanged; `PassTimer::hold` keeps
    covering the frame there.

## Decisions that need the maintainer

- **The macOS windowed read.** The Mac mini has no window server session
  over ssh (`ssh mikmac` opens no window), so the probe's windowed phases
  and the in-situ read cannot run there without someone at its screen.
  Recommendation: the lane runs Linux (Wayland; XWayland was dropped, see
  the probe note) and Windows alone, runs the headless parts on the Mac by ssh (the extension string,
  the offscreen spans, the tests), and asks for one session of about 15
  minutes at the Mac at the end of the lane; the item is not done before
  that read.
- **The TV.** The Mali-T860 TV shows the same reading, and the split
  reaches its path if its frame timestamps are not armed (not checked: no
  log of that device was read). Recommendation: one read on the TV if the
  maintainer says it is free; if not, the open check in
  `okf/notes/gpu-driver-faults.md` stays open with the new span named.

No public name or shape changes, and no new dependency.

## Design

No new public API. The `.d.ts` files do not change. (As built after the
reversal of decisions 3 and 4; the two-span design is in the history of
this file.)

### alloy/src/gl/timing.rs (placement: frame timing, alloy)

```rust
pub enum Timed {
  Pass { target: u64 },
  /// The frame, from its first command to the end of its window draw.
  Frame,
}

impl PassTimer {
  /// Open the frame's span; without the timer or room, the frame is held.
  pub fn begin_frame(&mut self, gl: &glow::Context);
  /// End it. True when a query was closed, so the caller can flush.
  pub fn end_frame(&mut self, gl: &glow::Context) -> bool;
}
```

`begin`, `end` and `hold` stay for passes and for the Android path. The
span order is a pure state type (`Span { Idle, Pass, Frame, Held }`), and
the queries in flight a pure `SpanQueue<Q>`, so both are tested with no GL
context. A pass's end closes nothing while the frame span is open or held
(before this item a pass inside the frame span ended the frame's query).

The fold of retired spans into a frame figure is a pure type here,
`FrameFold { passes, spoiled }`: `pass`, `spoil`, `frame(micros) ->
Option<FrameExec>` and `reset`. `FrameExec` carries the frame's span
(`frame_micros`, what `frame_exec_micros` counts) and that plus the passes
retired since the last frame (`with_passes_micros`, the cadence term).
`poll` reports a dropped span (the wall-clock bound, a disjoint event)
with no value, and a sweep that reads a disjoint event voids every span
still in flight, so the fold spoils or resets: a frame with its span
dropped reports nothing (decision 10). The fold is cleared while the frame
timestamps are armed.

### alloy/src/raster/frame.rs, resources.rs, mod.rs

- `frame.rs`: `begin_frame` in place of `begin`; `end_frame` in place of
  `end(Timed::Frame)`; when it returns true, the sink is the window and
  the window is single-sample, one `glFlush` directly before the present,
  after the overlay and the taps (decision 5). The comment names the
  register entry.
- `resources.rs`: `harvest_pass_timings` feeds `FrameFold`;
  `frame_exec_micros` adds `frame_micros`, `last_frame_gpu_micros` takes
  `with_passes_micros`. The armed-timestamps arms stay.
- `mod.rs`: `pending_pass_micros` becomes the `FrameFold`.

`gl/draw.rs` and `raster/compose.rs` are unchanged: every helper restores
the binding it found (`draw_and_resolve`, `draw_offscreen`, `run_pass`,
`create_layer_target`, the patch route's invalidate, the fast path).

### The register entries that apply (okf/notes/gpu-driver-faults.md)

- Open check "Timer queries around every pass, on Mali" (angle
  bindCompleteFramebufferForTimerQueries, skia
  flush_queries_before_deleting_or_unbinding_fbo): the frame span crosses
  the frame's framebuffer switches, as before the item. Device check: the
  TV read, if given.
- Our find, fbo, Adreno 610 (a frame that leaves the multisampled window
  and comes back): the fast path gets no flush (decision 5).
- Our find, sync, ANGLE over D3D11 (a command made after the swap reaches
  the GPU late, flush at once): the same class as H-submit; the Windows
  probe run reads it.
- angle finishDoesNotCauseQueriesToBeAvailable (NVIDIA): the probe polls
  availability after its `glFinish`, it does not assume it.
- chromium 272 (a deleted `TIMESTAMP` query id is not reusable on
  Adreno): `TIMESTAMP` stays out of the product (decision 2).

The fix adds a new entry under "Our finds" (path `sync`): what the probe
read, the stack, the driver version, the code site.

### Docs

- `packages/cli/src/mcp/main.ts`, `get_stats`: what the figure spans on
  each path (query path: one span, GPU time elapsed, with the saturated
  GPU's millisecond named; Android: queue to rendering-complete), and that
  a figure near the period means a GPU-bound frame only when
  `missedPresents` or `fenceTimeoutsPerSec` agree (`slowFrames` counts the
  JS thread only).
- `packages/cli/agents/debugging.md`: the same, in the paragraph that
  holds the Android sentence.
- `okf/design/frame-timing.md`, D9 paragraph: "elsewhere that query"
  becomes the one span and what it includes.
- `okf/notes/gpu-driver-faults.md`: the new find; the Mali open check
  updated with what was or was not read.

## The probe (step 1 of the implementation)

`alloy/examples/frame_time_probe.rs`, run with
`cargo run -p alloy --release --example frame_time_probe`. It opens the
window and the GL surface through ore as `present_fence_probe.rs` does
(GLES 3.0, swap interval 1) and draws each frame as the raster thread
does: buffer age asked where the extension is, a multisampled rig
framebuffer drawn, one resolve blit into FBO 0, swap, a fence after the
swap with a flush, a wait at depth 2.

Workload: one quad with the heavy fragment loop of `attribution_probe`,
its iteration count set per load. The reference cost of a load is that
quad into the rig inside a `TIME_ELAPSED` query closed by `glFinish`
(the method the attribution self-test trusts), median of 20; the
resolve's reference the same way into a texture framebuffer. Three
loads, set from the reference: light (under 1 ms), half (0.5 period),
over (1.3 periods).

It prints first: `GL_VENDOR`, `GL_RENDERER`, `GL_VERSION`, the video
driver, whether `GL_EXT_disjoint_timer_query` is listed, whether a
`TIMESTAMP` query answers a nonzero value and no GL error (behaviour, as
the counter bits are not readable), the refresh period.

Phases, each 60 warm-up frames then 300 measured, at each load; per
figure the median, p10 and p90:

| Phase | What is issued | Separates |
|---|---|---|
| A | the span as today: begin, rig draw, resolve into FBO 0, end | the fault itself |
| A2 | A with a `glFlush` after the rig draw (anvil's layer flush) | H-submit: long only with a flush inside |
| A3 | A with `TIMESTAMP` marks S0 before the rig draw, S1 after it, S2 after the first FBO 0 command, S3 after the resolve | H-buffer: `S2 - S1` is the wait |
| B | A, then `glFlush` after the end | H-submit |
| C | two spans: content (rig draw), window (resolve); no acquire | the split alone |
| D1 | C with acquire = bind FBO 0 only | acquire form |
| D2 | C with acquire = scissored one-pixel clear | acquire form |
| D3 | C with acquire = that clear plus `glFlush` | acquire form |
| E | the best of C to D3, plus `glFlush` after the window span | the full design |
| G | no query: `glFinish`, draw, `glFinish`, the CPU wall between | a bound that needs no query |

The fix round (2026-12-23) replaced E, whose base was picked from noisy
readings, with fixed phases: CF (C plus the flush) and DF (D1 plus the
flush, the product's rig route); added OF and OP (the flush after the
window span against the flush after an overlay draw, before the swap),
L0 and L1 (a layer route with FBO 0 bound inside the content span, and
with the layer left bound), and a repeat block (C, D1, CF, DF at the
over load, interleaved, three rounds). A row with a changed drawable, an
unpaced window or too few samples gets no verdict, and the references are
read again at the end of the run (the probe's doc).

After the reversal of decisions 3 and 4 the probe has a product phase, P
(one span, an overlay draw, the flush before the swap), a load near the
period (0.9) for P and DS, and a `--fullscreen` option; its default run
is P, A, A3, DS and G, and the phases that reversed the design (C, D1,
D2, D3, CF, DF, LM, LE, the repeat block) run by name.

In every phase it also records the CPU wall of the whole span, of the
first FBO 0 command alone (H-cpu), and of the swap; and the presents per
second (frames over the wall time of the phase).

A reading is right when, at all three loads, it is within the larger of
0.5 ms and 15% of the reference (rig plus resolve), and the light load
reads under a quarter of the period. The output ends with one table per
load and one verdict line per phase.

Runs (release only):

- this desktop, Wayland (NVIDIA RTX 3070, Hyprland, 60 Hz);
- this desktop, SDL's x11 driver under XWayland: dropped, the runtime
  opens no window under that driver here
  ([x11-driver-window-fails-nvidia-egl](../backlog/x11-driver-window-fails-nvidia-egl.md));
- the Windows PC (`ssh evelien`, GTX 1650, ANGLE over D3D11), launched
  as the windowed bench was;
- the Mac mini (ANGLE over Metal): the printout and the offscreen
  references by ssh if a headless context is enough; the windowed phases
  with the maintainer at the screen.

No Mesa desktop GPU is known to be reachable; the plan says so in the
note rather than claim it.

The results go in `okf/notes/desktop-gpu-frame-time-probe.md`: the tables
per stack, the cause found, the elements kept (decision 7).

## Overlap with the wave

Agreed in the wave's plan review (2026-12-23); the alloy and CLI files
this plan names were checked against main (b8d6fb2a) and wave 1 changed
none of the alloy ones.

- [2d-skeletal-sprites](../done/2d-skeletal-sprites.md) works in alloy (a
  stand-in draw inside a layer's existing pass, `gl/pass.rs`,
  `raster/cmd.rs`, `raster/targets.rs`). Its plan keeps out of
  `gl/timing.rs`, the window route of `gl/draw.rs` and `raster/frame.rs`,
  and adds no pass; this item owns the frame spans. Both may touch
  `raster/mod.rs` (here `pending_pass_micros` becomes the `FrameFold`):
  a text merge.
- [2d-group-axis-scale](../done/2d-group-axis-scale.md) and 2d-skeletal-sprites
  read `gpuFrameExecMsPerFrame` on the desktop for their before and
  after numbers. They take both sides on one build of this code, so
  this lane need not land first; if it has, their numbers are the
  better for it.
- The CLI: this item edits one sentence in the `get_stats` description
  of `packages/cli/src/mcp/main.ts` (`:317`) and one paragraph in
  `packages/cli/agents/debugging.md`. No other item of the wave edits
  either file. Outside the wave, `lane/tap-aim` (uncommitted in its
  worktree) edits both: a text merge for whoever lands second.
- A device read of `gpuFrameExecMs` by another lane on Android is not
  affected: that path is the frame timestamps.
- Machines: this lane and subprocess-process-group both use the Windows
  PC and the Mac mini. The Mac mini has 6.6 GiB of free disk
  (2026-12-23): its headless part builds one release example of alloy
  in one target directory, after a `df`, and removes it; the two lanes
  do not build there at the same time.

No shared helper, so nothing for a base commit.

## Tests

- `alloy/src/tests/frame_spans.rs` (new, pure): the `Span` order (a pass
  inside the frame span or a held frame is not timed and its end closes
  nothing; a frame's end closes nothing while a pass is open; a held frame
  issues nothing), the `SpanQueue` (the frame booked as one span, its
  query back to the free list; a frame without a query held; a disjoint
  read voids the spans in flight), and `FrameFold` (the span plus the
  passes; a dropped span gives no figure and the next frame is whole; a
  reset drops stale passes).
- `alloy/src/tests/cadence.rs`: a pipelined stream with one long interval
  and a GPU term of 15.6 ms at a 16.67 ms period rises to 2 and does not
  step down; the same stream with 1.5 ms stays at 1.
- `alloy/tests/frame_spans.rs` (new, `harness = false`, headless GL):
  frames on the rig route, the shaded route and the patch route leave no
  GL error, and `frame_exec_micros` (where the timer is on) grows by at
  most the wall time and `pass_exec_micros` does not grow from frame
  spans. Where the timer is absent the test says so and checks the GL
  error only.
- Commands: `cargo test -p alloy --lib`, `cargo test -p alloy --test
  frame_spans`, `cargo clippy -p alloy`, `bun run sol check` (the tool
  description is TypeScript), `bun scripts/audit.ts`. CI runs alloy's
  tests in its `Test` step. Never `make test`.

## Device runs and measurements

- The probe runs above.
- In the real client, release build, on each stack: a light scene written
  from scratch in the scratchpad (about a hundred rect and text draws, a
  few gradients, a few dozen small paths, one opacity group so a layer
  flush is in the frame), and the same scene with a full-window shader
  target whose loop count makes it GPU-bound. Read `get_stats` twice,
  five seconds apart: `gpuFrameExecMsPerFrame`, the `frames` delta over
  the `timeMs` delta, `slowFrames`, `fenceTimeoutsPerSec`. Then the light
  scene under `SOLIDRT_CADENCE_HOLD=auto`: `cadenceHold` stays 1.
- Before and after, same build flags (the per-frame path rule): the
  raster line's `draw` and `present` ms and the presents per second on
  the light scene and on the effects bench routes, on this desktop and on
  Windows. The cost to show is one more query, the acquire and one flush.
- A wrong picture: the acquire and the flush touch the window, so on each
  stack the light scene's window snapshot is compared with the snapshot
  of the build before (pixel equal), and on Windows and macOS the person
  at the screen looks once for flicker or a stale frame (one look per
  machine, collected at the end).
- The TV only if the maintainer gives it.

## Done looks like

- The probe note holds the tables for Wayland, XWayland (or the reason it
  was dropped), Windows and macOS, and names the cause per stack.
- On this desktop the light scene reads a `gpuFrameExecMsPerFrame` within
  the probe's tolerance of its reference and under a quarter of the
  period, with 60 presents per second by the frame-count delta; the
  GPU-bound scene reads at or above the period and its present rate
  falls with it. The same on Windows and macOS.
- Under `SOLIDRT_CADENCE_HOLD=auto` the light scene stays at hold 1.
- The tests above exist and pass; clippy and the audit are clean.
- The tool description, the guide, the frame-timing design and the
  register say what the figure spans, and the register has the new find.
- The before and after per-frame numbers are in the report.
- The item is in `okf/done/` and the index is regenerated.

## Steps

1. The probe example, and its run on this desktop (Wayland, then
   XWayland). Write the note with the tables.
2. The probe on Windows; the headless part on the Mac.
3. Read the tables against decisions 3 to 7. If one placement reads right
   on every stack measured, go on. If a stack has no placement that reads
   right, stop: write the tables and a recommendation into the wave
   file's open questions, and do the steps that do not depend on it.
4. `Span`, `FrameFold`, the three `PassTimer` methods, the pure tests.
5. The frame site and the flush in `raster/frame.rs`, the harvest in
   `raster/resources.rs`. The headless GL test. (The route changes in
   `gl/draw.rs` and `raster/compose.rs` were built and removed again with
   the reversal of decisions 3 and 4.)
6. The cadence test.
7. The in-situ reads and the before and after numbers on this desktop,
   then Windows.
8. The docs: the tool description, the guide, the design document, the
   register.
9. The macOS windowed read with the maintainer, and the TV if given.
10. Audit, clippy, move to `okf/done/`, regenerate the index.

## Findings

- Before this item a pass's `end` closed whatever span was open: a pass
  inside the frame's span (its `begin` declined) ended the frame's query
  and booked it as the pass, and under `hold` its `end` released the
  hold, so the passes after it in the frame were timed. With `Span`
  (`alloy/src/gl/timing.rs`) a pass's end closes nothing while a frame
  span is open or held, and a frame's end closes nothing while a pass is
  open. A pass inside a pass still ends the outer one (`pass_ends` from
  `Pass`); no site nests passes.
- SDL's x11 driver opens no window here: a backlog item of its own,
  [x11-driver-window-fails-nvidia-egl](../backlog/x11-driver-window-fails-nvidia-egl.md).
- A `TIME_ELAPSED` query object cannot be reused as a `TIMESTAMP` one (a
  query keeps the target of its first use; the begin is
  `GL_INVALID_OPERATION`): the probe keeps two pools. The product issues
  no `TIMESTAMP` query (decision 2).
- `slowFrames` counts frames whose JS-thread critical path ran over the
  period, so it does not agree with a GPU-bound frame; the tool
  description and the guide name `missedPresents` with
  `fenceTimeoutsPerSec` as the figures that do.
