// The .sol2s container (src/skeleton-file.ts) on the bare flux binary: a
// round trip keeps every field and hands back views onto the file, and a
// malformed header, a block past the payload, a count past its limit and
// an index out of range each end in the error that names the field, never
// a crash (`sol test packages/2d`).
import { expect, test } from "flux:test"
import {
  decodeSkeleton,
  encodeSkeleton,
  MAX_ATTACHMENTS,
  MAX_BONES,
  MAX_CHANNELS,
  MAX_CLIPS,
  MAX_KEYS,
  MAX_MARKERS,
  MAX_SKELETON_PAGES,
  MAX_SKINS,
  MAX_SLOTS,
  MAX_VERTICES,
  ORDER_MARKER,
  SKELETON_VERTEX_BYTES,
} from "../src/skeleton-file.ts"
import type { SkeletonData } from "../src/skeleton-file.ts"

// The identity, column-major.
const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]

// One vertex of the layout: position, uv, frame rect, joints, weights,
// part (slot, texel, component, page).
function vertex(x: number, y: number, joint: number, slot: number): Uint8Array {
  let out = new Uint8Array(SKELETON_VERTEX_BYTES)
  let dv = new DataView(out.buffer)
  ;[x, y, 0, 0, 0, 0, 1, 1].forEach((f, i) => dv.setFloat32(i * 4, f, true))
  out[32] = joint
  dv.setFloat32(36, 1, true)
  dv.setUint16(52, slot, true)
  dv.setUint16(54, 1, true)
  return out
}

// Two bones, two slots (the second with two attachments), one quad per
// part, a clip turning the second bone and switching the second slot's
// attachment, with a draw order key.
function sample(): SkeletonData {
  let quads = [vertex(0, 0, 0, 0), vertex(8, 0, 0, 0), vertex(8, 8, 0, 0), vertex(0, 8, 0, 0), vertex(0, 8, 1, 1), vertex(8, 8, 1, 1), vertex(8, 16, 1, 1), vertex(0, 16, 1, 1)]
  let vertices = new Uint8Array(quads.length * SKELETON_VERTEX_BYTES)
  quads.forEach((q, i) => vertices.set(q, i * SKELETON_VERTEX_BYTES))
  return {
    pages: ["sheet"],
    bones: [
      { name: "root", parent: null, x: 0, y: 0, rotation: 0, scaleX: 1, scaleY: 1 },
      { name: "arm", parent: 0, x: 0, y: 8, rotation: 0.5, scaleX: 1, scaleY: -1 },
    ],
    inverseBinds: Float32Array.from([...IDENTITY, ...IDENTITY]),
    slots: [
      { name: "body", bone: 0, attachments: ["torso"], rest: 0, tint: [1, 1, 1, 1], blend: "normal" },
      { name: "hand", bone: 1, attachments: ["open", "fist"], rest: 0, tint: [1, 0.5, 0.5, 1], blend: "additive" },
    ],
    skins: [
      {
        name: "default",
        parts: [
          { slot: 0, attachment: 0, first: 0, count: 6 },
          { slot: 1, attachment: 0, first: 6, count: 6 },
          { slot: 1, attachment: 1, first: 6, count: 6 },
        ],
      },
    ],
    vertices,
    indices: Uint16Array.from([0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]),
    order: [0, 1],
    clips: [
      {
        name: "wave",
        duration: 1,
        channels: [
          { node: 1, path: "rotation", interpolation: "linear", times: Float32Array.from([0, 1]), values: Float32Array.from([0, 0, 0, 1, 0, 0, 0.7071, 0.7071]) },
          { node: 3, path: "weights", interpolation: "step", times: Float32Array.from([0, 0.5]), values: Float32Array.from([1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 0, 1]) },
        ],
        markers: [{ time: 0.5, name: ORDER_MARKER, data: [1, 0] }],
      },
    ],
    bounds: [0, 0, 8, 16],
  }
}

