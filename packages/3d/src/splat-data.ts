// @solidrt/3d/splat - the splat DATA side of the package without the
// runtime: the capture parsers (.ply, .splat, gunzipped .spz) and the bake
// (splat-bake.ts), and the .sol3s container (splat-file.ts), for `sol tool
// 3d/splat` and any app bake script under bun. The package root imports
// `flux:*` and so loads only on the runtime; this entry imports nothing
// that does (the model-data rule; tests/splat-data.test.ts imports it on
// the bare flux binary and fails the moment a gui or sol: import creeps
// into the chain). The runtime reads splat-file.ts only and never this
// entry, so an app ships no capture parser.
//
//   import { encodeSplat, parseSplat } from "@solidrt/3d/splat"
//   writeFileSync("assets/scan.sol3s", encodeSplat(parseSplat(bytes)))
//
// loadSplat / createSplatMesh on the runtime read what it writes.

export { parseSplat } from "./splat-bake.ts"
export type { ParseSplatOptions } from "./splat-bake.ts"
export {
  decodeRecord,
  decodeSh,
  decodeSplat,
  encodeSplat,
  splatChunkBounds,
  SPLAT_ATTRIBUTES,
  SPLAT_CHUNK_BYTES,
  SPLAT_CHUNK_FLOATS,
  SPLAT_CHUNK_LIMIT,
  SPLAT_CHUNK_MAX,
  SPLAT_CHUNK_MIN,
  SPLAT_CHUNK_TEXELS,
  SPLAT_COLOR_BYTES,
  SPLAT_POSITION_BITS,
  SPLAT_RAMP_BYTES,
  SPLAT_RAMP_SAMPLES,
  SPLAT_RECORD_BYTES,
  SPLAT_RECORD_TEXELS,
  SPLAT_ROTATION_BITS,
  SPLAT_RUN_BYTES,
  SPLAT_SCALE_BITS,
  SPLAT_SH_BYTE_SCALE,
  SPLAT_SH_BYTE_ZERO,
  SPLAT_SH_LABEL_BYTES,
  SPLAT_SH_LABEL_TEXEL_BYTES,
  SPLAT_SH_LABEL_TEXELS,
  SPLAT_SH_PALETTE_SIZE,
  SPLAT_SH_SUBSPACES,
  SPLAT_SH_TEXELS,
  SPLAT_STEP_VISIBLE,
  SPLAT_TEXEL_BYTES,
} from "./splat-file.ts"
export type { BakeReport, SplatData, SplatFormat, SplatRecord, SplatShEncoding, SplatShSubspace } from "./splat-file.ts"
