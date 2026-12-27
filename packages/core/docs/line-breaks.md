# Custom line breaks

A [`<text>`](/core/text/) wraps in a box. For other shapes, the app breaks the
lines itself, over words that the engine shaped one time. For example:

- Text that fills a shape.
- Text that goes around an obstacle that is not in the flow.
- Text that continues in the next column.
- Text with a size that you select to fit a box.
- Text that you place one glyph at a time.

```tsx nocheck
let prepared = prepareText(article, { fontSize: 16, lineHeight: 1.4 })
let cursor = 0
// The bands can have any width, in any order.
for (let band of bands) {
  let line = layoutNextLine(prepared, cursor, band.w)
  if (!line) break
  let text = prepared.text.slice(line.start, line.end)
  lines.push({ ...band, w: line.width, text })
  // The next band continues here.
  cursor = line.cursor
}
```

## Prepare the text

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

## Break one line at a time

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

## Glyphs and styles

`carets: true` adds the x position of each grapheme in each unit, from the same
shaping. These positions include the kerning. Use them to place or animate
single glyphs. If you measure one character at a time, you do not get the
kerning.

`runs` changes the style of ranges of the text. A unit that crosses the
boundary of a run comes back as more than one piece. The pieces stay together:
they are always on the same line.

## Break all lines at once

When all lines have the same width, use `breakLines`. It breaks the full text
in one native call, with the line breaker of `<text>`. It returns the lines in
columns:

```tsx nocheck
let lines = breakLines(prepared, width)
for (let i = 0; i < lines.length; i++) {
  let start = prepared.start[lines.from[i]]
  let end = prepared.end[lines.to[i] - 1]
  rows.push({ y: lines.y[i], text: prepared.text.slice(start, end) })
}
```

`lines.y[i]` is the top of each line. `lines.totalHeight` is the height of the
block. Thus, a scroller with a long text can draw only the lines that are in
view. To find the first line, do a binary search over `y`.

## Long texts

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
