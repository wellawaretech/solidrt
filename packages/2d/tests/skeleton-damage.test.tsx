// A skeleton's damage (D9 of okf/design/draw-order-and-culling.md): what a
// skeleton changes on a culled view is what a write to its place sprite
// changes, its box. A skeleton playing a clip in view re-renders the view
// inside its box every frame and never in full; one playing outside the
// view leaves the view's frames untouched; a sprite moved beside it keeps
// its own boxed damage. Each check runs on a culled layer and its
// `cull: false` twin over the same sprites and skeleton, reads each view
// target's render facts (`fullRenders`, `damageRenders`) from the GPU
// inventory, and compares the culled view with its twin byte for byte.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import type { Clip, DecodedImage } from "@solidrt/core"
import { readTexture } from "@solidrt/core/gpu"
import { addSkeleton, addSprite, createAtlas, createMixer, createSpriteLayer, setSkeleton, setSprite } from "../src/index.ts"
import type { SkeletonData, SkeletonHandle, SpriteHandle, SpriteLayerHandle } from "../src/index.ts"
import { SKELETON_VERTEX_BYTES } from "../src/skeleton-file.ts"

// The square view, and the cell edge the culled layer indexes by.
const VIEW = 256
const CELL = 128
// The sprites: a row of ROW_SPRITES, SPRITE wide, STEP apart.
const ROW_SPRITES = 8
const STEP = 32
const SPRITE = 16
// The skeleton's part: a square of PART pixels on its one bone, which
// the clip slides SLIDE pixels right over a second; its bound holds the
// slide.
const PART = 8
const SLIDE = 6
// Frames a check runs.
const FRAMES = 6
// Far outside the view, layer pixels.
const FAR = -5000
const ATLAS: DecodedImage = { width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }
const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]

function vertex(x: number, y: number): Uint8Array {
  let out = new Uint8Array(SKELETON_VERTEX_BYTES)
  let dv = new DataView(out.buffer)
  ;[x, y, 0, 0, 0, 0, 1, 1].forEach((f, i) => dv.setFloat32(i * 4, f, true))
  dv.setFloat32(36, 1, true)
  dv.setUint16(54, 1, true)
  return out
}

const SLIDE_CLIP: Clip = {
  name: "slide",
  duration: 1,
  channels: [{ node: 0, path: "position", interpolation: "linear", times: Float32Array.from([0, 1]), values: Float32Array.from([0, 0, 0, SLIDE, 0, 0]) }],
}

function skeletonData(): SkeletonData {
  let h = PART / 2
  let quads = [vertex(-h, -h), vertex(h, -h), vertex(h, h), vertex(-h, h)]
  let vertices = new Uint8Array(quads.length * SKELETON_VERTEX_BYTES)
  quads.forEach((q, i) => vertices.set(q, i * SKELETON_VERTEX_BYTES))
  return {
    pages: ["sheet"],
    bones: [{ name: "root", parent: null, x: 0, y: 0, rotation: 0, scaleX: 1, scaleY: 1 }],
    inverseBinds: Float32Array.from(IDENTITY),
    slots: [{ name: "body", bone: 0, attachments: ["torso"], rest: 0, tint: [1, 0, 0, 1], blend: "normal" }],
    skins: [{ name: "default", parts: [{ slot: 0, attachment: 0, first: 0, count: 6 }] }],
    vertices,
    indices: Uint16Array.from([0, 1, 2, 0, 2, 3]),
    order: [0],
    clips: [SLIDE_CLIP],
    bounds: [-h, -h, h + SLIDE, h],
  }
}

type Facts = { fullRenders: number; damageRenders: number }

function facts(app: TestApp, label: string): Facts {
  let pipelines = app.gpu({ label }).pipelines as (Facts & { kind: string; label?: string })[]
  let found = pipelines.find(p => p.kind === "draws" && p.label === label)
  if (found === undefined) throw new Error("draw target not in the inventory: " + label)
  return { fullRenders: found.fullRenders, damageRenders: found.damageRenders }
}

