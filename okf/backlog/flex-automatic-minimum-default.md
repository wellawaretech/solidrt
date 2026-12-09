---
title: Flex items keep the web's automatic minimum size
description: A flex item's automatic minimum is its content size, so a child larger than its share pins every ancestor until someone writes minHeight 0. Planned decision - keep the CSS rule (Yoga's zero minimum is only safe beside its flexShrink 0 default, a far larger break), make the pin observable in the tree, let a text's min-content follow its overflowWrap, and record the rule in a first layout design document.
created: 2026-10-08
---

# Decide whether flex items keep the web's automatic minimum size

Flexbox gives every flex item an automatic minimum size (`min-height:
auto`) of its content: a child larger than its share cannot be shrunk below
it, and the overflow propagates up through every ancestor that holds the
item until an explicit `minHeight={0}` breaks the chain. It is the single
most common flexbox trap on the web, and the same one here: the fill-leaf
case ([fill-leaf-intrinsic-size.md](../done/fill-leaf-intrinsic-size.md)),
the collapsed or overgrown scroll viewport, the editor field's root that
carries the workaround today.

Yoga, the layout engine React Native layouts are written against, does not
implement the automatic minimum: a flex item shrinks to zero unless it says
otherwise, and no React Native layout carries `minHeight: 0`. Through the
solidrt lens (a single known app, simplified semantics under standard
names) that is a defensible default. taffy supports both: a `min_size` of
zero on every flex item is the Yoga behavior.

Not decided, and not to be folded into another change: it alters what every
existing layout does when content outgrows its box. Text in particular:
today a text's min-content width is its longest word and that is what keeps
a word from being cut; under a zero minimum a text in a narrow row would be
shrunk past it and overflow or clip instead. The scroll contract
(`createScroll` warns about a collapsed viewport) assumes the current rule.

## Done when

- A decision, in a design document for layout (none exists yet; this would
  be the first entry), with the text, scroll and fill-leaf cases worked
  through under both rules.
- If the rule changes: the default applied in the engine, the `minHeight={0}`
  workarounds removed, the layout tests that encode the automatic minimum
  (the `split()` fixture in `alloy/src/tests/layout.rs` keeps stated heights
  with `flex_shrink: 0` for that reason) revisited, and the AGENTS.md
  layout guidance updated.
- If it does not: a note under `okf/notes/` saying why, so the question is
  not re-derived, and `contain="size"` documented as the escape.

## What it involves

A survey first: every place in the repo and the examples where a flex item
relies on its content as a minimum (texts in rows, lists of fixed-height
rows, scroll viewports), then a trial with the default flipped in a branch
to see what breaks. The engine change itself is small.

## Plan

Planned 2026-12-09 against taffy 0.15.1, not started.

### Decision

Keep the CSS rule: `minWidth`/`minHeight` default to `auto`, and a flex
item's automatic minimum on its parent's main axis is its content size
(clamped by a stated size), 0 for a scroll container. Add an observable
of the pin, let a text's min-content follow its own `overflowWrap`, and
write the rule down. No new prop, no change to what a layout that does
not overflow does.

Why. Yoga's zero minimum is safe only because Yoga also defaults
`flexShrink` to 0 (its web defaults put it back to 1), and Flutter's Row
and Column are the same shape: a child never shrinks unless it opts in
(`Flexible`/`Expanded`), and only those get no content floor. Taking the
zero minimum without the zero shrink crushes content, which no engine
ships; taking both moves every text in a row (48 files in the repo lay
out rows) from "wraps, down to its longest word" to "does not shrink and
runs off the row until it says `flexShrink: 1`", React Native's own most
asked layout trap. That trades the trap for its mirror image and breaks
every layout, under CSS names whose CSS meaning app authors and their
agents write from. Godot's containers keep a content minimum too. And
most cases already have an escape that needs no `minHeight={0}`:

