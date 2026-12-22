// Atlas frame math, pure: names and grid coordinates to normalized UV rects,
// each stamped with the texture it is cut from, and with its mesh when the
// atlas keeps one (sprite-mesh.ts). No GPU or GUI imports (the Atlas and
// TextureId imports are types), so its test (tests/frames.test.ts)
// exercises this module headless on the flux binary.
import type { TextureId } from "@solidrt/core/gpu"
import type { Atlas } from "./atlas.ts"
import { hullMesh, MESH_FLOATS } from "./sprite-mesh.ts"
import type { FrameMesh } from "./sprite-mesh.ts"

/**
 * One atlas frame: the texture it is cut from plus the rect [u0, v0] to
 * [u1, v1] in normalized UVs, top-left origin (the texture pixel
 * contract), u right, v down. A frame is self-describing - PixiJS's
 * Texture, Phaser's Frame, Unity's Sprite and Godot's AtlasTexture all
 * pair the texture with the rect - so the same frame draws in every layer
 * that declares its atlas, and a layer that does not rejects it at the
 * write (the wrong-sheet bug, caught instead of drawn).
 *
 * `mesh` is the tight polygon a hull layer draws instead of the frame's
 * quad (FrameMesh): the slicers fill it over an atlas created with `mesh:
 * "hull"`, and a frame without one draws its quad.
 *
 * A frame's UNTRIMMED box is the picture as drawn: the UV rect itself, or
 * for a frame a packer cropped (`trim`) the larger box the crop sits in.
 * A sprite's w/h size that box, and its anchor is a point of it.
 *
 * The slicers (`grid`, `namedFrames`, `fullFrame`) return frozen frames
 * (their trim and mesh objects too), checked once at the slice, so a
 * write of one skips the field checks. A frame is a fact about a sheet:
 * derive another with a spread, `{ ...frame, anchorX: 0.5, anchorY: 1 }`,
 * which a layer checks at each write, as it checks a frame the app builds
 * itself.
 */
export type Frame = {
  texture: TextureId
  u0: number
  v0: number
  u1: number
  v1: number
  mesh?: FrameMesh
  /** The point of the picture a sprite places at its x/y when it has no
   * anchor of its own: a fraction of the untrimmed box from its left and
   * top edge (values outside 0..1 are valid). Absent: the center. */
  anchorX?: number
  anchorY?: number
  /** For a frame cropped by a packer: the part of the untrimmed box the
   * UV rect covers, as fractions of that box (0 <= x0 < x1 <= 1, the same
   * on y). Absent: all of it. A node layer draws it; a record layer and a
   * tile layer reject it. */
  trim?: { x0: number; y0: number; x1: number; y1: number }
}

// The crop of a trimmed frame inside its untrimmed box (Frame.trim).
type FrameTrim = NonNullable<Frame["trim"]>

/**
 * One entry of the table `namedFrames` takes and `extrudeRects` takes and
 * returns: plain JSON, atlas pixels, top-left origin, y down - what a
 * sheet packer's map converts to. `x`/`y`/`w`/`h` is the packed rect in
 * the sheet.
 */
export type FrameEntry = {
  x: number
  y: number
  w: number
  h: number
  /** The frame's anchor (Frame.anchorX/anchorY): a fraction of the
   * untrimmed box; values outside 0..1 are valid. */
  anchorX?: number
  anchorY?: number
  /** Where the packed rect sits in its untrimmed box (x, y, pixels from
   * the box's top-left) and the size of that box (w, h), PixiJS's
   * `trim` with `orig`, TexturePacker's `spriteSourceSize` with
   * `sourceSize`. Absent: the rect is the whole box. */
  trim?: { x: number; y: number; w: number; h: number }
}

/** A named frame table, `{ name: FrameEntry }` (see namedFrames). */
export type FrameTable<K extends string = string> = Record<K, FrameEntry>

// Whether `v` is a finite number.
function finite(v: unknown): v is number {
  return typeof v === "number" && Number.isFinite(v)
}

/** frameShape's answer for a value that is not a frame. */
export const NOT_A_FRAME = -1
/** frameShape's answer for a frame with neither an anchor nor a trim:
 * one that places a sprite by its center and draws its whole box. */
