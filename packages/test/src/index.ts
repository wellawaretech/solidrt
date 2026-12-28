// Tests for a SolidRT app: `test` registers one and hands it the app under
// test, `expect` asserts. The base is flux:test (flat tests, every test in
// an engine of its own, a seeded Math.random); what this adds is the app
// layer, on the dev client's test mode (okf/done/test-harness.md).
//
// An app test has no wall clock. Time is the frames the test asks for:
// nothing runs between two frames, timers fire with the frame their time
// falls in, performance.now() reads 0 and the calendar starts at a fixed
// epoch and moves with the frames. So a test does the same on every run
// and never waits.
//
// Nodes are named the way a user or an agent names them: by the text they
// show, by a `label`, or by a ref the test holds. Input goes through the
// real pipeline (hit test, recognizers, focus) in the control API's event
// shape, so what an agent did by hand over MCP transcribes into a test.

import { test as register, expect } from "flux:test"
import * as gui from "flux:test/gui"
import {
  camera as installCamera,
  capture,
  clipboard as readClipboard,
  debug,
  dialog as answerDialog,
  frame as stepFrame,
  frameRate,
  inputPlan,
  inputStep,
  link,
  requestedHaptics,
  requestedLinks,
  requestedShares,
  microphone as installMicrophone,
  painted as paintFrame,
  setAvailability as putAvailability,
  setClipboard as putClipboard,
  setPermission as putPermission,
  setFrameRate,
  setWindow,
  settle,
  stats as queryStats,
  time,
  until as untilHolds,
  windowPixels as readWindow,
  windowReady,
} from "sol:test"
import { createElement, insert, render, shownError } from "@solidrt/core"
import type { Availability, PermissionState, TouchMetrics } from "@solidrt/core"
import { setPlatformTouch, setPointsPerMm } from "@solidrt/core/internal"
import type { HapticIntent, ImpactWeight } from "flux:haptics"

export { expect }

// How far below a whole frame count a time still rounds down to it:
// ms * fps / 1000 of an exact multiple can land a rounding error above.
const FRAME_COUNT_EPSILON = 1e-9
// How many nodes one query returns at most. Far more than a test means to
// name at once; a query that reaches it is reported as such.
const FIND_LIMIT = 1000
// How many of the texts and labels in scope a failed `find` lists, so the
// message says what was there instead without printing a whole screen.
const FOUND_INSTEAD_MAX = 12
// How much app time `settle` gives an app to come to rest unless the call
// says otherwise: far past any transition an app runs, short enough that a
// frame callback that never stops fails promptly. `until` and an async
// `debug` command get the same.
const SETTLE_MAX_MS = 5000
// Bytes per pixel of a capture.
const RGBA = 4

/** A window point, in logical pixels. */
export interface Point {
  x: number
  y: number
}

/**
 * What a node is named by. Every field given has to hold. A string matches
 * exactly; a RegExp matches a part.
 */
export interface Query {
  /** The text a text node shows. */
  text?: string | RegExp
  /** The node's `label` prop. */
  label?: string | RegExp
  /** The element kind: "view", "text", "rect", ... */
  kind?: string
}

/**
 * A node as the control API's `/tree` reports it (the fields are documented
 * with it, in the debugging guide of `@solidrt/cli`): the painted box in
 * window coordinates, the text and label where there are any, and the
 * off-default props under their JSX names.
 */
export interface NodeRecord {
  id: number
  kind: string
  x: number
  y: number
  width: number
  height: number
  text?: string
  label?: string
  props?: Record<string, unknown>
  /**
   * The part of the box a user sees, where a clipping ancestor or the
   * window cut it: the bounds of the box as they cut it, or `false` when
   * nothing of it is seen. Absent when the whole box is visible.
   */
  visible?: false | { x: number; y: number; width: number; height: number }
  /**
   * The point a tap reaches the node at (unrounded), wherever that is not
   * the center of its box: a cut node (inside the part `visible` gives), a
   * turned box (the center of its painted shape), a text or a span (in its
   * glyphs; a span's box is its text's frame), a line (on its stroke), a
   * design-size view whose design area does not fill its box (in the
   * letterboxed design area). A gesture on a locator aims there; absent, at
   * the center of the box. Null when the node is painted but no pointer
   * reaches it: a text or a span drawn outside the frame it is hit in.
   */
  aim?: { x: number; y: number } | null
  children?: NodeRecord[]
  [field: string]: unknown
}

/**
 * A name for a node, resolved each time it is used, so it stays valid while
 * the tree changes. Reading or acting through a locator that names no node,
 * or more than one, throws: `findAll` is for the plural case.
 */
export interface Locator {
  /** The node this names within this one's subtree. */
  find(query: Query): Locator
  /** Every node the query matches within this one's subtree, as it is now. */
  findAll(query: Query): Locator[]
  /** Whether this names exactly one node right now. Never throws. */
  readonly exists: boolean
  /**
   * Whether the node is painted where a user could see it: mounted and
   * displayed, its painted box not cut away by a clipping ancestor or the
   * window, and not faded out; a span with some of its glyphs laid out.
   * False when the node is not there. It says nothing of whether a pointer
   * reaches it (a label drawn outside the frame it is hit in is visible),
   * nor of what is painted over it; a tap does (it throws on both).
   */
  readonly visible: boolean
  /** The text the node shows; undefined for a node that is no text. */
  readonly text: string | undefined
  /** The painted box, in window coordinates. */
  readonly box: { x: number; y: number; width: number; height: number }
  /** The node's off-default props, under their JSX names. */
  readonly props: Record<string, unknown>
  /** The node's whole record. */
  readonly record: NodeRecord
  /**
   * The subtree as an outline: one line per node, indented by depth, with
   * its kind, label, text and painted box (`view [save] 20,50 120x40`). No
   * ids, so it reads the same on every run and diffs cleanly: compare it
   * to a string the test holds to pin a whole layout, or print it to see
   * what is there. `{ props: true }` adds each node's off-default props. A
   * failed test prints the whole app this way.
   */
  outline(options?: { props?: boolean }): string
  /**
   * The pixels the node paints, its subtree included. Drawn now, from the
   * tree as it is: no frame runs and no app time passes, so a transition
   * is read where it stands. The last resort of a test, for what only the
   * picture shows (a shader, a gradient, a blend): a node's text, box and
   * props say the rest, cheaper and on any GPU.
   */
  pixels(): Pixels
  /**
   * The color at a point of the node, in its own coordinates (0, 0 is the
   * top left of its painted box): `[r, g, b, a]`, 0 to 255. See `pixels`.
   *
   * @example
   * expect(swatch.pixel(10, 10)).toEqual([255, 0, 0, 255])
   */
  pixel(x: number, y: number): [r: number, g: number, b: number, a: number]
}

