// Skeletal sprites: a character whose parts hang in slots on a bone
// hierarchy and bend with it (the Spine and DragonBones tier above
// flipbooks), drawn from a baked `.sol2s` file (skeleton-file.ts; made by
// `sol tool 2d/skeleton`, the runtime holds no reader of an outside
// format). Every bone is a SpriteGroup, so setGroup, setTransition,
// setParent and addSprite(..., { parent: bone }) work on a bone as on any
// group, and a clip plays through core's clip mixer (createMixer below)
// with no JS per frame.
//
// One skeleton is ONE unit of its layer's order: an internal PLACE SPRITE
// under the skeleton's group, at its origin and the size of its bound,
// takes a slot of the layer like any sprite (slot order, orderBy "y" and
// "renderOrder", view culling, picking and the queries are that sprite's),
// and in every view a stand-in draw (flux:gpu addDraw `standIn`, the
// views' fan-out in views.ts) draws the skinned parts in its place, on its
// pose record. The parts skin in the vertex stage (glsl.ts skinnedVertex)
// over a palette texture the spatial core writes at the flush: each bone
// bound as a row (bindTextureSlot, its inverse bind as `post`, anchored on
// the skeleton's group, so the rows are in the skeleton's frame), and each
// slot a plain node whose weights register ([r, g, b, a, one visibility
// per attachment]) publishes to a second texture (bindWeightsSlot). A
// pose write, a clip, a transition and a parent move all land in the same
// flush. A skin change and a draw order key rewrite the instance's index
// buffer, on the change only.
import { file } from "flux:fs"
import * as spatial from "flux:spatial"
import type { NodeId } from "flux:spatial"
import { createClipMixer } from "@solidrt/core"
import type { Clip, ClipMarkerEvent, ClipMixer, ClipMixerOptions } from "@solidrt/core"
import { createBuffer, createMutableTexture, destroyBuffer, destroyTexture, writeBuffer } from "@solidrt/core/gpu"
import type { BufferId, TextureId } from "@solidrt/core/gpu"
import { checkSourceSize, freeClips } from "@solidrt/core/internal"
import { hasMeshAtlas } from "./atlas.ts"
import type { Atlas } from "./atlas.ts"
import { addGroup, addSprite, checkTint, setGroup, setSprite, SPRITE_FLOATS } from "./layer.ts"
import type { GroupOptions, GroupState, Sprite, SpriteGroup, SpriteLayer } from "./layer.ts"
import type { RecordLayer } from "./records.ts"
import { decodeSkeleton, MAX_SKELETON_FILE_BYTES, MAX_SKELETON_PAGES, ORDER_MARKER } from "./skeleton-file.ts"
import type { SkeletonData } from "./skeleton-file.ts"
import { MESH_FLOATS } from "./sprite-mesh.ts"
import type { StandInHandle } from "./views.ts"

/** Skeleton fields, all optional at every call site: absent keys keep
 * values. The group fields place the skeleton (its origin, turn, scale,
 * visibility). */
export type SkeletonOptions = GroupOptions & {
  /** A skin of the data; default its first. */
  skin?: string
  /** RGBA multiplier 0..1 over every part (the place sprite's tint). */
  tint?: [number, number, number, number]
  /** The draw order key of a layer with `orderBy: "renderOrder"`. */
  renderOrder?: number
  /** Replaces the baked bound, [minX, minY, maxX, maxY] in skeleton
   * pixels: the place sprite's box, what the skeleton culls, sorts on and
   * is picked by. null returns to the baked one. */
  bounds?: [number, number, number, number] | null
}

export type AddSkeletonOptions = SkeletonOptions & {
  /** One atlas per page of the data, in its order; each must be one of
   * the layer's atlases. */
  pages: Atlas[]
  /** Mount under this group; null = the layer root, the default. */
  parent?: SpriteGroup | null
}

/** A skeleton in a sprite layer (addSkeleton). */
export type Skeleton = {
  readonly layer: SpriteLayer | null
  readonly data: SkeletonData
  /** The placement: setGroup, setTransition, setParent and the pointer
   * handlers work on it as on any group; destroy(skeleton) removes it. */
  readonly group: SpriteGroup
  /** The bones by name, each a group under `group`. A bone a clip
   * animates is the core's: its JS fields are stale while the clip plays. */
  readonly bones: Readonly<Record<string, SpriteGroup>>
  /** The skin it shows. */
  readonly skin: string
  /** @internal The place sprite: the skeleton's record in the layer. */
  readonly _place: Sprite
  /** @internal The bone groups and slot nodes, the mixer's joint table. */
  readonly _boneList: SpriteGroup[]
  readonly _slotNodes: NodeId[]
  /** @internal Write the slot order the parts draw in (null: the rest
   * order). */
  _setOrder(order: number[] | null): void
  /** @internal The mixers following the skeleton's life. */
  readonly _followers: Set<{ leave(): void }>
  /** @internal destroy's skeleton half; the group goes separately. */
  _release(): void
}

