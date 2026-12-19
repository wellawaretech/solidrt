// Region handlers over the spatial core's residency gate: the lifecycle a
// region's content goes through between the gate's enter and leave, built
// once here for every package (a 3d world's cells, a 2d sprite
// population's) and for an app streaming anything else by distance (a
// sound field, a simulation). The GATE decides which regions should exist
// (flux:spatial setRegion/createGrid: viewers, hysteresis, the paced
// enters, the weighted limits); a HANDLER here acts on its two events:
//
//   enter -> load (async data prep, abortable: a file, a decode, an
//            isolate call; skipped when the region's data was retained)
//         -> build (the creates, an iterator stepped under the frame
//            slice budget, `slice` in slice.ts; the content stays hidden)
//         -> shown (the package shows the content, hides the proxy)
//   leave -> abort a load in flight, cancel a build under way (its
//            iterator closes, so a generator's `finally` releases what it
//            made), unload (the app's own state, BEFORE the content goes,
//            so an editable world reads its cell back), teardown (the
//            package removes the content), retain the data (LRU).
//
// A load or build that throws is fail-soft: the region is "failed" and
// empty, the error on the handle and reported once; the next enter
// retries. The gate's own states (pending, stalled) show through the
// handle's `state` while the handler holds nothing. The package hooks
// (`spawn`, `shown`, `teardown`) are what a node form adds, and its
// `handle` is what every callback receives in place of the core region;
// an app with no node form passes neither.
import * as spatial from "flux:spatial"
import type { GridId, NodeId, RegionSpec, ViewKey } from "flux:spatial"
import { on } from "sol:events"
import { registerStat } from "sol:dev"
import { slice } from "./slice"
import type { Sliced } from "./slice"
import { requestFrame } from "./window"

export type RegionCell = [number, number, number]

/**
 * The scene-wide cap on resident weight (bytes: every region's measured
 * content, or its estimate until measured), null for none (default);
 * Unreal's streaming pool size. Past it the most needed pending region
 * displaces the least needed resident ones, and one nothing can make
 * room for is stalled until a view moves. flux:spatial setResidencyLimit.
 */
export function setResidencyLimit(bytes: number | null): void {
  spatial.setResidencyLimit(bytes)
  // The gate re-weighs at its next pass, which a frame's flush runs; a
  // limit write alone demands none.
  requestFrame()
}

/**
 * The region enters delivered per frame scene-wide (default 16): every
 * grid and region spends the one budget, the highest priority then the
 * nearest first. flux:spatial setResidencyBudget.
 */
export function setResidencyBudget(enters: number): void {
  if (!(Number.isInteger(enters) && enters >= 0)) throw new Error(`setResidencyBudget: enters per frame must be a non-negative integer, got ${enters}`)
  spatial.setResidencyBudget(enters)
  requestFrame()
}

/** Where a region stands: the gate's "pending" (wanted, its enter not
 * yet delivered) and "stalled" (held back by a limit until a view moves),
 * then the handler's "loading" (`load` under way), "building" (`build`
 * stepped under the slice budget), "shown" (built and showing), "failed"
 * (a load or build threw; empty until the next enter); "unwanted" while
 * no viewer wants it. */
export type RegionState = "unwanted" | "pending" | "stalled" | "loading" | "building" | "shown" | "failed"

/**
 * What a region's content is and how it comes and goes: `load` prepares
 * the data (async, abortable through the signal: a file read, a decode,
 * an isolate call - whatever the thread must not wait on; absent, `build`
 * gets `undefined`; a plain value, not a promise, queues the build at
 * once, ahead of the enter's frame's slice drain), `build` makes the
 * content from it (a generator
 * yielding between creates runs one step per slice of the frame budget;
 * a plain function runs as one step), `unload` runs on leave BEFORE the
 * content is torn down, with the data, for the app's own state.
 */
export type RegionHandler<T, R> = {
  load?: (region: R, signal: AbortSignal) => T | Promise<T>
  build: (region: R, data: T) => void | Iterator<void>
  unload?: (region: R, data: T) => void
}

