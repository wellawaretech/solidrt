// Differential check for pointInSprite (the picking narrowphase): the
// rotated-rect containment test against a brute-force oracle that
// transforms the rect's corners forward and half-plane-tests the point,
// plus hand-written edge cases; and floorReach, the bound the live
// layer's candidate search relies on, against pointInSprite over random
// floored sprites drawn through core's screenSizeScale (whose own test is
// core's). Pure-module input only (pick.ts imports no GUI), so it runs
// headless on flux: `sol test packages/2d`. The random inputs come from
// Math.random, which `sol test` seeds: the same on every run, and `--seed
// <n>` tries others.

import { test } from "flux:test"
import { floorReach, pointInPlacedBox, pointInSprite } from "../src/pick.ts"
import { screenSizeScale } from "../../core/src/shaders.ts"

function range(lo: number, hi: number): number {
  return lo + Math.random() * (hi - lo)
}

function fail(msg: string): void {
  throw new Error(msg)
}

// Oracle: transform the four corners forward, then test the point against
// each edge's half-plane (convex, consistent winding).
function oracle(px: number, py: number, cx: number, cy: number, w: number, h: number, rotation: number): boolean {
  let c = Math.cos(rotation)
  let sn = Math.sin(rotation)
  let corners: [number, number][] = []
  for (let [ux, uy] of [
    [-0.5, -0.5],
    [0.5, -0.5],
    [0.5, 0.5],
    [-0.5, 0.5],
  ] as const) {
    let ox = ux * w
    let oy = uy * h
    corners.push([cx + ox * c - oy * sn, cy + ox * sn + oy * c])
  }
  for (let i = 0; i < 4; i++) {
    let [ax, ay] = corners[i]!
    let [bx, by] = corners[(i + 1) % 4]!
    let cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax)
    if (cross < 0) return false
  }
  return true
}

test("pointInSprite: axis-aligned boundary, zero size, full turn", () => {
  // Hand-written edge cases first: axis-aligned boundary, zero size, full turn.
  if (!pointInSprite(10, 10, 10, 10, 4, 4, 0)) fail("center not contained")
  if (!pointInSprite(12, 10, 10, 10, 4, 4, 0)) fail("right edge not contained (inclusive)")
  if (pointInSprite(12.001, 10, 10, 10, 4, 4, 0)) fail("just past right edge contained")
  if (pointInSprite(10, 10, 20, 20, 0, 0, 0)) fail("zero-size sprite contains a distant point")
  if (!pointInSprite(10, 10, 10, 10, 0, 0, 0)) fail("zero-size sprite excludes its own center")
  // A 90-degree turn swaps the extents.
  if (!pointInSprite(10, 13, 10, 10, 8, 2, Math.PI / 2)) fail("90deg: rotated long axis not contained")
  if (pointInSprite(13, 10, 10, 10, 8, 2, Math.PI / 2)) fail("90deg: original long axis still contained")
})

test("pointInSprite matches the corner-transform oracle, over random rects", () => {
  // Randomized differential sweep. Points near the boundary are the
  // interesting ones, so half the samples hug the rect's extent.
  const SWEEPS = 20000
  for (let i = 0; i < SWEEPS; i++) {
    let cx = range(-100, 100)
    let cy = range(-100, 100)
    let w = range(0.1, 60)
    let h = range(0.1, 60)
    let rot = range(-7, 7)
    let reach = (w + h) * (Math.random() < 0.5 ? 0.75 : 2)
    let px = cx + range(-reach, reach)
    let py = cy + range(-reach, reach)
    let got = pointInSprite(px, py, cx, cy, w, h, rot)
    let want = oracle(px, py, cx, cy, w, h, rot)
    if (got !== want) {
      // The test and the oracle may round differently within a float-epsilon
      // band of the boundary; a nudge toward the center decides whether the
      // disagreement is real (measure-zero boundary noise is not a failure).
      let eps = 1e-6
      let nx = px + (cx - px) * eps
      let ny = py + (cy - py) * eps
      if (pointInSprite(nx, ny, cx, cy, w, h, rot) !== oracle(nx, ny, cx, cy, w, h, rot)) {
        fail(`mismatch at p=(${px}, ${py}) rect=(${cx}, ${cy}, ${w}x${h}, rot ${rot}): got ${got}, oracle ${want}`)
      }
    }
  }
})

