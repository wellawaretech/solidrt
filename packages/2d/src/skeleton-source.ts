// @solidrt/2d/skeleton-source: a source skeleton to SkeletonData (the
// `.sol2s` content, skeleton-file.ts), at build time. The build-time
// entry beside `@solidrt/2d/atlas-map`: no runtime entry reaches this
// module, it holds no file access (the tool, tools/skeleton.ts, reads the
// source and the map and hands them over parsed) and it imports nothing
// but types, @solidrt/core/convert and the pure skeleton-file.ts, so a
// content server runs it wherever it runs and its tests load it on the
// bare flux binary.
//
// One reader, of our own plain format (agents/skeletons.md; a `format`
// field, told by content: skeletonSourceKind). It gives a model - bones
// with their rest pose, slots, skins of parts with their geometry, clips
// of keyed tracks - and the bake turns that into the runtime's layout:
// the rest pose's inverse binds, the vertices with at most 4 bones each (the
// largest weights, normalized), the index ranges of every part of every
// skin, the clips as the core's channels (bones first, then the slots'
// weights registers), draw order keys as markers, and the bound over the
// rest pose and every clip. A curved key and a rotation that turns half a
// turn or more between keys are resampled to linear keys at `rate` per
// second; what the runtime does not hold (shear, deform keys, IK and the
// other constraints, clipping, a blend other than normal and additive, a
// second tint) ends the bake in an error that names it and where it is.
import { cut, isRecord, show } from "@solidrt/core/convert"
import type { Clip, ClipChannel, ClipMarker } from "@solidrt/core"
import type { FrameEntry, FrameTable } from "./frames.ts"
import { MAX_ATTACHMENTS, MAX_BONES, MAX_KEYS, MAX_MARKERS, MAX_SLOTS, MAX_VERTICES, ORDER_MARKER, SKELETON_ADDITIVE_FLAG, SKELETON_VERTEX_BYTES } from "./skeleton-file.ts"
import type { SkeletonBone, SkeletonData, SkeletonPart, SkeletonSkin, SkeletonSlot } from "./skeleton-file.ts"

/** The `format` value of our own source. */
export const SKELETON_FORMAT = "solidrt-skeleton"
/** The most keys per second a track is resampled to (the tool's `rate`
 * at most): far past any display. */
export const MAX_KEY_RATE = 1000
/** The longest clip a source may declare, seconds. */
export const MAX_CLIP_SECONDS = 3600
/** The most keys a clip may hold over all its channels after the bake,
 * counted before any channel is made. */
export const MAX_CLIP_KEYS = 1 << 22
/** The most rows a bend part may be cut in. */
export const MAX_BEND_SEGMENTS = 256
/** The most triangle indices a mesh part may declare. */
export const MAX_MESH_INDICES = 3 * MAX_VERTICES
/** Keys per second a curved or wide-turning track is resampled to (the
 * tool's `rate` default). */
export const DEFAULT_KEY_RATE = 30

/** Which reader a parsed source takes, or null for none of them. */
export type SkeletonSourceKind = "solidrt"

/** Tell a parsed source by content: our format has `format`. An export of
 * another tool (DragonBones, Spine) is not read. */
export function skeletonSourceKind(json: unknown): SkeletonSourceKind | null {
  if (!isRecord(json)) return null
  if (json.format === SKELETON_FORMAT) return "solidrt"
  return null
}

/** The atlas map a source of our format names (its `atlas`, a path from
 * the project root), checked to stay inside the project. */
export function skeletonAtlasPath(json: unknown): string {
  if (!isRecord(json) || typeof json.atlas !== "string" || json.atlas === "") throw new Error(`The source names no atlas map ("atlas", a path from the project root)`)
  let path = json.atlas
  if (path.startsWith("/") || path.includes("\\") || /^[A-Za-z]:/.test(path) || path.split("/").some(p => p === ".." || p === "." || p === "")) {
    throw new Error(`The atlas map ${show(path)} is not a path inside the project (from its root, written with "/", no "." or "..")`)
  }
  return path
}

/** What the bake reads of an atlas: the page's name and its frames. */
export type SourceAtlas = { page: string; frames: FrameTable }

// The types bakeSkeleton and SourceAtlas name, reachable from this entry
// (type-only: nothing of the runtime is loaded).
export type { FrameTable }
export type { SkeletonBone, SkeletonData, SkeletonPart, SkeletonSkin, SkeletonSlot }
export type { Clip, ClipChannel, ClipCurve, ClipMarker } from "@solidrt/core"

export type BakeOptions = {
  /** Keys per second of a resampled track; default DEFAULT_KEY_RATE. */
  rate?: number
}

// ---------------------------------------------------------------------------
// The model the reader gives.

type Curve = "linear" | "step" | [number, number, number, number]
type Key = { t: number; v: number[]; curve: Curve }
type Influence = [bone: number, weight: number]
type Geom = { x: number; y: number; u: number; v: number; influences: Influence[] }
type Part = { slot: number; attachment: number; verts: Geom[]; triangles: number[]; frame: [number, number, number, number] }
type BoneTracks = { x?: Key[]; y?: Key[]; rotation?: Key[]; scaleX?: Key[]; scaleY?: Key[] }
type SlotTracks = { attachment?: { t: number; index: number | null }[]; tint?: Key[] }
type SourceClip = { name: string; duration: number; bones: Map<number, BoneTracks>; slots: Map<number, SlotTracks>; order: { t: number; order: number[] }[]; markers: ClipMarker[] }
type Model = {
  bones: SkeletonBone[]
  slots: SkeletonSlot[]
  skins: { name: string; parts: Part[] }[]
  order: number[]
  clips: SourceClip[]
}

