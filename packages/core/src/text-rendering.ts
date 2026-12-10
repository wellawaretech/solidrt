// The text rendering policy, a runtime policy (policy.ts): how every text
// is rendered, the coverage-to-color mode and its gamma or contrast, and
// the stem darkening and hinting of the glyph cells. The policy itself is
// native (flux:rendertree); core keeps who chose it (`source`) and makes
// the read reactive. The runtime resets the platform's text rendering on
// every engine build, so this module's state starting fresh per engine
// matches what is in force.

import * as tree from "flux:rendertree"
import { createSignal, runWithOwner } from "@solidjs/signals"
import { displayScale } from "./window"
import type { PolicySource } from "./policy"

export type TextRenderingOptions = tree.TextRenderingOptions

/** The text rendering policy in force, resolved for this display, and who chose it. */
export interface TextRenderingPolicy extends tree.TextRenderingPolicy {
  /** "runtime" (the defaults) or "app" (setTextRendering set an option since the last reset). */
  source: Extract<PolicySource, "runtime" | "app">
}

// Whether an app option is in force since the last reset.
let appSet = false
// The runtime's coverage, gamma and contrast, captured right before the
// first app write, so setTextRendering(null) can put them back. Darken and
// hint need none: null restores their defaults natively.
let runtimeDefaults: Pick<tree.TextRenderingPolicy, "coverage" | "gamma" | "contrast"> | undefined

let versionAccessor: (() => number) | undefined
let setVersion: ((update: (v: number) => number) => void) | undefined

// A counter bumped on every write, so a tracked read re-reads the native
// policy. Created lazily under no owner (app-lifetime, like the env facts);
// ownedWrite because setTextRendering was always callable anywhere,
// component bodies included.
function ensureVersion() {
  if (versionAccessor) return
  runWithOwner(null, () => {
    let [version, set] = createSignal(0, { ownedWrite: true })
    versionAccessor = version
    setVersion = update => set(update)
  })
}

// A rejected value as the TypeError names it: a string quoted, a number as
// is, anything else by its type.
function described(value: unknown): string {
  if (typeof value === "string") return JSON.stringify(value)
  if (typeof value === "number") return String(value)
  return typeof value
}

/**
 * Changes how every text is rendered: the coverage-to-color mode and its
 * gamma or contrast, and the stem darkening and hinting of the glyph
 * cells. Each option given replaces its part of the current policy, the
 * rest stays; every text redraws at the next frame, and `source` reads
 * "app". A `darken` or `hint` of null restores that option's default.
 * `null` drops every app option: the runtime's defaults are back and
 * `source` reads "runtime". A bad option throws a TypeError. The defaults
 * are what an app that says nothing gets; this is the knob for judging a
 * policy by eye on a running app.
 */
export function setTextRendering(options: TextRenderingOptions | null): void {
  if (options === null) {
    if (runtimeDefaults) tree.setTextRendering({ ...runtimeDefaults, darken: null, hint: null })
    appSet = false
  } else {
    if (typeof options !== "object" || Array.isArray(options)) {
      throw new TypeError(`setTextRendering: expected an object of text rendering options or null, got ${described(options)}`)
    }
    if (!runtimeDefaults) {
      let { coverage, gamma, contrast } = tree.textRendering()
      runtimeDefaults = { coverage, gamma, contrast }
    }
    tree.setTextRendering(options)
    appSet = true
  }
  setVersion?.(v => v + 1)
}

/**
 * The text rendering policy in force, resolved for this display, as a
 * reactive accessor: the shape setTextRendering takes, with a darkening or
 * hinting left at its default read as the value the display scale gives
 * it, and `source`. It follows setTextRendering and a display scale change.
 * What a settings screen shows; setting it back changes nothing on this
 * display.
 */
export function textRendering(): TextRenderingPolicy {
  ensureVersion()
  versionAccessor!()
  displayScale()
  return { ...tree.textRendering(), source: appSet ? "app" : "runtime" }
}
