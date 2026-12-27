// createErrorBoundary comes from signals, not solid-js: solid-js marks it
// @internal (an app writes <Errored>, a renderer reaches for the primitive)
// and leaves it out of its public types.
import { createErrorBoundary, createRoot, getOwner, onCleanup, NotReadyError, runWithOwner, untrack } from "@solidjs/signals"
import { createRenderer } from "@solidjs/universal"
import type { Element } from "solid-js"
import * as tree from "flux:rendertree"
import { registerStat } from "sol:dev"
import { attachWindow, setWindowRoot } from "./window"
import { setEventHandler, setFocusable, setTextInputHints, cleanupNode, focusCandidates, focusedNode, setFocus } from "./core"
import { TEXT_DEFAULT_KEYS, isTextDefaultKey, textDefaultsScope } from "./text-defaults"
import type { NodeDefaults } from "./text-defaults"
import type { TextDefaultKey } from "./types"

export { getEventHandler } from "./core"

export let nodes = new Map()

// export { registerPropHandler, registerNodeCleanup } from "./hooks"

type ElementType = string

// ProxyNode: Lightweight proxy for Rust-side nodes
// Caches parent/child references to avoid FFI calls for tree queries
interface ProxyNode {
  readonly id: number
  readonly elementType: ElementType
  parent?: ProxyNode
  children: ProxyNode[]
  // True while the reactive owner that created the node lives. A held node
  // is never freed by the sweep; its owner's cleanup releases it.
  held: boolean
  // A <text>/<d-text> built in a withTextDefaults: its scope, and
  // the default keys the element sets itself (text-defaults.ts).
  defaults?: NodeDefaults
}

// ------ Node lifetime --------
//
// A node lives while it is mounted, or while the reactive owner that built
// it lives (okf/done/renderer-node-lifetime.md). Removing a node detaches
// it; the end-of-tick sweep frees it only once it is both detached and
// released. So a node removed and re-inserted in a later tick (an <Errored>
// reset, a <Loading> re-arm, a children()-resolved slot under a remounting
// wrapper) is still there, and a scope that disposes (a <For> row, a
// <Show> branch, a re-run memo, a retried suspend) takes its build with it.
// A node built outside any owner (an event handler, a timer, an effect's
// apply phase) is freed at the end of the tick it is detached in.
//
// A text node is a value, not an identity: universal's insert builds a
// fresh one for every string it shows (a sentinel for an empty list too)
// and never inserts a removed one again, and an app never holds one (a
// JSX string is not a node). So a removed text node goes to the sweep
// whoever built it, and a free takes held text children along. Holding
// it would park one dead node per insert site for the life of its scope.
//
// Each held node registers its own cleanup on the owner. One closure per
// owner run would be cheaper, but a run cannot tell where the previous run
// ended: Solid parks a re-running computation's cleanups and runs them at
// the commit, after the new run has built its nodes under the same owner.
// A per-node cleanup lands in the run that built the node, whatever the
// order.
//
// A parked node keeps no focus: the sweep that follows a removal clears the
// focus when the focused node no longer reaches the shown window, and
// getFocusables lists only nodes that do. A move within the tick keeps it.

// The element type of a string child (see createTextNode).
const TEXT_NODE = "#text"

let id = 1
function createProxyNode(elementType: ElementType): ProxyNode {
  let node: ProxyNode = { id, elementType, children: [], held: false }
  nodes.set(id, node)
  id += 1
  if (getOwner() !== null) {
    try {
      onCleanup(() => release(node))
      node.held = true
    } catch {
      // A scope that refuses cleanups (a ref callback, onSettled, a
      // createTrackedEffect body) cannot hold the node, so it stays
      // unowned: freed at the end of the tick it is removed in. Signals has
      // no public test for such a scope, so the refusal is how we learn it,
      // and in dev Solid reports it once as CLEANUP_IN_FORBIDDEN_SCOPE
      // (packages/core/AGENTS.md says to build nodes in the component body).
    }
  }
  return node
}

// Whether `node` outlives a removal: held by its owner, and not a text node.
function outlivesRemoval(node: ProxyNode): boolean {
  return node.held && node.elementType !== TEXT_NODE
}

