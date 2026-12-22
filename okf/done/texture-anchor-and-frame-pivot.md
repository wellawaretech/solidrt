---
title: Place an image by a point inside it - anchorX/anchorY on detached boxes, sprites and frames, and the trim of packed frames
description: A texture element is placed by its top-left corner and a 2d sprite by its center, so a cut-out part that must sit with one point on a joint needs offset arithmetic in every part; add anchorX/anchorY (a fraction of the box) on core's detached box elements, 2d sprites, 2d frames (the sprite's default) and 3d sprite materials, rename the text anchor to anchorX, and give 2d frames the trim of packed sheets through one frame table that namedFrames and extrudeRects take.
created: 2026-12-21
completed: 2026-12-22
---

# Place an image by a point inside it

## Symptom

A cut-out character is a tree of joints, each with an image part whose
attachment point (a shoulder, a hip) sits on the joint. In core, a
`<d-texture>` is placed by its top-left corner, so every part needs
`x = jointX - attachX` and every joint an extra `<d-view>` to carry the
rotation. In 2d, a sprite is placed by its center and turns about it
(`SpriteOptions` in `packages/2d/src/layer.ts`), so the same arithmetic
moves into the sprite's position and a group per joint.

The attachment point is a fact about the drawing: true wherever it is
drawn. Today it lives as constants in the code that draws it.

## What exists (checked in the code)

- Core has the rotation half: `originX`/`originY` on a view. A number is
  pixels there, `pct()` and keywords are fractions
  (`packages/core/src/types.d.ts`, `OriginX`).
- The four detached box elements (`d-rect`, `d-oval`, `d-texture`,
  `d-shader`) each repeat the same box rule in build, hit test and
  bounds: `x`/`y` default 0, `w`/`h` default the inherited box
  (`alloy/src/rendertree/kinds/{rect,oval,texture,shader}.rs`).
- `fit` maps the texture's pixels into that box after the box is known
  (`fit_rects` in `kinds/texture.rs`).
- Core `d-text` has `anchor: "start" | "middle" | "end"`: where `x` sits
  on each line. 2d text runs have the same `anchor` and also
  `anchorY: "top" | "middle" | "baseline" | "bottom"`
  (`packages/2d/src/text-layout.ts`). So in 2d the word `anchorY`
  already exists, with keywords.
- 3d uses `anchor` for something else: `InstancedMeshOptions.anchor` is
  the scene node that instance records are stated against
  (`packages/3d/src/mesh.ts`).
- A node-layer sprite is a spatial node with pose `[x, y, angle, w, h]`
  and the fixed local bounds of a centered unit quad (`COLUMN_BOUNDS`).
  Picking, the volume queries and view culling all read those bounds in
  the core. The vertex stage draws `corner = unit * size` about the
  pose position (`unlitVertex` in `packages/2d/src/glsl.ts`).
- A record layer's record is `[cx, cy, w, h, ...]`, written raw by the
  app; its cull boxes come from those fields (`RecordExtent` in
  `alloy/src/gpu/order.rs`). Two options are node-layer only today and
  throw there: `renderOrder` and `visible`.
- 3d has a camera-facing `Sprite` (`createSprite`, the `sprite()`
  material). It is centered on its node. Its screen-size clamp is a
  material option carried as the per-entry uniform `uScreenPx`, with a
  per-mesh `params` override.
- `namedFrames` and `extrudeRects` take `{ name: [x, y, w, h] }`. No
  app or example in the repository calls them; the tests and docs do.

## Prior art

- PixiJS: `sprite.anchor`, 0..1 of the texture's untrimmed size, default
  top-left; a texture carries `defaultAnchor`, which a new sprite takes.
  A texture has `frame` (the packed rect), `orig` (the untrimmed size)
  and `trim` (where the packed rect sits in it). A sprite's size and its
  hit box are the untrimmed ones.
- Phaser: `setOrigin`, 0..1, default center. SpriteKit and Cocos2d:
  `anchorPoint`, 0..1, default center.
- Unity: a pivot per sprite, set at import and kept with the sprite.
- Godot: `Sprite2D.centered` plus a pixel `offset`; `AtlasTexture` has
  `region` and `margin` (the trim).
- Three.js: `Sprite.center`, 0..1, default (0.5, 0.5).
- TexturePacker maps: `pivot` (normalized), `spriteSourceSize` and
  `sourceSize` (the trim). Starling maps: `pivotX`/`pivotY` (pixels),
  `frameX`/`frameY`/`frameWidth`/`frameHeight` (the trim).
- The web platform has no placement point for an image. SVG text has
  `text-anchor`. CSS `object-position` places content inside a box and
  is a different thing; CSS "anchor positioning" is unrelated.

The shared shape: a placement point as a fraction of the untrimmed
drawn box, a default for it that travels with the frame, and a trim
that keeps the untrimmed box as the thing the app sizes and places.

Deviations, each a decision below: the y fraction counts from the top of
the picture in every package (Three counts from the bottom); a flip
mirrors about the anchor (Phaser and Godot mirror inside the box; a
negative scale in every engine mirrors about the anchor); the default
stays what each package does today.

## Decisions

1. Chose the name `anchorX`/`anchorY`, two numbers, in core, 2d and 3d;
   rejected `anchor: [x, y]` because core text has `anchor` with
   keywords, and because core splits every pair per axis (`originX`,
   `scaleX`, `srcX`); rejected `pivot` and `origin` because core's
   `originX`/`originY` is the point a transform turns about and does
   not move the box.
2. Chose the unit "fraction of the element's box, from its left and its
   top edge, in the picture's own orientation"; any finite number is
   valid (a point outside the box); rejected pixels and `pct()` (the
   `originX` type) because a fraction is what every map format and
   engine stores, and 2d and 3d have no `pct()`.
3. Chose to rename the text placement prop to the same name:
   `d-text anchor` becomes `anchorX`, and the 2d text run's `anchor`
   becomes `anchorX` (its `anchorY` keeps its name). The values stay
   keywords on text. Rejected leaving `anchor` beside `anchorX`: two
   spellings for "the point that sits on x". Rejected numbers on text:
   text's references are lines and a baseline, not a box fraction, and
   its x anchor also picks the line alignment. (Maintainer question 1.)
