# @solidrt/2d - agent notes

An instanced sprite layer above `@solidrt/core/gpu`: a layer's atlases
bound together, N quads from any of them in ONE draw call, composited into
the app as an ordinary `<texture>`
leaf. The live layer backs every sprite with a SPATIAL ARENA node (never a
rendertree element - `d-texture` sprites are the right tool up to the low
thousands; measured ~0.65us paint and ~15KB memory per NODE, and every
moved node is two setProperty FFI calls per frame). The node makes sprites
citizens of the spatial core: native producers (node transitions, animation
clips, physics) reach them through `sprite.node`, hierarchy recomputes
moved subtrees in Rust, and picking walks the core BVH.

The files in agents/ carry the depth this one leaves out, each topic with
its own traps; read the one that matches the work before starting it:
- agents/materials.md - Sprite materials and their shaders. Read before
  writing or tuning a sprite material.
- agents/records.md - The records layer: JS-owned float records per
  sprite, raw writes and the JS pick walk. Read before choosing
  createRecordLayer over the node-backed layer.
- agents/views.md - Camera control and input bindings, multiple views,
  view culling per cell, and streaming regions. Read before moving the
  camera from input, showing a layer in more than one view, or drawing or
  streaming a large world.
- agents/motion.md - Retargeted (native) motion, frame-rate motion and
  frame animation. Read before animating a sprite.
- agents/text.md - Text runs drawn as sprites. Read before drawing text
  inside a sprite layer.
- agents/tiles.md - The baked tile layer (tiles.ts): chunks, residency,
  cells, views, wrap-around worlds, bulk writes and tinting. Read before
  building a tile map.
- agents/skeletons.md - Skeletal sprites: bones as groups, slots, skins,
  clips through core's mixer, the bake from our format,
  and the one place a skeleton takes in its layer's order. Read before
  drawing a character whose parts bend with its bones.

Contents:

