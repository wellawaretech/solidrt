// Pointer dispatch behind view.handlers, shared by both layer kinds: the
// element event model one tree deeper, with the VIEW as the root of the
// walk. Down, move, up, cancel and wheel dispatch on the topmost hit sprite,
// bubble through its enclosing groups and end at the layer's listeners;
// over empty space the walk is the layer alone (`sprite` null). Claiming
// is stopPropagation: a handler that stops an event keeps every later
// target, the layer included, from seeing it, and the DOWN decides the
// press - a pointer whose down never reached the layer stays claimed by
// the sprite chain for its move, up and tap too, so a sprite that drags
// itself stops its down once and a camera attached at the root never
// pans. Capture is per pointer to the press target, the layer included: a
// drag from empty space keeps delivering to the layer as it crosses
// sprites, exactly as a drag from a sprite keeps naming that sprite.
// Enter/leave pair on the sprite alone. Taps are synthesized here (DOM's
// click, which is primary-button only; Unity's IPointerClickHandler fires
// for every button and reports it, we do not): a primary-button press
// that releases on the same target within the tap slop (core's pastSlop:
// the touch tuning for a finger), the only pointer down for its whole
// press, counted up for repeats (DOM's detail, Unity's clickCount).
//
// Taps join core's arena as core's createTap does: a press whose walk
// has an onTap listener claims its pointer provisionally on the down, a
// recognizer that steals it (a scroller's pan, the camera's transform, a
// long-press at its timer) drops the tap, and the firing waits on a
// double-tap pending on the pointer (arena.defer). A press with no tap
// listener claims nothing, so a view inside a pressable leaves that
// pressable its press. dispose() releases the claims of presses in
// flight.
//
// Pure BY DESIGN (types, camera.ts and core's runtime-free input entry,
// nothing with GPU imports) so tests/dispatch.test.ts drives it headless
// with a fake pick.

import type { PointerEvent as ElementPointerEvent } from "@solidrt/core"
import { arena, pastSlop } from "@solidrt/core/input"
import type { ArenaOwner } from "@solidrt/core/input"
import { unprojectCamera } from "./camera.ts"
import type { CameraUpdate } from "./camera.ts"
import type { LayerPointerListener, Sprite, SpriteGroup, LayerHandlers, SpritePointerEvent } from "./layer.ts"
import type { ViewHandle } from "./views.ts"

// Successive taps closer in time than this, on the same target and within
// TAP_REPEAT_SLOP of each other, count up (Unity's 0.3 s clickCount
// window, Android's double-tap timeout).
const TAP_INTERVAL_MS = 300
// Window pixels a repeat tap may land from the previous one and still
// count: a thumb repeats within about this (Hammer.js uses 10, Android
// 100 dp); 20 tolerates touch without a mouse double-click spanning
// neighbouring sprites.
const TAP_REPEAT_SLOP = 20

export type DispatchDeps = {
  size: () => [number, number]
  camera: () => CameraUpdate
  /** The layer's pick, `zoom` the camera zoom its floors are measured at. */
  pick: (x: number, y: number, zoom: number) => Sprite[]
  /** The view: the walk's root and the listeners' currentTarget. */
  root: ViewHandle
  /** The root's listeners, in registration order. */
  listeners: Set<LayerPointerListener>
}

// A point in layer pixels.
type LayerPoint = [x: number, y: number]

type HandlerName = "onPointerDown" | "onPointerMove" | "onPointerUp" | "onPointerCancel" | "onWheel" | "onTap"

// One runtime event object serves every view (SpritePointerEvent for the
// sprite chain, LayerPointerEvent at the root, plus the wheel and tap
// fields); the public types narrow it per handler.
type InternalEvent = {
  sprite: Sprite | null
  currentTarget: Sprite | SpriteGroup | ViewHandle
  x: number | null
  y: number | null
  timeStamp: number
  predicted: boolean
  pointerId: number
  pointerType: string
  button?: number
  shiftKey: boolean
  ctrlKey: boolean
  altKey: boolean
  metaKey: boolean
  native: ElementPointerEvent
  deltaX?: number
  deltaY?: number
  tapCount?: number
  // Its own object: a closure over the event would be a cycle, and every
  // event garbage that waits for a collection.
  _walk: { stopped: boolean }
  stopPropagation(): void
}

