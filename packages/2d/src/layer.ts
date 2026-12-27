// The live sprite layer, re-founded on the spatial core: every sprite is a
// SPATIAL ARENA node (arena slot: local pose, parent, world matrix, index
// leaf, record sink - no layout, no paint, no rendertree element) whose
// Pose2D record sink writes [x, y, angle, sx, sy, skew, side] into the sprite's slot of
// the pose instance buffer at the core's flush. Rendering is one
// instanced draw per VIEW (views.ts: the layer shows through its views
// only, each a target with a camera of its own); what changed is who owns
// the pose upstream of the instance buffer - the arena, so every core
// producer (native transitions, animation clips, physics) reaches sprites
// through `sprite.node`, and picking walks the core BVH instead of a JS
// loop.
//
// Two instance-buffer slots split ownership: slot 0 is the pose buffer,
// written ONLY by the core (one coalesced write per flush however many
// nodes moved); slot 1 is the SPRITE record [u0, v0, u1, v1, tint rgba,
// renderOrder, minScreenPx, maxScreenPx, atlas, outline], JS-owned
// through the sprite verbs and published through the zero-copy write
// lease. After them come the MATERIAL's style streams (style.ts), one
// per instance buffer its material declares: app-owned per-sprite data
// in any vertex format, written with setInstanceStyle, instanceAttribute
// or records(layer, stream). Never write the pose buffer from JS - the
// core's staging mirror is the owner and will overwrite. For motion only
// JS can compute at large populations, the records layer (records.ts)
// is the escape hatch.
//
// A layer draws from the ATLASES it declares at creation, bound together
// as one draw: every frame carries its texture, the sprite record stores
// that texture's index in the list, and the fragment set generated for
// the list (glsl.ts) picks the sampler per instance - so sprites from
// several sheets interleave freely in one draw, key order included, and
// a frame from a sheet the layer did not declare throws at the write.
// What the pixels look like is the layer's MATERIAL (material.ts): the
// stock `unlit()` unless the options name one, which owns the pipeline
// (its blend, its program over the layer's set) and whose params and
// textures every view seeds.
//
// Sprites hold FIXED instance slots (freed slots recycle): draw order is
// slot order, so removal never shifts records and pose sinks never rebind.
// Layer space is pixels, top-left origin, y-down - the render tree's
// frame. A view's camera (offset, zoom, rotation about a pivot -
// CameraUpdate in camera.ts) is a shared-params write (uCamera +
// uCameraRot) on that view's target, never per-sprite; pointer dispatch
// (dispatch.ts) undoes it with unprojectCamera.
import { getOwner, onBeforeRender, onCleanup, runWithOwner } from "@solidrt/core"
import type { PointerEvent as ElementPointerEvent, WheelEvent as ElementWheelEvent } from "@solidrt/core"
import { checkScreenSize, createBuffer, createRecordStream, destroyBuffer, screenSizeScale, UNREACHED_CEILING_PX } from "@solidrt/core/gpu"
import type { BufferId, RecordStream, ShaderParams, TextureId } from "@solidrt/core/gpu"
import { checkTimeScale } from "@solidrt/core/internal"
import * as spatial from "flux:spatial"
import type {
  Impact as CoreImpact,
  MoveOptions as CoreMoveOptions,
  NodeEndpoint,
  NodeId,
  NodeMotionSpec,
  NodeTransition,
  NodeTransitionSpec,
  QueryFilter,
} from "flux:spatial"
import { on } from "sol:events"
import { checkAtlases, frameIndex, hasMeshAtlas, hasNearestAtlas } from "./atlas.ts"
import type { TextRun } from "./text.ts"
import type { Atlas } from "./atlas.ts"
import type { CameraState, CameraUpdate } from "./camera.ts"
import type { Frame } from "./frames.ts"
import { FRAME_ANCHORED, FRAME_TRIMMED, frameShape, fullFrame, NOT_A_FRAME, PLAIN_FRAME } from "./frames.ts"
import { writeBox, writeFrame, writeMesh } from "./frames.ts"
import type { RecordLayer } from "./records.ts"
import { planeSingular, pointInPlacedBox } from "./pick.ts"
import { atlasBindings, MESH_ATTRIBUTES, POSE_ATTRIBUTES, SPRITE_ATTRIBUTES } from "./glsl.ts"
import { materialSamplers, unlit } from "./material.ts"
import type { Material } from "./material.ts"
import { blankStyle, copyStyle, createStyleStreams, growStyle } from "./style.ts"
import type { StyleStream } from "./style.ts"
import { createViews } from "./views.ts"
import type { ViewHandle, ViewOptions, Views } from "./views.ts"
import type { Skeleton } from "./skeleton.ts"
import { MESH_FLOATS, readMesh } from "./sprite-mesh.ts"

/** Floats per pose record (the core's Pose2D projection, [x, y, angle,
 * sx, sy, skew, side]). */
export const POSE_FLOATS = 7

// Float offset of world y in a pose record - what `orderBy: "y"` keys on.
const POSE_Y_FIELD = 1
/** Floats per sprite record (the node layer's slot 1, SPRITE_ATTRIBUTES):
 * [u0, v0, u1, v1, tintR, tintG, tintB, tintA, renderOrder, minScreenPx,
 * maxScreenPx, atlas, outlineWidth, outlineR, outlineG, outlineB, outlineA,
 * box left, top, right, bottom]; a hull layer's carries MESH_FLOATS more, the
 * frame's mesh, after these. The box is the anchor, the frame's trim and
 * the flips composed (writeBox in frames.ts), zeros for a centered,
 * untrimmed sprite. */
export const SPRITE_FLOATS = 21

// Float offset of renderOrder in a sprite record - what `orderBy: "renderOrder"`
// keys on.
const SPRITE_KEY_FIELD = 8
// Float offsets of the screen-size clamp in a sprite record.
const SPRITE_MIN_PX_FIELD = 9
const SPRITE_MAX_PX_FIELD = 10
// Float offset of the outline (a width in world pixels, then rgba) a
// distance-field atlas draws around the sprite; text runs write it, a
// colour atlas ignores it. The two records of an outlined glyph are told
// apart by a sign (spriteField in glsl.ts): a negative width is the outline
// alone, a negative alpha the letter alone.
const SPRITE_OUTLINE_FIELD = 12
const SPRITE_OUTLINE_ALPHA_FIELD = 16
/** Floats of an outline in a record: the width, then rgba. */
export const OUTLINE_FLOATS = 5
// Float offset of the atlas sampler index (the frame's texture's position
// in the layer's atlas list).
const SPRITE_ATLAS_FIELD = 11
// Float offset of the composed box (iBox): the drawn quad about the pose
// position.
const SPRITE_BOX_FIELD = 17

const RESOLVED = Promise.resolve()

// Shared marshalling scratch (the bindings copy synchronously).
const TRANSFORM = new Float64Array(10)
// Half depth of a sprite's index box along z, node units (a sprite's z
// scale is 1, so world units too). A sprite is a COLUMN in the index, not
// a flat quad: a volume query at z = 0 then only ever meets its side
// faces, so every contact normal and depth is in the plane, and a circle
// whose center lies over a sprite pushes out sideways instead of along z
// (the core's contact against a flat triangle is the plane normal). Far
// larger than any volume's reach, so the end faces never take part.
const SPRITE_DEPTH = 1e4
const COLUMN_BOUNDS = new Float32Array([-0.5, -0.5, -SPRITE_DEPTH, 0.5, 0.5, SPRITE_DEPTH])
// The bit a node layer write adds to its frame's frameShape when it
// carries an own anchor key (anchorX or anchorY, a number or null): above
// frameShape's FRAME_ANCHORED and FRAME_TRIMMED, so one number tells
// writeSprite whether the box can move.
const OWN_ANCHOR = 4
// An anchored sprite's index box, refilled per write: its untrimmed box
// about the anchor, [left, top] to [left + 1, top + 1], as a column.
const PLACED_BOUNDS = new Float32Array([0, 0, -SPRITE_DEPTH, 1, 1, SPRITE_DEPTH])
const RAY_ORIGIN = new Float64Array(3)
const RAY_DIR = new Float64Array(3)
// Volume scratch: a "capsule" is a, b, radius (7 floats), a "box" is
// center, half extents, quaternion (10); both packed at z = 0.
const CAPSULE = new Float64Array(7)
const BOX = new Float64Array(10)
const MOTION = new Float64Array(3)
// A box volume's half depth: any positive value inside the columns.
const BOX_HALF_DEPTH = 1
// The pick ray starts this far in front of the plane; it crosses every
// column at z = 0 whatever the start, but a start inside the column meets
// only its far end face, which is fine for pick (draw order sorts, not
// distance).
const PICK_RAY_START = -1
// The direction floors face in a y-down world.
const UP_2D: [number, number] = [0, -1]
// worldPosition's world-matrix scratch (column-major; translation at 12, 13).
const WORLD = new Float64Array(16)
// keepWorld's second scratch: the new parent's world matrix.
const WORLD_PARENT = new Float64Array(16)
// The pose keepWorld composes: [x, y, angle, sx, sy].
const LOCAL_POSE = new Float64Array(5)

// Settle routing: the core's "spatialTransitionEnd" event carries the node
// id, so the handles with a transition DECLARED are indexed by node (only
// those can settle; adding a sprite costs nothing here) and one lazy
// subscription, started at the first declaration, routes to the handle's
// onTransitionEnd. Target-only, like the element transitions.
let declared = new Map<NodeId, Sprite | SpriteGroup>()
let subscribed = false

// Free routing: a destroyed sprite or group whose declaration carries an
// `exit` stays in the core as a LEAVING node (drawn, picked by nothing)
// until its exits settle, and the core's "spatialNodeFreed" event says
// when it is gone - the cue to recycle what the layer kept for it (a
// sprite's pose slot). One lazy subscription, keyed by node.
let freeing = new Map<NodeId, () => void>()
let freeingSubscribed = false

function onFreed(node: NodeId, done: () => void): void {
  freeing.set(node, done)
  if (freeingSubscribed) return
  freeingSubscribed = true
  on("spatialNodeFreed", (event: { node: NodeId }) => {
    let done = freeing.get(event.node)
    if (!done) return
    freeing.delete(event.node)
    done()
  })
}

function declareTransition(node: NodeId, handle: Sprite | SpriteGroup, transition: NodeTransition | string | null): void {
  if (transition === null) {
    declared.delete(node)
    return
  }
  declared.set(node, handle)
  if (subscribed) return
  subscribed = true
  on("spatialTransitionEnd", (event: { node: NodeId; component: TransitionEndEvent["component"] }) => {
    let handle = declared.get(event.node)
    if (!handle) return
    try {
      handle.onTransitionEnd?.({ component: event.component })
    } catch (err) {
      console.error("Error in onTransitionEnd handler:", err)
    }
  })
}

/**
 * A node's pose in the frame of `parent` (null = the layer root, identity)
 * as the tree stands now - the world matrix the core holds, pending
 * writes included, so under a transition the pose of THIS frame - into
 * LOCAL_POSE as [x, y, angle, sx, sy]: the plane's 2x2 and translation of
 * inverse(parent world) * node world, the angle `atan2(m[1], m[0])` and
 * sy negated under a mirroring (the core's own Pose2D rule), the skew
 * of a sheared 2x2 left out (a handle holds none). What `keepWorld`
 * re-homes a handle by.
 */
function localPoseIn(node: NodeId, parent: SpriteGroup | null): void {
  spatial.worldMatrix(node, WORLD)
  let a = 1
  let b = 0
  let c = 0
  let d = 1
  let tx = 0
  let ty = 0
  if (parent !== null) {
    spatial.worldMatrix(parent.node, WORLD_PARENT)
    let det = WORLD_PARENT[0]! * WORLD_PARENT[5]! - WORLD_PARENT[1]! * WORLD_PARENT[4]!
    if (planeSingular(WORLD_PARENT[0]!, WORLD_PARENT[1]!, WORLD_PARENT[4]!, WORLD_PARENT[5]!)) {
      throw new Error("keepWorld: the new parent's frame is collapsed (a zero scale)")
    }
    a = WORLD_PARENT[5]! / det
    b = -WORLD_PARENT[1]! / det
    c = -WORLD_PARENT[4]! / det
    d = WORLD_PARENT[0]! / det
    tx = -(a * WORLD_PARENT[12]! + c * WORLD_PARENT[13]!)
    ty = -(b * WORLD_PARENT[12]! + d * WORLD_PARENT[13]!)
  }
  let m0 = a * WORLD[0]! + c * WORLD[1]!
  let m1 = b * WORLD[0]! + d * WORLD[1]!
  let m4 = a * WORLD[4]! + c * WORLD[5]!
  let m5 = b * WORLD[4]! + d * WORLD[5]!
  LOCAL_POSE[0] = a * WORLD[12]! + c * WORLD[13]! + tx
  LOCAL_POSE[1] = b * WORLD[12]! + d * WORLD[13]! + ty
  LOCAL_POSE[2] = Math.atan2(m1, m0)
  LOCAL_POSE[3] = Math.hypot(m0, m1)
  LOCAL_POSE[4] = Math.hypot(m4, m5) * (m0 * m5 - m1 * m4 < 0 ? -1 : 1)
}

/**
 * Snap a node's local transform to TRANSFORM, through nothing: a running
 * transition would overwrite a raw write at the next frame (the producer
 * rule) and would carry a target spelled in the OLD parent's frame, so a
 * declared node's declaration is cleared around the write (its tracks
 * end where they stand, which is the kept pose) and put back for the
 * writes that follow.
 */
function snapTransform(handle: SpriteState | GroupState, node: NodeId): void {
  let declaration = handle._transition
  if (declaration !== null) spatial.setTransition(node, null)
  spatial.setTransform(node, TRANSFORM)
  if (declaration !== null) spatial.setTransition(node, declaration)
}

/**
 * One sprite: a handle into its layer. Read via getSprite; write through
 * setSprite so changes publish. The pointer handlers are plain assignable
 * fields - they touch no GPU state (the scene-graph handler rule).
 */
