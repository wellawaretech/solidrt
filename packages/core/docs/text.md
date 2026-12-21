# Text

`<text>` is a shaped paragraph, and `<span>` is a styled run inside it. Text is
laid out by the engine's own layout and shaping, not by a browser: a paragraph
is one element that wraps, aligns and truncates as a unit.

```tsx
<text fontSize={16} maxLines={2} textOverflow="ellipsis">
  Weather for <span fontWeight={700}>Tuesday</span>
</text>
```

## Run style

The style props of a run: paragraph defaults on `<text>`, overrides on
`<span>`.

{{ decl packages/core/src/types.d.ts TextRunProps }}

The cascade is intra-paragraph only. A span inherits from its enclosing span
and then from the `<text>`; nothing inherits across the element tree, so there
is no ambient font size to chase.

`lineHeight` is the one prop with a CSS reflex worth unlearning: it is a
multiplier of `fontSize`, not a pixel value.

## text

{{ decl packages/core/src/types.d.ts TextProps }}

Paragraph-level behavior lives here: `textAlign`, `maxLines` with
`textOverflow`, `textIndent`, and `textWrap` for line-breaking quality
(`"balance"` for headings, `"pretty"` to avoid a lone last word).

`textWrap="balance"` is for a few lines. A text that breaks into more lines
than `balanceMaxLines` keeps its usual lines, as `"wrap"` gives them. The
default limit is 6. Set a larger number to balance a longer text. Set
`Infinity` to balance a text of any length. Then each change to the text
breaks all of its lines again, one time for each balancing step. The tree
record of the text tells you the result of its last layout: `balanced` is
`false` when the limit stopped the balancing. It is also `false` when
`maxLines` cut the text, because a cut text is not balanced.

An element child of a `<text>` is an inline atom, which is where the
[layout](/core/layout/) props `float` and `clear` apply: a floated
atom leaves the flow and the lines it overlaps wrap around it.

## span

{{ decl packages/core/src/types.d.ts SpanProps }}

Inline only: its children are text and other spans, and it has no layout box,
which is why it is the one element with no detached form. Pointer handlers on
a span fire for the boxes its text occupies on each line it spans, and bubble
to the enclosing spans and the text.

## Line breaking in app code

A `<text>` wraps in a box. For anything else - text poured into a shape,
parting around an obstacle that is not in the flow, continued across columns,
fitted to a box by size, or placed glyph by glyph - the app does the breaking
itself over words the engine shaped once:

```tsx
let prepared = prepareText(article, { fontSize: 16, lineHeight: 1.4 })
let cursor = 0
for (let band of bands) {                        // any widths, in any order
  let line = layoutNextLine(prepared, cursor, band.w)
  if (!line) break
  lines.push({ ...band, w: line.width, text: prepared.text.slice(line.start, line.end) })
  cursor = line.cursor                            // the next box continues here
}
```

`prepareText` returns the paragraph's wrap units (a word and its trailing
whitespace) as columns: `prepared.advance[i]`, `width[i]` (the ink, without
the trailing whitespace), `ascent[i]`, `descent[i]`, `start[i]` and `end[i]`
into the text, and `hardBreak[i]`, for `prepared.length` units. `layoutNextLine`
is a greedy breaker over those numbers: it fills one line to the width you hand
it and returns the cursor for the next, so a circle is a stack of chords, a
column is the same loop with a new box, and a headline that must fit is a loop
over sizes. Each line is drawn as a `<d-text>` of exactly its own text in the
same font.

The split is what makes it usable: shaping happened once, through the shared
word cache the drawn lines hit again, so re-breaking three paragraphs every
frame as a shape moves costs arithmetic, not layout. `carets: true` adds each
unit's per-grapheme x positions from that same shaping - the kerned source for
per-glyph placement and animation, which measuring characters one at a time
cannot give. `runs` restyles ranges, with a unit crossing a run boundary coming
back as glued pieces that always land on one line.

When every line has the same width, `breakLines` does the whole text in one
native call, with the breaker a `<text>` uses, and returns the lines as
columns:

```tsx
let lines = breakLines(prepared, width)            // or { textWrap: "balance" }
for (let i = 0; i < lines.length; i++) {
  let text = prepared.text.slice(prepared.start[lines.from[i]], prepared.end[lines.to[i] - 1])
  rows.push({ y: lines.y[i], text })
}
```

`lines.y[i]` is each line's top and `lines.totalHeight` the block's height, so
a long text in a scroller draws only the lines in view: a binary search over
`y` finds the first one.

### Long texts

The words of a prepared text stay in the shared word cache, which holds a
long document's whole vocabulary, so preparing the same text again costs the
lookups only. The first prepare shapes every distinct word once: on the order
of 10 us a word on a desktop and 30 us on a mid-range phone. A document or a
license list of thousands of distinct words is then a stall of half a second
or more if it is prepared in one call. Prepare it a paragraph at a time, as
the reader reaches it:

```tsx
let paragraphs = licenses.split("\n\n")
let prepared: PreparedText[] = []
function linesOf(i: number, width: number) {
  prepared[i] ??= prepareText(paragraphs[i], font)
  return breakLines(prepared[i], width)
}
```

A scroller draws the paragraphs in view and the next few; a paragraph not
prepared yet can hold a height estimated from its length until it is. To
prepare a long text in one go, do it once behind a drawn screen (a heading,
a loading line), not on a frame that has to animate.

## Streamed text

Streamed text is text that grows a few words at a time: a chat answer, a
log, live captions. You can put it in one `<text>`. When the content
changes, the `<text>` prepares and breaks its lines again from the
paragraph where the change starts. A paragraph ends at a `\n`. The lines
before that paragraph keep their breaks and their glyphs. The `<text>`
draws only the lines that are near the screen. Thus an append costs the
last paragraph and the new words, not the full text.

Some changes still cost the full text:

- A paragraph with no `\n` in it. Each change to it breaks all of its
  lines again.
- A new width, or a change of the font. All lines break again.
- A change in the middle of the text. All lines from that paragraph to the
  end break again.

The full string also goes from JS to the engine on each change.

You can also put each paragraph or block in a `<text>` of its own, with a
`<For>` over the blocks. Only the last block changes. The engine does not
touch a block that is complete. But each change costs a layout-cache lookup
for each block in the same container. Thus keep each container to hundreds
of blocks: use one container for each message, not one for all of the
history. `examples/text-stream.tsx` shows the two forms.
