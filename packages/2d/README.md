# @solidrt/2d

An instanced sprite layer for SolidRT: your atlases bound together, one GPU
buffer, thousands of sprites in a single draw call, composited into your
app as an ordinary texture element.

*Status: experimental. Expect API churn.*

```tsx
import { decodeImage, render } from "@solidrt/core"
import { createAtlas, grid, Sprite, SpriteLayer } from "@solidrt/2d"
import sheet from "./sheet.png" with { type: "binary" }

let atlas = createAtlas(decodeImage(sheet), { filter: "nearest" })
let frames = grid(atlas, 4, 4)

render(() => (
  <window>
    <SpriteLayer width={720} height={480} atlases={[atlas]} oversampleStep={1}>
      <Sprite x={100} y={120} w={32} h={32} frame={frames[0]} />
      <Sprite x={200} y={160} w={32} h={32} frame={frames[5]} rotation={0.4} />
    </SpriteLayer>
  </window>
))
```

Pixel art pairs the nearest atlas with `oversampleStep={1}`, so each sheet
texel stays a square block at any display scale (the default step matches
the display exactly, which suits smooth art).

A frame knows the sheet it is cut from, so a layer declaring several
atlases draws sprites from any of them in the same draw (the multi-texture
batch), and a mipmapped sheet goes through `extrudeGrid`/`extrudeRects`
first so its mip chain does not bleed across cells. A packed sheet's frame
table (`namedFrames(atlas, { hero: { x, y, w, h, anchorX, anchorY, trim }
})`) carries each frame's anchor, the point a sprite stands on, and its
trim, so a cropped animation draws without jitter; a sprite takes its own
`anchorX`/`anchorY` too. `sol tool 2d/atlas` converts a TexturePacker JSON
or Starling XML map into that table at build time, pivots and trims
included.

The rendertree already handles 2D well: a `<d-texture>` with atlas sub-rects is
a sprite, with native transitions, gesture-arena pointer events, and
per-element inspectability, and it carries populations into the low
thousands. This package is for what lies beyond that: dense, animated
populations - entities, particles, bullets - drawn as one instanced draw
per view. Every sprite is a node of the spatial core, so native
transitions, groups, picking and the collision queries reach it with no
per-frame JS: a sprite write is a target the core animates toward, and
the core writes the pose buffer itself. For motion only JS can compute at
scale (a flock, a particle sim), the records layer is the escape hatch:
twenty-one JS-owned floats per sprite in one `Float32Array`, published by
dirty range with the same `records`/`updateRecords`/`setRecordCount`
verbs as `@solidrt/3d`'s record mesh - ten thousand float stores and one
buffer write, not twenty thousand FFI calls.

Two layers, like `@solidrt/3d`: an imperative core
(`createSpriteLayer` / `addSprite` / `setSprite` - per-frame motion calls
these from `onFrame`) and the component face (`SpriteLayer` / `Sprite`) for
structure and slow state. A static layer publishes nothing and costs nothing;
draw order is slot order unless the layer names a key (`orderBy`: world y
for a perspective crowd, or a per-sprite `renderOrder`); pointer events
hit-test exact rotated rects, topmost first, with pointer capture.

A layer shows only through its views, each a target with a camera of its
own: by default `<SpriteLayer>` composites one as a plain `<texture>` leaf
that fills its parent's box, rendered at the leaf's on-screen size times an
`oversample` the layer picks from the display density (`oversampleStep={1}`
for pixel art; give `width`/`height` for a fixed view instead, `maxPixels`
for a budget); the
`output` prop receives the texture id and replaces that leaf, and `<View2d>`
children add more views (a minimap, a split screen). Camera control is
`<Camera2d>` (or `createCamera2d`): pan, zoom and roll from an input map
the app binds to the view's pointer feed, a gamepad or the keyboard
(`camera2dBindings`), with follow, framing, bounds, inertia and shake; and
`<Shots>` blends between `<Shot>` children, Cinemachine's virtual cameras.
A view is also what a positional sound is heard from (`view.listener()`):
a sound placed at a sprite's node pans and fades with the camera, in the
spatial core, with no per-frame JS.

In the package: atlas creation, slicing and extrusion (`createAtlas`,
`grid`, `namedFrames`, `fullFrame`, `frameSize`, `extrudeGrid`,
`extrudeRects`), the
sprite layer with its views, cameras and shots, materials (the stock `unlit`
with its blend and a `surface` slot over the sprite, `shaderMaterial`
over the layer's GLSL set, per-sprite style records in any vertex format
- the same three tiers and the same words as `@solidrt/3d`, the material
on the layer because the layer is the batch), sprite pointer events, the
baked tile layer, frame animation, key ordering, world-space text (a sprite
font over the runtime's glyph engine is one more atlas, a run of text a
group of glyph sprites: `createSpriteFont`, `addText`, `<Text2d>`), and
the component face. The tile
layer streams its world by camera (the core's residency gate) and
renders through views like the sprite layer; what is still open is in
`okf/backlog/`.

The full model and the sharp edges are in [AGENTS.md](AGENTS.md); runnable
patterns in [examples/](examples/).