// Floats per page in `uPages`: the atlas index, one over width, one over
// height.
const PAGE_FLOATS = 3
// Floats per palette row (a bone's mat4) and per texel.
const ROW_FLOATS = 16
const TEXEL_FLOATS = 4
// Floats ahead of a slot register's visibilities: the slot's tint.
const SLOT_TINT_FLOATS = 4
// The transform scratch of a node (x, y, z, rotation quaternion, scale).
const NODE_TRANSFORM = new Float64Array([0, 0, 0, 0, 0, 0, 1, 1, 1, 1])

// The vertex buffers of a skeleton data, one per layer, shared by every
// instance there; the data's core clips, freed with the last instance.
type Shared = { layers: Map<SpriteLayer, { buffer: BufferId; refs: number }>; instances: number }
let shared = new WeakMap<SkeletonData, Shared>()

/** loadSkeleton's options. */
export type LoadSkeletonOptions = {
  /** The largest file read, bytes: a file is outside input, refused
   * before it is read. Default MAX_SKELETON_FILE_BYTES. */
  maxBytes?: number
}

/** Read and decode a baked `.sol2s` skeleton from a file, refusing one
 * larger than `maxBytes` before reading it. */
export async function loadSkeleton(path: string, opts: LoadSkeletonOptions = {}): Promise<SkeletonData> {
  let maxBytes = opts.maxBytes ?? MAX_SKELETON_FILE_BYTES
  if (!(Number.isSafeInteger(maxBytes) && maxBytes > 0)) throw new TypeError(`loadSkeleton: maxBytes must be a positive whole number of bytes, got ${String(maxBytes)}`)
  let handle = file(path)
  let what = "loadSkeleton: " + path
  let stat = await handle.stat()
  checkSourceSize({ isFile: stat.type === "file", size: stat.size }, maxBytes, "maxBytes", what)
  let bytes = await handle.bytes()
  // Again on the bytes read: the file can grow between.
  checkSourceSize({ isFile: true, size: bytes.byteLength }, maxBytes, "maxBytes", what)
  try {
    return decodeSkeleton(bytes)
  } catch (err) {
    throw new Error("loadSkeleton: " + path + ": " + (err instanceof Error ? err.message : String(err)), { cause: err })
  }
}

// A rest pose as the core's TRS (x, y, z, quaternion about z, scale).
function restOf(x: number, y: number, rotation: number, sx: number, sy: number): Float64Array {
  let half = rotation / 2
  return Float64Array.from([x, y, 0, 0, 0, Math.sin(half), Math.cos(half), sx, sy, 1])
}

// The bound's check: four finite numbers, a positive extent on each axis.
function checkBounds(site: string, b: [number, number, number, number]): void {
  if (!(Array.isArray(b) && b.length === 4 && b.every(Number.isFinite) && b[2] > b[0] && b[3] > b[1])) {
    throw new Error(`${site}: bounds must be [minX, minY, maxX, maxY] with max above min, got ${JSON.stringify(b)}`)
  }
}

// The place sprite's box from a bound: its size, and the origin's place in
// it as the anchor.
function placeOf(b: [number, number, number, number]): { w: number; h: number; anchorX: number; anchorY: number } {
  let w = b[2] - b[0]
  let h = b[3] - b[1]
  return { w, h, anchorX: -b[0] / w, anchorY: -b[1] / h }
}

/**
 * Add a skeleton to a sprite layer: its group (placed by the group
 * fields), a group per bone at its rest pose, its slots, and its parts
 * drawn at its place sprite's place in every view of the layer, present
 * and later. A record layer has no nodes and throws, as do pages that are
 * not the layer's atlases. The skinned stage reads no more vertex
 * attributes than the layer's own sprite stage (SKINNED_ATTRIBUTE_COUNT),
 * so a material the layer takes fits it: one that forwards past the 16
 * GLES 3.0 guarantees is refused when the layer is made.
 */
