// The .sol3s container and its vocabulary: the record layout, the chunk,
// run, ramp and SH blocks, encodeSplat and decodeSplat, and the reference
// decoders. The runtime side (splat.ts, the package root) reads a bake
// from here; the capture parsers and the bake live in splat-bake.ts, which
// no runtime module imports. Pure: no flux, gui or sol: import, so the
// runtime-free entry @solidrt/3d/splat (splat-data.ts) re-exports it.
//
// A .sol3s record IS the texel the splat shader fetches (one rgba32ui
// texel per splat, SPLAT_ATTRIBUTES as a byte layout - the field's 16-byte
// chunked record, what Unity's importer and PlayCanvas's compressed ply
// converged on) and its position word is the key the core sorts by depth
// against the chunk table, so runtime loading is a header parse plus byte
// views.

import type { VertexAttribute } from "@solidrt/core/gpu"

/** One baked splat record, 16 bytes = one rgba32ui texel, four words:
 * the position as 16-bit unorms over its chunk's position box (x in the
 * low half of word 0, y in its high half, z in the low half of word 1;
 * the high half of word 1 is the record's chunk index), the rotation as a
 * smallest-three quaternion (the largest component's index in the top
 * two bits, the other three as 10-bit unorms over [-1/sqrt2, 1/sqrt2] in
 * 1022 steps, zero exact, in index order at bits 20, 10 and 0; the
 * largest is made positive, so it derives as sqrt(1 - the rest)), and
 * the scale packed 11/10/11 bits over the chunk's log-scale box. The
 * sRGB color + opacity sit beside the record as an rgba8 texel of the
 * color block (SPLAT_COLOR_BYTES). decodeRecord is the reference decoder
 * the vertex stage agrees with. 16 bits of position is what the fine
 * detail of a trained capture needs: the field's 11 bits over a 256-splat
 * box moved a lizard's sub-millimetre scales by multiples of their size
 * (the plan's Findings). */
export const SPLAT_RECORD_BYTES = 16
/** Bytes per splat of the color block: sRGB r, g, b and opacity. */
export const SPLAT_COLOR_BYTES = 4
/** Texels of the record texture per splat (SPLAT_RECORD_BYTES / 16). */
export const SPLAT_RECORD_TEXELS = 1
/** Bytes per rgba32ui texel. */
export const SPLAT_TEXEL_BYTES = 16
/** The most splats in a chunk, a run of consecutive records whose box
 * the position and scale words are unorms over (the record carries its
 * chunk's index). The field's size (Unity, PlayCanvas): small enough that
 * a chunk's box is a few splats across where the cloud is dense, large
 * enough that the table is 0.3 bytes per splat. */
export const SPLAT_CHUNK_MAX = 256
/** The fewest splats a chunk is split down to where its box would move
 * a splat visibly (SPLAT_STEP_VISIBLE): sparse space costs chunk table
 * where it is sparse, never a wide box. */
export const SPLAT_CHUNK_MIN = 16
/** The most chunks a cloud holds: the record's 16-bit chunk index. A
 * bake past it stops splitting for precision and says so. */
export const SPLAT_CHUNK_LIMIT = 65536
/** Importance samples per chunk in the ramp block: sample i is the
 * importance at rank floor(i x len / samples) of the chunk's run, so a
 * prefix of the run is cut without reading a record. */
export const SPLAT_RAMP_SAMPLES = 16
/** Bytes per chunk of the run block (one u32: the run's first record). */
export const SPLAT_RUN_BYTES = 4
/** Bytes per chunk of the ramp block (SPLAT_RAMP_SAMPLES f32). */
export const SPLAT_RAMP_BYTES = 64
/** Floats per chunk record: position min xyz, position max xyz, log-scale
 * min xyz, log-scale max xyz - as three rgba32f texels (minX, minY, minZ,
 * maxX | maxY, maxZ, minSx, minSy | minSz, maxSx, maxSy, maxSz). */
export const SPLAT_CHUNK_FLOATS = 12
/** Bytes per chunk record (SPLAT_CHUNK_FLOATS x 4). */
export const SPLAT_CHUNK_BYTES = 48
/** Texels of the chunk texture per chunk. */
export const SPLAT_CHUNK_TEXELS = 3
/** Unorm bits of a position component (65536 steps over the chunk's
 * box per axis). */
