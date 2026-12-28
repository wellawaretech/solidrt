// Runtime policies: the behaviours the runtime picks on the app's behalf
// from device facts or heuristics, each with one surface: a reactive reader
// whose state carries `source` (who chose the value in force), and a setter
// where `null` hands the choice back to the runtime. Bad input throws a
// TypeError naming the accepted values. `runtimePolicies` enumerates them.
//
// The native members (frame pacing, the cadence hold, the snapshot raster
// budget, the power preference, the garbage collection) are lattice's: it
// keeps their layers (the runtime's default, the app's choice, the
// `SOLIDRT_*` override), applies the value in force and emits the choices
// on the sticky "runtimePolicies" bus event, re-sent whole on every
// change, so a read sees an app's call after the next flush. The JS-side members (the touch tuning, the text rendering) keep
// their state in core (touch.ts, text-rendering.ts).
//
// Those modules import only the PolicySource type from here, so this one
// imports theirs without a cycle.

import { createEffect, createRoot, createSignal, runWithOwner } from "@solidjs/signals"
import {
  setFramePacing as nativeSetFramePacing,
  setGarbageCollection as nativeSetGarbageCollection,
  setPowerPreference as nativeSetPowerPreference,
  setSnapshotRasterBudget as nativeSetSnapshotRasterBudget,
} from "sol:app"
import type { RuntimePoliciesEvent } from "sol:app"
import { available as devAvailable, reportRuntimePolicies } from "sol:dev"
import { on } from "sol:events"
import { cadenceHold } from "./cadence"
import { touch } from "./touch"
import { textRendering } from "./text-rendering"

/**
 * Who chose the value in force of a runtime policy: "runtime" (solidrt's
 * own default, a constant or one chosen from a device fact), "platform"
 * (the OS's own value), "app" (the app's setter) or "env" (a `SOLIDRT_*`
 * measurement override, which wins over the app).
 */
export type PolicySource = "runtime" | "platform" | "app" | "env"

/**
 * When a finished frame is released: "vsyncLocked" phase-locks it to the
 * display vsync (the least input-to-glass latency, an occasional dropped
 * latch), "swapPaced" releases it at present return (metronomic, one to
 * two frames more input latency).
 */
export type FramePacingMode = "vsyncLocked" | "swapPaced"

/** The frame-pacing mode in force and who chose it. */
export interface FramePacingState {
  mode: FramePacingMode
  source: Extract<PolicySource, "runtime" | "app" | "env">
}

/** The snapshot raster budget in force and who chose it. */
export interface SnapshotRasterBudgetState {
  /** Milliseconds of deferrable snapshot re-rasters per paint walk; Infinity is no budget. */
  ms: number
  source: Extract<PolicySource, "runtime" | "app">
}

/**
 * What the app needs of the device. "high-performance": the threads that
 * build and draw frames stay on the fast cores of the CPU, so a burst of
 * work is done within its frame. "low-power": the OS places them, mostly on
 * the slow cores, which saves battery and makes a heavy frame late.
 */
export type PowerPreference = "high-performance" | "low-power"

/** The power preference in force, what it came to, and who chose it. */
export interface PowerPreferenceState {
  mode: PowerPreference
  /**
   * Where the frame threads run: "fastCores", or "os" where the OS places
   * them. It is "os" in both modes on a device without fast cores to give
   * (a CPU of one kind of core, a kernel that does not say, and every
   * platform but Android and Linux), and while the OS refuses them.
   */
  placement: "fastCores" | "os"
  source: Extract<PolicySource, "runtime" | "app" | "env">
}

/** When the runtime collects the app's garbage, and who chose it. */
export interface GarbageCollectionState {
  /** Collect while the app is at rest: no frame made or asked for, nothing pressed. */
  atRest: boolean
  /**
   * Bytes the JavaScript heap may grow after a collection before the next
   * one runs, between two frames, whatever the app does; Infinity is no
   * bound.
   */
  headroom: number
  source: Extract<PolicySource, "runtime" | "app">
}

/** What `setGarbageCollection` takes; a field left out keeps its value. */
export type GarbageCollectionOptions = Partial<Omit<GarbageCollectionState, "source">>

// The runtime's garbage-collection headroom in bytes: mirrors lattice's
// DEFAULT_GARBAGE_COLLECTION (lattice/src/policy.rs). Only the provisional
// read before the first "runtimePolicies" event shows it.
const DEFAULT_GARBAGE_HEADROOM = 32 * 1024 * 1024

