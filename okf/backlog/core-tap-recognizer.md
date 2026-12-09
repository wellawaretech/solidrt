---
title: A tap recognizer in core
description: Core has pan, transform, swipe, long-press and double-tap recognizers in the arena but no tap, so a row inside a core-only scroller activates on the release of a drag, and package controls (2d, 3d cameras) derive a tap by hand; wanted an arena-aware createTap in core.
tags: [core, input, arena, components]
created: 2026-12-09
---

# A tap recognizer in core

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
