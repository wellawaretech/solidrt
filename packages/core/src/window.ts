import { createSignal, getOwner, onCleanup, onSettled, runWithOwner, flush } from "@solidjs/signals"
import { requestFrame as nativeRequestFrame, setPointerLock } from "flux:rendertree"
import { startTransitions } from "flux:spatial"
import { renderFrame } from "sol:render"
import { on, once } from "sol:events"
import { exit as nativeExit, background as nativeBackground } from "sol:app"
import { platform } from "flux:process"
import { openLink as nativeOpenLink, registerProtocolHandler as nativeRegisterProtocolHandler } from "flux:link"
import type { BufferId, TextureId } from "flux:gpu"
import { getEventHandler, focusedNode, setFocus, activateTextInput, setInterestRoot } from "./core"
import type { BoxResizeEvent, PointerEvent, ScrollOffset } from "./types"
import { scanForOrphans, getNodePath } from "./renderer"
import { drainSlices, installSliceDriver, sliceStats } from "./slice"
import { freshPress } from "./arena"
import { registerStat } from "sol:dev"

// What the methods of an event that is not dispatched do.
let nothing = () => {}
let none = () => []

// ------ Lifecycle hooks ----------------

// A suspend or quit handler; the runtime waits for a returned promise.
export type LifecycleHandler = () => void | Promise<void>

// How long exit() waits for the quit handlers before leaving anyway. The
// platform-initiated ends (window close, Android onDestroy) are bounded by the
// runtime's own deadline instead; this one only keeps a hung handler from
// pinning an app that asked to leave.
const EXIT_HOOK_DEADLINE_MS = 2000

let suspendHandlers: LifecycleHandler[] = []
let quitHandlers: LifecycleHandler[] = []
// The suspend dispatch still in flight, if any: a quit that follows a
// suspend (a finishing Android activity runs onPause, then onDestroy) waits
// for it before its own handlers, so the persist that suspend started lands
// before the process ends.
let pendingSuspend: Promise<void> | null = null

function registerLifecycle(list: LifecycleHandler[], fn: LifecycleHandler) {
  list.push(fn)
  let cleanup = () => {
    let i = list.lastIndexOf(fn)
    if (i >= 0) list.splice(i, 1)
  }
  if (getOwner()) onCleanup(cleanup)
  return cleanup
}

// Runs every handler (a throw counts as a rejected promise) and settles once
// all of them have, logging the failures: one handler's error must not cut
// another's write short.
function settleHandlers(name: string, list: LifecycleHandler[]): Promise<void> {
  let results = [...list].map((fn) => {
    try {
      return Promise.resolve(fn())
    } catch (err) {
      return Promise.reject(err)
    }
  })
  return Promise.allSettled(results).then((settled) => {
    for (let r of settled) {
      if (r.status === "rejected") console.error(`Error in ${name} handler:`, r.reason)
    }
  })
}

function dispatchSuspend(): Promise<void> {
  let p = settleHandlers("onSuspend", suspendHandlers).finally(() => {
    if (pendingSuspend === p) pendingSuspend = null
  })
  pendingSuspend = p
  return p
}

function dispatchQuit(): Promise<void> {
  let inflight = pendingSuspend ?? Promise.resolve()
  return inflight.then(() => settleHandlers("onQuit", quitHandlers))
}

// The runtime asks through the event bus and waits for `done()`: the
// platform is held open (or its close budget spent) until then, so this must
// answer exactly once, whatever the handlers do. Subscribed at module load:
// core is always present, and a hook nobody listens to would leave the
// runtime waiting out its deadline on every close.
on("suspend", (e: { done: () => void }) => {
  dispatchSuspend().then(e.done, e.done)
})
on("quit", (e: { done: () => void }) => {
  dispatchQuit().then(e.done, e.done)
})

/**
 * Calls `fn` when the app is being suspended and may be killed without
 * further notice: the user switches away on Android or iOS (the platform's
 * "will enter background" moment). Never fires on desktop, where a minimized
 * app is not killed. This is the moment to persist session state - a file, a
 * database row, an HTTP request - so a later launch can pick the session up;
 * the runtime holds the platform open and waits for a returned promise, up to
 * its deadline (about ten seconds, platform-dependent), then lets the
 * platform proceed. Nothing decides for you whether to restore afterwards;
 * that is the app's call.
 *
 * On iOS this is every resign-active: the app switcher, Control Center, a
 * call, as well as a real background. Keep the handler cheap and
 * idempotent. From then on frames are built but not drawn until the app is
 * active again (the picture holds under Control Center); the app also sees
 * the window blur and can pause itself.
 *
 * Returns a cleanup function; also auto-cleans within an owned scope.
 */
export function onSuspend(fn: LifecycleHandler) {
  return registerLifecycle(suspendHandlers, fn)
}

/**
 * Calls `fn` when this app instance is ending: `exit()` (including the
 * default action of an unprevented `back` on desktop), the desktop window
 * closing, the Android activity finishing. Not when the app goes to the
 * background (`background()`, or back at the root on Android). Not a last chance to save - on mobile the
 * suspend hook has already run, and a user who quits usually does not want
 * a session kept - but the place for work that needs a real close, and the
 * runtime waits for a returned promise up to its deadline (well under a
 * second on Android, where the platform's close budget is fixed; a couple of
 * seconds on desktop). A force quit or a crash gives no signal on any
 * platform.
 *
 * Returns a cleanup function; also auto-cleans within an owned scope.
 */
export function onQuit(fn: LifecycleHandler) {
  return registerLifecycle(quitHandlers, fn)
}

/** What a restored GPU context could not bring back, and why it was lost
 * (see `onContextRestored`). */
export type ContextRestoredEvent = {
  /** Textures created from pixels (every shape), now undefined: upload them again. */
  textures: TextureId[]
  /** Vertex buffers, now zeroed: write them again. */
  buffers: BufferId[]
  /** Manual render targets, now cleared: render them again. */
  targets: TextureId[]
  /** Whether the driver attributed the reset to this app's own GPU work: a
   * pass that ran past the driver's hang timeout (about 2 s on Android and
   * Windows). The load is the app's to lower (fewer instances, a smaller
   * render scale, a lower quality tier): after three such resets within a
   * minute the runtime stops recovering and exits with the cause. */
  guilty: boolean
  /** How many times this process has lost its context so far, this one included. */
  losses: number
}

