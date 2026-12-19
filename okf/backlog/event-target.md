---
title: Add Event, EventTarget and CustomEvent, and addEventListener where flux has handler properties
description: flux has no Event, EventTarget or CustomEvent, and its event sources (WebSocket, AbortSignal) have handler properties only, so a library written against the standard that subscribes with addEventListener fails; add the three classes and make every standard event source an EventTarget, with the handler properties kept as the standard defines them.
created: 2026-12-19
---

# Add Event, EventTarget and CustomEvent, and addEventListener where flux has handler properties

## Symptom

Probed on the flux binary (2026-12-19): `Event`, `EventTarget` and
`CustomEvent` are `undefined`, and `new AbortController().signal
.addEventListener` is `undefined`. `WebSocket` and `AbortSignal` have
handler properties only (`onmessage`, `onabort`) and deliver plain-object
events (`standards_plugins/websocket.rs:33`, `standards_plugins/abort.rs:4`).
Socket and abort helpers in common libraries subscribe with
`addEventListener`, often with several listeners or `{ once: true }`. One
handler property per event cannot express that. The capability-states plan
also met this: it has a sticky event to publish and no `EventTarget` to
publish it on (`okf/plans/capability-states.md`).

## Done looks like

- `Event`, `EventTarget` and `CustomEvent` as the standard defines them for
  a target with no tree: `addEventListener` with `once`, `signal` and
  `capture` accepted (no tree, so no capture phase), `removeEventListener`,
  `dispatchEvent`, `preventDefault` with `cancelable`, and
  `stopImmediatePropagation`.
- `WebSocket` and `AbortSignal` are `EventTarget`s. Their events are
  `Event` instances (`MessageEvent`, `CloseEvent` for the socket), and the
  `on*` properties are the standard's event handler attributes on the same
  target, not a separate path.
- Every other standard surface in `standards_plugins/` with `on*`
  properties is checked and converted the same way. Each one stays or
  changes for a stated reason.
- `AbortSignal.timeout` and `AbortSignal.any`, which the standard builds on
  the same model.
- Tests cover listener order, `once`, removal while dispatching, `signal`
  removal, and a socket with two listeners.
- `packages/flux-types` declares the classes and the targets.

## Involves

- A JS source evaluated once per engine, as `streams.js` is, holding the
  three classes. The Rust side dispatches by calling the target's
  `dispatchEvent`.
- `flux:*` modules are not web standards and keep their own shape. This
  item covers the standard names only.
