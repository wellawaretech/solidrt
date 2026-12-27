import { onSettled } from "@solidjs/signals"
import type { PointerEvent } from "./types"
import { arena } from "./arena"
import { createVelocityTracker, flingVelocity } from "./velocity"
import type { Velocity } from "./velocity"
import { thresholdFor } from "./touch"

export type PanAxis = "vertical" | "horizontal" | "both"

export interface PanOptions {
  /**
   * Which movement direction activates the pan. Slop is axis-aware: a
   * "vertical" pan only activates once vertical travel crosses the threshold,
   * so nested cross-axis scrollers each take only drags along their own axis.
   * Default "both" (straight-line distance).
   */
  axis?: PanAxis
  onPanStart?: () => void
  /**
   * Pointer movement since the previous event, in the handler node's PARENT
   * frame (the frame its own x/y live in: window pixels under no scaling
   * ancestor, design pixels under a designSize fit), so it applies 1:1
   * whether the consumer moves the node itself or content inside it.
   * Positive dx is rightward, positive dy downward.
   */
  onPanMove?: (dx: number, dy: number) => void
  /**
   * The lift, with the pointer's velocity at it in the same parent-frame
   * pixels per second (a least-squares fit over the last 100 ms, see
   * velocity.ts): the fling fact for whoever animates on. Zero when the
   * finger rested before lifting or moved under FLING_MIN_VELOCITY.
   */
  onPanEnd?: (velocity: Velocity) => void
  /**
   * The pan ended without its result: the system cancelled the pointer
   * (onPointerCancel), or another recognizer took it in the arena. Fired
   * instead of onPanEnd, only after onPanStart; whoever animates on
   * settles here, nothing flings.
   */
  onPanCancel?: () => void
}

// The pan recognizer: turns a drag into a movement-delta stream. On a down it
// arms and starts measuring; when travel from the down point crosses the slop
// along the enabled axis it activates, stealing the pointer in the arena (a
// press that provisionally owned it is cancelled - its feedback retracts) and
// resolving it so no other recognizer can take the drag over. If the arena is
// already resolved (an inner pan won first) the recognizer disarms and stays
// out. The slop distance itself is swallowed: deltas stream from the
// activation point on, and the up carries the lift velocity (velocity.ts: a
// fit over the last 100 ms of positions, zero after a rest or under the
// fling minimum) for momentum. Moves and the up arrive on the frozen down
// path, so an active pan keeps streaming when the pointer leaves the node
// or the window.
// cancel() is the external-cancel hook, the arena's; it and a pointer cancel
// end an active pan with onPanCancel instead of onPanEnd. Options are read
// at event time. Single-pointer by design; for
// multi-pointer pinch/rotate compose createTransform instead.
//
// Frames: the slop is finger travel, so it is measured in window pixels
// (clientX/clientY); the deltas are measured in the node's parent frame
// (parentX/parentY), the frame the node's own coordinates live in, so a
// scaled ancestor (a designSize fit) is accounted for and both the drag
// idiom (move the node) and the content idiom (scroll what is inside it)
// apply the delta unchanged. The event carries both frames exactly, on
// and off the node. A move with no point in the parent's frame (behind the
// eye of a perspective, under a scale of 0) is skipped: it gives no delta
// and no velocity sample, and the next move that has one carries the whole
// way from the last.
export function createPan(options: PanOptions) {
  // Down position (window pixels) while armed; last delivered position
  // (parent frame) while active.
  let origin: { x: number; y: number } | null = null
  let active: number | null = null
  let armed: number | null = null
  // Parent-frame positions of the active pointer, for the lift's velocity.
  let tracker = createVelocityTracker()

  let past = (e: PointerEvent) => {
    if (!origin) return false
    let dx = Math.abs(e.clientX - origin.x)
    let dy = Math.abs(e.clientY - origin.y)
    let axis = options.axis ?? "both"
    // Movement before a pan activates (touch.ts, panSlop). Below it a drag
    // still reads as a press (tap wiggle); crossing it is the positive
    // evidence that the gesture is a pan, at which point the pan steals the
    // pointer in the arena.
    let slop = thresholdFor("panSlop", e.pointerType)
    if (axis === "vertical") return dy >= slop
    if (axis === "horizontal") return dx >= slop
    return dx * dx + dy * dy >= slop * slop
  }

  let reset = () => {
    if (active != null) {
      arena.release(active, owner)
      active = null
    }
    armed = null
    origin = null
  }
  // The pan ends without its result, whatever took the pointer: the arena
  // (cancel) or the system (onPointerCancel). An unmount resets alone.
  let cancel = () => {
    let started = active != null
    reset()
    if (started) options.onPanCancel?.()
  }
  let owner = { cancel }

  // An unmount mid-drag must not leave a resolved claim behind.
  onSettled(() => reset)

  let handlers = {
    onPointerDown: (e: PointerEvent) => {
      if (e.button != null && e.button !== 0) return
      if (armed == null && active == null) {
        armed = e.pointerId
        origin = { x: e.clientX, y: e.clientY }
      }
    },
    onPointerMove: (e: PointerEvent) => {
      let { parentX, parentY } = e
      if (parentX === null || parentY === null) return
      if (armed === e.pointerId && past(e)) {
        if (arena.steal(e.pointerId, owner)) {
          active = e.pointerId
          armed = null
          origin = { x: parentX, y: parentY }
          tracker.reset()
          if (!e.predicted) tracker.push(parentX, parentY, e.timeStamp)
          options.onPanStart?.()
        } else {
          // The arena is resolved against us; the drag belongs elsewhere.
          reset()
        }
        return
      }
      if (active === e.pointerId && origin) {
        // The pan follows a predicted position; its velocity does not.
        if (!e.predicted) tracker.push(parentX, parentY, e.timeStamp)
        options.onPanMove?.(parentX - origin.x, parentY - origin.y)
        origin = { x: parentX, y: parentY }
      }
    },
    onPointerUp: (e: PointerEvent) => {
      if (active === e.pointerId) {
        // The up is not a sample: it sits where the last move left the
        // pointer, and its age is what tells a rest from a flick.
        let velocity = flingVelocity(tracker.velocity(e.timeStamp))
        reset()
        options.onPanEnd?.(velocity)
      } else if (armed === e.pointerId) {
        reset()
      }
    },
    onPointerCancel: (e: PointerEvent) => {
      if (active === e.pointerId) cancel()
      else if (armed === e.pointerId) reset()
    },
  }

  return { handlers, cancel }
}
