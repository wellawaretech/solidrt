// The baked skeleton container (.sol2s): SkeletonData as one file whose
// payload IS the GPU layout, so loading it is a header parse plus
// typed-array views - no per-vertex work. Written by the bake tool
// (tools/skeleton.ts, `sol tool 2d/skeleton`), read by loadSkeleton on
// flux; both ends are this pure module.
//
// Layout, all little-endian, the .sol3m framing:
//   "SOLK" u32 | version u32 | jsonLength u32 | json (padded to 4) | payload
// The JSON header describes each block's byte range into the payload; every
// block starts 4-aligned so typed-array views sit on it directly. A file is
// outside data: decodeSkeleton checks the magic, the version, every count
// against a named limit and every block against the payload before it
// makes a view, and a failure is an error naming the field.

import type { Clip, ClipChannel, ClipMarker } from "@solidrt/core"

/** One bone: its rest pose under its parent, in the skeleton's y-down
 * pixel frame. */
export type SkeletonBone = {
  name: string
  /** Index of the parent bone (always lower: the table is in pre-order),
   * or null for the root. */
  parent: number | null
  x: number
  y: number
  /** Radians, clockwise on screen (the 2d groups' rotation). */
  rotation: number
  scaleX: number
  scaleY: number
}

/** One slot: where a part hangs (a bone) and the parts it can show. */
export type SkeletonSlot = {
  name: string
  /** Index of the bone the slot's parts follow. */
  bone: number
  /** The attachment names the slot can show; a skin gives each a part. */
  attachments: string[]
  /** The attachment shown at rest (an index into `attachments`), or null
   * for none. */
  rest: number | null
  /** The slot's rest tint, straight [r, g, b, a] 0..1. */
  tint: [number, number, number, number]
  /** "additive": the part's colour adds (premultiplied with alpha 0). */
  blend: "normal" | "additive"
}

/** One part of a skin: the index range of a slot's attachment. */
export type SkeletonPart = { slot: number; attachment: number; first: number; count: number }

/** One skin: a part per slot and attachment it fills. */
export type SkeletonSkin = { name: string; parts: SkeletonPart[] }

/** A skeleton as plain data, no GPU resources: what the bake writes and
 * decodeSkeleton reads; addSkeleton uploads it. */
export type SkeletonData = {
  /** The atlas page names, in the order addSkeleton takes their atlases. */
  pages: string[]
  bones: SkeletonBone[]
  /** 16 floats per bone, column-major: the skeleton frame to the bone's
   * frame at the rest pose. */
  inverseBinds: Float32Array
  slots: SkeletonSlot[]
  skins: SkeletonSkin[]
  /** SKELETON_VERTEX_BYTES per vertex (see SKELETON_VERTEX_LAYOUT): every
   * part of every skin, positions in skeleton pixels at the rest pose,
   * uvs and frame rects in page pixels. */
  vertices: Uint8Array
  /** Triangles into `vertices`, the skins' parts as ranges. */
  indices: Uint16Array
  /** The rest slot order: slot indices, back to front. */
  order: number[]
  /** The clips: channels over the bones then the slots (a slot's weights
   * register is [r, g, b, a, one visibility per attachment]); a draw
   * order key is a marker named ORDER_MARKER with the slot order as data. */
  clips: Clip[]
  /** [minX, minY, maxX, maxY] over the rest pose and every clip, in
   * skeleton pixels. */
  bounds: [number, number, number, number]
}

/** "SOLK" read as a little-endian u32. */
const MAGIC = 0x4b4c4f53
/** What a read of bytes that are not a .sol2s says to do: the runtime
 * holds no reader of a source skeleton. */
const SOURCE_HINT = "A source skeleton (.skeleton.json) is converted before it reaches the runtime: name it under assets/, or run sol tool 2d/skeleton"
// The floats of a vertex ahead of its joints: position, uv, frame rect.
const VERTEX_FLOATS_BEFORE_JOINTS = 8
// The characters of a name a message quotes.
const NAME_SHOWN = 40
// The first version.
const VERSION = 1
// The header's fixed words: magic, version, JSON length.
const HEAD_BYTES = 12

