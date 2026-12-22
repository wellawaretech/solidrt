// sol tool 3d/model: bake a glTF into a .sol3m model file - the parse
// (src/gltf.ts) run once here, the result written in the exact layout
// loadModel views without any per-vertex work at runtime. The runtime
// holds no glTF parser: this tool is where a source model becomes what an
// app loads. The asset stage runs it on every .glb and .gltf under
// assets/; by hand, put the output under assets/ so it ships with the app.
//
// The images are baked too: each PNG or JPEG becomes a KTX2 compressed
// texture with its mip chain, which the device turns into its own block
// format at load (a quarter of the GPU memory of the decoded image). One
// file for every platform, so the tool takes no platform. How each image
// is compressed, and whether, is the app's: the `textures` group of the
// `solidrt` key in the package.json of the project the tool runs in, over
// the defaults (@solidrt/core/textures) - per kind of map (color, normal,
// data) and per file, an image named by its path from the project root
// and an embedded one by `<model path>#<its name>`. --compress and
// --no-compress stand in for the app's own `compress` for one run.
//
// A flux tool (the file name says so): the texture encoder is the
// runtime's, flux:image. The model side comes from the runtime-free
// `@solidrt/3d/model` entry (src/model-data.ts), the same surface an
// app's own bake script uses under bun.
//
// The asset stage runs it as `--convert <request file>` (model.tool.json:
// every .glb and .gltf under assets/, and the `textures` settings group),
// with the option `compress` in place of the two flags. It reports a
// .gltf's .bin and image files as inputs it consumed: they are inside the
// .sol3m. It keeps each encoded image in the stage's cache under the hash
// of the image and how it was encoded, so a rerun encodes only the images
// whose bytes or setting changed.
//
//   sol tool 3d/model <in.gltf|in.glb> [-o <out.sol3m>] [--compress|--no-compress]

import { dir as folder, file, glob } from "flux:fs"
import { decodeImage, encodeTexture } from "flux:image"
import { basename, dirname, extname, join, matchesGlob, relative } from "flux:path"
import { argv, exit } from "flux:process"
import { checkConvertOptions, convertRequest, convertRequestPath } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { isKtx2, textureSettingFor, textureSettings, unmatchedTextureFiles, unmatchedTextureNames } from "@solidrt/core/textures"
import type { TextureKind, TextureSetting, TextureSettings, TextureSource } from "@solidrt/core/textures"
import { encodeModel, gltfExternalUris, layoutStride, modelImageUses, parseGltf } from "../src/model-data.ts"
import type { ModelData, ModelImage } from "../src/model-data.ts"

// The project's package.json, where the texture settings live.
const PROJECT_CONFIG = "package.json"

// How many images are decoded and encoded at once: what the runtime
// encodes at a time. More would only queue, each with its decoded pixels.
const IMAGES_IN_FLIGHT = 4

// The project the tool runs in: its root is the cwd, which the patterns
// of the texture settings are written from.
const PROJECT_ROOT = "."

const USAGE = "Usage: sol tool 3d/model <in.gltf|in.glb> [-o <out.sol3m>] [--compress|--no-compress]"

// What an encoded image in the cache was made by besides its bytes and
// its setting: a change to how this tool encodes bumps it, and every image
// encodes again.
const IMAGE_CACHE_VERSION = 1

// The options of the converting form.
const CONVERT_OPTIONS = ["compress"]

function usage(error?: string): never {
  if (error) console.error(error)
  console.log(USAGE)
  exit(error ? 1 : 0)
}

function kib(bytes: number): string {
  return (bytes / 1024).toFixed(0) + " KiB"
}

function images(count: number): string {
  return count === 1 ? "1 image" : count + " images"
}

// The texture settings of the project the tool runs in; the defaults where
// it has no package.json. `compress` is the run's own word, when it has
// one.
async function projectTextureSettings(compress: boolean | undefined): Promise<TextureSettings> {
  let config = file(PROJECT_CONFIG)
  return textureSettings((await config.exists()) ? await config.json() : undefined, { compress })
}

