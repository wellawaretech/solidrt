---
order: vocabulary elements drawing text detached layout transforms input shaders gpu types
---
# Core

`@solidrt/core` is the spine of SolidRT. It links SolidJS reactivity
to the native rendertree: an element vocabulary, layout, input, frames, and
the environment model for adapting to the device you are running on.

If you only learn one layer, learn this one. Extensions and tools are built
on it and are replaceable; Core is the part that changes least (SolidRT is
in alpha, so "least" is not "never").

## Elements

There is no DOM. JSX elements are native rendertree nodes, and the
vocabulary is deliberately small:

| Element | Purpose |
| --- | --- |
| `window` | The app window. One per app, the root of the tree. |
| `view` | Layout and input. Boxes, flex containers, hit targets. |
| `text`, `span` | A shaped paragraph, and a styled run inside it. |
| `rect`, `oval`, `line`, `path` | Painted shapes. |
| `texture` | A GPU texture: a decoded image, a camera frame, a shader target. |

Layout and paint are separate jobs, which is the one place the vocabulary
diverges sharply from HTML. A `view` never paints, so there is no
`backgroundColor`; you put a `rect` behind the content, and by default a
shape fills the layout box it sits in:

```tsx
<view padding={16} alignItems="center">
  <rect color="#1b2440" radius={12} />
  <text color="white">Boxed</text>
</view>
```

Each painting element also has a detached twin: `d-view`, `d-rect`,
`d-path`, `d-text`, and so on. Detached elements are positioned by their
parent's coordinate system rather than by layout, so changing one costs no
reflow. Use them for anything that moves at animation frequency.

## Reactivity

Props are reactive values, not snapshots. A signal read inside JSX
subscribes exactly one native property to exactly one signal, and an update
writes that property directly. Nothing re-renders, and there is no virtual
DOM to diff:

```tsx
let [x, setX] = createSignal(0)

<d-rect x={x()} w={40} h={40} color="tomato" />
```

The reactive and control-flow vocabulary comes from SolidJS 2.0 and is
re-exported from `@solidrt/core`, so an app imports everything from one
place: `createSignal`, `createMemo`, `createEffect`, `createStore`,
`onCleanup`, and the control-flow components `For`, `Show`, `Switch`,
`Match`, `Loading`, `Errored`.

Because props are values rather than accessors, the usual Solid rules apply:
do not destructure props, and read reactive values inside the expression
that uses them.

An error thrown while computing an element's props or a child expression is
contained at that element: it keeps its last good value, the error is logged
once with the node and source line, and the element recovers when the
expression computes again. An error nothing claims (a throwing effect, an
error during mount) replaces the app's window with an error window showing
the message and stack, with a Reset that retries; the reactive system keeps
running either way. `<Errored>` gives a subtree its own fallback.

## Layout

Layout is flexbox, plus a line-based subset of CSS grid, over the whole
element tree. Prop names match CSS: `flexDirection`, `alignItems`,
`justifyContent`, `gap`, `padding`, `width`, `position`, `top`.

Units are simpler than CSS. A bare number is pixels; a percentage is
`pct(50)`, a branded value rather than a parsed string:

```tsx
<view flexDirection="row" gap={8} padding={16}>
  <view width={pct(50)} />
</view>
```

`position` has `relative` and `absolute` only, and an absolute element does
not itself become a containing block: it resolves against the nearest
ancestor with `position="relative"`.

## Input

Pointer, wheel, and key events are props on any element:
`onPointerDown`, `onPointerMove`, `onPointerUp`, `onPointerCancel`,
`onPointerEnter`, `onPointerLeave`, `onWheel`, `onKeyDown`, `onKeyUp`.
Events travel from the hit leaf up to the root, and `stopPropagation()`
ends the walk. A pointer ends with an up or a cancel, never both: the
cancel is the system taking the touch away (a back swipe, palm rejection),
delivered along the pressed path with the pointer's last position, so a
press ends without firing and a drag ends without a fling. Key events
bubble the same way, starting at the focused node - or at the window root
when nothing is focused, so `onKeyDown` on the window is where app-global
shortcuts live.

