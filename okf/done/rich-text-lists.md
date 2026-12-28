---
title: Lists in the rich text editor
description: Done 2026-12-27 - a document could carry a list attribute per paragraph, but the editor drew no marker and no indent, and Enter and Backspace knew nothing of lists. Now core's editor layout takes one indent per paragraph and each line reports its x, the RichTextEditor draws bullets and numbers in that indent, and the keys follow Quill. The first layout of a multiline field no longer breaks the whole text into one line per character.
created: 2026-12-27
completed: 2026-12-27
---

# Lists in the rich text editor

State: approved by the maintainer and built on 2026-12-27. This is the "lists" part of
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

`EditorField` asks its caller first for these keys (`onEditKey`, internal). It
asks for the "\n" of an on-screen keyboard too, and not for a paste. The
document buffer knows nothing of the keys: a call through `editorRef` does
what it says.

| Key, with a collapsed caret | Result |
| --- | --- |
| Enter in an empty item | The paragraph leaves the list: `list` and `indent` are removed |
| Backspace at the start of an indented paragraph | One level less |
| Backspace at the start of an item with no `indent` | `list` is removed, the text stays |
| Tab, Shift+Tab in a list, also with a range | One level more or less, for each paragraph of the selection |

Tab works only while the user edits. Shift+Tab on an item with no `indent`
is not consumed, so it moves the focus back. The prop `tabIndents` of `RichTextEditor` (default `true`)
turns the Tab rows off: `false` leaves Tab to the focus navigation, and the
app indents with `indentBy`.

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
| Until then the field holds its text in the flow, undrawn, and the layout engine wraps it | A height that the field computes: no number is right before the width is known (see below) |
| An app's own growing editor does the same itself, and the doc comment of `createTextEditorLayout` says how | A helper in core: a new public name, for an editor that few apps make |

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

Release client, production bundle, desktop, 100 paragraphs of 58 characters:
one frame in ms, from the write to the last round of layout handlers, the
layout passes between them included. "Before" is one run, "after" the median
of three.

| Case | Before | After |
| --- | --- | --- |
| `TextInput`: first frame | 1317 | 23 |
| `TextInput`: one keystroke | 11 | 9.4 |
| `TextInput`: one width change | 0.4 | 0.3 |
| `RichTextEditor`: first frame | 2631 | 41 |
| `RichTextEditor`: one keystroke | 59 | 12 |
| `RichTextEditor`: one caret step | 61 | 0.3 |
| `RichTextEditor`: one width change | 61 | 0.3 |
| Numbered list: first frame | 2384 | 66 |
| Numbered list: one keystroke | 54 | 19 |

The first frame takes three rounds before and after.

"Before" draws no markers. The gain on an edit has three causes: the text is
shaped again only when the text, its runs or its font change; the paragraphs
are cut into intervals once per document; and a line that did not change
writes nothing.

## Found while building

- With the old first layout, a `RichTextEditor` of 400 paragraphs took over a
  minute to mount in the test host, and a `setFocus` right after the mount
  threw REACTIVE_WRITE_IN_OWNED_SCOPE. The new layout does neither, also with
  6000 paragraphs, and with 24000 lines in the first frame. The cause of the
  error was not found: the number of lines alone does not give it.
- With the bundled fonts every line of the editor has the same baseline, code
  included. `EditorLine.ascent` matters for a code font with other metrics; a
  core test covers it, no components test does.

- **The first layout needs the layout rounds of `lane/virtual-list`**
  (commit "onResize and onScroll report ..."). A field that is one row per
  paragraph until its width is known changes its height in the same frame.
  With one run of the `onLayout` handlers per frame, a `ScrollView` around it
  kept the range of the short field, and the field did not scroll to its
  caret. With the rounds, both are right in the first frame. `main` has the
  same fault when a field in a `ScrollView` gets narrower; the rounds fix
  that too. So this lane is based on that lane and lands after it.
- **No height that a field computes before its width is known is right.** The
  height of the unwrapped text is too small: a `ScrollView` cut its offset to
  it when a long field in it was built again, and the user was thrown to the
  top. A line per character, which the old first layout asked for too, is too
  large: a list that measures its rows heard 6254 px for a row of 206, dropped
  the rows after it and did not settle, and a `ScrollView` beside the field
  got no height. So the field holds its text in the flow for that one pass
  (`editor-sizer.tsx`). The first height is then the last one, or less than a
  pixel over it where a line has a part of a pixel.
- What can still differ is a word wider than its line, by the kerning of its
  letters: `<text>` shapes the letters of a split word apart, and the editor
  keeps the word's own caret stops. A break can then come a letter earlier in
  the first height.
- **`splitWide` did not break as `<text>` does**, although its comment said so.
  It kept two letters on one line at the end of a run, which then stood out of
  the field, and it could put a space on a line of its own. Now white space
  hangs after the letter before it, as in `<text>`.
- **The last letter of a line of a split word could be missing.** Alone, such a
  line is a hair wider than in its word, so the `<d-text>` with the width of
  the line wrapped it and `maxLines` dropped the rest ("TokyoTowe" for
  "TokyoTower"). The lines are now anchored texts, which do not wrap.
- A field that wraps was 1 px too tall: the height of its lines, 21.000002,
  was rounded up to 22. Fixed.
- **A column with no width of its own gives a field the wrong first height**,
  when something other than the field makes the column as wide as it is (a
  centred form as wide as its title). taffy measures a stretched item at the
  width that is available, not at the width that the column gets
  ([taffy-auto-width-column-item-height](../upstream/taffy-auto-width-column-item-height.md)).
  It holds for any content and stays wrong there; the field corrects itself in
  the next round of the same frame.
- **`createScroll` clamped its offset in every round of a frame**, and a round
  in which the content is short for a moment cost the offset for good. It now
  clamps the offset from before the first cut, so that only the last round of
  the frame counts. This holds for any content that measures itself, not for
  text fields alone. The virtual list's own case, a shift behind the clamp in
  one round, needs the same offset, so there is one record for both: per axis,
  the offset before the cut and what moved it since. Rejected: one record per
  case, which disagree when a shift and a cut meet in one frame.
- A viewport of width 0 counts as not measured, as one with no box does.
- `setDocument` put the caret at the length of the old text; fixed.
- **A press on a field's padding only focused the field**, and the caret
  stayed where it was: a finger that aimed at the start of the text missed it
  by a pixel, and Backspace deleted at the end. The field finds the caret
  stop now, not its inner box, as browsers do.

## Checked with an on-screen keyboard

On an Android tablet, with taps on the keys of its keyboard, reading the
document after each one: Enter in an item, in an empty item and in the middle
of a line; Backspace at the start of an indented item, of an item and of the
text; a held Backspace down to the empty text; a word of the suggestions in a
new item; a plain multiline field. All do what a physical keyboard does. Not
checked: iOS.

## Answers of the maintainer

1. **Does Tab indent in a list?** Yes by default, and it is configurable
   (`tabIndents`).
2. **Does the lane run beside `lane/virtual-list`?** Yes, when there are no
   large conflicts. Checked on 2026-12-27: that lane changes no file of the
   editor. The shared files are docs, types and the index. It does change
   how often an `onLayout` handler runs in one frame, and the editor layout
   has such a handler: run the editor tests again when both are merged. The
   two lanes never measure at the same time.
