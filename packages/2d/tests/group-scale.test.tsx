// A group's scale per axis, pinned against running layers: a subtree
// under scale [-1, 1] draws, picks, collides and culls as the mirror of
// the same subtree under scale 1, child turns included; a turned sprite
// under [2, 1] draws the sheared parallelogram that pick and overlap
// report, on a quad layer and a hull layer alike; the screen floor answers
// the frame's zoom, not a squash (the clamp side: the sprite's own smaller
// side times the most its groups stretch it), so a squash or a flip never
// grows a floored sprite and its reach and pick follow, a turn under a
// squash does not change it, and it follows a native size transition; a
// group of scale 0 on an axis draws and picks nothing; keepWorld out of a
// mirrored group keeps the world matrix and out of a sheared frame keeps
// everything but the shear; a bad scale throws. GPU state throughout, so
// this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { onFrame } from "@solidrt/core"
import type { DecodedImage } from "@solidrt/core"
import { readTexture } from "@solidrt/core/gpu"
import type { TextureId } from "@solidrt/core/gpu"
import * as spatial from "flux:spatial"
import type { NodeId } from "flux:spatial"
import { addGroup, addSprite, createAtlas, createSpriteLayer, fullFrame, Group, setGroup, setParent, setSprite, setTransition, Sprite, SpriteLayer, worldPosition } from "../src/index.ts"
import type { Atlas, GroupOptions, SpriteGroup, SpriteHandle, SpriteLayerHandle } from "../src/index.ts"

const SIZE = 64
const MID = SIZE / 2
// The atlas: one opaque white texel, tinted per sprite.
const ATLAS: DecodedImage = { width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }
const RED: [number, number, number, number] = [1, 0, 0, 1]
const GREEN: [number, number, number, number] = [0, 1, 0, 1]
// Read-back pixels a mirrored picture may differ by from the mirror of
// the plain one: a turned edge passing within float rounding of a pixel
// center rasterizes either way.
const EDGE_PIXELS = 4
// Decimals a pose, normal or depth is compared to.
const DIGITS = 3
// 8-bit rounding slack on a read-back channel: the hull and the quad
// interpolate the same affine uv from different vertices.
const CHANNEL_SLACK = 2
// The floor the floored sprites here use, view pixels.
const FLOOR = 8
// The zoom the culling checks run at: the view spans SIZE / ZOOM_OUT
// world pixels, so a one-pixel sprite is far below the floor.
const ZOOM_OUT = 0.05
// How far past a view edge, in view pixels, the edge check puts a
// floored sprite's pose position under a group of [4, 1]: its drawn
// quad (8 x 2 px) reaches back in by 2 px past each; its box alone does
// not, so only its staged reach keeps it drawn.
const PAST_EDGE = 2
const PAST_EDGE_ANCHORED = 4
// How far past the right edge the own-size transition puts its sprite:
// out at a quarter of the way, in at three quarters.
const PAST_EDGE_MOTION = 10

type Views = { texture: TextureId }

async function mounted<T extends Views>(app: TestApp, build: () => T): Promise<T> {
  let built!: T
  await app.mount(() => {
    built = build()
    return <texture src={built.texture} width={SIZE} height={SIZE} />
  })
  return built
}

/** The two pictures, the second the column mirror of the first: the
 * count of pixels that differ, and of painted ones in the first. */
function mirrorDiff(a: TextureId, b: TextureId): { differ: number; painted: number } {
  let pa = readTexture(a)
  let pb = readTexture(b)
  let differ = 0
  let painted = 0
  for (let y = 0; y < SIZE; y++) {
    for (let x = 0; x < SIZE; x++) {
      let i = (y * SIZE + x) * 4
      let j = (y * SIZE + (SIZE - 1 - x)) * 4
      if (pa.data[i + 3]! > 0) painted++
      for (let c = 0; c < 4; c++) {
        if (Math.abs(pa.data[i + c]! - pb.data[j + c]!) > CHANNEL_SLACK) {
          differ++
          break
        }
      }
    }
  }
  return { differ, painted }
}

function alpha(texture: TextureId, x: number, y: number): number {
  let { width, data } = readTexture(texture)
  return data[(Math.floor(y) * width + Math.floor(x)) * 4 + 3]!
}

function painted(texture: TextureId): number {
  let { data } = readTexture(texture)
  let n = 0
  for (let i = 3; i < data.length; i += 4) if (data[i]! > 0) n++
  return n
}

/** A layer with one view over the one-texel atlas. */
function layerOf(label: string, atlas?: Atlas, cull = true) {
  atlas ??= createAtlas(ATLAS, { label: label + "-atlas" })
  let layer = createSpriteLayer([atlas], { capacity: 16, label, cull })
  let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label })
  return { atlas, layer, view }
}

/** An asymmetric subtree under a group at the view's middle: a red bar
 * off to the right and a green one turned below the left. */
