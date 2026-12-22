// The splat capture parsers (.ply, .splat, gunzipped .spz) and the bake
// that turns a capture into SplatData, for `sol tool 3d/splat` and any app
// bake script under bun, through the runtime-free entry @solidrt/3d/splat
// (splat-data.ts). No runtime module imports this file: an app loads the
// .sol3s the bake writes (splat-file.ts), never a capture.
//
// The bake quantizes against chunks of up to 256 splats (positions as
// 16-bit and log scales as 11/10/11-bit unorms over the chunk's box, the
// rotation as a smallest-three quaternion, color rgba8), stores the
// records in spatial order - a chunk is a RUN of consecutive records,
// split finer where the box would move a splat visibly, ordered by
// importance inside, so the engine culls a run by its box and cuts it
// where its splats fall under a screen contribution - packs the
// spherical-harmonic bands beyond DC as a byte per coefficient or a
// palette code, and stands a y-down capture up to y-up, deleting the
// orientation footgun every viewer pushes onto the app.

import {
  POSITION_MAX,
  ROTATION_MAX,
  SCALE_MAX,
  SCALE_SHIFT,
  SH_COEFFICIENTS,
  shByteValue,
  SPLAT_CHUNK_BYTES,
  SPLAT_CHUNK_FLOATS,
  SPLAT_CHUNK_LIMIT,
  SPLAT_CHUNK_MAX,
  SPLAT_CHUNK_MIN,
  SPLAT_COLOR_BYTES,
  SPLAT_POSITION_BITS,
  SPLAT_RAMP_SAMPLES,
  SPLAT_RECORD_BYTES,
  SPLAT_ROTATION_BITS,
  SPLAT_SCALE_BITS,
  SPLAT_SH_BYTE_SCALE,
  SPLAT_SH_BYTE_ZERO,
  SPLAT_SH_LABEL_BYTES,
  SPLAT_SH_PALETTE_SIZE,
  SPLAT_SH_SUBSPACES,
  SPLAT_SH_TEXELS,
  SPLAT_STEP_VISIBLE,
  SPLAT_TEXEL_BYTES,
} from "./splat-file.ts"
import type { BakeReport, SplatData, SplatFormat, SplatShEncoding, SplatShSubspace } from "./splat-file.ts"

export type ParseSplatOptions = {
  /** The input format; sniffed from the bytes when omitted (.ply and .spz
   * carry magic; anything else must be whole 32-byte .splat records). */
  format?: SplatFormat
  /** Keep the capture's own orientation. By default a y-down capture
   * (.ply and .splat are COLMAP-framed) is stood up to y-up at bake -
   * exact and free, positions, rotations and SH coefficients rotated
   * together - so a baked splat drops into a scene like any model; .spz
   * is y-up already and never flips. */
  keepOrientation?: boolean
  /** Spherical-harmonic bands to bake beyond the base color, 0..3,
   * capped at what the capture holds (.splat has none). Default 0: the
   * view-dependent bands cost texture (1/2/4 bytes per splat palette-coded,
   * 16/32/48 as bytes), so a bake opts in. */
  shDegree?: number
  /** How the bands are stored (SplatShEncoding). Default "pq": the
   * k-means palette, 12x less texture at degree 3 for a clustering error
   * the report states. "u8" keeps every coefficient as a byte - exact for
   * an spz, and the reference when judging a palette bake. */
  shEncoding?: SplatShEncoding
  /** The capture was trained antialiased (Mip-Splatting, nerfstudio's
   * `antialiased` rasterization); a per-capture fact the trainer knows
   * and the file carries. Default false (vanilla 3DGS). */
  antialiased?: boolean
}

// The zeroth spherical harmonic: color = 0.5 + SH_C0 * f_dc, the 3DGS
// DC-band to base-color mapping every viewer applies.
const SH_C0 = 0.28209479177387814
// The y-up flip (a half turn about x: y and z negate) on the 15 basis
// functions beyond DC, in the 3DGS order (y, z, x | xy, yz, 2zz-xx-yy, xz,
// xx-yy | y(3xx-yy), xyz, y(4zz-xx-yy), z(2zz-3xx-3yy), x(4zz-xx-yy),
// z(xx-yy), x(xx-3yy)): a basis odd in (y, z) together flips sign, so its
// coefficient negates to keep the color at the rotated direction.
const SH_FLIP_SIGN = [-1, -1, 1, -1, 1, 1, -1, 1, -1, 1, -1, -1, 1, -1, 1]
// spz stores an SH coefficient as a byte around 128: (byte - 128) / 128.
const SPZ_SH_SCALE = 128
// spz packs the DC band as u8 around 0.5 with this scale (Niantic's
// load-spz.cc colorScale): dc = (byte / 255 - 0.5) / SPZ_COLOR_SCALE.
const SPZ_COLOR_SCALE = 0.15
// spz packs log scales as u8 sixteenths offset by -10: exp(byte / 16 - 10).
const SPZ_SCALE_OFFSET = 10
const SPZ_SCALE_STEP = 16

/** The de-facto .splat interchange record (antimatter15): position
 * float32x3, scale float32x3, sRGB color + opacity unorm8x4, rotation
 * quaternion (w, x, y, z) as unorm8 around 128. */
const SPLAT_IN_BYTES = 32

// spz (gunzipped) header: magic, version, count as u32, then shDegree,
// fractionalBits, flags, reserved as bytes.
const SPZ_MAGIC = 0x5053474e
const SPZ_HEADER_BYTES = 16
// spz version 2 packs rotations as the quaternion's first three (x, y, z
// around 127.5, w derived); version 3 as smallest-three in four bytes.
// Version 1 (float16 positions) was never released and version 4 moved to
// zstd streams; both are rejected by name.
const SPZ_VERSIONS = [2, 3]
// Smallest-three fields: 9-bit magnitudes scaled by 1/sqrt(2), a sign bit
// each, the largest component's index in the top two bits.
const SPZ_ROT_MAG_BITS = 9
// Coefficients per color channel for SH degree 1..3 (bands beyond DC).
const SPZ_SH_DIM = [0, 3, 8, 15]

