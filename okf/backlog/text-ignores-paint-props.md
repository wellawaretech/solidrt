---
title: A text ignores the paint props its type accepts
description: text and d-text extend PaintProps, but the text renderer reads only color, so blendMode, drawStyle and the stroke props typecheck and do nothing; either the glyph pass honors them or the type drops them.
created: 2026-12-26
---

# A text ignores the paint props its type accepts

`TextProps` extends `PaintProps` (`packages/core/src/types.d.ts`), so a
`<text>` and a `<d-text>` accept `blendMode`, `drawStyle`, `strokeWidth`,
`strokeCap`, `strokeJoin` and `strokeMiter`. Nothing in
`alloy/src/rendertree/text/` reads them. A headless test saw the same pixels
for `fill`, `stroke` and `stroke-and-fill`, and for `multiply`, `plus` and
`source-over`. The other shapes blend as they say.

A prop that typechecks and has no effect is the worst of the three outcomes.
Decide per prop:

- `blendMode`: the glyph pass is one instanced draw per atlas, so a blend mode
  is a batch key there, as it is for the shapes. Wanted.
- The stroke props: an outline needs the glyph's path or a distance field,
  not the coverage atlas. If it is not built, `TextProps` takes only what a
  text honors.

Done looks like: every paint prop that a text accepts changes its picture,
with a test for each, and the Paint and text pages of `packages/core/docs/`
say so.
