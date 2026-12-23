---
title: The core keeps a billboard's bound
description: The spatial core derives a billboard node's bound at the flush from its world position and the lengths of its world x and y columns (a cube for a full billboard, an upright column for a fixed-y one), flux:spatial binds it as setBillboardBounds, and @solidrt/3d's sprites use it in place of the JS box and the _rescaled hook.
created: 2026-12-22
completed: 2026-12-23
---

# The core keeps a billboard's bound

From the review of texture-anchor-and-frame-pivot (wave-asset-conversion,
maintainer decision of 2026-12-22, "split"): planned for
[wave-sprites-and-frame-time](../plans/wave-sprites-and-frame-time.md), beside
[2d-group-axis-scale](2d-group-axis-scale.md), which changes the same core
pose path.

## Symptom

A 3d sprite faces the camera, so its drawn quad turns while its node does
not. Its index bound (culling, `scene.pick` candidates, raycast, volume
queries, collisions) is a local box that `@solidrt/3d` recomputes in JS on
the sprite's own scale writes (`SceneHooks._rescaled` from `setTransform`).
That costs a sprite's scale writes (one `setBounds` call into the core per
aspect write) and misses what JS does not see: a non-uniformly scaled
ancestor, a scale the core animates (a transition, a clip, a spring)
between two aspects, and a z scale of 0 (the box goes flat while the quad
still draws; the queries also invert a singular matrix there).

A fourth fault sits beside the three and the item did not name it: the
bound is one cube for both billboard modes. A `"fixed-y"` sprite (a tree,
a standing character) anchored at its feet, 1 wide and 3 high, is indexed
as a cube of half extent 3.04 about its feet. A body is stopped 3 units
from a trunk that is 0.5 wide, and the cube reaches 3 units under the
ground.

## What the code does today (checked 2026-12-23, commit 4cda47e1)

The quad the shader draws:

- `packages/3d/src/material.ts:1087-1112` (`"full"`): `center =
  uModel[3].xyz`, `size = (length(uModel[0].xyz), length(uModel[1].xyz))`,
  `corner = (aPos.x - (uAnchor.x - 0.5), aPos.y - (0.5 - uAnchor.y)) *
  size`, `world = center + uCamRight * corner.x + uCamUp * corner.y`. So
  the quad reads the world position and the LENGTHS of world columns 0 and
  1 and nothing else of the matrix: no rotation, no column 2, no angle
  between the columns, no sign.
- `material.ts:1114-1143` (`"fixed-y"`): the same size, `right` is the
  horizontal direction at right angles to the camera-to-center line
  (`+x` when the camera is straight above), and up is world `(0, 1, 0)`.
- The screen-size clamp (`material.ts:1105`, `1132`): `size *=
  screenSizeScale(size, spritePxPerUnit(center), uScreenPx)`, a uniform
  scale about the anchor from the pixels one world unit covers at the
  center's depth under the camera that draws. A ceiling only shrinks; a
  floor grows the quad without limit with distance.
- With `x in [-ax, 1 - ax]` and `y in [ay - 1, ay]` as the quad's edges in
  fractions of its size (`scene.ts:2838`), the unclamped quad lies, for
  any camera, inside the ball of radius `hypot(mx * w, my * h)` about the
  position (`"full"`; the bound is reached, because the camera may roll)
  and inside the upright cylinder of radius `mx * w` between heights
  `(ay - 1) * h` and `ay * h` (`"fixed-y"`), with `w = |c0|`, `h = |c1|`.
  This follows from the two formulas above, and a numeric run over two
  million random cameras, sizes and anchors found no corner outside. A
  ceiling shrinks the quad about the position, so with an anchor outside
  the quad (`ay > 1` or `ay < 0`, which the anchor allows) the shrunk
  quad leaves that height range toward the position: the column must
  reach the position's height too (decision 2).

The bound today:

- `packages/3d/src/mesh.ts:397-430` `spriteBox`: a local box of half
  extent `r / s` per axis from the sprite's OWN `mesh.scale`, with the
  ratio cache `ratioY`/`ratioZ` in `SpriteFacts` (`mesh.ts:97-117`).
- `mesh.ts:438-442` `reboundSprite`: `spatial.setBounds(node, box)` when
  the box changed. Called from `SceneHooks._rescaled`
  (`packages/3d/src/node.ts:186-189`, `950`; `scene.ts:2652`) and from
  `setMeshParams` on a `uAnchor` or `uScreenPx` write (`mesh.ts:1526-1530`).
- `scene.ts:2446-2451` `_attach`: a sprite gets `spatial.setBounds(node,
  localBounds(mesh))` and `spatial.setCollide(node, true)`; every other
  plain mesh gets `spatial.setShape`. `_detach` clears with
  `spatial.setBounds(node, null)` (`scene.ts:2492`).
