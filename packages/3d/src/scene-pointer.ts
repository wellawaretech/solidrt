// Pointer dispatch behind scene.handlers (and a view's): the element event
// model one tree deeper, with the SCENE - or the view whose leaf received
// the event - as the root of the walk. Down, move, up and wheel dispatch
// on the nearest hit, bubble from the struck instance (when the mesh is
// instanced) through the mesh and its ancestors and end at the root's
// listeners; over empty space the walk is the root alone (`mesh` null).
// Claiming is stopPropagation: a handler that stops an event keeps every
// later target, the root included, from seeing it, and the DOWN decides
// the press - a pointer whose down never reached the root stays claimed
// by the node chain for its move, up and tap too, so a mesh that drags
// itself stops its down once and an orbit control fed at the root never
// turns. Capture is per pointer to the press target, the root included: a
// drag from empty space keeps delivering to the root as it crosses meshes,
// exactly as a drag from a mesh keeps naming that mesh. Enter/leave pair
// on the struck node alone. Taps are synthesized here (DOM's click, which
// is primary-button only; Unity's IPointerClickHandler fires for every
// button and reports it, we do not): a primary-button press that releases
// on the same target within the tap slop (core's pastSlop: the touch
// tuning for a finger), the only pointer down for its whole press,
// counted up for repeats (DOM's detail, Unity's clickCount).
// @solidrt/2d's dispatch.ts is the same model one dimension down.
//
// Taps join core's arena as core's createTap does: a press whose walk
// has an onTap listener claims its pointer provisionally on the down, a
// recognizer that steals it (a scroller's pan, an orbit control's
// transform, a long-press at its timer) drops the tap, and the firing
// waits on a double-tap pending on the pointer (arena.defer). A press
// with no tap listener claims nothing, so a scene view inside a
// pressable leaves that pressable its press. dispose() releases the
// claims of presses in flight.
//
// Pure BY DESIGN (types and core's runtime-free input entry, nothing with
// GPU imports) so tests/dispatch.test.ts drives it headless with a fake
// pick.

import type { PointerEvent as ElementPointerEvent, PointerFeed } from "@solidrt/core"
import { arena, pastSlop } from "@solidrt/core/input"
import type { ArenaOwner } from "@solidrt/core/input"
import type { NodePointerEvent, SceneNode, ScenePointerListener } from "./node.ts"
import type { InstanceNode, Mesh } from "./mesh.ts"
import type { Hit, Scene, SceneHandlers, ViewHandle } from "./scene.ts"
import type { Vec3 } from "./math.ts"

// Successive taps closer in time than this, on the same target and within
// TAP_REPEAT_SLOP of each other, count up (Unity's 0.3 s clickCount
// window, Android's double-tap timeout).
const TAP_INTERVAL_MS = 300
// Window pixels a repeat tap may land from the previous one and still
// count: a thumb repeats within about this (Hammer.js uses 10, Android
// 100 dp); 20 tolerates touch without a mouse double-click spanning
// neighbouring meshes.
const TAP_REPEAT_SLOP = 20

// A point in scene pixels.
type ScenePoint = [x: number, y: number]

type HandlerName = "onPointerDown" | "onPointerMove" | "onPointerUp" | "onPointerCancel" | "onWheel" | "onTap"

// What a press captures, a hover tracks and a tap compares: the struck
// mesh, and the instance when the mesh is instanced.
type Target = { mesh: Mesh; instance: InstanceNode | null }

