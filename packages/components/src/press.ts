import { createSignal, createMemo, createTap, onSettled, focusedNode } from "@solidrt/core"
import type { PointerEvent, KeyEvent } from "@solidrt/core"
import { registerNavAction } from "./focus-nav"
import { policy } from "./policy"
import { theme } from "./theme"

// A live view of a recognizer's state, not a snapshot: the fields are getters,
// so a consumer that reads one inside a JSX prop or child expression tracks that
// signal there and nothing else re-runs. Read them in those positions, not
// eagerly into a local, or the read lands in whatever scope destructured it.
//
// The states are the ones to draw. `pressed` and `hovered` are false while the
// control is disabled, and `hovered` is false for a finger, which rests on
// nothing, and under the touch interaction policy. `focused` is the plain fact,
// for behaviour; `focusVisible` is the one to draw a ring by (CSS
// :focus-visible): focused, under the focusRing policy.
export type PressState = {
  pressed: boolean
  hovered: boolean
  focused: boolean
  focusVisible: boolean
  pending: boolean
}

export interface PressOptions {
  // A returned promise marks the press `pending` until it settles - further
  // activations (pointer, key, remote) are ignored meanwhile, so an async
  // action (save, submit) cannot double-fire. A rejection still clears
  // pending and surfaces as an unhandled rejection. Typed `unknown` (not
  // `void | Promise<void>`) so plain handlers like `() => setOpen(true)`
  // keep compiling; any non-thenable return is ignored.
  onPress?: () => unknown
  disabled?: boolean
  onPointerDown?: (e: PointerEvent) => void
  onPointerUp?: (e: PointerEvent) => void
  onPointerCancel?: (e: PointerEvent) => void
  onPointerMove?: (e: PointerEvent) => void
  onPointerEnter?: (e: PointerEvent) => void
  onPointerLeave?: (e: PointerEvent) => void
  onKeyDown?: (e: KeyEvent) => void
  onFocus?: () => void
  onBlur?: () => void
}

