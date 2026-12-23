// The sprite material's anchor (anchorX/anchorY, the per-entry uAnchor),
// pinned against a running scene: a sprite anchored at its bottom center
// stands on its position - its quad drawn above it - under both billboard
// modes, with and without a screen-size floor (which scales about the
// anchor); `scene.pick` hits the drawn quad; a per-mesh uAnchor override
// moves one sprite; an anchor past the float32 range is refused before
// anything moves; frustum culling keeps a sprite whose quad is in view
// while its position is not; the core's box follows the sprite's scale (a
// wide quad seen along its width draws with culling on, a scale write
// moves the box); every sprite picks by its quad, a centered one included;
// a floor written as a per-mesh param picks beyond the box; a sprite
// whose material turns no quad picks by its plane, and a screen-size
// param on it is no floor; a scale write after a zero axis brings the
// box back; a uniform and an aspect scale write each move the box; an
// anchor write moves it; and the option is validated. Mirrors
// @solidrt/2d's and core's anchor.test.tsx. GPU state
// throughout, so this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { glsl, readTexture } from "@solidrt/core/gpu"
import { add, createScene, createSprite, setMaterial, setMeshParams, setTransform, shaderMaterial, sprite, unlit } from "../src/index.ts"
import type { Material, SceneHandle, Vec3 } from "../src/index.ts"

const SIZE = 128
// A camera at this distance with a 90 degree vertical fov covers 2 x DEPTH
// world units over SIZE pixels: 8 pixels per unit on the z = 0 plane.
const DEPTH = 8
const FOV = 90
const PX_PER_UNIT = SIZE / (2 * DEPTH)
// The floor a floored sprite here uses, pixels: twice the unit quad's 8.
const FLOOR = 16
// Pixel slack on an edge of the painted box: a quad edge on a pixel
// boundary rasterizes either way.
const SLACK = 1
// Red above this reads as the white sprite over the dark clear.
const LIT = 128

type Box = { x0: number; y0: number; x1: number; y1: number }

async function mounted(app: TestApp, material: Material, position: Vec3 = [0, 0, 0], scale: Vec3 = [1, 1, 1]) {
  let scene!: SceneHandle
  let mesh!: ReturnType<typeof createSprite>
  await app.mount(() => {
    scene = createScene(SIZE, SIZE, { clearColor: [0.07, 0.07, 0.1, 1], label: "sprite-anchor" })
    scene.setCamera({ fov: FOV, position: [0, 0, DEPTH], target: [0, 0, 0] })
    mesh = createSprite(material)
    setTransform(mesh, { position, scale })
    add(scene.root, mesh)
    return <texture src={scene.texture} width={SIZE} height={SIZE} />
  })
  await app.frame()
  return { scene, mesh }
}

/** The box of the lit pixels, x1/y1 exclusive; null when nothing is lit. */
function lit(scene: SceneHandle): Box | null {
  let { width, height, data } = readTexture(scene.texture)
  let box: Box | null = null
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (data[(y * width + x) * 4]! <= LIT) continue
      if (box === null) box = { x0: x, y0: y, x1: x + 1, y1: y + 1 }
      box.x0 = Math.min(box.x0, x)
      box.y0 = Math.min(box.y0, y)
      box.x1 = Math.max(box.x1, x + 1)
      box.y1 = Math.max(box.y1, y + 1)
    }
  }
  return box
}

function expectBox(got: Box | null, want: Box): void {
  if (got === null) throw new Error(`nothing painted, want ${JSON.stringify(want)}`)
  for (let key of ["x0", "y0", "x1", "y1"] as const) {
    if (Math.abs(got[key] - want[key]) > SLACK) throw new Error(`painted ${JSON.stringify(got)}, want ${JSON.stringify(want)}`)
  }
}

let standing = (extra: Parameters<typeof sprite>[0] = {}) => sprite({ color: [1, 1, 1], transparent: false, anchorX: 0.5, anchorY: 1, ...extra })

const MID = SIZE / 2
// The unit quad standing on the view's center: 8 px wide, its bottom edge
// on the center row.
const STANDING: Box = { x0: MID - PX_PER_UNIT / 2, y0: MID - PX_PER_UNIT, x1: MID + PX_PER_UNIT / 2, y1: MID }

