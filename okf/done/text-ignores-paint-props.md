---
title: A text blends and takes an outline, and every element accepts only the paint props it draws
description: Done 2026-12-26 - a <text> takes blendMode (one layer around the text) and outline (a color and a width, all of it outside the letters and under all of them, in core and in Text2d); PaintProps split, so a prop that an element does not draw no longer typechecks; a texture fades by opacity; a see-through gradient fades by its alpha once, not twice; before, a text took blendMode, drawStyle and the stroke props and ignored them.
created: 2026-12-26
completed: 2026-12-26
---

# A text blends and takes an outline, and every element accepts only the paint props it draws

`TextProps` extends `PaintProps` (`packages/core/src/types.d.ts`), so a
`<text>` and a `<d-text>` accept `blendMode`, `drawStyle`, `strokeWidth`,
`strokeCap`, `strokeJoin` and `strokeMiter`. The glyphs take only `color`. A
headless test saw the same pixels for `fill`, `stroke` and
`stroke-and-fill`, and for `multiply`, `plus` and `source-over`. The other
shapes blend as they say.

What the code did before this change (read 2026-12-26):

- **The glyphs.** `draw_glyphs` (`anvil/src/contract.rs`) has no blend
  argument, and `Walked::push_glyphs` (`anvil/src/renderer/walk.rs`) opens
  every glyph batch at source-over.
- **The underline takes the props that the letters ignore.**
  `draw_underlines` (`alloy/src/rendertree/text/decoration.rs`) draws its
  rect with the text's whole paint. `blendMode="multiply"` blends the
  underline and not the letters.
- **A span does not inherit them.** A span with a `color` holds a full
  `PaintState` made from the defaults (`Span::paint_override_mut`,
  `runs.rs`).
- **`save_layer` drops a blend mode.** `Op::SaveLayer` holds an alpha, a
  matrix and a blur. A paint that has only a blend mode becomes a plain
  save (`anvil/src/renderer/record.rs`), without a warning.
- **Other elements have the same fault.** A `texture` ignores `drawStyle`,
  all stroke props, and the RGB of `color`. A `rect` draws every join as a
  miter and warns; its miter limit never applies. An `oval` has no corners
  to join.
- **`Text2d` has it too.** Its `outline` does nothing on a mask font, and
  nothing says so.

A prop that typechecks and has no effect is the worst of the three outcomes.

An earlier version of this item said that an outline cannot come from the
coverage atlas. It can: the atlas's rasterizer has the glyph's path when it
makes a cell (`mask_cell`, `glyphs/cells.rs`), and zeno strokes a path.

## Done looks like

Every paint prop that an element accepts changes its picture. A prop that an
element does not draw is not in its type, and the runtime reports it as
unknown. An outlined text is one element, with the same prop and the same
picture in core and in 2d. Pixel tests show where the outline lies and that
a blend applies once. The docs of both packages say so.

## Plan

Approved 2026-12-26. Reviewed once (Fable, 2026-12-26: approve with changes);
this version contains the changes.

### Decided API

In `packages/core/src/types.d.ts`:

```ts
export interface PaintProps { color?: Color | Gradient; blendMode?: BlendMode }
export interface StrokeProps {
  drawStyle?: DrawStyle; strokeWidth?: number; strokeCap?: StrokeCap
}
export interface StrokeJoinProps { strokeJoin?: StrokeJoin; strokeMiter?: number }

/** A line around the letters, outside their edge, with round corners. */
export interface TextOutline { color: Color; width: number }

export type TextBlendMode = Exclude<BlendMode, "clear" | "source"
  | "source-in" | "source-out" | "destination-in" | "destination-atop"
  | "modulate">
```

| Element | Takes |
|---|---|
| `rect`, `oval` | `PaintProps`, `StrokeProps` (the cap is for dashes) |
| `line`, `path` | `PaintProps`, `StrokeProps`, `StrokeJoinProps` |
| `text` | `color`, `blendMode?: TextBlendMode`, `outline?: TextOutline \| null` |
| `span` | `color`, as today |
| `texture` | `blendMode`, `opacity`. No `color`: only its alpha did something, and `opacity` is the name a view has for that |

The rules of `outline`, the same in core and in 2d:

- `width` is in the units of `fontSize`, fully outside the letter's edge. 0
  or `null` draws none. A negative or non-finite width throws.
- All outlines of a text lie under all its letters. An outline never covers
  a neighbour letter.
- The outline does not show through a letter. A text with a transparent
  `color` and an outline is hollow. The alpha of `outline.color` and the
  alpha of the text's color are independent.
