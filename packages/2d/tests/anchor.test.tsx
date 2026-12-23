// The anchor of a node layer sprite and the trim of a packed frame,
// pinned against running layers: which point of a sprite's box sits on
// its x/y (its own anchor, its frame's, the center; null hands an own one
// back), rotation, flips and the screen-size clamp about that point, a
// trimmed frame drawn where its packer cut it (a trimmed flipbook that
// does not jitter), picking, the queries and view culling on the anchored
// box (under a ceiling, the hull of the box and an anchor outside it), a
// plain frame after a placed one, a trim read by value, `orderBy: "y"`
// keyed on the anchor point, the getSprite round trip,
// a hull layer, a two-joint arm built from a frame table whose anchors are
// data, and what record and tile layers and a custom vertex stage refuse.
// Pixels are read from the view's own target. GPU state throughout, so
// this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import type { DecodedImage } from "@solidrt/core"
import { glsl, readTexture, SCREEN_SIZE_GLSL } from "@solidrt/core/gpu"
import type { TextureId } from "@solidrt/core/gpu"
import {
  addGroup,
  addSprite,
  createAtlas,
  createRecordLayer,
  createSpriteLayer,
  createTileLayer,
  destroy,
  frameSize,
  fullFrame,
  getSprite,
  namedFrames,
  setGroup,
  setSprite,
  shaderMaterialClass,
} from "../src/index.ts"
import type { Frame, FrameTable, SpriteLayerOptions, ViewHandle } from "../src/index.ts"
import { SPRITE_VARYINGS, SPRITE_VERTEX_BODY, unlitFragment } from "../src/glsl.ts"

const VIEW = 128
// One opaque white texel: a sprite paints its box exactly.
const WHITE: DecodedImage = { width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }
const RED: [number, number, number, number] = [1, 0, 0, 1]
const BLUE: [number, number, number, number] = [0, 0, 1, 1]

type Box = { x0: number; y0: number; x1: number; y1: number }

/** The box of the pixels painted at all (alpha above zero), x1/y1
 * exclusive; null for an empty target. */
function painted(texture: TextureId): Box | null {
  let { width, height, data } = readTexture(texture)
  let box: Box | null = null
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (data[(y * width + x) * 4 + 3]! === 0) continue
      if (box === null) box = { x0: x, y0: y, x1: x + 1, y1: y + 1 }
      box.x0 = Math.min(box.x0, x)
      box.y0 = Math.min(box.y0, y)
      box.x1 = Math.max(box.x1, x + 1)
      box.y1 = Math.max(box.y1, y + 1)
    }
  }
  return box
}

function pixel(texture: TextureId, x: number, y: number): number[] {
  let { width, data } = readTexture(texture)
  let at = (y * width + x) * 4
  return [data[at]!, data[at + 1]!, data[at + 2]!, data[at + 3]!]
}

/** The two targets, byte for byte, with something painted. */
function same(a: TextureId, b: TextureId): void {
  let pa = readTexture(a).data
  let pb = readTexture(b).data
  let lit = 0
  let differing = 0
  for (let i = 0; i < pa.length; i++) {
    if (pa[i] !== pb[i]) differing++
    if (i % 4 === 3 && pa[i]! > 0) lit++
  }
  expect(lit).toBeGreaterThan(0)
  expect(differing).toBe(0)
}

/** Mount the views' targets in the window so they render, then one frame. */
async function show(app: TestApp, build: () => ViewHandle[]): Promise<ViewHandle[]> {
  let views!: ViewHandle[]
  await app.mount(() => {
    views = build()
    return (
      <view flexDirection="row">
        {views.map(v => (
          <texture src={v.texture} width={VIEW} height={VIEW} />
        ))}
      </view>
    )
  })
  await app.frame()
  return views
}

function layerOf(label: string, atlases = [createAtlas(WHITE, { label: label + "-atlas" })], opts: SpriteLayerOptions = {}) {
  let layer = createSpriteLayer(atlases, { capacity: 8, label, ...opts })
  let view = layer.createView({ width: VIEW, height: VIEW, clearColor: [0, 0, 0, 0], label })
  return { layer, view, atlas: atlases[0]! }
}

