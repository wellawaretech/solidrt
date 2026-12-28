# Runtime policies (what the runtime picks for the app)

Read this before overriding a runtime default, or reading which value is
in force: frame pacing, the cadence hold, the snapshot raster budget, the
power preference, the garbage collection, the touch tuning, the text
rendering.

```ts
import { For, onSettled } from "solid-js"
import {
  runtimePolicies,
  framePacing, setFramePacing,
  cadenceHold, setCadenceHold, resetCadenceHold,
  snapshotRasterBudget, setSnapshotRasterBudget,
  powerPreference, setPowerPreference,
  garbageCollection, setGarbageCollection,
  touch, setTouch,
  textRendering, setTextRendering,
} from "@solidrt/core"
```

A runtime policy is a point where the runtime picks a behaviour for the
app from a device fact or a heuristic (touch present, no mouse, the
display scale), and that an app reasons about. The default is the right
one for most apps; the app knows its own nature better than any device
heuristic, so every policy can be read and overridden.

## The convention

Every policy has the same surface:

- A reader, `x()`: reactive, the policy's fields plus `source`, who chose
  the value in force.
- A setter, `setX(value | null)`: the app's choice. `null` hands the
  choice back to the runtime. `null` never doubles as a value: "no limit"
  is `Infinity`.
- Bad input throws a TypeError naming the accepted values.

`source` is one of four words (`PolicySource`):

| source | meaning |
|---|---|
| `"runtime"` | solidrt's own default: a constant, or one chosen from a device fact |
| `"platform"` | the OS's own value (the touch tuning, where the OS publishes one) |
| `"app"` | the app's setter |
| `"env"` | a `SOLIDRT_*` measurement override; it wins over the app |

The rules every member keeps:

- Imperative, not declarative: there is no package.json key and no
  `<window>` prop. A call at the app's top level runs before the first
  frame; a call later applies at once, so a policy can follow the app's
  phases.
- The app's choice survives device changes (a mouse plugged in, a touch
  screen detached) and ends with the app: a reload starts at the
  runtime's defaults, text rendering included.
- The native members (frame pacing, the cadence hold, the snapshot raster
  budget, the power preference, the garbage collection) are applied by the
  runtime and come back over the bus: the reader shows the new value after the next flush, not on the line after
  the setter. In an app test, `await app.settle()` between the setter and
  the read; never a sleep.
- An env override (`SOLIDRT_FRAME_PACING`, `SOLIDRT_CADENCE_HOLD`,
  `SOLIDRT_POWER_PREFERENCE`) wins over the app for the whole process: an
  app call under it logs and waits, and the reader reports
  `source: "env"`. The override is for
  measurements (`sol android --env SOLIDRT_FRAME_PACING=swapPaced`), not
  for shipping.

## `runtimePolicies`: the enumeration

`runtimePolicies` is an object of getters, one per member, each
forwarding to the member's reader, so it is reactive in a tracked scope:

```ts
Object.keys(runtimePolicies)
// ["framePacing", "cadenceHold", "snapshotRasterBudget", "powerPreference",
//  "garbageCollection", "touch", "textRendering"]
```

Every value has `source`. It is what a debug HUD, a settings screen and a
test read, and what the dev listing reports. It has no assignment: the
setters are the named functions, which validate and say when the value
lands.

```tsx
<For each={Object.keys(runtimePolicies) as (keyof typeof runtimePolicies)[]}>
  {(name) => <text>{`${name}: ${runtimePolicies[name].source}`}</text>}
</For>
```

## The members

| policy | reader | setter | runtime default (the fact it follows) | sources |
|---|---|---|---|---|
| frame pacing | `framePacing(): { mode, source }` | `setFramePacing("vsyncLocked" \| "swapPaced" \| null)` | `"vsyncLocked"` with touch, `"swapPaced"` without (`env.inputDevices.touch`) | runtime, app, env |
| cadence hold | `cadenceHold(): { policy, hold, source }` | `setCadenceHold("off" \| "auto" \| n \| null)`, `resetCadenceHold()` | `"auto"` without a mouse, `"off"` with one (`env.inputDevices.mouse`) | runtime, app, env |
| snapshot raster budget | `snapshotRasterBudget(): { ms, source }` | `setSnapshotRasterBudget(ms \| null)` | 4 ms (a constant) | runtime, app |
| power preference | `powerPreference(): { mode, placement, source }` | `setPowerPreference("high-performance" \| "low-power" \| null)` | `"high-performance"` (a constant) | runtime, app, env |
| garbage collection | `garbageCollection(): { atRest, headroom, source }` | `setGarbageCollection({ atRest?, headroom? } \| null)` | at rest, and after 32 MB of growth (constants) | runtime, app |
| touch tuning | `touch(): TouchMetrics` | `setTouch(values \| null)` | the platform's values, else the runtime's constants | platform, runtime, app |
| text rendering | `textRendering(): TextRenderingPolicy` | `setTextRendering(options \| null)` | light hinting and stem darkening below 2x, neither above (`displayScale()`) | runtime, app |