// Log scales are clamped into this range before quantization: a trainer
// can drive a scale to zero (log of minus infinity), and nothing on screen
// is smaller than e^-12 or larger than e^10 scene units.
const SPLAT_LOG_SCALE_MIN = -12
const SPLAT_LOG_SCALE_MAX = 10

// The parsers' common product, before the bake: linear scales, (w,x,y,z)
// rotations (normalized at bake), sRGB color + opacity bytes, and the SH
// coefficients beyond DC at `shDegree` (coefficient-major, rgb
// interleaved: sh[(i * D + k) * 3 + c], D = SH_COEFFICIENTS[shDegree]).
// `flip` marks a y-down source the bake stands up.
type Gaussians = {
  count: number
  positions: Float32Array
  scales: Float32Array
  rotations: Float32Array
  colors: Uint8Array
  shDegree: number
  sh: Float32Array | null
  flip: boolean
}

let sigmoid = (x: number) => 1 / (1 + Math.exp(-x))
let colorByte = (v: number) => Math.round(Math.min(1, Math.max(0, v)) * 255)

/**
 * Parse a captured splat cloud - a trainer's .ply, the de-facto .splat
 * interchange, or a gunzipped .spz (Niantic; the container is
 * gzip-compressed, and this entry stays decompression-free, so hand it
 * the inflated bytes - `sol tool 3d/splat` does) - into baked SplatData:
 * chunk-quantized records in spatial order (runs ordered by importance,
 * projected area times opacity, inside), y-up by default, bounds
 * measured, the loss reported. Runs anywhere (bun, the runtime); for a capture of real
 * size run it at pack time and ship encodeSplat's .sol3s.
 */
export function parseSplat(bytes: Uint8Array, opts?: ParseSplatOptions): SplatData {
  let format = opts?.format ?? sniffFormat(bytes)
  let degree = opts?.shDegree ?? 0
  if (!(Number.isInteger(degree) && degree >= 0 && degree <= 3)) throw new Error("parseSplat: shDegree must be an integer 0..3, got " + degree)
  let encoding = opts?.shEncoding ?? "pq"
  if (encoding !== "u8" && encoding !== "pq") throw new Error("parseSplat: shEncoding must be \"u8\" or \"pq\", got " + String(encoding))
  let raw = format === "ply" ? parsePly(bytes, degree) : format === "spz" ? parseSpz(bytes, degree) : parseDotSplat(bytes)
  if (opts?.keepOrientation === true) raw.flip = false
  return bake(raw, opts?.antialiased === true, encoding)
}

function sniffFormat(bytes: Uint8Array): SplatFormat {
  if (bytes.length >= 4 && bytes[0] === 0x70 && bytes[1] === 0x6c && bytes[2] === 0x79 && (bytes[3] === 0x0a || bytes[3] === 0x0d)) return "ply"
  if (bytes.length >= 4) {
    let dv = new DataView(bytes.buffer, bytes.byteOffset, 4)
    if (dv.getUint32(0, true) === SPZ_MAGIC) return "spz"
  }
  if (bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b) {
    throw new Error("parseSplat: gzip-compressed input (.spz files are); gunzip the bytes first - sol tool 3d/splat does")
  }
  if (bytes.length > 0 && bytes.length % SPLAT_IN_BYTES === 0) return "splat"
  throw new Error("parseSplat: unrecognized input - not a .ply, not a gunzipped .spz, and not whole 32-byte .splat records")
}

// One property of a .ply vertex element: its byte offset in a record and
// whether it is a 32-bit float (the only type the trainer fields use).
type PlyProperty = { offset: number; float: boolean }

