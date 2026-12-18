---
title: Match static faces of one family by weight and style
description: FontSet::resolve maps one name to one face, so a static family ships one alias per weight and the app switches fontFamily; CSS lets several faces share a family and picks by fontWeight and fontStyle, which would need an array in the solidrt.fonts map and a weight-aware resolve.
created: 2026-12-18
completed: 2026-12-18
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

## Outcome

Several payloads under one alias form one family. `FontSet` keeps every
face per name (alias or family name), and `resolve` and `resolve_exact`
take a `FaceQuery` (weight, italic, stretch; `FaceQuery::of` a
`RunStyle`). The match is CSS's order: stretch, then style (italic,
oblique, upright, read from OS/2 `fsSelection`), then weight with the
normal-to-medium rule, each by the face's axis range or its own OS/2
value (`usWidthClass` was added beside the weight); a tie keeps the first
registered. An unknown family without a `sans` matches within the first
registered group. Synthetic bold and italic needed no change: they were
already decided by the matched face.

An `ital` axis is now applied: it was read but never instanced, so an
italic run on a face whose italic is that axis drew upright and
unslanted (`synthetic_italic` is false for it). `Face::instance`,
`axis_location` and `CellRequest` (a new `italic` setting) carry it, ital
1 for an italic run, and such a face ranks as covering both styles. The
test patches Noto Sans's width axis into an `ital` axis in memory.

Fallback goes by group (the faces under one alias, or one family name
without one; an alias and a family name of one spelling are different
groups), the aliased groups first, and within a group the best match for
the run's style first; every face stays reachable, so coverage is
unchanged. `ShapeStyle` carries `italic` for that, and
`fill_from_fallbacks` builds the chain once per word. A `FontHandle` matches its family
and its named fallbacks for its own style.

The shaping cache needed nothing: `WordKey` already holds the family,
weight, style and stretch, and the cells key on each glyph's own face.

The manifest format did not change (it was already a list of
annotations). `checkFontsMap` takes a non-empty array of distinct paths,
`fontAnnotations` (behind `collectAssets`) writes one annotation per file
and refuses one file under two spellings, `fonts_with` claims an alias
once, and the startup log and `describeFonts` (the pack report) show a
family as one entry. `flux:font`'s docs say how `createFont` and its
"registered" fallback match. `lattice::Fonts::with` stays one face per alias: a runtime's
`lib.rs` carries a variable font for a family.

Tests: `alloy/src/tests/glyphs.rs` (the rank functions' search order,
weight, style before weight with oblique, stretch first, the fallback
order with an unaliased group, the default without `sans`, a bold and an
italic run shaping on their files, a font handle on the bold file, an
italic axis reaching the shaper and the outlines), the
lattice manifest and merge tests, and `packages/cli/tests/project-fonts.test.ts`
(the map's shape, the annotations, the pack report).