### Frame pacing

When a finished frame is released. `"vsyncLocked"` phase-locks the
release to the display vsync: the least input-to-glass latency, and an
occasional dropped latch. `"swapPaced"` releases at present return:
metronomic, one to two frames more input latency. Where the platform has
no vsync source (every platform but Android today) both release at the
swap; the read still reports the mode in force. Env override:
`SOLIDRT_FRAME_PACING` (`vsyncLocked` or `swapPaced`). More in
agents/performance.md, "Frame pacing".

### Cadence hold

Whether a frame interval is held to a whole number of refreshes when the
app cannot make the refresh rate: `"off"` (every frame as soon as it is
ready), `"auto"` (the runtime learns the hold), or a whole number of
refreshes (at least 1). `hold` is the hold in force, in refreshes per
frame (1 = none); `resetCadenceHold()` ends a learned hold and keeps the
policy. A call applies at once and starts unheld. Env override:
`SOLIDRT_CADENCE_HOLD` (`off`, `auto`, or a number). More in
agents/performance.md, "The cadence hold".

### Snapshot raster budget

Milliseconds of deferrable snapshot re-rasters per paint walk: snapshots
re-rastered for density (a zoom crossing its ratio, a scale at rest) past
the budget wait for a later frame, the most stretched first. `0` is one
per walk (the walk always makes at least one); `Infinity` is no budget
(every due snapshot re-rasters in the frame it is due); `null` hands back
to the runtime's 4 ms. Negative, NaN or a non-number throws. App-wide: an
app has one window. The effect shows as `snapshotsDeferred` in
`get_stats`. A first raster and a raster for changed content are never
deferred, whatever the budget (agents/performance.md, rule 5).

### Power preference

Whether the app needs speed or a long battery life. A phone, a tablet and
some boards have fast and slow CPU cores, and the OS puts a thread that
works in short bursts, as a frame does, on the slow ones.
`"high-performance"` keeps the two threads that build and draw frames on
the fast cores. `"low-power"` leaves them to the OS: a frame with much
JavaScript or layout can be late, and a little battery is saved. Every
other thread is the OS's in both modes.

The saving, measured on a phone with three sizes of core: none at rest,
none while a list is flung, and about 13% of the CPU's power (2% of the
phone's) in a light animation that draws every frame.

`placement` is what the mode came to on this device: `"fastCores"`, or
`"os"`. It is `"os"` in both modes where there is nothing to choose: a CPU
of one kind of core, a kernel that does not report the capacity of its
cores, and every platform but Android and Linux. The mode then changes
nothing. It can also change on its own: Android can take the fast cores
from an app, in the background for example, and the runtime takes them back
as soon as frames flow.

Leave the default alone in an app with scrolling, gestures or a game. Ask
for `"low-power"` in an app that shows a light animation for hours (a
clock, an ambient screen); it can follow the app's phases. The name is the
web's, where `powerPreference` chooses a GPU adapter; here it chooses CPU
cores. Env override: `SOLIDRT_POWER_PREFERENCE` (`high-performance` or
`low-power`).

### Garbage collection

When the runtime frees the objects that refer to each other and that
nothing else refers to (a reactive scope with its effects, a node with its
handlers). Everything else is freed the moment its last reference goes, so
most code makes no such garbage; a list that mounts and drops rows does.
A collection is ONE PAUSE of the JavaScript thread that cannot be split,
and it lengthens with the objects the app holds: on a 2020 tablet 12 to
23 ms with 29,000 objects, 51 to 62 ms with 65,000.

- `atRest` (default `true`): collect while the app is at rest, when the
  heap grew by a few MB. At rest is 200 ms in which no frame is made or
  asked for, no pointer moves and no finger or button is down, so the pause
  falls where no one sees it. A paused dev clock is no rest.
- `headroom` (default 32 MB, in bytes): how far the heap may grow after a
  collection before one runs between two frames, whatever the app does. It
  bounds the memory of an app that never rests (an animation without an
  end). A smaller one makes the pauses shorter and more frequent.
  `Infinity` is no bound.