test("a sprite sits on x/y by its own anchor, its frame's, the center, and its frame's again after null", async app => {
  let scene!: ReturnType<typeof layerOf>
  let frames!: Record<"plain" | "corner", Frame>
  await show(app, () => {
    scene = layerOf("own")
    frames = namedFrames(scene.atlas, { plain: { x: 0, y: 0, w: 1, h: 1 }, corner: { x: 0, y: 0, w: 1, h: 1, anchorX: 1, anchorY: 1 } })
    return [scene.view]
  })
  let sprite = addSprite(scene.layer, { x: 32, y: 32, w: 10, h: 6, frame: frames.plain })
  await app.frame()
  // No anchor anywhere: the center.
  expect(painted(scene.view.texture)).toEqual({ x0: 27, y0: 29, x1: 37, y1: 35 })
  setSprite(sprite, { anchorX: 0, anchorY: 0 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 32, y0: 32, x1: 42, y1: 38 })
  // The frame's anchor does not override the sprite's own.
  setSprite(sprite, { frame: frames.corner })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 32, y0: 32, x1: 42, y1: 38 })
  // null hands the anchor back to the frame: its bottom-right corner.
  setSprite(sprite, { anchorX: null, anchorY: null })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 22, y0: 26, x1: 32, y1: 32 })
  // An absent key keeps the value; one axis at a time.
  setSprite(sprite, { anchorY: 0, x: 64 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 54, y0: 32, x1: 64, y1: 38 })
  // A point outside the box is valid; a non-finite one throws.
  setSprite(sprite, { anchorX: -1 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 74, y0: 32, x1: 84, y1: 38 })
  expect(() => setSprite(sprite, { anchorX: Number.NaN })).toThrow()
  expect(() => setSprite(sprite, { anchorY: Number.POSITIVE_INFINITY })).toThrow()
  expect(getSprite(sprite)!.anchorX).toBe(-1)
})

test("rotation turns about the anchor", async app => {
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("turn")
    return [scene.view]
  })
  // A 20 x 4 bar anchored at its left middle, turned a quarter: it hangs
  // down from (32, 32).
  addSprite(scene.layer, { x: 32, y: 32, w: 20, h: 4, anchorX: 0, anchorY: 0.5, rotation: Math.PI / 2 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 30, y0: 32, x1: 34, y1: 52 })
})

// A 4 x 2 sheet: a 2 x 2 red square at (0, 0), transparent elsewhere. The
// trimmed frame is that square cut from the top-left quadrant of a 4 x 4
// box.
function trimSheet(): DecodedImage {
  let data = new Uint8Array(4 * 2 * 4)
  for (let y = 0; y < 2; y++) for (let x = 0; x < 2; x++) data.set([255, 0, 0, 255], (y * 4 + x) * 4)
  return { width: 4, height: 2, data }
}
const TRIM_TABLE: FrameTable<"quadrant"> = { quadrant: { x: 0, y: 0, w: 2, h: 2, trim: { x: 0, y: 0, w: 4, h: 4 } } }

test("a trimmed frame draws its crop where it sits in the box, and the flips mirror it about the anchor", async app => {
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("trim", [createAtlas(trimSheet(), { label: "trim-atlas", filter: "nearest" })])
    return [scene.view]
  })
  let quadrant = namedFrames(scene.atlas, TRIM_TABLE).quadrant
  expect(frameSize(quadrant, scene.atlas)).toEqual([4, 4])
  // A 40 x 40 box centered on (64, 48): the crop is its top-left quarter.
  let sprite = addSprite(scene.layer, { x: 64, y: 48, w: 40, h: 40, frame: quadrant })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 64, y1: 48 })
  setSprite(sprite, { flipX: true })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 64, y0: 28, x1: 84, y1: 48 })
  setSprite(sprite, { flipY: true })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 64, y0: 48, x1: 84, y1: 68 })
  // Anchored at its top-left corner and still flipped both ways: the box
  // mirrors about (64, 48) onto its upper left.
  setSprite(sprite, { anchorX: 0, anchorY: 0 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 64, y1: 48 })
  setSprite(sprite, { flipX: false, flipY: false })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 64, y0: 48, x1: 84, y1: 68 })
  // A pixel of the crop is red: the colour is the frame's.
  expect(pixel(scene.view.texture, 70, 54)).toEqual([255, 0, 0, 255])
})