- A floored sprite turns its culling off (`mesh.ts:449-452`
  `uncullFlooredSprite`) and sits in `flooredSprites` (`scene.ts:1418-1422`),
  which every pick tests in full (`scene.ts:2866-2872`).

The core (`alloy/src/spatial/mod.rs`):

- `Node.bounds: Option<Box3>` (`968-1083`), set by `set_bounds`
  (`1624-1641`), refused on a shaped node.
- The bound is derived in `recompute` (`4772-4775`): `world_box =
  world_box(local, world)` and `refit_leaf` (`3678-3691`) for the BVH
  leaf, whenever the node's world changed. Every animated path marks
  `local_dirty` and goes through this walk (`mod.rs:4014`, `4104`, `4274`,
  `4299`, `4417`; `springs.rs:652`; `rig.rs:1512`, `2037`; `ik.rs:1024`).
  A node at rest is not visited.
- Readers of the bound: `frustum_allows` and `cull_box` (`2267-2300`, the
  world box), `lod_sphere` (`2686-2701`), the order feed's reach
  (`2460`), the draw sort's center, `stage_pose` for a record slot's cell
  box (`3527-3570`, `world_box(local, m)` in the record frame; only
  `@solidrt/2d` turns cell boxes on, `packages/2d/src/layer.ts:1157`),
  `set_region` (`1913`), and `collider` (`3857-3885`), which hands
  `(local box, world, shape)` to `raycast` (`3708-3753`, `ray_box` over
  the box's twelve triangles in the node's frame through `invert_affine`),
  `overlap` (`3768-3797`) and `sweep` (`3808-3844`), both through
  `Query::solid_box_contact` (`collide.rs:121-176`) and `node_triangles`
  (`889-911`).
- `invert_affine` (`math.rs:83-92`) divides by 1 for a zero determinant,
  so a node with a zero scale axis gets a wrong inverse (the raw
  cofactors) in every query that carries its input into the node's frame:
  `raycast` (`mod.rs:3725`), `Query::solid_box_contact` (`collide.rs:123`),
  the shape arm of `node_triangles` (`mod.rs:902`) and the emitters'
  occluder ray (`emitters.rs:726`). `pointInPlacedBox` in `@solidrt/2d`
  (`packages/2d/src/pick.ts:39`) treats the same case as a miss. The other
  callers are solvers and anchors, not queries (`mod.rs:3615`, `4820`,
  `ik.rs:836`, `1303`, `springs.rs:498`, `604`).

Pick:

- `scene.ts:2772-2842` `spriteQuadHit` rebuilds the drawn quad from the
  core's world matrix now (`worldInto`, `node.ts:1080-1085`, one core
  read), the camera's axes, the anchor and the clamp. It is exact under
  any ancestor and any animated scale. `spriteHits` (`2850-2874`) replaces
  each ray hit on a billboard sprite by this test. So only the CANDIDATE
  (the index hit) is wrong today, never the test.
- A `createSprite` mesh whose material sets no `billboard` draws the unit
  plane in its node's plane; it keeps the sprite box and its box hit
  (`scene.ts:2855`, `mesh.ts:321-327`).

flux: `flux/src/alloy_plugins/spatial.rs:684-698` `set_bounds` (a
`Float32Array` of 6 or null), `804-806` `set_cull_px`; types in
`packages/flux-types/gui/spatial.d.ts:337-341`, `546-559`.

## Prior art

- Godot, `scene/3d/sprite_3d.cpp` (master, read 2026-12-23, lines
  257-276): the AABB of a billboard sprite depends on the mode.
  `BILLBOARD_ENABLED`: a cube of half extent `max` of the rect's reach on
  x and on y about the origin. `BILLBOARD_FIXED_Y`: x and z become
  `+-` the rect's x reach, and y keeps the quad's own range. The box is
  local and the node's transform carries it.
- Three.js, `src/objects/Sprite.js` and `src/math/Frustum.js` (dev, read
  2026-12-23): `Frustum.intersectsSprite` tests a sphere of radius
  `0.7071 + distance(center, (0.5, 0.5))` carried by `matrixWorld`;
  `Sprite.raycast` needs `raycaster.camera` (it logs an error without
  one) and tests the two triangles of the quad built in view space from
  the world scale and `center`. So: a camera-free sphere for culling, an
  exact quad per camera for the pick.
- Unreal `UMaterialBillboardComponent::CalcBounds`: a forum thread that
  quotes the source shows a cube of the element size times
  `LocalToWorld.GetMaximumAxisScale()` about the component's location,
  with the sphere of radius `sqrt(3) * size`. The engine source is not
  public and was not read; this is second hand.