type Pair = { layer: SpriteLayerHandle; texture: TextureLike; sprites: SpriteHandle[]; skeleton: SkeletonHandle; label: string }
type TextureLike = Parameters<typeof readTexture>[0]

async function pairs(app: TestApp): Promise<[Pair, Pair]> {
  let built: Pair[] = []
  let data = skeletonData()
  await app.mount(() => {
    let atlas = createAtlas(ATLAS, { label: "skd-atlas" })
    for (let culled of [true, false]) {
      let label = culled ? "skd-culled" : "skd-twin"
      let layer = createSpriteLayer([atlas], { capacity: 32, label, cull: culled ? { cellSize: CELL } : false })
      let view = layer.createView({ width: VIEW, height: VIEW, clearColor: [0, 0, 0, 0], label })
      let sprites = Array.from({ length: ROW_SPRITES }, (_, i) => addSprite(layer, { x: STEP / 2 + i * STEP, y: STEP, w: SPRITE, h: SPRITE }))
      let skeleton = addSkeleton(layer, data, { pages: [atlas], x: 3 * STEP, y: 3 * STEP })
      built.push({ layer, texture: view.texture, sprites, skeleton, label })
    }
    return <view />
  })
  await app.settle()
  return [built[0]!, built[1]!]
}

function sameBytes(a: TextureLike, b: TextureLike): boolean {
  let pa = readTexture(a).data
  let pb = readTexture(b).data
  return pa.length === pb.length && pa.every((v, i) => v === pb[i])
}

test("a skeleton playing in view damages its box; outside the view it leaves the view alone; the twin draws the same pixels", async app => {
  let [culled, twin] = await pairs(app)
  expect(sameBytes(culled.texture, twin.texture)).toBe(true)
  // A sprite moved: boxed, as before.
  let f0 = facts(app, culled.label)
  for (let i = 0; i < FRAMES; i++) {
    setSprite(culled.sprites[3]!, { x: STEP / 2 + 3 * STEP + i + 1 })
    setSprite(twin.sprites[3]!, { x: STEP / 2 + 3 * STEP + i + 1 })
    await app.frame()
  }
  let f1 = facts(app, culled.label)
  expect(f1.fullRenders).toBe(f0.fullRenders)
  expect(f1.damageRenders - f0.damageRenders).toBe(FRAMES)
  expect(sameBytes(culled.texture, twin.texture)).toBe(true)
  // The skeleton playing in view: boxed every frame, never full.
  let mixers = [culled, twin].map(p => createMixer(p.skeleton))
  for (let m of mixers) m.play("slide")
  await app.frame()
  let f2 = facts(app, culled.label)
  let t2 = facts(app, twin.label)
  for (let i = 0; i < FRAMES; i++) await app.frame()
  let f3 = facts(app, culled.label)
  let t3 = facts(app, twin.label)
  expect(f3.fullRenders).toBe(f2.fullRenders)
  expect(f3.damageRenders - f2.damageRenders).toBe(FRAMES)
  // The twin draws without a list: no box, so it renders in full.
  expect(t3.fullRenders - t2.fullRenders).toBe(FRAMES)
  for (let m of mixers) m.stop()
  await app.settle()
  expect(sameBytes(culled.texture, twin.texture)).toBe(true)
  // Far outside the view, still playing: the culled view's frames stay
  // untouched.
  for (let p of [culled, twin]) setSkeleton(p.skeleton, { x: FAR, y: FAR })
  for (let m of mixers) m.play("slide")
  await app.frame()
  await app.frame()
  let f4 = facts(app, culled.label)
  for (let i = 0; i < FRAMES; i++) await app.frame()
  let f5 = facts(app, culled.label)
  expect(f5.fullRenders).toBe(f4.fullRenders)
  expect(f5.damageRenders).toBe(f4.damageRenders)
  for (let m of mixers) m.dispose()
  await app.settle()
  expect(sameBytes(culled.texture, twin.texture)).toBe(true)
})
