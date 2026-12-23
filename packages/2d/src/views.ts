// A layer's views: every rendering of a layer's world is a view - one
// draw target with a camera and a viewport of its own - and a layer has
// no output but its views (Unity's scene renders only through Cameras,
// Godot's World2D only through Viewports; @solidrt/3d's scene.createView
// one dimension down). The window-filling main view, the minimap, the
// radar strip, the zoomed inset, two split-screen panes: all the same
// object, on every layer kind.
//
// The VIEW SHELL (createViewShell) is what the kinds share: the target,
// its size and oversample, the camera and its params write, projection,
// and the pointer dispatch with the view as the root of the walk. What
// a view DRAWS is the kind's: a sprite or record layer draws ONE entry
// over the layer's pipeline and instance buffers per view (createViews
// below: every entry declares the layer's order and culling, and the core
// builds each view's draw list on its own; the layer fans buffer swaps,
// the instance count and the tint out to every view), while a tile layer draws one
// entry per resident chunk image (tiles.ts). The camera and the viewport
// are each view's own params, so a view costs no per-frame JS beyond its
// camera writes. Pointer events run the layer's dispatch (dispatch.ts)
// with the view's camera undone over the layer's pick, the view as the
// root of the walk: a sprite under a minimap gets its ordinary handlers,
// and the view's listeners are the last stop.
//
// Every view of a layer with a world is a SPATIAL VIEW: the shell pushes
// its camera over its viewport as an orthographic view (viewMatrices) as
// its own target's view (flux:spatial setView under the view's texture
// id) on creation and on every camera or size write, scoped to the
// layer's world (its root node, so a 3d scene's cells and another layer's
// are never wanted by it), and withdraws it at dispose. That one view is
// what the residency gate tests regions against - a region grid over a
// sprite layer (region.ts) and a tile layer's chunks (tiles.ts) are
// wanted by whatever shows that world, the main view, a minimap, a
// split-screen pane, with no viewer bookkeeping in the layer kinds - and
// what a culled layer's cells are tested against. The record layer has
// no regions; its views push none unless the layer culls.
//
// A layer created with `cull` (layer.ts, records.ts) culls its records
// in the core: every view's entry declares the cells, and the core draws
// each view from a draw list of the records its camera meets, in the
// layer's order. Each view's entry is a draw sink of the layer's FRAME node - the node at the
// layer's render origin, whose model frame the records are in - with the
// cull feed on, so the core writes the entry its model-to-clip matrix on
// every camera move and re-culls; this module computes nothing per move.
// The sink's count is the instance count (setDrawCount fans it out), and
// the view's size is the entry's viewport, the pixels a screen-size
// floor's reach is measured in.
//
// The same viewer is what a POSITIONAL SOUND is heard from: `listener()`
// makes the view's flux:audio listener over its key, so a sound placed at
// a sprite's node (core's `emitter` option with `{ node: sprite.node }`)
// pans and fades as the camera moves, with no per-frame JS. The record
// layer's sprites have no nodes, so its views have no listener.
import { addDraw, createDrawTarget, destroyTexture, removeDraw, setDrawBuffers, setDrawParams, setDrawRange, setTargetParams, setTargetSize } from "@solidrt/core/gpu"
import type { BufferId, DrawId, InstanceCells, InstanceOrder, RenderPipelineId, ShaderParams, TextureBindings, TextureId } from "@solidrt/core/gpu"
import { applyCamera, cameraParams, checkCamera, defaultCamera, projectCamera, unprojectCamera, viewMatrices } from "./camera.ts"
import { originCell, requestFrame, snapOrigin } from "@solidrt/core"
import { createListener } from "flux:audio"
import type { Listener, ListenerOptions } from "@solidrt/core/audio"
import * as spatial from "flux:spatial"
import type { NodeId } from "flux:spatial"
import type { CameraState, CameraUpdate } from "./camera.ts"
import { spriteDispatch } from "./dispatch.ts"
import type { PointerFeed } from "@solidrt/core"
import type { LayerPointerListener, Sprite, LayerHandlers } from "./layer.ts"
import { scaledSize } from "./oversample-math.ts"
import { checkOversample, thrashSentinel, unevenSentinel } from "./oversample.ts"

