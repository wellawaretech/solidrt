---
title: 2d groups scale per axis, negative included, to mirror a subtree
description: A 2d group takes one uniform scale, so a character whose left half is its right half mirrored cannot be one mirrored group; take scale as number or [x, y] as 3d does, negative allowed, and carry the shear a per-axis scale gives a turned child through the pose record, the pick and the screen-size floor.
created: 2026-12-21
---

# 2d groups scale per axis, negative included

## Symptom

`GroupOptions.scale` in `packages/2d/src/layer.ts` is one number, and the
group transform is written with the same value on both axes
(`fillTransform(..., group._scale, group._scale)`). A cut-out character
whose left limbs are its right limbs mirrored cannot be built as one
group with `scaleX = -1`: each sprite's position and rotation must be
mirrored by hand. Sprite `flipX` does not help: it is a UV swap about the
sprite's own center, not a mirror of a subtree. Core does it in one node
(`<d-view scaleX={-1}>`), which pushes such an app off 2d.

The spatial core already keeps a negative determinant through the 2d
pose projection
([2d-spatial-citizenship](../done/2d-spatial-citizenship.md), tested in
`alloy/src/tests/spatial.rs`). The gap is the 2d API.

## What the code does today (checked 2026-12-21)

- Drawing a mirror already works below the API. The core's `Pose2D`
  record is `[x, y, angle, sx, sy]` with `sy` negative under a mirror
  (`pose2d` in `alloy/src/spatial/mod.rs`). The stock vertex stage
  multiplies the corner by the signed size and the hull corner source
  takes `abs(size)` (`packages/2d/src/glsl.ts`). The sprite pipeline sets
  no face culling (`packages/2d/src/material.ts`, `pipelineFor`).
- The core's index is exact for any affine: pick, overlap, sweep and the
  mover carry a node's box by its whole world matrix, and their triangle
  tests are two-sided (`alloy/src/spatial/collide.rs`,
  `solid_box_contact`; `box_triangles` in `mod.rs`). Cull boxes are the
  world box of the local box (`stage_pose`).
- A per-axis scale that is not a pure mirror gives a turned child a
  SHEAR. `Pose2D` has no shear, so such a child would draw as a
  rectangle while the index holds a parallelogram. This is the main gap,
  and the item did not name it.
- Three places in `packages/2d/src/layer.ts` assume a uniform group
  scale: the pick of a clamped sprite (`pointInSprite` with one angle),
  the screen-size floor's reach (`floorReach(sprite._w, sprite._h, ..)`
  from the LOCAL aspect, which feeds both the pick radius and
  `spatial.setCullPx`), and `keepWorld` (`t._scale = LOCAL_POSE[3]`).
- The group scale transition already takes a pair: `toNodeTransition`
  lifts `number | [x, y]` into the core's scale lane. Only the docs say
  "uniform".
- 2d has no physics bodies. Its collision is world-space volume queries
  against the sprites' columns, so there is nothing to reject.

## Prior art

- Godot `Node2D`: `scale: Vector2`, negative allowed, plus `skew`. Its
  `Transform2D` is the full plane affine; a child under a per-axis parent
  shears. The decomposition is rotation, scale, skew, with the y column
  at `rotation + skew`.
- PixiJS `Container`: `scale` as a point (a number sets both), `skew`,
  full affine world transforms.
- Unity `Transform.localScale: Vector3`, negative allowed. The renderer
  uses the full matrix, so children shear; `lossyScale` and
  `SetParent(.., worldPositionStays)` are documented as lossy there.
- Three.js `Object3D.scale: Vector3`; full matrices when drawing;
  `attach` is documented as not supporting non-uniform parents.
- Spine: a bone has `scaleX`/`scaleY`, and its world transform is the
  plane affine `a b c d`; mirrored skeletons are `scaleX = -1`.
- CSS: `scale: x y`; a turn inside a mirrored box runs the other way on
  screen.
- In this tree: `@solidrt/3d` takes `scale?: Vec3 | number`
  (`packages/3d/src/math.ts`), and its `decompose` drops shear and says
  so. Core views take `scale` times `scaleX`/`scaleY`.