// The owner that built `node` disposed (or re-ran): from now on only its
// mount keeps it. A node already detached goes to the sweep now.
function release(node: ProxyNode): void {
  node.held = false
  if (node.parent === undefined && node.elementType !== "window" && nodes.has(node.id)) queueDestroy(node)
}

// The detached subtrees on the mirror, each judged by its top node: parked
// when a live owner holds the top (removed for a later insert, or built and
// not yet inserted), loose when nothing does (what the leak sentinel warns
// about). Every node of a subtree counts. Windows are roots, not detached,
// and a subtree awaiting the end-of-tick free is neither.
interface Detached {
  parked: number
  loose: number
  looseByType: Map<string, number>
}

function detachedNodes(): Detached {
  let result: Detached = { parked: 0, loose: 0, looseByType: new Map() }
  let visit = (n: ProxyNode, parked: boolean) => {
    if (parked) result.parked += 1
    else {
      result.loose += 1
      result.looseByType.set(n.elementType, (result.looseByType.get(n.elementType) ?? 0) + 1)
    }
    for (let child of n.children) if (child.parent === n) visit(child, parked)
  }
  for (let node of nodes.values()) {
    if (node.parent !== undefined || node.elementType === "window" || pendingDestroy.has(node.id)) continue
    visit(node, node.held)
  }
  return result
}

registerStat("parkedNodes", () => detachedNodes().parked)
registerStat("looseNodes", () => detachedNodes().loose)

// Whether `node` is in the shown window's tree: its mount chain ends at the
// window on screen (before the first one shows, at any window).
function isShown(node: ProxyNode | undefined): boolean {
  if (node === undefined) return false
  let top = node
  while (top.parent !== undefined) top = top.parent
  return top.elementType === "window" && (windowRoot === undefined || top === windowRoot)
}

/**
 * Node ids currently declaring `focusable` in the shown window, for building
 * focus navigation (spatial/D-pad movement, tab order). A removed node, kept
 * for a later insert, is left out until it is mounted again. A snapshot, not
 * reactive; pair with getBoundingBoxViewport for their geometry.
 */
export function getFocusables(): number[] {
  let shown: number[] = []
  for (let id of focusCandidates()) if (isShown(nodes.get(id))) shown.push(id)
  return shown
}

// An insert of a node the sweep already freed: its owner disposed while it
// was detached. Named here, before the native tree sees an unknown id.
function assertLive(node: ProxyNode, where: string): void {
  if (nodes.has(node.id)) return
  throw new Error(
    `${where}: <${node.elementType}> #${node.id} was freed: the scope that built it disposed before it was mounted again. ` +
      `Build it in a scope that lives as long as you keep it (createRoot).`,
  )
}

// Ancestor chain for event dispatch: node ids from `id` (inclusive) to the
// root, following the mount tree (a portaled node reports its mount point's
// chain, not its lexical one). Empty when the id is unknown.
export function getNodePath(id: number): number[] {
  let path: number[] = []
  let node: ProxyNode | undefined = nodes.get(id)
  for (; node; node = node.parent) path.push(node.id)
  return path
}

// Detached, released nodes awaiting the destroy sweep, keyed by id so a
// re-insert can cancel one. See queueDestroy / flushDestroy.
let pendingDestroy = new Map<number, ProxyNode>()
let destroyScheduled = false

// Frees a detached node and its subtree on both sides. Descendants that were
// moved out (their parent no longer points here) are left alone, and so is a
// held descendant: its owner still lives, so it is detached and parked, not
// freed (a children()-resolved slot inside a wrapper that goes). The holds
// are unlinked first, while the native parent still exists, then the rest
// is freed. Clear focus before dropping handlers so onBlur still fires for a
// focused descendant.
function destroyNode(node: ProxyNode): void {
  let freed: ProxyNode[] = []
  let collect = (n: ProxyNode) => {
    freed.push(n)
    let kept = false
    for (let child of n.children) {
      if (child.parent !== n) continue
      if (outlivesRemoval(child)) {
        tree.detachNode(n.id, child.id)
        child.parent = undefined
        kept = true
      } else collect(child)
    }
    if (kept) n.children = n.children.filter(child => child.parent === n)
  }
  collect(node)
  tree.destroyNode(node.id)
  // Read once, untracked: destroyNode runs inside effect apply phases (the
  // root boundary's swap, the end-of-tick sweep), where a per-node signal
  // read is a STRICT_READ_UNTRACKED warning per node.
  let focused = untrack(focusedNode)
  for (let n of freed) {
    if (n.id === focused) setFocus(null)
    nodes.delete(n.id)
    cleanupNode(n.id)
    n.defaults?.scope.nodes.delete(n)
  }
}

