// sol tool 3d/model: convert a glTF into a .sol3m model file - the parse
// (src/gltf.ts) run once here, the result written in the exact layout
// loadModel views without any per-vertex work at runtime. The runtime
// holds no glTF parser: this tool is where a source model becomes what an
// app loads. The asset stage runs it on every .glb and .gltf under
// assets/; by hand, put the output under assets/ so it ships with the app.
//
// The images are converted too: each PNG or JPEG becomes a KTX2 compressed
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
// app's own conversion script uses under bun.
//
// The asset stage runs it as `--convert <request file>` (model.tool.json:
// every .glb and .gltf under assets/, and the `textures` settings group),
// with the option `compress` in place of the two flags. It reports a
// .gltf's .bin and image files as inputs it consumed: they are inside the
// .sol3m. It keeps each encoded image in the stage's cache under the hash
// of the image and how it was encoded, so a rerun encodes only the images
// whose bytes or setting changed.
//
// The model and every file it names are outside input: each is read when
// it is a regular file of at most --max-bytes (`maxBytes`; default
// MAX_SOURCE_BYTES), and all of them together are at most
// --max-total-bytes (`maxTotalBytes`; default MAX_TOTAL_BYTES): the tool
// holds them all at once.
//
//   sol tool 3d/model <in.gltf|in.glb> [-o <out.sol3m>] [--compress|--no-compress] [--max-bytes <n>] [--max-total-bytes <n>]

import { dir as folder, file, glob } from "flux:fs"
import { decodeImage, encodeTexture } from "flux:image"
import { basename, dirname, extname, join, matchesGlob, relative } from "flux:path"
import { argv, exit } from "flux:process"
import {
  booleanOption,
  checkConvertOptions,
  checkSourceSize,
  convertRequest,
  convertRequestPath,
  countFlag,
  cut,
  errorMessage,
  plural,
  positiveIntegerOption,
  sha256Hex,
  show,
} from "@solidrt/core/convert"
import type { ConvertRequest, ConvertResult } from "@solidrt/core/convert"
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

const USAGE = "Usage: sol tool 3d/model <in.gltf|in.glb> [-o <out.sol3m>] [--compress|--no-compress] [--max-bytes <n>] [--max-total-bytes <n>]"

// The largest file this tool reads, the model or a file it names, the
// default of --max-bytes and `maxBytes`: a model with a hundred 4K images
// is a few hundred MiB.
const MAX_SOURCE_BYTES = 1024 * 1024 * 1024

// The most bytes the model and the files it names hold together, the
// default of --max-total-bytes and `maxTotalBytes`: the tool reads them
// all before the parse and holds them through it, so this bounds what the
// reads allocate. Twice one file's bound: a model at its bound beside
// images about as large.
const MAX_TOTAL_BYTES = 2 * MAX_SOURCE_BYTES

// What an encoded image in the cache was made by besides its bytes and
// its setting: a change to how this tool encodes bumps it, and every image
// encodes again.
const IMAGE_CACHE_VERSION = 1

// The options of the converting form.
const CONVERT_OPTIONS = ["compress", "maxBytes", "maxTotalBytes"]

function usage(error?: string): never {
  if (error) console.error(error)
  console.log(USAGE)
  exit(error ? 1 : 0)
}

