---
title: Decide whether scroll and JS-driven motion drop pixel rounding
description: After pixel-snap-at-draw a scroll offset still moves by whole device pixels and a value JS writes every frame (a pan, a pinch) still rounds; planned is a frame-by-frame read that needs no runtime code (`pixelSnap={false}` stands in for the unrounded mode), scroll staying rounded as every platform does unless the read and a look on real displays say otherwise, a `"follow"` transition kind (additive) for a pinched scale's half-pixel wobble, `ScrollView` forwarding `pixelSnap`, and an `unrounded` field on the tree record; nothing in it breaks an API before the freeze.
created: 2026-11-10
---

# Decide whether scroll and JS-driven motion drop pixel rounding

## Symptom

okf/done/pixel-snap-at-draw.md drops the rounding under a running track
on a transform. Two kinds of motion stay rounded after it:

- A scroll offset. Under the wheel's spring or a fling's tween the content
  moves by whole device pixels. In the slow tail of a fling it steps one
  pixel every few frames.
- A value JS writes every frame: a pan under a finger (`ScrollView`
  withdraws its scroll entries during a drag, so the drag is a direct
  write), a pinch, a scrubbed progress. It has no track, so it rounds. A
  translate steps by whole device pixels, and a scale about the centre
  keeps the back-and-forth of up to 0.5 device px that one rounding leaves.

Neither is measured. Both are read off the rule, not off a frame-by-frame
read like the one in pixel-snap-at-draw.

## Why this is its own item

- Whole-pixel scroll was a decision
  (okf/done/pixel-snapped-paint-boxes.md), and it is what browsers do.
  A rounded movement only ever steps forward, so it cannot wobble, which
  was the symptom pixel-snap-at-draw fixes.
- Unrounded, a text's quad is sampled with linear filtering at a fraction
  of a pixel, so text is soft for as long as the scroll runs. A 180 ms pop
  hides that; a scroll the user reads during does not. A 1 px divider
  spreads over two rows and back as the fraction moves. Below display
  scale 2 this is expected to show.
- It costs a new transition spec, a hold constant, a `ScrollView` change,
  and a re-record at the end of a fling for every row recorded during it.

## First step: read it

Add a debug switch that puts `ScrollX` and `ScrollY` in the motion set of
pixel-snap-at-draw. Read a fling's tail and a wheel glide frame by frame,
rounded and unrounded, at display scale 1, 1.5 and 2: the movement per
frame, and the partial coverage on text stems and on a 1 px divider.

Decide from that read. If rounded scroll holds up, the scroll half closes
as a note under `okf/notes/`: a limitation, with the read as its evidence.

## Done looks like

If the read supports it:

- A running track on a scroll offset drops the rounding for the
  scroller's children. The scroller's own box and clip do not move, so
  they stay rounded. Scrolling text moves smoothly.
- A finger drag on a `ScrollView` goes through the transition engine, is
  smooth, and adds no frame of lag.
- A value written every frame under a follow spec moves unrounded and
  rounds again when the writes stop.

## What it involves

### Scroll in the motion set

`ScrollX` and `ScrollY` join the props whose running track sets the
`unrounded` flag, for the children only. Rows recorded under that motion
re-record once when it ends, by the rule pixel-snap-at-draw gives
recordings; after a fling that is every row that came into view during it,
in one frame.

### A follow spec

An ordinary track does not do for a value that follows input:
`transition_write` only retargets, so the value first moves at the next
`advance_transitions`, a frame behind the finger at best.

The engine gains a follow spec. A write lands on the value in the same
frame, and the track stays running until no write has come for
`FOLLOW_HOLD_MS`, a named constant past the gap of touch input slower than
the display, so a frame with no move does not bring snapping back mid-drag.
Then it settles like any track. `viewportTransition()` in
`packages/components/src/scroll-view.tsx` declares it on `scrollX` and
`scrollY` during a pan, in place of dropping them. The spec goes through the
transition decoder and the core types.

The follow spec is not tied to scroll: declared on a scale or a translate
it is the answer for a pinch or a drag, smooth while the writes come and
crisp at rest.

### The override is not this item

`pixelSnap={false}` is part of okf/done/pixel-snap-at-draw.md: it turns
the rounding off for a subtree, at rest too. A pan or a pinch can take it
today and move smoothly, at the cost of crispness at rest. It cannot give
smooth in motion and crisp at rest; the follow spec does, and that is what
this item is still for.

## Plan

### Decisions

1. **Scroll stays rounded.** A scroll offset moves its content by whole
   device pixels, under a glide, a fling and a finger drag alike. That is
   what Chrome, Firefox, iOS (`UIScrollView` content offsets on the screen
   scale) and Android (integer `scrollBy`) do. `ScrollX` and `ScrollY` do
   not join `MOTION_PROPS`. The read below can reverse this; the rule for
   that is stated before the read is run (see "The verdict").