export const PLAIN_FRAME = 0
/** frameShape's bit for a frame with an anchor (either axis). */
export const FRAME_ANCHORED = 1
/** frameShape's bit for a frame with a trim. */
export const FRAME_TRIMMED = 2

// The stamp a slicer leaves on a frame it returns (stampFrame): the frame's
// frameShape answer, taken once at the slice. Under a symbol this module
// does not export and not enumerable, so it is not reachable by accident:
// a spread or a JSON copy leaves it behind and a derived frame is checked
// again. The record names its frame: an object made with the frame as its
// prototype inherits the stamp, and that object's own fields are not what
// the stamp vouches for. Object.getOwnPropertySymbols still reaches the
// symbol, so a stamp can be forged on purpose. A forged stamp skips the
// field checks and can claim the wrong shape: its frame can write invalid
// floats into the layer's own data (a missing or non-finite UV, anchor
// or trim) and draw a trimmed frame untrimmed; a mesh of the wrong length
// throws at the write (writeMesh), so it cannot reach the next record. It cannot
// reach a texture outside the layer's sheets: the layers check the
// frame's texture against them after this.
const STAMP = Symbol("frame stamp")
type Stamp = { readonly frame: Frame; readonly shape: number }
type StampedFrame = Frame & { [STAMP]?: Stamp }

/**
 * Check a value as a frame and say what it brings to a sprite's box, in
 * one pass over its fields: NOT_A_FRAME, PLAIN_FRAME, or the
 * FRAME_ANCHORED and FRAME_TRIMMED bits. The layers' write check: a write
 * learns here whether the frame moves the box, so the write reads the
 * anchor and trim fields again only for a frame that has them. A frame a
 * slicer returned answers from its stamp, with no field read. Internal;
 * isFrame is the public form.
 */
export function frameShape(f: unknown): number {
  if (typeof f !== "object" || f === null) return NOT_A_FRAME
  let o = f as StampedFrame
  let stamp = o[STAMP]
  if (stamp !== undefined && stamp.frame === o) return stamp.shape
  if (
    !(
      Number.isInteger(o.texture) &&
      o.texture >= 0 &&
      typeof o.u0 === "number" &&
      typeof o.v0 === "number" &&
      typeof o.u1 === "number" &&
      typeof o.v1 === "number" &&
      (o.mesh === undefined || (o.mesh.packed instanceof Float32Array && o.mesh.packed.length === MESH_FLOATS))
    )
  ) {
    return NOT_A_FRAME
  }
  let ax = o.anchorX
  let ay = o.anchorY
  let t = o.trim
  // The flipbook path: most frames have none of the three.
  if (ax === undefined && ay === undefined && t === undefined) return PLAIN_FRAME
  return placedShape(ax, ay, t)
}

// frameShape for a frame with an anchor or a trim: the checks of those
// fields, out of the plain frame's path.
function placedShape(ax: number | undefined, ay: number | undefined, t: FrameTrim | undefined): number {
  if ((ax !== undefined && !finite(ax)) || (ay !== undefined && !finite(ay))) return NOT_A_FRAME
  let shape = ax === undefined && ay === undefined ? PLAIN_FRAME : FRAME_ANCHORED
  if (t === undefined) return shape
  if (!(typeof t === "object" && t !== null && finite(t.x0) && finite(t.y0) && finite(t.x1) && finite(t.y1))) {
    return NOT_A_FRAME
  }
  if (!(0 <= t.x0 && t.x0 < t.x1 && t.x1 <= 1 && 0 <= t.y0 && t.y0 < t.y1 && t.y1 <= 1)) return NOT_A_FRAME
  return shape | FRAME_TRIMMED
}

/** Whether a value is a frame: a non-negative integer texture id, four
 * numeric UVs and, when present, a mesh with its packed field, finite
 * anchors and a trim inside its box (what the layers check before
 * touching a record). */
export function isFrame(f: unknown): f is Frame {
  return frameShape(f) !== NOT_A_FRAME
}

/**
 * The untrimmed size of a frame in atlas pixels: the UV rect's size on
 * `atlas`, grown back to the box a trim crops it from. What a sprite's
 * w/h is when it draws the frame at the sheet's own scale.
 */