export type Sprite = {
  /** The owning layer, null after destroy (which owns the write). */
  readonly layer: SpriteLayer | RecordLayer | null
  /**
   * The sprite's SPATIAL ARENA node - the citizenship handle: bind core
   * producers to it or reach it through flux:spatial directly (the layer
   * still owns the node's life; destroy it only via destroy). Null
   * on a record layer's sprites.
   */
  readonly node: NodeId | null
  /** Instance slot: fixed for the sprite's life on the node layer (but an
   * outlined text run may move its glyphs among the slots it holds), the
   * shifting draw-order index on a record layer. Readable (readonly, like
   * the other underscore fields: cheap reads without getSprite's
   * allocation); writes go through setSprite. */
  readonly _slot: number
  /** The slot an outlined glyph draws its outline from, a second record of
   * the same node (null for every other sprite): below the slots of its
   * run's letters, so no outline covers a letter. */
  readonly _outlineSlot: number | null
  /** Pose mirror (node layer): what setSprite composes transforms from.
   * On a RECORD layer this mirror goes stale once records are written
   * raw - there the records array is the truth. */
  readonly _x: number
  readonly _y: number
  readonly _w: number
  readonly _h: number
  readonly _rot: number
  /** Mirror flags (both layer kinds): re-applied to every frame write.
   * The cheap way to read flip state. */
  readonly _flipX: boolean
  readonly _flipY: boolean
  /** The sprite's own anchor (node layer; always null on a record
   * layer's sprites): null follows the frame's. Writes go through
   * setSprite. */
  readonly _anchorX: number | null
  readonly _anchorY: number | null
  /** The anchor of the frame the sprite shows (node layer), undefined
   * for a frame without one: what a null own anchor follows. */
  readonly _frameAnchorX: number | undefined
  readonly _frameAnchorY: number | undefined
  /** The trim of the frame the sprite shows (node layer), undefined for
   * an untrimmed frame: what the composed box crops to. The handle's own
   * copy, compared by value at each write, so a frame whose trim object
   * changed in place draws the change. */
  readonly _trim: Frame["trim"]
  /** Whether the sprite's composed box is not the default one (node
   * layer; always false on a record layer's sprites): an own anchor, a
   * frame anchor or a trim. A write of a frame
   * with none of them (frameShape's PLAIN_FRAME) to a sprite without it
   * leaves the box as it is, with this one read. */
  readonly _placedBox: boolean
  /** Visibility mirror (node layer; always true on a record layer's
   * sprites). The cheap read; writes go through setSprite. */
  readonly _visible: boolean
  /** The enclosing group (null at the layer root, always null on a record
   * layer's sprites) - the bubble path; writes go through
   * setParent/addSprite's `parent`. */
  readonly _parent: SpriteGroup | null
  /** The transition as declared to the core (setTransition), null
   * for none; internal - what a snapping write restores. */
  readonly _transition: NodeTransition | string | null
  onPointerDown?: (event: SpritePointerEvent) => void
  onPointerMove?: (event: SpritePointerEvent) => void
  onPointerUp?: (event: SpritePointerEvent) => void
  /** The pointer's other end: the system took it away (see core's
   * onPointerCancel); bubbles like up, and the press it ends never taps. */
  onPointerCancel?: (event: SpritePointerEvent) => void
  onPointerEnter?: (event: SpritePointerEvent) => void
  onPointerLeave?: (event: SpritePointerEvent) => void
  /** A wheel notch over the sprite; bubbles like down/move/up. */
  onWheel?: (event: SpriteWheelEvent) => void
  /** A press that released on this sprite without dragging (see
   * SpriteTapEvent); bubbles like down/move/up. */
  onTap?: (event: SpriteTapEvent) => void
  /** A declared transition (setTransition) settled naturally on
   * one component; a cancel or snap never fires. */
  onTransitionEnd?: (event: TransitionEndEvent) => void
}

/** The layer-internal mutable view of a Sprite: the readonly on the
 * underscore fields is for the public surface; internal write sites
 * annotate with this (readonly does not affect assignability, so the two
 * types flow into each other freely). */
export type SpriteState = { -readonly [K in keyof Sprite]: Sprite[K] }

/** The settled component of a node transition: `position` is x/y,
 * `scale` w/h (a group's scale on both axes). */
export type TransitionEndEvent = {
  component: "position" | "rotation" | "scale"
}

/** Sprite fields, all optional at every call site: absent keys keep values. */
export type SpriteOptions = {
  /** Position of the sprite's anchor point (the center unless the sprite
   * or its frame names another) in layer pixels (in the parent group's
   * frame when the sprite is grouped). */
  x?: number
  y?: number
  /** Size of the sprite's untrimmed box in layer pixels: the picture as
   * drawn, a trimmed frame's crop drawn inside it where the packer cut
   * it. Picking, the queries and culling use this box. */
  w?: number
  h?: number
  /** Atlas frame (a texture plus normalized UVs, from grid/namedFrames/
   * fullFrame); default the whole first atlas of the layer. Its texture
   * must be one of the layer's `atlases`, else the write throws. Its
   * anchor (Frame.anchorX/anchorY) is the sprite's unless the sprite has
   * its own, and its trim draws the crop where it sits in the box. */
  frame?: Frame
  /** Mirror the frame horizontally / vertically about the sprite's
   * anchor. A UV-side mirror with the drawn box mirrored about the anchor:
   * w/h stay the box's size and a scale transition never sees it; picking
   * follows the box (unchanged for a centered sprite). Default false. */
  flipX?: boolean
  flipY?: boolean
  /** Which point of the sprite's box sits on x/y and turns under
   * `rotation`: a fraction of the box from its left and top edge (any
   * finite number, a point outside the box included). null (the default)
   * takes the frame's anchor, else the center (0.5). The screen-size
   * clamp scales about it; flipX/flipY mirror about it. Node layer only:
   * setting it on a record layer throws. */
  anchorX?: number | null
  anchorY?: number | null
  /** Rotation about the anchor, radians, clockwise (y-down space). */
  rotation?: number
  /** RGBA multiplier 0..1 each; default opaque white (the texture as-is). */
  tint?: [number, number, number, number]
  /**
   * The screen-size clamp's floor, view pixels (default 0: off). Whatever
   * the camera's zoom, the sprite draws at least this big on its clamp
   * side, scaled uniformly so its aspect holds - a selection ring that
   * stays findable at the overview, a map pin, a traffic dot that never
   * falls under two device pixels. A floored sprite is world-sized until
   * zoom shrinks it to the floor, then holds there. The floor answers the
   * ZOOM, taken as the largest stretch of the sprite's frame, not a
   * squash: the clamp side is the sprite's own smaller side (`w` or `h`)
   * times the most its groups and the camera stretch it. Under a uniform
   * zoom or group scale that is its smaller drawn side, as you would
   * expect; under a group that scales per axis it counts as zoom on the
   * larger axis, so a squash or a flip (`[1, 1]` to `[-1, 1]`) thins the
   * sprite to a line and reopens it and never grows it, and a stretch
   * (`[4, 1]`) can leave its thin side below the floor (a 10 x 10 sprite
   * under `[4, 1]` at zoom 0.05 with a floor of 8 draws 8 x 2 px). The
   * sprite's own `w` or `h` going to 0 still grows it, as before. Applied
   * in the vertex stage over the pose the core writes (core's
   * screenSizeScale over the staged side), so it follows group scale and
   * a size transition every frame, and rotation stays world-space; `pick`
   * honours it at the zoom it is asked for. Finite, >= 0.
   */
  minScreenPx?: number
  /**
   * The clamp's ceiling, view pixels (default 0: off): the sprite draws
   * at most this big on its clamp side (see minScreenPx: the same side,
   * so under a group that stretches per axis the ceiling caps the larger
   * stretch) however far the camera zooms in
   * - a label marker that must not balloon. Equal to `minScreenPx` it is
   * a constant screen size, Three's `sizeAttenuation: false`, and `w`/`h`
   * then carry the aspect alone. Never below a floor that is on. The box
   * shrinks toward the anchor, so for an anchor outside the box the
   * queries and culling use the hull of the box and the anchor point.
   */
  maxScreenPx?: number
  /**
   * Explicit draw-order key, read only by a layer created with `orderBy:
   * "renderOrder"` (default 0; ties keep slot order, so untouched sprites draw
   * as without one). The raise idiom: `setSprite(hit, { renderOrder: ++top })`
   * on interaction, back to 0 to restore. Node layer only - a record
   * layer's 16-float record has no key field (order it by one of its own
   * fields with `orderBy: { field }`); setting this there throws.
   */
  renderOrder?: number
  /**
   * Show or hide the sprite (default true), @solidrt/3d's setVisible in
   * the setSprite bag: hidden, its pose slot zeroes (nothing drawn) and
   * pick/pickRect skip it; the handle, slot, sprite records and any
   * running transition state stay, so showing again restores the sprite
   * as it was. Node layer only - a record sprite has no node (hide it by
   * zeroing w or h); setting this there throws.
   */
  visible?: boolean
}

/**
 * addSprite's bag: the sprite fields plus the mount point. The pool idiom
 * for a game: reserve `capacity`, add every sprite at mount with `visible:
 * false`, then show/hide - a hidden sprite keeps its slot, so draw order
 * stays stable and a spawn is one setSprite, never an add.
 */
export type AddSpriteOptions = SpriteOptions & {
  /** Mount under this group (node layer only; null = the layer root, the
   * default); pose fields are then local to it. Reparent later with
   * setParent. */
  parent?: SpriteGroup | null
}

/** What every layer pointer event carries, whichever handler sees it. */
export type LayerEventBase = {
  /** Pointer position in LAYER pixels (the camera mapping undone). Null,
   * both together, when no point of the view is under the pointer: the
   * element event's `localX`/`localY` are null then. A wheel and a tap
   * always have one. */
  x: number | null
  y: number | null
  /** When the event happened, ms: the element event's `timeStamp`. */
  timeStamp: number
  /** The element event's `predicted`: a move the pointer was never
   * reported at. Draw with it, do not measure with it. */
  predicted: boolean
  pointerId: number
  pointerType: string
  /** The pressed button on a down, up or tap (0 = primary, 2 = secondary;
   * touch is always 0), as the element event carries it; absent on a
   * move, cancel or wheel. */
  button?: number
  shiftKey: boolean
  ctrlKey: boolean
  altKey: boolean
  metaKey: boolean
  /**
   * The element event the layer's leaf received, in the leaf's own frame
   * (localX/localY, clientX/clientY, movementX/Y): what core's
   * recognizers consume, so a sprite drags itself through `createPan` and
   * a camera rides `createTransform` on the same events the walk carries.
   */
  native: ElementPointerEvent
  /**
   * Stops the walk after the current handler: no enclosing group and none
   * of the layer's listeners see the event. Stopping a DOWN claims the
   * whole press - that pointer's move, up and tap never reach the layer
   * either, so a sprite that drags itself stops its down once and a
   * camera attached at the root never pans it.
   */
  stopPropagation(): void
}

/** The event as a sprite's or group's handler sees it. */
export type SpritePointerEvent = LayerEventBase & {
  /** The sprite the event is about (the topmost hit at the point, or the
   * captured sprite during a drag) - constant while the event bubbles. */
  sprite: Sprite
  /** The sprite or group whose handler is running; changes as the event
   * bubbles from the hit sprite through its enclosing groups. */
  currentTarget: Sprite | SpriteGroup
}

/**
 * The event as the VIEW's listeners see it (ViewHandle.listen), the last
 * stop of the walk: `sprite` is the hit sprite it bubbled from, or null
 * over empty space, where the view is the only target.
 */
export type LayerPointerEvent = LayerEventBase & {
  sprite: Sprite | null
  currentTarget: ViewHandle
}

type WheelFields = {
  x: number
  y: number
  /** The wheel delta as the element event reports it. */
  deltaX: number
  deltaY: number
  native: ElementWheelEvent
}
type TapFields = {
  x: number
  y: number
  /** 1 for a tap, 2 for the second of a double tap (the same target,
   * within the repeat interval and distance), and so on - DOM's `detail`,
   * Unity's `clickCount`. */
  tapCount: number
}

export type SpriteWheelEvent = SpritePointerEvent & WheelFields
export type LayerWheelEvent = LayerPointerEvent & WheelFields
/**
 * A primary-button press (DOM click: a right click never taps) that
 * released on the target it pressed without travelling past the slop, the
 * only pointer down for its whole press (a pinch never taps). Dispatched
 * after the up, bubbling the same way; `x`/`y` are the release point.
 */
export type SpriteTapEvent = SpritePointerEvent & TapFields
export type LayerTapEvent = LayerPointerEvent & TapFields

/** A listener at a view's root; see ViewHandle.listen. */
export type LayerPointerListener = {
  onPointerDown?: (event: LayerPointerEvent) => void
  onPointerMove?: (event: LayerPointerEvent) => void
  onPointerUp?: (event: LayerPointerEvent) => void
  onPointerCancel?: (event: LayerPointerEvent) => void
  onWheel?: (event: LayerWheelEvent) => void
  onTap?: (event: LayerTapEvent) => void
}

/** The element handlers for the leaf that shows a view (`ViewHandle.handlers`);
 * spread onto the host element. */
export type LayerHandlers = {
  onPointerDown: (event: ElementPointerEvent) => void
  onPointerMove: (event: ElementPointerEvent) => void
  onPointerUp: (event: ElementPointerEvent) => void
  onPointerCancel: (event: ElementPointerEvent) => void
  onPointerLeave: (event: ElementPointerEvent) => void
  onWheel: (event: ElementWheelEvent) => void
}

/** Validate an [r, g, b, a] tint (throws - the dev validation policy).
 * Internal - every layer kind (sprite, record, tile) calls it. */
export function checkTint(verb: string, tint: [number, number, number, number]): void {
  if (!(Array.isArray(tint) && tint.length === 4 && tint.every(Number.isFinite))) {
    throw new Error(`${verb}: tint must be [r, g, b, a], got ${JSON.stringify(tint)}`)
  }
}

/** Validate a params record (throws - the dev validation policy): a
 * plain object of finite numbers or number lists. Internal - every
 * layer kind's setParams calls it. */
export function checkParams(verb: string, params: ShaderParams): void {
  if (typeof params !== "object" || params === null || Array.isArray(params)) throw new Error(`${verb}: params must be an object of uniform values, got ${JSON.stringify(params)}`)
  for (let [name, value] of Object.entries(params)) {
    let ok = typeof value === "number" ? Number.isFinite(value) : Array.isArray(value) && value.length > 0 && value.every(Number.isFinite)
    if (!ok) throw new Error(`${verb}: ${name} must be a finite number or a list of them, got ${JSON.stringify(value)}`)
  }
}