// A 3DGS trainer's .ply: binary little-endian, a leading `vertex` element
// whose properties carry raw training values - log scales, pre-sigmoid
// opacity, the DC band as SH coefficients, the quaternion (w, x, y, z)
// in rot_0..3, and the higher bands as f_rest_0..(3D - 1) laid out
// channel-major (coefficient k of channel c at f_rest_[c * D + k], D the
// file's coefficients per channel). `degree` caps the bands read.
function parsePly(bytes: Uint8Array, degree: number): Gaussians {
  // The header is ASCII up to "end_header" and its newline.
  let probe = new TextDecoder().decode(bytes.subarray(0, Math.min(bytes.length, 65536)))
  let mark = probe.indexOf("end_header")
  if (mark < 0) throw new Error("parseSplat: .ply header end not found (or a header past 64 KiB)")
  let headerEnd = probe.indexOf("\n", mark)
  if (headerEnd < 0) throw new Error("parseSplat: .ply header end not terminated")
  let lines = probe
    .slice(0, headerEnd)
    .split("\n")
    .map(l => l.trim())
  if (lines[0] !== "ply") throw new Error("parseSplat: not a .ply file")
  let format = lines.find(l => l.startsWith("format "))
  if (format !== "format binary_little_endian 1.0") {
    throw new Error("parseSplat: .ply format must be binary_little_endian 1.0, got '" + (format ?? "none") + "'")
  }

  const SIZES: Record<string, number> = { char: 1, int8: 1, uchar: 1, uint8: 1, short: 2, int16: 2, ushort: 2, uint16: 2, int: 4, int32: 4, uint: 4, uint32: 4, float: 4, float32: 4, double: 8, float64: 8 }
  let count = -1
  let stride = 0
  let properties = new Map<string, PlyProperty>()
  let element: string | null = null
  for (let line of lines) {
    let words = line.split(/\s+/)
    if (words[0] === "element") {
      if (element === "vertex") break
      element = words[1] ?? null
      if (element === "vertex") count = Number(words[2])
    } else if (words[0] === "property" && element === "vertex") {
      if (words[1] === "list") throw new Error("parseSplat: .ply vertex element has a list property; records must be fixed-size")
      let size = SIZES[words[1]!]
      let name = words[2]
      if (size === undefined || name === undefined) throw new Error("parseSplat: malformed .ply property '" + line + "'")
      properties.set(name, { offset: stride, float: words[1] === "float" || words[1] === "float32" })
      stride += size
    } else if (words[0] === "property" && element !== null && element !== "vertex") {
      // Data of an element BEFORE vertex would shift the vertex block by
      // an amount only its data knows; trainers write vertex first.
      throw new Error("parseSplat: .ply has element '" + element + "' before vertex; only vertex-first files are supported")
    }
  }
  if (count < 0) throw new Error("parseSplat: .ply has no vertex element")

  const FIELDS = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"]
  let at: number[] = FIELDS.map(name => {
    let p = properties.get(name)
    if (p === undefined) throw new Error("parseSplat: .ply vertex element is missing '" + name + "' - not a 3DGS capture?")
    if (!p.float) throw new Error("parseSplat: .ply property '" + name + "' must be float")
    return p.offset
  })

  // The higher bands: however many f_rest_* the file carries (0, 9, 24
  // or 45), read down to the requested degree.
  let restCount = 0
  while (properties.has("f_rest_" + restCount)) restCount++
  if (restCount % 3 !== 0 || !SH_COEFFICIENTS.includes(restCount / 3)) {
    throw new Error("parseSplat: .ply carries " + restCount + " f_rest properties; expected 0, 9, 24 or 45")
  }
  let fileD = restCount / 3
  let shDegree = Math.min(degree, SH_COEFFICIENTS.indexOf(fileD))
  let D = SH_COEFFICIENTS[shDegree]!
  let restAt: number[] = []
  for (let c = 0; c < 3; c++) {
    for (let k = 0; k < D; k++) {
      let p = properties.get("f_rest_" + (c * fileD + k))!
      if (!p.float) throw new Error("parseSplat: .ply property 'f_rest_" + (c * fileD + k) + "' must be float")
      restAt.push(p.offset)
    }
  }

  let base = headerEnd + 1
  if (bytes.length < base + count * stride) throw new Error("parseSplat: .ply shorter than its " + count + " vertices")
  let dv = new DataView(bytes.buffer, bytes.byteOffset + base, count * stride)
  let out = emptyGaussians(count, true, shDegree)
  let rec = 0
  let read = (f: number) => dv.getFloat32(rec + at[f]!, true)
  for (let i = 0; i < count; i++) {
    rec = i * stride
    if (out.sh !== null) {
      for (let c = 0; c < 3; c++) {
        for (let k = 0; k < D; k++) out.sh[(i * D + k) * 3 + c] = dv.getFloat32(rec + restAt[c * D + k]!, true)
      }
    }
    out.positions[i * 3] = read(0)
    out.positions[i * 3 + 1] = read(1)
    out.positions[i * 3 + 2] = read(2)
    out.colors[i * 4] = colorByte(0.5 + SH_C0 * read(3))
    out.colors[i * 4 + 1] = colorByte(0.5 + SH_C0 * read(4))
    out.colors[i * 4 + 2] = colorByte(0.5 + SH_C0 * read(5))
    out.colors[i * 4 + 3] = colorByte(sigmoid(read(6)))
    out.scales[i * 3] = Math.exp(read(7))
    out.scales[i * 3 + 1] = Math.exp(read(8))
    out.scales[i * 3 + 2] = Math.exp(read(9))
    out.rotations[i * 4] = read(10)
    out.rotations[i * 4 + 1] = read(11)
    out.rotations[i * 4 + 2] = read(12)
    out.rotations[i * 4 + 3] = read(13)
  }
  return out
}

// The .splat record: everything already activated (linear scales, sRGB
// color + opacity bytes), the quaternion (w, x, y, z) as unorm8 around 128.
function parseDotSplat(bytes: Uint8Array): Gaussians {
  if (bytes.length % SPLAT_IN_BYTES !== 0) throw new Error("parseSplat: .splat length is not whole 32-byte records")
  let count = bytes.length / SPLAT_IN_BYTES
  let dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let out = emptyGaussians(count, true, 0)
  for (let i = 0; i < count; i++) {
    let rec = i * SPLAT_IN_BYTES
    for (let k = 0; k < 3; k++) {
      out.positions[i * 3 + k] = dv.getFloat32(rec + k * 4, true)
      out.scales[i * 3 + k] = dv.getFloat32(rec + 12 + k * 4, true)
    }
    for (let k = 0; k < 4; k++) {
      out.colors[i * 4 + k] = bytes[rec + 24 + k]!
      out.rotations[i * 4 + k] = (bytes[rec + 28 + k]! - 128) / 128
    }
  }
  return out
}