test("a sprite anchored at its bottom center stands on its position under both billboard modes", async app => {
  let { scene, mesh } = await mounted(app, standing())
  expectBox(lit(scene), STANDING)
  setMaterial(mesh, standing({ billboard: "fixed-y" }))
  await app.frame()
  expectBox(lit(scene), STANDING)
})

test("a floor scales the quad about the anchor, and pick hits the drawn quad", async app => {
  let { scene, mesh } = await mounted(app, standing({ minScreenPx: FLOOR }))
  // 16 px wide and tall, still standing on the center.
  expectBox(lit(scene), { x0: MID - FLOOR / 2, y0: MID - FLOOR, x1: MID + FLOOR / 2, y1: MID })
  expect(scene.pick(MID, MID - FLOOR + 2).map(h => h.mesh)).toEqual([mesh])
  expect(scene.pick(MID + FLOOR / 2 - 2, MID - 2).map(h => h.mesh)).toEqual([mesh])
  // Below the position, where a centered quad would reach: nothing.
  expect(scene.pick(MID, MID + 4)).toEqual([])
  // The fixed-y quad draws and picks the same.
  setMaterial(mesh, standing({ minScreenPx: FLOOR, billboard: "fixed-y" }))
  await app.frame()
  expectBox(lit(scene), { x0: MID - FLOOR / 2, y0: MID - FLOOR, x1: MID + FLOOR / 2, y1: MID })
  expect(scene.pick(MID, MID - FLOOR + 2).map(h => h.mesh)).toEqual([mesh])
  expect(scene.pick(MID, MID + 4)).toEqual([])
})

test("an unfloored anchored sprite picks inside its drawn quad and nowhere else", async app => {
  let { scene, mesh } = await mounted(app, standing())
  expect(scene.pick(MID, MID - PX_PER_UNIT + 2).map(h => h.mesh)).toEqual([mesh])
  // Below its feet and beside the quad: inside the index box (the cube
  // about the position through the quad's farthest corner, half extent
  // hypot(0.5, 1), about 9 px here), outside the drawn quad.
  expect(scene.pick(MID, MID + 4)).toEqual([])
  expect(scene.pick(MID + PX_PER_UNIT / 2 + 2, MID - 4)).toEqual([])
  // The world-space raycast keeps the index's answer: the ray below the
  // feet meets the cube.
  expect(scene.raycast([0, -0.5, DEPTH], [0, 0, -1]).map(h => h.mesh)).toEqual([mesh])
  // A fixed-y sprite's box is the upright column the quad sweeps as it
  // yaws, from its feet up: the same ray passes under it.
  setMaterial(mesh, standing({ billboard: "fixed-y" }))
  await app.frame()
  expect(scene.raycast([0, -0.5, DEPTH], [0, 0, -1])).toEqual([])
  expect(scene.raycast([0, 0.5, DEPTH], [0, 0, -1]).map(h => h.mesh)).toEqual([mesh])
})

test("a per-mesh uAnchor overrides the material's", async app => {
  let { scene, mesh } = await mounted(app, sprite({ color: [1, 1, 1], transparent: false }))
  // The material's default: the center.
  expectBox(lit(scene), { x0: MID - PX_PER_UNIT / 2, y0: MID - PX_PER_UNIT / 2, x1: MID + PX_PER_UNIT / 2, y1: MID + PX_PER_UNIT / 2 })
  // Hung from its top-left corner.
  setMeshParams(mesh, { uAnchor: [0, 0] })
  await app.frame()
  expectBox(lit(scene), { x0: MID, y0: MID, x1: MID + PX_PER_UNIT, y1: MID + PX_PER_UNIT })
})

test("frustum culling keeps a sprite whose quad is in view while its position is not", async app => {
  // Anchored three heights below its quad's top (anchorY 3), a 1 x 2 quad
  // at y = -12 spans y -8..-6: the bottom 16 rows of the view. Centered,
  // its box (and its quad) would lie wholly below the view.
  let { scene } = await mounted(app, sprite({ color: [1, 1, 1], transparent: false, anchorX: 0.5, anchorY: 3 }), [0, -12, 0], [1, 2, 1])
  expectBox(lit(scene), { x0: MID - PX_PER_UNIT / 2, y0: SIZE - 2 * PX_PER_UNIT, x1: MID + PX_PER_UNIT / 2, y1: SIZE })
})