| Case | CSS rule (kept) | Zero minimum, shrink 0 (Yoga) | Zero minimum, shrink 1 |
| --- | --- | --- | --- |
| Text in a row beside a sibling | shrinks and wraps down to its min-content, then pushes the sibling out | keeps its max-content width, runs off the row | shrinks to its share, splits words down to nothing |
| Column of paragraphs or rows in a short parent | children keep their heights; the column overflows and pins a `flexGrow` ancestor | same, but a `flex={1}` ancestor is not pinned | children squashed, lines drawn over each other |
| `flexGrow: 1` pane with tall content (header, pane, footer) | pane pinned, footer off screen, until `minHeight={0}` | pane takes its share | pane takes its share, its children squashed |
| Scroll viewport (`overflow="hidden"`) | minimum 0 already (taffy `maybe_into_automatic_min_size`); `createScroll`'s collapsed warning is about a missing size, not the minimum | unchanged | unchanged; the content needs `flexShrink={0}` (it has it) |
| Fill leaf of `<Scene>`/`<SpriteLayer>` | `contain="size"`, no intrinsic size | unchanged | unchanged |
| Boundary or design-size view | `boxed_layout` answers min-content with 0 | unchanged | unchanged |
| Stated `height` on an item | minimum capped at the stated size (specified size suggestion) | unchanged | unchanged |

What is left of the trap is row three, and the escape is the CSS one,
`minHeight={0}` on the pane. What makes it costly today is that nothing
says which item is pinned; the observable fixes that.

The text contract, measured against the kept rule: `overflowWrap`
defaults to `"anywhere"` (split a word wider than the line so it stays in
the box), yet `min_intrinsic_width` (`alloy/src/rendertree/text/layout.rs`)
reports the widest word whatever the mode, which is CSS's `break-word`
sizing, not `anywhere`'s. So layout protects a word that paint would split
anyway: a one-word label wider than its row (a file name, an address)
pins the row instead of splitting, as in `Item`
(`packages/components/src/item.tsx`, the `flexGrow`/`flexShrink` label
column with `maxLines={1}` texts pushes `endContent` out). CSS Text 3
counts `anywhere`'s break opportunities in min-content; doing the same
makes the kept minimum serve the text contract exactly: `"anywhere"` texts
shrink with their row and split in place, `"normal"` texts keep a word
whole and pin the row. See open question 1.

### Rejected

- Yoga's defaults (zero minimum and `flexShrink` 0): the mirror trap
  above, a break in every row of text, and `flexShrink` stops meaning what
  its CSS name says.
- A zero minimum alone: crushes content in every overfull column.
- `flex={n}` (the number shorthand) also zeroing the minimum, React
  Native's meaning of `flex: 1`: `flex={1}` and `flexGrow={1}` with
  `flexBasis={0}` would lay out differently for no visible reason, a
  hidden policy on a shorthand.
- An app-wide switch between the two rules (a window or root prop): two
  layout dialects that every component has to be written and tested
  against.
- Separate `okf/notes/` entry for the "kept" outcome: the new layout
  design document holds the decision, so the question has one home.

### API

Breaking: none for layouts. Behavior change only in step 4 (text
min-content), on rows narrower than a text's longest word, which
overflow today.

- Defaults (unchanged, now documented): `minWidth`/`minHeight` are
  `"auto"`, the automatic minimum; `flexShrink` 1; `flex={n}` is grow n,
  shrink 1, basis 0, as CSS.
- Knobs (existing): `minHeight={0}` / `minWidth={0}` on the item;
  `overflow="hidden" | "scroll"` (a scroll container, minimum 0);
  `contain="size"` (content adds nothing at all); `overflowWrap="normal"`
  (step 4: keep a word whole, which keeps the row pinned by it).
