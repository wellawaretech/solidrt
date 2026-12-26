# @solidrt/2d - text runs

Text runs drawn as sprites. Read ../AGENTS.md first: it carries the model
this file builds on.

## Text runs

Text IN the layer's world - a label under a sprite, a name on a map, a
damage number - is a text run: a group of glyph sprites drawn from a
SPRITE FONT's atlas (`createSpriteFont`, `addText`/`setText`/
`destroy(run)`, `<Text2d>`; `examples/text.tsx`). The font is the
runtime's own glyph engine (`flux:font`): it shapes the text (kerning is
the engine's, carets are one pass), makes glyph cells on a worker thread
and packs them into one atlas texture that grows as glyphs arrive. The
atlas is one more entry in the layer's list - `createSpriteLayer([art,
font.atlas])` - so labels draw in the one draw with the sprites they
belong to and pan, zoom, sort (`orderBy`), pick and transition as
sprites; a run's pose is its group's (`run.group`), where glyph pointer
events bubble. Two cell kinds: "msdf" (the default: one atlas sharp at
every zoom, the fragment stage decoding `Atlas.sdf`; the per-run
`outline` draws only here) and "mask" (coverage at the face's exact size,
for 1:1 drawing). Text
as elements is still the right tool up to hundreds of labels: `d-text`
under a `<view>` carrying the camera transform (what `<TileLayer>` does
for its chunks) costs no JS per label on a camera move and is rasterized
at the real scale; runs are for thousands, for in-layer draw order, and
for a zoom animation that would re-rasterize every label per frame.

Layout is `layoutText` (text-layout.ts, pure): `\n` breaks, `maxWidth`
wraps with core's greedy rule, `align` per line, `anchorX`
(start/middle/end, as d-text's) and `anchorY` (top/middle/baseline/bottom)
place the run's point, `lineHeight` as named; `letterSpacing` is shaped
into the units by the engine. The run reports `width`, `height`, `ascent`
and `lines`. A run's `fontSize` defaults to the face's; glyphs scale their
cells by `fontSize / font.size`.

A character the face lacks is borrowed from the faces a `<text>` would
use (`fallback: "registered"`, the sprite font's default), so a glyph is
a (face, id) pair: `font.glyph(face, id)`. Name the chain yourself with
`fallback: ["serif", "mono"]`, or pass `fallback: []` to draw the face's
missing glyph instead. An unknown `fontFamily` throws.

## Outline

`outline: { color, width }` is a `<text>`'s outline: `width` in layer pixels,
the units of `fontSize`, all of it outside the letter's edge; `color` is
RGBA 0..1. It never shows through its own letter, and `tint`'s alpha does not
fade it: a tint of alpha 0 leaves the outline alone. The outlines of all
letters of a run lie under all its letters.

Three things differ from a `<text>`:

- The width has a limit, `maxOutline(font, fontSize)`: a distance field
  knows the distance to the edge up to half its `range`, which is 1/12 of
  the `fontSize` for the default cells. A wider outline throws; make the font
  with a larger `range` for one. At the limit the outline can be half a
  screen pixel narrower, because its outer edge needs that room. A "mask"
  font holds no distances, so its limit is 0.
- The layer's material blends `"alpha"` or `"add"`. An outline throws on
  another blend.
- Every glyph has its own outline. Where the outlines of two letters overlap,
  a see-through outline is darker, and a see-through letter shows the outline
  of the letter beside it. A `<text>` draws the outline of all letters as one
  shape. Opaque colours show no difference.

A material's `surface` that fades the letters also fades the outline. The
pixels on a letter's edge then get up to a quarter more outline than a `tint`
of the same alpha gives.

An outlined glyph draws from two records of its one sprite: the letter from
`sprite._slot` and the outline from a slot below the slots of all letters of
the run. Four things follow:

- Count two slots for each glyph of an outlined run in the layer's
  `capacity`. `layer.count` and `run.sprites` count the glyph once.
- A write to a glyph sprite (pose, `visible`, `frame`, `setInstanceStyle`)
  reaches its outline. A raw write through `records` or `instanceAttribute`
  does not.
- A run can move its glyphs to other slots when it gets an outline or a
  longer text. Read `sprite._slot` when you use it.
- On a layer in slot order, the letters can then lie over sprites that you
  added after the run. Use `orderBy: "renderOrder"` when that matters.

## Order

- `orderBy: "renderOrder"`: `renderOrder` is the key of every glyph of the
  run.
- `orderBy: "y"`: a run sorts as one, at the world y of its group. All its
  glyph sprites stand at the group's place, and their anchors put the letters
  where the layout has them. Thus a glyph's own `rotation` and size change
  about the run's point there, not about the letter's center.

## Traps

- A run draws nothing for a glyph whose cell is not in the atlas yet:
  the sprite is there, hidden, at its place, and the font re-frames the
  run when the cell lands a frame or two later (`font.ready()` awaits
  that; `settle` does in a test). Printable ASCII is made at font
  creation so a run of it never waits; `chars: false` skips that.
- The atlas grows by doubling, and at its `maxSide` evicts the glyphs no
  run draws. EVERY cell moves on a growth or an eviction: the font sees
  the engine's move count change, `font.atlas.width`/`height` change in
  place on a growth, and every run over the font is re-framed. A run
  holds the glyphs it draws, so they are never evicted; an evicted glyph
  is made again when a run draws it. Never cache a glyph's frame outside
  the font.
- A run's glyph holds are released when the run or its group is
  destroyed: `destroy(run)`, `destroy` of an enclosing group, or the
  layer's disposal. From then on its glyphs can be evicted.
- A sprite font over "msdf" cells (the default) is sharp at every zoom;
  one over "mask" cells is exact at the face's size, resamples under zoom
  like any texture, and throws on an `outline`.
- A run is node-layer only (it is a group); `addText` on a layer that
  does not declare `font.atlas` throws. Dispose runs before the font
  (`font.dispose`, or the owner's cleanup).
- The node layer's sprite record is 21 floats (`SPRITE_FLOATS`, the
  outline and the composed box among them) and the raw record 21
  (`INSTANCE_FLOATS`): a raw record writer (`records(layer)`) that
  assumed 16 is off by those fields per sprite.
