// The touch tuning the gesture recognizers measure against: how far a
// finger may wander and still tap, how far it travels before a pan takes
// it, how fast a flick must be to swipe. One place for the values, the
// per-pointer-type choice, the app's override and the read-back
// (`runtimePolicies.touch`, `touch()`), so the six recognizer sites
// (gesture.ts, pan.ts, transform.ts, double-tap.ts, swipe.ts and the
// pointer feed through them) never hold a constant of their own.
//
// Every value is in logical points (and points per second): the unit the
// pointer events report. A logical point is the platform's own unit (an
// Android dp, an iOS point, a desktop logical pixel at the display scale),
// so it is not a physical size, and one constant cannot match what every
// OS toolkit does. The platform's own answer is therefore the value in
// effect where it publishes one; where it publishes nothing, the fallback
// constants below apply, and the app can override either (setTouch).
//
// Mouse and pen never read the touch tuning: their slop is pointer jitter,
// not a finger, and stays the fallback constants in logical points.
//
// The platform's values arrive as the runtime's sticky "touchMetrics"
// event (Android's ViewConfiguration; nothing elsewhere, and nothing from a
// headless host), subscribed with the first read. The values sit in plain
// variables and are published to a signal that is created lazily under no
// owner, like the window facts (window.ts, ensureResizeState; the
// reasoning in full is on the ensure* functions in environment.ts). A
// write before the first read only changes the variables, so the signal
// starts from the values in effect.

import { createSignal, runWithOwner } from "@solidjs/signals"
import { on } from "sol:events"
import type { PolicySource } from "./policy"

// Finger travel in logical points that turns a held or tapped pointer
// into a move: a long-press past it never fires, a tap past it is not
// one (iOS's 10 pt allowable movement). The fallback where the platform
// publishes nothing, and the fixed value for a mouse or pen.
const TAP_SLOP = 10
// Travel in logical points before a pan activates, and before a
// transform (pan, pinch, rotate) does: one value for both, so the two
// race fairly over the same finger. Below it a drag still reads as a
// press (tap wiggle). The fallback where the platform publishes nothing,
// and the fixed value for a mouse or pen.
const PAN_SLOP = 8
// Second down at most this far (logical points) from the first down:
// Flutter's kDoubleTapSlop, generous because the second tap of a quick
// pair lands where the hand is, not where the eye is. The fallback where
// the platform publishes nothing, and the fixed value for a mouse or pen.
const DOUBLE_TAP_SLOP = 100
// Least finger travel (logical points) from the down to the lift for a
// swipe. The fallback where the platform publishes nothing, and the fixed
// value for a mouse or pen.
const SWIPE_MIN_DISTANCE = 24
// Least finger speed at the lift (logical points per second) for a swipe:
// Android's usual minimumFlingVelocity of 50 dp/s at the density it
// assumes. The fallback where the platform publishes nothing, and the
// fixed value for a mouse or pen.
const SWIPE_MIN_VELOCITY = 300

/**
 * The touch tuning in effect, in logical points and logical points per
 * second: what the gesture recognizers measure a finger against.
 */
export interface TouchMetrics {
  /** Travel before a held or tapped finger becomes a move. */
  tapSlop: number
  /** Travel before a pan or a transform (pinch, rotate) takes the finger. */
  panSlop: number
  /** Greatest distance between the two downs of a double tap. */
  doubleTapSlop: number
  /** Least travel from the down to the lift for a swipe. */
  swipeMinDistance: number
  /** Least finger speed at the lift for a swipe, in points per second. */
  swipeMinVelocity: number
  /**
   * Where the values come from: "platform" (the OS publishes its own),
   * "runtime" (it publishes nothing; the runtime's own fallback constants
   * in logical points apply) or "app" (setTouch overrides at least one
   * field).
   */
  source: Exclude<PolicySource, "env">
}

/** One threshold of the touch tuning, by its field name. */
export type TouchThreshold = Exclude<keyof TouchMetrics, "source">

type TouchValues = Omit<TouchMetrics, "source">

let fallback: Readonly<TouchValues> = Object.freeze({
  tapSlop: TAP_SLOP,
  panSlop: PAN_SLOP,
  doubleTapSlop: DOUBLE_TAP_SLOP,
  swipeMinDistance: SWIPE_MIN_DISTANCE,
  swipeMinVelocity: SWIPE_MIN_VELOCITY,
})

let thresholds = Object.keys(fallback) as TouchThreshold[]