The shared shape: one `scale` value per node with a component per axis,
negative allowed; the hierarchy composes full affines, so a per-axis
scale over a turned child draws sheared; a child's turn runs the other
way under a mirror; reading a world pose back into position, turn and
scale drops shear, and says so.

Deviations: none in the drawn result. We do not add an authored `skew`
option (Godot and PixiJS have one, Unity and Three.js do not); see
decision 9.

## Decisions

1. Chose `scale?: number | [number, number]` on `GroupOptions` and on
   `<Group>`, a number meaning both axes, as `@solidrt/3d` spells it.
   Rejected `scaleX`/`scaleY` beside `scale` (the core view form): 2d
   handles are the spatial API next to 3d, and two spellings of one
   scale break "one way to say a thing".
2. Chose to allow any finite value per axis: negative mirrors, zero
   collapses the subtree (it draws nothing, as a zero-size sprite does).
   Rejected a mirror-only rule (equal magnitudes): it is a per-axis API
   that refuses per-axis values, and squash and stretch need them.
3. Chose to draw what the hierarchy says, shear included: the pose
   record carries a skew. Rejected dropping the shear at the record
   (a turned sprite under scale `[2, 1]` would draw as a rectangle while
   pick, overlap and culling use the true parallelogram).
4. Chose to extend `Pose2D` in place to `[x, y, angle, sx, sy, skew]`
   (Godot's decomposition; `skew` is 0 without shear). Rejected a second
   projection with the raw 2x2: the stage contract (`iRot`, `iScale`,
   the size the clamp and the hull push read) would have to be derived
   again in GLSL for every layer kind, and the record is the same size.
5. Chose to keep the layer-kind difference in the source the layer
   prepends: a pose source gives `spriteAxes`, with the skew on a node
   layer and without it on record and tile layers. Rejected reading the
   skew in the stock stage: record and tile layers have no such
   attribute, and a program that reads an attribute no layout declares
   does not link here. A custom stage that ends in `SPRITE_VERTEX_BODY`
   needs no change.
6. Chose the mirror rule of every reference: a child's `rotation` is in
   its parent's frame, so under a mirrored group it runs counter-clockwise
   on screen; the group's own `rotation` applies after its own scale and
   keeps its direction. Rejected compensating the sign: the mirrored
   half of a character must turn as the mirror of the other half.
7. Chose to test a clamped sprite's pick by the inverse of its world
   2x2 (exact under mirror and shear). Rejected keeping `pointInSprite`
   with an angle there: it cannot hold a parallelogram. `pointInSprite`
   stays for the record layer, which has no groups.
8. Chose to move the screen-size floor's reach into the core: the node
   holds its floor, the core computes the reach from the node's world
   pose each time it stages the record, and a query gives the pick its
   radius. Rejected the JS `floorReach` over the sprite's local w/h: the
   world aspect now differs from the local one, and changes natively
   during a group scale transition, where JS does not run.
9. Chose no authored `skew` on groups or sprites. A handle holds
   position, rotation and scale; `keepWorld` across a sheared frame keeps
   position, the x axis' turn and both axis lengths with the mirror sign,
   and drops the shear, as `decompose` in `@solidrt/3d`, Three's `attach`
   and Unity's `SetParent` do. Rejected a throw (a re-home that worked
   one frame would throw the next, while a scale transition runs), and
   rejected adding `skew` here: it is a separate authored concept, and
   adding it later breaks nothing.
10. Chose the core's `Pose2D` sign rule for what `keepWorld` writes: the
    mirror sits on y. A group authored `[-1, 1]` and re-homed reads back
    as `[1, -1]` with half a turn more; the transform is the same.
    Rejected a second rule in JS.
11. Chose to support collision under any group scale: the queries are
    world-space and the core's tests are exact for any affine. Rejected
    a reject path: there is no 2d body to reject.
12. Chose to leave text runs as they are: a run is a group subtree, so
    it mirrors and stretches with its ancestors (mirrored text reads
    backward, as in every reference). A run takes no scale of its own in
    this item. Rejected a counter-flip for glyphs: no reference does it.