export type SpriteLayerOptions = {
  /**
   * Initial slot reservation; default 1024. The layer grows past it on
   * demand (doubling), so this is a hint that avoids regrowth copies, not a
   * limit.
   */
  capacity?: number
  /** Layer tint, [r, g, b, a] in 0..1, multiplied over every sprite's own
   * tint in every view; default opaque white (sprites as-is). See
   * setTint. */
  tint?: [number, number, number, number]
  /**
   * What the sprites look like: the layer's material (material.ts),
   * fixed at creation - its pipeline (the blend mode, its program over
   * the layer's atlases), its params and its textures on every view,
   * its instance buffers as per-sprite style streams after the layer's
   * own records. Default `unlit()`: the atlas texel times the tints,
   * alpha-blended in draw order. An additive glow layer is
   * `material: unlit({ blend: "add" })` over the same atlases; a look is
   * `unlit({ prelude, surface })` or a shaderMaterialClass instance. The
   * material sits on the LAYER because the layer is the batch - two
   * looks are two layers, which is also how you order them.
   */
  material?: Material
  /**
   * Uniform values seeded on every view of the layer over the
   * material's own (a prelude's uniforms: a flash amount, a palette
   * row, a clock); see setParams. Names the program does not declare
   * are skipped.
   */
  params?: ShaderParams
  /** Names the GPU resources (buffers, pipeline; views default to
   * `<label>-view`); default "sprites". */
  label?: string
  /** Stagger (ms) on the layer's root: every sprite or group added
   * straight under the layer (no group) that enters or leaves in one
   * frame is spaced by `index * stagger` - the whole-layer form of a
   * group's `stagger` (a group declaring its own wins for what is under
   * it). See setStagger. */
  stagger?: number
  /** The rate the layer's native motion runs at (setTimeScale at
   * creation): 0 freezes every sprite and group transition, 1 is app
   * time; a group declaring its own wins for what is under it. Null or
   * omitted declares nothing. */
  timeScale?: number | null
  /** Skip the owner-scoped auto-dispose (see createSpriteLayer). */
  autoFree?: boolean
  /**
   * Draw sprites in KEY order instead of slot order, produced by core per
   * view (the gpu `instanceOrder` primitive across the pose/sprite buffer
   * pair - no per-sprite JS anywhere): `"y"` keys on the sprite's
   * WORLD y, the pose the core itself writes, so a perspective crowd
   * paints back to front (smaller y = further up the screen = drawn
   * first) - and because the key is core-owned, sprites moved by native
   * transitions or any other core producer re-sort with zero JS per
   * frame. Slots stay fixed - handles, picking and the sprite records are
   * untouched, only the draw order changes - and ties keep slot order, so
   * sprites at equal y draw exactly as without it. A text run sorts as one,
   * at its group's y.
   *
   * `"renderOrder"` keys on the app-owned per-sprite `renderOrder` field instead
   * (setSprite, default 0): explicit layering for painter-order scenes -
   * raise a dragged piece, click-to-front, hover emphasis - with stable
   * handles and no record churn.
   *
   * pick() follows the key: the topmost hit is the sprite drawn on top,
   * ties on slot. Either key combines with culling. (The record layer's
   * RecordLayerOptions instead takes `"y"` or a raw `{ field }` offset
   * into its own records; pose records are core-owned, so the node layer
   * names its keys.)
   */
  orderBy?: "y" | "renderOrder"
  /**
   * View culling, on by default: every view draws only the sprites its
   * camera meets, so a frame's vertex work follows what the views show
   * instead of the size of the world (every engine culls its sprites the
   * same way). The core indexes the sprites by cell and keeps a draw list
   * per view, rebuilt on a frame where the view or the drawn set changed;
   * a write to a sprite that stays drawn rewrites only that sprite in each
   * list. No per-sprite JS; slots, handles, picking and queries stay as
   * they are. A culled view draws exactly what the unculled view draws,
   * in the same order, minus what is off screen, under any `orderBy`.
   * Hidden and zero-size sprites are never submitted. A sprite's cull box
   * is its rotated rect, widened by a screen-size floor's reach and by
   * the material's `cullMargin`. `true` (the default) cuts cells of
   * CULL_CELL_SIZE layer pixels, `{ cellSize }` sets the edge, `false`
   * draws every sprite in every view (a layer its views always show
   * whole, or a material whose vertex stage moves geometry by an
   * unbounded amount). The record layer is the exception: off by
   * default (RecordLayerOptions.cull).
   */
  cull?: boolean | { cellSize: number }
}

// The cell edge in layer pixels a culling layer indexes its sprites by
// unless it names one: 256 to 1024 measured the same on a 30k-record
// board.
const CULL_CELL_SIZE = 512

/** The cull option's check (createSpriteLayer, createRecordLayer): the
 * cell edge it culls by, or undefined when it does not cull; an absent
 * option is the layer kind's default, `byDefault`. */
export function cullCellSize(verb: string, cull: boolean | { cellSize: number } | undefined, byDefault: boolean): number | undefined {
  if (cull === undefined) return byDefault ? CULL_CELL_SIZE : undefined
  if (cull === false) return undefined
  if (cull === true) return CULL_CELL_SIZE
  if (!(Number.isFinite(cull.cellSize) && cull.cellSize > 0)) {
    throw new Error(`${verb}: cull.cellSize must be a finite positive number of layer pixels, got ${cull.cellSize}`)
  }
  return cull.cellSize
}

/**
 * A transform group: a plain spatial arena node (position, rotation,
 * scale per axis - never a sprite size) that sprites and other groups
 * parent under, so a ship with turrets or a dragged stack moves as one
 * subtree recomputed in native code. A negative scale on an axis mirrors
 * the subtree (`[-1, 1]` left to right); a per-axis scale over a turned
 * child shears it, and it draws, picks, collides and culls as the
 * parallelogram it is. Groups render nothing and cannot be
 * picked - sprites are always the leaves - but down/move/up events bubble
 * from a hit child sprite through its enclosing groups (enter/leave pair
 * on the sprite alone), so one group handler covers a whole assembly.
 */
export type SpriteGroup = {
  /** The owning layer, null after destroy (which owns the write). */
  readonly layer: SpriteLayer | null
  /** The group's spatial arena node. */
  readonly node: NodeId
  /** Pose mirror (readonly, like Sprite's underscore fields: cheap reads);
   * writes go through setGroup. */
  readonly _x: number
  readonly _y: number
  readonly _rot: number
  readonly _scaleX: number
  readonly _scaleY: number
  /** Visibility mirror; writes go through setGroup. */
  readonly _visible: boolean
  /** See Sprite._parent. */
  readonly _parent: SpriteGroup | null
  /** The handles parented here (destroy removes them with it);
   * internal - membership writes go through addSprite/addGroup/
   * setParent. */
  readonly _children: Set<SpriteState | GroupState>
  /** Internal: the owner's teardown, run when the group dies (destroyed,
   * directly or with an enclosing group, or its layer disposed): a text
   * run releases its font's glyphs here. */
  _onDestroy?: (() => void) | null
  /** See Sprite._transition. */
  readonly _transition: NodeTransition | string | null
  /** Bubbled from a hit child sprite; see SpritePointerEvent. A group
   * never receives enter/leave (hover pairs on the sprite alone). */
  onPointerDown?: (event: SpritePointerEvent) => void
  onPointerMove?: (event: SpritePointerEvent) => void
  onPointerUp?: (event: SpritePointerEvent) => void
  onPointerCancel?: (event: SpritePointerEvent) => void
  onWheel?: (event: SpriteWheelEvent) => void
  onTap?: (event: SpriteTapEvent) => void
  /** See Sprite.onTransitionEnd. */
  onTransitionEnd?: (event: TransitionEndEvent) => void
}

/** The layer-internal mutable view of a SpriteGroup (see SpriteState). */
export type GroupState = { -readonly [K in keyof SpriteGroup]: SpriteGroup[K] }

/** Group fields, all optional: absent keys keep values. */
export type GroupOptions = {
  /** Position in the parent frame (layer pixels at the root). */
  x?: number
  y?: number
  /** Rotation, radians, clockwise (y-down space), applied after
   * `scale`, so it keeps its direction under a mirror; a child's rotation
   * is in this frame and runs the other way on screen under a mirror. */
  rotation?: number
  /** Scale on the whole subtree (this one scales child sprites - a group
   * is a frame, not a sprite size): a number scales both axes, a pair
   * `[x, y]` each one. Any finite value: negative mirrors (`[-1, 1]`
   * mirrors the subtree left to right), zero collapses: the subtree
   * draws nothing and `pick` and `raycast` miss it, while `pickRect`,
   * `overlap`, `sweep` and `moveAndSlide` still meet its sprites as flat
   * walls along the collapsed line. Default 1; anything else throws. */
  scale?: number | [number, number]
  /** Show or hide the group's WHOLE subtree (default true); each child
   * keeps its own `visible`, so showing the group again restores the
   * subtree as it was. See SpriteOptions.visible. */
  visible?: boolean
}

/** addGroup's bag: the group fields plus the mount point. */
export type AddGroupOptions = GroupOptions & {
  /** Mount under this group (null = the layer root, the default); pose
   * fields are then local to it. Reparent later with setParent. */
  parent?: SpriteGroup | null
}

/** What both layer kinds share; the free sprite functions dispatch on it. */
/**
 * What both layer kinds share: the sprites and what applies to all of
 * them. A layer has no output of its own - it shows through its views
 * (createView), each a target with a camera, a size and pointer dispatch
 * of its own (ViewHandle), as a Unity scene shows only through Cameras
 * and a Godot World2D only through Viewports.
 */
export type LayerBase = {
  /**
   * The atlases the layer draws from, as declared at creation: every
   * frame written to the layer names one of their textures, and a
   * record's `atlas` field is the texture's index in this list (what a
   * raw record writer stores). Bound together as one draw per view -
   * the multi-texture batch, so sprites from different sheets interleave
   * in draw order.
   */
  readonly atlases: readonly Atlas[]
  /** The material the layer draws with, as declared at creation (the
   * stock `unlit()` when none was). */
  readonly material: Material
  /** Live sprite count. */
  readonly count: number
  /**
   * Tint the whole layer, [r, g, b, a] in 0..1: a uniform multiplied over
   * every sprite's own tint (day/night, a dimmed parallax plane, a
   * fade-in) in every view. One shared-params write per view - no record
   * touches, cheap to animate - and the same contract as
   * TileLayer.setTint, so one signal drives a whole scene across layer
   * kinds.
   */
  setTint(tint: [number, number, number, number]): void
  /**
   * Write uniform values to every view of the layer (one shared-params
   * write per view, cheap to animate): the material's prelude uniforms
   * - a flash amount, a palette row, a scroll offset, a clock - over the
   * material's own `params`; @solidrt/3d's setMeshParams one dimension
   * down, the layer being the draw entry. Absent names keep their
   * values; a name the program does not declare is skipped. Views
   * created later seed from the merged record.
   */
  setParams(params: ShaderParams): void
  /** Every shown sprite whose rotated rect contains the layer-pixel point
   * (a hidden sprite or subtree is never hit), topmost first - the
   * all-hits shape of @solidrt/3d's pick; `pick(x, y)[0]` is the topmost.
   * Topmost means draw order: under `orderBy` the key, ties and an
   * unordered layer by slot (highest slot on the node layer, last added
   * on a record layer). World space: a view
   * undoes its camera before asking, and passes its camera's `zoom` so a
   * sprite's screen-size floor (SpriteOptions.minScreenPx) is hit at the
   * size it draws; default 1 (the unzoomed world). The pointer walk and
   * `view.pick` do both. */
  pick(x: number, y: number, zoom?: number): Sprite[]
  /**
   * A rendering of the layer's world from a camera of its own - the main
   * view, a minimap, a zoomed inset, one split-screen pane -
   * @solidrt/3d's scene.createView one dimension down. One more target
   * drawing the SAME instance buffers (no sprite is mirrored, no per-frame
   * JS beyond the view's camera writes), key order included; the layer's
   * tint fans out to it. The view carries the viewport contract (texture,
   * setSize, setOversample, setCamera, listen and handlers with sprite
   * events walking to the view as root); sprites stay the layer's. Views
   * die with the layer.
   */
  createView(opts: ViewOptions): ViewHandle
  dispose(): void
  _add(opts?: AddSpriteOptions): Sprite
  _write(sprite: SpriteState, opts: SpriteOptions): void
  _read(sprite: Sprite): Required<SpriteOptions>
  /** `snap`: free now, playing no exit (destroy). */
  _destroy(sprite: SpriteState, snap?: boolean): void
  _schedule(): void
  /** The layer's JS-owned record stream, what records()/updateRecords
   * read and mark: a records layer's whole records, a node layer's
   * sprite records (its poses are the core's). Internal. */
  _stream: RecordStream
  /** The stream's mirror as floats, re-pointed by growth; records() hands
   * it out. Internal. */
  _records: Float32Array
  /** The material's style streams, one per instance buffer it declares,
   * in its order; what setInstanceStyle, instanceAttribute, records(layer,
   * stream) and updateRecords reach. Internal. */
  _styles: StyleStream[]
}

/** A query volume for overlap/sweep/moveAndSlide, in layer pixels: a
 * circle, a capsule (the radius swept along the segment a-b: a character)
 * or a rect (`rotation` radians about its center, 0 when absent) - Godot's
 * CircleShape2D/CapsuleShape2D/RectangleShape2D, @solidrt/3d's Volume one
 * dimension down. */
export type Circle = { x: number; y: number; radius: number }
export type Capsule = { ax: number; ay: number; bx: number; by: number; radius: number }
export type Rect = { x: number; y: number; width: number; height: number; rotation?: number }
export type Volume = Circle | Capsule | Rect

/** Filters for one raycast/overlap/sweep/moveAndSlide query. */
export type QueryOptions = {
  /** Only these sprites report hits (an include-list); every shown sprite
   * of the layer otherwise. */
  sprites?: Sprite[]
}

/** One sprite a raycast() ray strikes: the distance along the ray, the
 * point on the sprite's edge and the unit edge normal facing the ray. */
