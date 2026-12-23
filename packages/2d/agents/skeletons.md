# Skeletons

Read before drawing a character whose parts bend with a bone hierarchy
(the Spine and DragonBones tier above flipbooks), or before writing a
skeleton source by hand.

## The model

A skeleton is ONE unit of its layer: bones, slots, skins and clips baked
into one `.sol2s` file, added with `addSkeleton(layer, data, { pages })`
or `<Skeleton data pages />`, drawn in every view of the layer.

- Every bone is a `SpriteGroup` (`skeleton.bones.arm`): `setGroup`,
  `setTransition`, `setParent` and `addSprite(layer, { parent: bone })`
  (a held sword, a hat) work on it as on any group.
- `skeleton.group` places the whole character: the group fields
  (`x`, `y`, `rotation`, `scale`, `visible`) of `addSkeleton` and
  `setSkeleton`, its transition, its pointer handlers. A mirrored group
  (`scale: [-1, 1]`) mirrors the character; a per-axis scale over a turn
  shears it, as it shears sprites.
- The skeleton takes one place in the layer's draw order, the place of a
  sprite (an internal place sprite at its origin, sized to its bound):
  slot order, `orderBy: "y"` (by the origin's y, the feet when the origin
  is at the feet) and `"renderOrder"` (`setSkeleton({ renderOrder })`),
  view culling and picking all treat it as one sprite. A pick hits the
  place sprite; its parent is `skeleton.group`, so the group's handlers
  see the events.
- The parts deform on the GPU: linear blend skinning, at most 4 bones per
  vertex, over a palette the spatial core writes at the flush. A clip, a
  bone write, a transition and a parent move all show in the same frame,
  with no JS per frame.
- Slots hold parts; the slot order is the draw order inside the
  character. A slot shows one attachment at a time
  (`setSlot(skeleton, "hand", { attachment: "fist" })`, `null` for none)
  with a tint (`{ tint }`). A skin (`setSkeleton(skeleton, { skin })`)
  swaps the parts of the slots it names.
- Clips play through `createMixer(skeleton)`: core's clip mixer, the one
  @solidrt/3d's createMixer runs on (`play`, `stop`, crossfades, layers,
  masks, sync groups, markers, curves; `ClipMixer` of @solidrt/core,
  which @solidrt/2d re-exports with the other `Clip*` types its API
  names, so an app imports them from either). A mask
  entry is a bone group or a bone or slot name; a bone's subtree takes the
  slots on its bones too. Root motion is 3d's alone.
- The bound (`data.bounds`, [minX, minY, maxX, maxY] in skeleton pixels)
  covers the rest pose and every clip, computed by the bake. It is what
  the skeleton culls and is picked by, and the box a frame of a culled
  layer redraws when the skeleton moves. A pose written outside it (a
  bone thrown far by code) culls early at a view's edge and leaves stale
  pixels outside the box: pass a larger `bounds` to `addSkeleton` or
  `setSkeleton`.

## Loading and the bake

The runtime reads no source format. Name the source under `assets/` and
the asset stage bakes it with `sol tool 2d/skeleton`:

- `assets/hero.skeleton.json` (our format, below) binds to the tool by
  its suffix. The tool reads our format only: an export of another tool
  (DragonBones, Spine) is refused.
- The app loads the baked bytes: `let data = await
  loadSkeleton("assets/hero.skeleton.json")`. A file larger than
  `maxBytes` (default `MAX_SKELETON_FILE_BYTES`, 64 MiB) is refused
  before it is read.