test("floorReach: zero when off or collapsed, the aspect alone decides it, and it bounds every floored hit", () => {
  if (floorReach(4, 2, 0) !== 0) fail("floor 0 reaches nothing")
  if (floorReach(0, 2, 12) !== 0) fail("a collapsed sprite reaches nothing")
  // A square at the floor is minPx square: half its diagonal.
  if (Math.abs(floorReach(4, 4, 10) - (10 * Math.SQRT2) / 2) > 1e-9) fail("square reach is half the floored diagonal")
  if (floorReach(4, 4, 10) !== floorReach(400, 400, 10)) fail("reach depends on the aspect, not the size")
  if (floorReach(8, 2, 10) !== floorReach(2, 8, 10)) fail("reach is symmetric in the axes")
  // The bound the live layer's pick relies on: a point inside a floored
  // sprite's drawn rect is never further from its center than the reach
  // (in view pixels, so divided by the zoom in world units).
  const SWEEPS = 20000
  for (let i = 0; i < SWEEPS; i++) {
    let w = range(0.1, 60)
    let h = range(0.1, 60)
    let minPx = range(0.1, 40)
    let zoom = range(0.05, 4)
    let rot = range(-7, 7)
    let scale = screenSizeScale(w, h, zoom, minPx, 0)
    if (scale === 1) continue
    let reach = floorReach(w, h, minPx) / zoom
    // Sample the drawn rect's far corner, the furthest point it holds,
    // nudged inside so the containment check is not a float coin toss on
    // the boundary.
    let c = Math.cos(rot)
    let sn = Math.sin(rot)
    let ox = ((w * scale) / 2) * (1 - 1e-9)
    let oy = ((h * scale) / 2) * (1 - 1e-9)
    let px = ox * c - oy * sn
    let py = ox * sn + oy * c
    if (!pointInSprite(px, py, 0, 0, w * scale, h * scale, rot)) fail("the far corner lies in the drawn rect")
    if (Math.hypot(px, py) > reach * (1 + 1e-9)) {
      fail(`corner at ${Math.hypot(px, py)} beyond reach ${reach} for ${w}x${h} floor ${minPx} zoom ${zoom}`)
    }
  }
})

// pointInPlacedBox: the placed sprite's box [left, left + 1] x [top, top +
// 1] in the node's units, scaled about the anchor, under a world matrix.
// The oracle builds the four corners forward through the matrix and
// half-plane-tests the point with the winding the matrix gives it (a
// mirror reverses it).

// A column-major 4x4 with the plane's 2x2 [a, b; c, d] (columns (a, b) and
// (c, d)) and the translation (tx, ty).
function world(a: number, b: number, c: number, d: number, tx: number, ty: number): Float64Array {
  let m = new Float64Array(16)
  m[0] = a
  m[1] = b
  m[4] = c
  m[5] = d
  m[10] = 1
  m[12] = tx
  m[13] = ty
  m[15] = 1
  return m
}

// A pose's matrix: rotation, a non-uniform size (the sprite's w/h) and an
// optional mirror on x (a mirroring group).
function pose(x: number, y: number, rot: number, w: number, h: number, mirror: boolean): Float64Array {
  let c = Math.cos(rot)
  let s = Math.sin(rot)
  let sx = mirror ? -w : w
  return world(c * sx, s * sx, -s * h, c * h, x, y)
}

function placedOracle(px: number, py: number, m: Float64Array, left: number, top: number, scale: number): boolean {
  let corners: [number, number][] = []
  for (let [ux, uy] of [
    [left, top],
    [left + 1, top],
    [left + 1, top + 1],
    [left, top + 1],
  ] as const) {
    let lx = ux * scale
    let ly = uy * scale
    corners.push([m[0]! * lx + m[4]! * ly + m[12]!, m[1]! * lx + m[5]! * ly + m[13]!])
  }
  let det = m[0]! * m[5]! - m[1]! * m[4]!
  let sign = det < 0 ? -1 : 1
  for (let i = 0; i < 4; i++) {
    let [ax, ay] = corners[i]!
    let [bx, by] = corners[(i + 1) % 4]!
    let cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax)
    if (cross * sign < 0) return false
  }
  return true
}