- Unity: the `BillboardAsset` page (read 2026-12-23) has `width`,
  `height` and `bottom` ("height of the billboard that is below ground")
  and says nothing about bounds. How `BillboardRenderer` and a
  `SpriteRenderer` under a billboard shader bound themselves was not
  found in a source that can be read; not used as evidence.
- Bevy and Filament: not read; neither has a stock billboard in what was
  looked at.
- In this tree: `@solidrt/2d` gives a sprite a local box with
  `spatial.setBounds` (`layer.ts:1099-1107`) and its floor reach with
  `spatial.setCullPx` (`layer.ts:1398`); 2d-group-axis-scale moves that
  reach into the core, derived per staged pose.

The shared shape: the index holds a camera-free box that covers the quad
at every facing (a cube for a full billboard; Godot narrows it to a
column for a y billboard), and the pick with a camera tests the quad
itself.

Deviations:

1. The box is derived in the WORLD from the world column lengths at the
   flush, not kept local and carried by the node's matrix (Godot, Three,
   our code today). Reason: the shader reads world column lengths, so a
   local box is wrong under a non-uniform ancestor, and a matrix with a
   zero axis cannot carry a box at all.
2. The cube's half extent is `hypot(reach x, reach y)`, not Godot's
   `max(reach x, reach y)`. Reason: `uCamRight`/`uCamUp` follow a rolled
   camera, and a corner then reaches the hypotenuse along a world axis.
3. The index holds the cube of the ball, not the ball (Three tests a
   sphere). Reason: every query in the core (ray, overlap, sweep, mover,
   frustum, BVH) reads a box; a second solid would add a sphere path to
   each for at most `sqrt(3)` at the cube's corners. Godot and (second
   hand) Unreal hold a box too.

## Decisions

The hardest requirement: one bound that is right for every camera at
once and costs nothing for a sprite at rest, while the pick must be exact
for one camera. A billboard's quad depends on the view, several views
draw one scene, and the core's motion runs with no JS. Mechanism, from
Godot (the box per mode) and Three (camera-free bound, exact quad with a
camera): the core derives the swept set of the quad over all facings as a
world-axis box inside `recompute`, the one walk every transform change
already takes; the exact test stays `spriteQuadHit` in JS, per camera,
over the core's world matrix, with the box only as the candidate.

1. Chose a bound FORM on the node that the core derives at the flush from
   the node's world matrix. Rejected the JS box (the three limits), and
   rejected a core callback or per-frame JS pass (JS does not run during
   native motion).
2. Chose a box per billboard mode: `"full"` is the cube of half extent
   `hypot(mx * w, my * h)` about the world position; `"fixed-y"` is the
   column `x, z = +-(mx * w)`, `y` from `min(y0, 0) * h` to
   `max(y1, 0) * h` (the quad's own range, widened to the position's
   height, because a screen-size ceiling shrinks the quad toward the
   position). Rejected the
   item's one sphere for both modes: it is 6 times too wide for a
   foot-anchored 1 x 3 tree and reaches under the ground; Godot narrows
   the same way.
3. Chose a box, not a sphere, as the solid the queries test (deviation
   3). Rejected a sphere narrowphase in `raycast`, `overlap`, `sweep` and
   the mover.
4. Chose to hand the queries the derived box with a frame that is the
   translation to the world position (`Bound::posed`). Rejected a local
   box divided by the scale: it needs an invertible matrix. With this a z
   scale of 0, and any singular world, is exact.
5. Chose the quad's edges as the input, `rect = [x0, y0, x1, y1]` in
   fractions of the column lengths, x right and y up, about the position.
   Rejected the item's `(mx, my)`: the column needs the y range, and the
   core takes the two maxima itself.
6. Chose the name `setBillboardBounds(node, rect, mode)` with modes
   `"full" | "fixed-y"`, the words `sprite({ billboard })` uses. Rejected
   a third argument on `setBounds` (a 6-float local box and a 4-float
   quad are different inputs) and `setBillboard` (it sets a bound, not a
   drawing mode). The mode is required: no default at this level.
7. Chose one bound per node: `setBounds` and `setBillboardBounds` write
   the same field, the last write wins, `null` in either clears it and
   takes the node out of the index, and both throw on a shaped node.
   Rejected two fields with a precedence rule.
8. Chose to keep the exact pick in `@solidrt/3d` (`spriteQuadHit`,
   unchanged). Rejected moving it into the core: the quad needs the
   camera's axes, the clamp and the material's mode, and the core's
   `raycast` is camera-free by contract.