export function addSkeleton(layer: SpriteLayer | RecordLayer, data: SkeletonData, opts: AddSkeletonOptions): Skeleton {
  if (!("_views" in layer)) throw new Error("addSkeleton: a record layer has no nodes; add a skeleton to a sprite layer (createSpriteLayer)")
  let pages = opts.pages
  if (!Array.isArray(pages) || pages.length !== data.pages.length) {
    throw new Error(`addSkeleton: pages must hold one atlas per page of the data (${data.pages.join(", ") || "none"}), got ${Array.isArray(pages) ? pages.length : typeof pages}`)
  }
  // Per page: the layer's atlas index, and one over the page's size (the
  // vertices hold page pixels).
  let pageParams = new Array<number>(MAX_SKELETON_PAGES * PAGE_FLOATS).fill(0)
  pages.forEach((atlas, i) => {
    let at = layer.atlases.indexOf(atlas)
    if (at < 0) throw new Error(`addSkeleton: pages[${i}] (page '${data.pages[i]}') is not one of the layer's atlases`)
    pageParams[i * PAGE_FLOATS] = at
    pageParams[i * PAGE_FLOATS + 1] = 1 / atlas.width
    pageParams[i * PAGE_FLOATS + 2] = 1 / atlas.height
  })
  let skinName = opts.skin ?? data.skins[0]!.name
  let skinIndex = data.skins.findIndex(s => s.name === skinName)
  if (skinIndex < 0) throw new Error(`addSkeleton: no skin '${skinName}' (the skeleton has: ${data.skins.map(s => s.name).join(", ")})`)
  let bounds = opts.bounds ?? data.bounds
  checkBounds("addSkeleton", bounds)
  let tint = opts.tint ?? [1, 1, 1, 1]
  checkTint("addSkeleton", tint)
  let label = data.bones[0]!.name + "-skeleton"

  let group = addGroup(layer, { x: opts.x, y: opts.y, rotation: opts.rotation, scale: opts.scale, visible: opts.visible, parent: opts.parent ?? null })
  let boneList: SpriteGroup[] = []
  let bones: Record<string, SpriteGroup> = {}
  for (let bone of data.bones) {
    let parent = bone.parent === null ? group : boneList[bone.parent]!
    let g = addGroup(layer, { x: bone.x, y: bone.y, rotation: bone.rotation, scale: [bone.scaleX, bone.scaleY], parent })
    // The rest a clip's layers compose over: the bind pose.
    spatial.setRest(g.node, restOf(bone.x, bone.y, bone.rotation, bone.scaleX, bone.scaleY))
    boneList.push(g)
    bones[bone.name] = g
  }
  // A slot register: the rest tint, then the rest attachment shown.
  let registers = data.slots.map(slot => {
    let register = new Float32Array(SLOT_TINT_FLOATS + slot.attachments.length)
    register.set(slot.tint)
    if (slot.rest !== null) register[SLOT_TINT_FLOATS + slot.rest] = 1
    return register
  })
  let slotNodes = data.slots.map((_, i) => {
    let node = spatial.createNode(NODE_TRANSFORM, true)
    spatial.setParent(node, group.node)
    spatial.setWeights(node, registers[i]!)
    return node
  })

  let palette: TextureId = createMutableTexture(new Float32Array(data.bones.length * ROW_FLOATS), ROW_FLOATS / TEXEL_FLOATS, data.bones.length, { format: "rgba32f", filter: "nearest", autoFree: false, label: label + "-bones" })
  boneList.forEach((bone, i) => spatial.bindTextureSlot(bone.node, palette, i, data.inverseBinds.subarray(i * ROW_FLOATS, (i + 1) * ROW_FLOATS), group.node))
  let widest = data.slots.reduce((n, s) => Math.max(n, s.attachments.length), 0)
  let slotWidth = 1 + Math.ceil(widest / TEXEL_FLOATS)
  let slotRows = Math.max(data.slots.length, 1)
  let slotTexture: TextureId = createMutableTexture(new Float32Array(slotWidth * TEXEL_FLOATS * slotRows), slotWidth, slotRows, { format: "rgba32f", filter: "nearest", autoFree: false, label: label + "-slots" })
  slotNodes.forEach((node, i) => spatial.bindWeightsSlot(node, slotTexture, i))

  let box = placeOf(bounds)
  let place = addSprite(layer, { parent: group, x: 0, y: 0, ...box, tint, renderOrder: opts.renderOrder })

  // The vertex buffer, once per data per layer.
  let s = shared.get(data)
  if (s === undefined) shared.set(data, (s = { layers: new Map(), instances: 0 }))
  s.instances += 1
  let held = s.layers.get(layer)
  if (held === undefined) s.layers.set(layer, (held = { buffer: createBuffer(data.vertices, { label: label + "-vertices", autoFree: false }), refs: 0 }))
  held.refs += 1
  let vertices = held.buffer

  // The instance's index buffer: the active skin's parts in the slot
  // order, sized for the largest skin so a change only rewrites it. uint16
  // indices into one small buffer per instance (okf/notes/gpu-driver-faults.md,
  // skia fAvoidLargeIndexBufferDraws, all Adreno).
  let largest = data.skins.reduce((n, skin) => Math.max(n, skin.parts.reduce((m, p) => m + p.count, 0)), 1)
  let indices = createBuffer(largest * Uint16Array.BYTES_PER_ELEMENT, { label: label + "-indices", autoFree: false })
  let order = data.order
  let built = new Uint16Array(largest)
  let buildIndices = (): number => {
    let skin = data.skins[skinIndex]!
    let at = 0
    for (let slot of order) {
      for (let part of skin.parts) {
        if (part.slot !== slot) continue
        built.set(data.indices.subarray(part.first, part.first + part.count), at)
        at += part.count
      }
    }
    writeBuffer(indices, built.subarray(0, Math.max(at, 1)))
    return at
  }
  let indexCount = buildIndices()

  let hull = hasMeshAtlas(layer.atlases)
  let pipeline = layer.material.skinnedPipeline(layer.atlases, SPRITE_FLOATS + (hull ? MESH_FLOATS : 0), label, hull)
  let standIn: StandInHandle = layer._views.addStandIn({
    pipeline,
    vertices,
    indices,
    indexCount,
    params: { uBoundSize: [box.w, box.h], uPages: pageParams },
    textures: { uBones: palette, uSlots: slotTexture },
    record: place._slot,
    label,
  })

  let released = false
  let skeleton: Skeleton = {
    layer,
    data,
    group,
    bones,
    skin: skinName,
    _place: place,
    _boneList: boneList,
    _slotNodes: slotNodes,
    _followers: new Set(),
    _setOrder(next) {
      let wanted = next ?? data.order
      if (released || (wanted.length === order.length && wanted.every((v, i) => v === order[i]))) return
      order = wanted
      standIn.setIndexCount(buildIndices())
    },
    _release() {
      if (released) return
      released = true
      group._onDestroy = null
      for (let f of [...skeleton._followers]) f.leave()
      skeleton._followers.clear()
      standIn.dispose()
      for (let bone of boneList) spatial.unbindTextureSlot(bone.node, palette)
      for (let node of slotNodes) spatial.destroyNode(node)
      destroyTexture(palette)
      destroyTexture(slotTexture)
      destroyBuffer(indices)
      held!.refs -= 1
      if (held!.refs === 0) {
        destroyBuffer(held!.buffer)
        s!.layers.delete(layer)
      }
      s!.instances -= 1
      if (s!.instances === 0) freeClips(data.clips)
      ;(skeleton as { layer: SpriteLayer | null }).layer = null
    },
  }
  // The group dies with its layer or an enclosing group: the skeleton's
  // own resources go then.
  ;(group as GroupState)._onDestroy = () => skeleton._release()
  // Rebuild the indices on a skin change (setSkeleton).
  skins.set(skeleton, (next: number) => {
    skinIndex = next
    standIn.setIndexCount(buildIndices())
  })
  bounded.set(skeleton, (b: [number, number, number, number]) => {
    let next = placeOf(b)
    setSprite(place, next)
    standIn.setParams({ uBoundSize: [next.w, next.h] })
  })
  return skeleton
}

