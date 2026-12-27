# TextDefaults

`<TextDefaults color={...} fontSize={...}>` sets the text style of the raw `<text>` and `<d-text>` elements written in it that do not set it themselves: `color`, `fontFamily`, `fontSize`, `fontWeight`, `fontStyle`, `fontStretch`, `letterSpacing`, `lineHeight`. It nests per key: the nearest wins, `undefined` takes the enclosing one and `null` clears the key back to the engine default. The components are styled by the theme: a `Text` takes the color only, and the others take nothing.

```jsx
import { TextDefaults, Text, theme } from "@solidrt/components"

<TextDefaults color={theme.color.onPrimary} fontSize={13}>
  <text>13 px, in the color for a filled surface</text>
  <text color="tomato">its own color, still 13 px</text>
  <Text>the same color, in the size of the theme</Text>
</TextDefaults>
```

It is core's `withTextDefaults` as an element; `textDefaults()` in core reads the values in effect, to spread into `measureText`. The `Window` sets the theme's body style this way.

The region is lexical, as a `<Density>` is: an element takes the defaults of the owner that builds it, so a portaled text keeps those of where it was written. Children resolved with `children()` in a component body above a `<TextDefaults>` that the same component returns are built outside it.