// A path from the project root as the texture settings' patterns are
// written: with "/" whatever the OS (relative() gives backslashes on Windows).
function projectRelative(path: string): string {
  return relative(PROJECT_ROOT, path).replace(/\\/g, "/")
}

// What an image is to the texture settings: its file as the path from the
// project root, or for an embedded image the model's file and its name.
function imageSource(image: ModelImage, model: string): TextureSource {
  if (image.uri === undefined) return { file: projectRelative(model), name: image.name }
  return { file: projectRelative(join(dirname(model), decodeURIComponent(image.uri))) }
}

// The entries of the settings that name nothing, which is a misspelled
// pattern: a file the project does not have, a name the model does not.
async function unmatchedPatterns(data: ModelData, model: string, settings: TextureSettings): Promise<string[]> {
  let files = await unmatchedTextureFiles(settings, (pattern) => glob(pattern, { cwd: PROJECT_ROOT }))
  let embedded = data.images.filter((image) => image.uri === undefined).map((image) => image.name)
  return [...files, ...unmatchedTextureNames(settings, projectRelative(model), embedded, matchesGlob)]
}

// The images of one kind compressed the same way, and the ones kept.
type Group = { kind: TextureKind; setting: TextureSetting; images: number; from: number; to: number }
// `cached`: the images of the groups read back from the cache, not encoded.
type Baked = { groups: Group[]; kept: { images: number; bytes: number }; cached: number }

// The images as KTX2, in place, each as the settings say for it and in
// the color space createModel samples it in (modelImageUses, the rule the
// two share), mipmapped for repeat wrap. IMAGES_IN_FLIGHT at a time, each
// decoded when its turn comes. An image the settings leave alone is kept,
// and so is one that is a KTX2 already. With a cache, an image encoded
// before from the same bytes with the same setting is read back from it.
async function bakeImages(data: ModelData, model: string, settings: TextureSettings, cache: ImageCache | null): Promise<Baked> {
  let baked: Baked = { groups: [], kept: { images: 0, bytes: 0 }, cached: 0 }
  let groupOf = (kind: TextureKind, setting: TextureSetting): Group => {
    let group = baked.groups.find((g) => g.kind === kind && g.setting.codec === setting.codec && g.setting.quality === setting.quality)
    if (group === undefined) {
      group = { kind, setting, images: 0, from: 0, to: 0 }
      baked.groups.push(group)
    }
    return group
  }
  let uses = modelImageUses(data)
  let next = 0
  let lane = async () => {
    while (next < data.images.length) {
      let i = next++
      let image = data.images[i]!
      let source = image.bytes
      let { kind, srgb } = uses[i]!
      let setting = textureSettingFor(settings, kind, imageSource(image, model), matchesGlob)
      if (!setting.compress || isKtx2(source)) {
        baked.kept.images++
        baked.kept.bytes += source.byteLength
        continue
      }
      let encode = () => encodeTexture(decodeImage(source), { codec: setting.codec, quality: setting.quality, srgb, mipmap: true, wrap: "repeat" })
      if (cache) {
        let found = await cache.encoded(source, `${setting.codec}:${setting.quality}:${srgb}`, encode)
        image.bytes = found.bytes
        if (found.hit) baked.cached++
      } else image.bytes = await encode()
      let group = groupOf(kind, setting)
      group.images++
      group.from += source.byteLength
      group.to += image.bytes.byteLength
    }
  }
  await Promise.all(Array.from({ length: IMAGES_IN_FLIGHT }, lane))
  let order: TextureKind[] = ["color", "normal", "data"]
  baked.groups.sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind))
  return baked
}

