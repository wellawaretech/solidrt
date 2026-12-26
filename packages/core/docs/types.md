# Types

These are the aliases that the props of the elements share.

## Color

{{ decl packages/core/src/types.d.ts Color }}

The `color` prop of an element also takes a `Gradient` from
`createLinearGradient` or `createRadialGradient`. The position of a gradient stop is a number from 0 to
1, not a percentage.

## Percentages

{{ decl packages/core/src/types.d.ts Pct }}

`pct(50)` writes a percentage as a value. The value is branded. Thus, you
cannot use a percentage as a number of pixels by accident. The layout props
also take the string form `"50%"`.

In a layout prop, a percentage resolves as in CSS. For example, `width` is a
percentage of the containing block. In a transform origin, a percentage
resolves against the box of the element.

## Children

{{ decl packages/core/src/types.d.ts Children }}

The element type is the type of SolidJS. Thus, the control-flow components
(`For`, `Show`, `Switch`) return a value that the JSX types accept.

## JSX plumbing

One declaration only tells TypeScript which prop gets the JSX children. An app
does not refer to it:

{{ decl packages/core/src/types.d.ts ElementChildrenAttribute }}
