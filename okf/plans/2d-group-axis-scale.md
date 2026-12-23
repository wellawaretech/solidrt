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

## What the code does today (checked 2026-12-21; the anchor item's part again on 2026-12-23, commit b8d6fb2a)

- Drawing a mirror already works below the API. The core's `Pose2D`
  record is `[x, y, angle, sx, sy]` with `sy` negative under a mirror
  (`pose2d` in `alloy/src/spatial/mod.rs`). The stock vertex stage
  places the corner with `spritePlace(unit) * size` (the anchor item:
  the node layer's sprite record is 20 floats and ends in `iBox`, the
  drawn quad's edges about the pose position; a custom stage without a
  `spritePlace` call throws), `size` signed, and the hull corner source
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
- Two places in `packages/2d/src/layer.ts` assume a uniform group
  scale: the screen-size floor's reach (`reachOf`, which calls
  `floorReach(sprite._w, sprite._h, minScreenPx, left, top)` over the
  LOCAL aspect and feeds both the pick radius and `spatial.setCullPx`),
  and `keepWorld` (`t._scale = LOCAL_POSE[3]`). The pick of a clamped
  sprite no longer does: the anchor item landed
  `pointInPlacedBox(px, py, world, left, top, scale)` in
  `packages/2d/src/pick.ts`, over the inverse of the world 2x2, with a
  zero determinant as a miss. It is exact under a mirror and a shear
  already; its tests cover neither.
- Each sprite has a local box in the core, `spatial.setBounds` of the
  anchored unit box (off-center under an anchor, mirrored under a flip:
  `placeBounds` in `layer.ts`).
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
7. Chose to keep the landed point test of a placed sprite,
   `pointInPlacedBox` (the inverse of the world 2x2, exact under mirror
   and shear), and to add the mirror and shear cases to its tests.
   Rejected a second function (`pointInPose`): it would be the same test
   without the box. `pointInSprite` stays for the record layer, which
   has no groups.
8. Chose to move the screen-size floor's reach into the core: the node
   holds its floor, the core computes the reach from the node's posed
   bound (`Bound::posed`, which
   [3d-billboard-bound-in-core](3d-billboard-bound-in-core.md) lands
   first) each time it stages the record, and a query gives the pick its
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
15. Chose no rule of 2d's own for a group with a scale of 0: its
    sprites' records are collapsed, the clamped pick misses
    (`pointInPlacedBox`), and the core's queries miss them by the one
    rule 3d-billboard-bound-in-core lands (a singular world matrix is a
    miss). Rejected refusing a zero scale: a scale transition through a
    mirror passes it.