/** Bytes per vertex: aPos float32x2, aUv float32x2, aFrame float32x4,
 * aJoints uint8x4, aWeights float32x4, aPart uint16x4. */
export const SKELETON_VERTEX_BYTES = 60
/** The vertex attributes, in the GPU vocabulary, at their offsets. */
export const SKELETON_VERTEX_LAYOUT = [
  { name: "aPos", format: "float32x2", offset: 0 },
  { name: "aUv", format: "float32x2", offset: 8 },
  { name: "aFrame", format: "float32x4", offset: 16 },
  { name: "aJoints", format: "uint8x4", offset: 32 },
  { name: "aWeights", format: "float32x4", offset: 36 },
  { name: "aPart", format: "uint16x4", offset: 52 },
] as const
/** The bit of a vertex's visibility texel word (aPart.y) that marks an
 * additive slot: its colour adds (premultiplied, alpha 0). */
export const SKELETON_ADDITIVE_FLAG = 0x8000
/** The marker name of a draw-order key: its data is the slot order. */
export const ORDER_MARKER = "solidrt:order"

/** The most bones a skeleton has: a joint index is one byte. */
export const MAX_BONES = 256
/** The most vertices: an index is a uint16. */
export const MAX_VERTICES = 65535
/** The most slots, attachments per slot, skins, clips, atlas pages and
 * keys per channel a file may declare. Generous for any character; they
 * bound what a file can make the reader allocate. */
export const MAX_SLOTS = 1024
export const MAX_ATTACHMENTS = 256
export const MAX_SKINS = 256
export const MAX_CLIPS = 1024
export const MAX_SKELETON_PAGES = 16
export const MAX_KEYS = 1 << 20
/** The largest `.sol2s` file loadSkeleton reads by default (its
 * `maxBytes`): a file is outside input. A character of a few hundred bones
 * and a few thousand keys is well under a mebibyte. */
export const MAX_SKELETON_FILE_BYTES = 64 * 1024 * 1024
/** The most markers and the most channels a clip may declare. */
export const MAX_MARKERS = 1 << 16
export const MAX_CHANNELS = (MAX_BONES + MAX_SLOTS) * 4

type Block = { offset: number; bytes: number }

type ChannelHeader = {
  node: number
  path: ClipChannel["path"]
  interpolation: ClipChannel["interpolation"]
  times: Block
  values: Block
}
type ClipHeader = { name: string; duration: number; channels: ChannelHeader[]; markers?: ClipMarker[] }

type Header = {
  pages: string[]
  bones: SkeletonBone[]
  inverseBinds: Block
  slots: SkeletonSlot[]
  skins: SkeletonSkin[]
  vertices: Block
  indices: Block
  order: number[]
  clips: ClipHeader[]
  bounds: [number, number, number, number]
}