/** The hooks a package's node form adds around the handler: `spawn` as
 * the enter is handled (make the region's node), `shown` when the build
 * finished (show the content, hide the proxy), `teardown` on leave after
 * `unload` (remove the content; for a grid cell, the node too). */
export type RegionHooks<R> = {
  spawn?: (region: R) => void
  shown?: (region: R) => void
  teardown?: (region: R) => void
}

/** What a region's handler, hooks and listeners receive: the package's
 * handle `R` (made by the options' `handle`), or the core region itself
 * when the caller has none (`R` left unknown). */
export type RegionHandle<T, R> = unknown extends R ? Region<T, R> : R

/** The package handle option: `handle` required with an `R`, absent
 * without one. */
type HandleOption<T, R> = unknown extends R
  ? { handle?: undefined }
  : {
      /** Make the package's handle, what every handler call, hook and
       * listener receives from then on: once as an explicit region is
       * created, as a grid cell enters (before `spawn`). */
      handle: (region: Region<T, R>) => R
    }

export type Region<T, R = unknown> = {
  /** The region's state (RegionState). */
  readonly state: RegionState
  /** The loaded data while the region holds any (from `load` on, until
   * the leave's teardown). */
  readonly data: T | undefined
  /** What the last load or build threw, while "failed". */
  readonly error: unknown
  /** The cell index of a grid region; null for an explicit one. */
  readonly cell: RegionCell | null
  /** The handle the grid form was created by; null for an explicit region. */
  readonly grid: RegionGrid<T, R> | null
  readonly label: string | undefined
  /** The core node an explicit region is attached to (attach), or null. */
  readonly node: NodeId | null
  /** Report the weight the content measures (its GPU bytes, say): what
   * the gate's limits weigh the region by from here on, in place of the
   * declared estimate. Ignored while the region is not wanted. */
  measure(weight: number): void
  /** Explicit regions: declare the region on a core node with a box (the
   * gate tests it from the next flush); the node's handler is this
   * region until `detach`. Throws for a grid region. */
  attach(node: NodeId): void
  /** Explicit regions: end the declaration; content still held leaves
   * now (unload, teardown), since the gate's own leave would arrive too
   * late to name this handler. */
  detach(): void
  /** Assignable: called after every state change, with the handle. */
  onStateChange?: (region: RegionHandle<T, R>, state: RegionState) => void
  /** Assignable: called with what a load or build threw (the region is
   * then "failed"; the error goes to the grid's listener when no
   * listener is set here, else to the console). */
  onError?: (region: RegionHandle<T, R>, error: unknown) => void
  /** @internal */
  _lifecycle: Lifecycle<T, any>
}

type RegionFields<T, R> = {
  /** Wanted within this distance of a viewer's view volume. */
  enter: number
  /** Kept until beyond this distance (at least `enter`). */
  leave: number
  /** The estimated weight the gate's limits admit the region by until
   * `measure` reports the content's (default 0: free under every limit). */
  weight?: number
  /** An integer: a higher priority enters first whatever the distance
   * and is evicted last (default 0). */
  priority?: number
  /** Keep the data of a left region so the next enter skips `load`
   * (default false). */
  retain?: boolean
  label?: string
  hooks?: RegionHooks<RegionHandle<T, R>>
}

export type RegionOptions<T, R = unknown> = RegionHandler<T, RegionHandle<T, R>> & RegionFields<T, R> & HandleOption<T, R>

/** A grid's default residency band in cells of its largest finite axis:
 * wanted within half a cell of a view, kept until one and a half cells
 * away (the 2d tile layer's band). */
const DEFAULT_ENTER_CELLS = 0.5
const DEFAULT_LEAVE_CELLS = 1.5