// A file whose JSON header is `edit` of the sample's.
function edited(edit: (header: any) => void): Uint8Array {
  let bytes = encodeSkeleton(sample())
  let dv = new DataView(bytes.buffer)
  let length = dv.getUint32(8, true)
  let padded = length + ((4 - (length % 4)) % 4)
  let header = JSON.parse(new TextDecoder().decode(bytes.subarray(12, 12 + length)))
  edit(header)
  let json = new TextEncoder().encode(JSON.stringify(header))
  let jsonPadded = json.byteLength + ((4 - (json.byteLength % 4)) % 4)
  let payload = bytes.subarray(12 + padded)
  let out = new Uint8Array(12 + jsonPadded + payload.byteLength)
  out.set(bytes.subarray(0, 12))
  new DataView(out.buffer).setUint32(8, json.byteLength, true)
  out.set(json, 12)
  out.set(payload, 12 + jsonPadded)
  return out
}

function rejects(bytes: Uint8Array, needle: string): void {
  let message = ""
  try {
    decodeSkeleton(bytes)
  } catch (e) {
    message = (e as Error).message
  }
  expect(message).toContain(needle)
}

test("a round trip keeps every field", () => {
  let data = sample()
  let back = decodeSkeleton(encodeSkeleton(data))
  expect(back.pages).toEqual(data.pages)
  expect(back.bones).toEqual(data.bones)
  expect(Array.from(back.inverseBinds)).toEqual(Array.from(data.inverseBinds))
  expect(back.slots).toEqual(data.slots)
  expect(back.skins).toEqual(data.skins)
  expect(Array.from(back.vertices)).toEqual(Array.from(data.vertices))
  expect(Array.from(back.indices)).toEqual(Array.from(data.indices))
  expect(back.order).toEqual(data.order)
  expect(back.bounds).toEqual(data.bounds)
  let clip = back.clips[0]!
  expect(clip.name).toBe("wave")
  expect(clip.channels.length).toBe(2)
  expect(Array.from(clip.channels[1]!.values)).toEqual(Array.from(data.clips[0]!.channels[1]!.values))
  expect(clip.markers).toEqual([{ time: 0.5, name: ORDER_MARKER, data: [1, 0] }])
})

test("the arrays are views onto the file", () => {
  let bytes = encodeSkeleton(sample())
  let back = decodeSkeleton(bytes)
  expect(back.vertices.buffer).toBe(bytes.buffer)
  expect(back.indices.buffer).toBe(bytes.buffer)
})

test("bytes that are not a skeleton say how to make one", () => {
  rejects(new Uint8Array(4), "too short")
  rejects(new TextEncoder().encode('{"format": "solidrt-skeleton"}'), "sol tool 2d/skeleton")
  let wrong = encodeSkeleton(sample())
  new DataView(wrong.buffer).setUint32(4, 99, true)
  rejects(wrong, "version 99")
})

test("a header that runs past the file is refused", () => {
  let bytes = encodeSkeleton(sample())
  new DataView(bytes.buffer).setUint32(8, bytes.byteLength, true)
  rejects(bytes, "runs past the file")
})

test("a malformed header names its field", () => {
  rejects(edited((h) => (h.bones = "two")), "bones must be a list")
  rejects(edited((h) => (h.bones[1].parent = 1)), "bones[1].parent must be an index below 1")
  rejects(edited((h) => (h.bones[0].x = "0")), "bones[0].x must be a finite number")
  rejects(edited((h) => (h.slots[1].bone = 5)), "slots[1].bone must be an index below 2")
  rejects(edited((h) => (h.slots[0].blend = "multiply")), "slots[0].blend must be normal or additive")
  rejects(edited((h) => (h.skins[0].parts[2].attachment = 2)), "skins[0].parts[2].attachment must be an index below 2")
  rejects(edited((h) => (h.skins[0].parts[0].count = 99)), "skins[0].parts[0].count")
  rejects(edited((h) => (h.order = [0, 7])), "order[1] must be an index below 2")
  rejects(edited((h) => (h.clips[0].channels[0].path = "skew")), "clips[0].channels[0].path")
  rejects(edited((h) => (h.clips[0].channels[0].node = 3)), "clips[0].channels[0].node is a slot")
  rejects(edited((h) => (h.clips[0].channels[1].node = 2)), "clips[0].channels[1].values must hold 5 floats per key")
  rejects(edited((h) => (h.clips[0].markers[0].data = [9])), "clips[0].markers[0].data[0] must be an index below 2")
  rejects(edited((h) => (h.bounds = [0, 0, 8])), "bounds must hold 4 numbers")
})