/** Serialize a skeleton into the .sol2s container. */
export function encodeSkeleton(data: SkeletonData): Uint8Array {
  let blocks: Uint8Array[] = []
  let offset = 0
  let push = (view: ArrayBufferView): Block => {
    let bytes = new Uint8Array(view.buffer, view.byteOffset, view.byteLength)
    let block = { offset, bytes: bytes.byteLength }
    blocks.push(bytes)
    offset += bytes.byteLength
    let pad = (4 - (offset % 4)) % 4
    if (pad) {
      blocks.push(new Uint8Array(pad))
      offset += pad
    }
    return block
  }
  let header: Header = {
    pages: data.pages,
    bones: data.bones,
    inverseBinds: push(data.inverseBinds),
    slots: data.slots,
    skins: data.skins,
    vertices: push(data.vertices),
    indices: push(data.indices),
    order: data.order,
    clips: data.clips.map((clip) => {
      let out: ClipHeader = {
        name: clip.name,
        duration: clip.duration,
        channels: clip.channels.map((c) => ({ node: c.node, path: c.path, interpolation: c.interpolation, times: push(c.times), values: push(c.values) })),
      }
      if (clip.markers !== undefined && clip.markers.length > 0) out.markers = clip.markers
      return out
    }),
    bounds: data.bounds,
  }
  let json = new TextEncoder().encode(JSON.stringify(header))
  let jsonPadded = json.byteLength + ((4 - (json.byteLength % 4)) % 4)
  let out = new Uint8Array(HEAD_BYTES + jsonPadded + offset)
  let dv = new DataView(out.buffer)
  dv.setUint32(0, MAGIC, true)
  dv.setUint32(4, VERSION, true)
  dv.setUint32(8, json.byteLength, true)
  out.set(json, HEAD_BYTES)
  let at = HEAD_BYTES + jsonPadded
  for (let block of blocks) {
    out.set(block, at)
    at += block.byteLength
  }
  return out
}

// The checks of a decode, each naming the field it failed on.
function fail(field: string, what: string): never {
  throw new Error("decodeSkeleton: " + field + " " + what)
}
function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v)
}
function list(v: unknown, field: string, max: number): unknown[] {
  if (!Array.isArray(v)) fail(field, "must be a list")
  if (v.length > max) fail(field, "holds " + v.length + " entries, more than the limit " + max)
  return v
}
function finite(v: unknown, field: string): number {
  if (typeof v !== "number" || !Number.isFinite(v)) fail(field, "must be a finite number")
  return v
}
function index(v: unknown, field: string, count: number): number {
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v >= count) fail(field, "must be an index below " + count)
  return v
}
function name(v: unknown, field: string): string {
  if (typeof v !== "string") fail(field, "must be a string")
  return v
}
// A slot order: slot indices, each once, no more than the slots.
function slotOrder(v: unknown, field: string, slots: number): number[] {
  let order = list(v, field, slots).map((s, i) => index(s, field + "[" + i + "]", slots))
  if (new Set(order).size !== order.length) fail(field, "lists a slot twice")
  return order
}
// Names of one kind, each once.
function unique(names: string[], field: string): void {
  let seen = new Set<string>()
  for (let n of names) {
    if (seen.has(n)) fail(field, "names " + JSON.stringify(n.slice(0, NAME_SHOWN)) + " twice")
    seen.add(n)
  }
}
// Every float of a view finite.
function allFinite(values: Float32Array, field: string): void {
  for (let i = 0; i < values.length; i++) if (!Number.isFinite(values[i]!)) fail(field + "[" + i + "]", "must be a finite number")
}

/**
 * Read a .sol2s container back into SkeletonData. The arrays are VIEWS onto
 * `bytes` (copied once only when the input is not 4-aligned), so the bytes
 * must outlive the data. Throws, naming the field, on anything that is not
 * a well-formed file within the limits.
 */