/**
 * Pixels read back from the GPU: RGBA8, rows top to bottom, alpha
 * premultiplied (a half-transparent red reads `[128, 0, 0, 128]`), at the
 * display scale. The shape `captureSnapshot` and `readTexture` return.
 */
export interface Pixels {
  width: number
  height: number
  data: Uint8Array
}

/** A locator that is also the `ref` of the node it names: `<view ref={it} />`. */
export type RefLocator = Locator & ((node: { id: number }) => void)

/** One event in the control API's `/input` shape. */
export type InputEvent = Record<string, unknown> & {
  type: "pointer" | "key" | "wheel" | "text" | "gamepad" | "back"
}

export interface PointerOptions {
  /** "mouse" (the default) or "touch". */
  pointerType?: "mouse" | "touch"
  /** The mouse button, 0 (left, the default) to 4. */
  button?: number
  shift?: boolean
  ctrl?: boolean
  alt?: boolean
  meta?: boolean
}

/** An RGBA8 image, tightly packed rows top to bottom: the shape `decodeImage` returns (and the web's `ImageData`). */
export interface CameraImage {
  width: number
  height: number
  data: Uint8Array
}

/** A mono clip: float samples at a sample rate, the shape `read()` of a microphone session delivers. */
export interface MicrophoneClip {
  /** Hz; the rate the app opens its microphone at. */
  sampleRate: number
  samples: Float32Array
}

/**
 * What the next file dialog answers with (`flux:dialog`): files to open or
 * save to (paths, in the test's sandbox or anywhere the test may write; a
 * `{ path, name }` names one as a picker would), a directory, or a cancel.
 */
export type DialogAnswer =
  { files: (string | { path: string; name?: string })[] } | { directory: string } | { cancel: true }

/**
 * A share the app asked for (`navigator.share`), as it passed it. Each
 * file is where the sheet reads it (a File's own file, or the file written
 * for a File with none; "" when a refused share wrote none), its name and
 * its MIME type ("" when it has none).
 */
export type RequestedShare = {
  title: string | null
  text: string | null
  url: string | null
  files: { path: string; name: string; type: string }[]
}

/**
 * A haptic feedback call the app made (`touchFeedback`, `flux:haptics`):
 * the intent, the impact's `weight` and `intensity` (null for every
 * intent but `impact`), and `at`, in ms since the engine began.
 */
export type RequestedHaptic = {
  intent: HapticIntent
  weight: ImpactWeight | null
  intensity: number | null
  at: number
}

/**
 * What the clipboard holds (`app.clipboard()`, `app.setClipboard()`): a
 * text, or an image as its MIME type and its encoded bytes. `image/bmp`
 * is what a Windows bitmap reads as; the app's `read()` gets it as PNG.
 */
export type ClipboardContent =
  { text: string } | { type: "image/png" | "image/bmp"; data: Uint8Array }

/** A file dialog request the app made: which function, with which options. */
export type DialogRequest =
  | {
      kind: "openFiles"
      multiple: boolean
      types: { description: string; extensions: string[] }[]
      startIn: string | null
    }
  | {
      kind: "saveFile"
      suggestedName: string | null
      types: { description: string; extensions: string[] }[]
      startIn: string | null
    }
  | { kind: "openDirectory"; startIn: string | null }

