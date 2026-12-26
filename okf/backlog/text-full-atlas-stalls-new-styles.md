---
title: A new text style stalls the frame once the glyph atlas is full
description: With the text atlas full at its 4096x4096 cap, the first frame of every new style (a size, a weight, a face) paints for 150 to 800 ms on a fast desktop, because its cells are made room for by one eviction and repack after another. Below the cap a new style paints in about 0.5 ms, and a growth of the atlas costs 5 to 40 ms.
created: 2026-12-26
---

# A new text style stalls the frame once the glyph atlas is full

## Symptom

A probe mounts a 15-letter title at a size that no text had before, one size
every 1.2 s, and reads `window.worst.paintMs` from `/stats` (release client,
desktop, 2026-12-26):

| Sizes | Atlas after | Paint of the title's first frame |
|---|---|---|
| 80 | 512x512 | 0.7 ms |
| 81, 85, 93 | grows to 4096x4096 | 5, 11 and 22 ms |
| 94 to 102 | 4096x4096, with room | 0.5 to 0.7 ms |
| 103, 104, 105 | 4096x4096, full | 41, 57 and 202 ms |
| 110 to 116 | full | 370 to 600 ms |
| 40, then 80 again | full | 155 and 800 ms |

On an armv7 Mali TV, a few display sizes fill the atlas, and the first frame of
a new style then paints for 110 to 550 ms.

An app reaches this with many large styles: a size that a slider or a
transition writes per frame, or a list of display sizes.

## What is known

- A style that is new gets its warm-up: all printable ASCII at every phase,
  hundreds of cells, not only the letters on screen.
- At the cap, a cell that does not fit evicts the cells nobody drew for
  `EVICT_AFTER_FRAMES` and repacks (`TextAtlas` and `atlas.rs` in
  `alloy/src/rendertree/text/glyphs/`).

Not measured yet: how the time divides between the repacks, the copies of the
cells and the uploads. That profile comes first.

## Directions

- Evict once for a style: make room for all its cells in one repack.
- Do not warm a style when the atlas is full: make only the cells that the
  text needs.
- Move the copy of a repack off the frame, or do it on the GPU.

[text-warm-up-lands-whole](text-warm-up-lands-whole.md) asks for one atlas move
per warm-up and touches the same code. Take the two together.

## Done looks like

- With a full atlas, the first frame of a new style paints in a few
  milliseconds on the desktop, with a test on the number of repacks.
