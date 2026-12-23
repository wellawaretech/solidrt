// The retained scene: plain objects, no signals - the hot path (a moved
// node) is flat imperative code, and reactivity stays at the component
// boundary (components/). The transform hierarchy itself lives in the
// spatial core (flux:spatial): every node in a scene has a core node, JS
// keeps the LOCAL transform as the readable source of truth and forwards
// each write, and the core's flush recomputes only the moved subtrees and
// writes each mesh entry's uModel (and, for materials declaring it,
// uNormal) - so a move costs its subtree, never the scene. A scene
// compiles to one draw target: every mesh is one draw entry, and the
// camera is the target's SHARED uViewProj + uCamPos + uCamRight/uCamUp -
// one setTargetParams per camera move, not one write per mesh. The
// non-matrix names ride unconditionally: shared params tolerate zero
// coverage (stored and skipped until a declaring material arrives), so no
// bookkeeping tracks who reads them. scene.setParams merges app-owned
// names into the same set.
// Mutations batch, so a burst of writes (a whole subtree moved, many
// effects in one flush) syncs once: in the publish pass of core's
// onBeforeRender, ahead of the frame's paint, or at a microtask for a
// write made outside a frame.
//
// Rendering itself belongs to the runtime: the target is an ordinary
// `render: "auto"` draw target that re-renders when its entries change, so
// a static scene costs zero passes and this module registers no frame
// loop. Continuous animation is the app's onFrame writing transforms -
// each write lands in the core, the sync ahead of the paint flushes it,
// and the frame renders once.
//
// Still in JS this stage (see okf/backlog/spatial-core.md): the picking
// broadphase and its leaves, the transparent sort's centers and the light
// params. They read world matrices back from the core, and only for the
// subtrees that moved since they last looked.
//
// This file is the scene half: createScene and everything one scene
// instance owns (targets, views, sync, picking). The node layer it
// renders - the graph, transforms, meshes, lights - lives in node.ts,
// mesh.ts and light.ts, talking back through the SceneHooks seam
// (node.ts); the camera record is camera.ts, and the per-scene shadow
// and pointer subsystems are scene-shadows.ts / scene-pointer.ts,
// built here with the scene's seams as their deps.

import { addDraw, createCubeDrawTarget, createDrawTarget, depthTexture, destroyProgram, destroyRenderPipeline, destroyTexture, removeDraw, renderTarget, screenSizeScale, setDrawBuffers, setDrawParams, setDrawRange, setDrawTextures, setTargetParams, setTargetRect, setTargetSamples, setTargetSize, setTargetTextures } from "@solidrt/core/gpu"
import * as spatial from "flux:spatial"
import type { BindDrawOptions, Impact as CoreImpact, NodeId, QueryFilter } from "flux:spatial"
import type { BufferId, DrawId, FilterMode, InstanceOrder, ProgramId, RenderPipelineId, ShaderParams, TextureBindings, TextureId, WrapMode } from "@solidrt/core/gpu"
import { createEffect, getOwner, onBeforeRender, onCleanup, quality as appQuality, runWithOwner, untrack } from "@solidrt/core"
import type { PointerEvent as ElementPointerEvent, WheelEvent as ElementWheelEvent } from "@solidrt/core"
import { checkQualityInput, resolveQuality, sameQuality } from "./quality.ts"
import type { QualityInput, QualityRow } from "./quality.ts"
import { copy, mat4, transformPoint } from "./math.ts"
import { linearColor, premultipliedColor } from "./color.ts"
import type { Mat4, Quat, Vec3, Vec4 } from "./math.ts"
import { MAX_LIGHTS, MAX_SHADOW_MAPS } from "./glsl.ts"
import { cameraParams, cameraState, ensureCamera, makeCamera, updateCamera } from "./camera.ts"
import type { Camera, CameraState, CameraUpdate } from "./camera.ts"
import { makeShadowSystem, SHADOW_QUALITY_TIERS } from "./scene-shadows.ts"
import type { ShadowQuality } from "./scene-shadows.ts"
import { makePointerInput } from "./scene-pointer.ts"
import type { PointerInput } from "./scene-pointer.ts"
import { geometryKey, geometryTopology, layoutKey, validateGeometry } from "./geometry.ts"
import type { Geometry } from "./geometry.ts"
import { acquireGeometryBuffers, releaseGeometryBuffers } from "./geometry-gpu.ts"
import { backgroundPipeline, missingAttributes, SKYBOX_FRAGMENT } from "./material.ts"
import { disposeResolve, makeResolve, replaceResolve, resizeResolve, setResolveBloom } from "./resolve.ts"
import type { BloomOptions, ResolveInput, ResolveOptions, ResolveRecord } from "./resolve.ts"
import { checkCubeKnobs, createEnvironmentPlaceholder, createPrefilter, cubeTurn, bufferFormat, environmentParams } from "./environment.ts"
import type { EnvironmentOptions, Prefilter } from "./environment.ts"

export type { EnvironmentOptions } from "./environment.ts"
import type { Material } from "./material.ts"
import { activateMorph, fillTransform, freeLeaving, leaveScene, makeNode, setTimeScale, setTransition, timeRate, worldInto } from "./node.ts"
import type { SceneHooks, SceneNode, ScenePointerListener, CurveBinding, SubtreeBinding } from "./node.ts"
import { boundSprite, checkInstancePairing, checkMask, checkOrderPairing, clampMesh, drawCount, instanceBinding, localBounds, publishRecords } from "./mesh.ts"
import type { InstancedMesh, InstanceNode, Mesh, MeshInstances, ResolvedInstanceOrder } from "./mesh.ts"
import type { CullState } from "./occluder.ts"
import { createListener } from "flux:audio"
import type { Listener, ListenerSource } from "@solidrt/core/audio"
import { checkTimeScale } from "@solidrt/core/internal"
import type { CastingLight, Light } from "./light.ts"

const IDENTITY = mat4()
const RESOLVED = Promise.resolve()

// raycast()'s FFI carriers; values are copied at the boundary, so one of
// each serves every call.
let rayOriginScratch = new Float64Array(3)
let rayDirScratch = new Float64Array(3)
// overlap()/sweep()'s carriers: the volume in flux:spatial's packed
// layout, one array per kind (capsule: a, b, radius; box: center, half
// extents, rotation), and the sweep's motion.
let capsuleScratch = new Float64Array(7)
let boxScratch = new Float64Array(10)
let motionScratch = new Float64Array(3)
const IDENTITY_QUAT: Quat = [0, 0, 0, 1]

/** Pack a volume into its kind's scratch array and name the kind; a
 * sphere is a capsule whose segment is one point. */
function packVolume(volume: Volume, site: string): "capsule" | "box" {
  if ("halfExtents" in volume) {
    let s = boxScratch
    let h = volume.halfExtents
    if (!(h[0] >= 0 && h[1] >= 0 && h[2] >= 0)) throw new Error(site + ": halfExtents must be >= 0, got " + h)
    let q = volume.rotation ?? IDENTITY_QUAT
    s[0] = volume.center[0]
    s[1] = volume.center[1]
    s[2] = volume.center[2]
    s[3] = h[0]
    s[4] = h[1]
    s[5] = h[2]
    s[6] = q[0]
    s[7] = q[1]
    s[8] = q[2]
    s[9] = q[3]
    return "box"
  }
  if (!(volume.radius >= 0)) throw new Error(site + ": radius must be >= 0, got " + volume.radius)
  let s = capsuleScratch
  let a = "center" in volume ? volume.center : volume.a
  let b = "center" in volume ? volume.center : volume.b
  s[0] = a[0]
  s[1] = a[1]
  s[2] = a[2]
  s[3] = b[0]
  s[4] = b[1]
  s[5] = b[2]
  s[6] = volume.radius
  return "capsule"
}

// pick()'s camera-ray scratch.
let pickDir: Vec3 = [0, 0, 0]

/** One picking intersection, Three's intersect result: the mesh, the
 * camera-ray distance in world units, the world-space point, and for a
 * triangle hit (every ordinary mesh - the test is per triangle, so a ray
 * through a knot's hole misses) the world-space geometric `normal` facing
 * the ray, the triangle index `face` and the interpolated texture `uv`.
 * An instanced mesh is picked per instance, by the geometry's triangles
 * placed as that instance (`instance` names it, Three's instanceId). A
 * record mesh is picked by the faces of its explicit population box, so
 * its hits carry the struck face's `normal` and no `face`/`uv`. A
 * sprite's pick hit is on the quad it draws, with the quad's `normal`
 * facing the ray and no `face`/`uv` (the camera-free raycast meets its
 * index box instead). */
export type Hit = {
  mesh: Mesh
  /** The instance struck, for an instanced mesh. */
  instance?: InstanceNode
  distance: number
  point: Vec3
  normal: Vec3
  face?: number
  uv?: [number, number]
}

/** A pixel's camera ray (screenRay): `direction` is NOT normalized - its
 * camera-forward component is 1, so `origin + w * direction` is the world
 * point at camera-forward distance `w` (unproject's mapping). */
export type ScreenRay = { origin: Vec3; direction: Vec3 }

/** Filters for one raycast/overlap/sweep query. */
export type QueryOptions = {
  /**
   * Layer mask replacing the scene's for this query (Unity's layerMask,
   * Three's raycaster.layers): hits come from meshes whose `layers`
   * intersect it, wherever the scene mask would look. A mask the scene
   * excludes makes a ray-only mesh - a low-poly collision mesh living
   * undrawn in the same scene, the physics-collider pattern.
   */
  layers?: number
  /** Only these meshes report hits (Three's intersectObjects, an
   * include-list); composes with `layers`. */
  meshes?: Mesh[]
}

/** A query volume for overlap()/sweep(): a sphere, a capsule (the radius
 * swept along the segment a-b) or an oriented box (half extents along
 * the axes of `rotation`, identity when absent) - Unity's Overlap/Cast
 * trio, Godot's Sphere/Capsule/BoxShape3D. */
export type Sphere = { center: Vec3; radius: number }
export type Capsule = { a: Vec3; b: Vec3; radius: number }
export type OrientedBox = { center: Vec3; halfExtents: Vec3; rotation?: Quat }
export type Volume = Sphere | Capsule | OrientedBox

/** One mesh an overlap() volume touches: its deepest contact - the point
 * on the mesh, the unit direction out of it, and the depth along that
 * direction that clears the contact (Unity's ComputePenetration, Godot's
 * get_rest_info, per mesh). `instance` names the instance touched on an
 * instanced mesh, which reports once per instance. */
export type Overlap = { mesh: Mesh; instance?: InstanceNode; point: Vec3; normal: Vec3; depth: number }

/** One mesh a sweep() volume touches on its way: `time` is the fraction
 * of the motion at first touch (0 for a volume already in contact and
 * moving in), `point` the touch point on the mesh, `normal` the unit
 * normal there facing the volume (Unity's RaycastHit from a cast,
 * Godot's KinematicCollision3D). `instance` as on Overlap. */
export type Impact = { mesh: Mesh; instance?: InstanceNode; time: number; point: Vec3; normal: Vec3 }

export type MoveOptions = QueryOptions & {
  /** The direction floors face (default [0, 1, 0]). */
  up?: Vec3
  /** Largest angle (radians) between a contact normal and `up` that still
   * counts as floor (default 45 degrees). Steeper contacts are walls, and
   * the body slides down them. */
  floorMaxAngle?: number
  /** Most contacts one call slides along (default 6). */
  maxSlides?: number
  /** Gap kept from every surface, world units (default 0.01). */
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
  motion: Vec3
  /** The unit normal of the floor the body ends the move on - within
   * `floorSnap` below it, snapped onto - else null (airborne, or on a
   * slope too steep to stand on). With `floorSnap: 0` it is a floor met
   * during the move instead. */
  floor: Vec3 | null
  /** Whether a wall (a contact steeper than a floor and flatter than a
   * ceiling) or a ceiling was met. */
  wall: boolean
  ceiling: boolean
  /** Every contact met, in order, the floor snap's last. */
  hits: Impact[]
}

/** Element handlers wiring a scene's (or a view's) pointer events: spread
 * onto whatever element shows its texture (the built-in `<Scene>` and
 * `<View3d>` leaves wire them automatically). `scene.handlers` expects
 * the leaf laid out at the target size; a split-resolution leaf
 * (supersampling) uses scene.handlersFor. */
export type SceneHandlers = {
  onPointerDown(event: ElementPointerEvent): void
  onPointerMove(event: ElementPointerEvent): void
  onPointerUp(event: ElementPointerEvent): void
  onPointerCancel(event: ElementPointerEvent): void
  onPointerLeave(event: ElementPointerEvent): void
  onWheel(event: ElementWheelEvent): void
}

/**
 * Scene fog, by RADIAL distance from the camera, in one of two forms:
 * linear (Three's `Fog`, Unity's linear mode) fades toward `color` from
 * `near` to `far` world units and is fully fogged past `far`; exp2
 * (Three's `FogExp2`, Unity's default) thickens as
 * `1 - exp(-(distance * density)^2)`, no start band, never quite opaque
 * - `density` 0.01 is about 63% fog at 100 units, 98% at 200. Either
 * form takes the height attenuation (Godot's fog height, Unreal's
 * height falloff): the fog is full at and below `height` (world y) and
 * thins above it by `exp(-(y - height) * heightFalloff)` - a valley
 * fills while the hilltops and the sky stay clear; `heightFalloff` 0.1
 * halves the fog every ~7 units of climb. Match
 * `color` to the clearColor or background - the background is not
 * fogged, so a mismatch shows as a band at the horizon - and, for the
 * linear form, set `far` at or inside the camera's far plane to hide
 * the clip.
 */
export type FogOptions = (
  | {
      /** Distance where the fade starts, world units; negative puts the
       * camera itself part-way into the fog (Three allows the same). */
      near: number
      /** Distance where the fade completes, world units; must exceed near. */
      far: number
    }
  | {
      /** Exp2 thickness per world unit, > 0 (0.005 haze .. 0.05 pea soup). */
      density: number
    }
) & {
  /** Straight [r, g, b], 0..1, sRGB like every color option (decoded to
   * linear light for the mix). */
  color: [number, number, number]
  /** World y at and below which the fog is full; default 0. Only acts
   * with a `heightFalloff`. */
  height?: number
  /** How fast the fog thins above `height`, per world unit (e-fold rate,
   * >= 0); default 0, no height attenuation. */
  heightFalloff?: number
}

// The shared-param writes a fog value compiles to (null = the three zeros
// that turn the factor off) - one source for scene.setFog and a view's own
// `fog`, so both validate and spell the uniforms identically.
function fogParams(fog: FogOptions | null): ShaderParams {
  if (fog === null) return { uFogInv: 0, uFogDensity: 0, uFogHeightFalloff: 0 }
  let color = linearColor(fog.color)
  let height = fog.height ?? 0
  let falloff = fog.heightFalloff ?? 0
  if (!Number.isFinite(height) || !Number.isFinite(falloff) || falloff < 0) {
    throw new Error(`fog: height must be finite and heightFalloff finite and >= 0, got ${height} / ${falloff}`)
  }
  let params: ShaderParams = { uFogColor: color, uFogHeight: height, uFogHeightFalloff: falloff }
  if ("density" in fog) {
    let { density } = fog
    if (!Number.isFinite(density) || density <= 0) {
      throw new Error(`fog: density must be finite and > 0, got ${density}`)
    }
    return { ...params, uFogInv: 0, uFogDensity: density }
  }
  let { near, far } = fog
  if (!(Number.isFinite(near) && Number.isFinite(far)) || far <= near) {
    throw new Error(`fog: near/far must be finite with near < far, got ${near}..${far}`)
  }
  return { ...params, uFogNear: near, uFogInv: 1 / (far - near), uFogDensity: 0 }
}

// `params` minus `names` - the scene-params fan-out around a view's own
// names. Returns the input untouched (no copy) when nothing intersects.
function withoutNames(params: ShaderParams, names: Set<string>): ShaderParams {
  let hit = false
  for (let k of names) {
    if (k in params) {
      hit = true
      break
    }
  }
  if (!hit) return params
  let out: ShaderParams = {}
  for (let k of Object.keys(params)) if (!names.has(k)) out[k] = params[k]!
  return out
}

/**
 * A skybox: the scene's background sampled from a cube map along each
 * pixel's view ray (setBackground's object form). Three's
 * `scene.background = cubeTexture` with `backgroundIntensity` and
 * `backgroundRotation`; Unity's Skybox/Cubemap `_Exposure` and
 * `_Rotation`; Godot's `background_energy_multiplier` and `sky_rotation`.
 * Under an orthographic camera every pixel looks the same way, so the
 * skybox is one flat color there (a sky needs perspective in every
 * engine).
 */
export type SkyboxOptions = {
  /** A cube map (createCubeTexture, faces in +X, -X, +Y, -Y, +Z, -Z
   * order), sampled as GL defines it: each face is what a lookup in that
   * direction returns. No lookup flip (Godot's and Unity's convention):
   * a Three-style face set (each face as seen from inside) is mirrored
   * per image at load, not in the shader. A 2D texture id throws. */
  cube: TextureId
  /** Multiplier on the sampled color, >= 0; default 1. */
  intensity?: number
  /** Turn about world y in RADIANS (default 0): the sky turns as a node
   * with rotation [0, r, 0] would. Radians like node rotation and Three;
   * Unity's `_Rotation` is degrees. */
  rotation?: number
}

/**
 * A GLSL background with its header flag (setBackground's source form, as
 * an object): `header` (default true) prepends the background's fragment
 * contract (vUV, vRay, iResolution, fragColor); `false` compiles `source`
 * as written, a complete source starting with `#version 300 es` that
 * declares `in vec2 vUV`, `in vec3 vRay` and `out vec4 fragColor` itself.
 * A plain string is `{ source }`. The source is never sniffed.
 */
export type BackgroundOptions = { source: string; header?: boolean }

// The entry params a skybox compiles to.
function skyboxParams(sky: SkyboxOptions, site: string): ShaderParams {
  let k = checkCubeKnobs(sky, site)
  return { uSkyIntensity: k.intensity, uSkyRotation: cubeTurn(k.rotation) }
}

export type { BloomOptions, ResolveInput, ResolveOptions } from "./resolve.ts"

/** The resolve's tone mapping (setToneMapping): "none" clamps, "aces" is
 * the filmic curve every engine ships (Three's ACESFilmic, Godot's ACES,
 * Unity's ACES), "agx" Blender's AgX (Three, Godot 4.3+) and "neutral"
 * the Khronos PBR Neutral curve (Three, Unity) that keeps product colors
 * where a filmic curve shifts them. */
export type ToneMapping = "none" | "aces" | "agx" | "neutral"

/** The buffer's blend space (SceneOptions.blendSpace). "linear" is the
 * default contract: fragments write linear light into a half-float
 * buffer and one resolve pass applies exposure, tone mapping and the
 * sRGB encode. "display" turns the scene display-referred, the way the
 * web renders: fragments encode to sRGB at output (BLEND_SPACE in the
 * shared tail), BLENDING runs on encoded values, the buffer is rgba8
 * and IS the displayed image - no resolve pass, no HDR, and exposure,
 * tone mapping, bloom, a custom resolve and reflection probes are all
 * unavailable (they act on linear radiance). The one reason it exists:
 * content authored or TRAINED against sRGB compositing - a gaussian
 * splat capture above all - only looks right when the blend itself is
 * sRGB; a linear blend lays a milky veil over its stacked translucents. */
export type BlendSpace = "linear" | "display"

// The uToneMapping value per mode; the RESOLVE set branches on it.
const TONE_MAPPING_CODE: Record<ToneMapping, number> = { none: 0, aces: 1, agx: 2, neutral: 3 }
// The core's draw queues (flux:spatial bindDraw), drawn in this order.
const QUEUE_BACKGROUND = 0
const QUEUE_OPAQUE = 1
const QUEUE_CUTOUT = 2
const QUEUE_TRANSPARENT = 3
let drawQueue = (m: Material): number =>
  m.transparent === true ? QUEUE_TRANSPARENT : m.cutout === true ? QUEUE_CUTOUT : QUEUE_OPAQUE
// A mesh entry's draw sink: what the core writes into it and where it
// sorts, from the material the entry draws with. `ordered` (the scene
// entry of a position-ordered population) has the core feed the entry its
// view, which steers its record order.
let drawBinding = (material: Material, mesh: Mesh, inst: MeshInstances | null, ordered = false): BindDrawOptions => ({
  normal: material.normalMatrix === true,
  side: material.clampSide === true,
  count: inst !== null ? drawCount(inst) : 1,
  fade: material.lodFade === true,
  queue: drawQueue(material),
  renderOrder: mesh.renderOrder,
  ...(ordered ? { viewFeed: "order" as const } : {}),
})

