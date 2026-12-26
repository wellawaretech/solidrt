# Input

Pointer, wheel, key and text events are props on all elements. There is no
`addEventListener`, and there is no registry of events. A handler prop is the
subscription.

An event goes from the hit leaf up to the root. `stopPropagation()` stops it.

## Handlers

{{ decl packages/core/src/types.d.ts InputProps }}

`pointerEvents="none"` removes an element from the hit test. The path of an
event also does not include that element as an ancestor. Thus, the
`parentX`/`parentY` of an event stay in the coordinates that you expect.

The focus is explicit:

- `setFocus(node)` moves the focus.
- `onFocus` and `onBlur` report it.
- `focusable` only marks an element as a candidate for `getFocusables()`.

A component set, or your own code, can use `getFocusables()` to list the
targets for focus navigation. The runtime does not select a navigation scheme
for you.

## Pointer events

Coordinates are logical points. Thus, a handler reads the same numbers on a
high-density phone screen and on a desktop monitor. An event gives the
position in three frames of reference. This makes the code for a drag short:

{{ decl packages/core/src/types.d.ts PointerEvent }}

To drag an element, use `x = parentX - grab offset`. Get the grab offset from
`localX`/`localY` at the pointer down.

{{ decl packages/core/src/types.d.ts WheelEvent }}

## Logical points

A logical point is the unit of the platform:

- On Android, one point is one dp.
- On iOS, one point is one UIKit point.
- On a desktop, one point is one logical pixel at the display scale.

The physical size of a point is different on each platform and on each
device. Thus a constant in logical points is not a physical size.

The gesture recognizers measure a finger against the touch tuning: the
tap slop, the pan slop, the double-tap slop and the swipe limits.
`runtimePolicies.touch` (or `touch()`) gives the tuning in effect. Its
`source` field tells where the values come from:

- `"platform"`: the operating system supplies the values. Only Android
  supplies them (`ViewConfiguration`). The touch slop gives the tap slop and
  the pan slop. The double-tap slop gives the double-tap slop. The minimum
  fling velocity gives the swipe velocity. Android has no swipe distance,
  thus the swipe distance stays the runtime constant. The values follow the
  display scale.
- `"runtime"`: the operating system supplies no values. The recognizers
  use the fixed constants of the runtime in logical points. iOS, the
  desktops and a test window without the `touch` option use these. UIKit
  supplies no values, and the constants are in iOS points.
- `"app"`: the app overrides the values with `setTouch`.

{{ decl packages/core/src/touch.ts TouchMetrics }}

To override a value, call `setTouch({ tapSlop: 16 })`. The fields that you
do not name keep their values. To remove the override, call
`setTouch(null)`. A mouse or a pen does not use the touch tuning. For a
mouse or a pen, the recognizers always use the fixed constants.

`env.pointsPerMm` (or `pointsPerMm()`) gives the logical points per
millimetre on the display of the window. The value is the mean of the
horizontal and the vertical density. The value changes when the window
moves to a different display, or when the scale or the mode of the
display changes.

The value is `null` when the operating system does not know the physical
size of the display. The value is also `null` when the reported size is
not possible. `null` is a usual value. Your app must handle `null`. The
runtime never guesses a density.

| Platform | Source | `null` when |
|---|---|---|
| Android | `DisplayMetrics.xdpi` and `ydpi` | the device reports its density bucket, not the panel |
| Windows | `GetDpiForMonitor`, raw DPI | the reported value is not possible |
| macOS | `CGDisplayScreenSize` | the display has no EDID |
| Linux, Wayland | the EDID of the one enabled DRM connector | there is more than one display, or the display does not use the resolution of its panel |
| Linux, X11 | none | always |
| iOS | none | always |

A millimetre is not useful on a TV, because the viewer is far from the
screen. A millimetre is also not useful for a mouse. Use the density only
for a finger on a touch screen.

## Key events

Key events use the names of the W3C UI Events standard. `key` is the logical
value, which follows the keyboard layout (`"a"`, `"!"`, `"Enter"`,
`"ArrowLeft"`). `code` is the physical position of the key (`"KeyA"`,
`"Digit1"`).

{{ decl packages/core/src/types.d.ts KeyEvent }}

A key event starts at a different place than a pointer event. The keydown and
the keyup start at the focused node, go through its ancestors, and always end
at the window root. When no node has the focus, they go only to the window
root. Thus, use `<window onKeyDown>` for the shortcuts of the full app.

## Text entry

Do not use key events to get text. The printable characters that a user
enters go to `onTextInput` of the focused node:

{{ decl packages/core/src/types.d.ts TextEvent }}

The focus alone does not show the on-screen keyboard. A tap on the field shows
it, and so does a call to `startTextInput()`. While a physical keyboard is
attached, the on-screen keyboard does not show. The runtime reads
`textInputHints` of the node when a text session starts.