9. Chose to leave the screen-size FLOOR as it is: a floored sprite's
   culling stays off and every pick tests it. Its world reach is
   `px / (pixels per unit at its depth)`, so no camera-free box holds it,
   and the core cannot derive it per view today: `set_view` gives no
   target height in pixels (`LodView` holds `focal` only,
   `mod.rs:424-433`). A ceiling only shrinks the quad inside the box.
   Rejected a per-view reach in `frustum_allows`; see maintainer
   question 2.
10. Chose to index a `createSprite` mesh whose material sets no
    `billboard` by the shared unit plane's shape (`setShape`), like any
    mesh. It draws that plane in its node's plane, and under a sheared
    ancestor neither billboard box covers it. Rejected keeping it on the
    billboard form.
11. Chose to remove `_rescaled`, `spriteBox`, `reboundSprite`, the sprite
    arm of `localBounds`, and `mx`, `my`, `ratioY`, `ratioZ`, `box` from
    `SpriteFacts`. `setTransform` loses the `rescaled` flag.
12. Chose validation in the core: four finite numbers with `x0 <= x1` and
    `y0 <= y1`, else an error the plugin throws; an unknown mode throws
    and names the two accepted values. Nothing here can panic: the
    derivation is `sqrt`, `abs` and `max` over finite inputs, and a
    non-finite world gives a non-finite box as a local box does today.
13. Chose to make the node's bound one type in the core (`Bound`) with
    one derivation (`posed`) that every reader goes through, and that
    2d-group-axis-scale's floor reach reads too (this item lands first in
    the lane). Rejected a billboard branch written at each of the six
    readers.
14. Chose one rule for a singular world matrix in the queries, the fault
    found beside this change: a node whose world matrix has no inverse is
    a miss for every query that carries its input into the node's frame
    (a boxed node in `raycast` and `solid_box_contact`, a shaped node in
    `raycast` and `node_triangles`, an occluder in the emitters' ray).
    It is `pointInPlacedBox`'s rule in `@solidrt/2d`, and what Three.js
    gives (`Matrix4.invert` answers the zero matrix, so `Mesh.raycast`
    finds nothing). Mechanism: `math::inverse_affine(m) -> Option<Mat4>`
    (None for a zero or non-finite determinant) at those four sites;
    `invert_affine` keeps its cofactor answer for the solvers and the
    anchors, which test nothing, and its doc says which callers may use
    it. A billboard bound is not touched by the rule: its frame is a
    translation. A box's faces as world triangles (the `None` arm of
    `node_triangles`, the overlap and sweep surface tests) need no
    inverse and stay exact for a flat box. Rejected leaving the fault to
    2d-group-axis-scale (it makes a zero scale reachable from 2d, but
    the fault is in the function this item changes the callers of), and
    rejected a pseudo-inverse (a second answer nobody else gives).

## Decisions that need the maintainer

The plan goes ahead with each recommendation.

1. **A sprite's bound changes shape, and apps can see it.** Today a
   sprite is a cube of half extent `r` that turns with its node
   (`mesh.ts:397`). After this item it is a world-axis box that does not
   turn, and for `"fixed-y"` it is the column of decision 2. Scenario: a
   character walks toward a foot-anchored tree sprite 1 wide and 3 high.
   Today `moveAndSlide` stops it 3.04 units from the trunk on every side;
   after, 0.5 units, and it can walk over the ground the cube covered.
   What changes for an app:
   - `scene.raycast` (camera-free) on a sprite: distance, point and
     normal come from the new box;
   - `overlap`, `sweep`, `moveAndSlide`: contacts against the new box;
   - frustum culling: a fixed-y sprite culls by its column, so it stops
     drawing when the column leaves the view, where the cube kept it;
   - the transparent sort and a LOD group's size read the box's center
     and extent: an off-center fixed-y sprite sorts by its column's
     middle, not its feet;
   - a sprite under a non-uniform ancestor, an animated scale or a z
     scale of 0 now culls and picks right (the fix);
   - `scene.pick` results do not change where the old box held the quad.
   Recommendation: accept all of it. The other choice (the item's sphere
   for both modes) keeps the 6 times too wide tree.
2. **The floor stays out of the bound.** `sprite({ minScreenPx })` grows
   the quad past any box, so `mesh.ts:449` turns the mesh's culling off
   and `scene.ts:2866` tests every floored sprite on every pick. A scene
   with 2,000 floored markers draws and tests all of them always. The
   core could cull them per view if it knew each target's pixel height;
   it does not, and the pick would still need the set, because the BVH
   cannot hold a per-view size. Recommendation: no change in this item;
   the docs keep the rule. It is not one of the three limits, and the
   fix is a new fact on `setView` for every caller.
3. **A sprite mesh with a material that turns no quad picks as a plane.**
   `createSprite(unlit(..))` draws the unit plane in its node's plane.
   Today `pick` and `raycast` answer with its sprite box and no
   `face`/`uv`; after, with the plane's triangles, `face` and `uv`
   included, and it collides as a surface, not a solid. Recommendation:
   do it (decision 10); it is what the mesh draws.