// The engine's instanceOrder for a camera entry of an ordered mesh: the
// key stream resolved to its pipeline buffer index (the geometry's
// buffers precede the instance buffers, and the material's declaration
// order is the pipeline's), the float offsets resolved at creation, and
// for a position key a seed direction the core-side feed (bindDraw
// viewFeed) replaces at the first flush.
const ORDER_SEED_DIRECTION: [number, number, number] = [0, 0, 1]
let entryInstanceOrder = (order: ResolvedInstanceOrder, material: Material, geometryBuffers: number): InstanceOrder => {
  let at = (material.instanceBuffers ?? []).findIndex(b => layoutKey(b.attributes) === order.key)
  if (at < 0) throw new Error("Mesh material declares no instance buffer with the mesh's instanceOrder key layout (" + order.key + ")")
  let buffer = geometryBuffers + at
  let indices = order.indices !== null ? { indices: order.indices } : {}
  let lod = order.lod !== null ? { lod: { threshold: order.lod.threshold } } : {}
  return order.position
    ? { position: order.floats, direction: ORDER_SEED_DIRECTION, descending: order.descending, buffer, ...indices, ...lod }
    : { field: order.floats, descending: order.descending, buffer }
}

/** The RESOLVE set's params for a resolve pass of your own (an app-owned
 * atlas tiled views render into, resolved through `resolveFragment` from
 * `/glsl`): `uToneMapping` and `uExposure` as the scene's setToneMapping
 * and setExposure would write them - a shader target validates its
 * params strictly, so both are always written. */
export function resolveParams(opts?: { toneMapping?: ToneMapping; exposure?: number }): ShaderParams {
  let mode = opts?.toneMapping ?? "none"
  let code = TONE_MAPPING_CODE[mode]
  if (code === undefined) throw new Error('resolveParams: expected "none", "aces", "agx" or "neutral", got ' + mode)
  let exposure = opts?.exposure ?? 1
  if (!Number.isFinite(exposure) || exposure < 0) throw new Error("resolveParams: expected a finite exposure >= 0, got " + exposure)
  return { uToneMapping: code, uExposure: exposure }
}

export type SceneOptions = {
  /** The buffer's clear: an sRGB color like every color option (decoded
   * to linear light on write), so the backdrop takes the scene's exposure
   * and tone mapping in the resolve exactly as a background does. */
  clearColor?: [number, number, number, number]
  /** The resolve fragment (see setResolve), or a function of the buffer
   * id returning it - the chain over `hdrTexture` is built right there;
   * absent is DEFAULT_RESOLVE. */
  resolve?: ResolveInput
  /** The stock bloom on the resolve; see setBloom. Views follow it
   * unless they carry a `bloom` of their own. */
  bloom?: BloomOptions
  /** Scene-wide fog; see setFog. */
  fog?: FogOptions
  /** Output tone mapping, default "none"; see setToneMapping. */
  toneMapping?: ToneMapping
  /** Output exposure, default 1; see setExposure. */
  exposure?: number
  /** The buffer's blend space, default "linear"; fixed at creation. See
   * BlendSpace: "display" blends sRGB-encoded values in an rgba8 buffer
   * that is itself the displayed image (`texture` is the buffer, there
   * is no resolve), and rejects resolve, bloom, toneMapping, exposure
   * and reflection probes. */
  blendSpace?: BlendSpace
  /** The scene's quality: a tier name ("low" | "medium" | "high", that
   * tier's row of QUALITY_TIERS whatever the app's tier is) or a row
   * object whose missing fields are the app tier's (core's `quality()`).
   * Absent, the scene follows the app tier. Every quality knob below and
   * on the lights defaults from the row - the shadow kernel tier, a
   * light's `mapSize` and `cascades`, `lodBias`, the LOD cross-fade,
   * `samples`, a fill scene's `maxPixels`, a probe's size - and each
   * knob's own option is the override. Live via scene.setQuality, and
   * with the app tier when created under an owner. */
  quality?: QualityInput
  /** LOD quality knob: every measured projected size is multiplied by it
   * before the level select, so below 1 the groups hand over to their
   * far levels sooner (Unity's lodBias). Default: the quality row's
   * (0.7 / 1 / 1.5). Live via scene.setLodBias; views and shadow tiles
   * follow it. */
  lodBias?: number
  /** Occlusion culling in the scene's own render (default true): a mesh
   * whose box lies wholly behind the shown occluders (setOccluder, the
   * `occluder` prop) is not drawn, tested in the core per camera or
   * occluder move. Costs nothing while the scene has no occluder. Live
   * via scene.setOcclusion; views decide for themselves (ViewOptions),
   * shadow tiles and probe faces never occlusion-cull. */
  occlusion?: boolean
  /** The speed of sound for the scene's audio listener, in WORLD UNITS
   * per second (default 343, right for metres): what positional sounds'
   * doppler is measured against (attachSound). */
  speedOfSound?: number
  /** Scene-wide shadow settings. `quality` is the soft shadow kernel's
   * tier (see ShadowQuality): the taps every casting light spends per
   * receiving fragment and the filter width of a light that sets no
   * `shadow.radius` (Unity's Low/Medium/High tents), "hard" the one
   * hardware tap for all of them. Default: the quality row's (hard /
   * medium / high). Live via scene.setShadowQuality. */
  shadows?: { quality?: ShadowQuality }
  /** The scene target's layer mask (bitmask, default 1): the scene draws
   * the meshes whose `layers` intersect it. Live via scene.setLayers. */
  layers?: number
  /** The scene target's depth storage: true (default) for a buffer,
   * "texture" for a sampleable one exposed as `scene.depthTexture` - the
   * input for a depth-reading post effect in `output` (depth fog, SSAO,
   * depth of field). Not with `samples` (the engine has no multisampled
   * sampleable depth): render larger and display smaller instead. */
  depth?: true | "texture"
  /** The background drawn behind the meshes, inside the scene's own pass:
   * fragment GLSL (a string or BackgroundOptions) or a skybox - see
   * setBackground. */
  background?: string | BackgroundOptions | SkyboxOptions
  /** The cube map reflective materials mirror; see setEnvironment. */
  environment?: EnvironmentOptions
  label?: string
  /** `stagger` (ms) on the scene's root node - `setTransition(scene.root,
   * { stagger })` at creation: every node added straight under the root
   * that enters or leaves in one frame is spaced by `index * stagger`,
   * the whole-scene form of a Group's stagger (nested groups declaring
   * their own win for what is under them). See setStagger. */
  stagger?: number
  /** The rate the scene's native motion runs at - `setTimeScale(scene.root,
   * scale)` at creation: 0 freezes the world, 1 is app time (nodes
   * declaring their own win for what is under them); null or omitted
   * declares nothing. See setTimeScale. */
  timeScale?: number | null
  /** `autoFree: false` opts out of owner-scoped auto-dispose (then call dispose yourself). */
  autoFree?: boolean
  filter?: FilterMode
  wrap?: WrapMode
  /** Multisample count of the target (1, 2, 4 or 8). Storage-only
   * anti-aliasing of mesh edges; see createDrawTarget. Default: the
   * quality row's (1 / 1 / 4), or 1 with `depth: "texture"` (no
   * multisampled sampleable depth; an explicit count above 1 with it
   * throws). Live via scene.setSamples. */
  samples?: 1 | 2 | 4 | 8
  /** Where a per-scene budget error goes: the light cap and the
   * shadow-slot budget are checked over the settled set at the sync and
   * reported once per change of the set, the scene rendering on with
   * what fits. Without a handler the sync throws it, and it is only
   * reported (logged by the frame's publish pass, or uncaught from the
   * microtask): the `<Scene>` component hands one in and rethrows inside
   * the tree, so the app's error boundary shows it. */
  onError?: (error: Error) => void
}

export type ViewOptions = {
  width: number
  height: number
  /**
   * Every mesh draws with this material instead of its own (Three's
   * `scene.overrideMaterial`, scoped to the view): a depth pass, a normal
   * or id visualizer. The view then carries none of the meshes' own
   * bindings or params, and instanced meshes are skipped (the override's
   * vertex stage cannot know their record layout). An overridden view
   * draws in add order (no renderOrder or transparent sort).
   */
  overrideMaterial?: Material
  /** The view's layer mask (bitmask, default 1): the view draws the
   * meshes whose `layers` intersect it - a minimap admitting marker
   * meshes only. Live via view.setLayers. */
  layers?: number
  /** Occlusion culling in this view (default true; see
   * SceneOptions.occlusion), from the view's own camera. Live via
   * view.setOcclusion. */
  occlusion?: boolean
  /**
   * The view's own fog: FogOptions overrides the scene's, null turns fog
   * off in this view (an unfogged minimap over a fogged scene). Absent
   * follows the scene. The fog names become view-owned params - the
   * scene's setParams/setFog fan-out skips them (see View.setParams).
   */
  fog?: FogOptions | null
  /** The view target's depth storage: true (default) for a buffer,
   * "texture" for a sampleable one exposed as `view.depthTexture`. Not
   * with `into` (the depth is the parent's). */
  depth?: true | "texture"
  /** The view buffer's clear, an sRGB color like the scene's. */
  clearColor?: [number, number, number, number]
  /** Whether the scene's background (setBackground) draws behind this
   * view's meshes, as it does behind the scene's own - every camera on
   * a scene sees its sky, as in Three and Godot. Default true, false
   * with `overrideMaterial` (a depth or id pass wants no backdrop).
   * false leaves the clearColor as the backdrop: a minimap, or a view
   * with a transparent clear over UI. A tile (`into`) draws it over the
   * tile alone. Fixed at creation. */
  background?: boolean
  /** Multisample count of the view's own target; default the scene's
   * quality row's (1 with `depth: "texture"`; a tile has the atlas's).
   * Live via view.setSamples. */
  samples?: 1 | 2 | 4 | 8
  filter?: FilterMode
  wrap?: WrapMode
  label?: string
  /** The view's resolve fragment (see Scene.setResolve), or a function
   * of the view's buffer id; not with `into` (a tile renders linear into
   * the atlas, which the app resolves once). */
  resolve?: ResolveInput
  /** The view's own bloom: BloomOptions overrides the scene's, null turns
   * it off in this view (a clean minimap). Absent follows the scene's
   * setBloom, like `fog`. Not with `into`. */
  bloom?: BloomOptions | null
  /** Render into a rectangle of this draw target (an app-owned atlas)
   * instead of a target of the view's own: every view into one atlas
   * costs ONE pass. `x`/`y` (top-left origin, default 0) place the tile;
   * display it with `<d-texture src={atlas} srcX srcY srcW srcH>`. The
   * atlas carries depth, samples and the format; `view.texture` is then
   * the tile's id (a draw target, not a texture), `view.depthTexture` and
   * `view.hdrTexture` are null, and the tile holds LINEAR light like every
   * buffer - resolve the atlas once with a DEFAULT_RESOLVE pass over it
   * (`uScene` bound to the atlas) and display that. */
  into?: TextureId
  x?: number
  y?: number
}

/** A second rendering of a scene from its own camera; see Scene.createView. */
export type ViewHandle = {
  /** The view's output, an ordinary texture id: its resolve (or, tiled,
   * the tile's id). */
  texture: TextureId
  /** The view's buffer, the linear light its resolve reads (sampler-only;
   * null for a tiled view). */
  hdrTexture: TextureId | null
  /** The view buffer's depth as a sampler-only texture id when created
   * with `depth: "texture"` (the shadow-map input), else null. */
  depthTexture: TextureId | null
  /** Replace the view's resolve fragment; exactly Scene.setResolve. Throws
   * on a tiled view. */
  setResolve(resolve: ResolveInput): void
  /** The view's own bloom from now on (null = off): the scene's setBloom
   * skips this view afterwards. Throws on a tiled view. */
  setBloom(bloom: BloomOptions | null): void
  /** Partial camera update, exactly scene.setCamera. */
  setCamera(update: CameraUpdate): void
  /** Current camera state, exactly scene.camera. */
  camera(): CameraState
  setSize(width: number, height: number): void
  /** The view target's multisample count from now on (ViewOptions.samples
   * live): the storage is reallocated under the same id. The view stops
   * following the scene's quality row for it. Throws on a tiled view (the
   * atlas's), a `depth: "texture"` view above 1. */
  setSamples(samples: 1 | 2 | 4 | 8): void
  /** The view's target size in pixels, as setSize/setRect last left it. */
  size(): { width: number; height: number }
  /** Move and resize a view created `into` an atlas (top-left origin);
   * throws on a view with a target of its own. */
  setRect(rect: { x: number; y: number; width: number; height: number }): void
  /** View-owned shared params on the view's target. Names written here
   * (and the `fog` option's) become the view's OWN: the scene's
   * setParams/setFog fan-out skips them from then on, so a view override
   * is never clobbered by the next scene-wide write. */
  setParams(params: ShaderParams): void
  /** Replace the view's layer mask (bitmask): entries for newly admitted
   * meshes attach, masked-out ones detach. */
  setLayers(mask: number): void
  /** The level a LOD group draws in this view (scene.lodLevel through
   * the view's camera). */
  lodLevel(group: SceneNode): number | null
  /** Occlusion culling in this view from now on (ViewOptions.occlusion
   * live). */
  setOcclusion(enabled: boolean): void
  /** Why the mesh is not drawn in this view, or "on" (scene.cullState
   * through the view's camera). */
  cullState(mesh: Mesh): CullState | null
  /** The camera ray through one of the VIEW's pixels, hits nearest first:
   * scene.pick through this view's camera and size, so a mesh under a
   * minimap is picked where the minimap shows it (the scene's query
   * filters apply: visibility, the view's own layer mask is not one). */
  pick(x: number, y: number): Hit[]
  /** scene.project through this view's camera and size: a world point
   * to VIEW pixels. */
  project(point: Vec3): { x: number; y: number; w: number } | null
  /** scene.unproject through this view's camera and size. */
  unproject(x: number, y: number, w: number, out?: Vec3): Vec3
  /** scene.screenRay through this view's camera and size. */
  screenRay(x: number, y: number): ScreenRay
  /** Exactly scene.raycast: the query is the scene's, a view has no
   * camera in it. */
  raycast(origin: Vec3, direction: Vec3, opts?: QueryOptions): Hit[]
  /** Element pointer handlers for the element showing `texture`: the
   * scene's dispatch with THIS VIEW as the root of the walk - nodes get
   * their ordinary handlers, picked through the view's camera, the
   * view's `listen` is the last stop, `x`/`y` are view pixels. The
   * `<View3d>` leaf carries them; an `output` leaf spreads them itself. */
  handlers: SceneHandlers
  /** handlers for a leaf laid out at another size; exactly
   * scene.handlersFor. */
  handlersFor(layout: () => { width: number; height: number }): SceneHandlers
  /** A listener at this view's root; exactly scene.listen. */
  listen(listener: ScenePointerListener): () => void
  /** Destroy the view's target (its entries die with it). Idempotent;
   * views also die with their scene. */
  dispose(): void
}

/** A dynamic environment rendered from a point in the scene; see
 * Scene.createReflectionProbe. */
export type ReflectionProbeOptions = {
  /** Where the probe looks out from, world space (live via setPosition). */
  position: Vec3
  /** Face edge in texels; default the scene's quality row's probeSize (64
   * / 128 / 256; Unity's probe default is 128), fixed at creation. */
  size?: number
  /** The face cameras' near and far planes (defaults 0.1 and 100). */
  near?: number
  far?: number
  /** Layer mask (bitmask, default 1): which meshes the probe sees. */
  layers?: number
  clearColor?: [number, number, number, number]
  /** Convolve the faces into the roughness chain after each update
   * (default true: Unity's and Godot's probes; `standard` blurs it by
   * roughness like a baked environment). `false` keeps the sharp cube
   * alone - Three's CubeCamera - at a sixth of the passes. */
  prefilter?: boolean
  label?: string
}

export type ReflectionProbe = {
  /** The cube map: what `environment={{ cube }}` and `background={{
   * cube }}` take. The prefiltered chain (roughness 0 sharp at level 0,
   * blurred below, the same rule as a baked .sol3e), or with `prefilter:
   * false` the sharp faces alone - then `standard` reflects it at its
   * roughness 0 look whatever its roughness. */
  cube: TextureId
  setPosition(position: Vec3): void
  /** Render the six faces now - six passes over the scene's draw list,
   * seeing the meshes where the last frame's flush placed them - then
   * (unless `prefilter: false`) the chain: one small pass per face per
   * level. Call it when the surroundings changed (every frame for a
   * moving scene, once for a still one). The probe's own cube is never
   * sampled by the faces it renders (a black environment stands in): one
   * bounce. */
  update(): void
  /** Destroy the cube (idempotent; probes also die with the scene). A
   * scene whose `environment` or `background` names this cube drops it
   * first (setEnvironment(null), setBackground(null)), so nothing samples
   * a destroyed texture: set another when the probe's owner leaves. */
  dispose(): void
}