// The per-skeleton writers setSkeleton reaches: the skin's index rebuild
// and the bound's place sprite and param.
let skins = new WeakMap<Skeleton, (skin: number) => void>()
let bounded = new WeakMap<Skeleton, (bounds: [number, number, number, number]) => void>()

/** Update a skeleton: absent keys keep values (the params rule). */
export function setSkeleton(skeleton: Skeleton, opts: SkeletonOptions): void {
  if (skeleton.layer === null) return
  let data = skeleton.data
  if (opts.skin !== undefined && opts.skin !== skeleton.skin) {
    let at = data.skins.findIndex(s => s.name === opts.skin)
    if (at < 0) throw new Error(`setSkeleton: no skin '${opts.skin}' (the skeleton has: ${data.skins.map(s => s.name).join(", ")})`)
    ;(skeleton as { skin: string }).skin = opts.skin
    skins.get(skeleton)?.(at)
  }
  if (opts.bounds !== undefined) {
    let b = opts.bounds ?? data.bounds
    checkBounds("setSkeleton", b)
    bounded.get(skeleton)?.(b)
  }
  if (opts.tint !== undefined) checkTint("setSkeleton", opts.tint)
  if (opts.tint !== undefined || opts.renderOrder !== undefined) setSprite(skeleton._place, { tint: opts.tint, renderOrder: opts.renderOrder })
  setGroup(skeleton.group, { x: opts.x, y: opts.y, rotation: opts.rotation, scale: opts.scale, visible: opts.visible })
}