function subtree(layer: SpriteLayerHandle, scale: GroupOptions["scale"]) {
  let group = addGroup(layer, { x: MID, y: MID, scale })
  let bar = addSprite(layer, { x: 10.25, y: -6.25, w: 12, h: 6, tint: RED, parent: group })
  let turned = addSprite(layer, { x: -9.25, y: 8.75, w: 14, h: 4, rotation: 0.5, tint: GREEN, parent: group })
  return { group, bar, turned }
}

test("a subtree under scale [-1, 1] draws as the column mirror of the same subtree, child turns included", async app => {
  let { plain, mirrored } = await mounted(app, () => {
    let atlas = createAtlas(ATLAS, { label: "mirror-atlas" })
    let plain = layerOf("mirror-plain", atlas)
    let mirrored = layerOf("mirror-flipped", atlas)
    subtree(plain.layer, 1)
    subtree(mirrored.layer, [-1, 1])
    return { plain: plain.view, mirrored: mirrored.view, texture: plain.view.texture }
  })
  await app.frame()
  let { differ, painted } = mirrorDiff(plain.texture, mirrored.texture)
  expect(painted).toBeGreaterThan(100)
  expect(differ).toBeLessThanOrEqual(EDGE_PIXELS)
  // The plain picture is not its own mirror, so the check has teeth.
  expect(mirrorDiff(plain.texture, plain.texture).differ).toBeGreaterThan(100)
})

// A turned square under scale [2, 1]: the square 8 x 8 turned 45 degrees
// is a rhombus with its tips 2 * 8 / sqrt(2) = 11.3 px left and right of
// the center and 8 / sqrt(2) = 5.7 px above and below. A record without
// the skew would draw the right-angle square of the same axis lengths
// (both 12.6 px), turned 26.6 degrees: it reaches 8.5 px to either side,
// short of the tips, and covers points the rhombus does not. The pixels
// below lie wholly inside one shape and wholly outside the other.
const SHEAR_TIP = [MID + 8, MID] as const
const SHEAR_TIP_LEFT = [MID - 9, MID] as const
const SHEAR_RECT_ONLY = [MID + 2, MID + 7] as const

function sheared(layer: SpriteLayerHandle) {
  let group = addGroup(layer, { x: MID, y: MID, scale: [2, 1] })
  return addSprite(layer, { x: 0, y: 0, w: 8, h: 8, rotation: Math.PI / 4, parent: group })
}

test("a turned sprite under scale [2, 1] draws the sheared parallelogram that pick and overlap report", async app => {
  let { view, layer, sprite } = await mounted(app, () => {
    let { layer, view } = layerOf("shear")
    let sprite = sheared(layer)
    return { view, layer, sprite, texture: view.texture }
  })
  await app.frame()
  expect(alpha(view.texture, SHEAR_TIP[0], SHEAR_TIP[1])).toBe(255)
  expect(alpha(view.texture, SHEAR_TIP_LEFT[0], SHEAR_TIP_LEFT[1])).toBe(255)
  expect(alpha(view.texture, SHEAR_RECT_ONLY[0], SHEAR_RECT_ONLY[1])).toBe(0)
  expect(layer.pick(SHEAR_TIP[0] + 0.5, SHEAR_TIP[1] + 0.5)).toEqual([sprite])
  expect(layer.pick(SHEAR_RECT_ONLY[0] + 0.5, SHEAR_RECT_ONLY[1] + 0.5)).toEqual([])
  expect(layer.overlap({ x: SHEAR_TIP[0] + 0.5, y: SHEAR_TIP[1] + 0.5, radius: 0.25 }).map(o => o.sprite)).toEqual([sprite])
  expect(layer.overlap({ x: SHEAR_RECT_ONLY[0] + 0.5, y: SHEAR_RECT_ONLY[1] + 0.5, radius: 0.25 })).toEqual([])
  // The floored pick takes the same shape: under a floor of 4 px (below
  // the drawn size, so the clamp is off) the tip still hits and the
  // rectangle's corner still misses, now through the exact placed test.
  let floored = addSprite(layer, { x: 200, y: 200, w: 1, h: 1, minScreenPx: 4 })
  expect(layer.pick(SHEAR_TIP[0] + 0.5, SHEAR_TIP[1] + 0.5)).toEqual([sprite])
  expect(layer.pick(SHEAR_RECT_ONLY[0] + 0.5, SHEAR_RECT_ONLY[1] + 0.5)).toEqual([])
  expect(layer.pick(200, 200)).toEqual([floored])
})

/** An asymmetric blob in a 32 px cell, premultiplied, antialiased by
 * supersampling: the shape a hull mesh follows. */