// The face cameras of a reflection probe, GL order (+X, -X, +Y, -Y, +Z,
// -Z): the direction each looks along and its up vector, chosen so that
// through the x-mirrored projection (Camera.mirror) each face lands in
// GL's own cube layout - plain world-up cameras, unlike Three's rolled
// CubeCamera set, because target images here are stored top-down.
const PROBE_FACE_DIRECTION: Vec3[] = [
  [1, 0, 0],
  [-1, 0, 0],
  [0, 1, 0],
  [0, -1, 0],
  [0, 0, 1],
  [0, 0, -1],
]
const PROBE_FACE_UP: Vec3[] = [
  [0, 1, 0],
  [0, 1, 0],
  [0, 0, -1],
  [0, 0, 1],
  [0, 1, 0],
  [0, 1, 0],
]
// A cube face spans a quarter turn.
const PROBE_FOV = 90
export type Scene = {
  /** The scene's output: an ordinary texture id (`<texture src>`) - the
   * resolve of the buffer, encoded display pixels. In a blendSpace
   * "display" scene there is no resolve and this IS the buffer. */
  texture: TextureId
  /** The scene's BUFFER: the target the meshes draw into, sampler-only.
   * Premultiplied linear light in a linear scene (half float where the
   * device renders it, see bufferFormat) - the input of a
   * radiance-reading pass (a bloom chain) whose result a custom resolve
   * adds back in. In a blendSpace "display" scene it holds encoded
   * display pixels and equals `texture`. */
  hdrTexture: TextureId
  /** The buffer's depth as a sampler-only texture id when created with
   * `depth: "texture"`, else null. */
  depthTexture: TextureId | null
  /** The tree root; add(scene.root, node) attaches top-level nodes. */
  root: SceneNode
  /** Partial camera update; absent keys keep their current value. */
  setCamera(update: CameraUpdate): void
  /** The camera as the next frame draws it: setCamera's own fields, a
   * fresh snapshot per call (arrays are copies - mutate freely, write
   * back through setCamera). Reflects a pending setCamera immediately. */
  camera(): CameraState
  setSize(width: number, height: number): void
  /** The target size in pixels, as setSize last left it (a fill-mode
   * `<Scene>` sets it from its layout box, so before the first layout
   * this is the creation size). The aspect a camera control's fit()
   * frames against. */
  size(): { width: number; height: number }
  /**
   * Scene-wide uniforms: merge app-owned names into the target's SHARED
   * params, beside the standard uViewProj/uCamPos/uCamRight/uCamUp/
   * uViewport (the target's pixel size) the camera writes. One write per
   * frame however many meshes read the name
   * (a clock, a sun direction, fog) - the per-mesh channel is
   * setMeshParams. Merge semantics, no unset; a material that does not
   * declare a name simply skips it. Frame-rate-safe like setTransform.
   */
  setParams(params: ShaderParams): void
  /**
   * Set, replace, or remove (null) the scene's fog, linear
   * (`{ color, near, far }`) or exp2 (`{ color, density }`), either with
   * the optional `height`/`heightFalloff`. One shared-params write
   * (`uFogColor`, `uFogNear`, `uFogInv`, `uFogDensity`, `uFogHeight`,
   * `uFogHeightFalloff` - the set FOG in `@solidrt/3d/glsl` declares;
   * the form not in use is written 0), fanned out to every view like
   * setParams, so however many meshes fog it costs nothing per frame.
   * Every standard material (unlit, lit, sprite) composes it unless
   * created with `fog: false`; a shaderMaterial opts in by composing FOG.
   * The background is not fogged: match colors (see FogOptions).
   */
  setFog(fog: FogOptions | null): void
  /** Replace the scene target's layer mask (bitmask): entries for newly
   * admitted meshes attach, masked-out ones detach. Shadow views follow
   * this mask - what the scene cannot see must not darken it. */
  setLayers(mask: number): void
  /**
   * Set, replace, or remove (null) the scene's background, drawn as the
   * FIRST entry of the scene's own pass - one target, no second texture
   * layer, no separate resize plumbing. It draws with depth off before
   * every mesh and covers the whole target, so the clearColor stops being
   * visible. Two forms:
   *
   * Fragment GLSL, a string or `{ source, header? }` (BackgroundOptions).
   * The fragment gets the shader-target contract (vUV 0..1 top-left
   * origin, iResolution, fragColor; `header` (default true) prepends it,
   * and a complete source passes `header: false`), so a source written
   * for createShaderTexture ports verbatim, PLUS `vRay`: the world-space view ray through the pixel
   * (unnormalized; normalize it), which makes a directional sky - a
   * horizon gradient, a sun disc, stars - a few lines of fragment code.
   * The background is an ordinary scene entry, so it may also declare
   * `uniform vec3 uCamPos` (the ray's origin) and any name written through
   * scene.setParams (an app clock for an animated sky).
   *
   * A skybox (SkyboxOptions): `{ cube, intensity?, rotation? }` samples a
   * cube map along the same ray. Replacing one skybox with another
   * rewrites the entry's params and textures without recompiling, so
   * `rotation` can animate from the reactive prop.
   *
   * Three's `scene.background = color` is `clearColor` here; a 2D image
   * form can arrive later as a non-breaking widening.
   */
  setBackground(source: string | BackgroundOptions | SkyboxOptions | null): void
  /**
   * Set, replace, or remove (null) the scene's environment: the cube map
   * every `lit` material created with `reflectivity` mirrors, blurred by
   * its `shininess`. Scene-level like Three's `scene.environment`,
   * Unity's environment reflections and Godot's sky-lit reflections: one
   * cube bound on every target the scene draws into, one shared-params
   * write for intensity and rotation, however many meshes reflect (a
   * custom material composes ENVIRONMENT from `@solidrt/3d/glsl`). No
   * per-material map. Typically the skybox's own cube, turned with it.
   * Not an ambient light source yet: the hemisphere light stays the
   * ambient term.
   */
  setEnvironment(env: EnvironmentOptions | null): void
  /**
   * The resolve's tone mapping, applied once per pixel to the buffer -
   * every material, the background, the clearColor alike: "none"
   * (default) clamps the linear result, "aces" compresses highlights on
   * the filmic curve. One shared-params write (`uToneMapping`, the
   * RESOLVE set in `@solidrt/3d/glsl` declares), like Three's
   * renderer.toneMapping and Godot's Environment tonemap. A blendSpace
   * "display" scene has no resolve stage: any curve throws there, "none"
   * is a no-op.
   */
  setToneMapping(mode: ToneMapping): void
  /**
   * The resolve's exposure (default 1): the buffer is scaled by it before
   * tone mapping, so a scene lit in physical-ish units is brought into
   * range here rather than by dimming every light. One shared-params
   * write (`uExposure`), like Three's toneMappingExposure. A blendSpace
   * "display" scene has no resolve stage: any other exposure throws
   * there, 1 is a no-op.
   */
  setExposure(exposure: number): void
  /**
   * Replace the scene's RESOLVE: the one full-screen pass that turns the
   * buffer (`hdrTexture`, premultiplied linear light) into `texture`
   * (display pixels) - the place a post effect that needs radiance
   * lives (Godot's glow sits in its tonemap pass; Three's bloom reads the
   * HDR render before OutputPass). Fragment GLSL with the shader-target
   * contract (vUV 0..1 top-left origin, iResolution, fragColor), `uniform
   * sampler2D uScene` (the buffer) and the RESOLVE set declared: end with
   * `fragColor = resolveColor(rgb, alpha)` for the scene's exposure, tone
   * mapping and encode. The object form binds extra textures the source
   * declares (a bloom chain's result), and its `header: false` takes a
   * complete source that declares the contract and `uScene` itself, with
   * no RESOLVE set (see ResolveOptions.header). Any name written through
   * scene.setParams is readable. The default is DEFAULT_RESOLVE (one
   * sample through resolveColor). A textures-only change rebinds in
   * place; a source change recompiles. A function form receives the
   * buffer id, like the option.
   */
  setResolve(resolve: ResolveInput): void
  /**
   * The stock bloom, or null for none (default): radiance above
   * `threshold` (default 1) blurred over `radius` rounds (default 2) at a
   * quarter of the target's size and added back at `intensity` (default
   * 0.5) - Godot's glow, Unity's Bloom, Three's UnrealBloomPass. A chain
   * of small passes per resolving target, re-rendered when the buffer
   * is; the default resolve composes it, and a custom one does by
   * declaring `uBloom` / `uBloomIntensity` (start from BLOOM_RESOLVE in
   * `@solidrt/3d/glsl`). Fans out to every view that has not set a
   * bloom of its own, like setFog. A blendSpace "display" scene has no
   * resolve stage: bloom on throws there, null (off) is a no-op, so a
   * component that mirrors an absent `bloom` prop asks nothing of it.
   */
  setBloom(bloom: BloomOptions | null): void
  /** The LOD quality knob (SceneOptions.lodBias): a multiplier on every
   * measured projected size, for the scene, its views and its shadow
   * tiles. Below 1 switches to far levels sooner. Null hands the knob
   * back to the quality row. */
  setLodBias(bias: number | null): void
  /** The soft shadow kernel's quality tier (SceneOptions.shadows.quality):
   * "hard" | "low" | "medium" | "high", or null for the quality row's.
   * One light-set write (`uShadowSearchTaps` / `uShadowFilterTaps`, and
   * `uShadowRadius` for the lights on the tier's width); no program
   * recompiles. */
  setShadowQuality(quality: ShadowQuality | null): void
  /** The scene target's multisample count from now on (SceneOptions.samples
   * live): the storage is reallocated under the same id, every entry and
   * binding kept. The scene stops following the quality row for it.
   * Throws above 1 on a `depth: "texture"` scene. */
  setSamples(samples: 1 | 2 | 4 | 8): void
  /** The scene's quality (SceneOptions.quality) from now on: a tier name,
   * a row object over the app tier, or null to follow the app tier. Live:
   * what the new row changes is applied - the shadow kernel (one light-set
   * write), the LOD bias and cross-fade, the multisample storage of the
   * scene and of the views that set none, the shadow atlas (map sizes and
   * cascade counts re-settle) - and what an explicit option or setter
   * already fixed stays. Probes keep the size they were made at. */
  setQuality(quality: QualityInput | null): void
  /** The quality row in force: every knob's current default (a copy). */
  quality(): QualityRow
  /** Stagger (ms) on the scene's root node, live (SceneOptions.stagger
   * is its creation form): null removes it. The 2d layer's setStagger. */
  setStagger(ms: number | null): void
  /** The time scale on the scene's root node, live (SceneOptions.timeScale
   * is its creation form): the rate every transition, enter, exit and
   * clip player in the scene runs at, 0 a pause that leaves the app's own
   * UI moving; null removes it (app time). A node declaring its own keeps
   * its subtree at that rate (see node setTimeScale). The 2d layer's
   * setTimeScale. */
  setTimeScale(scale: number | null): void
  /** The rate the scene's root runs at (setTimeScale): what the app's own
   * per-frame logic in this scene multiplies its step by. Null after
   * dispose, so a stale handle never lets JS motion run on unnoticed. */
  timeRate(): number | null
  /** The level a LOD group draws in the scene's own render (the thing to
   * read while tuning thresholds): the index into its levels, nearest
   * first, `levels.length` when culled past the last one, null before
   * the scene measured it. Views read their own through view.lodLevel;
   * an InstancedLod picks per instance, so this is its group's own
   * pick, not any instance's. Throws for a node with no levels. */
  lodLevel(group: SceneNode): number | null
  /** Occlusion culling in the scene's own render from now on
   * (SceneOptions.occlusion live). */
  setOcclusion(enabled: boolean): void
  /**
   * The scene's audio listener (flux:audio), created on first use: what
   * positional sounds on the scene's nodes are heard by (attachSound).
   * It hears from the scene's camera until setListener names a node.
   * For placing a sound by hand through @solidrt/core/audio's emitter
   * option; destroyed with the scene.
   */
  listener(): Listener
  /**
   * Hear positional sounds from this node instead of the camera (a
   * third-person rig's body, a first-person head), its local -z forward
   * and +x right; null returns to the camera. The node must be in this
   * scene or outside any; while it is out of the scene the camera hears.
   */
  setListener(node: SceneNode | null): void
  /** Why the mesh is not drawn in the scene's own render, or "on": the
   * first of "hidden", "frustum", "occluded", "lod" that applies, as the
   * core last decided it (after a settle, the state the next frame draws
   * with); null while the mesh has no entry there (not added, masked
   * out). Views read their own through view.cullState. */
  cullState(mesh: Mesh): CullState | null
  /**
   * Project a world point to scene pixels: origin top-left, y down - the
   * output texture's own coordinate space, ready for overlay layout (HUD
   * markers, labels). `w` is the point's camera-forward distance in world
   * units under either projection (useful for depth-ordering or
   * distance-scaling markers, and unproject's exact input). Returns null
   * for a point at or behind a PERSPECTIVE camera's plane - such a point
   * has no place on screen; a parallel projection places every point, so
   * an orthographic camera never returns null and `w` may be zero or
   * negative there (negative near is legal ortho). Reflects a pending
   * setCamera immediately.
   */
  project(point: Vec3): { x: number; y: number; w: number } | null
  /**
   * project()'s exact inverse (Unity's ScreenToWorldPoint, Godot's
   * project_position): the world point at scene pixel (`x`, `y`) and
   * camera-forward distance `w`, copied into `out` (or a fresh Vec3).
   * project()'s `w` round-trips under either projection - the
   * drag-at-depth recipe: project the grabbed point once, keep its `w`,
   * unproject each pointer move to slide the object at its original
   * depth. Reflects a pending setCamera immediately, like project().
   */
  unproject(x: number, y: number, w: number, out?: Vec3): Vec3
  /** The camera's view-projection matrix, copied into `out` (or a fresh
   * mat4). The batch escape hatch; for single points use project(). */
  viewProj(out?: Mat4): Mat4
  /**
   * Cast the camera ray through a scene pixel (top-left origin, y down -
   * project()'s space, the inverse direction) and return every visible
   * mesh it hits, nearest first. An ordinary mesh tests per triangle
   * against its geometry (hits carry `face`, `uv`, a world-space `normal`
   * facing the ray, and a ray through a knot's hole misses); a record
   * mesh is tested by its box's faces (a `normal`, no `face`/`uv`), a
   * sprite by the quad it draws (its anchor and screen-size clamp
   * included: a `normal`, no `face`/`uv`). Broadphase runs over a BVH kept in step
   * by the sync walk, and a large geometry's triangles are BVH-indexed
   * too (built by the first ray that reaches it), so merged static
   * geometry stays cheap to query. Reflects pending setTransform/add
   * writes immediately (the sync is flushed).
   */
  pick(x: number, y: number): Hit[]
  /** pick()'s world-space half: the same query along an arbitrary ray.
   * `direction` need not be normalized; distances are world units. */
  raycast(origin: Vec3, direction: Vec3, opts?: QueryOptions): Hit[]
  /**
   * Every mesh the volume touches (Unity's OverlapSphere/Box/Capsule,
   * Godot's intersect_shape), each with its deepest contact. Tested per
   * triangle in world space against the same shapes raycast() uses, so
   * an undrawn collider layer answers through `opts.layers`, and any
   * transform holds; a sprite counts by its box, an instanced mesh by
   * its instances (each a shape), and a record mesh's population box is
   * a ray's alone (never a solid to a body). A mesh is a surface (a
   * volume wholly inside a closed mesh with no triangle in reach touches
   * nothing), a box a solid (a volume whose center lies inside it is
   * pushed out of the nearest face). Unordered; reflects pending writes
   * like raycast().
   */
  overlap(volume: Volume, opts?: QueryOptions): Overlap[]
  /**
   * The volume moved by `motion`: every mesh it touches on the way, at
   * its first touch, earliest first (Unity's SphereCast/CapsuleCast/
   * BoxCast, Godot's cast_motion). A volume already in contact reports
   * time 0 while the motion closes in, and nothing while it leaves or
   * slides along the contact - what lets a move-and-slide proceed along
   * a wall. A zero motion touches nothing. Same testing as overlap().
   */
  sweep(volume: Volume, motion: Vec3, opts?: QueryOptions): Impact[]
  /**
   * Move a body `motion` through the scene's colliders, sliding along
   * what it hits (Godot's move_and_slide, Unity's CharacterController.Move):
   * a capsule for a character, a sphere for a ball, a box for a crate.
   * The body first pushes out of anything it starts inside, then sweeps
   * and slides up to `maxSlides` times, then, unless the motion rises,
   * snaps down onto a floor within `floorSnap` - the floor it reports is
   * the one it ends on. One core call per body per frame; the loop's
   * sweeps and overlaps never leave the core. Colliders are whatever
   * `opts` selects (`layers`/`meshes`, as for sweep). Gravity is the
   * caller's: fold the fall into `motion` each frame, zero it while
   * `floor` is set (the snap keeps reporting the floor while the body
   * stands still); a walkable floor absorbs the vertical part.
   */
  moveAndSlide(volume: Volume, motion: Vec3, opts?: MoveOptions): MoveResult
  /**
   * pick()'s ray half (Unity's ScreenPointToRay, Godot's
   * project_ray_origin/normal): the camera ray through a scene pixel,
   * fresh arrays each call, for intersection work pick() cannot do - a
   * drag plane, a ground grid, a raycast with the hits filtered
   * yourself. `direction`'s camera-forward component is 1 (see
   * ScreenRay), and raycast() takes it as-is. Reflects a pending
   * setCamera immediately.
   */
  screenRay(x: number, y: number): ScreenRay
  /**
   * Element pointer handlers driving the node event fields
   * (onPointerDown/Move/Up/Enter/Leave/Wheel/Tap on nodes) and the
   * scene's listeners: spread onto the element that shows
   * `scene.texture`. The `<Scene>` component's built-in leaf carries them
   * automatically; with `output` (or imperative use), spread them
   * yourself: `<texture src={scene.texture} {...scene.handlers} />`.
   * The element event model one tree deeper, with the scene as the root
   * of the walk: the nearest hit is the target (the struck instance of an
   * instanced mesh, else the mesh), down/move/up/wheel bubble through its
   * ancestors and end at the scene's listeners (`listen`); over empty
   * space the walk is the scene alone. stopPropagation stops the walk,
   * and a stopped down claims the whole press. Capture is per pointer to
   * the press target, the scene included: a drag keeps delivering to what
   * it pressed, with `point`/`distance` null while the ray misses it.
   * Enter/leave pair on the struck node alone, on hover changes. Taps are
   * synthesized (a same-target release within the slop, alone for the
   * press, `tapCount` for repeats). Hover reacts to pointer MOTION - a
   * mesh animating under a still pointer fires nothing until the pointer
   * moves (the element hit-test has the same limit).
   *
   * Coordinates assume the leaf is LAID OUT at the target size - true for
   * the built-in leaf and a d-texture at natural size, under any ancestor
   * transforms or design-size fits (the hit test undoes them). A leaf laid out
   * at a different size needs handlersFor instead.
   */
  handlers: SceneHandlers
  /** handlers for a leaf whose LAYOUT size differs from the target size -
   * the supersampling pattern, where the target renders larger than the
   * box showing it. `layout` is read per event, so a resize-reactive
   * layout just works: `scene.handlersFor(() => ({ width: w(), height:
   * h() }))`. */
  handlersFor(layout: () => { width: number; height: number }): SceneHandlers
  /**
   * Add a listener at the root of the pointer walk (the `<Scene>`
   * component's onPointerDown/Move/Up, onWheel and onTap props do this):
   * it sees every event the node chain lets through, hit or miss -
   * `event.mesh` is the hit it bubbled from, null over empty space - with
   * `x`/`y` in scene pixels. Listeners all run, in registration order
   * (the root is the last stop, nothing is left to claim); a stopped DOWN
   * claims the whole press for the chain, so that pointer's move, up and
   * tap never arrive. Returns the remover. A pointer feed listens here
   * through feedPointer, so a camera control bound to the feed respects a
   * mesh's claim.
   */
  listen(listener: ScenePointerListener): () => void
  /**
   * A second rendering of this scene: its own draw target and camera,
   * the same meshes and lights. Each mesh gets one entry in the view's
   * target, bound as one more draw sink of the mesh's core node, so a
   * move feeds every target from the one flush and the app writes
   * nothing per view. Views share the scene's geometry buffers and
   * (unless `overrideMaterial`) its materials; the light set and
   * scene.setParams names fan out to every view, view.setParams is the
   * view's own channel. A view draws the scene's background behind its
   * meshes unless `background: false` (then its backdrop is its
   * clearColor), and a view has no picking or pointer events. Views die
   * with the scene; `view.dispose()` drops
   * one early.
   */
  createView(opts: ViewOptions): ViewHandle
  /**
   * A reflection probe: the scene rendered into a cube map from a point,
   * six faces at 90 degrees - Three's CubeCamera, Unity's and Godot's
   * realtime ReflectionProbe - for the environment a moving object
   * mirrors its surroundings through. A view under the hood (one entry
   * list, the light set and scene params fanned out) that also draws the
   * scene's background behind the meshes, as a probe does in every
   * engine, rendered only by
   * `probe.update()`, which the app calls when the surroundings moved:
   * six scene passes each time, then the GPU prefilter into the roughness
   * chain (unless `prefilter: false`), so `standard` blurs it by
   * roughness exactly as it does a baked environment. Probes die with
   * the scene.
   */
  createReflectionProbe(opts: ReflectionProbeOptions): ReflectionProbe
  /**
   * Bake the background into an environment: a reflection probe at the
   * origin that sees no mesh (layer mask 0), so its six `size` faces
   * (default the quality row's probeSize) hold the background alone - the
   * GLSL sky or the skybox,
   * exactly as the scene draws it, LINEAR like every buffer (a sky
   * fragment writes light, never display pixels) - then GGX-prefiltered
   * into the chain
   * `standard` samples by roughness: Godot's sky-to-radiance bake, a
   * procedural sky lighting the scene, or a hi-res LDR skybox reduced to
   * an environment. A snapshot: bake again when the sky changed. Returns
   * the cube for `environment={{ cube }}` - a mipmapped cube draw target,
   * 8-bit linear like a probe, NOT auto-freed (an environment normally
   * lives as long as the app; destroyTexture it otherwise). Throws
   * without a background.
   */
  bakeBackground(size?: number): TextureId
  /** Destroy the target (entries die with it). Idempotent. Material
   * pipelines are shared and survive (app-lifetime, see material.ts);
   * geometry buffers are reference-counted and freed with their last
   * entry (see geometry-gpu.ts). */
  dispose(): void
}

// A material reads attributes by name; the geometry's layout must carry
// every one it declares (the pipeline is built for that layout, so a
// missing channel would have no home) - an error, like the rest of the
// strict entry path. Extra channels are fine.
function checkLayout(material: Material, geometry: Geometry, what: string): void {
  let missing = missingAttributes(material, geometry)
  if (missing.length > 0) {
    throw new Error(
      what + " reads attributes the geometry layout (" + geometryKey(geometry) + ") lacks: " +
        missing.map(a => a.name + " " + a.format).join(", ") +
        " - add the channel with withAttribute()/withColors(), or use a material that does not read it",
    )
  }
}

// The debug name a mesh's draw entries report in the resource inventory
// (`/gpu`): its geometry's label (a model part's name, a generator's) -
// the same name whether the part is a plain mesh or a population - else a
// population's own label, else none.
function drawLabel(mesh: Mesh): string | undefined {
  return mesh.geometry.label ?? mesh._instances?.label
}

// The index range a mesh's entries draw: its own (setDrawRange) or the
// whole index list.
function meshRange(mesh: Mesh): { firstIndex: number; indexCount: number } {
  return mesh._range === null ? { firstIndex: 0, indexCount: mesh.geometry.indices.length } : { firstIndex: mesh._range.first, indexCount: mesh._range.count }
}

// An entry's initial params. The uNormal seed keys off the material flag
// because entry params validate strictly - and a material declaring
// uNormal without using it therefore throws right here, at add().
// The solid uLodFade: a fresh entry draws whole until the core writes a
// band position (a GL uniform reads zero until written, which would
// discard everything).
const LOD_SOLID = [1, 1]

function entrySeed(material: Material, params: ShaderParams | null, layers: number): ShaderParams {
  let seed: ShaderParams = { uModel: IDENTITY }
  if (material.normalMatrix) seed.uNormal = IDENTITY
  // No uClampSide seed: an entry that never clamps then carries no extra
  // param to upload per draw. Its uniform holds whatever side its program
  // last held (0 after the link, or another entry's), which the stock
  // stage ignores with both bounds off; the core writes the side of a
  // mesh that clamps (mesh.ts clampMesh) with its first uModel.
  if (material.lodFade) seed.uLodFade = LOD_SOLID
  // The mesh's layer membership, which lightVector masks lights against;
  // `| 0` because GLSL ES ints are signed 32-bit (all bits = -1). An
  // unwritten int uniform reads 0 - no light at all - so a lit entry is
  // always seeded.
  if (material.layered) seed.uLayers = layers | 0
  return { ...seed, ...material.params, ...params }
}