4. Chose to give the anchor to all four detached box elements
   (`d-rect`, `d-oval`, `d-texture`, `d-shader`), through one shared
   box rule in alloy; rejected texture only, because "an oval centered
   on a point" is the same arithmetic. `d-line` and `d-path` have no
   box (their points are their geometry), `d-view` has no size (its
   origin is the point), `d-text` has its own anchor.
5. Chose detached forms only in core; rejected the anchor on the layout
   `<texture>`, which the item asks for: a layout element has no `x`/`y`
   to anchor, its place is its layout box, and moving the paint off that
   box breaks hit testing and bounds. (Maintainer question 2.)
6. Chose that the anchor places the box and nothing else: the box
   origin is `(x - anchorX * w, y - anchorY * h)`. `fit` then maps the
   pixels inside that box as today, so under `contain` the anchor is a
   point of the box, not of the letterboxed picture. `originX`/`originY`
   are not touched: a part at `x = 0, y = 0` under a `d-view` turns
   about its anchor because a `d-view`'s origin defaults to its (0, 0).
7. Chose the defaults each package has today: core 0 (top-left), 2d
   0.5 (center) unless the frame has an anchor, 3d 0.5. Rejected one
   default for all: it moves every existing drawing in one package.
8. Chose not to make the anchor a transition property; rejected adding
   two `AnimProp`s for a value that is a fact about the drawing. The
   position and rotation around it animate as before.
9. Chose to call the frame's value `anchorX`/`anchorY` too, not `pivot`
   as the item's title has it: it is the same concept as the sprite's,
   and it is the sprite's default (Pixi's `defaultAnchor`). (Part of
   maintainer question 1.)
10. Chose `number | null` for the sprite's anchor: a number is the
    sprite's own, `null` (the default) follows the frame's anchor, else
    the center. A frame change (a flipbook step) then moves the anchor
    with the frame. Rejected resolving the frame's anchor once at the
    write: a later `setSprite({ frame })` would have to guess.
11. Chose one flip rule: `flipX`/`flipY` mirror the picture about the
    anchor point, whichever source the anchor has. With the default
    center nothing changes. Rejected "an own anchor is a point of the
    box and stays, a frame anchor is a point of the picture and
    mirrors": two rules, and a character anchored at its feet by hand
    would jump on a flip.
12. Chose that a sprite's `w`/`h` are the size of the untrimmed box, and
    that picking, the volume queries and culling use that box, not the
    crop (Pixi's rule): a trimmed animation keeps one hit box, and the
    node's bounds change only when the anchor changes. Rejected the
    cropped quad: a bounds write per animation step per sprite.
13. Chose one composed field in the node layer's sprite record, `iBox`
    (4 floats: the drawn quad's edges in box units about the pose
    position, stored as offsets from the centered quad, so zeros mean
    "centered, untrimmed"). The anchor, the trim and the flips all land
    in it. Rejected a second spatial node per sprite (anchor as a child
    offset): the screen-size clamp must scale about the anchor in the
    vertex stage anyway, and it doubles the nodes. Rejected separate
    anchor and trim attributes (6 floats, two attribute slots of the
    16 GLES 3.0 guarantees).
14. Chose node layers only for the sprite anchor and for trimmed
    frames. On a record layer `anchorX`/`anchorY` throw, as `renderOrder`
    and `visible` do; a trimmed frame throws at the write on a record
    layer and a tile layer; a frame's anchor is not applied there (a
    record is placed by its center, a tile by its cell). Rejected the
    field in the record layer's record: 4 more floats in every record of
    the path that exists to rewrite all records each frame, a new field
    in alloy's `RecordExtent`, and a second pick rule. (Maintainer
    question 4.)
15. Chose one frame table, objects only:
    `{ name: { x, y, w, h, anchorX?, anchorY?, trim? } }`, plain JSON;
    the `[x, y, w, h]` tuple goes. `namedFrames` and `extrudeRects` take
    it and `extrudeRects` returns it. Rejected keeping the tuple beside
    it (two spellings; a table read from JSON types as `number[]`,
    which a tuple type rejects). (Maintainer question 3.)
16. Chose that the trim never reaches core: a `d-texture` draws the
    rect it is given. An app that draws a trimmed frame in core passes
    the crop and an anchor relative to the crop (the formula goes in
    the docs). Rejected a frame concept in core: core has `srcX..srcH`
    and nothing else knows atlases.
17. Chose `frameSize(frame, atlas)` as the way to get a frame's
    untrimmed pixel size; rejected pixel fields on `Frame` (a frame is
    normalized, and hand-written frames exist) and rejected a default
    `w`/`h` from the frame (a behaviour change this item does not need).
18. Chose a new prepended GLSL function, `spritePlace`, that every
    vertex stage must call; `shaderMaterialClass` throws on a stage that
    does not, as it does for the camera uniforms. Rejected reading
    `iBox` in the stock stage only: a custom stage would draw anchored
    sprites centered, with no error.
19. Chose the 3d anchor as an option of the `sprite()` material
    (`anchorX`, `anchorY`, the per-entry uniform `uAnchor`, per-mesh
    `params` override), the shape the screen-size clamp already has
    there; rejected an option on `createSprite`, which takes none. 3d
    has no text primitive, so nothing else there needs it. (Maintainer
    question 5.)
20. Chose to leave 3d's `InstancedMeshOptions.anchor` as it is: another
    package, another word (`anchor`, a node), no shared prop.

## Decisions that need the maintainer

1. **The name, and the text rename.** `packages/core/src/types.d.ts`
   has `anchor` on `d-text` (keywords, x only); 2d text runs have
   `anchor` and `anchorY` (keywords). A numeric anchor on boxes named
   `anchor` would give one word two shapes in core; named
   `anchorX`/`anchorY` it sits beside text's `anchor` in core and beside
   a keyword `anchorY` in 2d. Recommendation: `anchorX`/`anchorY`
   everywhere, text's `anchor` renamed to `anchorX` in core and 2d,
   values unchanged (fractions on boxes, keywords on text), and the
   frame's value named `anchorX`/`anchorY`, not `pivot`. The rename
   breaks every `d-text anchor=` and every 2d `anchor:` call site;
   `sol check` finds them.