// A gunzipped .spz: 16-byte header, then per-attribute blocks in file
// order - positions (24-bit fixed point), alphas (sigmoid as u8), colors
// (DC band around 0.5), scales (log sixteenths), rotations (version 2:
// first-three; version 3: smallest-three), SH (a byte per coefficient
// around 128, coefficient-major with rgb interleaved: coefficient k of
// channel c of splat i at (i * shDim + k) * 3 + c). spz stores y-up (RUB)
// already, so it never flips. `degree` caps the bands read.
function parseSpz(bytes: Uint8Array, degree: number): Gaussians {
  if (bytes.length < SPZ_HEADER_BYTES) throw new Error("parseSplat: .spz too short for its header")
  let dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (dv.getUint32(0, true) !== SPZ_MAGIC) throw new Error("parseSplat: bad .spz magic")
  let version = dv.getUint32(4, true)
  if (!SPZ_VERSIONS.includes(version)) {
    throw new Error("parseSplat: .spz version " + version + " is not supported (version 2 or 3; 4+ moved to zstd streams)")
  }
  let count = dv.getUint32(8, true)
  let shDegree = bytes[12]!
  let fractionalBits = bytes[13]!
  if (shDegree > 3) throw new Error("parseSplat: .spz SH degree " + shDegree + " out of range")
  let rotBytes = version === 2 ? 3 : 4
  let positionsAt = SPZ_HEADER_BYTES
  let alphasAt = positionsAt + count * 9
  let colorsAt = alphasAt + count
  let scalesAt = colorsAt + count * 3
  let rotationsAt = scalesAt + count * 3
  let shAt = rotationsAt + count * rotBytes
  let end = shAt + count * SPZ_SH_DIM[shDegree]! * 3
  if (bytes.length < end) throw new Error("parseSplat: .spz shorter than its " + count + " splats")

  let scale = 1 / (1 << fractionalBits)
  let bakedDegree = Math.min(degree, shDegree)
  let fileD = SPZ_SH_DIM[shDegree]!
  let D = SH_COEFFICIENTS[bakedDegree]!
  let out = emptyGaussians(count, false, bakedDegree)
  let xyzw = [0, 0, 0, 0]
  for (let i = 0; i < count; i++) {
    if (out.sh !== null) {
      for (let k = 0; k < D; k++) {
        for (let c = 0; c < 3; c++) out.sh[(i * D + k) * 3 + c] = (bytes[shAt + (i * fileD + k) * 3 + c]! - SPZ_SH_SCALE) / SPZ_SH_SCALE
      }
    }
    for (let k = 0; k < 3; k++) {
      let at = positionsAt + (i * 3 + k) * 3
      let fixed = bytes[at]! | (bytes[at + 1]! << 8) | (bytes[at + 2]! << 16)
      if (fixed & 0x800000) fixed |= -0x1000000
      out.positions[i * 3 + k] = fixed * scale
      out.scales[i * 3 + k] = Math.exp(bytes[scalesAt + i * 3 + k]! / SPZ_SCALE_STEP - SPZ_SCALE_OFFSET)
      let dc = (bytes[colorsAt + i * 3 + k]! / 255 - 0.5) / SPZ_COLOR_SCALE
      out.colors[i * 4 + k] = colorByte(0.5 + SH_C0 * dc)
    }
    out.colors[i * 4 + 3] = bytes[alphasAt + i]!
    let q = out.rotations
    if (version === 2) {
      let x = bytes[rotationsAt + i * 3]! / 127.5 - 1
      let y = bytes[rotationsAt + i * 3 + 1]! / 127.5 - 1
      let z = bytes[rotationsAt + i * 3 + 2]! / 127.5 - 1
      q[i * 4] = Math.sqrt(Math.max(0, 1 - x * x - y * y - z * z))
      q[i * 4 + 1] = x
      q[i * 4 + 2] = y
      q[i * 4 + 3] = z
    } else {
      // Smallest-three, unpacked into (x, y, z, w) order then stored
      // (w, x, y, z): top two bits index the largest component, then
      // three sign + 9-bit magnitudes, highest component index first.
      let comp = dv.getUint32(rotationsAt + i * 4, true)
      let mask = (1 << SPZ_ROT_MAG_BITS) - 1
      let largest = comp >>> 30
      let sum = 0
      for (let k = 3; k >= 0; k--) {
        if (k === largest) continue
        let mag = comp & mask
        let neg = (comp >>> SPZ_ROT_MAG_BITS) & 1
        comp = comp >>> (SPZ_ROT_MAG_BITS + 1)
        let v = (Math.SQRT1_2 * mag) / mask
        xyzw[k] = neg === 1 ? -v : v
        sum += v * v
      }
      xyzw[largest] = Math.sqrt(Math.max(0, 1 - sum))
      q[i * 4] = xyzw[3]!
      q[i * 4 + 1] = xyzw[0]!
      q[i * 4 + 2] = xyzw[1]!
      q[i * 4 + 3] = xyzw[2]!
    }
  }
  return out
}

function emptyGaussians(count: number, flip: boolean, shDegree: number): Gaussians {
  let D = SH_COEFFICIENTS[shDegree]!
  return {
    count,
    positions: new Float32Array(count * 3),
    scales: new Float32Array(count * 3),
    rotations: new Float32Array(count * 4),
    colors: new Uint8Array(count * 4),
    shDegree,
    sh: D > 0 ? new Float32Array(count * D * 3) : null,
    flip,
  }
}

// A log scale inside the quantizable range; NaN (a negative scale) and
// minus infinity (a zero scale) land on the floor.
let clampLog = (v: number): number => (v > SPLAT_LOG_SCALE_MAX ? SPLAT_LOG_SCALE_MAX : v >= SPLAT_LOG_SCALE_MIN ? v : SPLAT_LOG_SCALE_MIN)

// `v` as a unorm of `max` steps over [lo, hi]; a degenerate range (every
// record of the chunk at the same value) packs as 0 and decodes to lo.
function packUnorm(v: number, lo: number, hi: number, max: number): number {
  if (!(hi > lo)) return 0
  let q = Math.round(((v - lo) / (hi - lo)) * max)
  return q < 0 ? 0 : q > max ? max : q
}

// Three scale unorms into one word, x at the top.
let packScale = (q: number[]): number => ((q[0]! << SCALE_SHIFT[0]!) | (q[1]! << SCALE_SHIFT[1]!) | q[2]!) >>> 0

// A unit quaternion (w, x, y, z) as smallest-three: the largest
// component's index in the top two bits (made positive by negating the
// quaternion, which is the same rotation), the other three in index order
// at bits 20, 10, 0 as 10-bit unorms over [-1/sqrt2, 1/sqrt2] (ROTATION_MAX
// steps).
function packRotation(q: number[]): number {
  let largest = 0
  for (let k = 1; k < 4; k++) if (Math.abs(q[k]!) > Math.abs(q[largest]!)) largest = k
  let sign = q[largest]! < 0 ? -1 : 1
  let word = largest * 2 ** 30
  let shift = 2 * SPLAT_ROTATION_BITS
  for (let k = 0; k < 4; k++) {
    if (k === largest) continue
    let u = Math.round(((q[k]! * sign * Math.SQRT2 + 1) / 2) * ROTATION_MAX)
    word += (u < 0 ? 0 : u > ROTATION_MAX ? ROTATION_MAX : u) * 2 ** shift
    shift -= SPLAT_ROTATION_BITS
  }
  return word >>> 0
}