Every input event carries `timeStamp`, in milliseconds: when the input
happened, not when the handler ran. Time a press, the gap between two taps
or a speed with it. A pointer move also carries `predicted`. Touch arrives
in batches, and when one is late the runtime bridges the frame with a
predicted position so a drag does not stall; that move has `predicted:
true`. Draw with it, but leave it out of anything you measure or keep, such
as a velocity or a stroke: if the finger had stopped, the next move reports
where it really is, with an earlier `timeStamp`.

Text entry goes to the focused node's `onTextInput`. Focusing a field never
raises the on-screen keyboard by itself - a tap on the field (or an explicit
`startTextInput()`) does, and never while a physical keyboard is attached.

Coordinates are logical points, so a handler reads the same numbers on a
high-density phone screen as on a desktop monitor.

## Frames and animation

`onFrame(callback)` runs before every painted frame with the frame time in
ms, the frame count, and the display refresh rate; it returns a disposer and
cleans itself up with the reactive scope it was called in. Rendering is
demand-driven: the runtime does not spin a render loop when nothing changed,
so an idle app is genuinely idle.

```tsx
let [t, setT] = createSignal(0)
onFrame((tick) => setT(tick))

<d-view rotate={t() / 1000}>...</d-view>
```

## Environment and devices

`env` and `capabilities` describe where the app is running: `env` is what
is observed (system theme, text scale, orientation, visibility, connected
input devices), `capabilities` what follows from it for behavior (hover,
touch, precise pointer, keyboard navigation, window size class). Which
runtime modules are in this build is `Flux.capabilities`, by name. Which
platform facilities this platform has (a file dialog, a link opener, the
share sheet, the clipboard image, haptics) is `availability(name)`. It is
`"available"`, `"unavailable"` or `"unknown"`, and it is reactive. Show a
feature unless it is `"unavailable"`, and handle the `NotSupportedError`.
Do not guess from the OS. Whether the user gives permission for the
camera or the microphone is `permission(name)`. It is `"granted"`,
`"denied"` or `"prompt"`, and it is reactive. There is no request call:
when the app opens the device, the platform asks the user.

Window-shaped values are reactive too: `windowSize()`, `safeArea()`,
`displayScale()`, `pointsPerMm()`, `keyboardHeight()`, `windowFocused()`.
The touch tuning of the gesture recognizers is `touch()`. Refer to
[Input](/core/input/#logical-points).

The runtime selects some behaviors for the app: the frame pacing, the
cadence hold, the snapshot raster budget, the touch tuning and the text
rendering. These are the runtime policies. `runtimePolicies` lists them.
Each policy has a reader and a setter. The reader gives the value in force
and its `source`. The `source` tells who selected the value: the runtime,
the platform, the app or an environment variable. To return the choice to
the runtime, call the setter with `null`. The package file
`agents/runtime-policies.md` gives more data.

Device access follows the same reactive shape, as `create*` primitives
imported from Core subpaths rather than an imperative API:

```tsx
import { createCamera } from "@solidrt/core/camera"

let camera = createCamera()

<texture src={camera.texture()} fit="cover" />
```

The same pattern covers `@solidrt/core/microphone`, `/audio`,
`/text-input`, `/image`, `/color`, and `/gpu`.

## Lifecycle

The runtime reports the platform's lifecycle facts and holds the platform
open while the app acts on them; what to do with them is the app's policy.
`onBack` is the user's back intent (prevent it for in-app navigation, or let
it fall through to the platform's default: `background()` on Android, where
the system keeps the app behind the others, `exit()` elsewhere). `onSuspend` fires when the app is being
suspended and may be killed without notice (switching away on Android or
iOS; never on desktop): persist session state there, async is fine, the
runtime waits for the returned promise up to its deadline. `onQuit` fires
when this app instance is ending (`exit()`, the window closing, the Android
activity finishing) and waits the same way, inside the platform's close
budget. `env.launch` says how this process came to run: "restored" when the
system recreated the app from a session it ended on its own, "fresh" for a
launch the user started. Whether to load what `onSuspend` saved is the app's
call. `env.visibility` is only whether anything is on screen, for pausing
animation and audio, not the persistence moment.

