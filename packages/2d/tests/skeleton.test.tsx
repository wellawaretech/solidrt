// Skeletons in a running sprite layer (src/skeleton.ts): a skeleton of
// rigid parts draws the picture its parts draw as sprites under groups,
// a bone write and a playing clip show in the frame they land in, a bend
// part stays whole at a right angle, it takes one place in the layer's
// order under orderBy "y" and keeps it while a native transition moves it,
// a skeleton outside the view is not drawn, slots, skins and draw order
// keys show, mirrored and sheared groups draw as their sprites do, two
// views draw it, a tap reaches its group, and destroy returns the GPU
// inventory to where it started. GPU state throughout: an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { file } from "flux:fs"
import * as spatial from "flux:spatial"
import type { NodeId } from "flux:spatial"
import { createSignal, Show } from "@solidrt/core"
import type { Clip, DecodedImage } from "@solidrt/core"
import { readTexture } from "@solidrt/core/gpu"
import type { TextureId } from "@solidrt/core/gpu"
import { addGroup, addSkeleton, addSprite, createAtlas, createMixer, createRecordLayer, createSpriteLayer, decodeSkeleton, destroy, encodeSkeleton, Group, loadSkeleton, setGroup, setSkeleton, setSlot, setTransition, Skeleton, SpriteLayer, unlit } from "../src/index.ts"
import type { Atlas, SkeletonData, SkeletonHandle, SpriteGroup, SpriteLayerHandle, ViewHandle } from "../src/index.ts"
import rigBytes from "../examples/skeleton-rig.sol2s" with { type: "binary" }
import { MAX_SKELETON_FILE_BYTES, ORDER_MARKER, SKELETON_VERTEX_BYTES } from "../src/skeleton-file.ts"
import { SKINNED_ATTRIBUTE_COUNT } from "../src/glsl.ts"
import { bakeSkeleton } from "../src/skeleton-source.ts"
import type { SkeletonPart } from "../src/skeleton-file.ts"

const SIZE = 64
const MID = SIZE / 2
// The atlas: one opaque white texel, tinted per slot.
const ATLAS: DecodedImage = { width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }
const RED: [number, number, number, number] = [1, 0, 0, 1]
const GREEN: [number, number, number, number] = [0, 1, 0, 1]
const BLUE: [number, number, number, number] = [0, 0, 1, 1]
const WHITE: [number, number, number, number] = [1, 1, 1, 1]
// Read-back pixels two pictures of the same shapes may differ by: a turned
// edge passing within float rounding of a pixel center rasterizes either
// way.
const EDGE_PIXELS = 6
// 8-bit rounding slack on a read-back channel.
const CHANNEL_SLACK = 2
// The identity, column-major.
const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
// The body square's half size and the hand's, skeleton pixels; the arm
// bone's rest offset below the root.
const BODY = 4
const HAND = 2
const ARM_Y = 8

/** One skeleton vertex: position, uv, frame rect, up to two joints with
 * their weights, and the part word (slot row, visibility texel and
 * component, page). */
type Vertex = { x: number; y: number; u: number; v: number; joints: number[]; weights: number[]; slot: number; attachment: number; additive?: boolean }

function encodeVertices(list: Vertex[]): Uint8Array {
  let out = new Uint8Array(list.length * SKELETON_VERTEX_BYTES)
  let dv = new DataView(out.buffer)
  list.forEach((v, i) => {
    let at = i * SKELETON_VERTEX_BYTES
    ;[v.x, v.y, v.u, v.v, 0, 0, 1, 1].forEach((f, k) => dv.setFloat32(at + k * 4, f, true))
    v.joints.forEach((j, k) => (out[at + 32 + k] = j))
    v.weights.forEach((w, k) => dv.setFloat32(at + 36 + k * 4, w, true))
    let texel = 1 + Math.floor(v.attachment / 4)
    dv.setUint16(at + 52, v.slot, true)
    dv.setUint16(at + 54, texel | (v.additive ? 0x8000 : 0), true)
    dv.setUint16(at + 56, v.attachment % 4, true)
    dv.setUint16(at + 58, 0, true)
  })
  return out
}

/** A rigid quad from (x0, y0) to (x1, y1) on one joint. */
function quad(x0: number, y0: number, x1: number, y1: number, joint: number, slot: number, attachment = 0): Vertex[] {
  let v = (x: number, y: number, u: number, t: number): Vertex => ({ x, y, u, v: t, joints: [joint], weights: [1], slot, attachment })
  return [v(x0, y0, 0, 0), v(x1, y0, 1, 0), v(x1, y1, 1, 1), v(x0, y1, 0, 1)]
}