// A morphing entry's bindings: the geometry's packed targets (uMorphs and
// its width) and the weights texture (uMorphWeights): the mesh's owner's
// one row, or the population's row-per-slot texture on an instanced mesh
// (the shader reads row uMorphRow + gl_InstanceID). Only for a material
// whose program declares them (Material.morphed - the mesh's own, a
// morphed shadow stand-in); any other validates its bindings strictly.
// A plain owner's register is bound here if it was not yet (a mesh owner
// nothing wrote before its first morphing entry).
type MorphEntry = { textures: TextureBindings; params: ShaderParams }
function morphEntry(material: Material, mesh: Mesh): MorphEntry | null {
  if (material.morphed !== true) return null
  let packed = mesh._buffers?.morphs
  if (packed === null || packed === undefined) return null
  let weights = morphWeightsTexture(mesh)
  if (weights === null) return null
  return {
    textures: { uMorphs: packed.texture, uMorphWeights: weights },
    params: { uMorphWidth: packed.width, uMorphRow: 0 },
  }
}

// The weights texture a mesh's morphing entries bind, activating a plain
// owner's register on the way; null when nothing owns weights.
function morphWeightsTexture(mesh: Mesh): TextureId | null {
  let inst = mesh._instances
  if (inst !== null) return inst.morph?.texture ?? null
  return mesh._morphOwner === null ? null : activateMorph(mesh._morphOwner).texture
}

// An entry's sampler bindings: the material's, the mesh's own (a skin's
// uBones) when the material is the mesh's or a skinned stand-in (a
// skinned shadow variant declares uBones and needs the mesh's palette;
// other override programs may not declare the names, and per-entry
// bindings validate strictly), and the morph bindings when it morphs.
// A morphing material over geometry without targets has nothing to walk
// (and its uMorphs binding nothing to bind): rejected at add(), like a
// layout mismatch. A record mesh has no instance nodes to own weights,
// so its records cannot morph; an instanced mesh morphs per instance.
function checkMorph(material: Material, mesh: Mesh, site: string): void {
  if (material.morphed !== true) return
  if (mesh.geometry.morphs === undefined) throw new Error(site + " morphs (morph: true) but the geometry carries no morph targets")
  let inst = mesh._instances
  if (inst !== null && inst.nodes === null) throw new Error(site + " morphs, but a record mesh has no instance nodes to own weights (createInstancedMesh morphs per instance)")
  if (inst === null && mesh._morphOwner === null) throw new Error(site + " morphs but the mesh has no morph owner")
}

function entryTextures(material: Material, mesh: Mesh, morph: MorphEntry | null): TextureBindings | undefined {
  let textures = material.textures
  if ((material === mesh.material || material.skinned === true) && mesh._textures !== null) textures = { ...textures, ...mesh._textures }
  if (morph !== null) textures = { ...textures, ...morph.textures }
  return textures
}

// A buffer's clear color: the sRGB option decoded to premultiplied
// linear light in a linear scene (what the buffer holds and the resolve
// tone maps); a display-space buffer holds encoded pixels, so the sRGB
// components premultiply as they are.
function bufferClear(color: [number, number, number, number] | undefined, display: boolean): [number, number, number, number] | undefined {
  if (color === undefined) return undefined
  if (display) {
    let a = color[3]
    return [color[0] * a, color[1] * a, color[2] * a, a]
  }
  let c = premultipliedColor(color)
  return [c[0]!, c[1]!, c[2]!, c[3]!]
}

/**
 * Create a scene rendering into a depth-buffered draw target of the given
 * size. Returns the scene handle; `scene.texture` is the output. Inside a
 * reactive scope the scene disposes with the owner (opt out with
 * `autoFree: false`); outside one, call `dispose()` yourself.
 */