type RegionGridFields<T, R> = {
  /** The corner of cell [0, 0, 0]: in the world, or in the placement
   * node's space (`node`). */
  origin: [number, number, number]
  /** The cell size per axis; 0 = unbounded along that axis, not along
   * every one. */
  cell: [number, number, number]
  /** Wanted within this distance of a viewer's view volume (default
   * half the largest finite cell side). */
  enter?: number
  /** Kept until beyond this distance (at least `enter`; default one and
   * a half times the largest finite cell side, at least `enter`). */
  leave?: number
  /** An inclusive cell-index box outside which no cell exists. */
  bounds?: [number, number, number, number, number, number]
  /** A period in cells per axis (0 = none): a torus, the canonical cell
   * reported once. */
  wrap?: [number, number, number]
  /** The estimated weight of one cell until `measure` (default 1). */
  weight?: number
  /** The grid's own cap on resident weight. */
  limit?: number
  /** An integer priority among grids and regions (default 0). */
  priority?: number
  /** How many left cells' data to keep (LRU) so a re-enter skips `load`
   * (default 0). */
  retain?: number
  label?: string
  /** The world the grid lives in: the id of a root node (a 2d layer's
   * root, a 3d scene's), so only viewers scoped to it want the cells
   * (flux:spatial GridSpec.root); none, every viewer's. `start` may
   * name it instead, where it is known only then. */
  root?: NodeId
  /** The node that places the grid (flux:spatial GridSpec.node): the
   * grid lives in its space, moves with it, and lives in its world, so
   * `root` and `node` are exclusive. `start` may name it instead. */
  node?: NodeId
  hooks?: RegionHooks<RegionHandle<T, R>>
}

export type RegionGridOptions<T, R = unknown> = RegionHandler<T, RegionHandle<T, R>> & RegionGridFields<T, R> & HandleOption<T, R>

export type RegionGrid<T, R = unknown> = {
  /** Declare the grid to the gate (cells enter from the next flush);
   * `root` or `node` place it when the options did not. */
  start(place?: { root?: NodeId; node?: NodeId }): void
  /** End the grid: every held cell leaves now (unload, teardown). */
  stop(): void
  /** The gate's id while started, else null. */
  readonly grid: GridId | null
  readonly label: string | undefined
  /** The cells the handler holds (from enter to leave), fresh array. */
  cells(): RegionHandle<T, R>[]
  /** The held cell at an index, or null. */
  cellAt(i: number, j: number, k: number): RegionHandle<T, R> | null
  /** Re-cap the grid's own limit (null = none) or its estimate per cell. */
  setLimit(limit: number | null): void
  setWeight(weight: number): void
  /** Drop the retained data. */
  forget(): void
  /** Assignable: called after every cell's state change. */
  onStateChange?: (region: RegionHandle<T, R>, state: RegionState) => void
  onError?: (region: RegionHandle<T, R>, error: unknown) => void
  /** Stop and release everything. */
  dispose(): void
}

// The options as the implementation reads them: `R` erased, `handle`
// optional either way, a grid's band resolved.
type AnyRegionOptions<T> = RegionHandler<T, any> & RegionFields<T, any> & { handle?: (region: Region<T, any>) => unknown }
type AnyGridOptions<T> = RegionHandler<T, any> &
  RegionGridFields<T, any> & { enter: number; leave: number; handle?: (region: Region<T, any>) => unknown }

// A retained-data store: the last `cap` entries by key, oldest dropped.
class Retainer<T> {
  private entries = new Map<string, T>()
  constructor(private cap: number) {}
  take(key: string): { data: T } | undefined {
    if (!this.entries.has(key)) return undefined
    let data = this.entries.get(key)!
    this.entries.delete(key)
    return { data }
  }
  keep(key: string, data: T): void {
    if (this.cap <= 0) return
    this.entries.delete(key)
    this.entries.set(key, data)
    while (this.entries.size > this.cap) {
      let oldest = this.entries.keys().next().value as string
      this.entries.delete(oldest)
    }
  }
  clear(): void {
    this.entries.clear()
  }
}

// What every region form shares: the enter-to-leave machine. `H` is the
// handle every callback receives.
type Lifecycle<T, H> = {
  region: Region<T, any>
  handle: H
  handler: RegionHandler<T, H>
  hooks: RegionHooks<H> | undefined
  retainer: Retainer<T>
  key: string
  /** Bumped by every enter and leave: a settled load or build from an
   * earlier generation is dropped. */
  generation: number
  held: RegionState
  data: T | undefined
  hasData: boolean
  error: unknown
  abort: AbortController | null
  job: Sliced | null
  notify: (state: RegionState) => void
  report: (error: unknown) => void
}

