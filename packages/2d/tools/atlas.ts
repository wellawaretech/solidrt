#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

// sol tool 2d/atlas: convert a sheet packer's map into the frame table
// `namedFrames(atlas, table)` takes (FrameTable), as a JSON file for the
// app's assets. The runtime reads no packer format: the conversion runs
// here, once, through the build-time entry `@solidrt/2d/atlas-map`.
//
//   sol tool 2d/atlas <map> [-o <out.frames.json>] [--spread-pivots] [--max-bytes <n>]
//
// The map is a TexturePacker JSON map (hash or array form, or the one
// sheet of the Phaser 3 form; an Aseprite export is the same), a
// DragonBones texture atlas JSON map or a Starling/Sparrow XML map, read
// by the one map reader 2d/skeleton reads its maps with too
// (src/atlas-map-read.ts). The text is
// UTF-8 or UTF-16 by its byte order mark; an XML map without one is read in
// the encoding its declaration names: UTF-8 (US-ASCII), UTF-16 or
// ISO-8859-1. The output defaults to the map's name with `.frames.json` in
// the current directory. --spread-pivots copies the pivot of a numbered
// run's first frame to the run's other frames (Starling's rule for Adobe
// Animate exports; XML maps only). --max-bytes bounds the map's size.
//
// The converting form, for the asset build stage (agents/tools.md in
// @solidrt/cli): `atlas.ts --convert <request file>`, options `spreadPivots`
// (boolean) and `maxBytes` (a positive integer); it reads no file besides
// the source.

import { readFileSync, statSync, writeFileSync } from "node:fs"
import { basename, extname } from "node:path"
import {
  booleanOption,
  checkConvertOptions,
  checkSourceSize,
  convertRequest,
  convertRequestPath,
  countFlag,
  errorMessage,
  plural,
  positiveIntegerOption,
} from "@solidrt/core/convert"
import type { ConvertRequest, ConvertResult } from "@solidrt/core/convert"
import type { AtlasMapResult } from "../src/atlas-map.ts"
import { MAX_MAP_BYTES, readAtlasMap } from "../src/atlas-map-read.ts"

// The suffix of the hand-run form's default output.
const OUTPUT_SUFFIX = ".frames.json"

const USAGE =
  "Usage: sol tool 2d/atlas <map> [-o <out.frames.json>] [--spread-pivots] [--max-bytes <n>]"

// `json`: the map was JSON, where --spread-pivots has nothing to do.
type Converted = { table: string; result: AtlasMapResult; json: boolean }

// One map to its table, as the file's text: one frame per line, in the
// map's order, with a final newline. Throws with the reason; the caller
// puts the file in front. `bound` is the size bound and how the running
// form spells it.
function convertMap(
  path: string,
  bound: { maxBytes: number; option: string },
  spreadPivots: boolean,
): Converted {
  let stat = statSync(path, { throwIfNoEntry: false })
  checkSourceSize(
    stat && { isFile: stat.isFile(), size: stat.size },
    bound.maxBytes,
    bound.option,
    "The map",
  )
  let bytes = readFileSync(path)
  // The file can grow between the two calls.
  checkSourceSize({ isFile: true, size: bytes.length }, bound.maxBytes, bound.option, "The map")
  let { result, form } = readAtlasMap(bytes, { spreadPivots })
  let lines = Object.entries(result.frames).map(
    ([name, entry]) => `  ${JSON.stringify(name)}: ${JSON.stringify(entry)}`,
  )
  // Never empty: both mapping functions throw on a map with no frames.
  let table = `{\n${lines.join(",\n")}\n}\n`
  return { table, result, json: form !== "starling" }
}

// What the tool prints on success: the counts, what the table has no
// place for, a hint when the run rule would add pivots, and a note when it
// was asked for on a JSON map, where it does nothing. `name` is what the
// first line puts in front: the output a hand run wrote, or nothing in a
// conversion, whose lines the asset stage puts the source's path in front
// of. `knob` is how the running form spells that option.
function report(
  name: string | null,
  converted: Converted,
  spreadPivots: boolean,
  knob: string,
): string[] {
  let result = converted.result
  let count = Object.keys(result.frames).length
  let lines = [
    `${name === null ? "" : `${name}: `}${plural(count, "frame")}, ${result.trimmed} trimmed, ${result.anchors} with an anchor`,
  ]
  if (result.dropped.length > 0) lines.push(`  Not in the record: ${result.dropped.join(", ")}`)
  if (spreadPivots && converted.json)
    lines.push(`  Not applied: ${knob} is for Starling XML maps only`)
  if (result.spreadable > 0) {
    lines.push(
      `  ${plural(result.spreadable, "frame")} of a numbered run state no pivot where the run's first frame does (an Adobe Animate export); ${knob} copies it`,
    )
  }
  return lines
}

function usage(error?: string): never {
  if (error) console.error(error)
  console.log(USAGE)
  process.exit(error ? 1 : 0)
}

// The converting form: one sentence on failure, which the asset stage
// puts the source's path in front of; a request file that is not one is
// named in front, as the other file it is.
function convertForm(requestPath: string): void {
  let request: ConvertRequest
  try {
    request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
  } catch (error) {
    console.error(`${requestPath}: ${errorMessage(error)}`)
    process.exit(1)
  }
  try {
    checkConvertOptions(request.options, ["spreadPivots", "maxBytes"])
    let spread = booleanOption(request.options, "spreadPivots", false)
    let maxBytes = positiveIntegerOption(request.options, "maxBytes", MAX_MAP_BYTES)
    // `source` is a path from the project root: the cwd is the project.
    let converted = convertMap(request.source, { maxBytes, option: "maxBytes" }, spread)
    writeFileSync(request.output, converted.table)
    let done: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(done))
    for (let line of report(null, converted, spread, `the option "spreadPivots"`))
      console.log(line)
  } catch (error) {
    console.error(errorMessage(error))
    process.exit(1)
  }
}

function handRunForm(args: string[]): void {
  let input: string | undefined
  let output: string | undefined
  let spread = false
  let maxBytes = MAX_MAP_BYTES
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    if (arg === "--help" || arg === "-h") usage()
    else if (arg === "-o" || arg === "--output") {
      output = args[++i]
      if (output === undefined) usage("Missing value for " + arg)
    } else if (arg === "--spread-pivots") spread = true
    else if (arg === "--max-bytes") {
      let value = args[++i]
      if (value === undefined) usage("Missing value for " + arg)
      try {
        maxBytes = countFlag(arg, value)
      } catch (error) {
        usage(errorMessage(error))
      }
    } else if (arg.startsWith("-")) usage("Unknown option " + arg)
    else if (input === undefined) input = arg
    else usage("Unexpected argument " + arg)
  }
  if (input === undefined) usage("Missing map file")
  if (output === undefined) output = basename(input, extname(input)) + OUTPUT_SUFFIX
  try {
    let converted = convertMap(input, { maxBytes, option: "--max-bytes" }, spread)
    writeFileSync(output, converted.table)
    for (let line of report(output, converted, spread, "--spread-pivots")) console.log(line)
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
