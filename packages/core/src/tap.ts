// The tap recognizer: a primary-button down followed by an up over the
// node. The pressable's pointer half: components' createPress builds on
// it and adds hover, focus, keys and pending; a control in any package
// that needs "this node was tapped" uses it directly.
//
// Arena: the down claims the pointer provisionally. Pointer events
// dispatch leaf to root, so the innermost tap claims first and a tap
// further up the same path finds the pointer taken and stays out (no
// pressed state, no onTap). The claim is stealable: a pan crossing its
// slop, a transform or a long-press at its timer takes the pointer and
// this tap is cancelled (pressed retracts, nothing fires). A tap is a
// button's rule, not a slop rule (UIKit's touchUpInside): a drag that
// stays over the node and that nothing steals still taps, so a row in a
// scroller is cancelled by the scroller's pan, not by its own travel.
//
// Moves and the up arrive on the frozen down path, so the tap survives
// leaving the node: while outside its window-relative bounds `pressed`
// clears, wandering back in restores it, and only an up inside fires -
// at once, unless a double-tap is pending on the pointer (arena.pend),
// when the firing waits for that recognizer to fail and is dropped when
// it wins. Non-primary buttons do not start a tap. cancel() and a
// pointer cancel (the system taking the touch away) end it without
// firing; an unmount releases the claim and drops a deferred firing.
// Options are read at event time. Attach `ref` to the node for the
// bounds; without it every position counts as inside.

import { createSignal, onSettled } from "@solidjs/signals"
import type { PointerEvent } from "./types"
import { arena, type ArenaOwner } from "./arena"
import { pointAt, type PointerPoint } from "./gesture"
import { getBoundingBoxViewport } from "./core"

export interface TapOptions {
  /** The up over the node, with its position. */
  onTap?: (at: PointerPoint) => void
}

export function createTap(options: TapOptions) {
  let [pressed, setPressed] = createSignal(false)
  let node: { id: number } | null = null
  // The pointer this tap holds while in flight, and whether it was inside
  // at the last event (read on the up: the signal flushes on the
  // microtask, so it is not readable within the same dispatch).
  let active: number | null = null
  let inside = false

  let within = (e: PointerEvent) => {
    let b = node && getBoundingBoxViewport(node)
    if (!b) return true
    return e.clientX >= b.x && e.clientX < b.x + b.width && e.clientY >= b.y && e.clientY < b.y + b.height
  }

  let cancel = () => {
    if (active != null) {
      arena.release(active, owner)
      active = null
    }
    setPressed(false)
  }
  let owner: ArenaOwner = { cancel }

  let disposed = false
  onSettled(() => () => {
    disposed = true
    cancel()
  })

  let handlers = {
    onPointerDown: (e: PointerEvent) => {
      if (e.button != null && e.button !== 0) return
      if (active == null && arena.claim(e.pointerId, owner)) {
        active = e.pointerId
        inside = true
        setPressed(true)
      }
    },
    onPointerMove: (e: PointerEvent) => {
      if (active !== e.pointerId) return
      inside = within(e)
      setPressed(inside)
    },
    onPointerUp: (e: PointerEvent) => {
      if (active !== e.pointerId || (e.button != null && e.button !== 0)) return
      let fire = inside
      cancel()
      let at = pointAt(e)
      // Lifted with no point of the node under the pointer: off it.
      if (!fire || at === null) return
      let run = () => {
        if (!disposed) options.onTap?.(at)
      }
      if (!arena.defer(e.pointerId, run)) run()
    },
    onPointerCancel: (e: PointerEvent) => {
      if (active === e.pointerId) cancel()
    },
  }

  let ref = (n: { id: number }) => {
    node = n
  }

  return { pressed, ref, handlers, cancel }
}
