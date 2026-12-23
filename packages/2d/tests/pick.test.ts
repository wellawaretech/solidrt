// Differential check for pointInSprite (the picking narrowphase): the
// rotated-rect containment test against a brute-force oracle that
// transforms the rect's corners forward and half-plane-tests the point,
// plus hand-written edge cases; and pointInPlacedBox, the live layer's
// one point test of a placed sprite, over random affines: rotations,
// sizes, mirrors and the shear a per-axis group scale gives a turned
// sprite. (The candidate radius around it is the core's screenReach,
// tested in alloy.) Pure-module input only (pick.ts imports no GUI), so it runs
// headless on flux: `sol test packages/2d`. The random inputs come from
// Math.random, which `sol test` seeds: the same on every run, and `--seed
// <n>` tries others.

import { test } from "flux:test"
import { planeSingular, pointInPlacedBox, pointInSprite, SINGULAR_RATIO } from "../src/pick.ts"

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

test("pointInPlacedBox under a mirroring and a shearing group: the drawn parallelogram, no more", () => {
  // A 4 x 2 sprite anchored at its left edge (box [0, 1] x [-0.5, 0.5]),
  // at (3, 0) in a group at (10, 10). Under scale [-1, 1] it lies to the
  // LEFT of the group's origin.
  let mirrored = world(-4, 0, 0, 2, 10 - 3, 10)
  if (!pointInPlacedBox(5, 10, mirrored, 0, -0.5, 1)) fail("mirror: the mirrored body not contained")
  if (pointInPlacedBox(15, 10, mirrored, 0, -0.5, 1)) fail("mirror: the unmirrored body contained")
  // A child turned 90 degrees under scale [2, 1] is a 2-wide, 8-tall box;
  // turned 45 degrees it is a parallelogram: columns (2c * 4, s * 4) and
  // (-2s * 2, c * 2) with c = s = sqrt(1/2).
  let r = Math.SQRT1_2
  let sheared = world(8 * r, 4 * r, -4 * r, 2 * r, 0, 0)
  // The far corner of the parallelogram is in; the rectangle a skew-less
  // record would draw there (the same axis lengths at a right angle) has
  // corners outside it.
  let far = [0.5 * 8 * r + 0.5 * -4 * r, 0.5 * 4 * r + 0.5 * 2 * r]
  if (!pointInPlacedBox(far[0]! * 0.999, far[1]! * 0.999, sheared, -0.5, -0.5, 1)) fail("shear: the far corner not contained")
  let lenX = Math.hypot(8 * r, 4 * r)
  let lenY = Math.hypot(-4 * r, 2 * r)
  let angle = Math.atan2(4 * r, 8 * r)
  let rect = [0.5 * lenX * Math.cos(angle) - 0.5 * lenY * Math.sin(angle), 0.5 * lenX * Math.sin(angle) + 0.5 * lenY * Math.cos(angle)]
  if (pointInPlacedBox(rect[0]! * 0.999, rect[1]! * 0.999, sheared, -0.5, -0.5, 1)) fail("shear: the right-angle rectangle's corner contained")
  // A singular 2x2 with both axes kept (a turned child under [0, 1]).
  if (pointInPlacedBox(0, 0, world(0, 2, 0, 3, 0, 0), -0.5, -0.5, 1)) fail("a singular pose is hit")
})