export type Hit = { sprite: Sprite; distance: number; point: [number, number]; normal: [number, number] }

/** One sprite an overlap() volume touches: its deepest contact - the
 * point on the sprite's edge, the unit direction out of the sprite, and
 * the depth along that direction that clears the contact. */
export type Overlap = { sprite: Sprite; point: [number, number]; normal: [number, number]; depth: number }

/** One sprite a sweep() volume touches on its way: `time` is the fraction
 * of the motion at first touch (0 for a volume already in contact and
 * moving in), `point` the touch point on the sprite's edge, `normal` the
 * unit normal there facing the volume. */
export type Impact = { sprite: Sprite; time: number; point: [number, number]; normal: [number, number] }

export type MoveOptions = QueryOptions & {
  /** The direction floors face (default [0, -1]: y-down, floors face up
   * the screen). */
  up?: [number, number]
  /** Largest angle (radians) between a contact normal and `up` that still
   * counts as floor (default 45 degrees). Steeper contacts are walls, and
   * the body slides down them. */
  floorMaxAngle?: number
  /** Most contacts one call slides along (default 6). */
  maxSlides?: number
  /** Gap kept from every surface, layer pixels (default 0.01). */
  skin?: number
  /** How far below the body a floor is pulled to when the motion does not
   * rise (default 0.1; 0 disables): what keeps a walker on a ramp going
   * down, and what decides `floor` at the end of the move - a body that
   * ends higher than this above its floor is airborne, whatever it
   * touched on the way. A rising motion (a jump) never snaps. */
  floorSnap?: number
}

export type MoveResult = {
  /** The displacement the body gets: add it to the body's position. */
  motion: [number, number]
  /** The unit normal of the floor the body ends the move on - within
   * `floorSnap` below it, snapped onto - else null (airborne, or on a
   * slope too steep to stand on). With `floorSnap: 0` it is a floor met
   * during the move instead. */
  floor: [number, number] | null
  /** Whether a wall (a contact steeper than a floor and flatter than a
   * ceiling) or a ceiling was met. */
  wall: boolean
  ceiling: boolean
  /** Every contact met, in order, the floor snap's last. */
  hits: Impact[]
}

export type SpriteLayer = LayerBase & {
  /**
   * Every shown sprite whose rotated rect overlaps the layer-pixel rect
   * (the core BVH overlap query, exact for rotated sprites), unordered -
   * the marquee query: `overlap` over an unrotated rect, sprites only.
   * Node layer only. A world-space query like overlap and sweep: the
   * sprites' world rects, never a screen-size floor (that is `pick`'s).
   */
  pickRect(x: number, y: number, width: number, height: number): Sprite[]
  /**
   * Every shown sprite the ray from (x, y) along (dx, dy) strikes, nearest
   * first, with the distance (layer pixels along the normalized
   * direction), the point on the sprite's edge and the edge normal.
   * `pick` is the point form; this is the shot and the line of sight.
   * Reads the index as of the last flush, the pending batch run first,
   * like pick.
   */
  raycast(x: number, y: number, dx: number, dy: number, opts?: QueryOptions): Hit[]
  /**
   * Every shown sprite the volume touches, each with its deepest contact
   * (Godot's intersect_shape, Unity's OverlapCircle/Box/Capsule: a blast
   * radius, a pickup range, a melee arc), unordered. Sprites are tested
   * as their rotated rects, so any rotation holds; a volume wholly inside
   * a sprite touches it (a sprite is a solid rect to a volume, its
   * push-out the nearest edge's). Same index contract as raycast.
   */
  overlap(volume: Volume, opts?: QueryOptions): Overlap[]
  /**
   * The volume moved by (dx, dy): every shown sprite it touches on the
   * way, at its first touch, earliest first (Godot's cast_motion, Unity's
   * CircleCast/BoxCast: a bullet, a dash). A volume already in contact
   * reports time 0 while the motion closes in, and nothing while it leaves
   * or slides along the contact, which is what lets a slide along a wall
   * proceed. A zero motion touches nothing.
   */
  sweep(volume: Volume, dx: number, dy: number, opts?: QueryOptions): Impact[]
  /**
   * Move a body by (dx, dy) through the layer's sprites, sliding along
   * what it hits (Godot's CharacterBody2D.move_and_slide, the platformer
   * and top-down character mover), as one pure call: no sprite, no
   * velocity state - it takes a volume where the body IS and the motion
   * it WANTS, and returns the motion it gets plus what it touched. The
   * body first pushes out of anything it starts inside, then sweeps and
   * slides up to `maxSlides` times, then, unless the motion rises, snaps
   * down onto a floor within `floorSnap` - the floor it reports is the
   * one it ends on. The loop runs in the spatial core: one call per body
   * per frame. Gravity is the caller's: fold the fall into the motion
   * each frame and zero it while `floor` is set; a walkable floor absorbs
   * the vertical part, so a body never creeps down a slope it can stand
   * on. Colliders are the layer's shown sprites, or `opts.sprites`.
   */
  moveAndSlide(volume: Volume, dx: number, dy: number, opts?: MoveOptions): MoveResult
  _groups: Set<GroupState>
  /** The layer's views, for what draws in place of one of its sprites in
   * every view (a skeleton's stand-in, skeleton.ts). Internal. */
  _views: Views
  /** Set (or with null clear) the stagger on the layer's root: the
   * spacing, in ms, of the enters and exits of the sprites and groups
   * straight under the layer that begin in one frame (SpriteLayerOptions
   * `stagger`). */
  setStagger(ms: number | null): void
  /** Set (or with null clear) the time scale on the layer's root: the
   * rate every sprite and group transition in the layer runs at, with
   * their delays, enters, exits and stagger slots - 0 a pause that leaves
   * the app's UI moving, 1 app time, other values slow or fast motion
   * (SpriteLayerOptions `timeScale`). The nearest declaring node wins:
   * a group or sprite with its own (setTimeScale) keeps its rate inside
   * a frozen layer. A frozen layer asks for no frames; this write brings
   * the one that resumes it.
   * Not covered: frame animations (createAnimation), which are JS clocks
   * on app time unless given this layer as their `clock`, and the app's
   * own onFrame logic, which multiplies its step by `timeRate()`. */
  setTimeScale(scale: number | null): void
  /** The rate the layer's root runs at (setTimeScale); null after
   * dispose, so a stale handle never lets JS motion run on unnoticed. */
  timeRate(): number | null
  /** The core node every sprite and group of the layer sits under: what
   * scopes the layer's queries in the arena shared with 3d scenes. */
  _root: NodeId
  _destroyGroup(group: GroupState, snap?: boolean): void
  /** Whether the layer orders by world y (`orderBy: "y"`). */
  readonly _byY: boolean
  /** Write the outline of a text run's glyphs (rgba 0..1 and a width in
   * world pixels; width 0 for none): internal, the text runs' write
   * (text.ts). An outlined glyph draws from two records of its one node,
   * the outline from `_outlineSlot` and the letter from `_slot`, and the
   * outlines take the lowest of the run's slots: at one order key they all
   * draw before the letters. */
  _outline(sprites: readonly Sprite[], color: readonly [number, number, number, number], width: number): void
}

/** The stored UVs at `at` un-mirrored by the sprite's flags, over the
 * texture the record's atlas index resolved to, with a hull layer's mesh
 * field at `meshAt` (-1 on a quad layer): the frame as the caller gave
 * it, so a frame read back writes back whole. Internal - records.ts
 * reads through it too. */
export function readFrame(data: Float32Array, at: number, sprite: Sprite, texture: TextureId, meshAt: number): Frame {
  let u0 = data[at]!, v0 = data[at + 1]!, u1 = data[at + 2]!, v1 = data[at + 3]!
  let frame: Frame =
    sprite._flipX || sprite._flipY
      ? { texture, u0: sprite._flipX ? u1 : u0, v0: sprite._flipY ? v1 : v0, u1: sprite._flipX ? u0 : u1, v1: sprite._flipY ? v0 : v1 }
      : { texture, u0, v0, u1, v1 }
  let mesh = meshAt < 0 ? undefined : readMesh(data, meshAt)
  if (mesh !== undefined) frame.mesh = mesh
  return frame
}

/** Fill the shared transform scratch: xy translation, z rotation, xy scale
 * (a sprite's scale is its w/h - every sprite is a scaled unit quad). */
function fillTransform(x: number, y: number, rot: number, sx: number, sy: number): void {
  let half = rot / 2
  TRANSFORM[0] = x
  TRANSFORM[1] = y
  TRANSFORM[2] = 0
  TRANSFORM[3] = 0
  TRANSFORM[4] = 0
  TRANSFORM[5] = Math.sin(half)
  TRANSFORM[6] = Math.cos(half)
  TRANSFORM[7] = sx
  TRANSFORM[8] = sy
  TRANSFORM[9] = 1
}

// The core mover's options, refilled per call (the binding reads it
// synchronously); `up` is the 2d direction lifted into the plane.
const MOVE_OPTIONS: CoreMoveOptions & { up: [number, number, number] } = { up: [0, -1, 0] }

/** Pack a 2d volume into the core's scratch at z = 0: a circle is a
 * capsule with a == b, a rect a "box" turned about z. Returns the kind. */
function packVolume(volume: Volume, site: string): "capsule" | "box" {
  if ("width" in volume) {
    if (!(volume.width >= 0 && volume.height >= 0)) {
      throw new Error(site + ": width and height must be >= 0, got " + volume.width + " x " + volume.height)
    }
    let half = (volume.rotation ?? 0) / 2
    BOX[0] = volume.x + volume.width / 2
    BOX[1] = volume.y + volume.height / 2
    BOX[2] = 0
    BOX[3] = volume.width / 2
    BOX[4] = volume.height / 2
    BOX[5] = BOX_HALF_DEPTH
    BOX[6] = 0
    BOX[7] = 0
    BOX[8] = Math.sin(half)
    BOX[9] = Math.cos(half)
    return "box"
  }
  if (!(volume.radius >= 0)) throw new Error(site + ": radius must be >= 0, got " + volume.radius)
  if ("x" in volume) {
    CAPSULE[0] = volume.x
    CAPSULE[1] = volume.y
    CAPSULE[3] = volume.x
    CAPSULE[4] = volume.y
  } else {
    CAPSULE[0] = volume.ax
    CAPSULE[1] = volume.ay
    CAPSULE[3] = volume.bx
    CAPSULE[4] = volume.by
  }
  CAPSULE[2] = 0
  CAPSULE[5] = 0
  CAPSULE[6] = volume.radius
  return "capsule"
}

/** Compose and push a node-backed sprite's local transform - through the
 * node's transition declaration, so with one set (setTransition)
 * the write is a target the core animates toward. */
function writeTransform(sprite: Sprite): void {
  fillTransform(sprite._x, sprite._y, sprite._rot, sprite._w, sprite._h)
  spatial.writeTransform(sprite.node!, TRANSFORM)
}

/** A sprite's anchor on one axis: its own, else its frame's, else the
 * center. */
function anchorOf(own: number | null, frame: number | undefined): number {
  return own ?? frame ?? 0.5
}

/** The near edge (left or top) of a sprite's untrimmed box about its
 * anchor on one axis, box units: the box mirrors about the anchor under a
 * flip. */
function boxEdge(anchor: number, flip: boolean): number {
  return flip ? anchor - 1 : -anchor
}

/** Validate a node layer sprite's own anchor (throws - the dev
 * validation policy): a finite number or null on each axis. The record
 * layer refuses the keys outright (records.ts). */
function checkAnchor(verb: string, ownX: number | null | undefined, ownY: number | null | undefined): void {
  // Number.isFinite is false for a non-number as well.
  if (ownX != null && !Number.isFinite(ownX)) throw new Error(`${verb}: anchorX must be a finite number or null, got ${ownX}`)
  if (ownY != null && !Number.isFinite(ownY)) throw new Error(`${verb}: anchorY must be a finite number or null, got ${ownY}`)
}

/** Point a sprite node's index box at its untrimmed box about the anchor
 * (`left`/`top` its near edges, box units): the column picking, the
 * queries and view culling read. Under a ceiling (`capped`, maxScreenPx
 * on) the drawn quad shrinks toward the anchor, so the index box is the
 * hull of the box and the anchor point: the same box for an anchor inside
 * the box, a larger one for an anchor outside it. */
function setBoxBounds(node: NodeId, left: number, top: number, capped: boolean): void {
  if (left === -0.5 && top === -0.5) {
    spatial.setBounds(node, COLUMN_BOUNDS)
    return
  }
  // The anchor is the origin of these box units.
  PLACED_BOUNDS[0] = capped ? Math.min(left, 0) : left
  PLACED_BOUNDS[1] = capped ? Math.min(top, 0) : top
  PLACED_BOUNDS[3] = capped ? Math.max(left + 1, 0) : left + 1
  PLACED_BOUNDS[4] = capped ? Math.max(top + 1, 0) : top + 1
  spatial.setBounds(node, PLACED_BOUNDS)
}

/**
 * Create a sprite layer over its atlases: the list of sheets (createAtlas
 * records, or `{ texture, width, height }` literals) every frame written
 * to it must come from, bound together as ONE draw - up to
 * `limits.maxTextureUnits` of them (16 on every GLES 3.0 device), of any
 * sizes and sampler states, interleaving freely in draw order. It
 * renders nothing by itself: `layer.createView({ width, height })` (or a
 * `<SpriteLayer>` / `<View2d>`) is where it shows, once or many times.
 * Disposed automatically with the owning reactive scope (opt out with
 * `{ autoFree: false }`); the atlases are NOT owned - dispose them
 * yourself (they commonly outlive layers).
 */