2. **Core: detached forms only, and all four box elements.** The item
   says `<texture>` and `<d-texture>`. A layout `<texture>` has no
   `x`/`y`; an anchor there would paint outside the layout box.
   Recommendation: `anchorX`/`anchorY` on `d-rect`, `d-oval`,
   `d-texture` and `d-shader` only, typed off the layout forms as `x`
   and `y` are.
3. **The frame table loses the tuple.** `namedFrames(atlas, { hero: [0,
   0, 16, 16] })` becomes `{ hero: { x: 0, y: 0, w: 16, h: 16 } }`, and
   `extrudeRects` takes and returns the same table. Recommendation: one
   form, objects, exported as `FrameEntry` and `FrameTable`.
4. **Record layers and tile layers get no anchor and no trim.** A
   packed sheet exported with trim cannot be drawn on a record layer or
   as tiles; the write throws and says to use a node layer or export
   without trim. Recommendation: accept that; the node layer has the
   whole feature. The other choice costs 4 floats per record on the
   raw path and a new `RecordExtent` field in alloy.
5. **3d: the anchor is a `sprite()` material option.** Sprites that
   share a material share the anchor, as they share the clamp; a mesh
   overrides it with `params: { uAnchor: [x, y] }`. `anchorY` counts
   from the top of the picture, not from the bottom as Three's `center`
   does, so the three packages agree. Recommendation: as stated.

## Design

### Core (types in `packages/core`, the box rule in alloy, the props in flux)

`packages/core/src/types.d.ts`:

```ts
/** Detached-only, like x/y: which point of the element's box sits on
 * x/y, as a fraction of the box from its left and top edge. 0 (the
 * default) is the top-left corner, 0.5 the middle, 1 the far edge; any
 * finite number is valid. null resets. Not a transition property. */
export interface AnchorProps {
  anchorX?: number | null
  anchorY?: number | null
}
export interface GeometryProps extends PositionProps, AnchorProps { w?: number; h?: number }
export interface OvalGeometryProps extends PositionProps, AnchorProps { w?: number; h?: number }
export interface TextGeometryProps extends PositionProps {
  anchorX?: "start" | "middle" | "end"   // was `anchor`
  w?: number
  h?: number
}
```

The box of a detached box element, with `w`/`h` resolved as today
(explicit, else the inherited box):
`origin = (x - anchorX * w, y - anchorY * h)`, `size = (w, h)`.

Mechanism, alloy (placement rule 3: the scene):

- `alloy/src/rendertree/kinds/mod.rs`: one struct `DetachedBox { x, y,
  w, h, anchor_x, anchor_y: Option<f32> }` with
  `fn rect(&self, fallback: Size) -> Rect`. `Rectangle`, `Oval`,
  `Texture` and `Shader` hold it in place of their four fields and call
  `rect` in `build`, `is_in_bounds` and `local_bounds`: 12 sites that
  repeat the rule today. Each kind gains `set_anchor_x`/`set_anchor_y`
  (`Damage::Paint`).
- `Texture::build` passes that rect to `fit_rects`; `Shown` and the
  content damage follow from `dst_rect` with no change.
- `alloy/src/rendertree/transitions.rs`: the `X`/`Y`/`W`/`H` arms read
  and write through the struct. No new `AnimProp`.
- The text kind keeps its `anchor` field and `TextAnchor`; only the
  prop name changes, in flux.

Mechanism, flux (placement rule 1: marshalling only):

- `flux/src/alloy_plugins/properties/{rectangle,oval,texture,shader}.rs`:
  `"anchorX"`, `"anchorY"` through `opt_f32`; a non-finite number
  throws.
- `properties/text.rs` and `properties/read.rs`: the prop and the tree
  record field are `anchorX`.
- `properties/read.rs`: the four box kinds report `anchorX`/`anchorY`
  when set, so a test reads them from the tree.

Docs: `packages/core/docs/{detached,drawing,text,types}.md`,
`packages/core/AGENTS.md` and `agents/painting.md` where they list the
detached props. The scaffold's `AGENTS.md` does not name `anchor`
(checked by grep) and is not edited. The detached doc gets the joint pattern (one `d-view` per
joint, the part at 0, 0 with its anchor) and the formula for a trimmed
crop: `anchorX = (frameAnchorX * sourceW - offsetX) / cropW`.

### 2d: the frame and the table (`packages/2d/src/frames.ts`, pure)

```ts
export type Frame = {
  texture: TextureId
  u0: number; v0: number; u1: number; v1: number
  mesh?: FrameMesh
  /** The point of the picture a sprite places at its x/y when it has no
   * anchor of its own: a fraction of the untrimmed box. Absent: the
   * center. */
  anchorX?: number
  anchorY?: number
  /** For a frame cropped by a packer: the part of the untrimmed box the
   * UV rect covers, as fractions of that box. Absent: all of it. */
  trim?: { x0: number; y0: number; x1: number; y1: number }
}

/** One entry of the table namedFrames takes. Plain JSON. Atlas pixels,
 * top-left origin, y down. */
export type FrameEntry = {
  x: number; y: number; w: number; h: number
  /** 0..1 of the untrimmed box; values outside are valid. */
  anchorX?: number
  anchorY?: number
  /** Where the rect sits in its untrimmed box (x, y) and the size of
   * that box (w, h). Absent: the rect is the whole box. */
  trim?: { x: number; y: number; w: number; h: number }
}
export type FrameTable<K extends string = string> = Record<K, FrameEntry>

export function namedFrames<K extends string>(atlas: Atlas, table: FrameTable<K>): Record<K, Frame>
/** The untrimmed size of a frame in atlas pixels. */
export function frameSize(frame: Frame, atlas: Atlas): [number, number]
```

- `namedFrames` throws, naming the entry, on: a non-finite field, `w`
  or `h` not above zero, a rect outside the atlas, a trim whose box does
  not hold the rect (`trim.x < 0`, `trim.x + w > trim.w`, the same on
  y), a non-finite anchor. It writes `frame.trim` as
  `{ x0: trim.x / trim.w, x1: (trim.x + w) / trim.w, ... }` and leaves it
  out when it is the whole box. The hull mesh is cut from the packed
  rect as today; it lives in the cropped quad.
