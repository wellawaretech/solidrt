// Picking narrowphase, pure: no GPU or GUI imports, so its test
// (tests/pick.test.ts) exercises this module headless on the flux binary.
// records.ts walks its draw order calling pointInSprite per record
// (topmost first); layer.ts runs pointInPlacedBox over the core's
// candidates when a screen-size clamp is in play, scaling the box with
// core's screenSizeScale (the JS twin of the vertex stages' clamp); the
// core's screenReach bounds that candidate search.

/** Exact containment test against a rotated rect (center, size, rotation). */
export function pointInSprite(
  px: number,
  py: number,
  cx: number,
  cy: number,
  w: number,
  h: number,
  rotation: number,
): boolean {
  let dx = px - cx
  let dy = py - cy
  let c = Math.cos(-rotation)
  let s = Math.sin(-rotation)
  let lx = dx * c - dy * s
  let ly = dx * s + dy * c
  return Math.abs(lx) <= w / 2 && Math.abs(ly) <= h / 2
}

/**
 * How small a plane determinant may be, as a fraction of the product of
 * its two axis lengths, and still count as zero: the pose covers no area.
 * It tunes float rounding, not design: a world matrix composed through a
 * turned frame above a scale of 0 leaves about 1e-16 of noise, an honest
 * scale `s` keeps `s` or more. The spatial core counts a pose and a query
 * inverse singular by the same rule and value (`SINGULAR_RATIO` in
 * alloy/src/spatial/math.rs), so what draws nothing, what the core's
 * queries miss and what this test misses agree.
 */
export const SINGULAR_RATIO = 1e-10

/** Whether the plane 2x2 with columns (a, b) and (c, d) covers no area
 * (SINGULAR_RATIO); a zero-length axis is singular with no division. */
export function planeSingular(a: number, b: number, c: number, d: number): boolean {
  let det = a * d - b * c
  return !Number.isFinite(det) || Math.abs(det) <= SINGULAR_RATIO * Math.hypot(a, b) * Math.hypot(c, d)
}

/**
 * Whether a layer point lies in a node layer sprite's drawn box: the box
 * `[left, left + 1] x [top, top + 1]` in the node's own units (its anchor
 * at the origin, w/h in the node's scale), scaled about the anchor by the
 * screen-size clamp's `scale`, under the node's world matrix `world`
 * (column-major 4x4; the plane's 2x2 at 0, 1, 4, 5 and the translation at
 * 12, 13). The point goes through the matrix's inverse, so any affine
 * holds: a rotation, a per-axis scale, a mirror, a shear; a pose that
 * covers no area (planeSingular: a scale of 0 on an axis, its own or a
 * group's, through any turn) is a miss. Edges count as inside. `world`
 * must hold f64 values, as `spatial.worldMatrix` gives them into a
 * Float64Array: an f32 copy carries about 1e-7 of rounding, past what
 * planeSingular tells from a collapse. The one point test of a placed
 * sprite (the clamped pick in layer.ts).
 */
export function pointInPlacedBox(px: number, py: number, world: ArrayLike<number>, left: number, top: number, scale: number): boolean {
  let a = world[0]!
  let b = world[1]!
  let c = world[4]!
  let d = world[5]!
  if (planeSingular(a, b, c, d)) return false
  let det = a * d - b * c
  let dx = px - world[12]!
  let dy = py - world[13]!
  let lx = (d * dx - c * dy) / det
  let ly = (a * dy - b * dx) / det
  return lx >= left * scale && lx <= (left + 1) * scale && ly >= top * scale && ly <= (top + 1) * scale
}