- The bake reads the atlas map the source names, whatever its form: a
  frame table (`2d/atlas`'s output), a TexturePacker JSON map, a Starling
  XML map, a DragonBones texture map. The map keeps shipping as the table
  `2d/atlas` makes of it (bind the map to `2d/atlas` with a rule for the
  sheet the app draws), and a change to the map bakes the skeleton again.
- Options (a project rule's `options`): `rate` (keys per second a curved
  key or a turn of half a turn or more between keys is resampled to,
  default 30), `spreadPivots` (`2d/atlas`'s), `maxBytes` (the source),
  `maxMapBytes` (the map).
- `addSkeleton(layer, data, { pages: [heroAtlas] })`: one atlas per page
  of the data (`data.pages`), each one of the layer's atlases.

What the bake ends in an error for, naming it and where it is: shear,
deform (per-vertex) keys, IK, path and transform constraints, a display
type other than an image or a mesh, a slot blend other than normal and
additive, a colour offset (a second tint), a rotated atlas region (the
map readers refuse it), more than 256 bones or 65535 vertices.

## Our source format

One JSON file, `"format": "solidrt-skeleton"`. Every key below; any other
key is an error. Rotations are radians, clockwise (the layer's y-down
frame); positions are skeleton pixels.

```json
{
  "format": "solidrt-skeleton",
  "version": 1,
  "atlas": "assets/hero.frames.json",
  "bones": [
    { "name": "root" },
    { "name": "upper", "parent": "root", "y": -20 },
    { "name": "lower", "parent": "upper", "y": 12, "rotation": 0.2, "scale": [1, 1] }
  ],
  "slots": [
    { "name": "body", "bone": "root", "parts": { "torso": { "frame": "torso" } } },
    { "name": "arm", "bone": "upper",
      "parts": { "arm": { "frame": "arm", "bend": { "from": "upper", "to": "lower", "segments": 8, "blend": 0.25 } } } },
    { "name": "hand", "bone": "lower", "attachment": "fist", "tint": [1, 1, 1, 1], "blend": "normal",
      "parts": { "fist": { "frame": "fist", "y": 14 }, "open": { "frame": "open", "y": 14 } } }
  ],
  "skins": { "armored": { "body": { "torso": { "frame": "torso-armored" } } } },
  "order": ["body", "arm", "hand"],
  "clips": {
    "wave": {
      "duration": 1,
      "bones": { "lower": { "rotation": [[0, 0.2], [0.5, 1.2, [0.25, 0, 0.75, 1]], [1, 0.2]] } },
      "slots": { "hand": { "attachment": [[0, "fist"], [0.5, "open"]], "tint": [[0, [1, 1, 1, 1]]] } },
      "order": [[0.5, ["arm", "body", "hand"]]],
      "markers": [{ "time": 0.5, "name": "wave" }]
    }
  }
}
```

- `atlas`: the map's path from the project root, inside the project.
- `bones`: in order, a parent before its children; `x`, `y`,
  `rotation`, `scale` (a number or `[x, y]`) at rest, under the parent.
- `slots`: back to front unless `order` says otherwise; `bone`, the
  rest `attachment` (default the first, `null` for none), `tint`, `blend`
  (`"normal"` or `"additive"`), and `parts`, the default skin's parts by
  attachment name.
- A part is one of three:
  - rigid: `{ frame, x?, y?, rotation?, scale? }`, the frame's box on the
    slot's bone, its anchor (`anchorX`/`anchorY` of the frame, else the
    center) at `x`, `y`;
  - mesh: `{ frame, vertices: [x, y, ...], uvs: [u, v, ...],
    triangles: [...], weights?: [[bone, weight, ...], ...] }`, points in
    the slot bone's frame, uvs as fractions of the frame's untrimmed box,
    one weight list per point (the slot's bone without one);
  - bend: `{ frame, bend: { from, to, segments?, blend? } }`, a strip
    over the frame along the line from bone `from` to bone `to`, the
    frame's anchor (its top center without one) on `from`, cut in
    `segments` rows (default 8), the weights going from one bone to the
    other across `blend` of that line (default 0.25) around `to`. How a
    limb from a sprite pack bends without an art tool.
- `skins`: further skins, by slot and attachment; a part a skin does not
  name is the default skin's.
- `clips`: keys are `[time, value]` or `[time, value, curve]`, curve
  `"linear"` (the default), `"step"` or a Bezier easing `[x1, y1, x2,
  y2]`. Bone tracks `x`, `y`, `rotation`, `scaleX`, `scaleY` hold
  absolute values. Slot tracks: `attachment` keys `[time, name | null]`,
  `tint` keys of `[r, g, b, a]`. `order` keys a whole slot order. Markers
  are the mixer's.

## Traps

- A bone a clip animates is the core's: its JS fields (`_x`, `_rot`)
  are stale while the clip plays, and a write lasts until the clip's next
  frame unless the clip does not animate that bone.
- `setSlot` on a slot a clip animates is overwritten by the clip.
- A skeleton needs a sprite layer: a record layer has no nodes and
  throws.
- The skinned stage reads 12 vertex attributes; a material's own
  instance attributes add to them. The layer's own sprite stage reads no
  fewer, so a material past 16 is refused when the layer is made.
- The draw order a clip keys holds as the last key the heaviest player
  on the base layer crossed; a play on the base layer starts from the
  rest order.
- `destroy(skeleton)` removes its stand-ins, textures, buffers, slot
  nodes and its group subtree; the skeleton also goes with its group, an
  enclosing group and its layer, snapped or not. An `exit` on its group
  does not keep the parts on screen: they vanish at once, as a plain
  group's sprites that declare no exit of their own do.
- A material class gives the skinned stage with `skinVertex`; the
  sprite `vertex` stage does not run for a skeleton (glsl.ts
  `skinnedVertex` is the stock one, its inputs documented there).