// The bake: stand a y-down capture up (positions (x, -y, -z); the
// quaternion composed with the half turn about x, q' = (-x, w, -z, y);
// the SH coefficients odd in (y, z) negated), partition the records
// spatially (kdOrder) into chunks - runs of consecutive records, split
// down to SPLAT_CHUNK_MIN where a box would move a splat visibly -
// ordered by importance inside (projected area times opacity: the two
// largest scales, what a splat covers on screen at unit distance, times
// what it blends in), quantize each against its chunk, sample each run's
// importance ramp, measure bounds, pack the SH bands (packSh).
function bake(g: Gaussians, antialiased: boolean, encoding: SplatShEncoding): SplatData {
  let n = g.count
  let D = SH_COEFFICIENTS[g.shDegree]!
  let sy = g.flip ? -1 : 1
  let pos = new Float32Array(n * 3)
  let logs = new Float32Array(n * 3)
  let quat = new Float32Array(n * 4)
  let importance = new Float32Array(n)
  let largest = new Float32Array(n)
  for (let i = 0; i < n; i++) {
    // The + 0 folds a flip's -0 to 0, so the header JSON round-trips.
    pos[i * 3] = g.positions[i * 3]! + 0
    pos[i * 3 + 1] = g.positions[i * 3 + 1]! * sy + 0
    pos[i * 3 + 2] = g.positions[i * 3 + 2]! * sy + 0
    for (let k = 0; k < 3; k++) logs[i * 3 + k] = clampLog(Math.log(g.scales[i * 3 + k]!))
    let s0 = g.scales[i * 3]!
    let s1 = g.scales[i * 3 + 1]!
    let s2 = g.scales[i * 3 + 2]!
    let smin = Math.min(s0, s1, s2)
    let smax = Math.max(s0, s1, s2)
    largest[i] = smax
    // The two largest scales' product: the middle one is what is left of
    // the sum once the extremes are out.
    importance[i] = smax * (s0 + s1 + s2 - smax - smin) * (g.colors[i * 4 + 3]! / 255)
    let w = g.rotations[i * 4]!
    let x = g.rotations[i * 4 + 1]!
    let y = g.rotations[i * 4 + 2]!
    let z = g.rotations[i * 4 + 3]!
    let norm = Math.hypot(w, x, y, z)
    if (norm > 0) {
      w /= norm
      x /= norm
      y /= norm
      z /= norm
    } else {
      w = 1
    }
    if (g.flip) {
      quat[i * 4] = -x
      quat[i * 4 + 1] = w
      quat[i * 4 + 2] = -z
      quat[i * 4 + 3] = y
    } else {
      quat[i * 4] = w
      quat[i * 4 + 1] = x
      quat[i * 4 + 2] = y
      quat[i * 4 + 3] = z
    }
  }

  // The storage order: order[slot] = the source splat at that record,
  // partitioned into runs (the chunks), each ordered by importance.
  let order = new Uint32Array(n)
  for (let i = 0; i < n; i++) order[i] = i
  let { starts, capped } = kdOrder(order, pos, largest)
  let chunkCount = starts.length
  let runMin = n
  for (let c = 0; c < chunkCount; c++) {
    let lo = starts[c]!
    let hi = c + 1 < chunkCount ? starts[c + 1]! : n
    if (hi - lo < runMin) runMin = hi - lo
    order.subarray(lo, hi).sort((a, b) => importance[b]! - importance[a]!)
  }
  let runs = new Uint32Array(chunkCount)
  let ramp = new Float32Array(chunkCount * SPLAT_RAMP_SAMPLES)
  for (let c = 0; c < chunkCount; c++) {
    let lo = starts[c]!
    let len = (c + 1 < chunkCount ? starts[c + 1]! : n) - lo
    runs[c] = lo
    for (let i = 0; i < SPLAT_RAMP_SAMPLES; i++) ramp[c * SPLAT_RAMP_SAMPLES + i] = importance[order[lo + Math.floor((i * len) / SPLAT_RAMP_SAMPLES)]!]!
  }

  let records = new Uint8Array(n * SPLAT_RECORD_BYTES)
  let rdv = new DataView(records.buffer)
  let colors = new Uint8Array(n * SPLAT_COLOR_BYTES)
  let chunks = new Uint8Array(chunkCount * SPLAT_CHUNK_BYTES)
  let cdv = new DataView(chunks.buffer)
  // The coefficients beyond DC as clamped bytes, compact (3D per slot, in
  // record order), for packSh to lay out or cluster.
  let coeffs = D > 0 ? new Uint8Array(n * D * 3) : null
  let bounds = new Float32Array([Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity])
  let stepRatio = new Float32Array(n)
  let shClamped = 0
  let pmin = [0, 0, 0]
  let pmax = [0, 0, 0]
  let smin = [0, 0, 0]
  let smax = [0, 0, 0]
  let q = [0, 0, 0]
  let rotation = [0, 0, 0, 0]
  for (let c = 0; c < chunkCount; c++) {
    let lo = starts[c]!
    let hi = c + 1 < chunkCount ? starts[c + 1]! : n
    for (let k = 0; k < 3; k++) {
      pmin[k] = Infinity
      pmax[k] = -Infinity
      smin[k] = Infinity
      smax[k] = -Infinity
    }
    for (let s = lo; s < hi; s++) {
      let i = order[s]!
      for (let k = 0; k < 3; k++) {
        let p = pos[i * 3 + k]!
        let l = logs[i * 3 + k]!
        if (p < pmin[k]!) pmin[k] = p
        if (p > pmax[k]!) pmax[k] = p
        if (l < smin[k]!) smin[k] = l
        if (l > smax[k]!) smax[k] = l
      }
    }
    let at = c * SPLAT_CHUNK_BYTES
    for (let k = 0; k < 3; k++) {
      cdv.setFloat32(at + k * 4, pmin[k]!, true)
      cdv.setFloat32(at + 12 + k * 4, pmax[k]!, true)
      cdv.setFloat32(at + 24 + k * 4, smin[k]!, true)
      cdv.setFloat32(at + 36 + k * 4, smax[k]!, true)
    }
    let step = 0
    for (let k = 0; k < 3; k++) step = Math.max(step, (pmax[k]! - pmin[k]!) / POSITION_MAX)
    for (let slot = lo; slot < hi; slot++) {
      let i = order[slot]!
      stepRatio[slot] = step / Math.exp(Math.max(logs[i * 3]!, logs[i * 3 + 1]!, logs[i * 3 + 2]!))
      for (let k = 0; k < 3; k++) {
        let p = pos[i * 3 + k]!
        if (p < bounds[k]!) bounds[k] = p
        if (p > bounds[k + 3]!) bounds[k + 3] = p
        q[k] = packUnorm(p, pmin[k]!, pmax[k]!, POSITION_MAX)
      }
      let rat = slot * SPLAT_RECORD_BYTES
      rdv.setUint32(rat, (q[0]! | (q[1]! << SPLAT_POSITION_BITS)) >>> 0, true)
      rdv.setUint32(rat + 4, (q[2]! | (c << SPLAT_POSITION_BITS)) >>> 0, true)
      for (let k = 0; k < 4; k++) rotation[k] = quat[i * 4 + k]!
      rdv.setUint32(rat + 8, packRotation(rotation), true)
      for (let k = 0; k < 3; k++) q[k] = packUnorm(logs[i * 3 + k]!, smin[k]!, smax[k]!, SCALE_MAX[k]!)
      rdv.setUint32(rat + 12, packScale(q), true)
      for (let k = 0; k < 4; k++) colors[slot * SPLAT_COLOR_BYTES + k] = g.colors[i * 4 + k]!
      if (coeffs !== null) {
        let base = slot * D * 3
        for (let k = 0; k < D; k++) {
          let sign = g.flip ? SH_FLIP_SIGN[k]! : 1
          for (let ch = 0; ch < 3; ch++) {
            let b = Math.round(g.sh![(i * D + k) * 3 + ch]! * sign * SPLAT_SH_BYTE_SCALE + SPLAT_SH_BYTE_ZERO)
            if (b < 0 || b > 255) {
              shClamped++
              b = b < 0 ? 0 : 255
            }
            coeffs[base + k * 3 + ch] = b
          }
        }
      }
    }
  }
  if (n === 0) bounds.fill(0)
  let visible = 0
  for (let slot = 0; slot < n; slot++) if (stepRatio[slot]! > SPLAT_STEP_VISIBLE) visible++
  stepRatio.sort()
  let at = (p: number) => (n === 0 ? 0 : stepRatio[Math.min(n - 1, Math.floor(p * n))]!)
  let report: BakeReport = { chunks: chunkCount, runMin: n === 0 ? 0 : runMin, capped, positionStep: { median: at(0.5), p99: at(0.99), visibleShare: n === 0 ? 0 : visible / n }, shClamped }
  let packed = packSh(coeffs, n, g.shDegree, encoding)
  if (packed.report !== undefined) report.shPalette = packed.report
  return {
    count: n,
    records,
    colors,
    chunks,
    runs,
    ramp,
    bounds,
    shDegree: g.shDegree,
    shEncoding: D > 0 ? encoding : "u8",
    sh: packed.sh,
    shPalette: packed.palette,
    antialiased,
    report,
  }
}