function kib(bytes: number): string {
  return (bytes / 1024).toFixed(0) + " KiB"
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
type Encoded = { groups: Group[]; kept: { images: number; bytes: number }; cached: number }

// The images as KTX2, in place, each as the settings say for it and in
// the color space createModel samples it in (modelImageUses, the rule the
// two share), mipmapped for repeat wrap. IMAGES_IN_FLIGHT at a time, each
// decoded when its turn comes. An image the settings leave alone is kept,
// and so is one that is a KTX2 already. With a cache, an image encoded
// before from the same bytes with the same setting is read back from it.
async function encodeImages(data: ModelData, model: string, settings: TextureSettings, cache: ImageCache | null): Promise<Encoded> {
  let encoded: Encoded = { groups: [], kept: { images: 0, bytes: 0 }, cached: 0 }
  let groupOf = (kind: TextureKind, setting: TextureSetting): Group => {
    let group = encoded.groups.find((g) => g.kind === kind && g.setting.codec === setting.codec && g.setting.quality === setting.quality)
    if (group === undefined) {
      group = { kind, setting, images: 0, from: 0, to: 0 }
      encoded.groups.push(group)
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
        encoded.kept.images++
        encoded.kept.bytes += source.byteLength
        continue
      }
      let encode = () => encodeTexture(decodeImage(source), { codec: setting.codec, quality: setting.quality, srgb, mipmap: true, wrap: "repeat" })
      if (cache) {
        let found = await cache.encoded(source, `${setting.codec}:${setting.quality}:${srgb}`, encode)
        image.bytes = found.bytes
        if (found.hit) encoded.cached++
      } else image.bytes = await encode()
      let group = groupOf(kind, setting)
      group.images++
      group.from += source.byteLength
      group.to += image.bytes.byteLength
    }
  }
  await Promise.all(Array.from({ length: IMAGES_IN_FLIGHT }, lane))
  let order: TextureKind[] = ["color", "normal", "data"]
  encoded.groups.sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind))
  return encoded
}

// The images this tool encoded before, under the stage's cache folder:
// `<sha256 of the image's bytes, its setting and IMAGE_CACHE_VERSION>.ktx2`.
type ImageCache = {
  encoded(source: Uint8Array, setting: string, encode: () => Promise<Uint8Array>): Promise<{ bytes: Uint8Array; hit: boolean }>
  used: Set<string>
}