/**
 * Show an attachment of a slot (null shows none) and set its tint: one
 * write of the slot's register. A clip that animates the slot is the
 * core's, and overwrites it at its next frame.
 */
export function setSlot(skeleton: Skeleton, slot: string, opts: { attachment?: string | null; tint?: [number, number, number, number] }): void {
  if (skeleton.layer === null) return
  let data = skeleton.data
  let at = data.slots.findIndex(s => s.name === slot)
  if (at < 0) throw new Error(`setSlot: no slot '${slot}' (the skeleton has: ${data.slots.map(s => s.name).join(", ")})`)
  let s = data.slots[at]!
  let register = new Float32Array(SLOT_TINT_FLOATS + s.attachments.length)
  spatial.readWeights(skeleton._slotNodes[at]!, register)
  if (opts.tint !== undefined) {
    checkTint("setSlot", opts.tint)
    register.set(opts.tint)
  }
  if (opts.attachment !== undefined) {
    let shown = opts.attachment === null ? -1 : s.attachments.indexOf(opts.attachment)
    if (shown < 0 && opts.attachment !== null) throw new Error(`setSlot: slot '${slot}' has no attachment '${opts.attachment}' (it has: ${s.attachments.join(", ")})`)
    for (let k = 0; k < s.attachments.length; k++) register[SLOT_TINT_FLOATS + k] = k === shown ? 1 : 0
  }
  spatial.setWeights(skeleton._slotNodes[at]!, register)
  // The register publishes at the layer's flush.
  skeleton.layer._schedule()
}

// The base layer's name in core's mixer.
const BASE_LAYER = "base"

/**
 * A mixer over a skeleton's clips: the core's clip mixer (`ClipMixer` of
 * @solidrt/core: play, crossfade, layers, masks, sync groups, markers and
 * curves) over the skeleton's bones and slots, clocked on its group.
 * Playback is core-driven. A clip's draw order keys hold as the last one
 * the heaviest player on the base layer crossed; a play on the base
 * layer starts from the rest order.
 */
export function createMixer(skeleton: Skeleton, opts: ClipMixerOptions = {}): ClipMixer {
  let data = skeleton.data
  let bones = skeleton._boneList
  let slots = skeleton._slotNodes
  // The joints below a bone: its descendant bones and the slots on any of
  // them, itself included for the slots.
  let below = (index: number): number[] => {
    if (index >= bones.length) return []
    let under = new Set<number>([index])
    let out: number[] = []
    data.bones.forEach((b, i) => {
      if (b.parent !== null && under.has(b.parent)) {
        under.add(i)
        out.push(i)
      }
    })
    data.slots.forEach((s, i) => {
      if (under.has(s.bone)) out.push(bones.length + i)
    })
    return out
  }
  // The draw order the last key set, and the player weight it came with.
  let held: { clip: string; weight: number } | null = null
  return createClipMixer(
    {
      noun: "skeleton",
      liveHint: "in a layer (addSkeleton)",
      liveWhere: "in the layer",
      names: [...data.bones.map(b => b.name), ...data.slots.map(s => s.name)],
      clips: data.clips,
      clock: () => (skeleton.layer === null ? null : skeleton.group.node),
      live: () => (skeleton.layer === null ? null : [...bones.map(b => b.node), ...slots]),
      jointOf: handle => bones.indexOf(handle as SpriteGroup),
      below,
      follow(hooks) {
        skeleton._followers.add(hooks)
        return () => {
          skeleton._followers.delete(hooks)
        }
      },
      // The data's clips are freed with its last skeleton.
      ownsClips: false,
      started(_clip: Clip, _player, layer) {
        if (layer !== BASE_LAYER) return
        held = null
        skeleton._setOrder(null)
      },
      marked(event: ClipMarkerEvent) {
        if (event.name !== ORDER_MARKER || event.layer !== BASE_LAYER || event.phase === "end") return
        if (held !== null && held.clip !== event.clip && event.weight < held.weight) return
        held = { clip: event.clip, weight: event.weight }
        skeleton._setOrder(event.data as number[])
      },
    },
    opts,
  )
}
