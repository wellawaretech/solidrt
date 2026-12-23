// The build-time entry @solidrt/2d/skeleton-source (src/skeleton-source.ts)
// on parsed input: our format bakes to the expected bones, parts, weights
// and keys; a bend strip's weights go from one bone to the other across
// its blend; a trimmed region's crop lands where it sits in its box;
// curved keys and wide turns are resampled; each feature the runtime does
// not hold ends in its error, shear included, and an export of another
// tool is refused; every count a source declares is bounded. Imported through the entry's path on the bare flux binary,
// which has no gui module (`sol test packages/2d`).
import { expect, test } from "flux:test"
import { bakeSkeleton, skeletonAtlasPath, skeletonSourceKind } from "@solidrt/2d/skeleton-source"
import type { FrameTable } from "@solidrt/2d/atlas-map"
import { MAX_KEYS, MAX_MARKERS, MAX_VERTICES, ORDER_MARKER, SKELETON_VERTEX_BYTES } from "../src/skeleton-file.ts"
import { MAX_BEND_SEGMENTS, MAX_CLIP_KEYS, MAX_CLIP_SECONDS, MAX_KEY_RATE, MAX_MESH_INDICES } from "../src/skeleton-source.ts"
import type { SkeletonData } from "../src/skeleton-file.ts"
import ours from "./fixtures/skeleton/rig.skeleton.json"
import dragonBones from "./fixtures/skeleton/dragonbones_ske.json"
import table from "./fixtures/skeleton/rig.frames.json"

const ATLAS = { page: "rig", frames: table as FrameTable }
// Decimals a float read back is compared to.
const DIGITS = 4

type Read = { x: number; y: number; u: number; v: number; joints: number[]; weights: number[]; slot: number; texel: number; component: number }

function vertices(data: SkeletonData): Read[] {
  let dv = new DataView(data.vertices.buffer, data.vertices.byteOffset, data.vertices.byteLength)
  let out: Read[] = []
  for (let at = 0; at < data.vertices.byteLength; at += SKELETON_VERTEX_BYTES) {
    let f = (k: number) => dv.getFloat32(at + k * 4, true)
    let weights = [0, 1, 2, 3].map(k => dv.getFloat32(at + 36 + k * 4, true))
    out.push({
      x: f(0),
      y: f(1),
      u: f(2),
      v: f(3),
      joints: [0, 1, 2, 3].map(k => data.vertices[at + 32 + k]!).filter((_, k) => weights[k]! > 0),
      weights: weights.filter(w => w > 0),
      slot: dv.getUint16(at + 52, true),
      texel: dv.getUint16(at + 54, true),
      component: dv.getUint16(at + 56, true),
    })
  }
  return out
}

// The vertices of one skin part.
function partVertices(data: SkeletonData, skin: number, slot: number, attachment: number): Read[] {
  let part = data.skins[skin]!.parts.find(p => p.slot === slot && p.attachment === attachment)!
  let all = vertices(data)
  let used = [...new Set(Array.from(data.indices.subarray(part.first, part.first + part.count)))].sort((a, b) => a - b)
  return used.map(i => all[i]!)
}

function throws(fn: () => unknown, needle: string): void {
  let message = ""
  try {
    fn()
  } catch (e) {
    message = (e as Error).message
  }
  expect(message).toContain(needle)
}

// A deep copy of a fixture, edited.
function edited<T>(json: T, edit: (copy: any) => void): T {
  let copy = JSON.parse(JSON.stringify(json))
  edit(copy)
  return copy
}

test("a source is told by its content, and our format names its map inside the project", () => {
  expect(skeletonSourceKind(ours)).toBe("solidrt")
  expect(skeletonSourceKind(dragonBones)).toBe(null)
  expect(skeletonSourceKind({ skeleton: {} })).toBe(null)
  expect(skeletonAtlasPath(ours)).toBe("assets/rig.frames.json")
  throws(() => skeletonAtlasPath({ ...ours, atlas: "../rig.xml" }), "not a path inside the project")
  throws(() => skeletonAtlasPath({ ...ours, atlas: "/abs/rig.xml" }), "not a path inside the project")
})