function imageCache(dir: string): ImageCache {
  let used = new Set<string>()
  return {
    used,
    async encoded(source, setting, encode) {
      let key = await sha256Hex(`${await sha256Hex(source)}:${setting}:${IMAGE_CACHE_VERSION}`)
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
// lists. A uri that leaves the project, or is absolute, is an error. The
// messages name the uri, not the model: the caller puts the model in
// front.
function projectPath(from: string, uri: string): string {
  let decoded = decodeURIComponent(uri)
  if (decoded.startsWith("/") || /^[A-Za-z]:/.test(decoded) || decoded.includes("\\")) {
    throw new Error(`The model names the file ${show(uri)}, which is not a path beside it`)
  }
  let parts = from.split("/").slice(0, -1)
  for (let part of decoded.split("/")) {
    if (part === "" || part === ".") continue
    if (part !== "..") parts.push(part)
    else if (parts.pop() === undefined) throw new Error(`The model names the file ${show(uri)}, which lies outside the project`)
  }
  return parts.join("/")
}

// The bounds on what a conversion reads, each with how the running form
// spells it, and what it has read so far.
type Bounds = { maxBytes: number; maxBytesOption: string; maxTotalBytes: number; maxTotalBytesOption: string; read: number }

// The bounds of a run with these values, spelled as options (the
// converting form) or as flags (the hand-run form).
function bounds(maxBytes: number, maxTotalBytes: number, flags: boolean): Bounds {
  return flags
    ? { maxBytes, maxBytesOption: "--max-bytes", maxTotalBytes, maxTotalBytesOption: "--max-total-bytes", read: 0 }
    : { maxBytes, maxBytesOption: "maxBytes", maxTotalBytes, maxTotalBytesOption: "maxTotalBytes", read: 0 }
}

// A file's stat as checkSourceSize takes it, undefined when there is no
// such file or folder (any other failure of the stat throws).
async function statOf(path: string): Promise<{ isFile: boolean; size: number } | undefined> {
  if (!(await file(path).exists()) && !(await folder(path).exists())) return undefined
  let stat = await file(path).stat()
  return { isFile: stat.type === "file", size: stat.size }
}

// A file's bytes: a regular file of at most `maxBytes`, and within what is
// left of `maxTotalBytes`, its size checked before the read and again
// after it (the file can grow between). `what` names it in a message: "The
// model", or the other file by its path (outside text: quoted with cut).
async function readBounded(path: string, bound: Bounds, what: string): Promise<Uint8Array> {
  let total = (size: number) => {
    let sum = bound.read + size
    if (sum <= bound.maxTotalBytes) return
    let over = `over the limit of ${bound.maxTotalBytes} (${bound.maxTotalBytesOption})`
    if (bound.read === 0) throw new RangeError(`${what} is ${size} bytes, ${over}`)
    throw new RangeError(`The model and the files it names, through ${what}, are ${sum} bytes, ${over}`)
  }
  let stat = await statOf(path)
  checkSourceSize(stat, bound.maxBytes, bound.maxBytesOption, what)
  total(stat.size)
  let bytes = await file(path).bytes()
  checkSourceSize({ isFile: true, size: bytes.length }, bound.maxBytes, bound.maxBytesOption, what)
  total(bytes.length)
  bound.read += bytes.length
  return bytes
}

type Converted = { encoded: Uint8Array; data: ModelData; images: Encoded; parsedMs: number; encodeMs: number; externals: string[] }

// The one conversion both forms run: `input` and each external file it
// names read through `locate` (a path from the cwd) within `bound`, the
// parse, the settings checked, the images encoded. A message names another
// file where the fault is in it, never `input`: the caller puts the model
// in front.
async function convertModel(input: string, compress: boolean | undefined, bound: Bounds, locate: (uri: string) => string, cache: ImageCache | null): Promise<Converted> {
  // The parse is synchronous, so the external files it will open are read
  // ahead of it.
  let bytes = await readBounded(input, bound, "The model")
  let files = new Map<string, Uint8Array>()
  let externals: string[] = []
  for (let uri of gltfExternalUris(bytes)) {
    if (files.has(uri)) continue
    // Decoded from the model's uri: outside text, quoted wherever printed.
    let path = locate(uri)
    if (!(await file(path).exists())) throw new Error(`The model names ${show(uri)}, and ${cut(path)} does not exist`)
    files.set(uri, await readBounded(path, bound, cut(path)))
    if (!externals.includes(path)) externals.push(path)
  }

  let started = performance.now()
  let data = parseGltf(bytes, (uri) => files.get(uri)!)
  let parsedMs = performance.now() - started

  // Read and checked before the encode, so a mistake in the settings costs
  // no encode.
  let settings: TextureSettings
  let unmatched: string[]
  try {
    settings = await projectTextureSettings(compress)
    unmatched = await unmatchedPatterns(data, input, settings)
  } catch (e) {
    throw new Error(`The texture settings in ${PROJECT_CONFIG} cannot be used: ${errorMessage(e)}`)
  }
  if (unmatched.length > 0) {
    let lines = [`The texture settings in ${PROJECT_CONFIG} (solidrt.textures.files) name nothing with:`]
    for (let pattern of unmatched) lines.push(`  ${pattern}`)
    lines.push("A pattern is a path from the project root; after a model's path, #name picks an image embedded in it.")
    throw new Error(lines.join("\n"))
  }
  started = performance.now()
  let images = await encodeImages(data, input, settings, cache)
  let encodeMs = performance.now() - started
  return { encoded: encodeModel(data), data, images, parsedMs, encodeMs, externals }
}

// What a conversion made; `output` names the file in front, or nothing
// where the caller names it (the asset stage prints the source's path).
function report(output: string | null, converted: Converted) {
  let { data, encoded, images } = converted
  let triangles = data.parts.reduce((n, p) => n + p.geometry.indices.length / 3, 0)
  let vertices = data.parts.reduce((n, p) => n + p.geometry.vertices.byteLength / layoutStride(p.geometry.layout), 0)
  let targets = data.parts.reduce((n, p) => n + (p.geometry.morphs?.names.length ?? 0), 0)
  console.log(
    `${output === null ? "" : `${output}: `}${data.nodes.length} nodes, ${data.parts.length} parts, ${vertices} vertices, ${triangles} triangles, ` +
      (targets > 0 ? `${targets} morph targets, ` : "") +
      `${data.clips.length} clips, ${data.materials.length} materials, ${data.images.length} images, ${kib(encoded.byteLength)} ` +
      `(parsed in ${converted.parsedMs.toFixed(0)} ms)`,
  )
  if (images.groups.length > 0) {
    let cached = images.cached > 0 ? `, ${plural(images.cached, "image")} read from the cache` : ""
    console.log(`Images as KTX2 (encoded in ${(converted.encodeMs / 1000).toFixed(1)} s${cached}):`)
    for (let group of images.groups) {
      console.log(`  ${group.kind}: ${plural(group.images, "image")}, ${group.setting.codec} at quality ${group.setting.quality}, ${kib(group.from)} to ${kib(group.to)}`)
    }
  }
  if (images.kept.images > 0) console.log(`Kept as they are: ${plural(images.kept.images, "image")}, ${kib(images.kept.bytes)}`)
}

// The converting form: the request's source (a path from the project root,
// which is the cwd), the external files as inputs it consumed, the images
// through the cache. A failure is one sentence, which the asset stage puts
// the source's path in front of; a request file that is not one is named
// in front, as the other file it is.
async function convertForm(requestPath: string) {
  let request: ConvertRequest
  try {
    request = convertRequest(await file(requestPath).json())
  } catch (e) {
    throw new Error(`${requestPath}: ${errorMessage(e)}`)
  }
  checkConvertOptions(request.options, CONVERT_OPTIONS)
  let compress = booleanOption(request.options, "compress", undefined)
  let maxBytes = positiveIntegerOption(request.options, "maxBytes", MAX_SOURCE_BYTES)
  let maxTotalBytes = positiveIntegerOption(request.options, "maxTotalBytes", MAX_TOTAL_BYTES)
  await folder(request.cache).create()
  let cache = imageCache(request.cache)
  let converted = await convertModel(request.source, compress, bounds(maxBytes, maxTotalBytes, false), (uri) => projectPath(request.source, uri), cache)
  await file(request.output).write(converted.encoded)
  report(null, converted)
  let result: ConvertResult = { inputs: converted.externals, consumed: converted.externals, cache: [...cache.used].sort() }
  await file(request.result).write(JSON.stringify(result))
}

// The hand-run form: its own arguments, the files beside the input. A
// failure names the input in front.
async function handForm() {
  let input: string | undefined
  let output: string | undefined
  let compress: boolean | undefined
  let maxBytes = MAX_SOURCE_BYTES
  let maxTotalBytes = MAX_TOTAL_BYTES
  let count = (flag: string, value: string | undefined): number => {
    if (value === undefined) usage("Missing value for " + flag)
    try {
      return countFlag(flag, value)
    } catch (e) {
      usage(errorMessage(e))
    }
  }
  for (let i = 0; i < argv.length; i++) {
    let arg = argv[i]!
    if (arg === "--help" || arg === "-h") usage()
    else if (arg === "-o" || arg === "--output") {
      output = argv[++i]
      if (output === undefined) usage("Missing value for " + arg)
    } else if (arg === "--compress") compress = true
    else if (arg === "--no-compress") compress = false
    else if (arg === "--max-bytes") maxBytes = count(arg, argv[++i])
    else if (arg === "--max-total-bytes") maxTotalBytes = count(arg, argv[++i])
    else if (arg.startsWith("-")) usage("Unknown option " + arg)
    else if (input === undefined) input = arg
    else usage("Unexpected argument " + arg)
  }
  if (input === undefined) usage("Missing input file")
  output ??= basename(input, extname(input)) + ".sol3m"
  let dir = dirname(input)
  try {
    let converted = await convertModel(input, compress, bounds(maxBytes, maxTotalBytes, true), (uri) => join(dir, decodeURIComponent(uri)), null)
    await file(output).write(converted.encoded)
    report(output, converted)
  } catch (e) {
    throw new Error(`${input}: ${errorMessage(e)}`)
  }
}

let requestPath: string | undefined
try {
  requestPath = convertRequestPath(argv)
} catch (e) {
  usage(errorMessage(e))
}
try {
  if (requestPath !== undefined) await convertForm(requestPath)
  else await handForm()
} catch (e) {
  console.error(errorMessage(e))
  exit(1)
}