// The sprite layer's render origin cell, in SCREEN pixels of the primary
// view (world pixels = this over the zoom): how far that view's camera
// may stray from the origin before the pose records restage and every
// view's camera re-bases. The f32 records' error grows with that
// distance; 2^16 keeps it under a few hundredths of a screen pixel, and
// a camera crossing a cell (tens of thousands of pixels) is rare.
const ORIGIN_CELL_SCREEN_PX = 65536

// The frame node's transform scratch (x, y, z, rotation quaternion,
// scale): a translation to the render origin.
const FRAME_TRANSFORM = new Float64Array([0, 0, 0, 0, 0, 0, 1, 1, 1, 1])

export type ViewOptions = {
  /** View pixels: the viewport its camera maps the world onto. */
  width: number
  height: number
  /** The camera to start from (a setCamera update); default the identity. */
  camera?: CameraUpdate
  /** Target texels per view pixel, a positive number (see
   * ViewHandle.setOversample); default 1. */
  oversample?: number
  clearColor?: [number, number, number, number]
  label?: string
}

/**
 * A view of a layer (LayerBase.createView, TileLayer.createView): the
 * viewport contract - texture, size, oversample, camera and pointer
 * dispatch - over the layer's world, with a camera of its own. The
 * sprites are the layer's: add, write and pick through the layer, tint
 * through the layer (every view follows it); a tile view hits no sprite,
 * so its `pick` is empty and its listeners see every event over the
 * world. `dispose` is idempotent; views also die with their layer.
 */
export type ViewHandle = {
  /** The view's output: an ordinary texture id (`<texture src>`). */
  texture: TextureId
  /** Element handlers wiring the view's pointer events (sprites, groups
   * and the root listeners); see handlersFor. */
  handlers: LayerHandlers
  /** View pixels, as created or last set by setSize (a fresh object per
   * call) - @solidrt/3d's view.size(), what a camera control reads. */
  size(): { width: number; height: number }
  setSize(width: number, height: number): void
  /**
   * Listen at the root of the event walk. Every down, move, up, wheel and
   * tap arrives here after the hit sprite and its enclosing groups
   * (`sprite` set) or as the walk's only stop over empty space (`sprite`
   * null), unless a handler stopped it on the way. Listeners run in
   * registration order and all of them run - the root is the last stop,
   * there is nothing left to claim. Returns the remover. The app's own
   * root handling (deselect on a miss, a marquee) and controls
   * (createCamera2d's attach) meet here, which is why the root is a list
   * where a sprite has plain fields.
   */
  listen(listener: LayerPointerListener): () => void
  /** Target texels per view pixel; see setOversample. */
  readonly oversample: number
  /**
   * Re-render at `n` target texels per view pixel (positive number; the
   * target is the view size times `n`, rounded): the target resizes in
   * place at its stable id; view pixels, records, camera and picking are
   * untouched. Pick `n` as the device pixels one view pixel covers on
   * screen (display scale times any designSize fit or layout scaling),
   * rounded up to a step, which the components do in onLayout
   * (fitOversample): an eighth matches every common display, and pixel
   * art over a nearest atlas wants a whole number, so each atlas texel
   * stays a square block.
   */
  setOversample(n: number): void
  setCamera(update: CameraUpdate): void
  /** The camera as last set (a fresh object per call, every field
   * present): the argument for projectCamera/unprojectCamera -
   * @solidrt/3d's scene.camera(). */
  camera(): CameraState
  /** World (layer) pixels -> view pixels under the current camera:
   * projectCamera over camera(). */
  project(x: number, y: number): [number, number]
  /** View pixels -> world (layer) pixels, the inverse: what pointer
   * dispatch applies to every event. */
  unproject(x: number, y: number): [number, number]
  /** The layer's pick through this view: the view pixel unprojected, the
   * sprites' screen-size floors measured at this camera's zoom - what
   * the pointer walk hits. Empty on a tile view. */
  pick(x: number, y: number): Sprite[]
  /**
   * handlers for a leaf whose LAYOUT size differs from the view size
   * (events scale by view/layout; a leaf laid out AT view size just uses
   * `handlers`). `layout` is read per event, so a resize-reactive layout
   * just works - @solidrt/3d's handlersFor, one dimension down.
   */
  handlersFor(layout: () => { width: number; height: number }): LayerHandlers
  /**
   * The view's audio listener (flux:audio), made on the first call over
   * the view's camera: what a positional sound on one of the layer's
   * sprites is heard from (core's `emitter` option with `{ node:
   * sprite.node, listener: view.listener() }`). `options` apply to the
   * creation (layer units are PIXELS, so give `speedOfSound` in pixels per
   * second, or `doppler: 0` on the emitters); later calls return the same
   * listener. Destroyed with the view. Throws on a record layer's view
   * (its sprites have no nodes to place sound on).
   */
  listener(options?: ListenerOptions): Listener
  dispose(): void
}