// The handlers the gate's events reach: explicit regions by node, grids
// by id. One subscription, installed at the first region.
let byNode = new Map<NodeId, Lifecycle<unknown, unknown>>()
let byGrid = new Map<GridId, GridImpl<unknown, unknown>>()
let subscribed = false
type RegionEvent = { node?: NodeId; grid?: GridId; cell?: RegionCell }

function subscribe(): void {
  if (subscribed) return
  subscribed = true
  on("spatialRegionEnter", (event: RegionEvent) => {
    if (event.node !== undefined) {
      let life = byNode.get(event.node)
      if (life !== undefined) enter(life)
    } else if (event.grid !== undefined && event.cell !== undefined) byGrid.get(event.grid)?.enterCell(event.cell)
  })
  on("spatialRegionLeave", (event: RegionEvent) => {
    if (event.node !== undefined) {
      let life = byNode.get(event.node)
      if (life !== undefined) leave(life)
    } else if (event.grid !== undefined && event.cell !== undefined) byGrid.get(event.grid)?.leaveCell(event.cell)
  })
}

// The stats: regions the handlers hold by state.
let counts = { loading: 0, building: 0, shown: 0, failed: 0 }
registerStat("regionsLoading", () => counts.loading)
registerStat("regionsBuilding", () => counts.building)
registerStat("regionsShown", () => counts.shown)
registerStat("regionsFailed", () => counts.failed)

function setHeld<T, H>(life: Lifecycle<T, H>, state: RegionState): void {
  let was = life.held
  if (was in counts) counts[was as keyof typeof counts]--
  life.held = state
  if (state in counts) counts[state as keyof typeof counts]++
  life.notify(life.region.state)
}

function fail<T, H>(life: Lifecycle<T, H>, error: unknown): void {
  life.error = error
  life.abort = null
  life.job = null
  setHeld(life, "failed")
  life.report(error)
}

function enter<T, H>(life: Lifecycle<T, H>): void {
  if (life.held !== "unwanted") return
  life.generation++
  life.error = undefined
  listen(life.region.label, "spawn hook", () => life.hooks?.spawn?.(life.handle))
  let retained = life.retainer.take(life.key)
  if (retained !== undefined) {
    build(life, retained.data)
    return
  }
  if (life.handler.load === undefined) {
    build(life, undefined as T)
    return
  }
  let generation = life.generation
  let abort = new AbortController()
  life.abort = abort
  setHeld(life, "loading")
  // Called in the enter, awaited only when it returns a promise: a plain
  // value builds at once, so its build is queued ahead of the frame's
  // slice drain (the gate's events reach JS in the frame's own exec, and
  // a microtask would land after the frame).
  let loaded: T | Promise<T>
  try {
    loaded = life.handler.load(life.handle, abort.signal)
  } catch (error) {
    if (generation === life.generation) fail(life, error)
    return
  }
  if (generation !== life.generation) return
  if (!isThenable(loaded)) {
    life.abort = null
    build(life, loaded)
    return
  }
  Promise.resolve(loaded).then(
    data => {
      if (generation !== life.generation) return
      life.abort = null
      build(life, data)
    },
    error => {
      if (generation !== life.generation) return
      fail(life, error)
    },
  )
}

function isThenable<T>(value: T | Promise<T>): value is Promise<T> {
  return value !== null && (typeof value === "object" || typeof value === "function") && typeof (value as Promise<T>).then === "function"
}