/**
 * Calls `fn` after the GPU context was lost (a driver reset or update, the
 * GPU hung by another process) and the runtime restored it. Everything the
 * runtime can recreate it has by then: shader targets re-rendered from
 * their state, text, images loaded through `createImage` re-uploaded. What
 * it cannot know is yours: the event names the textures you created from
 * pixels, the buffers and the manual targets, and until you re-supply them
 * they draw as transparent black, zeros, or cleared. The app keeps running
 * throughout; an app that listens to nothing only loses those pixels.
 * `guilty` says the loss was the app's own doing (a pass past the driver's
 * hang timeout); the same pass drawn again faults again, so lower the load
 * before the runtime gives up recovering (three guilty resets in a minute).
 *
 * Returns a cleanup function; also auto-cleans within an owned scope.
 */
export function onContextRestored(fn: (e: ContextRestoredEvent) => void) {
  let unsubscribe = on("contextRestored", fn)
  if (getOwner()) onCleanup(unsubscribe)
  return unsubscribe
}

/**
 * Ends the current app: back to the player in a dev client, quitting when
 * standalone or at the player itself (on Android the activity finishes, so
 * the next launch starts fresh). The default action of an unprevented `back`
 * event on desktop; call it directly to exit programmatically, e.g. after
 * intercepting back for an unsaved-changes dialog. Runs the `onQuit`
 * handlers first and leaves once their promises settle (or the deadline
 * passes); returns immediately. On iOS the process ends (Apple discourages
 * apps that exit themselves; the call is yours).
 */
export function exit() {
  let deadline = new Promise<void>((resolve) => setTimeout(resolve, EXIT_HOOK_DEADLINE_MS))
  Promise.race([dispatchQuit(), deadline]).then(nativeExit, nativeExit)
}

/**
 * Leaves the current app without ending it: back to the player in a dev
 * client; otherwise the OS takes the app to the background - on Android the
 * task moves behind the others with the process kept, on desktop the window
 * minimizes. The default action of an unprevented `back` event on Android,
 * where that is what the system itself does at the root of an app. No
 * `onQuit` runs (the app is not ending); `onSuspend` fires on Android on the
 * way, as for any background. Does nothing on iOS, which has no such API.
 */
export function background() {
  nativeBackground()
}

/**
 * Makes this install the handler for the app's own scheme, so links like
 * `com.example.app://settings` (the scheme is the appId) open the app from a
 * browser, another app or the shell: `env.launchLink` when it starts the
 * app, `onLink` when the app already runs. The web's name, simplified: no
 * arguments, the scheme is fixed. A packed desktop app has to call it,
 * since nothing installs a single executable (call it again after moving
 * the executable). An Android package declares the scheme, so the call does
 * nothing there. Throws when the registration cannot be written, and on
 * macOS, where only an app bundle can declare a scheme.
 */
export function registerProtocolHandler() {
  nativeRegisterProtocolHandler()
}

// The default action of an unprevented back event: what the platform itself
// does at the root of an app. Android backgrounds (since Android 12);
// everywhere else back at the root ends the app.
function backDefault() {
  if (platform === "android") background()
  else exit()
}

// ------ Pointer routing -----------------

// Routing lives in the engine: the runtime freezes each pointer's hit path at
// pointerDown and delivers every event with its exact targets plus per-node
// local/parent-frame coordinate arrays (see PointerEvent in types.d.ts). This
// side only walks the delivered path, resolving the per-node scalars before
// each handler. There is no exclusive pointer capture; gesture ownership is
// claim-based, above this layer.

// ------ Animation frames ----------------

let nextFrameId = 1
let animationFrames = new Map<number, Function>()

// Latest display refresh rate (Hz) reported by the runtime, passed to onFrame
// callbacks. Defaults to 60 until the first displayRefreshRate event arrives.
let refreshRate = 60

// The tick of the latest frame the runtime delivered (see frameTime).
let latestTick = 0

export interface FrameOptions {
  /**
   * Whether the callback is a request for frames (default true). With
   * `demand: false` it asks for nothing: it still runs before every frame
   * the runtime delivers, painted or not, but it does not keep the app
   * rendering. What it writes requests its frame as any write does, so a
   * loop that changes something a few times a second presents a few times
   * a second.
   */
  demand?: boolean
}

/**
 * Calls `fn` before every frame is painted: `tick` is the time in ms, `frame` is
 * the present count, and `rate` is the current refresh rate in Hz. `tick`
 * advances by the display refreshes since the previous frame, as the runtime
 * counts them: exactly one refresh period per frame while the app keeps the
 * refresh rate, and whole multiples of it when a frame takes longer (the
 * requestAnimationFrame contract; a 21 fps app on a 90 Hz display sees
 * 44 and 56 ms deltas, because that is how long each frame was on screen).
 * Deltas are therefore honest and never lag the wall clock; an app that
 * wants motion smoother than its own frame rate steps its simulation at a
 * fixed rate or averages the deltas itself. A gap over half a second (the
 * app was backgrounded) advances one period, not the gap. The timebase is
 * continuous across hot reloads: every tick an instance sees is on one
 * timebase, so dt is well-defined from the second call on. Timers freeze
 * together with frame callbacks under the dev tools' clock control, but
 * measure their delays against the wall clock, not this frame timeline.
 * performance.now() is not on it either: it is real elapsed time for
 * measuring work; Date.now() is calendar time.
 * Returns a cleanup function; also auto-cleans within an owned scope. Outside
 * one - an effect's apply phase, an event handler - the returned cleanup is
 * the only handle, so return it from the apply (`return onFrame(...)`) to run
 * a loop only while a condition holds.
 *
 * A registered callback is a standing request for the next frame: the app
 * renders and presents every refresh while it is registered, whatever the
 * body does. `{ demand: false }` registers it without that request, for a
 * loop that follows time and only sometimes changes the picture (a sprite
 * clip stepping at 8 fps, a countdown that ticks once a second): it is
 * called on the same ticks, and the app presents only when it writes.
 */
