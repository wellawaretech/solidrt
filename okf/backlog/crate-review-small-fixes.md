---
title: Small fixes from the crate reviews - socket path, sleep and resume, atlas repack, per-pass glGet, surface rounding, oval stroke
description: Six bounded fixes the 2026-12-10 crate reviews found that fit no larger item - ore's single-instance socket fails silently on a deep directory, ore's desktop wake timer misses a sleep, alloy sorts the atlas repack through format!, queries a GL limit on every pass and truncates the surface size, and anvil's oval stroke is first-order.
created: 2026-12-19
---

# Small fixes from the crate reviews - socket path, sleep and resume, atlas repack, per-pass glGet, surface rounding, oval stroke

Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/), cited as review and defect number; each is
bounded and stands alone, done in one pass.

## Findings and the fix

1. **The single-instance socket gives up on a deep app directory** (ore 7).
   `listen` binds `dir/link.sock` (`ore/src/link/instance.rs`); a path over
   the 108-byte `sun_path` limit fails, is logged at warn, and the app runs
   multi-instance. Fix: bind a short path (a hash under the runtime
   directory) when the long one does not fit. Also, the stale-endpoint
   check connects on the caller's thread.
2. **The desktop wake timer misses a sleep and a clock jump** (ore 10).
   One monotonic timeout is computed from the wall clock
   (`ore/src/wake/desktop.rs`), so a laptop that sleeps past a due time
   fires late. Fix: re-evaluate due wakes on resume and on a wall-clock
   jump, which needs ore's desktop sleep and resume signal (the ore review's
   Missing 7).
3. **The atlas repack sorts through `format!`** (alloy 6). Ties are broken
   with two `format!("{:?}")` calls per comparison
   (`rendertree/text/glyphs/atlas.rs`): tens of thousands of allocations
   in the frame that grows the atlas. Fix: an `Ord` bound on `CellKey`.
   The eviction added after the review (053e6a0b) builds the same
   `format!("{key:?}")` once per candidate as its tie-break, in the same
   file; the `Ord` bound serves both.
4. **`MAX_TEXTURE_IMAGE_UNITS` queried on every pass** (alloy 7,
   `gl/pass.rs`), although `GpuLimits` holds it. Fix: read the cached
   limit.
5. **The surface size truncates** (alloy 9). `app.rs` computes the
   physical size as `(width as f32 * scale) as u32`; at 1.25 or 1.5 a
   width can land one pixel short. Fix: round as the headless path does, or
   read `size_in_pixels()`.
6. **The oval stroke distance is first-order** (anvil 9, documented). A
   thick stroke on a wide ellipse reads thinner at its ends. Fix: an
   iterated distance in the oval program, or tessellate thick strokes on
   eccentric ovals; check the cost on the TV.
7. **A partial render on the explicit-MSAA sub-target path** (moved from
   the closed [gpu-target-damage](../done/gpu-target-damage.md)).
   `resolve_msaa` invalidates the samples after every pass
   (`alloy/src/gl/target.rs`), so a partial render of a parent with
   `samples` on the sub-target tile path would draw over undefined samples.
   Read from the code, not reproduced. Fix: run `alloy/tests/sub_target.rs`
   at `samples: 4` with a partial render; if it fails, keep the samples
   valid (no invalidate) for a target that renders partially.
8. **The wipe and the clear bytes on ANGLE** (moved from the same item):
   not verified there. Read them on the Windows box.
9. **A pointer event carries the modifiers of the drain, not of the
   event** (ore review, noted beside the defects; filed 2026-12-23).
   `ore/src/platform/translate.rs` reads `mod_state()` when it translates
   a pointer event, so a modifier released between the event and the drain
   is lost: a shift-click at the end of a busy frame arrives as a plain
   click. Browsers report the state at the event. Fix: the pump translates
   a drain in order, so keep a running modifier state that the key events
   of the same drain update, and stamp pointer events from it.

## Done looks like

Each fix in, with a test where the behaviour is testable (the socket
fallback, the resume re-evaluation, the repack order, the surface size, the
partial MSAA render, a modifier released before the drain), the ANGLE wipe read on Windows, and the oval stroke compared before and after on the reference set.
