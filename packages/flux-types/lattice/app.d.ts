// The running application's own surface (lattice), present in every build.
declare module "sol:app" {
  /**
   * End the current app now, without running the quit hooks: back to the
   * player in a dev client, quit when standalone or at the player root (on
   * Android the activity finishes). Prefer the @solidrt/core `exit`, which
   * runs `onQuit` first. In the background entry (`solidrt.background`)
   * it ends the run at once; `background`, `setCadenceHold`,
   * `resetCadenceHold`, `setFramePacing`, `setSnapshotRasterBudget`,
   * `setPowerPreference` and `setGarbageCollection` do nothing there.
   */
  export function exit(): void
  /**
   * Leave the current app without ending it: back to the player in a dev
   * client; otherwise to the OS background (Android moveTaskToBack, a
   * minimized window on desktop). Core's default action of an unprevented
   * `back` on Android; exposed there as `background`.
   */
  export function background(): void
  /**
   * The app's cadence-hold policy: "off" (every frame as soon as it is
   * ready), "auto" (the frame interval held to a whole number of refreshes
   * when the app cannot make the refresh rate), a whole number of refreshes
   * (at least 1) to hold it to, or null (the choice back to the runtime,
   * which holds on touch and remote clients and not with a mouse). Applies
   * at once and starts unheld; it survives input device changes and ends
   * with the app. The environment override (`SOLIDRT_CADENCE_HOLD`) goes
   * over it. Anything else throws a TypeError naming the accepted values.
   * The applied state comes back on the sticky "cadenceHold" bus event:
   * `{ policy: "off" | "auto" | number, hold: number }`, the hold in
   * refreshes per frame (1 = none); who chose it comes back on the sticky
   * "runtimePolicies" event (`cadenceHold.source`). Prefer the
   * @solidrt/core `setCadenceHold`.
   */
  export function setCadenceHold(policy: "off" | "auto" | number | null): void
  /** End the hold the runtime learned, at once, keeping the policy. */
  export function resetCadenceHold(): void
  /**
   * The app's frame-pacing mode: when a finished frame is released.
   * "vsyncLocked" phase-locks the release to the display vsync: the least
   * input-to-glass latency, and an occasional dropped latch. "swapPaced"
   * releases at present return: metronomic, one to two frames more input
   * latency. Where the platform has no vsync source (every platform but
   * Android today) both release at the swap; the read still reports the
   * mode in force. null hands the choice back to the runtime, whose default
   * follows the touch fact (`inputDevices.touch`): "vsyncLocked" with
   * touch, "swapPaced" without. Applies at once, survives input device
   * changes and ends with the app. The environment override
   * (`SOLIDRT_FRAME_PACING`, `vsyncLocked` or `swapPaced`) goes over it.
   * Anything else throws a TypeError naming the accepted values. The mode
   * in force comes back on the sticky "runtimePolicies" event. Prefer the
   * @solidrt/core `setFramePacing`.
   */
  export function setFramePacing(mode: "vsyncLocked" | "swapPaced" | null): void
  /**
   * The app's snapshot raster budget: milliseconds of deferrable snapshot
   * re-rasters per paint walk (snapshots re-rastered for density past it
   * wait for a later frame, the most stretched first). `0` is one per walk
   * (the walk always makes at least one); `Infinity` is no budget (every
   * due snapshot re-rasters in the frame it is due); null hands the choice
   * back to the runtime's 4 ms. Applies at once and ends with the app.
   * Anything else (negative, NaN, not a number) throws a TypeError naming
   * the accepted values. The budget in force comes back on the sticky
   * "runtimePolicies" event; the effect shows as `snapshotsDeferred` in the
   * paint stats. Prefer the @solidrt/core `setSnapshotRasterBudget`.
   */
  export function setSnapshotRasterBudget(ms: number | null): void
  /**
   * What the app needs of the device. "high-performance", the runtime's
   * default: the threads that build and draw frames stay on the fast cores
   * of the CPU. "low-power": the OS places them, mostly on the slow cores.
   * null hands the choice back to the runtime. Applies at once and ends
   * with the app. The environment override (`SOLIDRT_POWER_PREFERENCE`,
   * `high-performance` or `low-power`) goes over it. Anything else throws a
   * TypeError naming the accepted values. The mode in force and where it
   * put the threads come back on the sticky "runtimePolicies" event. Prefer
   * the @solidrt/core `setPowerPreference`.
   */
  export function setPowerPreference(mode: "high-performance" | "low-power" | null): void
  /**
   * When the runtime collects the app's garbage. `atRest`: once no
   * frame is made or asked for and nothing is pressed. `headroom`: bytes the
   * JavaScript heap may grow after a collection before the next one runs,
   * between two frames (zero or more; `Infinity` is no bound). The given
   * fields go over the values in force; null hands both back to the
   * runtime, whose default is `{ atRest: true, headroom: 33554432 }`
   * (32 MB). Applies at once and ends with the app. Anything else throws a
   * TypeError naming the accepted values. The policy in force comes back on
   * the sticky "runtimePolicies" event. Prefer the @solidrt/core
   * `setGarbageCollection`.
   */
  export function setGarbageCollection(options: { atRest?: boolean; headroom?: number } | null): void
  /**
   * The native runtime policies in force and who chose each: the payload
   * of the sticky "runtimePolicies" bus event, emitted on every engine
   * build and re-sent whole on every change of a value in force, its
   * source or the placement. `source` is "runtime" (the runtime's default), "app" (the
   * setter above) or "env" (a `SOLIDRT_*` measurement override, which wins
   * over the app). `snapshotRasterBudget.ms` is `Infinity` for no budget,
   * `garbageCollection.headroom` for no bound.
   * `powerPreference.placement` is where the frame threads run: "os" in
   * both modes on a device without fast cores to give, and while the OS
   * refuses them.
   * Prefer the @solidrt/core `runtimePolicies` record.
   */
  export interface RuntimePoliciesEvent {
    framePacing: { mode: "vsyncLocked" | "swapPaced"; source: "runtime" | "app" | "env" }
    cadenceHold: { policy: "off" | "auto" | number; source: "runtime" | "app" | "env" }
    snapshotRasterBudget: { ms: number; source: "runtime" | "app" }
    powerPreference: {
      mode: "high-performance" | "low-power"
      placement: "fastCores" | "os"
      source: "runtime" | "app" | "env"
    }
    garbageCollection: { atRest: boolean; headroom: number; source: "runtime" | "app" }
  }
}