function build<T, H>(life: Lifecycle<T, H>, data: T): void {
  let generation = life.generation
  life.data = data
  life.hasData = true
  setHeld(life, "building")
  let handler = life.handler
  let region = life.region
  let handle = life.handle
  // One job whatever the build returns: a plain build is one step, run
  // in the frame's slice slot in queue order like the rest.
  let steps = (function* () {
    let made = handler.build(handle, data)
    if (made !== undefined && made !== null && typeof (made as Iterator<void>).next === "function") yield* made as Iterable<void> & Iterator<void>
  })()
  // Settled inside the frame's drain, so the content shows in the frame
  // its last step ran in.
  let job = slice(steps, {
    label: region.label,
    onSettle(state, error) {
      if (generation !== life.generation) return
      if (state === "done") {
        life.job = null
        setHeld(life, "shown")
        listen(region.label, "shown hook", () => life.hooks?.shown?.(handle))
      } else if (state === "failed") fail(life, error)
    },
  })
  life.job = job
  job.done.catch(() => {})
}

function leave<T, H>(life: Lifecycle<T, H>): void {
  if (life.held === "unwanted") return
  life.generation++
  life.abort?.abort()
  life.abort = null
  life.job?.cancel()
  life.job = null
  if (life.hasData) {
    try {
      life.handler.unload?.(life.handle, life.data as T)
    } catch (error) {
      console.error("A region's unload threw" + (life.region.label !== undefined ? ` (${life.region.label})` : "") + ":", error)
    }
  }
  listen(life.region.label, "teardown hook", () => life.hooks?.teardown?.(life.handle))
  if (life.hasData) life.retainer.keep(life.key, life.data as T)
  life.data = undefined
  life.hasData = false
  setHeld(life, "unwanted")
}

/** The state the handle reports: what the handler holds, else what the
 * gate says (pending or stalled), else unwanted. */
function gateState(read: () => spatial.RegionState | null): RegionState {
  let state: spatial.RegionState | null
  try {
    state = read()
  } catch {
    return "unwanted"
  }
  return state === "pending" || state === "stalled" ? state : "unwanted"
}

// A listener's or a package hook's throw is reported, never let through:
// they run inside the gate's events and the frame's slice drain, where a
// throw would skip the rest of the transition (a leave that never
// completes holds its cell, and every later enter is ignored), the other
// listener and the frame.
function listen(label: string | undefined, name: string, call: () => void): void {
  try {
    call()
  } catch (error) {
    console.error(`A region's ${name} threw` + (label !== undefined ? ` (${label})` : "") + ":", error)
  }
}

function makeLifecycle<T>(
  opts: AnyRegionOptions<T> | AnyGridOptions<T>,
  retainer: Retainer<T>,
  key: string,
  shape: { cell: RegionCell | null; grid: GridImpl<T, unknown> | null; label: string | undefined },
  gate: () => spatial.RegionState | null,
  measure: (weight: number) => void,
  attach: (node: NodeId) => void,
  detach: (node: NodeId) => void,
): Lifecycle<T, any> {
  let life: Lifecycle<T, any> = {
    region: null!,
    handle: null,
    handler: opts,
    hooks: opts.hooks,
    retainer,
    key,
    generation: 0,
    held: "unwanted",
    data: undefined,
    hasData: false,
    error: undefined,
    abort: null,
    job: null,
    notify: () => {},
    report: () => {},
  }
  let attached: NodeId | null = null
  let region: Region<T, any> = {
    get state() {
      return life.held !== "unwanted" ? life.held : gateState(gate)
    },
    get data() {
      return life.data
    },
    get error() {
      return life.error
    },
    cell: shape.cell,
    grid: shape.grid,
    label: shape.label,
    get node() {
      return attached
    },
    measure(weight) {
      if (!(Number.isFinite(weight) && weight >= 0)) throw new Error(`measure: weight must be finite and not negative, got ${weight}`)
      if (life.held === "unwanted") return
      measure(weight)
      // The limits re-weigh at the next pass (a measure inside the
      // frame's drain meets this frame's; one made later needs a frame).
      requestFrame()
    },
    attach(node) {
      if (shape.cell !== null) throw new Error("attach: a grid cell is bound by its grid")
      if (attached === node) return
      if (attached !== null) region.detach()
      attached = node
      attach(node)
    },
    detach() {
      if (attached === null) return
      leave(life)
      let node = attached
      attached = null
      detach(node)
    },
    onStateChange: undefined,
    onError: undefined,
    _lifecycle: life,
  }
  life.region = region
  life.handle = opts.handle !== undefined ? opts.handle(region) : region
  life.notify = s => {
    listen(shape.label, "onStateChange", () => region.onStateChange?.(life.handle, s))
    listen(shape.label, "onStateChange", () => shape.grid?.onStateChange?.(life.handle, s))
  }
  // The error goes to the region's listener, else its grid's, else the
  // console - resolved at the failure, so a listener set later counts.
  life.report = e => {
    let listener = region.onError ?? shape.grid?.onError
    if (listener !== undefined) listen(shape.label, "onError", () => listener(life.handle, e))
    else console.error("A region's load or build failed" + (region.label !== undefined ? ` (${region.label})` : "") + ":", e)
  }
  return life
}