function blob(): DecodedImage {
  const CELL = 32
  const SUPERSAMPLE = 4
  let data = new Uint8Array(CELL * CELL * 4)
  let inside = (x: number, y: number) => ((x - 12) / 9) ** 2 + ((y - 14) / 11) ** 2 <= 1 || (x - 22) ** 2 + (y - 23) ** 2 <= 25
  for (let y = 0; y < CELL; y++) {
    for (let x = 0; x < CELL; x++) {
      let hits = 0
      for (let sy = 0; sy < SUPERSAMPLE; sy++) for (let sx = 0; sx < SUPERSAMPLE; sx++) if (inside(x + (sx + 0.5) / SUPERSAMPLE, y + (sy + 0.5) / SUPERSAMPLE)) hits++
      let a = hits / SUPERSAMPLE ** 2
      data.set([Math.round(x * 8 * a), Math.round(y * 8 * a), Math.round(128 * a), Math.round(255 * a)], (y * CELL + x) * 4)
    }
  }
  return { width: CELL, height: CELL, data }
}

/** A distance field of a disc, radius 9 in a 32 px cell, the same value
 * in every channel: 0.5 at the edge, FIELD_RANGE texels from 0 to 1. */
function disc(): DecodedImage {
  const CELL = 32
  let data = new Uint8Array(CELL * CELL * 4)
  for (let y = 0; y < CELL; y++) {
    for (let x = 0; x < CELL; x++) {
      let d = Math.hypot(x + 0.5 - 13, y + 0.5 - 15) - 9
      let v = Math.round(Math.min(1, Math.max(0, 0.5 - d / FIELD_RANGE)) * 255)
      data.set([v, v, v, v], (y * CELL + x) * 4)
    }
  }
  return { width: CELL, height: CELL, data }
}

// The distance field's range in texels, and the outline its sprite wears
// in world pixels: the hull push grows by the outline, which a shear
// would shorten without the skew grip.
const FIELD_RANGE = 6
const OUTLINE = 3

type HullCase = { scale: [number, number]; field: boolean }

for (let [name, c] of [
  ["a mirror", { scale: [-1, 1], field: false }],
  ["a shear, with an outline", { scale: [4, 0.4], field: true }],
] as [string, HullCase][]) {
  test(`a hull layer under ${name} draws what a quad layer draws: no clipped edge`, async app => {
    let { hull, quad } = await mounted(app, () => {
      let image = c.field ? disc() : blob()
      let sdf = c.field ? { range: FIELD_RANGE } : undefined
      let meshed = createAtlas(image, { mesh: "hull", sdf, label: "hull-scale-atlas" })
      let plain: Atlas = { texture: meshed.texture, width: meshed.width, height: meshed.height, filter: meshed.filter, sdf: meshed.sdf }
      let draw = (atlas: Atlas, label: string) => {
        let { layer, view } = layerOf(label, atlas)
        let group = addGroup(layer, { x: MID, y: MID, scale: c.scale })
        let sprite = addSprite(layer, { x: 2.3, y: -1.6, w: 9, h: 40, rotation: 0.9, frame: fullFrame(atlas), parent: group })
        if (c.field) layer._outline([sprite], [1, 0, 0, 1], OUTLINE)
        return view
      }
      let hull = draw(meshed, "hull-scale")
      let quad = draw(plain, "quad-scale")
      return { hull, quad, texture: hull.texture }
    })
    await app.frame()
    let h = readTexture(hull.texture).data
    let q = readTexture(quad.texture).data
    let worst = 0
    for (let i = 0; i < q.length; i++) worst = Math.max(worst, Math.abs(h[i]! - q[i]!))
    expect(painted(quad.texture)).toBeGreaterThan(100)
    expect(worst).toBeLessThanOrEqual(CHANNEL_SLACK)
  })
}

test("pick under a mirroring group hits the mirrored sprites, with and without a floor", async app => {
  let { layer, bar, tiny } = await mounted(app, () => {
    let { layer, view } = layerOf("mirror-pick")
    let group = addGroup(layer, { x: MID, y: MID, scale: [-1, 1] })
    let bar = addSprite(layer, { x: 10, y: 0, w: 8, h: 8, parent: group })
    // A one-pixel sprite floored to 16 px, up and to the right in the
    // group's frame: up and to the LEFT on screen.
    let tiny = addSprite(layer, { x: 20, y: -20, w: 1, h: 1, minScreenPx: 16, parent: group })
    return { layer, bar, tiny, texture: view.texture }
  })
  expect(layer.pick(MID - 10, MID)).toEqual([bar])
  expect(layer.pick(MID + 10, MID)).toEqual([])
  expect(layer.pick(MID - 20 + 6, MID - 20)).toEqual([tiny])
  expect(layer.pick(MID - 20 - 6, MID - 20 + 6)).toEqual([tiny])
  expect(layer.pick(MID + 20, MID - 20)).toEqual([])
})