// The pq bake's tuning. A codebook is seeded (k-means++) and iterated
// (Lloyd) on a random sample of this many vectors - 256 per centroid at
// SPLAT_SH_PALETTE_SIZE, enough for the centroids to settle - then
// iterated over the whole cloud until it converges; a pass stops when
// fewer than this share of vectors change label.
const SPLAT_PQ_SAMPLE = 65536
const SPLAT_PQ_SAMPLE_ITERATIONS = 32
const SPLAT_PQ_FULL_ITERATIONS = 8
const SPLAT_PQ_CONVERGED = 0.001
// The seed of the bake's generator: a bake is a function of its input.
const SPLAT_PQ_SEED = 0x53482d53

// A deterministic generator (a 32-bit LCG) in [0, 1).
function lcg(seed: number): () => number {
  let s = seed >>> 0
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0
    return s / 4294967296
  }
}

// A coefficient value to its clamped byte (shByteValue is the way back).
let shValueByte = (v: number): number => Math.min(255, Math.max(0, Math.round(v * SPLAT_SH_BYTE_SCALE + SPLAT_SH_BYTE_ZERO)))

// Lay the compact coefficient bytes (3D per slot) out as the SH block of
// `encoding`: under u8 the per-splat texels; under pq a codebook per
// subspace trained on the cloud (trainCodebook), the labels per splat and
// the palette texels, with the clustering error for the report.
function packSh(
  coeffs: Uint8Array | null,
  n: number,
  degree: number,
  encoding: SplatShEncoding,
): { sh: Uint8Array | null; palette: Uint8Array | null; report?: BakeReport["shPalette"] } {
  if (coeffs === null) return { sh: null, palette: null }
  let D = SH_COEFFICIENTS[degree]!
  if (encoding === "u8") {
    let shBytes = SPLAT_SH_TEXELS[degree]! * SPLAT_TEXEL_BYTES
    let sh = new Uint8Array(n * shBytes)
    for (let slot = 0; slot < n; slot++) sh.set(coeffs.subarray(slot * D * 3, (slot + 1) * D * 3), slot * shBytes)
    return { sh, palette: null }
  }
  let subspaces = SPLAT_SH_LABEL_BYTES[degree]!
  let sh = new Uint8Array(n * subspaces)
  let palette = new Uint8Array(SPLAT_SH_PALETTE_SIZE * subspaces * SPLAT_TEXEL_BYTES)
  let rms: number[] = []
  let p99: number[] = []
  let clamped = 0
  let rand = lcg(SPLAT_PQ_SEED)
  for (let j = 0; j < subspaces; j++) {
    let { plane, first, count } = SPLAT_SH_SUBSPACES[j]!
    let dims = subspaceDims(SPLAT_SH_SUBSPACES[j]!)
    // The subspace's vectors, one row per slot: the green bytes, or the
    // red and blue differences from green clamped into the byte range.
    let vectors = new Float32Array(n * dims)
    for (let slot = 0; slot < n; slot++) {
      let base = slot * D * 3 + first * 3
      for (let k = 0; k < count; k++) {
        let g = coeffs[base + k * 3 + 1]!
        if (plane === "luma") {
          vectors[slot * dims + k] = shByteValue(g)
          continue
        }
        for (let c = 0; c < 2; c++) {
          let diff = coeffs[base + k * 3 + (c === 0 ? 0 : 2)]! - g + SPLAT_SH_BYTE_ZERO
          if (diff < 0 || diff > 255) {
            clamped++
            diff = diff < 0 ? 0 : 255
          }
          vectors[slot * dims + c * count + k] = shByteValue(diff)
        }
      }
    }
    let { codebook, labels, maxError, sse } = trainCodebook(vectors, n, dims, rand)
    for (let slot = 0; slot < n; slot++) sh[slot * subspaces + j] = labels[slot]!
    for (let e = 0; e < SPLAT_SH_PALETTE_SIZE; e++) {
      let at = (e * subspaces + j) * SPLAT_TEXEL_BYTES
      for (let d = 0; d < dims; d++) palette[at + d] = shValueByte(codebook[e * dims + d]!)
    }
    rms.push(n === 0 ? 0 : Math.sqrt(sse / (n * dims)) * SPLAT_SH_BYTE_SCALE)
    maxError.sort()
    p99.push(n === 0 ? 0 : maxError[Math.min(n - 1, Math.floor(0.99 * n))]! * SPLAT_SH_BYTE_SCALE)
  }
  return { sh, palette, report: { rms, p99, clamped } }
}