4. **The public name.** `spatial.setBillboardBounds(node, rect, mode)`
   and the type `BillboardMode` in `flux:spatial`. Recommendation: these.
5. **A node with a singular world matrix answers no ray.** Where:
   `alloy/src/spatial/math.rs:83` and its four query callers (decision
   14). Scenario: a mesh or a boxed node with a scale of 0 on one axis
   (a door mid-way through a scale transition to 0, a 2d sprite under a
   group with `scale: [0, 1]`). Today `raycast` and the solid contact
   test it through the raw cofactors and answer hits and pushes at wrong
   places; after, they miss it, as `pick` in 2d does. A mesh flattened
   to a plane by a zero scale still draws and is then not pickable by
   `raycast`, as in Three.js; a billboard sprite is (its frame is a
   translation). Recommendation: the one rule of decision 14, stated in
   the `Hit` doc of `spatial.d.ts`.

## Design

### alloy: the node's bound (`alloy/src/spatial/`, placement question 3: the scene)

New module `alloy/src/spatial/bound.rs`, exported from `mod.rs`:

```rust
/// How a billboard's quad turns to the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillboardMode {
  /// Both axes follow the view: any right and up.
  Full,
  /// The yaw follows the camera; up is world y.
  FixedY,
}

impl BillboardMode {
  /// "full" or "fixed-y"; None for any other name.
  pub fn from_name(name: &str) -> Option<BillboardMode>;
  pub fn name(self) -> &'static str;
}

/// A quad a vertex stage turns to the camera about the node's world
/// position, sized by the lengths of the node's world x and y columns.
/// `rect` is [x0, y0, x1, y1]: the quad's edges about the position in
/// fractions of those lengths, x to its right, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Billboard {
  pub rect: [f64; 4],
  pub mode: BillboardMode,
}

/// What a node is in the index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
  /// A local box, carried by the node's matrix.
  Box(Box3),
  /// A billboard: its box is derived from the pose.
  Billboard(Billboard),
}

impl Bound {
  /// The bound under pose `m` as a box and the frame that carries it:
  /// a local box with `m` itself; a billboard's box about the origin
  /// with the translation to `m`'s position.
  pub fn posed(&self, m: &Mat4) -> (Box3, Mat4);
}
```

`posed` for a billboard, with `w = |m col 0|`, `h = |m col 1|`,
`rx = max(|x0|, |x1|) * w`, `ry = max(|y0|, |y1|) * h`:

- `Full`: `r = hypot(rx, ry)`, box `[-r, -r, -r, r, r, r]`;
- `FixedY`: box `[-rx, min(y0, 0) * h, -rx, rx, max(y1, 0) * h, rx]`.

`Node.bounds` becomes `bound: Option<Bound>`. Readers, all through
`posed`:

- `recompute`: `world_box = cull_bounds.map(|b| world_box(&b, &world))`,
  else the bound's `posed(&world)` pair through `world_box`.
- `refit_leaf`: the same pair, for the BVH leaf.
- `collider`: returns the posed pair and the shape. `raycast`,
  `solid_box_contact`, the shape arm of `node_triangles` and the
  emitters' occluder ray take the frame's inverse through
  `math::inverse_affine` and skip the node on `None` (decision 14); the
  frame of a billboard is a translation, so it always has one and
  `ray_box`, `solid_box_contact` and `node_triangles` are exact.
- `stage_pose`: a `Box` bound stays `world_box(&local, m)`. A billboard
  is posed in the world and carried into the record frame by the
  group's record transform (the anchor's inverse cached by `anchored`,
  or the origin shift), so the cell box holds under any anchor.
- `set_region`, `set_shape`, `destroy`: read or clear `bound`.

```rust
/// Bound the node as a billboard (None clears the node's bound, as
/// `set_bounds(id, None)` does). Refused on a shaped node, and for a
/// rect that is not four finite numbers with x0 <= x1 and y0 <= y1.
pub fn set_billboard_bounds(&mut self, id: NodeId, billboard: Option<Billboard>) -> Result<(), String>
```

`alloy/src/spatial/math.rs` gains

```rust
/// The inverse of an affine matrix; None when its determinant is zero
/// or not finite (a collapsed axis): what a query uses, so a node with
/// no inverse is a miss. `invert_affine` is for a solver or an anchor,
/// which need a direction and test nothing.
pub fn inverse_affine(m: &Mat4) -> Option<Mat4>
```

`set_bounds` keeps its signature and writes `Bound::Box`. Both go through
`put_bounds` (enqueue; a clear removes the leaf), so the next flush
derives the box. Cost at rest: none, no new pass and no per-node list.