// The index ranges of `quads` quads in order, as parts.
function quadParts(list: { slot: number; attachment: number }[]): { parts: SkeletonPart[]; indices: number[] } {
  let indices: number[] = []
  let parts = list.map((p, k) => {
    let first = indices.length
    let base = k * 4
    indices.push(base, base + 1, base + 2, base, base + 2, base + 3)
    return { slot: p.slot, attachment: p.attachment, first, count: 6 }
  })
  return { parts, indices }
}

/** A two-bone character: a body square on the root, a hand square on the
 * arm bone below it; the hand slot has two attachments (green, then the
 * same square blue through a second slot tint is not needed: the second
 * attachment is the hand drawn twice as large). Skins "default" and
 * "small" (the body half as large). */
function character(clips: Clip[] = []): SkeletonData {
  let vertices = [
    ...quad(-BODY, -BODY, BODY, BODY, 0, 0),
    ...quad(-HAND, ARM_Y - HAND, HAND, ARM_Y + HAND, 1, 1, 0),
    ...quad(-2 * HAND, ARM_Y - 2 * HAND, 2 * HAND, ARM_Y + 2 * HAND, 1, 1, 1),
    ...quad(-BODY / 2, -BODY / 2, BODY / 2, BODY / 2, 0, 0),
  ]
  let { parts, indices } = quadParts([
    { slot: 0, attachment: 0 },
    { slot: 1, attachment: 0 },
    { slot: 1, attachment: 1 },
    { slot: 0, attachment: 0 },
  ])
  return {
    pages: ["sheet"],
    bones: [
      { name: "root", parent: null, x: 0, y: 0, rotation: 0, scaleX: 1, scaleY: 1 },
      { name: "arm", parent: 0, x: 0, y: ARM_Y, rotation: 0, scaleX: 1, scaleY: 1 },
    ],
    inverseBinds: Float32Array.from([...IDENTITY, ...IDENTITY.map((v, i) => (i === 13 ? -ARM_Y : v))]),
    slots: [
      { name: "body", bone: 0, attachments: ["torso"], rest: 0, tint: RED, blend: "normal" },
      { name: "hand", bone: 1, attachments: ["fist", "palm"], rest: 0, tint: GREEN, blend: "normal" },
    ],
    skins: [
      { name: "default", parts: [parts[0]!, parts[1]!, parts[2]!] },
      { name: "small", parts: [parts[3]!, parts[1]!, parts[2]!] },
    ],
    vertices: encodeVertices(vertices),
    indices: Uint16Array.from(indices),
    order: [0, 1],
    clips,
    bounds: [-BODY, -BODY, BODY, ARM_Y + 2 * HAND],
  }
}

/** The character's parts as sprites under groups, as the skeleton places
 * them. */
function asSprites(layer: SpriteLayerHandle, x: number, y: number, parent: SpriteGroup | null = null, rotation = 0): { root: SpriteGroup; arm: SpriteGroup } {
  let root = addGroup(layer, { x, y, parent, rotation })
  let arm = addGroup(layer, { y: ARM_Y, parent: root })
  addSprite(layer, { w: 2 * BODY, h: 2 * BODY, tint: RED, parent: root })
  addSprite(layer, { w: 2 * HAND, h: 2 * HAND, tint: GREEN, parent: arm })
  return { root, arm }
}

/** The count of pixels two pictures differ in, and of painted ones in
 * the first. */
function diff(a: TextureId, b: TextureId): { differ: number; painted: number } {
  let pa = readTexture(a)
  let pb = readTexture(b)
  let differ = 0
  let painted = 0
  for (let i = 0; i < pa.data.length; i += 4) {
    if (pa.data[i + 3]! > 0) painted++
    for (let c = 0; c < 4; c++) {
      if (Math.abs(pa.data[i + c]! - pb.data[i + c]!) > CHANNEL_SLACK) {
        differ++
        break
      }
    }
  }
  return { differ, painted }
}

function pixel(texture: TextureId, x: number, y: number): number[] {
  let p = readTexture(texture)
  let i = (Math.floor(y) * p.width + Math.floor(x)) * 4
  return [p.data[i]!, p.data[i + 1]!, p.data[i + 2]!, p.data[i + 3]!]
}

function expectColor(actual: number[], color: [number, number, number, number]): void {
  let want = color.map(c => Math.round(c * 255))
  for (let c = 0; c < 4; c++) {
    if (Math.abs(actual[c]! - want[c]!) > CHANNEL_SLACK) throw new Error(`pixel ${JSON.stringify(actual)}, expected ${JSON.stringify(want)}`)
  }
}