// A subspace's vector length: its coefficients for a luma plane, twice
// them for the chroma plane's two differences.
let subspaceDims = (sub: SplatShSubspace): number => (sub.plane === "luma" ? sub.count : 2 * sub.count)

// Cluster `n` vectors of `dims` into SPLAT_SH_PALETTE_SIZE centroids:
// k-means++ seeding and Lloyd iterations on a sample (the whole cloud when
// it is no bigger), then Lloyd over the whole cloud to convergence, the
// centroids rounded to the byte domain they are stored in, and a last
// assignment against the stored centroids - so `labels`, `maxError` (per
// vector, the largest coefficient error) and `sse` describe exactly what
// the palette will decode to.
function trainCodebook(
  vectors: Float32Array,
  n: number,
  dims: number,
  rand: () => number,
): { codebook: Float32Array; labels: Uint8Array; maxError: Float32Array; sse: number } {
  let K = SPLAT_SH_PALETTE_SIZE
  let codebook = new Float32Array(K * dims)
  let labels = new Uint8Array(n)
  let maxError = new Float32Array(n)
  if (n === 0) return { codebook, labels, maxError, sse: 0 }
  let sampleCount = Math.min(n, SPLAT_PQ_SAMPLE)
  let sample = vectors
  if (sampleCount < n) {
    sample = new Float32Array(sampleCount * dims)
    for (let s = 0; s < sampleCount; s++) {
      let i = Math.floor(rand() * n)
      sample.set(vectors.subarray(i * dims, (i + 1) * dims), s * dims)
    }
  }
  seedCodebook(sample, sampleCount, dims, codebook, rand)
  let sampleLabels = new Uint8Array(sampleCount)
  lloyd(sample, sampleCount, dims, codebook, sampleLabels, SPLAT_PQ_SAMPLE_ITERATIONS)
  if (sampleCount < n) lloyd(vectors, n, dims, codebook, labels, SPLAT_PQ_FULL_ITERATIONS)
  for (let c = 0; c < K * dims; c++) codebook[c] = shByteValue(shValueByte(codebook[c]!))
  let sse = 0
  for (let i = 0; i < n; i++) {
    let k = nearest(vectors, i, dims, codebook)
    labels[i] = k
    let worst = 0
    for (let d = 0; d < dims; d++) {
      let e = vectors[i * dims + d]! - codebook[k * dims + d]!
      sse += e * e
      if (Math.abs(e) > worst) worst = Math.abs(e)
    }
    maxError[i] = worst
  }
  return { codebook, labels, maxError, sse }
}

// k-means++: the first centroid a random vector, each next one drawn with
// probability proportional to its squared distance from the nearest
// centroid so far. A cloud with fewer distinct vectors than centroids runs
// out of distance: the remaining centroids stay zero and attract nothing.
function seedCodebook(vectors: Float32Array, n: number, dims: number, codebook: Float32Array, rand: () => number): void {
  let K = SPLAT_SH_PALETTE_SIZE
  let minDist = new Float32Array(n).fill(Infinity)
  let pick = Math.floor(rand() * n)
  codebook.set(vectors.subarray(pick * dims, (pick + 1) * dims), 0)
  for (let k = 1; k < K; k++) {
    let total = 0
    let prev = (k - 1) * dims
    for (let i = 0; i < n; i++) {
      let d = 0
      for (let c = 0; c < dims; c++) {
        let e = vectors[i * dims + c]! - codebook[prev + c]!
        d += e * e
      }
      if (d < minDist[i]!) minDist[i] = d
      total += minDist[i]!
    }
    if (total === 0) return
    let r = rand() * total
    let chosen = n - 1
    for (let i = 0; i < n; i++) {
      r -= minDist[i]!
      if (r <= 0) {
        chosen = i
        break
      }
    }
    codebook.set(vectors.subarray(chosen * dims, (chosen + 1) * dims), k * dims)
  }
}

// Lloyd iterations over `vectors`: assign each to its nearest centroid,
// move each centroid to its members' mean, until fewer than
// SPLAT_PQ_CONVERGED of the vectors change label or `maxIterations` pass.
// A centroid left without members takes over the vector farthest from its
// own centroid among the clusters not yet raided this iteration (the
// cluster that spreads most splits; an empty code is a wasted byte value).
function lloyd(vectors: Float32Array, n: number, dims: number, codebook: Float32Array, labels: Uint8Array, maxIterations: number): void {
  let K = SPLAT_SH_PALETTE_SIZE
  let sums = new Float64Array(K * dims)
  let counts = new Uint32Array(K)
  let farthestDist = new Float32Array(K)
  let farthestIndex = new Uint32Array(K)
  labels.fill(255)
  for (let iteration = 0; iteration < maxIterations; iteration++) {
    sums.fill(0)
    counts.fill(0)
    farthestDist.fill(0)
    let changed = 0
    for (let i = 0; i < n; i++) {
      let k = nearest(vectors, i, dims, codebook)
      if (labels[i] !== k) {
        labels[i] = k
        changed++
      }
      counts[k]!++
      let d = 0
      for (let c = 0; c < dims; c++) {
        let v = vectors[i * dims + c]!
        sums[k * dims + c]! += v
        let e = v - codebook[k * dims + c]!
        d += e * e
      }
      if (d > farthestDist[k]!) {
        farthestDist[k] = d
        farthestIndex[k] = i
      }
    }
    for (let k = 0; k < K; k++) {
      if (counts[k]! > 0) {
        for (let c = 0; c < dims; c++) codebook[k * dims + c] = sums[k * dims + c]! / counts[k]!
        continue
      }
      let source = 0
      for (let s = 1; s < K; s++) if (farthestDist[s]! > farthestDist[source]!) source = s
      if (farthestDist[source]! === 0) {
        // Every vector sits on its centroid: fewer distinct vectors than
        // codes. Nothing to split; leave the code unused.
        continue
      }
      let i = farthestIndex[source]!
      codebook.set(vectors.subarray(i * dims, (i + 1) * dims), k * dims)
      farthestDist[source] = 0
      changed++
    }
    if (changed < SPLAT_PQ_CONVERGED * n) return
  }
}