export function onFrame(fn: (tick: number, frame: number, rate: number) => void, options?: FrameOptions) {
  let demand = options?.demand !== false
  let frameId: number = null!
  // Cancellation is a flag, not map membership: while a frame runs the whole
  // callback map is swapped out, so a cleanup() called from another onFrame
  // callback in the same tick could not reach this entry through the map.
  let cancelled = false

  let extendedFn = (tick: number, frame: number, rate: number) => {
    if (cancelled) return
    // Re-register BEFORE running fn, so a throwing callback stays subscribed
    // (event-listener semantics: the error is reported, the subscription
    // lives) and a cleanup() from inside fn sees the current frameId. A
    // pending onFrame callback is a standing request for the next frame.
    frameId = nextFrameId++
    animationFrames.set(frameId, extendedFn)
    if (demand) nativeRequestFrame()
    try {
      fn(tick, frame, rate)
    } catch (err) {
      console.error("Error in onFrame callback:", err)
    }
  }

  frameId = nextFrameId++
  animationFrames.set(frameId, extendedFn)
  if (demand) nativeRequestFrame()

  let cleanup = () => {
    cancelled = true
    animationFrames.delete(frameId)
  }
  if (getOwner()) onCleanup(cleanup)
  return cleanup
}

/**
 * The time of the current frame in ms: the `tick` its onFrame callbacks
 * receive, readable anywhere without registering one. Inside a frame (a
 * frame callback, an effect, the render pass) it is that frame's tick;
 * between frames (an event handler, a timer) it is the latest frame's. It
 * is 0 before the first frame. Not reactive, and reading it requests no
 * frame. Use it to time things against the app's own clock from code that
 * has no tick in hand: it follows the dev tools' clock control, `sol
 * render` and a test, where performance.now() does not.
 */
export function frameTime(): number {
  return latestTick
}

/**
 * Ask for one more frame. The loop is demand-driven: a write requests the
 * frame that shows it and a registered onFrame callback requests every
 * frame; this requests one, for work deferred to the next frame that no
 * write of this frame stands for - a bake budget spent with chunks still
 * waiting, a publish pass that left records for the next frame. Coalesced:
 * any number of calls in a frame ask for the same next one. Nothing to
 * call from a frame callback (its registration already asks) or after a
 * write (the write already asks).
 */
export function requestFrame(): void {
  nativeRequestFrame()
}

// ------ Resize ----------------

// Insets: each value is the distance from the corresponding window edge, like
// CSS env(safe-area-inset-*).
interface SafeArea {
  top: number
  left: number
  right: number
  bottom: number
}

interface ResizeEvent {
  width: number
  height: number
  safeArea: SafeArea
  displayScale: number
}

export function onResize(fn: (data: ResizeEvent) => void) {
  let unsubscribe = on("resize", fn)
  if (getOwner()) onCleanup(unsubscribe)
  return unsubscribe
}

// ------ Reactive window state ----------------

// Singleton accessors over the same events as onResize / onWindowFocus. There
// is one window, so these are bare accessors rather than a createX instance.
// Lazily subscribed on first read (resize is sticky, so the first read sees the
// current value); app-lifetime, so no onCleanup. Each is created under no
// owner (runWithOwner(null)): the first read is usually a component or a
// computation, and a sticky event replays its cached value synchronously
// inside on(), so creating the signal in the reader's scope would write it
// there too - a render-time write, which the guard rejects. Detached, the
// fact belongs to the app, not to whoever read it first (the reasoning
// in full is on the ensure* functions in environment.ts).

let sizeAccessor: (() => { width: number; height: number }) | undefined
let safeAreaAccessor: (() => SafeArea) | undefined
let displayScaleAccessor: (() => number) | undefined

function ensureResizeState() {
  if (sizeAccessor) return
  runWithOwner(null, () => {
    // The sticky replay inside on() (the window the engine started with) is
    // taken as the signals' initial values, as ensureVisibilityState does,
    // rather than written into fresh signals: such a write is not visible to
    // a read in the same pass, so the first read would see 0 x 0. Later
    // resizes go through the setters.
    let initial: ResizeEvent | undefined
    let apply: ((e: ResizeEvent) => void) | undefined
    on("resize", (e: ResizeEvent) => {
      if (apply) apply(e)
      else initial = e
    })
    // Read through a widened copy: TypeScript does not see the callback's
    // assignment and would take `initial` for undefined here.
    let first = initial as ResizeEvent | undefined
    let [size, setSize] = createSignal(first ? { width: first.width, height: first.height } : { width: 0, height: 0 })
    let [safe, setSafe] = createSignal<SafeArea>(first?.safeArea ?? { top: 0, left: 0, right: 0, bottom: 0 })
    let [scale, setScale] = createSignal(first?.displayScale ?? 1)
    apply = e => {
      setSize({ width: e.width, height: e.height })
      setSafe(e.safeArea)
      setScale(e.displayScale)
    }
    sizeAccessor = size
    safeAreaAccessor = safe
    displayScaleAccessor = scale
  })
}

/** Current window size, as a reactive accessor. */
export function windowSize(): { width: number; height: number } {
  ensureResizeState()
  return sizeAccessor!()
}

/** Current safe-area insets, as a reactive accessor. */
export function safeArea(): SafeArea {
  ensureResizeState()
  return safeAreaAccessor!()
}

/** Current display scale (device pixel ratio), as a reactive accessor. */
export function displayScale(): number {
  ensureResizeState()
  return displayScaleAccessor!()
}

// The physical density: logical points per millimetre on the window's
// display, or null where the OS does not know it. It arrives as the
// runtime's sticky "displayDensity" event, subscribed with the first read
// (a headless host sends none: null, unless a test window names one). The
// value sits in a plain variable and is published to a signal created
// lazily under no owner, like the facts above: a write before the first
// read only changes the variable, and the signal starts from it.
let pointsPerMmValue: number | null = null
let pointsPerMmAccessor: (() => number | null) | undefined
let writePointsPerMm: ((v: number | null) => void) | undefined

