---
title: Wave - sprites posed natively, and the desktop GPU frame time
description: Seven items, the second half of a wave split in two, after wave-asset-conversion - the desktop GPU frame time, the core's billboard bound, 2d group axis scale, the 2d hull mesh conversion, a killed subprocess's process group, the AMediaCodec move to ore and 2d skeletal sprites; holds the lanes, the order, the devices, every open question with its recommendation and the decisions for approval.
created: 2026-12-21
---

# Wave: sprites posed natively, and the desktop GPU frame time

The wave runs by GUARDRAILS.md section 4. This file holds its state and
every open question; the plans are the item files beside it. It is the
second half of a wave split on 2026-12-21 and runs after
[wave-asset-conversion](wave-asset-conversion.md), whose anchor item,
stage and tool contract these plans build on. All seven plans are
written and reviewed side by side against what the first wave landed;
the wave waits for the maintainer's one approval of the decisions at the
end of this file.

## Items and lanes

| Lane | Items, in order | Area | Devices |
|---|---|---|---|
| gpu-timing | [desktop-gpu-frame-time-includes-buffer-wait](../done/desktop-gpu-frame-time-includes-buffer-wait.md) | alloy, cli (two texts) | this desktop (NVIDIA, Wayland); the Windows PC; the Mac mini (headless by ssh, then one session at its screen); the TV if free |
| sprites | [3d-billboard-bound-in-core](../done/3d-billboard-bound-in-core.md), [2d-group-axis-scale](../done/2d-group-axis-scale.md), [2d-hull-mesh-bake](../backlog/2d-hull-mesh-bake.md) | alloy, flux, 3d, 2d, cli (the stage's chain) | desktop; the tablet and the TV for axis-scale's release reads; the tablet twice for the hull item; the Windows PC for the hull item's tool and stage tests |
| subprocess | [subprocess-process-group](../done/subprocess-process-group.md) | ore, forge, flux, cli | desktop; the Windows PC; the Mac mini by ssh; five minutes of an Android shell |
| platform | [mediacodec-into-ore](../done/mediacodec-into-ore.md) | ore, forge, flux | desktop; the tablet twice; the Pixel 7 and the TV if free; five minutes of the Windows PC |
| skeletal | [2d-skeletal-sprites](../done/2d-skeletal-sprites.md) | alloy, flux, core, 2d, 3d | desktop; the tablet for about an hour; the TV for one picture if free |

Dependencies: in the sprites lane the billboard item lands first (it
makes the node's bound one type that the axis-scale item's floor reach
reads), then the axis-scale item, then the hull item. The skeletal lane
rebases onto the sprites lane after the axis-scale item (bones are
groups; the pose record, seven floats since the floor rule) and merges after the hull item (text
merges in `packages/2d`). The subprocess lane merges before the platform
lane (both move OS code out of forge) and before the hull item starts
its stage step (both edit the stage's `runTool`).

## Base commit

None. The plan review looked at two candidates and made neither a base
commit:

- `Bound` and `posed` in `alloy/src/spatial/` (the billboard plan asked
  for it): only the billboard item and the axis-scale item read it, and
  both are in the sprites lane, so lane order does it. The billboard item
  lands first, whole, as one commit.
- The mixer and the clip types moved to core (the skeletal plan asked for
  it, "for the skeletal and assets lanes"): there is no assets lane in
  this wave and no other item reads them. It is the skeletal lane's first
  commit.

The two ore items share no code, only texts and manifests; a fixed merge
order replaces a base commit there.

## Order

1. The five lanes branch from main and run side by side.
2. Merges onto the integration branch, one at a time: subprocess as soon
   as it is done; gpu-timing whenever it is done; sprites item by item
   (billboard, axis-scale), rebasing onto the integration branch before
   the hull item's stage step so that it has the subprocess item under
   it; platform after subprocess (it rebases and writes the final texts);
   skeletal last, rebased on the sprites lane.
3. The integrator regenerates `okf/index.md` after each merge and
   stashes the main checkout's uncommitted edits of `CLAUDE.md` and
   `okf/design/platform-layering.md` (another session's) for the final
   merge.

Files that several items edit:

| File | Who | Order |
|---|---|---|
| `alloy/src/spatial/mod.rs` (`stage_pose`, the node's bound, `set_cull_px`) | billboard (`Bound`, readers through `posed`), axis-scale (the reach over `posed`, `set_screen_floor`, `pose2d` with skew) | billboard first (same lane) |
| `alloy/src/spatial/math.rs`, `collide.rs`, `emitters.rs` | billboard only (`inverse_affine` at the four query sites) | - |
| `flux/src/alloy_plugins/spatial.rs`, `packages/flux-types/gui/spatial.d.ts` | billboard (`setBillboardBounds`, the `setBounds` and `Hit` docs), axis-scale (`setScreenFloor`, `screenReach`, the pose record) | billboard first |
| `packages/2d/src/layer.ts` | axis-scale (scale form, floor, pick), hull (two comments), skeletal (`destroy`) | in that order; skeletal rebases |
| `packages/2d/src/glsl.ts`, `material.ts` | axis-scale (`iSkewSide`, `spritePoseSource` with `spriteClampSide`, the program key), skeletal (the skinned stage, `skinVertex`) | axis-scale first |
| `packages/2d/package.json` (`exports`), `packages/2d/AGENTS.md`, `docs/guides/assets.md` | hull (`./hull`, `2d/hull`, `then`), skeletal (`./skeleton-source`, `2d/skeleton`) | hull first; text merges |
| `packages/2d/tools/atlas.ts`, `src/atlas-map.ts` | skeletal only (the shared map reader, `dragonBonesFrames`) | - |
| `packages/3d/src/` | billboard (`mesh.ts`, `node.ts`, `scene.ts`, `material.ts`), skeletal (`mixer.ts`, `clip.ts`, `glsl.ts`, `model-types.ts`, the importers of the clip types, `index.ts`) | disjoint files |
| `packages/cli/src/stage/stage.ts` (`runTool`, `convertOne`, `stop`), `process.ts`, `tools.ts` | subprocess (`group: true`, the kill through `stopTree`, `leftover`), hull (the chain) | subprocess first, then hull rebased on it |
| `packages/cli/src/stage/rules.ts`, `cache.ts` | hull only | - |
| `packages/cli/agents/tools.md` | subprocess (a tool's processes end with it), hull (a tool as a later step) | as merged; different sentences |
| `packages/cli/src/mcp/main.ts`, `packages/cli/agents/debugging.md` | gpu-timing only in the wave; `lane/tap-aim` outside it | text merge for whoever lands second |
| `ore/Cargo.toml`, `ore/src/lib.rs`, `forge/Cargo.toml`, `forge/src/lib.rs` | subprocess (`child`, `heap`, `crash`, the time zone fact; `windows-sys` features; forge loses `libc` and `windows-sys`), platform (`video_codec`, `time::monotonic_ns`; `ndk` and `rustix` features; forge loses `ndk`, `ndk-sys`, `rustix`) | subprocess first; each its own clause; platform writes the final sentence on what is left in forge |
| `CLAUDE.md` (the ore and forge entries), `okf/design/platform-layering.md` | subprocess (its facilities in the ore entry), platform (the codecs, the forge sentence, the "Exceptions" heading) | subprocess first; both texts need the maintainer's word |
| `scripts/audit.ts` | platform only (the comment; the pattern if approved) | - |
| `lattice/src/lib.rs` | subprocess (two calls); `lane/tap-aim` outside the wave | text merge |
| `packages/core/AGENTS.md` | skeletal; `lane/tap-aim` outside the wave | text merge |
| `alloy/src/raster/mod.rs` | gpu-timing (`FrameFold`), skeletal (maybe, for the range command) | text merge |
| `okf/index.md` | generated | the integrator, after each merge |

## State

- 2026-12-23, the merge: six items are done, the hull item is back in the
  backlog.
  - **Windows read of frame time** (GTX 1650, ANGLE over D3D11, release
    clients, the display held on): `gpuFrameExecMsPerFrame` before and
    after the change: light 15.91 and 1.53 ms, fade 15.92 and 1.84, glass
    16.23 and 3.81, shadow 1.44 and 1.47, each at 60 presents per second
    with 0 missed presents and hold 1; the raster's draw and present times
    are the same before and after; the client's snapshot is pixel-equal;
    `cargo test -p ore --lib time` passes there. The maintainer's look at
    the PC: the glass, shadow and sprite scenes move smoothly. The probe
    on that stack does not need the flush (its span without one reads its
    reference) and cannot read the A3 against DS question (no
    `TIMESTAMP`); its light row reads 1.5 to 2.2 ms against 0.5, with and
    without the flush, not traced. The tables are in
    [desktop-gpu-frame-time-probe](../notes/desktop-gpu-frame-time-probe.md).
    A display that is off halves the present rate on that PC; the first
    six probe runs were read that way and decide nothing.
  - **The macOS windowed read** was not taken and is a line of
    [macos-renderer-read](../backlog/macos-renderer-read.md).
  - **The rebase onto main** (fa96519c) stopped three times: main's new
    `engine_thread(name, size, closure)` in the two flux binaries and the
    isolate thread (the wave adds `end_runtime` after `block_on`), ore's
    test module list and the video plane's doc (both sides), and the
    generated index. The checks on the rebased tree: fmt clean; ore 186
    and 5; alloy 1315 and the GL tests stand_in, frame_spans,
    target_damage, draw_list, gpu_pause, clear_fold; flux 143 (and with
    the `test` feature); forge's subprocess, process and video subsets;
    the debug client, flux and fluxc built; typecheck 374 entries; the
    audit against main clean; `sol test` 2313 passed, 0 failed, 253
    files.
  - **The backlog count:** 7 items taken, 6 closed, 1 held; 7 new backlog
    items and 2 lines in tiny.md written, 2 more proposed (complete
    exports tree-wide; DragonBones and Spine import). Three of the new
    ones are leftovers of the wave's own items (the error kind of a codec
    that does not open, the Windows resume loop, the skeleton import).
  - **Filed from the tablet session:**
    [video-texture-paused-open-shows-black](../backlog/video-texture-paused-open-shows-black.md)
    and a tiny line (a refused recording codec leaves an empty file).
  - This file stays in `okf/plans/` until the maintainer has read the
    surface review and answered the open questions below.

- 2026-12-23, night: the wave audit and its consolidation are done and
  merged (058fde3d). The audit (three must-fix, eleven small; its report
  is in the wave's scratch folder) found the unreviewed fix of decision
  21 wrong in two places: a custom vertex stage that clamps no longer
  got a clamp side, and a bad `uScreenPx` pair threw after the mesh had
  changed. The consolidation fixed those, bounds every runtime loader
  (`loadModel`, `loadSplat`, `loadEnvironment` beside `loadSkeleton`),
  renames `setScreenFloor` to `setScreenClamp(node, minPx, maxPx)`
  (coordinator, the audit's small 8), keeps `dragonBonesFrames` (the
  texture map reader: 28 frames of two real exports agree), removes the
  duplicated test helpers, and gives the skeleton example a walk clip.
  The whole wave after it: the JS suite 2311 passed, alloy 1306, ore
  176, flux 143; the typecheck 373 entries; the audit clean. Release,
  against 93efc13b: the pick 0.156 against 0.151 ms (3%, spreads apart;
  nothing that runs per pick changed in the consolidation), the flush,
  the transition case and the plain meshes as after decision 21.
  The maintainer, 2026-12-23: the package roots re-export the core types
  their API names (AUDIT "Complete exports"); done for the wave's clip
  and mixer types; the rest of the tree is a backlog item to file. The
  maintainer: nobody can sit at the Mac mini: the frame time item's
  windowed macOS read is not taken on this setup and goes to
  [macos-renderer-read](../backlog/macos-renderer-read.md); CI's macos
  job covers the tests there.
  The tablet session (the build of 2b4637d4 against 93efc13b):
  mediacodec: 20 decoded read-backs byte-equal, the plane on the glass
  through ten seeks and ten reopens, the encoder's frame counts as
  ffprobe reads them, the video thread's cost per frame the same or
  lower; subprocess: the guard under Android's shell (its name `sh`, its
  command line as `is_guard` expects), a grouped child from the app
  reports its leftover and it is ended; axis-scale and billboard: eight
  programs link on the Adreno 610, twelve read-backs within one level of
  the desktop; skeletal: 300 stepped frames without a flicker, 50
  skeletons at 60 fps with a 1.79 ms view pass. A trap for every number
  from that tablet: its UI thread sits on the little or on the big
  cores, and the same build then reads about 18 or 60 fps: read the
  thread's core beside the number. The maintainer looked at the glass:
  the skeleton walks and waves fluently, the mirrored figure turns over
  like a card. Seen on both builds, so not this wave's: a just-opened
  paused player shows black until the first seek or play; a rejected
  `codec: "vp9"` recording leaves an empty file; 50 skeletons out of
  view cost about a third of a core (the animation core's, as the plan
  says).
  The window slot on this desktop (release clients): the light scene's
  `gpuFrameExecMsPerFrame` 16.58 ms at 93efc13b and 0.23 ms now, at 59.9
  presents a second both; the window snapshot pixel-equal; the probe's
  product phase right windowed and full screen.
  A trial of the final rebase onto main (fa96519c): two stops, five
  files (three flux files where main changed how the engine thread
  starts; ore/src/tests/mod.rs and ore/src/video_plane.rs).
  Owed: the Windows PC (the frame time probe and in-situ reads with the
  maintainer's one look, the clock test, the compile of the resume
  loop); then the six items move to `okf/done/`, the maintainer's
  surface review, the rebase and the merge.

- 2026-12-23, evening: all six items in flight passed their code
  reviews (billboard 1 round, mediacodec 2, subprocess 4, frame time 4,
  axis-scale 3, skeletal 2) and all five lanes are merged onto this
  branch, each as a merge commit, with no conflict at a merge (the
  platform lane's rebase onto the subprocess lane had the three expected
  ones in CLAUDE.md, forge/Cargo.toml and ore/src/lib.rs). The whole
  wave together: formatting clean; ore 176, alloy 1303 (and its GL tests
  stand_in, frame_spans, target_damage, draw_list), flux 143, forge's
  subprocess, process and video tests 52; the typecheck (372 entries);
  the audit against 93efc13b clean; the JS suite 2304 passed after one
  integration fix (the readers test's list of inventory keys gains
  `standIns`, 86200980). The audit's allow list is applied to the main
  checkout's script and every worktree's: the remainder reads 68 here
  (alloy 17, lattice 51) and 132 on main.
  Release numbers taken: the subprocess item's spawn path on Windows,
  macOS and Linux (in its plan).
  Owed, none of it code unless a read finds something:
  - one release measurement pass on this desktop, a build of 93efc13b
    against this branch, covering each item's probe (billboard:
    `sprite-writes`; axis-scale: `mirror` and `pick-bench`, the flush
    with many node sprites, a 3d scene with no sprite; skeletal: the
    sprite bench with no skeleton, the crowd; the UI-thread cost of
    `update_draw` and `set_draw_order` on a large 3d scene);
  - one quiet desktop slot for the reads that need a window (frame
    time: four probe runs windowed and full screen, the in-situ figures
    in a release client, the raster line before and after, the
    pixel-equal snapshot; the examples that were never run on glass);
  - the tablet: mediacodec before and after (two blocks of about 45
    minutes), the Android shell check of the subprocess guard (5
    minutes), axis-scale's programs and read-backs, the skeletal crowd
    with its looks; the TV and the Pixel 7 if free;
  - the Windows PC: the frame time probe and in-situ reads (one look for
    flicker), the clock test, a compile of the consolidation's two small
    Windows edits; the Mac mini: the probe headless and 15 minutes at
    its screen;
  - then the wave audit, the consolidation, the surface review, the
    merge. Held for the consolidation from the subprocess item's last
    review: resume until the suspend count is 0, one `.d.ts` sentence on
    a process named conhost.exe, and a backlog item for the asset-stage
    test file's time on Windows.

- 2026-12-23, afternoon: the maintainer holds 2d-hull-mesh-bake (usage
  is limited; the wave finishes the six items in flight first). It was
  not started: no code, no lane work. The sprites lane ends with the
  axis-scale item; the skeletal lane no longer waits for the hull item;
  nothing else in the wave depends on it (the stage's `then` chain is
  that item's own). If it is still held when the wave merges, its plan
  goes back to `okf/backlog/` with the review's corrections in it, by
  `git mv` on the integration branch. Order of finishing with what usage
  is left: the subprocess item (its last run), its merge, the mediacodec
  item's texts and device runs; the axis-scale item; the frame time
  item's reads; the skeletal item last, as the largest.

- 2026-12-23, later still. Reviews passed: the subprocess item in its
  third round (lane/w2-subprocess 18c4bbd6: our own tree kills leave a
  lifeline guard, which is recognised by its whole command line; a
  grouped child that exits without reading its stdin returns its exit),
  and the mediacodec item in its second (lane/w2-platform 9df82e0c).
  Owed before either is done: the Windows and macOS runs of the
  subprocess item (running on 18c4bbd6), its release numbers, the
  mediacodec item's device runs and its last step (the final texts,
  after the subprocess lane's merge). For the surface review, names the
  plans did not give: `guard` on the entries of `flux:process`
  `descendants()`, `flux::end_runtime(runtime, wait)` and
  `RUNTIME_END_WAIT`, forge's `CommandSpec::check`. Maintainer decisions
  of the day: the floor answers the frame's zoom, not a squash (option
  A, in the axis-scale item's fix round); a missing decoder is
  `unsupported`; the retry stops on `Unsupported`. The frame time
  item's third slot (two clean runs): the 1 ms at the GPU-bound load
  lands at the first switch of render target after the draw, whatever
  the target (a 1 px clear of a scratch target carries 0.965 and 1.054
  ms; the layer route's resolve 1.026 and 1.017 ms); the bind only moves
  it between the spans on the rig route. Open with the maintainer: drop
  the bind and time the frame as one span with the flush before the
  present (it reverses decisions 3 and 4).

- 2026-12-23, later: second reviews. Decided by the coordinator inside
  the approved decisions:
  - axis-scale, decision 15 (one rule for a collapsed subtree): "covers
    no area" is a determinant that is zero relative to the axis lengths,
    against one named constant, at the rule's source (`inverse_affine`
    of the billboard item), in `stage_pose` and in `pointInPlacedBox`;
    the exact `== 0` missed a collapsed sprite under a turned frame (26
    of 40 cases in the review's probe). A collapsed subtree draws
    nothing, `pick` and `raycast` miss it, and `pickRect`, `overlap`,
    `sweep` and the mover still meet it as a flat wall; the docs say so.
  - subprocess: the breakaway question stays as approved (the job stays
    closed; the review found that a breakaway spawn fails with access
    denied when the host sits in a foreign job that forbids it, so
    `detach` would need a hidden fallback); the `.d.ts` says what a
    detached child does inside a grouped parent. Runtime shutdown at a
    host's end is bounded (`flux::end_runtime(runtime, wait)`, 1 s by
    default), under "bound every wait": a parked pipe read could delay a
    host's exit on Windows without end.
  - subprocess, second review: one new must-fix from the guard being a
    child of the host (our own tree kills also kill the guard, which
    leaves an in-group orphan alive); in its second fix round.
  - frame time: second fix round committed (lane/w2-gpu 6fcb4b20); the
    flush sits directly before the present. The implementer infers that
    the 0.6 to 1.3 ms at the GPU-bound load lands at the first switch of
    render target after the draw, whatever the target; a third slot
    reads it (marks on the layer route, a clear of a scratch target).
  - skeletal lane started from the axis-scale commit (8eccbe9a); it is
    rebased if that commit is amended.

- 2026-12-23: the frame time item's second slot (10:02 to 10:11, the
  probe alone on an empty workspace, the fix round's phases). Read: the
  bind as shipped (with the flush) removes 0.68 to 0.92 ms at the
  GPU-bound load in every round, so it ships on the rig route; the flush
  directly before the present reads the same as the flush after the
  window span (differences of 0.000 to 0.001 ms), so the product takes
  the later one, which does not split the window pass on a tiler. Open:
  on the window shader and patch routes a GPU-bound frame still reads
  0.6 to 1.3 ms above the reference, in the content span, with or
  without the layer kept bound; the light and half loads read right
  there. The item's second fix round analyses it and prepares one more
  read. The Windows run of the subprocess lane's first commit: its
  Windows half compiled as written, every test passed after three fixes
  in tests and fixtures, and the plan's Windows decisions held as
  observed. The mediacodec item's first fix round is committed
  (lane/w2-platform d641a67c) and in its second review.

- 2026-12-23: reviews of the first four items. The billboard item
  passed after one fix round (lane/w2-sprites 32761028; two tests rebuilt
  so that the old bound fails them, an anchor past float32 refused
  before any mutation); the axis-scale item is being implemented on it.
  The frame time, mediacodec and subprocess items are in their first fix
  round. Decided by the coordinator inside the approved decisions, and
  reported here:
  - subprocess, decision 6: the lifeline guard stays, but as a direct
    child that the host reaps, not as an orphan left to pid 1 (the
    review reproduced one zombie per grouped spawn under a pid 1 that
    does not reap, as in a container without an init).
  - frame time: the maintainer gave a quiet slot (09:34 to 09:49); four
    clean probe runs read the bind's effect at the GPU-bound load as
    0.64 to 1.11 ms in every run (no overlap of the p10 to p90 ranges)
    and the flush's as 16.5 to 0.51 ms on the light load. Still owed in
    a second slot, with the probe's new phases: the pair the product
    ships (with the flush, with and without the bind), the flush placed
    directly before the present, and the window shader and patch routes.
  - Release measurements of every lane on this desktop are taken in one
    quiet batch after the implementation rounds, not while other lanes
    build.
  Reported changes the plans did not list (mediacodec, all kept by the
  review as no defect): a third log line moves to ore (`[ore] ...
  encoder did not finish its stream in time`), and on the plane an
  output with the CODEC_CONFIG flag counts as empty (was size 0 alone;
  decoders emit none).

- 2026-12-23: the frame time probe's reads on this desktop are not
  final. The maintainer was working at the desktop: the probe's window
  pushed his tiled windows aside and he moved it while a run was going.
  No agent opens a window on this desktop again without a slot the
  maintainer names. Owed in that slot (about 10 minutes, the desktop
  left alone): one clean read of the probe for decision 7 (the bind and
  the flush), and later the before and after release numbers of the
  item.

- 2026-12-23: the audit's platform check was widened on main by another
  session (on the maintainer's go there): `platformCfg` in
  `scripts/audit.ts` reports `target_os`, `target_family`,
  `target_vendor`, `target_env` and a bare `windows` or `unix` in a
  `cfg`. That is the pattern half of the mediacodec item's audit step;
  what is left for the platform lane is the allow list of the five named
  exceptions, built on `platformCfg`. `scripts/audit.ts` and
  `GUARDRAILS.md` are untracked files of the main checkout: every lane
  worktree holds an untracked copy, and the allow list is applied to the
  main checkout's file by the coordinator at the lane's last step, not
  by a lane commit. `--all` reads 135 remainder sites now, not 101.

- 2026-12-23: subprocess-process-group also fixes the stdin deadlock of
  the plain path of `run_output` (finding 1 of
  [no-blocking-on-foreign-threads](../backlog/no-blocking-on-foreign-threads.md):
  stdin is written while the pipes are read, and the timeout covers the
  write), in one body with the grouped path. Decided by the coordinator
  under GUARDRAILS section 1 (the same fault in the function the lane
  edits); asked for by another session, which reports the maintainer's
  agreement there. No public name changes.

- 2026-12-23: the lanes started from 93efc13b: implementers on the first
  item of `lane/w2-gpu`, `lane/w2-sprites` (the billboard item),
  `lane/w2-subprocess` and `lane/w2-platform`. `lane/w2-skeletal` starts
  when the axis-scale item has landed in the sprites lane.

- 2026-12-23: the maintainer approved the wave: every decision at the end
  of this file and every open question as recommended (the Spine reader
  by way (a), the CLAUDE.md texts and the audit's wider pattern
  included). The wave runs on the branch `wave/sprites-and-frame-time`,
  whose first commit holds these plans; the lanes are `lane/w2-gpu`,
  `lane/w2-sprites`, `lane/w2-subprocess`, `lane/w2-platform` and
  `lane/w2-skeletal`. From here on the copy of this file on that branch
  is the one that is kept current.

- 2026-12-23: the three missing plans are written (subprocess-process-group,
  3d-billboard-bound-in-core, mediacodec-into-ore), and the side-by-side
  review of all seven is done against main at b8d6fb2a (wave 1 and the
  intl lane merged); the plans are corrected to agree. The review applied
  the notes the first wave's review left for this wave and the changes
  the hull plan asked of the wave-1 plans, so both lists are gone from
  this file. No base commit; lane order instead. Next: the maintainer
  approves the decisions at the end of this file, once. The tablet is in
  use by another session (`lane/scroll-content`); the lanes that need it
  start with their desktop work.

- 2026-12-22: mediacodec-into-ore added (maintainer: OS code in forge moves
  to ore now).

- 2026-12-22: two items added from wave 1's reviews (maintainer):
  subprocess-process-group and 3d-billboard-bound-in-core.

- 2026-12-21: 2d-hull-mesh-bake moved here from wave-asset-conversion
  (planned there; it needs that wave's stage, frame table and atlas
  converter).

- 2026-12-21: plans written; waits for wave-asset-conversion.

## Decided during the wave

By GUARDRAILS.md section 6 (as changed on 2026-12-23): decisions the
coordinator took after the approval, each on a review's evidence. The
maintainer reads them with the surface review and can overturn any.

1. **subprocess: the stdin deadlock of the plain `output()` is fixed in
   the item.** Evidence: the plain path wrote all of stdin before it read,
   and the timeout did not cover the write (finding 1 of
   no-blocking-on-foreign-threads). Rejected: leaving the plain path
   "unchanged" as the plan said.
2. **subprocess: the lifeline guard is a direct child that the host
   reaps.** Evidence: the review reproduced one zombie per grouped spawn
   under a pid 1 that does not reap. Rejected: the orphaned reader of the
   plan.
3. **subprocess: our own tree kills leave a guard, recognised by its
   whole command line; `descendants()` entries carry `guard`.** Evidence:
   with the guard a child, `reap` and `killTree` killed it and an in-group
   process outside the tree survived the host (reproduced). Rejected: a
   tree kill that ends the groups itself (it would act on a forgeable
   command line); a `descendants()` that hides the guard (a listing that
   disagrees with the system).
4. **subprocess: a grouped child that exits without reading its stdin
   returns its exit; the plain child keeps the write error.** Evidence:
   the two outcomes depended on the kernel's ordering (40 of 40 each way
   in the probe). Rejected: an unbiased select.
5. **subprocess: runtime shutdown at a host's end is bounded,
   `flux::end_runtime(runtime, wait)`, 1 s by default.** Evidence: on
   Windows a pipe read parked on a surviving descendant held
   `Runtime::drop` without end; forge's writes flush before they resolve,
   so the bound cuts nothing a script relies on. Rejected: the unbounded
   drop.
6. **subprocess: seven of the eight CLI spawners are grouped.** `sol
   android --restart` may start the adb server, which must outlive it.
7. **subprocess: the job stays closed (no breakaway), as approved.**
   Evidence: a breakaway spawn inside a closed job is refused with access
   denied (seen on the Windows PC), so `detach` would fail inside a
   foreign job or need a hidden fallback. The `.d.ts` says what a
   detached child does inside a grouped parent. Rejected: breakaway for
   `detach`.
8. **billboard and axis-scale: "covers no area" is a determinant that is
   zero relative to the axis lengths, one named constant, at the rule's
   source.** Evidence: the exact `== 0` picked an invisible sprite in 26
   of 40 cases under a turned zero-scale group. A collapsed subtree draws
   nothing; `pick` and `raycast` miss it; `pickRect`, `overlap`, `sweep`
   and the mover meet it as a flat wall. Rejected: a second rule in 2d.
9. **frame time: the flush sits directly before the present.** Evidence:
   the two placements read the same (0.000 to 0.001 ms apart at every
   load); the later one does not split the window pass on a tiler.
10. **mediacodec: the error surface's other splits (a codec that exists
    and does not open; no availability fact for decode) are a backlog
    item,** okf/backlog/video-open-error-kinds.md: the item is a move.
11. **Release measurements of every lane on this desktop, and every read
    that needs a window, are taken in one batch after the implementation
    rounds.**
12. **frame time: approved decisions 3 and 4 are reversed: one span from
    the frame's first command to its last window command, the flush
    directly before the present, no bind of the window between spans.**
    Evidence (the third slot, two clean runs, judged by the reviewer): at
    the GPU-bound load a 1 px clear of a scratch target after the rig
    draw carries 0.965 and 1.054 ms and the bind of the window after it
    0.002; the layer route's resolve carries 1.026 and 1.017 ms. The time
    lands at the first command into another target after a saturated rig
    draw, whatever the target: the premise of decisions 3 and 4 (a wait
    for the window's buffer) is refuted. The bind only cut the
    measurement there on the rig route, so the same work read about 1 ms
    apart by route. The figure now means: GPU time elapsed over the
    frame; when the GPU is saturated it includes that millisecond (5%
    here), which a burst reference does not; a CPU wall from finish to
    finish reads the same or more. Rejected: keeping the bind on the rig
    route; two spans without it (they read as one). The reading that
    would reopen it on another stack: a large gap at a clear of the
    window while a clear of a scratch target stays near zero.
13. **axis-scale: the mechanism of the maintainer's floor rule (option
    A).** The core stages one value per pose, the clamp side: the node's
    own smaller scale component times the largest stretch of its
    ancestors (the largest singular value of the world columns with the
    own scale divided out). The pose record is 7 floats; the skew and the
    side are one attribute, `iSkewSide` (the counts stay 12 and 14 of
    16); the pose source gives `spriteClampSide(size)`; the pick reads
    `spatial.clampSide(node)`; 3d takes the same rule (a per-draw value
    from the core). Evidence: no stage has a sprite's own size beside its
    pose, and no measure from the pose alone exists (a 20 x 10 sprite
    under `[0.1, 1]` and a 2 x 10 sprite under `[1, 1]` stage the same
    record). Rejected: the literal larger axis scale (it depends on the
    child's turn by up to sqrt(2), so a floored sprite spinning under a
    squashed group would pulse); the size written from JS (stale in a
    native transition, unseen by the core's reach); the two ancestor
    scales staged (8 floats, turn-dependent). What the rule means and the
    maintainer should know: a per-axis frame counts as zoom on its larger
    axis, so under a STRETCH `[4, 1]` a floored sprite's thin side can be
    below the floor (a 10 x 10 sprite at zoom 0.05 with a floor of 8
    draws 8 x 2 px where it drew 32 x 8); a squash and a stretch are the
    same frame, so no rule can treat them apart. In 3d a 1 x 1 sprite
    under a parent `[4, 1, 1]` with a floor of 16 at 0.5 px per unit
    draws 16 x 4 px where it drew 64 x 16.
14. **axis-scale: the clamp has one form in each language, taking the
    side.** `screenSizeScale(float side, ...)` in GLSL and
    `screenSizeScale(side, pxPerUnit, minPx, maxPx)` in JS; the forms
    that took a width and a height are gone. Evidence: after the floor
    rule nothing in the tree called the old GLSL form, and its only
    effect was to let a custom stage draw by the old measure and
    disagree with the pick and the culling. A public signature change.
15. **subprocess: on Windows the console host of the child is not a
    leftover.** A console child of a host without a console gets a
    conhost.exe inside its job; from such a host every grouped console
    child reported `leftover: true` (5 of 5 for three commands on the
    Windows PC; 0 of 5 from a host with a console). A conhost.exe whose
    parent is the exited leader is not counted. Rejected: starting
    console children without a console (it changes what the child gets).
16. **skeletal: a write to a stand-in damages what a write to its host
    record damages.** Evidence: with the implementation as first built,
    one skeleton with a playing clip made every view of its layer render
    in full every frame, also when the skeleton was far outside the view
    (full +10, damage +0 over 10 frames in both cases; a moved sprite:
    full +0, damage +4). Rejected: the whole-target redraw recorded as a
    design point to measure later.
17. **skeletal: the public names.** Core's clip mixer types all carry
    `Clip`: `ClipMixer`, `ClipMixerOptions`, `ClipPlayOptions`,
    `ClipLayerOptions`, `ClipMaskSpec`, `ClipMaskEntry`, `ClipBlendKind`,
    `ClipMarkerEvent`, `ClipAdditiveReferenceSpec`; `@solidrt/3d` keeps
    `Mixer`, `MixerOptions`, `MixerPlayOptions` as core's types extended
    with root motion and the curve routes. Evidence: the first build
    exported `Mixer`, `MixerOptions` and `MixerPlayOptions` from core AND
    from 3d as different types, and bare `LayerOptions` and `BlendKind`
    from core's root. An app can no longer import the six engine types
    and the four clip types from `@solidrt/3d`. In 2d: `SkeletonHandle`
    (the component is `Skeleton`), `SkeletonData` as records with
    `SkeletonBone`, `SkeletonSlot`, `SkeletonSkin`, `SkeletonPart`,
    `skinnedVertex`, `SKINNED_SPRITE_ATTRIBUTES`, `MAX_SKELETON_PAGES`,
    `skinnedPipeline`, and in `@solidrt/2d/skeleton-source`
    `bakeSkeleton`, `skeletonSourceKind`, `skeletonAtlasPath`,
    `SKELETON_FORMAT`, `DEFAULT_KEY_RATE`. 2026-12-23, the maintainer: the
    package roots re-export the core types their API names, by AUDIT
    "Complete exports" (`export type` under core's names, defined once in
    core), so an app can import the clip and mixer types from
    `@solidrt/2d` and `@solidrt/3d` again.
18. **skeletal: a stand-in is refused on a host whose vertex stage reads
    `gl_InstanceID` and on a host with an indexed or packed order.** The
    instance id restarts at 0 in every run after a break, and a host
    drawn through an id buffer has no "position = record". Stated as
    left out.
19. **skeletal: the stage keeps core's shared bone read (4 texels a
    bone);** decision 6's three-texel read is superseded by decision 15
    (one skin GLSL in core). The device run reads the vertex cost.
20. **skeletal: the DragonBones reader stays only if a real export
    verifies it.** Evidence: against the DragonBones runtime's own
    parser the first reader placed weighted meshes wrongly (no
    `slotPose`, no `bonePose`), dropped fields that change the pose
    without an error, and was tested only against a fixture written to
    its own reading. The fix round verifies it against sample exports of
    the DragonBones project, kept outside the repository, by two
    independent derivations of each vertex's rest position. If that
    cannot be done, DragonBones moves to the horizon and the tool reads
    our own format only. OUTCOME (2026-12-23): it could not be done. Of
    nine public sample exports of the DragonBones project only one has
    weighted meshes; its `bonePose` differs from the setup pose by 14 to
    27 px a bone (so the first reader was wrong on real files), and it
    also has `inheritRotation: false` bones and four IK constraints,
    which the runtime does not hold. The reader is out of the tool; the
    tool reads our own format, and refuses an export of another tool by
    name. Where DragonBones import goes next is an open question below.
21. **sprites: what the release measurement found is fixed before the
    merge (cdb23382 on this branch).** Read against 93efc13b, release,
    headless, medians of three alternated rounds: `layer.pick` over
    3,000 floored sprites 0.150 to 0.372 ms a pick; the 2d flush of
    5,000 sprites under 250 groups 1.29 to 1.49 ms; 10,000 3d sprites
    under a native group scale transition 11.3 to 17.4 ms; 10,000 plain
    meshes with no sprite 18.75 to 19.24 ms. Decided: `screenReach(root)`
    keeps its answer until what feeds it changes and answers from the
    poses staged at the last flush (`layer.pick` flushes first, as
    before); only a node that clamps pays for the clamp:
    `setScreenFloor(node, px, ceiling?)` takes the ceiling too, a node
    without a floor or a ceiling stages a side of 0 and gets no side
    write, and the 3d sprite's side rides its params write. After the
    fix: the pick 0.152 ms (before 0.150); the transition case 10.65
    against 10.27 ms and the plain meshes 17.96 against 17.76 ms, both
    inside the spread; sprite scale writes 24% and 40% faster than
    before. What remains, as the price of the result: the 2d flush at
    250 groups is 5% above before (about 12 ns a sprite a frame), from
    the pose record's two more floats (the shear of decision 4 and the
    clamp side of decision 13); a pick pays one `screenReach` call (2 to
    5 microseconds). This commit has had no review of its own: the wave
    audit reads it as new code.

## Open questions for the maintainer

Each with its recommendation; the plans go ahead with it. A question
marked (new) comes from the three plans of 2026-12-23 or from the plan
review; one marked (changed) was changed by the review.

### desktop-gpu-frame-time-includes-buffer-wait

**The macOS windowed read.** The Mac mini opens no window over ssh, so
the probe's windowed phases and the in-situ read of
`gpuFrameExecMsPerFrame` cannot run there without someone at its screen.
Recommendation: the lane runs Linux (Wayland and XWayland) and Windows
alone and the headless parts on the Mac by ssh, and asks for one session
of about 15 minutes at the Mac at the end of the lane; the item is not
done before that read.

**The TV.** The Mali-T860 TV shows the same reading (whole periods, the
open check in `okf/notes/gpu-driver-faults.md`), and the new frame spans
reach its path if its frame timestamps are not armed (not checked).
Recommendation: one read on the TV if it is free during the lane; if
not, the open check stays open in the register with the new span named.

### 3d-billboard-bound-in-core

**(new) A sprite's bound changes shape.** Today a sprite is a cube that
turns with its node; after, a world-axis box, and for `"fixed-y"` an
upright column. A character stops 0.5 units from a foot-anchored tree 1
wide and 3 high, where today it stops 3.04 units away; `raycast`,
`overlap`, `sweep`, culling, the transparent sort and a LOD group's size
all read the new box. The item proposed one sphere for both modes, which
keeps the tree six times too wide. Recommendation: accept the box per
mode. The plan goes ahead so.

**(new) A node with a singular world matrix answers no ray.**
`invert_affine` (`alloy/src/spatial/math.rs:83`) answers the raw
cofactors for a zero determinant, so a boxed or shaped node with a scale
of 0 on one axis gives hits and pushes at wrong places in `raycast` and
the solid contact. Scenario: a door in a scale transition to 0, or a 2d
sprite under a group with `scale: [0, 1]`. Recommendation: one rule, the
one `pointInPlacedBox` has in 2d and Three.js has: a miss, in every
query that needs the inverse; a mesh flattened by a zero scale still
draws and is not pickable by `raycast`; a billboard sprite is. Fixed in
the billboard item, which lands first; the axis-scale item adds the 2d
test. The plan goes ahead so.

**(new) The floor stays out of the bound, a sprite mesh without a
billboard material picks as a plane, and the name.** A floored sprite
keeps its culling off and is tested on every pick (the core has no pixel
height per view). `createSprite(unlit(..))` is indexed by its plane's
shape, so its hits carry `face` and `uv` and it collides as a surface.
The name is `spatial.setBillboardBounds(node, rect, mode)` with
`BillboardMode = "full" | "fixed-y"`. Recommendation: all three. The
plan goes ahead so.

### 2d-group-axis-scale

**Shear.** A per-axis group scale that is not a pure mirror gives a
turned child a shear (a limb turned 30 degrees under a group with
`scale: [1.3, 0.8]`). The core's index already holds the parallelogram;
the `Pose2D` record can only draw a rectangle. Drawing it right changes
shapes the item does not give: the `bindPoseRecord` record grows from
five to six floats (`skew`), and `POSE_ATTRIBUTES` in
`@solidrt/2d/glsl` gains `iSkew`, one more vertex attribute on node
layers: 12 declared on a quad node layer and 14 on a hull node layer, of
16, which leaves a material 2 declared slots on a hull node layer.
Recommendation: do it; the other choice is a mirror-only scale that
refuses most `[x, y]` values. The plan goes ahead with the skew. As
built (decision 13 under "Decided during the wave"): the record is seven
floats, and the skew shares one attribute, `iSkewSide`, with the clamp
side of the floor rule; the counts are still 12 and 14.

**The floor's reach moves into the core.** `spatial.setCullPx(node, px)`
takes a reach that JS computes from the sprite's local aspect. Under a
group with `scale: [4, 1]`, or during a native group scale transition,
that reach is wrong, so a floored sprite is culled early and missed by
`pick`. Recommendation: rename it to `spatial.setScreenFloor(node, px)`
(the core derives the reach per staged pose, from the node's posed
bound, which the billboard item lands first), add
`spatial.screenReach(root): number` for the pick radius, and remove
`floorReach` from `@solidrt/2d`.

**No authored skew.** Godot and PixiJS let an app write a skew on a
node; Unity, Three.js and `@solidrt/3d` do not. Without it,
`setParent(.., { keepWorld: true })` out of a sheared frame keeps
position, turn and axis lengths and drops the shear. Recommendation:
leave `skew` out and document the loss. Settled across the wave: the
skeletal item adds none either (its bake refuses shear).

**(new, open) A floored sprite under an axis that nears zero.** The
screen floor (`minScreenPx`) scales the whole quad by `floor / (the
smaller axis length)`. A group axis that goes to 0 takes one sprite
axis toward 0 while the other stays, so the scale grows without limit
until the exact zero. Read by the review: a 20 x 10 sprite with
`minScreenPx: 8` under a group `[0.02, 1]` covers the whole height of
the view. Scenario: the item's own headline case, a group scale
transition `[1, 1]` to `[-1, 1]` (a flip) over a subtree that holds a
floored sprite: in the frames nearest the middle that sprite flashes as
a full-height line, and every sprite becomes a pick candidate.
Recommendation: the floor answers the frame's zoom, not a squash: it
measures the sprite by its own smaller side times the LARGER of the
pose's two axis scales, so a uniform zoom-out still holds the sprite at
its floor, and a squash or a flip thins it to a line and reopens it
without growing it. The other choices: stop the growth below a named
threshold (the flash becomes a bounded jump), or keep it and document
it. The lane bounds the reach to a finite number in every case and
waits for the maintainer on the rule.

### 2d-hull-mesh-bake

**(changed) A rule can chain a second tool (`then`), and this item
builds the chain.** `assets/hero.xml` is bound to `2d/atlas`, a bun tool
(its XML parser is bun's). The hull needs that tool's table and the
sheet's pixels, and pixels come only from flux (checked: `Bun.Image` on
the pinned bun hands out encoded bytes, no pixels; flux has no XML
parser a script can call). The stage binds one tool to a source and
gives no tool the converted form of another file. Recommendation: a rule
names one more conversion of its tool's output, `"then": { "tool":
"2d/hull", "options": { "sheet": "assets/hero.png" } }`; the stage runs
the two in order and ships the last output under the map's path. The
stage landed without `then` (`packages/cli/src/stage/rules.ts`), so the
hull item builds it. A tool's cache folder is found by the record's one
tool (`cache.ts:384-387`), so a chain needs the record to hold its
steps: `tool` and `cache` become `steps: [{ tool, cache }]`, the key
takes the list of steps, and `STAGE_VERSION` becomes 2. Every project
converts each source once more after the upgrade; no old record shape is
kept alive. A chain is at most four tools long (`MAX_CHAIN_STEPS`). The
other choice is one flux tool for the map and the sheet (`2d/atlas`
moves to flux with `@xmldom/xmldom`, a new dependency of `@solidrt/2d`);
it turns over two reviewed decisions and adds a package to every app
that uses 2d. The plan goes ahead with `then`.

**The new public names.** `createAtlas(image, { mesh: "table" })` (an
atlas whose frames take the mesh their table states; it builds no
coverage) and the record `mesh: { kind: "table" }`; `FrameEntry.mesh`,
the ring as 6 to 16 integers on the 0..255 lattice, x then y;
`GridOptions.mesh` (one ring or `null` per cell) and the type
`GridTable` (`cols`, `rows` and the grid options, as a JSON file); the
build-time entry `@solidrt/2d/hull` (`hullFrameTable`, `hullGridTable`);
the tool `2d/hull` with the options `sheet`, `sdf`, `maxBytes`,
`maxSheetBytes`. "Bake" is in no name. Recommendation: these. The plan
goes ahead so.

**A grid sheet is converted only when its grid is a file.** The stage
converts files, and a `grid(atlas, 16, 16)` call has its numbers in
code. The app moves them to `assets/tiles.grid.json` (`{ "cols": 16,
"rows": 16 }`), binds that file to `2d/hull`, reads it back with its
meshes and calls `grid(atlas, t.cols, t.rows, t)`. A grid left in code
keeps the build on the device (`mesh: "hull"`). Recommendation: accept
it; the measured two seconds were a grid sheet, so "runtime only" for
grids would leave the symptom. The plan goes ahead so.

**The build from pixels stays in the runtime, and a table atlas refuses
a table without meshes.** `mesh: "hull"` stays as it is, for a sheet
whose pixels exist only on the device (drawn or packed in code, cut from
a picture the user picks); it is the module the tool runs, so it is not
a second implementation. Over a `mesh: "table"` atlas, `namedFrames`
with a table in which no entry has a mesh, and `grid` without the mesh
list, throw and name the tool: the other choice draws quads with full
overdraw and no sign of it. Recommendation: both as stated. The plan
goes ahead so.

**The tablet.** The launch measurement needs the SM-T500 for about 30
minutes, twice (before the item and after it), with nobody there: a
probe with a 2048 sheet of 256 cells, five cold starts per read, release
clients. The picture is checked by the probe (every converted mesh
against the one built from the pixels, and one snapshot compared pixel
for pixel), so no look is needed. The item does its desktop reads
without the tablet and waits for it only for these numbers.

### subprocess-process-group

**(new) The names.** The item says "Node's detached", which exists here
and in Node, Deno and Bun with the opposite meaning ("outlives the
parent"). Recommendation: `group?: boolean` on `CommandOptions`,
`group: "process-group" | "job" | null` on `Child`,
`leftover: boolean | null` on `CommandStatus` and `CommandOutput`. The
plan goes ahead so.

**(new) The group ends when the child exits.** A tool that starts a
helper and exits 0 leaves the helper today
(`asset-stage.test.ts:343-361` asserts it). After, the helper is killed,
the conversion succeeds and the stage logs that the tool left processes.
Recommendation: do it. The plan goes ahead so.

**(new) The lifeline guard on Unix.** When `sol run` is killed hard,
Windows ends the job; Unix ends nothing, and a grouped child no longer
gets the terminal's hangup. The plan starts one short `/bin/sh` per
grouped child that kills the group when our end of a pipe closes (about
1.5 ms here). The script reads the pipe from a copy on descriptor 3
(POSIX gives a background command `/dev/null` as stdin); it ran under
bash and `bash --posix` only. CI's Linux runs it under dash; Android's
shell needs a five-minute `adb shell` check. The other choice documents
the Unix difference and reports it. Recommendation: build the guard,
with that check in the platform lane's tablet session. The plan goes
ahead so.

**(new) A daemon stays, and the dev server's children are grouped.** A
descendant that double-forks and calls `setsid` leaves the group and the
tree; only a cgroup holds it, and no reference reaches it either. On
Unix the local client and the typecheck no longer get the terminal's
Ctrl+C themselves; the server's stop ends them, as on Windows today.
Recommendation: accept both. The plan goes ahead so.

**(new) What else moves to ore, and the CLAUDE.md text.**
`forge::process::return_large_allocations` and `report_crashes` become
`ore::heap::return_large_allocations` and `ore::crash::report_crashes`.
The `cfg(windows)` of `forge/src/intl/zone.rs:56-66`, which came with
the intl merge, becomes the fact `ore::timezone::offset_follows_date()`.
In CLAUDE.md's ore entry, after "the terminal (...)," add "a child's
process group (a process group with a lifeline guard on Unix, a job
object on Windows), the allocator's return threshold and the crash
line,". Recommendation: these. The plan goes ahead so.

**(new, open) A detached child of an app that runs inside a group, on
Windows.** `flux:subprocess` `detached` means the child outlives the
engine. Under `sol run` the dev client is a grouped child of the dev
server. On Unix a detached child of the app leads its own process group
and survives the server's stop. On Windows it stays in the client's job
(decision 5 allows no breakaway) and dies with it. Scenario: an app
starts a background sync helper with `detached: true`; it survives a
server stop on Linux and macOS and is killed on Windows, and only in
development. Recommendation: `JOB_OBJECT_LIMIT_BREAKAWAY_OK` on the job
and `CREATE_BREAKAWAY_FROM_JOB` in `ore::child::detach`, so a process
leaves a group only by its own explicit call, as with `setsid` on Unix.
It reverses part of approved decision 5 (which rejected breakaway
because a descendant could leave), so the lane keeps the job closed
until the maintainer says.

### mediacodec-into-ore

**(new) The scope is wider than the title.** To reach "forge names no
Android API", `ore::video_plane` exists on every target, the flux video
plugin loses its 15 conditionals, and the release clock moves to
`ore::time::monotonic_ns`. Recommendation: all three here. The plan goes
ahead so.

**(new) Five conditionals stay in forge, as named exceptions.**
`p2p/endpoint.rs:1526` (an upstream defect's workaround), `net.rs:623`
(socket2's own gate), `path.rs:59` (path syntax),
`video/vpx/ffi.rs:278-281` (an ABI check), `cfg(vpx)` and
`cfg(wasm_native)` (build facts). Placement question 2 read strictly
gives them to ore. Recommendation: accept the five under a new
"Exceptions" heading in platform-layering.md. The plan goes ahead so.

**(new) The CLAUDE.md text.** In the ore entry, after "the video
plane," add "the video codecs (the platform's decoders and encoders:
MediaCodec on Android),". In the forge entry, "Its remaining OS code
(...) moves to ore next (...)" becomes "The conditionals it keeps are
the named exceptions of okf/design/platform-layering.md". In the
placement text, "a NativeWindow" becomes "a borrowed plane of pixels".
Recommendation: these.

**(new) The audit sees `cfg(unix)` and `cfg(windows)`.**
`scripts/audit.ts:110` matches `target_os` only, so most of the OS code
this wave moves was never counted, and a new `#[cfg(windows)]` in forge
passes afterwards. A change to an audit rule is the maintainer's.
Recommendation: yes, in the platform lane's last step: the pattern also
matches `unix`, `windows`, `target_family`, `target_env` and
`target_vendor`, the five exceptions are an allow list, and the check is
seen to fail on a planted line first. If no, both ore items' done lines
are checked by grep alone.

**(new) Two texts change.** The encoder's open line is logged by ore
(`[ore] video/x-vnd.on2.vp9 encoder opened: ...`), and the stall error
reads "... freed in 1000 ms". Recommendation: accept.

**(new, decided 2026-12-23) The handover retry when ore answers
`Unsupported`.** `open_with_retry` (forge/src/video/platform_codec.rs)
made 10 attempts 50 ms apart for every open error, as the old code
did. The seam now carries the kind, and a retry cannot turn
`Unsupported` into a codec: on a device without the decoder the error
came 500 ms late. The maintainer: stop the retries in that case. The
open returns at once on `Unsupported`, and its error text has no
"(after 10 attempts)" suffix there; every other kind retries as before.

**(new, decided 2026-12-23) The kind of "no decoder of this kind on
this device".** A build with no platform decoder and no libvpx fails a
stream with kind `unsupported`. On Android, a device without the
decoder for the stream's codec (ore answers `Unsupported`: "no
video/x-vnd.on2.vp9 decoder on this device") failed with kind `decode`,
as before the move. The maintainer: `unsupported` for both. An app that
falls back to another codec reads the kind.

### 2d-skeletal-sprites

**A skeleton takes one place in the layer's draw order, through a new
`standIn` option of `flux:gpu` `addDraw`.** A sprite layer is one
instanced entry per view (`packages/2d/src/views.ts`, `createViews`),
ordered and culled by the core. A skeleton is another pipeline, so today
it could only draw under or over all the sprites: a character could not
stand between a tree and a fence under `orderBy: "y"`. The plan adds a
generic alloy primitive: an entry that draws in place of one record of
another entry, at that record's place in its order, with its instance
buffers bound at that record; alloy gets an instance-offset draw for it
(by attribute offsets, no base instance). The cost is 2 more draw calls
per visible skeleton per view. Recommendation: build it; the smaller
alternative (entry-level order) is wrong for every top-down scene. The
plan goes ahead so.

**The public names.** The item gives none. Recommendation: `Skeleton`,
`SkeletonData`, `loadSkeleton`, `decodeSkeleton`, `encodeSkeleton`,
`addSkeleton`, `setSkeleton`, `setSlot`, `createMixer`, `<Skeleton>`,
the file extension `.sol2s`, the tool `sol tool 2d/skeleton` with the
options `spreadPivots`, `maxBytes` and `maxMapBytes`, the build-time
entry `@solidrt/2d/skeleton-source`, and `.skeleton.json` for a source
in our own format. "Rig" is taken (`flux:spatial` and 3d's `RigSpec` use
it for the animation state). The plan goes ahead so.

**(changed) The mixer moves to core, and the clip types get core's
names in 3d too.** `createMixer` is in `packages/3d/src/mixer.ts`, typed
over 3d's `Model` and `SceneNode`; 2d needs the same policy (play,
crossfade, layers, markers). Its engine and the clip types move to
`@solidrt/core` (`createClipMixer`, `Clip`, `ClipChannel`, `ClipMarker`,
`ClipCurve`); 3d's `createMixer` keeps its surface and tests, and 2d's
`createMixer(skeleton)` returns the same `Mixer` type without root
motion delivery and `bindCurve`. The plan had kept `ModelClip`,
`ModelChannel`, `ModelMarker` and `ModelCurve` in `@solidrt/3d` as
re-exports of core's types; that is two names for one type, which the
glTF item ruled out for its own move. Recommendation: the four 3d names
and the alias `Marker` go, and `ModelData.clips` is `Clip[]`: a rename
in 3d's public types. The move is the skeletal lane's first commit. The
plan goes ahead so.

