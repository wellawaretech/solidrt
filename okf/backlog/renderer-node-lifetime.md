---
title: Node lifetime follows the scope that built it, not the tick
description: removeNode detaches and a microtask sweep frees, so a node re-inserted in a later tick is gone; Solid's own Errored reset, Loading re-arm and a children()-resolved slot under a remounting wrapper all do that and hit a freed id. Decided - a node lives while it is mounted or while the reactive owner that built it lives; no new API.
created: 2026-08-14
---

# Node lifetime follows the scope that built it, not the tick

`removeNode` detaches the native node (`tree.detachNode`) and defers
destruction to a microtask sweep, `flushDestroy`
([packages/core/src/renderer.ts](../../packages/core/src/renderer.ts)). A
re-insert in the same tick cancels the pending destroy, so a node reused across
`<Show>`/`<Switch>` branches, or reordered by `<For>`, survives the way a moved
DOM node does. A node removed in one tick and re-inserted in a LATER tick has
already been freed on both sides: `nodes.delete`, `cleanupNode` (its handlers
are gone), and `tree.destroyNode`. The re-insert then reaches
`RenderTree::insert_node`, whose `self.node(node_id)` panics ("node N not
found").

## It is not speculative

The original note said standard control flow is synchronous, so only an app
that stashes a node across an `await` hits this. That is wrong. A probe
(2026-12-09: the real `@solidjs/universal` renderer and `solid-js` 2.0 boundaries
over a mock tree with the same remove-then-sweep rule) shows three shapes in
ordinary code that re-insert a swept node:

1. **Nested `<Errored>` reset.** The boundary keeps its content tree
   (`createBoundary` in `@solidjs/signals`, `b._tree`) while the fallback
   shows; universal's insert removes the content, the sweep frees it, and a
   `reset()` from a later tap re-inserts the same nodes. (The root boundary in
   `render()` dodges this only because `swapRoot` never removes the app's
   window; a nested `<Errored>` has no such guard.)
2. **`<Loading on={id()}>` re-arm.** A change re-arms the boundary, the
   fallback replaces the content, and when the fetch resolves (a later tick)
   the boundary shows the same retained content nodes again.
3. **A slot resolved once and re-mounted.** `let icon = children(() =>
   props.icon)` (the pattern AGENTS.md prescribes) mounted inside a wrapper
   `<view>` in a `<Show>` branch: hiding the branch sweeps the wrapper and its
   whole subtree, the icon included; showing it again inserts the freed icon
   under a new wrapper.

## Decision

**A node lives while it is mounted, or while the reactive owner that created
it lives.** The sweep stays, but it only frees a node that is both detached
and released by its owner. This is Solid's own ownership model applied to the
native node, and the same contract React and React Native give a host
instance (it lives as long as the fiber that owns it). It is deterministic,
it needs no new API, and it fixes all three shapes above, because in each the
retaining owner (the boundary, the component holding the resolved slot) is
still alive.

The contract, as an app reads it:

- A node built in a component, effect or memo can be removed and re-inserted
  at any later time while that scope lives.
- When the scope disposes (a `<For>` row removed, a `<Show>` branch switched,
  a memo re-run) its nodes are freed at the end of that tick, unless one is
  mounted, in which case it is freed when it is removed.
- A node built outside any owner (an event handler, `runWithOwner(null, ..)`)
  keeps today's rule: freed at the end of the tick it is detached in.

The knob is ownership, which Solid already has: a node meant to outlive its
component is built in its own root, `createRoot(dispose => <view />)`, and
`dispose()` frees it; a node meant to die with the tick is built unowned. The
observables: a `parkedNodes` stat (detached nodes held by a live owner, via
`registerStat`, next to `poolHeld`), the leak sentinel counting only nodes
nothing holds, and a named error, not a native panic, when a freed node is
inserted.

Breaking or additive: no signature changes; a behaviour change that only
removes failures, with one memory trade. A detached node now lives until its
owner disposes instead of to the end of the tick: `cond() ? a : b` with both
built in the component body keeps both alive (which is what that code asks
for). Nothing that works today stops working. It belongs before the freeze
because the contract ("lifetime follows the owner") is what apps and
`@solidrt/components` will be written against.

### Rejected

- **Keep the sweep and document it.** The violating code is Solid's own
  boundaries and the `children()` pattern we recommend; no app-side rule
  avoids it, and the failure is a native panic.
- **Reference lifetime (DOM-like, FinalizationRegistry).** Available in flux
  (quickjs-ng `WeakRef` intrinsic, on under `Context::full`, verified
  2026-08-21), but: the global `nodes` map, the handler maps in `core.ts` and
  Solid's owners all hold strong references, so every registry would have to
  go weak first; native resources (snapshot textures, text rasters) would be
  released at GC time, not at unmount, which low-end GPUs feel; there is no
  `gc()` to force a collection, and cleanup callbacks run only after the job
  queue drains, so node-count tests and the `get_stats` leak reads turn
  fuzzy; the leak sentinel loses its meaning (garbage and leaks look the
  same).
- **An explicit `retain(node)` / `release(node)` API.** A new app-facing
  surface that does not fix the three shapes: the boundary and the resolved
  slot are framework code that cannot know to retain. `createRoot` already is
  the explicit retain.
- **Flutter's rule (a reparent must land in the same frame).** That is the
  current sweep, with the same failures.

## Plan

### API

No new exports. `packages/core/src/renderer.ts`:

```ts
interface ProxyNode {
  readonly id: number
  readonly elementType: ElementType
  parent?: ProxyNode
  children: ProxyNode[]
  // True while the reactive owner that created the node lives. A held node
  // is never freed by the sweep; its owner's cleanup releases it.
  held: boolean
}
```

- `parkedNodes` stat: `registerStat("parkedNodes", ..)` from `sol:dev`, the
  count of nodes with `parent === undefined && held`, not the window.
- Inserting a freed node throws `Error("insertNode: <view> #N was freed: the
  scope that built it disposed before it was mounted again. Build it in a
  scope that lives as long as you keep it (createRoot).")`.

### Steps

1. **Tests first, failing:** `packages/core/tests/node-lifetime.test.tsx`
   (an app test, `@solidrt/test`): (a) a nested `<Errored>` around a throwing
   effect, a tap to break, a tap to reset, the content back and tappable;
   (b) `<Loading on={id()}>` over an async memo, `id` changed by a tap, the
   content back after `settle`; (c) a `children()`-resolved slot under a
   `<Show>` wrapper toggled by taps; (d) a node stashed in a component,
   removed, re-inserted after an `await`; (e) a `<For>` churn and a disposed
   `createRoot` returning `parkedNodes` to 0 and node counts to baseline;
   (f) a suspend-retry (an element built above a pending read) leaving no
   orphans. Also check, in the same file, which owner `getOwner()` reports at
   `createTextNode` in universal's insert (compute phase or apply phase), and
   a held transition (Solid 2.0 recomputes in a lane while the old frame
   shows): the old frame's nodes must stay valid until the commit.
2. **Owner registration** in `createProxyNode`: `let owner = getOwner()`; if
   set, `held = true` and push the node onto that owner's list
   (`WeakMap<Owner, ProxyNode[]>`, with a one-entry last-owner cache since a
   template creates its elements in a row). The first node under an owner
   registers one `onCleanup(() => release(list))`: one closure per owner,
   not per node. `release` sets `held = false` and queues each node that is
   still in `nodes`, parentless and not a window into `pendingDestroy`.
3. **Sweep rules:** `removeNode` queues the node only when `!node.held`;
   `flushDestroy` frees only `parent === undefined && !held`.
4. **Subtree free respects holds:** `destroyNode` walks first and calls
   `tree.destroyNode` after: a child that is `held` is detached
   (`tree.detachNode`, `child.parent = undefined`) and left parked, not
   descended into; the rest is cleaned up as today. This is shape 3.
5. **Freed-node check** at the top of `insertNode`: `!nodes.has(node.id)`
   throws the named error above. Same in `createPortal`.
6. **Leak sentinel:** `scanForOrphans` skips held nodes; its message drops
   "if these nodes are intentionally kept for later mounting, ignore this"
   (a kept node is held now) and names the unowned build instead.
7. **Native:** `RenderTree::insert_node`
   (`alloy/src/rendertree/tree/mod.rs`) returns `Err("node N not found")` for
   an unknown node or parent instead of panicking in `node()`, so a bug past
   the JS check surfaces as a JS error through flux's `insert_node`. Test in
   `alloy/src/tests/tree.rs`.
8. **Docs:** `packages/core/AGENTS.md` element model: a bullet with the
   lifetime contract and `createRoot` as the way to keep a node; the
   element-valued prop trap rewritten (a double read is now freed with its
   owner, so it is rebuilt work and memory held until the owner goes, not a
   permanent leak; the read-once rule stays).
   `packages/cli/src/init/scaffold/AGENTS.md` item 3, the same rewrite.
   `packages/flux-types/gui/rendertree.d.ts` `detachNode`/`destroyNode`:
   point at core's contract. `packages/cli/src/mcp/main.ts` `get_stats`
   text: `orphanNodes` includes parked nodes; `app.parkedNodes` separates
   them. The `renderer.ts` comments on `removeNode`/`flushDestroy`.
9. **Close the related item:** `suspend-retry-orphan-elements.md` is fixed
   by construction (the retried computation disposes its owner, which frees
   the partial build); move it to `done/` with this one, and drop its
   pending AGENTS.md hoist rule.

Size: about 120 lines in `renderer.ts`, one test file, a few lines in alloy,
doc edits. No flux or forge change.

### Open questions for the maintainer

- The memory trade: a detached node now lives until its owner disposes, not
  to the end of the tick. Recommended (it is what the code asked for and it
  is bounded by Solid's disposal); say if a long-lived owner that churns
  detached nodes is a case you know of.
- Unowned nodes keep the tick sweep. The alternative, never freeing them,
  turns a handler-built node into a leak; recommended as stated.

Related: `done/unmount-node-leak.md` (the element-valued prop leak, which this
bounds), `backlog/suspend-retry-orphan-elements.md` (which this closes).
Source: root TODO.md, migrated 2026-08-14.