// The images this tool encoded before, under the stage's cache folder:
// `<sha256 of the image's bytes, its setting and IMAGE_CACHE_VERSION>.ktx2`.
type ImageCache = {
  encoded(source: Uint8Array, setting: string, encode: () => Promise<Uint8Array>): Promise<{ bytes: Uint8Array; hit: boolean }>
  used: Set<string>
}

async function sha256(bytes: Uint8Array): Promise<string> {
  let digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("")
}

function imageCache(dir: string): ImageCache {
  let used = new Set<string>()
  return {
    used,
    async encoded(source, setting, encode) {
      let key = await sha256(new TextEncoder().encode(`${await sha256(source)}:${setting}:${IMAGE_CACHE_VERSION}`))
      let name = `${key}.ktx2`
      let path = join(dir, name)
      used.add(name)
      if (await file(path).exists()) return { bytes: await file(path).bytes(), hit: true }
      let bytes = await encode()
      await file(path).write(bytes, { atomic: true })
      return { bytes, hit: false }
    },
  }
}

// An external file a model names, as its path from the model's folder: a
// uri is written with "/" and percent-encoded. `from` is the model's own
// path from the project root (the converting form); the result is the
// file's path from the project root, written with "/", which a result
// lists. A uri that leaves the project, or is absolute, is an error.
function projectPath(from: string, uri: string): string {
  let decoded = decodeURIComponent(uri)
  if (decoded.startsWith("/") || /^[A-Za-z]:/.test(decoded) || decoded.includes("\\")) {
    throw new Error(`${from} names the file "${uri}", which is not a path beside it`)
  }
  let parts = from.split("/").slice(0, -1)
  for (let part of decoded.split("/")) {
    if (part === "" || part === ".") continue
    if (part !== "..") parts.push(part)
    else if (parts.pop() === undefined) throw new Error(`${from} names the file "${uri}", which lies outside the project`)
  }
  return parts.join("/")
}

type Converted = { encoded: Uint8Array; data: ModelData; baked: Baked; parsedMs: number; bakeMs: number; externals: string[] }

// The one conversion both forms run: `input` and each external file it
// names read through `locate` (a path from the cwd), the parse, the
// settings checked, the images baked.
async function convertModel(input: string, compress: boolean | undefined, locate: (uri: string) => string, cache: ImageCache | null): Promise<Converted> {
  // The parse is synchronous, so the external files it will open are read
  // ahead of it.
  let bytes = await file(input).bytes()
  let files = new Map<string, Uint8Array>()
  let externals: string[] = []
  for (let uri of gltfExternalUris(bytes)) {
    if (files.has(uri)) continue
    let path = locate(uri)
    if (!(await file(path).exists())) throw new Error(`${input} names ${uri}, and ${path} does not exist`)
    files.set(uri, await file(path).bytes())
    if (!externals.includes(path)) externals.push(path)
  }

  let started = performance.now()
  let data = parseGltf(bytes, (uri) => files.get(uri)!)
  let parsedMs = performance.now() - started

  // Read and checked before the encode, so a mistake in the settings costs
  // no bake.
  let settings: TextureSettings
  let unmatched: string[]
  try {
    settings = await projectTextureSettings(compress)
    unmatched = await unmatchedPatterns(data, input, settings)
  } catch (e) {
    throw new Error(`The texture settings in ${PROJECT_CONFIG} cannot be used: ${e instanceof Error ? e.message : String(e)}`)
  }
  if (unmatched.length > 0) {
    let lines = [`The texture settings in ${PROJECT_CONFIG} (solidrt.textures.files) name nothing with:`]
    for (let pattern of unmatched) lines.push(`  ${pattern}`)
    lines.push("A pattern is a path from the project root; after a model's path, #name picks an image embedded in it.")
    throw new Error(lines.join("\n"))
  }
  started = performance.now()
  let baked = await bakeImages(data, input, settings, cache)
  let bakeMs = performance.now() - started
  return { encoded: encodeModel(data), data, baked, parsedMs, bakeMs, externals }
}