type Scene = { layer: SpriteLayerHandle; atlas: Atlas; texture: TextureId }

async function scene(app: TestApp, opts: Parameters<typeof createSpriteLayer>[1] = {}, build?: (s: Scene) => void): Promise<Scene> {
  let built!: Scene
  await app.mount(() => {
    let atlas = createAtlas(ATLAS, { label: "skeleton-atlas" })
    let layer = createSpriteLayer([atlas], { capacity: 8, label: "skeleton-layer", ...opts })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "skeleton-view" })
    built = { layer, atlas, texture: view.texture }
    build?.(built)
    return <texture src={view.texture} width={SIZE} height={SIZE} />
  })
  await app.settle()
  return built
}

test("a skeleton of rigid parts draws what its parts draw as sprites under groups", async app => {
  let sprites!: { root: SpriteGroup; arm: SpriteGroup }
  let other!: TextureId
  let s = await scene(app, {}, s => {
    let layer2 = createSpriteLayer([s.atlas], { capacity: 8, label: "skeleton-sprites" })
    other = layer2.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "skeleton-sprites-view" }).texture
    sprites = asSprites(layer2, MID, MID - 4)
  })
  let skeleton = addSkeleton(s.layer, character(), { pages: [s.atlas], x: MID, y: MID - 4 })
  await app.settle()
  let same = diff(s.texture, other)
  expect(same.painted).toBeGreaterThan(40)
  expect(same.differ).toBeLessThanOrEqual(EDGE_PIXELS)
  // A bone write shows in the frame it lands in, as the group write does.
  setGroup(skeleton.bones.arm!, { rotation: Math.PI / 4 })
  setGroup(sprites.arm, { rotation: Math.PI / 4 })
  await app.frame()
  let turned = diff(s.texture, other)
  expect(turned.differ).toBeLessThanOrEqual(EDGE_PIXELS)
  expectColor(pixel(s.texture, MID, MID - 4), RED)
})

test("a playing clip poses the bones with no frame subscription", async app => {
  let turn: Clip = {
    name: "turn",
    duration: 1,
    channels: [{ node: 1, path: "position", interpolation: "linear", times: Float32Array.from([0, 1]), values: Float32Array.from([10, ARM_Y, 0, 10, ARM_Y, 0]) }],
  }
  let s = await scene(app)
  let skeleton = addSkeleton(s.layer, character([turn]), { pages: [s.atlas], x: MID, y: MID - 4 })
  let mixer = createMixer(skeleton)
  mixer.play("turn")
  await app.frame()
  await app.frame()
  // The hand moved 10 px right of the body.
  expectColor(pixel(s.texture, MID + 10, MID - 4 + ARM_Y), GREEN)
  expectColor(pixel(s.texture, MID, MID - 4 + ARM_Y + HAND + 1), [0, 0, 0, 0])
  // What keeps the frames coming is the core's player alone: no onFrame
  // and no requestAnimationFrame.
  let demand = await app.settle({ maxMs: DEMAND_PROBE_MS }).then(
    () => "",
    (e: Error) => e.message,
  )
  expect(demand).toContain("demanded by an animation player")
  expect(demand.includes("onFrame") || demand.includes("requestAnimationFrame")).toBe(false)
  mixer.dispose()
})

test("slots, skins and a draw order key show", async app => {
  let swap: Clip = {
    name: "swap",
    duration: 1,
    channels: [{ node: 3, path: "weights", interpolation: "step", times: Float32Array.from([0]), values: Float32Array.from([0, 0, 1, 1, 0, 1]) }],
    markers: [{ time: 0, name: ORDER_MARKER, data: [1, 0] }],
  }
  let s = await scene(app)
  let skeleton = addSkeleton(s.layer, character([swap]), { pages: [s.atlas], x: MID, y: MID - 4 })
  await app.settle()
  // The large hand (palm) shows in place of the fist: its rows below the
  // fist's.
  setSlot(skeleton, "hand", { attachment: "palm" })
  await app.settle()
  expectColor(pixel(s.texture, MID, MID - 4 + ARM_Y + 2 * HAND - 1), GREEN)
  setSlot(skeleton, "hand", { attachment: null })
  await app.settle()
  expectColor(pixel(s.texture, MID, MID - 4 + ARM_Y + 2 * HAND - 1), [0, 0, 0, 0])
  // A skin: the small body leaves its corner clear.
  setSlot(skeleton, "hand", { attachment: "fist" })
  setSkeleton(skeleton, { skin: "small" })
  await app.settle()
  expectColor(pixel(s.texture, MID - BODY + 1, MID - 4 - BODY + 1), [0, 0, 0, 0])
  setSkeleton(skeleton, { skin: "default" })
  // A clip shows the palm in blue and keys the hand under the body: the
  // arm moved up into the body shows the body over it.
  setGroup(skeleton.bones.arm!, { y: ARM_Y - 2 * HAND })
  await app.settle()
  let overlap = [MID, MID - 4 + BODY - 1] as const
  expectColor(pixel(s.texture, ...overlap), GREEN)
  let mixer = createMixer(skeleton)
  mixer.play("swap")
  await app.frame()
  await app.frame()
  expectColor(pixel(s.texture, MID, MID - 4 + ARM_Y - HAND), BLUE)
  expectColor(pixel(s.texture, ...overlap), RED)
  mixer.dispose()
})