// The nearest centroid of vector `i`, by squared distance with an early
// exit once a partial sum passes the best so far.
function nearest(vectors: Float32Array, i: number, dims: number, codebook: Float32Array): number {
  let K = SPLAT_SH_PALETTE_SIZE
  let base = i * dims
  let best = 0
  let bestDist = Infinity
  for (let k = 0; k < K; k++) {
    let at = k * dims
    let d = 0
    for (let c = 0; c < dims && d < bestDist; c++) {
      let e = vectors[base + c]! - codebook[at + c]!
      d += e * e
    }
    if (d < bestDist) {
      bestDist = d
      best = k
    }
  }
  return best
}

// Partition the records spatially into runs, in place over `order`: a
// k-d split at the median of the longest axis while a node holds more
// than SPLAT_CHUNK_MAX records, then on while a leaf's position step on
// its longest axis exceeds SPLAT_STEP_VISIBLE of its smallest splat
// (`largest`: each splat's largest-axis scale) and the leaf holds at
// least two SPLAT_CHUNK_MIN halves - sparse space gets small boxes,
// dense space full chunks, every chunk a compact box (no Morton seams).
// The precision splits spend a budget of SPLAT_CHUNK_LIMIT chunks in
// record order; past it the rest stay whole and the bake is `capped`.
// Returns each run's first record.
function kdOrder(order: Uint32Array, pos: Float32Array, largest: Float32Array): { starts: number[]; capped: boolean } {
  let n = order.length
  if (n === 0) return { starts: [], capped: false }
  // The coarse pass: the left size snapped to whole chunks, so dense
  // space gets full chunks and the one partial chunk is the cloud's
  // last.
  let coarse: number[] = []
  let splitCoarse = (lo: number, hi: number): void => {
    let n = hi - lo
    if (n <= SPLAT_CHUNK_MAX) {
      coarse.push(lo)
      return
    }
    let left = Math.max(SPLAT_CHUNK_MAX, Math.floor((n + SPLAT_CHUNK_MAX) / (2 * SPLAT_CHUNK_MAX)) * SPLAT_CHUNK_MAX)
    selectAxis(order, lo, hi, lo + left - 1, longestAxis(order, lo, hi, pos), pos)
    splitCoarse(lo, lo + left)
    splitCoarse(lo + left, hi)
  }
  splitCoarse(0, n)
  if (coarse.length > SPLAT_CHUNK_LIMIT) throw new Error("parseSplat: " + n + " splats need " + coarse.length + " chunks; the record's chunk index holds " + SPLAT_CHUNK_LIMIT)
  let budget = SPLAT_CHUNK_LIMIT - coarse.length
  let capped = false
  let starts: number[] = []
  let splitFine = (lo: number, hi: number): void => {
    starts.push(lo)
    if (hi - lo < 2 * SPLAT_CHUNK_MIN) return
    let axis = longestAxis(order, lo, hi, pos)
    let extent = 0
    let smallest = Infinity
    let min = Infinity
    let max = -Infinity
    for (let s = lo; s < hi; s++) {
      let i = order[s]!
      let p = pos[i * 3 + axis]!
      if (p < min) min = p
      if (p > max) max = p
      if (largest[i]! < smallest) smallest = largest[i]!
    }
    extent = max - min
    if (!(extent / POSITION_MAX > SPLAT_STEP_VISIBLE * smallest)) return
    if (budget === 0) {
      capped = true
      return
    }
    budget--
    starts.pop()
    let mid = lo + ((hi - lo) >> 1)
    selectAxis(order, lo, hi, mid, axis, pos)
    splitFine(lo, mid)
    splitFine(mid, hi)
  }
  for (let c = 0; c < coarse.length; c++) splitFine(coarse[c]!, c + 1 < coarse.length ? coarse[c + 1]! : n)
  return { starts, capped }
}

// The axis with the largest extent over the records at order[lo..hi).
function longestAxis(order: Uint32Array, lo: number, hi: number, pos: Float32Array): number {
  let min = [Infinity, Infinity, Infinity]
  let max = [-Infinity, -Infinity, -Infinity]
  for (let s = lo; s < hi; s++) {
    let i = order[s]! * 3
    for (let k = 0; k < 3; k++) {
      let p = pos[i + k]!
      if (p < min[k]!) min[k] = p
      if (p > max[k]!) max[k] = p
    }
  }
  let axis = 0
  for (let k = 1; k < 3; k++) if (max[k]! - min[k]! > max[axis]! - min[axis]!) axis = k
  return axis
}

// Quickselect over order[lo..hi) on `axis`: afterwards the record at
// `nth` is where a full sort would put it, everything before it no
// larger, everything after no smaller (Hoare partitions, in place).
function selectAxis(order: Uint32Array, lo: number, hi: number, nth: number, axis: number, pos: Float32Array): void {
  let key = (s: number) => pos[order[s]! * 3 + axis]!
  let left = lo
  let right = hi - 1
  while (right > left) {
    let mid = (left + right) >> 1
    let a = key(left)
    let b = key(mid)
    let c = key(right)
    let pivot = a < b ? (b < c ? b : a < c ? c : a) : a < c ? a : b < c ? c : b
    let i = left
    let j = right
    while (i <= j) {
      while (key(i) < pivot) i++
      while (key(j) > pivot) j--
      if (i <= j) {
        let t = order[i]!
        order[i] = order[j]!
        order[j] = t
        i++
        j--
      }
    }
    if (nth <= j) right = j
    else if (nth >= i) left = i
    else return
  }
}