### flux (`flux/src/alloy_plugins/spatial.rs`, placement question 1: marshalling only)

`set_billboard_bounds(ctx, id, rect: OptArg<TypedArray<f32>>, mode:
Opt<String>)`: a `Float32Array` of 4 or null; with a rect the mode is
required and goes through `BillboardMode::from_name`, an unknown one
throws `setBillboardBounds: mode must be "full" or "fixed-y", got ..`.
Declared and exported beside `setBounds`. The numeric check is the
core's.

### Types (`packages/flux-types/gui/spatial.d.ts`, after `setBounds`)

```ts
  /** How a billboard's quad turns to the camera: "full" follows the view
   * on both axes, "fixed-y" follows it in yaw and stays upright on
   * world y. */
  export type BillboardMode = "full" | "fixed-y"
  /**
   * Bound the node as a BILLBOARD: a quad that a vertex stage turns to
   * the camera about the node's world position, sized by the lengths of
   * the node's world x and y columns. `rect` is the quad about that
   * position, [x0, y0, x1, y1] in fractions of those lengths, x to the
   * quad's right and y up: [-0.5, -0.5, 0.5, 0.5] is a centered quad,
   * [-0.5, 0, 0.5, 1] one that stands on the position. The core derives
   * the node's box from its world matrix at every flush that moves it,
   * so the box follows a scaled ancestor, a native transition, a clip
   * and a spring with no call: for "full" the cube about the position
   * through the quad's farthest corner, for "fixed-y" the upright column
   * the quad sweeps as it yaws, down or up to the position's height. The
   * box does not turn with the node and
   * holds for a scale of 0 on any axis. The node is in the picking index
   * with that box, a solid to the volume queries (setCollide). One bound
   * per node: this replaces a box set with setBounds and setBounds
   * replaces it; null clears the node's bound. Throws on a shaped node,
   * on a rect that is not four finite numbers with x0 <= x1 and
   * y0 <= y1, and on an unknown mode.
   */
  export function setBillboardBounds(node: NodeId, rect: Float32Array, mode: BillboardMode): void
  export function setBillboardBounds(node: NodeId, rect: null): void
```

The `setBounds` doc gains: "null clears the node's bound, a billboard's
included". The `Hit` doc's "a node with bounds but no shape is its local
box's twelve triangles" becomes "its box's", and it gains: "a node whose
world matrix has no inverse (a scale of 0 on an axis) answers no ray; a
billboard bound does".

### `@solidrt/3d` (placement: the package; no logic the core now owns)

- `mesh.ts`: `SpriteFacts` keeps `anchorX`, `anchorY`, `minPx`, `maxPx`.
  `spriteBox`, `reboundSprite` and the sprite arm of `localBounds` go.
  New `boundSprite(mesh)`: for an attached sprite under a `billboard`
  material, fill a module scratch `Float32Array(4)` with `[-ax, ay - 1,
  1 - ax, ay]` and call `spatial.setBillboardBounds(node, rect,
  mesh.material.billboard)`. `setMeshParams` calls it on a `uAnchor`
  write (in place of `reboundSprite`).
- `scene.ts` `_attach`: `inst === null && (mesh._sprite === null ||
  mesh.material.billboard === undefined)` takes `setShape`; a billboard
  sprite takes `boundSprite` and `setCollide(node, true)`. `_detach`
  keeps `spatial.setBounds(node, null)`. `setMaterial` already detaches
  and attaches (`mesh.ts:1505-1508`), so a swap between a `sprite()`
  material and another one changes the form. `_rescaled` leaves
  `SceneHooks`. The comment block at `2434-2445` and `2749-2764` is
  rewritten for the new bound. `spriteHits` and `spriteQuadHit` do not
  change.
- `node.ts`: `SceneHooks._rescaled` and the `rescaled` flag in
  `setTransform` go; the function ends at `pushTransform(node)`.
- `occluder.ts`: no change (a sprite still has no occluder).

### Docs

- `packages/3d/src/material.ts` (`anchorX` doc, `1028-1054`) and
  `mesh.ts` (`createSprite` doc): the box per mode, derived by the core;
  the three limits and the link to this plan go.
- `packages/3d/agents/materials.md` (sprite section, lines 44-66),
  `agents/interaction.md` (lines 42-58, 79-83, 219): the same, plus the
  plane pick of a sprite mesh without a billboard material, and the
  column a fixed-y sprite collides as.
- `packages/3d/AGENTS.md`: the `Sprite` row keeps; add one clause that a
  fixed-y sprite collides as an upright column.
