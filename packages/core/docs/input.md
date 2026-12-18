# Input

Pointer, wheel, key and text events are props on any element. There is no
`addEventListener` and no event registry: a handler prop is the subscription.

Events travel from the hit leaf up to the root, and `stopPropagation()` ends
the walk.

## Handlers

{{ decl packages/core/src/types.d.ts InputProps }}

`pointerEvents="none"` takes an element out of hit testing, and the walk skips
it as an ancestor too, so the `parentX`/`parentY` of an event stay in the frame
you would expect.

Focus is explicit: `setFocus(node)` moves it, `onFocus`/`onBlur` report it,
and `focusable` only marks an element as a candidate for `getFocusables()`,
so a focus-navigation scheme (a component set's, or your own) can enumerate
targets without the runtime imposing one.

## Pointer events

Coordinates are logical points, so a handler reads the same numbers on a
high-density phone screen as on a desktop monitor. Three frames are reported,
which is what makes drag idioms short:

{{ decl packages/core/src/types.d.ts PointerEvent }}

The drag idiom is `x = parentX - grab offset`, taking the grab offset from
`localX`/`localY` at pointer down.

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

- `"platform"`: the operating system supplies the values. Android
  supplies them (`ViewConfiguration`): the touch slop for the tap slop
  and the pan slop, the double-tap slop, and the minimum fling velocity
  for the swipe velocity. Android has no swipe distance, thus the swipe
  distance stays the runtime constant. The values follow the display
  scale.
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

Key events use the W3C UI Events vocabulary: `key` is the logical,
layout-dependent value (`"a"`, `"!"`, `"Enter"`, `"ArrowLeft"`), and `code` is
the physical key position (`"KeyA"`, `"Digit1"`).

{{ decl packages/core/src/types.d.ts KeyEvent }}

Routing differs from pointer events in where the walk starts: keydown and
keyup dispatch along the focused node's ancestor chain and always end at the
window root, and with nothing focused they go to the window root alone.
`<window onKeyDown>` is therefore the app-global shortcut point.

## Text entry

Printable characters do not arrive as key events. Text entry goes to the
focused node's `onTextInput`:

{{ decl packages/core/src/types.d.ts TextEvent }}

Focusing a field never raises the on-screen keyboard by itself. A tap on the
field does, or an explicit `startTextInput()`, and never while a physical
keyboard is attached. `textInputHints` on the node is read when a session
starts.