test("under orderBy y a skeleton draws between two sprites and changes place as it moves", async app => {
  let s = await scene(app, { orderBy: "y" })
  // A white sprite above (y less) and one below the skeleton's origin,
  // each overlapping the body.
  addSprite(s.layer, { x: MID, y: MID - 6, w: 6, h: 6, tint: WHITE })
  addSprite(s.layer, { x: MID, y: MID + 6, w: 6, h: 6, tint: BLUE })
  let skeleton = addSkeleton(s.layer, character(), { pages: [s.atlas], x: MID, y: MID })
  await app.settle()
  // Over the first, under the second.
  expectColor(pixel(s.texture, MID, MID - 3.5), RED)
  expectColor(pixel(s.texture, MID, MID + 3.5), BLUE)
  // A native transition carries it below the second sprite: it draws
  // over both, with no frame subscription.
  setTransition(skeleton.group, { position: { duration: 1 } })
  setSkeleton(skeleton, { y: MID + 8 })
  await app.settle()
  expectColor(pixel(s.texture, MID, MID + 5), RED)
})

test("a skeleton outside the view draws nothing and destroy returns the inventory", async app => {
  let s = await scene(app)
  let before = app.gpu()
  let skeleton = addSkeleton(s.layer, character(), { pages: [s.atlas], x: -200, y: -200 })
  await app.settle()
  let painted = diff(s.texture, s.texture).painted
  expect(painted).toBe(0)
  setSkeleton(skeleton, { x: MID, y: MID })
  await app.settle()
  expect(diff(s.texture, s.texture).painted).toBeGreaterThan(40)
  destroy(skeleton)
  await app.settle()
  expect(diff(s.texture, s.texture).painted).toBe(0)
  let after = app.gpu()
  expect((after.textures as unknown[]).length).toBe((before.textures as unknown[]).length)
  expect((after.buffers as unknown[]).length).toBe((before.buffers as unknown[]).length)
})

test("a mirrored and a sheared skeleton draw as their parts do as sprites", async app => {
  let scales: [number, number][] = [[-1, 1], [2, 1]]
  let pairs: { layer: SpriteLayerHandle; skeleton: TextureId; sprites: TextureId }[] = []
  let s = await scene(app, {}, s => {
    for (let scale of scales) {
      let layer = createSpriteLayer([s.atlas], { capacity: 8, label: "skeleton-pair" })
      let layer2 = createSpriteLayer([s.atlas], { capacity: 8, label: "skeleton-pair-sprites" })
      let view = (l: SpriteLayerHandle) => l.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "skeleton-pair-view" }).texture
      asSprites(layer2, 0, 0, addGroup(layer2, { x: MID, y: MID - 8, scale }), Math.PI / 4)
      pairs.push({ layer, skeleton: view(layer), sprites: view(layer2) })
    }
  })
  let skeletons = pairs.map((p, i) => addSkeleton(p.layer, character(), { pages: [s.atlas], parent: addGroup(p.layer, { x: MID, y: MID - 8, scale: scales[i] }), rotation: Math.PI / 4 }))
  await app.settle()
  for (let p of pairs) {
    let d = diff(p.skeleton, p.sprites)
    expect(d.painted).toBeGreaterThan(40)
    expect(d.differ).toBeLessThanOrEqual(EDGE_PIXELS)
  }
  // A bone at scale 0 collapses its part; the rest draws and nothing
  // throws.
  setGroup(skeletons[1]!.bones.arm!, { scale: [0, 1] })
  await app.settle()
  expect(diff(pairs[1]!.skeleton, pairs[1]!.skeleton).painted).toBeGreaterThan(40)
})

