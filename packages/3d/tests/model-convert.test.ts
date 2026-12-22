// The model tool's converting form (tools/model.flux.ts, `--convert
// <request file>`, the asset stage's contract in @solidrt/core/convert), run
// as the stage runs it: through `sol tool`, in a project of its own with a
// small .gltf whose buffer and image are files beside it. The output is a
// .sol3m with the image as a KTX2, the result names the .bin and the image
// as inputs it consumed, and a second run with the same cache reads the
// encoded image back instead of encoding it again. A per-file texture rule
// names an image with "/" whatever the OS: the hand-run form on a model
// path written with the OS's own separator still applies it. `maxBytes`
// bounds the model and each file it names, `maxTotalBytes` all of them
// together, and the hand-run form's flags the same; a path decoded from
// the model is quoted where a message prints it; a source that is no
// regular file, or none, and a request file that is not one each fail in
// one sentence.
import { expect, test } from "flux:test"
import { dir, file, realpath } from "flux:fs"
import { encodeImage } from "flux:image"
import { join } from "flux:path"
import { platform } from "flux:process"
import { convertResult, toolDeclaration } from "@solidrt/core/convert"
import { isKtx2 } from "@solidrt/core/textures"
import { decodeModel } from "../src/model-data.ts"
import { msLeft, runSol, withToolProject } from "../../cli/tests/run-harness.ts"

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

// The tool run on a request for `source` (assets/tri.gltf unless given) in
// `project` with `options`, writing to `output`; how it ended.
async function runConvert(project: string, output: string, options: Record<string, unknown> = {}, source = "assets/tri.gltf") {
  let cache = join(project, "cache")
  let result = join(project, "result.json")
  let request = join(project, "request.json")
  await dir(cache).create()
  await file(request).write(JSON.stringify({ version: 1, project, source, output, result, options, cache, profile: "production" }))
  return runSol(project, ["tool", "3d/model", "--convert", request], msLeft())
}

// The same run, which must succeed; its result.
async function convert(project: string, output: string) {
  let run = await runConvert(project, output)
  if (run.code !== 0) throw new Error(`The tool failed (${run.code}):\n${run.stdout}${run.stderr}`)
  return convertResult(await file(join(project, "result.json")).json())
}

// The hand-run form in `project` with `args`.
async function hand(project: string, args: string[]) {
  return runSol(project, ["tool", "3d/model", ...args], msLeft())
}

// The test image, as a PNG.
function image(): Uint8Array {
  let pixels = new Uint8Array(IMAGE_SIDE * IMAGE_SIDE * 4).fill(200)
  return encodeImage({ width: IMAGE_SIDE, height: IMAGE_SIDE, data: pixels })
}

// A project of its own named `name` in the sandbox with assets/tri.gltf
// (`gltf`, GLTF unless given), its buffer and its image, and `solidrt` as
// its package.json's key, given to `body`; removed on every outcome.
async function withModel(name: string, body: (project: string) => Promise<void>, solidrt?: Record<string, unknown>, gltf: unknown = GLTF) {
  let files = { "assets/tri.gltf": JSON.stringify(gltf), "assets/tri.bin": triangleBin(), "assets/tex/base color.png": image() }
  await withToolProject(name, files, body, solidrt)
}

test("the declaration binds .glb and .gltf and reads the textures settings", async () => {
  // The test's cwd is the sandbox, three levels below the package.
  let checked = toolDeclaration(await file(join(await realpath("../../.."), "tools", "model.tool.json")).json())
  expect(checked.sources).toEqual(["**/*.glb", "**/*.gltf"])
  expect(checked.settings).toEqual(["textures"])
})

test("a .gltf converts to a .sol3m that consumed its files, and a rerun reads its image from the cache", async () => {
  await withModel("model-convert", async (project) => {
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
  })
})

test("a texture rule names an image with \"/\", whatever separator the model's path is written with", async () => {
  // The image ships as it is: the rule names it from the project root.
  let textures = { files: [{ match: "assets/tex/*.png", compress: false }] }
  await withModel(
    "model-rule",
    async (project) => {
      // Where the OS writes paths with a backslash, the input is given so,
      // and the tool's relative paths come out so.
      let input = platform === "win32" ? "assets\\tri.gltf" : "assets/tri.gltf"
      let run = await hand(project, [input, "-o", "out.sol3m"])
      if (run.code !== 0) throw new Error(`The tool failed (${run.code}):\n${run.stdout}${run.stderr}`)
      let model = decodeModel(await file(join(project, "out.sol3m")).bytes())
      expect(isKtx2(model.images[0]!.bytes)).toBe(false)
    },
    { textures },
  )
})

