// What the discrete recognizers (long-press, double-tap, swipe) share: the
// copied point of a pointer event, and the slop that separates a tap from
// a move. The event object itself is rewritten per node while it bubbles
// (window.ts dispatchPath), so a recognizer keeps a copy, never the event.

import type { PointerEvent } from "./types"
import { thresholdFor } from "./touch"

/** A pointer position in every frame the event carried: window pixels
 * (client), the handler node's own pixels (local), and the frame its
 * x/y live in (parent). */
export type PointerPoint = {
  clientX: number
  clientY: number
  localX: number
  localY: number
  parentX: number
  parentY: number
}

export let pointAt = (e: PointerEvent): PointerPoint => ({ clientX: e.clientX, clientY: e.clientY, localX: e.localX, localY: e.localY, parentX: e.parentX, parentY: e.parentY })

/** Whether the pointer has left the slop circle around the down: the tap
 * slop by default, the double tap's for a second down. The radius is the
 * touch tuning for the event's pointer type (touch.ts, thresholdFor), in
 * window points: `runtimePolicies.touch` for a finger, the fixed fallback for a mouse
 * or pen. Public for a custom recognizer, so its "still a tap" agrees with
 * core's. */
export let pastSlop = (e: PointerEvent, down: { clientX: number; clientY: number }, kind: "tapSlop" | "doubleTapSlop" = "tapSlop"): boolean => {
  let slop = thresholdFor(kind, e.pointerType)
  let dx = e.clientX - down.clientX
  let dy = e.clientY - down.clientY
  return dx * dx + dy * dy > slop * slop
}