test("a block past the payload or off its unit is refused", () => {
  rejects(edited((h) => (h.vertices.bytes += SKELETON_VERTEX_BYTES * 100)), "vertices runs past the payload")
  rejects(edited((h) => (h.vertices.bytes -= 4)), "vertices.bytes must be a multiple of 60")
  rejects(edited((h) => (h.indices.offset += 2)), "indices.offset must be a 4-aligned offset")
  rejects(edited((h) => (h.inverseBinds.bytes = 64)), "inverseBinds must hold 16 floats per bone")
})

// A list one entry past `limit`, each entry `make(i)`.
function over<T>(limit: number, make: (i: number) => T): T[] {
  return Array.from({ length: limit + 1 }, (_, i) => make(i))
}

test("a count past its limit is refused before anything is made", () => {
  rejects(
    edited((h) => (h.bones = over(MAX_BONES, (i) => ({ name: "b" + i, parent: null, x: 0, y: 0, rotation: 0, scaleX: 1, scaleY: 1 })))),
    "bones holds " + (MAX_BONES + 1) + " entries, more than the limit " + MAX_BONES,
  )
  rejects(edited((h) => (h.slots = over(MAX_SLOTS, (i) => ({ ...h.slots[0], name: "s" + i })))), "slots holds " + (MAX_SLOTS + 1) + " entries, more than the limit " + MAX_SLOTS)
  rejects(edited((h) => (h.slots[0].attachments = over(MAX_ATTACHMENTS, (i) => "a" + i))), "slots[0].attachments holds " + (MAX_ATTACHMENTS + 1) + " entries, more than the limit " + MAX_ATTACHMENTS)
  rejects(edited((h) => (h.skins = over(MAX_SKINS, (i) => ({ name: "k" + i, parts: [] })))), "skins holds " + (MAX_SKINS + 1) + " entries, more than the limit " + MAX_SKINS)
  rejects(edited((h) => (h.clips = over(MAX_CLIPS, (i) => ({ name: "c" + i, duration: 0, channels: [] })))), "clips holds " + (MAX_CLIPS + 1) + " entries, more than the limit " + MAX_CLIPS)
  rejects(edited((h) => (h.pages = over(MAX_SKELETON_PAGES, (i) => "p" + i))), "pages holds " + (MAX_SKELETON_PAGES + 1) + " entries, more than the limit " + MAX_SKELETON_PAGES)
  rejects(edited((h) => (h.clips[0].markers = over(MAX_MARKERS, () => ({ time: 0, name: "m" })))), "clips[0].markers holds " + (MAX_MARKERS + 1) + " entries, more than the limit " + MAX_MARKERS)
  rejects(edited((h) => (h.clips[0].channels = over(MAX_CHANNELS, () => h.clips[0].channels[0]))), "clips[0].channels holds " + (MAX_CHANNELS + 1) + " entries, more than the limit " + MAX_CHANNELS)
  // The blocks: a channel's keys and the vertices.
  let data = sample()
  let keys = MAX_KEYS + 1
  data.clips[0]!.channels[0] = { node: 1, path: "position", interpolation: "step", times: new Float32Array(keys), values: new Float32Array(keys * 3) }
  rejects(encodeSkeleton(data), "clips[0].channels[0].times holds " + keys + " keys, more than the limit " + MAX_KEYS)
  data = sample()
  data.vertices = new Uint8Array((MAX_VERTICES + 1) * SKELETON_VERTEX_BYTES)
  rejects(encodeSkeleton(data), "vertices holds " + (MAX_VERTICES + 1) + " vertices, more than the limit " + MAX_VERTICES)
})