// Queues a detached node for the end-of-tick sweep. Called for a node nothing
// holds: removed while unowned or released, or released while detached.
function queueDestroy(node: ProxyNode): void {
  pendingDestroy.set(node.id, node)
  scheduleSweep()
}

function scheduleSweep(): void {
  if (destroyScheduled) return
  destroyScheduled = true
  Promise.resolve().then(flushDestroy)
}

// End-of-tick sweep: free every pending node still detached and released. A
// node re-inserted this tick had its entry removed by insertNode (it moved,
// not died); one still parentless and released here is genuinely gone. One
// a parent's free in this same batch took already is skipped. Then the
// focus: a removal this tick that left the focused node off the shown
// window (parked, or inside a parked subtree) clears it, as a free does.
function flushDestroy(): void {
  destroyScheduled = false
  let batch = pendingDestroy
  pendingDestroy = new Map()
  for (let node of batch.values()) {
    if (node.parent === undefined && !node.held && nodes.has(node.id)) destroyNode(node)
  }
  let focused = untrack(focusedNode)
  if (focused !== null && !isShown(nodes.get(focused))) setFocus(null)
}

// Detaches `node` from `parent`, keeping the subtree alive so it can be
// re-inserted elsewhere (a move) - matching DOM removeChild. A node nothing
// holds goes to the end-of-tick sweep, freed unless something re-attaches
// it by then; a held one stays parked until its owner releases it.
// Hoisted out of the renderer config so createPortal can reuse it
// (createRenderer does not return its removeNode hook).
function removeNode(parent: ProxyNode, node: ProxyNode): void {
  if (!node || !parent) return
  // A node that is not this parent's child is not removed from it, as DOM
  // removeChild refuses a non-child: universal's array reconciler removes
  // by its old list, so a node one insert moved elsewhere in the same tick
  // reaches here under its former parent. Unlinking it would mark the
  // mirror detached while the native tree still shows it in its new place.
  if (node.parent !== parent) return

  // console.debug("[sol] removeNode", parent.id, node.id)

  // Update JS tree references
  let index = parent.children.indexOf(node)
  if (index !== -1) {
    parent.children.splice(index, 1)
  }
  node.parent = undefined

  tree.detachNode(parent.id, node.id)

  if (!outlivesRemoval(node)) {
    node.held = false
    queueDestroy(node)
  } else scheduleSweep()
}

// ------ Leak sentinel (dev only) --------

// A node nothing holds and nothing mounts leaks permanently, natively and in
// the maps here: no owner releases it and no removal queues it. With node
// lifetime following the owner, that is a node built outside any reactive
// scope (an event handler, a timer, an effect's apply phase) and never
// inserted. Rather than bookkeeping on the hot create/insert paths, orphans
// are derived from the proxy map itself: every node of a detached subtree
// whose top nothing holds (detachedNodes' loose count, the looseNodes stat),
// not awaiting the destroy sweep. window.ts runs the scan on a rendered frame every few
// seconds; dev bundles only (sol always defines import.meta.env.DEV, so a
// production bundle folds the check into a constant early return).
const SENTINEL_INTERVAL_MS = 5000
let sentinelDue = 0
let warnedLeakTypes = new Set<string>()
// The orphan total's order of magnitude (floor of log10) at the last
// warning: a leak that keeps growing at a stable set of types warns again
// each time the total crosses the next power of ten.
let warnedMagnitude = -1