export const SPLAT_POSITION_BITS = 16
/** Unorm bits of the packed scale word per axis (x at the top, then y, z
 * at the bottom): 11/10/11 fills the word. */
export const SPLAT_SCALE_BITS = [11, 10, 11]
/** Unorm bits per stored quaternion component. */
export const SPLAT_ROTATION_BITS = 10
/** Texels of the SH texture per splat for each degree 0..3: the
 * 3 x ((d + 1)^2 - 1) coefficients beyond DC as a byte each, sixteen
 * per texel (degree 1 = 9 bytes in 1 texel, 2 = 24 in 2, 3 = 45 in 3). */
export const SPLAT_SH_TEXELS = [0, 1, 2, 3]
/** The largest `.sol3s` file loadSplat reads by default (its `maxBytes`):
 * a file is outside input. A baked splat is at most 68 bytes (its record,
 * its color and three SH bands at a byte a coefficient) beside its share
 * of the chunk table and the runs, so ten million splats stay under it:
 * the 3d/splat tool's bound on what a .spz inflates to, not its 3 GiB
 * bound on a source .ply of 248 bytes a splat. */
export const MAX_SPLAT_FILE_BYTES = 1024 * 1024 * 1024
/** An SH coefficient byte decodes as (byte - SPLAT_SH_BYTE_ZERO) /
 * SPLAT_SH_BYTE_SCALE, spz's encoding: [-1, 1) in 1/128 steps. */
export const SPLAT_SH_BYTE_ZERO = 128
export const SPLAT_SH_BYTE_SCALE = 128

/** How a bake stores the SH bands beyond DC. "u8": a byte per coefficient
 * in SPLAT_SH_TEXELS texels per splat (exact for an spz, 16/32/48 bytes
 * per splat). "pq": product-quantized - each coefficient's rgb is first
 * split into a luma plane and a chroma plane (SPLAT_SH_SUBSPACES), the
 * planes are cut into SPLAT_SH_SUBSPACES by band, each subspace is
 * clustered at bake into a codebook of SPLAT_SH_PALETTE_SIZE entries by
 * k-means, and a splat stores one byte label per subspace
 * (SPLAT_SH_LABEL_BYTES per splat: 2/4/8 at degree 1/2/3) beside one
 * shared palette block; 6x less texture at degree 3, at the price of the
 * clustering error the bake reports. */
export type SplatShEncoding = "u8" | "pq"
/** One pq subspace: a run of `count` coefficients from `first` (3DGS
 * order) of one plane of the per-coefficient color transform the palette
 * stores - "luma" is the green channel, "chroma" the red and blue
 * channels as differences from green (r - g, b - g; exact on the byte
 * lattice, clamped to the byte range when a difference exceeds it, which
 * the report counts). */
export type SplatShSubspace = { plane: "luma" | "chroma"; first: number; count: number }
/** The pq subspaces, in the order degree d uses the first
 * SPLAT_SH_LABEL_BYTES[d] of: band 1 luma and chroma, band 2 luma and
 * chroma, band 3 luma in two halves, band 3 chroma in two halves. The real
 * SH basis is orthonormal, so squared coefficient error is the mean
 * squared color error over all view directions, and a band is the natural
 * unit of that error; luma and chroma are separate subspaces because a
 * capture's SH is mostly achromatic (rgb nearly equal) and one codebook
 * over rgb spends its codes along the gray axis and averages the rare hue
 * shifts away - measured on the lizard: a band split kept 0.3 of the
 * chroma norm at the median, this split keeps it all at the same luma
 * error; band 3 splits in two because it carries most of the luma error
 * and 256 codes over its 7 coefficients were measured at twice the error
 * of two subspaces. Every subspace's bytes (3, 6, 5, 10, 3, 4, 6, 8) fit
 * one 16-byte palette texel. */
