---
title: Let several font styles share one flux:font atlas
description: A grid app that draws regular, bold, italic and bold italic needs four flux:font handles, so four atlas textures and four texture bindings or draws, where the text atlas holds every style on screen in one texture.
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