export function scanForOrphans(now: number): void {
  if (!import.meta.env.DEV) return
  if (now < sentinelDue) return
  sentinelDue = now + SENTINEL_INTERVAL_MS
  let { loose: total, looseByType: counts } = detachedNodes()
  if (total === 0) return
  // Warn when a new element type joins the orphans or the total crosses the
  // next order of magnitude, but list every type with its count so the
  // breakdown always adds up to the total.
  let fresh = [...counts].filter(([type]) => !warnedLeakTypes.has(type))
  let magnitude = Math.floor(Math.log10(total))
  if (fresh.length === 0 && magnitude <= warnedMagnitude) return
  for (let [type] of fresh) warnedLeakTypes.add(type)
  warnedMagnitude = magnitude
  let list = [...counts].map(([type, n]) => `<${type}> x${n}`).join(", ")
  console.warn(
    `Leak sentinel: ${total} nodes are unreachable and will never be freed: ${list}. ` +
      `Nothing holds them: each was built outside any reactive scope (an event handler, a ` +
      `timer, an effect's apply phase, runWithOwner(null, ..)) and never inserted. Insert ` +
      `what such code builds, or build it in a scope that owns it (createRoot, disposed ` +
      `when you are done with it). The next warning comes when a new element type joins ` +
      `the list or the total passes ${10 ** (magnitude + 1)}.`,
  )
}

// A property the native tree rejected must not take down the reactive system:
// a typo'd, not-yet-implemented, or detached-only prop poisons only itself.
// Warn once per element kind + property with a stack (the dev server remaps
// its frames to the .tsx source), then ignore further writes of the same pair.
let warnedRejectedProps = new Set<string>()

function setTreeProperty(node: ProxyNode, name: string, value: unknown): void {
  try {
    tree.setProperty(node.id, name, value)
  } catch (e) {
    // Name-level rejections (the exact prefixes apply_jsx in flux emits) are
    // warn-and-continue so a stale prop does not kill the app; a bad VALUE for
    // a known property rethrows, per the throw-in-dev validation policy.
    let message = String(e)
    if (!message.includes("Unknown property") && !message.includes("Detached-only")) throw e
    let key = node.elementType + "." + name
    if (warnedRejectedProps.has(key)) return
    warnedRejectedProps.add(key)
    let stack = new Error().stack ?? ""
    console.warn(`Ignoring property '${name}' on <${node.elementType}>: ${message}\n${stack}`)
  }
}

// Applies a single prop to a node: routes events to the handler registry,
// parses color strings/gradients, and forwards everything else to the tree.
// Shared by the renderer's setProperty hook and by createElement, which since
// the dom-expressions "universal" template passes static props inline as a
// second argument rather than as separate setProp calls.
// A property's route is a function of its name alone, so the classifying
// regex and compares run once per unique name; per write it is one Map get.
const ROUTE_TREE = 0
const ROUTE_EVENT = 1
const ROUTE_FOCUSABLE = 2
const ROUTE_HINTS = 3
const ROUTE_TEXT_DEFAULT = 4
let propRoutes = new Map<string, number>()

function routeFor(name: string): number {
  let route = propRoutes.get(name)
  if (route === undefined) {
    route = /^on[A-Z]/.test(name)
      ? ROUTE_EVENT
      : name === "focusable"
        ? ROUTE_FOCUSABLE
        : name === "textInputHints"
          ? ROUTE_HINTS
          : isTextDefaultKey(name)
            ? ROUTE_TEXT_DEFAULT
            : ROUTE_TREE
    propRoutes.set(name, route)
  }
  return route
}