test("a trimmed two-frame flipbook keeps its opaque texel on the same pixel", async app => {
  // An 8 x 2 sheet. Frame A packs 2 x 2 at (0, 0) with its one opaque
  // texel at its (0, 0); its box is 8 x 4 with the crop at (3, 1). Frame B
  // packs 3 x 2 at (2, 0) with its opaque texel at its (1, 1); its box is
  // 8 x 4 with the crop at (2, 0). Both put the texel at box (3, 1).
  let data = new Uint8Array(8 * 2 * 4)
  data.set([255, 255, 255, 255], (0 * 8 + 0) * 4)
  data.set([255, 255, 255, 255], (1 * 8 + 3) * 4)
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("flipbook", [createAtlas({ width: 8, height: 2, data }, { label: "flipbook-atlas", filter: "nearest" })])
    return [scene.view]
  })
  let frames = namedFrames(scene.atlas, {
    a: { x: 0, y: 0, w: 2, h: 2, trim: { x: 3, y: 1, w: 8, h: 4 } },
    b: { x: 2, y: 0, w: 3, h: 2, trim: { x: 2, y: 0, w: 8, h: 4 } },
  })
  // 4 view pixels a texel: the box is 32 x 16 at (16, 16).
  let sprite = addSprite(scene.layer, { x: 16, y: 16, w: 32, h: 16, anchorX: 0, anchorY: 0, frame: frames.a })
  await app.frame()
  let first = painted(scene.view.texture)
  expect(first).toEqual({ x0: 28, y0: 20, x1: 32, y1: 24 })
  for (let k = 0; k < 4; k++) {
    setSprite(sprite, { frame: k % 2 === 0 ? frames.b : frames.a })
    await app.frame()
    expect(painted(scene.view.texture)).toEqual(first)
  }
})

test("pick, pickRect and raycast use the anchored box, under a group and under a floor", async app => {
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("pick", undefined, { capacity: 8 })
    return [scene.view]
  })
  let layer = scene.layer
  // A 10 x 10 box with its top-left corner on (32, 32).
  let corner = addSprite(layer, { x: 32, y: 32, w: 10, h: 10, anchorX: 0, anchorY: 0 })
  expect(layer.pick(35, 35)).toEqual([corner])
  // Where a centered sprite would have been hit: nothing.
  expect(layer.pick(29, 29)).toEqual([])
  expect(layer.pickRect(36, 36, 2, 2)).toEqual([corner])
  expect(layer.pickRect(26, 26, 2, 2)).toEqual([])
  let hits = layer.raycast(20, 37, 1, 0)
  expect(hits.map(h => h.sprite)).toEqual([corner])
  expect(Math.abs(hits[0]!.distance - 12)).toBeLessThan(1e-3)
  // A flip of an anchored sprite mirrors its box about the anchor.
  setSprite(corner, { flipX: true })
  expect(layer.pick(29, 35)).toEqual([corner])
  expect(layer.pick(35, 35)).toEqual([])
  setSprite(corner, { flipX: false })
  // Under a group scaled 2x: world box (100, 100)..(120, 120).
  let group = addGroup(layer, { x: 100, y: 100, scale: 2 })
  let grouped = addSprite(layer, { x: 0, y: 0, w: 10, h: 10, anchorX: 0, anchorY: 0, parent: group })
  expect(layer.pick(115, 115)).toEqual([grouped])
  expect(layer.pick(95, 95)).toEqual([])
  // A floor scales the box about the anchor: 4 world px floored to 16
  // view px at zoom 1, down and right of (200, 200).
  let floored = addSprite(layer, { x: 200, y: 200, w: 4, h: 4, anchorX: 0, anchorY: 0, minScreenPx: 16 })
  expect(layer.pick(212, 212)).toEqual([floored])
  expect(layer.pick(197, 197)).toEqual([])
  // At zoom 4 it is its world size again.
  expect(layer.pick(203, 203, 4)).toEqual([floored])
  expect(layer.pick(205, 205, 4)).toEqual([])
  // The drawn floored box, at zoom 1.
  setGroup(group, { visible: false })
  setSprite(corner, { visible: false })
  scene.view.setCamera({ x: 180, y: 180 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 20, y0: 20, x1: 36, y1: 36 })
})

