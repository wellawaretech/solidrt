---
groups: Elements: elements window view text rect oval line path texture shader detached | Shared props: layout paint transforms transitions input | Text and GPU: line-breaks shaders gpu
---
# Core

`@solidrt/core` is the central package of SolidRT. It connects the
reactivity of SolidJS to the native rendertree. It contains:

- The elements.
- The layout.
- The input.
- The frames.
- The environment model. An app uses it to adapt to the device that it runs
  on.

If you learn only one layer, learn this one. The extensions and the tools
use Core, and you can replace them. Core is the part that changes least.
SolidRT is in alpha, thus Core can also change.

## Elements

There is no DOM. A JSX element is a node of the native rendertree. The
number of elements is small on purpose:

| Element | What it is for |
| --- | --- |
| [`<window>`](/core/window/) | The app window. An app has one window. It is the root of the tree. |
| [`<view>`](/core/view/) | Layout and input: boxes, flex containers, hit targets. |
| [`<text>`](/core/text/), [`<span>`](/core/text/#span) | A paragraph, and a part of it with its own style. |
| [`<rect>`](/core/rect/), [`<oval>`](/core/oval/), [`<line>`](/core/line/), [`<path>`](/core/path/) | Shapes. |
| [`<texture>`](/core/texture/) | A GPU texture: a decoded image, a camera frame, a shader target. |
| [`<shader>`](/core/shader/) | A box that a GPU program paints. |

Layout and paint are separate. This is the largest difference from HTML. A
`<view>` does not paint, thus it has no `backgroundColor`. To give a view a
background, put a `<d-rect>` behind the content. Without a size of its own, it
fills the view that it is in:

```tsx picture=boxed size=380x100
<view padding={16} alignItems="center">
  <d-rect color="#1b2440" radius={12} />
  <text color="white">Boxed</text>
</view>
```

![A word on a dark card](/images/core/boxed@2x.png)

Each element that paints also has a detached form: `<d-rect>`, `<d-path>`,
`<d-text>`, and so on. A `<view>` also has one: `<d-view>`. The coordinate
system of the parent gives the position of a detached element. The layout does
not. Thus, a change to a detached element does not start a layout pass. Use
[detached elements](/core/detached/) for backgrounds, for drawings, and for all
that moves in each frame.

## Reactivity

A prop is a reactive value, not a snapshot. When JSX reads a signal, one
native property subscribes to that signal. An update writes only that
property, and writes it directly. No component renders again, and there is no
virtual DOM to compare:

```tsx nocheck
let [x, setX] = createSignal(0)

<d-rect x={x()} w={40} h={40} color="tomato" />
```

The functions for reactivity and control flow come from SolidJS 2.0.
`@solidrt/core` exports them again. Thus, an app imports everything from one
place:

- `createSignal`, `createMemo`, `createEffect`, `createStore` and
  `onCleanup`.
- The control-flow components `For`, `Show`, `Switch`, `Match`, `Loading`
  and `Errored`.

Props are values, not accessors. Thus, the usual rules of Solid apply:

- Do not destructure props.
- Read a reactive value in the expression that uses it.

### Errors

An expression that calculates a prop or a child of an element can throw an
error. The runtime contains this error at that element:

- The element keeps its last good value.
- The runtime logs the error one time, with the node and the source line.
- The element recovers when the expression calculates a value again.

Some errors have no element that contains them, for example an error in an
effect or an error during the mount. Then an error window replaces the window
of the app. It shows the message and the stack, and it has a Reset button
that tries again. The reactive system continues to run in both cases.

To give a subtree its own fallback, use `<Errored>`.

## Layout

The layout is flexbox, plus a line-based subset of CSS grid. It applies to
the full element tree. The prop names are the CSS names: `flexDirection`,
`alignItems`, `justifyContent`, `gap`, `padding`, `width`, `position`, `top`.

The units are simpler than in CSS. A number is pixels. A percentage is
`pct(50)` or the string `"50%"`. `pct` is faster, because the runtime does not
parse a string:

```tsx nocheck
<view flexDirection="row" gap={8} padding={16}>
  <view width={pct(50)} />
</view>
```

`position` has only two values: `relative` and `absolute`. An absolute
element is positioned in its parent.

## Input

Pointer, wheel and key events are props on all elements:

- `onPointerDown`, `onPointerMove`, `onPointerUp`, `onPointerCancel`,
  `onPointerEnter` and `onPointerLeave`.
- `onWheel`.
- `onKeyDown` and `onKeyUp`.

An event starts at the hit leaf: the deepest element at the pointer. It goes
from there up to the root. `stopPropagation()` stops it.

A pointer ends with an up or with a cancel, but never with both. A cancel
tells you that the system took the touch away, for example for a back swipe or
for palm rejection. The cancel goes along the pressed path,
with the last position of the pointer. Thus, a press ends without its action,
and a drag ends without a fling.

A key event goes up in the same way. It starts at the focused node. When no
node has the focus, it starts at the window root. Thus, put the shortcuts for
the full app in `onKeyDown` on the window.

Coordinates are logical points. Thus, a handler reads the same numbers on a
high-density phone screen and on a desktop monitor.

### Time and predicted moves

Each pointer, wheel and key event has a `timeStamp`, in milliseconds. It is
the time when the input occurred, not the time when the handler ran. Use it
to measure a press, the time between two taps, or a speed.

A pointer move also has `predicted`. Touch arrives in batches. When a batch
is late, the runtime fills the frame with a predicted position, so that a
drag does not stop for a moment. That move has `predicted: true`.

Use a predicted move to draw. Do not use it for a value that you measure or
keep, for example a velocity or a stroke. If the finger stopped, the next
move gives its true position, with an earlier `timeStamp`.

### All the positions of a move

The runtime sends one move for each frame. A finger or a mouse can report more
than one position in that time, and many more if a frame is late.
`getCoalescedEvents()` gives a list of them. The oldest position is first, and
the position of the move itself is last. Each position is an event with its own
coordinates and its own `timeStamp`.

```tsx nocheck
<view onPointerMove={e => {
  for (let p of e.getCoalescedEvents()) stroke.push(p.localX, p.localY)
}} />
```

Use the list to draw a stroke or to measure a speed. To drag an element, use
only the move. The list contains the last 100 ms before the move. It is empty
for a predicted move.

### Text entry

Text goes to `onTextInput` of the focused node. The focus alone does not show
the on-screen keyboard. A tap on the field shows it, and so does a call to
`startTextInput()`. While a physical keyboard is attached, the on-screen
keyboard does not show.

## Frames and animation

`onFrame(callback)` runs before each painted frame. The callback gets the
frame time in ms, the frame count and the refresh rate of the display.
`onFrame` returns a function that stops it. It also stops when the reactive
scope that called it is disposed.

The runtime renders on demand. When nothing changes, there is no render loop,
and the app does no work:

```tsx nocheck
let [t, setT] = createSignal(0)
onFrame((tick) => setT(tick))

<d-view rotate={t() / 1000}>...</d-view>
```

## Environment and devices

Four sources tell you where the app runs. The first two are objects with
reactive fields:

| Source | What it tells you |
| --- | --- |
| `env` | The facts that the runtime sees: the system theme, the text scale, the orientation, the visibility, the connected input devices. |
| `capabilities` | What these facts make possible: hover, touch, a precise pointer, keyboard navigation, the size class of the window. |
| `Flux.capabilities` | The names of the runtime modules in this build. |
| `availability(name)` | If this platform has a facility: a file dialog, a link opener, the share sheet, the clipboard image, haptics. |

No runtime reports the text scale yet, thus `env.textScale` is 1 for now.

`availability(name)` is `"available"`, `"unavailable"` or `"unknown"`, and it
is reactive. Show a feature unless it is `"unavailable"`, and handle the
`NotSupportedError`. Do not guess from the operating system.

`permission(name)` tells you if the user lets the app use the camera or the
microphone. It is `"granted"`, `"denied"` or `"prompt"`, and it is reactive.
There is no call to request a permission. When the app opens the device, the
platform asks the user.

The other names are `exact-wake`, `notify` and `alarm`. For these, the platform
asks when the app schedules an exact wake, or shows its first notification or
alarm. `permission(name)` throws for a name that is off in `solidrt.uses`.
`exact-wake` and `alarm` are off by default.

### The window

The values of the window are also reactive: `windowSize()`, `safeArea()`,
`displayScale()`, `pointsPerMm()`, `keyboardHeight()` and `windowFocused()`.
`touch()` gives the touch tuning of the gesture recognizers. Refer to
[Input](/core/input/#logical-points).

### Runtime policies

The runtime selects some behaviors for the app: the frame pacing, the
cadence hold, the snapshot raster budget, the power preference, the garbage
collection, the touch tuning and the text rendering. These are the runtime policies. `runtimePolicies` lists them.

Each policy has a reader and a setter. The reader gives the value in force
and its `source`. The `source` tells who selected the value: the runtime,
the platform, the app or an environment variable. To return the choice to
the runtime, call the setter with `null`. The package file
`agents/runtime-policies.md` gives more data.

### Devices

The access to a device is reactive too. There is no imperative API. You
import a `create*` primitive from a subpath of Core:

```tsx nocheck
import { createCamera } from "@solidrt/core/camera"

let camera = createCamera()

<texture src={camera.texture()} fit="cover" />
```

The same pattern applies to `@solidrt/core/microphone`, `/audio`,
`/video`, `/text-input`, `/image`, `/color` and `/gpu`.

## Lifecycle

The runtime tells the app about the lifecycle of the platform. The
platform waits while the app does its work. The app decides what to do:

| Hook or value | What it tells you |
| --- | --- |
| `onBack` | The user wants to go back. |
| `onSuspend` | The platform suspends the app, and can stop it without notice. |
| `onQuit` | This instance of the app ends. |
| `env.launch` | How this process started. |
| `env.visibility` | If the app is on the screen. |

**`onBack`.** For navigation in the app, prevent the event. If you do not
prevent it, the default of the platform applies. On Android, the default is
`background()`: the system keeps the app behind the other apps. On the other
platforms, the default is `exit()`.

To go back from a control of the app, call `requestBack()`. It runs the same
handlers without the default of the platform. It returns `false` if no handler
prevented the event.

**`onSuspend`.** This hook runs when the user goes to a different app on
Android or iOS. It never runs on a desktop. Save the state of the session
here. The handler can be async: the runtime waits for the promise that it
returns, up to a deadline.

**`onQuit`.** This hook runs after `exit()`, when the window closes, or when
the Android activity finishes. The runtime waits in the same way, in the time
that the platform gives an app to close.

**`env.launch`.** The value is `"restored"` when the system ended the app on
its own and then made it again. The value is `"fresh"` when the user started
the app. The app decides if it loads the data that `onSuspend` saved.

**`env.visibility`.** Use this value to pause animation and audio. Do not use
it as the time to save data.

```tsx nocheck
onSuspend(() => file("session.json").write(JSON.stringify(state)))
if (env.launch === "restored") {
  state = await file("session.json").json()
}
```

### Loss of the GPU context

The GPU context can get lost, for example in these conditions:

- The driver resets or gets an update.
- A different process blocks the GPU.

The runtime recovers from this. It makes each GPU resource again, with the
same id, and the app continues to run. Images from `createImage` and all that
the runtime renders come back without work from the app.

Then `onContextRestored` runs. Its event names the resources that only the
app can fill again:

- The textures that the app made from pixels.
- The buffers.
- The manual render targets.

These resources draw empty until the app supplies their content.

The `guilty` field of the event tells if the driver found the cause in the
GPU work of the app. The cause is then a pass that ran longer than the hang
timeout of the driver. This timeout is approximately 2 s on Android and
Windows. The same pass causes the same fault again, thus decrease the load.
After three such resets in one minute, the runtime does not recover again. It
exits and names the cause.

### Links into the app

The operating system sends a link with a custom scheme to the app. A dev tool
can also send a link. The app gets the link as it is:

- `env.launchLink` is the link that started this run of the app. Without a
  link, it is `null`. After a hot reload, it is the location that the app
  reported last (refer to `reportLocation` in `sol:dev`).
- `onLink` runs when a link arrives while the app runs.

The app decides what a link means. A link is untrusted input: validate each
part before you use it. A router changes links into screens for you. Without a
router, parse the link in your code.

The scheme of a packed app is its appId (`com.example.app://settings`). On
Linux and Windows, no installer registers an app that is one executable. Call
`registerProtocolHandler()` there to make this copy of the app the handler of
the scheme. On Android, the package declares the scheme, and the call does
nothing. On macOS, the call throws an error, because only an app bundle can
declare a scheme. Thus, call it only on Linux and Windows.

When a link starts a second instance on a desktop, that instance gives the
link to the first instance and exits.

### Links out of the app

Use `openLink` to send the user out to a link: a store page, a website, a
`mailto:` address. The platform opens it in the app that handles it. The
promise resolves when the platform accepts the link. It rejects when the
platform refuses the link. A link with the scheme of the app comes back
through `onLink`. In `sol test`, the test host records the link and does not
open it.

```ts
await openLink("mailto:feedback@example.com")
```

### Share

Use `navigator.share` to give a file or a text to an app that the user
picks: a messenger, mail, a cloud drive. Give each file as a `File`. The
runtime writes a `File` of bytes to a file in the cache folder. For a file
in app storage, share `await file(path).blob()`. The target app reads the
file later, thus do not delete the file after the call.

The promise resolves when the user picks a target. It rejects with an
`AbortError` when the user closes the sheet.

Only Android has a share sheet for now. `availability("share")` tells if this
platform has one. Show the Share button unless it is `"unavailable"`.

```ts
let pixels = encodeImage(await captureSnapshot(boardNode))
let png = new File([pixels], "board.png", { type: "image/png" })
if (availability("share") !== "unavailable") {
  await navigator.share({ text: "My board", files: [png] })
}
```

## Reference

- **Elements.** Each [element](/core/elements/) has a page with examples and
  its props. The page also describes its detached form.
- **Shared props.** Many elements take the same props. These pages describe
  them: [Layout](/core/layout/), [Paint](/core/paint/),
  [Transforms](/core/transforms/), [Transitions](/core/transitions/) and
  [Input](/core/input/).
- **Text and GPU.** [Custom line breaks](/core/line-breaks/) is for text in a
  shape. [Shaders](/core/shaders/) and [GPU](/core/gpu/) are for your own GPU
  programs.

The types of `@solidrt/core` are in `types.d.ts`. Your editor shows them, with
more details for each prop.