// A 2d affine [a, b, c, d, tx, ty]: x' = a x + c y + tx, y' = b x + d y + ty.
type Affine = [number, number, number, number, number, number]

function local(x: number, y: number, rotation: number, sx: number, sy: number): Affine {
  let c = Math.cos(rotation)
  let s = Math.sin(rotation)
  return [c * sx, s * sx, -s * sy, c * sy, x, y]
}
function multiply(m: Affine, n: Affine): Affine {
  return [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]]
}
function invert(m: Affine, what: string): Affine {
  let det = m[0] * m[3] - m[1] * m[2]
  if (det === 0 || !Number.isFinite(det)) throw new Error(`${what} has a rest scale of 0, which has no inverse bind`)
  return [m[3] / det, -m[1] / det, -m[2] / det, m[0] / det, (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det]
}
function apply(m: Affine, x: number, y: number): [number, number] {
  return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

// The world (skeleton frame) matrix of every bone from its local poses.
function worlds(bones: SkeletonBone[], pose: (i: number) => Affine): Affine[] {
  let out: Affine[] = []
  bones.forEach((b, i) => {
    let l = pose(i)
    out.push(b.parent === null ? l : multiply(out[b.parent]!, l))
  })
  return out
}

// ---------------------------------------------------------------------------
// Tracks.

// The most iterations a Bezier easing's time solve takes: a bisection
// halves the span each time, and 2^-24 is below a float's precision.
const BEZIER_STEPS = 24
// Half a turn: a rotation that turns this far or more between two keys
// has no shortest-arc reading and is resampled.
const HALF_TURN = Math.PI

// A cubic Bezier easing (0,0)-(x1,y1)-(x2,y2)-(1,1) at time u.
function bezier(c: [number, number, number, number], u: number): number {
  let at = (p1: number, p2: number, s: number) => 3 * (1 - s) * (1 - s) * s * p1 + 3 * (1 - s) * s * s * p2 + s * s * s
  let lo = 0
  let hi = 1
  for (let i = 0; i < BEZIER_STEPS; i++) {
    let mid = (lo + hi) / 2
    if (at(c[0], c[2], mid) < u) lo = mid
    else hi = mid
  }
  return at(c[1], c[3], (lo + hi) / 2)
}

// A track's value at time t (held before its first key and after its last).
function sample(keys: Key[], t: number): number[] {
  if (t <= keys[0]!.t) return keys[0]!.v
  for (let i = 0; i + 1 < keys.length; i++) {
    let a = keys[i]!
    let b = keys[i + 1]!
    if (t >= b.t) continue
    if (a.curve === "step" || b.t === a.t) return a.v
    let u = (t - a.t) / (b.t - a.t)
    let e = a.curve === "linear" ? u : bezier(a.curve, u)
    return a.v.map((v, k) => v + (b.v[k]! - v) * e)
  }
  return keys[keys.length - 1]!.v
}

// Whether every segment of the tracks is linear, or every one a step.
function uniform(tracks: (Key[] | undefined)[], curve: "linear" | "step"): boolean {
  return tracks.every(keys => keys === undefined || keys.slice(0, -1).every(k => k.curve === curve))
}

// The keys a channel is made of: the union of its tracks' key times, or
// the fixed rate over the clip when it must be resampled. Counted before
// anything is made (the duration and the rate are checked against their
// limits where they are read).
function keyCount(tracks: (Key[] | undefined)[], resample: boolean, duration: number, rate: number): number {
  let count = resample ? Math.max(1, Math.ceil(duration * rate)) + 1 : new Set(tracks.flatMap(keys => (keys ?? []).map(k => k.t))).size
  if (count > MAX_KEYS) throw new Error(`A channel of ${duration} s at ${rate} keys per second holds ${count} keys, more than the limit ${MAX_KEYS}`)
  return count
}

// The times of those keys.
function keyTimes(tracks: (Key[] | undefined)[], resample: boolean, duration: number, rate: number): number[] {
  if (resample) {
    let count = keyCount(tracks, resample, duration, rate) - 1
    return Array.from({ length: count + 1 }, (_, i) => (i / count) * duration)
  }
  let times = new Set<number>()
  for (let keys of tracks) for (let k of keys ?? []) times.add(k.t)
  return [...times].sort((a, b) => a - b)
}

// ---------------------------------------------------------------------------
// The bake: the model to SkeletonData.

// The weights a vertex keeps.
const MAX_INFLUENCES = 4

function bake(model: Model, page: string, rate: number): SkeletonData {
  if (model.bones.length === 0) throw new Error("The skeleton has no bones")
  if (model.bones.length > MAX_BONES) throw new Error(`The skeleton has ${model.bones.length} bones, more than the ${MAX_BONES} a skeleton holds`)
  if (model.slots.length > MAX_SLOTS) throw new Error(`The skeleton has ${model.slots.length} slots, more than the ${MAX_SLOTS} a skeleton holds`)
  let rest = worlds(model.bones, i => {
    let b = model.bones[i]!
    return local(b.x, b.y, b.rotation, b.scaleX, b.scaleY)
  })
  let inverseBinds = new Float32Array(model.bones.length * 16)
  rest.forEach((m, i) => {
    let inv = invert(m, `Bone '${cut(model.bones[i]!.name)}'`)
    inverseBinds.set([inv[0], inv[1], 0, 0, inv[2], inv[3], 0, 0, 0, 0, 1, 0, inv[4], inv[5], 0, 1], i * 16)
  })
  // Every part of every skin, its vertices once each.
  // Every part once, however many skins draw it.
  let geoms: Geom[] = []
  let partOf: { geom: Part }[] = []
  let indices: number[] = []
  let ranges = new Map<Part, SkeletonPart>()
  let skins: SkeletonSkin[] = model.skins.map(skin => ({
    name: skin.name,
    parts: skin.parts.map((part): SkeletonPart => {
      let have = ranges.get(part)
      if (have !== undefined) return have
      let base = geoms.length
      for (let g of part.verts) geoms.push(g)
      partOf.push({ geom: part })
      let first = indices.length
      for (let t of part.triangles) indices.push(base + t)
      let range = { slot: part.slot, attachment: part.attachment, first, count: part.triangles.length }
      ranges.set(part, range)
      return range
    }),
  }))
  if (geoms.length > MAX_VERTICES) throw new Error(`The skeleton has ${geoms.length} vertices, more than the ${MAX_VERTICES} a skeleton holds`)
  let vertices = new Uint8Array(geoms.length * SKELETON_VERTEX_BYTES)
  let dv = new DataView(vertices.buffer)
  let at = 0
  for (let { geom: part } of partOf) {
    let slot = model.slots[part.slot]!
    for (let g of part.verts) {
      let o = at * SKELETON_VERTEX_BYTES
      let kept = g.influences
        .filter(([, w]) => w > 0)
        .sort((a, b) => b[1] - a[1])
        .slice(0, MAX_INFLUENCES)
      let sum = kept.reduce((n, [, w]) => n + w, 0)
      if (!(sum > 0)) throw new Error(`Slot '${cut(slot.name)}' has a vertex with no bone weight`)
      ;[g.x, g.y, g.u, g.v, ...part.frame].forEach((f, k) => dv.setFloat32(o + k * 4, f, true))
      kept.forEach(([bone, w], k) => {
        vertices[o + 32 + k] = bone
        dv.setFloat32(o + 36 + k * 4, w / sum, true)
      })
      dv.setUint16(o + 52, part.slot, true)
      dv.setUint16(o + 54, (1 + Math.floor(part.attachment / 4)) | (slot.blend === "additive" ? SKELETON_ADDITIVE_FLAG : 0), true)
      dv.setUint16(o + 56, part.attachment % 4, true)
      dv.setUint16(o + 58, 0, true)
      at++
    }
  }
  // The skinned position of every vertex under a pose: what the bound
  // takes its extent from.
  let extent = [Infinity, Infinity, -Infinity, -Infinity]
  let unbind = rest.map((m, i) => invert(m, `Bone '${cut(model.bones[i]!.name)}'`))
  let grow = (pose: Affine[]) => {
    let skin = pose.map((m, i) => multiply(m, unbind[i]!))
    for (let { geom: part } of partOf) {
      for (let g of part.verts) {
        let x = 0
        let y = 0
        for (let [bone, w] of g.influences) {
          let p = apply(skin[bone]!, g.x, g.y)
          x += p[0] * w
          y += p[1] * w
        }
        let total = g.influences.reduce((n, [, w]) => n + w, 0)
        x /= total
        y /= total
        extent[0] = Math.min(extent[0]!, x)
        extent[1] = Math.min(extent[1]!, y)
        extent[2] = Math.max(extent[2]!, x)
        extent[3] = Math.max(extent[3]!, y)
      }
    }
  }
  grow(rest)
  let clips = model.clips.map(clip => bakeClip(model, clip, rate, grow))
  if (!(extent[2]! > extent[0]! && extent[3]! > extent[1]!)) throw new Error("The skeleton's parts cover no area: its bound is empty")
  return {
    pages: [page],
    bones: model.bones,
    inverseBinds,
    slots: model.slots,
    skins,
    vertices,
    indices: Uint16Array.from(indices),
    order: model.order,
    clips,
    bounds: extent as [number, number, number, number],
  }
}

// One clip to the core's channels, the bound grown over its poses.
function bakeClip(model: Model, clip: SourceClip, rate: number, grow: (pose: Affine[]) => void): Clip {
  let duration = clip.duration
  if (!(duration <= MAX_CLIP_SECONDS)) throw new Error(`Clip '${cut(clip.name)}' lasts ${duration} s, more than the limit ${MAX_CLIP_SECONDS} s`)
  // The channels to make, each its tracks, whether it is resampled, and
  // its value at a time; counted over the clip before one is made.
  type Planned = { node: number; path: ClipChannel["path"]; set: (Key[] | undefined)[]; resample: boolean; step: boolean; value: (t: number) => number[] }
  let planned: Planned[] = []
  for (let [bone, tracks] of clip.bones) {
    let b = model.bones[bone]!
    let channel = (path: ClipChannel["path"], set: (Key[] | undefined)[], value: (t: number) => number[], extra = false) => {
      if (set.every(k => k === undefined)) return
      let step = uniform(set, "step")
      let resample = (!step && !uniform(set, "linear")) || extra
      planned.push({ node: bone, path, set, resample, step: step && !resample, value })
    }
    channel("position", [tracks.x, tracks.y], t => [tracks.x ? sample(tracks.x, t)[0]! : b.x, tracks.y ? sample(tracks.y, t)[0]! : b.y, 0])
    let angle = (t: number) => (tracks.rotation ? sample(tracks.rotation, t)[0]! : b.rotation)
    let wide = tracks.rotation !== undefined && tracks.rotation.some((k, i) => i > 0 && Math.abs(k.v[0]! - tracks.rotation![i - 1]!.v[0]!) >= HALF_TURN)
    channel("rotation", [tracks.rotation], t => [0, 0, Math.sin(angle(t) / 2), Math.cos(angle(t) / 2)], wide)
    channel("scale", [tracks.scaleX, tracks.scaleY], t => [tracks.scaleX ? sample(tracks.scaleX, t)[0]! : b.scaleX, tracks.scaleY ? sample(tracks.scaleY, t)[0]! : b.scaleY, 1])
  }
  for (let [slot, tracks] of clip.slots) {
    let s = model.slots[slot]!
    let attachmentAt = (t: number): number | null => {
      let shown = s.rest
      for (let k of tracks.attachment ?? []) if (k.t <= t) shown = k.index
      return shown
    }
    let register = (t: number) => {
      let tint = tracks.tint ? sample(tracks.tint, t) : s.tint
      let shown = attachmentAt(t)
      return [...tint, ...s.attachments.map((_, k) => (k === shown ? 1 : 0))]
    }
    let tintStep = tracks.tint === undefined || uniform([tracks.tint], "step")
    let tintLinear = tracks.tint !== undefined && uniform([tracks.tint], "linear")
    let attachmentKeys = (tracks.attachment ?? []).map(k => ({ t: k.t, v: [], curve: "step" as Curve }))
    let resample = !tintStep && (tracks.attachment !== undefined || !tintLinear)
    planned.push({ node: model.bones.length + slot, path: "weights", set: [tracks.tint, attachmentKeys], resample, step: tintStep, value: register })
  }
  let keys = planned.reduce((n, p) => n + keyCount(p.set, p.resample, duration, rate), 0)
  if (keys > MAX_CLIP_KEYS) throw new Error(`Clip '${cut(clip.name)}' holds ${keys} keys over its channels, more than the limit ${MAX_CLIP_KEYS}`)
  let channels: ClipChannel[] = planned.map(p => {
    let times = keyTimes(p.set, p.resample, duration, rate)
    return { node: p.node, path: p.path, interpolation: p.step ? "step" : "linear", times: Float32Array.from(times), values: Float32Array.from(times.flatMap(p.value)) }
  })
  if (clip.markers.length + clip.order.length > MAX_MARKERS) throw new Error(`Clip '${cut(clip.name)}' holds ${clip.markers.length + clip.order.length} markers and order keys, more than the limit ${MAX_MARKERS}`)
  let markers: ClipMarker[] = [...clip.markers, ...clip.order.map(o => ({ time: o.t, name: ORDER_MARKER, data: o.order }))]
  // The bound over the clip's poses, at the rate and at every key.
  let samples = keyTimes([], true, duration, rate)
  for (let t of samples) {
    grow(
      worlds(model.bones, i => {
        let b = model.bones[i]!
        let tr = clip.bones.get(i)
        let v = (keys: Key[] | undefined, rest: number) => (keys ? sample(keys, t)[0]! : rest)
        return local(v(tr?.x, b.x), v(tr?.y, b.y), v(tr?.rotation, b.rotation), v(tr?.scaleX, b.scaleX), v(tr?.scaleY, b.scaleY))
      }),
    )
  }
  let out: Clip = { name: clip.name, duration, channels }
  if (markers.length > 0) out.markers = markers
  return out
}

// ---------------------------------------------------------------------------
// Geometry of a part from its frame.

// A frame's untrimmed box size and its crop's place in it.
function boxOf(entry: FrameEntry): { bw: number; bh: number; cx: number; cy: number } {
  if (entry.trim === undefined) return { bw: entry.w, bh: entry.h, cx: 0, cy: 0 }
  return { bw: entry.trim.w, bh: entry.trim.h, cx: entry.trim.x, cy: entry.trim.y }
}

// The frame rect in page pixels, the fragment set's clamp.
function frameRect(entry: FrameEntry): [number, number, number, number] {
  return [entry.x, entry.y, entry.x + entry.w, entry.y + entry.h]
}

/** A frame of the atlas by name, else the error naming the part. */
function frameNamed(atlas: SourceAtlas, name: unknown, where: string): FrameEntry {
  if (typeof name !== "string") throw new Error(`${where} names no frame ("frame")`)
  let entry = Object.hasOwn(atlas.frames, name) ? atlas.frames[name] : undefined
  if (entry === undefined) throw new Error(`${where} names the frame ${show(name)}, which the atlas map does not have`)
  return entry
}

// A rigid part: the frame's crop as a quad, placed by `place` (the
// part's frame to the skeleton frame at rest), its anchor at the origin.
function rigidPart(slot: number, attachment: number, bone: number, entry: FrameEntry, anchor: [number, number], place: Affine): Part {
  let { bw, bh, cx, cy } = boxOf(entry)
  let x0 = cx - anchor[0] * bw
  let y0 = cy - anchor[1] * bh
  let corners: [number, number, number, number][] = [
    [x0, y0, entry.x, entry.y],
    [x0 + entry.w, y0, entry.x + entry.w, entry.y],
    [x0 + entry.w, y0 + entry.h, entry.x + entry.w, entry.y + entry.h],
    [x0, y0 + entry.h, entry.x, entry.y + entry.h],
  ]
  let verts = corners.map(([x, y, u, v]) => {
    let p = apply(place, x, y)
    return { x: p[0], y: p[1], u, v, influences: [[bone, 1]] as Influence[] }
  })
  return { slot, attachment, verts, triangles: [0, 1, 2, 0, 2, 3], frame: frameRect(entry) }
}

// A mesh's point count from its x, y list, checked against the limit
// before anything is made per point.
function pointCount(points: number[], where: string): number {
  let count = points.length / 2
  if (!Number.isInteger(count) || count < 3) throw new Error(`${where}: "vertices" must hold x, y pairs, at least 3`)
  if (count > MAX_VERTICES) throw new Error(`${where}: "vertices" holds ${count} points, more than the limit ${MAX_VERTICES}`)
  return count
}

// A mesh part: points in the part's frame (`place` to the skeleton frame
// at rest), uvs as fractions of the frame's untrimmed box, each point on
// its influences (the slot's bone when none are given).
function meshPart(slot: number, attachment: number, entry: FrameEntry, points: number[], uvs: number[], triangles: number[], influences: Influence[][], place: Affine, where: string): Part {
  let count = pointCount(points, where)
  if (triangles.length > MAX_MESH_INDICES) throw new Error(`${where}: "triangles" holds ${triangles.length} indices, more than the limit ${MAX_MESH_INDICES}`)
  if (uvs.length !== points.length) throw new Error(`${where}: "uvs" must hold one u, v pair per vertex`)
  if (triangles.length % 3 !== 0 || triangles.some(t => !Number.isInteger(t) || t < 0 || t >= count)) throw new Error(`${where}: "triangles" must be index triples below the vertex count`)
  let { bw, bh, cx, cy } = boxOf(entry)
  let verts = Array.from({ length: count }, (_, i) => {
    let p = apply(place, points[i * 2]!, points[i * 2 + 1]!)
    return { x: p[0], y: p[1], u: entry.x + uvs[i * 2]! * bw - cx, v: entry.y + uvs[i * 2 + 1]! * bh - cy, influences: influences[i]! }
  })
  return { slot, attachment, verts, triangles, frame: frameRect(entry) }
}

// Rows of a bend part when the source names none, and the fraction of
// the line between the two bones the weights blend across.
const BEND_SEGMENTS = 8
const BEND_BLEND = 0.25

// A bend part: the frame's crop as a strip of `segments` rows along the
// line from bone `from` to bone `to` at rest, the frame's anchor (its top
// center without one) on `from`, the weights going from `from` to `to`
// across `blend` of the line around `to`.
function bendPart(slot: number, attachment: number, entry: FrameEntry, from: number, to: number, segments: number, blend: number, rest: Affine[], where: string): Part {
  let a = apply(rest[from]!, 0, 0)
  let b = apply(rest[to]!, 0, 0)
  let length = Math.hypot(b[0] - a[0], b[1] - a[1])
  if (!(length > 0)) throw new Error(`${where}: the bend's bones sit on one point at rest`)
  let dx = (b[0] - a[0]) / length
  let dy = (b[1] - a[1]) / length
  // The strip's y axis runs along the line, its x axis across it.
  let place: Affine = [dy, -dx, dx, dy, a[0], a[1]]
  let { bw, bh, cx, cy } = boxOf(entry)
  let ax = entry.anchorX ?? 0.5
  let ay = entry.anchorY ?? 0
  let x0 = cx - ax * bw
  let y0 = cy - ay * bh
  let verts: Geom[] = []
  for (let r = 0; r <= segments; r++) {
    let f = r / segments
    let y = y0 + f * entry.h
    let toWeight = blend > 0 ? Math.min(1, Math.max(0, (y - (length - (blend * length) / 2)) / (blend * length))) : y >= length ? 1 : 0
    for (let side = 0; side < 2; side++) {
      let x = x0 + side * entry.w
      let p = apply(place, x, y)
      verts.push({ x: p[0], y: p[1], u: entry.x + side * entry.w, v: entry.y + f * entry.h, influences: [[from, 1 - toWeight], [to, toWeight]] })
    }
  }
  let triangles: number[] = []
  for (let r = 0; r < segments; r++) {
    let k = r * 2
    triangles.push(k, k + 1, k + 3, k, k + 3, k + 2)
  }
  return { slot, attachment, verts, triangles, frame: frameRect(entry) }
}

// ---------------------------------------------------------------------------
// Our format.

// The keys each record of our format may hold: anything else is an error
// naming it (a misspelt key would bake as nothing).
const OUR_ROOT = ["format", "version", "atlas", "bones", "slots", "skins", "order", "clips"]
const OUR_BONE = ["name", "parent", "x", "y", "rotation", "scale"]
const OUR_SLOT = ["name", "bone", "parts", "attachment", "tint", "blend"]
const OUR_PART = ["frame", "x", "y", "rotation", "scale", "vertices", "uvs", "triangles", "weights", "bend"]
const OUR_BEND = ["from", "to", "segments", "blend"]
const OUR_CLIP = ["duration", "bones", "slots", "order", "markers"]
const OUR_BONE_TRACKS = ["x", "y", "rotation", "scaleX", "scaleY"]
const OUR_SLOT_TRACKS = ["attachment", "tint"]
// The version of our format this reader reads.
const OUR_VERSION = 1

function known(where: string, value: Record<string, unknown>, keys: readonly string[]): void {
  for (let key of Object.keys(value)) if (!keys.includes(key)) throw new Error(`${where} has the key ${show(key)}, which the format does not have (it has: ${keys.join(", ")})`)
}
function record(value: unknown, where: string): Record<string, unknown> {
  if (!isRecord(value)) throw new Error(`${where} must be an object, got ${show(value)}`)
  return value
}
function number(value: unknown, where: string, fallback?: number): number {
  if (value === undefined && fallback !== undefined) return fallback
  if (typeof value !== "number" || !Number.isFinite(value)) throw new Error(`${where} must be a finite number, got ${show(value)}`)
  return value + 0
}
function numbers(value: unknown, where: string): number[] {
  if (!Array.isArray(value) || !value.every(v => typeof v === "number" && Number.isFinite(v))) throw new Error(`${where} must be a list of finite numbers`)
  return value as number[]
}
function scaleOf(value: unknown, where: string): [number, number] {
  if (value === undefined) return [1, 1]
  if (typeof value === "number") return [number(value, where), number(value, where)]
  let pair = numbers(value, where)
  if (pair.length !== 2) throw new Error(`${where} must be a number or a pair [x, y]`)
  return [pair[0]!, pair[1]!]
}
function tintOf(value: unknown, where: string): [number, number, number, number] {
  if (value === undefined) return [1, 1, 1, 1]
  let tint = numbers(value, where)
  if (tint.length !== 4) throw new Error(`${where} must be [r, g, b, a]`)
  return tint as [number, number, number, number]
}
function indexOf(names: string[], name: unknown, what: string, where: string): number {
  let at = typeof name === "string" ? names.indexOf(name) : -1
  if (at < 0) throw new Error(`${where} names the ${what} ${show(name)}, which the skeleton does not have`)
  return at
}

// A track of our format: [[time, value, curve?], ...], ascending times.
function keysOf(value: unknown, width: number, where: string): Key[] {
  if (!Array.isArray(value) || value.length === 0) throw new Error(`${where} must be a list of keys [time, value, curve?]`)
  let last = -Infinity
  return value.map((k, i) => {
    let kw = `${where}[${i}]`
    if (!Array.isArray(k) || k.length < 2 || k.length > 3) throw new Error(`${kw} must be [time, value, curve?]`)
    let t = number(k[0], kw + " time")
    if (t < 0 || t < last) throw new Error(`${kw} time must be >= 0 and not before the key before it`)
    last = t
    let v = width === 1 ? [number(k[1], kw + " value")] : numbers(k[1], kw + " value")
    if (v.length !== width) throw new Error(`${kw} value must hold ${width} numbers`)
    let curve: Curve = "linear"
    if (k[2] !== undefined) {
      if (k[2] === "linear" || k[2] === "step") curve = k[2]
      else {
        let c = numbers(k[2], kw + " curve")
        if (c.length !== 4) throw new Error(`${kw} curve must be "linear", "step" or [x1, y1, x2, y2]`)
        curve = c as [number, number, number, number]
      }
    }
    return { t, v, curve }
  })
}

function readOurs(json: Record<string, unknown>, atlas: SourceAtlas): Model {
  known("The source", json, OUR_ROOT)
  if (json.version !== undefined && json.version !== OUR_VERSION) throw new Error(`The source is version ${show(json.version)}; this tool reads version ${OUR_VERSION}`)
  let boneList = json.bones
  if (!Array.isArray(boneList)) throw new Error(`The source has no "bones" list`)
  let names: string[] = []
  let bones: SkeletonBone[] = boneList.map((raw, i) => {
    let where = `Bone ${i}`
    let b = record(raw, where)
    known(where, b, OUR_BONE)
    if (typeof b.name !== "string" || b.name === "" || names.includes(b.name)) throw new Error(`${where} needs a name of its own`)
    where = `Bone '${cut(b.name)}'`
    let parent = b.parent === undefined || b.parent === null ? null : indexOf(names, b.parent, "parent bone", where)
    names.push(b.name)
    let [sx, sy] = scaleOf(b.scale, where + " scale")
    return { name: b.name, parent, x: number(b.x, where + " x", 0), y: number(b.y, where + " y", 0), rotation: number(b.rotation, where + " rotation", 0), scaleX: sx, scaleY: sy }
  })
  let rest = worlds(bones, i => local(bones[i]!.x, bones[i]!.y, bones[i]!.rotation, bones[i]!.scaleX, bones[i]!.scaleY))
  let slotList = json.slots
  if (!Array.isArray(slotList)) throw new Error(`The source has no "slots" list`)
  let slotNames: string[] = []
  // Each slot's parts by attachment name, per skin; the default skin is
  // the slots' own `parts`.
  let defaults: Map<string, unknown>[] = []
  let restNames: (string | null | undefined)[] = []
  let slots: SkeletonSlot[] = slotList.map((raw, i) => {
    let where = `Slot ${i}`
    let s = record(raw, where)
    known(where, s, OUR_SLOT)
    if (typeof s.name !== "string" || s.name === "" || slotNames.includes(s.name)) throw new Error(`${where} needs a name of its own`)
    where = `Slot '${cut(s.name)}'`
    slotNames.push(s.name)
    let parts = new Map<string, unknown>(Object.entries(s.parts === undefined ? {} : record(s.parts, where + " parts")))
    defaults.push(parts)
    if (s.attachment !== undefined && s.attachment !== null && typeof s.attachment !== "string") throw new Error(`${where} attachment must be a name or null`)
    restNames.push(s.attachment as string | null | undefined)
    if (s.blend !== undefined && s.blend !== "normal" && s.blend !== "additive") throw new Error(`${where} blend ${show(s.blend)} is not held: a slot blends "normal" or "additive"`)
    return { name: s.name, bone: indexOf(names, s.bone, "bone", where), attachments: [], rest: null, tint: tintOf(s.tint, where + " tint"), blend: s.blend === "additive" ? "additive" : "normal" }
  })
  let skinSources: { name: string; slots: Map<number, Map<string, unknown>> }[] = [{ name: "default", slots: new Map(defaults.map((m, i) => [i, m])) }]
  if (json.skins !== undefined) {
    for (let [name, raw] of Object.entries(record(json.skins, "The source skins"))) {
      if (name === "default") throw new Error(`Skin 'default' is the slots' own parts; name the skin otherwise`)
      let slotsOf = new Map<number, Map<string, unknown>>()
      for (let [slot, parts] of Object.entries(record(raw, `Skin '${cut(name)}'`))) slotsOf.set(indexOf(slotNames, slot, "slot", `Skin '${cut(name)}'`), new Map(Object.entries(record(parts, `Skin '${cut(name)}' slot '${cut(slot)}'`))))
      skinSources.push({ name, slots: slotsOf })
    }
  }
  // Every slot's attachments: the names any skin gives it, in first-seen
  // order.
  for (let skin of skinSources) for (let [slot, parts] of skin.slots) for (let name of parts.keys()) if (!slots[slot]!.attachments.includes(name)) slots[slot]!.attachments.push(name)
  slots.forEach((s, i) => {
    if (s.attachments.length > MAX_ATTACHMENTS) throw new Error(`Slot '${cut(s.name)}' has ${s.attachments.length} attachments, more than the ${MAX_ATTACHMENTS} a slot holds`)
    let wanted = restNames[i]
    s.rest = wanted === null ? null : wanted === undefined ? (s.attachments.length > 0 ? 0 : null) : indexOf(s.attachments, wanted, "attachment", `Slot '${cut(s.name)}'`)
  })
  // A part a skin takes from the default skin is the same part, baked once.
  let read = new Map<unknown, Part>()
  let skins = skinSources.map(skin => {
    let parts: Part[] = []
    slots.forEach((slot, si) => {
      // A skin's own parts, else the default skin's, per attachment.
      let own = skin.slots.get(si)
      let base = skinSources[0]!.slots.get(si)
      slot.attachments.forEach((name, ai) => {
        let raw = own?.get(name) ?? base?.get(name)
        if (raw === undefined) return
        let part = read.get(raw) ?? readOurPart(raw, si, ai, slot, names, rest, atlas, `Slot '${cut(slot.name)}' attachment '${cut(name)}'`)
        read.set(raw, part)
        parts.push(part)
      })
    })
    return { name: skin.name, parts }
  })
  let order = json.order === undefined ? slots.map((_, i) => i) : orderOf(json.order, slotNames, "The source order")
  let clips: SourceClip[] = Object.entries(json.clips === undefined ? {} : record(json.clips, "The source clips")).map(([name, raw]) => readOurClip(name, raw, names, slots, slotNames))
  return { bones, slots, skins, order, clips }
}

function orderOf(value: unknown, slotNames: string[], where: string): number[] {
  if (!Array.isArray(value) || value.length !== slotNames.length) throw new Error(`${where} must list every slot once`)
  let order = value.map(name => indexOf(slotNames, name, "slot", where))
  if (new Set(order).size !== order.length) throw new Error(`${where} must list every slot once`)
  return order
}

function readOurPart(raw: unknown, slot: number, attachment: number, s: SkeletonSlot, bones: string[], rest: Affine[], atlas: SourceAtlas, where: string): Part {
  let p = record(raw, where)
  known(where, p, OUR_PART)
  let entry = frameNamed(atlas, p.frame, where)
  if (p.bend !== undefined) {
    let b = record(p.bend, where + " bend")
    known(where + " bend", b, OUR_BEND)
    let segments = number(b.segments, where + " bend segments", BEND_SEGMENTS)
    if (!Number.isInteger(segments) || segments < 1 || segments > MAX_BEND_SEGMENTS) throw new Error(`${where} bend segments must be a whole number from 1 to ${MAX_BEND_SEGMENTS}`)
    let blend = number(b.blend, where + " bend blend", BEND_BLEND)
    if (blend < 0 || blend > 1) throw new Error(`${where} bend blend must be within 0..1`)
    return bendPart(slot, attachment, entry, indexOf(bones, b.from, "bone", where + " bend"), indexOf(bones, b.to, "bone", where + " bend"), segments, blend, rest, where)
  }
  let [sx, sy] = scaleOf(p.scale, where + " scale")
  let place = multiply(rest[s.bone]!, local(number(p.x, where + " x", 0), number(p.y, where + " y", 0), number(p.rotation, where + " rotation", 0), sx, sy))
  if (p.vertices !== undefined) {
    let points = numbers(p.vertices, where + " vertices")
    let count = pointCount(points, where)
    let influences: Influence[][] = Array.from({ length: count }, () => [[s.bone, 1]])
    if (p.weights !== undefined) {
      if (!Array.isArray(p.weights) || p.weights.length !== count) throw new Error(`${where}: "weights" must hold one list per vertex`)
      influences = p.weights.map((w, i) => {
        if (!Array.isArray(w) || w.length === 0 || w.length % 2 !== 0) throw new Error(`${where} weights[${i}] must be [bone, weight, ...]`)
        let pairs: Influence[] = []
        for (let k = 0; k < w.length; k += 2) pairs.push([indexOf(bones, w[k], "bone", `${where} weights[${i}]`), number(w[k + 1], `${where} weights[${i}] weight`)])
        return pairs
      })
    }
    return meshPart(slot, attachment, entry, points, numbers(p.uvs, where + " uvs"), numbers(p.triangles, where + " triangles"), influences, place, where)
  }
  return rigidPart(slot, attachment, s.bone, entry, [entry.anchorX ?? 0.5, entry.anchorY ?? 0.5], place)
}

function readOurClip(name: string, raw: unknown, bones: string[], slots: SkeletonSlot[], slotNames: string[]): SourceClip {
  let where = `Clip '${cut(name)}'`
  let c = record(raw, where)
  known(where, c, OUR_CLIP)
  let latest = 0
  let note = (keys: { t: number }[]) => {
    for (let k of keys) latest = Math.max(latest, k.t)
  }
  let boneTracks = new Map<number, BoneTracks>()
  for (let [bone, rawTracks] of Object.entries(c.bones === undefined ? {} : record(c.bones, where + " bones"))) {
    let bw = `${where} bone '${cut(bone)}'`
    let t = record(rawTracks, bw)
    known(bw, t, OUR_BONE_TRACKS)
    let tracks: BoneTracks = {}
    for (let key of OUR_BONE_TRACKS) {
      if (t[key] === undefined) continue
      let keys = keysOf(t[key], 1, `${bw} ${key}`)
      note(keys)
      tracks[key as keyof BoneTracks] = keys
    }
    boneTracks.set(indexOf(bones, bone, "bone", where), tracks)
  }
  let slotTracks = new Map<number, SlotTracks>()
  for (let [slot, rawTracks] of Object.entries(c.slots === undefined ? {} : record(c.slots, where + " slots"))) {
    let sw = `${where} slot '${cut(slot)}'`
    let t = record(rawTracks, sw)
    known(sw, t, OUR_SLOT_TRACKS)
    let si = indexOf(slotNames, slot, "slot", where)
    let tracks: SlotTracks = {}
    if (t.tint !== undefined) {
      tracks.tint = keysOf(t.tint, 4, sw + " tint")
      note(tracks.tint)
    }
    if (t.attachment !== undefined) {
      if (!Array.isArray(t.attachment) || t.attachment.length === 0) throw new Error(`${sw} attachment must be a list of keys [time, name | null]`)
      tracks.attachment = t.attachment.map((k, i) => {
        if (!Array.isArray(k) || k.length !== 2) throw new Error(`${sw} attachment[${i}] must be [time, name | null]`)
        return { t: number(k[0], `${sw} attachment[${i}] time`), index: k[1] === null ? null : indexOf(slots[si]!.attachments, k[1], "attachment", sw) }
      })
      note(tracks.attachment)
    }
    slotTracks.set(si, tracks)
  }
  let order = (c.order === undefined ? [] : Array.isArray(c.order) ? c.order : [c.order]).map((k: unknown, i: number) => {
    if (!Array.isArray(k) || k.length !== 2) throw new Error(`${where} order[${i}] must be [time, [slot, ...]]`)
    return { t: number(k[0], `${where} order[${i}] time`), order: orderOf(k[1], slotNames, `${where} order[${i}]`) }
  })
  note(order)
  let markers = (c.markers === undefined ? [] : Array.isArray(c.markers) ? c.markers : [c.markers]).map((m: unknown, i: number) => {
    let r = record(m, `${where} marker ${i}`)
    if (typeof r.name !== "string" || r.name === ORDER_MARKER) throw new Error(`${where} marker ${i} needs a name (not ${show(ORDER_MARKER)}, the draw order keys' own)`)
    let marker: ClipMarker = { time: number(r.time, `${where} marker ${i} time`), name: r.name }
    if (r.duration !== undefined) marker.duration = number(r.duration, `${where} marker ${i} duration`)
    if (r.data !== undefined) marker.data = r.data
    return marker
  })
  let duration = c.duration === undefined ? latest : number(c.duration, where + " duration")
  if (duration < latest) throw new Error(`${where} duration ${duration} ends before its last key at ${latest}`)
  return { name, duration, bones: boneTracks, slots: slotTracks, order, markers }
}

/**
 * A parsed source skeleton of our format (skeletonSourceKind) and its
 * parsed atlas to SkeletonData. Throws an
 * Error naming what is wrong and where; the tool puts the file in front.
 */
export function bakeSkeleton(json: unknown, atlas: SourceAtlas, opts: BakeOptions = {}): SkeletonData {
  let rate = opts.rate ?? DEFAULT_KEY_RATE
  if (!(Number.isFinite(rate) && rate > 0 && rate <= MAX_KEY_RATE)) throw new Error(`The rate must be a positive number of keys per second up to ${MAX_KEY_RATE}, got ${show(rate)}`)
  let kind = skeletonSourceKind(json)
  if (kind === null) throw new Error(`Not a skeleton of our format ("format": "${SKELETON_FORMAT}"); an export of another tool (DragonBones, Spine) is not read`)
  let model = readOurs(json as Record<string, unknown>, atlas)
  return bake(model, atlas.page, rate)
}