/** The app under test, as a test's function receives it. */
export interface TestApp {
  /**
   * Mounts `ui` and returns a locator for the window it is in. `ui` is what
   * an app hands `render`: its `<window>`, or any content, which is then
   * put in a window of its own. Once per test (a test is one app). The
   * first frame is built when this returns; no app time has passed, and
   * no animation clock is stamped yet: a transition written before the
   * first `frame` or `advance` starts at the first frame that runs (the
   * startup anchor), not at `time` 0, so a test timing a track against
   * `time` runs one frame first and writes after it.
   * `ui` runs as a component body, the owner of what it creates: a
   * pointer feed, an input map, a GPU buffer or a scene is created inside
   * it, never at the top of the test.
   */
  mount(ui: () => unknown): Promise<Locator>
  /**
   * Mounts `ui` as `mount` does and resolves to the error the mount threw:
   * the error the error window then shows in place of the app (a
   * contradicting prop, a component that throws while it builds). Rejects
   * when the app mounted without one. In place of `mount`, once per test.
   *
   * @example
   * let error = await app.mountFails(() => <Scene width={64} height={64} renderScale={2} />)
   * expect(error.message).toContain("renderScale")
   */
  mountFails(ui: () => unknown): Promise<Error>
  /**
   * Starts the app an entry module is, the way the runtime starts it: pass
   * a function that imports the entry, whose top level calls `render`.
   * Returns a locator for its window, the first frame built. In place of
   * `mount`, once per test; every test gets the entry evaluated afresh.
   *
   * @example
   * let root = await app.load(() => import("../src/index.tsx"))
   */
  load(entry: () => Promise<unknown>): Promise<Locator>
  /**
   * Delivers a link to the app the way the OS delivers one (the raw string,
   * on `onLink`) and runs the frame it lands in. Throws when the app does
   * not listen for links. What the link opens may load or animate:
   * `settle()` after it.
   */
  link(link: string): Promise<void>
  /**
   * The links the app asked to open (`openLink`), oldest first, the last
   * 64. Under test no link is opened: each is recorded and the app's
   * call resolves at once, so a test asserts which link a button opens.
   *
   * @example
   * await app.input([{ type: "pointer", action: "tap", x: 100, y: 40 }])
   * await app.settle()
   * expect(app.requestedLinks()).toEqual(["https://example.com/credits"])
   */
  requestedLinks(): string[]
  /**
   * The shares the app asked for (`navigator.share`), oldest first, the
   * last 64, each as the app passed it: `title`, `text` and `url` (null
   * when unset) and the `files`' `{ path, name, type }`. Under test no sheet
   * shows: each share is recorded and the app's call resolves at once, so
   * a test asserts what a Share button hands out.
   *
   * @example
   * await app.input([{ type: "pointer", action: "tap", x: 100, y: 40 }])
   * await app.settle()
   * expect(app.requestedShares()).toMatchObject([{ title: null, text: "My board", url: null, files: [{ name: "board.png", type: "image/png" }] }])
   */
  requestedShares(): RequestedShare[]
  /**
   * The haptic feedback calls the app made (`touchFeedback`), oldest
   * first, the last 64: the `intent`, for `impact` its `weight` and
   * `intensity` (null for every other intent), and `at`, in ms since the
   * engine began. Under test nothing plays: each call is recorded, so a
   * test asserts which feedback a switch or a button asks for.
   *
   * @example
   * await app.input([{ type: "pointer", action: "tap", x: 100, y: 40 }])
   * await app.settle()
   * expect(app.requestedHaptics()).toMatchObject([{ intent: "toggleOn", weight: null, intensity: null }])
   */
  requestedHaptics(): RequestedHaptic[]
  /**
   * What the clipboard holds: null when it is empty, `{ text }`, or
   * `{ type, data }` for an image. Under test the clipboard is the
   * engine's own, never the OS's: what the app wrote (`writeText`,
   * `write`) lands here, so a test asserts what a Copy button copied.
   *
   * @example
   * await app.input([{ type: "pointer", action: "tap", x: 100, y: 40 }])
   * await app.settle()
   * expect(app.clipboard()).toEqual({ text: "https://example.com/invite" })
   */
  clipboard(): ClipboardContent | null
  /**
   * Puts `content` on the clipboard, in place of what it held, for the app
   * to paste (`readText`, `read`): a text, an image as PNG or BMP bytes
   * (`read` hands a BMP to the app as PNG), or null to empty it.
   *
   * @example
   * app.setClipboard({ type: "image/png", data: encodeImage(image) })
   * await app.input([{ type: "pointer", action: "tap", x: 100, y: 40 }])
   * await app.settle()
   */
  setClipboard(content: ClipboardContent | null): void
  /**
   * Sets what this platform has, as `availability(name)` and
   * `Flux.availability(name)` read it: `name` one of "link", "dialog",
   * "share", "clipboard-image", "haptics", "camera", "microphone", "audio",
   * "video-encode", "wake", "notify" or "discovery", `state` "available",
   * "unavailable" or "unknown". Under test link, dialog, share,
   * clipboard-image, haptics, wake and notify read "available" (each call is
   * recorded), and so does discovery (it stays in the engine) when the
   * project declares a service type,
   * the devices "unknown" until set, and "video-encode" the platform's own
   * answer ("unknown" until `flux:video` loads or a `record()` ran). The change reaches a reactive reader with
   * the next frame: `settle()` after it. Throws a TypeError on an unknown
   * name or state.
   *
   * @example
   * app.setAvailability("dialog", "unavailable")
   * await app.settle()
   * expect(app.find({ label: "open" }).exists).toBe(false)
   */
  setAvailability(name: string, state: Availability): void
  /**
   * Sets what the user allows, as `permission(name)` and
   * `Flux.permission(name)` read it: `name` "camera", "microphone",
   * "exact-wake", "notify" or "alarm",
   * `state` "granted", "denied" or "prompt". The change reaches a reactive
   * reader with the next frame: `settle()` after it. Throws a TypeError on
   * an unknown name or state.
   *
   * @example
   * app.setPermission("camera", "denied")
   * await app.settle()
   * expect(app.find({ label: "allow-camera" }).exists).toBe(true)
   */
  setPermission(name: string, state: PermissionState): void
  /**
   * Makes `image` what the camera sees: every camera the app opens from
   * now on shows it (a `createCamera` or `open` resolves at once, no device
   * and no permission prompt), and a camera already open shows it from the
   * next frame. Call it before `mount` or `load` so the app's own open finds
   * it; call it again to show the app another image. A QR code in the
   * image is decoded like one in front of a real camera: `settle()` after
   * the open and the app's barcode handler has run. Pass a `decodeImage`
   * result, or an image the test builds.
   *
   * @example
   * await app.camera(decodeImage(png))
   * let cam = createCamera({ scan: ["qr"] })
   * await app.settle()
   * expect(cam.barcode()?.data).toBe("solidrt")
   */
  camera(image: CameraImage): Promise<void>
  /**
   * Makes `clip` what the microphone hears: every microphone the app opens
   * at the clip's rate from now on holds it from the open (a
   * `createMicrophone` or `open` resolves at once, no device, no prompt), and a
   * microphone already open hears it now, so a module reading the session
   * on its own thread gets it too. Call it before `mount` or `load` so the
   * app's own open finds a microphone; call it again to say something else
   * to an open one. An open at another rate than the clip's fails naming
   * both rates. Results a module or recognizer produces land through the
   * engine: `settle()` after the install.
   *
   * @example
   * await app.microphone({ sampleRate: 16000, samples: tone })
   * let mic = createMicrophone()
   * expect(mic.read()).toEqual(tone)
   */
  microphone(clip: MicrophoneClip): Promise<void>
  /**
   * Answers the app's next file dialog (`openFiles`, `saveFile` or
   * `openDirectory` of `flux:dialog`) with `answer`, in place of a user
   * clicking one: no dialog is shown under test, the app's call resolves
   * to handles on the paths (or an empty list / null on a cancel), exactly
   * as from a real pick. Resolves once the app's call took the answer, to
   * the request it made (its kind and options), so a test asserts what
   * the app asked for. Keep the promise and await it after driving the
   * app; awaiting it before the app asks waits forever.
   *
   * @example
   * let asked = app.dialog({ files: ["notes.txt"] })
   * await app.input([{ type: "pointer", action: "tap", x: 100, y: 40 }])
   * expect(await asked).toMatchObject({ kind: "openFiles", multiple: false })
   */
  dialog(answer: DialogAnswer): Promise<DialogRequest>
  /**
   * Calls a debug command the app registered (`registerDebug` of
   * `sol:dev`), runs a frame, and returns what the command returned. The
   * way to put a loaded app into a state its UI reaches slowly or not at
   * all: the same commands an agent calls over MCP. Throws on an unknown
   * name, listing the registered ones, and with what the command threw.
   *
   * An async command is awaited, the way `until` waits: work in flight (a
   * fetch, a query) lands with no app time passing, and frames run between,
   * so a command that waits on a timer or a frame finishes too. It returns
   * what the promise fulfilled with, and throws with what it rejected
   * with, or once `maxMs` of app time (default 5000) have passed with the
   * promise pending, saying what the app was doing. Work in flight passes
   * no app time, so a fetch that never lands is bounded by the test's own
   * timeout instead. A promise nothing references any more (it can never
   * settle) throws at once. The command's promise
   * settling is the end: what it started and did not await may still run,
   * so `settle` after it when the test reads that.
   *
   * @example
   * // in the app: registerDebug("seed", async () => { await db.run(SEED); return count() })
   * expect(await app.debug("seed")).toBe(20)
   */
  debug(name: string, args?: unknown, options?: { maxMs?: number }): Promise<unknown>
  /**
   * The GPU resource inventory, as the control API's `/gpu` reports it:
   * textures, buffers, pipelines and every draw target's entries with
   * their counts and uniforms. `label` keeps the resources created with
   * that label; `draw` names the draw entry reported in full. "Does it
   * draw, and with what" is read here, not off pixels.
   */
  gpu(options?: { label?: string; draw?: number }): Record<string, unknown>
  /**
   * The damage debug switch, the control API's `/force-full-renders`: with
   * `true` every draw target and sub-target that has dirt renders in full;
   * with `false` (the default) a culled draw list's write renders only the
   * rectangles it changed; with no argument it is read. Returns the switch
   * as it now stands. It applies from the next frame's flush; every test
   * starts with it off. A picture that differs between the two names a
   * wrong damage rectangle.
   */
  forceFullRenders(active?: boolean): boolean
  /**
   * The headless patch switch, for a test of window damage: with `true`
   * each frame redraws only the window area it damaged and keeps the rest
   * of the last frame's pixels, as a single-sample window patches its back
   * buffer; with `"layer"` the same through the patch layer, as a
   * multisampled window (every Android device) patches it: the patch grows
   * to whole 64 px steps, and one over half the window redraws whole; with
   * `false` (the default) every frame redraws the whole window; with no
   * argument it is read. Returns the switch as it now stands. It applies
   * from the next frame; every test starts with it off. A resize, a full
   * damage and a window shader still redraw the whole window. The same
   * steps run patched and whole, `windowPixels()` read after each, give
   * the same bytes unless a damage rectangle is wrong.
   */
  patchWindow(active?: boolean | "layer"): boolean | "layer"
  /**
   * The whole window as the last frame left it: nothing is painted and no
   * frame runs, so what a patched frame kept (`patchWindow`) is read as it
   * stands, where `pixels()` and `painted()` paint a node afresh. Throws
   * while a frame is pending.
   */
  windowPixels(): Pixels
  /**
   * The performance statistics, as the control API's `/stats` reports
   * them (agents/debugging.md): the latest frame's figures, the `window`
   * summary over the frames the test ran (`windowMs`, or `windowFrames`
   * for the last n frames that changed the picture, the window to use
   * under the test's stepped clock), the live counters (raster, the
   * residency gate's regions*, and `app`, what the app registered with
   * `sol:dev` registerStat, the resource pools' poolHits/poolMisses among
   * them). What a test asserts about cost and streaming is read here,
   * not inferred from pixels.
   */
  stats(options?: { windowMs?: number; windowFrames?: number }): Record<string, unknown>
  /** The node the query names, anywhere in the app. */
  find(query: Query): Locator
  /** Every node the query matches, as the tree is now. */
  findAll(query: Query): Locator[]
  /**
   * A locator for a node the test's own JSX creates, which is also its ref:
   * `let box = app.ref()`, then `<view ref={box} />` and `box.box.width`.
   */
  ref(): RefLocator
  /**
   * Runs `count` frames (default 1), one after another. A frame fires the
   * timers due by its time, runs the frame callbacks and the flush, and
   * draws if anything demanded a draw.
   */
  frame(count?: number): Promise<void>
  /**
   * Runs one frame and returns what its paint drew of the node: the
   * capture is queued ahead of the frame, so the frame's own paint
   * services it, and the image is that frame exactly as its callbacks,
   * effects and the extensions' publishes drew it. The probe for "what a
   * frame writes is in that frame", where `pixels()` paints the tree
   * afresh after the fact. One frame of app time passes.
   *
   * @example
   * let frame = await app.painted(leaf)
   * expect(frame.data[0]).toBe(255)
   */
  painted(target: Locator): Promise<Pixels>
  /**
   * Runs frames until `ms` of app time have passed: as many as it takes to
   * cover it, so at 60 fps `advance(100)` is 6 frames. The frame is the
   * time resolution of a test: a timer due at 50 ms fires with the frame at
   * 50 ms, one due at 55 ms with the frame at 66.7 ms.
   */
  advance(ms: number): Promise<void>
  /** App time as of the last frame, in milliseconds; 0 when the test starts. */
  readonly time: number
  /**
   * Runs the app until it is at rest: nothing it started is still in flight
   * (a fetch, a file read, a query), no timer is due, and no frame is
   * demanded. Work in flight is waited for with no app time passing; a
   * demanded frame and a timer that is due are run, so a running transition
   * is played to its end and the test reads the end state. A timer due
   * later is not waited for: `advance` reaches it. What stands (a server,
   * an open socket) is not waited for either.
   *
   * Throws once `maxMs` of app time (default 5000) have passed without
   * rest, naming what is left: a frame callback that never stops, a looping
   * animation, a playing video. Frames still being drawn are waited for as
   * long as the renderer gets on, and throw when it stands still for 5 s.
   *
   * With `frames: false` the wait is for the app's work alone, whatever
   * animates: it ends when nothing is in flight and a frame has run after
   * the last of it in which nothing more started (so what the landing
   * woke - a mount, the loads it starts - has run). For something that
   * loads behind an app that never rests: a model under a spinner, a
   * fetch in a game loop. Frames demanded and timers due are not waited
   * for; the cap then names the work left. An app at rest returns at once.
   *
   * @example
   * await app.tap(app.find({ text: "Load" }))
   * await app.settle()
   * expect(app.find({ label: "rows" }).findAll({ kind: "text" }).length).toBe(20)
   *
   * @example
   * await app.settle({ frames: false }) // the model loads under a spinner
   * expect(app.find({ label: "character" }).exists).toBe(true)
   */
  settle(options?: { maxMs?: number; frames?: boolean }): Promise<void>
  /**
   * Runs the app until `holds()` returns true: read after every frame and
   * after work in flight lands (the wait on work passes no app time, as
   * `settle` waits). The wait for a specific state of an app that never
   * rests, where `settle` would not end and `settle({ frames: false })`
   * names no state: a node that appears, a count that is reached, a stat
   * that moves. Throws once `maxMs` of app time (default 5000) have passed
   * without it, saying what the app was doing (frames demanded, work in
   * flight), or rethrows what `holds` threw.
   *
   * @example
   * await app.until(() => app.find({ label: "character" }).exists)
   */
  until(holds: () => boolean, options?: { maxMs?: number }): Promise<void>
  /**
   * A tap on a node, or at a point: down, a frame (and `holdMs`, if
   * given), up, and one frame more, so the tree is current when this
   * returns. A mouse is moved there a frame ahead. A node is tapped at the
   * center of the part of it that is visible: its painted box as the
   * clipping ancestors (scrollers, hidden overflow) and the window cut it,
   * rotated ones along their own edges; a span in its own glyphs, a line on
   * its stroke, a design-size view in its letterboxed design area. The tap
   * lands on the node or throws, never elsewhere: the node, something in
   * it, or a container that captures (`pointerEvents="all"`) or that a
   * `pointerEvents="none"` node lets the pointer through to must take the
   * pointer there. Otherwise it throws, naming what covers the node, or the
   * container that takes the pointer where the node's own shape (a path)
   * misses its center; a node with no visible part throws saying why.
   * Nothing is scrolled into view. A point lands on whatever is there.
   */
  tap(target: Locator | Point, options?: PointerOptions & { holdMs?: number }): Promise<void>
  /**
   * A drag from one node (or point) to another: down, one move per frame
   * along the line over `durationMs` (default 300), up. A node is aimed at
   * as `tap` aims, and it throws as `tap` does.
   */
  drag(
    from: Locator | Point,
    to: Locator | Point,
    options?: PointerOptions & { durationMs?: number },
  ): Promise<void>
  /** A key pressed and released a frame (and `holdMs`) later, by its W3C key name ("Enter", "a"). */
  key(
    key: string,
    options?: { holdMs?: number; shift?: boolean; ctrl?: boolean; alt?: boolean; meta?: boolean },
  ): Promise<void>
  /** Text as an input method commits it, to the focused node. */
  type(text: string): Promise<void>
  /**
   * The user's back intent, the event the Android button, a pad's back
   * button and the desktop dev chord become: into the `onBack` stack,
   * never a key.
   */
  back(): Promise<void>
  /**
   * Events in the control API's `/input` shape, as `send_input` takes them.
   * `delayMs` and `holdMs` are app time: frames run to cover them. One
   * frame runs after the last event.
   */
  input(events: InputEvent[]): Promise<void>
}

