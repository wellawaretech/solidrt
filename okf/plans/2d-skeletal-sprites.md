---
title: 2d skeletal sprites - skinned deformation over the spatial palette sink
description: The 2d package has flipbook animation only; a bone hierarchy that deforms a textured mesh (the Spine and DragonBones class) has no path. Plan - a skeleton is baked outside the runtime into one file, drawn by one skinned pipeline per skeleton that stands in for one record of the sprite layer (so it sorts, culls and picks like a sprite), posed by the spatial palette sink and the clip players with no JS per frame; the mixer and the skin GLSL move to core so 2d and 3d share them.
created: 2026-09-02
---

# 2d skeletal sprites

## Symptom

2d character animation tops out at flipbooks: `packages/2d/src/animation.ts`
steps atlas frames through `setSprite`, which covers pixel-art walk cycles
and nothing above them. The standard tier above - a bone hierarchy
deforming one textured mesh (Spine, DragonBones, Unity's 2D Animation,
Godot's Skeleton2D), the format most 2d character art above pixel-art
ships in - has no path. An app wanting a rigged 2d character today would
hand-roll per-vertex JS, which the interpreter rules out (the same wall
3d skinning hit).

## Why it is cheap now

The 3d skinning work of 2026-09-02 put everything perf-critical into the
shared layer, deliberately bone-free:

- Bones are ordinary spatial-arena nodes; 2d already lives in the arena
  (`sprite.node`, groups, native transitions).
- The `TextureSlot` sink composes `inverse(anchorWorld) * world * post`
  rows into an rgba32f palette texture at the flush - `post` = a 2d
  inverse bind as a mat4, anchor = the skeleton root. Zero core changes;
  this item is the sink's anticipated second consumer (the admissibility
  test in [spatial-core](../done/spatial-core.md)).
- Clip playback: the [animation-core](../done/animation-core.md)
  evaluator (DONE 2026-09-03) targets spatial nodes generically -
  `flux:spatial` createClip/createPlayer drive baked 2d bone clips
  exactly as 3d rigs, zero per-frame JS.

What is genuinely 2d-package work: a skinned mesh primitive in the layer
vocabulary (vertices with joints/weights against the sprite shaders - the
one new pipeline), a rig asset path (likely a bake tool from a Spine/
DragonBones export to buffers + clips, the `sol tool 3d/model` pattern),
and where it sits relative to SpriteLayer draw order. A compact 3x2-row
palette projection on the sink is an OPTIONAL later add (additive, the
`InstanceProjection` pattern); full mat4 rows work from day one.

## Continuous shape change

A shape that bends continuously (a limb flexing, a sleeve between two
joints) has no native route today. In core, `d` on `<d-path>` is a plain
string that `transition` cannot target, so an app rebuilds the path in JS
every frame: cheap at a few dozen short paths, but per-frame JS where the
performance notes say to avoid it. Point-wise interpolation of `d`
between outlines of the same structure (what CSS does for `d`) does not
cover a bend: a curved outline blended with its mirror collapses to a
straight line halfway. A deform (bones with weights over the vertices) is
the primitive that does, so this item covers it: the skinned mesh here is
the route for a bending textured part. The plan also decides whether a
`d` transition per CSS (same structure interpolates, otherwise discrete)
is worth its native re-tessellation per frame, and whether a weighted
deform should reach core paths as well as 2d meshes.

## Prior art

| | Asset | Draw | Order against sprites | Animation |
|---|---|---|---|---|
| Spine runtimes | skeleton (bones, slots, skins, attachments) + atlas, exported JSON or binary, parsed at runtime | CPU skinning, parts merged into a batch per frame | the skeleton is one display object in the host's order; the batch breaks at it | AnimationState: tracks, mix (crossfade), discrete timelines switch at a threshold |
| DragonBones | armature JSON + texture JSON | CPU skinning, a display object per slot | host display list | Animation with fade in and out |
| Unity 2D Animation | bones and weights on the sprite at import; at most 4 bones per vertex | SpriteSkin deforms on the CPU (Burst) or by GPU skinning; one renderer per sprite | sorting layer, order in layer, then the custom axis (y-sort); a renderer is one unit; static `localBounds` for culling | Animator over the bone transforms |
| Godot | Skeleton2D + Polygon2D with weights, made in the editor | skinning in the canvas vertex shader, one draw per polygon | canvas item order, y-sort per item | AnimationPlayer over bone nodes |
| Rive | own format | deforms vector paths by bones on the CPU | own artboard | own state machine |

The shape they share, and what this plan takes:

- One asset holds the bones, the parts with their weights, the skins and
  the clips. Parts hang in slots, and the slot order is the draw order
  inside the character.
- The character is ONE unit in the scene's order: it sorts, culls and
  picks as a whole, like a sprite.
- Linear blend skinning, at most 4 bones per vertex on the GPU path.
- Bones are ordinary transform nodes: clips write them, code writes them,
  and things attach to them.
- Culling uses a static bound over the rest pose and the clips.

Deviations, each a decision below: the asset is converted outside the
runtime (they parse at load); skinning is in the vertex stage with a
palette the core writes (Spine and DragonBones skin on the CPU every
frame, which here is JS or new native per-vertex work); deform keys,
runtime constraints and shear are not taken.

For the bend in core: CSS interpolates `d: path()` only between paths of
the same command structure. SVG and CSS have no bone deform. Skia has
none; Lottie morphs by shape keys. Only Rive deforms vector paths by
bones.

## Decisions

1. Chose the name `Skeleton` for the whole character (bones, slots,
   skins, clips), as Spine does; rejected `Rig` because `flux:spatial`
   and 3d's `RigSpec` already use "rig" for the animation state over a
   set of nodes, and rejected `Model` because a 2d layer has no models
   and the word says nothing about bones. Maintainer question 2.