test("a culled view keeps a sprite whose box is in view while its position is not", async app => {
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("cull", undefined, { cull: { cellSize: 8 } })
    return [scene.view]
  })
  // Anchored at its left middle at x = -20: the box reaches x = 10, where
  // a centered 30-wide box would end at x = -5.
  addSprite(scene.layer, { x: -20, y: 32, w: 30, h: 8, anchorX: 0, anchorY: 0.5 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 0, y0: 28, x1: 10, y1: 36 })
})

test("a ceiling shrinks a box toward an anchor outside it: the sprite draws, picks and is not culled", async app => {
  let scene!: ReturnType<typeof layerOf>
  let culled!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("capped")
    culled = layerOf("capped-culled", undefined, { cull: { cellSize: 8 } })
    return [scene.view, culled.view]
  })
  // A 40 x 40 box anchored one box width left of its left edge: x 50..90
  // for x = 10. A 10 px ceiling scales it to 10 x 10 about the anchor:
  // x 20..30, y 20..30 - outside the unclamped box.
  let sprite = addSprite(scene.layer, { x: 10, y: 20, w: 40, h: 40, anchorX: -1, anchorY: 0, maxScreenPx: 10 })
  // The culled twin: the unclamped box x 150..190 lies right of the view,
  // the drawn one x 120..130 reaches into it.
  addSprite(culled.layer, { x: 110, y: 20, w: 40, h: 40, anchorX: -1, anchorY: 0, maxScreenPx: 10 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 20, y0: 20, x1: 30, y1: 30 })
  expect(painted(culled.view.texture)).toEqual({ x0: 120, y0: 20, x1: VIEW, y1: 30 })
  expect(scene.layer.pick(25, 25)).toEqual([sprite])
  // Inside the unclamped box, outside the drawn one: nothing.
  expect(scene.layer.pick(70, 40)).toEqual([])
  // Anchored a fifth of a box left of the box: drawn x 12..22, which
  // overlaps the unclamped box x 18..58 in part only.
  setSprite(sprite, { anchorX: -0.2 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 12, y0: 20, x1: 22, y1: 30 })
  expect(scene.layer.pick(14, 25)).toEqual([sprite])
  // The ceiling off: the whole box, and the index box is the box again
  // (no clamped sprite left, so the pick is the index's own answer).
  setSprite(sprite, { maxScreenPx: 0 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 18, y0: 20, x1: 58, y1: 60 })
  expect(scene.layer.pick(14, 25)).toEqual([])
  expect(scene.layer.pick(30, 40)).toEqual([sprite])
  // And on again.
  setSprite(sprite, { maxScreenPx: 10 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 12, y0: 20, x1: 22, y1: 30 })
  expect(scene.layer.pick(14, 25)).toEqual([sprite])
})

