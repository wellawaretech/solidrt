---
title: Runtime policies - enumerable, readable, overridable
description: The runtime picks behaviours on the app's behalf (frame pacing, the cadence hold, the snapshot raster budget, the touch tuning, the text rendering defaults), each with its own ad hoc surface or none; planned is one convention before the freeze - a reactive reader per policy whose state carries a `source` ("runtime", "platform", "app", "env"), a setter where `null` hands the choice back, lattice owning the layers of the native ones, and one enumerable `runtimePolicies` record in @solidrt/core.
created: 2026-08-13
completed: 2026-12-10
---

# Runtime policies - enumerable, readable, overridable

Trigger (2026-08-13): the frame-pacing fix ([[frame-pacing-fluency]])
made lattice pick `FramePacing` from the touch fact - SwapPaced on
touchless devices, VsyncLocked on touch. The right default by
measurement, but the app cannot see which mode it got or say "I am a
drawing app on a TV, give me the low-latency mode anyway". That is the
implicit magic the API philosophy forbids; the accepted escape is to make
policies first-class rather than to stop having defaults.

Principle: a runtime policy is any point where the runtime picks behavior
on the app's behalf from device facts or heuristics, and that an app
reasons about. Every such policy is
- **named and enumerable** (the `runtimePolicies` record below),
- **readable** by the app (which value is in effect, and who chose it),
- **overridable** where an override is coherent (the app knows its own
  nature better than any device heuristic),
- fact-based, never target-special-cased (no "if TV then ..."; the fact
  is "no touch input", not the marketing category).

## Plan

### The convention

Every runtime policy `x` has exactly this surface in @solidrt/core:

```ts
/** Who chose the value in force. */
export type PolicySource = "runtime" | "platform" | "app" | "env"

x(): XState                      // reactive; the policy's fields plus `source`
setX(value: XChoice | null): void // the app's choice; null hands it back
```

- `source`: `"runtime"` is solidrt's own default (a constant, or one
  chosen from a device fact such as touch presence); `"platform"` is the
  OS's own value (Android's touch slops, once that source lands);
  `"app"` is the app's setter; `"env"` is a `SOLIDRT_*` measurement
  override, which wins over the app and is logged when an app call waits
  under it. Each policy documents which sources it can report and, for
  `"runtime"`, the fact its default follows.
- `null` is the one hand-back token for every policy. It never doubles as
  a value: "no limit" is `Infinity` (the `setSliceBudget` precedent).
- Imperative, not declarative. A call at the app's top level runs before
  the first frame (the cadence precedent: no package.json key, no window
  prop); a call later applies at once, so a policy can follow the app's
  phases (a drawing surface asks for `"vsyncLocked"` while a stylus is
  down). The app's choice survives device changes and ends with the app:
  a reload starts at the runtime's default.
- Bad input throws a TypeError naming the accepted values (the dev half
  of [[dev-prod-validation-policy]]).
- The read is a signal created lazily under no owner, like the `env`
  facts. A native policy's read comes back over the bus after the
  runtime applied the choice, so it reads the new value after the next
  flush, as `cadenceHold()` does today.

`runtimePolicies` is the enumeration: an object of getters, one per
member, each forwarding to the reader (`Object.keys(runtimePolicies)`
lists them; every value has `source`). It is what a debug HUD, a
settings screen and a test read, and what the dev listing reports. The
name keeps clear of @solidrt/components' `policy`/`setPolicy`, which
stay the taste layer above core (theme-like behaviour of the components,
with their own resolver and override); they are not runtime policies.

