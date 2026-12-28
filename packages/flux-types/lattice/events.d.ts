// UI event bus (lattice), provided by the runtime as a builtin module, present
// in every lattice build. on/once return an unsubscribe function. Notable
// events: the routed pointer stream ("pointerMove"/"pointerDown"/... consumed
// by core's window.ts), "pointerFrame" (the move-batch terminator: fires after
// all of a frame's pointer moves have dispatched, every pointer the same age -
// multi-pointer recognizers measure there; its `timeStamp` is theirs),
// "render" (the per-frame signal), "nodeScroll" and "nodeResize" (what a
// layout round found changed on an element with an onScroll or onResize
// handler: `{ target, x, y }`, `{ target, width, height }`) and "postLayout"
// (the end of that round, before the paint; its payload is whether the frame has
// no other round), "availability" (sticky: the platform
// facts, `AvailabilityMap`), "permission" (sticky: the user's standing
// answers, `PermissionMap`) and "wake" (why the OS, the command line, a
// scheduled time or a tap on a notification woke the app, `Wake`).
declare module "sol:events" {
  /**
   * Whether this platform has a facility, as `Flux.availability` reads it.
   * "available": a call is expected to work. "unavailable": a call cannot
   * work here and rejects with a "NotSupportedError"; hide the feature.
   * "unknown": the runtime cannot tell yet, either because a probe is still
   * in flight (it settles to one of the other two) or because only a call
   * can tell (the call settles it). Offer the feature unless it is
   * "unavailable", and handle the "NotSupportedError".
   */
  export type Availability = "available" | "unavailable" | "unknown"
  /** Every facility's availability, by its name. */
  export type AvailabilityMap = {
    link: Availability
    dialog: Availability
    share: Availability
    "clipboard-image": Availability
    haptics: Availability
    camera: Availability
    microphone: Availability
    audio: Availability
    "video-encode": Availability
    wake: Availability
    notify: Availability
    discovery: Availability
  }
  /**
   * The user's standing answer on a device permission, as
   * `Flux.permission` reads it: "granted", "denied", or "prompt" (the OS
   * asks at the open, or at the first request).
   */
  export type PermissionState = "granted" | "denied" | "prompt"
  /** Every permission's state, by its name. */
  export type PermissionMap = {
    camera: PermissionState
    microphone: PermissionState
    "exact-wake": PermissionState
    notify: PermissionState
    alarm: PermissionState
  }
  /**
   * The "availability" event is sticky: the engine emits the whole map at
   * start, so a subscriber gets it at once, and again on every change (a
   * probe settled, a call corrected the fact, a device came or went).
   */
  export function on(event: "availability", callback: (map: AvailabilityMap) => void): () => void
  /**
   * The "permission" event is sticky: the engine emits the whole map at
   * start, so a subscriber gets it at once, and again on every change (the
   * user answered a prompt, an open was refused, the app came back to the
   * foreground with a new answer).
   */
  export function on(event: "permission", callback: (map: PermissionMap) => void): () => void
  /**
   * A wake of a time the app scheduled (`scheduleWake` from `flux:wake`):
   * its id, the time it was due (epoch ms; a fire delivered late, after a
   * boot or at the next start, keeps its original `at`), and its data.
   */
  export type ScheduleWake = { reason: "schedule"; id: string; at: number; data: string; action?: undefined }
  /**
   * A tap on a notification (`notify` from `flux:notify`): its id, and
   * the id of the action the person picked, or null for a tap on the body
   * (and for the alarm kind's lock-screen presentation).
   */
  export type NotifyWake = { reason: "notify"; id: string; action: string | null; at?: undefined; data?: undefined }
  /**
   * A wake by the OS or the command line: `reason` names the trigger (an
   * Android intent's action, the command line's `--wake`), `data` its
   * string extras (an intent's string, number and boolean extras, as
   * strings).
   */
  export type TriggerWake = {
    reason: string
    data: Record<string, string>
    id?: undefined
    at?: undefined
    action?: undefined
  }
  /**
   * Why the app was woken: a scheduled time (`ScheduleWake`), a tap on a
   * notification (`NotifyWake`) or a trigger (`TriggerWake`). Narrow on
   * `action` and `id`: `if (wake.action !== undefined)` is a
   * `NotifyWake`, else `if (wake.id !== undefined)` is a `ScheduleWake`.
   * A trigger's wake never carries the reasons "schedule" and "notify":
   * they are reserved and refused where a wake comes in (`--wake`, the
   * test verb, the dev server, an OS broadcast). TypeScript cannot narrow
   * `reason === "schedule"` against the open `string` of a trigger's
   * reason, hence the fields.
   */
  export type Wake = ScheduleWake | NotifyWake | TriggerWake
  /**
   * The "wake" event, plain, one per wake: a trigger's, and one for each
   * scheduled fire. In the background entry (`solidrt.background`, run
   * with no window in an engine of its own) the run's wakes arrive right
   * after the entry's top level has run, so a handler registered at the
   * top level gets each one (a top level that awaits something
   * long-lived delays them until it settles); then the `wake` handlers
   * are dropped, and the run ends when their work is done. A handler registered later holds the
   * run open and gets the wakes that arrive meanwhile (a desktop
   * `--windowless` run). In the app's own (windowed) engine each wake is a
   * notification (a wake ran the background entry beside the window, so
   * the window can refresh what the entry stored); a late subscriber gets
   * no old wake. A wake that came before the window's entry finished its
   * top level (the app was starting) arrives right after it, so a handler
   * registered at the top level gets it.
   */
  export function on(event: "wake", callback: (wake: Wake) => void): () => void
  export function on(event: string, callback: (data: any) => void): () => void
  export function once(event: "availability", callback: (map: AvailabilityMap) => void): () => void
  export function once(event: "permission", callback: (map: PermissionMap) => void): () => void
  export function once(event: "wake", callback: (wake: Wake) => void): () => void
  export function once(event: string, callback: (data: any) => void): () => void
}