**(new) A skeleton's atlas map may be a packer map.** A tool reads
source files, so a map bound to `2d/atlas` (`assets/hero.xml`) reaches
the skeleton tool as XML. Recommendation: the tool converts it itself
with the mapping functions of `@solidrt/2d/atlas-map`; the reading of a
map's text moves out of `packages/2d/tools/atlas.ts` into one module
both tools import; DragonBones' texture JSON becomes a third mapping
function (`dragonBonesFrames`) that `2d/atlas` converts too. The other
choice (a frame table file only) makes the app convert the map by hand
and keep a second source. The plan goes ahead so.

**Spine exports need a decision on a dependency.** Read on 2026-12-21:
the Spine Runtimes License Agreement lets anyone integrate the runtimes
if each user of the result has a Spine Editor licence, the result does
not replace the editor, and the licence ships with it; neither it nor
the Spine Editor License Agreement says anything about the export format
or about other software that reads it. DragonBones (runtime and format)
is MIT. Three ways for Spine: (a) the official
`@esotericsoftware/spine-core` (4.3.15, licence `LicenseRef-LICENSE`) as
an optional peer of the bake tool, installed by the developer, never
bundled by us, never in the runtime, with constraints baked exactly by
sampling; (b) a reader of our own from the public format page, without
constraints; (c) no Spine input. Recommendation: (a); (b) has a
derivation risk an agent-written reader cannot rule out. The plan goes
ahead with our own plain format and DragonBones JSON, and adds the Spine
reader as one module after the answer. A reading of the texts, not legal
advice.