test("a flip mirrors a capped sprite about an anchor outside its box: it draws, picks and is not culled", async app => {
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("capped-flip", undefined, { cull: { cellSize: 8 } })
    return [scene.view]
  })
  // As in the ceiling test: anchored one box width left of its left edge
  // at (110, 20), the 10 px ceiling draws x 120..130, y 20..30. A flip
  // mirrors that about the anchor, and so does the index box (the hull
  // of the mirrored box and the anchor, x 30..110).
  let sprite = addSprite(scene.layer, { x: 110, y: 20, w: 40, h: 40, anchorX: -1, anchorY: 0, maxScreenPx: 10, flipX: true })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 90, y0: 20, x1: 100, y1: 30 })
  expect(scene.layer.pick(95, 25)).toEqual([sprite])
  expect(scene.layer.pick(125, 25)).toEqual([])
  setSprite(sprite, { flipY: true })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 90, y0: 10, x1: 100, y1: 20 })
  expect(scene.layer.pick(95, 15)).toEqual([sprite])
  expect(scene.layer.pick(95, 25)).toEqual([])
  // Unflipped, it reaches past the view's right edge.
  setSprite(sprite, { flipX: false, flipY: false })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 120, y0: 20, x1: VIEW, y1: 30 })
  expect(scene.layer.pick(125, 25)).toEqual([sprite])
  expect(scene.layer.pick(95, 25)).toEqual([])
})

test("a recycled slot starts from the default box: a plain sprite after an anchored, trimmed one draws centered and whole", async app => {
  let scene!: ReturnType<typeof layerOf>
  let frames!: Record<"plain" | "placed", Frame>
  await show(app, () => {
    scene = layerOf("recycled", [createAtlas(trimSheet(), { label: "recycled-atlas", filter: "nearest" })])
    frames = namedFrames(scene.atlas, {
      plain: { x: 0, y: 0, w: 2, h: 2 },
      placed: { ...TRIM_TABLE.quadrant, anchorX: 0, anchorY: 0 },
    })
    return [scene.view]
  })
  let slotOf = (sprite: object) => (sprite as { _slot: number })._slot
  // Anchored at its top-left corner on (64, 48), the crop in its top-left
  // quarter.
  let first = addSprite(scene.layer, { x: 64, y: 48, w: 40, h: 40, frame: frames.placed })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 64, y0: 48, x1: 84, y1: 68 })
  destroy(first)
  let second = addSprite(scene.layer, { x: 64, y: 48, w: 40, h: 40, frame: frames.plain })
  expect(slotOf(second)).toBe(slotOf(first))
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 84, y1: 68 })
  expect(scene.layer.pick(50, 34)).toEqual([second])
  expect(scene.layer.pick(90, 74)).toEqual([])
  // An own anchor, then the slot again.
  destroy(second)
  let third = addSprite(scene.layer, { x: 64, y: 48, w: 40, h: 40, frame: frames.plain, anchorX: 1, anchorY: 1 })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 24, y0: 8, x1: 64, y1: 48 })
  destroy(third)
  let fourth = addSprite(scene.layer, { x: 64, y: 48, w: 40, h: 40, frame: frames.plain })
  expect(slotOf(fourth)).toBe(slotOf(first))
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 84, y1: 68 })
  expect(scene.layer.pick(50, 34)).toEqual([fourth])
  expect(scene.layer.pick(30, 14)).toEqual([])
})

test("a plain frame after an anchored or a trimmed one puts the sprite back on its center and its whole box", async app => {
  let scene!: ReturnType<typeof layerOf>
  let frames!: Record<"plain" | "corner" | "trimmed", Frame>
  await show(app, () => {
    scene = layerOf("plain-again", [createAtlas(trimSheet(), { label: "plain-again-atlas", filter: "nearest" })])
    frames = namedFrames(scene.atlas, {
      plain: { x: 0, y: 0, w: 2, h: 2 },
      corner: { x: 0, y: 0, w: 2, h: 2, anchorX: 0, anchorY: 0 },
      trimmed: TRIM_TABLE.quadrant,
    })
    return [scene.view]
  })
  let sprite = addSprite(scene.layer, { x: 64, y: 48, w: 40, h: 40, frame: frames.corner })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 64, y0: 48, x1: 104, y1: 88 })
  setSprite(sprite, { frame: frames.plain })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 84, y1: 68 })
  expect(scene.layer.pick(50, 34)).toEqual([sprite])
  expect(scene.layer.pick(90, 74)).toEqual([])
  // The crop is the box's top-left quarter; the plain frame the whole box.
  setSprite(sprite, { frame: frames.trimmed })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 64, y1: 48 })
  setSprite(sprite, { frame: frames.plain })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 84, y1: 68 })
})