export const SPLAT_SH_SUBSPACES: SplatShSubspace[] = [
  { plane: "luma", first: 0, count: 3 },
  { plane: "chroma", first: 0, count: 3 },
  { plane: "luma", first: 3, count: 5 },
  { plane: "chroma", first: 3, count: 5 },
  { plane: "luma", first: 8, count: 3 },
  { plane: "luma", first: 11, count: 4 },
  { plane: "chroma", first: 8, count: 3 },
  { plane: "chroma", first: 11, count: 4 },
]
/** Subspaces in use (= label bytes per splat and palette texels per entry)
 * at SH degree 0..3. */
export const SPLAT_SH_LABEL_BYTES = [0, 2, 4, 8]
/** Label texels per splat at SH degree 0..3: the labels ride an integer
 * texture of up to four bytes per texel (rg8ui at degree 1, rgba8ui
 * above), two texels at degree 3. */
export const SPLAT_SH_LABEL_TEXELS = [0, 1, 1, 2]
/** Bytes per label texel at SH degree 0..3. */
export const SPLAT_SH_LABEL_TEXEL_BYTES = [0, 2, 4, 4]
/** Codebook entries per subspace: what one label byte addresses. */
export const SPLAT_SH_PALETTE_SIZE = 256

/** The record as a byte layout, in word order. The core's depth sort keys
 * on iPosition as packed unorm16x3 words against the chunk table (the
 * hand-off declares that column and the engine keeps those 8 bytes per
 * splat beside its id, nothing else of the record); the shader reads the
 * same bytes as one uvec4 texel. */
export const SPLAT_ATTRIBUTES: VertexAttribute[] = [
  { name: "iPosition", format: "uint32x2" },
  { name: "iRotation", format: "uint32" },
  { name: "iScale", format: "uint32" },
]

/** What the bake lost, for the tool to print. `chunks` is the chunk
 * count and `runMin` the smallest chunk's splats (`capped` when the
 * SPLAT_CHUNK_LIMIT stopped the precision splits); `positionStep` is the
 * chunk's position step over the splat's largest axis (0.01: the step is
 * 1% of the splat), as the median and 99th percentile over the cloud and
 * the share of splats above SPLAT_STEP_VISIBLE; `shClamped` how many SH
 * coefficients fell outside the byte's [-1, 1) and were clamped;
 * `shPalette` (the "pq" encoding) what the codebooks lost, per subspace in
 * use: `rms` the root mean square error per coefficient and `p99` the 99th
 * percentile over splats of the largest coefficient error, both in byte
 * steps (1/SPLAT_SH_BYTE_SCALE; the u8 encoding's own rounding is 0.29 rms,
 * 0.5 max), and `clamped` how many chroma differences fell outside the
 * byte range. */
export type BakeReport = {
  chunks: number
  runMin: number
  capped: boolean
  positionStep: { median: number; p99: number; visibleShare: number }
  shClamped: number
  shPalette?: { rms: number[]; p99: number[]; clamped: number }
}
/** A position step above this fraction of the splat's largest axis is
 * where quantization starts to show; the report counts those splats. */
export const SPLAT_STEP_VISIBLE = 0.1

/** A parsed or loaded splat cloud: `records` is the record block
 * (SPLAT_ATTRIBUTES, SPLAT_RECORD_BYTES per splat, `count` of them) in
 * SPATIAL order - a k-d partition into chunks, each a run of
 * SPLAT_CHUNK_MIN..SPLAT_CHUNK_MAX consecutive records with a compact box,
 * ordered by importance (projected area times opacity) descending
 * inside, so a prefix of a run is its most important splats - `colors`
 * the color block (SPLAT_COLOR_BYTES per splat, in record order),
 * `chunks` the chunk table (SPLAT_CHUNK_BYTES per chunk), `runs` each
 * chunk's first record, `ramp` each chunk's SPLAT_RAMP_SAMPLES importance
 * samples along its run, `sh` the matching SH block (in record order) or
 * null at degree 0. From decodeSplat the blocks VIEW the container's
 * bytes. */