test("a floored sprite under a per-axis group stays drawn at the view's edge by its staged reach", async app => {
  let { view, layer, wide, anchored } = await mounted(app, () => {
    let { layer, view } = layerOf("floor-axis")
    view.setCamera({ zoom: ZOOM_OUT, x: 0, y: 0 })
    let group = addGroup(layer, { x: 0, y: 0, scale: [4, 1] })
    // Centered, PAST_EDGE view pixels past the right edge. The clamp side
    // is the own 1 times the frame's stretch 4: 0.2 px, lifted to the
    // floor, so the quad draws 8 x 2 px (the squash's larger axis counts
    // as zoom) and its left half reaches 2 px back into the view.
    let wide = addSprite(layer, { x: (SIZE + PAST_EDGE) / ZOOM_OUT / 4, y: MID / ZOOM_OUT, w: 1, h: 1, minScreenPx: FLOOR, parent: group })
    // Anchored at its left bottom corner, PAST_EDGE_ANCHORED px left of
    // the left edge: drawn 8 x 2 px to the right of and above its anchor.
    let anchored = addSprite(layer, {
      x: -PAST_EDGE_ANCHORED / ZOOM_OUT / 4,
      y: MID / ZOOM_OUT,
      w: 1,
      h: 1,
      anchorX: 0,
      anchorY: 1,
      minScreenPx: FLOOR,
      parent: group,
    })
    return { view, layer, wide, anchored, texture: view.texture }
  })
  await app.frame()
  expect(alpha(view.texture, SIZE - 1, MID)).toBe(255)
  expect(alpha(view.texture, 1, MID - 1)).toBe(255)
  // The pick's radius is the core's reach too: both hit at their drawn
  // far ends at this zoom.
  expect(view.pick(SIZE - 1.5, MID)).toEqual([wide])
  expect(view.pick(1.5, MID - 1)).toEqual([anchored])
  expect(layer.pick(0, 0, ZOOM_OUT)).toEqual([])
})

// The own-size transition below, and the flip's, ms.
const STRETCH_MS = 1000

test("a floored sprite's staged reach follows a native transition of its own size", async app => {
  let { culled, plain } = await mounted(app, () => {
    let atlas = createAtlas(ATLAS, { label: "floor-motion-atlas" })
    let views = [true, false].map(cull => {
      let { layer, view } = layerOf(`floor-motion-${cull}`, atlas, cull)
      view.setCamera({ zoom: ZOOM_OUT, x: 0, y: 0 })
      // The pose position PAST_EDGE_MOTION px right of the view: 1 x 1 the
      // floored quad is 8 px wide and stays out; widened natively to 3.25
      // x 1 (its side still 1) it is 26 px wide and reaches 3 px in.
      let sprite = addSprite(layer, { x: (SIZE + PAST_EDGE_MOTION) / ZOOM_OUT, y: MID / ZOOM_OUT, w: 1, h: 1, minScreenPx: FLOOR })
      setTransition(sprite, { scale: { duration: STRETCH_MS, curve: "linear" } })
      return { view, sprite }
    })
    return { culled: views[0]!, plain: views[1]!, texture: views[0]!.view.texture }
  })
  await app.frame()
  for (let v of [culled, plain]) setSprite(v.sprite, { w: 4 })
  await app.advance(STRETCH_MS / 4)
  expect(alpha(plain.view.texture, SIZE - 2, MID)).toBe(0)
  expect(alpha(culled.view.texture, SIZE - 2, MID)).toBe(0)
  await app.advance(STRETCH_MS / 2)
  // Mid-flight, with no JS between frames: the quad reaches in, and the
  // culled view draws it because the core staged this pose's reach.
  expect(alpha(plain.view.texture, SIZE - 2, MID)).toBe(255)
  expect(alpha(culled.view.texture, SIZE - 2, MID)).toBe(255)
})

test("the clamp side follows a native transition of the sprite's own size, every frame", async app => {
  let { sprite } = await mounted(app, () => {
    let { layer, view } = layerOf("side-motion")
    let sprite = addSprite(layer, { x: MID, y: MID, w: 4, h: 4, minScreenPx: FLOOR })
    setTransition(sprite, { scale: { duration: STRETCH_MS, curve: "linear" } })
    return { sprite, texture: view.texture }
  })
  await app.frame()
  setSprite(sprite, { h: 1 })
  let m = new Float64Array(16)
  let seen: [side: number, h: number][] = []
  let stop = onFrame(() => {
    spatial.worldMatrix(sprite.node!, m)
    seen.push([spatial.clampSide(sprite.node!), Math.hypot(m[4]!, m[5]!)])
  })
  await app.advance(STRETCH_MS)
  stop()
  expect(seen.length).toBeGreaterThan(10)
  // The own height is the smaller side all the way, frame by frame.
  for (let [side, h] of seen) expect(side).toBeCloseTo(h, DIGITS)
  expect(seen[0]![0]).toBeGreaterThan(seen[seen.length - 1]![0])
})