// The runtime's snapshot raster budget in milliseconds: mirrors lattice's
// SNAPSHOT_RASTER_BUDGET (lattice/src/policy.rs). Only the provisional
// read before the first "runtimePolicies" event shows it.
const DEFAULT_SNAPSHOT_RASTER_BUDGET_MS = 4

// What a read returns before the first "runtimePolicies" event: alloy's
// starting pacing, hold and placement, and lattice's budget, power
// preference and garbage-collection defaults. The engine build emits the real record before the app's entry module runs, so only a read
// that beats it sees this.
const PROVISIONAL: RuntimePoliciesEvent = {
  framePacing: { mode: "vsyncLocked", source: "runtime" },
  cadenceHold: { policy: "off", source: "runtime" },
  snapshotRasterBudget: { ms: DEFAULT_SNAPSHOT_RASTER_BUDGET_MS, source: "runtime" },
  powerPreference: { mode: "high-performance", placement: "os", source: "runtime" },
  garbageCollection: { atRest: true, headroom: DEFAULT_GARBAGE_HEADROOM, source: "runtime" },
}

let nativeAccessor: (() => RuntimePoliciesEvent) | undefined

// The native members as lattice last reported them. Created lazily under
// no owner, like the env facts (environment.ts, the ensure* functions):
// the record is app-lifetime, and the sticky event's replay on subscribe
// must not land in the reader's owned scope. The replay is taken as the
// signal's initial value (the visibility fact's pattern), so the first
// read already sees it. ownedWrite: a native setter emits the event
// synchronously, from wherever the app calls it (a component body
// included).
function nativePolicies(): RuntimePoliciesEvent {
  if (!nativeAccessor) {
    runWithOwner(null, () => {
      let initial = PROVISIONAL
      let write: ((e: RuntimePoliciesEvent) => void) | undefined
      on("runtimePolicies", (e: RuntimePoliciesEvent) => {
        if (write) write(e)
        else initial = e
      })
      let [state, setState] = createSignal<RuntimePoliciesEvent>(initial, { ownedWrite: true })
      write = e => setState(e)
      nativeAccessor = state
    })
  }
  return nativeAccessor!()
}

// A rejected value as the TypeError names it: a string quoted, a number as
// is, anything else by its type (the native setters' wording).
function described(value: unknown): string {
  if (typeof value === "string") return JSON.stringify(value)
  if (typeof value === "number") return String(value)
  return typeof value
}

/**
 * The frame-pacing mode in force and its `source`, as a reactive accessor.
 * The runtime's default follows the touch fact (`env.inputDevices.touch`):
 * "vsyncLocked" with touch, "swapPaced" without. Where the platform has no
 * vsync source (every platform but Android today) both modes release at the
 * swap; the read still reports the mode in force.
 */
export function framePacing(): FramePacingState {
  return nativePolicies().framePacing
}

/**
 * Choose the frame-pacing mode: "vsyncLocked" for the least input latency
 * (a drawing surface while a stylus is down), "swapPaced" for a steady
 * cadence, or null to hand the choice back to the runtime. Applies at once,
 * survives input device changes and ends with the app; a call at the app's
 * top level runs before the first frame. `SOLIDRT_FRAME_PACING` goes over
 * it. Anything else throws a TypeError. `framePacing()` reads the new mode
 * after the next flush.
 */
export function setFramePacing(mode: FramePacingMode | null): void {
  if (mode !== null && mode !== "vsyncLocked" && mode !== "swapPaced") {
    throw new TypeError(`setFramePacing: expected "vsyncLocked", "swapPaced" or null, got ${described(mode)}`)
  }
  nativeSetFramePacing(mode)
}

/**
 * The snapshot raster budget in force and its `source`, as a reactive
 * accessor: milliseconds of deferrable snapshot re-rasters per paint walk,
 * `Infinity` for no budget. The runtime's default is 4 ms.
 */
export function snapshotRasterBudget(): SnapshotRasterBudgetState {
  return nativePolicies().snapshotRasterBudget
}

/**
 * Choose the snapshot raster budget: milliseconds of deferrable snapshot
 * re-rasters per paint walk (snapshots past it wait for a later frame, the
 * most stretched first). `0` is one per walk, `Infinity` is no budget
 * (every due snapshot re-rasters in the frame it is due), null hands the
 * choice back to the runtime's 4 ms. Applies at once and ends with the app.
 * Anything else (negative, NaN, not a number) throws a TypeError.
 * `snapshotRasterBudget()` reads the new budget after the next flush; the
 * effect shows as `snapshotsDeferred` in the paint stats.
 */