test("maxBytes bounds the model and each file it names, maxTotalBytes all of them, and an option of the wrong type fails in one sentence", async () => {
  await withModel("model-bound", async (project) => {
    let output = join(project, "out.sol3m")
    let gltfBytes = (await file(join(project, "assets", "tri.gltf")).bytes()).length
    let over = await runConvert(project, output, { maxBytes: gltfBytes - 1 })
    expect(over.code).toBe(1)
    // One sentence without the source's path: the stage puts it in front.
    expect(over.stderr).toBe(`The model is ${gltfBytes} bytes, over the limit of ${gltfBytes - 1} (maxBytes)\n`)
    // The model and its buffer together, each within maxBytes.
    let binBytes = triangleBin().length
    let total = await runConvert(project, output, { maxTotalBytes: gltfBytes + binBytes - 1 })
    expect(total.code).toBe(1)
    expect(total.stderr).toBe(`The model and the files it names, through assets/tri.bin, are ${gltfBytes + binBytes} bytes, over the limit of ${gltfBytes + binBytes - 1} (maxTotalBytes)\n`)
    // A buffer larger than the model, past a bound the model is within:
    // the message names that file.
    let padded = new Uint8Array(gltfBytes + 1)
    padded.set(triangleBin())
    await file(join(project, "assets", "tri.bin")).write(padded)
    let external = await runConvert(project, output, { maxBytes: gltfBytes })
    expect(external.code).toBe(1)
    expect(external.stderr).toBe(`assets/tri.bin is ${gltfBytes + 1} bytes, over the limit of ${gltfBytes} (maxBytes)\n`)
    for (let [options, message] of [
      [{ maxBytes: String(gltfBytes) }, `Option "maxBytes" must be a positive integer, not "${gltfBytes}"`],
      [{ maxTotalBytes: 0 }, `Option "maxTotalBytes" must be a positive integer, not 0`],
      [{ compress: "yes" }, `Option "compress" must be true or false, not "yes"`],
      [{ scale: 2 }, `Unknown option "scale" (expected compress, maxBytes, maxTotalBytes)`],
    ] as const) {
      let wrong = await runConvert(project, output, options)
      expect(wrong.code).toBe(1)
      expect(wrong.stderr).toBe(`${message}\n`)
    }
  })
})

test("a source that is no regular file, a missing source and a request file that is not one fail in one sentence", async () => {
  await withModel("model-sources", async (project) => {
    let output = join(project, "out.sol3m")
    let folder = await runConvert(project, output, {}, "assets/tex")
    expect(folder.code).toBe(1)
    expect(folder.stderr).toBe("The model is not a regular file\n")
    let gone = await runConvert(project, output, {}, "assets/gone.gltf")
    expect(gone.code).toBe(1)
    expect(gone.stderr).toBe("The model does not exist\n")
    // The request names the other file it is, in front.
    let request = join(project, "request.json")
    await file(request).write(JSON.stringify({ version: 1 }))
    let wrong = await runSol(project, ["tool", "3d/model", "--convert", request], msLeft())
    expect(wrong.code).toBe(1)
    expect(wrong.stderr.startsWith(`${request}: Convert request: `)).toBe(true)
  })
})

test("the hand-run form bounds by --max-bytes and --max-total-bytes, each a count in digits", async () => {
  await withModel("model-flags", async (project) => {
    let gltfBytes = (await file(join(project, "assets", "tri.gltf")).bytes()).length
    let binBytes = triangleBin().length
    let model = join("assets", "tri.gltf")
    let over = await hand(project, [model, "-o", "out.sol3m", "--max-bytes", String(gltfBytes - 1)])
    expect(over.code).toBe(1)
    expect(over.stderr).toBe(`${model}: The model is ${gltfBytes} bytes, over the limit of ${gltfBytes - 1} (--max-bytes)\n`)
    let total = await hand(project, [model, "-o", "out.sol3m", "--max-total-bytes", String(gltfBytes + binBytes - 1)])
    expect(total.code).toBe(1)
    expect(total.stderr.startsWith(`${model}: The model and the files it names, through `)).toBe(true)
    expect(total.stderr.endsWith(` are ${gltfBytes + binBytes} bytes, over the limit of ${gltfBytes + binBytes - 1} (--max-total-bytes)\n`)).toBe(true)
    for (let [flag, value] of [["--max-bytes", "1.5"], ["--max-total-bytes", "+9"]]) {
      let bad = await hand(project, [model, flag!, value!])
      expect(bad.code).toBe(1)
      expect(bad.stderr).toBe(`${flag} takes a positive whole number in decimal digits, not "${value}"\n`)
    }
  })
})

test("a path decoded from the model's uri is quoted where a message prints it", async () => {
  // A buffer uri that decodes to ESC, a color code and a line end: raw, it
  // would drive the terminal and forge a line of its own.
  let uri = "tri%1B%5B31m%0Aforged.bin"
  let crafted = { ...GLTF, buffers: [{ byteLength: 68, uri }] }
  await withModel(
    "model-quoted",
    async (project) => {
      let output = join(project, "out.sol3m")
      let missing = await runConvert(project, output)
      expect(missing.code).toBe(1)
      expect(missing.stderr).toBe(`The model names "${uri}", and assets/tri\\u001b[31m\\nforged.bin does not exist\n`)
      // A file of that name (no such name on Windows), over the bound: its
      // path is quoted the same.
      if (platform !== "win32") {
        await file(join(project, "assets", "tri\u001b[31m\nforged.bin")).write(new Uint8Array(1024))
        let over = await runConvert(project, output, { maxBytes: 1000 })
        expect(over.code).toBe(1)
        expect(over.stderr).toBe(`assets/tri\\u001b[31m\\nforged.bin is 1024 bytes, over the limit of 1000 (maxBytes)\n`)
      }
    },
    undefined,
    crafted,
  )
})