export function frameSize(frame: Frame, atlas: Atlas): [number, number] {
  let w = Math.abs(frame.u1 - frame.u0) * atlas.width
  let h = Math.abs(frame.v1 - frame.v0) * atlas.height
  let t = frame.trim
  if (t === undefined) return [w, h]
  return [w / (t.x1 - t.x0), h / (t.y1 - t.y0)]
}

/** The error a layer kind that draws no trim (a record layer, a tile
 * layer) throws for a trimmed frame (frameShape's FRAME_TRIMMED), naming
 * what to do. Internal. */
export function trimError(verb: string, layer: "record layer" | "tile layer"): Error {
  return new Error(
    `${verb}: the frame is trimmed (a packer cropped it), and a ${layer} draws no trim; ` +
      "draw it on a node layer (createSpriteLayer) or export the sheet without trim",
  )
}

/**
 * Write a frame's four UVs at `at`, mirrored on the UV side when flipped:
 * `flipX` swaps u0/u1, `flipY` swaps v0/v1. A flip is an involution, so the
 * same call with the stored floats and only the CHANGED axes set toggles a
 * flip in place, and reading back through it recovers the frame. Positional
 * floats so the write allocates nothing; the texture's sampler index is the
 * layer's own field beside these four.
 */
export function writeFrame(
  data: Float32Array,
  at: number,
  u0: number,
  v0: number,
  u1: number,
  v1: number,
  flipX: boolean,
  flipY: boolean,
): void {
  data[at] = flipX ? u1 : u0
  data[at + 1] = flipY ? v1 : v0
  data[at + 2] = flipX ? u0 : u1
  data[at + 3] = flipY ? v0 : v1
}

/**
 * Write a node layer sprite's composed box (4 floats) at `at`: the drawn
 * quad's edges [left, top, right, bottom] in box units about the pose
 * position - the trim's crop (the whole box without one) less the anchor
 * `ax`/`ay`, each axis negated and its edges swapped under its flip (a
 * flip mirrors about the anchor) - stored as offsets from the centered
 * quad [-0.5, -0.5, 0.5, 0.5], so a centered, untrimmed sprite writes
 * zeros. Positional floats so the write allocates nothing. Internal: the
 * vertex stage reads it back through spritePlace (glsl.ts).
 */
export function writeBox(data: Float32Array, at: number, ax: number, ay: number, trim: FrameTrim | undefined, flipX: boolean, flipY: boolean): void {
  let x0 = (trim === undefined ? 0 : trim.x0) - ax
  let x1 = (trim === undefined ? 1 : trim.x1) - ax
  let y0 = (trim === undefined ? 0 : trim.y0) - ay
  let y1 = (trim === undefined ? 1 : trim.y1) - ay
  data[at] = (flipX ? -x1 : x0) + 0.5
  data[at + 1] = (flipY ? -y1 : y0) + 0.5
  data[at + 2] = (flipX ? -x0 : x1) - 0.5
  data[at + 3] = (flipY ? -y0 : y1) - 0.5
}

/**
 * Write a frame's mesh field (MESH_FLOATS floats) at `at`: the packed
 * mesh, or zeros for a frame without one, which draws its full quad. The
 * raw path's partner of writeFrame on a hull layer, whose records carry
 * the field after the layer's own (records(layer) documents the offset).
 * The mesh is flip-independent: the vertex stage mirrors it with the
 * stored UVs, so a flip never rewrites it.
 */
export function writeMesh(data: Float32Array, at: number, frame: Frame): void {
  let packed = frame.mesh?.packed
  if (packed === undefined) data.fill(0, at, at + MESH_FLOATS)
  else if (packed.length !== MESH_FLOATS) {
    // Only a frame that skipped isFrame (a forged stamp) gets here; a
    // longer mesh would overwrite the next record.
    throw new TypeError(`A frame's mesh holds ${packed.length} floats, not ${MESH_FLOATS}`)
  } else data.set(packed, at)
}

/**
 * The geometry of a uniform sheet: what `grid` reads to place cells, and
 * what `extrudeGrid` returns for the sheet it repacks.
 */
export type GridOptions = {
  /** Cell size in pixels; defaults to width/cols x height/rows. */
  cellW?: number
  cellH?: number
  /** Pixel gap between cells (not around the edge); default 0. */
  spacing?: number
  /** Pixel offset of the first cell from the top-left corner; default 0. */
  marginX?: number
  marginY?: number
}

