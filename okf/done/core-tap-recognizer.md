---
title: A tap recognizer in core
description: Core has pan, transform, swipe, long-press and double-tap recognizers in the arena but no tap, so a row inside a core-only scroller activates on the release of a drag, and package controls (2d, 3d cameras) derive a tap by hand; wanted an arena-aware createTap in core.
tags: [core, input, arena, components]
created: 2026-12-09
completed: 2026-12-09
---

# A tap recognizer in core

## Outcome

`createTap` (core tap.ts) is the pointer half press.ts had: a provisional
claim on the down, `pressed` with retention, an up inside fires (deferred
on a pending double-tap), a steal or a pointer cancel ends it.
`createPress` builds on it and keeps hover, focus, nav activation and
`pending`; its shape is unchanged.

The hand-derived taps were in the 2d and 3d scene pointer dispatch
(sprite and node `onTap`), not in the cameras. The dispatch walks scene
nodes, not elements, so it cannot spread `createTap` handlers; it joins
the arena the same way instead: a press with an `onTap` listener on its
walk claims its pointer, a steal drops the tap, the firing waits on
`arena.defer`, and dispose releases the claims. A press with no `onTap`
listener when it goes down claims nothing, so a scene view inside a
pressable leaves that pressable its press (the components hand the
dispatch their `onTap` prop itself, so no prop means no listener). The scenes' slop was a hard-coded 8 window px; it is
core's `pastSlop` now (exported, and from `@solidrt/core/input` beside
`arena` for the headless dispatch modules).

Joining the arena made a scene's claim able to outlive its press: an app's
own leaf removed mid-press never delivers the up to the dispatch, and the
mouse's pointer id would stay claimed for the whole app. Fixed in core,
not per leaf: core's pointer routing (window.ts) tracks the buttons held
on each pointer, and a down with none held (or with the same button still
marked held, its up lost) is a fresh press that drops any claim left on
the pointer and cancels its owner (arena.ts `freshPress`, internal). A
second mouse button during a press is a chord and keeps the claim.
Pending double-tap decisions are untouched, since they span two presses.

The router (alloy router.rs) ended a press at any button's up, so after a
chord's second button lifted the rest of the drag and its own up routed
by live hit test: a pan lost its moves, a tap stayed pressed. A press now
lasts until its last button lifts, as in the DOM; a chorded down and up
route along the press's frozen path, and the same button down again (its
up lost) starts a fresh press, the rule window.ts follows.

## Symptom

An app built on core alone puts tappable rows in a scroller (`createScroll`
plus `createPan`). The rows use `onPointerDown`/`onPointerUp`, as the
examples do, so a drag that starts on a row activates it on the release.
Nothing in core claims the row's pointer in the arena, so the pan winning
cancels nothing. The workaround is app-side: the scroller publishes a
`panning` signal through a context and each row reads it to drop its press.

The arena already does this for `createPress` in `@solidrt/components`
(press.ts): it claims provisionally on the down and is cancelled when a pan
steals the pointer. But that lives above core, so:

- an app on core alone has no pressable that cooperates with a pan;
- a package-level control (the 2d camera, the 3d cameras) cannot use
  `createPress` without inverting the layering, and derives a tap by hand as
  "a press that never engaged the transform recognizer".

AGENTS.md says there is no `onClick`/`onPress` and tells custom recognizers
to join the arena "or they will double-handle against scrollers and
pressables", but core offers no pressable to join with.

## What done looks like

A `createTap` in core beside `createPan`, `createSwipe`, `createLongPress`
and `createDoubleTap`: it claims its pointer in the arena on the down, fires
on an up over the node, and is cancelled when another recognizer (a pan
crossing its slop, a transform) takes the pointer. The 2d and 3d cameras use
it in place of their hand-derived tap. `createPress` in components builds on
it for the pointer half and keeps what is component-level (hover, focus,
keys, remote actions, `pending`). The core AGENTS.md names it where it
explains the arena.

## What it involves

- Split press.ts: the pointer and arena state machine moves to core as
  `createTap`; components keeps the press state (`pressed`, `hovered`,
  `focused`, `pending`) and the focus-nav and key wiring on top.
- Replace the hand-derived taps in packages/2d and packages/3d.
- A core-only test: a tap inside a pan, dragged past the slop, does not fire.