export function createSpriteLayer(atlases: Atlas[], opts?: SpriteLayerOptions): SpriteLayer {
  let atlasIndex = checkAtlases("createSpriteLayer", atlases)
  let capacity = opts?.capacity ?? 1024
  if (!(capacity > 0 && Number.isInteger(capacity))) {
    throw new Error(`createSpriteLayer: capacity must be a positive integer, got ${capacity}`)
  }
  let cellSize = cullCellSize("createSpriteLayer", opts?.cull, true)
  // Refused before the root node exists, so a bad option leaks nothing.
  checkTimeScale(opts?.timeScale, "createSpriteLayer")
  let label = opts?.label ?? "sprites"
  let tint = opts?.tint ?? [1, 1, 1, 1]
  checkTint("createSpriteLayer", tint)
  let material = opts?.material ?? unlit()
  checkAtlases("createSpriteLayer", atlases, materialSamplers(material))
  // The params every view seeds: the material's, the layer's over them,
  // merged as setParams writes land so a later view starts current.
  let params: ShaderParams = { ...material.params, ...opts?.params }
  let pose: BufferId = createBuffer(capacity * POSE_FLOATS * 4, { label: `${label}-pose`, autoFree: false })
  // The sprite records: JS-written through the sprite verbs (writeSprite),
  // records()/updateRecords for a bulk restyle, published by the flush as
  // the dirty slot range under any order (each view's draw list gathers
  // from the core's mirror).
  // A hull layer appends the frame's mesh field to every sprite record.
  let hull = hasMeshAtlas(atlases)
  // The frame a sprite added without one shows, cut once: over a hull
  // atlas it carries the whole sheet's mesh, which costs a scan.
  let wholeSheet: Frame | undefined
  let defaultFrame = (): Frame => (wholeSheet ??= fullFrame(atlases[0]!))
  let stride = SPRITE_FLOATS + (hull ? MESH_FLOATS : 0)
  let sprites = createRecordStream(stride * Float32Array.BYTES_PER_ELEMENT, capacity, { label: `${label}-sprites`, autoFree: false })
  // The material's style streams, after the layer's own: the same
  // publish, the same growth.
  let styles = createStyleStreams(material, capacity, label)
  // A culled layer's pose slots carry each sprite's cull box beside its
  // pose: what the core's cell index culls by.
  if (cellSize !== undefined) spatial.setInstanceBoxes(pose, true)
  let gpu = material.pipeline(atlases, [POSE_ATTRIBUTES, hull ? [...SPRITE_ATTRIBUTES, ...MESH_ATTRIBUTES] : SPRITE_ATTRIBUTES], label, hull)
  // The sprites with a screen-size clamp (either bound on): while empty, a
  // pick is the raycast alone, with no exact test. How far a floored one
  // draws beyond its box is the core's (spatial.setScreenClamp), derived
  // from its pose at each flush and in native motion, so a group's
  // per-axis scale counts and no JS runs per sprite.
  let clamped = new Set<SpriteState>()
  // A material whose stage clamps by bounds of its own (Material.clampSide)
  // reads the core's clamp side on every sprite, not only on one with a
  // floor or a ceiling.
  let ownClamp = material.clampSide === true
  // The clamp the core knows: the sprite's own bounds, and under such a
  // material a ceiling no quad reaches when the sprite has none, so the
  // core stages the side the stage reads.
  let clampNode = (sprite: SpriteState) => {
    let at = sprite._slot * stride
    let max = spriteData[at + SPRITE_MAX_PX_FIELD]!
    spatial.setScreenClamp(sprite.node!, spriteData[at + SPRITE_MIN_PX_FIELD]!, ownClamp && max === 0 ? UNREACHED_CEILING_PX : max)
  }
  // The pair check against the STORED bounds, before any write lands: a
  // ceiling set alone must not drop below the floor already there.
  let checkClamp = (verb: string, sprite: SpriteState, opts: SpriteOptions): void => {
    if (opts.minScreenPx === undefined && opts.maxScreenPx === undefined) return
    let at = sprite._slot * stride
    checkScreenSize(verb, opts.minScreenPx ?? spriteData[at + SPRITE_MIN_PX_FIELD]!, opts.maxScreenPx ?? spriteData[at + SPRITE_MAX_PX_FIELD]!)
  }

  let disposed = false
  let scheduled = false
  let published = 0
  // The publish pass of every frame runs the pending flush ahead of the
  // paint, so a write made anywhere in the frame's JS is in that frame's
  // picture; the microtask stays for writes made outside a frame.
  // Registered outside any owner: dispose unhooks it (an autoFree: false
  // layer outlives the owner it was created in).
  let unhook = runWithOwner(null, () =>
    onBeforeRender(
      () => {
        if (scheduled) flush()
      },
      { publish: true },
    ),
  )

  // Slot allocation: freed slots recycle, the high-water mark is the
  // published instance count (a freed slot's pose zeroes - zero scale
  // collapses the instance - so holes draw nothing).
  let highWater = 0
  let freeSlots: number[] = []
  // Destroyed handles still leaving in the core (see onFreed): a sprite's
  // slot stays taken until the core says it is gone; dispose frees them.
  let leaving = new Set<NodeId>()
  let gpuCapacity = capacity
  let spriteData = new Float32Array(sprites.bytes.buffer)
  let byNode = new Map<NodeId, SpriteState>()
  // The layer's root node (identity): parentless sprites and groups hang
  // off it, so a query scoped to it sees exactly this layer.
  fillTransform(0, 0, 0, 1, 1)
  let root = spatial.createNode(TRANSFORM, true)
  let filter: QueryFilter = { root }
  if (opts?.stagger !== undefined) spatial.setTransition(root, { stagger: opts.stagger })
  if (opts?.timeScale != null) spatial.setTimeScale(root, opts.timeScale)
  // Refill the layer's one filter for a query: the root always, the
  // include-list as the sprites' nodes when given.
  let queryFilter = (opts: QueryOptions | undefined, site: string): void => {
    if (opts?.sprites === undefined) {
      filter.nodes = undefined
      return
    }
    let nodes: NodeId[] = []
    for (let sprite of opts.sprites) {
      if (sprite.layer !== layer) throw new Error(site + ": a sprite in `sprites` belongs to another layer")
      nodes.push(sprite.node!)
    }
    filter.nodes = nodes
  }
  let impactOf = (h: CoreImpact): Impact | null => {
    let sprite = byNode.get(h.node)
    if (!sprite) return null
    return { sprite, time: h.time, point: [h.point[0], h.point[1]], normal: [h.normal[0], h.normal[1]] }
  }

  let flush = () => {
    scheduled = false
    if (disposed) return
    if (sprites.dirty) sprites.publish(false, highWater)
    for (let s of styles) if (s.stream.dirty) s.stream.publish(false, highWater)
    if (published !== highWater) {
      views.setCount(highWater)
      published = highWater
    }
    // The core recomputes moved subtrees and publishes every dirty pose
    // slot as one coalesced write per buffer.
    spatial.flush()
  }

  // The instance buffers in pipeline order after the corners: the pose, the
  // sprite records, the material's style streams.
  let buffers = (): BufferId[] => [pose, sprites.buffer, ...styles.map(s => s.stream.buffer)]
  // Grow every instance buffer to `next` slots: the pose sinks move in one
  // retargetRecords call (the whole used range republishes at the next
  // flush), the record streams grow into replacements marked whole, which
  // the next flush publishes. The entries hold the old buffers alive until
  // the swaps land, so the destroys are safe to issue right after.
  let grow = (next: number) => {
    let oldPose = pose
    pose = createBuffer(next * POSE_FLOATS * 4, { label: `${label}-pose`, autoFree: false })
    spatial.retargetRecords(oldPose, pose)
    let oldSprites = sprites.grow(next)
    spriteData = new Float32Array(sprites.bytes.buffer)
    let oldStyles = styles.map(s => growStyle(s, next))
    views.setBuffers(buffers())
    destroyBuffer(oldPose)
    destroyBuffer(oldSprites)
    for (let old of oldStyles) destroyBuffer(old)
    gpuCapacity = next
  }

  // The index box from the handle's anchor, flips and ceiling (the box
  // block below and a ceiling turning on or off).
  let placeBounds = (sprite: SpriteState) => {
    let left = boxEdge(anchorOf(sprite._anchorX, sprite._frameAnchorX), sprite._flipX)
    let top = boxEdge(anchorOf(sprite._anchorY, sprite._frameAnchorY), sprite._flipY)
    setBoxBounds(sprite.node!, left, top, spriteData[sprite._slot * stride + SPRITE_MAX_PX_FIELD]! > 0)
  }

  // A slot for a record: a freed one, else the next, growing the buffers.
  let takeSlot = (): number => {
    let slot = freeSlots.pop() ?? highWater++
    if (slot >= gpuCapacity) grow(gpuCapacity * 2)
    return slot
  }
  let freeSlotsOf = (slot: number, outlineSlot: number | null) => {
    freeSlots.push(slot)
    if (outlineSlot !== null) freeSlots.push(outlineSlot)
  }

  // The outline record of an outlined glyph: the letter's, with the sign
  // that draws the outline alone.
  let writeOutlineRecord = (slot: number, outlineSlot: number) => {
    let at = outlineSlot * stride
    spriteData.copyWithin(at, slot * stride, (slot + 1) * stride)
    spriteData[at + SPRITE_OUTLINE_FIELD] = -spriteData[at + SPRITE_OUTLINE_FIELD]!
    spriteData[at + SPRITE_OUTLINE_ALPHA_FIELD] = -spriteData[at + SPRITE_OUTLINE_ALPHA_FIELD]!
    sprites.mark(outlineSlot, outlineSlot + 1)
  }

  // Give the outlines of `run` the lowest of the slots it holds: every
  // letter in one of those trades it for the slot of an outline above it.
  // Both go in slot order, so letters that all move keep their order.
  let orderOutlines = (run: readonly SpriteState[]) => {
    let slots = run.flatMap(s => [s._slot, s._outlineSlot!]).sort((a, b) => a - b)
    let firstLetter = slots[run.length]!
    let letters = run.filter(s => s._slot < firstLetter).sort((a, b) => a._slot - b._slot)
    if (letters.length === 0) return
    let outlines = run.filter(s => s._outlineSlot! >= firstLetter).sort((a, b) => a._outlineSlot! - b._outlineSlot!)
    for (let [i, letter] of letters.entries()) {
      let outline = outlines[i]!
      let low = letter._slot
      let high = outline._outlineSlot!
      spriteData.copyWithin(high * stride, low * stride, (low + 1) * stride)
      sprites.mark(high, high + 1)
      for (let style of styles) copyStyle(style, low, high)
      letter._slot = high
      outline._outlineSlot = low
    }
    // The outline records follow from the letters', which all stand now.
    for (let sprite of new Set([...letters, ...outlines])) {
      for (let style of styles) copyStyle(style, sprite._slot, sprite._outlineSlot!)
      spatial.bindPoseRecord(sprite.node!, pose, sprite._slot, sprite._outlineSlot!)
    }
  }

  // `shape`: the written frame's frameShape (PLAIN_FRAME without a
  // frame), checked by the caller, with OWN_ANCHOR set when the write
  // carries an own anchor key (checked by the caller too). A sprite's
  // first write (addSprite) finds the box zeroed and the index box the
  // centered column, the default box's state.
  let writeSprite = (sprite: SpriteState, opts: SpriteOptions, atlas: number, shape: number) => {
    let at = sprite._slot * stride
    let changed = false
    // Whether the index box moves: set below by a moved anchor, a flip of
    // an off-center one, or a ceiling coming on or off.
    let bounds = false
    let flipX = opts.flipX !== undefined && opts.flipX !== sprite._flipX
    let flipY = opts.flipY !== undefined && opts.flipY !== sprite._flipY
    if (flipX) sprite._flipX = !sprite._flipX
    if (flipY) sprite._flipY = !sprite._flipY
    let frame = opts.frame
    if (frame !== undefined) {
      writeFrame(spriteData, at, frame.u0, frame.v0, frame.u1, frame.v1, sprite._flipX, sprite._flipY)
      spriteData[at + SPRITE_ATLAS_FIELD] = atlas
      if (hull) writeMesh(spriteData, at + SPRITE_FLOATS, frame)
      changed = true
    } else if (flipX || flipY) {
      // No new frame: toggle the changed axes on the stored UVs.
      writeFrame(spriteData, at, spriteData[at]!, spriteData[at + 1]!, spriteData[at + 2]!, spriteData[at + 3]!, flipX, flipY)
      changed = true
    }
    // The box: the anchor, the trim and the flips composed. The
    // flipbook path (a plain frame per write on a sprite with the default
    // box) leaves at the first test, with one read of the handle: a
    // centered, untrimmed box is zeros under any flip. The anchor rule
    // (own ?? frame ?? center, anchorOf) and the edge rule (boxEdge) are
    // spelled inline.
    if ((sprite._placedBox || shape !== PLAIN_FRAME) && (frame !== undefined || shape !== PLAIN_FRAME || flipX || flipY)) {
      // What the write brings: a new frame its own anchor and trim, read
      // again only from a frame that has them, and its own anchor keys.
      let placed = frame !== undefined && (shape & (FRAME_ANCHORED | FRAME_TRIMMED)) !== 0
      let frameAx = frame === undefined ? sprite._frameAnchorX : placed ? frame.anchorX : undefined
      let frameAy = frame === undefined ? sprite._frameAnchorY : placed ? frame.anchorY : undefined
      let trim = frame === undefined ? sprite._trim : placed ? frame.trim : undefined
      let ownX = (shape & OWN_ANCHOR) === 0 ? undefined : opts.anchorX
      let ownY = (shape & OWN_ANCHOR) === 0 ? undefined : opts.anchorY
      // The trim by value against the handle's own copy.
      let kept = sprite._trim
      let sameTrim =
        trim === kept ||
        (trim !== undefined &&
          kept !== undefined &&
          trim.x0 === kept.x0 &&
          trim.y0 === kept.y0 &&
          trim.x1 === kept.x1 &&
          trim.y1 === kept.y1)
      let anchorMoves = ownX !== undefined || ownY !== undefined || frameAx !== sprite._frameAnchorX || frameAy !== sprite._frameAnchorY
      if (flipX || flipY || anchorMoves || !sameTrim) {
        // The box as it stood: the anchor and the flips it was composed
        // with (the flips above already toggled the handle's).
        let oldFlipX = sprite._flipX !== flipX
        let oldFlipY = sprite._flipY !== flipY
        let oldAx = sprite._anchorX ?? sprite._frameAnchorX ?? 0.5
        let oldAy = sprite._anchorY ?? sprite._frameAnchorY ?? 0.5
        sprite._frameAnchorX = frameAx
        sprite._frameAnchorY = frameAy
        if (!sameTrim) {
          if (trim === undefined) sprite._trim = undefined
          else if (kept === undefined) sprite._trim = { x0: trim.x0, y0: trim.y0, x1: trim.x1, y1: trim.y1 }
          else (kept.x0 = trim.x0), (kept.y0 = trim.y0), (kept.x1 = trim.x1), (kept.y1 = trim.y1)
        }
        if (ownX !== undefined) sprite._anchorX = ownX
        if (ownY !== undefined) sprite._anchorY = ownY
        sprite._placedBox =
          sprite._anchorX !== null || sprite._anchorY !== null || frameAx !== undefined || frameAy !== undefined || trim !== undefined
        let ax = sprite._anchorX ?? frameAx ?? 0.5
        let ay = sprite._anchorY ?? frameAy ?? 0.5
        writeBox(spriteData, at + SPRITE_BOX_FIELD, ax, ay, sprite._trim, sprite._flipX, sprite._flipY)
        changed = true
        // The index box follows the untrimmed box about the anchor: only
        // a moved anchor or a flip of an off-center one moves it.
        let left = sprite._flipX ? ax - 1 : -ax
        let top = sprite._flipY ? ay - 1 : -ay
        if (left !== (oldFlipX ? oldAx - 1 : -oldAx) || top !== (oldFlipY ? oldAy - 1 : -oldAy)) bounds = true
      }
    }
    if (opts.tint !== undefined) {
      spriteData[at + 4] = opts.tint[0]
      spriteData[at + 5] = opts.tint[1]
      spriteData[at + 6] = opts.tint[2]
      spriteData[at + 7] = opts.tint[3]
      changed = true
    }
    if (opts.renderOrder !== undefined) {
      spriteData[at + SPRITE_KEY_FIELD] = opts.renderOrder
      changed = true
    }
    // The clamp the core knows: a floored sprite draws beyond its box when
    // zoomed out, so the core holds the floor and derives the reach its
    // cell carries (no view culls it early) and the pick's radius
    // (screenReach); a sprite with a floor or a ceiling is the one the
    // core computes a clamp side for, every other pays nothing for it.
    let clampMoved =
      (opts.minScreenPx !== undefined && opts.minScreenPx !== spriteData[at + SPRITE_MIN_PX_FIELD]) ||
      (opts.maxScreenPx !== undefined && opts.maxScreenPx !== spriteData[at + SPRITE_MAX_PX_FIELD])
    if (opts.minScreenPx !== undefined) {
      spriteData[at + SPRITE_MIN_PX_FIELD] = opts.minScreenPx
      changed = true
    }
    if (opts.maxScreenPx !== undefined) {
      // A ceiling coming on or off grows or shrinks the index box of an
      // anchor outside the box (setBoxBounds).
      if (opts.maxScreenPx > 0 !== (spriteData[at + SPRITE_MAX_PX_FIELD]! > 0)) bounds = true
      spriteData[at + SPRITE_MAX_PX_FIELD] = opts.maxScreenPx
      changed = true
    }
    if (changed) {
      sprites.mark(sprite._slot, sprite._slot + 1)
      if (sprite._outlineSlot !== null) writeOutlineRecord(sprite._slot, sprite._outlineSlot)
    }
    if (bounds) placeBounds(sprite)
    if (clampMoved) clampNode(sprite)
    if (spriteData[at + SPRITE_MIN_PX_FIELD]! > 0 || spriteData[at + SPRITE_MAX_PX_FIELD]! > 0) clamped.add(sprite)
    else clamped.delete(sprite)
  }

  let views = createViews({
    label,
    root,
    culls: cellSize !== undefined,
    pose: () => pose,
    pipeline: gpu.pipeline,
    corners: gpu.corners,
    vertexCount: gpu.vertexCount,
    textures: { ...atlasBindings(atlases.map(a => a.texture)), ...material.textures },
    buffers,
    count: () => published,
    tint: () => tint,
    params: () => params,
    pick: (x, y, zoom) => layer.pick(x, y, zoom),
    nearest: hasNearestAtlas(atlases),
    // The order every view entry declares: "y" on world y in the pose
    // record (slot 0), "renderOrder" on the app-owned key in the sprite
    // record (slot 1); either way each view's draw list gathers every
    // buffer under its one order. The cells index the pose slots' cull
    // boxes, beside any key.
    order: {
      ...(opts?.orderBy === "y" && { instanceOrder: { field: POSE_Y_FIELD } }),
      ...(opts?.orderBy === "renderOrder" && { instanceOrder: { field: SPRITE_KEY_FIELD, buffer: 2 } }),
      ...(cellSize !== undefined && { cells: { size: cellSize, margin: material.cullMargin, cull: true } }),
    },
  })

  let layer: SpriteLayer = {
    atlases,
    material,
    get count() {
      return byNode.size
    },
    setTint(next) {
      if (disposed) return
      checkTint("setTint", next)
      tint = next
      views.setTint(next)
    },
    setParams(next) {
      if (disposed) return
      checkParams("setParams", next)
      Object.assign(params, next)
      views.setParams(next)
    },
    createView(vopts) {
      if (disposed) throw new Error("createView: layer is disposed")
      return views.create(vopts)
    },
    pick(x, y, zoom = 1) {
      // The index reads as of the last core flush; run any pending batch
      // first so a write followed by a pick sees the write.
      if (scheduled) flush()
      filter.nodes = undefined
      if (!(zoom > 0)) throw new Error(`pick: zoom must be positive, got ${zoom}`)
      let out: Sprite[] = []
      RAY_ORIGIN[0] = x
      RAY_ORIGIN[1] = y
      RAY_ORIGIN[2] = PICK_RAY_START
      RAY_DIR[0] = 0
      RAY_DIR[1] = 0
      RAY_DIR[2] = 1
      if (clamped.size === 0) {
        for (let hit of spatial.raycast(RAY_ORIGIN, RAY_DIR, filter)) {
          let sprite = byNode.get(hit.node)
          if (sprite) out.push(sprite)
        }
      } else {
        // A clamped sprite draws at another size than its index column:
        // larger under a floor, smaller under a ceiling. The candidates
        // are every column containing the point (the ray) plus, when a
        // floor is on, every column within the widest floor's reach of it
        // (the core's screenReach over the floored sprites' poses staged at
        // the last flush, which the pick ran first; a
        // box overlap - a SURFACE contact in the core, so a box lying
        // inside a big column reports nothing, which is why the ray stays
        // in the union), each then tested exactly against its drawn box:
        // the world pose from the node's world matrix (the in-flight pose,
        // every group's scale, mirror and shear composed), scaled by its
        // clamp at this zoom over its clamp side - what the vertex stage
        // draws.
        let candidates = new Set<NodeId>()
        for (let hit of spatial.raycast(RAY_ORIGIN, RAY_DIR, filter)) candidates.add(hit.node)
        let reach = spatial.screenReach(root)
        if (reach > 0) {
          let half = reach / zoom
          packVolume({ x: x - half, y: y - half, width: 2 * half, height: 2 * half }, "pick")
          for (let hit of spatial.overlap("box", BOX, filter)) candidates.add(hit.node)
        }
        for (let node of candidates) {
          let sprite = byNode.get(node)
          if (!sprite) continue
          spatial.worldMatrix(sprite.node!, WORLD)
          let at = sprite._slot * stride
          let min = spriteData[at + SPRITE_MIN_PX_FIELD]!
          let max = spriteData[at + SPRITE_MAX_PX_FIELD]!
          // The side the clamp measures, the core's (the one the stage
          // reads off the pose record), read for a clamped candidate only.
          let scale = min > 0 || max > 0 ? screenSizeScale(spatial.clampSide(sprite.node!), zoom, min, max) : 1
          let left = boxEdge(anchorOf(sprite._anchorX, sprite._frameAnchorX), sprite._flipX)
          let top = boxEdge(anchorOf(sprite._anchorY, sprite._frameAnchorY), sprite._flipY)
          if (pointInPlacedBox(x, y, WORLD, left, top, scale)) out.push(sprite)
        }
      }
      // Topmost first: higher slot = drawn later = on top, and under
      // orderBy the key first (a stable sort over the slot order).
      out.sort((a, b) => b._slot - a._slot)
      if (opts?.orderBy === "renderOrder") {
        out.sort((a, b) => spriteData[b._slot * stride + SPRITE_KEY_FIELD]! - spriteData[a._slot * stride + SPRITE_KEY_FIELD]!)
      } else if (opts?.orderBy === "y") {
        let y = new Map<Sprite, number>()
        for (let sprite of out) {
          spatial.worldMatrix(sprite.node!, WORLD)
          y.set(sprite, WORLD[13]!)
        }
        out.sort((a, b) => y.get(b)! - y.get(a)!)
      }
      return out
    },
    pickRect(x, y, width, height) {
      let out: Sprite[] = []
      for (let hit of layer.overlap({ x, y, width, height })) out.push(hit.sprite)
      return out
    },
    raycast(x, y, dx, dy, opts) {
      if (scheduled) flush()
      RAY_ORIGIN[0] = x
      RAY_ORIGIN[1] = y
      RAY_ORIGIN[2] = 0
      RAY_DIR[0] = dx
      RAY_DIR[1] = dy
      RAY_DIR[2] = 0
      queryFilter(opts, "raycast")
      let out: Hit[] = []
      for (let h of spatial.raycast(RAY_ORIGIN, RAY_DIR, filter)) {
        let sprite = byNode.get(h.node)
        if (sprite) out.push({ sprite, distance: h.distance, point: [h.point[0], h.point[1]], normal: [h.normal[0], h.normal[1]] })
      }
      return out
    },
    overlap(volume, opts) {
      if (scheduled) flush()
      let kind = packVolume(volume, "overlap")
      queryFilter(opts, "overlap")
      let out: Overlap[] = []
      for (let h of spatial.overlap(kind, kind === "box" ? BOX : CAPSULE, filter)) {
        let sprite = byNode.get(h.node)
        if (sprite) out.push({ sprite, point: [h.point[0], h.point[1]], normal: [h.normal[0], h.normal[1]], depth: h.depth })
      }
      return out
    },
    sweep(volume, dx, dy, opts) {
      if (scheduled) flush()
      let kind = packVolume(volume, "sweep")
      MOTION[0] = dx
      MOTION[1] = dy
      MOTION[2] = 0
      queryFilter(opts, "sweep")
      let out: Impact[] = []
      for (let h of spatial.sweep(kind, kind === "box" ? BOX : CAPSULE, MOTION, filter)) {
        let impact = impactOf(h)
        if (impact) out.push(impact)
      }
      return out
    },
    moveAndSlide(volume, dx, dy, opts) {
      if (scheduled) flush()
      let kind = packVolume(volume, "moveAndSlide")
      MOTION[0] = dx
      MOTION[1] = dy
      MOTION[2] = 0
      queryFilter(opts, "moveAndSlide")
      let up = opts?.up ?? UP_2D
      MOVE_OPTIONS.up[0] = up[0]
      MOVE_OPTIONS.up[1] = up[1]
      MOVE_OPTIONS.floorMaxAngle = opts?.floorMaxAngle
      MOVE_OPTIONS.maxSlides = opts?.maxSlides
      MOVE_OPTIONS.skin = opts?.skin
      MOVE_OPTIONS.floorSnap = opts?.floorSnap
      let r = spatial.moveAndSlide(kind, kind === "box" ? BOX : CAPSULE, MOTION, MOVE_OPTIONS, filter)
      let hits: Impact[] = []
      for (let h of r.hits) {
        let impact = impactOf(h)
        if (impact) hits.push(impact)
      }
      return {
        motion: [r.motion[0], r.motion[1]],
        floor: r.floor === null ? null : [r.floor[0], r.floor[1]],
        wall: r.wall,
        ceiling: r.ceiling,
        hits,
      }
    },
    dispose() {
      if (disposed) return
      disposed = true
      unhook()
      for (let sprite of byNode.values()) {
        sprite.layer = null
        declared.delete(sprite.node!)
        spatial.destroyNode(sprite.node!)
      }
      byNode.clear()
      for (let group of layer._groups) {
        group.layer = null
        group._onDestroy?.()
        declared.delete(group.node)
        spatial.destroyNode(group.node)
      }
      layer._groups.clear()
      clamped.clear()
      // Corpses mid-exit go now: their slots must not outlive the buffer.
      for (let node of leaving) {
        freeing.delete(node)
        spatial.destroyNode(node)
      }
      leaving.clear()
      spatial.destroyNode(root)
      // Let the core emit its final slot-zeroing writes while the pose
      // buffer still exists, then free everything.
      spatial.flush()
      views.dispose()
      destroyBuffer(pose)
      sprites.destroy()
      for (let s of styles) s.stream.destroy()
    },
    _add(opts) {
      if (disposed) throw new Error("addSprite: layer is disposed")
      // The fields bag with its defaults - renderOrder and the clamp at 0
      // explicitly, since a recycled slot holds the previous occupant's
      // values otherwise - resolved before a slot or node is taken, so a
      // bad frame allocates nothing. An absent key and an explicit
      // undefined both take the default (the options convention
      // everywhere; a plain spread would let undefined win).
      let fields: SpriteOptions = {
        ...opts,
        frame: opts?.frame ?? defaultFrame(),
        tint: opts?.tint ?? [1, 1, 1, 1],
        renderOrder: opts?.renderOrder ?? 0,
        minScreenPx: opts?.minScreenPx ?? 0,
        maxScreenPx: opts?.maxScreenPx ?? 0,
      }
      checkAnchor("addSprite", fields.anchorX, fields.anchorY)
      // The frame's check runs before a slot or node is taken (frameIndex
      // throws for a frame from an undeclared sheet); its shape goes to
      // writeSprite.
      let shape = frameShape(fields.frame)
      if (shape === NOT_A_FRAME) throw new Error(`addSprite: not a frame, got ${JSON.stringify(fields.frame)}`)
      if (fields.anchorX !== undefined || fields.anchorY !== undefined) shape |= OWN_ANCHOR
      let atlas = frameIndex("addSprite", atlasIndex, fields.frame!)
      if (opts?.parent && opts.parent.layer !== layer) throw new Error("addSprite: parent group belongs to another layer")
      let slot = takeSlot()
      let sprite: SpriteState = {
        layer,
        node: null,
        _slot: slot,
        _outlineSlot: null,
        _x: opts?.x ?? 0,
        _y: opts?.y ?? 0,
        _w: opts?.w ?? 0,
        _h: opts?.h ?? 0,
        _rot: opts?.rotation ?? 0,
        _flipX: false,
        _flipY: false,
        _anchorX: null,
        _anchorY: null,
        _frameAnchorX: undefined,
        _frameAnchorY: undefined,
        _trim: undefined,
        _placedBox: false,
        _visible: opts?.visible ?? true,
        _parent: opts?.parent ?? null,
        _transition: null,
      }
      fillTransform(sprite._x, sprite._y, sprite._rot, sprite._w, sprite._h)
      let node = spatial.createNode(TRANSFORM, sprite._visible)
      sprite.node = node
      if (opts?.parent) {
        spatial.setParent(node, opts.parent.node)
        opts.parent._children.add(sprite)
      } else {
        spatial.setParent(node, root)
      }
      spatial.setBounds(node, COLUMN_BOUNDS)
      spatial.bindPoseRecord(node, pose, slot)
      byNode.set(node, sprite)
      // The default box's state (a recycled slot holds the previous
      // occupant's box); the first write moves it as for any write. The
      // floor and the ceiling likewise: the fresh node holds neither, and
      // the write sets the node's when a field changes.
      spriteData.fill(0, slot * stride + SPRITE_BOX_FIELD, slot * stride + SPRITE_BOX_FIELD + 4)
      spriteData[slot * stride + SPRITE_MIN_PX_FIELD] = 0
      spriteData[slot * stride + SPRITE_MAX_PX_FIELD] = 0
      writeSprite(sprite, fields, atlas, shape)
      if (ownClamp) clampNode(sprite)
      // No outline until a text run sets one: a recycled slot would
      // otherwise leak the previous occupant's. The material's sprites
      // slots start over for the same reason.
      spriteData.fill(0, slot * stride + SPRITE_OUTLINE_FIELD, slot * stride + SPRITE_OUTLINE_FIELD + OUTLINE_FLOATS)
      for (let style of styles) blankStyle(style, slot)
      layer._schedule()
      return sprite
    },
    _byY: opts?.orderBy === "y",
    _outline(run, color, width) {
      // A dead handle's slot may be another sprite's now.
      let glyphs = run.filter(s => s.layer !== null) as SpriteState[]
      if (glyphs.length === 0) return
      let outlined = width > 0
      let taken = false
      for (let sprite of glyphs) {
        if (outlined === (sprite._outlineSlot !== null)) continue
        if (outlined) {
          taken = true
          sprite._outlineSlot = takeSlot()
          for (let style of styles) copyStyle(style, sprite._slot, sprite._outlineSlot)
          spatial.bindPoseRecord(sprite.node!, pose, sprite._slot, sprite._outlineSlot)
        } else {
          freeSlots.push(sprite._outlineSlot!)
          sprite._outlineSlot = null
          spatial.bindPoseRecord(sprite.node!, pose, sprite._slot)
        }
      }
      if (taken) orderOutlines(glyphs)
      for (let sprite of glyphs) {
        let at = sprite._slot * stride
        spriteData[at + SPRITE_OUTLINE_FIELD] = width
        spriteData.set(color, at + SPRITE_OUTLINE_FIELD + 1)
        spriteData[at + SPRITE_OUTLINE_ALPHA_FIELD] = -color[3]
        sprites.mark(sprite._slot, sprite._slot + 1)
        if (sprite._outlineSlot !== null) writeOutlineRecord(sprite._slot, sprite._outlineSlot)
      }
      layer._schedule()
    },
    _write(sprite, opts) {
      checkClamp("setSprite", sprite, opts)
      // The frame's check, before ANY field lands (pose included), so a
      // bad frame (or one from an undeclared sheet, frameIndex) leaves the
      // sprite as it was. Inline: the flipbook path runs it per sprite.
      let frame = opts.frame
      let shape = PLAIN_FRAME
      let atlas = -1
      if (frame !== undefined) {
        shape = frameShape(frame)
        if (shape === NOT_A_FRAME) throw new Error(`setSprite: not a frame, got ${JSON.stringify(frame)}`)
        atlas = frameIndex("setSprite", atlasIndex, frame)
      }
      let ownX = opts.anchorX
      let ownY = opts.anchorY
      if (ownX !== undefined || ownY !== undefined) {
        checkAnchor("setSprite", ownX, ownY)
        shape |= OWN_ANCHOR
      }
      let moved = false
      if (opts.x !== undefined && opts.x !== sprite._x) (sprite._x = opts.x), (moved = true)
      if (opts.y !== undefined && opts.y !== sprite._y) (sprite._y = opts.y), (moved = true)
      if (opts.w !== undefined && opts.w !== sprite._w) (sprite._w = opts.w), (moved = true)
      if (opts.h !== undefined && opts.h !== sprite._h) (sprite._h = opts.h), (moved = true)
      if (opts.rotation !== undefined && opts.rotation !== sprite._rot) (sprite._rot = opts.rotation), (moved = true)
      if (moved) writeTransform(sprite)
      if (opts.visible !== undefined && opts.visible !== sprite._visible) {
        sprite._visible = opts.visible
        spatial.setVisible(sprite.node!, opts.visible)
        moved = true
      }
      if (
        frame !== undefined ||
        opts.tint !== undefined ||
        opts.flipX !== undefined ||
        opts.flipY !== undefined ||
        opts.renderOrder !== undefined ||
        opts.minScreenPx !== undefined ||
        opts.maxScreenPx !== undefined ||
        shape !== PLAIN_FRAME
      ) {
        writeSprite(sprite, opts, atlas, shape)
      }
      if (moved || sprites.dirty) layer._schedule()
    },
    _read(sprite) {
      let at = sprite._slot * stride
      // The frame as it was written: its anchor and a fresh copy of its
      // trim from the handle.
      let frame = readFrame(spriteData, at, sprite, atlases[spriteData[at + SPRITE_ATLAS_FIELD]!]!.texture, hull ? at + SPRITE_FLOATS : -1)
      if (sprite._frameAnchorX !== undefined) frame.anchorX = sprite._frameAnchorX
      if (sprite._frameAnchorY !== undefined) frame.anchorY = sprite._frameAnchorY
      let trim = sprite._trim
      if (trim !== undefined) frame.trim = { x0: trim.x0, y0: trim.y0, x1: trim.x1, y1: trim.y1 }
      return {
        x: sprite._x,
        y: sprite._y,
        w: sprite._w,
        h: sprite._h,
        frame,
        flipX: sprite._flipX,
        flipY: sprite._flipY,
        anchorX: sprite._anchorX,
        anchorY: sprite._anchorY,
        rotation: sprite._rot,
        tint: [spriteData[at + 4]!, spriteData[at + 5]!, spriteData[at + 6]!, spriteData[at + 7]!],
        minScreenPx: spriteData[at + SPRITE_MIN_PX_FIELD]!,
        maxScreenPx: spriteData[at + SPRITE_MAX_PX_FIELD]!,
        renderOrder: spriteData[at + SPRITE_KEY_FIELD]!,
        visible: sprite._visible,
      }
    },
    _destroy(sprite, snap) {
      sprite.layer = null
      clamped.delete(sprite)
      if (sprite._parent) {
        sprite._parent._children.delete(sprite)
        sprite._parent = null
      }
      let node = sprite.node!
      byNode.delete(node)
      declared.delete(node)
      // A declared exit keeps the node leaving: its slot keeps drawing the
      // exit until the core frees it (the freed event lands after the
      // flush that zeroed the slot), then recycles. Otherwise the free is
      // immediate: the slot zeroes at the next core flush (zero scale =
      // nothing drawn) and recycles now. A snap undeclares first, so the
      // free is the immediate kind whatever the sprite declared.
      let slot = sprite._slot
      let outlineSlot = sprite._outlineSlot
      if (snap && sprite._transition !== null) spatial.setTransition(node, null)
      if (spatial.exitNode(node)) {
        leaving.add(node)
        onFreed(node, () => {
          leaving.delete(node)
          freeSlotsOf(slot, outlineSlot)
        })
      } else {
        freeSlotsOf(slot, outlineSlot)
      }
      layer._schedule()
    },
    _destroyGroup(group, snap) {
      let node = group.node
      declared.delete(node)
      if (snap && group._transition !== null) spatial.setTransition(node, null)
      if (spatial.exitNode(node)) {
        leaving.add(node)
        onFreed(node, () => leaving.delete(node))
      }
      layer._schedule()
    },
    setStagger(ms) {
      if (disposed) return
      spatial.setTransition(root, ms === null ? null : { stagger: ms })
    },
    setTimeScale(scale) {
      checkTimeScale(scale, "setTimeScale")
      if (disposed) return
      spatial.setTimeScale(root, scale)
    },
    timeRate() {
      return disposed ? null : spatial.timeRate(root)
    },
    _schedule() {
      if (disposed || scheduled) return
      scheduled = true
      RESOLVED.then(flush)
    },
    _groups: new Set(),
    _views: views,
    _root: root,
    _stream: sprites,
    get _records() {
      return spriteData
    },
    _styles: styles,
  }
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => layer.dispose())
  return layer
}