export interface TestOptions {
  /**
   * The frame rate the test steps at, a positive integer (default 60). A
   * test that asserts a threshold to the millisecond sets 1000.
   */
  fps?: number
  /**
   * The window's size in logical points, `[width, height]` (default: the
   * size `sol test` starts the client with, 1280 x 720). What `windowSize()`
   * reads and what boxes are measured in; a breakpoint is tested by
   * mounting at the size either side of it.
   */
  size?: [width: number, height: number]
  /**
   * The display scale (default 1): the window has `size * scale` pixels,
   * which is what `pixels()` and a snapshot are, and what `displayScale()`
   * reads. Every side times the scale must be whole pixels.
   */
  scale?: number
  /**
   * The touch tuning the platform reports, in logical points (default:
   * none, so the fallback constants apply). The named fields merge over
   * the fallback, `touch()` reads `source: "platform"`, and an app's
   * `setTouch` still overrides it.
   */
  touch?: Partial<Omit<TouchMetrics, "source">>
  /**
   * The display's density in logical points per millimetre, what
   * `pointsPerMm()` reads (default null: the OS does not know it).
   */
  pointsPerMm?: number | null
}

// -- Locators --

function describeQuery(query: Query): string {
  let parts = Object.entries(query).map(
    ([name, value]) => `${name}: ${value instanceof RegExp ? value : JSON.stringify(value)}`,
  )
  return `{ ${parts.join(", ")} }`
}