16. (Maintainer, 2026-12-23, after review round 1: option A; the
    mechanism decided by the coordinator on the round-2 review's
    evidence.) The screen floor answers the frame's ZOOM, taken as its
    largest stretch, not a squash. The clamp measures the CLAMP SIDE `M`
    (world units) = the node's own smaller side, `min(|own.x|,
    |own.y|)` with `own` its local scale (a sprite's w/h, in flight too),
    times `stretch`, the largest singular value of its world x and y
    columns with the own scale divided out (`alloy::spatial::clamp_side`).
    A uniform zoom-out holds a sprite at its floor as before; a per-axis
    frame counts as zoom on its larger axis, so under a squash or a flip
    the sprite thins to a line and reopens and is never grown, and under
    a stretch `[4, 1]` its thin side can sit below the floor (a 10 x 10
    sprite under `[4, 1]` at zoom 0.05 with a floor of 8 draws 8 x 2 px
    where it drew 32 x 8). A sprite's own size going to 0 still grows it.
    The ceiling uses the same side. Mechanism: the core stages `M` per
    pose; the pose record is 7 floats `[x, y, angle, sx, sy, skew, side]`
    with the last two one `float32x2` attribute `iSkewSide` (12 and 14 of
    16 declared, unchanged); the pose source gives `spriteClampSide(size)`
    (the staged side on node layers, `min(|size|)` on record and tile
    layers), which the stock stage and every composed stage pass to
    core's `screenSizeScale(side, ...)`, its one form in GLSL and in JS
    (`screenSizeScale(side, pxPerUnit, minPx, maxPx)`; the `vec2 size`
    and `w, h` forms went in review round 3: one way to say it); the reach is `floor / M` times the far corner, in staging and
    in `screenReach`; the pick reads the side through one new core call,
    `spatial.clampSide(node)`, so JS copies no formula. 3d takes the same
    rule in this item (`minScreenPx` means one thing): the core writes
    `M` into a billboard entry's `uClampSide` with `uModel` (`bindDraw`'s
    `side`), and `spriteQuadHit` reads `spatial.clampSide`; visible
    change: a 1 x 1 sprite under a parent `[4, 1, 1]`, floor 16, at 0.5
    px per unit draws 16 x 4 px where it drew 64 x 16. Rejected: a
    measure from the pose alone (impossible: a 20 x 10 sprite under `[0.1,
    1]` and a 2 x 10 one under `[1, 1]` stage the same record); the own
    size written from JS into the sprite record (stale during a native
    size transition, and unseen by the core's reach); the two ancestor
    axis scales staged (8 floats, and turn-dependent); the literal larger
    of the two axis scales (it depends on a child's turn by up to
    sqrt(2), so a floored sprite spinning under a squashed group would
    pulse).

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
   vertex attribute on node layers: a quad node layer then declares 12
   of the 16 that GLES 3.0 guarantees and a hull node layer 14, counted
   on the landed layouts with `iBox`; `iRenderOrder` is among them and
   no stage reads it, so 11 and 13 are active. A material's own instance
   attributes on a hull node layer have 2 declared slots left, 3 active).
   Recommendation: do it (decisions 3 to 5). The other choice is
   a mirror-only scale, which is cheap but leaves `[x, y]` refusing most
   of its values.
2. **The floor's reach in the core.** `spatial.setCullPx(node, px)`
   takes a reach that JS computes from the sprite's local aspect
   (`layer.ts`, `writeSprite`). Under a group with `scale: [4, 1]` the
   world aspect is four times the local one, so a floored sprite is
   culled early and its pick radius is short. Recommendation: rename it
   to `spatial.setScreenClamp(node, minPx, maxPx)` (the floor itself; the core
   derives the reach per staged pose), add
   `spatial.screenReach(root): number` for the pick radius, and remove
   `floorReach` from `@solidrt/2d` (no user is left). These are new and
   changed public names.
3. **No authored `skew`.** Godot and PixiJS let the app write a skew on
   a node; Unity, Three.js and `@solidrt/3d` do not. Without it,
   `setParent(.., { keepWorld: true })` out of a sheared frame keeps
   everything but the shear. Recommendation: leave `skew` out of this
   item and document the loss (decision 9). The skeletal item does not
   add it either: its bake refuses a source bone with shear (its
   decision 18), so no `skew` option exists on a group, a bone or a
   sprite after this wave.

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

(Superseded in part by decision 16: the record is 7 floats, the skew
shares the `float32x2` attribute `iSkewSide` with the clamp side, and the
pose source also gives `spriteClampSide`. The text below is the round-0
design the shear part still follows.)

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

- `Spatial::set_cull_px` becomes `Spatial::set_screen_clamp(id, min_px, max_px)`:
  the floor and the ceiling of the node's screen-size clamp, view pixels,
  0 = off (the ceiling and the name as built: the wave file's decision 21
  and its consolidation).
- `stage_pose` computes the staged box's `px` from the floor and the
  pose: the furthest plane corner of the node's posed bound
  (`n.bound.posed(m)`: the box and the frame that carries it; for a
  `Bound::Box` the local box with `m` itself) from the frame's origin,
  through the frame's 2x2, at the scale that puts the smaller axis on
  the floor (`floor / min(|A|, |B|)`); 0 for a collapsed pose and for a
  node without a bound. It reads the bound (`set_bounds`), never the
  cull box (`set_cull_bounds`): the reach is of what the node draws. A
  box that is not centered on the origin (the anchored box a sprite
  sets) needs no second rule.
- `Spatial::screen_reach(root) -> f64`: the largest such reach over the
  shown nodes under `root` that hold a floor, from their world matrices
  now. The core keeps the set of nodes with a floor, so the cost is the
  size of that set, with no JS per node.
- `flux:spatial`: `setCullPx` becomes `setScreenClamp(node, minPx, maxPx)`; new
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

- `pointInPlacedBox` in `pick.ts` does not change (signature, the zero
  determinant as a miss). Its doc drops "a group's scale and a mirroring
  group all hold" for "any affine: a per-axis scale, a mirror, a shear".
- `layer.pick`, clamped path: `scale = screenSizeScale(|col0|, |col1|,
  zoom, min, max)` and `pointInPlacedBox(x, y, WORLD, left, top, scale)`,
  as today. The candidate radius is `spatial.screenReach(root) / zoom`.
  `reach`, `reachDirty`, `reachOf` and the `floorReach` calls leave
  `layer.ts`; `writeSprite` calls `spatial.setScreenClamp(node, min, max)`
  when the layer culls or the floor changed. `floorReach` leaves
  `pick.ts` and `index.ts`.
- A group with a scale of 0 on an axis: its sprites' pose records are
  collapsed (no box, nothing drawn, `stage_pose` today), the clamped
  pick misses (`pointInPlacedBox`), and the core's ray and solid contact
  miss them by the one rule of 3d-billboard-bound-in-core's decision 14
  (a singular world matrix is a miss in every query that needs its
  inverse). No second rule here.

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

Agreed in the wave's plan review (2026-12-23).

- [texture-anchor-and-frame-pivot](../done/texture-anchor-and-frame-pivot.md)
  landed a wave earlier. It owns the anchored unit box (`iBox`,
  `spritePlace`, `placeBounds`) and the point test `pointInPlacedBox`.
  This item owns the matrix form (`spriteAxes`) and the reach rule in
  the core, and adds no second point test.
- [3d-billboard-bound-in-core](3d-billboard-bound-in-core.md): same
  lane, before this item, one commit. It makes the node's bound one type
  (`Bound`, `posed`) and every reader in `alloy/src/spatial/mod.rs` goes
  through it; this item's reach in `stage_pose` reads `posed` (design
  above), and its `set_screen_clamp` replaces `set_cull_px` beside that
  item's `set_billboard_bounds` in the same plugin file and `.d.ts`. It
  also fixes the singular-matrix fault of the queries with one rule;
  this item adds the 2d test of a zero-scale group.
- [2d-skeletal-sprites](2d-skeletal-sprites.md) (its own lane, rebased
  on this one): bones are groups and take this item's scale form. A
  plain sprite hung on a bone under a per-axis ancestor needs this
  item's skew to draw right. Its skinned stage is a node-layer stage:
  it reads the six-float pose record and takes its axes from
  `spritePoseSource(true)`, so a skeleton under a sheared ancestor
  draws sheared. The skinned mesh takes full matrices from the palette
  sink and does not read `Pose2D`. It adds no authored `skew`
  (maintainer question 3).
- [2d-hull-mesh-bake](2d-hull-mesh-bake.md) (same lane, after this
  item): it changes comments in `layer.ts` and no record or shader.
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
- New: the screen floor's reach for a centered and an off-center box
  under a uniform, a per-axis and a sheared ancestor, and 0 for a node
  with a floor and no bound; `screen_reach(root)` is the largest;
  hidden and other-root nodes do not count. The existing `set_cull_px`
  test moves to the new name.

JS, `packages/2d/tests/` (run: `bun run sol test`; typecheck: `bun run
sol check`):

- `pick.test.ts`: `pointInPlacedBox` against an oracle (a point mapped
  through the forward matrix) over random affines, mirrors and shears
  included, with centered and off-center boxes; a zero determinant
  misses. The `floorReach` cases go.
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
    view's edge where the old reach culled it; the same for a floored
    sprite with an off-center anchor (`anchorX: 0, anchorY: 1`), whose
    reach is from the anchor to its far corner;
  - a group with `scale: [0, 1]`, unturned, turned, and under a turned
    group: nothing draws, `layer.pick` with and without a floor and
    `raycast` answer nothing, `pickRect`, `overlap` and `moveAndSlide`
    meet each sprite as a flat wall on the collapsed line and nothing
    off it, a tiny honest scale (1e-6) still picks, and nothing throws
    (corrected in review round 1: the core's one rule misses a node
    only where a query needs its inverse);
  - collision: `overlap` and `moveAndSlide` against a sprite under a
    mirrored group push out along the mirrored normal;
  - `keepWorld` out of a mirrored group keeps the world matrix; out of
    a sheared frame keeps position, x turn and axis lengths;
  - validation: `scale: [1]`, `NaN` and a string throw.
- Decision 16 (review round 2): the round-2 review's table as tests in
  `group-scale.test.tsx` (each row's drawn size and reach), the flip
  `[1, 1]` to `[-1, 1]` sampled through the middle (never taller than at
  rest, nothing at 0, reopens), a floored sprite turning under a
  squashed group (its size does not pulse), a native transition of the
  sprite's own size (the side follows every frame), the pick at the same
  poses, the edge-culling and transition-reach tests rewritten to the
  rule; in 3d (`sprite-clamp.test.tsx`) a 1 x 1 sprite under `[4, 1, 1]`;
  in Rust `clamp_side` (uniform, per-axis, turned under per-axis,
  sheared, mirrored, a zero own axis, a 3d column) and the draw sink's
  `uClampSide` write.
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
  are free, about 30 minutes each, nobody there: the new vertex source
  compiles and links (`out` parameters, one more attribute, a hull node
  layer at 14 declared attributes), then the same frame times. Picture first: the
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
3. alloy and flux: `set_screen_clamp`, the reach at staging over the
   posed bound, `screen_reach`; `setScreenClamp` and `screenReach` with
   types. Rust tests.
4. 2d pick: `screenReach` for the radius, `floorReach`, `reachOf` and
   the reach cache removed; the new `pointInPlacedBox` cases.
5. 2d API: `scale?: number | [number, number]`, `_scaleX`/`_scaleY`,
   `checkGroupScale`, `setGroup` per axis, `keepWorld`, `<Group>`.
6. Tests: `group-scale.test.tsx` and the updates listed above.
7. Docs: AGENTS.md, `agents/motion.md`, `agents/materials.md`, `docs/`.
8. Release measurements on the desktop; device runs when the devices
   are free.

## Findings

Found while implementing (2026-12-23), true of the code whatever the plan.

- A pose record "collapsed" was a zero axis length (`sx == 0 || sy ==
  0` in `stage_pose`). A turned child under a group of scale `[0, 1]`
  keeps both axis lengths and has a zero 2x2 determinant, so it staged a
  cull box and drew a zero-area quad. The rule is now the 2x2
  determinant (`plane_det` in `alloy/src/spatial/mod.rs`), which covers
  both.
- The singular-matrix rule of 3d-billboard-bound-in-core makes a node
  with no inverse a miss only where a query carries its input into the
  node's frame (rays, the solid contact, a shaped node). A box's faces
  still answer the overlap, sweep and mover surface tests as triangles,
  exact for a flat box. So a 2d sprite under a group of scale `[0, 1]`
  is a flat wall in the index: `pick` and `raycast` miss it, and an
  `overlap` whose volume crosses the collapsed line touches it. The
  plan's test line "`overlap` answers nothing" holds for a volume off
  that line; `group-scale.test.tsx` asserts that, and says why.
- (Review round 1.) "Covers no area" was an exact `== 0` on a
  determinant made of float products, at three sites (`inverse_affine`,
  `stage_pose`'s collapse, `pointInPlacedBox`). Under a turned frame
  above a scale of 0 the determinant is float noise (about 1e-16 of the
  product of the axis lengths), so the sprite drew nothing yet answered
  `pick`. The rule is now relative: `math::SINGULAR_RATIO` (1e-10) of the
  product of the axis lengths, the same value in `@solidrt/2d`'s
  `planeSingular`; measured margin: noise at most 1.1e-16, a scale of
  1e-6 at least 2e-6.
- (Decision 16's mechanism.) The clamp's measure needs the sprite's own
  width and height beside the pose, which no stage had: the pose record
  carried only the products (own size times the frames' scale), and 3d's
  billboard stage read the same product from `uModel`. Built as decision
  16 says: the core, which knows the node's local scale, stages the side.