/**
 * Add a sprite. Its instance slot is fixed for its life (only the glyphs of
 * an outlined text run move, among the slots of the run): draw order is slot
 * order, and a removed sprite's slot recycles to the next add - so unlike
 * the record layer there is no painter's-insertion-order guarantee across
 * removals. Opaque-or-transparent pixel art (the overwhelming case) never
 * notices; a scene that needs depth order sorts by world y with the
 * layer's `orderBy: "y"` (core-produced, zero JS per frame). Past the
 * layer's reservation both instance buffers double (pose sinks move in one
 * core retarget); reserve with `capacity` to avoid the copies. An option
 * left out or passed as undefined takes its default (zero pose and size,
 * the first atlas whole, an opaque white tint).
 */
export function addSprite(layer: SpriteLayer | RecordLayer, opts?: AddSpriteOptions): Sprite {
  if (opts) checkSpriteOptions("addSprite", opts)
  return layer._add(opts)
}

/** The one write path: absent keys keep their values (the params rule). */
export function setSprite(sprite: Sprite, opts: SpriteOptions): void {
  checkSpriteOptions("setSprite", opts)
  sprite.layer?._write(sprite, opts)
}

/** The validated sprite fields (throws - the dev validation policy),
 * checked before any state changes: a NaN tint channel or clamp bound
 * would otherwise blank the sprite with no error. The clamp pair is also
 * checked against the stored bounds by the layer's write. */