test("a write reads the frame's trim by value, and getSprite returns a copy of it", async app => {
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("trim-value", [createAtlas(trimSheet(), { label: "trim-value-atlas", filter: "nearest" })])
    return [scene.view]
  })
  // The app's own frame (a sliced frame is frozen): a spread of the
  // sliced one with a trim object of its own.
  let sliced = namedFrames(scene.atlas, TRIM_TABLE).quadrant
  let quadrant = { ...sliced, trim: { ...sliced.trim! } }
  let sprite = addSprite(scene.layer, { x: 64, y: 48, w: 40, h: 40, frame: quadrant })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 44, y0: 28, x1: 64, y1: 48 })
  // The same frame object, its trim moved in place to the top-right
  // quarter: the next write draws it there.
  quadrant.trim.x0 = 0.5
  quadrant.trim.x1 = 1
  setSprite(sprite, { frame: quadrant })
  await app.frame()
  expect(painted(scene.view.texture)).toEqual({ x0: 64, y0: 28, x1: 84, y1: 48 })
  // A change to the read's trim reaches neither the sprite nor the frame.
  let read = getSprite(sprite)!
  read.frame.trim!.x0 = 0
  read.frame.trim!.x1 = 0.5
  expect(getSprite(sprite)!.frame.trim).toEqual({ x0: 0.5, y0: 0, x1: 1, y1: 0.5 })
  expect(quadrant.trim).toEqual({ x0: 0.5, y0: 0, x1: 1, y1: 0.5 })
})

test('orderBy "y" keys on the anchor point: feet further down draw on top', async app => {
  let scene!: ReturnType<typeof layerOf>
  await show(app, () => {
    scene = layerOf("order", undefined, { orderBy: "y" })
    return [scene.view]
  })
  // Two sprites standing on their feet: the tall red one's feet at y 40,
  // the short blue one's at y 30. Their boxes overlap at y 20..30; blue is
  // added last (the higher slot) but red's feet are lower.
  let red = addSprite(scene.layer, { x: 32, y: 40, w: 10, h: 30, anchorX: 0.5, anchorY: 1, tint: RED })
  addSprite(scene.layer, { x: 32, y: 30, w: 10, h: 10, anchorX: 0.5, anchorY: 1, tint: BLUE })
  await app.frame()
  expect(pixel(scene.view.texture, 32, 25)).toEqual([255, 0, 0, 255])
  expect(scene.layer.pick(32, 25)[0]).toBe(red)
})

test("getSprite returns the own anchor and the frame with its anchor and trim, and writes back whole", async app => {
  let scene!: ReturnType<typeof layerOf>
  let twin!: ReturnType<typeof layerOf>
  await show(app, () => {
    let atlas = createAtlas(trimSheet(), { label: "read-atlas", filter: "nearest" })
    scene = layerOf("read", [atlas])
    twin = layerOf("read-twin", [atlas])
    return [scene.view, twin.view]
  })
  let frame = namedFrames(scene.atlas, { q: { x: 0, y: 0, w: 2, h: 2, anchorX: 0.25, anchorY: 0.75, trim: { x: 1, y: 0, w: 4, h: 4 } } }).q
  let sprite = addSprite(scene.layer, { x: 64, y: 64, w: 40, h: 40, frame, anchorX: 0.1, flipX: true })
  let read = getSprite(sprite)!
  expect(read.anchorX).toBe(0.1)
  expect(read.anchorY).toBeNull()
  expect(read.frame.anchorX).toBe(0.25)
  expect(read.frame.anchorY).toBe(0.75)
  expect(read.frame.trim).toEqual(frame.trim)
  // The read written to a fresh sprite on a twin layer draws the same.
  let copy = addSprite(twin.layer, {})
  setSprite(copy, read)
  await app.frame()
  same(scene.view.texture, twin.view.texture)
  // A plain sprite reads null anchors and an untrimmed frame.
  let plain = getSprite(addSprite(scene.layer, { x: 8, y: 8, w: 4, h: 4, frame: fullFrame(scene.atlas) }))!
  expect(plain.anchorX).toBeNull()
  expect(plain.frame.trim).toBeUndefined()
  expect(plain.frame.anchorX).toBeUndefined()
})