The given fields go over the values in force; `null` hands both back.
Negative, NaN or a non-number `headroom` throws, and so does an unknown
field.

A game that never rests takes both away and collects behind its loading
screen:

```ts
import { collectGarbage } from "flux:process"
setGarbageCollection({ atRest: false, headroom: Infinity })
// at a level change:
let { ms, freedBytes } = collectGarbage()
```

What happened is in `memoryUsage()` of `flux:process`: `heapUsed`, and
`collections` with the count, the times and the last one's `cause`
(`"rest"`, `"headroom"`, `"app"` or `"engine"`). `get_stats` has the same as
`jsHeapBytes`, `gcCount`, `gcLastCause`, `gcLastMs` and `gcMaxMs`, and the
stats overlay shows `HEAP` (MB) and `GC` (the count, the last time). An
`"engine"` collection is the engine's own, inside an allocation: the last
resort at twice the headroom, for one long piece of work. An isolate has no
frames to wait for and always keeps the engine's own rule, as the
background entry does.

### Touch tuning

What the gesture recognizers measure a finger against: `tapSlop`,
`panSlop`, `doubleTapSlop`, `swipeMinDistance` (logical points) and
`swipeMinVelocity` (points per second). `source` is `"platform"` (the OS
publishes its own values: Android's `ViewConfiguration`), `"runtime"` (it
publishes none; the runtime's fallback constants in logical points apply:
iOS, the desktops, a headless run) or
`"app"`. `setTouch({ tapSlop: 16 })` merges the given fields over the
earlier override; `setTouch(null)` drops the override. A mouse or a pen
never uses the touch tuning: they keep the fixed constants. A custom
recognizer reads `runtimePolicies.touch` (or `touch()`), never a constant
of its own.

### Text rendering

How every text is rendered: `coverage`, `gamma`, `contrast`, `darken`
(stem darkening, em per side) and `hint` (`false`, `"light"` or
`"full"`). `setTextRendering(options)` merges the given fields;
`darken: null` or `hint: null` restores that field's default for the
display scale; `setTextRendering(null)` drops every app option.
`textRendering()` is resolved for the display and reactive: it re-reads
on `setTextRendering` and on a `displayScale()` change, since the
defaults follow the scale. `source` is `"app"` once any option was set
since the last `setTextRendering(null)`, else `"runtime"`.

## Following the app's phases

A policy is a call, so it can follow what the app is doing. A drawing
app on a touchless screen asks for the least latency while a stylus is
down, and hands the choice back after:

```tsx
<view
  flex={1}
  onPointerDown={(e) => { if (e.pointerType === "pen") setFramePacing("vsyncLocked") }}
  onPointerUp={(e) => { if (e.pointerType === "pen") setFramePacing(null) }}
  onPointerCancel={(e) => { if (e.pointerType === "pen") setFramePacing(null) }}
>
  ...
</view>
```

A game sets the hold `"off"` for gameplay, which makes the refresh rate,
and hands it back on its menu:

```tsx
function Gameplay() {
  onSettled(() => {
    setCadenceHold("off")
    return () => setCadenceHold(null)
  })
  return <view flex={1}>...</view>
}
```

## Not runtime policies

Each keeps its own documented contract:

- `quality`/`setQuality`, the slice budget, the residency limit and
  budget: parameters of facilities the app itself drives, each with its
  knob and read already; the runtime picks nothing there on its own.
- Superseded-frame load shedding, idle tick gating, pointer-move
  resampling, the text atlas side cap: engine self-protection and
  delivery contracts. Their contracts are documented (one move per
  pointer per frame); their internal ceilings stay private.
- Start-only app config (`solidrt.validation`, `logLevel`,
  `fetchCacheBytes` in package.json): values that must hold from the
  first line in every engine of the app, read back on `Flux`.
- OS preferences (reduced motion, text scale, system theme): facts on
  `env`. The runtime applies none of them by itself; the components'
  `policy` resolver turns them into behaviour.
- @solidrt/components' `policy`/`setPolicy`: the components' taste layer
  above core, with its own resolver and override.

## Reading them from tooling

A dev client reports `runtimePolicies` to the dev server:
`GET /__control__/policies` and the MCP tool `get_policies` answer
`{ policies: { framePacing, cadenceHold, snapshotRasterBudget,
powerPreference, garbageCollection, touch, textRendering } | null }`, each
member as its reader returns it. JSON has no Infinity, so no budget and no
headroom bound read as the string `"Infinity"` there. `policies` is null until the app's core reported. Read it when a
frame feels wrong on one device class, or to confirm a setter landed.