/** What a layer kind hands the view shell: how its target is made and
 * how its camera is spelled, plus the hooks the kind acts on. */
export type ViewShellDeps = {
  label: string
  /** The layer's pick, `zoom` the camera zoom its floors are measured at. */
  pick: (x: number, y: number, zoom: number) => Sprite[]
  /** The shared params the kind's vertex stage reads for a camera:
   * cameraParams for the sprite stage, the tile stage's own split. */
  cameraParams: (camera: CameraState) => ShaderParams
  /** Create the view's draw target of `width` x `height` TEXELS seeded
   * with `params` (the viewport, the camera, the kind's own). */
  createTarget: (width: number, height: number, params: ShaderParams, opts: { clearColor: [number, number, number, number]; label: string }) => TextureId
  /** The world the view is a spatial view of: the layer's root node,
   * which scopes the residency gate to the layer's own regions
   * (flux:spatial setView `root`); null for a layer with no world (a
   * record layer without cull), whose views push no view. */
  root: NodeId | null
  /** The render origin the view's spatial view is relative to, in layer
   * pixels: the layer's, where its records are (views.ts); absent = the
   * camera point itself. */
  origin?: () => [number, number]
  /** Whether the layer's sprites are nodes a positional sound can sit
   * on (the view's listener); default true. */
  placesSound?: boolean
  /** With the function that re-pushes the view's spatial view, once at
   * creation: what a moved render origin calls. */
  viewer?: (push: () => void) => void
  /** With every oversample the view takes, at creation and on each
   * change (the sprite and record layers' uneven-blocks check). */
  oversampled?: (n: number) => void
  /** After the camera, the size or the oversample changed (the tile
   * layer takes its density wish here). */
  changed?: (view: ViewHandle) => void
  /** Before the view's target is destroyed. */
  disposing?: (view: ViewHandle) => void
}

/**
 * The view shell: a draw target with a camera, a viewport and the
 * pointer dispatch, the ViewHandle every layer kind returns. The kind
 * adds its entries to `view.texture` after this returns.
 */