// The round-2 review's cases, floor FLOOR: the own size, the group scale,
// the zoom, the clamp side, and the drawn rows and columns (null where
// the quad overruns the view or is under a pixel).
type ClampCase = { w: number; h: number; scale: [number, number]; turn: number; zoom: number; side: number; rows: number; cols: number | null }
const CLAMP_CASES: ClampCase[] = [
  { w: 20, h: 10, scale: [1, 1], turn: 0, zoom: 0.1, side: 10, rows: 8, cols: 16 },
  { w: 20, h: 10, scale: [0.1, 1], turn: 0, zoom: 1, side: 10, rows: 10, cols: 2 },
  { w: 20, h: 10, scale: [0.02, 1], turn: 0, zoom: 1, side: 10, rows: 10, cols: null },
  { w: 40, h: 4, scale: [1, 1], turn: 0, zoom: 1, side: 4, rows: 8, cols: null },
  { w: 40, h: 4, scale: [0.1, 1], turn: 0, zoom: 1, side: 4, rows: 8, cols: 8 },
  // Turned 45 degrees under [2, 1]: the sheared quad at the floor's scale
  // 4 spans +-8.5 px across and +-4.2 px down (its corners +-(8.5, 1.4)
  // and +-(2.8, 4.2)).
  { w: 20, h: 10, scale: [2, 1], turn: Math.PI / 4, zoom: 0.1, side: 20, rows: 8, cols: 17 },
]

/** The rows and the columns of the texture that hold paint. */
function extent(texture: TextureId): { rows: number; cols: number } {
  let { data } = readTexture(texture)
  let rows = new Set<number>()
  let cols = new Set<number>()
  for (let y = 0; y < SIZE; y++) {
    for (let x = 0; x < SIZE; x++) {
      if (data[(y * SIZE + x) * 4 + 3]! > 0) (rows.add(y), cols.add(x))
    }
  }
  return { rows: rows.size, cols: cols.size }
}

/** A floored sprite's reach by hand: the far corner of its box through
 * its world 2x2, over the side, at the floor. */
function reachByHand(node: NodeId, side: number): number {
  let m = new Float64Array(16)
  spatial.worldMatrix(node, m)
  let far = 0
  for (let [x, y] of [
    [-0.5, -0.5],
    [0.5, -0.5],
    [-0.5, 0.5],
    [0.5, 0.5],
  ] as const) {
    far = Math.max(far, Math.hypot(m[0]! * x + m[4]! * y, m[1]! * x + m[5]! * y))
  }
  return (far * FLOOR) / side
}

for (let [i, c] of CLAMP_CASES.entries()) {
  test(`the floor answers the zoom, not a squash: ${c.w} x ${c.h} under [${c.scale}]${c.turn ? " turned" : ""} at zoom ${c.zoom}`, async app => {
    let { view, layer, sprite } = await mounted(app, () => {
      let { layer, view } = layerOf(`clamp-case-${i}`)
      view.setCamera({ zoom: c.zoom, x: MID, y: MID, pivotX: MID, pivotY: MID })
      let group = addGroup(layer, { x: MID, y: MID, scale: c.scale })
      let sprite = addSprite(layer, { x: 0, y: 0, w: c.w, h: c.h, rotation: c.turn, minScreenPx: FLOOR, parent: group })
      return { view, layer, sprite, texture: view.texture }
    })
    await app.frame()
    expect(spatial.clampSide(sprite.node!)).toBeCloseTo(c.side, DIGITS)
    expect(spatial.screenReach(sprite.node!)).toBeCloseTo(reachByHand(sprite.node!, c.side), DIGITS)
    let drawn = extent(view.texture)
    if (c.w * Math.abs(c.scale[0]) * c.zoom < 1) {
      // Under a pixel wide: it covers a pixel center or none, and is never
      // taller than its rows.
      expect(drawn.cols).toBeLessThanOrEqual(1)
      expect(drawn.rows).toBeLessThanOrEqual(c.rows + 1)
    } else {
      if (c.rows > 0) expect(Math.abs(drawn.rows - c.rows)).toBeLessThanOrEqual(1)
      if (c.cols !== null) expect(Math.abs(drawn.cols - c.cols)).toBeLessThanOrEqual(1)
    }
    expect(layer.pick(MID, MID, c.zoom)).toEqual([sprite])
  })
}