/**
 * An explicit region handler: the lifecycle above for a region the gate
 * tests as one bounded core node (`attach` declares it with the node's
 * box, `detach` ends it). The 3d package's createRegion wraps this with
 * a group node; an app streaming non-scene content by distance uses it
 * directly over a bounded node of its own. Its data is kept between
 * visits under `retain`.
 */
export function createRegion<T = undefined, R = unknown>(options: RegionOptions<T, R>): Region<T, R> {
  let opts = options as AnyRegionOptions<T>
  checkMargins(opts, "createRegion")
  let spec: RegionSpec = { enter: opts.enter, leave: opts.leave, weight: opts.weight, priority: opts.priority }
  let life: Lifecycle<T, any> = makeLifecycle<T>(
    opts,
    new Retainer<T>(opts.retain === true ? 1 : 0),
    "region",
    { cell: null, grid: null, label: opts.label },
    (): spatial.RegionState | null => (life.region.node === null ? null : spatial.regionState(life.region.node)),
    (weight: number): void => {
      if (life.region.node !== null) spatial.setRegionWeight(life.region.node, weight)
    },
    node => {
      subscribe()
      spatial.setRegion(node, spec)
      byNode.set(node, life as Lifecycle<unknown, unknown>)
      // The declaration asks for the flush that first tests it.
      requestFrame()
    },
    node => {
      byNode.delete(node)
      try {
        spatial.setRegion(node, null)
      } catch {
        // The node went with its scene before the detach: the gate ended
        // the region with it.
      }
    },
  )
  return life.region
}

function checkMargins(opts: { enter: number; leave: number; weight?: number; priority?: number }, api: string): void {
  if (!(Number.isFinite(opts.enter) && opts.enter >= 0)) throw new Error(`${api}: enter must be a finite distance >= 0, got ${opts.enter}`)
  if (!(Number.isFinite(opts.leave) && opts.leave >= opts.enter)) throw new Error(`${api}: leave must be a finite distance >= enter, got ${opts.leave}`)
  if (opts.weight !== undefined && !(Number.isFinite(opts.weight) && opts.weight >= 0)) throw new Error(`${api}: weight must be finite and not negative, got ${opts.weight}`)
  if (opts.priority !== undefined && !Number.isInteger(opts.priority)) throw new Error(`${api}: priority must be an integer, got ${opts.priority}`)
}

class GridImpl<T, R> implements RegionGrid<T, R> {
  grid: GridId | null = null
  label: string | undefined
  onStateChange?: (region: RegionHandle<T, R>, state: RegionState) => void
  onError?: (region: RegionHandle<T, R>, error: unknown) => void
  private held = new Map<string, Lifecycle<T, any>>()
  private retainer: Retainer<T>
  private disposed = false
  constructor(private opts: AnyGridOptions<T>) {
    this.label = opts.label
    this.retainer = new Retainer<T>(opts.retain ?? 0)
  }

  start(place?: { root?: NodeId; node?: NodeId }): void {
    if (this.disposed) throw new Error("start: the grid was disposed")
    if (this.grid !== null) return
    subscribe()
    let o = this.opts
    this.grid = spatial.createGrid({
      root: place?.root ?? o.root,
      node: place?.node ?? o.node,
      origin: o.origin,
      cell: o.cell,
      enter: o.enter,
      leave: o.leave,
      bounds: o.bounds,
      wrap: o.wrap,
      weight: o.weight,
      limit: o.limit,
      priority: o.priority,
      label: o.label,
    })
    byGrid.set(this.grid, this as GridImpl<unknown, unknown>)
    requestFrame()
  }