export type SplatData = {
  count: number
  records: Uint8Array
  colors: Uint8Array
  chunks: Uint8Array
  /** Chunk c's first record; its run ends at the next chunk's (the
   * last at `count`). One per chunk. */
  runs: Uint32Array
  /** Chunk c's importance ramp: SPLAT_RAMP_SAMPLES floats, sample i the
   * importance at rank floor(i x run length / samples) of its run,
   * non-increasing. */
  ramp: Float32Array
  /** [minX, minY, minZ, maxX, maxY, maxZ] of the splat centers. */
  bounds: Float32Array
  /** Spherical-harmonic bands baked beyond the base color (0..3). */
  shDegree: number
  /** How `sh` (and `shPalette`) hold the bands; "u8" at degree 0. */
  shEncoding: SplatShEncoding
  /** The per-splat SH block, in record order; null at degree 0. Under
   * "u8": count x SPLAT_SH_TEXELS[shDegree] texels of SPLAT_TEXEL_BYTES,
   * each splat's coefficients beyond DC as bytes, coefficient-major with
   * rgb interleaved (coefficient k of channel c at byte 3k + c),
   * zero-padded to its texels. Under "pq": SPLAT_SH_LABEL_BYTES[shDegree]
   * bytes per splat, the label of subspace j at byte j. */
  sh: Uint8Array | null
  /** Under "pq", the palette: SPLAT_SH_PALETTE_SIZE entries of
   * SPLAT_SH_LABEL_BYTES[shDegree] rgba32ui texels (entry e's subspace j
   * at texel e x subspaces + j), a texel holding the subspace's plane
   * values as bytes - a luma subspace its green coefficients in order, a
   * chroma subspace its red-minus-green coefficients then its
   * blue-minus-green ones - zero-padded. null otherwise. */
  shPalette: Uint8Array | null
  /** The capture was trained with the antialiasing compensation
   * (Mip-Splatting, nerfstudio's antialiased mode): the renderer scales
   * opacity by the dilation's determinant ratio. */
  antialiased: boolean
  /** What parseSplat's bake lost; not stored in the container. */
  report?: BakeReport
}

/** One record decoded: the reference the shader's decode must match. */
export type SplatRecord = {
  position: [number, number, number]
  /** Linear scales per axis. */
  scale: [number, number, number]
  /** Unit quaternion (w, x, y, z). */
  rotation: [number, number, number, number]
  /** sRGB color and opacity bytes. */
  color: [number, number, number, number]
}

export type SplatFormat = "ply" | "splat" | "spz"

// SH_COEFFICIENTS, the unorm ranges and shByteValue are shared with the
// bake (splat-bake.ts), which packs what this file decodes; no entry
// re-exports them.
// Coefficients per color channel beyond DC at SH degree 0..3:
// (d + 1)^2 - 1.
export const SH_COEFFICIENTS = [0, 3, 8, 15]

/** "SOLS" read as a little-endian u32. */
const MAGIC = 0x534c4f53
// Version 4: the 16-byte chunk-quantized record (its chunk index in word
// 1) in spatial order, the chunks as runs of 16..256 records ordered by
// importance inside, the run and ramp blocks beside the chunk table,
// y-up unless the bake kept orientation, the SH block as bytes or
// palette codes; the header carries count, chunkMax, chunkMin, shDegree,
// antialiased, bounds and the block ranges.
// (Version 2 was the 32-byte two-texel record with the covariance baked
// as halves and half-float SH; version 1 the 28-byte instance-attribute
// record of the first viewer.)
const VERSION = 4

// A position component's unorm range.
export const POSITION_MAX = (1 << SPLAT_POSITION_BITS) - 1
// The scale word's unorm range and shift per axis (x at the top).
export const SCALE_MAX = SPLAT_SCALE_BITS.map(b => (1 << b) - 1)
export const SCALE_SHIFT = [SPLAT_SCALE_BITS[1]! + SPLAT_SCALE_BITS[2]!, SPLAT_SCALE_BITS[2]!, 0]
// The stored quaternion components span an even number of steps, so the
// midpoint (a zero component: every axis-aligned splat) is a code of its
// own and decodes exactly; the one unused code costs a tenth of a percent
// of range.
export const ROTATION_MAX = (1 << SPLAT_ROTATION_BITS) - 2
const ROTATION_MASK = (1 << SPLAT_ROTATION_BITS) - 1

