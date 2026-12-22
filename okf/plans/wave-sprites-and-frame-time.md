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
| sprites | [2d-hull-mesh-bake](2d-hull-mesh-bake.md) | cli, 2d | desktop; the tablet, about 30 minutes before and after, unattended |
| subprocess | [subprocess-process-group](subprocess-process-group.md) | ore, forge, flux, cli | desktop; a second desktop OS |
| sprites | [3d-billboard-bound-in-core](3d-billboard-bound-in-core.md) | alloy, flux, 3d | desktop |
| platform | [mediacodec-into-ore](mediacodec-into-ore.md) | ore, forge | desktop; an Android device for decode and encode |
| skeletal | [2d-skeletal-sprites](2d-skeletal-sprites.md) | alloy, core, 2d, 3d | desktop; the tablet for about an hour |

Dependencies: `2d-skeletal-sprites` lands after `2d-group-axis-scale`
(both edit `packages/2d/src/layer.ts`; bones are groups) and after the
first wave's anchor item and tool contract.

## State

- 2026-12-22: mediacodec-into-ore added (maintainer: OS code in forge moves
  to ore now). Needs a plan before the side-by-side review.

- 2026-12-22: two items added from wave 1's reviews (maintainer):
  subprocess-process-group and 3d-billboard-bound-in-core. Both need a
  plan before this wave's side-by-side review.

- 2026-12-21: 2d-hull-mesh-bake moved here from wave-asset-conversion
  (planned there; it needs that wave's stage, frame table and atlas
  converter). Its plan asks the stage for a chain (`then`), and its
  "Overlap with the wave" lists the changes to the wave-1 plans; this
  wave's review applies them to what wave 1 landed.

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

**2d-hull-mesh-bake: a rule can chain a second tool (`then`).**
`assets/hero.xml` is bound to `2d/atlas`, a bun tool (its XML parser is
bun's). The hull needs that tool's table and the sheet's pixels, and
pixels come only from flux (checked: `Bun.Image` on the pinned bun hands
out encoded bytes, no pixels; flux has no XML parser a script can call).
The stage binds one tool to a source and gives no tool the converted
form of another file, so a Starling pack with hull meshes has no path
through the stage as planned. Recommendation: a rule names one more
conversion of its tool's output, `"then": { "tool": "2d/hull",
"options": { "sheet": "assets/hero.png" } }`; the stage runs the two in
order and ships the last output under the map's path. The stage item
builds it (its rules, key, loop and record take a list of steps; no
type of `@solidrt/core/convert` changes). Its cost for an app: one rule
per sheet, because a frame table does not name its image. The other
choice is one flux tool for the map and the sheet: `2d/atlas` moves to
flux and parses XML with `@xmldom/xmldom` (a new dependency of
`@solidrt/2d`, the atlas plan's second choice). It needs no chain and
one glob rule covers every pack, because a map names its image; it
turns over two reviewed decisions and adds a package to every app that
uses 2d. The plan goes ahead with `then`.

**2d-hull-mesh-bake: the new public names.** `createAtlas(image,
{ mesh: "table" })` (an atlas whose frames take the mesh their table
states; it builds no coverage) and the record `mesh: { kind: "table" }`;
`FrameEntry.mesh`, the ring as 6 to 16 integers on the 0..255 lattice,
x then y; `GridOptions.mesh` (one ring or `null` per cell) and the type
`GridTable` (`cols`, `rows` and the grid options, as a JSON file); the
build-time entry `@solidrt/2d/hull` (`hullFrameTable`, `hullGridTable`);
the tool `2d/hull` with the options `sheet`, `sdf`, `maxBytes`,
`maxSheetBytes`. "Bake" is in no name. Recommendation: these. The plan
goes ahead so.

**2d-hull-mesh-bake: a grid sheet is converted only when its grid is a
file.** The stage converts files, and a `grid(atlas, 16, 16)` call has
its numbers in code. The app moves them to `assets/tiles.grid.json`
(`{ "cols": 16, "rows": 16 }`), binds that file to `2d/hull`, reads it
back with its meshes and calls `grid(atlas, t.cols, t.rows, t)`. A grid
left in code keeps the build on the device (`mesh: "hull"`).
Recommendation: accept it; the measured two seconds were a grid sheet,
so "runtime only" for grids would leave the symptom. The plan goes
ahead so.

**2d-hull-mesh-bake: the build from pixels stays in the runtime, and a
table atlas refuses a table without meshes.** `mesh: "hull"` stays as
it is, for a sheet whose pixels exist only on the device (drawn or
packed in code, cut from a picture the user picks); it is the module
the tool runs, so it is not a second implementation. Over a
`mesh: "table"` atlas, `namedFrames` with a table in which no entry has
a mesh, and `grid` without the mesh list, throw and name the tool: the
other choice draws quads with full overdraw and no sign of it.
Recommendation: both as stated. The plan goes ahead so.

**2d-hull-mesh-bake: the tablet.** The launch measurement needs the
SM-T500 for about 30 minutes, twice (before the item and after it),
with nobody there: a probe with a 2048 sheet of 256 cells, five cold
starts per read, release clients. The picture is checked by the probe
(every converted mesh against the one built from the pixels, and one
snapshot compared pixel for pixel), so no look is needed. The item does
its desktop reads without the tablet and waits for it only for these
numbers.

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

## Decisions of 2d-hull-mesh-bake (planned in wave 1)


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
5. A packer map gets its meshes by a chain: `then` on the rule, built
   in the stage item; not a tool that starts a tool, not one flux tool
   with an XML parser, not a table converted by hand.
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

Changes this plan asks of the reviewed plans (its "Overlap with the
wave" has the old and new text; a second review pass applies them):
asset-build-stage 17 becomes "the bake is the item 2d-hull-mesh-bake",
and a new 20 adds `then`; 2d-atlas-map-import 16 becomes "not in this
tool; `2d/hull` adds the meshes as a `then` step"; under
texture-anchor-and-frame-pivot, `FrameEntry` gets its `mesh` field in
2d-hull-mesh-bake.