// A pointer between its down and up: what it pressed (null = the layer),
// whether the down reached the root, the down point for the slop, whether
// it has been the only pointer down for its whole press, and its arena
// owner while it holds the pointer for a tap (null once nothing would
// receive one, or another recognizer took the pointer).
type Press = {
  target: Sprite | null
  claimed: boolean
  clientX: number
  clientY: number
  moved: boolean
  alone: boolean
  arena: ArenaOwner | null
}

export type SpriteDispatch = {
  /** The view's handlers; `layout` scales events from a leaf laid out at
   * a size other than the view's (handlersFor). */
  handlersFor(layout: (() => { width: number; height: number }) | null): LayerHandlers
  /** Release the arena claims of presses in flight; later firings drop. */
  dispose(): void
}

export function spriteDispatch(deps: DispatchDeps): SpriteDispatch {
  let presses = new Map<number, Press>()
  let disposed = false
  let hover = new Map<number, Sprite>()
  let lastTap: { time: number; cx: number; cy: number; target: Sprite | null; count: number } | null = null

  // Bubble from the sprite through its groups; then, when the press lets
  // it, the root's listeners (every one of them - the root is the last
  // stop, there is nothing left to claim). Returns whether the root ran.
  let walk = (name: HandlerName, event: InternalEvent, toRoot: boolean): boolean => {
    for (let n: Sprite | SpriteGroup | null = event.sprite; n !== null && !event._walk.stopped; n = n._parent) {
      // An inert handle (removed mid-press) has no handlers to run.
      if (n.layer === null) continue
      let handler = n[name] as ((event: InternalEvent) => void) | undefined
      if (handler) {
        event.currentTarget = n
        handler(event)
      }
    }
    if (event._walk.stopped || !toRoot) return false
    event.currentTarget = deps.root
    for (let listener of deps.listeners) {
      let handler = listener[name] as ((event: InternalEvent) => void) | undefined
      if (handler) handler(event)
    }
    return true
  }

  // Whether a tap on `target` would reach a listener: a handler on the
  // chain, or on the root when the press lets the walk reach it.
  let tapHeard = (target: Sprite | null, toRoot: boolean): boolean => {
    for (let n: Sprite | SpriteGroup | null = target; n !== null; n = n._parent) {
      if (n.layer !== null && n.onTap) return true
    }
    if (!toRoot) return false
    for (let listener of deps.listeners) if (listener.onTap) return true
    return false
  }
  let release = (pointerId: number, press: Press) => {
    if (press.arena !== null) arena.release(pointerId, press.arena)
  }

  let handlersFor = (layout: (() => { width: number; height: number }) | null): LayerHandlers => {
    // Null when no point of the view is under the pointer
    // (PointerEvent.localX).
    let toLayer = (e: ElementPointerEvent): LayerPoint | null => {
      let x = e.localX
      let y = e.localY
      if (x === null || y === null) return null
      let l = layout?.()
      let [width, height] = deps.size()
      if (l && l.width > 0 && l.height > 0) {
        x *= width / l.width
        y *= height / l.height
      }
      // Undo the camera: screen -> world.
      return unprojectCamera(deps.camera(), x, y)
    }
    let makeEvent = (sprite: Sprite | null, at: LayerPoint | null, e: ElementPointerEvent): InternalEvent => {
      let state = { stopped: false }
      return {
        sprite,
        currentTarget: sprite ?? deps.root,
        x: at === null ? null : at[0],
        y: at === null ? null : at[1],
        timeStamp: e.timeStamp,
        predicted: e.predicted,
        pointerId: e.pointerId,
        pointerType: e.pointerType,
        button: e.button,
        shiftKey: e.shiftKey,
        ctrlKey: e.ctrlKey,
        altKey: e.altKey,
        metaKey: e.metaKey,
        native: e,
        _walk: state,
        stopPropagation() {
          state.stopped = true
        },
      }
    }
    let topmost = (at: LayerPoint | null): Sprite | null => (at === null ? null : (deps.pick(at[0], at[1], deps.camera().zoom ?? 1)[0] ?? null))
    // Enter/leave go to one sprite directly, outside the walk: the event
    // in its sprite view.
    let hoverEvent = (sprite: Sprite, at: LayerPoint | null, e: ElementPointerEvent): SpritePointerEvent =>
      makeEvent(sprite, at, e) as unknown as SpritePointerEvent

    return {
      onPointerDown(e) {
        let at = toLayer(e)
        let hit = topmost(at)
        // A down on a pointer still pressed (its up never came) drops
        // the stale press and its claim.
        let stale = presses.get(e.pointerId)
        if (stale) {
          release(e.pointerId, stale)
          presses.delete(e.pointerId)
        }
        // A second pointer landing ends "alone" for every press in flight.
        for (let p of presses.values()) p.alone = false
        let press: Press = { target: hit, claimed: false, clientX: e.clientX, clientY: e.clientY, moved: false, alone: presses.size === 0, arena: null }
        presses.set(e.pointerId, press)
        press.claimed = !walk("onPointerDown", makeEvent(hit, at, e), true)
        // Claim the pointer for a tap someone would hear; a refused claim
        // (another recognizer holds it) is no tap.
        if ((e.button == null || e.button === 0) && tapHeard(hit, !press.claimed)) {
          let owner: ArenaOwner = { cancel: () => void (press.arena = null) }
          if (arena.claim(e.pointerId, owner)) press.arena = owner
        }
      },
      onPointerMove(e) {
        let at = toLayer(e)
        let press = presses.get(e.pointerId)
        if (press) {
          if (!press.moved && pastSlop(e, press)) press.moved = true
          walk("onPointerMove", makeEvent(press.target, at, e), !press.claimed)
          return
        }
        let hit = topmost(at)
        let prev = hover.get(e.pointerId) ?? null
        if (prev !== hit) {
          if (prev && prev.layer) prev.onPointerLeave?.(hoverEvent(prev, at, e))
          if (hit) hit.onPointerEnter?.(hoverEvent(hit, at, e))
          if (hit) hover.set(e.pointerId, hit)
          else hover.delete(e.pointerId)
        }
        walk("onPointerMove", makeEvent(hit, at, e), true)
      },
      onPointerUp(e) {
        let at = toLayer(e)
        let press = presses.get(e.pointerId)
        if (!press) {
          // A press this layer never saw go down: deliver to what is
          // under it, as the element model does.
          walk("onPointerUp", makeEvent(topmost(at), at, e), true)
          return
        }
        presses.delete(e.pointerId)
        // Still holding the pointer at the lift: nothing took it.
        let held = press.arena !== null
        release(e.pointerId, press)
        walk("onPointerUp", makeEvent(press.target, at, e), !press.claimed)
        // The tap rule: the primary button (DOM click; core's tap and
        // long-press gate the same way), the pointer kept in the arena,
        // no travel past the slop, alone for the whole press, released
        // over the target it pressed (empty space for the layer itself; no
        // point of the layer at all is over neither).
        if (e.button != null && e.button !== 0) return
        if (!held || press.moved || !press.alone || pastSlop(e, press) || at === null || topmost(at) !== press.target) return
        let time = e.timeStamp
        let repeat =
          lastTap !== null &&
          time - lastTap.time <= TAP_INTERVAL_MS &&
          lastTap.target === press.target &&
          Math.hypot(e.clientX - lastTap.cx, e.clientY - lastTap.cy) <= TAP_REPEAT_SLOP
        let count = repeat ? lastTap!.count + 1 : 1
        lastTap = { time, cx: e.clientX, cy: e.clientY, target: press.target, count }
        let tap = makeEvent(press.target, at, e)
        tap.tapCount = count
        let fire = () => {
          if (!disposed) walk("onTap", tap, !press.claimed)
        }
        if (!arena.defer(e.pointerId, fire)) fire()
      },
      onPointerCancel(e) {
        let at = toLayer(e)
        let press = presses.get(e.pointerId)
        if (!press) {
          walk("onPointerCancel", makeEvent(topmost(at), at, e), true)
          return
        }
        // The press ends where it was: the walk it captured, never a tap.
        presses.delete(e.pointerId)
        release(e.pointerId, press)
        walk("onPointerCancel", makeEvent(press.target, at, e), !press.claimed)
      },
      onWheel(e) {
        let at = toLayer(e)
        let event = makeEvent(topmost(at), at, e)
        event.deltaX = e.deltaX
        event.deltaY = e.deltaY
        walk("onWheel", event, true)
      },
      onPointerLeave(e) {
        let at = toLayer(e)
        let prev = hover.get(e.pointerId)
        if (prev) {
          hover.delete(e.pointerId)
          if (prev.layer) prev.onPointerLeave?.(hoverEvent(prev, at, e))
        }
      },
    }
  }

  return {
    handlersFor,
    dispose() {
      if (disposed) return
      disposed = true
      for (let [pointerId, press] of presses) release(pointerId, press)
      presses.clear()
    },
  }
}
