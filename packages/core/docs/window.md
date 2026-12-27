# `<window>`

The `<window>` is the root of the app. An app has one window. All other elements
are in it.

```tsx
import { render } from "@solidrt/core"

render(() => (
  <window
    title="Clock"
    size={{ width: 480, height: 320 }}
    alignItems="center"
    justifyContent="center"
  >
    <d-rect color="#1b2440" />
    <text color="white" fontSize={48}>10:24</text>
  </window>
))
```

A `<window>` does not paint, as a [`<view>`](/core/view/). Put a `<d-rect>` in
it for the background. The `<window>` is a flex container, and its children are
in a column.

There is no detached form.

## Props

{{ element window }}

| Prop | Default | Description |
| --- | --- | --- |
| `children` | none | The elements of the app. |
| `title` | `"SolidRT"` | The title of the window. In the dev client, the default is the name of the app. |
| `size` | none | The size to ask for, in logical points. Only for a desktop. Refer to [Size](#size). |
| `fullscreen` | `false` | Fills the screen, without a title bar. |
| `shader` | none | A GPU program over the finished frame. Refer to [Shaders](/core/shaders/#window). |

The `<window>` also takes these props:

- [Layout](/core/layout/): `padding`, `alignItems`, `flexDirection` and the
  others. The box has the size of the window. Do not set `width`,
  `height` or `margin` on it.
- [Input](/core/input/): pointer, wheel and key handlers.
- [Transitions](/core/transitions/): `timeScale` applies to all motion in the
  app.

## Size

`size` is a request, not a limit:

- It applies when the value changes. The same value again does nothing.
- The user can always change the size of the window. The runtime does not
  change `size` then.
- A window that is full screen or maximized gets the size later, when it goes
  back to normal.
- Some window managers ignore it, for example one that puts windows in tiles.
- On Android and iOS the app always fills the screen.

`windowSize()` gives the actual size, and it is reactive. Use it, or
`capabilities.windowSizeClass`, to adapt the app. Refer to the
[guide](/guides/adapt/).

## Keys for the full app

Each key event ends at the `<window>`. Thus, handle the shortcuts of the app
here:

```tsx nocheck
<window onKeyDown={(event) => event.key === "/" && openSearch()}>
```

Refer to [Key events](/core/input/#key-events).
