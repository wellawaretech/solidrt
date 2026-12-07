// UI event bus (lattice), provided by the runtime as a builtin module, present
// in every lattice build. on/once return an unsubscribe function. Notable
// events: the routed pointer stream ("pointerMove"/"pointerDown"/... consumed
// by core's window.ts), "pointerFrame" (the move-batch terminator: fires after
// all of a frame's pointer moves have dispatched, every pointer the same age -
// multi-pointer recognizers measure there; its `timeStamp` is theirs),
// "render" (the per-frame signal), "availability" (sticky: the platform
// facts, `AvailabilityMap`), "permission" (sticky: the user's standing
// answers, `PermissionMap`), "wake" (why the OS or the command line woke
// the app, `Wake`) and "alarm" (an alarm of `flux:alarm` fired,
// `AlarmFire`).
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
    alarm: Availability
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
    "exact-alarm": PermissionState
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
   * Why the OS or the command line woke the app: `reason` names the
   * trigger (an Android intent's action, the command line's `--wake`,
   * "alarm" for alarm fires), `data` its string extras (an intent's
   * string, number and boolean extras, as strings; for alarm fires the
   * first fire's `id`, `at` and `data`, as strings).
   */
  export type Wake = { reason: string; data: Record<string, string> }
  /**
   * The "wake" event. In the background entry (`solidrt.background`, run
   * with no window in an engine of its own) it is sticky: the run's one
   * wake, the first event of the run, so a handler registered at the top
   * level gets it at once. In the app's own (windowed) engine it is a plain
   * notification that a wake ran the background entry beside the window,
   * so the window can refresh what the entry stored; a late subscriber gets
   * no old wake. A wake that came before the window's entry finished its
   * top level (the app was starting) arrives right after it, so a handler
   * registered at the top level gets it.
   */
  export function on(event: "wake", callback: (wake: Wake) => void): () => void
  /**
   * One fire of an alarm of `flux:alarm`: its id, the time it was due (epoch
   * ms; a fire delivered late, after a boot or at the next start, keeps its
   * original `at`), and its data.
   */
  export type AlarmFire = { id: string; at: number; data: string }
  /**
   * The "alarm" event, one per fire, always plain. In the background entry
   * the run's fires arrive right after the entry's top level has run (the
   * `wake` event comes first, sticky), so a handler registered at the top
   * level gets each one; then the `alarm` and `wake` handlers are dropped,
   * and the run ends when their work is done. A handler registered later
   * holds the run open and gets the fires that arrive meanwhile (a desktop
   * `--windowless` run). In the app's own (windowed) engine each fire is a
   * notification beside the `wake`, with the same timing: one that came
   * while the window was starting arrives right after the entry's top
   * level.
   */
  export function on(event: "alarm", callback: (fire: AlarmFire) => void): () => void
  export function on(event: string, callback: (data: any) => void): () => void
  export function once(event: "availability", callback: (map: AvailabilityMap) => void): () => void
  export function once(event: "permission", callback: (map: PermissionMap) => void): () => void
  export function once(event: "wake", callback: (wake: Wake) => void): () => void
  export function once(event: "alarm", callback: (fire: AlarmFire) => void): () => void
  export function once(event: string, callback: (data: any) => void): () => void
}
