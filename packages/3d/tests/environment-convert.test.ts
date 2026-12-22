// The environment tool's converting form (tools/environment.ts,
// `--convert <request file>`, the asset stage's contract in
// @solidrt/core/convert), run as the stage runs it: through `sol tool`, in
// a project of its own with a small .hdr. The declaration binds .hdr; a
// conversion writes a .sol3e that decodes and a result with three empty
// lists; an unknown option and an option of the wrong type (no coercion:
// "size": "128" fails) fail in one sentence without the source's path;
// `maxBytes` bounds the source file and `maxPixels` the pixels its header
// claims.
import { expect, test } from "flux:test"
import { dir, file, realpath, rm } from "flux:fs"
import { join } from "flux:path"
import { convertResult, toolDeclaration } from "@solidrt/core/convert"
import { decodeEnvironment } from "../src/environment-data.ts"
import { runSol } from "../../cli/tests/run-harness.ts"

// How long one run of the tool may take: a bundle and a 16-texel cube.
const RUN_TIMEOUT_MS = 60000

// The panorama's size, and the cube edge the conversion takes.
const WIDTH = 16
const HEIGHT = 8
const EDGE = 16

// A grey panorama as a Radiance .hdr in flat RGBE scanlines: mantissa 128
// at exponent 128 + 1 is 1.0.
function greyHdr(): Uint8Array {
  let header = new TextEncoder().encode(`#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y ${HEIGHT} +X ${WIDTH}\n`)
  let bytes = new Uint8Array(header.length + WIDTH * HEIGHT * 4)
  bytes.set(header)
  for (let i = 0; i < WIDTH * HEIGHT; i++) bytes.set([128, 128, 128, 129], header.length + i * 4)
  return bytes
}

// The tool on a request for assets/sky.hdr in `project` with `options`;
// how it ended, and the paths it wrote to.
async function convert(project: string, options: Record<string, unknown>) {
  let output = join(project, "out.sol3e")
  let result = join(project, "result.json")
  let request = join(project, "request.json")
  let cache = join(project, "cache")
  await dir(cache).create()
  await file(request).write(JSON.stringify({ version: 1, project, source: "assets/sky.hdr", output, result, options, cache, profile: "dev" }))
  let run = await runSol(project, ["tool", "3d/environment", "--convert", request], RUN_TIMEOUT_MS)
  return { run, output, result }
}

async function withProject(name: string, body: (project: string) => Promise<void>) {
  let project = join(await realpath("."), name)
  await rm(project, { recursive: true, force: true })
  try {
    await dir(join(project, "assets")).create()
    await file(join(project, "package.json")).write(JSON.stringify({ name }))
    await file(join(project, "assets", "sky.hdr")).write(greyHdr())
    await body(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

test("the declaration binds .hdr", async () => {
  let checked = toolDeclaration(await file(join(await realpath("../../.."), "tools", "environment.tool.json")).json())
  expect(checked.writes).toBe("sol3e")
  expect(checked.sources).toEqual(["**/*.hdr"])
})

test("a .hdr converts to a .sol3e that decodes, with a result of three empty lists", async () => {
  await withProject("environment-convert", async (project) => {
    let { run, output, result } = await convert(project, { size: EDGE })
    if (run.code !== 0) throw new Error(`The tool failed (${run.code}):\n${run.stdout}${run.stderr}`)
    expect(decodeEnvironment(await file(output).bytes()).size).toBe(EDGE)
    expect(convertResult(await file(result).json())).toEqual({ inputs: [], consumed: [], cache: [] })
    expect(run.stdout.startsWith(`${EDGE} cube, `)).toBe(true)
  })
})

test("an unknown option and an option of the wrong type fail in one sentence", async () => {
  await withProject("environment-options", async (project) => {
    for (let [options, message] of [
      [{ edge: EDGE }, `Unknown option "edge" (expected size, maxBytes, maxPixels)`],
      [{ size: "128" }, `Option "size" must be 16, 32, 64, 128, 256, 512 or 1024, not "128"`],
      [{ size: 100 }, `Option "size" must be 16, 32, 64, 128, 256, 512 or 1024, not 100`],
      [{ maxPixels: 1.5 }, `Option "maxPixels" must be a positive integer, not 1.5`],
    ] as const) {
      let { run } = await convert(project, options)
      expect(run.code).toBe(1)
      expect(run.stderr).toBe(`${message}\n`)
    }
  })
})

test("maxBytes bounds the source file, and maxPixels the pixels its header claims", async () => {
  await withProject("environment-bounds", async (project) => {
    let size = greyHdr().length
    let over = await convert(project, { size: EDGE, maxBytes: size - 1 })
    expect(over.run.code).toBe(1)
    expect(over.run.stderr).toBe(`The source is ${size} bytes, over the limit of ${size - 1}\n`)
    let pixels = WIDTH * HEIGHT
    let wide = await convert(project, { size: EDGE, maxPixels: pixels - 1 })
    expect(wide.run.code).toBe(1)
    expect(wide.run.stderr).toBe(`decodeHdr: the panorama is ${WIDTH}x${HEIGHT}, over the limit of ${pixels - 1} pixels\n`)
    expect((await convert(project, { size: EDGE, maxBytes: size, maxPixels: pixels })).run.code).toBe(0)
  })
})