export function createViewShell(opts: ViewOptions, deps: ViewShellDeps): ViewHandle {
  let width = opts.width
  let height = opts.height
  if (!(Number.isInteger(width) && width > 0 && Number.isInteger(height) && height > 0)) {
    throw new Error(`createView: width and height must be positive integers, got ${width} x ${height}`)
  }
  let oversample = opts.oversample ?? 1
  checkOversample("createView", oversample, width, height)
  deps.oversampled?.(oversample)
  let label = opts.label ?? `${deps.label}-view`
  let cam = defaultCamera()
  if (opts.camera) {
    checkCamera(opts.camera)
    applyCamera(cam, opts.camera)
  }
  let texture = deps.createTarget(scaledSize(width, oversample), scaledSize(height, oversample), { uViewport: [width, height], ...deps.cameraParams(cam) }, { clearColor: opts.clearColor ?? [0, 0, 0, 0], label })
  let thrash = thrashSentinel(`view "${label}"`)
  let disposed = false
  let listeners = new Set<LayerPointerListener>()
  // The view's spatial view: the camera over the viewport, pushed
  // whenever either changes, scoped to the layer's world, under the
  // view's own texture id. The target's params write demands the frame
  // whose flush reads it; the first push, before any entry, asks for it
  // itself.
  let viewer: TextureId | null = deps.root === null ? null : texture
  let listener: Listener | null = null
  let gateView = new Float64Array(16)
  let gateProj = new Float64Array(16)
  // The view's render origin: the layer's (deps.origin), else the camera
  // point itself, so the gate tests regions against a box around zero at
  // any distance. The view is the world's; the core relativizes it.
  let gateOrigin = new Float64Array(3)
  let pushViewer = () => {
    if (viewer === null) return
    let [ox, oy] = deps.origin?.() ?? [cam.x, cam.y]
    viewMatrices(cam, width, height, gateView, gateProj)
    gateOrigin[0] = ox
    gateOrigin[1] = oy
    spatial.setView(viewer, gateView, gateProj, deps.root!, gateOrigin)
  }
  pushViewer()
  deps.viewer?.(pushViewer)
  if (viewer !== null) requestFrame()
  let view: ViewHandle = {
    texture,
    handlers: undefined as unknown as LayerHandlers,
    size: () => ({ width, height }),
    setSize(w, h) {
      if (disposed || (w === width && h === height)) return
      checkOversample("setSize", oversample, w, h)
      width = w
      height = h
      setTargetSize(texture, scaledSize(w, oversample), scaledSize(h, oversample))
      setTargetParams(texture, { uViewport: [w, h] })
      pushViewer()
      deps.changed?.(view)
    },
    listen(listener) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    get oversample() {
      return oversample
    },
    setOversample(n) {
      if (disposed || n === oversample) return
      checkOversample("setOversample", n, width, height)
      thrash()
      deps.oversampled?.(n)
      oversample = n
      setTargetSize(texture, scaledSize(width, n), scaledSize(height, n))
      deps.changed?.(view)
    },
    setCamera(update) {
      if (disposed) return
      checkCamera(update)
      applyCamera(cam, update)
      setTargetParams(texture, deps.cameraParams(cam))
      pushViewer()
      deps.changed?.(view)
    },
    camera() {
      return { ...cam }
    },
    project(x, y) {
      return projectCamera(cam, x, y)
    },
    unproject(x, y) {
      return unprojectCamera(cam, x, y)
    },
    pick(x, y) {
      let [wx, wy] = unprojectCamera(cam, x, y)
      return deps.pick(wx, wy, cam.zoom)
    },
    handlersFor(layout) {
      return dispatch.handlersFor(layout)
    },
    listener(options) {
      if (viewer === null || deps.placesSound === false) {
        throw new Error("view.listener: a record layer's sprites have no nodes to place sound on; positional sound needs a sprite layer")
      }
      if (listener === null) listener = createListener({ view: viewer }, options)
      return listener
    },
    dispose() {
      if (disposed) return
      disposed = true
      dispatch.dispose()
      listeners.clear()
      if (listener !== null) {
        listener.destroy()
        listener = null
      }
      // The viewer goes first: what it alone wanted leaves with it.
      if (viewer !== null) {
        spatial.setView(viewer, null)
        requestFrame()
      }
      deps.disposing?.(view)
      // The entries die with their target.
      destroyTexture(texture)
    },
  }
  let dispatch = spriteDispatch({
    size: () => [width, height],
    camera: () => cam,
    pick: deps.pick,
    root: view,
    listeners,
  })
  view.handlers = dispatch.handlersFor(null)
  return view
}

