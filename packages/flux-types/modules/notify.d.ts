// Notifications: what the OS shows the person on the app's behalf, now or
// at a time, once or repeating, and the tap that comes back. `flux:wake`
// is the OS running the app's code; this is the OS presenting something.
//
// A tap on a notification reaches the app as the `wake` event of
// `sol:events`, `{ reason: "notify", id, action }`: `action` is null for a
// tap on the body (and for the alarm kind's lock-screen presentation),
// else the id of the action the person picked. On Android a tap on the
// body starts or brings up the window, and an action runs the background
// entry (`solidrt.background`) without a window, unless it `opens`; on a
// desktop the running process gets the tap. A timed
// notification is delivered as a scheduled wake is: on Android the OS
// posts it, also with the app closed, and after a reboot; a desktop posts
// it while the process runs, and one missed while it was down posts once,
// late, at the next start.
//
// Whether this platform shows notifications is
// `Flux.availability("notify")`: "available" on Android, "unknown" on
// Linux until the session bus answers ("available" with a notification
// server, "unavailable" without one), "unavailable" on Windows, macOS and
// iOS for now. A call where it is unavailable rejects with a
// "NotSupportedError" `DOMException`, and so does a call in an app whose project declares
// `"notify": false` in `solidrt.uses`. On Android 13 and up a notification
// needs the "notify" permission: the first `notify` asks for it, and a
// call rejects with a "NotAllowedError" `DOMException` when the person
// denied it.
// `Flux.permission("notify")` reads it. Under `sol test` nothing is posted:
// the test host keeps the notifications in its engine.

declare module "flux:notify" {
  /**
   * The sound: "default" (the platform's notification sound), "alarm" (its
   * alarm sound) or "none" (silent).
   */
  export type NotificationSound = "default" | "alarm" | "none"
  /**
   * "notification", or "alarm": an alarm clock, shown over the lock screen
   * with the alarm sound where the platform grants it.
   */
  export type NotificationKind = "notification" | "alarm"
  /** A button on the notification. */
  export type NotificationAction = {
    /** The app's id of the action, non-empty, handed back in the `wake` event. */
    id: string
    /** The text on the button, non-empty. */
    label: string
    /**
     * Open the window for this action. Default false: the action runs the
     * background entry without a window (snooze, mark done).
     */
    opens?: boolean
  }
  /** What `notify` takes. */
  export type NotificationOptions = {
    /** The first line, a non-empty string. */
    title: string
    /** The text below the title. Default "". */
    body?: string
    /**
     * When to show it, in ms since the epoch (`Date.now()` time), a whole
     * number. Absent shows it now. A notification with an `at` waits in
     * `notifications()` until its time.
     */
    at?: number
    /**
     * Show it again every this many ms (a whole number above zero); needs
     * `at`. The next time is the previous one plus whole periods, so the
     * phase holds; the periods that passed while nothing ran are skipped,
     * not replayed.
     */
    every?: number
    /** Default "default", and "alarm" for the alarm kind. */
    sound?: NotificationSound
    /** At most three, with distinct ids. Android shows three. */
    actions?: NotificationAction[]
    /**
     * Default "notification". "alarm" asks for an alarm clock: on Android
     * the status bar shows the alarm ahead of time, and at the time the
     * window shows over the lock screen with the alarm sound, also in
     * silent mode. The app draws the ringing screen from the `notify`
     * wake, and `cancelNotification(id)` stops the sound. That needs the
     * "alarm" permission (the full-screen right) and the "exact-wake"
     * permission, both declared in `solidrt.uses` (off by default) and both
     * granted; `notify` asks for "alarm" when it is not granted. Without
     * them the notification is shown as one, with its sound, and the record
     * says `kind: "notification"`. The desktops have no alarm clock for an
     * app.
     */
    kind?: NotificationKind
    /**
     * Do not show it when it is due while the app is in the foreground.
     * Default false. Only Android and iOS report the foreground: on the
     * desktops `quiet` does nothing, and an app that wants it skips the
     * call while its window has focus.
     */
    quiet?: boolean
  }
  /** A notification as the platform holds it. */
  export type Notification = {
    id: string
    title: string
    body: string
    /** The next time it shows, in epoch ms; absent for one shown at once. */
    at?: number
    /** The repeat in ms; absent for a one-time notification. */
    every?: number
    sound: NotificationSound
    actions: readonly Readonly<Required<NotificationAction>>[]
    /**
     * What the platform presents: "alarm" only when it was asked for and
     * the platform grants it now (see `NotificationOptions.kind`).
     */
    kind: NotificationKind
    quiet: boolean
  }
  /**
   * Shows the notification `id` now, or at `at`, or replaces the one with
   * that id (a shown one is updated in place). Resolves with its record.
   * Throws a `TypeError` on an id or a title that is not a non-empty
   * string, on options of the wrong type, on an unknown `sound` or `kind`,
   * on an `every` without `at` and on two actions with one id; a
   * `RangeError` on an `at` that is not a whole number of ms since the
   * epoch, an `every` that is not a whole number above zero, and more than
   * three actions. Rejects with a "NotAllowedError" `DOMException` when the person denied
   * the "notify" permission (nothing is stored then), and with a
   * `TypeError` on an id that starts with "notify:" (reserved).
   *
   * ```ts
   * await notify("standup", {
   *   title: "Standup",
   *   at: Date.now() + HOUR,
   *   every: DAY,
   *   actions: [{ id: "snooze", label: "Snooze" }],
   * })
   * ```
   */
  export function notify(id: string, options: NotificationOptions): Promise<Notification>
  /**
   * Removes the notification `id` and takes it down where it shows.
   * Resolves true when it waited for its time (a record existed).
   */
  export function cancelNotification(id: string): Promise<boolean>
  /**
   * Every notification that waits for its time (and the repeats), in the
   * order they were first set. One shown at once, or a one-time one past
   * its time, is not listed: the platform does not report what still
   * shows.
   */
  export function notifications(): Promise<Notification[]>
}
