# @solidrt/components examples

Single-concept SolidRT patterns using @solidrt/components. Each file is a
complete, runnable app (ends in `render(() => <App />)`) demonstrating exactly
one thing - copy one and adapt it. For core primitives see
`@solidrt/core/examples`; for the component prop model see
`@solidrt/components/AGENTS.md`.

## Theme
- `theme-toggle.tsx` - a `Switch` flipping `setTheme` between `darkTheme` and
  `lightTheme`; every component recolors reactively, no remount.

## Lists
- `virtual-list.tsx` - 10,000 messages of unknown heights in a `VirtualList`,
  with only the rows near the viewport mounted. A tour glides, jumps to a row
  far away and inserts messages ahead of the ones on the screen; a header
  shows `visible()` and `mounted()`.

## Text
- `rich-text-lists.tsx` - bullets, numbers and three levels in a
  `RichTextEditor`, with a toolbar that toggles a list (`blockAttributes`,
  `formatBlock`) and changes the level (`indentBy`).

## Data
- `query-list.tsx` - an editable list over a reactive `createQuery`: one
  uncontrolled `TextInput` per row, keyed by the primary key, so the editors
  stay mounted across the write each keystroke makes; an `Add` button and a
  live count from a second query.