// What a sprite or record layer hands its views: the pipeline and corner
// buffer every entry draws with, the atlases, the order every entry declares,
// and live reads of the state the layer fans out.
export type ViewDeps = {
  label: string
  pipeline: RenderPipelineId
  /** The per-vertex corner buffer and the vertices one instance draws
   * from it (SpritePipeline: the unit quad's 4, a hull layer's mesh
   * strip's 8). */
  corners: BufferId
  vertexCount: number
  /** The sampler bindings every view binds: the layer's atlases by
   * sampler index (the pipeline was compiled for exactly those) and the
   * material's own textures. */
  textures: TextureBindings
  /** The layer's current instance buffers, in the pipeline's layout order
   * after the corners (the pose and sprite pair on the node layer, the one
   * record buffer on records, the material's style buffers after them). */
  buffers: () => BufferId[]
  /** The instance count as last published. */
  count: () => number
  tint: () => [number, number, number, number]
  /** The params every view seeds beyond the viewport, the camera and
   * the tint: the material's, with the layer's own over them. */
  params: () => ShaderParams
  /** The layer's pick, `zoom` the camera zoom its floors are measured at. */
  pick: (x: number, y: number, zoom: number) => Sprite[]
  /** The layer's key order (`orderBy`) and cells, declared by every
   * view's entry. */
  order?: ViewOrder
  /** Whether any of the layer's atlases samples nearest (hasNearestAtlas):
   * its views then warn once at a fractional oversample. */
  nearest: boolean
  /** The layer's root node, the world its views are spatial views of
   * (see ViewShellDeps.root); null for a layer with no regions, whose
   * views push a view only under `cull` (scoped to the frame node). */
  root: NodeId | null
  /** Whether the layer culls (`order` carries its cells): every view's
   * entry is then fed its view (see the module comment). */
  culls: boolean
  /** The layer's pose buffer, whose core-written records the render
   * origin re-bases (flux:spatial setInstanceOrigin); absent for a layer
   * whose records are its own (the record layer, world f32 as written),
   * which keeps the origin at zero. */
  pose?: () => BufferId
}

/** What draws in place of one sprite of the layer, in every view (a
 * skeleton, skeleton.ts): a draw of its own pipeline, vertices and
 * indices that the core puts at the sprite's place in each view's order
 * (flux:gpu addDraw's `standIn`), on the sprite's records. */
export type StandInSpec = {
  pipeline: RenderPipelineId
  vertices: BufferId
  indices: BufferId
  indexCount: number
  params: ShaderParams
  textures: TextureBindings
  /** The sprite's slot: the record it draws in place of. */
  record: number
  label: string
}

/** A stand-in in every view of the layer, present and later. */
export type StandInHandle = {
  setIndexCount(count: number): void
  setParams(params: ShaderParams): void
  dispose(): void
}

/** The layer side of its views: create, and fan out what changes. */
export type Views = {
  /** Draw `spec` in place of its record in every view, and in every view
   * made later; dispose takes it out of all of them. */
  addStandIn(spec: StandInSpec): StandInHandle
  create(opts: ViewOptions): ViewHandle
  /** The layer swapped its instance buffers (growth): every entry
   * follows. */
  setBuffers(instanceBuffers: BufferId[]): void
  setCount(count: number): void
  setTint(tint: [number, number, number, number]): void
  /** The layer's params changed: every view's target takes the write. */
  setParams(params: ShaderParams): void
  dispose(): void
}

// A view, its entry, the re-push of its spatial view, (cull) the view size
// its entry's viewport was last given, and its stand-ins' entries.
type ViewRecord = { view: ViewHandle; entry: DrawId; push: () => void; width: number; height: number; standIns: Map<StandInSpec, DrawId> }

/** A layer's order, as the entry declaring it takes it: the key
 * (`instanceOrder`) and the cells beside it. */