// The press state shared by the pressable components, over core's
// createTap (tap.ts), which owns the pointer half: the primary-button down
// that claims the pointer in the arena, press retention while the pointer
// wanders out and back, the cancel when a pan or another recognizer takes
// the pointer, the up inside that fires (deferred while a double-tap is
// pending on the pointer). This file adds what is component-level: hover
// from enter/leave, focus, keyboard/remote/controller activation, the
// pending state of an async onPress, and the passthrough of the
// component's own pointer handlers. Options are read at event time, so
// passing a component's reactive props object keeps handler changes live.
// The host view must attach `ref` for retention bounds; without it every
// position counts as inside (the up always fires). cancel() is the
// external-cancel hook: the press ends without firing.
//
// Keyboard/remote/controller activation reads no key here: the ref registers
// onPress as the node's nav action, and the focus navigation's `select`
// action (Enter, Space, the remote center key, the pad's south button, or
// whatever the app bound) runs it while the node holds focus (see
// focus-nav.ts).
// A nav activation shows the pressed state briefly (theme.motion.fast, the
// feedback timing), so a key or pad press reads like a tap: the `select`
// edge carries no hold to track, so the flash is timed, not held.
// Press stays here, not in core, because it couples to this package's
// focus-nav (registerNavAction). Exported: a custom control builds its own
// root on it exactly as Button and Switch do, instead of wrapping Pressable
// (okf/plans/component-gestures.md).
export function createPress(options: PressOptions) {
  let [over, setOver] = createSignal(false)
  let [flashing, setFlashing] = createSignal(false)
  let node: { id: number } | null = null
  let unregisterNav: (() => void) | null = null

  // Async onPress: while a returned promise is unsettled the press is pending
  // and activations are ignored. `inflight` is a plain boolean because signal
  // writes flush on the microtask, so two activations in one dispatch would
  // both read pending() as false; the signal exists for the UI.
  let [pending, setPending] = createSignal(false)
  let inflight = false
  let activate = () => {
    if (options.disabled || inflight) return
    let result = options.onPress?.()
    if (result && typeof (result as Promise<void>).then === "function") {
      inflight = true
      setPending(true)
      // finally, not then(clear, clear): pending clears either way, but a
      // rejection keeps propagating to the unhandled-rejection report
      // instead of being swallowed here.
      ;(result as Promise<void>).finally(() => {
        inflight = false
        setPending(false)
      })
    }
  }

  let tap = createTap({ onTap: activate })
  // Pressed while a pointer holds the tap inside the node, or while a nav
  // activation's flash runs.
  let pressed = createMemo(() => (tap.pressed() || flashing()) && !options.disabled)
  let hovered = createMemo(() => over() && !options.disabled && policy.interaction !== "touch")

  // Focus is derived from core's reactive focus rather than tracked through
  // the onFocus/onBlur handlers - one source of truth. Memoized so a focus
  // move propagates into styling only for the two controls whose value flips.
  // focusedNode() is read FIRST, unconditionally: the memo may first compute
  // before the ref has set `node`, and short-circuiting past the read would
  // leave the memo with no dependency, frozen false forever.
  let focused = createMemo(() => {
    let id = focusedNode()
    return id != null && id === node?.id
  })
  let focusVisible = createMemo(() => focused() && policy.focusRing)

  // One stable object of getters, handed out as-is. Returning a fresh snapshot
  // instead would read both signals at call time, making them dependencies of
  // the caller's scope - and for render-prop children that scope is the one
  // that builds the subtree, so a hover or press would rebuild it. A rebuild
  // mid-gesture replaces a nested recognizer with a fresh one that never saw
  // the down, so its up fires nothing: invisible with a mouse (hover settles
  // long before the click) and fatal on touch, where the finger's arrival flips
  // the ancestor's hover during the very gesture it is meant to recognize.
  let live: PressState = {
    get pressed() {
      return pressed()
    },
    get hovered() {
      return hovered()
    },
    get focused() {
      return focused()
    },
    get focusVisible() {
      return focusVisible()
    },
    get pending() {
      return pending()
    },
  }
  let state = (): PressState => live

  // The nav activation's pressed flash.
  let flash: ReturnType<typeof setTimeout> | null = null
  let endFlash = () => {
    if (flash != null) clearTimeout(flash)
    flash = null
    setFlashing(false)
  }
  let navActivate = () => {
    if (options.disabled || inflight) return
    if (flash != null) clearTimeout(flash)
    setFlashing(true)
    flash = setTimeout(() => {
      flash = null
      setFlashing(false)
    }, theme.motion.fast)
    activate()
  }
  let ref = (n: { id: number }) => {
    node = n
    tap.ref(n)
    unregisterNav?.()
    unregisterNav = registerNavAction(n.id, navActivate)
  }

  let cancel = () => {
    endFlash()
    tap.cancel()
  }

  // The tap releases its own claim at the unmount; the flash and the nav
  // action are this file's.
  onSettled(() => () => {
    endFlash()
    unregisterNav?.()
  })

  let handlers = {
    onPointerDown: (e: PointerEvent) => {
      tap.handlers.onPointerDown(e)
      options.onPointerDown?.(e)
    },
    onPointerMove: (e: PointerEvent) => {
      tap.handlers.onPointerMove(e)
      options.onPointerMove?.(e)
    },
    onPointerUp: (e: PointerEvent) => {
      tap.handlers.onPointerUp(e)
      options.onPointerUp?.(e)
    },
    onPointerCancel: (e: PointerEvent) => {
      tap.handlers.onPointerCancel(e)
      options.onPointerCancel?.(e)
    },
    onPointerEnter: (e: PointerEvent) => {
      if (e.pointerType !== "touch") setOver(true)
      options.onPointerEnter?.(e)
    },
    onPointerLeave: (e: PointerEvent) => {
      if (e.pointerType !== "touch") setOver(false)
      options.onPointerLeave?.(e)
    },
    onKeyDown: (e: KeyEvent) => {
      options.onKeyDown?.(e)
    },
    onFocus: () => {
      options.onFocus?.()
    },
    onBlur: () => {
      options.onBlur?.()
    },
  }

  return { pressed, hovered, focused, focusVisible, pending, state, ref, handlers, cancel }
}