Native policies are lattice's (the frame-timing design, "facts in alloy,
policy in lattice"): lattice keeps three layers per policy (runtime
default, the app's choice, the env override), the write path is
`sol:app` (lattice's module, beside `setCadenceHold`), and lattice emits
the choices in force on one sticky bus event, `runtimePolicies`, re-sent
whole on every change (the `availability` whole-map precedent). Outcomes
alloy learns (the cadence hold in refreshes) keep their own alloy event.
JS-side policies (the touch tuning, the text rendering source) keep
their state in core.

### Members

| policy | knob | observable | runtime default (fact) | sources |
|---|---|---|---|---|
| frame pacing | `setFramePacing("vsyncLocked" \| "swapPaced" \| null)` (new) | `framePacing(): { mode, source }` (new) | vsyncLocked with touch, swapPaced without (`inputDevices.touch`) | runtime, app, env (`SOLIDRT_FRAME_PACING`, new) |
| cadence hold | `setCadenceHold("off" \| "auto" \| n \| null)`, `resetCadenceHold()` | `cadenceHold(): { policy, hold, source }` | auto without a mouse, off with one (`inputDevices.mouse`) | runtime, app, env (`SOLIDRT_CADENCE_HOLD`) |
| snapshot raster budget | `setSnapshotRasterBudget(ms \| null)` (new) | `snapshotRasterBudget(): { ms, source }` (new) | 4 ms (a constant) | runtime, app |
| touch tuning | `setTouch(values \| null)` | `touch(): TouchMetrics` | the platform's, else the constants | platform, runtime, app |
| text rendering | `setTextRendering(options \| null)` | `textRendering(): TextRenderingPolicy` (gains `source`, becomes reactive) | light hinting and darkening below 2x (`displayScale`) | runtime, app |

Per member:

- **Frame pacing.** Values name the mechanism, as alloy and the design
  doc do: `"vsyncLocked"` (phase-locked to the display vsync: the least
  input-to-glass latency, and an occasional dropped latch) and
  `"swapPaced"` (released at present return: metronomic, one to two
  frames more input latency). Where the platform has no vsync source
  (every platform but Android today) both release at the swap; the read
  still reports the mode in force, and the docs say so.
- **Cadence hold.** `"default"` becomes `null`; `CadenceHoldState`
  gains `source`. Nothing else changes.
- **Snapshot raster budget.** Milliseconds of deferrable snapshot
  re-rasters per paint walk: `0` is one per walk, `Infinity` is no budget
  (every due snapshot re-rasters in the frame it is due; alloy's `None`),
  `null` hands back to lattice's 4 ms. A duration rather than a
  two-way choice, because `0` and `Infinity` are the two behaviours and
  the values between are the trade. App-wide, not a `<window>` prop: an
  app has one window, and a prop carries no read-back of what the runtime
  chose. Details in [[snapshot-raster-budget-knob]].
- **Touch tuning.** Already on the convention (commit 446640a1) except
  two words: `source: "fallback"` becomes `"runtime"` (the runtime's own
  constants), and `env.touch` moves to `runtimePolicies.touch` (env holds
  facts; the tuning is a choice made from them). `touch()`, `setTouch`
  and `setPlatformTouch` stay.
- **Text rendering.** `setTextRendering(null)` drops every app option;
  per-field `null` (darken, hint) stays. `textRendering()` gains
  `source: "runtime" | "app"` ("app" once any option was set since the
  last reset, core-side) and becomes reactive (it re-reads on
  `setTextRendering` and on a `displayScale` change, since the defaults
  follow the scale).

Not members, and why (each keeps its own documented contract):

- `quality`/`setQuality`, the slice budget, the residency limit and
  budget: parameters of facilities the app itself drives, with knob and
  read already; the runtime picks nothing on its own there.
- Superseded-frame load shedding, idle tick gating, pointer-move
  resampling, the text atlas side cap: engine self-protection and
  delivery contracts. The API rule keeps purely internal ceilings
  private; the docs state the contracts an app sees (one move per
  pointer per frame).
- The dev/prod validation signal: a deployment fact, its own item.
- Start-only app config (`solidrt.validation`, `logLevel`,
  `fetchCacheBytes`): values that must hold from the first line in every
  engine of the app, set in package.json and read back on `Flux`
  ([[app-runtime-config]] draws the line between config and policy).
- OS preferences (reduced motion, text scale, system theme) are facts on
  `env`; the runtime applies none of them by itself, and the components'
  `policy` resolver turns them into behaviour
  ([[reduce-motion-preference]]).
- A future member must ship on the convention: app-wide zoom's gesture
  is the next one ([[app-wide-zoom]]).

### Breaking vs additive

Breaking, all before the freeze and all small: `setCadenceHold("default")`
becomes `setCadenceHold(null)`; the touch `source` word `"fallback"`
becomes `"runtime"`; `env.touch` becomes `runtimePolicies.touch`. No app
in the repo calls the first; the other two landed on 2026-12-09. All
three are hard renames with no alias (decided 2026-12-09, below): `env`
has no `touch` getter afterwards, and `setCadenceHold("default")` throws
the TypeError that names the accepted values.
Migration is a rename at each site (the 2d and 3d AGENTS files name
`env.touch.tapSlop`). Everything else is additive.

### Steps

1. **Lattice layers.** New `lattice/src/policy.rs`: a generic
   `Layered<T: Copy + PartialEq>` (default, app, env; `effective()`,
   `source()`, `set_default` and `set_app` answering whether the value in
   force changed, `clear_app` for a new engine) and `PolicySource`.
   `CadencePolicy` (lattice/src/cadence.rs) keeps its sender and `reset`
   on top of it. In lattice/src/lib.rs the `InputDevices` arm sets the
   default of a `Layered<FramePacing>` instead of sending
   `SetFramePacing` directly (sent only when the value in force changes);
   `apply_paint_policy` becomes the default layer of a
   `Layered<Option<Duration>>` for the budget; `SOLIDRT_FRAME_PACING`
   (`vsyncLocked` or `swapPaced`) is read once beside
   `cadence::env_override`; every engine build clears the app layers; the
   `runtimePolicies` sticky event is emitted on every change of a value
   in force or its source. Tests: new `lattice/src/tests/policy.rs`
   (layer order, sources, clear on reload, an app choice survives an
   input-device change, a default re-sent unchanged sends nothing), the
   cadence tests on `null`, `paint_policy.rs` for the default and the
   app layer.
2. **sol:app.** lattice/src/plugins/app.rs: `AppControlInner` gains
   `set_frame_pacing` and `set_snapshot_raster_budget`;
   `setCadenceHold` takes `null` for the hand-back and rejects
   `"default"`; its bad-input throw becomes a TypeError naming the
   accepted values (a plain Error today), as every policy setter's is. Types in packages/flux-types/lattice/app.d.ts, with the
   `runtimePolicies` event shape.
3. **Core.** New packages/core/src/policy.ts: `PolicySource`, the
   `runtimePolicies` event reader, `framePacing`/`setFramePacing`,
   `snapshotRasterBudget`/`setSnapshotRasterBudget`, the
   `runtimePolicies` record. cadence.ts: `null`, `source` from the event.
   touch.ts: `"runtime"`. environment.ts: `env.touch` removed (its doc
   comment points at `runtimePolicies`). core.ts: `textRendering`
   reactive with `source`, `setTextRendering(null)`. index.ts exports.
   Callers of `env.touch` in packages/core/src (gesture.ts, swipe.ts
   comments). Tests: new packages/core/tests/runtime-policies.test.tsx
   (every key has a valid `source`; each setter's round trip and `null`
   hand-back; validation throws), touch.test.ts and
   text-rendering.test.tsx updated.
4. **Docs.** New packages/core/agents/runtime-policies.md (the
   convention, the members table with each default's fact, the
   phase-switch idiom) with its "Read before overriding a runtime
   default" line in packages/core/AGENTS.md, and its custom-recognizer
   paragraph (`env.touch`, "platform, fallback or app") on the new
   words; packages/core/agents/performance.md
   (the cadence section on `null`, rule 5 names
   `setSnapshotRasterBudget`, a frame-pacing paragraph);
   packages/core/docs/index.md a short "Runtime policies" paragraph and
   packages/core/docs/input.md the touch `source` words (STE);
   packages/2d/AGENTS.md and packages/3d/agents/interaction.md
   (`runtimePolicies.touch.tapSlop`); okf/design/frame-timing.md D4
   (pacing is overridable) and D9 (`null`, `source`). Propose one line
   for the root CLAUDE.md "API design" section: a runtime policy ships on
   this convention and joins `runtimePolicies`.
5. **Dev listing** (dev tooling, not frozen API; may follow the freeze):
   core reports `runtimePolicies` through a `sol:dev` hook shaped like
   `reportLocation`, read back by `GET /__control__/policies` and an MCP
   `get_policies` tool, documented in packages/cli/agents/debugging.md.

Size: medium. About a day of Rust (one generic struct, two owners, one
event, two exports) and a day of core, tests and docs.

### Rejected

- **A name-keyed pair** (`policy(name)`, `setPolicy(name, value)`, the
  `availability(name)` shape): it loses each policy's type, cannot hold
  structured values (touch, text rendering) or per-policy verbs
  (`resetCadenceHold`), and collides with the components' `setPolicy`.
  The app is one known program that names its policies at build time;
  the typed record gives the enumeration without the stringly API.
- **Declarative overrides** (a `solidrt.policies` package.json key or
  window props): start-only cannot follow a phase or a stylus, and a
  prop has no read-back of what the runtime chose. The cadence work
  already chose a top-level call over a package.json key.
- **Leaving each surface ad hoc**: two hand-back tokens (`"default"`,
  `null`), sources on one reader only, nothing to enumerate. The freeze
  would keep that mismatch for good.
- **A `default` or "why" field in every state**: the fact behind each
  default is readable on `env` already and named in the docs; add it when
  a settings screen needs to show "Default (swap paced)" while
  overridden.
- **Assignable properties** (`runtimePolicies.framePacing = ...`): an
  assignment hides validation and the asynchronous apply; the rest of
  core uses setters.

### Decided (2026-12-09)

1. All three renames are accepted, as hard renames with no alias:
   `env.touch` to `runtimePolicies.touch`, the touch `source` word
   `"fallback"` to `"runtime"`, and `setCadenceHold("default")` to
   `setCadenceHold(null)`. Reason: the freeze would otherwise keep two
   hand-back tokens and two words for "the runtime's own value"; and
   `env` holds only facts (no other member has a setter), so the one
   value an app can override belongs with the policies. The cost is four
   doc sites (core AGENTS.md, docs/input.md, 2d AGENTS.md, 3d
   agents/interaction.md), the source comments and one test.
2. Only the `source` value is renamed. "Fallback" stays as the prose word
   for the constants (the comments in touch.ts, the test-window docs),
   and `touch()`, `setTouch` and `setPlatformTouch` keep their names.

## History

- 2026-08-13: frame pacing chosen from the touch fact; tracked here.
- 2026-11-05: the cadence hold got the whole surface (knob, read-back,
  env override; [cadence-hold-app-control](../done/cadence-hold-app-control.md)),
  the model the convention generalizes.
- 2026-11-17: the snapshot raster budget joined as a hidden policy
  ([[snapshot-raster-budget-knob]]).
- 2026-12-09: the touch tuning landed with override and `source`
  (commit 446640a1), the first JS-side member.