export function decodeSkeleton(bytes: Uint8Array): SkeletonData {
  if (bytes.byteOffset % 4 !== 0) bytes = new Uint8Array(bytes)
  let buffer = bytes.buffer as ArrayBuffer
  let base = bytes.byteOffset
  if (bytes.byteLength < HEAD_BYTES) throw new Error("decodeSkeleton: not a .sol2s skeleton file (too short). " + SOURCE_HINT)
  let head = new DataView(buffer, base, HEAD_BYTES)
  if (head.getUint32(0, true) !== MAGIC) throw new Error("decodeSkeleton: not a .sol2s skeleton file. " + SOURCE_HINT)
  let version = head.getUint32(4, true)
  if (version !== VERSION) throw new Error("decodeSkeleton: version " + version + ", expected " + VERSION + " - convert it again with sol tool 2d/skeleton")
  let jsonLength = head.getUint32(8, true)
  if (jsonLength > bytes.byteLength - HEAD_BYTES) fail("header", "length " + jsonLength + " runs past the file (" + bytes.byteLength + " bytes)")
  let parsed: unknown
  try {
    parsed = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, base + HEAD_BYTES, jsonLength)))
  } catch (e) {
    fail("header", "is not JSON: " + (e as Error).message)
  }
  if (!isRecord(parsed)) fail("header", "must be an object")
  let h = parsed
  let payloadStart = HEAD_BYTES + jsonLength + ((4 - (jsonLength % 4)) % 4)
  let payloadBytes = bytes.byteLength - payloadStart
  if (payloadBytes < 0) fail("header", "padding runs past the file")
  let payload = base + payloadStart
  // A block: aligned, inside the payload, a whole number of `unit`s.
  let block = (v: unknown, field: string, unit: number): Block => {
    if (!isRecord(v)) fail(field, "must be a block { offset, bytes }")
    let off = v.offset
    let len = v.bytes
    if (typeof off !== "number" || !Number.isInteger(off) || off < 0 || off % 4 !== 0) fail(field + ".offset", "must be a 4-aligned offset")
    if (typeof len !== "number" || !Number.isInteger(len) || len < 0 || len % unit !== 0) fail(field + ".bytes", "must be a multiple of " + unit)
    if (off + len > payloadBytes) fail(field, "runs past the payload (" + payloadBytes + " bytes)")
    return { offset: off, bytes: len }
  }
  let floats = (b: Block): Float32Array => new Float32Array(buffer, payload + b.offset, b.bytes / Float32Array.BYTES_PER_ELEMENT)

  let pages = list(h.pages, "pages", MAX_SKELETON_PAGES).map((p, i) => name(p, "pages[" + i + "]"))
  let bones: SkeletonBone[] = list(h.bones, "bones", MAX_BONES).map((v, i) => {
    let field = "bones[" + i + "]"
    if (!isRecord(v)) fail(field, "must be an object")
    let parent = v.parent === null ? null : index(v.parent, field + ".parent", i)
    return {
      name: name(v.name, field + ".name"),
      parent,
      x: finite(v.x, field + ".x"),
      y: finite(v.y, field + ".y"),
      rotation: finite(v.rotation, field + ".rotation"),
      scaleX: finite(v.scaleX, field + ".scaleX"),
      scaleY: finite(v.scaleY, field + ".scaleY"),
    }
  })
  if (bones.length === 0) fail("bones", "must hold at least one bone")
  unique(bones.map(b => b.name), "bones")
  let binds = block(h.inverseBinds, "inverseBinds", Float32Array.BYTES_PER_ELEMENT)
  if (binds.bytes !== bones.length * 16 * Float32Array.BYTES_PER_ELEMENT) fail("inverseBinds", "must hold 16 floats per bone")
  let slots: SkeletonSlot[] = list(h.slots, "slots", MAX_SLOTS).map((v, i) => {
    let field = "slots[" + i + "]"
    if (!isRecord(v)) fail(field, "must be an object")
    let attachments = list(v.attachments, field + ".attachments", MAX_ATTACHMENTS).map((a, k) => name(a, field + ".attachments[" + k + "]"))
    let tint = list(v.tint, field + ".tint", 4).map((c, k) => finite(c, field + ".tint[" + k + "]"))
    if (tint.length !== 4) fail(field + ".tint", "must hold 4 numbers")
    if (v.blend !== "normal" && v.blend !== "additive") fail(field + ".blend", "must be normal or additive")
    return {
      name: name(v.name, field + ".name"),
      bone: index(v.bone, field + ".bone", bones.length),
      attachments,
      rest: v.rest === null ? null : index(v.rest, field + ".rest", attachments.length),
      tint: tint as [number, number, number, number],
      blend: v.blend,
    }
  })
  unique(slots.map(s => s.name), "slots")
  let vertexBlock = block(h.vertices, "vertices", SKELETON_VERTEX_BYTES)
  let vertexCount = vertexBlock.bytes / SKELETON_VERTEX_BYTES
  if (vertexCount > MAX_VERTICES) fail("vertices", "holds " + vertexCount + " vertices, more than the limit " + MAX_VERTICES)
  let indexBlock = block(h.indices, "indices", Uint16Array.BYTES_PER_ELEMENT)
  let indexCount = indexBlock.bytes / Uint16Array.BYTES_PER_ELEMENT
  let skins: SkeletonSkin[] = list(h.skins, "skins", MAX_SKINS).map((v, i) => {
    let field = "skins[" + i + "]"
    if (!isRecord(v)) fail(field, "must be an object")
    let parts = list(v.parts, field + ".parts", MAX_SLOTS * MAX_ATTACHMENTS).map((p, k) => {
      let pf = field + ".parts[" + k + "]"
      if (!isRecord(p)) fail(pf, "must be an object")
      let slot = index(p.slot, pf + ".slot", slots.length)
      let attachment = index(p.attachment, pf + ".attachment", slots[slot]!.attachments.length)
      let first = index(p.first, pf + ".first", indexCount + 1)
      let count = index(p.count, pf + ".count", indexCount - first + 1)
      return { slot, attachment, first, count }
    })
    return { name: name(v.name, field + ".name"), parts }
  })
  if (skins.length === 0) fail("skins", "must hold at least one skin")
  unique(skins.map(s => s.name), "skins")
  let order = slotOrder(h.order, "order", slots.length)
  let nodes = bones.length + slots.length
  let clips: Clip[] = list(h.clips, "clips", MAX_CLIPS).map((v, i) => {
    let field = "clips[" + i + "]"
    if (!isRecord(v)) fail(field, "must be an object")
    let duration = finite(v.duration, field + ".duration")
    if (duration < 0) fail(field + ".duration", "must be >= 0")
    let channels = list(v.channels, field + ".channels", MAX_CHANNELS).map((c, k) => {
      let cf = field + ".channels[" + k + "]"
      if (!isRecord(c)) fail(cf, "must be an object")
      let node = index(c.node, cf + ".node", nodes)
      let path = c.path
      if (path !== "position" && path !== "rotation" && path !== "scale" && path !== "weights") fail(cf + ".path", "must be position, rotation, scale or weights")
      let interpolation = c.interpolation
      if (interpolation !== "step" && interpolation !== "linear" && interpolation !== "cubic") fail(cf + ".interpolation", "must be step, linear or cubic")
      let timesBlock = block(c.times, cf + ".times", Float32Array.BYTES_PER_ELEMENT)
      let keys = timesBlock.bytes / Float32Array.BYTES_PER_ELEMENT
      if (keys > MAX_KEYS) fail(cf + ".times", "holds " + keys + " keys, more than the limit " + MAX_KEYS)
      let valuesBlock = block(c.values, cf + ".values", Float32Array.BYTES_PER_ELEMENT)
      // A weights channel fills its node's register: a slot's colour and
      // one visibility per attachment; TRS channels have their fixed width.
      let width = path === "rotation" ? 4 : path === "weights" ? (node < bones.length ? fail(cf + ".node", "is a bone; a weights channel targets a slot") : 4 + slots[node - bones.length]!.attachments.length) : 3
      let perKey = interpolation === "cubic" ? 3 : 1
      if (valuesBlock.bytes !== keys * width * perKey * Float32Array.BYTES_PER_ELEMENT) fail(cf + ".values", "must hold " + width * perKey + " floats per key")
      if (path !== "weights" && node >= bones.length) fail(cf + ".node", "is a slot; a " + path + " channel targets a bone")
      let times = floats(timesBlock)
      let values = floats(valuesBlock)
      allFinite(times, cf + ".times")
      allFinite(values, cf + ".values")
      for (let k = 1; k < times.length; k++) if (times[k]! < times[k - 1]!) fail(cf + ".times[" + k + "]", "is before the key before it")
      let channel: ClipChannel = { node, path, interpolation, times, values }
      return channel
    })
    let out: Clip = { name: name(v.name, field + ".name"), duration, channels }
    if (v.markers !== undefined) {
      out.markers = list(v.markers, field + ".markers", MAX_MARKERS).map((m, k) => {
        let mf = field + ".markers[" + k + "]"
        if (!isRecord(m)) fail(mf, "must be an object")
        let marker: ClipMarker = { time: finite(m.time, mf + ".time"), name: name(m.name, mf + ".name") }
        if (m.duration !== undefined) marker.duration = finite(m.duration, mf + ".duration")
        if (m.data !== undefined) marker.data = m.data
        if (marker.name === ORDER_MARKER) slotOrder(m.data, mf + ".data", slots.length)
        return marker
      })
    }
    return out
  })
  unique(clips.map(c => c.name), "clips")
  let bounds = list(h.bounds, "bounds", 4).map((b, i) => finite(b, "bounds[" + i + "]"))
  if (bounds.length !== 4) fail("bounds", "must hold 4 numbers")
  // The vertex block: every joint below the bone count, every slot row
  // and page below theirs, every index below the vertex count.
  let vertices = new Uint8Array(buffer, payload + vertexBlock.offset, vertexBlock.bytes)
  let dv = new DataView(buffer, payload + vertexBlock.offset, vertexBlock.bytes)
  if (vertexCount > 0 && slots.length === 0) fail("vertices", "has vertices but the skeleton has no slot for them")
  if (vertexCount > 0 && pages.length === 0) fail("vertices", "has vertices but the skeleton has no page for them")
  let inverseBinds = floats(binds)
  allFinite(inverseBinds, "inverseBinds")
  for (let v = 0; v < vertexCount; v++) {
    let at = v * SKELETON_VERTEX_BYTES
    let field = "vertices[" + v + "]"
    // Position, uv, frame rect and weights: finite floats.
    for (let f = 0; f < VERTEX_FLOATS_BEFORE_JOINTS; f++) if (!Number.isFinite(dv.getFloat32(at + f * 4, true))) fail(field, "has a float that is not finite")
    for (let w = 0; w < 4; w++) if (!Number.isFinite(dv.getFloat32(at + SKELETON_VERTEX_LAYOUT[4].offset + w * 4, true))) fail(field, "has a weight that is not finite")
    for (let j = 0; j < 4; j++) if (vertices[at + SKELETON_VERTEX_LAYOUT[3].offset + j]! >= bones.length) fail(field, "names a joint past the bones")
    let part = at + SKELETON_VERTEX_LAYOUT[5].offset
    let slot = dv.getUint16(part, true)
    if (slot >= slots.length) fail(field, "names a slot past the slots")
    // The visibility texel (past the tint texel, the additive flag aside)
    // and component name one of the slot's attachments.
    let texel = dv.getUint16(part + 2, true) & (SKELETON_ADDITIVE_FLAG - 1)
    let component = dv.getUint16(part + 4, true)
    let attachment = (texel - 1) * 4 + component
    if (texel < 1 || component >= 4 || attachment >= slots[slot]!.attachments.length) fail(field, "names a visibility outside its slot's attachments")
    if (dv.getUint16(part + 6, true) >= pages.length) fail(field, "names a page past the pages")
  }
  let indices = new Uint16Array(buffer, payload + indexBlock.offset, indexCount)
  for (let i = 0; i < indexCount; i++) if (indices[i]! >= vertexCount) fail("indices[" + i + "]", "is past the vertices")
  return {
    pages,
    bones,
    inverseBinds,
    slots,
    skins,
    vertices,
    indices,
    order,
    clips,
    bounds: bounds as [number, number, number, number],
  }
}
