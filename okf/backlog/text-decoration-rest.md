---
title: Line-through, overline, decoration color and styles
description: A price cannot be struck through and a link cannot get a dashed or colored underline; textDecoration knows only "underline" in the run's own color, solid. Planned (additive) as textDecoration taking a CSS space-separated line list ("underline line-through"), plus textDecorationColor and textDecorationStyle (solid, double, dotted, dashed, wavy), all cascading through spans like the other run props, drawn by the same self-drawn per-line mechanism with strikeout metrics from the font.
created: 2026-08-18
---

# Line-through, overline, decoration color and styles

`textDecoration` accepts `"none" | "underline"` only, drawn solid in the
run's paint ([text-underline](../done/text-underline.md)). Missing, and what
it looks like when hit:

- A struck-through price or done item: no `line-through`. Same mechanism;
  position and thickness come from the font's OS/2 strikeout metrics
  (`yStrikeoutPosition` / `yStrikeoutSize`) instead of the `post` table.
  `overline` sits at the ascent with the underline's thickness.
- A decoration in a color other than the text's: no `textDecorationColor`.
- Dashed, dotted, wavy, double: none. Wavy is the spell-check idiom,
  otherwise rare in apps.

Not in scope: skip-ink (needs glyph outlines; a documented limitation),
transitions of the decoration color, `text-decoration-skip`,
`text-underline-position`.

## Plan

### Decided API

On `TextRunProps` (so on `<text>` and `<span>`), in
`packages/core/src/types.d.ts`:

```ts
export type TextDecorationLine = "underline" | "overline" | "line-through"
/** "none", or one to three distinct lines separated by spaces, any order. */
export type TextDecoration =
  | "none"
  | TextDecorationLine
  | `${TextDecorationLine} ${TextDecorationLine}`
  | `${TextDecorationLine} ${TextDecorationLine} ${TextDecorationLine}`
export type TextDecorationStyle = "solid" | "double" | "dotted" | "dashed" | "wavy"

textDecoration?: TextDecoration        // default "none"
textDecorationColor?: Color            // default: the run's own paint
textDecorationStyle?: TextDecorationStyle // default "solid"
textDecorationThickness?: number       // px, every line; default from the font
textUnderlineOffset?: number           // px, underline only; default from the font
```

- `textDecoration` is the CSS `text-decoration-line` value, which is also a
  valid value of the CSS `text-decoration` shorthand with the same meaning.
  So every accepted value means what it means in a browser. `"underline"`
  stays valid and unchanged. A duplicate line, an unknown token, or `"none"`
  next to a line throws (validation rule: contract errors throw).
- `textDecorationColor` takes a solid color only (string or packed u32, as
  `decode_color` accepts), as in CSS; `null` clears it back to the run's
  paint. Without it a decoration keeps today's behaviour: the run's paint,
  solid or gradient.
- `textDecorationThickness` now sizes every line, as in CSS; today it is
  the underline's only. `textUnderlineOffset` stays underline-only (CSS).
- Defaults per line, all from the decorating box's font at its size:
  - underline: `post` position and thickness, as today.
  - line-through: OS/2 strikeout position and size (skrifa
    `Metrics::strikeout`); a face without them gets the shipped Noto's
    values, as `UnderlineMetrics::DEFAULT` does for the underline.
  - overline: stroke top at `baseline - ascent` of the decorating font,
    the underline's thickness (what Chrome draws).
- Styles, every size a named constant in thickness units in
  `decoration.rs`:
  - solid: one rect per segment (today).
  - double: two strokes of the thickness with a gap of one thickness; the
    second one away from the text (below an underline, above an overline,
    the pair centered on a line-through).
  - dashed: rects, dash and gap as multiples of the thickness, the pattern
    anchored at the segment start.
  - dotted: round dots of diameter = thickness, gap = thickness
    (`draw_oval`).
  - wavy: one stroked path per segment (quadratic arcs), amplitude and
    wavelength as multiples of the thickness, its top at the underline
    offset (below the line for an overline, centered for line-through).
- Paint order, CSS's: underline and overline under the glyphs,
  line-through over them. Today the underline draws after the glyphs; with
  one color nobody could see it, with `textDecorationColor` one can.

### Cascade over spans

Unchanged model, extended to the new props: CSS decorating boxes. The
`<text>`'s decorations draw once per line under everything in its own
style (atoms excepted). A `<span>` with a `textDecoration` adds its own
lines in its own style; `"none"` on a span adds nothing and cannot remove
the text's (as in CSS). All five props layer through
`RunOverrides::layer` like every other run prop: a span inherits from its
enclosing span, then from the `<text>`. This departs from CSS, where
`textDecorationColor`/`Style`/`Thickness` are not inherited; it keeps one
rule for every prop in `TextRunProps`, and is what the offset and thickness
already do today. Document it on `TextRunProps`.

### Knob and observable

