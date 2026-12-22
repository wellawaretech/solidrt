// Picking narrowphase, pure: no GPU or GUI imports, so its test
// (tests/pick.test.ts) exercises this module headless on the flux binary.
// records.ts walks its draw order calling pointInSprite per record
// (topmost first); layer.ts runs pointInPlacedBox over the core's
// candidates when a screen-size clamp is in play, scaling the box with
// core's screenSizeScale (the JS twin of the vertex stages' clamp);
// floorReach bounds that candidate search.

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
 * Whether a layer point lies in a node layer sprite's drawn box: the box
 * `[left, left + 1] x [top, top + 1]` in the node's own units (its anchor
 * at the origin, w/h in the node's scale), scaled about the anchor by the
 * screen-size clamp's `scale`, under the node's world matrix `world`
 * (column-major 4x4; the plane's 2x2 at 0, 1, 4, 5 and the translation at
 * 12, 13). The point goes through the matrix's inverse, so a rotation, a
 * group's scale and a mirroring group all hold; a matrix with a zero
 * determinant (a collapsed pose) is a miss. Edges count as inside. The one
 * point test of a placed sprite (the clamped pick in layer.ts).
 */
export function pointInPlacedBox(px: number, py: number, world: ArrayLike<number>, left: number, top: number, scale: number): boolean {
  let a = world[0]!
  let b = world[1]!
  let c = world[4]!
  let d = world[5]!
  let det = a * d - b * c
  if (det === 0) return false
  let dx = px - world[12]!
  let dy = py - world[13]!
  let lx = (d * dx - c * dy) / det
  let ly = (a * dy - b * dx) / det
  return lx >= left * scale && lx <= (left + 1) * scale && ly >= top * scale && ly <= (top + 1) * scale
}

/**
 * How far, in view pixels, a floored `w x h` sprite can reach from its
 * anchor once the floor is in force: the distance from the anchor to the
 * farthest corner of its box (`left`/`top` its edges about the anchor in
 * box units, the centered box's -0.5 by default) at the floor's size,
 * which depends on the aspect only (the smaller axis is minScreenPx, the
 * larger minScreenPx times the aspect). The candidate radius a pick
 * searches around the pointer, divided by the zoom; 0 when the floor is
 * off or the sprite is collapsed. A ceiling only shrinks the rect, so it
 * never widens the reach. The reach is highest at a size transition's
 * ends (the aspect of two linearly moving axes is monotone), so the
 * targets bound the flight.
 */
export function floorReach(w: number, h: number, minScreenPx: number, left = -0.5, top = -0.5): number {
  let aw = Math.abs(w)
  let ah = Math.abs(h)
  let smallest = Math.min(aw, ah)
  if (!(minScreenPx > 0 && smallest > 0)) return 0
  let dw = (minScreenPx * aw) / smallest
  let dh = (minScreenPx * ah) / smallest
  return Math.hypot(Math.max(Math.abs(left), Math.abs(left + 1)) * dw, Math.max(Math.abs(top), Math.abs(top + 1)) * dh)
}
