---
title: Wave - sprites posed natively, and the desktop GPU frame time
description: Three items planned 2026-12-21 as the second half of a wave split in two, to run after wave-asset-conversion - the desktop GPU frame time, 2d group axis scale and 2d skeletal sprites; holds the lanes, the devices and every open question with its recommendation.
created: 2026-12-21
---

# Wave: sprites posed natively, and the desktop GPU frame time

The second half of a wave split on 2026-12-21; it runs after
[wave-asset-conversion](wave-asset-conversion.md), whose anchor item and
tool contract these plans build on. Its plans are written; the
side-by-side review runs when this wave starts, against what the first
wave landed.

## Items and lanes

| Lane | Items, in order | Area | Devices |
|---|---|---|---|
| gpu-timing | [desktop-gpu-frame-time-includes-buffer-wait](desktop-gpu-frame-time-includes-buffer-wait.md) | alloy | this desktop (NVIDIA, Wayland); the Windows PC; the Mac mini (one session at its screen); the TV if free |
| sprites | [2d-group-axis-scale](2d-group-axis-scale.md) | alloy, 2d | desktop; tablet and TV for the release measurements |
| skeletal | [2d-skeletal-sprites](2d-skeletal-sprites.md) | alloy, core, 2d, 3d | desktop; the tablet for about an hour |

Dependencies: `2d-skeletal-sprites` lands after `2d-group-axis-scale`
(both edit `packages/2d/src/layer.ts`; bones are groups) and after the
first wave's anchor item and tool contract.

## State

- 2026-12-21: plans written; waits for wave-asset-conversion.

## Open questions for the maintainer

Each with its recommendation; the plans go ahead with it.

**desktop-gpu-frame-time-includes-buffer-wait: the macOS windowed read.**
The Mac mini opens no window over ssh, so the probe's windowed phases and
the in-situ read of `gpuFrameExecMsPerFrame` cannot run there without
someone at its screen. Recommendation: the lane runs Linux (Wayland and
XWayland) and Windows alone and the headless parts on the Mac by ssh, and
asks for one session of about 15 minutes at the Mac at the end of the
lane; the item is not done before that read.

**desktop-gpu-frame-time-includes-buffer-wait: the TV.** The Mali-T860 TV
shows the same reading (whole periods, the open check in
`okf/notes/gpu-driver-faults.md`), and the new frame spans reach its path
if its frame timestamps are not armed (not checked). Recommendation: one
read on the TV if it is free during the lane; if not, the open check
stays open in the register with the new span named.

**2d-group-axis-scale: shear.** A per-axis group scale that is not a
pure mirror gives a turned child a shear (a limb turned 30 degrees under
a group with `scale: [1.3, 0.8]`). The core's index already holds the
parallelogram; the `Pose2D` record can only draw a rectangle. Drawing it
right changes shapes the item does not give: the `bindPoseRecord` record
grows from five to six floats (`skew`), and `POSE_ATTRIBUTES` in
`@solidrt/2d/glsl` gains `iSkew`, one more vertex attribute on node
layers. Recommendation: do it; the other choice is a mirror-only scale
that refuses most `[x, y]` values. The plan goes ahead with the skew.

**2d-group-axis-scale: the floor's reach moves into the core.**
`spatial.setCullPx(node, px)` takes a reach that JS computes from the
sprite's local aspect. Under a group with `scale: [4, 1]`, or during a
native group scale transition, that reach is wrong, so a floored sprite
is culled early and missed by `pick`. Recommendation: rename it to
`spatial.setScreenFloor(node, px)` (the core derives the reach per
staged pose), add `spatial.screenReach(root): number` for the pick
radius, and remove `floorReach` from `@solidrt/2d`.

**2d-group-axis-scale: no authored skew.** Godot and PixiJS let an app
write a skew on a node; Unity, Three.js and `@solidrt/3d` do not.
Without it, `setParent(.., { keepWorld: true })` out of a sheared frame
keeps position, turn and axis lengths and drops the shear.
Recommendation: leave `skew` out of this item and document the loss; if
the skeletal item wants Spine's shear, it adds `skew` there for groups
and bones alike.