**(new, open; a dependency, so it waits for the maintainer) The Spine
reader needs spine-core in this repository, not only at the developer.**
The approved way (a) makes `@esotericsoftware/spine-core` an optional
peer of the bake tool, installed by the developer. Building and testing
the reader here needs more: bun writes the optional peer into `bun.lock`
(the `packages/2d` block), and a test of the reader needs the package
installed as a devDependency of `@solidrt/2d` (pinned exactly, 4.3.15).
That puts the Spine runtime on every developer's and CI's disk for this
repository, under the Spine Runtimes License (each user of the result
needs a Spine Editor licence). Recommendation: do not add the
devDependency. The reader is built as its own module against the peer's
types, its test runs only where the peer is installed (skipped with a
message otherwise), and CI does not install it; the lock file then gains
the optional peer entry only. If the maintainer holds a Spine licence
and wants the reader tested in CI, the devDependency is the other
choice. Everything else of the item is built; the reader waits.

**(new, open; not urgent) DragonBones import after its cut.** The
skeletal item ships with our own skeleton format only (decision 20
under "Decided during the wave"). A reader that is right on real
exports needs what those exports use: weighted meshes through
`slotPose` and `bonePose`, bones that do not inherit rotation, and IK
constraints baked by sampling. Recommendation: one backlog item,
"2d skeleton import from DragonBones and Spine", that holds both
readers and is drawn into a later wave with the Spine dependency answer;
its first step is a sampler that bakes any constraint of the source
tool to plain keys. Not filed yet: a feature of this size goes to the
maintainer first.

