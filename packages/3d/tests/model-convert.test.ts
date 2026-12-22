// The model tool's converting form (tools/model.flux.ts, `--convert
// <request file>`, the asset stage's contract in @solidrt/core/convert), run
// as the stage runs it: through `sol tool`, in a project of its own with a
// small .gltf whose buffer and image are files beside it. The output is a
// .sol3m with the image as a KTX2, the result names the .bin and the image
// as inputs it consumed, and a second run with the same cache reads the
// encoded image back instead of encoding it again. A per-file texture rule
// names an image with "/" whatever the OS: the hand-run form on a model
// path written with the OS's own separator still applies it.
import { expect, test } from "flux:test"
import { dir, file, realpath, rm } from "flux:fs"
import { encodeImage } from "flux:image"
import { join } from "flux:path"
import { platform } from "flux:process"
import { convertResult, toolDeclaration } from "@solidrt/core/convert"
import { isKtx2 } from "@solidrt/core/textures"
import { decodeModel } from "../src/model-data.ts"
import { runSol } from "../../cli/tests/run-harness.ts"

// How long one run of the tool may take: a bundle and one tiny encode.
const RUN_TIMEOUT_MS = 60000
// The side of the test image, in pixels.
const IMAGE_SIDE = 4

// One triangle: three positions, three uvs, three u16 indices padded to 4.
function triangleBin(): Uint8Array {
  let positions = new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0])
  let uvs = new Float32Array([0, 0, 1, 0, 0, 1])
  let bin = new Uint8Array(positions.byteLength + uvs.byteLength + 8)
  bin.set(new Uint8Array(positions.buffer), 0)
  bin.set(new Uint8Array(uvs.buffer), positions.byteLength)
  bin.set(new Uint8Array(new Uint16Array([0, 1, 2]).buffer), positions.byteLength + uvs.byteLength)
  return bin
}

const GLTF = {
  asset: { version: "2.0" },
  scenes: [{ nodes: [0] }],
  nodes: [{ name: "tri", mesh: 0 }],
  meshes: [{ primitives: [{ attributes: { POSITION: 0, TEXCOORD_0: 1 }, indices: 2, material: 0 }] }],
  materials: [{ name: "painted", pbrMetallicRoughness: { baseColorTexture: { index: 0 } } }],
  textures: [{ source: 0 }],
  images: [{ uri: "tex/base%20color.png" }],
  buffers: [{ byteLength: 68, uri: "tri.bin" }],
  bufferViews: [
    { buffer: 0, byteOffset: 0, byteLength: 36 },
    { buffer: 0, byteOffset: 36, byteLength: 24 },
    { buffer: 0, byteOffset: 60, byteLength: 6 },
  ],
  accessors: [
    { bufferView: 0, componentType: 5126, count: 3, type: "VEC3", min: [0, 0, 0], max: [1, 1, 0] },
    { bufferView: 1, componentType: 5126, count: 3, type: "VEC2" },
    { bufferView: 2, componentType: 5123, count: 3, type: "SCALAR" },
  ],
}

// The tool run on a request for assets/tri.gltf in `project` with
// `options`, writing to `output`; how it ended.
async function runConvert(project: string, output: string, options: Record<string, unknown> = {}) {
  let cache = join(project, "cache")
  let result = join(project, "result.json")
  let request = join(project, "request.json")
  await dir(cache).create()
  await file(request).write(JSON.stringify({ version: 1, project, source: "assets/tri.gltf", output, result, options, cache, profile: "production" }))
  return runSol(project, ["tool", "3d/model", "--convert", request], RUN_TIMEOUT_MS)
}

// The same run, which must succeed; its result.
async function convert(project: string, output: string) {
  let run = await runConvert(project, output)
  if (run.code !== 0) throw new Error(`The tool failed (${run.code}):\n${run.stdout}${run.stderr}`)
  return convertResult(await file(join(project, "result.json")).json())
}