test("the anchor is validated, and null is the center", async app => {
  await app.mount(() => <view />)
  expect(() => sprite({ anchorX: Number.NaN })).toThrow(/anchorX/)
  expect(() => sprite({ anchorY: Number.POSITIVE_INFINITY })).toThrow(/anchorY/)
  expect(sprite({ anchorX: null, anchorY: null }).params.uAnchor).toEqual([0.5, 0.5])
})

test("an anchor finite as a number but not as a 32-bit float is refused before anything moves", async app => {
  // 1e39 is a finite number past the float32 range the uniform and the
  // core's billboard rect hold it in.
  const PAST_F32 = 1e39
  let { scene, mesh } = await mounted(app, sprite({ color: [1, 1, 1], transparent: false }))
  let centered = { x0: MID - PX_PER_UNIT / 2, y0: MID - PX_PER_UNIT / 2, x1: MID + PX_PER_UNIT / 2, y1: MID + PX_PER_UNIT / 2 }
  expect(() => sprite({ anchorX: PAST_F32 })).toThrow(/anchorX and anchorY must be finite numbers/)
  expect(() => sprite({ anchorY: -PAST_F32 })).toThrow(/anchorX and anchorY must be finite numbers/)
  expect(() => setMeshParams(mesh, { uAnchor: [PAST_F32, 0.5] })).toThrow(/uAnchor must be \[x, y\] of finite numbers/)
  // Nothing moved: no params kept, the scene draws and picks the sprite
  // as before.
  expect(mesh._params).toBe(null)
  await app.frame()
  expectBox(lit(scene), centered)
  expect(scene.pick(MID, MID).map(h => h.mesh)).toEqual([mesh])
  expect(scene.raycast([0, 0, DEPTH], [0, 0, -1]).map(h => h.mesh)).toEqual([mesh])
})

test("a per-mesh uAnchor is checked finite, and a wrong one moves nothing", async app => {
  let { scene, mesh } = await mounted(app, sprite({ color: [1, 1, 1], transparent: false }))
  let centered = { x0: MID - PX_PER_UNIT / 2, y0: MID - PX_PER_UNIT / 2, x1: MID + PX_PER_UNIT / 2, y1: MID + PX_PER_UNIT / 2 }
  for (let wrong of [[Number.NaN, 0], [0, Number.POSITIVE_INFINITY], [0.5], 0.5]) {
    expect(() => setMeshParams(mesh, { uAnchor: wrong as [number, number] })).toThrow(/uAnchor must be \[x, y\] of finite numbers/)
  }
  await app.frame()
  expectBox(lit(scene), centered)
  // A finite point outside the quad is valid.
  setMeshParams(mesh, { uAnchor: [2, -1] })
})

// Seen from the side, along +x: the camera at [SIDE_DEPTH, 0, 0] with a
// fov whose half-height is a quarter of the depth covers 8 world units
// over SIZE pixels at x = 0, 16 pixels per unit. Its right points to -z,
// so a point at z sits at column MID - z * SIDE_PX_PER_UNIT.
const SIDE_DEPTH = 16
const SIDE_FOV = (2 * Math.atan(1 / 4) * 180) / Math.PI
const SIDE_PX_PER_UNIT = 16
// A wide quad's width, world units: scale [WIDE, 1, 1].
const WIDE = 16

async function sideView(app: TestApp, material: Material, position: Vec3, scale: Vec3) {
  let view = await mounted(app, material, position, scale)
  view.scene.setCamera({ fov: SIDE_FOV, position: [SIDE_DEPTH, 0, 0], target: [0, 0, 0] })
  await app.frame()
  return view
}

let plain = (extra: Parameters<typeof sprite>[0] = {}) => sprite({ color: [1, 1, 1], transparent: false, ...extra })

// One unit tall about the center row; from the left edge to column `x1`.
let sideBox = (x1: number): Box => ({ x0: 0, y0: MID - SIDE_PX_PER_UNIT / 2, x1, y1: MID + SIDE_PX_PER_UNIT / 2 })