- Observable (new, additive, dev tooling): the `/tree` node record (and
  the test host's record, the same `node_record`) carries
  `pinned: "width" | "height"` while a flex item's box ends past its
  parent's content box on the parent's main axis and its automatic minimum
  is what holds it there: min size `auto` on that axis, overflow visible or
  clip on that axis, not size-contained, `flexShrink > 0`. Shown only while
  true, like `snapshotStale`. In a chain the outermost pinned item carries
  it; that is where `minHeight={0}` goes, and after the fix the next one
  down shows. Not an app API: apps see the result through
  `getBoundingBox` as today.

### Steps

1. `okf/design/layout.md` (new, the first layout design document): the
   automatic minimum rule with the table above, the prior art (CSS, Yoga,
   Flutter, Godot), the escapes and which case each is for
   (`minHeight={0}`, `overflow`, `contain="size"`, `boxed_layout`, a
   stated size, `flexShrink={0}` for a bar that must keep its height, as
   `nav-shell.tsx` and the fill-size tests do), the text minimum, the
   `pinned` read, the rejected options. Link `fill-leaf-intrinsic-size.md`
   and `design-size-layout-space.md`.
2. The fact in alloy: `RenderTree::pinned_by_content(id)` returning the
   pinned axis or `None`, beside the other layout-box queries in
   `alloy/src/rendertree/tree/geometry.rs`. Reads the parent's display and
   direction, the item's style (`min_size`, `overflow`, `flex_shrink`),
   `LayoutData::contain_size` and the solved boxes (`laid_out` only).
   Tests in `alloy/src/tests/layout.rs`: header, `flexGrow` pane holding a
   tall child, footer in a fixed root reports the pane pinned on height
   with the footer past the root; with `min_size.height` 0 or
   `overflow` hidden on the pane, not pinned and the footer inside; a
   stated-height bar with `flex_shrink` 0 is never reported.
3. The record: `flux/src/alloy_plugins/inspect.rs` `node_record` adds
   `pinned` from the live tree (beside `slide`);
   `packages/cli/agents/debugging.md` documents it in the `/tree` entry,
   as `inspect.rs` requires. A test-host app test
   (`packages/test/tests/`) reads it from a pinned pane and its absence
   after `minHeight={0}`.
4. Text min-content follows `overflowWrap` (open question 1): with
   `"anywhere"`, `min_intrinsic_width` is the widest grapheme cluster, an
   inline atom counted whole (`anywhere` never splits one); `"normal"`
   keeps the widest word. `Text::measure_owned`
   (`alloy/src/rendertree/text/mod.rs`, the `MinContent` arm) picks by
   `self.overflow_wrap`. The grapheme widths come from the shaping
   `split_graphemes` already does (`text/shape.rs`), computed once per
   prepared content and kept in the owned cache, since a min-content query
   runs on every row layout. Check the cost against
   `okf/notes/text-shaping-costs.md` on a release client. Tests: min-content
   under each mode in `alloy/src/tests/text_layout.rs`; in
   `alloy/src/tests/layout.rs` a row of a fixed-width box and a one-word
   text wider than the rest: the text fits and splits under `anywhere`,
   pins the row under `normal`.
5. Repo cleanups:
   - `packages/components/src/editor-field.tsx`: drop the viewport's
     `minHeight={props.multiline ? 0 : undefined}` (its `overflow="hidden"`
     already zeroes the automatic minimum), keep the root's, and rewrite
     the comment above `viewportHeight` to say so.
   - `packages/components/src/item.tsx`: nothing with step 4; without it,
     `minWidth={0}` on the label column (the CSS idiom). A component test
     (`packages/components/tests/item.test.tsx`, new): a row `Item` with a
     long one-word label and an `endContent` keeps the end content inside
     the item's box.
   - `alloy/src/tests/layout.rs` `split()`: its `flex_shrink: 0` is about
     shrink, not the minimum (stated heights, empty boxes); reword its
     comment, no code change.
6. Docs:
   - `packages/core/AGENTS.md`, the automatic-minimum bullet: keep the
     rule, add the `/tree` `pinned` field as the way to find the item, name
     `contain="size"` for a leaf whose content must not count, and the
     text minimum (`overflowWrap`).
   - `packages/core/src/types.d.ts`: doc comments on `minWidth` /
     `minHeight` (default `auto` is the automatic minimum; 0 for a scroll
     container) and on `overflowWrap` (its effect on the minimum), and the
     `contain` comment pointing at both.
   - `docs/guides/coming-from-react-native.md`, the layout paragraph (STE):
     the flex defaults are CSS, not Yoga: `flexShrink` is 1, and a flex item
     does not shrink below its content. A `flex={1}` pane with tall content
     needs `minHeight={0}`.
   - `packages/2d/AGENTS.md` and `packages/3d/AGENTS.md` fill-leaf
     paragraphs: unchanged (they are correct), linked from the design
     document.

### Open questions for the maintainer

1. Step 4 changes how text in a narrow row lays out: a long word splits
   in place instead of pushing its siblings out. It is CSS-correct for
   `overflowWrap: "anywhere"` and fixes `Item`, but it is the one visible
   change in the plan. Take it, or keep word-width minimums and use
   `minWidth={0}` where a row must not be pushed?
2. Should `pinned` also warn once in dev (one walk after each layout in a
   dev client), or is the `/tree` field enough? The plan has the field
   only.