- It does not change the layout, the hit test or the reported bounds, as a
  `shadow` does not.
- It belongs to the paragraph, as `blendMode` does. The spans take both,
  whatever their own color. An underline is part of the picture: it gets the
  outline and blends with the letters.

`Text2d` (`packages/2d`) changes to match:

| Today | After |
|---|---|
| `outline.color` is `[r, g, b]` | `[r, g, b, a]`, the form of `tint` |
| the alpha of `tint` fades the outline too | the two are independent, thus `tint` alpha 0 gives hollow letters |
| a mask font ignores the outline | throws |
| a width past the font's distance range draws wrong | throws, and the message gives the largest width |

The range limit at the defaults (range 8 texels, 48 texels per em) is about
4 px at `fontSize` 48. The color forms stay each package's own: a CSS string
in core, an array in 2d.

### Mechanism, core

**One new kind of cell: the silhouette.** It is the letter and its outline
as one shape: the fill mask, and the path stroked at twice the width with
round joins, combined per texel as `1 - (1-f)(1-s)`. `StyleKey` gains the
outline width in device pixels, 0 for a fill. The fill's key and cells do
not change, so an app without outlines makes the same atlas as today.

**The draws**, from the bottom up:

| Letters | Outline | Draws |
|---|---|---|
| opaque | opaque | silhouettes, letters. No layer |
| opaque | see-through | a layer at the outline's alpha with the silhouettes; then the letters |
| fully transparent | any | a layer at the outline's alpha: the silhouettes, then the letters cut out of them (`destination-out`) |
| see-through, or a gradient with a see-through stop | any | a layer around both: the letters, then the cut-out layer of the row above, composited with `plus` |

- One text with one see-through run takes the row of that run as a whole.
- The cut draws the letters in their own color at alpha 1. The coverage
  policy reads the color (`GLYPH_FRAGMENT`), so a cut in another color would
  have another edge.
- An underline is a rect in the letters' draws and a rounded rect, grown by
  the width, in the silhouettes' draws.

**Blend.** Any mode but `source-over` puts one layer around all draws of
the text, composited by the mode. The rule has no exceptions. The blocks,
the spans, the underlines and the outlines overlap, and so do the letters of
a connected script; a draw that blends on its own applies twice there.
`Text::build` counts each layer (`note_save_layer`). The layer holds the
text's own draws only, not the elements that stand in its line.