test("the index box holds a wide quad turned along its scale: it draws with culling on, and pick tests the quad", async app => {
  // Hung from its left edge at z = 8 and 8 wide: the quad runs along the
  // camera's right from z = 8 to z = 0, and the view shows z 4..-4, so
  // it fills columns 0..64. A cube about the position that does not
  // follow the scale (half extent 1.1 on z) lies wholly out of view; the
  // core's cube is hypot(8, 0.5) about the position.
  let { scene, mesh } = await sideView(app, plain({ anchorX: 0 }), [0, 0, 8], [WIDE / 2, 1, 1])
  expect(mesh.frustumCulled).toBe(true)
  expectBox(lit(scene), sideBox(MID))
  expect(scene.pick(MID / 2, MID).map(h => h.mesh)).toEqual([mesh])
  // Above the quad: inside the box (a reach of 8 units about the position
  // on every axis), outside the drawn quad.
  expect(scene.pick(MID / 2, MID - SIDE_PX_PER_UNIT)).toEqual([])
})

test("a centered wide sprite draws and picks where the unit box would cull it", async app => {
  // Centered at z = 10, 16 wide: the quad spans z 2..18, its z 2..4 in
  // view, columns 0..32.
  let { scene, mesh } = await sideView(app, plain(), [0, 0, 10], [WIDE, 1, 1])
  expectBox(lit(scene), sideBox(2 * SIDE_PX_PER_UNIT))
  let [hit] = scene.pick(SIDE_PX_PER_UNIT, MID)
  expect(hit!.mesh).toBe(mesh)
  // A centered sprite picks by its quad too: the hit carries the quad's
  // normal, facing the camera, and above the quad is a miss.
  expect(hit!.normal.map(x => Number(x.toFixed(3)) + 0)).toEqual([1, 0, 0])
  expect(scene.pick(SIDE_PX_PER_UNIT, MID - SIDE_PX_PER_UNIT)).toEqual([])
})

test("a scale write moves the sprite's box", async app => {
  // A unit quad at z = 10 lies out of view; stretched to 16 wide it
  // reaches into it, which the box of the unit quad would cull. The core
  // derives the box from the new pose at the flush.
  let { scene, mesh } = await sideView(app, plain(), [0, 0, 10], [1, 1, 1])
  expect(lit(scene)).toBe(null)
  setTransform(mesh, { scale: [WIDE, 1, 1] })
  await app.frame()
  expectBox(lit(scene), sideBox(2 * SIDE_PX_PER_UNIT))
  expect(scene.pick(SIDE_PX_PER_UNIT, MID).map(h => h.mesh)).toEqual([mesh])
})

test("a floor written as a per-mesh param picks the floored quad beyond the box", async app => {
  let { scene, mesh } = await mounted(app, plain())
  // The unit quad is 8 px; 12 px off the center lies outside it and its
  // box.
  expect(scene.pick(MID + 12, MID)).toEqual([])
  setMeshParams(mesh, { uScreenPx: [4 * PX_PER_UNIT, 0] })
  await app.frame()
  expect(scene.pick(MID + 12, MID).map(h => h.mesh)).toEqual([mesh])
  setMeshParams(mesh, { uScreenPx: [0, 0] })
  await app.frame()
  expect(scene.pick(MID + 12, MID)).toEqual([])
})

test("a sprite drawn with a material that turns no quad picks by its plane", async app => {
  // An unlit material draws the unit plane in its node's plane: there is
  // no camera-facing quad to test, and the node carries the plane's shape
  // like any mesh. Diagonally 5 px off the center (0.6 to 0.7 units) lies
  // outside the plane and inside the cube a billboard bound would be (half
  // extent hypot(0.5, 0.5), about 0.71 units): a miss; 2 px off the center
  // is a triangle hit with a face.
  let { scene, mesh } = await mounted(app, unlit({ color: [1, 1, 1] }))
  expect(scene.pick(MID + 5, MID - 5)).toEqual([])
  let [hit] = scene.pick(MID + 2, MID - 2)
  expect(hit!.mesh).toBe(mesh)
  expect(hit!.face).not.toBe(undefined)
  // The same sprite with a sprite material picks by its quad: no face.
  setMaterial(mesh, plain())
  await app.frame()
  expect(scene.pick(MID + 5, MID - 5)).toEqual([])
  expect(scene.pick(MID + 2, MID - 2)[0]!.face).toBe(undefined)
})