/**
 * Logical points per millimetre on the window's display (the mean of x and
 * y), as a reactive accessor; null where the OS does not know it (iOS, X11,
 * a display without a size, more than one display on Wayland). A pure
 * fact: no nominal fallback, so an app that needs millimetres handles null
 * itself.
 */
export function pointsPerMm(): number | null {
  if (!pointsPerMmAccessor) {
    runWithOwner(null, () => {
      // Sticky: the replay on subscribe lands in the variable before the
      // signal below starts from it.
      on("displayDensity", (e: { pointsPerMm?: number | null }) => setPointsPerMm(e.pointsPerMm ?? null))
      let [density, setDensity] = createSignal<number | null>(pointsPerMmValue)
      pointsPerMmAccessor = density
      writePointsPerMm = setDensity
    })
  }
  return pointsPerMmAccessor!()
}

/**
 * The display's density in logical points per millimetre, or null. Not
 * app API: the runtime's "displayDensity" event lands here, and so does
 * the test window's `pointsPerMm` option. Throws on anything but null or a
 * finite positive number.
 */
export function setPointsPerMm(value: number | null): void {
  if (value !== null && (typeof value !== "number" || !Number.isFinite(value) || value <= 0)) {
    throw new TypeError(`setPointsPerMm: expected a finite positive number or null, got ${String(value)}`)
  }
  pointsPerMmValue = value
  writePointsPerMm?.(value)
}

let focusedAccessor: (() => boolean) | undefined

/** Whether the window currently has focus, as a reactive accessor. */
export function windowFocused(): boolean {
  if (!focusedAccessor) {
    runWithOwner(null, () => {
      let [focused, setFocused] = createSignal(true)
      on("windowFocus", () => setFocused(true))
      on("windowBlur", () => setFocused(false))
      focusedAccessor = focused
    })
  }
  return focusedAccessor!()
}

/**
 * Lock the pointer to the window (relative mouse mode) or release it. While
 * locked the cursor is hidden and confined, clientX/clientY freeze at the
 * lock point, and mouse motion keeps reporting through the pointer events'
 * movementX/movementY - the mouse-look primitive. Window-level, no
 * permission dance: one app, one window. Observe the applied state through
 * pointerLocked(); the platform can refuse (no relative mode) and the OS
 * may drop the lock, e.g. on focus loss.
 */
export function lockPointer(locked: boolean) {
  if (typeof locked !== "boolean") throw new Error(`lockPointer: expected a boolean, got ${typeof locked}`)
  setPointerLock(locked)
}

let pointerLockedAccessor: (() => boolean) | undefined

/** Whether the pointer is currently locked (relative mouse mode), as a reactive accessor. */
export function pointerLocked(): boolean {
  if (!pointerLockedAccessor) {
    runWithOwner(null, () => {
      let [locked, setLocked] = createSignal(false)
      // Sticky event: a subscriber after the lock still observes the state.
      on("pointerLock", ({ locked }: { locked: boolean }) => setLocked(locked))
      pointerLockedAccessor = locked
    })
  }
  return pointerLockedAccessor!()
}

let keyboardHeightAccessor: (() => number) | undefined

/**
 * Height in logical pixels that the on-screen keyboard overlaps the window
 * (0 when hidden or on platforms without a soft keyboard), as a reactive
 * accessor. The window is not resized for the keyboard, so pad or lift content
 * by this much to keep it above the keyboard.
 */
export function keyboardHeight(): number {
  if (!keyboardHeightAccessor) {
    runWithOwner(null, () => {
      let [height, setHeight] = createSignal(0)
      on("keyboardVisibility", ({ height: h }: { height: number }) => setHeight(h ?? 0))
      keyboardHeightAccessor = height
    })
  }
  return keyboardHeightAccessor!()
}

// Post-layout handlers run in registration order from one bus subscription,
// then pending reactive writes are flushed once. The runtime emits
// postLayout once per round: after a layout pass it reports the sizes and
// scroll offsets the observed elements have to hear (the nodeResize and
// nodeScroll events, attachWindow) and then this event, and it starts over
// while the handlers change the layout or an observed value, up to a bound
// (lattice, POST_LAYOUT_ROUNDS). The postLayout emit is a JS entry inside
// the frame (layout has run, paint has not), and the runtime's microtask
// checkpoint only comes after the whole frame closure, so a signal
// write made by a handler would otherwise reach its node a frame late. The
// drain lives here, the way runFrame drains before renderFrame, so that no
// handler has to flush for itself. A throwing handler skips neither the
// handlers after it nor the flush. The rest of runFrame's order runs again
// after the flush, for the same reason: the start pass, so that a scene node
// a handler created is at its `from` in this frame's paint (an element's
// enter starts in the paint pass itself), and the publish pass
// (onBeforeRender), so that what a handler hands an extension lands in it.
let layoutHandlers: (() => void)[] = []
let layoutSubscribed = false
let inLastRound = false

/** Whether the post-layout round that runs is the last one that the frame has:
 * what its handlers change is laid out and painted, and measured in the next
 * frame. The bound is the runtime's, which says so with the event. */
export let isLastLayoutRound = () => inLastRound

function runLayoutHandlers(last: boolean) {
  inLastRound = last
  for (let fn of [...layoutHandlers]) {
    try {
      fn()
    } catch (err) {
      console.error("Error in onLayout handler:", err)
    }
  }
  try {
    flush()
  } catch (err) {
    console.error("Error in reactive flush:", err)
  }
  startTransitions()
  runPublish()
  inLastRound = false
}

// Subscribed with the first handler that needs it, an onLayout or an
// element's onResize or onScroll: a screen with none runs no JS here.
function subscribeLayout() {
  if (layoutSubscribed) return
  layoutSubscribed = true
  on("postLayout", runLayoutHandlers)
}

/**
 * Fires after layout has been computed for the current frame but before paint.
 * Property writes made from this callback, direct or through signals (pending
 * reactive writes are flushed once every handler has run), are in this frame.
 * When they change the layout, it runs again and so do the handlers, so that a
 * handler reads the result of its own write and a chain of measurements
 * settles before the paint: up to four rounds in a frame. A handler must
 * therefore stand running more than once per frame, and settle: write only
 * what differs. What is left after the last round runs in the next frame, and
 * the runtime logs a warning. For the size of one element, its `onResize` prop
 * says when there is something to do.
 */