2. **A value written directly stays rounded** (the pixel-snap-at-draw rule
   holds). The answer for smooth-in-motion and crisp-at-rest is a new
   transition kind, `"follow"`, declared on the property the app writes
   every frame. It lands if the read shows the pinch wobble, which the
   rule predicts.
3. **No runtime policy.** Pixel rounding is a per-subtree rendering rule,
   not an app-wide choice the runtime makes from a device fact; one app
   can hold body text that wants it and a map that does not. The knob is
   the existing per-subtree `pixelSnap={false}` (and `"follow"` per
   property); the observable is the transition end event and a new
   `unrounded` field on the tree record.
4. **Nothing breaks.** Every API change here is additive, so none of it
   has to land before the freeze. The behaviour stays as it is unless the
   read flips decision 1.

### The read

No debug switch and no runtime code. `pixelSnap={false}` on the scroller
gives the same frames as "scroll in the motion set" while the motion runs,
on three conditions the scene keeps: no raster root in the scrolled
content (motion clears at a raster root, the override does not), the
scroller's box on whole device pixels at every scale read (origin and
size even logical numbers, whole at 1, 1.5 and 2), and no scale change
(hinting follows the scale, not the flag). The one frame that differs is
the settling frame, where the motion-set mode would round again: its step
is the distance between the unrounded and the rounded picture at rest,
which both runs end on.

**Headless, the numbers.** New
`packages/components/tests/pixel-snap-scroll.test.tsx`. Each case is run
at `{ scale: 1 }`, `{ scale: 1.5 }` and `{ scale: 2 }`, once rounded and
once under a `<view pixelSnap={false}>` around the scroller; runs are
deterministic, so the two compare frame by frame by index. Every read is
`app.painted(viewport)`, where `viewport` is the `ScrollView`'s outer
view (found by `label` on a wrapper), the picture as that frame's own
paint drew it.

The scene: a `ScrollView` with rows of a `<text>` at a body size whose
line height is fractional, each row followed by a 1 px laid-out divider
(`<view height={1}>` with a background), enough rows for a long fling.

Routes:

- **Wheel glide.** `app.input([{ type: "wheel", x, y, deltaX: 0,
  deltaY: 100 }])` (one notch), then one read per frame for the spring's
  250 ms and a few frames of rest. A second run with three notches on
  three frames (a retargeted glide).
- **Fling.** `app.drag(from, to, { durationMs, pointerType: "touch" })`
  fast enough to fling, then one read per frame for `MOMENTUM_MS` (3333
  ms, 200 frames at 60) and a few frames of rest. The slow tail is the
  last half of it.
- **Finger drag.** `app.input` with a touch `down`, then per move one
  `app.input([{ type: "pointer", action: "move", ... }])` and one read
  (the move lands in the input's frame; the read's frame adds nothing to
  a direct write), at a slow speed (0.3 logical px per move) and a fast
  one (2.5), a rest of several frames, and the `up` (no fling).
- **Pinch** (a value JS writes). A `<view>` around a `<text>`, its
  `scale` written from the test loop each frame from 1 to 1.2 in small
  steps about the centre, then held; one read per write.
- **Pan** (a value JS writes). The same view's `x` written each frame in
  0.3 px steps.

Per frame, in device pixels, from one tracked text row and one divider
(helpers as in `packages/core/tests/pixel-snap-motion.test.tsx`: `ink`,
`moved`, `partial`):

- the ink centre's movement against the frame before: the per-frame
  series, the count of frames with no movement inside the motion (the
  stair), and the count of reversals past the pop test's `WOBBLE_PX`;
- text softness: the share of the row's ink pixels that are partial
  (alpha strictly between 0 and 255), against the same share at rest;
- the divider's partial rows (0 when it lands on the grid);
- the settling step: `moved` between the unrounded and the rounded read
  at rest.

The test prints these as one table per scale and route
(`console.log`) and asserts only what holds in both modes: the rounded
scroll never reverses, and both modes end on the same offset. Tuning
values are named constants.

**On real displays, the picture.** Numbers miss what a look sees, so the
maintainer looks too. A probe entry in the scratchpad (not checked in): a
`ScrollView` with the same rows inside
`<view label="snap-probe" pixelSnap={snap()}>`, and `registerDebug`
commands `snap` (`{ on: boolean }`) and `top` (an instant `scrollTo` to
0 through `scrollRef`). Run with
`bun run sol run <probe> --project --port 34899`, one client per display
scale the maintainer has (a 1x or 1.5x desktop or tablet, a phone above
2x). Per client:

1. POST `/mute?active=true`, POST `/stats?badge=false`.
2. GET `/tree?query=snap-probe`, then `/tree?root=<id>&depth=3` for the
   viewport view (the one with `overflow`): the smallest node that holds
   both the clip and the moving rows.