test("a floored sprite turning over through a flip thins to a line and reopens, never taller than at rest", async app => {
  // 20 x 10 at zoom 0.1 under a floor of 8: 16 x 8 px at rest.
  const ZOOM = 0.1
  const STEPS = 8
  let { view, layer, group, sprite } = await mounted(app, () => {
    let { layer, view } = layerOf("flip")
    view.setCamera({ zoom: ZOOM, x: MID, y: MID, pivotX: MID, pivotY: MID })
    let group = addGroup(layer, { x: MID, y: MID })
    let sprite = addSprite(layer, { x: 0, y: 0, w: 20, h: 10, minScreenPx: FLOOR, parent: group })
    setTransition(group, { scale: { duration: STRETCH_MS, curve: "linear" } })
    return { view, layer, group, sprite, texture: view.texture }
  })
  await app.frame()
  let rest = extent(view.texture)
  expect(Math.abs(rest.rows - 8)).toBeLessThanOrEqual(1)
  expect(Math.abs(rest.cols - 16)).toBeLessThanOrEqual(1)
  setGroup(group, { scale: [-1, 1] })
  for (let k = 1; k <= STEPS; k++) {
    await app.advance(STRETCH_MS / STEPS)
    let now = extent(view.texture)
    expect(now.rows).toBeLessThanOrEqual(rest.rows)
    expect(now.cols).toBeLessThanOrEqual(rest.cols)
    // At the middle (within a frame of it) a line at most a pixel or two
    // wide.
    if (k === STEPS / 2) expect(now.cols).toBeLessThanOrEqual(2)
    if (k === STEPS / 4 || k === (3 * STEPS) / 4) {
      // Half way open (8 x 8 px): the center picks, 6 px across does not.
      expect(layer.pick(MID, MID, ZOOM)).toEqual([sprite])
      expect(layer.pick(MID + 6 / ZOOM, MID, ZOOM)).toEqual([])
    }
  }
  let end = extent(view.texture)
  expect(end).toEqual(rest)
})

test("a floored sprite turning under a squashed group keeps its size: the side does not pulse with the turn", async app => {
  // A floor high enough that the clamp is on and the quad covers many
  // pixels, so its painted area follows its clamp.
  const SPIN_FLOOR = 24
  const ZOOM = 0.1
  // Painted pixels may move with a turn by rasterization alone; the
  // literal larger axis scale would change the area by up to 2x.
  const AREA_SLACK = 0.12
  let { view, sprite } = await mounted(app, () => {
    let { layer, view } = layerOf("spin")
    view.setCamera({ zoom: ZOOM, x: MID, y: MID, pivotX: MID, pivotY: MID })
    let group = addGroup(layer, { x: MID, y: MID, scale: [0.4, 1] })
    let sprite = addSprite(layer, { x: 0, y: 0, w: 20, h: 10, minScreenPx: SPIN_FLOOR, parent: group })
    return { view, sprite, texture: view.texture }
  })
  let sides: number[] = []
  let areas: number[] = []
  for (let k = 0; k < 9; k++) {
    setSprite(sprite, { rotation: k * 0.35 })
    await app.frame()
    sides.push(spatial.clampSide(sprite.node!))
    areas.push(painted(view.texture))
  }
  for (let side of sides) expect(side).toBeCloseTo(sides[0]!, DIGITS)
  for (let area of areas) expect(Math.abs(area - areas[0]!) / areas[0]!).toBeLessThanOrEqual(AREA_SLACK)
})

// The collapsed frames: an unturned group of scale [0, 1], a turned one,
// and an unturned one under a turned group (the turns make the
// determinant float noise, not zero). `line` is the turn of the line the
// subtree collapses onto, away from the y axis.
const COLLAPSED: { name: string; group: number; above: number }[] = [
  { name: "unturned", group: 0, above: 0 },
  { name: "turned", group: 0.17, above: 0 },
  { name: "under a turned group", group: 0, above: 0.41 },
]

for (let c of COLLAPSED) {
  test(`a group of scale 0 on an axis, ${c.name}: nothing draws, pick misses, the body queries meet a flat wall`, async app => {
    let { view, layer, sprite, floored } = await mounted(app, () => {
      let { layer, view } = layerOf("collapsed")
      let top = addGroup(layer, { x: MID, y: MID, rotation: c.above })
      let group = addGroup(layer, { rotation: c.group, scale: [0, 1], parent: top })
      let sprite = addSprite(layer, { x: 0, y: 0, w: 16, h: 16, rotation: 0.4, parent: group })
      let floored = addSprite(layer, { x: 4, y: 10, w: 2, h: 2, rotation: 0.3, minScreenPx: FLOOR, parent: group })
      return { view, layer, sprite, floored, texture: view.texture }
    })
    await app.frame()
    expect(painted(view.texture)).toBe(0)
    // The line runs along the turned y axis; across it is the collapsed x.
    let turn = c.group + c.above
    let across: [number, number] = [Math.cos(turn), Math.sin(turn)]
    for (let handle of [sprite, floored]) {
      let [x, y] = worldPosition(handle)!
      expect(layer.pick(x, y)).toEqual([])
      expect(layer.pick(x, y, ZOOM_OUT)).toEqual([])
      expect(layer.raycast(x - 20 * across[0], y - 20 * across[1], across[0], across[1])).toEqual([])
    }
    let [x, y] = worldPosition(sprite)!
    // Across the line: a flat wall to pickRect, overlap and the mover.
    expect(layer.pickRect(x - 1, y - 1, 2, 2)).toEqual([sprite])
    expect(layer.overlap({ x, y, radius: 1 }).map(o => o.sprite)).toEqual([sprite])
    let moved = layer.moveAndSlide({ x: x - 10 * across[0], y: y - 10 * across[1], radius: 1 }, 20 * across[0], 20 * across[1])
    expect(moved.hits.map(h => h.sprite)).toContain(sprite)
    expect(Math.hypot(moved.motion[0], moved.motion[1])).toBeLessThan(10)
    // Off the line, inside the rect the sprite would cover: nothing.
    expect(layer.overlap({ x: x + 4 * across[0], y: y + 4 * across[1], radius: 1 })).toEqual([])
  })
}