/** The slicers' atlas check: a positive pixel size and a texture id to
 * stamp (throws - the dev validation policy). */
function checkAtlas(what: string, atlas: Atlas): void {
  if (!(atlas.width > 0 && atlas.height > 0)) {
    throw new Error(`${what}: atlas size must be positive, got ${atlas.width} x ${atlas.height}`)
  }
  if (!(Number.isInteger(atlas.texture) && atlas.texture >= 0)) {
    throw new Error(`${what}: atlas has no texture id, got ${JSON.stringify(atlas.texture)}`)
  }
}

/** Freeze a frame a slicer built, its trim and its mesh with it, and
 * stamp it with its frameShape answer (STAMP). The mesh's typed arrays
 * stay writable (a typed array with elements cannot be frozen); the
 * stamp vouches only for their type and length, which do not change. */
function stampFrame(frame: Frame): Frame {
  if (frame.trim !== undefined) Object.freeze(frame.trim)
  if (frame.mesh !== undefined) Object.freeze(frame.mesh)
  let record: Stamp = Object.freeze({ frame, shape: frameShape(frame) })
  Object.defineProperty(frame, STAMP, { value: record })
  return Object.freeze(frame)
}

/** A pixel rect of `atlas` to a frame over its texture, with its mesh
 * when the atlas keeps a coverage mask. */
function frameOf(atlas: Atlas, x: number, y: number, w: number, h: number): Frame {
  let { width, height, texture } = atlas
  let frame: Frame = { texture, u0: x / width, v0: y / height, u1: (x + w) / width, v1: (y + h) / height }
  let mesh = atlas.mesh === undefined ? undefined : hullMesh(atlas.mesh.coverage, width, height, x, y, w, h)
  if (mesh !== undefined) frame.mesh = mesh
  return frame
}

/**
 * Slice a uniform sprite sheet into frames, row-major (left to right, then
 * top to bottom) - the layout every sheet packer and pixel-art tool emits.
 * Frames are returned in cell order, so `frames[row * cols + col]` addresses
 * a cell and an animation is a slice of consecutive indices.
 *
 * Cells that touch do not bleed at mip level 0: the layer shaders clamp
 * every sample into its frame (glsl.ts). A mip chain is different - its
 * texels straddle cell edges before sampling - so a sheet going through
 * `createAtlas` with `mipmap` is extruded first (`extrudeGrid`, whose
 * returned options slice the repacked sheet).
 *
 * The frames are frozen (Frame): derive one with a spread.
 */
export function grid(atlas: Atlas, cols: number, rows: number, opts?: GridOptions): Frame[] {
  if (!(cols > 0 && rows > 0 && Number.isInteger(cols) && Number.isInteger(rows))) {
    throw new Error(`grid: cols and rows must be positive integers, got ${cols} x ${rows}`)
  }
  checkAtlas("grid", atlas)
  let { width, height } = atlas
  let { spacing = 0, marginX = 0, marginY = 0 } = opts ?? {}
  let cellW = opts?.cellW ?? (width - marginX * 2 - spacing * (cols - 1)) / cols
  let cellH = opts?.cellH ?? (height - marginY * 2 - spacing * (rows - 1)) / rows
  if (!(cellW > 0 && cellH > 0)) {
    throw new Error(`grid: derived cell size ${cellW} x ${cellH} is not positive`)
  }
  let frames: Frame[] = []
  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      let x = marginX + col * (cellW + spacing)
      let y = marginY + row * (cellH + spacing)
      frames.push(stampFrame(frameOf(atlas, x, y, cellW, cellH)))
    }
  }
  return frames
}

