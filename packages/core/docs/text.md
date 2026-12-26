# Text

`<text>` is a shaped paragraph, and `<span>` is a styled run in it. The engine
does the layout and the shaping of the text itself. There is no browser. A
paragraph is one element, and it wraps, aligns and truncates as one unit.

```tsx
<text fontSize={16} maxLines={2} textOverflow="ellipsis">
  Weather for <span fontWeight={700}>Tuesday</span>
</text>
```

## Run style

These are the style props of a run. On `<text>`, they are the defaults of the
paragraph. On `<span>`, they override these defaults.

{{ decl packages/core/src/types.d.ts TextRunProps }}

The cascade is only in the paragraph. A span inherits from the span that it is
in, and then from the `<text>`. No style goes through the element tree. Thus,
there is no font size that comes from a parent `view`.

`lineHeight` is different from the usual CSS value. It is a multiplier of
`fontSize`, not a number of pixels.

## text

{{ decl packages/core/src/types.d.ts TextProps }}

The props for the full paragraph are here:

| Prop | What it does |
| --- | --- |
| `textAlign` | Aligns the lines. |
| `maxLines`, with `textOverflow` | Cuts the text after a number of lines. |
| `textIndent` | Indents the first line. |
| `textWrap` | Selects the quality of the line breaks. Use `"balance"` for headings. Use `"pretty"` to prevent a last line with only one word. |

`textWrap="balance"` is for a few lines. A text that breaks into more lines
than `balanceMaxLines` keeps its usual lines, as `"wrap"` gives them. The
default limit is 6. Set a larger number to balance a longer text. Set
`Infinity` to balance a text of any length. Then each change to the text
breaks all of its lines again, one time for each balancing step. The tree
record of the text tells you the result of its last layout: `balanced` is
`false` when the limit stopped the balancing. It is also `false` when
`maxLines` cut the text, because a cut text is not balanced.

An element that is a child of a `<text>` is an inline atom. The
[layout](/core/layout/) props `float` and `clear` apply to it. An atom with
`float` leaves the flow, and the lines that it overlaps wrap around it.

## span

{{ decl packages/core/src/types.d.ts SpanProps }}

A span is always inline: it is a run of the text, and it can go over more than
one line. Its children are text and other spans. It has
no layout box, thus it has no detached form.

The pointer handlers on a span apply to the boxes of its text, on each line
that the span is on. The events then go up to the spans around it and to the
text.

## Line breaking in app code

A `<text>` wraps in a box. For other shapes, the app breaks the lines itself,
over words that the engine shaped one time. For example:

- Text that fills a shape.
- Text that goes around an obstacle that is not in the flow.
- Text that continues in the next column.
- Text with a size that you select to fit a box.
- Text that you place one glyph at a time.

```tsx nocheck
let prepared = prepareText(article, { fontSize: 16, lineHeight: 1.4 })
let cursor = 0
for (let band of bands) {                        // any widths, in any order
  let line = layoutNextLine(prepared, cursor, band.w)
  if (!line) break
  lines.push({ ...band, w: line.width, text: prepared.text.slice(line.start, line.end) })
  cursor = line.cursor                            // the next box continues here
}
```

`prepareText` returns the wrap units of the paragraph. A unit is a word and
the whitespace after it. The result has `prepared.length` units, and it is in
columns:

| Column | What it is |
| --- | --- |
| `advance[i]` | The width of the unit, with the whitespace after it. |
| `width[i]` | The width of the ink, without the whitespace after it. |
| `ascent[i]`, `descent[i]` | The height above and below the baseline. |
| `start[i]`, `end[i]` | The position of the unit in the text. |
| `hardBreak[i]` | If the unit ends at a hard line break. |

`layoutNextLine` is a greedy line breaker over these numbers. It fills one
line to the width that you give, and it returns the cursor for the next line.
Thus, you can do these things:

- To fill a circle, give the width of the circle at each line.
- To fill columns, use the same loop with a new box.
- To make a headline fit, try different sizes in a loop.

Draw each line as a `<d-text>` with exactly its own text, in the same font.

The engine shapes the words only one time. It keeps them in the shared word
cache, and the lines that you draw use this cache too. Thus, you can break
three paragraphs again in each frame while a shape moves. This costs
arithmetic, not a layout.

`carets: true` adds the x position of each grapheme in each unit, from the same
shaping. These positions include the kerning. Use them to place or animate
single glyphs. If you measure one character at a time, you do not get the
kerning.

`runs` changes the style of ranges of the text. A unit that crosses the
boundary of a run comes back as more than one piece. The pieces stay together:
they are always on the same line.

When all lines have the same width, use `breakLines`. It breaks the full text
in one native call, with the line breaker of `<text>`. It returns the lines in
columns:

```tsx nocheck
let lines = breakLines(prepared, width)            // or { textWrap: "balance" }
for (let i = 0; i < lines.length; i++) {
  let text = prepared.text.slice(prepared.start[lines.from[i]], prepared.end[lines.to[i] - 1])
  rows.push({ y: lines.y[i], text })
}
```

`lines.y[i]` is the top of each line. `lines.totalHeight` is the height of the
block. Thus, a scroller with a long text can draw only the lines that are in
view. To find the first line, do a binary search over `y`.

### Long texts

The words of a prepared text stay in the shared word cache. The cache is large
enough for all the different words of a long document. Thus, when you prepare
the same text again, you pay only for the lookups.

The first call shapes each different word one time. This takes approximately
10 us for each word on a desktop, and 30 us on a mid-range phone.
Some documents and license lists have thousands of different words. If you
prepare such a text in one call, the app can stop for half a second or more.
Prepare it one paragraph at a time, when the reader gets to that paragraph:

```tsx nocheck
let paragraphs = licenses.split("\n\n")
let prepared: PreparedText[] = []
function linesOf(i: number, width: number) {
  prepared[i] ??= prepareText(paragraphs[i], font)
  return breakLines(prepared[i], width)
}
```

A scroller draws the paragraphs that are in view and the next few. For a
paragraph that you did not prepare yet, estimate the height from its length.

You can also prepare a long text in one call. Do this one time, while a drawn
screen shows a heading or a loading line. Do not do it in a frame that must
animate.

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