export function onLayout(fn: () => void) {
  subscribeLayout()
  layoutHandlers.push(fn)
  let unsubscribe = () => {
    let i = layoutHandlers.indexOf(fn)
    if (i >= 0) layoutHandlers.splice(i, 1)
  }
  if (getOwner()) onCleanup(unsubscribe)
  return unsubscribe
}

// ------ Before render ----------------

// The last JS of a frame, in two passes. The plain handlers are the app's
// late update: they run once per frame after every onFrame callback and
// the reactive flush, so a follow or a fit reads the finished state of the
// frame (Unity's LateUpdate) - native motion stepped before the frame's
// callbacks and started after them (runFrame), so a pose read here is the
// one this frame draws. The publish handlers run after them, and
// again after the flush of every post-layout round (the one other JS entry
// ahead of the paint): an extension hands its pending writes to the engine
// there - a scene's record bytes and lights, a layer's style and pose
// publish - so they are in the frame they were made in, the way the
// engine's own transform flush ahead of the paint is. Without this pass
// those writes land at the microtask after the whole frame closure, one
// frame after the paint that should have shown them. Each handler is its
// own boundary, listener style: a throw is logged and the rest still run.
let lateHandlers: (() => void)[] = []
let publishHandlers: (() => void)[] = []

function runHandlers(handlers: (() => void)[]) {
  for (let fn of [...handlers]) {
    try {
      fn()
    } catch (err) {
      console.error("Error in onBeforeRender callback:", err)
    }
  }
}

// Before renderFrame(): the late pass (skipped on the bootstrap frame, which
// runs no frame callbacks either), its signal writes flushed, then the
// publish pass - the same handlers-then-flush shape as the post-layout
// entry, so a late handler's reactive write reaches its node in this frame
// and the publish pass sees it. An empty flush is a flag check.
function runBeforeRender(bootstrap: boolean) {
  if (!bootstrap) {
    runHandlers(lateHandlers)
    try {
      flush()
    } catch (err) {
      console.error("Error in reactive flush:", err)
    }
  }
  runHandlers(publishHandlers)
}

// After the post-layout handlers' flush: the publish pass alone.
function runPublish() {
  runHandlers(publishHandlers)
}

export interface BeforeRenderOptions {
  /**
   * Run in the publish pass: after every plain handler, and again after
   * each run of the `onLayout`, `onResize` and `onScroll` handlers. For
   * handing pending state to the engine, never for deciding it.
   */
  publish?: boolean
}

/**
 * Calls `fn` right before every frame renders: after the frame's `onFrame`
 * callbacks and the reactive flush, when the frame's state is final. The
 * frame's late update: a camera follow, a fit to a measured box, anything
 * that must see what every frame callback wrote and write once more. The
 * engine's own motion (a clip player, a node transition) has stepped to
 * this frame's pose before the frame's callbacks and started what they
 * declared (an enter from its `from`) after them, so a follow of an
 * animated node reads where it is drawn, not where it was. That is a 2d or
 * 3d scene's motion: an element's own `transition` steps after this, right
 * before the layout, so follow an animated element from `onLayout` (its
 * scroll offset: from its `onScroll`), which reads this frame's value.
 * Writes made here, to the engine or through signals, are in this frame:
 * the pending reactive writes are flushed once every handler has run.
 *
 * `{ publish: true }` registers for the publish pass instead: after every
 * plain handler, and again after each run of the `onLayout`, `onResize` and
 * `onScroll` handlers. It is where an extension hands the engine what the frame
 * wrote into its mirrors (a scene syncs its record buffers and lights, a
 * sprite layer its style and pose publish), so a write made anywhere in
 * the frame's JS is in that frame's paint. A publish handler must be
 * idempotent (it may run several times per frame) and must not write app state.
 *
 * Returns a cleanup function; also auto-cleans within an owned scope.
 */
export function onBeforeRender(fn: () => void, options?: BeforeRenderOptions) {
  let handlers = options?.publish ? publishHandlers : lateHandlers
  handlers.push(fn)
  let unsubscribe = () => {
    let i = handlers.indexOf(fn)
    if (i >= 0) handlers.splice(i, 1)
  }
  if (getOwner()) onCleanup(unsubscribe)
  return unsubscribe
}

export function onWindowFocus(fn: () => void) {
  let unsubscribe = on("windowFocus", fn)
  if (getOwner()) onCleanup(unsubscribe)
  return unsubscribe
}

/**
 * Calls `fn` with a link handed to the running app from outside: a custom
 * scheme link the OS routed here (another app, a QR code, a notification),
 * or one a dev tool sent (`send_link` over MCP, `POST /__control__/link`).
 * The raw string, exactly as it arrived; the app decides what it means, and
 * it is untrusted input: validate before acting on any part of it. The link
 * the app was *started* with is not an event (nothing was listening yet) but
 * a fact: `env.launchLink`.
 *
 * Returns a cleanup function; also auto-cleans within an owned scope.
 */
export function onLink(fn: (link: string) => void) {
  let unsubscribe = on("link", (e: { link: string }) => fn(e.link))
  if (getOwner()) onCleanup(unsubscribe)
  return unsubscribe
}

/**
 * Sends the user out to `link`: the platform's opener hands it to the app
 * that handles it (a browser for `https:`, the mail app for `mailto:`, the
 * store app for a store link). It always goes out to the platform: a link
 * of the app's own scheme comes back in through `onLink`, and in-app
 * navigation is the router's `createLink(...).go()`.
 *
 * Resolves once the platform's opener accepted the link; rejects when the
 * platform refuses it, with a "NotSupportedError" where it has no opener
 * (`availability("link")` says up front: offer the link unless it is
 * "unavailable", and handle the "NotSupportedError"). It says nothing
 * about what the other app does with the link. Throws a TypeError on a
 * link without a scheme, or with a drive letter in its place (`C:\file`).
 * Under `sol test` the link is recorded, not opened
 * (`app.requestedLinks()`).
 *
 * @example
 * await openLink("https://example.com/credits")
 */
