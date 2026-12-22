// @solidrt/3d/environment - the environment DATA side of the package
// without the runtime: the Radiance .hdr decoder and the GGX convolution
// (environment-bake.ts), and the .sol3e container (environment-file.ts),
// for `sol tool 3d/environment` and any app's own conversion script under
// bun. The package root imports `flux:*` and so loads only on the runtime;
// this entry imports nothing that does (the model-data rule;
// tests/environment-data.test.ts imports it on the bare flux binary and
// fails the moment a gui or sol: import creeps into the chain). The
// runtime reads environment-file.ts only and never this entry, so an app
// ships no .hdr decoder.
//
//   import { decodeHdr, encodeEnvironment, panoramaToCube, prefilterCube } from "@solidrt/3d/environment"
//   let levels = prefilterCube(panoramaToCube(decodeHdr(bytes), 128), 128)
//   writeFileSync("assets/sky.sol3e", encodeEnvironment(levels, 128))
//
// loadEnvironment on the runtime reads what it writes.

export { cubeDirection, cubeLookup, decodeHdr, HDR_MAX_PIXELS, panoramaToCube, prefilterCube } from "./environment-bake.ts"
export type { DecodeHdrOptions, Panorama } from "./environment-bake.ts"
export { decodeEnvironment, encodeEnvironment, ENV_ROUGH_FACE, levelRoughness, mipLevels } from "./environment-file.ts"
export type { CubeFaces } from "./environment-file.ts"