**2d-skeletal-sprites: a skeleton takes one place in the layer's draw
order, through a new `standIn` option of `flux:gpu` `addDraw`.** A sprite
layer is one instanced entry per view (`packages/2d/src/views.ts`,
`createViews`), ordered and culled by the core. A skeleton is another
pipeline, so today it could only draw under or over all the sprites: a
character could not stand between a tree and a fence under
`orderBy: "y"`. The plan adds a generic alloy primitive: an entry that
draws in place of one record of another entry, at that record's place in
its order, with its instance buffers bound at that record; alloy gets an
instance-offset draw for it (by attribute offsets, no base instance).
The cost is 2 more draw calls per visible skeleton per view.
Recommendation: build it; the smaller alternative (entry-level order) is
wrong for every top-down scene. The plan goes ahead so.

**2d-skeletal-sprites: the public names.** The item gives none.
Recommendation: `Skeleton`, `SkeletonData`, `loadSkeleton`,
`decodeSkeleton`, `encodeSkeleton`, `addSkeleton`, `setSkeleton`,
`setSlot`, `createMixer`, `<Skeleton>`, the file extension `.sol2s`, the
tool `sol tool 2d/skeleton`, and `.skeleton.json` for a source in our own
format. "Rig" is taken (`flux:spatial` and 3d's `RigSpec` use it for the
animation state). The plan goes ahead so.

**2d-skeletal-sprites: the mixer moves to core.** `createMixer` is in
`packages/3d/src/mixer.ts`, typed over 3d's `Model` and `SceneNode`; 2d
needs the same policy (play, crossfade, layers, markers).
Recommendation: its engine and the clip types move to `@solidrt/core`
(`createClipMixer`, `Clip`), 3d's `createMixer` keeps its surface and
tests, and 2d's `createMixer(skeleton)` returns the same `Mixer` type
without root motion delivery and `bindCurve`. This adds exports to core
and is a base commit for the skeletal and assets lanes (the assets lane
moves the same types to `model-types.ts`). The plan goes ahead so.

**2d-skeletal-sprites: Spine exports need a decision on a dependency.**
Read on 2026-12-21: the Spine Runtimes License Agreement lets anyone
integrate the runtimes if each user of the result has a Spine Editor
licence, the result does not replace the editor, and the licence ships
with it; neither it nor the Spine Editor License Agreement says anything
about the export format or about other software that reads it.
DragonBones (runtime and format) is MIT. Three ways for Spine: (a) the
official `@esotericsoftware/spine-core` (4.3.15, licence
`LicenseRef-LICENSE`) as an optional peer of the bake tool, installed by
the developer, never bundled by us, never in the runtime, with
constraints baked exactly by sampling; (b) a reader of our own from the
public format page, without constraints; (c) no Spine input.
Recommendation: (a); (b) has a derivation risk an agent-written reader
cannot rule out. The plan goes ahead with our own plain format and
DragonBones JSON, and adds the Spine reader as one module after the
answer. A reading of the texts, not legal advice.

**2d-skeletal-sprites: a `d` transition becomes a backlog item of its
own.** The item asks whether a CSS-style `d` transition is worth it. It
is (an app that animates `d` already pays the native tessellation per
frame plus the JS string), but it does not make a bend and it lives in
the rendertree's transitions, so the plan does not build it here; the
lane files the backlog item, whose first step is the measurement. A
weighted deform on core paths is rejected: the 2d skinned mesh is the
one deform.

## Notes for wave 2

From the plan review of [wave-asset-conversion](wave-asset-conversion.md)
on 2026-12-21. Nothing in the first wave blocks these plans. Each note
is what a plan here must adapt to; the plans are not rewritten, and the
side-by-side review of this wave checks them against what landed.

**2d-group-axis-scale**