function applyProp<T>(node: ProxyNode, name: string, value: T): void {
  if (!node) return

  // console.debug("[sol] applyProp", node.id, name, value)

  switch (routeFor(name)) {
    case ROUTE_EVENT:
      // A non-function, non-null value on an on* name is not a handler;
      // fall through to the tree so the native side rejects it.
      if (value == null || typeof value === "function") {
        setEventHandler(node.id, name, value as Function | null | undefined)
        return
      }
      break
    case ROUTE_FOCUSABLE:
      setFocusable(node.id, value === true)
      return
    case ROUTE_HINTS:
      setTextInputHints(node.id, value as any)
      return
    case ROUTE_TEXT_DEFAULT: {
      // On a node under a text defaults provider: a non-null value is the
      // element's own and the provider skips the key; null or undefined
      // hands the key back to the value the node's other defaults were
      // written from, which the provider's effect brings up to date.
      // Elsewhere (a <span>, a text outside any provider) a plain write.
      let defaults = node.defaults
      if (defaults === undefined) break
      if (value != null) {
        defaults.explicit.add(name)
        break
      }
      defaults.explicit.delete(name)
      let fallback = defaults.written[name as TextDefaultKey]
      setTreeProperty(node, name, fallback === undefined ? value : fallback)
      return
    }
  }

  setTreeProperty(node, name, value)
}

let renderer = createRenderer<ProxyNode>({
  createElement: (elementType: string, props?: Record<string, any>): ProxyNode => {
    let proxy = createProxyNode(elementType)

    // console.debug("[sol] createElement", proxy.id, elementType)

    if (elementType === "window") tree.createRoot(proxy.id)
    else tree.createNode(proxy.id, elementType)

    // A <text>/<d-text> built in a withTextDefaults joins its scope
    // before the static props apply, so a static key counts as the
    // element's own. The values are read untracked: a <Show>/<For> callback
    // building the text must not subscribe to them and rebuild on a change
    // (the provider's effect writes a change).
    let scope = elementType === "text" || elementType === "d-text" ? textDefaultsScope() : null
    if (scope !== null) {
      proxy.defaults = { scope, explicit: new Set(), written: untrack(scope.values) }
      scope.nodes.add(proxy)
    }

    // The universal JSX template hands static props here as an object. The
    // compiler routes children/ref expressions through their own hooks, so
    // those names only appear here in degenerate literal forms (children="hi",
    // a bare ref) - let them flow to the tree so the unknown-property warning
    // reports them instead of dropping them silently.
    if (props) {
      for (let name in props) {
        applyProp(proxy, name, props[name])
      }
    }

    // The defaults of the keys no static prop named (a static key wrote its
    // value, or its default, above).
    if (proxy.defaults !== undefined) {
      let values = proxy.defaults.written
      for (let key of TEXT_DEFAULT_KEYS) {
        let value = values[key]
        if (value !== undefined && !(props && key in props)) setTreeProperty(proxy, key, value)
      }
    }

    return proxy
  },

  // A string child of <text> or <span>: a run of its parent's content, with
  // no element form of its own (the DOM's "#text" node name).
  createTextNode: (value: string): ProxyNode => {
    let proxy = createProxyNode(TEXT_NODE)
    // console.debug("[sol] createTextNode", proxy.id, value)
    tree.createNode(proxy.id, TEXT_NODE)
    tree.setProperty(proxy.id, "text", "" + value)
    return proxy
  },

  replaceText: (node: ProxyNode, value: string): void => {
    // console.debug("[sol] replaceText", node.id, value)
    tree.setProperty(node.id, "text", "" + value)
  },

  isTextNode: (node: ProxyNode): boolean => node?.elementType === TEXT_NODE,
  setProperty: <T>(node: ProxyNode, name: string, value: T): void => {
    // console.debug("[sol] setProperty", node.id, name, value)
    applyProp(node, name, value)
  },

  insertNode: (parent: ProxyNode, node: ProxyNode, anchor?: ProxyNode): void => {
    if (!node) return

    // A value without an id is not a node: a signal accessor (<For>, <Repeat>,
    // a memo) that reached the renderer unresolved. Without this check it
    // surfaces as an FFI type error on node.id, which names nothing. Known
    // cause: okf/upstream/signals-flatten-array-clobbers-needs-unwrap.md.
    if (typeof node !== "object" || node.id === undefined) {
      let what = typeof node === "function" ? "a signal accessor" : `a ${typeof node}`
      throw new Error(
        `insertNode received ${what} instead of an element under <${parent?.elementType ?? "?"}>; ` +
          `resolve the children with children() or return one root element from the component.`,
      )
    }

    assertLive(node, "insertNode")

    // A re-inserted node is being moved, not destroyed: cancel its pending
    // destroy so the end-of-tick sweep leaves it (and its subtree) alone.
    pendingDestroy.delete(node.id)

    if (parent) {
      // console.debug("[sol] insertNode", parent.id, node.id, anchor?.id ?? "")

      // Native first: the tree refuses a laid-out element under a d-* parent
      // (it throws, naming both tags), and the mirror must not record a child
      // the tree does not have.
      if (anchor) tree.insertNode(parent.id, node.id, anchor.id)
      else tree.insertNode(parent.id, node.id)

      // A bare move - Solid reorders a <For> with insertBefore on a node
      // that is still attached, no removeNode first - unlinks the node from
      // wherever it was on the native side (a same-parent reorder included).
      // The mirror must drop the old entry too, or it keeps both and
      // getNextSibling hands Solid stale anchors from then on, so every
      // later insert lands in the wrong place.
      let previous = node.parent
      if (previous) {
        let at = previous.children.indexOf(node)
        if (at !== -1) previous.children.splice(at, 1)
      }
      node.parent = parent

      if (!anchor) {
        parent.children.push(node)
      } else {
        let index = parent.children.indexOf(anchor)
        if (index === -1) {
          parent.children.push(node)
        } else {
          parent.children.splice(index, 0, node)
        }
      }
    }
  },

  removeNode,

  getParentNode: (node: ProxyNode) => node?.parent,
  getFirstChild: (node: ProxyNode) => node?.children[0],
  getNextSibling: (node: ProxyNode) => {
    let parent = node?.parent
    if (!parent) return undefined
    let index = parent.children.indexOf(node)
    if (index === -1) return undefined
    return parent.children[index + 1]
  },
})

