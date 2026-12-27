# `<text>`

Also available as `<d-text>`, the [detached](/core/detached/) form.

A `<text>` is one paragraph. It wraps, aligns and cuts its lines. For a
different style in a part of the text, put a `<span>` in it:

```tsx picture=text size=380x120
<text color="#e5e7eb" fontSize={18} lineHeight={1.4}>
  Rain until noon, then{" "}
  <span color="#facc15" fontWeight={700}>sun</span>
  {" "}with a light wind from the{" "}
  <span fontStyle="italic">south-west</span>.
</text>
```

![A paragraph with a yellow word and an italic word](/images/core/text@2x.png)

Use `<d-text>` for a label that you draw at a position, for example in a chart.
`anchorX` sets which part of the text is at `x`:

```tsx picture=d-text size=380x120
<view height={80}>
  <d-line x1={170} y1={0} x2={170} y2={80} color="#475569" />
  <d-text
    x={170} y={0} anchorX="start" fontSize={16} color="white"
  >
    start
  </d-text>
  <d-text
    x={170} y={28} anchorX="middle" fontSize={16} color="white"
  >
    middle
  </d-text>
  <d-text
    x={170} y={56} anchorX="end" fontSize={16} color="white"
  >
    end
  </d-text>
</view>
```

![Three labels: to the right of a line, on it, and to the left of it](/images/core/d-text@2x.png)

Write the text as children. JSX removes the spaces at the end of a source line.
Use `{" "}` to keep one.

## Props

These props are for the full paragraph:

{{ element text d-text }}