function describeNode(record: NodeRecord): string {
  if (record.text !== undefined) return `${record.kind} ${JSON.stringify(record.text)}`
  if (record.label !== undefined) return `${record.kind} labelled ${JSON.stringify(record.label)}`
  return `${record.kind} #${record.id}`
}

function field(value: string | RegExp | undefined): string | true | undefined {
  return value instanceof RegExp ? true : value
}

function holds(value: string | RegExp | undefined, actual: string | undefined): boolean {
  return !(value instanceof RegExp) || (actual !== undefined && value.test(actual))
}

// The records the query matches under `root` (null: the whole app).
function search(root: number | null, query: Query): NodeRecord[] {
  if (query === null || typeof query !== "object")
    throw new TypeError('find: the query must be an object, like { text: "Save" }')
  let names = Object.keys(query)
  let unknown = names.find((name) => name !== "text" && name !== "label" && name !== "kind")
  if (unknown !== undefined)
    throw new TypeError(
      `find: unknown query field "${unknown}"; a node is named by text, label or kind`,
    )
  if (names.length === 0)
    throw new TypeError("find: the query names nothing; give it a text, a label or a kind")
  let found = gui.find(
    root,
    { kind: query.kind, text: field(query.text), label: field(query.label) },
    FIND_LIMIT,
  )
  if (found === null) return []
  let records = JSON.parse(found) as NodeRecord[]
  if (records.length === FIND_LIMIT)
    throw new Error(`find: ${describeQuery(query)} matches ${FIND_LIMIT} nodes or more; name fewer`)
  return records.filter(
    (record) => holds(query.text, record.text) && holds(query.label, record.label),
  )
}

// What a failed find says was there instead: the texts and labels in scope.
function foundInstead(root: number | null): string {
  let texts = gui.find(root, { text: true }, FOUND_INSTEAD_MAX)
  let labels = gui.find(root, { label: true }, FOUND_INSTEAD_MAX)
  let parts: string[] = []
  let list = (json: string | null, pick: (record: NodeRecord) => string | undefined) =>
    (json === null ? [] : (JSON.parse(json) as NodeRecord[]))
      .map((record) => JSON.stringify(pick(record)))
      .join(", ")
  let shown = list(texts, (record) => record.text)
  let named = list(labels, (record) => record.label)
  if (shown !== "") parts.push(`texts there: ${shown}`)
  if (named !== "") parts.push(`labels there: ${named}`)
  return parts.length === 0 ? "nothing with a text or a label is there" : parts.join("; ")
}