// One runtime event object serves every view (NodePointerEvent for the
// node chain, ScenePointerEvent at the root, plus the wheel and tap
// fields); the public types narrow it per handler.
type InternalEvent = {
  mesh: Mesh | null
  instance: InstanceNode | null
  currentTarget: SceneNode | Scene | ViewHandle
  point: Vec3 | null
  distance: number | null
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

// A pointer between its down and up: what it pressed (null = the root),
// whether the down reached the root, the down point for the slop, whether
// it has been the only pointer down for its whole press, and its arena
// owner while it holds the pointer for a tap (null once nothing would
// receive one, or another recognizer took the pointer).
type Press = {
  target: Target | null
  claimed: boolean
  clientX: number
  clientY: number
  moved: boolean
  alone: boolean
  arena: ArenaOwner | null
}

export type PointerInputDeps = {
  /** The root's pick: the camera ray through one of its pixels, hits
   * nearest first. */
  pick(x: number, y: number): Hit[]
  /** The root target's current size (handlersFor's layout scaling). */
  targetSize(): { width: number; height: number }
  /** The scene or view: the walk's root and the listeners' currentTarget. */
  root: Scene | ViewHandle
  /** The root's listeners, in registration order. */
  listeners: Set<ScenePointerListener>
}

export type PointerInput = {
  /** scene.handlers: for a leaf laid out at the target size. */
  handlers: SceneHandlers
  /** scene.handlersFor: for a leaf whose layout size differs (the
   * supersampling pattern); `layout` is read per event. */
  handlersFor(layout: () => { width: number; height: number }): SceneHandlers
  /** Release the arena claims of presses in flight; later firings drop. */
  dispose(): void
}

export function makePointerInput(deps: PointerInputDeps): PointerInput {
  let presses = new Map<number, Press>()
  let disposed = false
  let hover = new Map<number, Target>()
  let lastTap: { time: number; cx: number; cy: number; target: Target | null; count: number } | null = null

  let targetOf = (hit: Hit): Target => ({ mesh: hit.mesh, instance: hit.instance ?? null })
  let sameHit = (hit: Hit, target: Target): boolean => hit.mesh === target.mesh && (hit.instance ?? null) === target.instance
  let sameTarget = (a: Target | null, b: Target | null): boolean => (a === null ? b === null : b !== null && a.mesh === b.mesh && a.instance === b.instance)
  // The node the walk starts at, and the one enter/leave fire on.
  let nodeOf = (target: Target): Mesh | InstanceNode => target.instance ?? target.mesh
  // What the ray through a pixel strikes; nothing where the event has no
  // point on the scene.
  let pick = (at: ScenePoint | null): Hit[] => (at === null ? [] : deps.pick(at[0], at[1]))
  // The captured target's own hit, if the ray still strikes it.
  let hitOn = (target: Target | null, at: ScenePoint | null): Hit | null => {
    if (target === null) return null
    for (let h of pick(at)) if (sameHit(h, target)) return h
    return null
  }

  // Bubble from the struck node through its ancestors; then, when the
  // press lets it, the root's listeners (every one of them - the root is
  // the last stop, there is nothing left to claim). Returns whether the
  // root ran.
  let walk = (name: HandlerName, event: InternalEvent, toRoot: boolean): boolean => {
    for (let n: SceneNode | null = event.instance ?? event.mesh; n !== null && !event._walk.stopped; n = n.parent) {
      // A node that left the scene mid-press has no handlers to run.
      if (n._scene === null) continue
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
  let tapHeard = (target: Target | null, toRoot: boolean): boolean => {
    for (let n: SceneNode | null = target === null ? null : nodeOf(target); n !== null; n = n.parent) {
      if (n._scene !== null && n.onTap) return true
    }
    if (!toRoot) return false
    for (let listener of deps.listeners) if (listener.onTap) return true
    return false
  }
  let release = (pointerId: number, press: Press) => {
    if (press.arena !== null) arena.release(pointerId, press.arena)
  }

  // localX/localY arrive in the leaf's LAYOUT frame (the hit test undoes
  // every transform above it, design-size fits included), so a leaf laid
  // out at the target size - the built-in <Scene> leaf, a d-texture at
  // natural size - is already in scene pixels. Only a leaf deliberately
  // laid out at a DIFFERENT size (the supersampling pattern) needs the
  // ratio, and only the app knows that layout: handlersFor takes it.
  let makeHandlers = (layout: (() => { width: number; height: number }) | null): SceneHandlers => {
    // Null when no point of the leaf is under the pointer
    // (PointerEvent.localX).
    let toScene = (e: ElementPointerEvent): ScenePoint | null => {
      if (e.localX === null || e.localY === null) return null
      if (layout === null) return [e.localX, e.localY]
      let l = layout()
      let size = deps.targetSize()
      return [e.localX * (l.width > 0 ? size.width / l.width : 1), e.localY * (l.height > 0 ? size.height / l.height : 1)]
    }
    let makeEvent = (e: ElementPointerEvent, target: Target | null, at: ScenePoint | null, hit: Hit | null): InternalEvent => {
      let state = { stopped: false }
      return {
        mesh: target === null ? null : target.mesh,
        instance: target === null ? null : target.instance,
        currentTarget: target === null ? deps.root : nodeOf(target),
        point: hit === null ? null : hit.point,
        distance: hit === null ? null : hit.distance,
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
    let nearest = (at: ScenePoint | null): Hit | null => pick(at)[0] ?? null
    // Enter/leave go to one node directly, outside the walk: the event
    // in its node view.
    let hoverEvent = (e: ElementPointerEvent, target: Target, at: ScenePoint | null, hit: Hit | null): NodePointerEvent =>
      makeEvent(e, target, at, hit) as unknown as NodePointerEvent

    return {
      onPointerDown(e) {
        let at = toScene(e)
        let hit = nearest(at)
        // A down on a pointer still pressed (its up never came) drops
        // the stale press and its claim.
        let stale = presses.get(e.pointerId)
        if (stale) {
          release(e.pointerId, stale)
          presses.delete(e.pointerId)
        }
        // A second pointer landing ends "alone" for every press in flight.
        for (let p of presses.values()) p.alone = false
        let press: Press = { target: hit === null ? null : targetOf(hit), claimed: false, clientX: e.clientX, clientY: e.clientY, moved: false, alone: presses.size === 0, arena: null }
        presses.set(e.pointerId, press)
        press.claimed = !walk("onPointerDown", makeEvent(e, press.target, at, hit), true)
        // Claim the pointer for a tap someone would hear; a refused claim
        // (another recognizer holds it) is no tap.
        if ((e.button == null || e.button === 0) && tapHeard(press.target, !press.claimed)) {
          let owner: ArenaOwner = { cancel: () => void (press.arena = null) }
          if (arena.claim(e.pointerId, owner)) press.arena = owner
        }
      },
      onPointerMove(e) {
        let at = toScene(e)
        let press = presses.get(e.pointerId)
        if (press) {
          if (!press.moved && pastSlop(e, press)) press.moved = true
          walk("onPointerMove", makeEvent(e, press.target, at, hitOn(press.target, at)), !press.claimed)
          return
        }
        let hit = nearest(at)
        let prev = hover.get(e.pointerId) ?? null
        let changed = prev === null ? hit !== null : hit === null || !sameHit(hit, prev)
        if (changed) {
          if (prev !== null) {
            hover.delete(e.pointerId)
            let node = nodeOf(prev)
            if (node._scene !== null) node.onPointerLeave?.(hoverEvent(e, prev, at, null))
          }
          if (hit !== null) {
            let target = targetOf(hit)
            hover.set(e.pointerId, target)
            nodeOf(target).onPointerEnter?.(hoverEvent(e, target, at, hit))
          }
        }
        walk("onPointerMove", makeEvent(e, hit === null ? null : targetOf(hit), at, hit), true)
      },
      onPointerUp(e) {
        let at = toScene(e)
        let press = presses.get(e.pointerId)
        if (!press) {
          // A press this root never saw go down: deliver to what is under
          // it, as the element model does.
          let hit = nearest(at)
          walk("onPointerUp", makeEvent(e, hit === null ? null : targetOf(hit), at, hit), true)
          return
        }
        presses.delete(e.pointerId)
        // Still holding the pointer at the lift: nothing took it.
        let held = press.arena !== null
        release(e.pointerId, press)
        let under = hitOn(press.target, at)
        walk("onPointerUp", makeEvent(e, press.target, at, under), !press.claimed)
        // The tap rule: the primary button (DOM click; core's tap and
        // long-press gate the same way), the pointer kept in the arena,
        // no travel past the slop, alone for the whole press, released
        // over the target it pressed (empty space for the root itself; no
        // point of the scene at all is over neither).
        if (e.button != null && e.button !== 0) return
        if (!held || press.moved || !press.alone || pastSlop(e, press) || at === null) return
        let lifted = nearest(at)
        if (press.target === null ? lifted !== null : lifted === null || !sameHit(lifted, press.target)) return
        let time = e.timeStamp
        let repeat = lastTap !== null && time - lastTap.time <= TAP_INTERVAL_MS && sameTarget(lastTap.target, press.target) && Math.hypot(e.clientX - lastTap.cx, e.clientY - lastTap.cy) <= TAP_REPEAT_SLOP
        let count = repeat ? lastTap!.count + 1 : 1
        lastTap = { time, cx: e.clientX, cy: e.clientY, target: press.target, count }
        let tap = makeEvent(e, press.target, at, lifted)
        tap.tapCount = count
        let fire = () => {
          if (!disposed) walk("onTap", tap, !press.claimed)
        }
        if (!arena.defer(e.pointerId, fire)) fire()
      },
      onPointerCancel(e) {
        let at = toScene(e)
        let press = presses.get(e.pointerId)
        if (!press) {
          let hit = nearest(at)
          walk("onPointerCancel", makeEvent(e, hit === null ? null : targetOf(hit), at, hit), true)
          return
        }
        // The press ends where it was: the walk it captured, never a tap.
        presses.delete(e.pointerId)
        release(e.pointerId, press)
        walk("onPointerCancel", makeEvent(e, press.target, at, hitOn(press.target, at)), !press.claimed)
      },
      onWheel(e) {
        let at = toScene(e)
        let hit = nearest(at)
        let event = makeEvent(e, hit === null ? null : targetOf(hit), at, hit)
        event.deltaX = e.deltaX
        event.deltaY = e.deltaY
        walk("onWheel", event, true)
      },
      onPointerLeave(e) {
        let prev = hover.get(e.pointerId)
        if (prev === undefined) return
        hover.delete(e.pointerId)
        let node = nodeOf(prev)
        if (node._scene === null) return
        let at = toScene(e)
        node.onPointerLeave?.(hoverEvent(e, prev, at, null))
      },
    }
  }

  return {
    handlers: makeHandlers(null),
    handlersFor: makeHandlers,
    dispose() {
      if (disposed) return
      disposed = true
      for (let [pointerId, press] of presses) release(pointerId, press)
      presses.clear()
    },
  }
}

/**
 * Feed a pointer feed (createPointerFeed) from a root's listeners: the
 * events the meshes let through - a mesh that claims its press
 * (stopPropagation on its down) keeps a camera control bound to the feed
 * out of that drag, a drag on empty space or an unclaimed mesh orbits, a
 * wheel anywhere zooms. Returns the detach. The components do this for
 * their `pointer` prop; an imperative scene or view calls it directly.
 */
export function feedPointer(root: { listen(listener: ScenePointerListener): () => void }, feed: PointerFeed): () => void {
  return root.listen({
    onPointerDown: e => feed.handlers.onPointerDown(e.native),
    onPointerMove: e => feed.handlers.onPointerMove(e.native),
    onPointerUp: e => feed.handlers.onPointerUp(e.native),
    onPointerCancel: e => feed.handlers.onPointerCancel(e.native),
    onWheel: e => feed.handlers.onWheel(e.native),
  })
}