**A `d` transition becomes a backlog item of its own.** The item asks
whether a CSS-style `d` transition is worth it. It is (an app that
animates `d` already pays the native tessellation per frame plus the JS
string), but it does not make a bend and it lives in the rendertree's
transitions, so the plan does not build it here; the lane files the
backlog item, whose first step is the measurement. A weighted deform on
core paths is rejected: the 2d skinned mesh is the one deform.

### Devices

**(new) Three lanes want the tablet, two the Mac mini.** See the table
at the end. The Mac mini has 6.6 GiB of free disk and opens no window
over ssh; the subprocess lane's run there is cut to the ore and forge
tests, and its flux and CLI tests on macOS are left to CI's `macos` job
at the wave's push (the Windows PC is that lane's second desktop OS).
Recommendation: accept; or free disk on the Mac first.

## Decisions for approval

One approval covers these. Each line: what the plan chose; "not" is what
it rejected. A line marked (review) was set or changed by the plan
review. The numbers are the plans' own.

### desktop-gpu-frame-time-includes-buffer-wait

1. A standalone probe example first; not instruments in the raster
   thread.
2. `TIME_ELAPSED` spans only in the product; `TIMESTAMP` marks in the
   probe only.
3. A frame is two spans added, content then window; not one span moved.
4. The first window command sits between the two spans, outside both;
   not at the frame's start.