// A locator over `resolve`, which answers the ids it names right now.
// `what` says how it names them, for messages; `scope` is where a failed
// find looks for what was there instead.
function locatorFields(
  resolve: () => number[],
  what: string,
  scope: () => number | null,
): PropertyDescriptorMap {
  let one = (): number => {
    let ids = resolve()
    if (ids.length === 1) return ids[0]!
    if (ids.length === 0) throw new Error(`No node matches ${what}; ${foundInstead(scope())}`)
    throw new Error(
      `${ids.length} nodes match ${what}; a locator names one node (findAll returns them all)`,
    )
  }
  let record = (): NodeRecord => {
    let id = one()
    let json = gui.node(id, 0)
    if (json === null) throw new Error(`The node ${what} named is gone`)
    return JSON.parse(json) as NodeRecord
  }
  return {
    find: { value: (query: Query) => findIn(() => one(), query) },
    findAll: {
      value: (query: Query) =>
        search(one(), query).map((found) =>
          fixed(found.id, `${describeQuery(query)} (${describeNode(found)})`),
        ),
    },
    exists: { get: () => resolve().length === 1 },
    visible: {
      get: () => {
        let ids = resolve()
        if (ids.length > 1) one()
        return ids.length === 1 && "box" in visibilityOf(ids[0]!)
      },
    },
    text: { get: () => record().text },
    box: {
      get: () => {
        let { x, y, width, height } = record()
        return { x, y, width, height }
      },
    },
    props: { get: () => record().props ?? {} },
    record: { get: record },
    outline: {
      value: (options: { props?: boolean } = {}) => {
        let text = gui.outline(one(), options.props === true)
        if (text === null) throw new Error(`The node ${what} named is gone`)
        return text
      },
    },
    pixels: { value: () => capture(one()) },
    pixel: {
      value: (x: number, y: number) => {
        let { width, height } = record()
        if (!(x >= 0 && x < width && y >= 0 && y < height))
          throw new RangeError(
            `pixel: ${x}, ${y} is outside ${what}, which is ${width} x ${height}`,
          )
        let image = capture(one())
        let column = Math.min(image.width - 1, Math.floor((x * image.width) / width))
        let row = Math.min(image.height - 1, Math.floor((y * image.height) / height))
        let at = (row * image.width + column) * RGBA
        return Array.from(image.data.subarray(at, at + RGBA))
      },
    },
  }
}

function locator(resolve: () => number[], what: string, scope: () => number | null): Locator {
  return Object.defineProperties({}, locatorFields(resolve, what, scope)) as Locator
}

// A locator for one node by id, which stays that node: gone once it is.
function fixed(id: number, what: string): Locator {
  return locator(
    () => (gui.node(id, 0) === null ? [] : [id]),
    what,
    () => null,
  )
}

// A locator for what `query` names under `root` (null: the whole app).
function findIn(root: () => number | null, query: Query): Locator {
  // Checked now, so a malformed query fails where it is written.
  search(null, query)
  return locator(() => search(root(), query).map((found) => found.id), describeQuery(query), root)
}

// -- Input --

function isLocator(target: Locator | Point): target is Locator {
  return "record" in target
}

// `gui.visibility`, parsed: the part of the node a user sees and the point
// a pointer reaches it at, the part alone where none does, or why nothing
// of it is seen.
type Visibility =
  | {
      box: { x: number; y: number; width: number; height: number }
      aim: Point
      cut: boolean
      region: "box" | "design" | "glyphs" | "stroke"
    }
  | {
      box: { x: number; y: number; width: number; height: number }
      aim: null
      cut: boolean
      by: number
    }
  | {
      hidden:
        | "unmounted"
        | "not-displayed"
        | "exiting"
        | "transparent"
        | "empty"
        | "no-glyphs"
        | "clipped"
        | "behind-eye"
      by?: number
    }

function visibilityOf(id: number): Visibility {
  return JSON.parse(gui.visibility(id)) as Visibility
}

// A node named by its id, for a message: as `describeNode` names its
// record, or by the id once it is gone.
function describeId(id: number): string {
  let json = gui.node(id, 0)
  return json === null ? `node #${id}` : describeNode(JSON.parse(json) as NodeRecord)
}

// Why a node is not visible, in words, for a gesture's error.
function hiddenReason(record: NodeRecord, hidden: Exclude<Visibility, { box: unknown }>): string {
  switch (hidden.hidden) {
    case "behind-eye":
      return "it is behind the eye of a perspective it is turned under"
    case "clipped":
      return hidden.by === (gui.path(record.id) ?? [])[0]
        ? "it is outside the window"
        : `${describeId(hidden.by!)} clips it away`
    case "not-displayed":
      return hidden.by === record.id ? "it is not displayed" : `${describeId(hidden.by!)} is not displayed`
    case "transparent":
      return hidden.by === record.id ? "it is faded out" : `${describeId(hidden.by!)} is faded out`
    case "exiting":
      return "it is on its way out"
    case "empty":
      return "its painted box has no area"
    case "no-glyphs":
      return "none of its glyphs is laid out"
    case "unmounted":
      return "it is not mounted"
  }
}

// Where a gesture on `target` lands, and that it lands on it: the center
// of the part of a node a user sees (its painted quad as its clipping
// ancestors and the window cut it, WebDriver's in-view center point; the
// centroid of that part, which lies inside it under a rotation too; for a
// span, in its glyphs), which must reach the node when it is hit tested.
// A node with no part in view, or seen only where no pointer reaches it,
// throws, saying why; nothing scrolls it into view.
function pointOf(target: Locator | Point, verb: string): Point {
  if (!isLocator(target)) return target
  let record = target.record
  let visibility = visibilityOf(record.id)
  if (!("box" in visibility))
    throw new Error(
      `${verb}: ${describeNode(record)} is not visible: ${hiddenReason(record, visibility)} (its painted box is ${record.width} x ${record.height} at ${record.x}, ${record.y})`,
    )
  if (visibility.aim === null) {
    let whose = visibility.by === record.id ? "it" : describeId(visibility.by)
    throw new Error(
      `${verb}: ${describeNode(record)} takes no pointer: its glyphs lie outside the frame ${whose} takes a pointer in`,
    )
  }
  let at = visibility.aim
  // Where the point is in the node, for the messages, from the region the
  // aim is in: the center of a box nothing cut (the record has no `aim`),
  // else the part the aim was found in.
  let [where, whereOf] =
    record.aim === undefined
      ? ["its center", "the center of"]
      : {
          glyphs: ["a point of its glyphs", "a point of the glyphs of"],
          stroke: ["a point of its stroke", "a point of the stroke of"],
          design: ["the center of its design area", "the center of the design area of"],
          box: visibility.cut
            ? ["the center of its visible part", "the center of the visible part of"]
            : ["the center of its painted shape", "the center of the painted shape of"],
        }[visibility.region]
  let hit = gui.hit(at.x, at.y)
  let landed = hit[hit.length - 1]
  if (landed === undefined)
    throw new Error(
      `${verb}: nothing takes a pointer at ${at.x}, ${at.y}, ${whereOf} ${describeNode(record)}`,
    )
  // A gesture lands on the node or throws; it never lands elsewhere
  // unsaid. Reaching the node or something inside it is reaching it.
  if (hit.includes(record.id)) return at
  // Reaching the container it sits in is reaching it in two cases only:
  // the node takes no pointer events itself (pointerEvents "none"), or the
  // container captures every pointer in its box (pointerEvents "all").
  let own = gui.path(record.id) ?? []
  if (own.includes(landed)) {
    if (gui.pointerEvents(record.id) === "none" || gui.pointerEvents(landed) === "all") return at
    // An ancestor takes the pointer at the aim, the node does not: its hit
    // shape misses that point (a path, a ring), or the node lies outside
    // the ancestor's hit box. Say what is known: the point and who took it.
    throw new Error(
      `${verb}: ${describeNode(record)} does not take the pointer at ${where} (${at.x}, ${at.y}); ${describeId(landed)}, which holds it, takes it there`,
    )
  }
  throw new Error(
    `${verb}: ${describeNode(record)} is covered at ${where} (${at.x}, ${at.y}) by ${describeId(landed)}`,
  )
}

