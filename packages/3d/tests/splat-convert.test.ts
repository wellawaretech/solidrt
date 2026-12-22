// The splat tool's converting form (tools/splat.ts, `--convert <request
// file>`, the asset stage's contract in @solidrt/core/convert), run as the
// stage runs it: through `sol tool`, in a project of its own with a small
// .splat and a gzipped .spz. The declaration binds the three capture
// formats; a conversion writes a .sol3s that decodes and a result with
// three empty lists; an unknown option and an option of the wrong type
// (no coercion: "sh": "2" fails) fail in one sentence without the source's
// path; `maxBytes` bounds the source file and `maxInflatedBytes` what a
// .spz inflates to.
import { expect, test } from "flux:test"
import { dir, file, realpath, rm } from "flux:fs"
import { join } from "flux:path"
import { convertResult, toolDeclaration } from "@solidrt/core/convert"
import { decodeSplat } from "../src/splat-data.ts"
import { runSol } from "../../cli/tests/run-harness.ts"

// How long one run of the tool may take: a bundle and a two-splat parse.
const RUN_TIMEOUT_MS = 60000

// The bytes of one .splat record: position, linear scale, color, rotation.
const SPLAT_RECORD = 32

// Two splats in the .splat interchange: position, linear scale, color
// bytes, the identity quaternion quantized v * 128 + 128.
function twoSplats(): Uint8Array {
  let out = new Uint8Array(2 * SPLAT_RECORD)
  let dv = new DataView(out.buffer)
  for (let i = 0; i < 2; i++) {
    for (let k = 0; k < 3; k++) {
      dv.setFloat32(i * SPLAT_RECORD + k * 4, i + k, true)
      dv.setFloat32(i * SPLAT_RECORD + 12 + k * 4, 0.1, true)
    }
    out.set([200, 100, 50, 255], i * SPLAT_RECORD + 24)
    out.set([255, 128, 128, 128], i * SPLAT_RECORD + 28)
  }
  return out
}

// `bytes` gzipped, as a .spz is.
async function gzip(bytes: Uint8Array): Promise<Uint8Array> {
  return new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(new CompressionStream("gzip"))).arrayBuffer())
}

// The tool on a request for `source` in `project` with `options`; how it
// ended, and the paths it wrote to.
async function convert(project: string, source: string, options: Record<string, unknown>) {
  let output = join(project, "out.sol3s")
  let result = join(project, "result.json")
  let request = join(project, "request.json")
  let cache = join(project, "cache")
  await dir(cache).create()
  await file(request).write(JSON.stringify({ version: 1, project, source, output, result, options, cache, profile: "dev" }))
  let run = await runSol(project, ["tool", "3d/splat", "--convert", request], RUN_TIMEOUT_MS)
  return { run, output, result }
}

async function withProject(name: string, body: (project: string) => Promise<void>) {
  let project = join(await realpath("."), name)
  await rm(project, { recursive: true, force: true })
  try {
    await dir(join(project, "assets")).create()
    await file(join(project, "package.json")).write(JSON.stringify({ name }))
    await file(join(project, "assets", "scan.splat")).write(twoSplats())
    await body(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

test("the declaration binds the three capture formats", async () => {
  let checked = toolDeclaration(await file(join(await realpath("../../.."), "tools", "splat.tool.json")).json())
  expect(checked.writes).toBe("sol3s")
  expect(checked.sources).toEqual(["**/*.ply", "**/*.splat", "**/*.spz"])
})

test("a .splat converts to a .sol3s that decodes, with a result of three empty lists", async () => {
  await withProject("splat-convert", async (project) => {
    let { run, output, result } = await convert(project, "assets/scan.splat", { keepOrientation: true })
    if (run.code !== 0) throw new Error(`The tool failed (${run.code}):\n${run.stdout}${run.stderr}`)
    expect(decodeSplat(await file(output).bytes()).count).toBe(2)
    expect(convertResult(await file(result).json())).toEqual({ inputs: [], consumed: [], cache: [] })
    // The report is progress without the source's path: the stage puts it
    // in front.
    expect(run.stdout.startsWith("2 splats, ")).toBe(true)
  })
})

test("an unknown option and an option of the wrong type fail in one sentence", async () => {
  await withProject("splat-options", async (project) => {
    for (let [options, message] of [
      [{ shDegree: 1 }, `Unknown option "shDegree" (expected sh, shEncoding, keepOrientation, antialiased, maxBytes, maxInflatedBytes)`],
      [{ sh: "2" }, `Option "sh" must be 0, 1, 2 or 3, not "2"`],
      [{ sh: true }, `Option "sh" must be 0, 1, 2 or 3, not true`],
      [{ shEncoding: "u16" }, `Option "shEncoding" must be "pq" or "u8", not "u16"`],
      [{ antialiased: 1 }, `Option "antialiased" must be true or false, not 1`],
      [{ maxBytes: "64" }, `Option "maxBytes" must be a positive integer, not "64"`],
      [{ maxInflatedBytes: 0 }, `Option "maxInflatedBytes" must be a positive integer, not 0`],
    ] as const) {
      let { run } = await convert(project, "assets/scan.splat", options)
      expect(run.code).toBe(1)
      expect(run.stderr).toBe(`${message}\n`)
    }
  })
})

test("maxBytes bounds the source file, and maxInflatedBytes what a .spz inflates to", async () => {
  await withProject("splat-bounds", async (project) => {
    let size = 2 * SPLAT_RECORD
    let over = await convert(project, "assets/scan.splat", { maxBytes: size - 1 })
    expect(over.run.code).toBe(1)
    expect(over.run.stderr).toBe(`The source is ${size} bytes, over the limit of ${size - 1}\n`)
    expect((await convert(project, "assets/scan.splat", { maxBytes: size })).run.code).toBe(0)
    // A gzip stream of a megabyte of zeros: a few kilobytes on disk, within
    // maxBytes, past maxInflatedBytes.
    let inflated = 1024 * 1024
    await file(join(project, "assets", "zeros.spz")).write(await gzip(new Uint8Array(inflated)))
    let bomb = await convert(project, "assets/zeros.spz", { maxInflatedBytes: inflated / 2 })
    expect(bomb.run.code).toBe(1)
    expect(bomb.run.stderr.startsWith(`The source does not inflate within ${inflated / 2} bytes`)).toBe(true)
  })
})