3. POST `/debug?name=top`, `/settle`, POST `/clock?scale=0`.
4. POST `/input` with one wheel notch at the viewport's centre.
5. 30 times GET
   `/snapshot?node=<viewport>&step=1&format=raw&client=<id>`, each
   written to the scratchpad: one frame advanced and captured inside it.
6. POST `/clock?scale=1`, POST `/debug?name=snap` with `{ "on": false }`,
   then 3 to 5 again.
7. A bun script in the scratchpad computes the same measures from the
   raw frames.
8. The fling is by hand: the maintainer flings with `snap` on and off on
   each client and says which tail reads better. Then POST
   `/mute?active=false` and `/stats?badge=true`.

### The verdict

Stated before the read, so the read cannot move it:

- **Scroll stays rounded** unless the maintainer, flinging on a client at
  display scale 1 or 1.5 with the probe, prefers the unrounded tail. The
  numbers then say what that costs: the softness share for the whole
  glide and the settling step. At 2 and above both effects are under
  half a logical pixel, so the scales below 2 decide. If it holds, the
  scroll half closes as `okf/notes/scroll-whole-pixel-steps.md`: a
  limitation, the tables as evidence, linked from
  `okf/done/pixel-snapped-paint-boxes.md`'s "where whole-pixel scroll was
  decided".
- **`"follow"` lands** if the rounded pinch shows reversals past
  `WOBBLE_PX` at any scale. The rule predicts up to half a device pixel
  back and forth: each child's box rounds by itself under a scale that
  moves its origin every frame. The pan is expected to stair and never
  reverse; it is read for the record, and it does not on its own make a
  case for `"follow"`.
- If the scroll verdict flips: `ScrollX` and `ScrollY` set the flag for
  the scroller's children only (a query beside `RenderTree::unrounded`,
  read where `snapped_scroll` and the child loop take their grid in
  `composite::record_node`), and `viewportTransition()` declares
  `"follow"` on `scrollX`/`scrollY` during a drag in place of dropping
  them. That is the "Done looks like" above, unchanged.

### The API

**`"follow"`** (additive). One more form of `Transition` in
`packages/core/src/types.d.ts`:

```ts
/**
 * For a value the app writes every frame from input (a pinch, a drag):
 * each write lands in its own frame, as a direct write does, and the
 * property counts as moving until no write has come for a short hold;
 * then it settles and `onTransitionEnd` fires. A moving `x`, `y`,
 * `scale`, `rotate`, origin or `perspective` is drawn off the pixel
 * grid, so it moves smoothly and is crisp again at rest.
 */
export type TransitionFollow = "follow"
export type Transition = TransitionSpring | TransitionTween | TransitionFollow | TransitionShorthand
```

- Per-property and under `all`. It takes no `delay`, `from` or `exit`:
  it is the string form only, so there is nothing to set them on, and the
  decoder rejects `"follow"` with a duration or a curve.
- The hold is `FOLLOW_HOLD_MS` in alloy, private: past two missed samples
  of touch input at 60 Hz on any display rate. No knob: an app that wants
  a longer stretch unrounded declares `pixelSnap={false}`.
- On a property outside `MOTION_PROPS` (`opacity`, `scrollX` while scroll
  stays rounded) it is a direct write that reports its end; documented.
- Observable: `onTransitionEnd({ property })` when the hold runs out, and
  `/settle` names it as a transition while it holds.

**`ScrollView` forwards `pixelSnap`** to its outer view. Its props type
has it today (`InputProps` extends `NodeProps`) and the component drops
it, so `<ScrollView pixelSnap={false}>` is silently ignored; it is the
per-scroller opt-out for smooth scroll. Additive.

**`unrounded: true` on the tree record**, on every node
`RenderTree::unrounded` is true for (a running track that moves its box,
a `"follow"` holding, or `pixelSnap={false}`), on the node whose own flag it is; its subtree
inherits it by the rule, as it inherits `pixelSnap`. The observable of
what the runtime did, for `/tree?props=true` and the `@solidrt/test`
node record. Additive.

### Steps