13. Sprite `flipX`/`flipY` stay a frame mirror. A negative sprite `w` or
    `h` stays what it is today, a mirror of that one sprite.
14. Chose to validate: `scale` is a finite number or a pair of finite
    numbers, else the write throws (the dev validation policy).

## Decisions that need the maintainer

The plan goes ahead with each recommendation.

1. **Shear.** The item asks for a per-axis scale "negative included" and
   lists the readers of a mirror. It does not say what a per-axis scale
   that is not a mirror does to a turned child. Scenario: a group with
   `scale: [1.3, 0.8]` (a squash) holds a limb sprite turned 30 degrees.
   The true shape is a parallelogram; the core's index already holds
   one; today's pose record can only draw a rectangle. The fix changes
   public shapes the item does not give: the record of
   `flux:spatial.bindPoseRecord` grows to six floats, and
   `POSE_ATTRIBUTES` in `@solidrt/2d/glsl` gains `iSkew` (one more
   vertex attribute on node layers: 11 of the 16 that GLES 3.0
   guarantees on a quad layer, 13 on a hull layer, before a material's
   own). Recommendation: do it (decisions 3 to 5). The other choice is
   a mirror-only scale, which is cheap but leaves `[x, y]` refusing most
   of its values.
2. **The floor's reach in the core.** `spatial.setCullPx(node, px)`
   takes a reach that JS computes from the sprite's local aspect
   (`layer.ts`, `writeSprite`). Under a group with `scale: [4, 1]` the
   world aspect is four times the local one, so a floored sprite is
   culled early and its pick radius is short. Recommendation: rename it
   to `spatial.setScreenFloor(node, px)` (the floor itself; the core
   derives the reach per staged pose), add
   `spatial.screenReach(root): number` for the pick radius, and remove
   `floorReach` from `@solidrt/2d` (no user is left). These are new and
   changed public names.
3. **No authored `skew`.** Godot and PixiJS let the app write a skew on
   a node; Unity, Three.js and `@solidrt/3d` do not. Without it,
   `setParent(.., { keepWorld: true })` out of a sheared frame keeps
   everything but the shear. Recommendation: leave `skew` out of this
   item and document the loss (decision 9). The skeletal item may want
   it for Spine's `shearX`/`shearY`; it would then land there, for
   groups and bones alike.

## Design

### API (`packages/2d`)

```ts
/** Group fields, all optional: absent keys keep values. */
export type GroupOptions = {
  x?: number
  y?: number
  /** Rotation, radians, clockwise (y-down space), applied after `scale`. */
  rotation?: number
  /** Scale on the whole subtree: a number scales both axes, a pair
   * `[x, y]` each one. Negative mirrors (`[-1, 1]` mirrors the subtree
   * left to right), zero collapses. Default 1. */
  scale?: number | [number, number]
  visible?: boolean
}

export type SpriteGroup = {
  // ...
  readonly _scaleX: number   // replaces _scale
  readonly _scaleY: number
}

// <Group>
scale?: number | [number, number]
```

`SpriteTransition.scale` keeps its type
(`SpriteTransitionSpec<[number, number] | number>`); its doc changes to
"a group's scale (`from: s` or `from: [x, y]`)". No code change in
`toNodeTransition`.

`setGroup` compares per axis (a fresh pair with the same values is not a
write). `addGroup`, `setGroup` and `<Group>` run
`checkGroupScale(site, scale)` (new, private, `layer.ts`).

`keepWorld` on a group writes `_scaleX = LOCAL_POSE[3]`,
`_scaleY = LOCAL_POSE[4]`. The comment on the dropped shear replaces the
"a group's scale never is" comment.

### Pose record (`alloy`, placement question 3: the scene)

- `InstanceProjection::Pose2D` becomes six floats
  `[x, y, angle, sx, sy, skew]`. `angle` and the sign rule of `sy` do not
  change. `skew` is the turn of the y axis away from a right angle:
  column 1 is `sy * (-sin(angle + skew), cos(angle + skew))`, so
  `skew = atan2(-m4 * sign, m5 * sign) - angle`, wrapped to
  (-pi/2, pi/2), where `sign` is the sign `sy` took. `HIDDEN_POSE2D` and
  `floats()` follow. `pose2d` in `alloy/src/spatial/mod.rs`.