export function setSnapshotRasterBudget(ms: number | null): void {
  let valid = ms === null || (typeof ms === "number" && (ms === Infinity || (Number.isFinite(ms) && ms >= 0)))
  if (!valid) {
    throw new TypeError(`setSnapshotRasterBudget: expected milliseconds (a finite number of zero or more), Infinity (no budget) or null, got ${described(ms)}`)
  }
  nativeSetSnapshotRasterBudget(ms)
}

/**
 * The power preference in force, where it put the frame threads
 * (`placement`) and its `source`, as a reactive accessor. The runtime's
 * default is "high-performance" on every device.
 */
export function powerPreference(): PowerPreferenceState {
  return nativePolicies().powerPreference
}

/**
 * Choose what the app needs of the device: "high-performance" (the default)
 * for motion without late frames, "low-power" for an app that runs a light
 * animation for a long time (a clock, an ambient screen), or null to hand
 * the choice back to the runtime. Applies at once, so it can follow the
 * app's phases, and ends with the app. `SOLIDRT_POWER_PREFERENCE` goes over
 * it. Anything else throws a TypeError. `powerPreference()` reads the new
 * mode after the next flush.
 */
export function setPowerPreference(mode: PowerPreference | null): void {
  if (mode !== null && mode !== "high-performance" && mode !== "low-power") {
    throw new TypeError(`setPowerPreference: expected "high-performance", "low-power" or null, got ${described(mode)}`)
  }
  nativeSetPowerPreference(mode)
}

/**
 * When the runtime collects the app's garbage, and its `source`, as a
 * reactive accessor. The runtime's default collects while the app is at
 * rest, and between two frames once the heap grew by 32 MB.
 */
export function garbageCollection(): GarbageCollectionState {
  return nativePolicies().garbageCollection
}

let garbageCollectionFields = ["atRest", "headroom"]

/**
 * Choose when the runtime collects the app's garbage. A collection is one
 * pause of the JavaScript thread, longer the more objects the app holds.
 * `atRest: false` takes the collections at rest away; `headroom` is how many
 * bytes the heap may grow before one runs between two frames (a smaller one
 * makes the pauses short and frequent, `Infinity` takes them away). The
 * given fields go over the values in force; null hands both back to the
 * runtime. With `{ atRest: false, headroom: Infinity }` nothing is collected
 * until the app calls `collectGarbage()` of `flux:process`. Applies at once
 * and ends with the app. Anything else throws a TypeError.
 * `garbageCollection()` reads the new values after the next flush.
 */
export function setGarbageCollection(options: GarbageCollectionOptions | null): void {
  if (options !== null) {
    if (typeof options !== "object" || Array.isArray(options)) {
      throw new TypeError(`setGarbageCollection: expected { atRest, headroom } or null, got ${described(options)}`)
    }
    for (let name of Object.keys(options)) {
      if (!garbageCollectionFields.includes(name)) {
        throw new TypeError(`setGarbageCollection: unknown field ${JSON.stringify(name)}, expected one of ${garbageCollectionFields.join(", ")}`)
      }
    }
  }
  nativeSetGarbageCollection(options)
}

/**
 * The runtime policies, one getter per member, each forwarding to its
 * reactive reader: `Object.keys(runtimePolicies)` lists them, and every
 * value carries `source`. What a debug HUD, a settings screen or a test
 * reads. The setters are the named functions (`setFramePacing`,
 * `setCadenceHold`, `setSnapshotRasterBudget`, `setPowerPreference`,
 * `setGarbageCollection`, `setTouch`, `setTextRendering`), not assignment.
 */
export let runtimePolicies = {
  get framePacing() {
    return framePacing()
  },
  get cadenceHold() {
    return cadenceHold()
  },
  get snapshotRasterBudget() {
    return snapshotRasterBudget()
  },
  get powerPreference() {
    return powerPreference()
  },
  get garbageCollection() {
    return garbageCollection()
  },
  get touch() {
    return touch()
  },
  get textRendering() {
    return textRendering()
  },
}

// The record as JSON text for the dev listing. JSON has no Infinity, so no
// budget and no headroom bound travel as the string "Infinity".
function policiesJson(): string {
  return JSON.stringify(runtimePolicies, (_, value) => (value === Infinity ? "Infinity" : value))
}

// The dev listing (`GET /__control__/policies`, the get_policies MCP tool):
// in a dev client, report the record now and again on every change. A
// module singleton for the app's life, so it runs under no owner.
if (devAvailable) {
  runWithOwner(null, () => {
    createRoot(() => {
      createEffect(
        () => policiesJson(),
        json => reportRuntimePolicies(json),
      )
    })
  })
}
