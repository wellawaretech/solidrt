---
title: Lists in the rich text editor
description: A document can carry a list attribute per paragraph, but the editor draws no marker and no indent, and Enter and Backspace know nothing of lists. The plan - core's editor layout takes one indent per paragraph and each line reports its x, the RichTextEditor draws bullets and numbers in that indent, and the keys follow Quill. It also fixes the first layout of a multiline field, which breaks the whole text into one line per character.
created: 2026-12-27
---

# Lists in the rich text editor

State: planned, waits for the approval. The shape (`indents`, `list`,
`indent`, Enter on an empty item) is agreed. This is the "lists" part of
[rich-text-editor](../backlog/rich-text-editor.md); inline atoms stay there.

## Problem

`Document.blocks` holds one attribute set per paragraph, and an app can
write `{ list: "bullet" }` into it. Nothing draws it: the text starts at the
left edge, with no marker. Enter on an empty item adds another empty item,
and Backspace at the start of an item merges it with the paragraph above, so
the user cannot leave a list.

An indent is not a drawing detail. The wrap width, the caret, the tap
position and the selection boxes all come from `createTextEditorLayout`
(`packages/core/src/text-input.ts`), which has one width for every line.

## Prior art

- **Quill** (2.0.3, read in its source): `list` and `indent` are block
  attributes. Numbers are counted per level, a bullet between two numbers
  does not restart them, and a paragraph that is not in a list restarts
  every level. The number styles repeat 1, a, i by level; the bullet is the
  same at every level. Enter on an empty item removes `list` and `indent`.
  Backspace at the start of a paragraph takes one level off, then the list.
  Tab indents at the start of an item. The deepest level is 8.
- **CSS**: a marker outside the text, right-aligned against it, on the
  baseline of the first line, in the item's font and color.
- **ProseMirror**: `sinkListItem` indents with the caret anywhere in the item.

## What the probe showed

1. **A line break is not always a paragraph.** The shaper also breaks at a
   lone `\r`, VT, NEL, U+2028 and U+2029. The document counts `\n` only. So
   core counts paragraphs by `\n` too; an indent per hard break would move
   every list below such a character by one paragraph.
2. **The first layout of a multiline field is one line per character.**
   `viewportWidth` starts at 0, and a text wrapped at 0 is split into its
   graphemes. 100 paragraphs of 58 characters are 5800 lines first and 200
   lines after the layout. All 5800 are mounted and dropped. That first
   frame is 0.65 s for `TextInput` and 0.75 s for `RichTextEditor` on a
   desktop, and four times that for twice the text.
3. **An empty last paragraph has the height of the base font**, also in a
   heading: 24 px under a line of 42 px. The line jumps when the user types.
   A marker of a heading item would not fit it.
4. **Widths**, in em of the body font: a bullet 0.38, "99." 1.41, "100."
   1.98, "1000." 2.56.
5. **Glyphs**: the bundled sans and serif fonts hold U+2022 only. The hollow
   and the square bullet are missing.

## The mechanism

### core: `createTextEditorLayout`

| Addition | Type | Meaning |
| --- | --- | --- |
| input `indents` | `number[]`, optional | The left offset of each paragraph, in px. A paragraph ends at `\n`. A paragraph with no entry has 0. |
| input `lastLineFont` | `MeasureTextOptions`, optional | The font of the blank last line, which no run can cover. Default: `font`. |
| `EditorLine.x` | `number` | Where the line starts, in content coordinates. |
| `EditorLine.ascent` | `number` | From the top of the line to its baseline. |
| `EditorLine.paragraph` | `number` | The index of the paragraph the line belongs to. |

Every x in and out of the layout (`caret`, `offsetAtX`, `selectionRects`)
is already a content coordinate and stays one; it now counts from `line.x`.

- The placement breaks each line at the width less its paragraph's indent.
  `splitWide` takes the width of a unit's paragraph, not one width.
- `holdRange`, which skips a resize that changes no line, adds each line's
  `x` to both of its bounds.
- The horizontal extent of a field that does not wrap is the largest
  `x + width`.
- `indents` joins the break inputs and is compared by value, so an array
  that is rebuilt with the same numbers places nothing again.
- An indent wider than the field still gives one character per line, as a
  very narrow field does now. Core does not clamp it: the caller chose it.
- Before the first layout the width is not known, and the text is placed
  unwrapped: one line per paragraph. A viewport with no box keeps the last
  width. This is the fix of point 2.

### components: the document and the editor

| Block attribute | Values | Drawn as |
| --- | --- | --- |
| `list` | `"bullet"`, `"ordered"` | A marker before the first line, and one step of indent |
| `indent` | 1 to 8 | That many more steps, for a list item and for a plain paragraph |

Another `list` value is carried and not drawn, as for every attribute. An
`indent` out of range is drawn at the nearest value in range.

- A new internal module, `rich-text-lists.ts`, holds the rules as plain
  functions over a `Document`: the marker of each paragraph, its indent, and
  what Enter, Backspace and Tab do.
