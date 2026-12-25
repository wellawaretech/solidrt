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
full re-records and whole-atlas uploads over consecutive frames, and an
idle app's warm-up waits for the next frame some other change asks for.

The order half of the same symptom (the warm-up's glyphs in a hash set's
order, a layout of its own per run) was fixed on its own: `TextAtlas::warm`
takes the glyphs in id order (2026-12-25).

## Done looks like

- **settle waits for the glyph worker, as a fact alloy reports.** alloy
  counts the warm jobs its worker still holds (an atomic, decremented in
  `done`) and the cells finished but not landed; lattice's `Unsettled`
  waits out the first on the wall and steps a frame for the second, as it
  does for the sort thread. `describe()` names the reason. Warm jobs still
  do not hold the engine: windowless runs and `inFlight` are unchanged.
- **The last warm job asks for the frame that lands it.** It sets the
  frame latch and wakes the pump through `Context::frame_wake` (as
  `flux:font` does in flux/src/alloy_plugins/font.rs), so the landing frame
  passes the gate on the stepped and the display host. Once per warm-up,
  when the atlas's last outstanding warm job finishes, not per job.
- **One warm-up, at most one atlas move.** Warm cells land with
  `insert_in_place` (never a repack); what does not fit waits until the
  style's last job lands and goes in with one `insert`; `ensure` takes a
  waiting cell instead of rasterizing it again. The pattern is documented
  in alloy/src/rendertree/text/glyphs/atlas.rs and `flux:font`'s landing
  does it per request.
- **The pixel-snap test counts over a settled style.** It warms the style
  (`warmText([{ fontSize: NUMBER_PX }])`) and settles before it shows the
  texts, expects one raster per text for the mount (2) and none in any
  later read, and drops `MOUNT_READS` and the allowance for a move.
  `packages/cli/agents/testing.md` gains the rule: a count of paint ops is
  taken over a warmed, settled style.
- Tests: a lib test for the latch on the last job, one that a warm-up
  spread over several landings moves the atlas once, an app test that
  `settle` leaves no warm cell queued, and the pop test as above. The pop
  test passes 30 of 30 on a debug client.
- A release measurement before and after (a bulk path): a full type-scale
  warm-up on a slow device, its frames and its uploads.
- Docs: the `/settle` paragraph in packages/cli/agents/debugging.md, the
  headers of lattice/src/settle.rs and text_atlas.rs, packages/test/AGENTS.md,
  and a note in okf/done/text-complete-frames.md where its rule changes.

## Open questions (the maintainer's)

- This reverses a recorded decision of
  [text-complete-frames](../done/text-complete-frames.md): "Warm jobs no
  longer hold the engine or request a frame when they finish: nothing
  visible depends on their landing." Something visible does: the moves.
  Recommendation: reverse it for the request (one frame per warm-up), keep
  it for the hold (warm jobs still do not hold the engine).
- `settle()` and `/settle` change contract: they wait for the glyph
  worker, longer than today, and a large warm-up on a slow device can reach
  the cap where it returns now. `DRAIN_MAX` is 5 s of wall time
  (lattice/src/settle.rs). Recommendation: take it, and time a full
  type-scale warm-up on a debug client in the plan; if it comes near the
  cap, make the drain progress-based instead of longer.
- An idle app draws one more frame after each warm-up (the landing).
  Recommendation: take it; it is the frame that shows the warmed cells.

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

## Involves

alloy (text_atlas.rs, atlas.rs, platform.rs), lattice/src/settle.rs, a flux
gui accessor for the counts, the pop test, the docs above. About 250 lines
with the tests; a review and the release measurement.