function framesFor(ms: number): number {
  return Math.ceil((ms * frameRate()) / 1000 - FRAME_COUNT_EPSILON)
}

// -- The app --

let mounted = false

// Renders `ui` in a window (its own, unless it is one) and waits for the
// first frame; returns the window's id. `verb` names the caller in errors.
async function mountUi(ui: () => unknown, verb: string): Promise<number> {
  if (typeof ui !== "function")
    throw new TypeError(`${verb}: pass a function that returns the UI, like () => <Counter />`)
  if (mounted) throw new Error(`${verb}: this test already mounted its app; a test is one app`)
  mounted = true
  let root = 0
  render(() => {
    let content = ui() as { id: number; elementType?: string } | undefined
    if (content && content.elementType === "window") {
      root = content.id
      return content
    }
    let win = createElement("window")
    insert(win, () => content)
    root = win.id
    return win
  })
  // The app has its window (see `test`). Core draws the first frame on it two
  // microtasks after the render: this wait is one of them, the async returns
  // to the test are the others.
  await windowReady()
  return root
}

let app: TestApp = {
  async mount(ui) {
    return fixed(await mountUi(ui, "mount"), "the mounted window")
  },
  async mountFails(ui) {
    await mountUi(ui, "mountFails")
    let error = shownError()
    if (error === undefined)
      throw new Error("mountFails: the app mounted without an error; the error window is not up")
    return error instanceof Error ? error : new Error(String(error))
  },
  async load(entry) {
    if (typeof entry !== "function")
      throw new TypeError(
        'load: pass a function that imports the entry, like () => import("../src/index.tsx")',
      )
    if (mounted) throw new Error("load: this test already mounted its app; a test is one app")
    mounted = true
    await entry()
    await windowReady()
    let windows = search(null, { kind: "window" })
    if (windows.length === 0)
      throw new Error("load: the entry rendered no window; its top level has to call render()")
    return fixed(windows[0]!.id, "the app's window")
  },
  async link(target) {
    if (typeof target !== "string" || target === "")
      throw new TypeError("link: pass the link as a non-empty string")
    if (!link(target))
      throw new Error(
        `link: the app does not listen for links (no onLink handler), so ${JSON.stringify(target)} went nowhere`,
      )
    await app.frame()
  },
  requestedLinks: () => requestedLinks(),
  requestedShares: () => JSON.parse(requestedShares()) as RequestedShare[],
  requestedHaptics: () => JSON.parse(requestedHaptics()) as RequestedHaptic[],
  clipboard: () => readClipboard() as ClipboardContent | null,
  setClipboard(content) {
    if (content === null) return putClipboard(null)
    if (typeof content !== "object")
      throw new TypeError("setClipboard: pass { text }, { type, data } or null")
    if ("text" in content) {
      if (typeof content.text !== "string")
        throw new TypeError("setClipboard: text must be a string")
      return putClipboard({ text: content.text })
    }
    let { type, data } = content as { type: unknown; data: unknown }
    if (type !== "image/png" && type !== "image/bmp")
      throw new TypeError(
        `setClipboard: an image's type is "image/png" or "image/bmp", got ${JSON.stringify(type)}`,
      )
    if (!(data instanceof Uint8Array))
      throw new TypeError("setClipboard: an image's data must be a Uint8Array of its encoded bytes")
    putClipboard({ type, data })
  },
  setAvailability(name, state) {
    if (state !== "available" && state !== "unavailable" && state !== "unknown") {
      throw new TypeError(
        `setAvailability: the state is "available", "unavailable" or "unknown", got ${JSON.stringify(state)}`,
      )
    }
    putAvailability(name, state)
  },
  setPermission(name, state) {
    if (state !== "granted" && state !== "denied" && state !== "prompt") {
      throw new TypeError(
        `setPermission: the state is "granted", "denied" or "prompt", got ${JSON.stringify(state)}`,
      )
    }
    putPermission(name, state)
  },
  async camera(image) {
    let ok = image !== null && typeof image === "object" && image.data instanceof Uint8Array
    if (!ok)
      throw new TypeError(
        "camera: pass { width, height, data }, with data a Uint8Array of RGBA8 (what decodeImage returns)",
      )
    let { width, height, data } = image
    if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0)
      throw new TypeError(`camera: the size must be positive integers, got ${width} x ${height}`)
    if (data.length !== width * height * RGBA)
      throw new TypeError(
        `camera: ${width} x ${height} RGBA8 is ${width * height * RGBA} bytes, got ${data.length}`,
      )
    installCamera(width, height, data)
    await app.frame()
  },
  async microphone(clip) {
    let ok = clip !== null && typeof clip === "object" && clip.samples instanceof Float32Array
    if (!ok)
      throw new TypeError(
        "microphone: pass { sampleRate, samples }, with samples a Float32Array of mono samples",
      )
    let { sampleRate, samples } = clip
    if (!Number.isInteger(sampleRate) || sampleRate <= 0)
      throw new TypeError(
        `microphone: the sample rate must be a positive integer, got ${sampleRate}`,
      )
    installMicrophone(sampleRate, samples)
  },
  async dialog(answer) {
    let ok =
      answer !== null &&
      typeof answer === "object" &&
      ("files" in answer || "directory" in answer || "cancel" in answer)
    if (!ok)
      throw new TypeError(
        "dialog: pass { files: [path, ...] }, { directory: path } or { cancel: true }",
      )
    return JSON.parse(await answerDialog(JSON.stringify(answer))) as DialogRequest
  },
  async debug(name, args, options = {}) {
    let maxMs = options.maxMs ?? SETTLE_MAX_MS
    if (typeof maxMs !== "number" || !(maxMs >= 0) || !Number.isFinite(maxMs))
      throw new TypeError(
        `debug: maxMs must be a non-negative number of milliseconds, got ${maxMs}`,
      )
    let result = await debug(name, args === undefined ? null : JSON.stringify(args), maxMs)
    await app.frame()
    return JSON.parse(result)
  },
  gpu: (options = {}) => JSON.parse(gui.gpu(options.label ?? null, options.draw ?? null)),
  forceFullRenders(active) {
    if (active !== undefined && typeof active !== "boolean")
      throw new TypeError(`forceFullRenders: pass true, false or nothing, got ${active}`)
    return gui.forceFullRenders(active ?? null)
  },
  patchWindow(active) {
    if (active !== undefined && typeof active !== "boolean" && active !== "layer")
      throw new TypeError(`patchWindow: pass true, false, "layer" or nothing, got ${active}`)
    return gui.patchWindow(active ?? null)
  },
  windowPixels: () => readWindow(),
  stats: (options = {}) =>
    JSON.parse(queryStats(options.windowMs ?? null, options.windowFrames ?? null)),
  find: (query) => findIn(() => null, query),
  findAll: (query) =>
    search(null, query).map((found) =>
      fixed(found.id, `${describeQuery(query)} (${describeNode(found)})`),
    ),
  ref() {
    let id: number | null = null
    let ref = (node: { id: number }) => {
      id = node.id
    }
    let resolve = () => {
      if (id === null)
        throw new Error(
          "This ref names no node yet: put it on an element (ref={it}) and mount that",
        )
      return gui.node(id, 0) === null ? [] : [id]
    }
    return Object.defineProperties(
      ref,
      locatorFields(resolve, "the ref", () => null),
    ) as RefLocator
  },
  async frame(count = 1) {
    if (!Number.isInteger(count) || count < 0)
      throw new TypeError(`frame: the count must be a non-negative integer, got ${count}`)
    for (let i = 0; i < count; i++) await stepFrame()
  },
  painted(target) {
    // A locator is an object, a ref locator the ref function itself.
    let locator =
      target !== null &&
      (typeof target === "object" || typeof target === "function") &&
      "record" in target
    if (!locator) throw new TypeError("painted: give it a locator, the node whose paint to read")
    return paintFrame(target.record.id)
  },
  advance(ms) {
    if (typeof ms !== "number" || !(ms >= 0) || !Number.isFinite(ms))
      throw new TypeError(
        `advance: the time must be a non-negative number of milliseconds, got ${ms}`,
      )
    return app.frame(framesFor(ms))
  },
  get time() {
    return time()
  },
  settle(options = {}) {
    let maxMs = options.maxMs ?? SETTLE_MAX_MS
    if (typeof maxMs !== "number" || !(maxMs >= 0) || !Number.isFinite(maxMs))
      throw new TypeError(
        `settle: maxMs must be a non-negative number of milliseconds, got ${maxMs}`,
      )
    let frames = options.frames ?? true
    if (typeof frames !== "boolean")
      throw new TypeError(`settle: frames must be a boolean, got ${frames}`)
    return settle(maxMs, frames)
  },
  until(holds, options = {}) {
    if (typeof holds !== "function")
      throw new TypeError(`until: holds must be a function, got ${typeof holds}`)
    let maxMs = options.maxMs ?? SETTLE_MAX_MS
    if (typeof maxMs !== "number" || !(maxMs >= 0) || !Number.isFinite(maxMs))
      throw new TypeError(
        `until: maxMs must be a non-negative number of milliseconds, got ${maxMs}`,
      )
    return untilHolds(holds, maxMs)
  },
  tap(target, options = {}) {
    let at = pointOf(target, "tap")
    return app.input([{ type: "pointer", action: "tap", ...at, ...options }])
  },
  drag(from, to, options = {}) {
    let start = pointOf(from, "drag")
    let end = isLocator(to) ? pointOf(to, "drag") : to
    return app.input([{ type: "pointer", action: "drag", ...start, to: end, ...options }])
  },
  key(key, options = {}) {
    return app.input([{ type: "key", action: "tap", key, ...options }])
  },
  type(text) {
    return app.input([{ type: "text", text }])
  },
  back() {
    return app.input([{ type: "back" }])
  },
  async input(events) {
    let waits = inputPlan(JSON.stringify(events))
    for (let i = 0; i < waits.length; i++) {
      let [ms, frames] = waits[i]!
      await app.frame(Math.max(frames, framesFor(ms)))
      inputStep(i)
    }
    // The frame the last event lands in: the tree is current after it.
    await app.frame()
  },
}

/**
 * Registers an app test. `fn` receives the app under test and passes when
 * it returns, or when the promise it returns fulfills. Flat like the base:
 * no `describe`, no hooks; every test runs in an engine of its own, on the
 * file evaluated afresh, with app time at 0.
 */
export function test(
  name: string,
  fn: (app: TestApp) => void | Promise<void>,
  options: TestOptions = {},
): void {
  register(name, async () => {
    // The window's size reaches the engine as an event. A body that ran ahead
    // of it would read a 0 x 0 window, and an app that mounted there would
    // render at that size first; on a display the size is there from the
    // start. The run's own size comes first, then the one the test sets.
    await windowReady()
    if (options.fps !== undefined) setFrameRate(options.fps)
    if (options.touch !== undefined) setPlatformTouch(options.touch)
    if (options.pointsPerMm !== undefined) setPointsPerMm(options.pointsPerMm)
    if (options.size !== undefined || options.scale !== undefined) {
      let size = options.size
      if (size !== undefined && (!Array.isArray(size) || size.length !== 2))
        throw new TypeError("test: size is [width, height], like { size: [390, 844] }")
      setWindow(size?.[0] ?? null, size?.[1] ?? null, options.scale ?? null)
      await windowReady()
    }
    return fn(app)
  })
}