function checkSpriteOptions(verb: string, opts: SpriteOptions): void {
  if (opts.tint !== undefined) checkTint(verb, opts.tint)
  if (opts.minScreenPx !== undefined || opts.maxScreenPx !== undefined) checkScreenSize(verb, opts.minScreenPx ?? 0, opts.maxScreenPx ?? 0)
}

/** Read a sprite's current fields (a fresh object; mutating it does nothing). */
export function getSprite(sprite: Sprite): Required<SpriteOptions> | null {
  return sprite.layer ? sprite.layer._read(sprite) : null
}

/**
 * Let go of what `addSprite`, `addGroup` or `addText` made - Unity's
 * Destroy, Godot's queue_free, @solidrt/3d's `destroy`: the handle goes
 * inert (layer null; further writes are no-ops) and is gone for good.
 *
 * A sprite with an `exit` in its transition declaration animates out
 * first: each component with one plays to its exit value and the sprite
 * stays drawn meanwhile, a ghost that no pick, raycast, overlap or sweep
 * sees, then frees when the last exit settles (no onTransitionEnd fires
 * for an exit: the app already let go). One destroyed before a frame had
 * it plays none: it was never seen.
 *
 * A group takes everything under it along: child sprites and groups die
 * with it. To keep a child, re-parent it out first (setParent). Exits
 * play through the whole subtree: children are let go of first, each
 * animating its own `exit`, and the group - its own exit or not - stays
 * in the core as their frame until the last of them has settled, then
 * frees. A component tree unmounts children first and never sees the
 * recursion.
 *
 * A text run goes with its group and its glyph sprites, and leaves its
 * font. A skeleton goes with its group (its bones and its place sprite),
 * and its stand-ins, textures and buffers go with it.
 *
 * The one removal verb: a handle cannot exist outside its layer, so there
 * is no detach; one that should come back is hidden (`visible: false`),
 * Unity's SetActive.
 */
export function destroy(target: Sprite | SpriteGroup | TextRun | Skeleton, opts?: DestroyOptions): void {
  if ("_release" in target) {
    target._release()
    target = target.group
  }
  let snap = opts?.snap === true
  // The set only groups carry tells the two handle kinds apart.
  if (!("_children" in target)) {
    target.layer?._destroy(target, snap)
    return
  }
  let g: GroupState = target
  let layer = g.layer
  if (!layer) return
  // A snap undeclares the group first: its stagger would otherwise space
  // the children's frees, and the children's own declarations go as each
  // is destroyed.
  if (snap && g._transition !== null) {
    spatial.setTransition(g.node, null)
    g._transition = null
  }
  // The owner's teardown first, while the subtree is whole (a skeleton
  // unbinds its bones' palette rows from live nodes), then the children,
  // over a snapshot (each removal edits _children).
  g._onDestroy?.()
  for (let child of [...g._children]) destroy(child, opts)
  g.layer = null
  if (g._parent) {
    g._parent._children.delete(g)
    g._parent = null
  }
  layer._groups.delete(g)
  layer._destroyGroup(g, snap)
}

/**
 * How a sprite or group is let go of: `snap` frees it NOW, playing no
 * declared `exit` (the node's declaration is cleared first, so the core
 * frees it at once and its slot recycles this flush) - a region's
 * teardown, a level reset, anything torn down off screen, where an exit
 * animating to nobody would only hold the slot. Default false: a
 * declared exit plays.
 */
export type DestroyOptions = {
  snap?: boolean
}

/**
 * A sprite's or group's position in LAYER pixels: its local x/y composed
 * through every enclosing group (@solidrt/3d's worldPosition, Three's
 * getWorldPosition), read from the core's world matrix as the tree stands
 * now, pending writes included. Under a transition this is the
 * mid-flight pose of THIS frame (native motion steps before any of the
 * frame's JS) - what picking and the screen show - where the handle's
 * own fields hold the target. A record layer's sprite has no groups, so
 * its world position is its own, read as getSprite reads it (the records
 * array). A fresh pair per call; null once the handle is inert.
 */