- `flux/src/alloy_plugins/spatial.rs`: doc comment of `bind_pose_record`
  only (placement question 1: marshalling, no logic).
- `packages/flux-types/gui/spatial.d.ts`: the `bindPoseRecord` record.

### Screen floor (`alloy`, placement question 3)

- `Spatial::set_cull_px` becomes `Spatial::set_screen_floor(id, px)`:
  the floor of the node's screen-size clamp, view pixels, 0 = off.
- `stage_pose` computes the staged box's `px` from the floor and the
  pose: the furthest plane corner of the node's local box from its
  origin, through the record's 2x2, at the scale that puts the smaller
  axis on the floor (`floor / min(|A|, |B|)`); 0 for a collapsed pose.
  It reads the local box, so a box that is not centered on the origin
  (the anchor item) needs no second rule.
- `Spatial::screen_reach(root) -> f64`: the largest such reach over the
  shown nodes under `root` that hold a floor, from their world matrices
  now. The core keeps the set of nodes with a floor, so the cost is the
  size of that set, with no JS per node.
- `flux:spatial`: `setCullPx` becomes `setScreenFloor(node, px)`; new
  `screenReach(root: NodeId): number`. Thin marshalling in
  `flux/src/alloy_plugins/spatial.rs`.

### GLSL (`packages/2d/src/glsl.ts`)

Driver faults that apply (`okf/notes/gpu-driver-faults.md`): "angle
scalarizeVecAndMatConstructorArgs" (matrix constructors from vectors on
Mali and NVIDIA) and the open check "No shader translator on the native
drivers". So the basis is two `vec2` values written by components, never
a `mat2`. No runtime-indexed array is added (the hull source's own
rule).

- `POSE_ATTRIBUTES` gains `{ name: "iSkew", format: "float32" }`; the
  header comment and `POSE_FLOATS` (6, `layer.ts`) follow.
  `LAYER_ATTRIBUTE_NAMES` then reserves the name by itself.
- New `spritePoseSource(skewed: boolean): string`, prepended before the
  corner source. It defines
  `void spriteAxes(float rot, out vec2 axisX, out vec2 axisY)` and
  `float spriteSkewGrip()`.
  - `skewed` (a node layer): declares `in float iSkew`;
    `axisX = (cos rot, sin rot)`,
    `axisY = (-sin(rot + iSkew), cos(rot + iSkew))`; the grip is
    `sqrt(max(1.0 - abs(sin(iSkew)), SKEW_GRIP_FLOOR))`, the least a
    shear shortens a distance.
  - not skewed (record and tile layers): the same axes from one
    `cos`/`sin` pair, grip 1.0. Their vertex cost does not change.
- `SPRITE_VERTEX_BODY`: `world = center + corner.x * axisX + corner.y *
  axisY` after `spriteAxes(rot, axisX, axisY)`. Its expected locals do
  not change.
- Hull `spriteCorner`: the push divides by `zoom * spriteSkewGrip()`, so
  the pushed outline still covers the texels under a shear.
  `SKEW_GRIP_FLOOR` is a named constant with its comment.
- `packages/2d/src/material.ts`: `programFor` and `pipelineFor` key on
  whether the layouts hold `iSkew`, and prepend
  `spritePoseSource(skewed)`. Check the tile pipeline
  (`tile-pipeline.ts`) and prepend the unskewed source there if it
  compiles the stock stage.
- The clamp does not change: `iScale` is still the two axis lengths
  (`sy` signed), and `screenSizeScale` takes `abs`. Under a shear the
  clamp measures the axis lengths.

### Pick (`packages/2d/src/pick.ts`, `layer.ts`)

- New pure `pointInPose(px, py, world, scale): boolean` in `pick.ts`:
  `world` is the column-major world matrix; the point goes through the
  inverse of its 2x2 (about the translation), and is inside when both
  local coordinates are within the unit box times `scale`. A zero
  determinant is a miss. It takes the unit box as an argument-free
  constant today; the anchor item gives it the box (see overlap).