// A project of its own named `name` in the sandbox with assets/tri.gltf,
// its buffer and its image, given to `body`; removed on every outcome.
async function withModel(name: string, body: (project: string) => Promise<void>, solidrt?: Record<string, unknown>) {
  let project = join(await realpath("."), name)
  await rm(project, { recursive: true, force: true })
  try {
    await dir(join(project, "assets", "tex")).create()
    await file(join(project, "package.json")).write(JSON.stringify({ name, solidrt }))
    await file(join(project, "assets", "tri.gltf")).write(JSON.stringify(GLTF))
    await file(join(project, "assets", "tri.bin")).write(triangleBin())
    let pixels = new Uint8Array(IMAGE_SIDE * IMAGE_SIDE * 4).fill(200)
    await file(join(project, "assets", "tex", "base color.png")).write(encodeImage({ width: IMAGE_SIDE, height: IMAGE_SIDE, data: pixels }))
    await body(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

test("the declaration binds .glb and .gltf and reads the textures settings", async () => {
  // The test's cwd is the sandbox, three levels below the package.
  let checked = toolDeclaration(await file(join(await realpath("../../.."), "tools", "model.tool.json")).json())
  expect(checked.sources).toEqual(["**/*.glb", "**/*.gltf"])
  expect(checked.settings).toEqual(["textures"])
})

test("a .gltf converts to a .sol3m that consumed its files, and a rerun reads its image from the cache", async () => {
  let project = join(await realpath("."), "model-convert")
  await rm(project, { recursive: true, force: true })
  try {
    await dir(join(project, "assets", "tex")).create()
    await file(join(project, "package.json")).write(JSON.stringify({ name: "model-convert" }))
    await file(join(project, "assets", "tri.gltf")).write(JSON.stringify(GLTF))
    await file(join(project, "assets", "tri.bin")).write(triangleBin())
    let pixels = new Uint8Array(IMAGE_SIDE * IMAGE_SIDE * 4).fill(200)
    await file(join(project, "assets", "tex", "base color.png")).write(encodeImage({ width: IMAGE_SIDE, height: IMAGE_SIDE, data: pixels }))

    let first = join(project, "first.sol3m")
    let result = await convert(project, first)
    expect(result.inputs).toEqual(["assets/tri.bin", "assets/tex/base color.png"])
    expect(result.consumed).toEqual(result.inputs)
    expect(result.cache.length).toBe(1)
    let model = decodeModel(await file(first).bytes())
    expect(model.parts.length).toBe(1)
    expect(isKtx2(model.images[0]!.bytes)).toBe(true)

    // The cached image, marked: a second run that reads it ships the mark.
    let cached = join(project, "cache", result.cache[0]!)
    let marked = await file(cached).bytes()
    marked[marked.length - 1] = marked[marked.length - 1]! ^ 0xff
    await file(cached).write(marked)
    let second = join(project, "second.sol3m")
    let again = await convert(project, second)
    expect(again.cache).toEqual(result.cache)
    expect(decodeModel(await file(second).bytes()).images[0]!.bytes).toEqual(marked)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
})

test("a texture rule names an image with \"/\", whatever separator the model's path is written with", async () => {
  let project = join(await realpath("."), "model-rule")
  await rm(project, { recursive: true, force: true })
  try {
    await dir(join(project, "assets", "tex")).create()
    // The image ships as it is: the rule names it from the project root.
    let textures = { files: [{ match: "assets/tex/*.png", compress: false }] }
    await file(join(project, "package.json")).write(JSON.stringify({ name: "model-rule", solidrt: { textures } }))
    await file(join(project, "assets", "tri.gltf")).write(JSON.stringify(GLTF))
    await file(join(project, "assets", "tri.bin")).write(triangleBin())
    let pixels = new Uint8Array(IMAGE_SIDE * IMAGE_SIDE * 4).fill(200)
    await file(join(project, "assets", "tex", "base color.png")).write(encodeImage({ width: IMAGE_SIDE, height: IMAGE_SIDE, data: pixels }))
    // Where the OS writes paths with a backslash, the input is given so,
    // and the tool's relative paths come out so.
    let input = platform === "win32" ? "assets\\tri.gltf" : "assets/tri.gltf"
    let run = await runSol(project, ["tool", "3d/model", input, "-o", "out.sol3m"], RUN_TIMEOUT_MS)
    if (run.code !== 0) throw new Error(`The tool failed (${run.code}):\n${run.stdout}${run.stderr}`)
    let model = decodeModel(await file(join(project, "out.sol3m")).bytes())
    expect(isKtx2(model.images[0]!.bytes)).toBe(false)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
})

test("maxBytes bounds the model and each file it names, and an option of the wrong type fails in one sentence", async () => {
  await withModel("model-bound", async (project) => {
    let output = join(project, "out.sol3m")
    let gltfBytes = (await file(join(project, "assets", "tri.gltf")).bytes()).length
    let over = await runConvert(project, output, { maxBytes: gltfBytes - 1 })
    expect(over.code).toBe(1)
    // One sentence without the source's path: the stage puts it in front.
    expect(over.stderr).toBe(`The model is ${gltfBytes} bytes, over the limit of ${gltfBytes - 1}\n`)
    // A buffer larger than the model, past a bound the model is within:
    // the message names that file.
    let padded = new Uint8Array(gltfBytes + 1)
    padded.set(triangleBin())
    await file(join(project, "assets", "tri.bin")).write(padded)
    let external = await runConvert(project, output, { maxBytes: gltfBytes })
    expect(external.code).toBe(1)
    expect(external.stderr).toBe(`assets/tri.bin is ${gltfBytes + 1} bytes, over the limit of ${gltfBytes}\n`)
    for (let [options, message] of [
      [{ maxBytes: String(gltfBytes) }, `Option "maxBytes" must be a positive integer, not "${gltfBytes}"`],
      [{ compress: "yes" }, `Option "compress" must be true or false, not "yes"`],
      [{ scale: 2 }, `Unknown option "scale" (expected compress, maxBytes)`],
    ] as const) {
      let wrong = await runConvert(project, output, options)
      expect(wrong.code).toBe(1)
      expect(wrong.stderr).toBe(`${message}\n`)
    }
  })
})