test("a skeleton draws in every view and is picked as its group's", async app => {
  let second!: TextureId
  let s = await scene(app, {}, s => {
    second = s.layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], camera: { x: MID / 2 }, label: "skeleton-second" }).texture
  })
  let skeleton = addSkeleton(s.layer, character(), { pages: [s.atlas], x: MID, y: MID - 4 })
  let third = s.layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "skeleton-third" }).texture
  await app.settle()
  expect(diff(second, second).painted).toBeGreaterThan(40)
  expect(diff(s.texture, third).differ).toBe(0)
  let hit = s.layer.pick(MID, MID - 4)[0]
  expect(hit?._parent).toBe(skeleton.group)
  expect(s.layer.pick(MID + 20, MID - 4).length).toBe(0)
})

// The bend case's bound: the strip down from the joint and the half
// that turns right from it.
const BEND_BOUNDS: [number, number, number, number] = [-4, 0, 16, 24]

test("a bend part stays whole when its joint turns a right angle", async app => {
  // A 4 x 24 strip down from the upper bone, the joint 12 px down, the
  // weights blending over 6 px around it. The frame reads past the 1 px
  // white atlas, whose edge texel the clamp keeps.
  let source = {
    format: "solidrt-skeleton",
    atlas: "assets/white.frames.json",
    bones: [{ name: "upper" }, { name: "lower", parent: "upper", y: 12 }],
    slots: [{ name: "limb", bone: "upper", parts: { limb: { frame: "white", bend: { from: "upper", to: "lower", segments: 8, blend: 0.5 } } } }],
  }
  let data = bakeSkeleton(source, { page: "white", frames: { white: { x: 0, y: 0, w: 4, h: 24 } } })
  let s = await scene(app)
  // The baked bound is the rest pose's (the data has no clip): a turn the
  // code makes is a pose outside it, so the skeleton takes a bound that
  // holds the turn (a pose outside the bound leaves stale pixels).
  let skeleton = addSkeleton(s.layer, data, { pages: [s.atlas], x: MID, y: MID - 12, bounds: BEND_BOUNDS })
  await app.settle()
  let straight = diff(s.texture, s.texture).painted
  expect(straight).toBe(4 * 24)
  // Turned a right angle: the lower half runs right from the joint, and
  // the corner between the halves is covered - no gap, no seam.
  setGroup(skeleton.bones.lower!, { rotation: -Math.PI / 2 })
  await app.settle()
  expectColor(pixel(s.texture, MID, MID - 4), WHITE)
  expectColor(pixel(s.texture, MID + 8, MID), WHITE)
  expectColor(pixel(s.texture, MID + 1, MID - 1), WHITE)
  expect(diff(s.texture, s.texture).painted).toBeGreaterThan(straight * 0.8)
})

test("a crossfade between clips with other attachments shows one part, never two or none past the midpoint", async app => {
  let fist: Clip = { name: "fist", duration: 1, channels: [{ node: 3, path: "weights", interpolation: "step", times: Float32Array.from([0]), values: Float32Array.from([0, 1, 0, 1, 1, 0]) }] }
  let palm: Clip = { name: "palm", duration: 1, channels: [{ node: 3, path: "weights", interpolation: "step", times: Float32Array.from([0]), values: Float32Array.from([0, 0, 1, 1, 0, 1]) }] }
  let s = await scene(app)
  let skeleton = addSkeleton(s.layer, character([fist, palm]), { pages: [s.atlas], x: MID, y: MID - 4 })
  let mixer = createMixer(skeleton)
  mixer.play("fist")
  await app.frame()
  mixer.play("palm", { fadeMs: 400 })
  // Past the midpoint the palm alone shows (its outer rows), the fist's
  // colour gone.
  for (let i = 0; i < 20; i++) await app.frame()
  let outer = pixel(s.texture, MID, MID - 4 + ARM_Y + 2 * HAND - 1)
  expect(outer[3]).toBe(255)
  expect(outer[1]! < 64 && outer[2]! > 128).toBe(true)
  mixer.dispose()
})

// App time a settle runs to read what demands the frames, ms.
const DEMAND_PROBE_MS = 100

