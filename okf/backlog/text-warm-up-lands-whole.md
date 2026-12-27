---
title: A text style's warm-up lands whole, moves the atlas once, and settle waits for it
description: A warm-up's cells land in whichever frames come after the worker made them, so a slow worker spreads them over several frames, each growth a separate atlas move that re-records every text; settle does not wait for the glyph worker and nothing asks for the landing frame. Make settle wait for it, have the last warm job ask for one frame, land a warm-up's cells in one atlas move, and let the pixel-snap test count over a settled style.
created: 2026-12-25
---

# A text style's warm-up lands whole, moves the atlas once, and settle waits for it

## Symptom

`packages/core/tests/pixel-snap-motion.test.tsx`, "a number that pops in
from larger moves one way only", expects 4 text rasters and sometimes gets
6 (the assert after `count(MOUNT_READS)`, at app time 266.67 ms, frame
16). Measured on 2026-12-25: 7 and 9 failures in 12 runs on a debug dev
client, 0 in 12 on a CI-profile one, with the JS packages old or new.

The mechanism, each link read in the code (a review on 2026-12-25):

- Warm jobs are submitted with `done: None`
  (alloy/src/rendertree/text/glyphs/text_atlas.rs), so a finished job
  latches nothing and asks for no frame.
- Cells land only in `composite::apply_content_changes`, which runs only
  in a frame that passed the demand gate.
- A frame lands only the jobs finished by its start. With a slow worker,
  one warm-up (the 88 ppem style: 284 cells, about 1.0M texels, three
  doublings from 512x512 to 2048x1024) lands over several frames.
- Each landing frame that grows the atlas is one `take_text_atlas_moved`,
  which re-records every text: 4, 6 or 8 rasters for one, two or three
  moves.
- The test builds the one-frame assumption in (`MOUNT_READS` and the
  "+2 for the atlas move" it allows). It races a worker on wall time
  against frames on virtual time.
- `settle` waits for the sort thread (`sort_queue`, `sort_running` in
  lattice/src/settle.rs) but not for the glyph worker, so a settled app can
  still have warm cells queued.

Outside the test: on a slow device a large cold style costs up to three
full re-records and whole-atlas uploads over consecutive frames. An idle
app's warm-up waits for the next frame some other change asks for, so its
move falls in the first frame of the next interaction. On a client on a
display `settle` steps no frame: it can only wait for one that is asked
for.

Found by the review of this item (2026-12-25), each read in the code:

- **A `warmText` on an app at rest does not start.** `request_warm` sets
  the latch, but the requests are taken in `TextAtlas::begin_frame`, which
  only `composite::paint_phase` calls. A frame with no tree change takes
  the reuse path (`PendingFrame::commit` in alloy/src/rendertree/frame.rs)
  and never reaches it. The requests wait for the next rebuild. The pop
  test as planned below (warm, settle, then show) would settle with the
  warm-up not yet sent.
- **A landing that moves the atlas asks for a frame nobody needs.**
  `TextAtlas::insert` sets the latch on a move. For a build's cell that is
  right: the next frame re-records. For `land` it is not: the frame that
  lands reads `take_text_atlas_moved` right after, in the same
  `apply_content_changes`, and re-records at once. The latch then brings
  one more frame, a present of the same picture.
- **The `/settle` reply cannot say that a thread kept it.** `Unsettled`
  holds `raster_queue`, `sort_queue` and `sort_running`, and `describe()`
  names them for a test. The reply built in lattice/src/go/connection.rs
  sends only `demand`, `inFlight`, `timerDue` and `idleDue`: a settle that
  stopped on a thread answers `settled: false` with no reason. With the
  glyph worker in the wait, a large warm-up on a slow device reaches that
  answer.
- `flux:font` lands a request whole (its jobs wait in `Landing` until the
  last is done, flux/src/alloy_plugins/font.rs), but each cell goes in
  with `insert`, and `FontHandle::land` counts a move per insert. It is
  the model for "lands whole", not for "one move".

The order half of the same symptom (the warm-up's glyphs in a hash set's
order, a layout of its own per run) was fixed on its own: `TextAtlas::warm`
takes the glyphs in id order (2026-12-25).

## The hardest requirement

One frame request per warm-up, from the worker thread, with no race and
no frame per job. The worker cannot know which job is a warm-up's last
while the frame that submits it still runs: a build can add a first-sight
style after the worker finished everything sent so far.

Settled: **a warm-up is a batch that is closed before it is sent.** The
atlas collects warm jobs and sends a batch at two points, each in a frame:

1. the styles an app asked for (`request_warm`), in
   `apply_content_changes`, right after the landing. Every frame producer
   runs it, on the reuse path too, which fixes the `warmText` at rest;
2. the styles the frame's builds saw first (`ensure` with `warm`), at the
   end of `paint_phase`.

The worker runs warm jobs in the order sent, on one thread, so the last
job of a batch finishes last. Only that job carries the request: its
`done` sets the frame latch, calls the wake, then counts itself off (the
order of `flux:font`'s `done`: who reads the count at zero finds the frame
asked for). Every other job's `done` only counts itself off. No shared
counter between the threads decides "last".

