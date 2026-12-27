// Scoped text defaults: `withTextDefaults` sets text properties for the
// `<text>` and `<d-text>` elements built in its callback (its scope, the
// provider below). The inheritance resolves here, in JS, at the renderer:
// the renderer writes a default as the same per-element property write an
// explicit prop makes, so the native tree holds only resolved values and has
// no cascade (Flutter's split: DefaultTextStyle sits one layer above the
// render object, which only ever holds a resolved style).
//
// Scope is lexical (the Solid owner tree), not the mount tree: an element
// takes the defaults of the owner that evaluates its JSX, so a portaled
// overlay keeps the defaults of where it was written.
//
// Per provider: a memo of the merged values (the enclosing provider's, then
// this one's per key), the set of nodes built under it, and one effect that
// writes a changed key to every node that does not set it itself. A node
// records the values it was last written from, and the effect compares with
// those, not with the values it applied last: Solid can hold the effect
// (a <Loading> that has not revealed, a held update) while nodes are built,
// so the two differ. A node built outside any provider pays one context read
// at creation.

import {
  createContext,
  createEffect,
  createMemo,
  createOwner,
  getContext,
  getOwner,
  runWithOwner,
  setContext,
} from "@solidjs/signals"
import * as tree from "flux:rendertree"
import type { TextDefaultKey, TextDefaultsOptions, TextProps } from "./types"

/** The text properties `withTextDefaults` sets, in a fixed order. */
export const TEXT_DEFAULT_KEYS: readonly TextDefaultKey[] = [
  "color",
  "fontFamily",
  "fontSize",
  "fontWeight",
  "fontStyle",
  "fontStretch",
  "letterSpacing",
  "lineHeight",
]

const TEXT_DEFAULT_KEY_SET: ReadonlySet<string> = new Set(TEXT_DEFAULT_KEYS)

/** The merged defaults in effect: a key that is absent takes the engine default. */
export type TextDefaultValues = { [K in TextDefaultKey]?: TextProps[K] }

// What a <text>/<d-text> built under a provider carries: the provider's
// scope, the default keys the element sets itself (a non-null prop), which
// the provider's writes skip, and the merged values its other keys hold now.
export interface NodeDefaults {
  scope: TextDefaultsScope
  explicit: Set<string>
  written: Readonly<TextDefaultValues>
}

// A node the provider writes to: the renderer's proxy node, seen through the
// two fields this module needs.
export interface TextDefaultsNode {
  readonly id: number
  defaults?: NodeDefaults
}

// One per provider: its merged values and the nodes built under it.
export interface TextDefaultsScope {
  values: () => Readonly<TextDefaultValues>
  nodes: Set<TextDefaultsNode>
}

let TextDefaultsContext = createContext<TextDefaultsScope | null>(null)

const NO_DEFAULTS: Readonly<TextDefaultValues> = Object.freeze({})

/** Whether `name` is one of the keys `withTextDefaults` sets. */
export function isTextDefaultKey(name: string): boolean {
  return TEXT_DEFAULT_KEY_SET.has(name)
}

// The nearest provider's scope for the calling owner, or null: with no
// provider, and with no owner (an event handler, an element built under
// runWithOwner(null)), where a context read would throw.
export function textDefaultsScope(): TextDefaultsScope | null {
  if (getOwner() === null) return null
  return getContext(TextDefaultsContext)
}

/**
 * The text defaults in effect at the calling owner: the merged values of
 * the enclosing `withTextDefaults` calls, per key the nearest one's. `{}`
 * with none, or with no owner. Reactive inside a tracked scope. Spread it
 * into `measureText`/`prepareText`/`warmText` options to measure in the
 * inherited style; those calls do not read the defaults themselves.
 */
export function textDefaults(): Readonly<TextDefaultValues> {
  let scope = textDefaultsScope()
  return scope ? scope.values() : NO_DEFAULTS
}

/**
 * Runs `build` once and returns what it returns; the `<text>` and `<d-text>`
 * elements built in it take the text properties of `defaults` (not `<span>`,
 * which inherits from its `<text>`). The low-level form: a component that
 * does this for its children goes in a higher package, on top of it.
 *
 * `defaults` is reactive: a signal it reads changes the texts in place, and
 * builds nothing again. Per key: a value sets the default, `undefined` takes
 * the enclosing call's, and `null` clears it, so that subtree draws the
 * engine default. A prop the element sets itself wins; setting it back to
 * `null` or `undefined` hands the key back to the default. The defaults are
 * written as the element's own properties, so a change animates under the
 * element's `transition` like any write, and the node's record (`/tree`,
 * `node.props`) shows them as it shows the element's own props.
 *
 * Scope is lexical: an element takes the defaults of the owner that
 * evaluates its JSX, so a portaled element keeps those of where it was
 * written. `build` is not tracked: what it reads does not run it again, so
 * reactive content goes in the JSX it returns. The scope ends with the
 * surrounding reactive scope; called without one (in an event handler), it
 * never ends, so call it under an owner.
 */
export function withTextDefaults<T>(defaults: () => TextDefaultsOptions, build: () => T): T {
  // An owner of its own holds the scope: a component has none in Solid's
  // production build, and a scope set on the caller's owner would reach the
  // siblings. runWithOwner also stops tracking, so build runs once.
  return runWithOwner(createOwner(), () => {
    provideTextDefaults(defaults)
    return build()
  })
}

// Makes the calling owner a provider: the values, the nodes, and the effect
// that keeps them current.
function provideTextDefaults(defaults: () => TextDefaultsOptions): void {
  let parent = getContext(TextDefaultsContext)
  let values = createMemo(() => {
    let merged: Record<string, unknown> = parent ? { ...parent.values() } : {}
    let own = defaults()
    for (let key of TEXT_DEFAULT_KEYS) {
      let value = own[key]
      if (value === null) delete merged[key]
      else if (value !== undefined) merged[key] = value
    }
    return merged as Readonly<TextDefaultValues>
  })
  let scope: TextDefaultsScope = { values, nodes: new Set() }
  setContext(TextDefaultsContext, scope)
  // A key that differs from what a node was last written reaches the node,
  // unless it sets the key itself; a removed one writes null, the engine
  // default. The nodes mostly share one set of written values, so the changed
  // keys are worked out once per set, not once per node.
  createEffect(
    () => values(),
    next => {
      let from = next
      let changed: TextDefaultKey[] = []
      for (let node of scope.nodes) {
        let defaults = node.defaults
        if (defaults === undefined || defaults.written === next) continue
        let written = defaults.written
        if (written !== from) {
          from = written
          changed = TEXT_DEFAULT_KEYS.filter(key => written[key] !== next[key])
        }
        let done = 0
        try {
          for (; done < changed.length; done++) {
            let key = changed[done]!
            if (!defaults.explicit.has(key)) tree.setProperty(node.id, key, next[key] ?? null)
          }
        } catch (error) {
          // The tree refused a value: record the keys that did arrive.
          let partial: Record<string, unknown> = { ...written }
          for (let key of changed.slice(0, done)) partial[key] = next[key]
          defaults.written = partial
          throw error
        }
        defaults.written = next
      }
    },
  )
}
