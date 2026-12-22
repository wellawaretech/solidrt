// The runtime-free environment entry (src/environment-data.ts, published
// as @solidrt/3d/environment) under sol test: the whole surface an
// environment conversion uses. The bare flux binary this runs on has no gui
// module, so a gui or sol: import creeping into the chain fails here rather
// than in an app's next conversion (a headless flux: module would not: the
// binary has those). The decoder and the convolution themselves are
// checked in environment.test.ts; this file checks the entry: it loads,
// its subpath is the same module, and a small panorama goes through it to
// a .sol3e that decodes.
import { expect, test } from "flux:test"
import * as entry from "../src/environment-data.ts"

test("the environment entry loads without the runtime", async () => {
  // sol test runs a file whose bundle imports a gui or sol: module on the
  // dev client instead of failing it, where those modules exist: a leak
  // would move this file there and keep it green. The bare flux binary
  // lists no gui capability, so this is the check that the import above
  // proved anything.
  expect(Flux.capabilities.includes("gpu")).toBe(false)
  let published = await import("@solidrt/3d/environment")
  expect(published.decodeHdr).toBe(entry.decodeHdr)
  expect(published.encodeEnvironment).toBe(entry.encodeEnvironment)
})

test("a panorama goes through the entry to a .sol3e that decodes", () => {
  // A 16 x 8 grey panorama, flat RGBE scanlines: mantissa 128 at exponent
  // 128 + 1 is 1.0.
  let width = 16
  let height = 8
  let header = new TextEncoder().encode(`#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y ${height} +X ${width}\n`)
  let pixels = new Uint8Array(width * height * 4)
  for (let i = 0; i < width * height; i++) pixels.set([128, 128, 128, 129], i * 4)
  let bytes = new Uint8Array(header.length + pixels.length)
  bytes.set(header)
  bytes.set(pixels, header.length)
  let panorama = entry.decodeHdr(bytes)
  expect([panorama.width, panorama.height]).toEqual([width, height])
  let size = 16
  let levels = entry.prefilterCube(entry.panoramaToCube(panorama, size), size)
  expect(levels.length).toBe(entry.mipLevels(size))
  let decoded = entry.decodeEnvironment(entry.encodeEnvironment(levels, size))
  expect(decoded.size).toBe(size)
  expect(decoded.levels.length).toBe(levels.length)
})