// What the platform published (merged over the fallback), or null where it
// publishes nothing.
let platformValues: TouchValues | null = null
// The app's override, field by field, or null.
let appValues: Partial<TouchValues> | null = null

let touchAccessor: (() => TouchMetrics) | undefined
let writeTouch: ((m: TouchMetrics) => void) | undefined
// The values the signal holds, to skip a write that changes nothing.
let published: TouchMetrics | undefined

function inEffect(): TouchMetrics {
  let source: TouchMetrics["source"] = appValues ? "app" : platformValues ? "platform" : "runtime"
  return Object.freeze({ ...(platformValues ?? fallback), ...appValues, source })
}

function ensureTouchState() {
  if (touchAccessor) return
  runWithOwner(null, () => {
    // Sticky: the replay on subscribe lands in the variables before the
    // signal below starts from them. `metrics` holds only the fields the
    // platform publishes, or is null where it publishes none.
    on("touchMetrics", (e: { metrics?: Partial<TouchValues> | null }) => setPlatformTouch(e.metrics ?? null))
    // ownedWrite: a setter is a call from wherever the app is (a component
    // body included), like every other policy setter.
    published = inEffect()
    let [metrics, setMetrics] = createSignal<TouchMetrics>(published, { ownedWrite: true })
    touchAccessor = metrics
    writeTouch = setMetrics
  })
}

// Publishes the values in effect, if anyone has read them yet; before the
// first read the signal does not exist and starts from the variables. An
// unchanged result is not written: the platform's values arrive again with
// every engine build (the runtime's replay, then its init events), and a
// fresh object each time would re-run every reader for nothing.
function publish() {
  if (!writeTouch) return
  let next = inEffect()
  if (published && next.source === published.source && thresholds.every(name => next[name] === published![name])) return
  published = next
  writeTouch(next)
}

function validated(caller: string, values: unknown): Partial<TouchValues> {
  if (typeof values !== "object" || values === null || Array.isArray(values)) {
    throw new TypeError(`${caller}: expected an object of touch thresholds or null, got ${String(values)}`)
  }
  for (let [name, value] of Object.entries(values)) {
    if (!thresholds.includes(name as TouchThreshold)) {
      throw new TypeError(`${caller}: unknown field ${JSON.stringify(name)}, expected one of ${thresholds.join(", ")}`)
    }
    if (typeof value !== "number" || !Number.isFinite(value) || value < 0) {
      throw new TypeError(`${caller}: ${name} must be a finite number of zero or more, got ${String(value)}`)
    }
  }
  return { ...(values as Partial<TouchValues>) }
}

/**
 * The touch tuning in effect, as a reactive accessor: the platform's own
 * values, the fallback constants where it publishes none, or the app's
 * override (`source` says which). Logical points and points per second.
 * Read it in a tracked scope (JSX, memo, effect) to follow a change.
 */
export function touch(): TouchMetrics {
  ensureTouchState()
  return touchAccessor!()
}

/**
 * Override the touch tuning: the given fields merge over the earlier
 * override and over the platform's values (or the fallback), and `source`
 * reads "app". `null`, or no argument, drops the override and returns to
 * the platform's values or the fallback. Values are logical points (and
 * points per second for `swipeMinVelocity`), finite and zero or more; an
 * unknown field or a bad value throws. Mouse and pen are not affected:
 * they keep the fallback constants. Like any signal write, `touch()`
 * reads the new values after the next flush.
 */
export function setTouch(values?: Partial<Omit<TouchMetrics, "source">> | null): void {
  if (values === undefined || values === null) appValues = null
  else appValues = { ...appValues, ...validated("setTouch", values) }
  publish()
}

/**
 * The platform's touch tuning, in logical points, merged over the
 * fallback, or null where the platform publishes nothing: `source` reads
 * "platform" until the app overrides. Not app API: the runtime's
 * "touchMetrics" event lands here (ore converts the platform's device
 * pixels to logical points first), and so does the test window's `touch`
 * option.
 */
export function setPlatformTouch(values: Partial<TouchValues> | null): void {
  platformValues = values === null ? null : { ...fallback, ...validated("setPlatformTouch", values) }
  publish()
}

/**
 * The threshold a recognizer measures a pointer against: for a mouse or
 * a pen the fixed constant in logical points (pointer jitter, not a
 * finger), for touch (and any other pointer type) the touch tuning in
 * effect. The one place the six recognizer sites choose by pointer type.
 */
export function thresholdFor(name: TouchThreshold, pointerType: string): number {
  if (pointerType === "mouse" || pointerType === "pen") return fallback[name]
  return touch()[name]
}