  stop(): void {
    if (this.grid === null) return
    for (let life of [...this.held.values()]) this.leaveLife(life)
    byGrid.delete(this.grid)
    try {
      spatial.destroyGrid(this.grid)
    } catch {
      // The placement node went before the stop: the gate ended the grid
      // with it.
    }
    this.grid = null
  }

  cells(): RegionHandle<T, R>[] {
    return [...this.held.values()].map(l => l.handle)
  }

  cellAt(i: number, j: number, k: number): RegionHandle<T, R> | null {
    return this.held.get(cellKey([i, j, k]))?.handle ?? null
  }

  setLimit(limit: number | null): void {
    this.opts = { ...this.opts, limit: limit ?? undefined }
    if (this.grid !== null) {
      spatial.setGridLimit(this.grid, limit)
      // The gate re-weighs at its next pass: a stalled cell the new
      // limit admits enters there, so the pass needs its frame.
      requestFrame()
    }
  }

  setWeight(weight: number): void {
    if (!(Number.isFinite(weight) && weight >= 0)) throw new Error(`setWeight: weight must be finite and not negative, got ${weight}`)
    this.opts = { ...this.opts, weight }
    if (this.grid !== null) {
      spatial.setGridWeight(this.grid, weight)
      requestFrame()
    }
  }

  forget(): void {
    this.retainer.clear()
  }

  dispose(): void {
    if (this.disposed) return
    this.stop()
    this.retainer.clear()
    this.disposed = true
  }

  enterCell(cell: RegionCell): void {
    let key = cellKey(cell)
    if (this.held.has(key)) return
    let grid = this.grid
    if (grid === null) return
    let life = makeLifecycle<T>(
      this.opts,
      this.retainer,
      key,
      { cell, grid: this as GridImpl<T, unknown>, label: this.opts.label },
      () => (this.grid === null ? null : spatial.cellState(this.grid, cell)),
      weight => {
        if (this.grid !== null) spatial.setCellWeight(this.grid, cell, weight)
      },
      () => {
        throw new Error("attach: a grid cell is bound by its grid")
      },
      () => {},
    )
    this.held.set(key, life)
    enter(life)
  }

  leaveCell(cell: RegionCell): void {
    let life = this.held.get(cellKey(cell))
    if (life !== undefined) this.leaveLife(life)
  }

  private leaveLife(life: Lifecycle<T, unknown>): void {
    leave(life)
    this.held.delete(life.key)
  }
}

function cellKey(cell: RegionCell): string {
  return cell[0] + "," + cell[1] + "," + cell[2]
}

/**
 * A grid of region handlers: the lifecycle above for every cell the gate
 * wants (flux:spatial createGrid), one handle per held cell from its
 * enter to its leave, `cell` carrying the index. `start` declares the
 * grid, `stop` ends it (every held cell leaves). The 2d and 3d packages'
 * createRegionGrid wrap this with a group node per cell, placing the
 * grid by their grid node.
 */
export function createRegionGrid<T = undefined, R = unknown>(options: RegionGridOptions<T, R>): RegionGrid<T, R> {
  let opts = options as AnyRegionOptions<T> & RegionGridFields<T, any>
  let cell = opts.cell
  if (cell.length !== 3 || cell.some(v => !(Number.isFinite(v) && v >= 0))) throw new Error(`createRegionGrid: cell must be 3 sizes, finite and not negative (0 = unbounded), got ${cell.join(" x ")}`)
  if (cell.every(v => v === 0)) throw new Error("createRegionGrid: a cell unbounded on every axis is one cell, not a grid")
  if (opts.origin.length !== 3 || opts.origin.some(v => !Number.isFinite(v))) throw new Error(`createRegionGrid: origin must be 3 finite coordinates, got ${opts.origin.join(", ")}`)
  if (opts.bounds !== undefined && (opts.bounds.length !== 6 || opts.bounds.some(v => !Number.isInteger(v)))) {
    throw new Error("createRegionGrid: bounds must be the integer cell-index box [minI, minJ, minK, maxI, maxJ, maxK]")
  }
  if (opts.root !== undefined && opts.node !== undefined) throw new Error("createRegionGrid: a grid placed by a node lives in the node's world; pass root or node, not both")
  let largest = Math.max(cell[0], cell[1], cell[2])
  let enter = opts.enter ?? DEFAULT_ENTER_CELLS * largest
  let leave = opts.leave ?? Math.max(enter, DEFAULT_LEAVE_CELLS * largest)
  let resolved: AnyGridOptions<T> = { ...opts, enter, leave }
  checkMargins(resolved, "createRegionGrid")
  if (opts.retain !== undefined && !(Number.isInteger(opts.retain) && opts.retain >= 0)) throw new Error(`createRegionGrid: retain must be a count >= 0, got ${opts.retain}`)
  return new GridImpl<T, R>(resolved)
}

