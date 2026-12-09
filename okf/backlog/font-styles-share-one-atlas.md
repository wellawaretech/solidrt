---
title: Let several font styles share one flux:font atlas
description: A grid app that draws regular, bold, italic and bold italic needs four flux:font handles, so four atlas textures and four texture bindings or draws. Planned, additive - createFont takes a list of styles, each with its own face entries in the one faces list, prepareText picks a style by index, and the (face, id) pair stays the cell key.
created: 2026-12-06
---

# Let several font styles share one flux:font atlas

## Symptom

A terminal grid or a code editor draws its cells in regular, bold, italic
and bold italic. A `flux:font` handle is one face at one weight and style
with one atlas, so the app creates four handles. That is four atlas
textures, and its one shader pass becomes four texture bindings, four
draws, or a texture array the app has to build itself. Each atlas also
grows on its own, so four partly empty sheets take the memory of one.

A `<text>` does not pay this: the text atlas
(`alloy/src/rendertree/text/glyphs/text_atlas.rs`) keys its cells on the
whole style (`StyleKey`: face, size, weight, stretch, italic, darkening,
hinting) and every style on screen draws from one texture.

## What it involves

- A cell key that carries the style. A handle's cells are keyed on
  (face index, glyph) today (`GlyphKey`,
  `alloy/src/rendertree/text/glyphs/font_handle.rs`); a shared atlas keys
  on (style, face, glyph).
- The surface. Either one handle created over several styles, whose
  `prepareText` takes the style per call or per run and whose glyphs carry
  a style column beside `face`; or fonts created into a shared atlas (an
  atlas object several `createFont` calls name), each keeping its own
  style and chain.
- The move signal is shared: `fontAtlas(font).moves` is that signal. It
  grows on a move of any cell, a growth or an eviction repack, so every
  font over a shared atlas re-reads its cells on a change of it. Holds are
  per atlas too: a cell one style holds is held for all of them.

## Done looks like

An app draws regular, bold, italic and bold italic cells of one grid from
one atlas texture in one pass, and each prepared glyph names the style its
cell was made in.

## Related

- [font-handle-fallback-and-discovery](../done/font-handle-fallback-and-discovery.md):
  the handle this extends.
- [glyph-atlas-eviction](../done/glyph-atlas-eviction.md): a shared atlas reaches
  its cap sooner.

## Plan

### Decision

One handle over several styles. `createFont` takes one `FontFace` (today)
or a list of them; every style gets its own face entries (its primary,
then its fallback chain) in the handle's one flat `faces` list, and the
handle has one atlas. The existing face index already names a cell's
face; with styles it names (style, face), so the (face, id) pair stays the
cell's key and `requestGlyphs`, `glyphCells`, `holdGlyphs` and
`releaseGlyphs` do not change at all. `prepareText` picks the style per
call by index.

This is Ghostty's font collection (an entry list per style, regular,
bold, italic and bold italic, each with its own fallback faces, an index
of (style, entry), one atlas for all) and Alacritty's glyph cache (one
atlas, keyed on a font key per style). Browsers and Flutter get the same
from Skia's glyph cache: every strike in one atlas. Unity's TextMeshPro
is the counter-example the item wants to avoid: a font asset per weight,
each with its own atlas and material.

### API (flux-types `gui/font.d.ts`)

```ts
function createFont(face?: FontFace | FontFace[], options?: FontAtlasOptions): FontId

type FontPrepareOptions = {
  // ...as today, plus:
  /** Which style to shape in: an index into the list `createFont` took
   *  (0 for a font made over one face). Default 0. */
  style?: number
}

type FontAtlas = {
  // ...as today, plus:
  /** The style each entry of `faces` belongs to, parallel to `faces`: a
   *  prepared glyph's face `f` was shaped and is drawn in style
   *  `styleOf[f]`. All 0 for a font made over one face. */
  styleOf: number[]
}
```

- Per style (`FontFace`): family, weight, italic, stretch, and the shaping
  defaults `fontSize`, `lineHeight`, `letterSpacing`. Per atlas
  (`FontAtlasOptions`, shared by every style): `cells`, `size`, `range`,
  `mipmap`, `hint`, `maxSide`, `label`, and `fallback`, which is applied to
  each style (`"registered"` expands each style's own chain; a name list
  is the same list for every style).
- `faces` is flat, in style order: style 0's primary and chain, then
  style 1's, and so on. A family used by two styles appears twice (its
  regular and bold cells are different cells). Each style's primary is
  where its `styleOf` run starts.
- A mask atlas's `size` defaults to the first style's `fontSize`.
  `fontAtlas(font).fontSize` is the first style's; a style's own
  `fontSize` is what `prepareText` shapes at by default for that style,
  drawn with the existing scale `fontSize / atlas.size`.
- `prepareText(font, text, { style })`: shapes with that style's run
  style and chain; its `glyphs.face` entries are indices into the flat
  `faces`, all inside that style's run. One style per call: a terminal
  row splits its runs by style anyway, and a style column per run would
  add a runs argument the grid does not need.