test("<Skeleton> under a <Group> follows its props, hands its ref, takes a tap and goes with the group", async app => {
  let handle: SkeletonHandle | null = null
  let view!: ViewHandle
  let [x, setX] = createSignal(MID)
  let [shown, setShown] = createSignal(true)
  let taps = 0
  let data = character()
  await app.mount(() => {
    let atlas = createAtlas(ATLAS, { label: "skeleton-atlas" })
    return (
      <SpriteLayer atlases={[atlas]} width={SIZE} height={SIZE} clearColor={[0, 0, 0, 0]} label="skeleton-components" viewRef={v => (view = v)}>
        <Show when={shown()}>
          <Group y={-4}>
            <Skeleton data={data} pages={[atlas]} x={x()} y={MID} ref={sk => (handle = sk)} onTap={() => taps++} />
          </Group>
        </Show>
      </SpriteLayer>
    )
  })
  await app.settle()
  expect(handle).not.toBe(null)
  expectColor(pixel(view.texture, MID, MID - 4), RED)
  expect(held(app)).toEqual({ textures: 2, buffers: 2 })
  // A prop write moves it.
  setX(MID - 16)
  await app.settle()
  expectColor(pixel(view.texture, MID - 16, MID - 4), RED)
  expectColor(pixel(view.texture, MID, MID - 4), [0, 0, 0, 0])
  // A tap on a part reaches the skeleton's group.
  await app.tap({ x: MID - 16, y: MID - 4 })
  expect(taps).toBe(1)
  await app.tap({ x: MID + 16, y: MID - 4 })
  expect(taps).toBe(1)
  // The group's cleanup takes the skeleton with it.
  let nodes = heldNodes(handle!)
  setShown(false)
  await app.settle()
  expect(diff(view.texture, view.texture).painted).toBe(0)
  expect(held(app)).toEqual({ textures: 0, buffers: 0 })
  expect(nodes.filter(alive)).toEqual([])
})

test("a culled skeleton leaves its record out of the layer's list, read off the GPU inventory", async app => {
  let s = await scene(app, { cull: { cellSize: SIZE / 2 } })
  let skeleton = addSkeleton(s.layer, character(), { pages: [s.atlas], x: MID, y: MID - 4 })
  await app.settle()
  // The layer's draw list: the place sprite is its one record, and the
  // stand-in draws at it.
  let list = () => {
    let target = (app.gpu({ label: "skeleton-view" }).pipelines as { kind: string; label?: string; draws: { list?: { population: number; visible: number }; label?: string }[] }[]).find(p => p.kind === "draws" && p.label === "skeleton-view")!
    expect(target.draws.some(d => d.label === CHARACTER_LABEL)).toBe(true)
    return target.draws.find(d => d.list !== undefined)!.list!
  }
  expect(list()).toMatchObject({ population: 1, visible: 1 })
  setSkeleton(skeleton, { x: -SIZE * 4 })
  await app.settle()
  expect(list()).toMatchObject({ population: 1, visible: 0 })
  expect(diff(s.texture, s.texture).painted).toBe(0)
  setSkeleton(skeleton, { x: MID })
  await app.settle()
  expect(list()).toMatchObject({ population: 1, visible: 1 })
})

test("renderOrder places a skeleton among the sprites as a sprite's does", async app => {
  let s = await scene(app, { orderBy: "renderOrder" })
  // A white sprite over the body, keyed 1: the skeleton keyed 0 draws
  // under it, keyed 2 over it.
  addSprite(s.layer, { x: MID, y: MID - 4, w: 4, h: 4, tint: WHITE, renderOrder: 1 })
  let skeleton = addSkeleton(s.layer, character(), { pages: [s.atlas], x: MID, y: MID - 4, renderOrder: 0 })
  await app.settle()
  expectColor(pixel(s.texture, MID, MID - 4), WHITE)
  setSkeleton(skeleton, { renderOrder: 2 })
  await app.settle()
  expectColor(pixel(s.texture, MID, MID - 4), RED)
})

test("a tool-baked .sol2s draws from its file as from its bytes", async app => {
  let path = "rig.sol2s"
  let twinTexture!: TextureId
  let s = await scene(app, {}, s => {
    let twin = createSpriteLayer([s.atlas], { capacity: 8, label: "skeleton-twin" })
    let view = twin.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "skeleton-twin-view" })
    addSkeleton(twin, decodeSkeleton(rigBytes), { pages: [s.atlas], x: MID, y: MID })
    twinTexture = view.texture
  })
  await file(path).write(rigBytes)
  try {
    let data = await loadSkeleton(path)
    addSkeleton(s.layer, data, { pages: [s.atlas], x: MID, y: MID })
    await app.settle()
    let d = diff(s.texture, twinTexture)
    expect(d.painted).toBeGreaterThan(40)
    expect(d.differ).toBe(0)
  } finally {
    await file(path).remove()
  }
})

// The vertex attribute locations GLES 3.0 guarantees.
const GLES_VERTEX_ATTRIBUTES = 16

function throwsWith(fn: () => unknown): string {
  try {
    fn()
  } catch (e) {
    return (e as Error).message
  }
  return ""
}