test("pointInPlacedBox: a centered box is pointInSprite, an anchored one moves, a collapsed pose misses", () => {
  let m = pose(10, 10, 0, 4, 4, false)
  if (!pointInPlacedBox(10, 10, m, -0.5, -0.5, 1)) fail("centered: center not contained")
  if (!pointInPlacedBox(12, 10, m, -0.5, -0.5, 1)) fail("centered: right edge not contained (inclusive)")
  if (pointInPlacedBox(12.001, 10, m, -0.5, -0.5, 1)) fail("centered: just past the right edge contained")
  // Anchored at the bottom center: the box rises above the position.
  if (!pointInPlacedBox(10, 7, m, -0.5, -1, 1)) fail("bottom anchor: the box above the position not contained")
  if (pointInPlacedBox(10, 11, m, -0.5, -1, 1)) fail("bottom anchor: below the position contained")
  // The clamp scales about the anchor: twice the size, still above it.
  if (!pointInPlacedBox(10, 3, m, -0.5, -1, 2)) fail("scaled about the anchor: the far top not contained")
  if (pointInPlacedBox(10, 11, m, -0.5, -1, 2)) fail("scaled about the anchor: below the position contained")
  if (pointInPlacedBox(10, 10, world(0, 0, 0, 0, 10, 10), -0.5, -0.5, 1)) fail("a collapsed pose is hit")
})

test("pointInPlacedBox matches the corner-transform oracle, over random poses, anchors, mirrors and scales", () => {
  const SWEEPS = 20000
  for (let i = 0; i < SWEEPS; i++) {
    let x = range(-100, 100)
    let y = range(-100, 100)
    let w = range(0.1, 60)
    let h = range(0.1, 60)
    let rot = range(-7, 7)
    let mirror = Math.random() < 0.5
    let left = -range(-0.5, 1.5)
    let top = -range(-0.5, 1.5)
    let scale = Math.random() < 0.5 ? 1 : range(0.2, 4)
    let m = pose(x, y, rot, w, h, mirror)
    let reach = (w + h) * scale * 2
    let px = x + range(-reach, reach)
    let py = y + range(-reach, reach)
    let got = pointInPlacedBox(px, py, m, left, top, scale)
    let want = placedOracle(px, py, m, left, top, scale)
    if (got !== want) {
      // Boundary noise: nudge toward the box's center and ask again.
      let cx = m[0]! * (left + 0.5) * scale + m[4]! * (top + 0.5) * scale + x
      let cy = m[1]! * (left + 0.5) * scale + m[5]! * (top + 0.5) * scale + y
      let eps = 1e-6
      let nx = px + (cx - px) * eps
      let ny = py + (cy - py) * eps
      if (pointInPlacedBox(nx, ny, m, left, top, scale) !== placedOracle(nx, ny, m, left, top, scale)) {
        let pose = `pose=(${x}, ${y}, ${w}x${h}, rot ${rot}, mirror ${mirror}) box=(${left}, ${top}) scale ${scale}`
        fail(`mismatch at p=(${px}, ${py}) ${pose}: got ${got}, oracle ${want}`)
      }
    }
  }
})

test("floorReach with an off-center box: the anchor's farthest corner, bounding every floored hit", () => {
  // A 10 px square floor anchored at its bottom-left corner: the far
  // corner is the whole diagonal away.
  if (Math.abs(floorReach(4, 4, 10, 0, -1) - 10 * Math.SQRT2) > 1e-9) fail("corner anchor reaches the whole diagonal")
  // The centered default is the half diagonal, as before.
  if (Math.abs(floorReach(4, 4, 10, -0.5, -0.5) - floorReach(4, 4, 10)) > 1e-12) fail("the default box is the centered one")
  // An anchor outside the box reaches past the box's own diagonal.
  if (!(floorReach(4, 4, 10, -2, -0.5) > floorReach(4, 4, 10, -1, -0.5))) fail("an outside anchor reaches further")
  const SWEEPS = 20000
  for (let i = 0; i < SWEEPS; i++) {
    let w = range(0.1, 60)
    let h = range(0.1, 60)
    let minPx = range(0.1, 40)
    let zoom = range(0.05, 4)
    let rot = range(-7, 7)
    let left = -range(-0.5, 1.5)
    let top = -range(-0.5, 1.5)
    let scale = screenSizeScale(w, h, zoom, minPx, 0)
    if (scale === 1) continue
    let reach = floorReach(w, h, minPx, left, top) / zoom
    let m = pose(0, 0, rot, w, h, false)
    // Every corner of the drawn box lies within the reach of the anchor.
    for (let [ux, uy] of [
      [left, top],
      [left + 1, top],
      [left + 1, top + 1],
      [left, top + 1],
    ] as const) {
      let lx = ux * scale
      let ly = uy * scale
      let px = m[0]! * lx + m[4]! * ly
      let py = m[1]! * lx + m[5]! * ly
      if (Math.hypot(px, py) > reach * (1 + 1e-9)) {
        fail(`corner at ${Math.hypot(px, py)} beyond reach ${reach} for ${w}x${h} box (${left}, ${top}) floor ${minPx} zoom ${zoom}`)
      }
    }
  }
})