export let { memo, createComponent, createElement, createTextNode, insertNode, spread, setProp, mergeProps, applyRef, ref } =
  renderer
let { effect: rawEffect, insert: rawInsert } = renderer

/** A ref callback as a component prop: a function, or an array of them. */
export type RefCallback<T> = ((handle: T) => void) | RefCallback<T>[]

/**
 * Hands `handle` to a component's `ref` callback prop the way Solid hands
 * an element to an element's `ref`: read untracked, called outside any
 * owner, so a signal setter passed straight in (`ref={setLayer}`) writes
 * without tripping the owned-scope guard. A component body is an owned
 * scope, so calling the prop directly there throws
 * REACTIVE_WRITE_IN_OWNED_SCOPE in dev; `untrack` does not lift that.
 * Accepts an array of callbacks like Solid's applyRef does.
 */
export function callRef<T>(read: () => RefCallback<T> | undefined, handle: T): void {
  let callback = untrack(read)
  if (callback === undefined) return
  runWithOwner(null, () => {
    if (Array.isArray(callback)) {
      for (let f of (callback as unknown[]).flat(Infinity) as ((handle: T) => void)[]) f(handle)
    } else callback(handle)
  })
}

// ------ Per-node error containment --------
//
// Every reactive write into the tree goes through two exports the compiled
// JSX calls: `effect` (an element's dynamic props) and `insert` (a child
// expression). An error thrown while computing either is contained right
// there: the props or children keep their last good value, the effect stays
// subscribed (the throwing read is tracked, so fixing it recomputes and the
// node recovers on its own), and the rest of the app keeps running. Without
// this one unclaimed error halts the whole reactive system. A NotReadyError
// is not an error but a pending async read on its way to the nearest
// <Loading>, so it passes through. Reported once per site until it recovers,
// not once per run. What escapes these two (a user createEffect that throws)
// still reaches render()'s root boundary.
const SKIP = Symbol("skip")