- `packages/3d/src/node.ts`, `scene.ts` comments named above.
- `docs/`: the four pages that mention sprites (`index.md`,
  `extensions/index.md`, `guides/performance.md`, `guides/assets.md`) do
  not state the limits (grep for the limits' words found none there);
  confirm at implementation and change nothing if so.

## Overlap with the wave

- [2d-group-axis-scale](2d-group-axis-scale.md): same file and function
  (`alloy/src/spatial/mod.rs`, `stage_pose`), the plugin
  (`flux/src/alloy_plugins/spatial.rs`) and the `.d.ts` next to
  `setCullPx`. Agreed in the wave's plan review: both items are in the
  sprites lane, and this item lands first, whole, as one commit; there is
  no base commit outside the lane, because no other lane reads `Bound`.
  2d-group-axis-scale then writes its floor reach once, over the posed
  bound: the furthest plane corner of the `posed` box through its
  frame's 2x2. For a `Box` bound that is the local box through the
  record's 2x2; for a billboard it is conservative with no second rule
  (no billboard node holds a floor today: `setScreenClamp` has one
  caller, `@solidrt/2d`). That item also relies on decision 14 (a 2d
  group may take a scale of 0) and adds the 2d test of it.
- [2d-skeletal-sprites](2d-skeletal-sprites.md): its alloy work is in
  `gpu/`, `context/` and `gl/pass.rs`, its flux work in the gpu plugin;
  bones are plain nodes and its skeleton bound is a box (`setBounds`).
  No shared mechanism. It moves the mixer out of `packages/3d/src/`;
  this item touches `mesh.ts`, `node.ts`, `scene.ts`, `material.ts`
  there: no shared file (that item's 3d files are `mixer.ts`, `clip.ts`,
  `glsl.ts`, `model-types.ts` and the importers of the clip types).
- [2d-hull-mesh-bake](../backlog/2d-hull-mesh-bake.md), subprocess-process-group,
  mediacodec-into-ore: no shared file.
- [desktop-gpu-frame-time-includes-buffer-wait](../plans/desktop-gpu-frame-time-includes-buffer-wait.md):
  this item reads CPU times only, so it does not wait for that item.

## Tests

Rust, `alloy/src/tests/spatial.rs` (`cargo test -p alloy --lib spatial`):

- a full billboard under a parent scaled `[4, 1, 1]`: the world box is
  the cube of `hypot(mx * 4, my)`; the same child with a local box
  through the old rule would be narrower (the regression the item is
  about);
- a z scale of 0, and x and y of 0: a finite box, a ray through the cube
  hits, a ray beside it misses;
- a node transition on scale between `[1, 1, 1]` and `[1, 2, 1]`: after
  each `advance_transitions` and `flush` the box equals `posed` of the
  world now;
- fixed-y with `rect [-0.5, 0.5, 0.5, 1.5]` (the anchor under the quad):
  the column reaches down to the position's height;
- a singular world: a boxed node and a shaped node with a scale of 0 on
  one axis answer no ray; the boxed node gives no solid contact and its
  faces still answer `overlap` as triangles, while the shaped node
  touches no volume (decision 14: its shape arm needs the inverse);
  `inverse_affine` is None for a zero and for a NaN determinant;
- fixed-y with `rect [-0.5, 0, 0.5, 1]`: the column; `overlap` with a
  capsule beside the column misses where the cube would hit; `sweep`
  stops at the column's face;
- a rotated node: the box does not turn;
- an off-center rect and a negative scale: lengths are absolute;
- a sheared world (a turned child under a non-uniform parent): the box
  comes from the column lengths;
- `set_bounds` after `set_billboard_bounds` and the reverse: the last
  wins; `None` clears and removes the leaf; a shaped node refuses; a
  non-finite or inverted rect is an error;
- a billboard node on a record buffer with cell boxes, with and without
  an anchor: the staged cell box holds the world box.

flux, `cargo test -p flux --lib --features gui`: only if the plugin
tests there cover `setBounds` today (not found in what was read; the
throw cases are then in the app test below).

App tests, `bun run sol test` (typecheck `bun run sol check`):

- new `packages/3d/tests/sprite-bound.test.tsx`. Each case reads
  `scene.cullState(mesh)` or a `readTexture` row, and `scene.pick`:
  - a sprite under a group scaled `[4, 1, 1]`, placed so that only the
    part of its quad beyond the old box is in view: it draws (lit
    pixels), `cullState` is on, and `pick` on that part hits;
  - a sprite whose group scale runs a native transition from
    `[1, 1, 1]` to `[1, 4, 1]` with the frame clock stepped and no JS
    write: at a step in flight the top of the quad draws and picks;
  - a sprite with scale `[2, 1, 0]`: draws, `pick` and `raycast` hit;
  - a fixed-y sprite anchored under its quad with a `maxScreenPx` that
    is in force: the shrunk quad draws and `cullState` is on when only
    the part between the position and the unclamped quad is in view;
  - an anchored sprite (`anchorY: 1`) in both modes; a fixed-y one:
    `raycast` beside the column misses, `overlap` beside it is empty,
    and a ray under its feet misses;
  - a negative x scale: the same pixels and hits as the positive one;
  - a rotated sprite: the same `raycast` answer as unrotated;
  - `setMaterial` from `sprite()` to `unlit()` and back: the pick gives
    a `face` under `unlit` and the quad under `sprite()`;
  - `setBillboardBounds` with a short array, `NaN`, an inverted rect and
    an unknown mode throws.
- `packages/3d/tests/anchor.test.tsx`: the cases that pin the JS box
  ("the index box follows the sprite's scale", "a uniform scale write
  keeps the box", the `raycast` under the feet at line 118-120) are
  rewritten to the new box; the pick cases stay as they are.
- `packages/3d/tests/sprite-clamp.test.tsx`, `raycast.test.tsx`,
  `collision.test.tsx`, `materials.test.tsx`: run; change only a case
  that pins the old cube.

Before staging: `bun scripts/audit.ts`, `cargo clippy -p alloy -p flux`.

## Device runs and measurements

Machine: this desktop only, about one hour, nobody needed. Release
builds (`make client`); no timing from a debug build. Three trees on the
same machine in one session: `ded9405c^` (before the anchor item, the
"what it did before" the item asks for), the lane's start (the before),
and the finished item (the after).

Probe: new `packages/3d/examples/sprite-writes.tsx`, neutral names and
numbers, phases chosen with a debug command (`registerDebug`):

1. 10,000 plain meshes, `setTransform({ scale })` per frame, a uniform
   pulse; 2. the same with an aspect change (`[k, 1, 1]`);
3. 10,000 sprites, uniform pulse; 4. sprites, aspect change;
5. 10,000 sprites under one group whose scale runs a native transition
   (no JS write): the flush with N billboards moving;
6. 10,000 sprites at rest, the camera still: the flush at rest;
7. 2,000 sprites, `scene.pick` at 100 points per frame (the anchor
   item's read), and one camera orbit for the cull pass.

Reads: the JS time of the write loop (`performance.now()` around it,
median of 80 frames), the frame's CPU numbers from the stats endpoint,
and `drawCount` to confirm each phase draws what it should. Which stat
isolates the spatial flush was not found in what was read; the
measuring agent reads `packages/cli/agents/debugging.md` in full first.
If none does, it times `Spatial::flush` over 10,000 billboard nodes with
a no-op `SinkWriter` in a release `alloy` example (`cargo run --release
-p alloy --example <name>`; that such an example links without a window
is to be confirmed), moving and at rest, before and after.

Expected, to be confirmed by the numbers: phases 1 and 2 equal the
baseline; phase 4 drops by the `setBounds` call per write; phase 6 is
unchanged; phase 5 has no before with a right bound. No picture look is
needed: the tests read pixels.

## Done looks like

- A sprite under a non-uniformly scaled group, under a scale the core
  animates and with a z scale of 0 draws, culls and picks right, in both
  billboard modes, with an off-center anchor and a negative scale.
- A fixed-y sprite collides, culls and answers `raycast` as its column.
- `setTransform` has no sprite hook; its scale writes on plain meshes
  and sprites cost what they did at `ded9405c^`, within noise, with the
  numbers in the report.
- `_rescaled`, `spriteBox`, `reboundSprite` are gone; the docs state the
  bound per mode and none of the three limits.
- `spatial.setBillboardBounds` is typed, documented and throws on bad
  input; the Rust and app tests above pass; `bun run sol check`, the
  audit and clippy are clean.
- The item is in `okf/done/` and the index is regenerated.

## Steps

1. alloy: `bound.rs`, `Node.bound`, the readers through `posed`,
   `set_billboard_bounds`, `inverse_affine` at the four query sites, the
   Rust tests. No behaviour change for a box bound under an invertible
   world: the existing spatial tests pass unchanged.
2. flux and types: `setBillboardBounds`, `BillboardMode`, the doc edits
   on `setBounds` and `Hit`.
3. 3d: `boundSprite`, `_attach` by form, `SpriteFacts` cut down,
   `_rescaled` and the `rescaled` flag removed.
4. Tests: `sprite-bound.test.tsx`, the rewritten `anchor.test.tsx`
   cases, the other sprite tests run.
5. Docs: `material.ts` and `mesh.ts` doc comments, `agents/materials.md`,
   `agents/interaction.md`, `AGENTS.md`.
6. The probe and the release measurements on the desktop, three trees.
7. Move the item to `okf/done/` with the numbers; regenerate the index.