test("a tiny but honest group scale still draws its pose and picks", async app => {
  let { layer, sprite, floored } = await mounted(app, () => {
    let { layer, view } = layerOf("tiny-scale")
    let group = addGroup(layer, { x: MID, y: MID, rotation: 0.17, scale: [1e-6, 1] })
    let sprite = addSprite(layer, { x: 0, y: 0, w: 16, h: 16, rotation: 0.4, parent: group })
    let floored = addSprite(layer, { x: 0, y: 10, w: 2, h: 2, rotation: 0.3, minScreenPx: 1, parent: group })
    return { layer, sprite, floored, texture: view.texture }
  })
  let [x, y] = worldPosition(sprite)!
  expect(layer.pick(x, y)).toContain(sprite)
  let [fx, fy] = worldPosition(floored)!
  expect(layer.pick(fx, fy)).toContain(floored)
})

test("a denormal own size leaves the floored reach a number: the pick and the queries stay finite", async app => {
  let { layer, sprite } = await mounted(app, () => {
    let { layer, view } = layerOf("denormal")
    // Its own width a denormal length: the side with it, so the reach's
    // quotient overflows and the core's bound holds it.
    let sprite = addSprite(layer, { x: MID, y: MID, w: 1e-310, h: 10, minScreenPx: FLOOR })
    return { layer, sprite, texture: view.texture }
  })
  await app.frame()
  let reach = spatial.screenReach(sprite.node!)
  expect(Number.isFinite(reach)).toBe(true)
  expect(reach).toBeGreaterThan(0)
  expect(() => layer.pick(MID, MID)).not.toThrow()
  expect(layer.pick(MID, MID)).toEqual([sprite])
})

test("overlap and moveAndSlide against a sprite under a mirrored group push out along the mirrored normal", async app => {
  let { plain, mirrored } = await mounted(app, () => {
    let atlas = createAtlas(ATLAS, { label: "mirror-collide-atlas" })
    let plain = layerOf("collide-plain", atlas)
    let mirrored = layerOf("collide-mirrored", atlas)
    let pairs: [SpriteLayerHandle, GroupOptions["scale"]][] = [
      [plain.layer, 1],
      [mirrored.layer, [-1, 1]],
    ]
    for (let [l, scale] of pairs) {
      let group = addGroup(l, { x: 100, y: 100, scale })
      addSprite(l, { x: 20, y: 4, w: 20, h: 12, rotation: 0.4, parent: group })
    }
    return { plain: plain.layer, mirrored: mirrored.layer, texture: plain.view.texture }
  })
  // A circle over the plain sprite's top edge, about 2 px deep, and its
  // mirror.
  let a = plain.overlap({ x: 126, y: 98, radius: 4 })
  let b = mirrored.overlap({ x: 200 - 126, y: 98, radius: 4 })
  expect(a.length).toBe(1)
  expect(b.length).toBe(1)
  expect(b[0]!.depth).toBeCloseTo(a[0]!.depth, DIGITS)
  expect(b[0]!.normal).toBeCloseTo([-a[0]!.normal[0], a[0]!.normal[1]], DIGITS)
  expect(b[0]!.point).toBeCloseTo([200 - a[0]!.point[0], a[0]!.point[1]], DIGITS)
  // A body falling onto it lands on the mirrored slope.
  let ma = plain.moveAndSlide({ x: 126, y: 84, radius: 3 }, -4, 16)
  let mb = mirrored.moveAndSlide({ x: 200 - 126, y: 84, radius: 3 }, 4, 16)
  expect(ma.hits.length).toBeGreaterThan(0)
  expect(mb.floor).toBeCloseTo([-ma.floor![0], ma.floor![1]], DIGITS)
  expect(mb.motion).toBeCloseTo([-ma.motion[0], ma.motion[1]], DIGITS)
})