- [The model](#the-model)
  - [Three faces](#three-faces)
  - [A layer renders through its views](#a-layer-renders-through-its-views)
  - [Atlases and frames](#atlases-and-frames)
  - [Pose, sprite and style slots](#pose-sprite-and-style-slots)
  - [Fixed instance slots](#fixed-instance-slots)
  - [Growth](#growth)
  - [Picking](#picking)
  - [Spatial queries](#spatial-queries)
  - [Groups](#groups)
  - [Visibility](#visibility)
  - [Flips](#flips)
  - [Anchors and trims](#anchors-and-trims)
  - [Bringing a sprite pack in](#bringing-a-sprite-pack-in)
  - [Mutations batch to the frame](#mutations-batch-to-the-frame)
  - [Layer space](#layer-space)
  - [The camera](#the-camera)
  - [Layer tint](#layer-tint)
  - [Pure pieces](#pure-pieces)
- [Components](#components)
  - [Component props](#component-props)
  - [SpriteLayer and useSpriteLayer](#spritelayer-and-usespritelayer)
  - [Pointer events](#pointer-events)
- [Traps](#traps)
  - [Atlases and sampling](#atlases-and-sampling)
  - [Slots, capacity and order](#slots-capacity-and-order)
  - [Nodes, transitions and queries](#nodes-transitions-and-queries)

## The model

### Three faces

THREE faces, layered: the node-backed live layer (layer.ts:
`createSpriteLayer`/`addSprite`/`setSprite` plus `addGroup`/`setGroup`,
and one verb per act over sprites and groups alike: `destroy`,
`setParent`, `setTransition`, `setTimeScale` - plain objects, no
signals, usable without components), the records layer (records.ts:
`createRecordLayer` - the raw escape hatch, agents/records.md), and the
component face (components/:
`SpriteLayer`/`Sprite`/`Group`/`View2d`/`Camera2d` over context).

### A layer renders through its views

A layer holds sprites and renders NOTHING by itself: it shows through
its VIEWS (`layer.createView({ width, height, camera?, oversample?,
clearColor?, label? })`, `<View2d>`, or the `<SpriteLayer>`'s own leaf,
which is one), each a draw target with a camera, a size and pointer
dispatch of its own - a Unity scene renders only through Cameras, a
Godot World2D only through Viewports, and there is no privileged first
one. The window view, the minimap, two split-screen panes are the same
`ViewHandle`. Details under Views in agents/views.md.

### Atlases and frames

A layer draws from the ATLASES it declares at creation
(`createSpriteLayer([a, b], ...)`, `<SpriteLayer atlases={[a, b]}>`, the
record and tile layers alike): `createAtlas` records, or
`{ texture, width, height }` literals for a render target or a camera
frame, up to `limits.maxTextureUnits` of them (16 on every GLES 3.0
device), of any sizes and sampler states. They bind together as ONE
draw per view - the multi-texture batch of PixiJS and Phaser, where
Unity and Godot break the batch on every texture change - so sprites
from several sheets interleave freely in draw order, key order
included, and a tile world bakes from several tilesets in one pass. A
`Frame` carries its texture (`{ texture, u0, v0, u1, v1 }`, stamped by
`grid`/`namedFrames`/`fullFrame`; PixiJS's Texture, Phaser's Frame,
Unity's Sprite and Godot's AtlasTexture pair the texture with the rect
the same way), the record stores that texture's index in the layer's
list (`layer.atlases`, what a raw record writer stores), and the
fragment SET is GENERATED per layer with one sampler per atlas, the
flat per-instance index picking it (`spriteSource` in `@solidrt/2d/glsl`,
prepended to whatever fragment the layer's material carries):
derivatives are taken from the unclamped uv before the branch and the
tap is `textureGrad`, so mip selection is the quad's own and well
defined inside the branch. A frame
whose texture the layer did not declare THROWS at the write (the
wrong-sheet bug, caught instead of drawn); the frame left out of
`addSprite` is the whole FIRST atlas. An atlas declared `sdf: { range }`
(a sprite font's msdf atlas, or any distance field you upload) is
decoded in its branch instead of sampled as colour: the median of rgb is
the edge, anti-aliased over one screen pixel at whatever zoom, the true
field in alpha grows a per-sprite outline (text runs set it; a colour
atlas ignores the field). Fixed at creation like the list itself.

A sheet of irregular shapes opts into tight geometry with
`createAtlas(image, { mesh: "hull" })`: the atlas keeps a coverage mask
of its texels, every frame `grid`/`namedFrames`/`fullFrame` cut from it
carries `frame.mesh` (the convex hull of its covered texels, simplified
outward to 8 points), and a sprite or record layer declaring such an
atlas is a HULL layer that draws each sprite as its frame's mesh instead
of the whole frame quad - Unity's "Tight" sprite mesh and Paper2D's
"Shrink Wrapped", made when frames are cut and drawn in the layer's one
instanced draw. The picture is the quad's: the vertex stage pushes the
mesh out by the antialiasing margin and the sprite's outline and
mirrors it with the flips, and nothing draws outside the frame. What it
saves is fragments: a quad around an irregular shape shades its
transparent corners, and a fill-bound board of such shapes shades its
screen about twice (measured on an Adreno 610, a board of irregular tiles went
from 25.3 to 18.3 ms of GPU per frame with `unlit()`, 59.5 to 42.0 ms
with a `surface`). A frame without a mesh draws its quad on any layer;
a tile layer bakes quads either way; picking stays the frame rect.

### Pose, sprite and style slots

Node layer ownership split, instance-buffer slots on one pipeline (the
material's; two materials are two layers): slot 0 is the POSE buffer
`[x, y, angle, sx, sy, skew, side]` (`POSE_FLOATS`, 7; the skew is the
shear a per-axis group scale gives a turned sprite, the side what the
screen-size clamp measures) written ONLY by the core (each sprite node's
Pose2D record sink; one coalesced buffer write per flush however many
nodes moved), slot 1 the SPRITE record `[u0, v0, u1, v1, tint rgba,
renderOrder, minScreenPx, maxScreenPx, atlas, outlineWidth, outline
rgba, box]` (`SPRITE_FLOATS`, 21; the box is the anchor, the
trim and the flips composed, see Anchors and trims), JS-owned through the sprite verbs
and published through the zero-copy write lease, and after them the
material's STYLE streams, one per instance buffer it declares (app-owned
per-sprite data, agents/materials.md). NEVER write the pose buffer from JS -
the core's staging mirror owns it and will overwrite.

### Fixed instance slots

Sprites hold FIXED instance slots: draw order is slot order, removal
zeroes the pose (zero scale = nothing drawn) and recycles the slot to
the next add. No painter's-insertion-order guarantee across removals;
opaque-or-transparent pixel art never notices, and a scene that needs a
real draw order says so with `orderBy` ("y" or "renderOrder" - see below).

### Growth

Growth (past `capacity`, doubling): pose sinks move in ONE core
`retargetRecords` call (full republish next flush), style re-uploads,
`setDrawBuffers({ buffers })` swaps both, old buffers destroyed.

### Picking

Picking is the core index: `pick` raycasts [x, y, -1] along +z (exact
rotated-rect via the node's local box) and returns ALL hits topmost
first (highest slot) - the all-hits shape of @solidrt/3d's pick, so
`pick(x, y)[0]` is the topmost; `pickRect` is `overlap` over an
unrotated rect, sprites only (exact for rotated sprites, the marquee),
unordered. Every query passes the core a filter with the layer's root
node (sprites and groups without a parent hang off it), so the arena
being shared with e.g. a 3d scene costs nothing in JS.

The screen-size clamp bends this one way. A sprite with `minScreenPx`
and/or `maxScreenPx` draws its CLAMP SIDE within those VIEW pixels
(scaled uniformly, in the vertex stage over the core-written pose, so
after group scale and mid-transition; core's `screenSizeScale`, the
same function and the same rule as @solidrt/3d's sprite material). The
clamp side is the sprite's own smaller side (`w` or `h`) times the most
its groups stretch it (`spatial.clampSide`, staged in the pose record):
the floor answers the ZOOM, taken as the frame's largest stretch, not a
squash. Under a uniform zoom or group scale that is the smaller drawn
side, so a sprite is held at its floor as you would expect. A group
that scales per axis counts as zoom on its larger axis: under a squash
or a flip (`[1, 1]` to `[-1, 1]`) a floored sprite thins to a line and
reopens and is never grown, and under a stretch its thin side can sit
below the floor (a 10 x 10 sprite under `[4, 1]` at zoom 0.05 with a
floor of 8 draws 8 x 2 px). The sprite's own `w` or `h` going to 0
under a floor still grows it, as it always has. The ceiling measures the
same side. The clamped size differs from
its index column once the zoom carries it past a bound - larger under
a floor, smaller under a ceiling; equal bounds hold a constant screen
size. So `pick(x, y, zoom)` takes the camera zoom the clamps are
measured at (default 1): while no sprite on the layer is clamped it is
the raycast above; once one is, the candidates are the columns
containing the point (the ray) plus, when a floor is on, those within
the widest floor's reach of it (the core's: each floored sprite's node
holds its floor, `spatial.setScreenClamp`, and `spatial.screenReach`
answers the reach from the poses staged at the last flush (the pick
flushes first), through every group's per-axis
scale, mirror and shear and mid-transition, with no JS per sprite; the
box overlap is a SURFACE contact in the core, so a box inside a big
column finds nothing, which is why the ray stays in the union), and
each is tested exactly against its drawn box from the node's world
matrix (`screenSizeScale` over the core's `spatial.clampSide` +
`pointInPlacedBox`: the box about the anchor, scaled about it, through
the matrix's inverse, so any group scale holds). The same reach widens a floored sprite's cull box, so a
view never culls it early. The pointer
walk and `view.pick(x, y)` pass the view camera's zoom; a bare
`layer.pick(x, y)` is the unzoomed world. `pickRect`, overlap, sweep and
the mover stay world-space body queries and never see a clamp. The
record layer's JS walk applies the same scale per record. The pair is
validated against the STORED bounds before any write (a ceiling set
alone may not drop below the floor already there).

### Spatial queries

Spatial queries (`tests/collision.test.tsx` pins the contract): the
3d scene's trio one dimension down, Godot's PhysicsDirectSpaceState2D
and CharacterBody2D in their names. `layer.raycast(x, y, dx, dy,
opts?)` is every shown sprite the ray strikes, nearest first, with
distance, edge point and edge normal; `layer.overlap(volume, opts?)`
every sprite a volume touches with its deepest contact `{ sprite,
point, normal, depth }`, unordered; `layer.sweep(volume, dx, dy,
opts?)` every sprite the moving volume first touches `{ sprite, time,
point, normal }`, earliest first; `layer.moveAndSlide(volume, dx, dy,
opts?)` (and the free `moveAndSlide(layer, ...)` spelling of it, as
@solidrt/3d's) the character mover over them, one core call per body per
frame (the depenetration, slide and floor-snap loop runs in the spatial
core, the same one @solidrt/3d's mover uses), returning `{ motion,
floor, wall, ceiling, hits }` with `up` defaulting to [0, -1] (y-down).
A `Volume` is a `Circle` `{ x, y, radius }`, a `Capsule` `{ ax, ay,
bx, by, radius }` or a `Rect` `{ x, y, width, height, rotation? }`;
`QueryOptions.sprites` is an include-list. Results name sprites, never
node ids, and every query runs the pending batch first, like pick.
The trap behind the design: a sprite is a COLUMN in the index
(`SPRITE_DEPTH` half-depth along z), not a flat quad. Against a flat
triangle the core's contact for a circle whose center lies over the
sprite is the plane normal (z) with depth = radius; against a column
every volume at z = 0 meets only side faces, so contacts, sweeps and
the mover stay in the plane with no 2d narrowphase of their own.

### Groups

Groups (`addGroup`/`<Group>`) are plain arena nodes (x, y, rotation,
scale - a group is a frame, never a sprite size; sprite w/h lives in
the sprite node's scale, which is why sprites cannot parent sprites).
`scale` is a number (both axes) or a pair `[x, y]`, any finite value,
`@solidrt/3d`'s spelling; anything else throws. The group's own
`rotation` applies after its scale. Child sprite pose fields are local
to the group.

Mirror a subtree with `scale: [-1, 1]` (`<Group scale={[-1, 1]}>`): a
character's left half is its right half under one mirrored group. It
draws, picks, collides and culls as the mirror of the same subtree,
and a child's `rotation` runs the other way on screen (it is in the
mirrored frame, as in every engine), which is what the mirrored half of
a rig wants. Text runs under it read backward. A zero on an axis
collapses the subtree (a group scale transition through a mirror passes
it), through any turn of the groups above it: it draws nothing, and
`pick` and `raycast` miss it, but `pickRect`, `overlap`, `sweep` and
`moveAndSlide` still meet each of its sprites as a flat wall along the
collapsed line (the spatial core's one rule: a query that needs a
node's inverse misses a collapsed one, a box's faces still answer the
surface tests). Sprite `flipX`/`flipY` is
something else: a mirror of that one sprite's frame about its anchor,
not of a subtree. A per-axis scale (a squash, `[1.3, 0.8]`) over a
turned child SHEARS it: the core's pose record carries the skew, so it
draws the parallelogram that pick, the queries and culling use. `destroy` on
a group destroys the SUBTREE: child sprites and groups die with it
(re-parent a child out first to keep it), children first so each plays
its own `exit` and the group stays their frame until the last has
settled. One
removal verb for whatever `addSprite`, `addGroup` or `addText` made, the
same word with the same meaning as @solidrt/3d's `destroy`: a sprite
cannot exist outside its layer, so there is no detach here (3d's
`remove`), and a sprite that should come back is hidden (`visible:
false`). `destroy(handle, { snap: true })` frees NOW, playing no
declared exit (the declaration is cleared first, so the core frees at once and
the slot recycles this flush): a region's teardown, a level reset,
anything torn down off screen - Unity's deferred Destroy under an exit
animation is how streamed objects outlive their cell.
A handle's x/y are local to its group; `worldPosition(sprite | group)`
reads the layer-pixel position composed through every enclosing group
from the core's world matrix (@solidrt/3d's worldPosition) - under a
transition the pose of this frame, since native motion steps before the
frame's JS. A re-parent (`setParent(handle, group | null)`; `parent`
in an add bag is where a handle is born, not a move) keeps the LOCAL
fields by default, so the handle moves with the frame change;
`{ keepWorld: true }` keeps the WORLD pose instead (Unity's
SetParent with worldPositionStays), rewriting x, y, rotation and w/h
(a group's scale) in the new frame from the core's world matrices as
the tree stands now - a passenger stepping off a moving platform, a
sprite re-homed out of a leaving region. A handle holds no shear, so
out of a sheared frame it keeps its position, the turn of its x axis
and both axis lengths and drops the shear (Unity's and Three's rule);
a mirror is kept on the y axis, so a group of scale `[-1, 1]` reads
back as `[1, -1]` with half a turn more, the same transform. The kept pose is this frame's:
under a transition in flight the mid-flight pose is kept and the rest
of the motion dropped (its target was spelled in the old frame; the
declaration stays), so write the target again if it still applies.

### Visibility

`visible` (@solidrt/3d's setVisible, in the setSprite/setGroup bag;
default true) is core node visibility: hidden, the pose slot zeroes
(nothing drawn) and pick/pickRect skip the node; a group's flag hides
its WHOLE subtree while each child keeps its own. Handle, slot, style
records and transition state stay, so showing restores the sprite as
it was. Node layer only - on a record sprite it throws (hide those by
zeroing w or h).

### Flips

`flipX`/`flipY` mirror on the UV SIDE: the style/record write swaps
u0/u1 (v0/v1), so w/h stay the drawn size and a scale transition never
sees a flip. They mirror about the sprite's ANCHOR (Anchors and trims):
for a centered sprite (the default) nothing but the picture moves and
picking is unchanged; for an off-center anchor the box mirrors about the
anchor too, as a negative scale would, and picking follows it. The flags
live on the Sprite and re-apply to every later frame write; `getSprite`
returns the frame un-mirrored plus the flags. A raw `records` writer on
a record layer, or on a node layer for a centered, untrimmed sprite,
swaps u0/u1 itself. For an off-center or trimmed node layer sprite that
is not enough - its box must mirror about the anchor too, in the
record's box field the handle keeps a mirror of - so flip it through
setSprite.

### Anchors and trims

A node layer sprite sits on its `x`/`y` by its ANCHOR, a point of its
box as a fraction from the box's left and top edge: `anchorX`/
`anchorY` in the setSprite bag (`number | null`, any finite number, a
point outside the box included), else its frame's (`Frame.anchorX`/
`anchorY`, from a frame table), else the center (0.5). `null` hands an
own anchor back to the frame, so a flipbook of frames with anchors
moves the anchor with the frame; `undefined` keeps it, as every key
does. The frames `grid`, `namedFrames` and `fullFrame` return are
FROZEN (their trims too) and checked once at the slice, so a write of
one skips the field checks; an edit of one throws a TypeError. Derive a
frame with a spread, `{ ...frame, anchorX: 0.5, anchorY: 1 }`: a write
checks a derived frame, or one the app builds itself, field by field
and reads it by value when it runs, so such a frame changed in place
draws the change at its next write. Rotation, the flips and the screen-size clamp all turn and scale
about it, and picking, `pickRect`, the queries, `moveAndSlide` and view
culling all use the anchored box (the node's index box; under a
`maxScreenPx` ceiling, which shrinks the drawn box toward the anchor, the
hull of the box and the anchor point, the same box unless the anchor is
outside it), `orderBy: "y"`
keys on the anchor point (feet anchored at the bottom sort by the
feet). PixiJS's `anchor` with its texture's `defaultAnchor`, Phaser's
`setOrigin`; the y fraction counts from the top in core, 2d and 3d
alike.

A frame a sheet packer cropped carries a TRIM (`Frame.trim`, fractions
of its untrimmed box): the UV rect is the crop and the sprite's `w`/`h`
size the untrimmed box, where the crop draws at its place - Pixi's
`trim` with `orig`, TexturePacker's `spriteSourceSize`. A trimmed
animation keeps one box, one hit box and steady pixels from frame to
frame; `frameSize(frame, atlas)` is the untrimmed size in atlas
pixels. Both come from the frame table `namedFrames(atlas, table)`
takes: `{ name: { x, y, w, h, anchorX?, anchorY?, trim?: { x, y, w, h }
} }` (`FrameEntry`/`FrameTable`, plain JSON - what a packer's map
converts to; `extrudeRects` takes and returns the same table, the
anchors and trims kept). The node layer composes anchor, trim and flips
into the record's box field (`iBox`), which the vertex stage reads
through `spritePlace` (agents/materials.md). Record and tile layers have
neither: `anchorX`/`anchorY` throw on a record layer, and a trimmed
frame throws at the write on a record layer and a tile layer, naming
the node layer. Core's `d-texture` draws only the rect it is given; its
own `anchorX`/`anchorY` are in core's docs/detached.md and the crop
formula in its docs/texture.md.

### Bringing a sprite pack in

A sprite pack ships its sheet with a packer's MAP: TexturePacker JSON
(hash or array form, or the one sheet of the Phaser 3 form; Aseprite
writes the same) or Starling/Sparrow XML (the tool reads XML with bun's
own parser, `Bun.XML`: an XML map needs bun 1.4 or later, a JSON map any
bun). The map's text is UTF-8, or
UTF-16 by its byte order mark; an XML map is read in the encoding its
declaration names (UTF-8, US-ASCII, UTF-16 or ISO-8859-1), any other is
an error, and so are bytes the encoding does not allow. A Starling map
holds only frames: every element in `<TextureAtlas>` is a `<SubTexture>`,
spelled so, with no element inside it; any other element (nested,
prefixed, another case, another name) or text is an error, not a frame
the table drops. Comments and processing instructions are skipped. Every
number is finite (`1e999` is an error), `rotated` is `true` or `false`
(any case; `"1"` is an error), and the paired attributes
(`frameX`/`frameY`, `frameWidth`/`frameHeight`, `pivotX`/`pivotY`) come
both or neither. Spacing around a value is space, tab, CR or LF only
(a no-break space is an error). A name the tool does not know (an
attribute of a frame or of `<TextureAtlas>`, a field of a JSON frame,
of the root or of `meta`) is named in its report; a known name in
another case or with a namespace prefix (`Rotated`, `PivotX`,
`s:rotated`) is an error that names both. A message quotes a name or
value cut and with its control characters escaped, on one line.
The runtime reads no packer format: `sol tool 2d/atlas` converts the map
at build time into the frame table above, each pivot as the frame's
`anchorX`/`anchorY` and each crop as its `trim`.

1. Export the sheet without rotation and one sheet per map: a rotated
   frame and a multipack (a `textures` list of more than one sheet, or
   `related_multi_packs`) are errors that name what to change. A map
   with no frames is an error too.
2. Put the map under `assets/` beside its sheet
   (`assets/sprites/hero.xml`, `assets/sprites/hero.png`) and bind it
   to the tool with a rule in package.json:
   `"solidrt": { "assets": { "files": [{ "match":
   "assets/sprites/*.xml", "tool": "2d/atlas" }] } }`. An `.xml` or `.json` has no tool of its own; only a
   rule binds one. The dev server and the build convert the map and
   serve the table under the map's own path (the asset rules are in
   @solidrt/cli's agents/assets.md).
3. Read it as JSON and name the frames:
   `namedFrames(atlas, await file("assets/sprites/hero.xml").json())`.

The hand-run form is the same conversion without the rule:
`bun run sol tool 2d/atlas hero.xml -o assets/sprites/hero.frames.json`
(default output `<map name>.frames.json` in the current folder), and the
app reads that file. `--spread-pivots` (the rule's option
`"spreadPivots": true`) is Starling's rule for an Adobe Animate export,
which writes the pivot on the first frame of a numbered run
(`walk0001`) only: it copies that pivot to the run's frames that state
none. It is off by default, and the tool prints a hint when a map has
the pattern. It applies to XML maps only: on a JSON map it changes
nothing, and the report says so. `--max-bytes` (`"maxBytes"`) bounds
the map, 16 MiB by default: a positive integer, in decimal digits on
the command line. Names stay as written (`hero.png` stays `hero.png`), in the
map's order, except that names that read as integers (`7`, not `07`)
come first in ascending order: a JS object's key order, in the file and
in namedFrames' result. A name twice is an error in the array form and
in XML; in the hash form JSON.parse keeps the last of two equal keys, so
the tool cannot see it. What the table has no place for
(animations, durations, frame tags, slices, 9-slice borders, polygon
meshes, a `meta.scale` other than 1, the names the tool does not know)
is left out and named in the tool's report. A table read from JSON types its names as `string`:
every name compiles, a typo included (see namedFrames).

Maps that arrive at runtime: the producer converts them, never the app.
A content server runs the tool, or imports the build-time entry
`@solidrt/2d/atlas-map` (`texturePackerFrames(parsedJson)`,
`starlingFrames(rootAttributes, subTextureAttributes)`, parsed input in,
the table and the report's counts out) and serves the table.

### Mutations batch to the frame

Mutations batch: style lease publish + count setDraw + `spatial.flush()`
go out once, in the publish pass of core's `onBeforeRender` ahead of the
frame's paint, so a write made anywhere in the frame's JS (onFrame, an
effect, an onLayout handler) is in that frame's picture, never the next;
a write made outside a frame (an event handler, a timer) publishes at
the microtask. No mutation, no publish, no frame: a static layer costs
zero, the same demand-gate story as the rest of the platform.

### Layer space

Layer space is pixels, top-left origin, y-down - the render tree's frame.
The pipeline's clip space is y-down too (core gpu.ts pixel contract), so
the vertex stage carries NO flip anywhere. Do not add one.

### The camera

The camera (`view.setCamera`/the `camera` prop) is ONE `CameraUpdate`
type across both layer kinds' views: offset, zoom, and rotation about a
pivot (camera.ts documents the semantics and the heading-upward
convention, `rotation = -h - pi/2`). It is a shared-params write on
the view's target (`uCamera` + `uCameraRot`, the rotation in-shader),
one call however many sprites exist; `projectCamera`/`unprojectCamera`
export the world <-> screen mapping as pure functions, and pointer
dispatch undoes the view's camera with the latter, so events arrive in
world (layer) pixels. The camera point is written RELATIVE to the
layer's RENDER ORIGIN, and the pose records are relative to the same
point (flux:spatial setInstanceOrigin): the arena keeps sprite
positions in f64, the pose buffer is f32, so a world ten million
pixels across would step in whole pixels without it. The origin snaps
near the PRIMARY view's camera (the first live view, the one that
declares the key order) on a power-of-two cell of 65536 of its screen
pixels (views.ts); a camera crossing a cell restages the records in one
coalesced write and rewrites every view's camera. One buffer, one
origin: the other views subtract the same point, exact while they stay
within about 10^5 px of it - two views further apart than that over one
layer (a split screen across a continent) want a layer each. The
records layer keeps its origin at zero: its records are the app's,
written as world f32, so it steps past a few million pixels.
Picking itself works in world space, in f64, and never
sees a camera. `view.camera()` reads the camera back (every field
present - the `CameraState` snapshot, @solidrt/3d's scene.camera())
and `view.project(x, y)` / `view.unproject(x, y)` are the two pure
functions over it.

### Layer tint

Layer tint (`setTint(rgba)`/the `tint` option and prop, both layer
kinds): one `uTint` shared-params write multiplied over every sprite's
own tint - day/night, a dimmed parallax plane, a fade-in. Cheap to
animate (no record touches), unlike TileLayer's, which re-renders
resident chunks. The same contract as TileLayer.setTint, so one signal
drives a whole scene across layer kinds. The general form is
`setParams` (agents/materials.md): the tint is the one param every material
takes.

### Pure pieces

frames.ts, sprite-mesh.ts (the coverage mask and the hull meshes,
tests/sprite-mesh.test.ts), extrude.ts (the mip-gutter repack,
tests/extrude.test.ts),
pack.ts (the shelf packer, tests/pack.test.ts), pick.ts, camera.ts,
dispatch.ts, oversample-math.ts, tiles-math.ts (the
tile grid's chunk and slot math, tests/tiles.test.ts) and text-layout.ts
(glyph placement over prepared units, tests/text-layout.test.ts) are pure
(no GPU imports) BY DESIGN so they can be checked headless; keep them
that way. Shader text in a pure module takes the `glsl` tag from
`@solidrt/core/shaders`, which has no GPU import.
atlas-map.ts (the packer maps to the frame table) is pure the
same way and more: it is the build-time entry `@solidrt/2d/atlas-map`,
which no runtime entry imports and which imports nothing but types,
map-text.ts (what counts as spacing in a map; shared with the tool,
build-time only, exported from no entry) and @solidrt/core/convert (how
a message quotes the map's values, cut);
`sol tool 2d/atlas` (tools/atlas.ts, the package's one tool) runs it
under bun, and tests/atlas-map.test.ts loads it on the bare flux binary.

## Components

### Component props

| Component | Props |
|---|---|
| `SpriteLayer` | atlases (Atlas[], the sheets bound as one draw; mount-fixed) or layer (an existing createSpriteLayer handle to adopt: the component shows and populates it, keeps only the view and the leaf as its own and leaves the layer's lifetime to its maker, so `<Sprite>`/`<Text2d>` sit over an imperative layer; the creation props atlases/capacity/material/orderBy/cull then throw), capacity?, material? (the layer's material, `unlit()` default, `unlit({ blend: "add" })` for glows; mount-fixed), cull? (view culling, on by default; { cellSize } sets the cell edge, false turns it off; mount-fixed; View culling in agents/views.md), params? (layer.setParams as a prop, over the material's own; live, merge semantics), tint? ([r,g,b,a] 0..1, over the whole layer in every view), orderBy?, stagger? (ms, the layer root's enter/exit spacing), label?, ref?(layer) - the layer; plus its OWN VIEW, unless `output={false}`: width?, height? (view pixels - both, or neither = FILL: the leaf lays out at 100% of its sized parent and the view follows its box, so view pixels are the leaf's own coordinates; mount-fixed, matching `<Scene>` in @solidrt/3d), clearColor?, camera?, oversample?, oversampleStep? (the auto pick's rounding, default 1/8; 1 for pixel art), maxOversample?, maxPixels? (a cap on the view target's texel count under the auto pick, the budget form of maxOversample: one cost on every display; it can only lower the window's own device pixel count, which always bounds the pick; the same name on `<TileLayer>` and the 3d `<Scene>`), viewRef?(view), output? (a function `(texture, leaf)` composes the leaf from the texture id: `ref={leaf.ref}` makes a fill view follow your leaf, `{...leaf.handlers}` routes sprite events through it scaled to its layout, `leaf.size()` (the target's texels, view pixels times oversample) and `leaf.deviceSize()` are reactive reads a post chain sizes from, applied before the paint - the same contract as the 3d `<Scene>`'s; `events` then throws; `false` = no own view, the layer shows only through `<View2d>` children and the view props throw), events?, pointer? (a createPointerFeed fed from the view's root, what a map over this view binds; `useSpriteLayer().pointer` inside), onPointer{Down,Move,Up}?, onWheel?, onTap? (the view's root: `event.sprite` is the hit sprite or null over empty space) |
| `Sprite` | x, y (the anchor point, the center by default; local to the enclosing `<Group>`), w, h (the untrimmed box), frame?, anchorX?, anchorY? (the anchor, fractions of the box; null follows the frame's; node layer only), flipX?, flipY?, rotation? (radians, clockwise, about the anchor), tint? ([r,g,b,a] 0..1), minScreenPx?, maxScreenPx? (the screen-size clamp on the clamp side - the own smaller side times the most the groups stretch it, so it answers zoom, not a squash - view pixels; 0 = off; equal = constant size), style? (the sprite's style record under the layer's material, one value per component of its first instance buffer; live), visible?, transition?, onPointer{Down,Move,Up,Enter,Leave}?, onWheel?, onTap?, ref? |
| `Group` | x?, y?, rotation? (after scale), scale? (a number or `[x, y]`, scales the subtree; negative mirrors, `[-1, 1]` left to right), visible? (the whole subtree), transition?, onPointer{Down,Move,Up}?, onWheel?, onTap? (bubbled from hit child sprites), ref? |
| `Camera2d` | createCamera2d's options (world?, min/maxZoom?, pivot?, follow?, offset?, panSpeed?, zoomSpeed?, rollSpeed?, damping?, inertia?, x?, y?, zoom?, rotation?), input? (the input map driving its `pan`/`zoom`/`roll` axes; live), actions? (action names per axis when the map's differ), ref? - a `<SpriteLayer>` child driving the nearest view's camera (the `<SpriteLayer>`'s own, or inside a `<View2d>` that view; its `size()` the viewport) from the map, nothing else; read at mount; throws under `output={false}` outside a `<View2d>` |
| `View2d` | a `<SpriteLayer>` child: one more view of the layer from a camera of its own (layer.createView as a component): width?, height? (view pixels, live - both, or neither = FILL exactly as SpriteLayer's own view: the leaf fills its sized parent and the view sizes to that box), camera? (partial CameraUpdate on the view's camera, live; the same state a `<Camera2d>` child writes), oversample?, oversampleStep?, maxOversample?, maxPixels? (the auto-pick, as SpriteLayer's), clearColor?, label? (createView's, fixed), ref?(view), output?(texture, leaf) (as SpriteLayer's; else a built-in `<texture>` leaf at the view size carrying the view's handlers), events?, pointer? (this view's feed, fed from its root), onPointer{Down,Move,Up}?, onWheel?, onTap? (the view's root: `event.sprite` null over empty space); a `<Camera2d>` child drives the VIEW from its map (inside, `useSpriteLayer()` reports the view as `viewport` and the feed as `pointer`); `<Sprite>`/`<Group>` children mount to the layer as outside |
| `Region` | x, y, width, height (the box, in the enclosing `<Group>`'s frame), enter, leave, weight?, priority?, retain?, label? (createRegion's, mount-fixed), load?, build (the content JSX, mounted under the region's content group with the loaded data), unload?, proxy? (JSX under the region's group while not shown), onStateChange?, onError?, ref?(region) - an explicit region (Regions in agents/views.md); move it through `ref` with setGroup on `region.group` |
| `RegionGrid` | cell, origin?, enter?, leave?, bounds?, weight?, limit?, priority?, retain?, label? (createRegionGrid's, mount-fixed), load?, build (per cell, mounted under the cell's content group), unload?, proxy?, onStateChange?, onError?, ref?(grid) - a region grid at the layer root (throws under a `<Group>`) |
| `TileLayer` | tileW, tileH, atlases (Atlas[], the tilesets bound as one bake; mount-fixed) or layer (an existing createTileLayer handle to show again under a camera of its own, a minimap: the component adds a view and its leaf, the layer's lifetime, cells and hooks stay its maker's, so the creation props and onEnter/onLeave throw), frames? (the tileset `setTiles` indices name), chunkClearColor?, material? (the bake's material, `unlit()` default; mount-fixed), params? (layer.setParams as a prop; live, each change re-bakes), chunkTiles?, tint? ([r,g,b,a] 0..1, over the whole layer), bounds?, wrap?, overhang?, enter?, leave?, priority?, retain?, load?, fill?, pool?, maxTexels?, density? (pin the bake density; live), maxDensity?, mipmap? (TileLayerOptions, creation-fixed; with `layer` they are its maker's), onEnter?, onLeave? (the layer's residency hooks), label?, ref?(layer) - the layer; plus its OWN VIEW, exactly `<SpriteLayer>`'s: width?, height? (view pixels - both, or neither = FILL the parent's box; mount-fixed), camera? (TileCamera: x, y, zoom, rotation, pivotX, pivotY; the view's camera and the gate's viewer; live, partial), clearColor? (the ground every chunk draws over), oversample?, oversampleStep?, maxOversample?, maxPixels? (the view's auto pick), viewRef?(view), output?(texture, leaf), events?, pointer?, onPointer{Down,Move,Up}?, onWheel?, onTap? (the view's root, every event over the world: `event.sprite` is always null); a `<Camera2d>` child drives the view |

### SpriteLayer and useSpriteLayer

`SpriteLayer` owns the layer (or adopts an existing one through `layer`,
owning only what follows) and its own view, rendered as the built-in
`<texture>` leaf carrying the view's pointer handlers (opt out with
`events={false}`, which throws at mount together with a `pointer` feed -
the feed would listen at a root no event reaches; the same on `<View2d>`;
compose yourself with `output={(texture, leaf) => ...}`, `ref={leaf.ref}`
on your leaf so a fill view follows it and `{...leaf.handlers}` so sprite
events route through it scaled to its layout, the view's size and
oversample following the ref'd leaf as they follow the built-in one
(components/fill.ts, shared with `<View2d>`, which fills by the same
rule); `output={false}` for no own view at all). `useSpriteLayer()` returns `{ layer, parent,
viewport, pointer, viewportSize }` - the same shape as `useScene()` in
`@solidrt/3d` - where `parent` is the enclosing `<Group>`'s handle (null at the layer
root), so imperative `addSprite(layer, { parent })` mounts where the JSX
sits, `viewport` is the nearest view (the `<SpriteLayer>`'s own, or
inside a `<View2d>` that view), what a `<Camera2d>` drives, and
`pointer` that view's feed (the owner's `pointer` prop, null without
one), and `viewportSize` that view's size in view pixels as a signal
(`viewport.size()` reactive: a fill view's follows its leaf); read under
`output={false}` outside a `<View2d>` `viewport` and `viewportSize`
throw. `events` wires the built-in leaf only and throws with a function
`output`. A FILL-mode
leaf is size-contained (`contain="size"`, the CSS layout prop every
element takes): it adds nothing to its ancestors' sizes, exactly as an
empty `<view>` at 100% would, so a column of header, layer pane
(`flexGrow: 1`) and footer needs no `minHeight={0}`, and a pane with no
definite height does not come out square. The leaf then has no size of
its own at all: a parent with no size leaves it empty, the view is
invisible, and the component warns once with the stack of the component
that built it, naming the fix (a size, or flexGrow in a sized column). A
FILL-mode view is 1x1 until the first layout: `ref` fires at mount,
before it, so `viewport.size()` reads 1x1 there. Sprites added and positioned from
`ref` (the pool, the opening scene) are fine - the first layout resizes
the view before the first paint - but anything that needs the real size
(centering on the view) waits for `onLayout`, or works in a `designSize`
that is known up front. `Sprite` renders
nothing - it allocates a record through context and syncs props into it.
`GroupContext` is `createContext<SpriteGroup | null>(null)` on purpose: an
optional parent needs a non-undefined default, since Solid 2 throws on a
resolved `undefined` even when one was passed as the default.

### Pointer events

Pointer events (dispatch.ts, both layer kinds): the DOM event model one
tree deeper, with the VIEW as the root of the walk. Exact rotated-rect
containment, topmost sprite first; down/move/up/wheel dispatch on the hit
sprite, bubble through its enclosing groups and END AT THE VIEW's
listeners (`view.listen({...})`, the `<SpriteLayer>`/`<View2d>`
`onPointer*/onWheel/onTap` props) - over empty space the walk is the view
alone, with `event.sprite` null. `event.sprite` stays the hit,
`currentTarget` the handle whose handler runs (the view at the end),
`stopPropagation()` stops the walk, and a stopped DOWN claims the whole
press: that pointer's move, up and tap never reach the view either (the
chain still bubbles).
That one rule is how a sprite drags itself under a `<Camera2d>` without
the view panning: stop the down, own the captured moves. Capture is per
pointerId to the press target, the view included (a drag from empty
space keeps delivering to the root as it crosses sprites; a drag from a
sprite keeps naming it with live coordinates). Enter/leave fire on the
sprite alone - a group never receives them - while the root sees every
move, so "hovering empty space" is a root move with `sprite` null. Taps
are synthesized by the dispatch, as DOM click (Unity's click handler
fires for every button; ours, like DOM's, for the primary alone): `onTap`
fires after the up when a PRIMARY-button press (a right click walks its
down and up with `button` 2 but never taps, like core's press; read
`button` on the down to act on it) released on the target it pressed
within core's tap slop (`pastSlop`: `runtimePolicies.touch.tapSlop` for
a finger), was the only pointer down for its whole press (a pinch never
taps), and kept its pointer in core's arena: a press with an `onTap`
listener on its walk claims the pointer on the down as core's
`createTap` does, so
a pan that steals it (a scroller around the view, the camera's
transform, a long-press) drops the tap, and a pending double-tap holds
it (under a camera the transform steals at the 8 pt pan slop, so the
tap ends there). A press with no `onTap` listener when it goes down
claims nothing and never taps, so a view inside a pressable leaves it
its press. `tapCount` counts
repeats within 300 ms and 20 px on the same target (a double tap is
`tapCount === 2`).
Wheel walks like a move with `deltaX/deltaY`. Every event carries
`timeStamp` and `predicted` as the element event has them (time input
with the first; a `predicted` move is one to draw with, not to measure
with - core's AGENTS.md has both), and
`native`, the leaf's element event, for core's recognizers (`createPan`
to drag a sprite with slop, `createTransform` under the camera); a plain
`onPointerMove` also fires on hover, so a sprite drag gates on its own
pressed flag from down to up (`native.button` is set on down/up only).
Root listeners all run, in registration order (the root is the last
stop, nothing is left to claim); a record layer has no groups, so the
chain is the sprite then the root. Event x/y are layer pixels with the
camera undone, null when no point of the leaf is under the pointer (a
press or a leave behind the eye of a `perspective`, or under a scale of 0;
never on a tap or a wheel), so a sprite drag skips such a move. tests/dispatch.test.ts pins the walk, claiming, capture,
hover, wheel and tap rules headless.

## Traps

### Atlases and sampling

- The atlases are NOT owned by the layer: layers come and go, atlases
  usually live app-long. Dispose atlases yourself (or let the reactive
  owner do it - createAtlas registers with the owning scope like every
  core texture).
- `createImage` is the wrong loader for pixel-art atlases: it never forwards
  sampler options, so it is always `filter: "linear"`. `createAtlas` takes
  decoded pixels (`createAtlas(decodeImage(bytes), { filter: "nearest" })`,
  or pixels built in code) and passes the full sampler through (`filter`,
  `wrap`, `mipmap`, `anisotropy`); the record it returns is what `grid`,
  `namedFrames` and `fullFrame` slice, and what a layer's `atlases` list
  holds.
- A frame from a sheet the layer did not declare THROWS at the write
  (addSprite, setSprite, setTile, setTiles, a tile layer's `frames`
  table), naming the layer's atlases: a sprite never silently draws from
  the wrong sheet. The same frames serve every layer that declares their
  atlas (a scene layer and its additive glow layer over the same art).
  Raw record writers store the texture's index in `layer.atlases`.
- The sampler cap: a layer binds at most `limits.maxTextureUnits` atlases
  (16 on every GLES 3.0 device, the whole pass's budget - a layer's
  targets bind nothing else). Past it, pack sheets together; runtime
  images need the packer (okf/backlog/2d-atlas-runtime-packing.md).
- Frames that share an edge do not bleed: the fragment stage clamps every
  sample into its frame, so a sprite at a fractional position (a scrolling
  backdrop, an easing camera) never paints a line of the neighbouring cell,
  and an edge-to-edge sheet needs no gutter and no shaved rect table. A
  `mipmap` atlas is different: its mip texels average across cell edges
  BEFORE sampling, and no UV-side trick undoes that. Extrude the sheet
  before `createAtlas` - `extrudeGrid(image, cols, rows, gutter)` for a
  uniform sheet, `extrudeRects(image, table, gutter)` for a hand-packed
  one: every cell is copied into a gutter of its own replicated edge
  pixels, the result slices with the returned `options`/`table`, and mip
  levels 0 through log2(gutter) sample clean (TexturePacker's "Extrude",
  Unity's "Extrude Edges"). The rules: `gutter` a power of two and every
  cell size a multiple of it, so cell edges land on mip texel edges (the
  calls throw otherwise, naming the fix); the sheet grows by 2 x gutter
  per cell per axis; deeper levels mix again, so size the gutter to the
  smallest scale the sheet is drawn at (gutter 4 covers down to a
  quarter). Load-time CPU work, a few milliseconds for a 1024-square
  sheet.
- `mesh: "hull"` is opt-in for a reason: a material that draws OUTSIDE
  the shape inside its frame (a glow, a bevel, a drop shadow baked or
  computed around the sprite) is cut at the mesh, and a rectangular
  sprite gains nothing while paying four more vertices. Opt in for
  irregular shapes drawn large or in numbers, where fill is the cost.
  The mask is taken at `createAtlas` from alpha; a distance-field sheet
  passes `sdf: { range }` to `createAtlas` so the coverage is the
  field's edge (alpha above zero would cover the whole frame). It is a
  load cost in JS: on an Adreno 610 tablet a 2048-square sheet takes
  about a second for the mask and the upload and another for 256 frames
  of 128 px (a 343 x 281 sheet: 21 ms and 5 ms); cut frames once, not
  per sprite. A hull layer's records are `MESH_FLOATS` (6) floats
  longer (agents/records.md for raw writers), and a custom vertex stage
  places through `spriteCorner` (agents/materials.md).
- The colour contract: tint multiplies the atlas texel as stored -
  premultiplied sRGB, no decode - and the layer tint multiplies over
  that, so a tint of `[0.5, 0.5, 0.5, 1]` halves the ENCODED value (about
  a fifth of the light, not half). Right for an unlit pipeline (the
  texel is the author's colour and comes out as it went in), but it is
  not @solidrt/3d's contract, whose color.ts documents sRGB in, linear
  shading: the same tint triple is a different brightness in the two
  packages, so a palette shared across them needs its own conversion.
- Tint multiplies the sampled texel (`texture * tint`) and the pipeline
  blends with the material's `blend` in record order - "alpha" by
  default, the premultiplied composite; "add" accumulates (glows,
  sparks, light cones: two half-alpha whites make opaque white),
  "multiply" darkens, "none" overwrites. Pipeline state, so it is per
  layer (`material: unlit({ blend: "add" })`) and fixed at creation; an
  additive effect layer draws over the scene layer.
  The atlas is premultiplied because `decodeImage` premultiplies by default;
  an atlas uploaded from straight-alpha pixels (`decodeImage(bytes, { alpha:
  "straight" })` into `createAtlas`) draws color under transparent texels
  as opaque - the classic "keyed-out backdrop becomes a wash" symptom.
- Two samplers, two jobs. The ATLAS sampler (createAtlas `filter`) decides
  whether texels are hard blocks ("nearest", pixel art) or smooth
  ("linear"). A VIEW's target sampler (and the tile view's sampling of
  the chunk bakes) does the composite resample to the box, and stays
  linear: "nearest" there snaps texels to uneven widths at any
  fractional scale (a 3.6x designSize fit draws source pixels 3 or 4
  device pixels wide - shimmer standing still, boil when scrolling).
  Proper resampling at a fractional or HiDPI scale is the `oversample`
  factor: the view renders at n texels per view pixel (a positive
  number; the target is the view size times n, rounded). The components
  pick n every layout from their leaf's on-screen box (which composes
  designSize fits and layout scaling), rounded up to a multiple of
  `oversampleStep`, within a budget of the window's own device pixel
  count. The pick depends on the current box, step and bounds only, with
  no memory of earlier picks; the primitives default to 1 and take
  `{ oversample }` / `setOversample(n)` - with `output` there is no
  built-in leaf, so set it yourself with the exported `fitOversample`
  (its last argument is the step).
- The step is the app's call, never inferred from the atlas. The
  default, an eighth, picks every common display scale exactly (1.25,
  1.5, 1.75, 2.625, 2.75, 3.5): the target is the device pixels and the
  composite is 1:1. Pixel art over a nearest atlas sets
  `oversampleStep={1}` (`fitOversample(..., 1)`): each atlas texel then
  covers a whole number of target texels and stays a square block, and
  the linear composite spreads the fraction over one device pixel at
  block edges. At a fractional step a nearest atlas draws blocks of
  uneven widths, the shimmer this section opened with, and the layer
  warns once in the console ("Uneven pixel art") when a view over an
  atlas created `filter: "nearest"` takes a fractional oversample. The
  warning only reports; the oversample stays as set. An atlas literal
  states `filter` to get the same check. The cost of step 1 on a
  fractional display: a 1.5x panel picks 2 and shades 1.78x the device
  pixels.
- The tile layer's bake has the same pick one level down, always at
  whole numbers (tile edges land on whole texels, and a nearest tileset
  bakes square blocks): its `density` follows the views' oversample
  times zoom, growing at once and shrinking only a quarter under the
  next whole number down (zoom is a live input, and every change
  re-bakes the world), and `maxDensity` is the cap
  that bounds a world's texture memory (resident chunks x n squared; a
  2x display otherwise picks 4x the memory of n = 1, silently). A layer
  whose oversample or density changes more than a few times in a second
  warns in the console (thrash: every change resizes and redraws the
  targets, a tile layer re-bakes every resident chunk) - pin the knob,
  coarsen the step or cap it when an animated transform or camera
  legitimately sweeps the scale. A tile VIEW samples the bake linear, so
  its own `oversampleStep` stays at the default even over a nearest
  tileset. Never fix a shimmer by snapping the fit to an integer: the
  scene should fill its box at any ratio.

### Slots, capacity and order

- `capacity` is a reservation, not a limit, on both layer kinds; reserve
  realistically to skip the growth copies. The pool idiom that fits a
  game: reserve `capacity`, add every sprite at mount with `visible:
  false`, then show/hide - a hidden sprite keeps its slot, so draw order
  stays stable and a spawn is one setSprite, never an add. Keep a free
  list of hidden handles; scanning the pool for one is the cost that
  shows up first at a few hundred entities. On the records layer, do not
  cache `records(layer)` across addSprite - growth replaces the array and
  a hoisted reference becomes a dead copy whose writes publish nothing;
  read it at use time (the top of the frame's step is the place).
- Records layer: record order is draw order: `destroy` shifts every
  later sprite down one slot (copyWithin + index fixup, O(later
  sprites)) and marks the shifted records dirty. The flush publishes the
  DIRTY record range (one buffer write at its byte offset, clipped to
  the live sprites), under `orderBy` and `cull` too - so a moved sprite
  costs its 80 bytes on every layer. The node layer's style publish is
  still the whole-prefix shape (a boolean dirty flag over the high-water
  mark), the one place a range is not yet tracked.
- `orderBy` on BOTH layers: the core sorts each view's draw list by the
  key (gpu `instanceOrder`, a stable radix sort and one gather, no
  per-record JS) on a frame where a record or the view changed. Records
  and slots stay stably addressed; ties keep slot order; `pick()` orders
  its hits by the same key, so the topmost hit is the sprite drawn on
  top. Records layer keys: "y" or a raw
  `{ field, descending? }` offset into the 16-float record. Node layer
  keys: `"y"` - WORLD y from the core-written pose buffer, so sprites
  moved by native transitions (or any core producer) re-sort with zero JS
  per frame - or `"renderOrder"` - the app-owned per-sprite `renderOrder`
  field (style record float 8, default 0; @solidrt/3d's name for the same
  knob), the explicit-layering key for painter-order scenes: raise a
  dragged piece with `setSprite(hit, { renderOrder: ++top })`, back to 0
  to restore. Either way the draw list gathers pose AND style in the one
  order. `renderOrder` on a record-layer
  sprite throws - its 16-float record has no key field.
- The node layer's STYLE slots are not compacted: a removed sprite leaves
  its style floats in place (invisible - the pose is zeroed) until the
  slot recycles. Do not read style truth from the buffer; getSprite reads
  the JS mirror.
- Sprite handles go inert on removal (`sprite.layer === null`); setSprite on
  an inert handle is a silent no-op (matching the throw-in-dev policy would
  mean throwing, but removal racing a queued pointer event is routine, not
  a bug).
- The `<Sprite>` effect syncs ALL seven fields when ANY prop changes (one
  effect, one tuple). Fine at component scale; if a profile ever blames it,
  split the effects before inventing anything cleverer.

### Nodes, transitions and queries

- Node layer: `sprite.node` is public FOR BINDING PRODUCERS, not for
  lifecycle - never destroyNode it yourself (`destroy` owns that), and
  a transform written through flux:spatial directly bypasses the sprite's
  pose mirror, so a later setSprite with the old x wins (its compare sees
  no change to skip, but partial writes compose from the mirror).
- With a transition set, the sprite's fields (and getSprite) read the
  TARGET, not the mid-flight pose - the JS mirror is what setSprite
  composes partial writes from, and targets are the right thing to
  compose. Picking, the pose buffer and `worldPosition` see the actual
  mid-flight pose (what is on screen). Clearing the transition (null) keeps the
  mid-flight pose on the node while the mirror still holds the old
  target: the next setSprite write snaps to whatever it says.
- Node layer picking reads the index as of the last core flush; every
  query runs the layer's pending batch first, so write-then-query in one
  tick is coherent. Producers moving nodes between flushes are one frame
  stale to picking, like every query.
- A sprite is a SOLID to overlap, sweep and moveAndSlide: a volume whose
  center lies inside it is pushed out of the nearest edge (its column
  is deep, so never along z), where a mesh in @solidrt/3d is a surface.
  The push-out depth carries the whole volume clear; a body teleported
  deep into a wide sprite comes out of the nearest side, which may not
  be the side it came from.
- `destroy` plays a declared `exit` unless told
  `{ snap: true }`: a leaving node keeps its slot until the exit
  settles, so a subtree torn down off screen (a region, a level reset)
  without `snap` holds its slots for the exit's duration.
- `keepWorld` keeps THIS frame's pose: a transition in flight is cut
  there (the declaration stays), since its target was spelled in the old
  frame. Re-home at rest where you can, or write the target again.
- The queries are per-body answers - a hit test, a marquee, a blast
  radius, one mover call per character - not a collision broadphase. A
  bullets-vs-crowd test at frame rate is hundreds of core queries per
  frame, and it is simulation logic anyway, which lives in plain
  TypeScript with no layer in sight (core's "keep the simulation out of
  the renderer"): the app's own arrays, a uniform grid over them,
  runnable headless. Tile-layer collision (tiles are baked records, not
  nodes) is a solid-cell grid query of its own, not the sprite index.
