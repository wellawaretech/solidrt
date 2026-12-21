// Scheduled wakes: the app asks to be woken at a time, once or repeating,
// with a window or without. Time is one trigger of a wake; the `wake`
// event of `sol:events` is the same for every trigger. When a scheduled
// wake fires, the app's background entry (`solidrt.background`) runs and
// gets one `wake` event per fire, `{ reason: "schedule", id, at, data }`;
// with the window open, the window's JS gets the same events as
// notifications. An app with no background entry gets them in the
// window's JS, at once when the window runs, else at its next start.
// (Android implements a scheduled wake with AlarmManager and calls it an
// alarm.)
//
// Whether this platform schedules wakes is `Flux.availability("wake")`:
// "available" on Android and the desktops, "unavailable" where the runtime
// has no wakes yet (iOS); a call there rejects with a "NotSupportedError"
// `DOMException`,
// and so does a call in an app whose project declares `"wake": false` in
// `solidrt.uses`. On Android the OS fires the wake, also
// with the app closed, and re-arms every wake after a reboot. A desktop
// has no OS scheduler: a wake fires while the process runs (a window, or
// a `--windowless` run whose entry still listens for `wake`), and a fire
// missed while it was down arrives at the next start. A fire that could not
// be delivered when it was due always arrives later with its original
// `at`, so the app can tell. Under `sol test` nothing is armed: the test
// host keeps the wakes in its engine.

declare module "flux:wake" {
  /** What `scheduleWake` takes. */
  export type ScheduledWakeOptions = {
    /** When to fire, in ms since the epoch (`Date.now()` time), a whole number. */
    at: number
    /**
     * Repeat every this many ms (a whole number above zero). The next `at`
     * is the previous `at` plus whole periods, never the time the run
     * happened, so the phase holds; the periods that passed while nothing
     * ran are skipped, not replayed.
     */
    every?: number
    /** The app's own string, handed back with each fire. Default "". */
    data?: string
    /**
     * Ask for the exact time. Default false: the platform may fire some
     * minutes late (Android batches inexact ones). On Android 12 and up
     * an exact wake needs the "exact-wake" permission (`"exact-wake": true`
     * in `solidrt.uses`, off by default). When it is not granted,
     * `scheduleWake` sets the wake inexact at once, then asks for it (the
     * settings screen), re-arms the wake exact on a grant and resolves
     * when the user returns to the app. The wake is safe meanwhile; if the
     * app ends first, the promise never settles.
     * `Flux.permission("exact-wake")` reads it.
     */
    exact?: boolean
  }
  /** A scheduled wake as the platform holds it. */
  export type ScheduledWake = {
    id: string
    /** The next time it fires, in epoch ms. */
    at: number
    /** The repeat in ms; absent for a one-time wake. */
    every?: number
    data: string
    /**
     * Whether the platform armed it exact: false when it was not asked
     * for, when the "exact-wake" permission is not granted, or when the
     * project does not declare "exact-wake". What the app got, never a
     * promise.
     */
    exact: boolean
    /** A fire of it is due and waits to be delivered (at the next start). */
    missed: boolean
  }
  /**
   * Sets the wake `id`, or replaces the wake with that id. Resolves with
   * its record. Throws a `TypeError` on an id that is not a non-empty
   * string and on options of the wrong type, a `RangeError` on an `at`
   * that is not a whole number of ms since the epoch or an `every` that is
   * not a whole number above zero.
   *
   * ```ts
   * await scheduleWake("daily-sync", { at: Date.now() + HOUR, every: DAY, data: "sync" })
   * ```
   */
  export function scheduleWake(id: string, options: ScheduledWakeOptions): Promise<ScheduledWake>
  /**
   * Removes the wake `id`. Resolves true when there was one. A fire of it
   * that waits is still delivered.
   */
  export function cancelWake(id: string): Promise<boolean>
  /** Every wake's record, in the order they were first set. */
  export function scheduledWakes(): Promise<ScheduledWake[]>
}