export function worldPosition(target: Sprite | SpriteGroup): [number, number] | null {
  if (target.layer === null) return null
  // The set only groups carry tells the two handle kinds apart (as in
  // destroy); a node-less sprite is a record layer's.
  if (!("_children" in target) && target.node === null) {
    let s = target.layer._read(target)
    return [s.x, s.y]
  }
  spatial.worldMatrix(target.node!, WORLD)
  return [WORLD[12]!, WORLD[13]!]
}

/**
 * Re-parent a sprite or group under a group (null = back to the layer
 * root) - Unity's SetParent, Godot's reparent; its pose fields then read
 * in the new parent's frame, where the handle keeps them (it holds its
 * local pose, not its world pose; worldPosition reads the composed one).
 * Node layer only. In 3d, `add(parent, child)` re-parents because a 3d
 * node can exist detached; a 2d handle is born into its layer by
 * `addSprite`/`addGroup`, so the move has its own word.
 */
export function setParent(target: Sprite | SpriteGroup, parent: SpriteGroup | null, opts?: ReparentOptions): void {
  let layer = target.layer
  if (!layer) return
  let node = target.node
  if (node === null) throw new Error("setParent: record layers have no groups")
  if (parent && parent.layer !== layer) throw new Error("setParent: group belongs to another layer")
  if (parent === target._parent) return
  let t: SpriteState | GroupState = target
  if (opts?.keepWorld === true) {
    localPoseIn(node, parent)
    t._x = LOCAL_POSE[0]!
    t._y = LOCAL_POSE[1]!
    t._rot = LOCAL_POSE[2]!
    if ("_children" in t) {
      // Position, the x axis' turn and both axis lengths, the mirror on
      // y (the core's Pose2D sign rule: [-1, 1] reads back as [1, -1]
      // with half a turn more, the same transform). A handle holds no
      // shear, so the shear of a frame that has one is dropped, as
      // Unity's SetParent and Three's attach drop it.
      t._scaleX = LOCAL_POSE[3]!
      t._scaleY = LOCAL_POSE[4]!
      writeGroupTransform(t)
    } else {
      t._w = LOCAL_POSE[3]!
      t._h = LOCAL_POSE[4]!
      fillTransform(t._x, t._y, t._rot, t._w, t._h)
    }
    snapTransform(t, node)
  }
  // A handle with a node is on a node layer (the throw above), which TS
  // cannot narrow through target.layer.
  spatial.setParent(node, parent ? parent.node : (layer as SpriteLayer)._root)
  if (t._parent) t._parent._children.delete(t)
  t._parent = parent
  if (parent) parent._children.add(t)
  layer._schedule()
}

/**
 * How a re-parent treats the pose: `keepWorld` keeps the handle's WORLD
 * pose (Unity's SetParent with worldPositionStays), rewriting its local
 * fields in the new frame from the core's world matrices as the tree
 * stands now - a sprite re-homed from a leaving region's group to the
 * root, a passenger stepping off a moving platform; the default keeps
 * the LOCAL fields, so the handle moves with the frame change (the
 * cheaper write, and what a mount wants). The kept pose is THIS frame's:
 * under a transition in flight the mid-flight pose is kept and the rest
 * of the motion dropped (its target was spelled in the old frame; the
 * declaration stays for the writes that follow), so write the target
 * again in the new frame if it still applies. A handle holds position,
 * rotation and scale and no shear: out of a sheared frame (a per-axis
 * group scale over a turned handle) it keeps its position, the turn of
 * its x axis and both axis lengths, and drops the shear, as Unity's
 * SetParent and Three's attach do. A mirror is kept, on the y axis: a
 * group of scale [-1, 1] re-homed reads back as [1, -1] with half a turn
 * more, the same transform.
 */
export type ReparentOptions = {
  keepWorld?: boolean
}

/** A lifecycle endpoint in the object form: the value (2d units, as the
 * bare form) plus the motion that direction plays - a field left out is
 * the entry's; naming a `curve` or a `bounce` decides the kind outright,
 * so an ease-out enter pairs with an ease-in exit. */
export type SpriteEndpoint<Value> = {
  value: Value
  duration?: number
  curve?: Extract<NodeTransitionSpec, { curve: unknown }>["curve"]
  bounce?: number
  delay?: number
}

/** One spec of a sprite or group transition: the node vocabulary
 * (`{ duration, bounce? }` a spring, `{ duration, curve }` a tween, or a
 * shorthand string like "300ms ease-out 100ms"; `delay` in ms holds every
 * write that long first) with the lifecycle endpoints in 2d units, each a
 * bare value or a SpriteEndpoint: `from` is the component's enter value,
 * where a freshly added sprite starts before animating to its mount pose;
 * `exit` where it animates to when destroy lets go of it. */
export type SpriteTransitionSpec<Value> =
  | { duration: number; bounce?: number; delay?: number; from?: Value | SpriteEndpoint<Value>; exit?: Value | SpriteEndpoint<Value> }
  | {
      duration: number
      curve: Extract<NodeTransitionSpec, { curve: unknown }>["curve"]
      delay?: number
      from?: Value | SpriteEndpoint<Value>
      exit?: Value | SpriteEndpoint<Value>
    }
  | string

/** A sprite or group transition declaration: a spec per pose component
 * plus `all` as a catch-all. `position` is x/y (`from: [x, y]`),
 * `rotation` the rotation in radians (`from: angle`), `scale` a sprite's
 * w/h (`from: [w, h]`) or a group's scale (`from: s` or `from: [x, y]`,
 * negative mirroring, so a transition through a mirror runs native); `exit`
 * takes the same units. `stagger` (ms) goes on a GROUP's declaration and
 * spaces the enters and exits of the sprites and groups under it that
 * begin in one frame by `index * stagger` (add order for enters, tree
 * order for exits; the nearest declaring group wins); a sprite has no
 * children, so on a sprite it does nothing. */
export type SpriteTransition = {
  position?: SpriteTransitionSpec<[number, number]>
  rotation?: SpriteTransitionSpec<number>
  scale?: SpriteTransitionSpec<[number, number] | number>
  /** The catch-all: a motion alone, no `from`/`exit` (those name a
   * component's units, so they live on the per-component specs). */
  all?: NodeMotionSpec
  stagger?: number
}

/** The 2d declaration in the arena's own lanes: endpoint values lifted
 * into the plane (z = 0, a unit z scale, the rotation a quaternion about
 * z), bare or inside the endpoint object; everything else passes
 * through. */
function toNodeTransition(transition: SpriteTransition | string | null): NodeTransition | string | null {
  if (transition === null || typeof transition === "string") return transition
  let out: NodeTransition = {}
  if (transition.all !== undefined) out.all = transition.all
  if (transition.stagger !== undefined) out.stagger = transition.stagger
  if (transition.position !== undefined) out.position = liftSpec(transition.position, ([x, y]) => [x, y, 0])
  if (transition.rotation !== undefined) {
    out.rotation = liftSpec(transition.rotation, angle => [0, 0, Math.sin(angle / 2), Math.cos(angle / 2)])
  }
  if (transition.scale !== undefined) {
    out.scale = liftSpec(transition.scale, s => (typeof s === "number" ? [s, s, 1] : [s[0], s[1], 1]))
  }
  return out
}

function liftSpec<Value>(spec: SpriteTransitionSpec<Value>, lift: (value: Value) => number[]): NodeTransitionSpec {
  if (typeof spec === "string") return spec
  let { from, exit, ...rest } = spec
  let out: NodeTransitionSpec = rest
  if (from !== undefined) out.from = liftEndpoint(from, lift)
  if (exit !== undefined) out.exit = liftEndpoint(exit, lift)
  return out
}

function liftEndpoint<Value>(endpoint: Value | SpriteEndpoint<Value>, lift: (value: Value) => number[]): number[] | NodeEndpoint {
  // The object form is the one shape here with a `value` key; a bare
  // value is a number or a pair.
  if (typeof endpoint === "object" && endpoint !== null && !Array.isArray(endpoint)) {
    let { value, ...motion } = endpoint as SpriteEndpoint<Value>
    return { ...motion, value: lift(value) }
  }
  return lift(endpoint as Value)
}

/**
 * Declare (or with null clear) how a sprite's or group's pose writes
 * animate: once set, setSprite/setGroup writes are TARGETS the core
 * animates toward - JS writes once per target change, the core
 * interpolates every frame, and a settled handle costs nothing. The
 * spatial vocabulary: a spec per component plus `all`, where `position`
 * is x/y, `rotation` the handle's rotation (always the short arc) and
 * `scale` a sprite's w/h or a group's scale per axis; each spec is
 * `{ duration, bounce? }` (a spring, the retargeting-safe default) /
 * `{ duration, curve }` (a tween) / a shorthand string like
 * "300ms ease-out". A `from` on a component is its enter value: a handle
 * declared in the tick that added it starts there and animates to its
 * mount pose (once, at add; a later declaration animates writes only).
 * An `exit` is where it animates to when destroy lets go of it (see
 * there); either endpoint takes a SpriteEndpoint to own its direction's
 * motion, and `delay` holds writes. A group is the home of `stagger`: one
 * declared there spaces the enters and exits of everything under it (see
 * SpriteTransition). Clearing cancels running tracks in place (the
 * handle keeps its mid-flight pose) and later writes snap. Each natural
 * settle calls the handle's `onTransitionEnd` with the component. Node
 * layer only.
 */
export function setTransition(target: Sprite | SpriteGroup, transition: SpriteTransition | string | null): void {
  if (target.layer === null) return
  if (target.node === null) throw new Error("setTransition: record sprites have no node transitions")
  let node = toNodeTransition(transition)
  spatial.setTransition(target.node, node)
  ;(target as SpriteState | GroupState)._transition = node
  declareTransition(target.node, target, node)
}

/**
 * Declare (null clears) the rate a sprite's or group's native motion runs
 * at (its transitions, with their delays, enter and exit): 0 freezes it,
 * 1 is app time, other values slow or fast motion. Overrides the layer's
 * and the enclosing groups' rate (the nearest declaring node wins; see
 * SpriteLayer.setTimeScale): on a group it is the rate of everything
 * under it, down to the next handle declaring its own - a frozen world
 * with one live group inside it. Node layer only.
 */
export function setTimeScale(target: Sprite | SpriteGroup, scale: number | null): void {
  checkTimeScale(scale, "setTimeScale")
  if (target.layer === null) return
  if (target.node === null) throw new Error("setTimeScale: record sprites have no native motion")
  spatial.setTimeScale(target.node, scale)
}

/**
 * The rate a sprite's or group's motion runs at: its own time scale, else
 * the nearest declaring group's, else the layer's, else 1. What JS-driven
 * motion of the handle multiplies its own frame step by. Null for a
 * destroyed handle or a record layer's sprite (no native motion).
 */
export function timeRate(target: Sprite | SpriteGroup): number | null {
  if (target.layer === null || target.node === null) return null
  return spatial.timeRate(target.node)
}

/** Validate a group's scale (throws - the dev validation policy): a
 * finite number, or a pair of finite numbers. */
function checkGroupScale(site: string, scale: number | [number, number]): void {
  // Number.isFinite is false for a non-number as well.
  let ok = Array.isArray(scale) ? scale.length === 2 && Number.isFinite(scale[0]) && Number.isFinite(scale[1]) : Number.isFinite(scale)
  if (!ok) throw new Error(`${site}: scale must be a finite number or a pair [x, y] of finite numbers, got ${JSON.stringify(scale)}`)
}

/** Add a transform group (see SpriteGroup). */
export function addGroup(layer: SpriteLayer, opts?: AddGroupOptions): SpriteGroup {
  let scale = opts?.scale ?? 1
  checkGroupScale("addGroup", scale)
  let group = {
    layer,
    _x: opts?.x ?? 0,
    _y: opts?.y ?? 0,
    _rot: opts?.rotation ?? 0,
    _scaleX: typeof scale === "number" ? scale : scale[0],
    _scaleY: typeof scale === "number" ? scale : scale[1],
    _visible: opts?.visible ?? true,
    _parent: opts?.parent ?? null,
    _children: new Set(),
    _transition: null,
  } as GroupState
  writeGroupTransform(group)
  group.node = spatial.createNode(TRANSFORM, group._visible)
  if (opts?.parent) {
    if (opts.parent.layer !== layer) throw new Error("addGroup: parent group belongs to another layer")
    spatial.setParent(group.node, opts.parent.node)
    opts.parent._children.add(group)
  } else {
    spatial.setParent(group.node, layer._root)
  }
  layer._groups.add(group)
  layer._schedule()
  return group
}

function writeGroupTransform(group: SpriteGroup): void {
  fillTransform(group._x, group._y, group._rot, group._scaleX, group._scaleY)
}

/** Update a group: absent keys keep values (the params rule). */
export function setGroup(group: SpriteGroup, opts: GroupOptions): void {
  let layer = group.layer
  if (!layer) return
  // Before any field lands, so a bad scale leaves the group as it was.
  if (opts.scale !== undefined) checkGroupScale("setGroup", opts.scale)
  let g: GroupState = group
  let moved = false
  if (opts.x !== undefined && opts.x !== g._x) (g._x = opts.x), (moved = true)
  if (opts.y !== undefined && opts.y !== g._y) (g._y = opts.y), (moved = true)
  if (opts.rotation !== undefined && opts.rotation !== g._rot) (g._rot = opts.rotation), (moved = true)
  if (opts.scale !== undefined) {
    // Per axis: a fresh pair with the same values is not a write.
    let sx = typeof opts.scale === "number" ? opts.scale : opts.scale[0]
    let sy = typeof opts.scale === "number" ? opts.scale : opts.scale[1]
    if (sx !== g._scaleX || sy !== g._scaleY) (g._scaleX = sx), (g._scaleY = sy), (moved = true)
  }
  if (moved) {
    writeGroupTransform(group)
    spatial.writeTransform(group.node, TRANSFORM)
  }
  if (opts.visible !== undefined && opts.visible !== g._visible) {
    g._visible = opts.visible
    spatial.setVisible(group.node, opts.visible)
    moved = true
  }
  if (moved) layer._schedule()
}

