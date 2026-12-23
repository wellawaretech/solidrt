// A billboard sprite's bound is the spatial core's, derived from the pose
// at every flush that moves it, pinned against a running scene: a sprite
// under a non-uniformly scaled group draws, culls and picks by its whole
// quad; a scale the core animates between two aspects (no JS write in
// flight) carries the quad into view; a z scale of 0 draws, picks and
// answers a ray by the cube; a
// fixed-y sprite anchored under its quad keeps drawing under a ceiling
// that shrinks it toward its position; a fixed-y sprite collides and
// answers rays as its upright column where a full one is a cube; a
// mirrored scale and a turned sprite answer as the plain one; a sprite
// mesh whose material turns no quad picks by its plane's triangles; and
// flux:spatial's setBillboardBounds is validated. GPU state throughout,
// so this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { readTexture } from "@solidrt/core/gpu"
import * as spatial from "flux:spatial"
import { add, createGroup, createScene, createSprite, getTransform, setMaterial, setTransform, setTransition, sprite, unlit } from "../src/index.ts"
import type { Material, MeshNode as Mesh, SceneHandle, SceneNode, Vec3 } from "../src/index.ts"

const SIZE = 128
const MID = SIZE / 2
// A camera at this distance with a 90 degree vertical fov covers 2 x DEPTH
// world units over SIZE pixels: 8 pixels per unit on the z = 0 plane.
const DEPTH = 8
const FOV = 90
const PX_PER_UNIT = SIZE / (2 * DEPTH)
// Seen from the side, along +x: the camera at [SIDE_DEPTH, 0, 0] with a
// fov whose half-height is a quarter of the depth covers 8 world units
// over SIZE pixels at x = 0, 16 pixels per unit. Its right points to -z,
// so a point at z sits at column MID - z * SIDE_PX_PER_UNIT.
const SIDE_DEPTH = 16
const SIDE_FOV = (2 * Math.atan(1 / 4) * 180) / Math.PI
const SIDE_PX_PER_UNIT = 16
// The z the side view's edge column 0 shows at x = 0.
const EDGE_Z = 4
// Pixel slack on an edge of the painted box: a quad edge on a pixel
// boundary rasterizes either way.
const SLACK = 1
// Red above this reads as the white sprite over the dark clear.
const LIT = 128
// Decimals a hit distance is compared to.
const DIGITS = 4

type Box = { x0: number; y0: number; x1: number; y1: number }

let plain = (extra: Parameters<typeof sprite>[0] = {}) => sprite({ color: [1, 1, 1], transparent: false, ...extra })