export type ViewOrder = { instanceOrder?: InstanceOrder; cells?: InstanceCells }

/** The sprite and record layers' views: one entry over the layer's
 * instance buffers per view, each declaring the layer's order. */
export function createViews(deps: ViewDeps): Views {
  let views = new Set<ViewRecord>()
  // One uneven-blocks warning per layer, whichever view trips it.
  let uneven = deps.nearest ? unevenSentinel(`layer "${deps.label}"`) : undefined
  // The layer's render origin: the point its pose records and every
  // view's uCamera are relative to, so a population a million pixels out
  // keeps sub-pixel records (the arena holds the world in f64; the
  // buffer is f32). Snapped from the PRIMARY view's camera - the first
  // live one - on a power-of-two cell of
  // ORIGIN_CELL_SCREEN_PX of its pixels; the other views subtract the
  // same point, exact while they stay within f32 reach of it (about
  // 10^5 px at sub-pixel precision; views further apart than that over
  // one layer want layers of their own). A re-snap restages the records
  // (one coalesced write) and rewrites every view's camera params.
  let origin: [number, number] = [0, 0]
  let originArray = new Float64Array(3)
  // The frame node of a culled layer: at the render origin, so its model
  // frame is the records' and the matrix the core feeds each view's entry
  // maps them; null without culling.
  let frame: NodeId | null = null
  let placeFrame = () => {
    FRAME_TRANSFORM[0] = origin[0]
    FRAME_TRANSFORM[1] = origin[1]
    if (frame === null) frame = spatial.createNode(FRAME_TRANSFORM, true)
    else spatial.setTransform(frame, FRAME_TRANSFORM)
  }
  if (deps.culls) placeFrame()
  let primary = (): ViewRecord | null => views.values().next().value ?? null
  let paramsFor = (record: ViewRecord, cam: CameraState): ShaderParams => {
    let isPrimary = views.size === 0 || primary() === record
    if (deps.pose !== undefined && isPrimary && snapOrigin(origin, [cam.x, cam.y], originCell(1 / cam.zoom, ORIGIN_CELL_SCREEN_PX))) {
      originArray[0] = origin[0]
      originArray[1] = origin[1]
      spatial.setInstanceOrigin(deps.pose(), originArray)
      if (frame !== null) placeFrame()
      // Every other view re-bases: its camera params and its spatial view
      // (the primary's own push follows its camera write).
      for (let v of views) {
        if (v === record) continue
        setTargetParams(v.view.texture, cameraParams(v.view.camera(), origin))
        v.push()
      }
    }
    return cameraParams(cam, origin)
  }
  let entryFor = (view: ViewHandle): DrawId => {
    let entry = addDraw(view.texture, deps.pipeline, null, {
      buffers: [deps.corners, ...deps.buffers()],
      vertexCount: deps.vertexCount,
      ...deps.order,
      instanceCount: deps.count(),
    })
    if (frame !== null) {
      // The entry's view feeds from the frame node's sink; its screen
      // reach is measured in view pixels.
      spatial.bindDraw(frame, view.texture, entry, { params: false, count: deps.count(), viewFeed: "cull" })
      setViewport(view, entry)
    }
    return entry
  }
  // The stand-ins every view draws (addStandIn), and how one enters a view.
  let standIns = new Set<StandInSpec>()
  let addStandInTo = (record: ViewRecord, spec: StandInSpec) => {
    let entry = addDraw(record.view.texture, spec.pipeline, spec.params, {
      buffers: [spec.vertices],
      indexBuffer: spec.indices,
      indexFormat: "uint16",
      indexCount: spec.indexCount,
      textures: spec.textures,
      standIn: { draw: record.entry, record: spec.record },
      label: spec.label,
    })
    record.standIns.set(spec, entry)
  }
  let setViewport = (view: ViewHandle, entry: DrawId) => {
    let size = view.size()
    setDrawRange(view.texture, entry, { viewport: [size.width, size.height] })
  }
  return {
    create(opts) {
      let record: ViewRecord = { view: undefined as unknown as ViewHandle, entry: 0 as DrawId, push: () => {}, width: opts.width, height: opts.height, standIns: new Map() }
      let view = createViewShell(opts, {
        label: deps.label,
        root: deps.root ?? frame,
        origin: () => origin,
        placesSound: deps.pose !== undefined,
        viewer: push => (record.push = push),
        pick: deps.pick,
        cameraParams: cam => paramsFor(record, cam),
        oversampled: uneven,
        changed(v) {
          let size = v.size()
          if (frame === null || (size.width === record.width && size.height === record.height)) return
          record.width = size.width
          record.height = size.height
          setViewport(v, record.entry)
        },
        createTarget: (w, h, params, o) => createDrawTarget(w, h, { ...params, uTint: deps.tint(), ...deps.params() }, { textures: deps.textures, clearColor: o.clearColor, label: o.label, autoFree: false }),
        disposing() {
          views.delete(record)
          if (frame !== null) spatial.unbindDraw(frame, view.texture)
        },
      })
      record.view = view
      record.entry = entryFor(view)
      views.add(record)
      for (let spec of standIns) addStandInTo(record, spec)
      return view
    },
    addStandIn(spec) {
      standIns.add(spec)
      for (let v of views) addStandInTo(v, spec)
      return {
        setIndexCount(count) {
          spec.indexCount = count
          for (let v of views) {
            let entry = v.standIns.get(spec)
            if (entry !== undefined) setDrawRange(v.view.texture, entry, { indexCount: count })
          }
        },
        setParams(params) {
          Object.assign(spec.params, params)
          for (let v of views) {
            let entry = v.standIns.get(spec)
            if (entry !== undefined) setDrawParams(v.view.texture, entry, params)
          }
        },
        dispose() {
          if (!standIns.delete(spec)) return
          for (let v of views) {
            let entry = v.standIns.get(spec)
            if (entry === undefined) continue
            v.standIns.delete(spec)
            removeDraw(v.view.texture, entry)
          }
        },
      }
    },
    setBuffers(instanceBuffers) {
      for (let v of views) setDrawBuffers(v.view.texture, v.entry, { buffers: [deps.corners, ...instanceBuffers] })
    },
    setCount(count) {
      // A culled layer's entries are its frame sink's: the count is the
      // sink's "on" count. Without a view there is no sink to tell; a view
      // made later binds with the count as published.
      if (frame !== null) {
        if (views.size > 0) spatial.setDrawCount(frame, count)
      } else for (let v of views) setDrawRange(v.view.texture, v.entry, { instanceCount: count })
    },
    setTint(tint) {
      for (let v of views) setTargetParams(v.view.texture, { uTint: tint })
    },
    setParams(params) {
      for (let v of views) setTargetParams(v.view.texture, params)
    },
    dispose() {
      for (let v of [...views]) v.view.dispose()
      if (frame !== null) {
        spatial.destroyNode(frame)
        frame = null
      }
    },
  }
}

/**
 * Feed a pointer feed (createPointerFeed) from a view's root: the events
 * the sprites let through - a sprite that claims its press
 * (stopPropagation on its down) keeps a camera bound to the feed out of
 * that drag, a drag on empty space or an unclaimed sprite pans, a wheel
 * anywhere zooms. Returns the detach. The components do this for their
 * `pointer` prop; an imperative view calls it directly.
 */
export function feedPointer(view: ViewHandle, feed: PointerFeed): () => void {
  return view.listen({
    onPointerDown: e => feed.handlers.onPointerDown(e.native),
    onPointerMove: e => feed.handlers.onPointerMove(e.native),
    onPointerUp: e => feed.handlers.onPointerUp(e.native),
    onPointerCancel: e => feed.handlers.onPointerCancel(e.native),
    onWheel: e => feed.handlers.onWheel(e.native),
  })
}