- **Numbers** follow Quill (see "Prior art"): 1, a, i by level.
- **The step** is 2 em of the base font (`INDENT_STEP_EM`), and the marker
  ends 0.3 em before the text (`MARKER_GAP_EM`, Quill's value). That holds
  "99.". A list whose widest marker needs more gets a wider indent, for all
  its items at that level: a cut-off number is worse than a wider list.
- **The marker** is one `<d-text anchorX="end">` in the paragraph's block
  font and the field's color. Its baseline is the first line's
  (`line.y + line.ascent`), so it is right beside mixed sizes too.
- The marker is not part of the text: the caret, the selection and a copy
  do not see it. A tap on it goes to the start of the line.
- The placeholder does not show while the only paragraph is a list item.
- The style intervals and the markers are computed once per document, and a
  line looks up its own paragraph. Now every line cuts the whole document
  into intervals again.

### components: keys

`RichTextEditor` gives `EditorField` a wrapped buffer, so a hardware key and
an on-screen keyboard take the same path. The buffer that `editorRef` hands
out is not wrapped: a call does what it says.

| Key, with a collapsed caret | Result |
| --- | --- |
| Enter in an empty item | The paragraph leaves the list: `list` and `indent` are removed |
| Backspace at the start of an indented paragraph | One level less |
| Backspace at the start of an item with no `indent` | `list` is removed, the text stays |
| Tab, Shift+Tab in a list, also with a range | One level more or less, for each paragraph of the selection |

Tab works only while the user edits. Shift+Tab on an item with no `indent`
is not consumed, so it moves the focus back. `EditorField` gets one internal
prop for this.

### components: what a toolbar needs

| Function | Signature | Description |
| --- | --- | --- |
| `blockAttributes` | `() => Attributes` | On the document buffer. The block attributes of the caret's paragraph, as `attributes` gives the inline ones. A toggle needs it. |
| `formatBlock` | `(patch: AttributePatch \| ((block: Attributes) => AttributePatch)) => void` | A function gives each paragraph of the selection its own patch. |
| `indentBy` | `(steps: number) => (block: Attributes) => AttributePatch` | The patch that indents: kept from 0 to 8, removed at 0. `editor.formatBlock(indentBy(1))`. |

## Placement

No Rust changes. The geometry is core's: `TextInput` and an app's own editor
use the same layout. What `list` means is the component's, as for `heading`;
the document buffer keeps its attributes opaque, which is why the indent is
a patch function and not a method of the buffer.

## Decisions

| Chosen | Rejected |
| --- | --- |
| A paragraph ends at `\n` | At each hard break: goes out of step with `blocks` (point 1) |
| Quill's numbering: a bullet does not restart the numbers | HTML's: two lists that touch restart |
| One bullet at every level | Hollow and square bullets: not in the bundled fonts |
| Enter on a nested empty item ends the list | One level per Enter, as word processors do: the agreed shape says that it ends |
| `list` and `heading` together on one paragraph | Quill lets one replace the other: our block attributes are independent |
| The list gets wider for a wide number | A cut or an overlapping number |
| The first layout is unwrapped until the width is known | A separate item: it is the same function and the same review |

Left out, and documented as such: check lists, a start number, a list made
by typing "- ", and right-to-left lists ([text-bidi](../backlog/text-bidi.md)).

## Steps

1. **core: the first layout.** Point 2 alone, with a before and after
   measurement. Test: the lines a multiline layout ever reports for a text
   of N paragraphs never exceed the lines of the settled one.
2. **core: `indents`, `lastLineFont` and the line fields.** Tests: wrap
   width, caret, `offsetAtX`, `selectionRects`, Up and Down and Home between
   paragraphs with different indents; a paragraph with U+2028 in it; a
   resize inside and outside the hold range gives the same lines as a fresh
   layout; a new array with the same numbers keeps the same line objects.
3. **components: markers and indents.** Tests: the numbering rules as a
   table; the marker's box against the first line's; item 100 widens the
   list and nothing is cut; a change of the document that only changes a
   number redraws that marker.
4. **components: keys and the toolbar functions.** Tests: each row of the
   key table, through a hardware key and through a text-input event; a
   controlled value; the `editorRef` buffer stays literal.
5. **Docs and an example.** `docs/rich-text-editor.md`,
   `docs/rich-text-document.md`, the generated README and AGENTS, and an
   example that shows bullets, numbers and three levels without input.
   `rich-text-editor` in the backlog then holds inline atoms only.

One review covers the five steps, by an agent that did not see this plan
being made.

## Measurements

Release client on the desktop, before and after, for 50 and 400 paragraphs:
the first frame, one keystroke in the middle, and one width change per
frame. `TextInput` with no indents must not get slower.

## Not known yet

- A mount of 400 paragraphs in `RichTextEditor` took about 30 s in the
  probe, and the `setFocus` after it threw a reactive write error. The time
  follows from point 2. The cause of the error is not known; step 1 finds it.
- Whether the on-screen keyboard on Android sends Backspace when the caret is
  at the start of the whole text. This needs a phone or a tablet.
- That Tab in a list does not also move the focus of `createFocusNav` follows
  from the code (a consumed key does not reach the window). A test in step 4
  shows it.

## Open questions

1. **Does Tab indent in a list?** In a list, a keyboard user can then not
   leave the editor forwards with Tab; Escape leaves it. Recommendation: yes,
   as in Quill and every editor in the prior art, only while the user edits.
2. **Does the lane run beside `lane/virtual-list`?** The source files are
   different: that plan changes scrolling, layout and `Text`. But both
   lanes change the packages `core` and `components`, and GUARDRAILS.md
   section 4 allows a second lane only when it shares no crate or package.
   Recommendation: yes, with two rules: never measure in both at the same
   time, and the second lane to merge regenerates the shared docs and index.