/** A scene looking down -z from DEPTH, with one sprite under a group. */
async function mounted(app: TestApp, material: Material, at: { position?: Vec3; scale?: Vec3; group?: Vec3 } = {}) {
  let scene!: SceneHandle
  let mesh!: Mesh
  let group!: SceneNode
  await app.mount(() => {
    scene = createScene(SIZE, SIZE, { clearColor: [0.07, 0.07, 0.1, 1], label: "sprite-bound" })
    scene.setCamera({ fov: FOV, position: [0, 0, DEPTH], target: [0, 0, 0] })
    group = createGroup()
    setTransform(group, { scale: at.group ?? [1, 1, 1] })
    add(scene.root, group)
    mesh = createSprite(material)
    setTransform(mesh, { position: at.position ?? [0, 0, 0], scale: at.scale ?? [1, 1, 1] })
    add(group, mesh)
    return <texture src={scene.texture} width={SIZE} height={SIZE} />
  })
  await app.frame()
  return { scene, mesh, group }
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

let meshes = (hits: { mesh: Mesh }[]) => hits.map(h => h.mesh)
let rounded = (x: number) => Number(x.toFixed(DIGITS))

test("a sprite under a group scaled on x draws, culls and picks by its whole quad", async app => {
  // From the side: the group's x scale of 8 is the quad's width, along the
  // camera's right (-z). At z = 7.5 the quad spans z 3.5..11.5, its z
  // 3.5..4 in view (columns 0..8). A box that follows only the sprite's
  // own scale (a cube of 0.71 about the position on z) lies wholly out of
  // view; the core's cube (half extent hypot(4, 0.5)) reaches it.
  let { scene, mesh } = await mounted(app, plain(), { position: [0, 0, 7.5], group: [8, 1, 1] })
  scene.setCamera({ fov: SIDE_FOV, position: [SIDE_DEPTH, 0, 0], target: [0, 0, 0] })
  await app.frame()
  expect(mesh.frustumCulled).toBe(true)
  expect(scene.cullState(mesh)).toBe("on")
  expectBox(lit(scene), { x0: 0, y0: MID - SIDE_PX_PER_UNIT / 2, x1: SIDE_PX_PER_UNIT / 2, y1: MID + SIDE_PX_PER_UNIT / 2 })
  expect(meshes(scene.pick(SIDE_PX_PER_UNIT / 4, MID))).toEqual([mesh])
})

test("a scale the core animates between two aspects carries the quad into view in flight", async app => {
  // From the side: the sprite's own x scale is the quad's width, along the
  // camera's right (-z). At z = 5.5 its scale tweens natively from 8 wide
  // to the unit quad: no JS writes it in flight. A box written for the
  // scale written last (the unit cube, half extent 0.71 on z, carried by
  // the matrix the core animates: z 4.79..6.21) lies wholly out of view;
  // the quad in flight (3.8 wide at 600 ms) reaches z 3.6, the view's
  // edge at z 4 its last columns.
  const DURATION = 1000
  const IN_FLIGHT = 600
  let { scene, mesh } = await mounted(app, plain(), { position: [0, 0, 5.5], scale: [8, 1, 1] })
  scene.setCamera({ fov: SIDE_FOV, position: [SIDE_DEPTH, 0, 0], target: [0, 0, 0] })
  await app.frame()
  setTransition(mesh, { scale: { duration: DURATION, curve: "linear" } })
  setTransform(mesh, { scale: [1, 1, 1] })
  await app.advance(IN_FLIGHT)
  let width = getTransform(mesh).scale[0]
  expect(width).toBeGreaterThan(1)
  expect(width).toBeLessThan(8)
  // The quad's near edge at z = 5.5 - width / 2, column (4 - z) * 16.
  let edge = (EDGE_Z - (5.5 - width / 2)) * SIDE_PX_PER_UNIT
  expect(scene.cullState(mesh)).toBe("on")
  expectBox(lit(scene), { x0: 0, y0: MID - SIDE_PX_PER_UNIT / 2, x1: edge, y1: MID + SIDE_PX_PER_UNIT / 2 })
  expect(meshes(scene.pick(edge / 2, MID))).toEqual([mesh])
})

test("a sprite with a z scale of 0 draws, picks and answers a ray by its cube", async app => {
  // From the side: 2 wide along the camera's right (-z) at z = 4.6, the
  // quad spans z 3.6..5.6, its z 3.6..4 in view. A box carried by the
  // matrix with the zero axis is flat on z at 4.6, out of view; the core's
  // cube (half extent hypot(1, 0.5)) about the position is not.
  let { scene, mesh } = await mounted(app, plain(), { position: [0, 0, 4.6], scale: [2, 1, 0] })
  scene.setCamera({ fov: SIDE_FOV, position: [SIDE_DEPTH, 0, 0], target: [0, 0, 0] })
  await app.frame()
  let edge = (EDGE_Z - 3.6) * SIDE_PX_PER_UNIT
  expect(scene.cullState(mesh)).toBe("on")
  expectBox(lit(scene), { x0: 0, y0: MID - SIDE_PX_PER_UNIT / 2, x1: edge, y1: MID + SIDE_PX_PER_UNIT / 2 })
  expect(meshes(scene.pick(edge / 2, MID))).toEqual([mesh])
  // A ray along -x through the position meets the cube's face at
  // x = hypot(1, 0.5); one beside the cube on y misses.
  let r = Math.hypot(1, 0.5)
  let [hit] = scene.raycast([SIDE_DEPTH, 0, 4.6], [-1, 0, 0])
  expect(hit!.mesh).toBe(mesh)
  expect(rounded(hit!.distance)).toBe(rounded(SIDE_DEPTH - r))
  expect(scene.raycast([SIDE_DEPTH, r + 0.1, 4.6], [-1, 0, 0])).toEqual([])
})

test("a fixed-y sprite anchored under its quad keeps drawing under a ceiling that shrinks it toward its position", async app => {
  // Anchored a quad height under its bottom edge (anchorY 2) and 4 x 4, at
  // y = 6 the unclamped quad would span y 10..14, wholly above the view.
  // The ceiling (8 px of its 32) shrinks it by 4 about the position: y
  // 7..8, the top 8 rows. Only the column part between the position and
  // the unclamped quad is in view.
  const CEILING = PX_PER_UNIT
  let { scene, mesh } = await mounted(app, plain({ billboard: "fixed-y", anchorY: 2, maxScreenPx: CEILING }), {
    position: [0, 6, 0],
    scale: [4, 4, 1],
  })
  expect(scene.cullState(mesh)).toBe("on")
  expectBox(lit(scene), { x0: MID - PX_PER_UNIT / 2, y0: 0, x1: MID + PX_PER_UNIT / 2, y1: PX_PER_UNIT })
  expect(meshes(scene.pick(MID, PX_PER_UNIT / 2))).toEqual([mesh])
})

test("an anchored sprite is a cube when full and its upright column when fixed-y", async app => {
  // Standing on its position (anchorY 1), 1 wide and 3 high: the quad
  // spans y 0..3.
  let standing = (billboard: "full" | "fixed-y") => plain({ billboard, anchorY: 1 })
  let { scene, mesh } = await mounted(app, standing("full"), { scale: [1, 3, 1] })
  let drawn = { x0: MID - PX_PER_UNIT / 2, y0: MID - 3 * PX_PER_UNIT, x1: MID + PX_PER_UNIT / 2, y1: MID }
  let beside: Vec3 = [1.5, 1.5, 0]
  let underFeet: Vec3 = [0, -0.5, DEPTH]
  expectBox(lit(scene), drawn)
  // The full cube (half extent hypot(0.5, 3)) reaches beside the quad and
  // under its feet.
  expect(meshes(scene.raycast([beside[0], beside[1], DEPTH], [0, 0, -1]))).toEqual([mesh])
  expect(meshes(scene.overlap({ center: beside, radius: 0.25 }))).toEqual([mesh])
  expect(meshes(scene.raycast(underFeet, [0, 0, -1]))).toEqual([mesh])
  setMaterial(mesh, standing("fixed-y"))
  await app.frame()
  expectBox(lit(scene), drawn)
  // The column: half a unit about the position on x and z, y 0..3.
  expect(scene.raycast([beside[0], beside[1], DEPTH], [0, 0, -1])).toEqual([])
  expect(scene.overlap({ center: beside, radius: 0.25 })).toEqual([])
  expect(scene.raycast(underFeet, [0, 0, -1])).toEqual([])
  let [hit] = scene.raycast([0, 1.5, DEPTH], [0, 0, -1])
  expect(hit!.mesh).toBe(mesh)
  expect(rounded(hit!.distance)).toBe(DEPTH - 0.5)
})

test("a mirrored scale draws and answers as the plain one", async app => {
  // Hung from its left edge (anchorX 0) and 2 wide: x 0..2.
  let { scene, mesh } = await mounted(app, plain({ anchorX: 0 }), { scale: [2, 1, 1] })
  let drawn = { x0: MID, y0: MID - PX_PER_UNIT / 2, x1: MID + 2 * PX_PER_UNIT, y1: MID + PX_PER_UNIT / 2 }
  expectBox(lit(scene), drawn)
  let ray = () => scene.raycast([1, 0, DEPTH], [0, 0, -1]).map(h => rounded(h.distance))
  let plainRay = ray()
  expect(plainRay.length).toBe(1)
  setTransform(mesh, { scale: [-2, 1, 1] })
  await app.frame()
  expectBox(lit(scene), drawn)
  expect(meshes(scene.pick(MID + PX_PER_UNIT, MID))).toEqual([mesh])
  expect(ray()).toEqual(plainRay)
})

test("a turned sprite answers a ray as the unturned one", async app => {
  let { scene, mesh } = await mounted(app, plain({ billboard: "fixed-y", anchorY: 1 }), { scale: [1, 3, 1] })
  let ray = () => scene.raycast([0.4, 2.9, DEPTH], [0, 0, -1]).map(h => rounded(h.distance))
  let still = ray()
  expect(still).toEqual([DEPTH - 0.5])
  // A quarter turn about z: the quad and its column do not turn.
  setTransform(mesh, { quaternion: [0, 0, Math.SQRT1_2, Math.SQRT1_2] })
  await app.frame()
  expect(ray()).toEqual(still)
  expectBox(lit(scene), { x0: MID - PX_PER_UNIT / 2, y0: MID - 3 * PX_PER_UNIT, x1: MID + PX_PER_UNIT / 2, y1: MID })
})

test("a sprite mesh whose material turns no quad picks by its plane, and by its quad under sprite()", async app => {
  let { scene, mesh } = await mounted(app, plain())
  let inside = () => scene.pick(MID + 2, MID - 2)
  let [quad] = inside()
  expect(quad!.mesh).toBe(mesh)
  expect(quad!.face).toBe(undefined)
  // Under unlit the unit plane is a mesh like any other: triangle hits
  // with a face and a uv, and none outside the plane (where the cube of a
  // billboard bound would reach).
  setMaterial(mesh, unlit({ color: [1, 1, 1] }))
  await app.frame()
  let [plane] = inside()
  expect(plane!.mesh).toBe(mesh)
  expect(plane!.face).not.toBe(undefined)
  expect(plane!.uv).not.toBe(undefined)
  expect(scene.pick(MID + 5, MID - 5)).toEqual([])
  setMaterial(mesh, plain())
  await app.frame()
  let [back] = inside()
  expect(back!.mesh).toBe(mesh)
  expect(back!.face).toBe(undefined)
})

test("setBillboardBounds is validated", async app => {
  let { mesh } = await mounted(app, plain())
  let node = mesh._node!
  expect(() => spatial.setBillboardBounds(node, new Float32Array(3), "full")).toThrow(/Float32Array of 4/)
  expect(() => spatial.setBillboardBounds(node, new Float32Array([Number.NaN, 0, 1, 1]), "full")).toThrow(/four finite numbers/)
  expect(() => spatial.setBillboardBounds(node, new Float32Array([1, 0, 0, 1]), "full")).toThrow(/x0 <= x1 and y0 <= y1/)
  expect(() => spatial.setBillboardBounds(node, new Float32Array([0, 1, 1, 0]), "fixed-y")).toThrow(/x0 <= x1 and y0 <= y1/)
  let rect = new Float32Array([-0.5, -0.5, 0.5, 0.5])
  expect(() => spatial.setBillboardBounds(node, rect, "y" as spatial.BillboardMode)).toThrow(/mode must be "full" or "fixed-y", got "y"/)
  let untyped = spatial.setBillboardBounds as unknown as (n: spatial.NodeId, r: Float32Array) => void
  expect(() => untyped(node, rect)).toThrow(/mode must be "full" or "fixed-y", got nothing/)
  spatial.setBillboardBounds(node, rect, "fixed-y")
  spatial.setBillboardBounds(node, null)
})