- The point test of a placed sprite exists when this wave starts:
  `pointInPlacedBox(px, py, world, left, top, scale)` in
  `packages/2d/src/pick.ts`, over the inverse of the world matrix, with
  a zero determinant as a miss. This plan's `pointInPose(px, py, world,
  scale)` is the same function without the box. Keep the landed name
  and signature, add the mirror and shear cases to its tests, and add
  no second function.
- `floorReach` has the signature `floorReach(w, h, minScreenPx, left,
  top)` when this wave starts. The plan removes it for
  `spatial.setScreenFloor`; the core's reach must then come from the
  node's local bounds, which the anchor item sets per sprite with
  `spatial.setBounds` (an off-center unit box, mirrored under a flip).
  The plan says so already; the test needs an anchored, floored sprite.
- The node layer's sprite record is 20 floats (`iBox` added) and the
  stock vertex stage calls `spritePlace`; a custom stage that does not
  call it throws. `iSkew` goes into the pose attributes beside that.
  Count the attributes again: the anchor plan counts 13 of 16 on a hull
  node layer before `iSkew`; this plan's "11 of 16" was counted before
  `iBox`.
- The lane no longer holds the anchor item ("same lane, before this
  item" in the plan's overlap): it landed a wave earlier.

**2d-skeletal-sprites**

- The clip types are in `packages/3d/src/model-types.ts` when this wave
  starts (the glTF item moved every `Model*` type there from
  `gltf.ts`), and that item decided "no re-export, one place per name".
  The move to core takes them out of `model-types.ts`. The plan's "base
  commit for the skeletal and assets lanes" has no assets lane left to
  serve; it is this wave's own base commit if another lane here needs
  it, else the lane's first commit.
- The tool contract is `@solidrt/core/convert`. A result has two
  lists: `inputs` (read; a change converts again) and `consumed`
  (inside the output; not shipped). The rig tool reports the atlas map
  and the pages its source names as `inputs` and not as `consumed`, or
  the app's sheets stop shipping.
- A tool reads source files, not what the stage made of them. When the
  atlas map a rig names is a packer map bound to `2d/atlas`
  (`assets/hero.xml`), the rig tool sees the XML, not the frame table.
  It converts it with the mapping functions of `@solidrt/2d/atlas-map`,
  or the plan limits the rig's map to a frame table file; decide in
  this wave's review.
- The stage binds by path pattern. `.json` has no default, so a
  DragonBones or Spine export needs a project rule; the plan's own
  `.skeleton.json` suffix may be a declared default
  (`"sources": ["**/*.skeleton.json"]`). "Reading by content" is the
  tool's check of its input, as in `2d/atlas`.
- Options reach the tool as the rule's `options` and are checked with
  `checkConvertOptions`; the node surface comes from
  `@solidrt/cli/tool-env` (no `node-env.d.ts` in 2d);
  `packages/2d/package.json` already ships `tools/`, and the 2d
  tsconfig already excludes it.
- If the maintainer approves the entry `@solidrt/2d/atlas-map` (an open
  question of the first wave), the rig readers are a build-time entry
  too, as the plan's overlap says; if not, both stay private.
- A tool is found upward from the project as a module is resolved, so
  `2d/skeleton` binds in `packages/2d` and in its demos project.
- The frame table is `FrameEntry`/`FrameTable` with flat `anchorX`,
  `anchorY` and `trim`; where the plan says "the frame pivot", the
  field is the frame's anchor. `orderBy: "y"` sorts by the anchor
  point's y, which the anchor item covers with a test.
- The hull mesh bake is not in the first wave; it is written into
  `gpu-compressed-textures`. Nothing here depends on it.

**desktop-gpu-frame-time-includes-buffer-wait**

- The first wave changes no file of this plan in alloy. Its two text
  edits in the CLI (`packages/cli/src/mcp/main.ts`,
  `packages/cli/agents/debugging.md`) meet the stage item's new
  `get_assets` tool in `mcp/main.ts`: a text merge.