// Axis `k` of a packed scale word back to [lo, hi].
function unpackScale(word: number, k: number, lo: number, hi: number): number {
  let q = (word >>> SCALE_SHIFT[k]!) & SCALE_MAX[k]!
  return lo + (q / SCALE_MAX[k]!) * (hi - lo)
}

// A 16-bit position unorm back to [lo, hi].
let unpackPosition = (q: number, lo: number, hi: number): number => lo + (q / POSITION_MAX) * (hi - lo)

function unpackRotation(word: number): [number, number, number, number] {
  let q: [number, number, number, number] = [0, 0, 0, 0]
  let largest = word >>> 30
  let shift = 2 * SPLAT_ROTATION_BITS
  let sum = 0
  for (let k = 0; k < 4; k++) {
    if (k === largest) continue
    let u = (word >>> shift) & ROTATION_MASK
    let v = ((u / ROTATION_MAX) * 2 - 1) / Math.SQRT2
    q[k] = v
    sum += v * v
    shift -= SPLAT_ROTATION_BITS
  }
  q[largest] = Math.sqrt(Math.max(0, 1 - sum))
  return q
}

// A clamped coefficient byte to its value (shValueByte in the bake is
// the way back).
export let shByteValue = (b: number): number => (b - SPLAT_SH_BYTE_ZERO) / SPLAT_SH_BYTE_SCALE

/**
 * Decode record `slot` of a cloud against its chunk: the reference the
 * shader's decode agrees with, for tests, tools and any app reading a
 * bake back (per-record work, so not for whole clouds at runtime).
 */
export function decodeRecord(data: SplatData, slot: number): SplatRecord {
  if (!(Number.isInteger(slot) && slot >= 0 && slot < data.count)) throw new Error("decodeRecord: slot " + slot + " is outside the cloud's " + data.count + " records")
  let rdv = new DataView(data.records.buffer, data.records.byteOffset + slot * SPLAT_RECORD_BYTES, SPLAT_RECORD_BYTES)
  let xy = rdv.getUint32(0, true)
  let zc = rdv.getUint32(4, true)
  let z = zc & POSITION_MAX
  let cdv = new DataView(data.chunks.buffer, data.chunks.byteOffset + (zc >>> SPLAT_POSITION_BITS) * SPLAT_CHUNK_BYTES, SPLAT_CHUNK_BYTES)
  let chunk = (f: number) => cdv.getFloat32(f * 4, true)
  let scale = rdv.getUint32(12, true)
  let at = slot * SPLAT_COLOR_BYTES
  return {
    position: [unpackPosition(xy & POSITION_MAX, chunk(0), chunk(3)), unpackPosition(xy >>> SPLAT_POSITION_BITS, chunk(1), chunk(4)), unpackPosition(z, chunk(2), chunk(5))],
    scale: [Math.exp(unpackScale(scale, 0, chunk(6), chunk(9))), Math.exp(unpackScale(scale, 1, chunk(7), chunk(10))), Math.exp(unpackScale(scale, 2, chunk(8), chunk(11)))],
    rotation: unpackRotation(rdv.getUint32(8, true)),
    color: [data.colors[at]!, data.colors[at + 1]!, data.colors[at + 2]!, data.colors[at + 3]!],
  }
}

/**
 * Decode record `slot`'s SH coefficients beyond DC (coefficient-major,
 * rgb interleaved: coefficient k of channel c at 3k + c), 3 x ((d + 1)^2
 * - 1) of them; empty at degree 0.
 */