- `layer.pick`, clamped path: `scale = screenSizeScale(|col0|, |col1|,
  zoom, min, max)`, then `pointInPose`. The candidate radius is
  `spatial.screenReach(root) / zoom`. `reach`, `reachDirty` and the
  `floorReach` calls leave `layer.ts`; `writeSprite` calls
  `spatial.setScreenFloor(node, min)` when the layer culls or the floor
  changed. `floorReach` leaves `pick.ts` and `index.ts`.

### Docs

- `packages/2d/AGENTS.md`: the Groups section ("UNIFORM scale" goes),
  a short "Mirror a subtree" entry (scale `[-1, 1]`; child turns run the
  other way; text mirrors; `flipX` is the frame, not the subtree), the
  `keepWorld` paragraph (shear is dropped), the `<Group>` table row, the
  clamp paragraph (the reach is the core's).
- `packages/2d/agents/motion.md` (a group's scale `from`),
  `agents/materials.md` (`iSkew`, `spriteAxes`, a stage that places by
  hand ignores shear unless it calls `spriteAxes`).
- `docs/` pages that list group props or the pose record, if any name
  them (grep `scale` under `docs/` for 2d).
- `okf/done/2d-spatial-citizenship.md` is history; it does not change.

## Overlap with the wave

- [texture-anchor-and-frame-pivot](../done/texture-anchor-and-frame-pivot.md)
  (same lane, before this item) changes the same three places: the
  placement in the stock vertex stage, the clamped pick's exact test,
  and the sprite's box (so the cull reach). Proposal: that item owns the
  anchored unit box (where the box sits relative to the node's origin).
  This item owns the matrix form: `spriteAxes`, `pointInPose` (which
  then takes the anchored box), and the reach rule in the core, written
  over the node's local box so an off-center box is already right. If
  that item adds its own point test, this item replaces it; one test
  remains.
- [2d-skeletal-sprites](2d-skeletal-sprites.md): Spine bones scale per
  axis and shear. A plain sprite hung on a bone group needs this item's
  skew to draw right. The skinned mesh takes full matrices from the
  palette sink and does not read `Pose2D`. An authored `skew`
  (maintainer question 3) belongs there if it is wanted.
- [2d-atlas-map-import](../done/2d-atlas-map-import.md): no shared code.
- [desktop-gpu-frame-time-includes-buffer-wait](desktop-gpu-frame-time-includes-buffer-wait.md):
  the desktop before and after numbers below read the GPU frame time
  that item corrects; take them on one build of that code, both sides.

## Tests

Rust, `alloy/src/tests/spatial.rs` (run: `cargo test -p alloy --lib
spatial`; alloy declares no test feature in what was read, confirm the
flags against `.github/workflows/ci.yml`):

- `pose_records_decompose_world_and_preserve_mirroring`: six floats,
  skew 0 for the turned and the mirrored case.
- New: a child turned 30 degrees under a parent scaled `[2, 1]` gives
  the skew whose rebuilt columns equal the world matrix; the same under
  `[-2, 1]`.
- New: the screen floor's reach for a centered box under a uniform, a
  per-axis and a sheared ancestor; `screen_reach(root)` is the largest;
  hidden and other-root nodes do not count. The existing `set_cull_px`
  test moves to the new name.

JS, `packages/2d/tests/` (run: `bun run sol test`; typecheck: `bun run
sol check`):

- `pick.test.ts`: `pointInPose` against an oracle (a point mapped
  through the forward matrix) over random affines, mirrors and shears
  included; a zero determinant misses. The `floorReach` cases go.
- New `group-scale.test.tsx` (app test, `readTexture`):
  - drawing: an asymmetric subtree (two tinted sprites, one turned)
    under `scale: [-1, 1]` reads back as the column-mirror of the same
    subtree under scale 1; under `[2, 1]` the turned sprite covers the
    sheared parallelogram's pixels and not the rectangle's corners;
  - a hull layer under `[-1, 1]` and under a shear draws the whole
    shape (no clipped edge);
  - picking: `layer.pick` at mirrored points hits the mirrored sprites,
    with and without a floor, and inside and outside the sheared shape;
  - culling: a floored sprite under `scale: [4, 1]` stays drawn at the
    view's edge where the old reach culled it;
  - collision: `overlap` and `moveAndSlide` against a sprite under a
    mirrored group push out along the mirrored normal;
  - `keepWorld` out of a mirrored group keeps the world matrix; out of
    a sheared frame keeps position, x turn and axis lengths;
  - validation: `scale: [1]`, `NaN` and a string throw.
- `native-motion.test.tsx`: a group scale transition `from: [-1, 1]` to
  `[1, 1]` runs with no JS between frames (the clock stepped), passes
  through the collapsed pose, and fires `onTransitionEnd` with
  `component: "scale"`.
- `text.test.tsx`: a run under a mirrored group reads back mirrored.
- `screen-floor.test.tsx` and `view-culling.test.tsx`: updated for the
  renamed binding and the six-float record.
- `materials.test.tsx`: a custom stage over `SPRITE_VERTEX_BODY` still
  compiles and draws on node, record and tile layers.

Before staging: `bun scripts/audit.ts`, `cargo clippy -p alloy -p flux`.

## Device runs and measurements

The pose record is on the per-frame path and the vertex stage on the
bulk path, so a release measurement before and after is part of the
report.

- Desktop (release client): a node layer of many moving sprites under
  groups. Read the CPU time of the spatial flush and the GPU frame time
  before and after. Read the time of `layer.pick` with a few thousand
  floored sprites before (JS reach) and after (`screenReach`).
- Tablet (Adreno 610) and TV (Mali-T860), when the maintainer says they
  are free: the new vertex source compiles and links (`out` parameters,
  one more attribute), then the same frame times. Picture first: the
  `group-scale` scene's read-back on the device against the desktop's,
  and the frame counters against the refresh rate. A wrong picture shows
  as a difference in the mirrored or sheared read-back, or a hull edge
  cut. Numbers count only after that check.
- No look by the maintainer is needed unless a read-back differs.

## Done looks like

- A subtree under a group with scale `[-1, 1]` draws, picks, collides
  and culls as the mirror of the same subtree under scale 1, child
  rotations included.
- A turned sprite under a group with scale `[2, 1]` draws the same
  parallelogram that `pick` and `overlap` report.
- A floored sprite under a per-axis group is neither culled early nor
  missed by `pick`, also while the group's scale is in a native
  transition.
- A per-axis group scale transition runs native, through a mirror.
- `<Group scale={[-1, 1]}>` typechecks and works; a bad `scale` throws.
- The tests above exist and pass; `bun run sol check` and the audit are
  clean; the release numbers are in the report.
- AGENTS.md says how to mirror a subtree; the item is in `okf/done/`
  and the index is regenerated.

## Steps

1. alloy: `Pose2D` with skew, its tests. flux doc comment and
   `flux-types`. 2d: `POSE_FLOATS` 6 and `iSkew` in `POSE_ATTRIBUTES`,
   so the tree still draws (the stage ignores the attribute; a declared
   attribute no program reads is skipped).
2. 2d GLSL: `spritePoseSource`, `spriteAxes` in `SPRITE_VERTEX_BODY`,
   the hull grip, the program key in `material.ts`. Materials tests.
3. alloy and flux: `set_screen_floor`, the reach at staging,
   `screen_reach`; `setScreenFloor` and `screenReach` with types. Rust
   tests.
4. 2d pick: `pointInPose`, the clamped path over it, `screenReach` for
   the radius, `floorReach` and the reach cache removed.
5. 2d API: `scale?: number | [number, number]`, `_scaleX`/`_scaleY`,
   `checkGroupScale`, `setGroup` per axis, `keepWorld`, `<Group>`.
6. Tests: `group-scale.test.tsx` and the updates listed above.
7. Docs: AGENTS.md, `agents/motion.md`, `agents/materials.md`, `docs/`.
8. Release measurements on the desktop; device runs when the devices
   are free.