- Knob: the style list and the `style` option. Observable: `faces` and
  `styleOf`; `moves`, holds and `maxSide` stay the atlas's, now shared by
  the styles (a cell one style holds is its own (face, id), so holds stay
  per style).
- Validation (throws, as today's `createFont` errors): an empty list; a
  style that repeats another (same resolved face, weight, italic and
  stretch); a fallback name that is a style's own primary or repeats a
  face of that style's chain; a flat face count over 65536 (the face
  column is a Uint16Array). `prepareText` throws on a `style` that is not
  an integer index into the list.

Additive: a single `FontFace` makes exactly today's font (one style, the
same `faces`, `styleOf` all 0, `style` defaulting to 0). No existing
caller changes. @solidrt/2d's sprite font keeps working unchanged.

### Rejected

- **An atlas object fonts are created into** (`createFontAtlas`, then
  `createFont(face, { atlas })`). Splits `FontAtlasOptions` in two, adds a
  second handle with its own lifetime (the atlas must outlive its fonts),
  and makes `moves`, holds and eviction state shared across handles. A
  grid then makes one request per style per frame.
- **Styles added to an existing handle** (`addFontStyle(font, face)`).
  Mutates a handle whose `faces` callers size their tables from at
  creation (the sprite font does). A grid knows its four styles up front.
  It stays possible later, additively, if a need shows.
- **A style column on every glyph** (a (style, face, id) triple). Changes
  the signature of every cell call, for an identity the flat face index
  already carries.
- **CSS-style matching** (`prepareText(font, text, { fontWeight: 700,
  fontStyle: "italic" })` picking the nearest style). An implicit rule in
  a hot path, and ambiguous when styles differ in family; the index is
  explicit and free.

### Steps

1. `alloy/src/rendertree/text/glyphs/font_handle.rs`: `FontHandle::new`
   takes `styles: &[RunStyle]` (errs on an empty or repeated style, a
   flat count over 65536). Fields: `faces: Vec<FaceId>` and `bytes`,
   `families` stay flat; add `face_style: Vec<usize>` and
   `styles: Vec<(RunStyle, Range<usize>)>` (the run style and its range of
   `faces`). `style(index)`, `style_count()`, `face_styles()` replace
   `style()`. `prepare` takes the style index: it shapes with
   `Fallback::Faces(&faces[range][1..])` and maps a shaped `FaceId` back to
   its position inside the range. `requests` builds the `StyleKey` from
   `styles[face_style[key.face]]`, not one handle style. `GlyphKey`,
   `keys`, `land`, `state`, `placement`, holds and `moves` are unchanged.
   Update the module header.
2. `flux/src/alloy_plugins/font.rs`: `create_font` reads the face
   argument as an object or an array of objects (`run_style` each); the
   mask default size from the first. `prepare_text` reads `style`
   (integer, in range, else throw "prepareText: style must be an index
   into the font's N styles, got X") and starts from that style's run
   style. `font_atlas` sets `styleOf` and `fontSize` from style 0. Update
   the module header.
3. `packages/flux-types/gui/font.d.ts`: the signatures above; the header
   comment says a font is one or more styles over one atlas.
4. `packages/2d/src/font.ts`: `createSpriteFont(face: FontFace |
   FontFace[], ...)`; `prepare` already passes `options` through, so a
   sprite run gets `style` for free. `fontSize` doc: the first style's.
5. Tests. `alloy/src/tests/glyphs.rs`: a handle over regular and bold
   italic of "mono" with a "registered" chain: `faces` flat and twice as
   long, `face_styles` split at the second primary; `prepare` in style 1
   names faces only in style 1's range; the requests of the same glyph id
   in both styles carry different weight and synthetic flags; both land
   in one packer (one texture); an empty list, a repeated style and a
   fallback naming a style's own primary err. App test
   `packages/core/tests/font-styles.test.tsx`: `createFont` over the four
   styles of "mono" (mask), one string prepared in each style, the face
   columns disjoint, one `requestGlyphs` over all four resolving with every
   cell ready in the one `fontAtlas(font).texture`, `styleOf` as expected,
   `prepareText` with `style: 4` throwing.
6. Docs: `packages/core/agents/glyph-atlas.md` replaces the "One style per
   font" limit with a "Styles" section (the four-style `createFont`, the
   `style` option, `styleOf`, one texture for the pass) and updates the
   fallback paragraph (each style has its own chain in `faces`).
   `docs/runtime/index.md` `flux:font` entry: one font can hold several
   styles in one atlas (STE).

Size: small to medium. The handle change is local; the cell pipeline, the
worker jobs (keyed on the flat face index) and the eviction logic do not
change.

### Open question for the maintainer

- `fallback` is one option for every style. A per-style chain (a
  `fallback` inside `FontFace`) would let bold borrow from a bold
  fallback face; recommended: not now, additive later if an app asks.