test("pointInPlacedBox matches the forward map over random affines, mirrors and shears, centered and off-center", () => {
  const SWEEPS = 20000
  // How far past the box the local samples range, box units.
  const SPREAD = 1
  for (let i = 0; i < SWEEPS; i++) {
    // Any 2x2: a turn, a per-axis scale, a mirror and a shear at once.
    let m = world(range(-30, 30), range(-30, 30), range(-30, 30), range(-30, 30), range(-100, 100), range(-100, 100))
    let det = m[0]! * m[5]! - m[1]! * m[4]!
    // A near-singular draw would put the boundary under float noise.
    if (Math.abs(det) < 1) continue
    let centered = Math.random() < 0.5
    let left = centered ? -0.5 : -range(-0.5, 1.5)
    let top = centered ? -0.5 : -range(-0.5, 1.5)
    let scale = Math.random() < 0.5 ? 1 : range(0.2, 4)
    // A local point, mapped forward: inside iff it lies in the scaled box.
    let lx = range(left - SPREAD, left + 1 + SPREAD) * scale
    let ly = range(top - SPREAD, top + 1 + SPREAD) * scale
    let px = m[0]! * lx + m[4]! * ly + m[12]!
    let py = m[1]! * lx + m[5]! * ly + m[13]!
    let want = lx >= left * scale && lx <= (left + 1) * scale && ly >= top * scale && ly <= (top + 1) * scale
    // Boundary noise: skip a sample within float reach of an edge.
    let edge = Math.min(Math.abs(lx - left * scale), Math.abs(lx - (left + 1) * scale), Math.abs(ly - top * scale), Math.abs(ly - (top + 1) * scale))
    if (edge < 1e-6 * scale) continue
    if (pointInPlacedBox(px, py, m, left, top, scale) !== want) {
      fail(`mismatch at local (${lx}, ${ly}) of m=[${m[0]}, ${m[1]}, ${m[4]}, ${m[5]}] box=(${left}, ${top}) scale ${scale}: want ${want}`)
    }
    if (pointInPlacedBox(px, py, m, left, top, scale) !== placedOracle(px, py, m, left, top, scale)) {
      fail(`the corner oracle disagrees at (${px}, ${py})`)
    }
  }
})

test("pointInPlacedBox: a pose collapsed under a turned frame misses through the float noise, an honest small scale still hits", () => {
  // A turned group of scale [s, 1] over a turned 16 x 16 child: the world
  // 2x2 is R(group) * diag(s, 1) * R(child) * 16, composed by products as
  // the core composes it.
  let compose = (group: number, s: number, child: number): Float64Array => {
    let gc = Math.cos(group)
    let gs = Math.sin(group)
    let cc = Math.cos(child) * 16
    let cs = Math.sin(child) * 16
    // Column j of diag(s, 1) * R(child) * 16, then turned by the group.
    let col = (x: number, y: number): [number, number] => [gc * (s * x) - gs * y, gs * (s * x) + gc * y]
    let [a, b] = col(cc, cs)
    let [c, d] = col(-cs, cc)
    return world(a, b, c, d, 0, 0)
  }
  let noisy = 0
  for (let i = 0; i < 40; i++) {
    let m = compose(0.1 + i * 0.07, 0, 0.4 + i * 0.03)
    if (m[0]! * m[5]! - m[1]! * m[4]! !== 0) noisy++
    if (!planeSingular(m[0]!, m[1]!, m[4]!, m[5]!)) fail(`case ${i}: a collapsed pose is not singular`)
    if (pointInPlacedBox(0, 0, m, -0.5, -0.5, 1)) fail(`case ${i}: a collapsed pose is hit`)
    let honest = compose(0.1 + i * 0.07, 1e-6, 0.4 + i * 0.03)
    if (planeSingular(honest[0]!, honest[1]!, honest[4]!, honest[5]!)) fail(`case ${i}: a scale of 1e-6 counts as collapsed`)
    if (!pointInPlacedBox(0, 0, honest, -0.5, -0.5, 1)) fail(`case ${i}: a scale of 1e-6 misses its own center`)
  }
  // The noise is there to be ruled out: most turned cases leave some.
  if (noisy === 0) fail("no case left float noise; the check has no teeth")
  if (!(SINGULAR_RATIO > 0 && SINGULAR_RATIO < 1e-6)) fail("the ratio sits below an honest scale")
  if (!planeSingular(0, 0, 0, 3) || !planeSingular(1, 2, NaN, 1)) fail("a zero axis and a NaN are singular")
})