**anvil** needs two small additions: `Op::SaveLayer` takes the paint's blend
mode (the walk's `Effect` has the field already), and `draw_glyphs` takes a
`BlendMode` for the cut, wrapped in `blended` as the shapes are and a key of
the glyph batch.

**The seven modes that clear the destination** (`keeps_destination` in
`anvil/src/renderer/blend.rs` is false) throw on a text. A layer under such
a mode clears its whole rect, and a direct draw is wrong on every edge pixel
(the comment above `COMPOSITE_FRAGMENT`); a small letter is mostly edge
pixels. The error message names `destination-out`, which cuts a text out of
what is below it.

**The cache.** What tells runs apart is their color or gradient alone. The
raster record also holds the outline's width: a new width makes the
silhouettes again and keeps the letters; a new outline color or blend mode
keeps every cell and quad.

**Limits.**

- A silhouette is made at `ppem + 2 * width` of at most `MAX_MASK_PPEM` and
  stretched above it, on its own, so the letters do not lose sharpness and no
  cell outgrows the atlas.
- `painted_extent` and `raster_box` grow by the width, or a culled text
  loses its edge.
- Silhouettes do not warm the ASCII of their style at first sight.

**No transition.** `outline` is not a transition target, as `fontSize` is
not: each width is a new set of cells. An app that writes a width per frame
gets it, at the cost in the table below. The color costs no cells.

### Mechanism, 2d

`spriteField` (`packages/2d/src/glsl.ts`) writes letter and outline as two
premultiplied parts, `fill * tint` and `(max(fill, outline) - fill) *
outline`. `vOutlineColor` becomes a `vec4`. The sprite record grows by one
float (`SPRITE_FLOATS` and `INSTANCE_FLOATS`, 20 to 21), with it the offsets
after the outline's color, the raw records and the vertex attributes.
`checkStyle` throws on a mask font and on a width past the range. An app
that fades a label by its `tint` must now fade the alpha of `outline.color`
too. The
outlines lie under all letters by a second record per glyph (see "Decided
during implementation").

### Evidence

zeno 0.3.3 with the shipped Noto Sans, release builds, 2026-12-26. Accuracy:

| Question | Reading |
|---|---|
| Is a stroke right? | Its area is within 1% of the exact value at widths 0.5, 1 and 3, for both windings |
| How do stroke and fill combine? | `1 - (1-f)(1-s)` is within 0.2% of the exact area in nine cases. The maximum is up to 5% short, the sum up to 5% over |
| Stroke and fill as one path? | No: for one winding the stroke cancels part of the fill |

Time to rasterize the 12 different glyphs of a title, at an outline of 1/16
em, on the armv7 TV (median of three runs):

| Device px per em | Fill | Silhouette |
|---|---|---|
| 48 | 0.4 ms | 3.7 ms |
| 96 | 0.7 ms | 5.3 ms |
| 160 | 1.1 ms | 8.1 ms |
| 256 | 1.7 ms | 13.2 ms |

The time leaves out the reading of the outlines and the upload. A letter
that repeats at another subpixel phase is another cell (at most three), so a
title of 16 letters at 96 px is about 7 ms, once, in a frame of 20 ms. That
is why `warmText` takes no outline.

A distance transform of the fill mask, which needs no stroke, is slower
from 48 px on (16 ms at 96, 104 ms at 256).

### Steps

1. **anvil.** The blend mode on `Op::SaveLayer`; the blend argument of
   `draw_glyphs` and its batch key; the op log. Tests: a layer under `plus`
   and one under `multiply` composite by their mode; glyph runs of two modes
   do not join, runs of one mode do.
2. **alloy, blend.** The group layer in `Text::build`; runs told apart by
   color; the underline's paint reduced to the run's color.
3. **alloy, outline.** The silhouette cell, `StyleKey` and `CellRequest`,
   the four rows of draws, the cap, the extents, the record.
4. **flux.** `outline` on a text, with its read-back. Each kind names the
   paint props it accepts, in the setter and for the `strokeWidth`
   transition. A prop it does not accept answers `Unknown property`, which
   core warns about once and ignores, as for any unknown prop. A clearing
   mode on a text is a bad value, so it throws.
5. **core.** The types above and their exports.
6. **2d.** The shader, the record, the checks, `Text2d`.
7. **Docs.** Core: `paint.md`, `text.md` (outline and blend, with pictures),
   `rect.md`, `oval.md`, `texture.md`, `AGENTS.md`, `agents/painting.md`. 2d:
   `AGENTS.md`, `agents/text.md`, `agents/records.md`.
   `packages/core/examples/text-paint-styling.tsx` shows an outlined, a
   hollow and a blended text.

### Tests

On pixels, in `alloy/src/tests/`:

- On a straight stem, the outline's band starts at the letter's edge and is
  `width` wide.
- On the edge between an opaque letter and its outline, no background shows.
- A hollow text shows the background inside its letters, also where the
  outline of a neighbour reaches into them.
- `multiply` with an underline: the pixel where the line crosses a descender
  has the value of one multiply, and the frame has one layer.
- A colored span takes the text's blend mode and outline.
- A new outline color makes no cell; a new width makes silhouettes only.
- The picture holds with a gradient, above `MAX_MASK_PPEM`, inside a snapshot
  boundary, and at the edge of the cull rect.

In `flux/src/tests/properties.rs`: what each kind accepts and refuses. In
`packages/2d/tests/text.test.tsx`: the outline's alpha, a hollow run, the two
throws. One test draws the same word in core and in `Text2d` and compares the
width of the two outlines.

### Checks

- **GPU faults** (`okf/notes/gpu-driver-faults.md`): no new pass or
  extension. A shader mode reads the destination by the route that the
  shapes use, so the entries on the explicit resolve under a region's
  scissor and on a dropped clear across an invalidate apply.
- **Measurement** (release, desktop, 2026-12-26, against the commit before;
  CPU per frame, raster thread / UI thread):

  | Scene | Before | After |
  |---|---|---|
  | A screen of plain text | 0.51 to 0.53 / 0.14 ms | 0.51 / 0.14 ms |
  | 6000 sprites, each moved from JS per frame | 0.35 to 0.37 / 9.5 to 9.6 ms | 0.38 to 0.44 / 9.4 to 9.9 ms |
  | 400 outlined 2d labels under a moving camera | 0.35 / 0.13 ms | 0.36 / 0.16 ms |

  The GPU time did not change (0.2 ms). The labels pay for the second record
  of a glyph. The first frame of a 15-letter title paints in 1.2 to 1.5 ms
  with an outline, 0.5 to 0.7 ms without.
- **Device, Adreno 610 tablet** (2026-12-26): outlined, hollow, see-through,
  blended and underlined text in core and the 2d runs show the picture of the
  desktop. The first frame of an 8-letter title at a new size paints in about
  17 ms with an outline and in 3 to 10 ms without, where the atlas does not
  grow.
- **Device, Mali-T860 TV, 32-bit** (2026-12-26): the same pictures. While
  titles come and go, the text beside them stays the same picture (eight
  screen captures, at most 4 of 255 apart). The first frame of an outlined
  title paints in about 14 ms, of a plain one in 3 to 10 ms, where the atlas
  neither grows nor is full
  ([text-full-atlas-stalls-new-styles](../backlog/text-full-atlas-stalls-new-styles.md)).
- **Order:** [text-warm-up-lands-whole](../backlog/text-warm-up-lands-whole.md) also
  changes `text_atlas.rs`. The two do not run side by side.

### Rejected

- **`drawStyle` and the stroke props on a text.** The plan's first version.
  A title with a dark edge would be two texts, in core only: a distance field
  cannot draw a miter, so `Text2d` could not follow, and one concept would
  have two interfaces. Godot, Unity's TextMeshPro, troika and CSS put a
  second color and a width on the one text. What is lost: a centered stroke,
  the choice of a join, a gradient outline.
- **A ring cell (the silhouette without the letter) under the letter.**
  Letter and ring both cover an edge pixel in part, and up to 25% of the
  background shows between them. A neighbour's ring would also show inside
  a hollow letter.
- **A direct draw for `plus` and the like, without a layer.** It saves a
  layer, but it applies twice where letters of a connected script overlap.
- **Distance-field cells for the outline.** A new shader mode for what a
  coverage cell gives. [text-zoom-distance-field](../backlog/text-zoom-distance-field.md)
  stays a separate decision.
- **An outline on a span.** It can be added later without a break.

### Decided during implementation

- **A layer that is asked for** (`save_isolated_layer` in anvil). A layer
  whose paint changes nothing is no layer, so at an outline alpha of 1 the
  cut-out would have cut into what lies under the text.
- **A gradient fades by its own alpha once.** Every shape and text
  multiplied the ramp's alpha by the average alpha of its stops, so a
  gradient from clear to opaque drew at half of what its stops say. Found
  because the cut-out compares the two. The paint of a gradient is now
  opaque, and the solid color that stands in for a gradient past the ramp
  rows of a frame fades by the ramp's mean alpha. Every see-through gradient
  is stronger than before.
- **The outline's width in 2d rides beside the atlas index** (`iAtlas` is a
  `vec2`, `iOutline` the rgba). An attribute of its own would have taken one
  of the two that a material still has on a hull node layer.
- **An outlined glyph in 2d draws from two records of its one sprite**, so
  the rule above holds there too. The outlines take the lowest slots of the
  run, thus they draw before its letters at one order key. The core writes the
  node's pose to both slots (`InstanceRecordSink::twin`): pose, exits,
  visibility, culling and the screen clamp need nothing more, and picking
  still sees one sprite. Godot and troika also draw all outlines first.
  Rejected: a second sprite (picking, `run.sprites` and `layer.count` would
  see it) and a child node (it stays behind as a root when an exit ends).
- **The outline record makes up for what the letter lets through.** Drawn one
  over the other, an outline cut at the letter shows the background on the
  letter's edge, and an uncut one shows through a see-through letter. The
  record divides its share by `1 - alpha * fill`, the part that the letter
  lets through, so the two together are exact at every alpha of the tint and
  the layer tint. Under a material's surface that fades, a pixel on the
  letter's edge gets up to a quarter more outline. An outline throws on a
  material that blends neither `alpha` nor `add`.
- **With `orderBy: "y"` a run sorts as one, at its group's y.** Each letter
  sorted by its own center before, thus an outline could not lie under all of
  them, and a sprite could stand between two letters of a word. Godot's y sort
  takes a label as one item, too.
- **What stays different in 2d:** where the outlines of two letters overlap, a
  see-through outline is darker, and a see-through letter shows the outline of
  its neighbour. One shape for all letters needs a layer, which a sprite draw
  does not have. `packages/2d/agents/text.md` states it.
- **`maxOutline(font, fontSize)`** gives the width limit that the throw
  names, so an app can ask for the widest outline.
- **A failed check fails its test.** The GL tests of alloy (`harness =
  false`) run their checks on the UI thread, and a panic there left the exit
  code at 0. `common::fail_on_panic` ends the process, in all of them.