export function decodeSh(data: SplatData, slot: number): Float32Array {
  if (!(Number.isInteger(slot) && slot >= 0 && slot < data.count)) throw new Error("decodeSh: slot " + slot + " is outside the cloud's " + data.count + " records")
  let D = SH_COEFFICIENTS[data.shDegree]!
  let out = new Float32Array(D * 3)
  if (data.sh === null) return out
  if (data.shEncoding === "u8") {
    let base = slot * SPLAT_SH_TEXELS[data.shDegree]! * SPLAT_TEXEL_BYTES
    for (let j = 0; j < D * 3; j++) out[j] = shByteValue(data.sh[base + j]!)
    return out
  }
  if (data.shPalette === null) throw new Error("decodeSh: a pq-encoded cloud without its palette")
  let subspaces = SPLAT_SH_LABEL_BYTES[data.shDegree]!
  // Luma first (green), then the chroma differences added to it.
  for (let pass of ["luma", "chroma"] as const) {
    for (let j = 0; j < subspaces; j++) {
      let { plane, first, count } = SPLAT_SH_SUBSPACES[j]!
      if (plane !== pass) continue
      let at = (data.sh[slot * subspaces + j]! * subspaces + j) * SPLAT_TEXEL_BYTES
      for (let k = 0; k < count; k++) {
        let g = (first + k) * 3 + 1
        if (plane === "luma") {
          out[g] = shByteValue(data.shPalette[at + k]!)
        } else {
          out[g - 1] = out[g]! + shByteValue(data.shPalette[at + k]!)
          out[g + 1] = out[g]! + shByteValue(data.shPalette[at + count + k]!)
        }
      }
    }
  }
  return out
}

/**
 * The chunk table's position boxes as the engine's packed key takes them
 * (`transferRecords`' `packed.bounds`): six floats per chunk, min xyz
 * then max xyz, in chunk order - the first half of each chunk record.
 */
export function splatChunkBounds(data: SplatData): Float32Array {
  let chunks = data.chunks.byteLength / SPLAT_CHUNK_BYTES
  let out = new Float32Array(chunks * 6)
  let dv = new DataView(data.chunks.buffer, data.chunks.byteOffset, data.chunks.byteLength)
  for (let c = 0; c < chunks; c++) {
    for (let f = 0; f < 6; f++) out[c * 6 + f] = dv.getFloat32(c * SPLAT_CHUNK_BYTES + f * 4, true)
  }
  return out
}

type Block = { offset: number; bytes: number }

type Header = {
  count: number
  chunkMax: number
  chunkMin: number
  shDegree: number
  antialiased: boolean
  bounds: number[]
  records: Block
  colors: Block
  chunks: Block
  runs: Block
  ramp: Block
  sh?: Block & { encoding: SplatShEncoding; palette?: Block }
}

// The per-splat SH block's byte length for a cloud under `encoding`: the
// coefficient texels or the label bytes per splat times the count; 0 at
// degree 0.
function shBytesOf(count: number, shDegree: number, encoding: SplatShEncoding): number {
  if (encoding === "pq") return count * SPLAT_SH_LABEL_BYTES[shDegree]!
  return count * SPLAT_SH_TEXELS[shDegree]! * SPLAT_TEXEL_BYTES
}

// The palette block's byte length: the codebook texels under pq, 0 under u8
// or at degree 0.
function paletteBytesOf(shDegree: number, encoding: SplatShEncoding): number {
  if (encoding !== "pq" || shDegree === 0) return 0
  return SPLAT_SH_PALETTE_SIZE * SPLAT_SH_LABEL_BYTES[shDegree]! * SPLAT_TEXEL_BYTES
}

