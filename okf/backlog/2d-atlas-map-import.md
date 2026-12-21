---
title: Read TexturePacker and Starling atlas maps into 2d frames
description: Most sprite packs ship a TexturePacker JSON or Starling/Sparrow XML map, and 2d reads neither, so every app writes its own parser to feed namedFrames; add an import that returns named frames with their pivots and trim data.
created: 2026-12-21
---

# Read TexturePacker and Starling atlas maps into 2d frames

## Symptom

2d's `namedFrames` (`packages/2d/src/frames.ts`) takes a
`{ name: [x, y, w, h] }` record. Sprite packs ship their sheet with a
packer's map instead: TexturePacker JSON (hash or array form) or
Starling/Sparrow XML (`<TextureAtlas><SubTexture name x y width height
.../>`). An app writes its own regex over the XML to get from one to the
other, and drops what the map carries beyond the rect.

## What the maps carry

- The rect, and `rotated` (TexturePacker JSON, Starling `rotated`): the
  frame is stored turned 90 degrees in the sheet.
- Trim: `frameX`/`frameY`/`frameWidth`/`frameHeight` (Starling) or
  `spriteSourceSize`/`sourceSize` (TexturePacker): the frame's place in
  its untrimmed source, so trimmed frames of one animation stay aligned.
- A pivot: `pivotX`/`pivotY` (Starling, pixels) or `pivot` (TexturePacker,
  normalized). This feeds the frame pivot of
  [texture-anchor-and-frame-pivot](texture-anchor-and-frame-pivot.md),
  so a pack that ships pivots needs no hand measuring.

## Work

- An import in 2d that takes the map's text and the atlas and returns
  `Record<name, Frame>`, the same as `namedFrames`. One entry per format,
  or one that detects the format; the plan decides, after looking at
  what Pixi (`Spritesheet`), Phaser (`atlasXML`, `atlas`) and Godot's
  importers do.
- `Frame` gains what the maps say and the layers need: the pivot (from
  the anchor item) and the trim offset and source size, applied when the
  sprite is drawn so a trimmed animation does not jitter. A rotated frame
  either draws correctly or is rejected with a clear error.
- XML: use a proven, maintained parser if one fits the bundle; the
  Starling subset is small and flat, so the plan weighs that against a
  strict hand parser with tests. No regex that accepts malformed input.
- Bound the input: frame count and attribute sizes are capped with named
  defaults (outside input).
- `extrudeRects` keeps working on imported frames.

## Done looks like

A TexturePacker JSON map and a Starling XML map, with trimmed, rotated
and pivoted frames, both load into frames that draw aligned in a sprite
layer. Malformed input throws a named error. Tests cover each format.
Depends on the frame pivot of the anchor item.
