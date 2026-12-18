---
title: Do not embolden a static face that is already bold
description: A static 700 face registered under its own alias and drawn with fontWeight 700 gets synthetic bold on top of its own, because Face::synthetic_bold looks only at the weight axis and never at the face's own weight; also, the assets docs do not say how to ship several static weights of one family.
created: 2026-12-18
completed: 2026-12-18
---

# Do not embolden a static face that is already bold

## Symptom

An app registers a static bold file under its own alias:

```json
"solidrt": { "fonts": { "display-bold": "assets/fonts/Display-Bold.ttf" } }
```

```tsx
<text fontFamily="display-bold" fontWeight={700}>Heading</text>
```

The heading draws much heavier than the file's own bold. Without
`fontWeight`, it draws correctly. Writing `fontWeight={700}` next to a
bold family is the natural thing to do, and it makes the text worse.

## Cause

`Face::synthetic_bold` (`alloy/src/rendertree/text/glyphs/fonts.rs`) is

```rust
self.weight_axis.is_none() && weight >= SYNTHETIC_BOLD_FROM
```

It assumes that a static face is a regular face. The face's own weight
(OS/2 `usWeightClass`) is never read. So a 700 file at a requested 700
gets the outset in `cells.rs` (`SYNTHETIC_BOLD_STRENGTH`) as well.

Browsers synthesize bold only when the request is bold-class and the
matched face is not. The same applies to the italic side:
`synthetic_italic` looks only at the `ital` axis, so a static italic
file drawn with `fontStyle="italic"` is slanted a second time. Check
that case in the same pass (the face's italic flag is in OS/2
`fsSelection` and `head.macStyle`).

## Done looks like

- `Face` records its own static weight (`usWeightClass`, defaulting to
  400 when the table is missing) and its italic flag at `register`.
- `synthetic_bold(weight)` is true only when there is no weight axis,
  the request is bold-class, and the face's own weight is not
  bold-class. A static 700 face at 700 draws as the file does. A static
  400 face at 700 is emboldened as it is today.
- `synthetic_italic` is false for a face that is italic itself.
- Tests in `alloy/src/tests/glyphs.rs`, next to the existing "a weight
  axis replaces synthetic bold" assertion: a static bold face at 700 is
  not emboldened; a static regular face at 700 is.

## Several static weights of one family

The report also asks how to ship regular and bold of a static family.
`FontSet::resolve` maps one name to one face, so the only way is one
alias per file (`display`, `display-bold`) and a `fontFamily` switch in
the app. Registering both files under their shared family name keeps
only one of them.

Two ways were open: document it, or match faces of one family by weight
as CSS does. The documentation went in with the fix (the fonts bullet of
`packages/cli/agents/assets.md`). Matching by weight touches the font
map's schema, `resolve`, the shaping cache key and the fallback order, so
it is its own item: okf/backlog/font-family-weight-matching.md.

## Outcome

`Face` reads its own weight and italic flag at `register` through
skrifa's `attributes()` (OS/2 `usWeightClass` and `fsSelection`, else
`head.macStyle`, else 400 upright). `synthetic_bold` also requires the
face's own weight below `SYNTHETIC_BOLD_FROM`, and `synthetic_italic`
requires an upright face. The components were not working around it:
`Text` always passes its role's weight (label 600, title and heading
700), so a static bold `theme.text.fontFamily` hit the bug on every
emphasized role.

The test `static_faces_synthesize_only_what_they_lack` in
`alloy/src/tests/glyphs.rs` makes Noto Sans static in memory (its `fvar`
tag renamed, its OS/2 weight class and italic bit set), so the repo
carries no extra font file.