/**
 * A streaming source beyond the cameras (Unreal's streaming source
 * component): a point with a radius that wants the regions around it -
 * the world ahead of a fast vehicle, a teleport destination loaded before
 * the cut, a server-side player, a cut-scene's look-ahead. A viewer to
 * the gate (a cube view of the radius around the point, which a planar
 * 2d grid meets as a square) and nothing to the renderer. Move it with
 * `setPosition`; `dispose` withdraws it. The 3d package exports this as
 * is; the 2d package's form takes a point in its plane.
 */
export type StreamingSource = {
  setPosition(position: [number, number, number]): void
  setRadius(radius: number): void
  readonly position: [number, number, number]
  readonly radius: number
  dispose(): void
}

/**
 * `root` scopes the source to a world (the id of a root node: a 2d
 * layer's root, a 3d scene's) as the gate scopes any viewer; absent, it
 * wants every world's regions. The packages' forms take the layer or
 * scene and pass its root.
 */
export function createStreamingSource(opts: { position: [number, number, number]; radius: number; root?: NodeId }): StreamingSource {
  let key: ViewKey | null = spatial.allocViewKey()
  let position: [number, number, number] = [opts.position[0], opts.position[1], opts.position[2]]
  let radius = opts.radius
  if (position.some(v => !Number.isFinite(v))) throw new Error("createStreamingSource: position must be finite, got " + position.join(", "))
  if (!(Number.isFinite(radius) && radius > 0)) throw new Error("createStreamingSource: radius must be a positive distance, got " + radius)
  // The view: a translation to the point; the projection: the symmetric
  // orthographic box of the radius about it (both column-major, the
  // core's layout). Only the translation and the three scales change.
  // The point is the viewer's render origin too: the core then tests
  // regions against a box around zero, exact at any distance.
  let view = new Float64Array(16)
  let proj = new Float64Array(16)
  let origin = new Float64Array(3)
  view[0] = view[5] = view[10] = view[15] = 1
  proj[15] = 1
  let push = () => {
    if (key === null) return
    view[12] = -position[0]
    view[13] = -position[1]
    view[14] = -position[2]
    origin.set(position)
    let scale = 1 / radius
    proj[0] = scale
    proj[5] = scale
    proj[10] = -scale
    spatial.setView(key, view, proj, opts.root, origin)
    // A viewer push alone demands no frame (a camera's params write
    // does): ask for the flush that tests the regions against it.
    requestFrame()
  }
  push()
  return {
    setPosition(p) {
      if (!(Number.isFinite(p[0]) && Number.isFinite(p[1]) && Number.isFinite(p[2]))) throw new Error("setPosition: position must be finite, got " + p.join(", "))
      position[0] = p[0]
      position[1] = p[1]
      position[2] = p[2]
      push()
    },
    setRadius(r) {
      if (!(Number.isFinite(r) && r > 0)) throw new Error("setRadius: radius must be a positive distance, got " + r)
      radius = r
      push()
    },
    get position() {
      return position
    },
    get radius() {
      return radius
    },
    dispose() {
      if (key === null) return
      spatial.setView(key, null)
      key = null
      requestFrame()
    },
  }
}
