// The .sol3e container and the chain's shape: mipLevels, levelRoughness
// (the roughness each level of the chain holds) and encodeEnvironment /
// decodeEnvironment. The runtime (environment.ts, model.ts) reads a bake
// from here; the Radiance .hdr decoder and the convolution live in
// environment-bake.ts, which no runtime module imports. Pure: no GPU, no
// flux imports.

/** Face edge of the mip level a roughness of 1 samples (ENVIRONMENT in
 * glsl.ts maps roughness onto the chain by it): the chain is convolved
 * down to this edge, and the levels below repeat roughness 1 - never
 * read by a material, present because a chain must reach 1x1. */
export const ENV_ROUGH_FACE = 4
// The mip level count of a chain from `size` down to 1x1 (GL's rule).
export function mipLevels(size: number): number {
  return 32 - Math.clz32(size)
}

/** Six rgba float faces in GL order (+X, -X, +Y, -Y, +Z, -Z). */
export type CubeFaces = Float32Array[]

/** The perceptual roughness mip level `level` of a `size` chain holds:
 * linear from 0 at the base to 1 at the ENV_ROUGH_FACE level, 1 below it. */
export function levelRoughness(size: number, level: number): number {
  let roughLevels = Math.log2(size) - Math.log2(ENV_ROUGH_FACE)
  return roughLevels <= 0 ? 1 : Math.min(1, level / roughLevels)
}

// The .sol3e container: "SOLE" u32 | version u32 | size u32 | levels u32,
// then the faces as float32 rgba, level-major, face-major - the exact
// buffers createCubeTexture's explicit chain takes, viewed in place.
/** "SOLE" read as a little-endian u32. */
const MAGIC = 0x454c4f53
const VERSION = 1
const HEADER_BYTES = 16

/** The largest `.sol3e` file loadEnvironment reads by default (its
 * `maxBytes`): a file is outside input. The largest the 3d/environment
 * tool writes, a 1024 edge cube in float32 rgba with its whole chain, is
 * just under 128 MiB; this is twice that. (The tool's 1 GiB bound is on
 * its source panorama, a file of another size class.) */
export const MAX_ENVIRONMENT_FILE_BYTES = 256 * 1024 * 1024

/** Serialize a prefiltered chain (prefilterCube's result) into the .sol3e container. */
export function encodeEnvironment(levels: CubeFaces[], size: number): Uint8Array {
  if (levels.length !== mipLevels(size)) {
    throw new Error("encodeEnvironment: a " + size + " chain has " + mipLevels(size) + " levels, got " + levels.length)
  }
  let total = HEADER_BYTES
  for (let faces of levels) for (let f of faces) total += f.byteLength
  let out = new Uint8Array(total)
  let view = new DataView(out.buffer)
  view.setUint32(0, MAGIC, true)
  view.setUint32(4, VERSION, true)
  view.setUint32(8, size, true)
  view.setUint32(12, levels.length, true)
  let pos = HEADER_BYTES
  for (let faces of levels) {
    for (let f of faces) {
      out.set(new Uint8Array(f.buffer, f.byteOffset, f.byteLength), pos)
      pos += f.byteLength
    }
  }
  return out
}

/** Read a .sol3e container back into its size and chain, the faces viewing
 * the bytes in place (copied only if the buffer is not float-aligned). */
export function decodeEnvironment(bytes: Uint8Array): { size: number; levels: CubeFaces[] } {
  if (bytes.byteLength < HEADER_BYTES) throw new Error("decodeEnvironment: not an environment file (too short)")
  let view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (view.getUint32(0, true) !== MAGIC) throw new Error("decodeEnvironment: not an environment file (bad magic)")
  let version = view.getUint32(4, true)
  if (version !== VERSION) throw new Error("decodeEnvironment: version " + version + ", expected " + VERSION + " - convert it again with sol tool 3d/environment")
  let size = view.getUint32(8, true)
  let count = view.getUint32(12, true)
  if (size < 1 || count !== mipLevels(size)) throw new Error("decodeEnvironment: a " + size + " chain has " + mipLevels(size) + " levels, file says " + count)
  let aligned = (bytes.byteOffset + HEADER_BYTES) % 4 === 0
  let pos = HEADER_BYTES
  let levels: CubeFaces[] = []
  for (let level = 0; level < count; level++) {
    let edge = Math.max(1, size >> level)
    let floats = edge * edge * 4
    let faces: CubeFaces = []
    for (let face = 0; face < 6; face++) {
      if (pos + floats * 4 > bytes.byteLength) throw new Error("decodeEnvironment: truncated at level " + level + " face " + face)
      faces.push(
        aligned
          ? new Float32Array(bytes.buffer, bytes.byteOffset + pos, floats)
          : new Float32Array(bytes.slice(pos, pos + floats * 4).buffer),
      )
      pos += floats * 4
    }
    levels.push(faces)
  }
  return { size, levels }
}