test("the skinned stage's attributes, read off the GPU inventory, and what addSkeleton refuses", async app => {
  let s = await scene(app)
  addSkeleton(s.layer, character(), { pages: [s.atlas], x: MID, y: MID - 4 })
  await app.settle()
  let pipelines = app.gpu().renderPipelines as { label?: string; buffers: { attributes: unknown[] }[] }[]
  let attributes = (label: string) => pipelines.find(p => p.label === label)!.buffers.reduce((n, b) => n + b.attributes.length, 0)
  expect(attributes("unlit-" + CHARACTER_LABEL + "-skinned")).toBe(SKINNED_ATTRIBUTE_COUNT)
  // The layer's own sprite pipeline reads no fewer: a material the layer
  // takes leaves the skinned stage within the 16 too, and one forwarding
  // past them is refused when the layer is made.
  expect(attributes("unlit-skeleton-layer")).toBeGreaterThanOrEqual(SKINNED_ATTRIBUTE_COUNT)
  let extra = GLES_VERTEX_ATTRIBUTES - SKINNED_ATTRIBUTE_COUNT + 1
  let wide = unlit({ instanceBuffers: [{ attributes: Array.from({ length: extra }, (_, i) => ({ name: "iExtra" + i, format: "float32" as const })) }], instanceStyle: new Array(extra).fill(0), label: "skeleton-wide" })
  expect(throwsWith(() => createSpriteLayer([s.atlas], { capacity: 4, material: wide, label: "skeleton-wide" }))).toContain(`exceed this device's limit (${GLES_VERTEX_ATTRIBUTES})`)
  // A record layer, and pages that are not one atlas per page of the
  // layer's.
  let records = createRecordLayer([s.atlas], { capacity: 4, label: "skeleton-records" })
  expect(throwsWith(() => addSkeleton(records, character(), { pages: [s.atlas] }))).toContain("a record layer has no nodes")
  expect(throwsWith(() => addSkeleton(s.layer, character(), { pages: [] }))).toContain("pages must hold one atlas per page of the data (sheet), got 0")
  let stranger = createAtlas(ATLAS, { label: "skeleton-stranger" })
  expect(throwsWith(() => addSkeleton(s.layer, character(), { pages: [stranger] }))).toContain("pages[0] (page 'sheet') is not one of the layer's atlases")
  records.dispose()
})

// The label every resource of a skeleton of `character()` carries.
const CHARACTER_LABEL = "root-skeleton"
// The exit a teardown case declares: the group drops EXIT_DROP pixels
// over EXIT_MS.
const EXIT_MS = 200
const EXIT_DROP = 8

/** Every node a skeleton holds in the arena: its group, its bones, its
 * slot nodes and its place sprite. */
function heldNodes(skeleton: SkeletonHandle): NodeId[] {
  return [skeleton.group.node, ...skeleton._boneList.map(b => b.node), ...skeleton._slotNodes, skeleton._place.node!]
}

/** Whether the arena still holds `node`: describeNode throws on a freed
 * one. */
function alive(node: NodeId): boolean {
  try {
    spatial.describeNode(node)
    return true
  } catch {
    return false
  }
}

/** What the inventory holds under the skeleton's labels (its resources
 * are labelled CHARACTER_LABEL and a suffix). */
function held(app: TestApp): { textures: number; buffers: number } {
  let inv = app.gpu()
  let mine = (list: unknown) => (list as { label?: string }[]).filter(r => r.label?.startsWith(CHARACTER_LABEL) === true).length
  return { textures: mine(inv.textures), buffers: mine(inv.buffers) }
}

const SPIN: Clip = { name: "spin", duration: 1, channels: [{ node: 1, path: "rotation", interpolation: "linear", times: Float32Array.from([0, 1]), values: Float32Array.from([0, 0, 0, 1, 0, 0, 0.7071, 0.7071]) }] }