- `isFrame` also checks the anchor and the trim when present.
- `frameSize` replaces the private `frameSize` of `tiles.ts`.
- `grid`, `namedFrames` and `fullFrame` return frozen frames (their trim
  and mesh objects too), checked once at the slice and stamped with the
  answer of `frameShape`, the one check every layer's write runs: a
  stamped frame answers from the stamp with no field read. The stamp is
  a non-enumerable property under a module-private symbol, so a spread
  (`{ ...frame, anchorX: 1 }`) or a JSON copy leaves it behind and the
  derived frame is checked field by field, as a frame the app builds
  itself is. The stamp record names its frame, so an object made with a
  stamped frame as its prototype does not answer from it. (Open question
  1, decided.)
- `namedFrames` and `extrudeRects` define each name as an own property
  of the record they return; an assignment would set the record's
  prototype for a frame named `__proto__`.
- `extrude.ts`: `Rects<K>` goes; `extrudeRects(image, table:
  FrameTable<K>, gutter)` returns `{ image, table: FrameTable<K> }` with
  each entry copied and its `x`/`y` moved. The gutter rule stays on the
  packed `w`/`h`.

The rotated packer frame has no place in the entry; the converter
rejects it.

### 2d: sprites (`layer.ts`, `glsl.ts`, `material.ts`, `pick.ts`)

```ts
export type SpriteOptions = {
  // ...
  /** Which point of the sprite's box sits on x/y and turns under
   * `rotation`: a fraction of the box from its left and top edge. null
   * (the default) takes the frame's anchor, else the center (0.5). The
   * screen-size clamp scales about it; flipX/flipY mirror about it.
   * Node layer only: setting it on a record layer throws. */
  anchorX?: number | null
  anchorY?: number | null
}
```

`x`/`y` become "the position of the anchor point", `w`/`h` "the size of
the untrimmed box", `rotation` "about the anchor", `flipX`/`flipY`
"about the anchor". With no anchor anywhere and no trim, every sentence
means what it means today.

The composed box. With the effective anchor `a` (own, else the frame's,
else 0.5) and the frame's trim `t` (else 0, 0, 1, 1), the drawn quad in
box units about the pose position is
`[t.x0 - a.x, t.y0 - a.y, t.x1 - a.x, t.y1 - a.y]`. A flip on an axis
negates and swaps that axis's two edges (and swaps the UVs, as today).
The record stores it as offsets from the centered quad,
`iBox = quad - [-0.5, -0.5, 0.5, 0.5]`, so a zeroed record is a
centered, untrimmed sprite.

- `SPRITE_FLOATS` 16 to 20; `SPRITE_ATTRIBUTES` gains
  `{ name: "iBox", format: "float32x4" }`; `iBox` joins
  `LAYER_ATTRIBUTE_NAMES`. `RECORD_ATTRIBUTES` and `INSTANCE_FLOATS` do
  not change.
- `spriteCornerSource(atlases, hull, placed)`: the prepended source
  gains `vec2 spriteQuadSize(vec2 size)` and `vec2 spritePlace(vec2
  unit)`. On a node layer (`placed`) it declares `in vec4 iBox` and they
  are `size * (1.0 + iBox.zw - iBox.xy)` and
  `mix(iBox.xy - 0.5, iBox.zw + 0.5, unit + 0.5)`; on a record layer and
  a tile layer they return their argument. The stock stage becomes
  `unit = spriteCorner(spriteQuadSize(size), ...); corner =
  spritePlace(unit) * size;`. `size` is already clamped, so the clamp
  scales about the anchor. The UV mapping still reads `unit`.
- `material.ts`: `shaderMaterialClass` throws on a vertex stage that
  does not call `spritePlace` (the check beside `VERTEX_UNIFORMS`).
