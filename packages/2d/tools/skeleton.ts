#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

// sol tool 2d/skeleton: bake a source skeleton into the `.sol2s` file
// `loadSkeleton` reads (SkeletonData, skeleton-file.ts). The runtime reads
// no source format: the conversion runs here, once, through the build-time
// entry `@solidrt/2d/skeleton-source`.
//
//   sol tool 2d/skeleton <source> [-o <out.sol2s>] [--rate <n>] [--spread-pivots]
//                        [--max-bytes <n>] [--max-map-bytes <n>]
//
// The source is our own skeleton JSON (agents/skeletons.md: a `format`
// field; `**/*.skeleton.json` binds to this tool); an export of another
// tool (DragonBones, Spine) is not read. It names its atlas map in its
// `atlas` field (a path from the project root). The map is a frame table (`2d/atlas`'s
// output) or a packer map (TexturePacker JSON, DragonBones texture JSON,
// Starling XML), read by the one map reader `2d/atlas` reads with
// (src/atlas-map-read.ts); --spread-pivots is `2d/atlas`'s. --rate is the
// keys per second a curved or wide-turning track is resampled to.
// --max-bytes bounds the source, --max-map-bytes the map. The output
// defaults to the source's name with `.sol2s` in the current directory.
//
// The converting form, for the asset build stage (agents/tools.md in
// @solidrt/cli): `skeleton.ts --convert <request file>`, options `rate`
// (a positive number), `spreadPivots` (boolean), `maxBytes` and
// `maxMapBytes` (positive integers). Its result lists the map in `inputs`
// and nothing in `consumed`: the map and its sheet keep shipping, and a
// change to the map bakes the skeleton again.

import { readFileSync, statSync, writeFileSync } from "node:fs"
import { basename } from "node:path"
import {
  booleanOption,
  checkConvertOptions,
  checkSourceSize,
  convertRequest,
  convertRequestPath,
  countFlag,
  cut,
  errorMessage,
  finiteNumberOption,
  plural,
  positiveIntegerOption,
  show,
} from "@solidrt/core/convert"
import type { ConvertRequest, ConvertResult } from "@solidrt/core/convert"
import { MAX_MAP_BYTES, readAtlasMap } from "../src/atlas-map-read.ts"
import type { FrameTable } from "../src/frames.ts"
import { encodeSkeleton, SKELETON_VERTEX_BYTES } from "../src/skeleton-file.ts"
import { bakeSkeleton, DEFAULT_KEY_RATE, skeletonAtlasPath, skeletonSourceKind } from "../src/skeleton-source.ts"

// The largest source this tool reads, the default of --max-bytes and
// `maxBytes`: a source is outside input. A character of a few hundred
// bones and a few thousand keys is well under a mebibyte.
const MAX_SKELETON_BYTES = 16 * 1024 * 1024

// The suffix of the hand-run form's default output, and the source
// suffixes it replaces.
const OUTPUT_SUFFIX = ".sol2s"
const SOURCE_SUFFIXES = [".skeleton.json", ".json"]
// The root keys of the packer maps: a JSON map with one of them holding
// something that is not a frame entry is a packer map, not a frame table
// (a frame may be named "meta").
const PACKER_ROOT_KEYS = ["frames", "textures", "SubTexture", "meta"]

const USAGE =
  "Usage: sol tool 2d/skeleton <source> [-o <out.sol2s>] [--rate <n>] [--spread-pivots] [--max-bytes <n>] [--max-map-bytes <n>]"

type Bounds = { maxBytes: number; maxMapBytes: number; bytesOption: string; mapOption: string }

// A bounded read of a file: its stat, then the bytes read.
function readBounded(path: string, maxBytes: number, option: string, name?: string): Uint8Array {
  let stat = statSync(path, { throwIfNoEntry: false })
  checkSourceSize(stat && { isFile: stat.isFile(), size: stat.size }, maxBytes, option, name)
  let bytes = readFileSync(path)
  checkSourceSize({ isFile: true, size: bytes.length }, maxBytes, option, name)
  return bytes
}

function parseJson(bytes: Uint8Array, what: string): unknown {
  try {
    return JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes))
  } catch (error) {
    throw new Error(`${what} is not JSON: ${cut(errorMessage(error))}`)
  }
}

// Whether `v` is a finite number.
function finiteNumber(v: unknown): v is number {
  return typeof v === "number" && Number.isFinite(v)
}

// What is wrong with a frame table entry, every field the bake reads (its
// rect, its anchor, its trim), or null for a sound one.
function entryProblem(entry: unknown): string | null {
  if (typeof entry !== "object" || entry === null || Array.isArray(entry)) return "is not { x, y, w, h }"
  let e = entry as Record<string, unknown>
  if (!["x", "y", "w", "h"].every(k => finiteNumber(e[k]))) return "is not { x, y, w, h }"
  for (let k of ["anchorX", "anchorY"]) if (e[k] !== undefined && !finiteNumber(e[k])) return `has an ${k} that is not a finite number`
  if (e.trim !== undefined) {
    let t = e.trim as Record<string, unknown> | null
    if (typeof t !== "object" || t === null || !["x", "y", "w", "h"].every(k => finiteNumber(t![k]))) return "has a trim that is not { x, y, w, h }"
  }
  return null
}

// A frame table file (`2d/atlas`'s output): a JSON object of entries. One
// whose packer root key holds something that is not an entry is a packer
// map (undefined); an entry that is not sound ends in its error.
function frameTable(json: unknown): FrameTable | undefined {
  if (typeof json !== "object" || json === null || Array.isArray(json)) return undefined
  let table = json as Record<string, unknown>
  if (PACKER_ROOT_KEYS.some(k => k in table && entryProblem(table[k]) !== null)) return undefined
  for (let [name, entry] of Object.entries(table)) {
    let problem = entryProblem(entry)
    if (problem !== null) throw new Error(`The frame table's entry ${show(name)} ${problem}`)
  }
  return table as FrameTable
}

