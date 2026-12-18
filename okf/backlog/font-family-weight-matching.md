---
title: Match static faces of one family by weight and style
description: FontSet::resolve maps one name to one face, so a static family ships one alias per weight and the app switches fontFamily; CSS lets several faces share a family and picks by fontWeight and fontStyle, which would need an array in the solidrt.fonts map and a weight-aware resolve.
created: 2026-12-18
---

# Match static faces of one family by weight and style

## Today

`FontSet::resolve` (`alloy/src/rendertree/text/glyphs/fonts.rs`) maps one
name to one face. A static family (one file per weight) ships one alias
per file (`display`, `display-bold`), and the app switches `fontFamily`
to get bold. Registering both files under their shared family name keeps
only the first. `packages/cli/agents/assets.md` documents this.

A static bold alias drawn with `fontWeight={700}` draws as the file does:
`Face::synthetic_bold` reads the face's own weight
(okf/done/static-bold-face-double-bold.md). A static regular alias at 700
is emboldened synthetically, not swapped for the bold file.

## What an app author expects

CSS lets several faces share one family, and picks the face nearest to
the requested weight and style (the CSS font matching order), with
synthetic bold or italic only for the gap. `fontFamily="display"
fontWeight={700}` then draws the bold file, and the components' role
weights (label 600, title and heading 700) pick the right file without
the app's help.

## What it touches

- The `solidrt.fonts` map in package.json: one alias with several files
  (an array), and what `sol pack`, the dev client and `sol render` do
  with it (validation, the pack's file list, the startup log).
- `FontSet`: several faces per name; `resolve` takes the requested weight
  and italic and picks by the matching order.
- The shaping cache key, which today holds the face id per name.
- The fallback order: which face of the family a fallback chain tries.

## Done looks like

- `"display": ["assets/fonts/Display-Regular.ttf",
  "assets/fonts/Display-Bold.ttf"]` registers both, and `fontWeight`
  selects the file.
- Synthetic bold and italic apply only where no face of the family covers
  the request.
- assets.md drops the one-alias-per-weight advice.
