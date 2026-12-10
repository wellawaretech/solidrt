// The cadence hold: when the app cannot make the display's refresh rate,
// each frame is held for the same whole number of refreshes (30 fps steady
// on a 60 Hz panel rather than 40 to 60 uneven), trading frames at the
// boundary for a steady cadence. The runtime chooses by default (held on
// touch and remote clients, not with a mouse); the app chooses over it when
// it knows itself (agents/performance.md, "The cadence hold").
import { createSignal, runWithOwner } from "@solidjs/signals"
import { setCadenceHold as nativeSetCadenceHold, resetCadenceHold as nativeResetCadenceHold } from "sol:app"
import type { RuntimePoliciesEvent } from "sol:app"
import { on } from "sol:events"
import type { PolicySource } from "./policy"

/** A cadence-hold policy: off, automatic, or a fixed number of refreshes per frame. */
export type CadenceHoldPolicy = "off" | "auto" | number

/** The policy in force, the hold it applies, and who chose it. */
export interface CadenceHoldState {
  /** The app's choice, the runtime's default, or the measurement override. */
  policy: CadenceHoldPolicy
  /** Refreshes per frame; 1 is no hold. */
  hold: number
  /**
   * Who chose the policy: "runtime" (the default, from the mouse fact),
   * "app" (setCadenceHold) or "env" (`SOLIDRT_CADENCE_HOLD`).
   */
  source: Extract<PolicySource, "runtime" | "app" | "env">
}

// A rejected value as the TypeError names it: a string quoted, a number as
// is, anything else by its type (the native setter's wording).
function described(value: unknown): string {
  if (typeof value === "string") return JSON.stringify(value)
  if (typeof value === "number") return String(value)
  return typeof value
}

/**
 * Choose the cadence-hold policy for the app: "off" for interactive
 * gameplay that makes the refresh rate, "auto" (held only on a sustained
 * need) or a fixed number of refreshes for continuous motion, null to
 * hand the choice back to the runtime. Applies at once and starts unheld;
 * it survives input device changes and ends with the app. A call at the
 * app's top level runs before the first frame. Anything else throws a
 * TypeError naming the accepted values.
 */
export function setCadenceHold(policy: CadenceHoldPolicy | null): void {
  let valid = policy === null || policy === "off" || policy === "auto" || (Number.isInteger(policy) && (policy as number) >= 1)
  if (!valid) {
    throw new TypeError(`setCadenceHold: expected "off", "auto", a whole number of refreshes (at least 1) or null, got ${described(policy)}`)
  }
  nativeSetCadenceHold(policy)
}

/**
 * End the hold the runtime learned, at once, keeping the policy. Call it at
 * a phase start, after the phase has loaded: a hold an earlier, heavier
 * phase raised is not lowered by measurement alone, since the device slows
 * down (clocks, cores) under the hold it measures.
 */
export function resetCadenceHold(): void {
  nativeResetCadenceHold()
}

let cadenceHoldAccessor: (() => CadenceHoldState) | undefined

/**
 * The cadence-hold policy in force, the hold it applies and its `source`,
 * as a reactive accessor. Reads an app's call after the next flush.
 */
export function cadenceHold(): CadenceHoldState {
  if (!cadenceHoldAccessor) {
    runWithOwner(null, () => {
      // Two sticky events, replayed on subscribe in either order: the
      // policy and hold alloy applies ("cadenceHold"), and who chose the
      // policy (lattice's "runtimePolicies"). The replays are merged into
      // the signal's initial value (the visibility fact's pattern,
      // environment.ts), later changes into the signal. ownedWrite:
      // setCadenceHold emits "runtimePolicies" synchronously, from wherever
      // the app calls it (a component body included).
      let initial: CadenceHoldState = { policy: "off", hold: 1, source: "runtime" }
      let write: ((change: Partial<CadenceHoldState>) => void) | undefined
      let merge = (change: Partial<CadenceHoldState>) => {
        if (write) write(change)
        else initial = { ...initial, ...change }
      }
      on("cadenceHold", ({ policy, hold }: { policy: CadenceHoldPolicy; hold: number }) => merge({ policy, hold }))
      on("runtimePolicies", (e: RuntimePoliciesEvent) => merge({ source: e.cadenceHold.source }))
      let [state, setState] = createSignal<CadenceHoldState>(initial, { ownedWrite: true })
      write = change => setState(s => ({ ...s, ...change }))
      cadenceHoldAccessor = state
    })
  }
  return cadenceHoldAccessor!()
}