test("a slot order lists each slot once, no more than the slots", () => {
  rejects(edited((h) => (h.order = [0, 0])), "order lists a slot twice")
  rejects(edited((h) => (h.order = [0, 1, 0])), "order holds 3 entries, more than the limit 2")
  rejects(edited((h) => (h.clips[0].markers[0].data = [1, 1])), "clips[0].markers[0].data lists a slot twice")
  rejects(edited((h) => (h.clips[0].markers[0].data = [1, 0, 1])), "clips[0].markers[0].data holds 3 entries, more than the limit 2")
})

test("a name is used once per kind", () => {
  rejects(edited((h) => (h.bones[1].name = "root")), 'bones names "root" twice')
  rejects(edited((h) => (h.slots[1].name = "body")), 'slots names "body" twice')
  rejects(edited((h) => h.skins.push({ name: "default", parts: [] })), 'skins names "default" twice')
  rejects(edited((h) => h.clips.push({ ...h.clips[0] })), 'clips names "wave" twice')
})

test("binds, times and values are finite, and times ascend", () => {
  let data = sample()
  data.inverseBinds[0] = NaN
  rejects(encodeSkeleton(data), "inverseBinds[0] must be a finite number")
  data = sample()
  data.clips[0]!.channels[0]!.times[1] = NaN
  rejects(encodeSkeleton(data), "clips[0].channels[0].times[1] must be a finite number")
  data = sample()
  data.clips[0]!.channels[0]!.values[2] = Infinity
  rejects(encodeSkeleton(data), "clips[0].channels[0].values[2] must be a finite number")
  data = sample()
  data.clips[0]!.channels[0]!.times[0] = 2
  rejects(encodeSkeleton(data), "clips[0].channels[0].times[1] is before the key before it")
})

test("a vertex's floats are finite and its part word inside its slot's row", () => {
  let data = sample()
  new DataView(data.vertices.buffer).setFloat32(4, NaN, true)
  rejects(encodeSkeleton(data), "vertices[0] has a float that is not finite")
  data = sample()
  new DataView(data.vertices.buffer).setFloat32(40, Infinity, true)
  rejects(encodeSkeleton(data), "vertices[0] has a weight that is not finite")
  // Slot 0 has one attachment: the second component and the second texel
  // name none, and texel 0 is the tint.
  for (let [at, word] of [[56, 1], [54, 2], [54, 0]]) {
    data = sample()
    new DataView(data.vertices.buffer).setUint16(at!, word!, true)
    rejects(encodeSkeleton(data), "vertices[0] names a visibility outside its slot's attachments")
  }
  data = sample()
  new DataView(data.vertices.buffer).setUint16(58, 1, true)
  rejects(encodeSkeleton(data), "vertices[0] names a page past the pages")
})

test("vertices with no slot or no page to draw them are refused", () => {
  rejects(
    edited((h) => {
      h.slots = []
      h.skins[0].parts = []
      h.order = []
      h.clips = []
    }),
    "vertices has vertices but the skeleton has no slot for them",
  )
  rejects(edited((h) => (h.pages = [])), "vertices has vertices but the skeleton has no page for them")
})

test("a vertex or an index out of range is refused", () => {
  let data = sample()
  data.vertices[32] = 7
  rejects(encodeSkeleton(data), "vertices[0] names a joint past the bones")
  data = sample()
  data.indices[3] = 40
  rejects(encodeSkeleton(data), "indices[3] is past the vertices")
})
