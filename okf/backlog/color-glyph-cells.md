---
title: Draw color glyphs (emoji) in text and font handles
description: Emoji and other color glyphs draw as nothing or as the missing-glyph box in a `<text>` and in a `flux:font` handle, because both atlases hold coverage cells only; color cells need an rgba8 cell beside the coverage cells.
created: 2026-12-06
---

# Draw color glyphs (emoji) in text and font handles

## Symptom

A string with an emoji draws the emoji as nothing, or as the missing-glyph
box when no registered face maps the character:

- In a `<text>`, the text atlas makes a coverage mask from the glyph's
  outline. A color glyph (COLR, CBDT/CBLC, sbix) has no outline the
  rasterizer draws, so its cell fails and the glyph draws as nothing at
  its advance.
- In a `flux:font` handle, the same glyph fails on the worker, so
  `requestGlyphs` resolves it not ready (`ready` 0, `state` missing) and an app draws
  nothing. A handle whose chain names no face with the character gets the
  notdef instead.

The stock fonts carry no color face, so this shows once an app registers
one (an emoji font) and expects it to draw.

## What it involves

- A color cell kind: rgba8 pixels from the font's color tables, made on
  the same worker path as a mask cell.
- Where the cells live: an rgba8 cell beside the coverage cells. The text
  atlas is R8 and its glyph pass tints coverage, so a color glyph needs
  either a second atlas and a draw that does not tint, or one rgba8 atlas
  with a per-glyph flag. A `flux:font` mask atlas is rgba8 already
  (premultiplied white), so a color cell fits its texture, but the app's
  shader must know not to tint it: the cell has to say so. The `state`
  column of `glyphCells` is where a color cell would say it: a new state
  value beside ready.
- Which formats first: COLR v0/v1 (vector, scales) against bitmap strikes
  (CBDT, sbix), which come at fixed sizes and need a pick and a resample.

## Done looks like

An emoji in a `<text>` draws in color at the text's size, and a
`flux:font` handle returns a cell for it that says it is a color cell.

## Related

- [font-handle-fallback-and-discovery](../done/font-handle-fallback-and-discovery.md):
  the handle's fallback chain, which left color glyphs out.
