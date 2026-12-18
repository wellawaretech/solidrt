---
title: One time scale for native motion, views and d-* elements included
description: Spatial nodes (3d, 2d sprites) can pause or slow their native motion with a time scale, but views and d-* elements cannot - their transitions, delays, enters, exits, stagger and layout slides always run at rate 1; add the same timeScale to the render tree and make the surface one model across core, 2d and 3d, changing the spatial side where that is what consistency needs.
created: 2026-12-17
---

# One time scale for native motion, views and d-* elements included

## Problem

An app plays a timed sequence on a screen, and the user can pause it with
a tap and resume it with the next one. The motion is declared the way
core's AGENTS.md recommends: `transition` specs on `<view>` and `<d-view>`,
with `from` and a `delay` (an element that comes in 2 s into the
sequence), `exit`, `stagger` on an ancestor, and plain retargets of
`x`/`y`/`scale`/`opacity`. The app can gate its own timers and `onFrame`
logic, but it cannot pause the native motion. A transition in flight runs
to its end, and a delayed `from` still fires on time while the screen is
paused.

```tsx
let [paused, setPaused] = createSignal(false)
let tap = createTap({ onTap: () => setPaused(p => !p) })
<view flex={1} ref={tap.ref} {...tap.handlers}>
  {/* wanted: timeScale={paused() ? 0 : 1} here */}
  <d-view x={400} transition={{ x: { duration: 4000, curve: "linear", from: { value: 0, delay: 1000 } } }}>
    <d-rect w={40} h={40} color="#fff" />
  </d-view>
</view>
```

If you tap during the first second, the square still starts at 1 s. If
you tap while it moves, it still reaches x = 400 at 5 s.

The workarounds fall short:

- `repaintBoundary="snapshot" freeze` holds the picture, but the
  transitions keep running underneath, so on resume the subtree jumps
  ahead.
- Rebuilding the subtree on resume with shortened delays cannot resume a
  transition that was halfway through, and every element must carry its
  own time offset.
- The dev clock (`/clock?scale=0`) is a dev tool, and it stops the whole
  app.

## Current situation

Two transition modules exist, and only one has a rate.

- **Spatial arena** (`alloy/src/spatial/`): a node declares
  `time_scale: Option<f64>`, and its effective `rate` comes from the
  nearest declaring ancestor (never a product). The scale covers node
  transitions with their holds, enters, exits and stagger slots, weight
  tracks and the clip players clocked on the node. A frozen track is not
  frame demand. Built by [native-motion-time-scale].
  - flux:spatial: `setTimeScale(node, scale | null)`, `timeRate(node)`.
  - @solidrt/3d: `setTimeScale(node, scale | null)`,
    `timeRate(node): number | null` (null outside a scene), a `timeScale`
    prop on nodes, `<Scene timeScale>`, `scene.setTimeScale()` /
    `scene.timeRate()`.
  - @solidrt/2d: `setTimeScale(sprite | group, scale | null)`,
    `timeRate(sprite | group): number | null`, `layer.setTimeScale()`,
    `layer.timeRate(): number` (1 after dispose), `SpriteLayerOptions`
    `timeScale?: number`. `createAnimation` follows a clock's `timeRate`.
- **Render tree** (`alloy/src/rendertree/transitions.rs`): views and the
  d-* draw elements. Every track and held write steps at a fixed rate:
  `scaled_step(..., 1.0)` for tracks and held writes. Enters, exit ghosts,
  stagger slots and layout slides all go through these. @solidrt/core has
  no prop and no reading.