A GPU context loss (a driver reset or update, the GPU hung by another
process) is the runtime's to survive: it rebuilds every GPU resource behind
the same ids and the app keeps running. `onContextRestored` then names what
only the app can bring back - textures it created from pixels, buffers,
manual render targets - which draw empty until re-supplied; images from
`createImage` and everything the runtime renders itself come back on their
own. The event's `guilty` says the driver blamed the app's own GPU work (a
pass past its hang timeout, about 2 s on Android and Windows): the same
pass drawn again faults again, so lower the load, since after three such
resets within a minute the runtime stops recovering and exits with the
cause named.

A link from outside (a custom scheme link the OS routed to the app, or one
a dev tool sent) arrives raw: `env.launchLink` is the one this run of the
app was started with (null without; a hot reload starts at the location
the app last reported, see `reportLocation` in `sol:dev`), `onLink` fires
for one arriving while the app runs. What a link names is the app's to decide, and it is untrusted input:
validate before acting on any part of it. A router turns links into screens
for you; without one, parse it yourself. The scheme a packed app answers to
is its appId (`com.example.app://settings`); `registerProtocolHandler()`
makes the install the handler for it on Linux and Windows, where nothing
installs a single executable, and does nothing on Android, whose package
declares the scheme. A second desktop instance started with a link hands
it to the running one and exits.

Use `openLink` to send the user out to a link: a store page, a website, a
`mailto:` address. The platform opens it in the app that handles it. The
promise resolves when the platform accepts the link, and rejects when the
platform refuses it. A link of the app's own scheme comes back in through
`onLink`. Under `sol test`, the test host records the link and opens
nothing.

```ts
await openLink("mailto:feedback@example.com")
```

Use `navigator.share` to give a file or a text to an app that the user
picks: a messenger, mail, a cloud drive. Give each file as a `File`. The
runtime writes a `File` of bytes to a file in the cache folder. For a file
in app storage, share `await file(path).blob()`. The target app reads
the file later, so do not delete the file after the call. The promise resolves when the user
picks a target. It rejects with an `AbortError` when the user closes the
sheet. Only Android has a share sheet for now:
`availability("share")` tells if this platform has one. Show the Share
button unless it is `"unavailable"`.

```ts
let png = new File([encodeImage(await captureSnapshot(boardNode))], "board.png", { type: "image/png" })
if (availability("share") !== "unavailable") await navigator.share({ text: "My board", files: [png] })
```

```tsx
onSuspend(() => file("session.json").write(JSON.stringify(state)))
if (env.launch === "restored") state = JSON.parse(await file("session.json").text())
```

## Reference

Core's API is its types. `@solidrt/core` ships `types.d.ts` and
`jsx-runtime.d.ts` as sources, with a doc comment on every prop that deviates
from the CSS or DOM meaning you already expect, so these pages show those
declarations directly rather than paraphrasing them: they say exactly what
your editor says.

They are grouped by subject, not by element. Most props live on several
elements at once (every element takes pointer handlers, every drawing
primitive takes paint props), so a page per element would print the same
interface a dozen times and still not say where a prop comes from.

- [Element vocabulary](/core/vocabulary/) - every element and the prop
  interfaces it takes, and what clearing a prop does
- [Elements](/core/elements/) - `window` and `view`, the structural
  vocabulary
- [Drawing](/core/drawing/) - `rect`, `oval`, `line`, `path`,
  `texture`, and the paint props they share
- [Text](/core/text/) - `text` and `span`
- [Detached elements](/core/detached/) - the `d-*` forms and their
  paint-space geometry
- [Layout](/core/layout/) - flexbox, the grid subset, and the box
  props
- [Transforms](/core/transforms/) - post-layout transform, opacity,
  and scroll offsets
- [Input](/core/input/) - handlers and the event objects they receive
- [Shaders](/core/shaders/) - the `shader` prop on `window` and
  `view`
- [GPU](/core/gpu/) - textures, shader targets, pipelines and the
  draw list from `@solidrt/core/gpu`
- [Types](/core/types/) - the shared aliases