- The handle gains four mirror fields, like `_flipX`:
  `_anchorX`/`_anchorY` (`number | null`, the sprite's own) and
  `_frameAnchorX`/`_frameAnchorY` (`number | undefined`, the current
  frame's). `writeSprite` recomposes `iBox` when the frame, the anchor
  or a flip changes; `getSprite` returns the own anchor (null when it
  follows the frame) and a frame with its anchor and its trim (the trim
  decoded from `iBox`), so a read writes back whole.
- Bounds: when the box about the pose position changes (the effective
  anchor or a flip of an off-center anchor), `spatial.setBounds(node,
  [left, top, -SPRITE_DEPTH, left + 1, top + 1, SPRITE_DEPTH])`, with
  `left = -a.x` (mirrored under a flip). Raycast pick, `pickRect`, the
  volume queries, `moveAndSlide` and view culling follow in the core
  with no other change. A centered sprite keeps `COLUMN_BOUNDS`.
- The clamped pick: `pick.ts` gains a pure
  `pointInPlacedBox(px, py, world, left, top, scale)` that maps the
  point through the inverse of the node's 2d world matrix and tests it
  against the box scaled by the clamp about the anchor. A world matrix
  with a zero determinant (a collapsed pose) is a miss. It replaces
  the `hypot`/`atan2` reconstruction in `layer.ts`, and it is right
  under a mirrored group. `pointInSprite` stays for the record layer.
  This is the one point test of a placed sprite: the next wave's
  `2d-group-axis-scale` keeps this name and signature and adds its
  mirror and shear cases to it (it does not add a `pointInPose`).
- Draw order: `orderBy: "y"` keys on the pose record's y
  (`POSE_Y_FIELD`), which is the anchor point's y after this item. A
  sprite anchored at its feet sorts by its feet with no code here; the
  2d app test holds the case.
- `floorReach(w, h, minScreenPx, left = -0.5, top = -0.5)`: the reach
  is the distance from the anchor to the farthest corner at the floor.
  It feeds `spatial.setCullPx` and the pick's candidate box.
- `records.ts`: `_write` and `_add` throw on `anchorX`/`anchorY` and on
  a frame with a trim. `tiles.ts`: `setTile`, `setTiles` and the
  `frames` option throw on a frame with a trim.
- `components/sprite.tsx`: `anchorX`, `anchorY` in the effect's list.
  `anchorX: undefined` in a `setSprite` bag keeps the value, as every
  key does; `null` hands it back to the frame.
- `text-layout.ts`, `text.ts`, `components/text2d.tsx`: `anchor`
  becomes `anchorX`.
- `index.ts`: export `FrameEntry`, `FrameTable`, `frameSize`; drop
  `Rects`.

Placement: all of this is `@solidrt/2d` TypeScript over existing core
calls (`spatial.setBounds`, `setCullPx`). No Rust change for 2d.

GPU register (`okf/notes/gpu-driver-faults.md`, read): the change is on
the shader, draw and buffer paths: one more per-instance `vec4` and two
small functions in the vertex stage. No entry under "Our finds" or
"Open checks" names instanced attributes or a `mix` in a vertex stage.
The hull stage's rule (no local array indexed at run time) is kept: the
new functions are straight arithmetic. A hull node layer declares 13
attributes after this, of the 16 GLES 3.0 guarantees.

### 3d: the sprite material (`material.ts`, `mesh.ts`, `scene.ts`)

```ts
export type SpriteMaterialOptions = /* ... */ & {
  /** Which point of the quad sits on the mesh's position: a fraction of
   * the quad from the picture's left and top edge (default 0.5, 0.5).
   * The screen-size clamp scales about it. The per-entry `uAnchor`; a
   * per-mesh `params` may override it. */
  anchorX?: number
  anchorY?: number
}
```

- Both billboard stages: `uniform vec2 uAnchor`, and the corner offsets
  become `aPos.x - (uAnchor.x - 0.5)` and `aPos.y - (0.5 - uAnchor.y)`
  (the plane's y points up, the picture's down).
- `mesh.ts`: `localBounds` of a sprite is the box that holds the quad at
  any facing about the anchor and at any scale of the sprite's own
  (`spriteBox`: the sphere through the quad's farthest corner from the
  anchor, radius `hypot(mx * w, my * h)`, as a local box of half extent
  `r / s` per axis), refreshed where the material, the `uAnchor` param
  or the sprite's scale changes. The anchor, its reach `mx`/`my` and the
  clamp are resolved once into the mesh's `SpriteFacts` at those hooks.
  With every axis scaled, the box is a function of the scale ratios
  `sy / sx` and `sz / sx` alone; `SpriteFacts` keeps the ratios it was
  made for, so a scale write that keeps them (a uniform pulse) ends at a
  compare. `setTransform` calls the scene's `_rescaled` hook only for a
  sprite: any other node pays the kind read.
- The JS-kept box has three limits, stated in the docs: a non-uniformly
  scaled ancestor, a scale the core animates (a transition, a clip, a
  spring) between two aspects, and a z scale of 0 (the box goes flat
  while the quad draws). A bound the spatial core keeps removes them:
  [3d-billboard-bound-in-core](../plans/3d-billboard-bound-in-core.md), planned
  for the next wave (Open question 2, decided).
- `scene.ts`: `spriteQuadHit` (the pick's exact quad test) tests the
  quad about the anchor, for every sprite among the ray's index hits and
  for every floored sprite (the scene's `flooredSprites`), when the
  sprite's material turns a quad (`material.billboard`, set by
  `sprite()`). A sprite drawn with another material draws its plane in
  its node's plane and keeps its box hit.

### Files

- alloy: `src/rendertree/kinds/{mod,rect,oval,texture,shader}.rs`,
  `src/rendertree/transitions.rs`, tests.
- flux: `src/alloy_plugins/properties/{rectangle,oval,texture,shader,text,read}.rs`.
- core: `src/types.d.ts`, docs, AGENTS files.
- 2d: `src/{frames,extrude,layer,glsl,material,pick,records,tiles,text,text-layout,index}.ts`,
  `src/components/{sprite,text2d}.tsx`, `AGENTS.md`,
  `agents/{materials,records,tiles,text}.md`, `README.md`, examples and
  tests that pass tuples or `anchor`.
- 3d: `src/{material,mesh,scene}.ts`, `AGENTS.md`, `agents/materials.md`.

## Overlap with the wave

- **2d-atlas-map-import** (same lane, after this item) needs the
  table. This item owns `FrameEntry` and `FrameTable` in
  `packages/2d/src/frames.ts`. That plan is aligned to them (plan
  review, 2026-12-21): flat `anchorX`/`anchorY`, `trim: { x, y, w, h }`,
  no `pivot` field and no `FrameRecord` name. Its six needs are met: a
  named plain-JSON entry type, object fields, the anchor normalized to
  the untrimmed box, the trim in sheet pixels, `namedFrames` rejecting a
  rect outside the atlas, `extrudeRects` taking and returning the
  table. It imports the two types and writes nothing of its own beside
  them.
- **The hull mesh bake** is not in this wave (decision 17 of
  asset-build-stage). `FrameEntry` gets no mesh field here; the hull is
  cut from the packed rect at runtime as today. When the bake is built
  (with the texture tool of `gpu-compressed-textures`), the baked mesh
  becomes a field of this entry.
- **2d-group-axis-scale** (the next wave) changes how everything reads
  a group's pose under a mirror, picking included. Both items touch the
  clamped pick in `layer.ts`. This item replaces the `hypot`/`atan2`
  test with `pointInPlacedBox` over the world matrix, which already
  holds under a negative scale; that item then owns the mirror and
  shear tests and has no pick code to write for sprites. It moves the
  floor's reach into the core and removes `floorReach`; until then
  `floorReach` takes the box's `left`/`top` as below. A flip (about the
  sprite's anchor) and a mirrored group (about the group's origin)
  compose and need no shared rule.
- **2d-skeletal-sprites** (the next wave) adds a pipeline to the layer
  and will read `glsl.ts` and `layer.ts`. This item changes
  `SPRITE_FLOATS`, `SPRITE_ATTRIBUTES` and the signature of
  `spriteCornerSource`; that plan starts from them. A rig's rigid image
  parts (an image at an offset from a bone) are sprites with an anchor
  under a group: that plan can use this item for them in place of a
  mechanism of its own.
- **3d-gltf-parse-out-of-runtime** (the assets lane) edits
  `packages/3d/src/index.ts` and the model files; this item edits
  `material.ts`, `mesh.ts`, `scene.ts`. No shared code. Both edit
  `packages/3d/AGENTS.md` (this item: the sprite material's anchor;
  that item: the pure pieces list and the models line): a text merge
  for the integrator.
- **asset-build-stage** (the assets lane): no shared code. It edits
  `packages/cli/src/init/scaffold/AGENTS.md`; that file does not name
  `anchor` today (checked by grep), so this item leaves it alone.
- **desktop-gpu-frame-time** (the next wave): none.

## Tests

- alloy, `cargo test -p alloy --lib` (the tests in `alloy/src/tests/`):
  `texture.rs`: the anchored box under each `fit`, with `w`/`h` set and
  inherited; `hit.rs`: a hit inside and outside the anchored box of each
  of the four kinds; bounds (`local_bounds`) of each; `damage.rs`: an
  anchor write is paint damage; a content-rect damage of an anchored
  texture lands on the anchored box.
- flux, `cargo test -p flux --lib --features gui`: the props parse,
  `null` resets, a non-finite value and a non-number throw, `d-text
  anchor` is unknown and `anchorX` works; the tree record carries the
  fields.
- core app test, `bun run sol test packages/core/tests/anchor.test.tsx`:
  a two-joint arm from a table of two parts, one `d-view` per joint and
  each part at 0, 0 with its anchor; read the pixels at three joint
  angles against the same arm built with offset arithmetic; pointer
  hits on the anchored box.
- 2d pure, `bun run sol test packages/2d/tests/frames.test.ts`,
  `extrude.test.ts`, `pick.test.ts`: `namedFrames` over entries with an
  anchor and a trim, each throw; `frameSize`; `extrudeRects` keeps the
  anchor and the trim; `pointInPlacedBox` against a brute-force oracle
  under rotation, a mirror, an off-center box and a clamp scale;
  `floorReach` with an off-center box.
- 2d app, new `packages/2d/tests/anchor.test.tsx`: the pixels of a
  sprite with an own anchor, with a frame anchor, and with `null` after
  a number; rotation about the anchor; `flipX`/`flipY` about the anchor
  with a trimmed frame; a trimmed two-frame animation whose opaque
  texel stays on the same pixel; `pick`, `pickRect` and a raycast on
  the anchored box, under a group, and with a floor on (the clamp
  scales about the anchor); a culled view keeps a sprite whose box is
  in view while its position is not; under `orderBy: "y"` two
  overlapping sprites anchored at their bottom edge draw in the order
  of their anchor points; `getSprite` round trip; a hull
  layer with a trimmed frame; the arm with one group per joint; the
  record-layer and tile-layer throws; a custom vertex stage without
  `spritePlace` throws. Existing tests updated for the table and the
  rename: `atlases`, `hull-meshes`, `text`, `text-layout`,
  `screen-floor`, `view-culling`.
- 3d app, `packages/3d/tests/anchor.test.tsx` (the name the 2d and core
  tests have): a sprite anchored at its bottom center draws above its
  position under both billboard modes, with and without a floor; pick
  hits the drawn quad and misses below it; a frustum at the quad but not
  at the position keeps it.
- `bun run sol check` at the root, and `bun scripts/audit.ts` on the
  staged files. `cargo clippy -p alloy -p flux` adds no warning.

## Device runs and measurements

Desktop only (the lane's table). Release builds for every timing.

- The node layer's sprite record grows from 64 to 80 bytes and its
  vertex stage reads one more attribute, so before and after, on the
  same release client: the frame time of a static 30,000-sprite node
  layer in one view, and the time of `setSprite({ frame })` over 30,000
  sprites (the flipbook path, which now recomposes `iBox`). The record
  layer is measured too, to show it did not move.
- A wrong picture is detected by the pixel reads of the tests above
  (`readTexture` on the view's target), not by eye.
- No device run is planned. The change adds no pass, target or
  extension. If the maintainer frees the tablet, one run of the 2d app
  tests there checks the new attribute on a tiled GPU; the item does
  not wait for it.

## Done looks like

- A two-joint arm draws in core with one `d-view` per joint and parts
  at 0, 0, and in 2d with one group per joint, both from a `FrameTable`
  whose anchors are data; no test or doc example of it subtracts an
  attachment offset.
- `d-rect`, `d-oval`, `d-texture` and `d-shader` take `anchorX` and
  `anchorY`; build, hit test, bounds and damage agree on the box.
- A 2d sprite takes its frame's anchor, its own anchor, and `null`
  again; rotation, flips, the clamp, pick, the queries and culling all
  use the anchored box.
- A trimmed animation draws without jitter; `extrudeRects` keeps trims
  and anchors.
- A record layer and a tile layer reject what they do not draw, with a
  message that says what to do.
- A 3d sprite anchored at its bottom stands on its position.
- `anchor` on text is `anchorX` in core and 2d.
- The tests above pass, `sol check` and the audit are clean, the two
  measurements are in the report, the docs and AGENTS files are
  updated, and the item is in `okf/done/` with the index regenerated.

## Steps

1. alloy: `DetachedBox` and its use in the four kinds and in
   `transitions.rs`, no behaviour change; the existing tests pass.
2. alloy and flux: the anchor fields, setters, props and tree record;
   the Rust tests.
3. core: the types, the text prop rename through flux and the types,
   the call sites `sol check` finds, the core app test, the core docs.
4. 2d pure: `Frame`, `FrameEntry`, `FrameTable`, `namedFrames`,
   `frameSize`, `extrudeRects`, `isFrame`; their headless tests; the
   existing tests moved to the table.
5. 2d GLSL and record: `iBox`, `spritePlace`, `spriteQuadSize`, the
   stock stage, the `shaderMaterialClass` check; every existing 2d app
   test still passes with zeroed boxes. Take the "before" measurement
   ahead of this step.
6. 2d sprites: the options, the handle fields, the composition, bounds,
   `pointInPlacedBox`, `floorReach`, `getSprite`, the component; the
   record-layer and tile-layer throws; the 2d app test.
7. 2d text: `anchor` to `anchorX`.
8. 3d: the material option, the two stages, bounds and pick; the test.
9. The "after" measurement; AGENTS files, READMEs, docs.
10. `git mv` to `okf/done/`, regenerate the index.

## Open questions

1. **Decided (maintainer, 2026-12-22): frozen frames from the slicers.**
   `grid`, `namedFrames` and `fullFrame` return frozen, stamped frames;
   an edit of a sliced frame throws a TypeError, and an app derives a
   frame with a spread (Design, the 2d frame; the measurement in
   Findings).
2. **Decided (maintainer, 2026-12-22): a sprite bound the spatial core
   keeps is its own item.** The JS-kept box stays in this item with its
   three limits documented (Design, 3d) and its scale-write cost cut;
   [3d-billboard-bound-in-core](../plans/3d-billboard-bound-in-core.md), planned
   for the next wave, moves the bound into the core and removes the
   limits and the `_rescaled` hook.

## Findings

- A release measurement needs no dev server: in an app test on a release
  client, `app.stats({ windowFrames: n })` reports the frame's JS time
  (`jsMs`, the window's `p50Ms`) on the real clock and the GPU timer
  figures (`gpuFrameExecMsPerFrame`), although the app's own clock is
  virtual. A lane can measure before and after this way. The window
  counts only frames that changed the picture (a 3d scene drawn into a
  texture by `onFrame` writes did not count); `app.stats().jsMs` read
  after each `app.frame()` is that frame's JS time in any case.
- Before and after in one app. The machine's load swung from 4 to 60
  within minutes during the fix round (other sessions' builds and
  tests), and runs taken one after another moved by more than the
  effects. What held: copies of the package's `src/` at each commit in a
  scratch folder (with a `node_modules` link to the checkout's), each
  imported under its own name in one probe test, each driving its own
  scene or layer, the measured frames rotating through the copies with
  an idle frame between two (a copy that rewrites boxes leaves work for
  the next frame, which otherwise lands on the next copy's figure), and
  the p10 and median of each copy's frames. The order of creation
  biases the figures: the copy created last measured 1.2 to 2.5 ms (5 to
  9%) slower at 25 to 35 ms per frame. So each commit runs as two
  copies, created in mirrored order (A B C, then C B A), and a commit's
  figure is taken over its two copies, so the bias cancels. The
  resolution is then about 2 to 3%: a path a change does not touch (the
  plain meshes below) moves by that much.
- The flipbook path is sensitive to every optional key it reads. In
  QuickJS (release flux) a read of an absent property costs about 27 ns,
  a present one about 21 ns, and a call of a small function that writes
  four floats about 200 ns. `setSprite(s, { frame })` over 30,000 node
  sprites took about 59 ms of JS per frame before this item; composing
  the box on every write took it to about 88 ms. Two changes brought it
  to about 75 ms: the handle keeps the frame's trim, so a write whose
  anchor, trim and flips equal the stored ones skips the box; and the
  own anchor is read once per write. The fix round's measurements below
  split the rest.
- The trim is kept on the handle (`_trim`), not decoded from the box:
  a decode from the record's f32 floats returns the trim with rounding
  noise, which a `getSprite` round trip then writes back.
- One check per frame write. `frameShape` (frames.ts) validates a frame
  and answers what it brings to the box in the same pass: not a frame, a
  plain frame (no anchor, no trim), or the anchored and trimmed bits.
  The node layer hands the answer to the write, which reads the anchor
  and trim fields again only from a frame that has them; the handle's
  `_placedBox` flag (an own anchor, a frame anchor or a trim) lets a
  plain frame on a default-box sprite skip the box with one read. A
  centered, untrimmed box is zeros under any flip, so the flips need no
  part in that test. The record and tile layers read the trimmed bit
  from the same answer instead of a second call.
- A trim is compared by value. The handle keeps its own copy of the
  trim (allocated on the first trimmed write, then rewritten in place),
  so a frame whose trim object changed in place draws the change at its
  next write, and `getSprite` returns a fresh copy. An identity compare
  missed both: the box write was skipped, and the read handed out the
  app's own object.
- A screen-size ceiling shrinks a sprite's box toward its anchor. For an
  anchor outside the box (any coordinate outside 0..1) the drawn quad
  then leaves the untrimmed box, so the index box (picking candidates,
  view culling) must be the hull of the box and the anchor point; for an
  anchor inside the box the hull is the box. A floor grows the quad
  about the anchor and is covered by the floor reach.
- The flipbook path's cost after this item, in one session (the same
  release client for every variant, the 2d sources swapped; 30,000
  sprites, 80 measured frames, median JS time per frame).
  `setSprite(s, { frame })` on the node layer: 57.4 to 59.7 ms before
  this item (dc4e0663), 64.2 to 65.4 ms after (+10%). The same loop on a
  record layer: 50.2 to 50.6 ms before, 55.9 to 56.3 ms after (+11.5%).
  Figures from two sessions differ by more than the effects split here:
  the fix round's first step measured 66.3 ms in one session and 69.4 ms
  in another, and in one session the final source is about 1.2 ms
  faster than that step. So a before and an after are taken in one
  session, at low load (`uptime`), or they are not compared.
- Where the regression goes. Every write reads five keys that are
  absent on the flipbook path: its own `anchorX` and `anchorY`, and the
  frame's `anchorX`, `anchorY` and `trim`. At about 27 ns per absent
  read that is about 4 ms per 30,000 writes, on both layers. The node
  layer adds its box gate (the handle's `_placedBox` read and a compare
  per write), about 1.3 ms; that figure and the one below come from
  rounds at load 45 and 21 of 24 cores, so they are coarse. The record's
  size is none of it (the old source with a 20-float stride measured as
  the old one). The frame's field checks and its three reads go for a
  sliced frame with the stamp (below). A static 30,000-sprite node layer in one
  1280 x 720 view: 0.18 to 0.19 ms of GPU time per frame before and
  after (`gpuFrameExecMsPerFrame`), and 0.02 to 0.04 ms of frame work;
  the record's four more floats and the one more attribute do not show.
- In 3d the scene index holds a sprite as a box with no facing. The quad
  turns with the camera, so the box must hold it at any facing: the
  sphere about the position through the quad's farthest corner from the
  anchor, radius `hypot(mx * w, my * h)` with `mx = max(|ax|, |1 - ax|)`.
  The node's matrix scales the local box, so a fixed cube is wrong for
  any sprite whose x, y and z scales differ: a centered sprite of scale
  `[8, 1, 1]` (the documented way to size one) reaches 4 units along
  world z, and one anchored at its left edge 8, while the cube scaled
  with them reaches 0.7 and 1.1 there; frustum culling hid a quad that
  was on screen. The local
  box is the sphere divided by the scale per axis (`r / s`), recomputed
  on the sprite's own scale writes. It holds under any rotation and any
  uniform scale above the sprite (the ratios divide out). Three cases are
  not seen by a write on the sprite: a non-uniformly scaled ancestor, a
  scale the core animates (a transition, a clip, a spring) between two
  aspects (a transition from `[1, 1, 1]` toward `[1, 4, 1]` keeps the
  target's box, which at `[1, 2, 1]` in flight reaches 1.03 units up
  where the quad reaches 1.12), and a z scale of 0 (the box goes flat
  while the quad draws). Frustum culling can then hide a part of the
  quad and a pick ray through it misses. The docs state the three;
  [3d-billboard-bound-in-core](../plans/3d-billboard-bound-in-core.md) removes
  them (Open question 2).
- In 3d `pick` tests every sprite with a billboard material against the
  quad it draws, not only the clamped and off-center ones: the box that holds the quad at any
  facing reaches far above and below a wide quad, so a box pick of a
  centered wide sprite hit up to half its width away from it. The
  candidates are the ray's index hits (a ceiling only shrinks the quad
  inside its box); a floor grows it past any box, so the floored sprites
  are kept in a per-scene set and tested wherever they are. The anchor
  and the clamp are resolved once per sprite into `SpriteFacts` (at
  creation, a material swap, a params write of `uAnchor` or
  `uScreenPx`), so the pick reads fields. The camera-free raycast, the
  volume queries and collisions keep the box: a facing needs a camera,
  and a collision solid that turns with the camera would make a
  simulation depend on the view. A `createSprite` mesh with a material
  that sets no `billboard` (any but `sprite()`) draws the unit plane in
  its node's plane, so the camera-facing quad test would test a quad it
  does not draw: its box hit stays, and a `uScreenPx` in its params is
  no clamp. The clamp is resolved only under a `billboard` material, so
  such a mesh keeps its culling on and never joins the floored set.
- 3d `setTransform({ scale })` per frame over 10,000 attached nodes on
  the release client, the scale array reused, in one app with mirrored
  instances (the method above: two copies each of 6d5eb351, the commit
  before the scale hook; f16cf0ed, the hook; and 018477d7, the fix
  round), the p10 of the JS time per frame against 6d5eb351. Plain
  meshes, a uniform scale pulse: within +-2 to 3% for f16cf0ed and for
  018477d7, so the hook costs a plain mesh nothing the probe resolves.
  Sprites, the pulse: +8 to 10% at f16cf0ed, +3 to 6% at 018477d7; the
  fix round's ratio skip (a pulse ends at a compare) shows, at about 3 to
  5% of a sprite's pulse write. Sprites, an aspect change (`[k, 1, 1]`, a
  box rewrite and a `setBounds` per write): +11 to 14% at f16cf0ed, +8
  to 12% at 018477d7. The aspect figure leaves out the core's work behind
  `setBounds` (the index update), which the idle frame between two
  measured frames absorbs; it counts only the JS side of the write. An
  earlier review's +19% (pulse) and +78 to 97% (aspect) did not
  reproduce under mirrored instances. A sprite's aspect write rewrites its box in the core until
  the core keeps the bound
  ([3d-billboard-bound-in-core](../plans/3d-billboard-bound-in-core.md)).
- Frozen, stamped frames, `setSprite(s, { frame })` over 30,000 sprites
  from a 64-frame `grid`, one app per round (copies of f16cf0ed and the
  fix round), the same three rounds; the median JS time per frame. Node
  layer: 61.60, 58.38, 59.47 ms at f16cf0ed; 60.66, 57.26, 58.26 after
  (-1.5 to -1.9%). Record layer: 53.28, 50.91, 51.57; 52.26, 49.95,
  50.65 (-1.8 to -1.9%). A stamped but unfrozen variant measured within
  1 ms of the frozen one: freezing costs the reads nothing measurable.
- The slicers pay the freeze and the stamp once, at the slice: about 1.4
  us per frame on desktop release flux (a `defineProperty` and up to
  three `Object.freeze` calls), more on a large heap. The slicers
  without and with `stampFrame`, the review's figures first, then a
  second session's medians (one slice per fresh engine, the frames kept,
  five runs, load 16.6 of 24 cores): `grid` 64 x 64 (4,096 frames) 2.2
  to 7.6 ms, and 2.5 to 8.2 ms; `grid` 256 x 256 (65,536 frames) 40 to
  131 ms, and 50 to 175 ms; `namedFrames` over 20,000 trimmed entries (a
  frozen trim each) 59 to 120 ms, and 71 to 131 ms. A load-time cost, paid once per sheet; the writes it buys back
  are the frame writes above.
- 3d `scene.pick` cost on the release client, 2,000 sprites (or 2,000
  plane meshes for "none") in a 50 x 40 grid, 20 picks per frame, JS
  time per frame with picks minus without, divided by 20; three rounds
  per tree in one session at load 1.3 to 3.2 of 24 cores. Per pick:
  none 0.020 to 0.026 ms at dc4e0663, 0.053 to 0.056 at 6d5eb351, under
  0.001 after; centered 0.335 to 0.343, 1.148 to 1.153, 0.001; anchored
  (`anchorY: 1`; dc4e0663 had no anchor and drew it centered) 0.343 to
  0.352, 8.19 to 8.61, 0.007; floored (`minScreenPx: 4`, every sprite)
  6.37 to 6.61, 7.60 to 7.64, 5.73 to 5.76. The cost before this item
  was the walk over every mesh of the scene on each pick; a floored
  sprite still costs a quad test on every pick.

### Consolidation (2026-12-22, the wave audit)

The 3d sprite's anchor takes `number | null` as core and 2d do (null is
the center, 0.5), and a per-mesh `params: { uAnchor: [x, y] }` on a
sprite is checked as `sprite()` checks its anchor: two finite numbers,
else `setMeshParams` throws before anything moves
(`tests/anchor.test.tsx`).
