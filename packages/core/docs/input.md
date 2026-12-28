# Input

Pointer, wheel, key and text events are props on all elements. There is no
`addEventListener`, and there is no registry of events. A handler prop is the
subscription.

An event goes from the hit leaf up to the root. `stopPropagation()` stops it.
Enter and leave are different: each element gets its own.

## Handlers

{{ fields packages/core/src/types.d.ts InputProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `onPointerDown`, `onPointerUp` | none | A finger or a button goes down, and up. |
| `onPointerMove` | none | The pointer moves. |
| `onPointerEnter`, `onPointerLeave` | none | The pointer enters the element, and leaves it. |
| `onPointerCancel` | none | The system took the pointer away, for example for a back swipe. No up follows. |
| `onWheel` | none | The mouse wheel or the touchpad scrolls. |
| `onKeyDown`, `onKeyUp` | none | A key goes down, and up. Refer to [Key events](#key-events). |
| `onTextInput` | none | The user enters text. Refer to [Text entry](#text-entry). |
| `onFocus`, `onBlur` | none | The element gets the focus, and loses it. |
| `focusable` | `false` | Puts the element in the list of `getFocusables()`. |
| `pointerEvents` | from the parent | `"auto"` makes the element and its children targets. `"none"` lets the pointer go through all of them. `"all"` makes them one target. |
| `cursor` | the arrow | The mouse cursor over the element: the name of a shape, `"none"`, or a cursor from `createCursor`. |
| `textInputHints` | from the system | Settings for the keyboard: `type`, `capitalize`, `autocorrect` and `multiline`. |

There is no `onClick`. An up also comes at the end of a drag. For a button, use
`createTap`:

```tsx
import { createTap } from "@solidrt/core"

function Button(props: { label: string; onTap: () => void }) {
  let tap = createTap({ onTap: () => props.onTap() })
  return (
    <view
      ref={tap.ref}
      {...tap.handlers}
      padding={12}
      cursor="pointer"
    >
      <d-rect
        color={tap.pressed() ? "#1d4ed8" : "#3b82f6"}
        radius={8}
      />
      <text color="white">{props.label}</text>
    </view>
  )
}
```

Core also has `createDoubleTap`, `createLongPress`, `createPan`, `createSwipe`
and `createTransform` (move, pinch and turn with two fingers).

These two props are also on all elements:

{{ fields packages/core/src/types.d.ts NodeProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `label` | none | A name for tests and tools: `find({ label })` finds the element. It has no effect on the screen. |
| `pixelSnap` | `true` | `false` stops the rounding to whole pixels, for this element and all in it. Refer to [Pixel snapping](/guides/animation/#pixel-snapping). |

`pointerEvents="none"` removes an element from the hit test. The path of an
event also does not include that element as an ancestor. Thus, the
`parentX`/`parentY` of an event stay in the coordinates that you expect. A child
with `"auto"` or `"all"` is a target again.

The focus is explicit:

- `setFocus(node.id)` moves the focus.
- `onFocus` and `onBlur` report it.
- `focusable` only marks an element as a candidate for `getFocusables()`.

A component set, or your own code, can use `getFocusables()` to list the
targets for focus navigation. The runtime does not select a navigation scheme
for you.

## Pointer events

Coordinates are logical points. Thus, a handler reads the same numbers on a
high-density phone screen and on a desktop monitor. An event gives the
position in three frames of reference. This makes the code for a drag short:

{{ fields packages/core/src/types.d.ts PointerEvent }}

| Field | Description |
| --- | --- |
| `clientX`, `clientY` | The position in the window. |
| `localX`, `localY` | The position in the element that has the handler. The two are `null` if no point of the element is below the pointer, for example with a `scale` of 0. This can occur only during a press and when the pointer leaves. |
| `parentX`, `parentY` | The position in the parent of that element: the coordinates of its own `x` and `y`. The two are `null` if no point of the parent is below the pointer. |
| `movementX`, `movementY` | The movement after the previous move event. |
| `pointerId` | The number of the finger or the mouse. |
| `pointerType` | The type of the pointer. |
| `button` | The button that went down or up. `0` is the primary button. |
| `shiftKey`, `ctrlKey`, `altKey`, `metaKey` | If the user holds this key. |
| `timeStamp` | When the input occurred, in ms. Compare it only with other events. |
| `predicted` | `true` for a move that the runtime predicted. Refer to [Predicted moves](/core/#time-and-predicted-moves). |
| `getCoalescedEvents` | Gives a list of the positions that a move contains. Refer to [All the positions of a move](/core/#all-the-positions-of-a-move). |
| `target` | The id of the deepest element at the pointer. |
| `currentTarget` | The id of the element whose handler runs. |
| `stopPropagation` | Stops the event. The elements around this one do not get it. |
| `preventDefault` | Pointer down only. The runtime then does not change the focus and does not show the on-screen keyboard. |

To drag an element, use `x = parentX - grab offset`. Get the grab offset from
`localX`/`localY` at the pointer down.

A wheel event has the same fields as a pointer event. These are new or
different:

{{ fields packages/core/src/types.d.ts WheelEvent }}

| Field | Description |
| --- | --- |
| `deltaX`, `deltaY` | How far to scroll, in pixels. |
| `localX`, `localY`, `parentX`, `parentY` | The same positions as in a pointer event, but never `null`. |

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

{{ fields packages/core/src/touch.ts TouchMetrics }}

| Field | Without a platform value | Description |
| --- | --- | --- |
| `tapSlop` | `10` | How far a finger can move in a tap. |
| `panSlop` | `8` | How far a finger moves before a drag starts. |
| `doubleTapSlop` | `100` | The largest distance between the two taps of a double tap. |
| `swipeMinDistance` | `24` | The smallest distance of a swipe. |
| `swipeMinVelocity` | `300` | The lowest speed of a swipe, in points per second. |
| `source` | `"runtime"` | Where the values come from. |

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

{{ fields packages/core/src/types.d.ts KeyEvent }}

| Field | Description |
| --- | --- |
| `key` | The logical value of the key. |
| `code` | The physical position of the key. |
| `repeat` | `true` when the user holds the key and the event repeats. |
| `shiftKey`, `ctrlKey`, `altKey`, `metaKey` | If the user holds this key. |
| `timeStamp` | When the input occurred, in ms. Compare it only with other events. |
| `target` | The id of the element with the focus, or of the window. |
| `currentTarget` | The id of the element whose handler runs. |
| `stopPropagation` | Stops the event. The elements around this one do not get it. |

A key event starts at a different place than a pointer event. The keydown and
the keyup start at the focused node, go through its ancestors, and always end
at the window root. When no node has the focus, they go only to the window
root. Thus, use `<window onKeyDown>` for the shortcuts of the full app.

## Text entry

Do not use key events to get text. The printable characters that a user
enters go to `onTextInput` of the focused node:

{{ fields packages/core/src/types.d.ts TextEvent }}

| Field | Description |
| --- | --- |
| `text` | The characters that the user entered. |

The focus alone does not show the on-screen keyboard. A tap on the field shows
it, and so does a call to `startTextInput()`. While a physical keyboard is
attached, the on-screen keyboard does not show. The runtime reads
`textInputHints` of the node when a text session starts.