/** The node's world 2x2 and translation: [m0, m1, m4, m5, tx, ty]. */
function plane(node: NodeId): number[] {
  let m = new Float64Array(16)
  spatial.worldMatrix(node, m)
  return [m[0]!, m[1]!, m[4]!, m[5]!, m[12]!, m[13]!]
}

test("keepWorld out of a mirrored group keeps the world matrix; out of a sheared frame it drops the shear alone", async app => {
  let { layer } = await mounted(app, () => {
    let { layer, view } = layerOf("keep-world")
    return { layer, texture: view.texture }
  })
  // A sprite under a turned, mirrored group: re-homed to the root, its
  // world matrix is the same.
  let group = addGroup(layer, { x: 50, y: 40, rotation: 0.3, scale: [-1, 1] })
  let sprite = addSprite(layer, { x: 10, y: 5, w: 8, h: 4, rotation: 0.2, parent: group })
  let before = plane(sprite.node!)
  setParent(sprite, null, { keepWorld: true })
  let after = plane(sprite.node!)
  for (let k = 0; k < before.length; k++) expect(after[k]!).toBeCloseTo(before[k]!, DIGITS)
  // A mirrored group re-homed: the mirror on y with half a turn more.
  let outer = addGroup(layer, { x: 10, y: 10 })
  let inner = addGroup(layer, { x: 5, y: 0, rotation: 0.1, scale: [-1, 1], parent: outer })
  let held = plane(inner.node)
  setParent(inner, null, { keepWorld: true })
  expect(inner._scaleX).toBeCloseTo(1, DIGITS)
  expect(inner._scaleY).toBeCloseTo(-1, DIGITS)
  let kept = plane(inner.node)
  for (let k = 0; k < held.length; k++) expect(kept[k]!).toBeCloseTo(held[k]!, DIGITS)
  // Out of a sheared frame: position, the x axis' turn and both axis
  // lengths stay; the y axis comes back to a right angle.
  let stretch = addGroup(layer, { x: 20, y: 30, scale: [2, 1] })
  let leaning = addSprite(layer, { x: 3, y: 4, w: 6, h: 3, rotation: 0.5, parent: stretch })
  let [a, b, c, d, tx, ty] = plane(leaning.node!)
  setParent(leaning, null, { keepWorld: true })
  let [a2, b2, c2, d2, tx2, ty2] = plane(leaning.node!)
  expect([tx2!, ty2!]).toBeCloseTo([tx!, ty!], DIGITS)
  expect([a2!, b2!]).toBeCloseTo([a!, b!], DIGITS)
  expect(Math.hypot(c2!, d2!)).toBeCloseTo(Math.hypot(c!, d!), DIGITS)
  expect(a2! * c2! + b2! * d2!).toBeCloseTo(0, DIGITS)
  expect(Math.abs(a! * c! + b! * d!)).toBeGreaterThan(1)
})

test("a group's scale is a finite number or a pair of them; anything else throws and writes nothing", async app => {
  let { layer } = await mounted(app, () => {
    let { layer, view } = layerOf("scale-check")
    return { layer, texture: view.texture }
  })
  let bad: unknown[] = [[1], [1, 2, 3], NaN, Infinity, [1, NaN], "2", [1, "2"]]
  for (let scale of bad) {
    expect(() => addGroup(layer, { scale: scale as number })).toThrow(/scale/)
  }
  let group = addGroup(layer, { x: 1, scale: [2, 3] })
  expect([group._scaleX, group._scaleY]).toEqual([2, 3])
  for (let scale of bad) {
    expect(() => setGroup(group, { x: 9, scale: scale as number })).toThrow(/scale/)
  }
  expect(group._x).toBe(1)
  expect([group._scaleX, group._scaleY]).toEqual([2, 3])
  setGroup(group, { scale: -0.5 })
  expect([group._scaleX, group._scaleY]).toEqual([-0.5, -0.5])
  setGroup(group, { scale: [0, 4] })
  expect([group._scaleX, group._scaleY]).toEqual([0, 4])
})

test("<Group scale={[-1, 1]}> mirrors its sprites", async app => {
  let group!: SpriteGroup
  let sprite!: SpriteHandle
  await app.mount(() => {
    let atlas = createAtlas(ATLAS, { label: "group-component-atlas" })
    return (
      <SpriteLayer atlases={[atlas]} width={SIZE} height={SIZE} label="group-component">
        <Group x={MID} y={MID} scale={[-1, 1]} ref={g => (group = g)}>
          <Sprite x={10} y={4} w={6} h={6} frame={fullFrame(atlas)} ref={s => (sprite = s)} />
        </Group>
      </SpriteLayer>
    )
  })
  await app.settle()
  expect([group._scaleX, group._scaleY]).toEqual([-1, 1])
  expect(worldPosition(sprite)).toBeCloseTo([MID - 10, MID + 4], DIGITS)
})