// A custom material with a uniform of its own named uScreenPx: it draws
// the unit plane in its node's plane, white, and turns no quad.
let ownScreenPx = () =>
  shaderMaterial({
    vertex: glsl`
      in vec3 aPos;
      uniform mat4 uModel;
      uniform mat4 uViewProj;
      void main() { gl_Position = uViewProj * uModel * vec4(aPos, 1.0); }
    `,
    fragment: glsl`
      uniform vec2 uScreenPx;
      void main() { fragColor = vec4(1.0, 1.0, 1.0, uScreenPx.x >= 0.0 ? 1.0 : 0.5); }
    `,
    params: { uScreenPx: [0, 0] },
  })

test("a screen-size param on a material that turns no quad is no floor: culling stays on, the pick tests the plane", async app => {
  // The material's uScreenPx is its own: it clamps nothing. 12 px off the
  // center lies outside the plane, and inside the quad a 32 px floor would
  // draw.
  let { scene, mesh } = await mounted(app, ownScreenPx())
  setMeshParams(mesh, { uScreenPx: [4 * PX_PER_UNIT, 0] })
  await app.frame()
  expect(mesh.frustumCulled).toBe(true)
  expect(scene.pick(MID + 12, MID)).toEqual([])
  expect(scene.pick(MID + 2, MID).map(h => h.mesh)).toEqual([mesh])
})

test("a scale write after a zero axis brings the sprite's box back", async app => {
  // Centered at z = 10 and 16 wide, the quad spans z 2..18: its z 2..4 in
  // view (as in the centered wide sprite above).
  let { scene, mesh } = await sideView(app, plain(), [0, 0, 10], [WIDE, 1, 1])
  expectBox(lit(scene), sideBox(2 * SIDE_PX_PER_UNIT))
  // A zero x scale: no quad, and a cube of the quad's height alone.
  setTransform(mesh, { scale: [0, 1, 1] })
  await app.frame()
  expect(lit(scene)).toBe(null)
  // Back to 16 wide: the box is derived from the pose again (kept, it would
  // reach 0.5 units along z where the quad reaches 8, and culling would
  // hide the quad).
  setTransform(mesh, { scale: [WIDE, 1, 1] })
  await app.frame()
  expectBox(lit(scene), sideBox(2 * SIDE_PX_PER_UNIT))
  expect(scene.pick(SIDE_PX_PER_UNIT, MID).map(h => h.mesh)).toEqual([mesh])
})

test("a uniform scale write and an aspect write each move the index box", async app => {
  let { scene, mesh } = await sideView(app, plain(), [0, 0, 10], [1, 1, 1])
  // Twice the unit quad: the box doubles with it; still out of view.
  setTransform(mesh, { scale: [2, 2, 2] })
  await app.frame()
  expect(lit(scene)).toBe(null)
  // 16 wide at the same height: the box reaches the view with the quad.
  setTransform(mesh, { scale: [WIDE, 2, 2] })
  await app.frame()
  expect(lit(scene)).not.toBe(null)
  expect(scene.pick(SIDE_PX_PER_UNIT, MID).map(h => h.mesh)).toEqual([mesh])
})

test("an anchor write after a scale write moves the sprite's box", async app => {
  // Centered at z = 11 and 8 wide, the quad spans z 7..15 and its box
  // 6.97..15.03 (its x reach too, 4.03 units, where the view is 5 units
  // wide on each side): out of view (the view shows z 4..-4 at x = 0).
  let { scene, mesh } = await sideView(app, plain(), [0, 0, 11], [1, 1, 1])
  setTransform(mesh, { scale: [WIDE / 2, 1, 1] })
  await app.frame()
  expect(lit(scene)).toBe(null)
  // Hung from its left edge, the quad spans z 11..3 (columns 0..16) and
  // its box (half extent hypot(8, 0.5)) reaches z 2.98.
  setMeshParams(mesh, { uAnchor: [0, 0.5] })
  await app.frame()
  expect(mesh.frustumCulled).toBe(true)
  expectBox(lit(scene), sideBox(SIDE_PX_PER_UNIT))
})