5. One `glFlush` after the window span on single-sample routes; not on
   the multisampled fast path.
6. On every route and target where the query path runs; no per-vendor
   switch.
7. An element (the acquire's form, the flush) ships only if the probe
   shows it changes a reading; not all three unmeasured.
8. No runtime self-test for this fault.
9. The public stats keep their names; not a second stat for the window
   span.
10. A frame with one span dropped reports no figure; not a partial sum.
11. The cadence controller is unchanged; a test records the scenario.
12. The Android timestamp path is unchanged.

### 3d-billboard-bound-in-core

1. A bound form on the node that the core derives at the flush; not the
   JS box, not a per-frame JS pass.
2. (review) A box per mode: the cube of `hypot` for `"full"`, the column
   for `"fixed-y"`, its height range widened to the position's height
   (a ceiling shrinks the quad toward the position); not one sphere.
3. A box, not a sphere, as the solid the queries test.
4. The derived box with a translation as its frame; not a local box
   divided by the scale.
5. The input is the quad's edges `[x0, y0, x1, y1]`; not `(mx, my)`.
6. `setBillboardBounds(node, rect, mode)`, the mode required; not a
   third argument of `setBounds`.
7. One bound per node, the last write wins; not two fields.
8. The exact pick stays in `@solidrt/3d`; not in the core.
9. The screen-size floor stays out of the bound.
10. A sprite mesh without a billboard material is indexed by its plane's
    shape.
11. `_rescaled`, `spriteBox`, `reboundSprite` and the ratio cache go.
12. Validation in the core; nothing can panic.
13. (review) One type `Bound` with one derivation `posed`; this item
    lands first in the sprites lane, whole; not a base commit of the
    wave, not a branch at each reader.
14. (review) A singular world matrix is a miss in every query that needs
    its inverse (`inverse_affine`); not left to the axis-scale item, not
    a pseudo-inverse.

### 2d-group-axis-scale

1. `scale?: number | [number, number]` on groups, as 3d spells it; not
   `scaleX`/`scaleY`.
2. Any finite value per axis; not mirror-only.
3. The drawn result holds the shear; not dropped at the record.
4. `Pose2D` grows to `[x, y, angle, sx, sy, skew]`; not a second
   projection.
5. The layer-kind difference is in a prepended pose source
   (`spriteAxes`); not an attribute read in the stock stage.
6. A child's turn runs the other way under a mirror; no compensation.
7. (review) The landed `pointInPlacedBox` stays the one point test of a
   placed sprite, with mirror and shear cases added to its tests; not a
   second function (`pointInPose`).
8. (review) The floor's reach moves into the core, derived from the
   node's posed bound (never the cull box) at each staging;
   `setScreenFloor` and `screenReach`; not the JS `floorReach`.
9. No authored `skew`; `keepWorld` drops the shear and says so.
10. `keepWorld` writes the core's sign rule (the mirror on y).
11. Collision works under any group scale; no reject path.
12. Text runs mirror with their ancestors; no counter-flip.
13. Sprite `flipX`/`flipY` stay a frame mirror.
14. A bad `scale` throws.
15. (review) A group with a scale of 0 is collapsed and answers no pick
    and no query, by the billboard item's one rule; no second rule in 2d.

### 2d-hull-mesh-bake

1. The meshes land in the frame's own data: `mesh` on `FrameEntry`, a
   `mesh` list in the grid's options; not a mesh file of its own, not
   meshes on the atlas keyed by rect.
2. The stored mesh is the ring (6 to 16 integers on the 0..255
   lattice); not the record's six packed floats, not fractions.
3. A separate flux tool, `2d/hull`, that takes tables only; `2d/atlas`
   stays the one reader of maps and stays a bun tool.
4. The source of the conversion is the table the app passes to the
   slicer; the sheet is an input that is read and not consumed (option
   `sheet`); not the sheet as the source, not a sidecar.
5. (review) A packer map gets its meshes by a chain, `then` on the rule,
   built in this item; not in the stage item (done, without it), not a
   tool that starts a tool, not one flux tool with an XML parser.
6. A grid sheet is covered by a grid table (`GridTable`, a JSON file
   bound to `2d/hull`); not the grid in the rule's options, not
   "runtime only", no new `grid` signature.
7. `createAtlas` gets `mesh: "table"` (no coverage, no pixel read; the
   record is `{ kind: "table" }`, so a literal over a KTX2 texture
   works); not `coverage: false`, not a lazy coverage.
8. The build from pixels stays as `mesh: "hull"`, for sheets made on
   the device.
9. A table's mesh wins over the coverage; an atlas without `mesh` uses
   no mesh.
10. A `mesh: "table"` atlas throws on a table that has no mesh at all;
    not quads without a word.
11. A mesh read back is checked: 3 to 8 points, integers 0..255, every
    turn positive; a grid's list has `cols * rows` entries.
12. The tool bounds the table and the sheet by size (`maxBytes`,
    `maxSheetBytes`) and rejects a rect outside the sheet and a cell
    under one texel.
13. Equality with the runtime build is by construction (the same
    `coverageMask` and `hullMesh`, the same decoder) and by a test that
    compares the packed fields float for float.
14. The pure half is the build-time entry `@solidrt/2d/hull`.
15. `sol tool 2d/hull` needs `-o`; no default output name.
16. `hull.tool.json` declares no default pattern.
17. A KTX2 sheet's meshes come from the source image; a lossy codec may
    leave a faint texel outside the mesh. Accepted.
18. Not changed: the mesh's budget, lattice and record field, the
    shaders, the layers, picking.
19. (review) The chain in the stage: a rule's `then` flattens to steps;
    each step runs in the lane of its own host under its own timeout
    through the one `runTool`; one key and one record per chain; at most
    four steps; not a lane held for the whole chain, not a second
    spawner.
20. (review) The record and the key take a list of steps and
    `STAGE_VERSION` becomes 2; every source converts once more; not the
    old shape beside the new.
21. (review) The tool uses the shared helpers of `@solidrt/core/convert`
    (`countFlag`, `checkSourceSize`, the option readers, `errorMessage`,
    `show`); none of its own.
22. (review) The test through `sol assets` sits in `packages/cli/tests/`,
    beside `atlas-stage.test.ts`; the chain and the tool run on the
    Windows PC before the final review.

### subprocess-process-group

1. A kernel group per child (a process group, a job object); not a walk
   of the process table, not a new session, not cgroups.
2. The option is `group`, default false; not `detached`, not on by
   default.
3. One `kill()` that ends the group; not a second method.
4. The group ends when the child exits, and the status says so
   (`leftover`); not left alive.
5. Windows: created suspended, assigned to a job without breakaway,
   resumed by the documented route; a job that cannot be made fails the
   spawn.
6. (review) Unix: a lifeline guard per group, a `/bin/sh` that reads the
   pipe from a copy on descriptor 3; not PDEATHSIG, not a forked helper,
   not a reader of the background shell's own stdin.
7. A process that leaves the group by its own call is not ended (Unix);
   stated.
8. `stopTree` stays as the CLI's one stop, in `lib/stop-tree.ts`; the
   Windows poll goes.
9. (review) All eight flux-side spawners of the CLI pass `group: true`,
   the three `output()` calls included; not five.
10. The bun side keeps `killTree`, and the two bun kills call it.
11. (review) `ore::child` holds the per-OS part; forge's
    `subprocess.rs`, `process.rs` and the `cfg(windows)` of
    `intl/zone.rs` lose their OS code; the rest of forge's is the
    mediacodec item's.
12. No new crate.
13. The observables are `Child.group` and `leftover`; not a count.
14. (review) `ore::heap` and `ore::crash`; not `ore::process`. This lane
    merges before the platform lane.
15. (review) The Mac mini runs the ore and forge tests only; macOS's
    flux and CLI tests are CI's at the wave's push.

### mediacodec-into-ore

1. One ore facility, `ore::video_codec`, for decode and encode; not two
   modules.
2. A decoded picture crosses as a borrowed `Output<'d>` with lent
   planes; not an owned frame from ore, not an index interface, not a
   self-referential holder.
3. ore owns no thread and no queue for the codec; every call is a poll
   with its wait.
4. Errors as `Result<_, CodecError>`; a format change is absorbed in
   `output()`.
5. `Planes` carries no colour.
6. The encoder takes packed I420 and lends packets to a closure; not a
   `Vec` of packets.
7. forge chooses by asking ore, and keys libvpx on a build fact
   (`cfg(vpx)`); not a cargo feature per dependent.
8. forge keeps the portable half behind a crate-private port with a test
   fake; not presenters over ore's concrete types only.
9. `ore::video_plane` on every target; the plane goes to the decoder as
   an `Rc<VideoPlane>`; forge names no `NativeWindow`.
10. The flux plugin loses its 15 conditionals in the same item.
11. `monotonic_ns` moves to `ore::time`, beside SDL's ticks.
12. `VideoEncoder` loses its `Send` bound; the `unsafe impl Send` is not
    moved.
13. `Output` gives its buffer back when dropped unreleased.
14. The handover retry stays forge's policy.
15. The names (`VideoCodec`, `flush`, `release_at`, `discard`,
    `RateControl`).
16. ore's codec code is feature-free.
17. (review) The allocator setting, the crash filter and
    `intl/zone.rs` are the subprocess item's; this item names the five
    exceptions and writes the final texts, merging second.
18. (review) The clock's test runs once on the Windows PC before the
    final review; not left to CI alone.

### 2d-skeletal-sprites

1. The name `Skeleton`; not `Rig`, not `Model`.
2. One file per skeleton in our own format (`.sol2s`); no runtime parser
   of an outside format.
3. One vertex and one index buffer per skeleton asset, rigid parts
   included; not sprites under bone groups.
4. At most 4 bones per vertex and 256 per skeleton.
5. One palette texture per instance, anchored at the group.
6. No compact 3x2 palette projection.
7. A skeleton takes one place in the layer's draw order; not
   entry-level order, not a target per character.
8. The stand-in entry as a generic alloy primitive, by attribute
   offsets; not a 2d-only split.
9. The place is an ordinary sprite.
10. A static bound from the bake, with an override.
11. Every bone is a `SpriteGroup`.
12. Slot state in a weights register per slot node; not an attachment
    index.
13. A skin change and a draw-order key rewrite the index buffer in JS.
14. (review) The mixer's engine and the clip types move to core under
    core's names, as the lane's first commit; the 3d names go; not
    re-exports, not a base commit.
15. (review) The skin GLSL moves to core's `shaders.ts`; not `gpu.ts`,
    not a copy.
16. The layer material's fragment over a stock skinned vertex stage.
17. (review) The tool `2d/skeleton`, a bun tool; `.skeleton.json` is its
    declared default pattern, a DragonBones export takes a rule.
18. The bake ends in an error for what the format does not hold, shear
    included.
19. Curved keys are resampled to linear at a fixed rate.
20. No weighted deform for core paths.
21. A `d` transition is a backlog item of its own.
22. (review) The tool converts the atlas map its source names itself,
    packer maps included, through one shared map reader and
    `@solidrt/2d/atlas-map`; `dragonBonesFrames` joins that entry; not a
    frame table file only, not a chain.
23. (review) No authored `skew` on a bone or a group.
24. (review) The skinned stage is a node-layer stage: the six-float pose
    record and `spriteAxes`; 12 active attributes of 16 before a
    material's own, with a throw past 16.
25. (review) The pixel test of the stand-in is a GL test
    (`alloy/tests/stand_in.rs`); the order logic stays a lib test.

## Devices and machines

| Machine | Lane | What for | How long | Attended |
|---|---|---|---|---|
| This desktop | all five | tests, probes, release reads | - | no |
| Tablet (SM-T500) | platform | "before" block (wave-start client): decode, plane, record | 45 min | no |
| Tablet | platform | "after" block; plus the subprocess guard script under the device shell (5 min) | 50 min | one look at the plane if `screencap` shows black |
| Tablet | sprites | axis-scale: the new vertex source links, frame times, read-back; hull: "before" launch read | 30 + 30 min, one session | no |
| Tablet | sprites | hull: "after" launch reads | 30 min | no |
| Tablet | skeletal | sprite bench before and after, the skeleton crowd, picture checks | 60 min | looks at the end (order, between two sprites, no flicker, the bend) |
| TV (Mali-T860) | sprites | axis-scale: link and read-back, frame times | 30 min, if free | no |
| TV | gpu-timing | one read of the frame figure | 15 min, if free | no |
| TV | platform | plane page and texture probe (32-bit, MTK decoders) | 20 min, if free | no |
| TV | skeletal | one picture check | 10 min, if free | no |
| Pixel 7 | platform | the hardware VP9 encoder, after only | 15 min, if free | no |
| Windows PC | gpu-timing | the probe, the in-situ reads, before and after | about 60 min (the plan gives no figure) | one look for flicker or a stale frame |
| Windows PC | subprocess | ore, forge, flux, CLI tests; spawn numbers; Ctrl+C during `sol assets` | 45 min | 5 min unless scripted |
| Windows PC | sprites, platform | in the subprocess session: hull's tool, rule and stage tests (15 min); `cargo test -p ore --lib time` (5 min) | 20 min | no |
| Mac mini (ssh) | gpu-timing | the probe's printout and offscreen references, the tests | about 30 min (the plan gives no figure) | no |
| Mac mini (screen) | gpu-timing | the windowed phases and the in-situ read | 15 min, at the lane's end | yes |
| Mac mini (ssh) | subprocess | `cargo test -p ore`, forge's subprocess tests, release numbers if the disk allows | 30 min | no |

Clashes and sharing:

- The tablet is asked for by three lanes, about 4 hours in six blocks:
  one lane at a time. It is in use by another session on 2026-12-23
  (`lane/scroll-content`). The platform lane's "before" block needs no
  lane code and can go first. The four TV reads fit one session of about
  75 minutes when the TV is free.
- The Windows PC: two sessions (gpu-timing; subprocess with the two
  small runs of the other lanes), not at the same time.
- The Mac mini: two lanes; 6.6 GiB of free disk, so one build at a time,
  one target directory, removed after; the attended 15 minutes come at
  the end of the gpu-timing lane.
