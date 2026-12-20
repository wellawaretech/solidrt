---
title: Present-fence pacing on ANGLE (never-blocking waits)
description: ANGLE over D3D11's glClientWaitSync returns at once, so the present depth cap does not hold on Windows, the window tap's waited readback drops frames and the slicing wait busy-spins; one bounded fence-wait helper (the blocking wait, then a status poll up to the deadline) used at all four fence sites fixes them, with the macOS answer recorded.
created: 2026-08-04
---

# Present-fence pacing on ANGLE (never-blocking waits)

## Decided (2026-12-19)

The section below holds the outcome of the 2026-12-19 review of the parked items, as the maintainer accepted it. Where it and the older text disagree, it wins. This is an engine: the item is decided on its merits, not on demand (GUARDRAILS.md section 1).

Scope, widened from the present path to every fence wait:
- One fence-wait helper in alloy/src/gl: wait up to a deadline, the blocking
  wait first, then a `GetSynciv(SYNC_STATUS)` poll at a named interval when the
  driver returns before the deadline. The headless path already does this
  (`finish_gpu_work`, `FENCE_POLL_INTERVAL`, alloy/src/raster/frame.rs).
- Used at all four sites: the present wait (`await_present_fence`), headless
  retirement, the window tap's waited completion (alloy/src/gl/tap.rs: on ANGLE
  an unsignaled fence returns at once and the frame is dropped; read from the
  code, not reproduced) and the slicing wait (`submit_and_wait`,
  alloy/src/gl/pass.rs: a busy spin on ANGLE).
- The present path keeps its semantics: draw after the timeout, count it, the
  loss watchdog unchanged.
- Run alloy/examples/present_fence_probe.rs on macOS (ANGLE over Metal) and
  record the answer for macOS and iOS. With the helper the fix is correct
  either way, so this verifies, it does not gate.
- Update okf/notes/gpu-driver-faults.md, D7 in okf/design/frame-timing.md, and
  the ring-size reasoning in alloy/src/gl/staging.rs.

Done looks like:
- On the Windows box, a GPU-bound probe shows non-zero fence waits, and
  `fenceTimeouts` only for real stalls over 100 ms; `retiredFrames` tracks
  presents under load; the tap's waited readback publishes; the raster thread
  does not spin during a sliced draw.
- A test of the helper with a fence that signals late (a fake status source if
  the GL test host cannot produce one).

[adaptive-present-fence-depth](adaptive-present-fence-depth.md) stays a
separate measurement, after this item.


Measured 2026-08-04 with `alloy/examples/present_fence_probe.rs` on the
Windows box (RTX 3070, ANGLE 2.1.26628 over D3D11, ES 3.0), after
`fenceTimeouts` tracked ~1:1 with gpuPasses at a locked 60 fps while a Linux
Mesa control read 0. Three findings:

- `glClientWaitSync` never blocks on ANGLE/D3D11: an unsignaled fence
  returns `TIMEOUT_EXPIRED` in ~0.1 ms regardless of the 100 ms budget;
  `SYNC_FLUSH_COMMANDS_BIT` does not rescue it, an immediate retry is also
  instant.
- A fence created after `SDL_GL_SwapWindow` has its submission deferred:
  left alone it reports SIGNALED only after two further swaps.
- One explicit `glFlush` after `fence_sync` (or creating the fence before
  the swap) makes every fence already-signaled by the time the depth-2 wait
  pops it.

## Fixed

The false counter. `RasterState::present()` now flushes right after queueing
the present fence (alloy/src/raster/mod.rs); verified on the Windows client:
`fenceTimeouts` 0 across 5000+ passes (was ~1 per frame), frame times flat.
The flush sits at a frame boundary (the swap already flushed everything
else), so the tiled-GPU cost concern does not apply; Mesa behavior is
identical with and without.

## Headless retirement (found and fixed 2026-10-19)

The same never-blocking wait broke correctness, not just pacing, on the
headless path: `RasterState::finish_gpu_work` (alloy/src/raster/frame.rs)
waits on a fence right after the frame's draw and publishes the frame
retired when it signals. On the winbox (ANGLE 2.1.28027 over D3D11) that
wait returned TIMEOUT_EXPIRED on every frame, an explicit `glFlush` after
the fence included, so `retiredFrames` stayed 0 for the whole run. Every
consumer of retirement then misbehaved: the resource pool handed out no
freed target (every take a miss, every chunk a fresh texture), and a re-bake
of a drawn chunk swapped instead of writing in place. Three 2d tile tests
failed on it (materials: per-cell style re-bake; tiles-residency: the pool
handover and the maxTexels budget), on Linux and macOS (ANGLE over Metal)
none. Fixed with the fallback proposed below, on the headless path only:
an expired wait polls `GetSynciv(SYNC_STATUS)` every millisecond until the
same 100 ms deadline. Verified by the whole app suite on the winbox. The
present path still pops fences two frames later and is as described under
Open: on an over-budget GPU its waits also expire instantly, and
`retiredFrames` would then lag there too, with the pool allocating instead
of reusing under exactly that load; the same poll is the fix if that is
ever measured.

## Open

- Blocking pacing is still absent on ANGLE. With waits that never block,
  `await_present_fence` degrades to check-and-proceed: on an over-budget GPU
  the CPU is capped by vsync alone, so ahead-of-glass depth (input-to-photon
  latency) is unprotected exactly when it matters. The probe could not
  distinguish "never blocks" from "never blocks on an idle GPU" - whether
  real pacing survives Windows load is unmeasured. If Windows drag latency
  ever shows a real problem, the fallback is a bounded spin on
  `GetSynciv(SYNC_STATUS)` (sleep a ms between polls, same 100 ms cap) used
  when a wait returns instant-expired. Do not build it without evidence.
- This interacts with [adaptive-present-fence-depth](adaptive-present-fence-depth.md):
  that design gates depth on observed fence-wait durations, which on ANGLE
  are always ~0 - its gate signal would need the spin (or the
  instant-expired count) instead of wait time.
- macOS runs ANGLE too (Metal backend, separate sync implementation);
  whether it shares the deferred-flush or never-blocking fence behavior is
  unmeasured. The probe example answers it in minutes once a macOS machine
  is testing again. What is measured there (2026-09-25): the swap itself
  never blocks on ANGLE-Metal, which is why macOS paces on a display link
  (okf/design/frame-timing.md, "Frame signal, macOS"); the fence question
  is separate and still open.

