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

/** The event's point in every frame, or null when the node has none under
 * the pointer (PointerEvent.localX): no gesture starts or taps there. */
export let pointAt = (e: PointerEvent): PointerPoint | null => {
  let { clientX, clientY, localX, localY, parentX, parentY } = e
  if (localX === null || localY === null || parentX === null || parentY === null) return null
  return { clientX, clientY, localX, localY, parentX, parentY }
}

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