2. Chose one file per skeleton in a format of our own (`.sol2s`, a JSON
   header plus aligned payload blocks, the `.sol3m` framing) that holds
   the vertex buffer, the index ranges, the bones, the slots and the
   clips in the layout the runtime uploads; rejected a runtime parser for
   any outside format (guardrail "Keep the runtime small: convert outside
   it").
3. Chose one vertex buffer and one index buffer per skeleton asset, with
   every part of every skin in it, and a rigid part (a plain image on one
   bone) stored as 4 vertices with weight 1; rejected a second path that
   draws rigid parts as sprites under bone groups, because two paths give
   two orders inside one character and the slot order is one list.
4. Chose at most 4 bones per vertex (the bake keeps the 4 largest
   weights and normalizes) and at most 256 bones per skeleton (`uint8x4`
   joints), the 3d skinned layout's limits; rejected more because Unity
   and glTF stop at 4 and no vertex stage loop is needed. A skeleton over
   the bone limit ends the bake in an error.
5. Chose one palette texture per skeleton instance (rgba32f, 4 texels by
   bone count), bound row by row with `bindTextureSlot`, `post` the
   inverse bind, anchor the skeleton's group node: the 3d model's exact
   use, zero core changes in the sink. Rejected one palette for the whole
   layer without an anchor, because its rows would be world positions in
   f32 and a skeleton far from the origin would lose sub-pixel precision.
6. Chose not to build the compact 3x2 palette projection: the vertex
   stage reads 3 of the 4 texels of a row (the z column is skipped), and
   the device run records the vertex cost; rejected building it now
   because it saves one fetch per bone and half of an upload that is 16
   floats per bone, and nothing measured asks for it.
7. Chose that a skeleton takes ONE place in the layer's draw order, the
   place of a sprite: slot order, `orderBy: "y"` and `"renderOrder"`,
   view culling and picking all treat it as one record. Mechanism: a new
   generic primitive in alloy, a stand-in entry (decision 8). Rejected
   entry-level order (every skeleton under or over the whole sprite
   batch), because a character then cannot walk behind one sprite and in
   front of another, which every reference engine does. Rejected drawing
   each skeleton into a target of its own and showing that as a sprite,
   because it costs a pass per character on a tiled GPU and resamples the
   hero art. Maintainer question 1.
8. Chose the stand-in as the core primitive: a draw entry that draws in
   place of one record of another entry, at that record's place in the
   host's instance order, with the host's instance buffers bound at that
   record. It needs an instance-offset draw in alloy, done by attribute
   offsets, never by base instance or a nonzero first vertex (see the
   driver entries in Design). Rejected a 2d-only split of the layer into
   several sprite entries, because the split points move every frame
   under a y-sort and only the core knows the order.
9. Chose that the skeleton's place is an ordinary sprite (internal),
   anchored so its position is the skeleton's origin and its box is the
   skeleton's bound; the pose, tint, visibility, clamp, pointer events,
   picking and queries of the skeleton are that sprite's. Rejected a
   second handle kind in the layer's dispatch, pick and culling code.
10. Chose a static bound (rest pose and every clip, computed by the
    bake) with an app override `bounds`, as Unity's `localBounds` and
    Spine's `setBounds`; rejected a live per-bone bound, because the
    record's cull box is one node's box and a write outside the baked
    bound is the rare case an override covers.
11. Chose that every bone is a `SpriteGroup`: `setGroup`, `setTransition`,
    `setParent` and `addSprite(..., { parent: bone })` work on a bone as
    on any group, so a direct pose write and a held item need no new
    API. Rejected raw node ids as the only handle. A bone a clip animates
    is core-authoritative, as a 3d joint is: its JS mirror is stale while
    the clip plays.
12. Chose slot state (the tint and one visibility weight per attachment
    name) as the weights register of one arena node per slot, published
    to a second rgba32f texture with `bindWeightsSlot` and driven by clip
    weights channels; the vertex stage hides a part whose visibility is
    under 0.5. Zero core changes, zero JS per frame. Rejected an
    attachment index in the register, because the players blend registers
    by weighted average and an average of two indices is a third
    attachment; an average of two visibilities crosses 0.5 once.
13. Chose that a skin change and a draw-order key rewrite the index
    buffer in JS (the ranges of the active skin's parts in the current
    slot order), on the change only; draw-order keys travel as clip
    markers. Rejected doing this in the vertex stage: order is index
    order.
14. Chose to move the mixer's engine (play, stop, crossfade, layers,
    masks, sync groups, markers, curves) from `packages/3d/src/mixer.ts`
    to core, with the clip types, and to keep `createMixer` in 3d and add
    `createMixer` in 2d as thin faces over it with one mixer type (core's
    `ClipMixer`; 3d's `Mixer` extends it);
    rejected a second mixer in 2d (guardrail "Shared logic lives in
    core"). Root motion delivery and `bindCurve` to a mesh stay in 3d's
    face. The clip types have one name each, core's (`Clip`,
    `ClipChannel`, `ClipMarker`, `ClipCurve`): 3d's `ModelClip`,
    `ModelChannel`, `ModelMarker`, `ModelCurve` and the alias `Marker`
    go, with no alias (the glTF item's rule, "one place per name",
    and "one way to say a thing"). Maintainer question 3. Changed by the
    maintainer on 2026-12-23: @solidrt/2d and @solidrt/3d re-export from
    their roots the core `Clip*` types their API names, under core's
    names (AUDIT "Complete exports"); each is still defined once, in
    core.
15. Chose to move the skin GLSL (`SKIN_DECLS` with `boneAt`, and
    `SKIN_MATRIX`) from `packages/3d/src/glsl.ts` to core's
    `src/shaders.ts`, beside `SCREEN_SIZE_GLSL` and exported as it is
    (from `@solidrt/core/shaders` and `@solidrt/core/gpu`), used by both
    packages; rejected a copy in 2d.
16. Chose that a skeleton draws with the layer material's fragment stage
    over a stock skinned vertex stage, and fills the same `Sprite`
    struct, so `unlit({ surface })` and a material class's fragment work
    unchanged; a material class may give its own `skinVertex`. The
    material's sprite `vertex` stage does not run for a skeleton.
17. Chose the bake tool `sol tool 2d/skeleton`, a bun tool under the
    tool contract of `@solidrt/core/convert`, which checks its input by
    content: a plain
    skeleton JSON of our own (documented, with a generated bend strip
    between two bones); an export of another tool is refused
    (DragonBones: "Decided during the wave"). The stage binds by path:
    `skeleton.tool.json` declares the default
    `"sources": ["**/*.skeleton.json"]`.
    Rejected glTF skins as a source, because the glTF parser lives in
    `@solidrt/3d` and a 2d tool must not need the 3d package. Spine
    exports: maintainer question 4.
18. Chose that the bake ends in an error, naming the feature and where it
    is, for what the runtime format does not hold: deform (per-vertex)
    keys, IK, transform, path and physics constraints in a source read
    without its vendor's runtime, shear, clipping attachments, a slot
    blend mode other than normal and additive, a second (dark) tint.
    Rejected dropping them with a warning: the character would then look
    right in the art tool and wrong in the app. Additive is kept because
    it is free: premultiplied colour with alpha 0 under the layer's one
    blend.
19. Chose to resample curved keys and rotations that turn 180 degrees or
    more between keys to linear keys at a fixed rate (`--rate`, default
    30 per second); rejected a Bezier key type in the core's clips,
    because the clip format has glTF's three interpolations and a 2d
    need is not a reason to add a fourth.
20. Chose no weighted deform for core paths. The 2d skinned mesh is the
    one deform; a core cut-out that needs a bending part shows it in a
    `<View2d>`, and vector art that must bend is drawn to an atlas
    first. Rejected bones on `<d-path>`: core's elements follow the web
    platform, which has no bone deform, it would be a second skinning
    mechanism (in the rendertree, on the CPU), and it would be a second
    way to say the same thing.
21. Chose that a `d` transition per CSS is worth building, as a core
    item of its own and not in this one. Worth it: an app that animates
    `d` today already pays the native parse and tessellation every frame
    plus the JS that builds the string, so a native interpolation only
    removes cost, and `transition` on `d` then behaves as the standard
    says. Not here: it does not make the bend (the item's own finding),
    it shares no code with the skinned pipeline, and it lives in the
    rendertree's transitions, another area. Rejected "not worth it"
    without a measurement; the new item's first step is the measurement.
22. Chose that the tool reads the atlas map its source names itself,
    whatever form the map has: a frame table file, or a packer map
    (TexturePacker JSON, Starling XML, DragonBones texture JSON), which
    it converts with the mapping functions of `@solidrt/2d/atlas-map`,
    the functions `2d/atlas` runs. A tool sees source files, not what
    the stage made of them, so a map bound to `2d/atlas`
    (`assets/hero.xml`) reaches this tool as XML. Rejected limiting the
    map to a frame table file: the app would convert the map by hand
    and keep the table as a second source, which drifts from the map,
    the thing the stage exists to stop ("Keep the runtime small: convert
    outside it": the app names the source file and runs no step).
    Rejected a chain (`then` after `2d/atlas`): the skeleton is the
    source here, and the map is one of several files it names. The
    reading of a map's text (which form it is, the JSON parse, bun's XML
    parser and the walk of its nodes) is today private to
    `packages/2d/tools/atlas.ts`; it moves to one module both tools
    import, `packages/2d/src/atlas-map-read.ts` (bun only, in no package
    entry, not in `tools/`, where every `.ts` is a tool). DragonBones'
    texture JSON is a packer map like the other two, so its mapping is a
    third function of `atlas-map.ts` (`dragonBonesFrames`) and
    `2d/atlas` converts it too: one reader of maps. The tool reports the
    map as an `input` and not as `consumed`, so the app's table and
    sheets keep shipping. Its option `spreadPivots` is `2d/atlas`'s,
    with the same meaning, so the anchors the bake reads are the ones
    the app's table has.
23. Chose no authored `skew`, on a bone or a group (the question
    [2d-group-axis-scale](2d-group-axis-scale.md) leaves to this item):
    the bake refuses a bone with shear (decision 18), so nothing would
    write it. A shear that the hierarchy gives (a turned bone under a
    per-axis scale) needs no option: the palette rows are full matrices,
    and a plain sprite on such a bone draws by the pose record's skew.
24. Chose that the skinned vertex stage is a node-layer stage: it reads
    the seven-float pose record and takes its axes from the pose source
    of 2d-group-axis-scale, so a skeleton under a sheared ancestor draws
    sheared; 12 active vertex attributes of the 16 GLES 3.0 guarantees
    before a material's own; past 16 the layer refuses the material. Rejected
    a stage of its own with a rotation and two scales: it would draw a
    rectangle where the sprites beside it draw a parallelogram.
25. Chose to test the stand-in's pixels in a GL test
    (`alloy/tests/stand_in.rs`) and its order logic in the lib test, as
    alloy's test rule has it.

## Decisions that need the maintainer

1. **Draw order: the stand-in primitive.** `createViews` in
   `packages/2d/src/views.ts` draws a layer as one instanced entry per
   view, and the core orders and culls its records
   (`alloy/src/context/draw_list.rs`). A skeleton is a different
   pipeline, so today it could only draw under or over that whole entry.
   Scenario: a layer with `orderBy: "y"`, a tree sprite, a rigged
   character and a fence sprite; the character must draw between the
   two, and change places when it walks. The plan adds a generic option
   to `flux:gpu` `addDraw`, `standIn: { draw, record }` (decision 8),
   and an instance-offset draw to alloy. It is a new public name in
   `flux:gpu` and a new behaviour of ordered entries. Recommendation:
   build it. The cost is 2 more draw calls per visible skeleton per
   view. The alternative is entry-level order, which is smaller and
   wrong for every top-down scene.
2. **Public names.** The item gives none. Recommendation: type
   `Skeleton`, `SkeletonData`; `loadSkeleton`, `decodeSkeleton`,
   `encodeSkeleton`, `addSkeleton`, `setSkeleton`, `setSlot`,
   `createMixer`; component `<Skeleton>`; file extension `.sol2s`; tool
   `sol tool 2d/skeleton` with the options `rate`, `spreadPivots`,
   `maxBytes`, `maxMapBytes`; source suffix `.skeleton.json` for our own
   format; the build-time entry `@solidrt/2d/skeleton-source` (the
   readers, parsed input, no file access: the twin of
   `@solidrt/2d/atlas-map`, which the maintainer approved in wave 1);
   `dragonBonesFrames` in `@solidrt/2d/atlas-map`. The exact shapes are
   in Design.
3. **The mixer moves to core.** `createMixer` lives in
   `packages/3d/src/mixer.ts` and is typed over `Model`, `SceneNode` and
   `Scene`. 2d needs the same play, crossfade, layer and marker policy.
   Recommendation: the engine and the clip types move to
   `packages/core/src/mixer.ts`, exported from `@solidrt/core` as
   `createClipMixer` over a small subject interface; 3d's `createMixer`
   keeps its surface and its tests unchanged; 2d's `createMixer(skeleton)`
   returns the same `Mixer` type without `rootMotion`, `rootHeight` and
   `bindCurve` (the core's root motion reports a yaw about an up axis,
   which is not a 2d turn). This adds public exports to core, and it
   renames four exported types of `@solidrt/3d`: `ModelClip`,
   `ModelChannel`, `ModelMarker` and `ModelCurve` become core's `Clip`,
   `ClipChannel`, `ClipMarker` and `ClipCurve` (3d's `Marker` alias
   goes; `ModelData.clips` is `Clip[]`). The other choice keeps the 3d
   names as aliases: two names for one type, which the glTF item ruled
   out for its own move. No other item of this wave needs the move, so
   it is this lane's first commit, not a base commit of the wave.
4. **Spine exports: a new dependency, or none.** I read both licences on
   2026-12-21. The Spine Runtimes License Agreement (last updated
   2026-11-14) lets anyone integrate the runtimes into software provided
   that each user of that software has their own Spine Editor licence,
   the software does not replace the editor, and the licence text ships
   with it. The Spine Editor License Agreement (last updated 2026-12-11)
   says nothing about the export format or about other software that
   reads it; its only reverse-engineering clause is about the editor.
   The format is documented in public. So there are three ways:
   (a) the official `@esotericsoftware/spine-core` (4.3.15 on npm,
   licence field `LicenseRef-LICENSE`, maintained by Esoteric) as an
   optional peer of the tool that the developer installs, never bundled
   by us and never in the runtime; the tool then samples the posed
   skeleton, so IK and the other constraints bake exactly; (b) a reader
   of our own written from the public format page only, limited to bones,
   slots, region and mesh parts, skins and their keys; (c) no Spine
   input. Recommendation: (a). It is inside the licensor's stated terms,
   it is the proven package, and whoever holds a Spine export has an
   editor licence in the team already; the tool prints the licence
   condition when it reads a Spine file. (b) carries a risk only the
   maintainer can weigh: a reader written by an agent cannot prove it is
   not derived from the runtimes' source. The plan goes ahead with our
   own format and DragonBones, with the Spine input as one more reader
   module when the answer is (a) or (b). I am not a lawyer; this is a
   reading of the texts, not advice.

## Design

### Placement

| New thing | Where | Placement answer |
|---|---|---|
| Instance-offset draw, stand-in entries | `alloy/src/gpu/`, `alloy/src/context/`, `alloy/src/gl/pass.rs`, `alloy/src/raster/` | question 3: the scene's rendering, facts and execution |
| `standIn` marshalling | `flux/src/alloy_plugins/` (the gpu plugin), `packages/flux-types/gui/gpu.d.ts` | question 1: value conversion only |
| Clip types, mixer engine | `packages/core/src/mixer.ts`, `packages/core/src/clip.ts` | shared by 2d and 3d: core |
| Skin GLSL | `packages/core/src/shaders.ts` (beside `SCREEN_SIZE_GLSL`; `gpu.ts` exports it on) | shared by 2d and 3d: core |
| Reading a map's text | `packages/2d/src/atlas-map-read.ts` (bun only, no package entry), `dragonBonesFrames` in `src/atlas-map.ts` | one reader of maps for `2d/atlas` and `2d/skeleton` |
| Container, runtime, component | `packages/2d/src/skeleton-file.ts`, `skeleton.ts`, `components/skeleton.tsx` | 2d package |
| Bake tool and readers | `packages/2d/tools/skeleton.ts`, `skeleton.tool.json`; `packages/2d/src/skeleton-source.ts` (pure; the entry `@solidrt/2d/skeleton-source`, reached from no runtime entry) | build time, 2d package |

Nothing in alloy or flux names a bone, a slot or a skeleton.

### The stand-in entry (alloy, flux:gpu)

```ts
// flux:gpu, addDraw options
standIn?: { draw: DrawId; record: number }
```

- The entry draws in place of record `record` of entry `draw` on the
  same target. The host skips its own vertices for that record. The
  stand-in draws where the record sits in the host's order (slot order,
  key order, a culled list), once, with the host's instance-step buffers
  bound at that record and an instance count of 1.
- It draws only when the host draws that record: a record the host's
  view culls, or past the host's instance count, draws nothing.
- Its pipeline declares the same instance-step layouts at the same
  buffer indices as the host's pipeline; its own `buffers` hold the
  vertex-step ones. A mismatch, a record that is negative, a host that
  is itself a stand-in, or a second stand-in on one record throws and
  names the problem.
- It has its own params, textures and vertex or index range, and the
  usual update verbs. It is not part of `setDrawOrder`'s permutation.
  Removing it gives the record back to the host. Removing the host
  removes its stand-ins.
- A write to a stand-in (params, range, a texture it samples) dirties
  the host record's box on the target, as a write to the record does
  (D8 of okf/design/draw-order-and-culling.md).

Mechanism. The UI side keeps, per host, the stand-ins by record. At each
rebuild or patch of the host's draw list it finds the list positions of
those records (for a host without a list, the position is the record
index) and sends them with the host's range as sorted breaks. The raster
thread draws the host as segments between the breaks, and each stand-in
at its break. A segment and a stand-in bind the instance-step attributes
at `position * stride` by attribute offset, with first vertex 0 and no
base instance. A host with no stand-in takes the path it takes today,
bit for bit.

Driver entries of okf/notes/gpu-driver-faults.md that apply:

- Open check "A draw from a nonzero first vertex, on Adreno" and skia
  `fDrawArraysBaseVertexIsBroken`: segments and stand-ins always draw
  from vertex 0 and index offset 0.
- angle `disableBaseInstanceVertex` (Mali Valhall) and skia
  `fBaseVertexBaseInstanceSupport`: no base-instance call; the offset is
  in the attribute pointers.
- angle `shiftInstancedArrayDataWithOffset` (Apple, Intel): same rule.
- skia `fAvoidLargeIndexBufferDraws` (all Adreno): `uint16` indices, one
  small index buffer per skeleton asset.
- chromium 320 and angle `removeDynamicIndexingOfSwizzledVector`: the
  vertex stage picks a component of a fetched texel with a mask and
  `dot`, never by a dynamic index.
- Our find "a frame that leaves the multisampled window's framebuffer
  for a layer" (Adreno 610): no new target and no new pass; the stand-in
  draws inside the layer's existing pass.
- Our find "attribute reflection lists two nameless attributes" for
  `gl_VertexID`: the skinned stage does not read `gl_VertexID`.
- The vertex-stage `texelFetch` of an rgba32f palette and the integer
  joint input are the 3d skinned path's, already shipped.

### The file (`.sol2s`)

`"SOLK" u32 | version u32 | jsonLength u32 | json (padded to 4) | payload`,
little-endian, every block 4-aligned (the `.sol3m` framing;
`packages/3d/src/model-file.ts`). The header holds:

- `pages`: the atlas page names, in the order `addSkeleton` takes them.
- `bones`: name, parent index, rest x, y, rotation, scale x, scale y;
  the inverse binds as one block (16 floats per bone).
- `slots`: name, bone, the attachment names of the slot, the rest
  attachment, the rest tint, the blend (normal or additive).
- `skins`: name, and per slot and attachment name the index range of
  its part (first index, count).
- `vertices`: one block, 60 bytes per vertex: `aPos` float32x2 (skeleton
  pixels, bind pose), `aUv` float32x2, `aFrame` float32x4 (the part's
  rect on its page, for the fragment stage's clamp), `aJoints` uint8x4,
  `aWeights` float32x4, `aPart` uint16x4 (slot row, visibility texel,
  visibility component, page).
- `indices`: one `uint16` block.
- `order`: the rest slot order.
- `clips`: name, duration, the channels in the core's `createClip`
  packing (bones first, then slot nodes, in the joint table's order),
  the markers (draw-order keys as markers named by a reserved prefix,
  with the order as data).
- `bounds`: `[minX, minY, maxX, maxY]` over the rest pose and every
  clip, in skeleton pixels.

`decodeSkeleton` treats the file as outside data: it checks the magic and
the version, every block range against the payload, and the counts
against named limits (`MAX_BONES` 256, `MAX_VERTICES` 65535, and limits
on slots, attachment names per slot, skins, clips and keys). A failure
is an error that names the field, never a panic and never an
allocation sized by an unchecked count.

### Runtime API (`@solidrt/2d`)

```ts
export type SkeletonData = { /* decoded, plain data; no GPU resources */
  pages: string[]
  bones: SkeletonBone[]                      // { name, parent, x, y, rotation, scaleX, scaleY }
  inverseBinds: Float32Array                 // a view onto the file
  slots: SkeletonSlot[]                      // { name, bone, attachments, rest, tint, blend }
  skins: SkeletonSkin[]                      // { name, parts: SkeletonPart[] }
  vertices: Uint8Array                       // SKELETON_VERTEX_LAYOUT, a view onto the file
  indices: Uint16Array
  order: number[]
  clips: Clip[]                              // core's clip type
  bounds: [number, number, number, number]
}
export function decodeSkeleton(bytes: Uint8Array): SkeletonData
export function encodeSkeleton(data: SkeletonData): Uint8Array
export type LoadSkeletonOptions = { maxBytes?: number }   // default MAX_SKELETON_FILE_BYTES
export function loadSkeleton(path: string, opts?: LoadSkeletonOptions): Promise<SkeletonData>

export type SkeletonOptions = GroupOptions & {
  /** A skin of the data; default its first. */
  skin?: string
  tint?: [number, number, number, number]
  renderOrder?: number
  /** Replaces the baked bound (skeleton pixels). */
  bounds?: [number, number, number, number] | null
}
export type AddSkeletonOptions = SkeletonOptions & {
  /** One atlas per page of the data, in its order; each must be one of
   * the layer's atlases. */
  pages: Atlas[]
  parent?: SpriteGroup | null
}
export type SkeletonHandle = {
  readonly layer: SpriteLayer | null
  readonly data: SkeletonData
  /** The placement: setGroup, setTransition, setParent, destroy and the
   * pointer handlers work on it as on any group. */
  readonly group: SpriteGroup
  /** The bones by name, each a group under `group`. */
  readonly bones: Readonly<Record<string, SpriteGroup>>
  readonly skin: string
}
export function addSkeleton(layer: SpriteLayer, data: SkeletonData, opts: AddSkeletonOptions): SkeletonHandle
export function setSkeleton(skeleton: SkeletonHandle, opts: SkeletonOptions): void
export function setSlot(skeleton: SkeletonHandle, slot: string, opts: { attachment?: string | null; tint?: [number, number, number, number] }): void
export function createMixer(skeleton: SkeletonHandle, opts?: ClipMixerOptions): ClipMixer  // core's types
// destroy(target) takes a SkeletonHandle too.
```

`<Skeleton data pages skin tint renderOrder x y rotation scale visible
ref .../>` is the component face, with the pointer props of `<Group>`.

`addSkeleton` on a record layer throws: a record layer has no nodes.
`scale` on the skeleton and on a bone takes the form
[2d-group-axis-scale](2d-group-axis-scale.md) decides.

### Runtime mechanism

`addSkeleton`:

1. Makes the group (the placement). Under it: one group per bone at its
   rest pose (`setRest` declared), and one plain arena node per slot
   whose weights register holds `[r, g, b, a, vis0, vis1, ...]`.
2. Creates the palette texture and binds each bone with
   `bindTextureSlot(bone.node, palette, row, inverseBind, group.node)`.
   Creates the slot texture and binds each slot node with
   `bindWeightsSlot`.
3. Adds the place sprite under the group at its origin, sized to the
   bound, anchored at the origin's place in the bound (the anchor of
   [texture-anchor-and-frame-pivot](../done/texture-anchor-and-frame-pivot.md)),
   with the tint and the render order. It is an ordinary slot of the
   layer.
4. Uploads the vertex buffer once per `SkeletonData` per layer (shared
   by its instances, refcounted) and builds the instance's index buffer
   from the skin and the rest order.
5. Tells the layer's views: each view, present or later, adds one
   stand-in entry `{ draw: the view's sprite entry, record: the place
   sprite's slot }` with the skinned pipeline, the vertex and index
   buffers, the textures `uBones` and `uSlots`, and the param
   `uBoundSize`.

The skinned vertex stage is a node-layer stage: it prepends
`spritePoseSource(true)` of [2d-group-axis-scale](2d-group-axis-scale.md)
and reads the host's records (the seven-float pose record `iPos`, `iRot`,
`iScale`, `iSkewSide`; of the 20-float sprite record `iTint` and
`iScreenPx`; the material's forwarded attributes) and its own vertex.
It does not read `iBox`: the origin's place in the bound is in the
vertices. Its active attributes are 6 of the host's and 6 of its own
(`aPos`, `aUv`, `aFrame`, `aJoints`, `aWeights`, `aPart`): 12 of the 16
GLES 3.0 guarantees, before a material's own instance attributes; the
layer's own sprite stage reads no fewer, so a material past 16 is
refused when the layer is made (Decided during the wave). It leaves early at `SPRITE_NOWHERE` for a zero size (a
hidden skeleton on a layer that does not cull) and for a part whose
visibility is under `PART_VISIBLE_MIN` (0.5). Else: the blend of the
bone rows gives the position in the group's frame; divided by
`uBoundSize` and multiplied by `iScale` (the group's world scale times
the bound, mirror included) it enters `SPRITE_VERTEX_BODY`, so the camera
mapping, and the shear of a skeleton under a per-axis ancestor
(`spriteAxes`), are the sprites' own. It writes `vUv`, `vFrame`, the atlas index
and `vTint` (the record's tint times the slot's). The pipeline does not
cull faces, so a mirrored group draws.

A pose write to a bone, a clip, a transition and a parent move all end
in the same flush: the palette uploads once, the place sprite's record
publishes, and the frame draws them together.

`setSkeleton({ skin })` and a draw-order marker rebuild the index buffer
and write it once. The order rule: the last draw-order marker of the
heaviest player on the base layer holds; `play` starts from the rest
order.

`destroy` removes the stand-ins, the textures, the index buffer, the
slot nodes and the group subtree, and releases the vertex buffer.

### The mixer in core

`packages/core/src/clip.ts` takes `Clip`, `ClipChannel`, `ClipMarker`,
`ClipCurve` and the pure sampling of `packages/3d/src/clip.ts`;
`packages/core/src/mixer.ts` takes the engine as
`createClipMixer(subject, opts)`, where the subject gives the clock
node, the joint table (live node ids or null), the names, the clips and
enter and leave hooks. The four clip types leave
`packages/3d/src/model-types.ts` (where the glTF item put them) and 3d
imports core's names everywhere it used its own (`model-types.ts`,
`model-data.ts`, `model-file.ts`, `model.ts`, `gltf.ts`, `ik.ts`,
`clip.ts`, `mixer.ts`, `index.ts`); `channelElements` and
`sampleChannel` move with the sampling and 3d's index stops exporting
them. 3d's `createMixer` adds root motion and `bindCurve`. 2d's `createMixer` builds the subject from the skeleton:
the joint table is the bones then the slot nodes, the clock is the
group's node.

### The bake tool

`sol tool 2d/skeleton <source> [-o <out.sol2s>] [--rate <n>]
[--spread-pivots] [--max-bytes <n>] [--max-map-bytes <n>]`, under bun
(`/// <reference types="@solidrt/cli/tool-env" />`; no node declaration
of 2d's own). `skeleton.tool.json` is `{ "convert": 1, "writes":
"sol2s", "sources": ["**/*.skeleton.json"] }`.

It checks the source by content: our JSON (a `format` field), a Spine
export when question 4 allows; anything else, a DragonBones export
included, is an error that says the tool reads our format (see "Decided
during the wave"). It reads the atlas map the source names, by decision
22: a `FrameTable` file (the entries with flat `anchorX`, `anchorY` and
`trim`, each checked), or a packer map through `atlas-map-read.ts` and
the mapping functions. A trimmed atlas region is resolved here, into the
vertices, at no runtime cost; a rotated region is refused by the map
readers, as `2d/atlas` refuses it (Findings).

In the `--convert` form its options are `rate`, `spreadPivots`,
`maxBytes` (the source, `MAX_SOURCE_BYTES`) and `maxMapBytes` (each
map, `MAX_MAP_BYTES` as in `2d/atlas`), checked with
`checkConvertOptions` and read with `finiteNumberOption`,
`booleanOption` and `positiveIntegerOption`; the hand-run flags go
through `countFlag`; every file is bounded with `checkSourceSize` on
its stat and on the bytes read; messages quote outside values with
`show` or `cut`. A map path that leaves the project is an error. Its
result lists the map (and nothing else: it reads no page image) in
`inputs` and nothing in `consumed`, so the app's table and sheets keep
shipping, and a change to the map converts the skeleton again. The app
names `assets/hero.skeleton.json` and receives the `.sol2s` bytes.

Our source format, in short: `atlas` (the map's path from the project
root), `bones` (name, parent, x, y, rotation,
scale), `slots` (name, bone, parts), a part as `{ frame, x?, y?,
rotation?, scale? }` (rigid; with no offset the frame's anchor,
`anchorX`/`anchorY` of its `FrameEntry`, sits on the bone), as `{ frame, vertices, uvs, triangles, weights }` (a mesh),
or as `{ frame, bend: { from, to, segments, blend } }`: a strip over the
frame, cut in `segments` along the line between two bones, the weights
going from one bone to the other across `blend` (a fraction of that
line) around the joint. The bend part is how a limb from a sprite pack
bends without an art tool. `skins`, `clips` (keys per bone and slot,
linear or step) and `order` keys complete it. The format is documented
in `packages/2d/agents/skeletons.md`.

The tool converts y-up sources to the layer's y-down frame, makes
relative keys absolute, resamples by decision 19, computes the bound,
and stops with an error by decision 18.

### Files

- alloy: `gpu/spec.rs`, `gpu/draw_list.rs`, `context/draw_list.rs`,
  `context/order.rs`, `context/target.rs`, `raster/cmd.rs` and
  `raster/targets.rs` (the range command), `gl/pass.rs`; the pure tests
  in `alloy/src/tests/gpu_order.rs` and the GL test
  `alloy/tests/stand_in.rs` (a `[[test]]` with `harness = false`, as
  alloy's GL tests are). Not `gl/timing.rs`, `gl/draw.rs` or
  `raster/frame.rs`, which the gpu-timing lane changes.
- flux: the gpu plugin under `flux/src/alloy_plugins/`;
  `packages/flux-types/gui/gpu.d.ts`.
- core: `src/clip.ts`, `src/mixer.ts`, `src/shaders.ts`, `src/index.ts`,
  the core AGENTS index.
- 3d: `src/mixer.ts`, `src/clip.ts`, `src/glsl.ts`, `src/model-types.ts`
  and the importers of the clip types, `src/index.ts`,
  `agents/animation.md`, `AGENTS.md`.
- 2d: `src/skeleton-file.ts`, `src/skeleton.ts`, `src/skeleton-source.ts`,
  `src/glsl.ts`, `src/material.ts` (`skinVertex`), `src/views.ts` (the
  stand-in fan-out), `src/layer.ts` (`destroy`), `src/index.ts`,
  `src/components/skeleton.tsx`, `tools/skeleton.ts`,
  `tools/skeleton.tool.json`, `src/atlas-map-read.ts`, `src/atlas-map.ts`
  (`dragonBonesFrames`), `tools/atlas.ts` (over the shared reader),
  `package.json` (`"./skeleton-source"`),
  `examples/skeleton.tsx` with an asset drawn for it, `AGENTS.md`,
  `agents/skeletons.md`.
- docs: the 2d pages under `docs/` and the tool's line in
  `docs/guides/assets.md` (Simplified Technical English).
- okf: `design/draw-order-and-culling.md` (the stand-in),
  `notes/gpu-driver-faults.md` (what the device run finds).

## Overlap with the wave

Agreed in the wave's plan review (2026-12-23). Wave 1 landed what this
plan builds on: the anchor and the frame table
([texture-anchor-and-frame-pivot](../done/texture-anchor-and-frame-pivot.md):
`FrameEntry`/`FrameTable` with flat `anchorX`, `anchorY`, `trim`;
`orderBy: "y"` sorts by the anchor point's y, so a skeleton and an
anchored sprite both sort by their feet), the tool contract
([asset-build-stage](../done/asset-build-stage.md): `inputs` and
`consumed`, tools found upward from the project, so `2d/skeleton` binds
in `packages/2d` and in its demos project), the atlas converter and its
build-time entry ([2d-atlas-map-import](../done/2d-atlas-map-import.md)),
and the clip types in `packages/3d/src/model-types.ts`
([3d-gltf-parse-out-of-runtime](../done/3d-gltf-parse-out-of-runtime.md)).

- [2d-group-axis-scale](2d-group-axis-scale.md): owns the scale form of
  groups, the seven-float pose record, `iSkewSide` and `spritePoseSource`. A
  skeleton and its bones are groups, so they take that form; a mirrored
  group mirrors a skeleton with no code here. This lane rebases onto
  the sprites lane after that item and adds a mirror case and a shear
  case to its tests. Both edit `packages/2d/src/layer.ts`, `glsl.ts`
  and `material.ts`.
- [2d-hull-mesh-bake](2d-hull-mesh-bake.md): no shared code. Both add a
  line to `exports` in `packages/2d/package.json`, a tool, and text in
  `packages/2d/AGENTS.md` and `docs/guides/assets.md`; that item first.
  Its chain (`then`) is not used here (decision 22).
- [3d-billboard-bound-in-core](3d-billboard-bound-in-core.md): it edits
  `mesh.ts`, `node.ts`, `scene.ts` and `material.ts` of `packages/3d`;
  this item `mixer.ts`, `clip.ts`, `glsl.ts`, `model-types.ts` and the
  importers of the clip types. No shared file. The skeleton's bound is
  a box (`setBounds`).
- The mixer move is this lane's first commit. No other item of the wave
  reads the mixer or the clip types, so it is not a base commit.
- [desktop-gpu-frame-time-includes-buffer-wait](desktop-gpu-frame-time-includes-buffer-wait.md):
  the stand-in draws inside the layer's existing pass and adds no timer
  span; this item does not touch `gl/timing.rs`, the window route of
  `gl/draw.rs` or `raster/frame.rs`. The desktop numbers below read the
  GPU frame time that item corrects: both sides on one build of it.
- [subprocess-process-group](subprocess-process-group.md): the tool is
  started by the stage's one `runTool`; nothing here.
- Outside the wave: `lane/tap-aim` (uncommitted in its worktree) edits
  `packages/core/AGENTS.md`, where this item adds the mixer's line.

## Tests

- alloy, `cargo test -p alloy --lib gpu_order` (the feature flags of the
  alloy tests are to be confirmed against CI): stand-in positions under
  slot order, a field key and a culled list; a culled record draws no
  stand-in; a patch that moves a record keeps the breaks right; removal
  gives the record back; every validation error.
- alloy, `cargo test -p alloy --test stand_in` (headless GL): a stand-in
  between two overlapping records reads back in its place; a host with
  no stand-in draws the same pixels as before.
- flux, `cargo test -p flux --lib --features gui`: the option's
  marshalling and its errors.
- 3d, `bun run sol test packages/3d/tests/mixer.test.tsx`: unchanged and
  passing after the move to core.
- 2d, `bun run sol test` on `packages/2d/tests/`:
  - `skeleton-file.test.ts` (flux binary): a round trip, and each
    malformed header and each limit ends in its error.
  - `skeleton-source.test.ts` (flux binary): our format converts to
    the expected bones, parts, weights and keys, and a DragonBones
    export is refused (Decided during the wave); each rejected feature gives its error; the bend strip's
    weights; a rotated and a trimmed region; a source with shear ends
    in its error.
  - `skeleton-tool.test.ts` (flux, through `flux:subprocess`, the shape
    of `atlas-tool.test.ts`): the hand-run form and the `--convert`
    form write the same file; the map as a frame table, a TexturePacker
    JSON map, a Starling XML map and a DragonBones texture JSON give
    the same vertices; the result lists the map in `inputs` and nothing
    in `consumed`; `skeleton.tool.json` passes `toolDeclaration`; a
    source over `maxBytes`, a map over `maxMapBytes`, a map path that
    leaves the project and an unknown option exit 1, name the file and
    write nothing. A guard removes the directory on every outcome.
  - `atlas-map.test.ts` and `atlas-tool.test.ts`: `dragonBonesFrames`,
    and `2d/atlas` unchanged over the shared reader.
  - `skeleton.test.tsx` (dev client, headless): a skeleton of rigid
    parts draws the same picture as the same parts as sprites under
    groups; a bone write and a playing clip show in the same frame; the
    two-bone bend is continuous at 90 degrees (no gap, no overlap seam
    in the snapshot); under `orderBy: "y"` a skeleton draws between two
    sprites and changes place when a native transition moves it, with no
    frame subscription; a skeleton outside the view is not drawn (the
    draw counts of `/gpu`); `setSlot`, a clip's attachment key, a
    crossfade between clips with different attachments (one part shows,
    never two, never none past the midpoint), a skin change and a
    draw-order key; a mirrored group, and a skeleton under a group with
    `scale: [2, 1]` and a turn (sheared: the same pixels as its rigid
    parts as sprites); two views; picking and a tap on
    the group; `destroy` returns the GPU inventory to its start.
  - Fixtures are made for the tests, with neutral names.
- `bun run sol check` at the repo root; `bun scripts/audit.ts` on the
  staged change, after a planted violation shows it can fail.

## Device runs and measurements

Devices: this desktop (NVIDIA, Wayland) and the tablet (SM-T500, Adreno
610, a tiled GPU), release builds. The tablet for about an hour, nobody
needed until the looks at the end. The TV (Mali-T860) for one picture
check if it is free.

- Before and after, sprite layers with no skeleton (the changed draw
  path): the view pass GPU time and the frame CPU time of the 2d sprite
  bench on both devices. They must not move.
- The new pipeline: 1, 20 and 50 skeletons of about 30 bones and 400
  vertices under a playing clip, among 500 sprites under `orderBy: "y"`.
  Read: the view pass GPU time (with the timer attribution probe on the
  tablet), the flush time, `jsMs` with zero frame subscriptions, palette
  uploads per flush (one per moved skeleton), draw calls per view
  (2 per visible skeleton plus 1).
- The same crowd outside the view: what the players and palettes still
  cost. If it is not small, that is animation-core's (3d has the same
  cost) and becomes a backlog item of its own.
- Wrong picture, found by us first: the snapshot of the view node and
  `/texture` of its target against the desktop reference, with the clock
  frozen and stepped; a frame check for black or foreign frames while a
  skeleton crosses the cull edge and while the y-order changes.
- Looks for the maintainer, at the end, on the tablet's glass: the parts
  of a character in their order; a character between two sprites; no
  flicker when it crosses the view edge; the bend smooth.

## Done looks like

- A `.sol2s` baked by `sol tool 2d/skeleton` from our format draws in a
  sprite layer through `addSkeleton` and `<Skeleton>` (DragonBones:
  Decided during the wave).
- Bones are posed by a clip and by `setGroup` on a bone, and both show
  in the same frame. A clip plays with no frame subscription and `jsMs`
  near zero.
- A skeleton sorts, culls and picks as one sprite of its layer, under
  slot order, `"y"` and `"renderOrder"`, in every view.
- A limb made with a `bend` part deforms smoothly between two bones with
  no per-frame JS.
- `createMixer` in 2d returns core's `ClipMixer` and in 3d its `Mixer`,
  which extends `ClipMixer` with root motion and the curve routes, both
  from one engine in core, and a clip has one type name; the 3d mixer
  tests pass.
- A skeleton whose source names a packer map bakes from the map itself,
  and the map keeps shipping as the table `2d/atlas` makes of it.
- The runtime entry of `@solidrt/2d` holds no reader of an outside
  format.
- The tablet run is recorded here with its numbers and its picture
  checks; the tests above exist and pass; the docs, `.d.ts` files and
  AGENTS files are updated; the `d` transition is a backlog item; the
  item is in `okf/done/` and the index is regenerated.

## Steps

1. The lane's first commit: the clip types, the pure sampling and the
   mixer engine move to core under core's names; the skin GLSL moves to
   core's `shaders.ts`; 3d uses them. The 3d mixer tests pass with the
   type names changed and nothing else.
2. alloy: the instance-offset draw in `gl/pass.rs`, with the sprite
   bench before and after.
3. alloy, flux, flux-types: stand-in entries, their breaks from the draw
   lists, their damage, the tests; the design document updated.
4. 2d: `skeleton-file.ts` with its limits and tests.
5. 2d: the skinned stage in `glsl.ts`, `skinVertex` on the material
   class, `addSkeleton` with rigid parts and meshes, the view fan-out,
   `destroy`; the render tests.
6. 2d: slot state, `setSlot`, skins, draw-order markers, `createMixer`;
   their tests.
7. 2d: `atlas-map-read.ts` with `2d/atlas` over it and
   `dragonBonesFrames` (the texture atlas map form); `skeleton-source.ts`
   and the tool for our format and the bend part; `skeleton.tool.json`;
   the reader for Spine exports if question 4 says so.
8. 2d: `<Skeleton>`, the example, `agents/skeletons.md`, AGENTS.md, the
   docs pages.
9. The device run and its record; entries in gpu-driver-faults.md for
   what it finds.
10. The backlog item for the `d` transition; this item to `okf/done/`,
    the index regenerated.

## Decided during the wave

- DragonBones is out of the bake tool, which reads our format only (fix
  round 1, M4). The reader placed a weighted mesh's vertices as if they
  were in the armature frame and bound them to the setup pose; the
  DragonBones runtime (`ObjectDataParser._parseGeometry`, MIT) places
  them through the mesh's `slotPose` and binds each influence through
  its `bonePose`. The public sample exports of the DragonBones project
  (DragonBonesJS demos: `mecha_1002_101d_show`, `mecha_1406`,
  `mecha_1502b`, `mecha_2903`, Egret `Dragon`, Hilo `dragon_boy`,
  `animation_base_test`, Cocos `test` and `you_xin/body`) hold one export
  with weighted meshes (`you_xin/body`), and its `bonePose` differs from
  the setup pose by 14 to 27 px per bone; it also has
  `inheritRotation: false` bones and IK constraints, which the runtime
  does not hold. So no real export the runtime takes verifies the
  weighted path, and the reader goes; the coordinator moves DragonBones
  to the horizon. The DragonBones texture atlas map stays a map form of
  `2d/atlas` and of this tool's map reader.
- Decision 6's "3 texels per bone row" is superseded: the skinned stage
  reads core's shared 4-texel bone row (`SKIN_DECLS`, decision 15), one
  read for 2d and 3d. The device run reads the vertex cost of 16 fetches
  against 12; a planar variant goes in core's shaders.ts only if the
  number asks.
- `uPages` (the layer's atlas index and one over the page's size, per
  page) replaces `uPageAtlas`. The sizes are captured once, at
  `addSkeleton`, from the `pages` atlases.
- A write to a stand-in (its params, its range, its own buffers, a
  texture it samples) damages what a write to its host record damages:
  the record's box in each list that draws it, nothing in a list that
  culls it, the full target only for a host drawn without a list. A pose
  outside the skeleton's `bounds` leaves stale pixels outside that box
  (agents/skeletons.md).
- A stand-in host refuses a vertex stage that reads `gl_InstanceID` and
  an index stream (an indexed or packed instance order): a run restarts
  the instance id at 0, and a stand-in has no place in an index order.
- `destroy` runs a group's owner teardown before its children, so every
  path that ends a skeleton's group (the skeleton, its group, an
  ancestor, the layer; snapped or not; with an exit declared) frees it
  once. With an exit on the group, the parts vanish at once, as a plain
  group's sprites that declare no exit of their own do.
- The names: core's mixer types are `ClipMixer`, `ClipMixerOptions`,
  `ClipPlayOptions`, `ClipLayerOptions`, `ClipMaskSpec`, `ClipMaskEntry`,
  `ClipBlendKind`, `ClipMarkerEvent` and `ClipAdditiveReferenceSpec`;
  3d's `Mixer`, `MixerOptions` and `MixerPlayOptions` are core's with
  root motion and the curve routes; 2d's `createMixer` returns
  `ClipMixer`. `SKINNED_SPRITE_ATTRIBUTES` is derived from
  `SPRITE_ATTRIBUTES`, `MAX_SKELETON_PAGES` sizes `uPages`,
  `Material.skinnedPipeline` makes the skinned pipeline, and
  `DEFAULT_KEY_RATE` is the bake's resample rate.
- addSkeleton has no attribute budget check of its own: the layer's own
  sprite pipeline reads no fewer attributes than the skinned stage, so a
  material the layer takes fits the stage, and one past 16 is refused
  when the layer is made (`createRenderPipeline`'s device limit). A
  stage that read more than its layer would meet that same refusal when
  `addSkeleton` makes its pipeline; a second check would only repeat it.

## Findings

- The packer map readers refuse a rotated region (`texturePackerFrames`,
  `starlingFrames` and now `dragonBonesFrames` in
  `packages/2d/src/atlas-map.ts`: "is rotated. Export the sheet without
  rotation"), and a frame table has no rotation field. So no rotated
  region reaches the skeleton bake: the bake resolves trims into the
  vertices, and a rotated region ends in the map reader's error, which
  the tool test pins.
- A frame table (FrameEntry) holds no page size, and the tool reads no
  page image, so the bake cannot write normalized UVs: the vertices hold
  page pixels and the skinned stage scales them by the page's size
  (`uPages`, from the Atlas at addSkeleton).
- bun records a workspace package's `peerDependencies` (and
  `optionalPeers`) in `bun.lock`'s workspaces block, so an optional peer
  of `@solidrt/2d` changes the lock file.