// The shape checks encode and decode share, naming `site`: the chunk
// count is the chunk table's, and the run and ramp blocks match it.
function checkShape(site: string, count: number, shDegree: number, encoding: SplatShEncoding, bounds: ArrayLike<number>, records: number, colors: number, chunks: number, runs: number, ramp: number, sh: number, palette: number): void {
  if (!(Number.isInteger(count) && count >= 0)) throw new Error(site + ": count must be a non-negative integer, got " + count)
  if (records !== count * SPLAT_RECORD_BYTES) throw new Error(site + ": the record block holds " + records + " bytes, not " + count + " whole splat records")
  if (colors !== count * SPLAT_COLOR_BYTES) throw new Error(site + ": the color block holds " + colors + " bytes, not " + count + " rgba8 colors")
  if (chunks % SPLAT_CHUNK_BYTES !== 0) throw new Error(site + ": the chunk table holds " + chunks + " bytes, not whole " + SPLAT_CHUNK_BYTES + "-byte chunks")
  let chunkCount = chunks / SPLAT_CHUNK_BYTES
  if (chunkCount > SPLAT_CHUNK_LIMIT) throw new Error(site + ": " + chunkCount + " chunks; the record's chunk index holds " + SPLAT_CHUNK_LIMIT)
  if ((count === 0) !== (chunkCount === 0) || chunkCount > count) throw new Error(site + ": " + chunkCount + " chunks for " + count + " splats")
  if (runs !== chunkCount * SPLAT_RUN_BYTES) throw new Error(site + ": the run block holds " + runs + " bytes, not " + chunkCount + " run starts")
  if (ramp !== chunkCount * SPLAT_RAMP_BYTES) throw new Error(site + ": the ramp block holds " + ramp + " bytes, not " + chunkCount + " chunk ramps")
  if (bounds.length !== 6) throw new Error(site + ": bounds must be [minX, minY, minZ, maxX, maxY, maxZ]")
  if (!(Number.isInteger(shDegree) && shDegree >= 0 && shDegree <= 3)) throw new Error(site + ": shDegree must be 0..3, got " + shDegree)
  if (encoding !== "u8" && encoding !== "pq") throw new Error(site + ": SH encoding '" + String(encoding) + "' is not supported (u8, pq)")
  if (sh !== shBytesOf(count, shDegree, encoding)) throw new Error(site + ": the SH block holds " + sh + " bytes; degree " + shDegree + " as " + encoding + " over " + count + " splats needs " + shBytesOf(count, shDegree, encoding))
  if (palette !== paletteBytesOf(shDegree, encoding)) throw new Error(site + ": the SH palette holds " + palette + " bytes; degree " + shDegree + " as " + encoding + " needs " + paletteBytesOf(shDegree, encoding))
}

/**
 * Serialize a splat cloud into the .sol3s container, all little-endian:
 * "SOLS" u32 | version u32 | jsonLength u32 | json (padded to 4) |
 * payload. The JSON header carries count, chunkMax, chunkMin, shDegree,
 * antialiased, bounds and the byte range of the record block, the color
 * block, the chunk table, the run block, the ramp block and (above degree
 * 0) the SH block with its encoding and, under pq, its palette block; the
 * payload is the blocks verbatim, each starting 4-aligned.
 */
export function encodeSplat(data: SplatData): Uint8Array {
  checkShape("encodeSplat", data.count, data.shDegree, data.shEncoding, data.bounds, data.records.byteLength, data.colors.byteLength, data.chunks.byteLength, data.runs.byteLength, data.ramp.byteLength, data.sh?.byteLength ?? 0, data.shPalette?.byteLength ?? 0)
  let shBytes = shBytesOf(data.count, data.shDegree, data.shEncoding)
  let paletteBytes = paletteBytesOf(data.shDegree, data.shEncoding)
  // Blocks start 4-aligned (decodeSplat views them as typed arrays); a
  // byte-sized block (the pq labels) is followed by zero padding.
  let at = 0
  let next = (bytes: number): Block => {
    at += (4 - (at % 4)) % 4
    let block = { offset: at, bytes }
    at += bytes
    return block
  }
  let header: Header = {
    count: data.count,
    chunkMax: SPLAT_CHUNK_MAX,
    chunkMin: SPLAT_CHUNK_MIN,
    shDegree: data.shDegree,
    antialiased: data.antialiased === true,
    bounds: Array.from(data.bounds),
    records: next(data.records.byteLength),
    colors: next(data.colors.byteLength),
    chunks: next(data.chunks.byteLength),
    runs: next(data.runs.byteLength),
    ramp: next(data.ramp.byteLength),
  }
  if (shBytes > 0) {
    header.sh = { ...next(shBytes), encoding: data.shEncoding }
    if (paletteBytes > 0) header.sh.palette = next(paletteBytes)
  }
  let json = new TextEncoder().encode(JSON.stringify(header))
  let jsonPadded = json.byteLength + ((4 - (json.byteLength % 4)) % 4)
  let out = new Uint8Array(12 + jsonPadded + at)
  let dv = new DataView(out.buffer)
  dv.setUint32(0, MAGIC, true)
  dv.setUint32(4, VERSION, true)
  dv.setUint32(8, json.byteLength, true)
  out.set(json, 12)
  let payload = 12 + jsonPadded
  out.set(data.records, payload + header.records.offset)
  out.set(data.colors, payload + header.colors.offset)
  out.set(data.chunks, payload + header.chunks.offset)
  out.set(new Uint8Array(data.runs.buffer, data.runs.byteOffset, data.runs.byteLength), payload + header.runs.offset)
  out.set(new Uint8Array(data.ramp.buffer, data.ramp.byteOffset, data.ramp.byteLength), payload + header.ramp.offset)
  if (data.sh !== null && shBytes > 0) out.set(data.sh, payload + header.sh!.offset)
  if (data.shPalette !== null && paletteBytes > 0) out.set(data.shPalette, payload + header.sh!.palette!.offset)
  return out
}