test("our format bakes bones, slots, skins and rigid parts with their trims", () => {
  let data = bakeSkeleton(ours, ATLAS)
  expect(data.bones.map(b => b.name)).toEqual(["root", "arm", "forearm"])
  expect(data.bones[2]!.parent).toBe(1)
  expect(data.slots.map(s => [s.name, s.bone, s.attachments, s.rest, s.blend])).toEqual([
    ["body", 0, ["torso"], 0, "normal"],
    ["limb", 1, ["limb"], 0, "normal"],
    ["hand", 2, ["fist", "open"], 0, "additive"],
  ])
  expect(data.skins.map(s => s.name)).toEqual(["default", "small"])
  expect(data.order).toEqual([0, 1, 2])
  // The torso: an 8 px square centered on the root.
  let torso = partVertices(data, 0, 0, 0)
  expect(torso.map(v => [v.x, v.y])).toEqual([
    [-4, -4],
    [4, -4],
    [4, 4],
    [-4, 4],
  ])
  expect(torso.map(v => [v.u, v.v])).toEqual([
    [0, 0],
    [8, 0],
    [8, 8],
    [0, 8],
  ])
  // The small skin's torso is half as large.
  expect(partVertices(data, 1, 0, 0).map(v => v.x)).toEqual([-2, 2, 2, -2])
  // The hand: a 4 px crop at (1, 1) of its 6 px box, centered on the
  // forearm (y 12) plus its offset 8; its page rect the packed one.
  let fist = partVertices(data, 0, 2, 0)
  expect(fist.map(v => [v.x, v.y])).toEqual([
    [-2, 18],
    [2, 18],
    [2, 22],
    [-2, 22],
  ])
  expect(fist[0]!.u).toBe(8)
  expect(fist.every(v => v.joints[0] === 2 && v.weights[0] === 1)).toBe(true)
  // An additive slot marks its vertices; the second attachment reads the
  // second visibility of the slot's register.
  let open = partVertices(data, 0, 2, 1)
  expect(open[0]!.texel).toBe(1 | 0x8000)
  expect(open[0]!.component).toBe(1)
  expect(open[0]!.x).toBe(-4)
  // Inverse binds: the forearm's rest is (0, 12).
  expect(data.inverseBinds[2 * 16 + 13]).toBe(-12)
})

test("a bend strip's weights go from one bone to the other across its blend", () => {
  let data = bakeSkeleton(ours, ATLAS)
  let strip = partVertices(data, 0, 1, 0)
  // Four segments of a 16 px strip down from the arm (y 4): rows at 4,
  // 8, 12, 16, 20; the joint at 12, blended over 4 px around it.
  expect(strip.length).toBe(10)
  let byRow = (y: number) => strip.filter(v => v.y.toFixed(DIGITS) === y.toFixed(DIGITS))
  let forearmShare = (v: Read) => v.weights[v.joints.indexOf(2)] ?? 0
  expect(byRow(4).every(v => forearmShare(v) === 0)).toBe(true)
  expect(byRow(12).every(v => forearmShare(v).toFixed(DIGITS) === (0.5).toFixed(DIGITS))).toBe(true)
  expect(byRow(20).every(v => forearmShare(v) === 1)).toBe(true)
  expect(strip.map(v => v.x).sort((a, b) => a - b)[0]).toBe(-2)
})

test("our format's clips: bones then slot registers, curved keys resampled, order keys as markers", () => {
  let data = bakeSkeleton(ours, ATLAS, { rate: 10 })
  let clip = data.clips[0]!
  expect(clip.name).toBe("wave")
  expect(clip.duration).toBe(1)
  let rotation = clip.channels.find(c => c.node === 2 && c.path === "rotation")!
  // The curve is resampled at the rate: 11 linear keys over 1 s.
  expect(rotation.interpolation).toBe("linear")
  expect(rotation.times.length).toBe(11)
  // Eased: a quarter of the way at a quarter of the time is less than a
  // quarter of the turn.
  let angleAt = (k: number) => 2 * Math.atan2(rotation.values[k * 4 + 2]!, rotation.values[k * 4 + 3]!)
  expect(angleAt(10).toFixed(DIGITS)).toBe((1.5).toFixed(DIGITS))
  expect(angleAt(2) < 0.3).toBe(true)
  // A linear track keeps its keys.
  let position = clip.channels.find(c => c.node === 1 && c.path === "position")!
  expect(Array.from(position.times)).toEqual([0, 1])
  expect(Array.from(position.values)).toEqual([0, 4, 0, 2, 4, 0])
  // The hand slot's register: its tint, then fist and open, stepping.
  let hand = clip.channels.find(c => c.path === "weights")!
  expect(hand.node).toBe(3 + 2)
  expect(hand.interpolation).toBe("step")
  expect(Array.from(hand.values)).toEqual([1, 0.5, 0.5, 1, 1, 0, 1, 0.5, 0.5, 1, 0, 1])
  expect(clip.markers).toEqual([
    { time: 0.25, name: "step" },
    { time: 0.5, name: ORDER_MARKER, data: [2, 0, 1] },
  ])
  // The bound holds the rest pose and the clip's reach.
  expect(data.bounds[0] <= -4 && data.bounds[1] <= -4 && data.bounds[3] >= 22).toBe(true)
})