test("a hull layer draws a trimmed, anchored frame where the quad layer does", async app => {
  let quad!: ReturnType<typeof layerOf>
  let hull!: ReturnType<typeof layerOf>
  await show(app, () => {
    quad = layerOf("hull-quad", [createAtlas(trimSheet(), { label: "hull-quad-atlas", filter: "nearest" })])
    hull = layerOf("hull-mesh", [createAtlas(trimSheet(), { label: "hull-mesh-atlas", filter: "nearest", mesh: "hull" })])
    return [quad.view, hull.view]
  })
  for (let { layer, atlas } of [quad, hull]) {
    let frame = namedFrames(atlas, TRIM_TABLE).quadrant
    let sprite = addSprite(layer, { x: 64, y: 48, w: 40, h: 40, frame, anchorX: 1, anchorY: 0.5 })
    setSprite(sprite, { flipY: true, rotation: 0.5 })
  }
  await app.frame()
  expect(painted(hull.view.texture)).toEqual(painted(quad.view.texture))
  expect(painted(quad.view.texture)).not.toBeNull()
})

// The arm: two parts from a frame table whose anchors are data (where
// each part's joint is), one group per joint, each part at 0, 0. Its
// twin places centered parts by offset arithmetic; the two draw the same
// pixels at every angle.
const ARM_SHEET_W = 16
const ARM_SHEET_H = 8
const ARM: FrameTable<"upper" | "lower"> = {
  upper: { x: 0, y: 0, w: 10, h: 4, anchorX: 0.1, anchorY: 0.5 },
  lower: { x: 0, y: 4, w: 8, h: 4, anchorX: 0.125, anchorY: 0.5 },
}
// The elbow's place in the upper arm's group, layer pixels.
const ELBOW = 32
// Layer pixels per sheet texel.
const ARM_SCALE = 4
const SHOULDER: [number, number] = [40, 64]

test("a two-joint arm from a frame table, one group per joint, draws as the offset arithmetic does", async app => {
  let data = new Uint8Array(ARM_SHEET_W * ARM_SHEET_H * 4)
  for (let y = 0; y < ARM_SHEET_H; y++) {
    for (let x = 0; x < ARM_SHEET_W; x++) data.set(y < 4 ? [255, 0, 0, 255] : [0, 0, 255, 255], (y * ARM_SHEET_W + x) * 4)
  }
  let anchored!: ReturnType<typeof layerOf>
  let offset!: ReturnType<typeof layerOf>
  await show(app, () => {
    let atlas = createAtlas({ width: ARM_SHEET_W, height: ARM_SHEET_H, data }, { label: "arm-atlas", filter: "nearest" })
    anchored = layerOf("arm-anchored", [atlas])
    offset = layerOf("arm-offset", [atlas])
    return [anchored.view, offset.view]
  })
  let frames = namedFrames(anchored.atlas, ARM)
  let size = (name: "upper" | "lower") => frameSize(frames[name], anchored.atlas).map(v => v * ARM_SCALE) as [number, number]
  let [uw, uh] = size("upper")
  let [lw, lh] = size("lower")
  // The anchored arm: nothing subtracts an attachment offset.
  let shoulder = addGroup(anchored.layer, { x: SHOULDER[0], y: SHOULDER[1] })
  addSprite(anchored.layer, { w: uw, h: uh, frame: frames.upper, parent: shoulder })
  let elbow = addGroup(anchored.layer, { x: ELBOW, parent: shoulder })
  addSprite(anchored.layer, { w: lw, h: lh, frame: frames.lower, parent: elbow })
  // The twin: the same frames without their anchors, centered sprites
  // moved off each joint by hand.
  let bare = (f: Frame): Frame => ({ texture: f.texture, u0: f.u0, v0: f.v0, u1: f.u1, v1: f.v1 })
  let shoulder2 = addGroup(offset.layer, { x: SHOULDER[0], y: SHOULDER[1] })
  let upperAt = { x: uw * (0.5 - ARM.upper.anchorX!), y: uh * (0.5 - ARM.upper.anchorY!) }
  addSprite(offset.layer, { ...upperAt, w: uw, h: uh, frame: bare(frames.upper), parent: shoulder2 })
  let elbow2 = addGroup(offset.layer, { x: ELBOW, parent: shoulder2 })
  let lowerAt = { x: lw * (0.5 - ARM.lower.anchorX!), y: lh * (0.5 - ARM.lower.anchorY!) }
  addSprite(offset.layer, { ...lowerAt, w: lw, h: lh, frame: bare(frames.lower), parent: elbow2 })
  for (let [a, b] of [
    [0, 0],
    [0.6, -1.1],
    [-0.9, 2.4],
  ] as const) {
    setGroup(shoulder, { rotation: a })
    setGroup(elbow, { rotation: b })
    setGroup(shoulder2, { rotation: a })
    setGroup(elbow2, { rotation: b })
    await app.frame()
    same(anchored.view.texture, offset.view.texture)
  }
})