/**
 * Read a .sol3s container back into SplatData. The blocks are VIEWS onto
 * `bytes` (copied once only when the input is not 4-aligned), so the
 * bytes must outlive the data - which is the point: loading a bake is a
 * header parse, and the views upload as-is.
 */
export function decodeSplat(bytes: Uint8Array): SplatData {
  if (bytes.byteOffset % 4 !== 0) bytes = new Uint8Array(bytes)
  if (bytes.byteLength < 12) throw new Error("decodeSplat: not a splat file (too short)")
  let dv = new DataView(bytes.buffer, bytes.byteOffset, 12)
  if (dv.getUint32(0, true) !== MAGIC) throw new Error("decodeSplat: not a splat file (bad magic)")
  let version = dv.getUint32(4, true)
  if (version !== VERSION) throw new Error("decodeSplat: version " + version + ", expected " + VERSION + " - convert it again with `sol tool 3d/splat`")
  let jsonLength = dv.getUint32(8, true)
  if (bytes.byteLength < 12 + jsonLength) throw new Error("decodeSplat: shorter than its header")
  let header: Header = JSON.parse(new TextDecoder().decode(bytes.subarray(12, 12 + jsonLength)))
  let payload = 12 + jsonLength + ((4 - (jsonLength % 4)) % 4)
  if (header.chunkMax !== SPLAT_CHUNK_MAX || header.chunkMin !== SPLAT_CHUNK_MIN) throw new Error("decodeSplat: chunks of " + header.chunkMin + ".." + header.chunkMax + " splats, expected " + SPLAT_CHUNK_MIN + ".." + SPLAT_CHUNK_MAX)
  let encoding: SplatShEncoding = header.sh?.encoding ?? "u8"
  checkShape("decodeSplat", header.count, header.shDegree, encoding, header.bounds, header.records?.bytes ?? -1, header.colors?.bytes ?? -1, header.chunks?.bytes ?? -1, header.runs?.bytes ?? -1, header.ramp?.bytes ?? -1, header.sh?.bytes ?? 0, header.sh?.palette?.bytes ?? 0)
  let block = (b: Block, name: string): Uint8Array => {
    if (!(Number.isInteger(b.offset) && b.offset >= 0 && b.offset % 4 === 0) || bytes.byteLength < payload + b.offset + b.bytes) throw new Error("decodeSplat: shorter than its " + name + " block (or the block is not 4-aligned)")
    return bytes.subarray(payload + b.offset, payload + b.offset + b.bytes)
  }
  let runs = block(header.runs, "run")
  let ramp = block(header.ramp, "ramp")
  let sh: Uint8Array | null = null
  let shPalette: Uint8Array | null = null
  if (header.sh !== undefined && header.sh.bytes > 0) {
    sh = block(header.sh, "SH")
    if (header.sh.palette !== undefined) shPalette = block(header.sh.palette, "SH palette")
  }
  return {
    count: header.count,
    records: block(header.records, "record"),
    colors: block(header.colors, "color"),
    chunks: block(header.chunks, "chunk"),
    runs: new Uint32Array(runs.buffer, runs.byteOffset, runs.byteLength / SPLAT_RUN_BYTES),
    ramp: new Float32Array(ramp.buffer, ramp.byteOffset, ramp.byteLength / 4),
    bounds: Float32Array.from(header.bounds),
    shDegree: header.shDegree,
    shEncoding: header.shDegree > 0 ? encoding : "u8",
    sh,
    shPalette,
    antialiased: header.antialiased === true,
  }
}