| Prop | Default | Description |
| --- | --- | --- |
| `children` | none | The text, spans, and elements that stand in the line. |
| `color` | gray | The color or the gradient of the text. |
| `outline` | none | A line around the letters: `{ color, width }`. Refer to [Outline and blend mode](#outline-and-blend-mode). |
| `blendMode` | `"source-over"` | How the text combines with the pixels below it. Refer to [Outline and blend mode](#outline-and-blend-mode). |
| `textAlign` | `"left"` | Aligns the lines in the width of the text. With `anchorX` and no `w`, the default is the side of the anchor. |
| `maxLines` | no limit | Cuts the text after this number of lines. |
| `textOverflow` | `"clip"` | How a cut text ends. `"ellipsis"` adds three dots. Any other string goes in their place. |
| `overflowWrap` | `"anywhere"` | A word that is too long for the line breaks. With `"normal"`, it goes out of the box. |
| `textIndent` | `0` | Indents the first line, in pixels. A negative value indents all other lines. |
| `textWrap` | `"wrap"` | How the runtime selects the line breaks. Refer to [Line breaks](#line-breaks). |
| `balanceMaxLines` | `6` | The largest number of lines that `textWrap="balance"` balances. |

These style props are for a `<text>` and for a `<span>`:

{{ fields packages/core/src/types.d.ts TextRunProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `fontFamily` | `"sans"` | `"sans"`, `"serif"`, `"mono"`, or the name of a font of the app. An unknown name gives `"sans"`. |
| `fontSize` | `20` | The size, in pixels. |
| `lineHeight` | from the font | A multiple of `fontSize`, for example `1.4`. **It is not a number of pixels.** |
| `fontWeight` | `400` | The thickness of the letters. |
| `fontStyle` | `"normal"` | Selects the italic form. |
| `fontStretch` | `100` | The width of the letters, in percent. It needs a font with a width axis. |
| `letterSpacing` | `0` | Extra space after each character, in pixels. |
| `textDecoration` | `"none"` | Draws a line below the text, in the color of the text. |
| `textUnderlineOffset` | from the font | The distance from the baseline to the underline, in pixels. |
| `textDecorationThickness` | from the font | The thickness of the underline, in pixels. |

The two forms also take these props:

- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` animates a change of a prop,
  for example `color`.

A `<text>` does not get a style from the elements around it. There is no font
size that comes from a parent `<view>`. To set a style for all texts in a part
of the app, use [`withTextDefaults`](#text-defaults).

## `<span>`

A `<span>` gives a part of a `<text>` its own style. It has no box: it wraps
with the text around it. You can put a `<span>` in a `<span>`. It has no
detached form.

{{ element span }}

| Prop | Default | Description |
| --- | --- | --- |
| `children` | none | Text and other spans. |
| `color` | from its parent | The color or the gradient of this part. |

A `<span>` also takes the style props in the table above, and the
[input](/core/input/) props. A style that you do not set, or that you clear,
comes from the `<text>` or the `<span>` that it is in. A handler on a `<span>`
gets the events of its own words. Thus, a link in a text is a `<span>`:

```tsx picture=span size=380x80
<text color="#e5e7eb" fontSize={18}>
  Read the{" "}
  <span
    color="#60a5fa" textDecoration="underline" cursor="pointer"
    onPointerDown={() => console.log("license")}
  >
    license
  </span>{" "}
  before you continue.
</text>
```

![A sentence with an underlined link](/images/core/span@2x.png)

## Text defaults

`withTextDefaults(defaults, build)` sets a style for each `<text>` and
`<d-text>` that `build` makes. It returns the result of `build`:

```tsx
import { withTextDefaults } from "@solidrt/core"

let panel = withTextDefaults(
  () => ({ color: "#e5e7eb", fontFamily: "serif", fontSize: 16 }),
  () => (
    <view>
      <text>Uses the three defaults.</text>
      <text color="#facc15">Uses its own color.</text>
    </view>
  ),
)
```

`defaults` is a function. When a signal in it changes, the texts change. `build`
runs one time. Put content that changes in the JSX that `build` returns.

The components extension has this function as an element, `<TextDefaults>`. Refer
to [TextDefaults](/extensions/components/text-defaults/).

{{ decl packages/core/src/text-defaults.ts withTextDefaults }}

{{ decl packages/core/src/types.d.ts TextDefaultKey }}

{{ decl packages/core/src/types.d.ts TextDefaultsOptions }}

| Value of a key | Result |
| --- | --- |
| a value | The default for the texts in `build`. |
| `undefined` | The value of the `withTextDefaults` around this one. |
| `null` | No default. The texts use the default of the runtime. |

A prop that a text sets itself has priority. If you set that prop to `null` or
`undefined`, the text uses the default again. A `<span>` gets its style from its
`<text>`.

The runtime writes a default to each text as a usual prop. Thus, a change of a
default animates with the `transition` of the text.

The place where you write a text sets its defaults, not the place where it is
mounted. Thus, a text in a portal keeps the defaults of the component that
contains it.

`textDefaults()` returns the defaults at the place of the call, as a
`TextDefaultValues`. `TEXT_DEFAULT_KEYS` is the list of the keys. `measureText`,
`prepareText` and `warmText` do not use the defaults. To measure with them, put
`...textDefaults()` in the options.

## Outline and blend mode

`outline` draws a line around the letters. Use it for a text on a picture, or
for a title:

```tsx picture=text-outline size=380x170
<view gap={6} alignItems="center">
  <text
    fontSize={44} fontWeight={800} color="#facc15"
    outline={{ color: "#7c2d12", width: 3 }}
  >
    Level 7
  </text>
  <text
    fontSize={44} fontWeight={800} color="transparent"
    outline={{ color: "#60a5fa", width: 2 }}
  >
    Game over
  </text>
</view>
```

![A yellow title with a brown outline, and a title with an outline only](/images/core/text-outline@2x.png)

{{ fields packages/core/src/types.d.ts TextOutline }}

| Field | Description |
| --- | --- |
| `color` | The color of the line. |
| `width` | The width of the line, in the units of `fontSize`. `0` draws no line. A negative width throws an error. |

The full width of the line is outside the letters, and its corners are round.
The line is below all letters, and never shows through a letter. Thus, a text
with `color="transparent"` shows only its outline. The alpha of `color` and the
alpha of the outline have no effect on each other.

The spans and the underlines of the text get the same outline. The outline has
no effect on the layout, on the pointer events, or on `getBoundingBox`.

A change of the color costs nothing. A change of the width makes new glyphs.
Thus, do not change the width in each frame. A transition does not animate it.

{{ decl packages/core/src/types.d.ts TextBlendMode }}

`blendMode` combines the full text with the pixels below it, as one picture:
the letters, the spans, the underlines and the outline. The elements in its
lines have their own `blendMode`. A mode that is not `"source-over"` needs an
extra layer for the text.

The modes that `TextBlendMode` excludes clear the full box of a text, and not
only the shape of its letters. They throw an error. To cut a text out of the
pixels below it, use `"destination-out"`. Put the text and these pixels in one
[`<view>`](/core/view/#repaintboundary) with `repaintBoundary="snapshot"`. If
not, the text also cuts a hole in all that is behind them.

## Elements in a line

An element in a `<text>` stands in the line, as a word does. Use it for an icon.
Add margins for the space around it:

```tsx picture=text-inline size=380x80
<text color="#e5e7eb" fontSize={18}>
  The build is
  <oval
    width={12} height={12} color="#4ade80" marginLeft={8}
    marginRight={6}
  />
  green again.
</text>
```

![A sentence with a green dot in it](/images/core/text-inline@2x.png)

With `float="left"` or `float="right"`, the element goes to that side, and the
lines wrap around it. Refer to [Layout](/core/layout/#text).

## Line breaks

A `<text>` breaks its lines at the width of its box. `textWrap` selects how:

| Value | What it does |
| --- | --- |
| `"wrap"` | Fills each line. |
| `"balance"` | Makes the lines almost equal in length. Use it for headings. |
| `"pretty"` | Prevents a last line with only one word. |

`"balance"` is for short texts. A text with more lines than `balanceMaxLines`
wraps as with `"wrap"`. `Infinity` removes this limit, but then each change of
a long text costs more. A text that `maxLines` cuts is not balanced.

For text in a different shape than a box, refer to
[Custom line breaks](/core/line-breaks/).

## Position and size

A `<text>` gets its box from the [layout](/core/layout/). Its height follows
from its lines.

A `<d-text>` takes these props, in the coordinates of its parent:

{{ element d-text }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | The top left of the text. With `anchorX`, `x` is the anchor point. |
| `anchorX` | none | Puts the start, the middle or the end of each line at `x`. |
| `w` | [inherited](/core/detached/#inherited-box) | The width to wrap at. With `anchorX`, there is no default, and the text does not wrap. |
| `h` | from the lines | Changes only the height that `getBoundingBox` reports. |

Without `anchorX`, `textAlign="right"` aligns to the right side of the width
`w`, not to `x`. For a label that ends at `x`, use `anchorX="end"`.

## Text that grows

You can put a chat answer or a log in one `<text>`, and add to it. When the text
changes, the runtime works from the paragraph that changed to the end. A
paragraph ends at a `\n`. Thus, an addition costs the last paragraph, not the
full text.

These changes cost the full text:

- A new width, or a different font.
- A change in a text that has no `\n`.

You can also use one `<text>` for each paragraph, in a `<For>`. Then keep the
number of paragraphs in one view below some hundreds. The example
`packages/core/examples/text-stream.tsx` shows both.