export function createScene(width: number, height: number, opts?: SceneOptions): Scene {
  let depthMode = opts?.depth ?? true
  if (depthMode === "texture" && (opts?.samples ?? 1) > 1) {
    throw new Error('createScene: depth "texture" cannot combine with samples (no multisampled sampleable depth) - render larger and display smaller instead')
  }
  // The quality row every unset knob defaults from: the scene's own input
  // (a tier name or a row over the app tier) resolved against the app
  // tier (core's quality()), re-resolved when either changes
  // (applyQuality, below). The knobs an option fixes keep their explicit
  // value beside it (the *Explicit variables).
  checkQualityInput(opts?.quality, "createScene")
  // Refused before anything is built: a throw at the root's declaration,
  // below, would leave the scene's resources behind.
  checkTimeScale(opts?.timeScale, "createScene")
  let qualityInput: QualityInput | null = opts?.quality ?? null
  let row: QualityRow = resolveQuality(qualityInput, untrack(appQuality))
  let samplesExplicit: 1 | 2 | 4 | 8 | null = opts?.samples ?? null
  // A sampleable depth is single-sample, whatever the row says.
  let samples = samplesExplicit ?? (depthMode === "texture" ? 1 : row.samples)
  // The scene target's layer mask; shadow views follow it (a mesh the
  // scene cannot see must not darken it).
  let sceneMask = checkMask(opts?.layers ?? 1, "createScene")
  // The casting lights already warned for layers disjoint from the
  // scene's (sync), so each is reported once.
  let disjointWarned = new WeakSet<CastingLight>()
  let label = opts?.label ?? "scene"
  let blendSpace = opts?.blendSpace ?? "linear"
  if (blendSpace !== "linear" && blendSpace !== "display") {
    throw new Error('createScene: expected blendSpace "linear" or "display", got ' + blendSpace)
  }
  let display = blendSpace === "display"
  if (display) {
    // Display space is LDR and has no resolve stage: everything that
    // acts on linear radiance past the fragment is off the table.
    for (let name of ["resolve", "bloom", "toneMapping", "exposure"] as const) {
      if (opts?.[name] !== undefined) throw new Error(`createScene: ${name} does not compose with blendSpace "display" (the buffer holds encoded display pixels; there is no resolve stage)`)
    }
  }
  // `texture` is the scene's BUFFER throughout this file: the draw target
  // every entry, sink, sort and param write names. The handle's `texture`
  // is its resolve (below); a display-space scene has no resolve and the
  // buffer is itself the displayable id.
  let texture = createDrawTarget(width, height, null, {
    depth: depthMode,
    format: display ? "rgba8" : bufferFormat(),
    clearColor: bufferClear(opts?.clearColor, display),
    samples,
    filter: display ? opts?.filter : undefined,
    wrap: display ? opts?.wrap : undefined,
    label,
    autoFree: false,
  })
  spatial.setDrawSort(texture, true)
  let resolve = display ? null : makeResolve(texture, width, height, opts?.resolve, { filter: opts?.filter, wrap: opts?.wrap }, label)
  let disposed = false
  let scheduled = false

  // Picking: the index and the narrowphase live in the spatial core; this
  // map turns a hit's core node back into the mesh, or the instance of an
  // instanced mesh (each instance node is its own leaf).
  let byNode = new Map<NodeId, Mesh | InstanceNode>()
  // The filter raycast/overlap/sweep hand the core: the scene root (the
  // arena is shared with other scenes and 2d layers), the query mask (the
  // scene's by default, so an undrawn layer needs an explicit opts.layers
  // to report) and, for an include-list, the meshes' nodes - an instanced
  // mesh's instances each being a leaf of their own.
  // One filter object per scene, refilled per query (the bindings read it
  // synchronously), so a query allocates nothing but its hits.
  let filter: QueryFilter = {}
  // `target` names the draw target whose LOD levels the query sees: the
  // scene's for its own queries, a view's for view.pick.
  let queryFilter = (qopts: QueryOptions | undefined, site: string, target: TextureId = texture): QueryFilter => {
    filter.root = root._node!
    filter.target = target
    filter.layers = qopts?.layers !== undefined ? checkMask(qopts.layers, site) : sceneMask
    if (qopts?.meshes === undefined) {
      filter.nodes = undefined
    } else {
      let nodes: NodeId[] = []
      for (let mesh of qopts.meshes) {
        if (mesh._node !== null) nodes.push(mesh._node)
        if (mesh._instances !== null) nodes.push(...instanceGroup(mesh as InstancedMesh))
      }
      filter.nodes = nodes
    }
    return filter
  }
  // A hit's core node back to its mesh (and instance).
  let leafOf = (node: NodeId): { mesh: Mesh; instance: InstanceNode | null } | null => {
    let leaf = byNode.get(node)
    if (leaf === undefined) return null
    let instance = leaf.kind === "instance" ? leaf : null
    let mesh = instance !== null ? instance.mesh : (leaf as Mesh)
    if (mesh === null) return null
    return { mesh, instance }
  }
  let impactOf = (h: CoreImpact): Impact | null => {
    let leaf = leafOf(h.node)
    if (leaf === null) return null
    let impact: Impact = { mesh: leaf.mesh, time: h.time, point: h.point, normal: h.normal }
    if (leaf.instance !== null) impact.instance = leaf.instance
    return impact
  }
  // Nodes whose transform changed since the last sync (deduped by the
  // _moved flag): what the light and transparent-order bookkeeping
  // reacts to, since which meshes moved is the core's knowledge now.
  let moved: SceneNode[] = []
  // Populated meshes with record writes to publish at the next sync.
  let recordsDirty = new Set<Mesh>()
  // The attached sprites under a screen-size floor: they draw beyond any
  // box, so a pick tests each of them, not only the ray's index hits. A
  // sprite whose material turns no quad (no billboard) is not one: its
  // facts carry no clamp (refreshSprite).
  let flooredSprites = new Set<Mesh>()
  let sortFloored = (mesh: Mesh): void => {
    if (mesh._sprite !== null && mesh._sprite.minPx > 0) flooredSprites.add(mesh)
    else flooredSprites.delete(mesh)
  }
  // Instanced meshes whose cull group - their live instance nodes - changed
  // since the last sync: one setCullGroup per mesh however many entered
  // or left.
  let groupDirty = new Set<InstancedMesh>()
  // bindMatrixRecord's buffer list, refilled per instance.
  let instanceBuffers: BufferId[] = []
  let instanceGroup = (mesh: InstancedMesh): NodeId[] => {
    let members: NodeId[] = []
    for (let n of mesh._instances.nodes.slots) if (n !== null && n._node !== null) members.push(n._node)
    return members
  }

  // Live meshes (those holding a draw entry) in add order; the background
  // entry never joins this list. Draw order is the core's (setDrawSort on
  // every sorted target): each mesh's bind carries its sort key (setDrawKey
  // re-keys on a renderOrder change), and a flush that moved a node,
  // changed a binding or moved a target's view re-keys that target's
  // entries.
  let meshes: Mesh[] = []
  let keyDraw = (mesh: Mesh) => spatial.setDrawKey(mesh._node!, drawQueue(mesh.material), mesh.renderOrder)
  // Attached lights in attach order (= light index); any change to the
  // set, a light's fields, or a light's world matrix rewrites the shared
  // light params at the end of the sync - one write, however many meshes.
  let lights: Light[] = []
  let lightsDirty = false
  // The list changed shape (attach, detach) since sync last checked the
  // light cap.
  let lightSetDirty = false
  // uLightDir and uLightPos are CORE-DRIVEN: each light's slots are
  // shared-slot sinks following the node's world transform - the
  // direction slot (bindDirectionSlot) with -direction as the local
  // vector (the shader wants the vector TOWARD the light; a spot's axis
  // the same way), the position slot (bindPositionSlot) for the
  // positional types - so a light that merely moves costs no JS.
  // This rewrite runs on attach/detach/field changes (and a new view)
  // only and owns the rest: types, colors, cone/falloff params, count,
  // hemisphere. The light set is scene state, so it lands on the scene
  // target and every view target.
  let vecScratch = new Float32Array(3)
  // SPOT_PENUMBRA_MIN floors the cone's inner-outer cosine window so a
  // hard rim (penumbra 0) is still a defined smoothstep edge pair.
  const SPOT_PENUMBRA_MIN = 1e-3
  let shadowQualityExplicit: ShadowQuality | null = opts?.shadows?.quality ?? null
  if (shadowQualityExplicit !== null && SHADOW_QUALITY_TIERS[shadowQualityExplicit] === undefined) {
    throw new Error('createScene: shadows.quality must be "hard", "low", "medium" or "high", got ' + shadowQualityExplicit)
  }
  // The kernel tier in force: the explicit one, else the row's.
  let shadowQuality = (): ShadowQuality => shadowQualityExplicit ?? row.shadows
  let writeLights = () => {
    lightsDirty = false
    let sky: Vec3 = [0, 0, 0]
    let ground: Vec3 = [0, 0, 0]
    let types: number[] = []
    let colors: number[] = []
    let coneFalloff: number[] = []
    let bias: number[] = []
    let normalBias: number[] = []
    let radius: number[] = []
    // uShadowSize: a directional light's tangent of half its angular
    // size (unitless, the penumbra per unit of caster-to-receiver
    // distance), a spot's or point's source radius in world units.
    let size: number[] = []
    // Layer masks cross to GLSL as signed 32-bit ints (all bits = -1,
    // the no-hemisphere default; the shader only ANDs the bit pattern).
    let masks: number[] = []
    let hemiMask = -1
    let tier = SHADOW_QUALITY_TIERS[shadowQuality()]
    let count = 0
    for (let light of lights) {
      if (light.type === "hemisphere") {
        let k = light.intensity
        let s = linearColor(light.sky)
        let g = linearColor(light.ground)
        sky = [s[0]! * k, s[1]! * k, s[2]! * k]
        ground = [g[0]! * k, g[1]! * k, g[2]! * k]
        hemiMask = light.layers | 0
        continue
      }
      // A light past the cap is not lit (sync reports the set once): its
      // slots would overrun the MAX_LIGHTS arrays.
      if (count >= MAX_LIGHTS) continue
      if (light.type !== "point") {
        vecScratch[0] = -light.direction[0]
        vecScratch[1] = -light.direction[1]
        vecScratch[2] = -light.direction[2]
        spatial.bindDirectionSlot(light._node!, texture, "uLightDir", MAX_LIGHTS * 3, count, vecScratch)
        for (let v of views) spatial.bindDirectionSlot(light._node!, v.texture, "uLightDir", MAX_LIGHTS * 3, count, vecScratch)
      }
      if (light.type !== "directional") {
        spatial.bindPositionSlot(light._node!, texture, "uLightPos", MAX_LIGHTS * 3, count)
        for (let v of views) spatial.bindPositionSlot(light._node!, v.texture, "uLightPos", MAX_LIGHTS * 3, count)
      }
      types.push(light.type === "directional" ? 0 : light.type === "spot" ? 1 : 2)
      let c = linearColor(light.color)
      let k = light.intensity
      colors.push(c[0]! * k, c[1]! * k, c[2]! * k)
      if (light.type === "spot") {
        let pen = Math.max(light.penumbra, SPOT_PENUMBRA_MIN)
        let rad = (light.angle * Math.PI) / 180
        coneFalloff.push(Math.cos(rad * (1 - pen)), Math.cos(rad), light.distance, light.decay)
      } else if (light.type === "point") {
        coneFalloff.push(0, 0, light.distance, light.decay)
      } else {
        coneFalloff.push(0, 0, 0, 0)
      }
      bias.push(light.shadow.bias)
      normalBias.push(light.shadow.normalBias)
      radius.push(light.shadow.radius ?? tier.radius)
      size.push(light.type === "directional" ? Math.tan((light.angularSize * Math.PI) / 360) : light.sourceRadius)
      masks.push(light.layers | 0)
      count++
    }
    for (let i = count; i < MAX_LIGHTS; i++) {
      types.push(0)
      colors.push(0, 0, 0)
      coneFalloff.push(0, 0, 0, 0)
      bias.push(0)
      normalBias.push(0)
      radius.push(1)
      size.push(0)
      masks.push(0)
    }
    // The shadow set rides with the lights. Per casting light i: its
    // map slots as uShadowFirst[i] + uShadowCount[i] (0 = a receiving
    // material draws that light plain) and its biases; per map slot j its
    // tile of the atlas as uShadowRect[j] in atlas UV (the whole map in
    // an unused slot - never read). The atlas depth binds twice - as the
    // comparison uShadowAtlas and as the plain uShadowDepth the blocker
    // search reads raw depth through (the engine picks the sampler by
    // the declared type) - the white placeholder when nothing casts, so
    // every receiving target always has both samplers bound.
    let first: number[] = new Array(MAX_LIGHTS).fill(0)
    let counts: number[] = new Array(MAX_LIGHTS).fill(0)
    let rects: number[] = []
    let atlas = shadowSys.atlas()
    let shadowMap = atlas !== null ? depthTexture(atlas.texture) : shadowSys.placeholder()
    let maps: Record<string, TextureId> = {
      uShadowAtlas: shadowMap,
      uShadowDepth: shadowMap,
      uEnv: environment ?? envPlaceholder,
    }
    shadowSys.forEachShadowSlot((slot, i, c, r) => {
      if (c === 0) first[i] = slot
      counts[i] = counts[i]! + 1
      let a = atlas!
      rects.push(r.x / a.width, r.y / a.height, r.width / a.width, r.height / a.height)
    })
    for (let slot = rects.length / 4; slot < MAX_SHADOW_MAPS; slot++) rects.push(0, 0, 1, 1)
    let params: ShaderParams = {
      uHemiSky: sky,
      uHemiGround: ground,
      uHemiMask: hemiMask,
      uLightCount: count,
      uLightType: types,
      uLightColor: colors,
      uLightParams: coneFalloff,
      uLightMask: masks,
      uShadowFirst: first,
      uShadowCount: counts,
      uShadowBias: bias,
      uShadowNormalBias: normalBias,
      uShadowRadius: radius,
      uShadowSize: size,
      uShadowSearchTaps: tier.search,
      uShadowFilterTaps: tier.filter,
      uShadowRect: rects,
    }
    receivingTargets(t => {
      setTargetParams(t, params)
      // A probe never samples its own cube while rendering it (a same-pass
      // feedback the engine rejects): its faces see a black environment.
      setTargetTextures(t, ownsEnvironment(t) ? { ...maps, uEnv: envPlaceholder } : maps)
    })
    // A slot change (a light attached, detached or reordered) moves every
    // matrix too: rewrite the whole array once.
    shadowSys.markMatricesDirty()
  }
  // `skybox`: the entry runs the library's cube-map fragment (its params
  // and textures are rewritable in place); false = app GLSL.
  // `sky` is the skybox source (its cube and knobs) for the bake, null
  // for a GLSL background.
  // `entries` is the background's draw entry per target that draws it:
  // the scene's own and every sky view's (a reflection probe). Each is
  // bound to the scene root in the background queue, so the core's sort
  // keeps it first and its visibility follows the root's; the root's
  // matrix is not written (the program has no uModel).
  let background: { pipeline: RenderPipelineId; program: ProgramId; sky: SkyboxOptions | null; entries: Map<TextureId, DrawId> } | null = null
  let attachBackground = (target: TextureId) => {
    if (background === null) return
    let sky = background.sky
    let params = sky === null ? null : skyboxParams(sky, "scene.setBackground")
    let textures = sky === null ? undefined : { uSky: sky.cube }
    let entry = addDraw(target, background.pipeline, params, { vertexCount: 3, textures, instanceCount: 0 })
    background.entries.set(target, entry)
    spatial.bindDraw(root._node!, target, entry, { params: false, queue: QUEUE_BACKGROUND })
  }
  let detachBackground = (target: TextureId, entry: DrawId) => {
    if (root._node !== null) spatial.unbindDraw(root._node, target)
    removeDraw(target, entry)
  }
  // The environment cube bound as uEnv on every receiving target (the
  // light rewrite seeds it on new targets); null binds the placeholder,
  // the scene's own 1x1 black cube.
  let environment: TextureId | null = null
  let envPlaceholder = createEnvironmentPlaceholder(label + "-env-none")
  let camera = makeCamera()
  let clip: Vec4 = [0, 0, 0, 0]
  let pickOrigin: Vec3 = [0, 0, 0]

  // The camera ray through a pixel of `cam` over a tw x th target, into the
  // pickOrigin/pickDir
  // scratches. The direction keeps a camera-forward component of 1
  // (perspective: (cx, cy, -1) in the camera frame; ortho: unit forward),
  // so origin + w * direction is the world point at camera-forward
  // distance w - what unproject() banks on. pick()/screenRay()/
  // unproject() all cast exactly this ray.
  let pixelRayOf = (cam: Camera, tw: number, th: number, x: number, y: number): void => {
    ensureCamera(cam, tw, th)
    let v = cam.view
    let o = cam.ortho
    if (o === null) {
      // The camera-frame ray through the pixel, inverting project()'s
      // mapping: the baked y-down clip flip is why pixel y converts with
      // no negation there and one here.
      let f = 1 / Math.tan(((cam.fov * Math.PI) / 180) / 2)
      let cx = (((x / tw) * 2 - 1) * (tw / th)) / f
      let cy = -((y / th) * 2 - 1) / f
      // The view's upper 3x3 rows are the camera axes, so its transpose
      // carries the camera-space direction (cx, cy, -1) to world.
      pickDir[0] = cx * v[0] + cy * v[1] - v[2]
      pickDir[1] = cx * v[4] + cy * v[5] - v[6]
      pickDir[2] = cx * v[8] + cy * v[9] - v[10]
      pickOrigin[0] = cam.eye[0]
      pickOrigin[1] = cam.eye[1]
      pickOrigin[2] = cam.eye[2]
      return
    }
    // Orthographic: every ray runs along the camera's forward axis; the
    // pixel picks where on the camera plane it starts (top row = top).
    let cx = o.left + (x / tw) * (o.right - o.left)
    let cy = o.top + (y / th) * (o.bottom - o.top)
    pickOrigin[0] = cam.eye[0] + cx * v[0] + cy * v[1]
    pickOrigin[1] = cam.eye[1] + cx * v[4] + cy * v[5]
    pickOrigin[2] = cam.eye[2] + cx * v[8] + cy * v[9]
    pickDir[0] = -v[2]
    pickDir[1] = -v[6]
    pickDir[2] = -v[10]
  }
  let pixelRay = (x: number, y: number): void => pixelRayOf(camera, width, height, x, y)
  // project() for any camera over a tw x th target (the scene's, a view's).
  let projectWith = (cam: Camera, tw: number, th: number, point: Vec3): { x: number; y: number; w: number } | null => {
    ensureCamera(cam, tw, th)
    transformPoint(clip, cam.viewProj, point)
    let w = clip[3]
    if (w < 1e-6) return null
    // perspective() bakes the y-down clip flip, so NDC maps straight to
    // top-left-origin pixels with no negation here.
    let x = ((clip[0] / w) * 0.5 + 0.5) * tw
    let y = ((clip[1] / w) * 0.5 + 0.5) * th
    if (cam.ortho !== null) {
      // An orthographic clip w is 1 everywhere (every point projects, the
      // divides above are no-ops) and carries no depth, so `w` reports
      // the camera-forward distance off the view row instead - the same
      // meaning as the perspective clip w, and unproject's exact input.
      let v = cam.view
      w = -(v[2] * point[0] + v[6] * point[1] + v[10] * point[2] + v[14])
    }
    return { x, y, w }
  }

  // Views (scene.createView): more targets drawing the same meshes from
  // their own cameras. A view holds one entry per mesh in its target,
  // bound as one more draw sink of the mesh's core node, so the flush
  // that writes the scene's entry writes the view's too. Sorted like the
  // scene (view-space keys from the view's own camera); an overridden
  // view is not sorted at all.
  type ViewRecord = {
    /** The view's BUFFER (a 2D draw target, a tile, or a cube). */
    texture: TextureId
    /** The view's resolve, the displayable output; null for a shadow
     * view, a probe and a tile (the atlas is the app's to resolve). */
    resolve: ResolveRecord | null
    /** Whether the view set its own bloom (the `bloom` option or
     * view.setBloom): the scene's setBloom then skips it. */
    ownBloom: boolean
    /** Whether the view's multisample count follows the scene's quality
     * row: a 2D target of its own (not a tile, a probe or a shadow tile)
     * that neither set `samples` nor keeps a sampleable depth, until
     * view.setSamples fixes one. */
    rowSamples: boolean
    width: number
    height: number
    /** Debug label: the option, else the scene's plus -view/-probe. */
    label: string
    override: Material | null
    /** The instanced meshes an override view leaves out: the override
     * declares no instanceBuffers, so it cannot place their records
     * (ViewOptions.overrideMaterial). Kept so sync() reports them once
     * per view, over the settled set. */
    skipped: Set<Mesh>
    skippedReported: boolean
    /** Non-null marks a SHADOW view and names its caster set (m =>
     * m.castShadow). Re-evaluated per mesh by _setCast; also picks the
     * caster's own shadow material variant over the depth override. */
    shadowFilter: ((mesh: Mesh) => boolean) | null
    /** The casting light a SHADOW view renders for (null otherwise):
     * its `layers` compose the view's mask with the scene's, so a mesh
     * the light cannot see casts nothing into its map. */
    shadowLight: CastingLight | null
    /** Layer mask: the view draws the meshes whose `layers` intersect
     * it. A shadow view's is the scene's masked by its light's layers. */
    mask: number
    /** Names the view set itself (view.setParams, the fog option): the
     * scene's fan-out skips them so a view override survives scene-wide
     * writes. */
    ownNames: Set<string>
    camera: Camera
    entries: Map<Mesh, DrawId>
    /** A reflection probe's target is a cube draw target of this face
     * edge, rendered face by face through probe.update(); null for a
     * 2D view. */
    cube: number | null
    /** A probe's public cube: the chain prefiltered from its target, or
     * the target itself when sharp (null for a 2D view). When it is the
     * scene's environment, the probe's own faces bind the placeholder. */
    probeCube: TextureId | null
    /** Whether the scene's background draws on this target, first in its
     * list (a probe, and a view unless `background: false`); otherwise
     * the backdrop is the clearColor. */
    sky: boolean
    /** A createView view's pointer dispatch, disposed with the view (its
     * presses' arena claims go back); null on a probe. */
    pointer: PointerInput | null
    disposed: boolean
  }
  let views: ViewRecord[] = []
  // Every name scene.setParams has merged so far, replayed on a new view.
  let sceneParams: ShaderParams = {}
  // The scene's bloom (setBloom), applied to every resolving view that
  // has not set its own.
  let sceneBloom: BloomOptions | null = null
  // Every target a receiving material can draw into: the scene's and each
  // view's but the shadow views (binding a target's own depth into it
  // would be same-pass feedback).
  let receivingTargets = (fn: (target: TextureId) => void) => {
    fn(texture)
    for (let v of views) if (v.shadowFilter === null) fn(v.texture)
  }
  // Whether receiving target `t` is the probe whose cube is the scene's
  // environment (the faces, or the chain prefiltered from them): it
  // samples the placeholder instead of itself.
  let ownsEnvironment = (t: TextureId) => environment !== null && views.some(v => v.texture === t && v.probeCube === environment)
  // A mesh's own environment on one entry (Mesh.environment, applied
  // where the material reflects - Material.env): the same uEnv* names
  // the scene writes per target, written per entry, and the entry's
  // beat the target's (specific beats general). `probeCube` guards a
  // probe against sampling its own cube through an override - the
  // black placeholder stands in, writeLights' target-level rule at
  // entry grain (the engine rejects the same-pass feedback outright).
  let envOverride = (mesh: Mesh, material: Material, probeCube: TextureId | null): { params: ShaderParams; cube: TextureId | null } | null => {
    if (mesh.environment === undefined || material.env !== true) return null
    let e = mesh.environment
    return {
      params: environmentParams(e, "setEnvironment"),
      cube: e === null ? null : probeCube !== null && probeCube === e.cube ? envPlaceholder : e.cube,
    }
  }
  // The mesh's entry in the scene's OWN target - what mesh._entry is.
  // Created when the scene mask admits the mesh, dropped when it stops:
  // the same lifecycle a view entry has, so `_buffers` (not `_entry`) is
  // the attached-to-the-scene sentinel.
  // Mixer curves routed into a mesh's scalar params (Mixer.bindCurve):
  // applied to every entry the mesh has and gets, through the core's
  // curve sinks (one per entry); a binding whose mixer has no rig yet
  // waits for the mixer to re-apply it.
  let curveBindings = new Map<Mesh, CurveBinding[]>()
  let applyCurve = (mesh: Mesh, b: CurveBinding, on: boolean) => {
    let rig = b.mixer._rig
    if (rig === null) return
    let route = (t: TextureId, entry: DrawId) => (on ? spatial.bindCurveParam(rig, b.curve, t, b.param, entry) : spatial.unbindCurveParam(rig, b.curve, t, entry))
    if (mesh._entry !== null) route(texture, mesh._entry)
    for (let v of views) {
      let entry = v.entries.get(mesh)
      if (entry !== undefined && v.override === null) route(v.texture, entry)
    }
  }
  let applyCurves = (mesh: Mesh, entryTexture: TextureId, entry: DrawId) => {
    for (let b of curveBindings.get(mesh) ?? []) {
      let rig = b.mixer._rig
      if (rig !== null) spatial.bindCurveParam(rig, b.curve, entryTexture, b.param, entry)
    }
  }
  let attachScene = (mesh: Mesh) => {
    if (mesh._entry !== null) return
    if ((mesh.layers & sceneMask) === 0) return
    let inst = mesh._instances
    let bufs = mesh._buffers!
    // The entry starts switched off: it has no world matrix yet - the walk
    // in sync() computes one - and _schedule() defers that to the sync
    // (the frame's publish pass, or a microtask), so added live it would
    // draw at the seeded identity until then. The
    // mismatch branch in sync() turns it on in the same pass that writes
    // uModel.
    let morph = morphEntry(mesh.material, mesh)
    let env = envOverride(mesh, mesh.material, null)
    let params = morph === null ? mesh._params : { ...morph.params, ...mesh._params }
    if (env !== null) params = { ...env.params, ...params }
    let textures = entryTextures(mesh.material, mesh, morph)
    if (env !== null && env.cube !== null) textures = { ...textures, uEnv: env.cube }
    // Every camera entry of an ordered population declares the order and
    // draws its own draw list, sorted under its own camera.
    let order = inst?.order ?? null
    mesh._entry = addDraw(texture, mesh.material.pipeline(mesh.geometry, geometryTopology(mesh.geometry)), entrySeed(mesh.material, params, mesh.layers), {
      buffers: [...bufs.buffers, ...(inst !== null ? instanceBinding(mesh.material, inst) : [])],
      indexBuffer: bufs.index,
      indexFormat: bufs.indexFormat,
      ...meshRange(mesh),
      textures,
      instanceCount: 0,
      ...(order !== null ? { instanceOrder: entryInstanceOrder(order, mesh.material, bufs.buffers.length) } : {}),
      label: drawLabel(mesh),
    })
    // The core turns the entry on (with the world matrix) at the next
    // flush, and off again whenever the node or an ancestor hides.
    spatial.bindDraw(mesh._node!, texture, mesh._entry, drawBinding(mesh.material, mesh, inst, order !== null && order.position))
    if (mesh._entry !== null) applyCurves(mesh, texture, mesh._entry)
  }
  let detachScene = (mesh: Mesh) => {
    if (mesh._entry === null) return
    for (let b of curveBindings.get(mesh) ?? []) if (b.mixer._rig !== null) spatial.unbindCurveParam(b.mixer._rig, b.curve, texture, mesh._entry)
    if (mesh._node !== null) spatial.unbindDraw(mesh._node, texture)
    if (!disposed) removeDraw(texture, mesh._entry)
    mesh._entry = null
  }
  // The material a view draws a mesh with: a shadow view lets a caster's
  // material pick its own depth variant (its cull side, cutout, skinning
  // - or the class's shadowVertex, the instanced placement); any other
  // override view draws exactly what it was given.
  let viewMaterial = (v: ViewRecord, mesh: Mesh): Material =>
    v.override !== null ? (v.shadowFilter !== null ? (mesh.material.shadow ?? v.override) : v.override) : mesh.material
  let attachView = (v: ViewRecord, mesh: Mesh) => {
    if (v.entries.has(mesh)) return
    let inst = mesh._instances
    if (v.shadowFilter !== null && !v.shadowFilter(mesh)) return
    // Lines and points cast nothing: a one-pixel wireframe in a shadow
    // map is speckle on the floor, never a shadow anyone wanted.
    if (v.shadowFilter !== null && geometryTopology(mesh.geometry) !== "triangles") return
    if ((mesh.layers & v.mask) === 0) return
    let material = viewMaterial(v, mesh)
    // An override pipeline cannot know a populated mesh's record layout,
    // so the mesh is skipped - unless the variant chosen above is
    // instanced itself (a class with shadowVertex, a stock material's
    // instanced depth pass), whose attributes must fit the records like
    // the main material's did at add().
    if (v.override !== null && inst !== null) {
      if (material.instanceBuffers === undefined) {
        // A caster without an instanced shadow variant casts none by
        // that rule; an app's override view dropping a mesh is invisible
        // in its output, so it is recorded for sync() to report.
        if (v.shadowFilter === null) v.skipped.add(mesh)
        return
      }
      checkInstancePairing(material, inst, "Shadow material")
    }
    let bufs = mesh._buffers!
    let morph = morphEntry(material, mesh)
    let params = v.override !== null ? (morph === null ? null : morph.params) : morph === null ? mesh._params : { ...morph.params, ...mesh._params }
    // The mesh's own environment rides its own material only (an
    // override view follows its target, like mesh._params).
    let env = v.override === null ? envOverride(mesh, material, v.probeCube) : null
    if (env !== null) params = { ...env.params, ...params }
    let textures = entryTextures(material, mesh, morph)
    if (env !== null && env.cube !== null) textures = { ...textures, uEnv: env.cube }
    // Every view but a shadow view orders a list-drawn population under
    // its own camera (a depth-only pass gives the same result in any
    // order), when its material binds the key stream: an override that
    // leaves it out has nothing to sort by. The index form (one id stream,
    // sorted for the scene's camera) is read as it is
    // (okf/backlog/splat-order-per-view.md).
    let key = inst?.order ?? null
    let bindsKey = key !== null && (material.instanceBuffers ?? []).some(b => layoutKey(b.attributes) === key.key)
    let order = v.shadowFilter === null && bindsKey && key!.indices === null ? key : null
    let entry = addDraw(v.texture, material.pipeline(mesh.geometry, geometryTopology(mesh.geometry)), entrySeed(material, params, mesh.layers), {
      buffers: [...bufs.buffers, ...(inst !== null ? instanceBinding(material, inst) : [])],
      indexBuffer: bufs.index,
      indexFormat: bufs.indexFormat,
      ...meshRange(mesh),
      textures,
      instanceCount: 0,
      ...(order !== null ? { instanceOrder: entryInstanceOrder(order, material, bufs.buffers.length) } : {}),
      label: drawLabel(mesh),
    })
    spatial.bindDraw(mesh._node!, v.texture, entry, drawBinding(material, mesh, inst, order !== null && order.position))
    v.entries.set(mesh, entry)
    if (v.override === null) applyCurves(mesh, v.texture, entry)
  }
  let detachView = (v: ViewRecord, mesh: Mesh) => {
    v.skipped.delete(mesh)
    let entry = v.entries.get(mesh)
    if (entry === undefined) return
    v.entries.delete(mesh)
    for (let b of curveBindings.get(mesh) ?? []) if (b.mixer._rig !== null) spatial.unbindCurveParam(b.mixer._rig, b.curve, v.texture, entry)
    if (mesh._node !== null) spatial.unbindDraw(mesh._node, v.texture)
    if (!v.disposed) removeDraw(v.texture, entry)
  }
  let disposeView = (v: ViewRecord) => {
    if (v.disposed) return
    v.disposed = true
    v.pointer?.dispose()
    if (background?.entries.delete(v.texture) && root._node !== null) spatial.unbindDraw(root._node, v.texture)
    for (let mesh of v.entries.keys()) if (mesh._node !== null) spatial.unbindDraw(mesh._node, v.texture)
    v.entries.clear()
    for (let light of lights) if (light.type === "directional" && light._node !== null) spatial.unbindSlot(light._node, v.texture)
    spatial.setView(v.texture, null)
    // Drain the zeroed direction slots while the target still exists.
    spatial.flush()
    if (v.resolve !== null) disposeResolve(v.resolve)
    destroyTexture(v.texture)
    let i = views.indexOf(v)
    if (i >= 0) views.splice(i, 1)
  }
  // The six face renders of cube target `target` from `position` through
  // `cam`, a mirrored 90-degree camera (PROBE_FACE_DIRECTION and
  // PROBE_FACE_UP): each face's camera lands in the target's params,
  // `perFace` runs (a probe's sort), then the face renders. With `chain`
  // (a `mipmap: true` target, the prefilter's source) the first five faces
  // render into level 0 explicitly - an explicit level regenerates nothing
  // - and only the last face's plain render rebuilds the cube's chain: one
  // generation per six faces instead of six (a whole-cube generateMipmap
  // is the expensive step on some drivers).
  let renderCubeFaces = (target: TextureId, cam: Camera, size: number, position: Vec3, chain: boolean, perFace?: (face: number) => void) => {
    let last = PROBE_FACE_DIRECTION.length - 1
    for (let face = 0; face <= last; face++) {
      let d = PROBE_FACE_DIRECTION[face]!
      updateCamera(cam, { position, target: [position[0] + d[0], position[1] + d[1], position[2] + d[2]], up: PROBE_FACE_UP[face] })
      ensureCamera(cam, size, size)
      cam.pending = false
      setTargetParams(target, cameraParams(cam, size, size))
      // The probe's origin follows its position, not the sync's fan-out:
      // its shadow matrices re-base here when it moved.
      if (cam.originMoved) {
        cam.originMoved = false
        setTargetParams(target, shadowSys.receiverMatrices(cam.origin))
      }
      perFace?.(face)
      if (chain && face < last) renderTarget(target, face, 0)
      else renderTarget(target, face)
    }
  }
  // A view record: the target, seeded with everything the scene target
  // already holds (the light set - rewritten for every target, the simple
  // write - the merged scene params, the shadow map binding), then one
  // entry per mesh the filter admits.
  let makeView = (
    vopts: ViewOptions,
    shadowLight: CastingLight | null,
    cube: number | null = null,
    mipmap = false,
    sky = false,
  ): ViewRecord => {
    // Non-null shadowLight makes this a SHADOW view: the light's map
    // tile, drawing the casters its layers admit.
    let shadowFilter = shadowLight === null ? null : (m: Mesh) => m.castShadow
    let override = vopts.overrideMaterial ?? null
    if (override !== null) {
      for (let mesh of meshes) if (mesh._instances === null) checkLayout(override, mesh.geometry, "View override material")
    }
    let tiled = vopts.into !== undefined
    if (tiled && vopts.resolve !== undefined) throw new Error("createView: a tiled view (into) has no resolve of its own - resolve the atlas")
    if (tiled && vopts.bloom !== undefined) throw new Error("createView: a tiled view (into) has no resolve to bloom on - resolve the atlas")
    if (display) {
      // The views of a display-space scene are display-referred like it:
      // no resolve of their own, and nothing that would act past one.
      if (vopts.resolve !== undefined) throw new Error('createView: resolve does not compose with blendSpace "display" (the view buffer is the displayed image)')
      if (vopts.bloom !== undefined) throw new Error('createView: bloom does not compose with blendSpace "display" (there is no resolve stage)')
    }
    let viewLabel = vopts.label ?? label + (cube !== null ? "-probe" : "-view")
    let buffer =
      cube !== null
        ? createCubeDrawTarget(cube, null, {
            depth: true,
            // The prefilter reads the faces at the lod of each sample's
            // solid angle: a generated chain, refreshed per face render.
            mipmap,
            format: bufferFormat(),
            clearColor: bufferClear(vopts.clearColor, display),
            label: viewLabel,
            autoFree: false,
          })
        : createDrawTarget(vopts.width, vopts.height, null, {
            depth: tiled ? undefined : (vopts.depth ?? true),
            format: tiled ? undefined : display ? "rgba8" : bufferFormat(),
            clearColor: bufferClear(vopts.clearColor, display),
            // The row's count for a target of the view's own; a tile has
            // the atlas's, a sampleable depth is single-sample.
            samples: tiled ? undefined : vopts.samples ?? ((vopts.depth ?? true) === "texture" ? 1 : row.samples),
            filter: display ? vopts.filter : undefined,
            wrap: display ? vopts.wrap : undefined,
            label: viewLabel,
            autoFree: false,
            into: vopts.into,
            x: vopts.x,
            y: vopts.y,
          })
    // An override view (a shadow tile, a depth or id pass) draws in add
    // order; every other view sorts like the scene.
    if (override === null) spatial.setDrawSort(buffer, true)
    // A shadow tile measures LOD by the scene camera; every other view
    // by its own, under the scene's bias.
    if (shadowFilter !== null) spatial.setLodReference(buffer, texture)
    else {
      spatial.setLodBias(buffer, lodBias)
      spatial.setLodFade(buffer, row.lodFade)
    }
    // Occlusion from the view's own camera. Never a shadow tile (a caster
    // behind a wall still casts a shadow the camera sees) nor a probe
    // face (six cameras share one target).
    if (shadowFilter === null && cube === null) spatial.setOcclusion(buffer, vopts.occlusion ?? true)
    let v: ViewRecord = {
      texture: buffer,
      // A shadow view is depth only, a probe's faces are read as a cube,
      // a tile is the atlas's: none of them displays, so none resolves.
      // A display-space view's buffer is the displayed image itself.
      resolve:
        cube === null && shadowFilter === null && !tiled && !display
          ? makeResolve(buffer, vopts.width, vopts.height, vopts.resolve, { filter: vopts.filter, wrap: vopts.wrap }, viewLabel)
          : null,
      ownBloom: vopts.bloom !== undefined,
      rowSamples: !tiled && cube === null && shadowLight === null && vopts.samples === undefined && (vopts.depth ?? true) !== "texture",
      width: vopts.width,
      height: vopts.height,
      label: viewLabel,
      override,
      skipped: new Set(),
      skippedReported: false,
      shadowFilter,
      shadowLight,
      mask: shadowLight !== null ? (sceneMask & shadowLight.layers) >>> 0 : checkMask(vopts.layers ?? 1, "createView"),
      ownNames: new Set(),
      camera: makeCamera(),
      entries: new Map(),
      cube,
      probeCube: null,
      sky,
      pointer: null,
      disposed: false,
    }
    views.push(v)
    if (sky) attachBackground(v.texture)
    // The light rewrite seeds the shadow set (maps, casts, biases,
    // matrices) on the new target too.
    lightsDirty = true
    // The view's own fog claims its names before the scene-params seed,
    // so the seed (and every later fan-out) leaves them to the view.
    let ownFog = vopts.fog !== undefined ? fogParams(vopts.fog) : null
    if (ownFog !== null) for (let k of Object.keys(ownFog)) v.ownNames.add(k)
    setTargetParams(v.texture, ownFog === null ? sceneParams : withoutNames(sceneParams, v.ownNames))
    if (ownFog !== null) setTargetParams(v.texture, ownFog)
    if (v.resolve !== null) {
      setTargetParams(v.resolve.target, sceneParams)
      let bloom = vopts.bloom !== undefined ? vopts.bloom : sceneBloom
      if (bloom !== null) setResolveBloom(v.resolve, v.texture, vopts.width, vopts.height, bloom)
    }
    for (let mesh of meshes) attachView(v, mesh)
    hooks._schedule()
    return v
  }
  // The shadow subsystem: the atlas, the per-caster shadow views (made
  // through makeView above) and their map cameras. The deps close over
  // this scene instance; writeLights reads the dealt slots back through
  // forEachShadowSlot/atlas and sync drives placeCameras/flushMatrices.
  let shadowSys = makeShadowSystem({
    lights,
    camera,
    targetSize: () => ({ width, height }),
    defaults: () => ({ mapSize: row.mapSize, cascades: row.cascades }),
    label,
    makeView,
    disposeView,
    markLightsDirty: () => {
      lightsDirty = true
    },
    schedule: () => hooks._schedule(),
  })

  // A camera write is also the target's view for the core: what it culls
  // by, measures projected size with (eye, forward, focal, ortho) and
  // sorts depth against - set before the flush below, which switches the
  // entries outside it off. The scene and each view measure by their own
  // camera; a shadow tile by the SCENE camera, through the LOD reference
  // set at its creation, so a caster draws the level the camera sees and
  // its shadow matches. Cube face renders (probes) set it per face: six
  // cameras share one target, so each face sets its view and flushes
  // before it renders. The camera's render origin goes with it: the
  // point the core writes the target's uModel and uLightPos relative to,
  // the same one cameraParams built uViewProj and uCamPos against.
  let viewScratch = new Float64Array(16)
  let projScratch = new Float64Array(16)
  let originScratch = new Float64Array(3)
  // Scoped to this scene's world (its root node), so the residency
  // gate never has a scene's camera want another scene's or a 2d
  // layer's regions.
  let setView = (target: TextureId, cam: Camera) => {
    viewScratch.set(cam.view)
    projScratch.set(cam.proj)
    originScratch.set(cam.origin)
    spatial.setView(target, viewScratch, projScratch, root._node!, originScratch)
  }
  // Every receiving target with its render origin: the shadow matrices
  // are composed per receiver against it (a target reads vWorldPos
  // relative to its own origin).
  let receivingOrigins = (fn: (target: TextureId, origin: Vec3) => void) => {
    fn(texture, camera.origin)
    for (let v of views) if (v.shadowFilter === null) fn(v.texture, v.camera.origin)
  }
  let lodBiasExplicit: number | null = opts?.lodBias ?? null
  if (lodBiasExplicit !== null && !(lodBiasExplicit > 0 && Number.isFinite(lodBiasExplicit))) {
    throw new Error("createScene: lodBias must be a positive number, got " + lodBiasExplicit)
  }
  // The bias in force: the explicit one, else the row's.
  let lodBias = lodBiasExplicit ?? row.lodBias
  spatial.setLodBias(texture, lodBias)
  spatial.setLodFade(texture, row.lodFade)
  spatial.setOcclusion(texture, opts?.occlusion ?? true)
  // Push a bias to the scene and every view measuring by its own camera
  // (a shadow tile measures by the scene's, through its LOD reference).
  let applyLodBias = (bias: number) => {
    lodBias = bias
    spatial.setLodBias(texture, bias)
    for (let v of views) if (v.shadowFilter === null && !v.disposed) spatial.setLodBias(v.texture, bias)
  }
  // Re-resolve the quality row (the scene's input over the app tier) and
  // apply what changed, each knob only where no explicit option or setter
  // fixed it: the kernel tier rides the next light-set write, the LOD bias
  // and fade are target state, the sample counts reallocate the targets'
  // storage under their ids, and a map size or cascade count re-settles
  // the shadow set. Probes keep the size they were made at (a cube is
  // create-once; a re-bake is the app's call).
  let applyQuality = () => {
    if (disposed) return
    let next = resolveQuality(qualityInput, untrack(appQuality))
    if (sameQuality(next, row)) return
    let prev = row
    row = next
    if (shadowQualityExplicit === null && next.shadows !== prev.shadows) lightsDirty = true
    if (lodBiasExplicit === null && next.lodBias !== prev.lodBias) applyLodBias(next.lodBias)
    if (next.lodFade !== prev.lodFade) {
      spatial.setLodFade(texture, next.lodFade)
      for (let v of views) if (v.shadowFilter === null && !v.disposed) spatial.setLodFade(v.texture, next.lodFade)
    }
    if (next.samples !== prev.samples) {
      if (samplesExplicit === null && depthMode !== "texture") {
        samples = next.samples
        setTargetSamples(texture, samples)
      }
      for (let v of views) if (v.rowSamples && !v.disposed) setTargetSamples(v.texture, next.samples)
    }
    if (next.mapSize !== prev.mapSize || next.cascades !== prev.cascades) {
      for (let light of lights) if (light.type !== "hemisphere" && light.castShadow) shadowSys.invalidate(light)
    }
    hooks._schedule()
  }
  // Under an owner the scene follows the app tier live (the `<Scene>`
  // component's case); an imperative scene outside one re-resolves on
  // its own setQuality.
  if (getOwner()) createEffect(() => appQuality(), () => applyQuality(), { defer: true })
  let sync = () => {
    scheduled = false
    if (disposed) return
    // An override view's skipped instanced meshes (attachView), reported
    // once per view over the settled set, as the budgets below are: the
    // meshes of one flush are all in by this microtask, so the count is
    // the whole set, not the first arrival.
    for (let v of views) {
      if (v.skippedReported || v.skipped.size === 0) continue
      v.skippedReported = true
      let n = v.skipped.size
      console.warn(
        `View '${v.label}' override material skips ${n} instanced ${n === 1 ? "mesh" : "meshes"}: it declares no instanceBuffers, so it cannot place their records, and they draw in no pass of this view; give it an instanced variant to include them`,
      )
    }
    // A per-scene budget - the light cap, the shadow slots - is tested
    // here over the settled set, never at attach: a declarative swap
    // (<Show>, <Switch>) attaches the incoming branch before the outgoing
    // one detaches, inside one Solid flush, and both are gone by this
    // microtask. A set past a budget is reported once, at the end, after
    // every write below, so the scene is never left half-written.
    let budgetError: Error | null = null
    if (lightSetDirty) {
      lightSetDirty = false
      let n = lights.filter(l => l.type !== "hemisphere").length
      if (n > MAX_LIGHTS) {
        budgetError = new Error(
          "A scene takes at most " + MAX_LIGHTS + " lights (directional, spot and point together): " + n + " attached, the lights past the cap are not lit",
        )
      }
    }
    let shadowError = shadowSys.settle()
    if (budgetError === null) budgetError = shadowError
    // A casting light whose layers share no bit with the scene's draws
    // an empty map (its shadow views filter the scene's meshes by both
    // masks): reported once per light, at the sync that finds it.
    let lightIndex = 0
    for (let light of lights) {
      if (light.type === "hemisphere") continue
      let i = lightIndex++
      if (!light.castShadow || (light.layers & sceneMask) !== 0 || disjointWarned.has(light)) continue
      disjointWarned.add(light)
      console.warn(
        `Scene '${label}' ${light.type} light ${i} casts nothing: its layers 0x${(light.layers >>> 0).toString(16)} share no bit with the scene's layers 0x${(sceneMask >>> 0).toString(16)}, so its shadow map draws no mesh; give the light a layer the scene draws`,
      )
    }
    ensureCamera(camera, width, height)
    let cameraMoved = camera.pending
    if (camera.pending) {
      camera.pending = false
      setTargetParams(texture, cameraParams(camera, width, height))
      setView(texture, camera)
      // A moved origin re-bases every origin-relative upload to the
      // target: the shadow matrices are the scene's own.
      if (camera.originMoved) {
        camera.originMoved = false
        shadowSys.markMatricesDirty()
      }
    }
    shadowSys.placeCameras(cameraMoved)
    for (let v of views) {
      ensureCamera(v.camera, v.width, v.height)
      if (v.camera.pending) {
        v.camera.pending = false
        setTargetParams(v.texture, cameraParams(v.camera, v.width, v.height))
        setView(v.texture, v.camera)
        if (v.shadowFilter !== null || v.camera.originMoved) shadowSys.markMatricesDirty()
        v.camera.originMoved = false
      }
    }
    // Light bookkeeping first, so a fresh direction-slot bind is seeded
    // by the flush below in the same sync.
    if (lightsDirty) writeLights()
    // The populated meshes' record writes since the last sync: one
    // coalesced buffer write per dirty stream.
    if (recordsDirty.size > 0) {
      for (let m of recordsDirty) publishRecords(m)
      recordsDirty.clear()
    }
    // An instanced mesh without explicit bounds is culled by the union of
    // its instances' boxes: the core's cull group (a skinned part's joint
    // group, generalized) over the live instance nodes.
    if (groupDirty.size > 0) {
      for (let m of groupDirty) if (m._node !== null && m._buffers !== null && m._instances !== null) spatial.setCullGroup(m._node, instanceGroup(m))
      groupDirty.clear()
    }
    // The matrices that render the maps are the ones receivers look up
    // with: one array per receiving target per shadow-camera or origin
    // move, each composed against the receiver's origin.
    shadowSys.flushMatrices(receivingOrigins)
    // The core recomputes the moved subtrees and writes every entry's
    // uModel/uNormal, visibility switch and direction slots.
    spatial.flush()
    if (moved.length > 0) {
      for (let n of moved) n._moved = false
      moved.length = 0
    }
    if (budgetError !== null) {
      if (opts?.onError !== undefined) opts.onError(budgetError)
      else throw budgetError
    }
  }

  // Spatial audio: the scene's listener, made on the first positional sound,
  // hears from the camera (the buffer target's view, the core's camera
  // frame) until setListener names a node; a named node hears while it is
  // in the scene (a subtree binding re-points the listener on every enter
  // and leave, since the core node is new each time).
  let listener: Listener | null = null
  let listenerNode: SceneNode | null = null
  let listenerBinding: SubtreeBinding | null = null
  let listenerOptions = opts?.speedOfSound === undefined ? undefined : { speedOfSound: opts.speedOfSound }
  let listenerSource = (): ListenerSource =>
    listenerNode !== null && listenerNode._node !== null && listenerNode._scene === hooks ? { node: listenerNode._node } : { view: texture }
  let ensureListener = (): Listener => {
    if (listener === null) listener = createListener(listenerSource(), listenerOptions)
    return listener
  }
  let pointListener = (source: ListenerSource) => {
    if (listener !== null) listener.set(source, listenerOptions)
  }
  let hooks: SceneHooks = {
    _listener: ensureListener,
    _schedule() {
      if (scheduled || disposed) return
      scheduled = true
      RESOLVED.then(sync)
    },
    _attachLight(light) {
      if (disposed) return
      lights.push(light)
      lightsDirty = true
      if (light.type === "hemisphere") return
      lightSetDirty = true
      if (light.castShadow) shadowSys.invalidate(light)
    },
    _detachLight(light) {
      let i = lights.indexOf(light)
      if (i >= 0) lights.splice(i, 1)
      lightsDirty = true
      if (light.type !== "hemisphere") {
        lightSetDirty = true
        shadowSys.invalidate(light)
      }
      hooks._schedule()
    },
    _shadowChanged(light) {
      if (disposed) return
      shadowSys.invalidate(light)
    },
    _setCast(mesh) {
      if (mesh._buffers === null || disposed) return
      for (let v of views) {
        if (v.shadowFilter === null) continue
        if (v.shadowFilter(mesh)) attachView(v, mesh)
        else detachView(v, mesh)
      }
      hooks._schedule()
    },
    _setLayers(mesh) {
      if (mesh._buffers === null || disposed) return
      if (mesh._node !== null) spatial.setLayers(mesh._node, mesh.layers)
      // An instanced mesh's instance nodes follow its mask; a record mesh
      // has none.
      if (mesh._instances !== null && mesh._instances.nodes !== null) {
        for (let n of instanceGroup(mesh as InstancedMesh)) spatial.setLayers(n, mesh.layers)
      }
      if ((mesh.layers & sceneMask) !== 0) attachScene(mesh)
      else detachScene(mesh)
      for (let v of views) {
        if ((mesh.layers & v.mask) !== 0) attachView(v, mesh)
        else detachView(v, mesh)
      }
      // The surviving lit entries follow the membership too (uLayers, the
      // mask lightVector tests; a fresh attach above was seeded with it).
      let layered: ShaderParams = { uLayers: mesh.layers | 0 }
      if (mesh._entry !== null && mesh.material.layered === true) setDrawParams(texture, mesh._entry, layered)
      for (let v of views) {
        let entry = v.entries.get(mesh)
        if (entry !== undefined && viewMaterial(v, mesh).layered === true) setDrawParams(v.texture, entry, layered)
      }
      hooks._schedule()
    },
    _lightChanged() {
      lightsDirty = true
      hooks._schedule()
    },
    _lightLayersChanged(light) {
      if (disposed || light.type === "hemisphere") return
      // The light's shadow views re-filter their casters by the new mask;
      // the tiles and cameras stay (the uniform rewrite is _lightChanged's).
      for (let v of views) {
        if (v.shadowLight !== light) continue
        v.mask = (sceneMask & light.layers) >>> 0
        for (let mesh of meshes) {
          if ((mesh.layers & v.mask) !== 0) attachView(v, mesh)
          else detachView(v, mesh)
        }
      }
      hooks._schedule()
    },
    _attach(mesh) {
      if (disposed) return
      validateGeometry(mesh.geometry)
      checkLayout(mesh.material, mesh.geometry, "Mesh material")
      checkMorph(mesh.material, mesh, "Mesh material")
      // Every check before any mutation, so a rejected mesh is attached
      // nowhere - the views' override materials included.
      for (let v of views) {
        if (v.override !== null && mesh._instances === null) {
          checkLayout(v.override, mesh.geometry, "View override material")
          checkMorph(v.override, mesh, "View override material")
        }
      }
      // Instancing pairs the same way layout does: the pipeline's instance
      // attributes describe the mesh's record buffers, so one without the
      // other (or a record stride from a different attribute list) would
      // bind garbage - errors here, at add().
      let inst = mesh._instances
      if (mesh.material.instanceBuffers !== undefined && inst === null) {
        throw new Error(
          "Material declares instanceBuffers - create its meshes with createInstancedMesh or createRecordMesh, not createMesh",
        )
      }
      if (inst !== null) checkInstancePairing(mesh.material, inst, "Mesh material")
      // An ordered population's key stream must be among the entry's
      // buffers, whatever material the mesh wears now - errors here, at
      // add(), like the pairing above.
      if (inst !== null) checkOrderPairing(mesh.material, inst, "Mesh material")
      // An anchored population's records are relative to the anchor, so
      // it must be an ancestor (the core's contract: an anchor move then
      // restages every record); anything else binds records that never
      // follow it - errors here, at add().
      if (inst !== null && inst.anchor !== null) {
        let p: SceneNode | null = mesh.parent
        while (p !== null && p !== inst.anchor) p = p.parent
        if (p === null) throw new Error("An instanced mesh's anchor must be one of its ancestors when it is added to a scene")
      }
      let bufs = acquireGeometryBuffers(mesh.geometry)
      mesh._buffers = bufs
      attachScene(mesh)
      for (let v of views) attachView(v, mesh)
      // Record writes made while the mesh was out of a scene kept their
      // dirty ranges: publish them now.
      if (inst !== null && inst.streams.some(s => s.stream !== null && s.stream.dirty)) recordsDirty.add(mesh)
      // Picking: an ordinary mesh's node carries its geometry's shape,
      // which is its box in the core index (following every
      // updateVertices) and its triangle narrowphase; so does a sprite
      // whose material turns no quad (no `billboard`: it draws the unit
      // plane in its node's plane). A billboard sprite's triangles lie
      // wherever the camera is, not where the geometry says, so its node
      // is a billboard bound (mesh.ts boundSprite): a box the core derives
      // from the pose at every flush that moves it, which holds the quad
      // at any facing and IS a solid. An instanced mesh's instances are
      // the leaves that pick, each with the shape, so its own node stays
      // OUT of the index: explicit population bounds are its cull box
      // only (else the cull group of its instances). A record mesh's
      // records are opaque, so its explicit bounds are its box in the
      // index (without them it is not picked at all) for RAYS alone - a
      // population's box is no solid to a body, which would be walled by
      // or pushed out of the whole population.
      if (inst === null && (mesh._sprite === null || mesh.material.billboard === undefined)) spatial.setShape(mesh._node!, bufs.shape)
      else if (inst === null) {
        boundSprite(mesh)
        spatial.setCollide(mesh._node!, true)
      } else if (inst.nodes !== null) spatial.setCullBounds(mesh._node!, inst.bounds)
      else {
        spatial.setBounds(mesh._node!, localBounds(mesh))
        spatial.setCollide(mesh._node!, false)
      }
      // A stage that clamps by bounds of its own reads the core's clamp
      // side whatever the mesh (mesh.ts clampMesh); a billboard sprite
      // told the core its clamp in boundSprite above.
      if (mesh.material.clampSide === true && mesh.material.billboard === undefined) clampMesh(mesh)
      // A rebuilt entry (setGeometry) re-shapes the live instances to the
      // new geometry; their record bindings are untouched. On a first
      // entry none has a core node yet - they enter after the mesh -
      // except under an anchor, where an instance in an earlier branch
      // of the anchor's subtree is already in and waiting to be bound.
      if (inst !== null && inst.nodes !== null) {
        for (let n of inst.nodes.slots) {
          if (n === null || n._node === null) continue
          if (inst.anchor !== null && !byNode.has(n._node)) this._attachInstance(n)
          else spatial.setShape(n._node, bufs.shape)
        }
      }
      // Culling: the gate and margin only when off the defaults, and a
      // skinned part's joint group (joints entered before it: a model
      // adds its node tree before its parts).
      if (!mesh.frustumCulled || mesh.cullMargin !== 0) spatial.setCull(mesh._node!, mesh.frustumCulled, mesh.cullMargin)
      if (mesh._cullJoints !== null) {
        let joints: NodeId[] = []
        for (let j of mesh._cullJoints) if (j._node !== null) joints.push(j._node)
        spatial.setCullGroup(mesh._node!, joints)
      }
      // An instanced mesh without explicit bounds is culled by its
      // instances' union, the same group over the instance nodes - set
      // at the sync, once they have entered (they enter after the mesh).
      if (inst !== null && inst.nodes !== null && inst.bounds === null) groupDirty.add(mesh as InstancedMesh)
      byNode.set(mesh._node!, mesh)
      meshes.push(mesh)
      sortFloored(mesh)
      this._schedule()
    },
    _detach(mesh) {
      flooredSprites.delete(mesh)
      if (mesh._buffers !== null) {
        recordsDirty.delete(mesh)
        groupDirty.delete(mesh as InstancedMesh)
        for (let v of views) detachView(v, mesh)
        detachScene(mesh)
        if (mesh._node !== null) {
          spatial.setShape(mesh._node, null)
          if (mesh._instances !== null && mesh._instances.nodes !== null) spatial.setCullBounds(mesh._node, null)
          else spatial.setBounds(mesh._node, null)
          byNode.delete(mesh._node)
        }
        releaseGeometryBuffers(mesh._buffers)
        mesh._buffers = null
        let i = meshes.indexOf(mesh)
        if (i >= 0) meshes.splice(i, 1)
      }
      mesh._entry = null
    },
    _attachInstance(instance) {
      if (disposed) return
      let mesh = instance.mesh
      // The mesh entered first (parents enter before children), so its
      // geometry buffers and core node are live - a mesh masked out of
      // the scene included, whose instances still pick.
      if (mesh === null || mesh._buffers === null || mesh._node === null || instance._node === null) return
      // A population with an anchor may enter AFTER an instance living
      // elsewhere in the anchor's subtree (a later sibling branch); the
      // mesh's own attach then binds the instances it finds waiting.
      let anchor = (mesh._instances.anchor ?? mesh)._node
      if (anchor === null || byNode.has(instance._node)) return
      spatial.setShape(instance._node, mesh._buffers.shape)
      spatial.setLayers(instance._node, mesh.layers)
      // The record is the instance's placement relative to the anchor -
      // the mesh node itself, or the ancestor the mesh sits under at
      // identity - staged by the core at the next flush. One buffer per
      // LOD level of an instanced LOD (the population is the group and
      // the anchor, its levels its children at identity).
      let levels = mesh._instances.levels
      instanceBuffers.length = 0
      if (levels === null) instanceBuffers.push(mesh._instances.matrix)
      else for (let l of levels) instanceBuffers.push(l._instances.matrix)
      spatial.bindMatrixRecord(instance._node, instanceBuffers, instance._slot, anchor)
      // A morphing population: the instance's register takes its slot's
      // row now (a recycled slot's row is overwritten, not inherited).
      if (mesh._instances.morph !== null) activateMorph(instance)
      byNode.set(instance._node, instance)
      if (mesh._instances.bounds === null) groupDirty.add(mesh)
      this._schedule()
    },
    _exiting(mesh) {
      if (mesh._node !== null) byNode.delete(mesh._node)
      flooredSprites.delete(mesh)
    },
    _detachInstance(instance) {
      // The core node is destroyed right after (or animates out, picked
      // by nothing): its box, shape and record binding go with it, and
      // the slot hides at the next flush. The mesh's group loses the
      // member at the sync (a mesh leaving with its instances is skipped
      // there: its node is gone by then).
      if (instance._node !== null) byNode.delete(instance._node)
      let mesh = instance.mesh
      if (mesh !== null && mesh._instances !== null && mesh._instances.bounds === null) groupDirty.add(mesh)
      this._schedule()
    },
    _setParams(mesh, params) {
      if (mesh._buffers === null || disposed) return
      if (params.uScreenPx !== undefined) sortFloored(mesh)
      if (mesh._entry !== null) setDrawParams(texture, mesh._entry, params)
      // A view drawing the mesh's own material carries its params too; an
      // overridden view has none of them.
      for (let v of views) {
        let entry = v.entries.get(mesh)
        if (entry !== undefined && v.override === null) setDrawParams(v.texture, entry, params)
      }
    },
    _bindCurve(mesh, binding) {
      if (disposed) return
      let list = curveBindings.get(mesh)
      if (list === undefined) curveBindings.set(mesh, (list = []))
      if (!list.includes(binding)) list.push(binding)
      if (mesh._buffers !== null) applyCurve(mesh, binding, true)
    },
    _unbindCurve(mesh, binding) {
      let list = curveBindings.get(mesh)
      if (list === undefined) return
      let i = list.indexOf(binding)
      if (i < 0) return
      list.splice(i, 1)
      if (list.length === 0) curveBindings.delete(mesh)
      if (mesh._buffers !== null && !disposed) applyCurve(mesh, binding, false)
    },
    _setCount(mesh) {
      // The core composes the count with the visibility switch: a hidden
      // entry stays at 0 and the unhide restores the new count.
      if (mesh._buffers !== null && mesh._node !== null && !disposed && mesh._instances !== null) {
        spatial.setDrawCount(mesh._node, drawCount(mesh._instances))
      }
    },
    _setLod(mesh) {
      // The threshold travels to every entry of the mesh as the order
      // update; the engine re-selects under it.
      let lod = mesh._instances?.order?.lod
      if (lod === undefined || lod === null || mesh._buffers === null || disposed) return
      let update = { orderLod: { threshold: lod.threshold } }
      if (mesh._entry !== null) setDrawRange(texture, mesh._entry, update)
      for (let v of views) {
        let entry = v.entries.get(mesh)
        if (entry !== undefined) setDrawRange(v.texture, entry, update)
      }
    },
    _setBuffer(mesh) {
      // The entries keep their range (at most the old capacity, so the
      // larger buffers always pass the swap's bounds check); the caller
      // destroys the old buffers after this, which the entries held alive
      // until now. Each entry swaps the buffers its own material binds
      // (the full list: the geometry's buffer stays, the instance
      // buffers follow the population).
      let inst = mesh._instances
      let bufs = mesh._buffers
      if (bufs !== null && !disposed && inst !== null) {
        if (mesh._entry !== null) setDrawBuffers(texture, mesh._entry, { buffers: [...bufs.buffers, ...instanceBinding(mesh.material, inst)] })
        for (let v of views) {
          let entry = v.entries.get(mesh)
          if (entry !== undefined) setDrawBuffers(v.texture, entry, { buffers: [...bufs.buffers, ...instanceBinding(viewMaterial(v, mesh), inst)] })
        }
      }
    },
    _setMorphTexture(mesh) {
      // The replaced population texture goes to every morphing entry of
      // the mesh (its own, a morphed shadow stand-in's); the caller
      // destroys the old texture after this.
      let weights = mesh._instances?.morph?.texture
      if (weights === undefined || mesh._buffers === null || disposed) return
      if (mesh._entry !== null && mesh.material.morphed === true) setDrawTextures(texture, mesh._entry, { uMorphWeights: weights })
      for (let v of views) {
        let entry = v.entries.get(mesh)
        if (entry !== undefined && viewMaterial(v, mesh).morphed === true) setDrawTextures(v.texture, entry, { uMorphWeights: weights })
      }
    },
    _setRange(mesh) {
      // The index range travels to every entry of the mesh; the instance
      // count (the core's visibility switch) is not in the update, so it
      // keeps whatever the core last wrote.
      if (mesh._buffers === null || disposed) return
      let range = meshRange(mesh)
      if (mesh._entry !== null) setDrawRange(texture, mesh._entry, range)
      for (let v of views) {
        let entry = v.entries.get(mesh)
        if (entry !== undefined) setDrawRange(v.texture, entry, range)
      }
    },
    _setRecords(mesh) {
      if (disposed || mesh._buffers === null) return
      recordsDirty.add(mesh)
      this._schedule()
    },
    _reorder(mesh) {
      if (disposed || mesh._buffers === null || mesh._node === null) return
      keyDraw(mesh)
      this._schedule()
    },
    _moved(node) {
      if (!node._moved) {
        node._moved = true
        moved.push(node)
      }
      this._schedule()
    },
    _bindLod(node) {
      if (disposed || node._node === null) return
      let config = node._lod
      let levels: { node?: NodeId; size: number }[] = []
      if (config !== null) {
        for (let l of config.levels) {
          if (l.node === null) levels.push({ size: l.size })
          else if (l.node._node !== null) levels.push({ node: l.node._node, size: l.size })
        }
      }
      spatial.setLod(node._node, levels, config?.fade ?? 0, texture)
      this._schedule()
    },
  }

  let root = makeNode("group")
  root._scene = hooks
  root._node = spatial.createNode(fillTransform(root), true)
  if (opts?.stagger !== undefined) setTransition(root, { stagger: opts.stagger })
  if (opts?.timeScale != null) setTimeScale(root, opts.timeScale)
  // The first light rewrite seeds the (empty) light set and the shadow
  // slots - placeholders, no casts - so receivers draw plain from the
  // first frame.
  lightsDirty = true
  hooks._schedule()
  // What the sync derives from poses the core moves on its own, placed
  // every frame: a casting light's shadow cameras follow a light under a
  // transition or a clip player in the frame the lighting moves, which
  // the core writes itself. The compare in placeShadowCamera makes this
  // one world read per caster and no write when nothing moved; the
  // records, the lights and the budgets wait for a write to schedule the
  // sync, which places the cameras itself.
  let follow = () => {
    if (disposed) return
    shadowSys.placeCameras(false)
    for (let v of views) {
      ensureCamera(v.camera, v.width, v.height)
      if (!v.camera.pending) continue
      v.camera.pending = false
      setTargetParams(v.texture, cameraParams(v.camera, v.width, v.height))
      setView(v.texture, v.camera)
      if (v.shadowFilter !== null || v.camera.originMoved) shadowSys.markMatricesDirty()
      v.camera.originMoved = false
    }
    shadowSys.flushMatrices(receivingOrigins)
  }
  // The publish pass of every frame runs the pending sync ahead of the
  // paint, so a write made anywhere in the frame's JS is in that frame's
  // picture: the count, the buffers and the bytes of a record write land
  // together, and nothing shows a frame late. With nothing scheduled it
  // follows native motion instead. The microtask stays for writes made
  // outside a frame. Registered outside any owner: the scene's own
  // dispose unhooks it (an autoFree: false scene outlives the owner it
  // was created in).
  let unhook = runWithOwner(null, () =>
    onBeforeRender(
      () => {
        if (scheduled) sync()
        else follow()
      },
      { publish: true },
    ),
  )

  // The scene's root listeners (scene.listen): the last stop of the
  // pointer walk scene-pointer.ts runs behind scene.handlers.
  let listeners = new Set<ScenePointerListener>()

  // The raycast every pick shares: `target` names the draw target whose
  // LOD levels the query sees (the scene's own, or a view's).
  let raycastAs = (target: TextureId, origin: Vec3, direction: Vec3, rayOpts: QueryOptions | undefined): Hit[] => {
    // Flush pending writes: picking sees the tree as the app just wrote
    // it, the same immediacy contract as lookAt()/project(). (The queued
    // microtask still runs and finds nothing dirty - harmless.)
    if (scheduled) sync()
    if (disposed) return []
    let f = queryFilter(rayOpts, "raycast", target)
    let hits: Hit[] = []
    rayOriginScratch[0] = origin[0]
    rayOriginScratch[1] = origin[1]
    rayOriginScratch[2] = origin[2]
    rayDirScratch[0] = direction[0]
    rayDirScratch[1] = direction[1]
    rayDirScratch[2] = direction[2]
    for (let h of spatial.raycast(rayOriginScratch, rayDirScratch, f)) {
      let leaf = leafOf(h.node)
      if (leaf === null) continue
      let hit: Hit = { mesh: leaf.mesh, distance: h.distance, point: h.point, normal: h.normal }
      if (leaf.instance !== null) hit.instance = leaf.instance
      if (h.face !== undefined) hit.face = h.face
      if (h.uv !== undefined) hit.uv = h.uv
      hits.push(hit)
    }
    return hits
  }

  // A sprite's index box holds its quad at any facing (mesh.ts
  // boundSprite: the core's cube or column, derived from the pose), so it
  // is larger than the quad the camera sees; and a
  // sprite under a screen-size clamp (the sprite material's
  // minScreenPx/maxScreenPx) draws at a size the index does not know: the
  // vertex stage scales the quad about its anchor by the pixels one unit
  // covers at its depth under THE CAMERA DRAWING IT. So a pick - which
  // has a camera - replaces the ray's hits on sprites with an exact
  // ray-quad test at the drawn size and place: the quad's basis as the
  // stage builds it (camera right and up, or a fixed-y sprite's yaw
  // basis), the quad about its anchor, the scale from core's
  // screenSizeScale over the stage's own pixels-per-unit derivation and
  // the core's clamp side (spatial.clampSide, the stage's uClampSide). A
  // ceiling only shrinks the quad inside its box, so the ray's index hits
  // are the candidates; a floor grows it past any box, so every floored
  // sprite is tested (flooredSprites). The world-space raycast keeps the
  // index's answer. Reads pickOrigin/pickDir as pixelRayOf left them;
  // `th` is the target's pixel height the stage sees as uViewport.y.
  let spriteWorld = mat4()
  let spriteClip: Vec4 = [0, 0, 0, 0]
  let spriteProbe: Vec3 = [0, 0, 0]
  let shown = (node: SceneNode | null): boolean => {
    for (; node !== null; node = node.parent) if (!node.visible) return false
    return true
  }
  let spriteQuadHit = (mesh: Mesh, cam: Camera, th: number): Hit | null => {
    let facts = mesh._sprite!
    let m = worldInto(spriteWorld, mesh)
    let cx = m[12], cy = m[13], cz = m[14]
    let w = Math.hypot(m[0], m[1], m[2])
    let h = Math.hypot(m[4], m[5], m[6])
    let v = cam.view
    let upX = v[1], upY = v[5], upZ = v[9]
    let s = 1
    if (facts.minPx > 0 || facts.maxPx > 0) {
      spriteProbe[0] = cx
      spriteProbe[1] = cy
      spriteProbe[2] = cz
      transformPoint(spriteClip, cam.viewProj, spriteProbe)
      let cw = spriteClip[3]
      if (!(cw > 1e-6)) return null
      let centerNdcY = spriteClip[1] / cw
      spriteProbe[0] = cx + upX
      spriteProbe[1] = cy + upY
      spriteProbe[2] = cz + upZ
      transformPoint(spriteClip, cam.viewProj, spriteProbe)
      let pxPerUnit = Math.abs(spriteClip[1] / spriteClip[3] - centerNdcY) * 0.5 * th
      // The side the stage's clamp measures (uClampSide), the core's now.
      let side = mesh._node !== null ? spatial.clampSide(mesh._node) : Math.min(w, h)
      s = screenSizeScale(side, pxPerUnit, facts.minPx, facts.maxPx)
    }
    // The drawn quad about the center, scaled about the anchor: x from
    // -anchorX to 1 - anchorX of its width, y (up) from anchorY - 1 to
    // anchorY of its height (the picture's y points down).
    let ax = facts.anchorX
    let ay = facts.anchorY
    let dw = w * s
    let dh = h * s
    let rx: number, ry: number, rz: number
    if (mesh.material.billboard === "fixed-y") {
      let tx = cam.eye[0] - cx
      let tz = cam.eye[2] - cz
      let len = Math.hypot(tx, tz)
      if (len > 1e-6) {
        rx = tz / len
        ry = 0
        rz = -tx / len
      } else {
        rx = 1
        ry = 0
        rz = 0
      }
      upX = 0
      upY = 1
      upZ = 0
    } else {
      rx = v[0]
      ry = v[4]
      rz = v[8]
    }
    // The quad's normal, right x up; the ray meets the plane at t.
    let nx = ry * upZ - rz * upY
    let ny = rz * upX - rx * upZ
    let nz = rx * upY - ry * upX
    let ox = pickOrigin[0], oy = pickOrigin[1], oz = pickOrigin[2]
    let dx = pickDir[0], dy = pickDir[1], dz = pickDir[2]
    let denom = dx * nx + dy * ny + dz * nz
    if (Math.abs(denom) < 1e-12) return null
    let t = ((cx - ox) * nx + (cy - oy) * ny + (cz - oz) * nz) / denom
    if (t <= 0) return null
    let hx = ox + t * dx, hy = oy + t * dy, hz = oz + t * dz
    let lx = (hx - cx) * rx + (hy - cy) * ry + (hz - cz) * rz
    let ly = (hx - cx) * upX + (hy - cy) * upY + (hz - cz) * upZ
    if (lx < -ax * dw || lx > (1 - ax) * dw || ly < (ay - 1) * dh || ly > ay * dh) return null
    // Facing the ray, like every core hit; distance along the normalized ray.
    let flip = denom > 0 ? -1 : 1
    return { mesh, distance: t * Math.hypot(dx, dy, dz), point: [hx, hy, hz], normal: [nx * flip, ny * flip, nz * flip] }
  }
  // The ray's hits with each sprite hit replaced by its quad test (or
  // dropped), and the floored sprites tested wherever they are. In place:
  // `hits` is raycastAs's own array. A scene without sprites pays one
  // field read per hit. A sprite drawn with a material that turns no quad
  // (no billboard: the unit plane stays in its node's plane) keeps its
  // plane's triangle hit: the camera-facing quad test would test a quad
  // it does not draw.
  let spriteHits = (hits: Hit[], cam: Camera, th: number): Hit[] => {
    let replaced = false
    let n = 0
    for (let hit of hits) {
      let facts = hit.mesh._sprite
      if (facts === null || hit.mesh.material.billboard === undefined) {
        hits[n++] = hit
        continue
      }
      if (facts.minPx > 0) continue
      let quad = spriteQuadHit(hit.mesh, cam, th)
      if (quad === null) continue
      hits[n++] = quad
      replaced = true
    }
    hits.length = n
    for (let mesh of flooredSprites) {
      if ((mesh.layers & sceneMask) === 0 || !shown(mesh)) continue
      let quad = spriteQuadHit(mesh, cam, th)
      if (quad === null) continue
      hits.push(quad)
      replaced = true
    }
    return replaced ? hits.sort((a, b) => a.distance - b.distance) : hits
  }

  let scene: Scene = {
    texture: resolve === null ? texture : resolve.target,
    hdrTexture: texture,
    depthTexture: depthMode === "texture" ? depthTexture(texture) : null,
    root,
    setCamera(update) {
      updateCamera(camera, update)
      hooks._schedule()
    },
    camera: () => cameraState(camera),
    setSize(w, h) {
      if (disposed || (w === width && h === height)) return
      width = w
      height = h
      setTargetSize(texture, w, h)
      if (resolve !== null) resizeResolve(resolve, w, h)
      camera.dirty = true
      hooks._schedule()
    },
    size: () => ({ width, height }),
    setStagger(ms) {
      if (disposed) return
      setTransition(root, ms === null ? null : { stagger: ms })
    },
    setTimeScale(scale) {
      checkTimeScale(scale, "setTimeScale")
      if (disposed) return
      setTimeScale(root, scale)
    },
    timeRate() {
      return disposed ? null : timeRate(root)
    },
    setParams(params) {
      if (disposed) return
      Object.assign(sceneParams, params)
      setTargetParams(texture, params)
      if (resolve !== null) setTargetParams(resolve.target, params)
      for (let v of views) {
        // A view's own names (view.setParams, its fog) win over the
        // scene-wide fan-out.
        let fanned = v.ownNames.size === 0 ? params : withoutNames(params, v.ownNames)
        if (fanned !== params && Object.keys(fanned).length === 0) continue
        setTargetParams(v.texture, fanned)
        if (v.resolve !== null) setTargetParams(v.resolve.target, fanned)
      }
    },
    setFog(fog) {
      scene.setParams(fogParams(fog))
    },
    setLodBias(bias) {
      if (bias !== null && !(bias > 0 && Number.isFinite(bias))) {
        throw new Error("scene.setLodBias: bias must be a positive number or null (the quality row's), got " + bias)
      }
      if (disposed) return
      lodBiasExplicit = bias
      let next = bias ?? row.lodBias
      if (next === lodBias) return
      applyLodBias(next)
      hooks._schedule()
    },
    setShadowQuality(quality) {
      if (quality !== null && SHADOW_QUALITY_TIERS[quality] === undefined) {
        throw new Error('scene.setShadowQuality: expected "hard", "low", "medium", "high" or null (the quality row\'s), got ' + quality)
      }
      if (disposed) return
      let before = shadowQuality()
      shadowQualityExplicit = quality
      if (shadowQuality() === before) return
      // The tap counts and the tier's radius ride the light set's write.
      lightsDirty = true
      hooks._schedule()
    },
    setSamples(count) {
      if (count !== 1 && count !== 2 && count !== 4 && count !== 8) throw new Error("scene.setSamples: expected 1, 2, 4 or 8, got " + count)
      if (depthMode === "texture" && count > 1) {
        throw new Error('scene.setSamples: depth "texture" cannot combine with samples (no multisampled sampleable depth) - render larger and display smaller instead')
      }
      if (disposed) return
      samplesExplicit = count
      if (count === samples) return
      samples = count
      setTargetSamples(texture, count)
      hooks._schedule()
    },
    setQuality(quality) {
      checkQualityInput(quality, "scene.setQuality")
      if (disposed) return
      qualityInput = quality ?? null
      applyQuality()
    },
    quality: () => ({ ...row }),
    lodLevel(group) {
      if (disposed || group._node === null) return null
      return spatial.lodLevel(group._node, texture)
    },
    setOcclusion(enabled) {
      if (disposed) return
      spatial.setOcclusion(texture, enabled)
      hooks._schedule()
    },
    listener: ensureListener,
    setListener(node) {
      if (disposed) return
      if (node !== null && node._destroyed) throw new Error("scene.setListener: the node was destroyed")
      if (node !== null && node._scene !== null && node._scene !== hooks) throw new Error("scene.setListener: the node is in another scene")
      if (listenerNode !== null && listenerBinding !== null && listenerNode._bindings !== null) {
        let i = listenerNode._bindings.indexOf(listenerBinding)
        if (i >= 0) listenerNode._bindings.splice(i, 1)
      }
      listenerNode = node
      listenerBinding = null
      if (node !== null) {
        listenerBinding = {
          enter: () => pointListener(listenerSource()),
          // Runs before the core node goes: back to the camera.
          leave: () => pointListener({ view: texture }),
        }
        if (node._bindings === null) node._bindings = []
        node._bindings.push(listenerBinding)
      }
      pointListener(listenerSource())
    },
    cullState(mesh) {
      if (disposed || mesh._node === null) return null
      return spatial.cullState(mesh._node, texture)
    },
    setLayers(mask) {
      checkMask(mask, "scene.setLayers")
      if (disposed || sceneMask === mask) return
      sceneMask = mask
      for (let mesh of meshes) {
        if ((mesh.layers & mask) !== 0) attachScene(mesh)
        else detachScene(mesh)
      }
      // Shadow views follow the scene's mask (what the scene cannot see
      // must not darken it), narrowed by their light's own layers.
      for (let v of views) {
        if (v.shadowLight === null) continue
        v.mask = (mask & v.shadowLight.layers) >>> 0
        for (let mesh of meshes) {
          if ((mesh.layers & v.mask) !== 0) attachView(v, mesh)
          else detachView(v, mesh)
        }
      }
      hooks._schedule()
    },
    setBackground(source) {
      if (disposed) return
      // A skybox replacing a skybox keeps its entries: same program, new
      // params and cube on every target.
      if (source !== null && typeof source !== "string" && !("source" in source) && background !== null && background.sky !== null) {
        let params = skyboxParams(source, "scene.setBackground")
        for (let [target, entry] of background.entries) {
          setDrawParams(target, entry, params)
          setDrawTextures(target, entry, { uSky: source.cube })
        }
        background.sky = source
        return
      }
      let sky = source === null || typeof source === "string" || "source" in source ? null : source
      if (sky !== null) skyboxParams(sky, "scene.setBackground")
      if (background !== null) {
        for (let [target, entry] of background.entries) detachBackground(target, entry)
        destroyRenderPipeline(background.pipeline)
        destroyProgram(background.program)
        background = null
      }
      if (source === null) return
      let fragment = typeof source === "string" ? { source } : (source as BackgroundOptions)
      let built = sky === null ? backgroundPipeline(fragment.source, fragment.header ?? true, label + "-background") : backgroundPipeline(SKYBOX_FRAGMENT, true, label + "-skybox")
      background = { pipeline: built.pipeline, program: built.program, sky, entries: new Map() }
      attachBackground(texture)
      for (let v of views) if (v.sky && !v.disposed) attachBackground(v.texture)
    },
    setEnvironment(env) {
      if (disposed) return
      let params = environmentParams(env, "scene.setEnvironment")
      environment = env === null ? null : env.cube
      let cube = environment ?? envPlaceholder
      // A probe's own faces never sample the probe (see writeLights).
      receivingTargets(t => setTargetTextures(t, { uEnv: ownsEnvironment(t) ? envPlaceholder : cube }))
      scene.setParams(params)
    },
    setToneMapping(mode) {
      if (resolve === null) {
        // No resolve stage, no tone mapping: "none" is already the state.
        if (mode === "none") return
        throw new Error('scene.setToneMapping: a blendSpace "display" scene has no resolve stage to tone map in')
      }
      let code = TONE_MAPPING_CODE[mode]
      if (code === undefined) throw new Error('scene.setToneMapping: expected "none", "aces", "agx" or "neutral", got ' + mode)
      scene.setParams({ uToneMapping: code })
    },
    setExposure(exposure) {
      if (resolve === null) {
        // No resolve stage, no exposure: unity is already the state.
        if (exposure === 1) return
        throw new Error('scene.setExposure: a blendSpace "display" scene has no resolve stage to expose in')
      }
      if (!Number.isFinite(exposure) || exposure < 0) throw new Error("scene.setExposure: expected a finite number >= 0, got " + exposure)
      scene.setParams({ uExposure: exposure })
    },
    setResolve(r) {
      if (disposed) return
      if (resolve === null) throw new Error('scene.setResolve: a blendSpace "display" scene has no resolve stage')
      replaceResolve(resolve, texture, r)
      hooks._schedule()
    },
    setBloom(bloom) {
      if (disposed) return
      if (resolve === null) {
        // No resolve stage, no bloom: off is already the state.
        if (bloom === null) return
        throw new Error('scene.setBloom: a blendSpace "display" scene has no resolve stage to bloom on')
      }
      sceneBloom = bloom
      setResolveBloom(resolve, texture, width, height, bloom)
      for (let v of views) if (v.resolve !== null && !v.ownBloom) setResolveBloom(v.resolve, v.texture, v.width, v.height, bloom)
      hooks._schedule()
    },
    project(point) {
      return projectWith(camera, width, height, point)
    },
    viewProj(out) {
      ensureCamera(camera, width, height)
      return copy(out ?? mat4(), camera.viewProj)
    },
    pick(x, y) {
      pixelRay(x, y)
      return spriteHits(raycastAs(texture, pickOrigin, pickDir, undefined), camera, height)
    },
    unproject(x, y, w, out = [0, 0, 0]) {
      pixelRay(x, y)
      out[0] = pickOrigin[0] + w * pickDir[0]
      out[1] = pickOrigin[1] + w * pickDir[1]
      out[2] = pickOrigin[2] + w * pickDir[2]
      return out
    },
    screenRay(x, y) {
      pixelRay(x, y)
      return {
        origin: [pickOrigin[0], pickOrigin[1], pickOrigin[2]],
        direction: [pickDir[0], pickDir[1], pickDir[2]],
      }
    },
    raycast(origin, direction, rayOpts) {
      return raycastAs(texture, origin, direction, rayOpts)
    },
    overlap(volume, qopts) {
      if (scheduled) sync()
      if (disposed) return []
      let f = queryFilter(qopts, "overlap")
      let kind = packVolume(volume, "overlap")
      let out: Overlap[] = []
      for (let h of spatial.overlap(kind, kind === "box" ? boxScratch : capsuleScratch, f)) {
        let leaf = leafOf(h.node)
        if (leaf === null) continue
        let contact: Overlap = { mesh: leaf.mesh, point: h.point, normal: h.normal, depth: h.depth }
        if (leaf.instance !== null) contact.instance = leaf.instance
        out.push(contact)
      }
      return out
    },
    sweep(volume, motion, qopts) {
      if (scheduled) sync()
      if (disposed) return []
      let f = queryFilter(qopts, "sweep")
      let kind = packVolume(volume, "sweep")
      motionScratch[0] = motion[0]
      motionScratch[1] = motion[1]
      motionScratch[2] = motion[2]
      let out: Impact[] = []
      for (let h of spatial.sweep(kind, kind === "box" ? boxScratch : capsuleScratch, motionScratch, f)) {
        let impact = impactOf(h)
        if (impact !== null) out.push(impact)
      }
      return out
    },
    moveAndSlide(volume, motion, mopts) {
      if (scheduled) sync()
      let kind = packVolume(volume, "moveAndSlide")
      motionScratch[0] = motion[0]
      motionScratch[1] = motion[1]
      motionScratch[2] = motion[2]
      if (disposed) return { motion: [motion[0], motion[1], motion[2]], floor: null, wall: false, ceiling: false, hits: [] }
      let f = queryFilter(mopts, "moveAndSlide")
      let r = spatial.moveAndSlide(kind, kind === "box" ? boxScratch : capsuleScratch, motionScratch, mopts, f)
      let hits: Impact[] = []
      for (let h of r.hits) {
        let impact = impactOf(h)
        if (impact !== null) hits.push(impact)
      }
      return { motion: r.motion, floor: r.floor, wall: r.wall, ceiling: r.ceiling, hits }
    },
    get handlers() {
      return pointer.handlers
    },
    handlersFor(layout) {
      return pointer.handlersFor(layout)
    },
    listen(listener) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    createView(vopts) {
      if (disposed) throw new Error("createView: the scene is disposed")
      if (vopts.background !== undefined && typeof vopts.background !== "boolean") {
        throw new Error("createView: background must be a boolean, got " + vopts.background)
      }
      let v = makeView(vopts, null, null, false, vopts.background ?? vopts.overrideMaterial === undefined)
      // The view's own walk: its listeners, its camera's pick, and a
      // dispatch with its own capture and hover bookkeeping.
      let viewListeners = new Set<ScenePointerListener>()
      let handle: ViewHandle = {
        texture: v.resolve !== null ? v.resolve.target : v.texture,
        hdrTexture: v.resolve !== null ? v.texture : null,
        depthTexture: vopts.depth === "texture" && vopts.into === undefined ? depthTexture(v.texture) : null,
        setCamera(update) {
          updateCamera(v.camera, update)
          hooks._schedule()
        },
        camera: () => cameraState(v.camera),
        setSize(w, h) {
          if (v.disposed || (w === v.width && h === v.height)) return
          v.width = w
          v.height = h
          setTargetSize(v.texture, w, h)
          if (v.resolve !== null) resizeResolve(v.resolve, w, h)
          v.camera.dirty = true
          hooks._schedule()
        },
        size: () => ({ width: v.width, height: v.height }),
        setResolve(r) {
          if (v.resolve === null) throw new Error("view.setResolve: a tiled view has no resolve of its own - resolve the atlas")
          if (v.disposed) return
          replaceResolve(v.resolve, v.texture, r)
          hooks._schedule()
        },
        setBloom(bloom) {
          if (v.disposed) return
          if (v.resolve === null) {
            if (bloom === null) return
            throw new Error("view.setBloom: a tiled view has no resolve to bloom on - resolve the atlas")
          }
          v.ownBloom = true
          setResolveBloom(v.resolve, v.texture, v.width, v.height, bloom)
          hooks._schedule()
        },
        setSamples(count) {
          if (count !== 1 && count !== 2 && count !== 4 && count !== 8) throw new Error("view.setSamples: expected 1, 2, 4 or 8, got " + count)
          if (vopts.into !== undefined) throw new Error("view.setSamples: a tiled view renders into the atlas, whose samples are the atlas's")
          if (handle.depthTexture !== null && count > 1) {
            throw new Error('view.setSamples: depth "texture" cannot combine with samples (no multisampled sampleable depth)')
          }
          if (v.disposed) return
          v.rowSamples = false
          setTargetSamples(v.texture, count)
          hooks._schedule()
        },
        setRect(rect) {
          if (v.disposed) return
          setTargetRect(v.texture, rect)
          if (rect.width === v.width && rect.height === v.height) return
          v.width = rect.width
          v.height = rect.height
          v.camera.dirty = true
          hooks._schedule()
        },
        setParams(params) {
          if (v.disposed) return
          for (let k of Object.keys(params)) v.ownNames.add(k)
          setTargetParams(v.texture, params)
          if (v.resolve !== null) setTargetParams(v.resolve.target, params)
        },
        setLayers(mask) {
          checkMask(mask, "view.setLayers")
          if (v.disposed || v.mask === mask) return
          v.mask = mask
          for (let mesh of meshes) {
            if ((mesh.layers & mask) !== 0) attachView(v, mesh)
            else detachView(v, mesh)
          }
          hooks._schedule()
        },
        setOcclusion(enabled) {
          if (v.disposed) return
          spatial.setOcclusion(v.texture, enabled)
          hooks._schedule()
        },
        cullState(mesh) {
          if (v.disposed || mesh._node === null) return null
          return spatial.cullState(mesh._node, v.texture)
        },
        lodLevel(group) {
          if (v.disposed || group._node === null) return null
          return spatial.lodLevel(group._node, v.texture)
        },
        pick(x, y) {
          if (v.disposed) return []
          pixelRayOf(v.camera, v.width, v.height, x, y)
          return spriteHits(raycastAs(v.texture, pickOrigin, pickDir, undefined), v.camera, v.height)
        },
        project(point) {
          return projectWith(v.camera, v.width, v.height, point)
        },
        unproject(x, y, w, out = [0, 0, 0]) {
          pixelRayOf(v.camera, v.width, v.height, x, y)
          out[0] = pickOrigin[0] + w * pickDir[0]
          out[1] = pickOrigin[1] + w * pickDir[1]
          out[2] = pickOrigin[2] + w * pickDir[2]
          return out
        },
        screenRay(x, y) {
          pixelRayOf(v.camera, v.width, v.height, x, y)
          return {
            origin: [pickOrigin[0], pickOrigin[1], pickOrigin[2]],
            direction: [pickDir[0], pickDir[1], pickDir[2]],
          }
        },
        raycast(origin, direction, rayOpts) {
          return raycastAs(texture, origin, direction, rayOpts)
        },
        get handlers() {
          return viewPointer.handlers
        },
        handlersFor(layout) {
          return viewPointer.handlersFor(layout)
        },
        listen(listener) {
          viewListeners.add(listener)
          return () => {
            viewListeners.delete(listener)
          }
        },
        dispose() {
          viewListeners.clear()
          disposeView(v)
        },
      }
      let viewPointer = makePointerInput({
        pick: (x, y) => handle.pick(x, y),
        targetSize: () => ({ width: v.width, height: v.height }),
        root: handle,
        listeners: viewListeners,
      })
      v.pointer = viewPointer
      return handle
    },
    createReflectionProbe(popts) {
      if (disposed) throw new Error("createReflectionProbe: the scene is disposed")
      if (display) throw new Error('createReflectionProbe: a blendSpace "display" scene renders encoded pixels, which a probe would then sample as linear radiance')
      let { cube, setPosition, update, dispose } = makeProbe(popts, checkMask(popts.layers ?? 1, "createReflectionProbe"))
      return { cube, setPosition, update, dispose }
    },
    bakeBackground(size = row.probeSize) {
      if (disposed) throw new Error("bakeBackground: the scene is disposed")
      if (background === null) throw new Error("scene.bakeBackground: the scene has no background to bake")
      if (!Number.isInteger(size) || size < 1) throw new Error("scene.bakeBackground: size must be a positive integer, got " + size)
      // A probe that sees no mesh (mask 0) draws the background alone: the
      // same face cameras, linear output and prefilter as any probe.
      let probe = makeProbe({ position: [0, 0, 0], size, label: label + "-sky" }, 0)
      probe.update()
      return probe.finish()
    },
    dispose() {
      if (disposed) return
      disposed = true
      unhook()
      pointer.dispose()
      listeners.clear()
      // Full tree-side teardown, not just the target: every node leaves
      // the scene (entries' geometry-buffer references and pick leaves
      // dropped, core nodes freed), so a disposed scene leaves no
      // bookkeeping behind and the JS tree survives as plain data.
      // Destroyed nodes still animating out are no longer in the tree:
      // they free on the spot first.
      freeLeaving((_, s) => s === hooks)
      for (let c of root.children.slice()) leaveScene(c)
      root._scene = null
      if (root._node !== null) {
        spatial.destroyNode(root._node)
        root._node = null
      }
      if (listener !== null) {
        listener.destroy()
        listener = null
      }
      spatial.setView(texture, null)
      // Drain the zeroed direction slots the teardown queued while the
      // targets still exist; afterwards their groups are gone.
      spatial.flush()
      if (resolve !== null) disposeResolve(resolve)
      destroyTexture(texture)
      for (let v of views.slice()) disposeView(v)
      shadowSys.dispose()
      destroyTexture(envPlaceholder)
      if (background !== null) {
        // The entries died with the targets; the pipeline and program are
        // the scene's own (unlike shared material pipelines), so they go too.
        destroyRenderPipeline(background.pipeline)
        destroyProgram(background.program)
        background = null
      }
    },
  }
  // Pointer dispatch (scene.handlers): capture/hover bookkeeping, the
  // walk and the tap tracker live in scene-pointer.ts; all it needs of
  // the scene is pick(), the target size, and the root it ends at.
  let pointer = makePointerInput({
    pick: (x, y) => scene.pick(x, y),
    targetSize: () => ({ width, height }),
    root: scene,
    listeners,
  })
  // A reflection probe over layer mask `mask` (see createReflectionProbe):
  // the public object plus `finish`, which keeps the prefiltered chain and
  // drops everything else - the bake's one-shot use.
  let makeProbe = (popts: ReflectionProbeOptions, mask: number): ReflectionProbe & { finish(): TextureId } => {
      let size = popts.size ?? row.probeSize
      if (!Number.isInteger(size) || size < 1) throw new Error("createReflectionProbe: size must be a positive integer, got " + size)
      let prefilter = popts.prefilter !== false
      let v = makeView(
        { width: size, height: size, layers: mask, clearColor: popts.clearColor, label: popts.label },
        null,
        size,
        prefilter,
        true,
      )
      v.camera.mirror = true
      updateCamera(v.camera, { fov: PROBE_FOV, near: popts.near, far: popts.far })
      let chain = prefilter ? createPrefilter(size, v.texture, bufferFormat(), (popts.label ?? label + "-probe") + "-chain") : null
      v.probeCube = chain?.cube ?? v.texture
      let position: Vec3 = [popts.position[0], popts.position[1], popts.position[2]]
      return {
        cube: v.probeCube,
        setPosition(p) {
          position = [p[0], p[1], p[2]]
        },
        update() {
          if (v.disposed) return
          // The scene's pending state (lights, params, the fan-out to this
          // target) lands before the faces read it.
          sync()
          renderCubeFaces(v.texture, v.camera, size, position, chain !== null, () => {
            // Each face looks a different way: its own view, flushed so
            // the core culls, sorts and measures the face before it
            // renders.
            setView(v.texture, v.camera)
            spatial.flush()
          })
          chain?.run()
        },
        dispose() {
          if (v.disposed) return
          // The scene may sample this very cube - `environment={{ cube }}`,
          // a skybox `background` - so those drop first: a subtree that
          // owned the environment leaves the scene unlit by it, never
          // sampling a destroyed texture until something re-bakes.
          if (environment === v.probeCube) scene.setEnvironment(null)
          if (background !== null && background.sky !== null && background.sky.cube === v.probeCube) scene.setBackground(null)
          chain?.dispose()
          disposeView(v)
        },
        finish() {
          if (chain === null) throw new Error("finish: a sharp probe has no chain to keep")
          let cube = chain.finish()
          disposeView(v)
          return cube
        },
      }
  }
  // The fog set starts at "none" (uFogInv and uFogDensity 0 are factor 0,
  // uFogHeightFalloff 0 is no attenuation) so every material that declares
  // it has coverage from the first frame; a target tolerates the names
  // when nothing declares them.
  scene.setParams({ uFogColor: [0, 0, 0], uFogNear: 0, uFogInv: 0, uFogDensity: 0, uFogHeight: 0, uFogHeightFalloff: 0 })
  // Likewise the environment set starts at "none" (uEnvOn 0), so a
  // reflective material has coverage before setEnvironment.
  scene.setParams(environmentParams(null, "scene.setEnvironment"))
  // And the resolve at its defaults (exposure 1, no tone mapping).
  scene.setParams({ uExposure: 1, uToneMapping: TONE_MAPPING_CODE.none })
  if (opts?.fog !== undefined) scene.setFog(opts.fog)
  // The one shader-visible trace of the mode: stock fragments (and any
  // custom one composing BLEND_SPACE) branch on it; views inherit it
  // through the scene-params seed. Every scene writes it, 0 included: a
  // program is shared across scenes and its uniform keeps the last
  // drawn value, so a linear scene must overwrite what a display-space
  // one left behind.
  scene.setParams({ uBlendSpace: display ? 1 : 0 })
  if (opts?.toneMapping !== undefined) scene.setToneMapping(opts.toneMapping)
  if (opts?.exposure !== undefined) scene.setExposure(opts.exposure)
  if (opts?.bloom !== undefined) scene.setBloom(opts.bloom)
  if (opts?.background !== undefined) scene.setBackground(opts.background)
  if (opts?.environment !== undefined) scene.setEnvironment(opts.environment)
  if (opts?.autoFree !== false && getOwner()) onCleanup(() => scene.dispose())
  return scene
}