test("a wide turn between two linear keys is resampled", () => {
  let wide = edited(ours, c => (c.clips.wave.bones.forearm.rotation = [[0, 0], [1, 4]]))
  let channel = bakeSkeleton(wide, ATLAS, { rate: 10 }).clips[0]!.channels.find(c => c.path === "rotation")!
  expect(channel.times.length).toBe(11)
})

test("what the runtime does not hold ends the bake in its error", () => {
  throws(() => bakeSkeleton(dragonBones, ATLAS), "an export of another tool (DragonBones, Spine) is not read")
  throws(() => bakeSkeleton(edited(ours, c => (c.slots[0].blend = "screen")), ATLAS), "blend \"screen\" is not held")
  throws(() => bakeSkeleton(edited(ours, c => (c.bones[1].shear = 1)), ATLAS), "the key \"shear\"")
  throws(() => bakeSkeleton(edited(ours, c => (c.slots[0].parts.torso.frame = "head")), ATLAS), "the frame \"head\"")
  throws(() => bakeSkeleton({ skeleton: {} }, ATLAS), "Not a skeleton of our format")
})

test("every count a source declares is bounded before it is made", () => {
  // The rate, and a clip's length at it: a channel's resampled keys.
  throws(() => bakeSkeleton(ours, ATLAS, { rate: MAX_KEY_RATE + 1 }), "keys per second up to " + MAX_KEY_RATE)
  throws(() => bakeSkeleton(edited(ours, c => (c.clips.wave.duration = MAX_CLIP_SECONDS + 1)), ATLAS), "more than the limit " + MAX_CLIP_SECONDS + " s")
  let long = Math.ceil(MAX_KEYS / MAX_KEY_RATE) + 1
  throws(() => bakeSkeleton(edited(ours, c => (c.clips.wave.duration = long)), ATLAS, { rate: MAX_KEY_RATE }), "keys, more than the limit " + MAX_KEYS)
  // A clip's keys over all its channels: bones whose curved turns are
  // each resampled to just under the channel limit.
  let seconds = Math.floor(MAX_KEYS / MAX_KEY_RATE) - 1
  let bones = Math.ceil(MAX_CLIP_KEYS / (seconds * MAX_KEY_RATE)) + 1
  let many = edited(ours, c => {
    c.clips.wave = { duration: seconds, bones: {} }
    for (let i = 0; i < bones; i++) {
      c.bones.push({ name: "extra" + i, parent: "root" })
      c.clips.wave.bones["extra" + i] = { rotation: [[0, 0, [0.25, 0, 0.75, 1]], [seconds, 1]] }
    }
  })
  throws(() => bakeSkeleton(many, ATLAS, { rate: MAX_KEY_RATE }), "keys over its channels, more than the limit " + MAX_CLIP_KEYS)
  // A clip's markers.
  let markers = Array.from({ length: MAX_MARKERS + 1 }, () => ({ time: 0, name: "m" }))
  throws(() => bakeSkeleton(edited(ours, c => (c.clips.wave.markers = markers)), ATLAS), "markers and order keys, more than the limit " + MAX_MARKERS)
  // A bend's rows, and a mesh's points and indices.
  throws(() => bakeSkeleton(edited(ours, c => (c.slots[1].parts.limb.bend.segments = MAX_BEND_SEGMENTS + 1)), ATLAS), "a whole number from 1 to " + MAX_BEND_SEGMENTS)
  let points = new Array((MAX_VERTICES + 1) * 2).fill(0)
  throws(() => bakeSkeleton(edited(ours, c => (c.slots[0].parts.torso = { frame: "torso", vertices: points, uvs: points, triangles: [0, 1, 2] })), ATLAS), `"vertices" holds ${MAX_VERTICES + 1} points, more than the limit ${MAX_VERTICES}`)
  let triangles = new Array(MAX_MESH_INDICES + 3).fill(0)
  throws(() => bakeSkeleton(edited(ours, c => (c.slots[0].parts.torso = { frame: "torso", vertices: [0, 0, 1, 0, 1, 1], uvs: [0, 0, 1, 0, 1, 1], triangles })), ATLAS), `"triangles" holds ${MAX_MESH_INDICES + 3} indices, more than the limit ${MAX_MESH_INDICES}`)
})
