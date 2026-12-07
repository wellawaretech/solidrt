// Alarms: the app asks to be woken at a time, once or repeating, with a
// window or without. When an alarm fires, the app's background entry
// (`solidrt.background`) runs with the `alarm` event of `sol:events`, one
// event per fire, beside the `wake` event (reason "alarm"); with the window
// open, the window's JS gets the same two events as notifications. An app
// with no background entry gets them in the window's JS, at once when the
// window runs, else at its next start.
//
// Whether this platform schedules alarms is `Flux.availability("alarm")`:
// "available" on Android and the desktops, "unavailable" where the runtime
// has no alarms yet (iOS); a call there rejects with a "NotSupportedError",
// and so does a call in an app whose project declares `"alarm": false` in
// `solidrt.uses`. On Android the OS fires the alarm (AlarmManager), also
// with the app closed, and re-arms every alarm after a reboot. A desktop
// has no OS scheduler: an alarm fires while the process runs (a window, or
// a `--windowless` run whose entry still listens for `alarm`), and a fire
// missed while it was down arrives at the next start. A fire that could not
// be delivered when it was due always arrives later with its original
// `at`, so the app can tell. Under `sol test` nothing is armed: the test
// host keeps the alarms in its engine.

declare module "flux:alarm" {
  /** What `setAlarm` takes. */
  export type AlarmOptions = {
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
     * minutes late (Android batches inexact alarms). On Android 12 and up
     * an exact alarm needs the "exact-alarm" permission (`"exact-alarm": true`
     * in `solidrt.uses`, off by default). When it is not granted,
     * `setAlarm` sets the alarm inexact at once, then asks for it (the
     * settings screen), re-arms the alarm exact on a grant and resolves
     * when the user returns to the app. The alarm is safe meanwhile; if the
     * app ends first, the promise never settles.
     * `Flux.permission("exact-alarm")` reads it.
     */
    exact?: boolean
  }
  /** An alarm as the platform holds it. */
  export type AlarmRecord = {
    id: string
    /** The next time it fires, in epoch ms. */
    at: number
    /** The repeat in ms; absent for a one-time alarm. */
    every?: number
    data: string
    /**
     * Whether the platform armed it exact: false when it was not asked
     * for, when the "exact-alarm" permission is not granted, or when the
     * project does not declare "exact-alarm". What the app got, never a
     * promise.
     */
    exact: boolean
    /** A fire of it is due and waits to be delivered (at the next start). */
    missed: boolean
  }
  /**
   * Sets the alarm `id`, or replaces the alarm with that id. Resolves with
   * its record. Throws a `TypeError` on an id that is not a non-empty
   * string and on options of the wrong type, a `RangeError` on an `at`
   * that is not a whole number of ms since the epoch or an `every` that is
   * not a whole number above zero.
   *
   * ```ts
   * await setAlarm("daily-sync", { at: Date.now() + HOUR, every: DAY, data: "sync" })
   * ```
   */
  export function setAlarm(id: string, options: AlarmOptions): Promise<AlarmRecord>
  /**
   * Removes the alarm `id`. Resolves true when there was one. A fire of it
   * that waits is still delivered.
   */
  export function clearAlarm(id: string): Promise<boolean>
  /** Every alarm's record, in the order they were first set. */
  export function listAlarms(): Promise<AlarmRecord[]>
}
