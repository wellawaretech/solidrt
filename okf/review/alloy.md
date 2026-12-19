# Review: alloy

Reviewed at commit 7410b84f (working tree, 2026-12-10) with rustc 1.96.0.
Scope: `alloy/src/**`, `alloy/Cargo.toml`, `alloy/CLAUDE.md`, `alloy/build.rs`,
`alloy/csrc/msdf_shim.cpp`, the lib tests in `alloy/src/tests/` and the GL
tests in `alloy/tests/`, read against the root CLAUDE.md, the alloy CLAUDE.md,
okf/design/platform-layering.md, okf/design/frame-timing.md,
okf/design/draw-order-and-culling.md and okf/notes/gpu-driver-faults.md.
No source file was modified.

Verification run:

- `cargo test -p alloy --no-fail-fast`: lib tests 1149 passed, 0 failed,
  1 ignored (`tests::text_baseline::write_text_baseline`, a baseline writer
  by design); all 29 `harness = false` GL test binaries in `alloy/tests/`
  ran and exited 0; 1 doc test ignored. Exit 0.
- `cargo clippy -p alloy --lib --tests`: exit 0, 232 warnings (206 of them
  duplicates across the lib and test targets). Breakdown below under
  "Layering and style".

## Verdict

Alloy is engine-level work in its core: the three-thread model (main in
ore's pump, `sol-ui` with zero GL, `sol-raster` owning the one GL context)
is held by construction, every GPU verb crosses one ordered channel, the
frame-timing state machines (`FrameRelease`, `RefreshCounter`,
`CadenceController`, the GPU gate) are pure and unit-tested, GL context
loss is recovered behind stable ids, partial repaint runs from a damage
ledger through EGL buffer age, and the driver faults it has met are named
in code and in a note. Documentation density is unusual for a Rust crate
of this size and nearly always says why. The defects found are real but
bounded: three `std::process::exit(1)` sites inside a crate whose contract
says the embedder decides exit, a headless deadlock on a simulated context
loss, a handful of `unsafe impl Send/Sync` that rest on a thread
convention the compiler cannot see, several tuning literals that escaped
the named-constant rule, and an O(n log n) `format!` comparator on the
glyph atlas repack path. What is missing is more telling than what is
wrong: no accessibility semantics at all, text is LTR-only with no bidi
or vertical writing, no color management beyond sRGB output, one window
per process, and no app-facing memory budget or pressure signal for the
caches the engine grows on the app's behalf. Verdict: ship-quality for the
platforms and apps it targets today; the "Missing" list is what stands
between it and a general cross-platform UI and game runtime.

## Strengths

- Thread contract held structurally. `gpu/` holds no `glow::Context`
  (alloy/src/gpu/mod.rs:9-12); every GL executor is under `gl/` and
  runs only on `sol-raster` (alloy/src/threads.rs:160 onward). The UI
  thread validates at the call site against mirrors
  (alloy/src/context/mod.rs:78-170) and the raster thread backstops.
- One ordered channel, fire-and-forget versus blocking RPC, with the
  distinction documented per command (alloy/src/raster/cmd.rs). Load
  shedding keeps only the last `Frame` of a batch in interactive mode and
  every frame headless (alloy/src/raster/mod.rs:1255), which is exactly
  the playback lockstep contract the CLAUDE.md states.
- Pure, tested timing cores: `FrameRelease` (alloy/src/vsync.rs),
  `RefreshCounter` (alloy/src/present.rs), `CadenceController`
  (alloy/src/cadence.rs), the GPU gate (alloy/src/gpu_gate.rs), the
  damage tracker (alloy/src/raster/repaint.rs), the draw-list and damage
  arithmetic (alloy/src/gpu/draw_list.rs, alloy/src/gpu/damage.rs). Each
  has a lib test file of the same name under alloy/src/tests/.
- Context-loss recovery rebuilds every GPU object behind its id
  (alloy/src/raster/recover.rs), reports `LostContent` for what the app
  alone can re-supply, bounds guilty resets (`GUILTY_RESET_LIMIT`,
  alloy/src/raster/mod.rs:520) and resyncs the UI mirrors
  (alloy/src/context/mod.rs:300-318).
- Driver workarounds are named where they bite and in
  okf/notes/gpu-driver-faults.md: the NVIDIA Wayland park in `stop_raster`
  (alloy/src/threads.rs:48), the per-layer flush on Adreno, the ANGLE
  fence poll fallback (`FENCE_POLL_INTERVAL` in alloy/src/raster/frame.rs),
  the MSRTT in-tile multisample probe (alloy/src/gl/rig.rs:109).
- Observables everywhere, per the API-design rule: `RasterStats` live
  counters, per-target `TargetCounters`, `DrawListFacts`, `OrderCounters`
  (alloy/src/gpu/order_worker.rs:85-115), `retired_frames` and
  `submitted_frames` (alloy/src/context/mod.rs:444-456), the resource
  inventory (`gpu_resources`), rendertree counters, and debug switches
  with their readbacks (`set_force_full_renders`,
  `set_patch_headless_window`).
- Validation with the limit named in the error: `GpuLimits::check_*`
  (alloy/src/gpu/limits.rs) refuses at the UI call site what GL would
  only fail opaquely later, including the depth-texture linear-filter
  trap (`check_depth_binding`, alloy/src/context/mod.rs).
- Layout and paint share one content-box derivation
  (`LayoutData::content_box_of`, alloy/src/rendertree/layout/context.rs)
  so hit testing and paint cannot disagree; the paint walk snaps to the
  device grid once, at the draw (alloy/src/rendertree/grid.rs), and the
  hit path and bounding boxes replay the same descent math
  (alloy/src/rendertree/hit.rs `locals_along_path`,
  alloy/src/rendertree/tree/geometry.rs).
- The text stack is complete and owned: UAX #14 segmentation, a greedy
  breaker with floats, clears, justify, balance and pretty wrapping
  (alloy/src/rendertree/text/layout.rs), a scan-resistant segmented LRU
  word cache with a byte budget (alloy/src/rendertree/text/words.rs), a
  shelf-packed glyph atlas with frame-stamped eviction and holds
  (alloy/src/rendertree/text/glyphs/atlas.rs), hinting policy per display
  scale, and a raster-scale hysteresis for scale animations
  (alloy/src/rendertree/text/mod.rs `raster_density`).
- Transitions are native, retarget-safe and lifecycle-aware (enter, exit,
  stagger, delay, layout slides with animated sub-layouts;
  alloy/src/rendertree/transitions.rs, alloy/src/rendertree/tree/transitions.rs),
  mirrored in the spatial arena with quaternion springs
  (alloy/src/spatial/transitions.rs).
- The spatial core is a real scene core: dirty-subtree flush, BVH
  broadphase, exact capsule and box sweeps, a kinematic mover, frustum
  and software occlusion culling, LOD with fade, residency with weights
  and limits, rigs with layers, inertial blends and sync groups, IK stacks,
  spring bones, spatial audio laws (alloy/src/spatial/). Engine
  independent as the rule demands: native types in and out.
- Dependencies are all exact `=x.y.z` pins (alloy/Cargo.toml) with a
  reason per line; no `sdl3` in the manifest, and `cfg(target_os)` only
  at the three accepted sites (alloy/src/egl_headless.rs,
  alloy/src/frame_timestamps.rs, alloy/src/app.rs:173).

## Defects

Severity: high = wrong result or hang in a reachable path; medium =
contract violation or robustness hole an app can hit; low = style,
perf or edge case.

1. Process exit from inside the crate, against its own contract. Medium.
   alloy/src/app.rs:241 documents "Alloy itself never exits the process
   here", yet alloy/src/raster/frame.rs:569 calls `std::process::exit(1)`
   after `PRESENT_FAILURE_EXIT_THRESHOLD` (2) consecutive present
   failures, alloy/src/raster/mod.rs:1274 exits when recovery fails, and
   the panic hook installed in alloy/src/app.rs:65 exits after
   `stop_raster`. Scenario: a transient `eglSwapBuffers` failure twice in
   a row (a compositor restart on Linux, a surface race on Android that
   `frames_allowed()` did not catch) ends the process without the
   embedder's quit hook running, without the app's unsaved state being
   flushed, and without a `Quit` event. Per the API-design rule a
   runtime behaviour must come with the knob and the observable: these
   should become a `FrameOutput::Fatal` (or `AlloyEvent`) the embedder
   turns into exit, with the threshold settable.

2. Simulated context loss deadlocks a stepped (headless) run. Medium
   (test and dev tooling only; production headless never loses a
   context). alloy/src/app.rs:277-279 enters `run_stepped_loop` while
   `rx`, the `FrameOutput` receiver created at :249, stays alive and is
   never drained. On `RasterCmd::LoseContext` or a real loss, recover.rs
   sends `FrameOutput::ContextLost { reply }` (alloy/src/raster/recover.rs:108)
   and blocks on `reply_rx.recv()` (:113-116); the reply sender sits in
   the undrained channel, so the raster thread never returns and the UI
   thread's next blocking RPC hangs with it. Fix: either drop `rx` before
   the stepped loop so `recv` errs ("the platform loop dropped the
   recovery request") and the process exits cleanly, or answer the loss
   headlessly with a fresh pbuffer binding.

3. `RenderTree::edit` is `pub` and panics on an unknown id. Medium.
   alloy/src/rendertree/tree/mod.rs:495-503 calls `self.node_mut(id)`,
   which panics for an id not in the map (:777). The checked twin
   `try_edit` (:613) exists and the flux plugin uses it
   (flux/src/alloy_plugins/tree.rs:488), but `edit` is exported too and
   its doc does not say it panics. Scenario: an embedder-side bug (a
   stale id after a transition exit frees the node) aborts the UI thread
   with a panic rather than surfacing a script error. Make `edit`
   `pub(crate)` or document and gate it with `known(id)?`.

4. `unsafe impl Send/Sync` by convention over `Rc`, `Cell` and `RefCell`.
   Medium (latent). alloy/src/context/mod.rs:220-221 (`Context`, holding
   `Rc<UniformTable>` and `RefCell` maps), alloy/src/rendertree/platform.rs:71-72
   (`PlatformContext` over `RefCell<WordCache>` whose values hold `Rc`,
   alloy/src/rendertree/text/words.rs:29), alloy/src/rendertree/tree/mod.rs:109
   (`RenderTree: Send`), alloy/src/input.rs:21-22 (`InputState` over
   `Cell`/`RefCell`), alloy/src/egl_headless.rs:33-34. Each is justified
   by a comment that only the UI thread touches the interior, and the
   crate holds that today. Nothing enforces it: a future
   `Arc<Context>` method called from the glyph worker's `done` closure
   or the sort worker (both already run on other threads and hold
   `Arc<AtomicBool>` latches) would be a data race the compiler accepts.
   The sound shape is a `!Send` interior wrapped in a thread-checked
   handle (debug-assert the thread id at entry), or splitting the
   cross-thread parts (`RasterSender`, `RasterStats`, the latches) into a
   `Send + Sync` struct and keeping `Context` itself `!Send`.

5. Tuning literals outside named constants (the root CLAUDE.md rule).
   Low, several sites.
   - alloy/src/raster/frame.rs:327: the slow-frame log threshold
     `> 35.0` ms.
   - alloy/src/vsync.rs:129 (`* 1500.0`, the outlier rejection factor on
     a swap sample) and :150 (`period_ms * 0.6` and `.min(8.0)`, the
     pacing floor).
   - alloy/src/cadence.rs:298: `self.recent.len() >= 8`, the history
     window of the controller's recent intervals, while the other windows
     (`UP_WINDOW`, `UP_LONG`) are constants.
   - alloy/src/gl/draw.rs:415: `(v + 63) & !63`, a 64-pixel tile
     alignment with no name.
   - alloy/src/spatial/transitions.rs:1053: slerp's `dot > 0.9995`
     lerp cutoff.
   Each is a threshold the next reader will want to tune; name them.

6. Atlas repack compares keys through `format!("{:?}")`. Low (perf).
   alloy/src/rendertree/text/glyphs/atlas.rs:478 breaks sort ties with
   two `format!` allocations per comparison. A repack runs on every
   growth and every eviction at the cap, over every cell: at a few
   thousand cells that is tens of thousands of heap allocations on the
   UI thread in the frame that grows the atlas (a cold style's first
   paint). `CellKey` is `Copy + Eq + Hash`; add `Ord` to the `CellKey`
   bound (the text atlas's key is plain integers) or sort by a
   precomputed `u64` hash.

7. `glGet(MAX_TEXTURE_IMAGE_UNITS)` per pass. Low (perf).
   alloy/src/gl/pass.rs:504 queries the limit on every `run_pass` though
   `GpuLimits` already holds it from the startup query. A `glGet` is a
   driver round trip; on a scene with a hundred passes a frame it is a
   hundred of them.

8. Poison handling inconsistent. Low. alloy/src/resample.rs:378
   `self.0.lock().expect("resampler lock poisoned")` aborts the thread
   on a poisoned mutex, while every other lock in the crate recovers with
   `PoisonError::into_inner` (for instance
   alloy/src/rendertree/text/glyphs/worker.rs:67). A panic on the pump
   thread during a resampler feed would then take the UI thread down too.

9. Surface size truncates instead of rounding. Low.
   alloy/src/app.rs:130 computes the physical size as
   `(size.width as f32 * display_scale) as u32`; the headless path rounds
   (alloy/src/stepped.rs `HeadlessWindow::pixels`). At a fractional scale
   (1.25, 1.5) float error can land a width of 1919.9999 and truncate to
   1919, one pixel short of the window's framebuffer; the raster then
   draws a column short. Use the same rounding as the headless path, or
   read `size_in_pixels()` directly.

10. Headless loss recovery aside, present-failure accounting resets only
    on success. Low. alloy/src/raster/frame.rs:563-570 counts failures
    without a time window, so two failures a minute apart still exit.
    Pair with defect 1.

11. Text with no runs panics by documented design. Low.
    alloy/src/rendertree/text/mod.rs:1179 says a Text "with no runs is a
    panic, not an empty paragraph" and relies on `set_plain_text` and
    `RenderTree::sync_text` to keep the invariant. The invariant is held
    today; it is the kind of panic that should be a `debug_assert` plus an
    empty-paragraph fallback.

12. `MSRTT` and `WINDOW_SAMPLES` are process-wide statics. Low.
    alloy/src/gl/rig.rs:109 and :327. Probed once per process and kept
    across a context recovery, which the code documents; the two
    `transmute`s at :129-130 carry no type annotation (clippy warns).
    Fine for one window per process; a second context would inherit the
    first's answer.

## Layering and style

- Layering holds. No `sdl3` reference anywhere in the crate; ore is the
  only OS reach (`ore::window`, `ore::display_vsync`, `ore::threads`,
  `ore::lifecycle`). `cfg(target_os)` appears only in
  alloy/src/egl_headless.rs, alloy/src/frame_timestamps.rs and the
  `RECOVERY_RECREATES_WINDOW` constant (alloy/src/app.rs:173), the three
  accepted exceptions. Policy stays with lattice: pacing mode
  (`AlloyCommand::SetFramePacing`), cadence hold
  (`SetCadenceHold`), text rendering (`PlatformContext::set_text_rendering`),
  the atlas side cap (`TextAtlas::set_side_cap`), the residency budget,
  all arrive as commands with their defaults chosen outside. The one
  hidden policy is the exit behaviour of defect 1.
- The rendertree names no scripting engine. The only "JS" mentions are
  explanatory comments (alloy/src/rendertree/layout/mod.rs:29,
  alloy/src/rendertree/kinds/view.rs:386, alloy/src/spatial/rig.rs:6).
  Captures hand back a plain `FnOnce` (alloy/src/context/mod.rs:167),
  which is the right seam.
- Spatial audio stays on the right side of the line: emitters compute
  pan, gain, doppler and cutoff as numbers and a `SinkWriter` writes
  them; nothing in alloy names the mixer or forge.
- ASCII: no non-ASCII byte in `alloy/src`, `alloy/csrc`, `alloy/tests`,
  `alloy/examples`, `alloy/Cargo.toml`, `alloy/CLAUDE.md`, `alloy/build.rs`.
  No em-dashes.
- `.unwrap()`: none outside `src/tests/`. Invariant `expect`s exist
  (alloy/src/gl/texture.rs:66 and :90 on `glGenSamplers`,
  alloy/src/context/order.rs:1028 and :1037) and are the documented
  style; the sampler ones abort startup on a driver that refuses a
  sampler object, which is acceptable for a GLES 3.0 floor.
- `unreachable!`: alloy/src/motion.rs:144, alloy/src/gpu/texture.rs:260,
  alloy/src/spatial/mod.rs:4264, alloy/src/spatial/ik.rs:451 and :972,
  each over an enum pairing the constructor fixes. Fine.
- Tests follow the stated rule: unit tests only under `alloy/src/tests/`
  (62 files, about 1780 test functions), GL tests as `harness = false`
  binaries under `alloy/tests/` (29), `examples/` holds only probes read
  by eye. Coverage is strong on the pure cores and the paint walk's op
  log, thinner on the raster-thread control flow (`RasterState::run`'s
  batch and shedding logic is exercised only through the GL tests).
- Clippy (232 warnings, exit 0): 54 `unnecessary_cast` (f64 to f64),
  36 `excessive_precision`, 26 `neg_cmp_op_on_partial_ord`, 19 unit
  `let` bindings, 15 `manual_is_multiple_of`, 12 `too_many_arguments`,
  10 doc list indentation, 8 `type_complexity`, 6 `result_unit_err`
  (alloy/src/rendertree/frame.rs:87 and :185 among them), 6
  `nonminimal_bool`, 3 `manual_div_ceil`
  (alloy/src/rendertree/text/glyphs/cells.rs:155, alloy/src/context/draw_list.rs:440,
  alloy/src/context/order.rs:246), 3 `large_enum_variant`, 2
  `missing_transmute_annotations` (alloy/src/gl/rig.rs:129-130), 3
  `new_without_default` (`SignalLedger`, `SharedResampler`,
  `Resampler`). None is a correctness finding; the crate does not run
  clippy clean and has no `#![deny]` or allow-list, so the signal is
  noisy. The `Result<_, ()>` returns at alloy/src/rendertree/frame.rs:87
  and :185 and alloy/src/context/mod.rs:485 and :517 (`submit`, `submit_clean`)
  lose the reason; a one-variant error enum would cost nothing.
- Documentation is excellent and ASCII throughout; module headers state
  the model, the cost and the thread. A few comments are stale against
  the code they sit beside: alloy/src/spatial/mod.rs:60-64 has a doubled
  `#[cfg(test)]` and the "The linear narrowphase..." comment attached to
  the `clips` re-export instead of the `pick` one below it.
- Uncommitted in the working tree: alloy/src/lib.rs now re-exports
  `UI_THREAD_STACK_SIZE` (alloy/src/threads.rs:28, 1 GiB reserved on
  64-bit, 64 MiB on 32-bit) so the embedder can size the JS stack from
  the native one. Reserved, not committed, memory; fine.

## Missing

Ordered by importance for a cross-platform UI and game runtime shipping
real apps.

1. Accessibility. There is no semantics tree, no role, label, value or
   focus-order surface, no platform bridge (no `accessib`, `a11y` or
   `semantics` identifier anywhere under alloy/src outside unrelated
   words). A shipping app on iOS, Android, macOS or Windows cannot pass
   store review or an enterprise audit without one. The rendertree
   already carries `label` per node and a hit path; a semantics export
   (node, role, label, bounds, actions) through ore to the platform
   accessibility APIs is the single largest gap.
2. Bidi and complex layout. Text is LTR only
   (alloy/src/rendertree/text/layout.rs:8, alloy/src/rendertree/text/shape.rs:548):
   no UAX #9 reordering, `Start`/`End` alignment reads as left/right,
   no vertical writing mode, no per-script fallback beyond face
   fallback. Arabic, Hebrew and mixed-direction UI cannot be shipped.
   The module is shaped for it (levels become an input to `layout`),
   but the work is not started.
3. Memory budget and pressure. The engine grows caches on the app's
   behalf (word cache 16 MiB budgeted; glyph atlas up to the device cap
   or `set_side_cap`; snapshot boundary rasters under a raster budget;
   recordings; GPU targets) and has per-cache ceilings, but no single
   app-facing memory observable (GPU bytes resident, CPU cache bytes)
   and no pressure signal in (`onMemoryWarning` from the platform, an
   embedder "trim now"). On a low-end Android device the OS kill arrives
   with no chance to shed. Per the API-design rule the ceilings exist;
   the observable and the knob do not.
4. Color management and HDR output. Output is sRGB 8-bit; rgba16f exists
   as a texture and target format (alloy/src/gpu/texture.rs:166) but
   nothing reports or selects the display's color space or an HDR swap
   chain, and `sRGB` framebuffer encoding is not negotiated. Wide-gamut
   displays (every current phone and laptop) show desaturated content;
   a game cannot do HDR output.
5. One window per process. The raster thread owns "the process's single
   GL context" (alloy/src/context/mod.rs:44-45); `MSRTT` and
   `WINDOW_SAMPLES` are process statics; `AlloyCommand` has no window
   id. Desktop apps with palettes, inspectors or multi-monitor
   layouts cannot be built. Making window ids explicit in the command
   and event vocabulary is the first step, even if one window remains
   the only implemented count.
6. Image and texture upload path for 2D content: no streaming or
   mip generation policy for large images on the UI side (decoding is
   forge's; the upload here is whole, synchronous into a `RasterCmd`).
   A photo gallery on a phone uploads full-resolution textures on the
   UI thread's channel with no downscale, no priority and no cancel.
7. Masking and clip paths. Clips are rects, rounded rects and ovals;
   there is no arbitrary path clip, no alpha mask node, no `mix-blend`
   group semantics beyond the paint's `BlendMode`
   (alloy/src/rendertree/kinds/paint.rs:149). Backdrop filters exist;
   forward filters on a subtree (blur a card, not its backdrop) do not.
8. Text editing primitives beyond carets. `WordCache::carets` and
   `PreparedColumns` give grapheme stops and glyph tables; there is no
   selection geometry (rects for a range across lines), no hit-to-offset
   over a laid-out `<text>` (only `hit_run` to a span), and no IME
   composition region rendering. A text field is buildable but each app
   re-derives these.
9. Input: no gesture recognizers in the engine (tap, long-press, pinch,
   fling with velocity), only routed pointer deliveries; no keyboard
   focus traversal order in the tree. Both are fine as JS-side policy on
   desktop; on 120 Hz touch devices a native fling velocity estimator
   beside the resampler would remove a class of jank.
10. Raster-thread test coverage. `RasterState::run`'s batch collection,
    load shedding, `awaiting_resync` refusal and `gate_checkpoint` have
    no lib test; they are reached only through the GL binaries, which
    cannot assert ordering. A `FrameSink` fake over the command loop
    would make the shedding and resync contracts testable without GL.
11. A clippy baseline. 232 warnings with exit 0 means a new real warning
    is invisible. Either fix the mechanical ones (casts, precision,
    `is_multiple_of`) or add a crate-level allow list and `-D warnings`
    in CI.

## Recommendations

Prioritized; each is a bounded change.

1. Replace the three `std::process::exit(1)` sites (alloy/src/raster/frame.rs:569,
   alloy/src/raster/mod.rs:1274, alloy/src/app.rs:65) with a
   `FrameOutput::Fatal { reason }` the platform loop turns into an
   `AlloyEvent::Fatal` (or `Quit` with a reason) for the embedder, and
   make `PRESENT_FAILURE_EXIT_THRESHOLD` an embedder setting with a
   time window. Keep the panic hook's `stop_raster` but let the embedder
   decide the exit.
2. Fix the stepped-mode recovery hang: drop `rx` before
   `run_stepped_loop` (alloy/src/app.rs:277) or implement a headless
   reply with a fresh pbuffer binding; add a GL test that calls
   `lose_context` in `Mode::Stepped` and expects either a clean error or
   a recovered frame.
3. Make `RenderTree::edit` `pub(crate)` (alloy/src/rendertree/tree/mod.rs:495)
   or guard it with `known(id)?` and return `Result`; keep `try_edit` as
   the public write.
4. Tighten the `unsafe impl Send/Sync` story: add a `debug_assert_eq!`
   on the UI thread id at the entry of `Context` and `PlatformContext`
   methods that touch interior state, and move the genuinely shared
   pieces (`RasterSender`, `RasterStats`, the frame-request latch, the
   wake) behind an `Arc<Shared>` so the interior can drop the `unsafe`
   over time.
5. Name the literals: `SLOW_FRAME_LOG_MS` (frame.rs:327),
   `SWAP_OUTLIER_FACTOR` and `PACING_FLOOR_FRACTION`/`PACING_FLOOR_MAX_MS`
   (vsync.rs:129, :150), `RECENT_WINDOW` (cadence.rs:298),
   `TILE_ALIGN_PX` (gl/draw.rs:415), `SLERP_LERP_DOT` (spatial/transitions.rs:1053).
6. Give `CellKey` an `Ord` bound and sort the repack by key
   (alloy/src/rendertree/text/glyphs/atlas.rs:478); cache
   `max_texture_units` on the pass executor instead of `glGet` per pass
   (alloy/src/gl/pass.rs:504); use `into_inner` on the resampler lock
   (alloy/src/resample.rs:378); round the surface size (alloy/src/app.rs:130).
7. Start the accessibility seam: a `Semantics` export from the
   rendertree (id, role, label, bounds, actions, parent) as plain data,
   an `AlloyEvent::AccessibilityAction`, and the ore bridge per platform.
   This is the one missing feature that blocks shipping on stores.
8. Add a memory observable and a trim knob: total GPU bytes resident per
   kind (textures, targets, buffers) in `RasterStats`, CPU cache bytes
   (word cache, atlas sources, recordings) in the rendertree counters,
   and a `Context::trim(level)` the embedder calls on the platform's
   memory warning (ore reports the fact).
9. Plan bidi as the next text stage: UAX #9 levels into `layout::Run`,
   reordering per line in the breaker, `Start`/`End` resolved by
   paragraph direction. The module docs already name the seam.
10. Make the window explicit in the vocabulary (a `WindowId` on
    `AlloyCommand` and `AlloyEvent`, defaulting to the one window) ahead
    of any multi-window work, so the single-window assumption stops
    spreading into new code.
11. Add a lib test harness for `RasterState::run` over a fake
    `FrameSink` (batch shedding, `awaiting_resync`, gate checkpoint
    ordering), and a clippy allow list plus `-D warnings` so the next
    real warning is seen.