function guard<T>(fn: (prev?: T) => T, describe: () => string, nested: boolean, empty: T): (prev?: T) => T {
  let last = empty
  let failing = false
  return (prev?: T) => {
    try {
      let value = fn(prev === SKIP ? undefined : prev)
      if (failing) {
        failing = false
        console.warn(`Recovered: ${describe()} computes again`)
      }
      // A child expression resolving to a function is read by an inner
      // effect (universal's insert); that read gets the same containment.
      // Solid's flatten only unwraps zero-arity functions and inserts any
      // other function as a node, so only accessors are wrapped, and the
      // wrapper keeps arity 0.
      if (nested && typeof value === "function" && value.length === 0) {
        let inner = guard(value as any, describe, true, empty)
        value = (() => inner()) as any
      }
      last = value
      return value
    } catch (e) {
      if (e instanceof NotReadyError) throw e
      if (!failing) {
        failing = true
        console.error(`Contained error: ${describe()} threw and keeps its last value until it computes again.`, e)
      }
      return last
    }
  }
}

// Universal's declarations trail its runtime (effect takes options, insert
// takes initial and options), so the wrappers carry the runtime signatures.
type EffectFn = <T>(fn: (prev?: T) => T, effectFn?: (value: T, prev?: T) => void, options?: unknown) => void
type InsertFn = (parent: ProxyNode, accessor: unknown, marker?: unknown, initial?: unknown, options?: unknown) => ProxyNode
let effectRaw = rawEffect as unknown as EffectFn
let insertRaw = rawInsert as unknown as InsertFn

export let effect: EffectFn = (fn, effectFn, options) =>
  effectRaw<any>(
    guard<any>(fn, () => "an element's prop expression", false, SKIP),
    effectFn && ((value, prev) => (value === SKIP ? undefined : effectFn(value, prev === SKIP ? undefined : prev))),
    options,
  )

export let insert: InsertFn = (parent, accessor, marker, initial, options) =>
  insertRaw(
    parent,
    typeof accessor === "function"
      ? guard(accessor as any, () => `a child expression of <${parent.elementType}> ${getNodePath(parent.id).join("/")}`, true, undefined)
      : accessor,
    marker,
    initial,
    options,
  )

// The current <window> node: the app's, or the error window standing in for
// it. Serves as the default mount target for createPortal (single window by
// design, so one ambient ref).
let windowRoot: ProxyNode | undefined
let rendered = false
// Error windows built by the root boundary, by id, each with the error it
// shows; alive only while shown.
let errorWindows = new Map<number, unknown>()

/**
 * The error the root boundary's error window shows now, or undefined while
 * the app's own window is up. The observable of the boundary: a test harness
 * asserts a mount-time throw with it.
 */
export function shownError(): unknown {
  return windowRoot === undefined ? undefined : errorWindows.get(windowRoot.id)
}

/**
 * Mounts a SolidRT app. Call once at the top level: `render(() => <App />)`.
 * The element returned by `code` MUST be a `<window>` (it becomes the native
 * window and root of the render tree); anything else throws. Runs inside a
 * reactive root, so the whole tree is disposed together on engine reload.
 *
 * The whole app, window included, sits inside an error boundary: an error no
 * <Errored> claims replaces the app's window with an error window (message,
 * stack, a reset button) instead of halting the reactive system for good.
 * The app's subtree stays alive behind it - the boundary keeps it and marks
 * only the failed computations - so reset recomputes those in place and the
 * same window node comes back.
 */
export function render(code: () => any) {
  // Once per app: there is no unmount; teardown is engine teardown.
  if (rendered) {
    throw new Error("render() already called; an app has exactly one render()")
  }
  rendered = true
  createRoot(() => {
    let root = createErrorBoundary(
      () => {
        let win = code()
        if (!win || win.elementType !== "window") {
          throw new Error("render() root must be a <window> element")
        }
        return win
      },
      (error, reset) => {
        // The boundary hands the error as an accessor.
        let err = error()
        console.error("Uncaught error: the app is replaced by the error window until reset or reload.", err)
        let win = errorWindow(err, reset)
        errorWindows.set(win.id, err)
        return win
      },
    )
    rawEffect(
      () => root() as ProxyNode,
      (win, prev) => swapRoot(win, prev),
    )
  })
}