/**
 * Name frames from a frame table: `{ hero: { x, y, w, h }, ... }` in atlas
 * pixels to `{ hero: Frame, ... }`. The named counterpart of `grid` for
 * hand-packed or tool-exported sheets; an entry's `anchorX`/`anchorY` and
 * `trim` (FrameEntry) become the frame's, the trim as fractions of its
 * untrimmed box and left out when the rect is the whole box. The key union
 * comes from the table you pass: an object literal (or a built table with
 * `satisfies FrameTable<...>` on the literal) gives a record whose every
 * name is checked; a table typed `FrameTable` (a JSON file read at run
 * time) gives back an index signature, so every name compiles, a typo
 * included, and no `!` is needed on a lookup - the scaffold's tsconfig does
 * not set noUncheckedIndexedAccess.
 *
 * Throws, naming the entry, on a field that is not a finite number, a
 * size not above zero, a rect outside the atlas, a trim whose box does not
 * hold the rect, and a non-finite anchor. A frame over an atlas with a
 * coverage mask carries the hull of its packed rect (the crop).
 *
 * The oldest atlas trap - frames addressed as whole-pixel rects that share
 * an edge bleed into each other, a sprite drifting by fractions of a pixel
 * flashing a one-texel line of the cell next door - is handled in the
 * layer shaders, which clamp every sample into its frame. What they cannot
 * handle is a mip chain, whose texels average across cell edges before
 * sampling: a sheet uploaded with `mipmap` is extruded first
 * (`extrudeRects`, whose returned table names the repacked rects).
 *
 * The frames are frozen, their trims too (Frame): derive one with a
 * spread. Every name of the table is a key of the record, `__proto__`
 * included.
 */
export function namedFrames<K extends string>(atlas: Atlas, table: FrameTable<K>): Record<K, Frame> {
  checkAtlas("namedFrames", atlas)
  let out = {} as Record<K, Frame>
  for (let name in table) {
    let entry = table[name]
    let site = `namedFrames: frame '${name}'`
    if (typeof entry !== "object" || entry === null) throw new Error(`${site} is not an entry { x, y, w, h }, got ${JSON.stringify(entry)}`)
    let { x, y, w, h } = entry
    if (!(finite(x) && finite(y) && finite(w) && finite(h))) throw new Error(`${site} needs finite x, y, w, h, got ${JSON.stringify(entry)}`)
    if (!(w > 0 && h > 0)) throw new Error(`${site} has non-positive size ${w} x ${h}`)
    if (x < 0 || y < 0 || x + w > atlas.width || y + h > atlas.height) {
      throw new Error(`${site} [${x}, ${y}, ${w}, ${h}] is not inside the ${atlas.width} x ${atlas.height} atlas`)
    }
    for (let key of ["anchorX", "anchorY"] as const) {
      if (entry[key] !== undefined && !finite(entry[key])) throw new Error(`${site}: ${key} must be a finite number, got ${entry[key]}`)
    }
    let frame = frameOf(atlas, x, y, w, h)
    if (entry.anchorX !== undefined) frame.anchorX = entry.anchorX
    if (entry.anchorY !== undefined) frame.anchorY = entry.anchorY
    let trim = entry.trim
    if (trim !== undefined) {
      if (typeof trim !== "object" || trim === null || !(finite(trim.x) && finite(trim.y) && finite(trim.w) && finite(trim.h))) {
        throw new Error(`${site}: trim needs finite x, y, w, h, got ${JSON.stringify(trim)}`)
      }
      if (trim.x < 0 || trim.y < 0 || trim.x + w > trim.w || trim.y + h > trim.h) {
        throw new Error(`${site}: the ${w} x ${h} rect at (${trim.x}, ${trim.y}) of its trim box does not fit the ${trim.w} x ${trim.h} box`)
      }
      if (trim.x !== 0 || trim.y !== 0 || trim.w !== w || trim.h !== h) {
        frame.trim = { x0: trim.x / trim.w, y0: trim.y / trim.h, x1: (trim.x + w) / trim.w, y1: (trim.y + h) / trim.h }
      }
    }
    // Defined, not assigned: a frame named `__proto__` is a key like any
    // other, where an assignment would set the record's prototype.
    Object.defineProperty(out, name, { value: stampFrame(frame), enumerable: true, writable: true, configurable: true })
  }
  return out
}

/** The whole texture as one frame (a plain image used as a sprite, a
 * render target shown by a sprite). Frozen (Frame): derive one with a
 * spread. */
export function fullFrame(atlas: Atlas): Frame {
  checkAtlas("fullFrame", atlas)
  return stampFrame(frameOf(atlas, 0, 0, atlas.width, atlas.height))
}