// Every path that ends a skeleton's group, each plain, snapped and with
// an exit declared on the group it ends: the stand-in, both textures, the
// index and vertex buffers, the arena nodes and the core clips go, once,
// with no throw. With an exit, the parts vanish at once, as a plain
// group's children that declare no exit of their own do.
type Teardown = "skeleton" | "group" | "ancestor" | "layer"
for (let path of ["skeleton", "group", "ancestor", "layer"] as Teardown[]) {
  for (let mode of ["plain", "snap", "exit"] as const) {
    test(`destroy of the ${path}, ${mode}, frees everything the skeleton holds once`, async app => {
      let s = await scene(app)
      let ancestor = addGroup(s.layer, { x: MID, y: MID - 4 })
      let skeleton = addSkeleton(s.layer, character([SPIN]), { pages: [s.atlas], parent: ancestor })
      let mixer = createMixer(skeleton)
      mixer.play("spin")
      await app.frame()
      await app.frame()
      expect(SPIN._core).not.toBe(undefined)
      expect(held(app)).toEqual({ textures: 2, buffers: 2 })
      let nodes = heldNodes(skeleton)
      expect(nodes.every(alive)).toBe(true)
      let ends = path === "ancestor" || path === "layer" ? ancestor : skeleton.group
      if (mode === "exit") setTransition(ends, { position: { duration: EXIT_MS, exit: [MID, MID - 4 + EXIT_DROP] } })
      let opts = mode === "snap" ? { snap: true } : undefined
      if (path === "skeleton") destroy(skeleton, opts)
      else if (path === "group") destroy(skeleton.group, opts)
      else if (path === "ancestor") destroy(ancestor, opts)
      else s.layer.dispose()
      // Nothing of the skeleton draws from the next frame on.
      await app.frame()
      if (path !== "layer") expect(diff(s.texture, s.texture).painted).toBe(0)
      await app.settle()
      expect(held(app)).toEqual({ textures: 0, buffers: 0 })
      expect(nodes.filter(alive)).toEqual([])
      expect(SPIN._core).toBe(undefined)
      expect(skeleton.layer).toBe(null)
      // A second teardown is a no-op.
      destroy(skeleton)
      mixer.dispose()
    })
  }
}

test("a view removed while its skeleton lives leaves nothing behind, and destroy then empties the stand-in registry", async app => {
  let s = await scene(app)
  let standIns = () => app.gpu().standIns as number
  let base = standIns()
  let skeleton = addSkeleton(s.layer, character([SPIN]), { pages: [s.atlas], x: MID, y: MID - 4 })
  let second = s.layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "skeleton-second" })
  await app.settle()
  // One stand-in per view.
  expect(standIns()).toBe(base + 2)
  second.dispose()
  await app.settle()
  expect(standIns()).toBe(base + 1)
  expect(diff(s.texture, s.texture).painted).toBeGreaterThan(40)
  destroy(skeleton)
  await app.settle()
  // The registry is back where it was (the content notes' fast path when
  // it is empty), and nothing of the skeleton or the dead view is left.
  expect(standIns()).toBe(base)
  expect(held(app)).toEqual({ textures: 0, buffers: 0 })
  expect((app.gpu({ label: "skeleton-second" }).textures as unknown[]).length).toBe(0)
})

test("two skeletons on one data share the vertex buffer until the last goes", async app => {
  let s = await scene(app)
  let data = character([SPIN])
  let first = addSkeleton(s.layer, data, { pages: [s.atlas], x: MID - 12, y: MID })
  let second = addSkeleton(s.layer, data, { pages: [s.atlas], x: MID + 12, y: MID })
  let mixers = [first, second].map(sk => createMixer(sk))
  for (let m of mixers) m.play("spin")
  await app.frame()
  // Each its own palette, slot texture and index buffer; one vertex
  // buffer.
  expect(held(app)).toEqual({ textures: 4, buffers: 3 })
  destroy(first)
  await app.frame()
  expect(held(app)).toEqual({ textures: 2, buffers: 2 })
  expect(SPIN._core).not.toBe(undefined)
  expect(diff(s.texture, s.texture).painted).toBeGreaterThan(40)
  destroy(second)
  await app.settle()
  expect(held(app)).toEqual({ textures: 0, buffers: 0 })
  expect(SPIN._core).toBe(undefined)
  for (let m of mixers) m.dispose()
})

test("a .sol2s file loads through loadSkeleton, refused past maxBytes before it is read", async app => {
  let s = await scene(app)
  let bytes = encodeSkeleton(character())
  let path = "character.sol2s"
  await file(path).write(bytes)
  try {
    let data = await loadSkeleton(path)
    addSkeleton(s.layer, data, { pages: [s.atlas], x: MID, y: MID - 4 })
    await app.settle()
    expectColor(pixel(s.texture, MID, MID - 4), RED)
    expectColor(pixel(s.texture, MID, MID - 4 + ARM_Y), GREEN)
    let error = await loadSkeleton(path, { maxBytes: bytes.byteLength - 1 }).then(
      () => "",
      (e: Error) => e.message,
    )
    expect(error).toBe(`loadSkeleton: ${path} is ${bytes.byteLength} bytes, over the limit of ${bytes.byteLength - 1} (maxBytes)`)
    let bad = await loadSkeleton(path, { maxBytes: 0 }).then(
      () => "",
      (e: Error) => e.message,
    )
    expect(bad).toContain("maxBytes must be a positive whole number")
    expect(MAX_SKELETON_FILE_BYTES).toBeGreaterThan(bytes.byteLength)
  } finally {
    await file(path).remove()
  }
})