// One source to its file. Throws with the reason; the caller puts the
// source in front. Returns the map read and the report lines.
function convert(source: string, bounds: Bounds, rate: number, spreadPivots: boolean): { bytes: Uint8Array; map: string; lines: string[] } {
  let json = parseJson(readBounded(source, bounds.maxBytes, bounds.bytesOption), "The source")
  if (skeletonSourceKind(json) === null) throw new Error(`Not a skeleton of our format ("format": "solidrt-skeleton"); an export of another tool (DragonBones, Spine) is not read`)
  let map = skeletonAtlasPath(json)
  let mapBytes = readBounded(map, bounds.maxMapBytes, bounds.mapOption, cut(map))
  let frames: FrameTable
  let text = new TextDecoder().decode(mapBytes.subarray(0, 1))
  let table = text === "{" ? frameTable(parseJson(mapBytes, cut(map))) : undefined
  try {
    frames = table ?? readAtlasMap(mapBytes, { spreadPivots }).result.frames
  } catch (error) {
    throw new Error(`${cut(map)}: ${errorMessage(error)}`)
  }
  let page = basename(map).replace(/(\.frames)?\.(json|xml)$/i, "")
  let data = bakeSkeleton(json, { page, frames }, { rate })
  let vertexCount = data.vertices.length / SKELETON_VERTEX_BYTES
  let keys = data.clips.reduce((n, c) => n + c.channels.reduce((m, ch) => m + ch.times.length, 0), 0)
  let lines = [`${plural(data.bones.length, "bone")}, ${plural(data.slots.length, "slot")}, ${plural(data.skins.length, "skin")}, ${plural(data.clips.length, "clip")} of ${plural(keys, "key")}, ${vertexCount} ${vertexCount === 1 ? "vertex" : "vertices"}`]
  return { bytes: encodeSkeleton(data), map, lines }
}

function usage(error?: string): never {
  if (error) console.error(error)
  console.log(USAGE)
  process.exit(error ? 1 : 0)
}

function convertForm(requestPath: string): void {
  let request: ConvertRequest
  try {
    request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
  } catch (error) {
    console.error(`${requestPath}: ${errorMessage(error)}`)
    process.exit(1)
  }
  try {
    checkConvertOptions(request.options, ["rate", "spreadPivots", "maxBytes", "maxMapBytes"])
    let rate = finiteNumberOption(request.options, "rate", DEFAULT_KEY_RATE)
    if (!(rate > 0)) throw new Error(`Option "rate" must be a positive number of keys per second, not ${show(rate)}`)
    let spread = booleanOption(request.options, "spreadPivots", false)
    let maxBytes = positiveIntegerOption(request.options, "maxBytes", MAX_SKELETON_BYTES)
    let maxMapBytes = positiveIntegerOption(request.options, "maxMapBytes", MAX_MAP_BYTES)
    let done = convert(request.source, { maxBytes, maxMapBytes, bytesOption: "maxBytes", mapOption: "maxMapBytes" }, rate, spread)
    writeFileSync(request.output, done.bytes)
    let result: ConvertResult = { inputs: [done.map], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
    for (let line of done.lines) console.log(line)
  } catch (error) {
    console.error(errorMessage(error))
    process.exit(1)
  }
}

function handRunForm(args: string[]): void {
  let input: string | undefined
  let output: string | undefined
  let rate = DEFAULT_KEY_RATE
  let spread = false
  let maxBytes = MAX_SKELETON_BYTES
  let maxMapBytes = MAX_MAP_BYTES
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    let value = (): string => {
      let v = args[++i]
      if (v === undefined) usage("Missing value for " + arg)
      return v
    }
    try {
      if (arg === "--help" || arg === "-h") usage()
      else if (arg === "-o" || arg === "--output") output = value()
      else if (arg === "--spread-pivots") spread = true
      else if (arg === "--rate") {
        let v = value()
        // A decimal flag, read here: a shared decimal flag reader goes to
        // @solidrt/core/convert (beside countFlag) when a second tool needs one.
        rate = Number(/^\d+(\.\d+)?$/.test(v) ? v : NaN)
        if (!(rate > 0)) usage(`--rate takes a positive number in decimal digits, not ${show(v)}`)
      } else if (arg === "--max-bytes") maxBytes = countFlag(arg, value())
      else if (arg === "--max-map-bytes") maxMapBytes = countFlag(arg, value())
      else if (arg.startsWith("-")) usage("Unknown option " + arg)
      else if (input === undefined) input = arg
      else usage("Unexpected argument " + arg)
    } catch (error) {
      usage(errorMessage(error))
    }
  }
  if (input === undefined) usage("Missing source file")
  if (output === undefined) {
    let name = basename(input)
    let suffix = SOURCE_SUFFIXES.find(s => name.endsWith(s))
    output = (suffix === undefined ? name : name.slice(0, -suffix.length)) + OUTPUT_SUFFIX
  }
  try {
    let done = convert(input, { maxBytes, maxMapBytes, bytesOption: "--max-bytes", mapOption: "--max-map-bytes" }, rate, spread)
    writeFileSync(output, done.bytes)
    for (let line of done.lines) console.log(`${output}: ${line}`)
  } catch (error) {
    console.error(`${input}: ${errorMessage(error)}`)
    process.exit(1)
  }
}

let requestPath: string | undefined
try {
  requestPath = convertRequestPath(process.argv)
} catch (error) {
  usage(errorMessage(error))
}
if (requestPath !== undefined) convertForm(requestPath)
else handRunForm(process.argv.slice(2))