The runtime behaviour is the font-derived geometry. The knobs are
`textUnderlineOffset` and `textDecorationThickness` (overrides, as today);
the observable is the tree's prop read-back (`read.rs`), which reports
`textDecoration` normalized in CSS serialization order
(`"underline overline line-through"`), `textDecorationColor` as hex when
set, and `textDecorationStyle` when not `solid`. The resolved font metrics
are the font's data, not runtime policy, and get no API (CSS exposes none).

### Breaking or additive

Additive for apps: every value accepted today means the same thing.
The one visible change is the paint order of an underline over the
glyphs, invisible until a decoration color differs from the text's.
Rust-internal renames only (below); no app migration.

### Steps

1. Font metrics. `alloy/src/rendertree/text/glyphs/fonts.rs`: read
   `metrics.strikeout` beside the underline; `Face` keeps a
   `DecorationMetrics { underline, strikeout }` (in em). Record the
   shipped Noto Sans strikeout values as the fallback constant.
2. Model. `alloy/src/rendertree/text/mod.rs` and `runs.rs`:
   `underline: bool` becomes `decoration: DecorationLines` (a three-bit
   set; `Option<..>` in `RunOverrides`); `underline_thickness` becomes
   `decoration_thickness`; add `decoration_color: Option<Color>` and
   `decoration_style: Option<DecorationStyle>` to `Text` and
   `RunOverrides` (`layer` covers them; `shapes_like` still ignores them:
   paint-only). Setters on `Text` and `Span` return `Damage::Paint`.
3. Drawing. `alloy/src/rendertree/text/decoration.rs`: `Underline`
   becomes `Decoration { line, offset, thickness, style }` with
   `resolve(metrics, font_size, ascent, overrides)`; `draw_underlines`
   becomes `draw_decorations`, keeping the merge of adjacent runs with
   equal decoration and paint into one segment, and hands each segment to a
   per-style painter (rect, double rects, dash rects, dot ovals, wavy
   path). Only existing ops (`draw_rect`, `draw_oval`, `draw_path`): no
   new pass, so no `gpu-driver-faults.md` entry applies.
   `Text::build` draws under-lines, then `record_glyphs`, then
   line-through. Check `painted_extent`'s one-line-height slack still
   covers a double or wavy underline at the largest override.
4. Plugin. `flux/src/alloy_plugins/properties/text.rs`: `underline_of`
   becomes `decoration_lines_of` (token parse, errors in sentence case
   naming the bad token); add `textDecorationColor` (via `decode_color`,
   null clears) and `textDecorationStyle` to `apply_text` and
   `apply_span`. `read.rs`: the read-back above.
5. Types and docs. `packages/core/src/types.d.ts` (the types and the
   doc comments: lines, per-line defaults, color default, styles, the
   cascade note, the paint order); `packages/core/src/index.ts` exports
   the two new types; `packages/core/AGENTS.md` rich-text line names
   `textDecoration="line-through"` beside underline.
6. Tests. `alloy/src/tests/text_decoration.rs` (new, reading the ops
   through `DisplayList::ops` / `oplog::placed`): line-through and
   overline positions from a face's metrics, one rect per line across
   spaces, a span line beside the text's, color override vs gradient
   paint, op order (under-lines before the glyph op, line-through after),
   rect counts for double/dashed/dotted, one path op for wavy.
   `alloy/src/tests/text_runs.rs`: the new overrides stay out of
   `shapes_like`. A flux property test for the parse errors (duplicate,
   unknown token, `"none underline"`) and the read-back normalization.
7. Look. A scratch probe (not checked in) with every line x style, a
   colored and a gradient run, a span inside a decorated text; snapshot
   it and have the maintainer look at the pictures.

Size: medium. Most of it is the per-style painters in `decoration.rs`
and their tests; the plugin and types are small.

### Rejected

- An array (`["underline", "line-through"]`): not CSS, and a second shape
  for apps to learn; the string list is what web authors type.
- The full CSS shorthand (`"underline wavy red 2px"`): parsing a color
  inside a space-separated value is ambiguous with `rgb(1, 2, 3)`, and the
  longhands already cover it.
- Renaming to `textDecorationLine` (React Native's name): breaks every
  caller for no gain, since our value is valid for the CSS shorthand too.
- CSS non-inheritance of color, style and thickness: a second cascade rule
  inside `TextRunProps` that only shows on nested spans.
- Thickness as a multiplier of the font's (Flutter, Impeller): CSS and our
  existing prop are pixels.

### Open questions

1. Cascade: confirm the decoration color/style/thickness layer through
   spans like every other run prop (recommended), not CSS's
   non-inheritance.
2. Should `@solidrt/components` `RichTextEditor` draw a `strike` inline
   attribute as `line-through` in the same change
   (`packages/components/src/rich-text-editor.tsx`, its docs and the
   README's attribute list)? Recommended: yes, it is one line and every
   editor has it.