// The boundary's value changed: the app's window on mount and after a
// successful reset, an error window after an error. Creating a window already
// made it the native root; setRoot is the way back to an existing one.
function swapRoot(win: ProxyNode, prev?: ProxyNode) {
  windowRoot = win
  if (prev === undefined) {
    attachWindow(win.id)
    return
  }
  // Creating the error window made it the native root; the app's window
  // coming back is the case that needs the explicit way back.
  if (!errorWindows.has(win.id)) tree.setRoot(win.id)
  setWindowRoot(win.id)
  // Keys route to the focused node; one inside the hidden window must not
  // keep hearing them.
  setFocus(null)
  // The app's window survives behind an error window (the boundary keeps its
  // subtree for reset); an error window replaced by anything is dead.
  if (errorWindows.has(prev.id) || !errorWindows.has(win.id)) {
    errorWindows.delete(prev.id)
    destroyNode(prev)
  }
}

// The error window: the in-app sibling of the runtime's startup BSOD, built
// from the primitives directly (no JSX in core). Static content; the reset
// button recomputes the failed sources, and a reload replaces everything.
function errorWindow(err: unknown, reset: () => void): ProxyNode {
  let message = err instanceof Error ? err.message : String(err)
  let stack = err instanceof Error && err.stack ? err.stack : ""
  let text = (content: string, props: Record<string, any>) => {
    let node = createElement("text", props)
    insertNode(node, createTextNode(content))
    return node
  }
  let win = createElement("window", { title: "Application error" })
  insertNode(win, createElement("d-rect", { color: "#1144bb" }))
  let column = createElement("view", { flexGrow: 1, flexDirection: "column", padding: 40, gap: 12 })
  insertNode(column, text(":(", { color: "white", fontSize: 64, fontWeight: 700 }))
  insertNode(column, text("Something went wrong", { color: "white", fontSize: 22 }))
  insertNode(column, text(message, { color: "white", fontSize: 16 }))
  if (stack) insertNode(column, text(stack, { color: "#aac2ff", fontSize: 12, fontFamily: "mono" }))
  insertNode(column, text("Fix the error and save to reload, or reset to retry the failed computations.", { color: "#aac2ff", fontSize: 14 }))
  let button = createElement("view", { alignSelf: "flex-start", padding: 12, onPointerDown: () => reset() })
  insertNode(button, createElement("d-rect", { color: "white", radius: 6 }))
  insertNode(button, text("Reset", { color: "#1144bb", fontSize: 16, fontWeight: 600 }))
  insertNode(column, button)
  insertNode(win, column)
  return win
}

/**
 * Relocates an already-built node out of its lexical position to `mount` (the
 * window root by default), then removes it again when the surrounding reactive
 * scope disposes. The low-level portal primitive: it moves a single node and
 * nothing more. Conveniences (an overlay layer, centering, a backdrop) belong
 * in higher packages built on top of it.
 *
 * `node` is a concrete node, not an accessor: its own children (including any
 * reactive content) are already wired by the JSX that built it and keep working
 * wherever it is mounted. We only move the root.
 *
 * The default mount is the window's flex root, so a portaled node that is not
 * `position: "absolute"` will take flow space and displace app content. Position
 * the portal root absolutely, or pass a `mount` target that does it for you.
 *
 * Returns null (nothing in place), so a component may return a portal directly.
 *
 * Portals cannot mount during the initial render: the default target is the
 * window root, which exists only after the app's first build returns, so a
 * portal created during that build throws. This is the contract, not a bug:
 * portal content is overlay content, opened by a signal that starts false.
 */
export function createPortal(node: Element, mount?: ProxyNode): null {
  let target = mount ?? windowRoot
  if (!target) {
    throw new Error("createPortal: no mount target (portals cannot mount during the initial render; open them after mount)")
  }
  if (node === null || typeof node !== "object" || Array.isArray(node)) {
    throw new Error("createPortal: node must be a single built element")
  }
  assertLive(node as ProxyNode, "createPortal")
  insertNode(target, node as ProxyNode)
  // Remove it only while it is still where the portal put it. A destroyed
  // mount target has already swept the portaled node with it (destroy walks
  // the mount tree), or parked it unlinked when its owner still holds it;
  // either way the target is gone and must not reach the native side.
  onCleanup(() => {
    let portaled = node as ProxyNode
    if (nodes.has(portaled.id) && portaled.parent === target) removeNode(target, portaled)
  })
  return null
}