export function openLink(link: string): Promise<void> {
  return nativeOpenLink(link)
}

export function onWindowBlur(fn: () => void) {
  let unsubscribe = on("windowBlur", fn)
  if (getOwner()) onCleanup(unsubscribe)
  return unsubscribe
}

// ------ Back ----------------

export type BackEvent = { preventDefault: () => void }

// App handlers for the window-level back event, as a stack: the last one
// registered is offered the event first, and the first to prevent ends the
// dispatch. Back is a pop, so the thing most recently put on screen has to
// answer for it - a dialog that opens over a screen registers after it and must
// win, and registration order tracks mount order (a parent sets up before its
// children), so reverse order also reads as innermost-first. Kept in a local
// registry rather than per-handler bus subscriptions so the default action runs
// exactly once, after the handlers have had their say.
let backHandlers: ((e: BackEvent) => void)[] = []

/**
 * Calls `fn` on the user's back intent (Android back button/gesture, the
 * pad's back button, the desktop dev chord). Call `e.preventDefault()` when
 * back means in-app navigation right now (close a modal, previous screen);
 * unprevented, the event passes to the handler registered before this one,
 * and if none of them prevents it either, to the default action: what the
 * platform does at the root of an app - `background()` on Android, `exit()`
 * elsewhere. Apps without a handler get the platform's behavior, which is
 * the correct zero-effort default. An Escape keydown that no key handler
 * consumed (`stopPropagation`) runs the same stack without the default
 * action: Escape closes the topmost overlay and never leaves the app. So does
 * `requestBack()`, for a control of the app's own.
 *
 * Handlers form a stack: the most recently registered runs first and the first
 * to prevent ends the dispatch, so each screen or overlay owns one step of the
 * back stack and none of them needs to know what the others are doing. A
 * handler that does not prevent must not act either - the event is still on its
 * way to whoever will handle it.
 *
 * Returns a cleanup function; also auto-cleans within an owned scope (outside
 * one the returned cleanup is the only handle).
 */
export function onBack(fn: (e: BackEvent) => void) {
  backHandlers.push(fn)
  let cleanup = () => {
    let i = backHandlers.lastIndexOf(fn)
    if (i >= 0) backHandlers.splice(i, 1)
  }
  if (getOwner()) onCleanup(cleanup)
  return cleanup
}

// The back stack: top down, stopping at the first handler that prevents.
// Returns whether one did.
function dispatchBack(): boolean {
  let prevented = false
  let e: BackEvent = {
    preventDefault: () => {
      prevented = true
    },
  }
  // Copy first: a handler may unregister (itself or others) mid-dispatch.
  let stack = [...backHandlers]
  for (let i = stack.length - 1; i >= 0 && !prevented; i--) stack[i]!(e)
  return prevented
}

/**
 * Runs the back stack from the app: offers a back to the `onBack` handlers, the
 * most recent first, as the user's back does. For a control of the app's own
 * that closes what is open or goes back (a gamepad button, a gesture). Without
 * the platform's default action, as Escape does, so it never leaves the app.
 *
 * Returns whether a handler took it (`preventDefault`). With false there was
 * nothing to go back from, and the app decides: `background()`, `exit()`, or
 * nothing.
 */
export function requestBack(): boolean {
  return dispatchBack()
}

// ------ Window ----------------

// The window root's id: the key-routing fallback target and the pointer
// interest root. Set by attachWindow, moved by setWindowRoot when render()'s
// error boundary swaps the app's window for the error window and back.
let windowRootId = 0

export function setWindowRoot(nodeId: number) {
  windowRootId = nodeId
  // The root carries the ambient move-interest bit for global onPointerMove
  // subscribers (it is on every hit path); see core.setInterestRoot.
  setInterestRoot(nodeId)
}