1. **Read** (no runtime code). The test and the probe above. Record the
   tables and the maintainer's look in
   `okf/notes/scroll-whole-pixel-steps.md` (or, if the verdict flips, in
   this item's Findings). Half a day.
2. **`ScrollView` forwards `pixelSnap`.**
   `packages/components/src/scroll-view.tsx` (the outer `<view>`),
   `packages/components/docs/scroll-view.md` (one line: whole-pixel scroll
   and the opt-out), a case in
   `packages/components/tests/scroll-view.test.tsx` (the outer view's
   record shows `pixelSnap: false`). Independent of the read.
3. **Docs say scroll rounds under a transition too.** Today
   `docs/guides/animation.md` ("Pixel snapping") and
   `packages/core/AGENTS.md` (the pixel-snapping paragraph) say "to move
   smoothly, go through a transition", which a scroll offset does not
   follow. One sentence each, and the `pixelSnap` doc in `types.d.ts`.
   STE in `docs/`.
4. **`"follow"`** (if the verdict says so).
   - `alloy/src/rendertree/transitions.rs`: `TransitionEntry` holds its
     motion as `Animate(TransitionSpec)` or `Follow`, so no track ever
     samples a follow; `motion.rs` is untouched. Beside the tracks, a
     follow record per (node, prop) with the time of its last write;
     `any_track` counts it; `FOLLOW_HOLD_MS` with its comment.
   - `alloy/src/rendertree/tree/transitions.rs`: `transition_write`, for a
     follow entry, refreshes the record and returns false, so the caller
     writes the value in this frame (no frame of lag);
     `advance_transitions` ends a record past the hold with Compose damage
     on the node (rounding back in that frame) and the end event, like a
     settling track. A held follow demands frames until it ends, as a
     delayed write does.
   - `flux/src/alloy_plugins/properties/transition.rs`: decode `"follow"`
     (a TypeError for the forms it rejects); the dump prints `follow`.
   - `packages/core/src/types.d.ts`: `TransitionFollow`.
   - Tests: `alloy/src/tests/` (a write lands in its frame, `unrounded`
     while held, false and Compose damage after the hold, the end event
     once per stretch, a write inside the hold extends it);
     `flux/src/tests/properties.rs` (decode and rejects); the pinch case of
     step 1 becomes `packages/core/tests/pixel-snap-motion.test.tsx`'s
     next block: no reversal under `"follow"`, one settling step bounded
     by `settleBound`.
   - Docs: `docs/guides/animation.md` (a short "Follow input" part beside
     "Pixel snapping", STE), `packages/core/AGENTS.md` (the paragraph
     names `"follow"` for pinch and drag), `packages/components/docs/motion.md`
     if it lists the transition forms.
   About a day.
5. **`unrounded` on the tree record.** `flux/src/alloy_plugins/inspect.rs`
   (beside `exiting`), the node record type in
   `packages/test/src/index.ts`, the record's field list in
   `packages/cli/agents/debugging.md`. A case in
   `packages/core/tests/pixel-snap-motion.test.tsx` (true while the
   translate track runs, absent before and after). Small.
6. **Close.** With the scroll note written and `"follow"` landed (or
   declined by the read), this item moves to `done/`; its Findings go to
   the note.

Size: small to medium. Half a day of reading, a day for `"follow"`, an
hour each for steps 2, 3 and 5.

### Rejected

- **Unrounded scroll by default** (Flutter keeps fractional offsets). Flutter
  draws its glyphs at the fractional position each frame; here a text is a
  cached raster drawn as a quad, so a fraction is sampled with linear
  filtering and the text is soft for the whole glide (3.3 s for a fling).
  It also reverses what every platform an app runs on does.
- **A default that follows the display scale** (round below 2x, not at or
  above). A hidden choice from a device fact, which would need the
  runtime-policy surface for a rendering detail, and the gain is smallest
  where it would apply: at 2x a step is already half a logical pixel.
- **A runtime policy** (`setScrollRounding`, in `runtimePolicies`). No
  device fact chooses it, and the answer differs per subtree within one
  app; the per-subtree prop already exists (WPF's
  `SnapsToDevicePixels` shape, inherited, rather than Godot's project-wide
  `snap_controls_to_pixels`).
- **`pixelSnap="motion"`** (round a subtree only when no write came for a
  while). It watches values, which pixel-snap-at-draw rejected; on an
  inherited prop it would watch every descendant's writes. `"follow"` is
  declared on the property the app writes, and reports its end.
- **The debug switch** of "First step". `pixelSnap={false}` gives the same
  frames in motion under the conditions above, so the read needs no code
  that is removed afterwards.

### Open questions for the maintainer

1. The verdict rule: scroll stays rounded unless your fling on a 1x or
   1.5x client prefers the unrounded probe. Agree that the look, not a
   threshold, decides?
2. `"follow"` as a bare string with a private hold, or an object form
   with a `hold` field? Recommended: the string; a knob for the hold has
   no case yet.

## Prior art

Browsers round scroll offsets to device pixels. `text-rendering:
geometricPrecision` and SVG's `shape-rendering` are per-element overrides.
WPF's `SnapsToDevicePixels` is inherited down the tree.

## Related

- okf/done/pixel-snap-at-draw.md: the rule, the `unrounded` flag this
  extends, and the `pixelSnap` override. It lands first.
- okf/done/pixel-snapped-paint-boxes.md: where whole-pixel scroll was
  decided.