The atlas has no wake of its own: it holds the latch only. The send takes
it as an argument (`alloy.frame_wake()` is in scope at both send points).
A cancelled or orphaned last job still runs its `done`: one spare frame,
harmless.

Prior art: `flux:font`'s request (a `Landing` that waits for its last job)
for the unit; the sort thread (`submit_order_sort` in
alloy/src/context/order.rs, `OrderCounters { pending, running }`) for the
latch, the wake and the counters settle reads.

## Done looks like

- **A warm-up lands whole.** `land` drains the worker every frame as now,
  but keeps a batch's cells aside until its last job is drained, then
  inserts them all in that one frame, in the order they were sent. So one
  warm-up is at most one frame with a move (one `take_text_atlas_moved`,
  one re-record, one whole upload), and its layout is the same every run.
  The generation may still advance more than once inside that landing (a
  growth per doubling); the frame sees one move. `ensure` takes a cell that
  waits aside instead of making it again (the cell goes in with
  `insert_now`, as a build's does), so a build mid-warm still finds what
  the worker made. `invalidate_fonts` drops what waits.
- **The landing asks for no frame of its own.** A move made by `land` is
  re-recorded by the frame it runs in; only a build's move sets the latch.
- **The last job of a batch asks for the frame that lands it** (the
  section above): once per warm-up, on the stepped and the display host.
- **A `warmText` on an app at rest starts in the frame it asked for**,
  with no tree change (send point 1).
- **settle waits for the glyph worker, as a fact alloy reports.** The
  atlas reports `WarmCounters { pending, running }`, the shape of
  `OrderCounters`: `pending` is the warm jobs sent and not landed (read on
  the UI thread), `running` the ones the worker has not finished (an
  atomic). `PlatformContext` hands them out; flux passes them on, as it
  does `alloy_context`. `Unsettled` gains `warm_queue` and `warm_running`
  and treats them as the sort pair in every `Until`: `threads_drained`
  needs `warm_queue == 0`, `threads_busy` counts `warm_running > 0` (waited
  out on the wall), a batch finished and not landed is a frame's job.
  `describe()` and `describe_work()` name both states. `queued_cells`
  goes; the lib tests read the counters. Warm jobs still do not hold the
  engine: windowless runs, `inFlight` and the engine's exit are unchanged.
- **The drain is bounded by progress, not by a total.** `DRAIN_MAX`
  becomes the longest the drain waits while no thread makes progress
  (renamed for that, same 5 s): the deadline starts again whenever
  `raster_queue`, `sort_running` or `warm_running` went down. One rule for
  the three threads. A caller's wall cap (`/settle?max=`) still bounds the
  whole wait.
- **The `/settle` reply says which thread kept it.** It gains
  `rasterQueue`, `orderSortsPending` and `textWarmsPending` (the names
  `/stats` uses for the first two; 0 when settled). `/stats` gains
  `textWarmsPending` beside `orderSortsPending`. The MCP `settle` tool's
  description (packages/cli/src/mcp/main.ts) names them.
- **The pixel-snap test counts over a settled style.** It calls
  `warmText([{ fontSize: NUMBER_PX }])` after the mount and settles before
  it shows the texts (this is also the app test for the `warmText` at
  rest), expects one raster per text for the mount (2) and none in any
  later read, and drops `MOUNT_READS` and the allowance for a move.
  `packages/cli/agents/testing.md` gains the rule: a count of paint ops is
  taken over a warmed, settled style.
- Tests, each seen to fail with its behaviour broken:
  - lib (alloy/src/tests/glyphs.rs): the latch is set once, after the last
    job of a batch, and not by an earlier job; a warm-up whose jobs are
    drained over several `land` calls inserts nothing until the last and
    then moves the atlas in one landing; `ensure` takes a waiting cell
    (the rasterizer is not asked again); a landing's move leaves the latch
    alone; requests are sent without a `begin_frame`; the counters over a
    font reset.
  - app: `settle` after a `warmText` leaves `textWarmsPending` at 0; the
    pop test as above, 30 of 30 on a debug client.
  - lattice: the drain outlives `DRAIN_MAX` while a count keeps going
    down, and stops after it when none does.
- A release measurement before and after (a bulk path): a full type-scale
  warm-up on a slow device, its frames, its moves and its uploads.
- Docs: the `/settle` paragraph in packages/cli/agents/debugging.md (the
  wait, the new fields), the settle paragraph in
  packages/cli/agents/testing.md, packages/test/AGENTS.md, the headers of
  lattice/src/settle.rs, text_atlas.rs (source 2, and the "holds nothing"
  sentence: a warm job holds no engine, and settle waits for it) and
  worker.rs, the `WARM_CHUNK` comment, the `warmText` comment in
  packages/flux-types/gui/rendertree.d.ts, the doc of
  `apply_content_changes`, and a note in okf/done/text-complete-frames.md
  where its rule changes.

## Before the build (plan steps)

Two readings on the tree as it is, taken before the code. Neither can
change the mechanism above; each decides one thing named here.

1. **What settle will wait for.** Time one style's warm-up (285 cells) at
   16 and at 88 ppem, on a debug and on a release build (a timed lib test
   over the worker), and the wall time of `bun run sol test` before the
   change. After the build, the suite again. Every app test that shows
   text and settles will wait for a first-sight warm-up. If the suite's
   time grows by a part the maintainer would notice, stop and bring the
   numbers: the answer would be a way to turn the first-sight warm-up off
   (a runtime policy, so a public API), and that is the maintainer's.
2. **`sol render --settle`.** It waits for the warm-ups asked before the
   first frame (the HUD's, an app's `warmText`). Read its time before and
   after on an example with a type scale. Report the number; no rule
   hangs on it.

## Decided

Decided by a review at the maintainer's request, 2026-12-25.

- **The warm-job rule of
  [text-complete-frames](../done/text-complete-frames.md) is reversed for
  the frame request and kept for the hold.** One request per warm-up, from
  its last job. The old sentence's reason ("nothing visible depends on
  their landing") still holds for pixels. What it missed: the landing can
  move the atlas, a move re-records every text and uploads the atlas, and
  with no request that cost falls in the first frame of the next
  interaction, at a time no one chose; and on a display host `settle`
  cannot step a frame, so it cannot wait for a landing nobody asked for.
  Rejected: a request per job (a frame per 16 cells for the length of a
  warm-up, on an idle app); a hold as `flux:font` has (it would put warm
  work in `inFlight`, keep `settle({ frames: false })` and an exit waiting
  for an optimization, and bring back the `HoldSource` the atlas lost, an
  engine concern inside the rendertree); keeping the rule and landing
  outside a frame on a wake (a new kind of UI-thread callback beside the
  frame, for what the sort thread already does with the latch).
- **`settle()` and `/settle` wait for the glyph worker, and the drain's
  bound becomes a bound on no progress.** A read after a settle must not
  race a landing: paint op counts, the atlas texture and `/gpu` all change
  with it. The 5 s total is not kept with a larger number: the size of a
  warm-up is the app's choice (its type scale, its strings), so any total
  is a guess, and the cap's stated purpose is a thread that never answers.
  A warm job is at most `WARM_CHUNK` cells, so a live worker shows
  progress every few milliseconds. No measurement decides this; the
  readings in "Before the build" size the cost. Rejected: timing first and
  changing the drain only if the number comes near the cap (the number
  depends on the app and the device, not on us); a cap of its own for the
  glyph worker (a second rule for one concept); leaving settle as it is
  and fixing only the test (the hole stays on real clients).
- **An idle app draws one frame for each warm-up, and no second one.**
  It is the frame that lands the cells, not one that shows them: they
  change no pixel. Without a move it takes the reuse path, one present of
  the same picture. With a move it re-records there and then, while
  nothing else runs. The spare frame a landing's move asks for today goes
  (above). Rejected: asking only when the landing will move the atlas
  (not known until the cells are inserted, which is the landing); no
  frame, landing with whatever comes next (today's behaviour).
- **The unit of a warm-up is the batch, and it lands whole.** This
  replaces the item's first design (cells land in place as they come,
  what does not fit waits for the style's last job). Rejected with it:
  the style as the unit (a type scale of N styles is then up to one move
  per doubling, spread over frames, which is the symptom at a larger
  scale); everything outstanding as the unit (an app that keeps seeing
  new styles never lands, and what waits has no bound); landing in place
  first (the layout then depends on which cells met a full atlas, and it
  is a second landing path beside the one `flux:font` has).

## Rejected

- Growing the atlas once from a warm-up's known cell count: the count is
  known, the sizes are not until rasterized (hinting, darkening, CFF
  bounds), so it is an estimate with tuning constants that falls back to
  today's behaviour when short.
- Stepped hosts blocking in `land` until the worker is done: deterministic
  for every test without a production change, but the test host leaves the
  real landing path, and the hole in `settle` on real clients stays.
- A multi-page atlas whose placements never move (Skia's `GrDrawOpAtlas`,
  WebRender's texture cache): the prior-art answer, but it reverses the
  one-texture decision of the own-renderer work. A direction for the
  horizon, not this item.
- One repack for a landing that grows more than once (a batch insert in
  the packer): the repacks are CPU on a few hundred cells, in one frame;
  the cost this item removes is the re-records and the uploads.

## Involves

alloy: text_atlas.rs (batches, the cells that wait, the counters, the two
send points, `ensure`), worker.rs (its header), composite.rs
(`apply_content_changes`, the end of `paint_phase`), platform.rs (the
counters). lattice: settle.rs, go/connection.rs (the reply),
stats_query.rs. flux: one gui accessor for the counters, nothing else.
packages: the pop test, cli's mcp/main.ts, the docs above.

Placement: the counters and the batch are facts and their execution
(alloy); what settle waits for and how long is lattice's; flux passes a
struct on. Nothing reaches the OS.

About 500 lines with the tests and docs (some 200 of code); the two
readings first, a review, and the release measurement.