export function attachWindow(nodeId: number) {
  setWindowRoot(nodeId)
  let unsubscribe: () => void = null!
  let unsubFrameStart: () => void = null!
  let unsubDown: () => void = null!
  let unsubUp: () => void = null!
  let unsubCancel: () => void = null!
  let unsubMove: () => void = null!
  let unsubEnter: () => void = null!
  let unsubLeave: () => void = null!
  let unsubWheel: () => void = null!
  let unsubTransitionEnd: () => void = null!
  let unsubNodeResize: () => void = null!
  let unsubNodeScroll: () => void = null!
  let unsubKeyDown: () => void = null!
  let unsubKeyUp: () => void = null!
  let unsubBack: () => void = null!
  let unsubTextInput: () => void = null!
  let unsubKeyboardVisibility: () => void = null!
  let unsubRefreshRate: () => void = null!
  let unsubFirstResize: (() => void) | null = null

  // `bootstrap` marks the synthetic first frame (see the first-resize
  // subscription below): it flushes and paints the freshly initialized graph
  // but does not invoke onFrame callbacks, because its timestamp is not a
  // reading of the frame timeline - handing apps a zero tick gave every
  // reloaded instance one enormous dt on the next real frame
  // (okf/done/onframe-tick-reset-on-reload.md). The callbacks stay
  // registered and run on the first real render event, before the first
  // paint with their writes applied.
  // The frame's tick is stamped by "frameStart", ahead of this handler
  // and of the engine's motion events (a clip's end, a settle), so a
  // handler of those reads the frame's clock, not the last frame's.
  function runFrame(t: number, frame: number, bootstrap = false) {
    // The frame's sliced work first (a region's creates, a build spread
    // over frames): its writes are in this frame's callbacks, flush and
    // paint, and the region events delivered ahead of this frame queued
    // what it runs.
    if (!bootstrap) drainSlices()
    if (!bootstrap && animationFrames.size > 0) {
      let frames = animationFrames
      animationFrames = new Map()
      for (let fn of frames.values()) fn(t, frame, refreshRate)
    }
    try {
      // A throwing effect must not skip renderFrame: the frame still paints
      // whatever state committed before the throw.
      flush()
    } catch (err) {
      console.error("Error in reactive flush:", err)
    }
    // The frame's start pass: the native motion the callbacks and the
    // flush declared (a node created with an enter, one let go of with an
    // exit) starts here, where Unity runs its animation update - after
    // Update, before LateUpdate - so the late pass reads the pose the
    // frame draws. The engine steps running motion before the callbacks.
    startTransitions()
    runBeforeRender(bootstrap)
    scanForOrphans(t)
    renderFrame()
  }

  // The slice queue runs on the real clock and the native frame request;
  // its figures reach /stats under `app`.
  installSliceDriver({ now: () => performance.now(), requestFrame: nativeRequestFrame })
  registerStat("sliceMs", () => sliceStats().ms)
  registerStat("sliceQueued", () => sliceStats().queued)
  registerStat("sliceSteps", () => sliceStats().steps)

  onSettled(() => {
    // Sticky event: a late subscriber still receives the current rate.
    unsubRefreshRate = on("displayRefreshRate", ({ hz }: { hz: number }) => {
      if (hz > 0) refreshRate = hz
    })

    unsubFrameStart = on("frameStart", ({ time }: { time: number; frame: number }) => {
      latestTick = time * 1000
    })
    unsubscribe = on("render", ({ time, frame }: { time: number; frame: number }) => {
      runFrame(time * 1000, frame)
    })

    // Dispatch an event to every node on the delivered path, resolving the
    // per-node fields from the parallel wire arrays before each handler:
    // localX/localY is the pointer in that node's own frame, parentX/parentY
    // in its path-parent's frame (the frame the node's x/y live in), and
    // currentTarget the node whose handler is running. `reverse` walks the
    // root->leaf array leaf-first (bubbling), so a child handler can call
    // e.stopPropagation() to keep the event from reaching its ancestors;
    // enter/leave arrive pre-ordered and walk forward.
    interface RawPointer {
      targets: number[]
      localX: (number | null)[]
      localY: (number | null)[]
      parentX: (number | null)[]
      parentY: (number | null)[]
      // On a move that covers more positions than its own: the earlier
      // ones, in the frames of the target at `index` of the path.
      coalesced?: (index: number) => Partial<PointerEvent>[]
      [k: string]: any
    }
    // The web's list for the target at `index` of a move's path: an event
    // for each position the move covers, its own last. Their movements add
    // up to the move's. They are not dispatched, so their stopPropagation
    // and preventDefault stop nothing.
    let coalescedEvents = (raw: RawPointer, index: number): PointerEvent[] => {
      let { targets, localX, localY, parentX, parentY, coalesced, ...shared } = raw
      let own = shared as unknown as PointerEvent
      own.currentTarget = targets[index]!
      own.localX = localX[index]!
      own.localY = localY[index]!
      own.parentX = parentX[index]!
      own.parentY = parentY[index]!
      own.stopPropagation = own.preventDefault = nothing
      own.getCoalescedEvents = none
      let events = (coalesced?.(index) ?? []).map(position => ({ ...own, ...position }))
      for (let { movementX, movementY } of events) {
        own.movementX -= movementX
        own.movementY -= movementY
      }
      events.push(own)
      return events
    }
    // Returns whether a handler called e.preventDefault(), for the one event
    // with a default (the pointer down's focus step below).
    let dispatchPath = (raw: RawPointer, handler: string, reverse: boolean): boolean => {
      let { targets, localX, localY, parentX, parentY, coalesced: _, ...e } = raw
      let stopped = false
      e.stopPropagation = () => {
        stopped = true
      }
      let prevented = false
      e.preventDefault = () => {
        prevented = true
      }
      let i = 0
      // Built when first asked for, once per target: a node with several
      // recognizers asks as often. The closure must not hold `e`: that is a
      // cycle, and every event would wait for a garbage collection.
      let listed: PointerEvent[] | undefined
      let listedFor = -1
      let lists = handler === "onPointerMove" && !raw.predicted
      e.getCoalescedEvents = () => {
        if (!lists) return []
        if (listed === undefined || listedFor !== i) {
          listed = coalescedEvents(raw, i)
          listedFor = i
        }
        return [...listed]
      }
      let n = targets.length
      for (let k = 0; k < n; k++) {
        i = reverse ? n - 1 - k : k
        e.currentTarget = targets[i]!
        e.localX = localX[i]!
        e.localY = localY[i]!
        e.parentX = parentX[i]!
        e.parentY = parentY[i]!
        try {
          getEventHandler(targets[i]!, handler)?.(e)
        } catch (err) {
          // One throwing handler must not suppress delivery to the rest of
          // the path (or the focus/blur step that follows the loop).
          console.error(`Error in ${handler} handler:`, err)
        }
        if (stopped) break
      }
      return prevented
    }
    let bubble = (raw: RawPointer, handler: string) => dispatchPath(raw, handler, true)
    let dispatchOrdered = (raw: RawPointer, handler: string) => dispatchPath(raw, handler, false)

    // The buttons held on each pointer. Every routed down and up reaches
    // these listeners whatever node handlers are left, so a down with
    // nothing held is a fresh press, and any arena claim still on the
    // pointer outlived its own press (freshPress). A second button
    // pressed while one is held is a chord on the press in flight and
    // keeps its claims (the router keeps the press's path until the last
    // button lifts); the same button arriving again while held means its
    // up was lost, which is a fresh press too.
    let held = new Map<number, Set<number>>()

    unsubDown = on("pointerDown", (raw: RawPointer) => {
      let button = raw.button ?? 0
      let buttons = held.get(raw.pointerId)
      let fresh = buttons === undefined || buttons.size === 0 || buttons.has(button)
      if (fresh) {
        buttons = new Set()
        held.set(raw.pointerId, buttons)
      }
      buttons!.add(button)
      // The stale owner's cancel can reach app callbacks (onPanCancel);
      // one that throws must not cost the down its delivery.
      if (fresh) {
        try {
          freshPress(raw.pointerId)
        } catch (err) {
          console.error("Error in a cancelled recognizer:", err)
        }
      }
      if (bubble(raw, "onPointerDown")) return
      // Read focus AFTER per-node handlers so a tap that moves focus to a new
      // node is not immediately blurred again.
      let focused = focusedNode()
      if (focused != null && !raw.targets.includes(focused)) {
        // Outside-tap blur.
        setFocus(null)
      } else if (focused != null) {
        // A tap on the focused node is the interaction that lets a pending
        // text session raise the on-screen keyboard.
        activateTextInput()
      }
    })

    unsubUp = on("pointerUp", (raw: RawPointer) => {
      let buttons = held.get(raw.pointerId)
      buttons?.delete(raw.button ?? 0)
      if (buttons?.size === 0) held.delete(raw.pointerId)
      bubble(raw, "onPointerUp")
    })

    unsubCancel = on("pointerCancel", (raw: RawPointer) => {
      held.delete(raw.pointerId)
      bubble(raw, "onPointerCancel")
    })

    unsubMove = on("pointerMove", (raw: RawPointer) => {
      bubble(raw, "onPointerMove")
    })

    unsubEnter = on("pointerEnter", (raw: RawPointer) => {
      dispatchOrdered(raw, "onPointerEnter")
    })

    unsubLeave = on("pointerLeave", (raw: RawPointer) => {
      dispatchOrdered(raw, "onPointerLeave")
    })

    unsubWheel = on("wheel", (raw: RawPointer) => {
      bubble(raw, "onWheel")
    })

    // A native transition finished (runtime-side animation; see the
    // `transition` prop). Target-only delivery, no bubbling: the element
    // that declared the transition is the one interested in its end.
    unsubTransitionEnd = on("transitionEnd", (raw: { target: number; property: string }) => {
      try {
        getEventHandler(raw.target, "onTransitionEnd")?.({ property: raw.property })
      } catch (err) {
        console.error("Error in onTransitionEnd handler:", err)
      }
    })

    // What a layout pass or the frame's motion did to an element that has a
    // handler for it, ahead of the postLayout event of the round. Target
    // only, as a transition's end is. The writes of the handlers are flushed
    // with that event, so it is subscribed even where no onLayout is.
    let observed = (name: string, target: number, event: BoxResizeEvent | ScrollOffset) => {
      subscribeLayout()
      try {
        getEventHandler(target, name)?.(event)
      } catch (err) {
        console.error(`Error in ${name} handler:`, err)
      }
    }
    unsubNodeResize = on("nodeResize", (e: { target: number } & BoxResizeEvent) =>
      observed("onResize", e.target, { width: e.width, height: e.height }),
    )
    unsubNodeScroll = on("nodeScroll", (e: { target: number } & ScrollOffset) =>
      observed("onScroll", e.target, { x: e.x, y: e.y }),
    )

    // Key events dispatch along the focused node's ancestor chain, leaf->root
    // (the pointer bubbling contract), so a container hears keys from focused
    // descendants and the window root hears everything: <window onKeyDown> is
    // the app-global shortcut point. With nothing focused the path is the
    // window root alone - key events are never dropped. The path is resolved
    // at dispatch time from current focus (nothing to freeze: keyup follows
    // focus, as in the DOM). An Escape keydown that reaches the end of the
    // chain unconsumed is a back: the web's own default action for the key
    // (closing a dialog), which a handler suppresses with stopPropagation.
    let dispatchKey = (raw: any, handler: string) => {
      let target = focusedNode() ?? windowRootId
      let stopped = false
      let e = { ...raw, target, stopPropagation: () => (stopped = true) }
      let path = getNodePath(target)
      // A focused node detached this tick has no chain to the root; the
      // window root must still hear the key.
      if (path[path.length - 1] !== windowRootId) path.push(windowRootId)
      for (let id of path) {
        e.currentTarget = id
        getEventHandler(id, handler)?.(e)
        if (stopped) break
      }
      if (!stopped && handler === "onKeyDown" && e.key === "Escape") dispatchBack()
    }

    unsubKeyDown = on("keydown", (raw: any) => dispatchKey(raw, "onKeyDown"))

    unsubKeyUp = on("keyup", (raw: any) => dispatchKey(raw, "onKeyUp"))

    // The native triggers (the Android button, the pad's back, the dev chord)
    // carry the platform default when no handler prevents it. The unconsumed
    // Escape above and requestBack() run the same stack without it.
    unsubBack = on("back", () => {
      if (!dispatchBack()) backDefault()
    })

    unsubTextInput = on("textInput", (e: any) => {
      let id = focusedNode()
      if (id != null) {
        getEventHandler(id, "onTextInput")?.(e)
      }
    })

    // When the user dismisses the on-screen keyboard (swipe down, "Done",
    // back button), blur the focused node so the app's UI state catches up.
    unsubKeyboardVisibility = on("keyboardVisibility", ({ shown }: { shown: boolean }) => {
      if (!shown) setFocus(null)
    })

    // Bootstrap the first frame on the first resize event: by then any
    // onResize subscribers (which run earlier in the dispatch list) have
    // set their initial signal values, so runFrame's flush sees a fully
    // initialized graph. Resize is a sticky event in Flux, so it can replay
    // synchronously here, while we are still inside this onSettled callback
    // where flush() is illegal (not reentrant). Defer runFrame to a microtask
    // so the first frame always runs after this callback returns.
    unsubFirstResize = once("resize", () => {
      queueMicrotask(() => runFrame(0, 0, true))
    })
  })

  onCleanup(() => {
    setInterestRoot(null)
    if (unsubscribe) unsubscribe()
    if (unsubFrameStart) unsubFrameStart()
    if (unsubDown) unsubDown()
    if (unsubUp) unsubUp()
    if (unsubCancel) unsubCancel()
    if (unsubMove) unsubMove()
    if (unsubEnter) unsubEnter()
    if (unsubLeave) unsubLeave()
    if (unsubWheel) unsubWheel()
    if (unsubTransitionEnd) unsubTransitionEnd()
    if (unsubNodeResize) unsubNodeResize()
    if (unsubNodeScroll) unsubNodeScroll()
    if (unsubKeyDown) unsubKeyDown()
    if (unsubKeyUp) unsubKeyUp()
    if (unsubBack) unsubBack()
    if (unsubTextInput) unsubTextInput()
    if (unsubKeyboardVisibility) unsubKeyboardVisibility()
    if (unsubRefreshRate) unsubRefreshRate()
    if (unsubFirstResize) unsubFirstResize()
  })
}