// What a conversion made; `output` names the file in front, or nothing
// where the caller names it (the asset stage prints the source's path).
function report(output: string | null, converted: Converted) {
  let { data, encoded, baked } = converted
  let triangles = data.parts.reduce((n, p) => n + p.geometry.indices.length / 3, 0)
  let vertices = data.parts.reduce((n, p) => n + p.geometry.vertices.byteLength / layoutStride(p.geometry.layout), 0)
  let targets = data.parts.reduce((n, p) => n + (p.geometry.morphs?.names.length ?? 0), 0)
  console.log(
    `${output === null ? "" : `${output}: `}${data.nodes.length} nodes, ${data.parts.length} parts, ${vertices} vertices, ${triangles} triangles, ` +
      (targets > 0 ? `${targets} morph targets, ` : "") +
      `${data.clips.length} clips, ${data.materials.length} materials, ${data.images.length} images, ${kib(encoded.byteLength)} ` +
      `(parsed in ${converted.parsedMs.toFixed(0)} ms)`,
  )
  if (baked.groups.length > 0) {
    let cached = baked.cached > 0 ? `, ${images(baked.cached)} read from the cache` : ""
    console.log(`Images as KTX2 (encoded in ${(converted.bakeMs / 1000).toFixed(1)} s${cached}):`)
    for (let group of baked.groups) {
      console.log(`  ${group.kind}: ${images(group.images)}, ${group.setting.codec} at quality ${group.setting.quality}, ${kib(group.from)} to ${kib(group.to)}`)
    }
  }
  if (baked.kept.images > 0) console.log(`Kept as they are: ${images(baked.kept.images)}, ${kib(baked.kept.bytes)}`)
}

// The converting form: the request's source (a path from the project root,
// which is the cwd), the external files as inputs it consumed, the images
// through the cache.
async function convertForm(requestPath: string) {
  let request = convertRequest(await file(requestPath).json())
  checkConvertOptions(request.options, CONVERT_OPTIONS)
  let compress = request.options.compress
  if (compress !== undefined && typeof compress !== "boolean") throw new TypeError(`Option "compress" must be true or false, not ${JSON.stringify(compress)}`)
  await folder(request.cache).create()
  let cache = imageCache(request.cache)
  let converted = await convertModel(request.source, compress, (uri) => projectPath(request.source, uri), cache)
  await file(request.output).write(converted.encoded)
  report(null, converted)
  let result: ConvertResult = { inputs: converted.externals, consumed: converted.externals, cache: [...cache.used].sort() }
  await file(request.result).write(JSON.stringify(result))
}

// The hand-run form: its own arguments, the files beside the input.
async function handForm() {
  let input: string | undefined
  let output: string | undefined
  let compress: boolean | undefined
  for (let i = 0; i < argv.length; i++) {
    let arg = argv[i]!
    if (arg === "--help" || arg === "-h") usage()
    else if (arg === "-o" || arg === "--output") {
      output = argv[++i]
      if (output === undefined) usage("Missing value for " + arg)
    } else if (arg === "--compress") compress = true
    else if (arg === "--no-compress") compress = false
    else if (arg.startsWith("-")) usage("Unknown option " + arg)
    else if (input === undefined) input = arg
    else usage("Unexpected argument " + arg)
  }
  if (input === undefined) usage("Missing input file")
  output ??= basename(input, extname(input)) + ".sol3m"
  let dir = dirname(input)
  let converted = await convertModel(input, compress, (uri) => join(dir, decodeURIComponent(uri)), null)
  await file(output).write(converted.encoded)
  report(output, converted)
}

try {
  let requestPath = convertRequestPath(argv)
  if (requestPath !== undefined) await convertForm(requestPath)
  else await handForm()
} catch (e) {
  console.error(e instanceof Error ? e.message : String(e))
  exit(1)
}