[native-motion-time-scale] left the element rate out on purpose ("the UI
is what must keep moving under a pause") and named it as additive "if a
consumer ever appears". This is that consumer: a UI sequence is motion
the app wants to hold, too.

Both modules already share the track time model
([transition-track-time-model]): time lives on the track, and each advance
takes `(now - since) * rate`. So a per-element rate needs no rebasing.

## Consistency comes first

There is no backwards compatibility to keep yet. The goal is one model
and one surface for "the rate of the native motion in this subtree",
whatever path the mechanism takes underneath. Where the spatial surface
(flux:spatial, 3d, 2d) disagrees with what reads best across all three
packages, the spatial side changes too.

The model, the same everywhere:

- `timeScale`: a number at least 0 (0 freezes, 1 is app time, other
  values slow or fast motion), or undeclared. The nearest declaring
  ancestor wins. A child that declares 1 keeps running inside a frozen
  parent (a spinner on a paused panel).
- It scales every native motion in the subtree: transitions and their
  delays, enters, exits (a leaving ghost waits while frozen), stagger
  slots, layout slides, and on the spatial side weight tracks and clip
  players.
- Writes while frozen: undeclared components snap, declared ones
  retarget and wait.
- A frozen track is not frame demand, and a scale write requests the
  frame that resumes it.
- `timeRate(target)` reads the effective rate, for JS motion in the
  subtree to multiply its step by.
- Not covered: the app's own `onFrame` logic and timers.

Points to settle while doing it, and to decide once for every package:

- Declarative first: a `timeScale` prop on `view` and every d-* element,
  matching the 3d node prop and `<Scene timeScale>`. Whether 2d grows a
  prop shape too, or keeps its imperative verbs, follows from how 2d
  declares its other per-node state.
- Undeclared is one value everywhere. Today the setters take `null`,
  the 3d props take `number | null | undefined`, and
  `SpriteLayerOptions.timeScale` takes `number` only.
- `timeRate` answers one way everywhere when nothing resolves (an
  unmounted element, a node outside a scene, a disposed layer). Today 3d
  and the 2d free function answer `null`, and `layer.timeRate()` answers
  `1`.
- One validation contract: a negative, NaN or infinite scale throws a
  TypeError naming the accepted values, in every package.
- One doc wording, in core's, 2d's and 3d's AGENTS.md.

## Done looks like

- `<view timeScale={paused() ? 0 : 1}>` (and on `d-view` and the other
  d-* elements) holds the repro above: a delayed `from` waits, a running
  transition stops where it is and resumes from there.
- The render tree's rate follows the spatial rule: a declared scale and
  an effective rate per element, propagated eagerly (on declare, on
  reparent) to the next declaring element, so no frame of motion leaks
  after a pause. Both `scaled_step` call sites take the element's rate.
- A `timeRate(ref)` reading in @solidrt/core.
- The spatial surface adjusted to the decisions above, so the three
  packages read as one API.
- Tests mirror the spatial ones: a frozen subtree holds across stepped
  frames and resumes from where it stopped; a declaring child keeps
  running in a frozen parent; an exit ghost waits while frozen and is
  freed after resume; stagger slots and layout slides hold; a frozen
  subtree reports no demand.
- [frame-timing] updates the "node time" row and the closing rule ("the
  element transitions ... run at rate 1").

[native-motion-time-scale]: native-motion-time-scale.md
[transition-track-time-model]: ../notes/transition-track-time-model.md
[frame-timing]: ../design/frame-timing.md

## Review (2026-12-17)

Checked against the code. Corrections to the text above:

- 2d already has props: `timeScale` on `<SpriteLayer>`, `<Group>` and
  `<Sprite>` (packages/2d/src/components/). The prop-shape question is
  settled.
- A second `1` answer: `scene.timeRate()` answers 1 after dispose
  (`timeRate(root) ?? 1`, packages/3d/src/scene.ts). `SceneOptions.timeScale`
  is number-only, like `SpriteLayerOptions.timeScale`.
- Nothing throws a TypeError today. flux/src/alloy_plugins/spatial.rs throws
  a plain Error (`throw_str`), also for a non-number. 3d `setTimeScale` on a
  node outside a scene stores without a check; a bad value then throws later
  from `enterScene`, inside an unrelated `add()`.
- The 2d and 3d prose lives in packages/2d/agents/motion.md and
  packages/3d/agents/animation.md, not AGENTS.md. docs/guides/animation.md
  (STE) needs a section too.
- More stale "rate 1" text: the last bullet of
  okf/notes/transition-track-time-model.md, the doc comments on
  `PendingWrite` and `TrackState` (alloy/src/rendertree/transitions.rs), the
  doc of `scaled_step` (alloy/src/motion.rs).

Underspecified:

- Which elements: every element with `TransitionProps` (view, laid-out
  leaves, every d-* element, window). Spans inherit.
- Demand: `advance_transitions` returns `!transitions.is_empty()`, and its
  "every track started at this clock" shortcut returns `true` unchecked.
  Both must be rate-aware. `running_node()` feeds settle's "a transition on
  X" and must skip frozen nodes.
- The resume frame is free: `setProperty` already requests a frame.
- Which rate: a track reads the rate of the node it animates, stagger slots
  included (they are `PendingWrite`s on the member). An element's own
  declaration covers its own tracks, unlike `stagger` (descendants only).

Traps:

- Stuck exit ghost. Render-tree ghosts stay linked, so a ghost under a
  frozen ancestor waits correctly. The hazard is removing the declaring
  element itself (`<Show>` around `<view timeScale={paused() ? 0 : 1}>`, a
  route change while paused): the exit root is frozen, has no demand, and
  the component that could resume it is gone, so it stays painted forever.
  2d and 3d have the same hole, with only `dispose` as a backstop.
- A frozen track must still step (`since` moves, or resume applies the
  frozen span at once) but must not write: `set_anim_value(Layout, ..)`
  always returns damage, so a frozen slide would repaint whenever something
  else drives frames.
- Timing differs from spatial: the tree advances in `frame::draw`, after the
  frame's JS; spatial advances in `frame::advance`, before it. A scale
  written in frame N governs frame N's tree step (N+1 in spatial). Eager
  propagation is still right: O(1) rate per track and O(1) `timeRate`.
- Reparent hooks: `insert_node` sets `parent` directly after `abandon_exit`
  and an optional `detach_node_now`; `detach_node_now` and `let_go` clear
  it. A same-parent reorder (`<For>`) must stay O(1): return early when the
  rate does not change.
- Pixel snapping: `unrounded`, `stroke_width_moving` and
  `scale_transition_factor` only ask whether a track exists. A paused
  element would keep soft text and raster for the end scale.
- Layout slides: a frozen slide keeps its painted box through a resize
  until resume. Fits the contract; the docs say it. `animated_layouts`
  already skips an unchanged box.
- Shared components (packages/components: Switch, Checkbox, Button,
  Tooltip, Dismissible) animate with element transitions; a scale on a
  screen root freezes their feedback. The docs say where to put it.

## Decisions

1. Undeclared is `null` everywhere (setters, props, options); omitted or
   `undefined` is the same state. Widen `SpriteLayerOptions.timeScale` and
   `SceneOptions.timeScale` to `number | null`.
2. `timeRate` answers `null` when nothing resolves: a freed core ref, a 3d
   node outside a scene, a destroyed 2d handle, `layer.timeRate()` and
   `scene.timeRate()` after dispose. A stale handle answering 1 lets JS
   motion run on unnoticed; null matches `getBoundingBox`.
3. 2d keeps props and verbs, like `transition`/`setTransition`. Core gets
   the prop and the `timeRate(ref)` read only.
4. Validation: a TypeError at the call or write site, one message:
   `<site>: timeScale must be a finite number >= 0, or null; got <v>`, also
   for a non-number. The range check lives once in Rust
   (`alloy::motion::check_time_scale`); both plugins throw its error as a
   TypeError. 3d also checks in JS before storing (it stores before a core
   node exists).
5. One paragraph (below) in core AGENTS.md (animation bullet),
   packages/2d/agents/motion.md and packages/3d/agents/animation.md, nouns
   swapped per package (2d and 3d add weight tracks, clip players and the
   `createAnimation` clock). An STE "Pause and slow down" section in
   docs/guides/animation.md.
6. Removed subtrees: inside a removed subtree its own declarations stop
   counting; it leaves at the rate of the live parent it leaves from. It
   still waits under a frozen ancestor, but a removed frozen element always
   leaves. Same rule in spatial (a `leaving` node ignores its own
   `time_scale`).
7. Paint walk: a frozen track counts as at rest, like a held write.
   Rounding comes back, the stroke floor and raster density follow the
   current value.

Doc paragraph (core version):

> `timeScale` pauses or slows the native motion of a subtree: transitions
> with their delays, enters (`from`), exits, `stagger` slots and `layout`
> slides. 0 freezes, 1 is app time, other values are slow or fast motion;
> `null` (or no prop) declares nothing. The nearest declaring ancestor
> wins, never a product: in a frozen panel a child with `timeScale={1}`
> keeps running, and an element's own transitions follow its own
> declaration. A frozen subtree asks for no frames (`settle` resolves); the
> write that resumes it brings the frame. Writes while frozen behave as
> always: undeclared properties snap, declared ones retarget and wait, an
> element mounted frozen sits at its `from`, and a frozen element is at
> rest for pixel snapping. A removed subtree leaves at the rate of the tree
> it leaves from: it waits under a frozen ancestor, and removing the frozen
> element itself never strands it. A negative, NaN or infinite scale
> throws a TypeError. Not covered: your own `onFrame` logic, timers, video
> and audio - multiply your step by `timeRate(ref)`, the effective rate
> (null once the element is gone). The dev clock (`/clock?scale=`) scales
> app time underneath. Put the scale on the part that plays the sequence,
> not on a screen of controls: a switch or button under it freezes too.

## Plan

alloy:

- `alloy/src/motion.rs`: `scaled_step(.., rate: f64)` (drop spatial's five
  `as f32` casts); add `pub fn check_time_scale(scale: f64) -> Result<f64,
  String>` (finite, >= 0, the shared message); fix the doc comment.
- `alloy/src/rendertree/mod.rs`: `Element.time_scale: Option<f64>` and
  `Element.rate: f64` (`pub(crate)`). Set `rate: 1.0` explicitly in
  `with_layout` and `no_layout`, never via `Default` (0 freezes all). A
  `pub fn time_scale(&self)` getter for `read_jsx`.
- `alloy/src/rendertree/transitions.rs`:
  - `Track::advance(now, rate) -> Option<(AnimValue, bool)>`: always
    `scaled_step`; `None` at rate 0, so nothing is written.
  - `take_due(now, rate_of: &dyn Fn(u64) -> Option<f64>)`: drop holds on
    gone nodes; count down at the rate.
  - `demand(rate_of) -> bool`: tracks or holds on nodes with rate > 0.
  - `running_node(rate_of)` skips frozen nodes. Fix the "rate 1" comments.
- `alloy/src/rendertree/tree/transitions.rs`:
  - `pub fn set_time_scale(&mut self, id, Option<f64>) -> Result<bool,
    String>`: `known`, `check_time_scale`, store, `inherit_rate`.
  - `pub fn time_rate(&self, id) -> Option<f64>`.
  - `fn inherit_rate(id) -> bool`, incremental: rule `leaving ?
    parent_rate : own.unwrap_or(parent_rate)`; climb `exit_root_of` only
    when the node declares; the cascade carries `leaving |=
    child.lifecycle.exiting` and descends only where a rate changed.
  - `fn reset_rates(root)`: forced subtree walk, where leaving mode flips.
  - `advance_transitions`: a `rate_of` closure over `&self.nodes`; shortcut
    and end both return `transitions.demand(..)`; the retain loop reads
    `el.rate` and keeps frozen tracks without writing.
  - `begin_exit`: `reset_rates(node_id)` after `exiting = true`. `let_go`:
    `reset_rates` after `parent = None`.
  - `unrounded`, `stroke_width_moving`: `&& el.rate > 0.0`.
    `scale_transition_factor`: 1.0 at rate 0.
- `alloy/src/rendertree/tree/mod.rs`: `insert_node` takes `was_leaving =
  exit_root_of(node_id).is_some()` before `abandon_exit`; after `parent =
  Some(..)`, `reset_rates` if `was_leaving`, else `inherit_rate`.
  `detach_node_now`: `reset_rates(node_id)` after `parent = None` (covers
  `finish_exit` and `release_removed`).
- `alloy/src/rendertree/tree/inspect.rs`: `running_transition` passes the
  rate lookup.
- `alloy/src/spatial/mod.rs` (and spatial transitions.rs for the casts):
  `set_time_scale` uses `check_time_scale`; `inherit_rate` uses `own = if
  leaving { None } else { time_scale }`, and the cascade stops at a
  declaring child only if it is not leaving; `exit()` calls
  `inherit_rate(i)` after each `leaving = true`.

flux:

- `flux/src/alloy_plugins/tree.rs`: in `set_property`, before the
  `anim_prop` branch, handle `"timeScale"`: null/undefined gives `None`, a
  number `Some`, else `throw_type`; `check_time_scale` error to
  `Exception::throw_type`; `tree.set_time_scale` (unknown node stays a
  plain Error); `request_frame` when the rate changed. New export
  `timeRate(id) -> Option<f64>`.
- `flux/src/alloy_plugins/properties/read.rs`: read back a declared
  `timeScale`.
- `flux/src/alloy_plugins/spatial.rs`: TypeError for a wrong type and for
  the range (via `check_time_scale`); a dead node stays a plain Error.
- `flux/src/alloy_plugins/inspect.rs`: `timeRate` on the node record when
  not 1, so `/tree` shows an inherited freeze.
- `packages/flux-types/gui/rendertree.d.ts`: `timeRate(id: number): number
  | null`. `packages/flux-types/gui/spatial.d.ts`: TypeError, leaving rule.

core:

- `packages/core/src/types.d.ts`: `timeScale?: number | null` with its doc
  on `TransitionProps`.
- `packages/core/src/core.ts`: `timeRate(node: { id: number }): number |
  null` beside `getBoundingBox`; export from index.ts.

3d:

- `packages/3d/src/node.ts`: `setTimeScale` validates (TypeError) before
  storing.
- `packages/3d/src/scene.ts`: `SceneOptions.timeScale?: number | null`;
  `timeRate(): number | null` without `?? 1`.
- `packages/3d/src/components/scene.tsx`: pass `props.timeScale` as is.

2d:

- `packages/2d/src/layer.ts`: `SpriteLayerOptions.timeScale?: number |
  null`, applied at creation only when `!= null`; `layer.timeRate(): number
  | null`, null after dispose.
- `packages/2d/src/components/sprite-layer.tsx`: pass the value through.
- `packages/2d/src/animation.ts`: `clock.timeRate() ?? 1`.

Docs and okf:

- The paragraph in core AGENTS.md, packages/2d/agents/motion.md,
  packages/3d/agents/animation.md; the STE section in
  docs/guides/animation.md.
- [frame-timing]: "node time" row becomes "element and node time" with the
  element motion list; the closing "run at rate 1" becomes: the same
  factor, read from the animated element; a scale written in frame N's JS
  governs frame N's tree step.
- [transition-track-time-model]: update the last bullet.

## Tests

Rust, a "Time scale" section in alloy/src/tests/transitions.rs (mirrors
spatial_transitions.rs):

1. A frozen subtree holds and resumes from where it was; while frozen
   `advance` returns false and `running_transition` is None.
2. A child declaring 1 runs in a frozen parent; clearing it folds it back.
3. Rate 0.5 reaches halfway after the full duration. -1, NaN, infinity give
   Err; a refused write changes nothing; an unchanged write reports false.
4. The rate follows the node through `insert_node` moves and
   `detach_node`: a move gives one 16 ms step, not the frozen span. A
   same-parent reorder keeps the rate.
5. A `delay` and a stagger slot wait, then catch up on resume with the lead
   carried over.
6. An element mounted frozen sits at its `from`.
7. An exit ghost under a frozen parent stays (no demand); after resume it
   is freed, and no transitionEnd fires.
8. A removed frozen declaration leaves at its parent's rate; a re-insert
   (abandon) brings its own freeze back.
9. `unrounded` is false while frozen and true again after resume.

Also: alloy/src/tests/layout_slides.rs (a frozen slide keeps its box,
writes no damage under other demand, slides on resume);
alloy/src/tests/spatial_transitions.rs (a leaving node ignores its own
declaration); flux/src/tests/properties.rs (`read_jsx` reports
`timeScale`).

JS:

- packages/core/tests/time-scale.test.tsx (app test, the repro): a delayed
  `from` waits; a running tween stops and resumes; `settle({ maxMs })`
  resolves while frozen; a child with `timeScale={1}` runs; an exit ghost
  waits then goes; a removed frozen panel leaves; `timeRate(ref)` answers
  0, 1, inherited, and null after unmount; -1, NaN, Infinity and `"fast"`
  throw a TypeError.
- packages/3d/tests/time-scale.test.tsx: TypeError inside and outside a
  scene (nothing stored); `scene.timeRate()` null after dispose;
  `timeScale: null` option; a removed frozen group with an exit leaves.
- packages/2d/tests/time-scale.test.tsx: TypeError; `layer.timeRate()` null
  after dispose; `timeScale: null` option.

Commands (never `make test`): `cargo test -p alloy --lib` (filters
`tests::transitions`, `tests::layout_slides`, `tests::spatial_transitions`,
`tests::pixel_snap`, `tests::inspect` while iterating); `cargo test -p flux
--lib --features gui`; `make client`; `bun run sol test` on the three new
test files plus packages/core/tests/node-lifetime.test.tsx,
packages/core/tests/pixel-snap-motion.test.tsx and
packages/3d/tests/native-motion.test.tsx; `bun run sol check`.

## Findings

- The tree advances after the frame's JS, so with no frames while frozen a
  resume would apply the whole frozen span in one step. A rate change banks
  the old-rate time up to the stamp instead (`Transitions::rebase`), which
  also makes a scale written in frame N govern from frame N's stamp in both
  trees: see [transition-track-time-model] and [frame-timing].