test("record and tile layers refuse an anchor and a trimmed frame, naming the node layer", async app => {
  await app.mount(() => <view />)
  let atlas = createAtlas(trimSheet(), { label: "refuse-atlas" })
  let trimmed = namedFrames(atlas, TRIM_TABLE).quadrant
  let records = createRecordLayer([atlas], { capacity: 4, label: "refuse-records" })
  expect(() => addSprite(records, { anchorX: 0.5 })).toThrow(/node layer/)
  let sprite = addSprite(records, { x: 4, y: 4, w: 4, h: 4 })
  expect(() => setSprite(sprite, { anchorY: 1 })).toThrow(/anchor/)
  expect(() => setSprite(sprite, { frame: trimmed })).toThrow(/trim/)
  expect(() => addSprite(records, { frame: trimmed })).toThrow(/createSpriteLayer/)
  let tiles = createTileLayer(4, 4, [atlas], { label: "refuse-tiles" })
  expect(() => tiles.setTile(0, 0, trimmed)).toThrow(/trim/)
  expect(() => tiles.setTiles(0, 0, 1, 1, [trimmed])).toThrow(/trim/)
  expect(() => createTileLayer(4, 4, [atlas], { frames: [trimmed], label: "refuse-table" })).toThrow(/trim/)
  // An untrimmed frame still draws on both.
  setSprite(sprite, { frame: fullFrame(atlas) })
  tiles.setTile(0, 0, fullFrame(atlas))
})

test("a custom vertex stage that does not place through spritePlace throws at the class", async app => {
  await app.mount(() => <view />)
  let stage = (place: string) => glsl`
    in vec2 iPos;
    in float iRot;
    in vec2 iScale;
    in vec4 iUv;
    in vec4 iTint;
    in vec2 iScreenPx;
    in float iAtlas;
    in vec4 iOutline;
    ${SPRITE_VARYINGS}
    ${SCREEN_SIZE_GLSL}
    void main() {
      float clampScale = screenSizeScale(spriteClampSide(iScale), uCamera.z, iScreenPx);
      vec2 size = iScale * clampScale;
      vec2 unit = spriteCorner(spriteQuadSize(size), uCamera.z, 0.0, iUv);
      vec2 corner = ${place} * size;
      vec2 center = iPos;
      float rot = iRot;
      ${SPRITE_VERTEX_BODY}
    }
  `
  expect(() => shaderMaterialClass({ vertex: stage("unit"), fragment: unlitFragment() })).toThrow(/spritePlace/)
  shaderMaterialClass({ vertex: stage("spritePlace(unit)"), fragment: unlitFragment() }).dispose()
})
