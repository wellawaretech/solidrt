#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

// sol tool 3d/splat: convert a captured splat cloud into a .sol3s file -
// the parse, the chunk quantization and SH packing (src/splat-data.ts) run
// once here under bun, the result written in the exact texel layout
// createSplatMesh uploads and the engine sorts, without any per-splat
// work at runtime. Put the output under assets/ so it ships with the app.
// Everything here comes from the runtime-free `@solidrt/3d/splat` entry,
// the same surface an app's own conversion script uses.
//
//   sol tool 3d/splat <in.ply|in.splat|in.spz> [-o <out.sol3s>] [--sh <0..3>] [--sh-encoding <pq|u8>] [--keep-orientation] [--antialiased] [--max-bytes <n>] [--max-inflated-bytes <n>]
//
// Inputs: a trainer's .ply, the de-facto .splat interchange, or Niantic's
// .spz (gunzipped here; version 2 or 3). A y-down capture (.ply, .splat)
// is stood up to y-up unless --keep-orientation; .spz is y-up already.
// --sh keeps that many spherical-harmonic bands beyond the base color
// (capped at the capture's; default 0). --sh-encoding picks how they are
// stored: "pq" (default) clusters them into k-means palettes per band and
// per luma or chroma plane (2/4/8 bytes per splat plus a 32 KB palette;
// a minute or two of clustering at a million splats), "u8" keeps a byte
// per coefficient (16/32/48 bytes per splat; exact for an spz).
// --antialiased marks a capture trained with the antialiasing compensation
// (Mip-Splatting, nerfstudio's antialiased mode), which the renderer then
// applies. The conversion is lossy (positions and scales quantized against
// chunks of up to 256 splats, split finer where a box would move a splat
// visibly, SH to bytes or codes) and prints what it lost: the chunk count
// and the smallest chunk, the chunk position step against each splat's
// largest axis (median, 99th percentile, the share above a tenth), the SH
// coefficients clamped, and under pq the palette error per subspace.
//
// The source is outside input: it is read when it is a regular file of at
// most --max-bytes (default MAX_SOURCE_BYTES), and a .spz inflates to at
// most --max-inflated-bytes (default MAX_INFLATED_BYTES): its gzip stream
// is outside input too, and a small file can claim gigabytes.
//
// The asset stage runs it as `--convert <request file>` (splat.tool.json:
// every .ply, .splat and .spz under assets/), with the options `sh`,
// `shEncoding`, `keepOrientation`, `antialiased`, `maxBytes` and
// `maxInflatedBytes` in place of the flags.

import { readFileSync, statSync, writeFileSync } from "node:fs"
import { gunzipSync } from "node:zlib"
import { basename, extname } from "node:path"
import {
  booleanOption,
  checkConvertOptions,
  checkSourceSize,
  choiceOption,
  convertRequest,
  convertRequestPath,
  countFlag,
  errorMessage,
  positiveIntegerOption,
  show,
} from "@solidrt/core/convert"
import type { ConvertRequest, ConvertResult } from "@solidrt/core/convert"
import { encodeSplat, parseSplat, SPLAT_SH_SUBSPACES, SPLAT_STEP_VISIBLE } from "../src/splat-data.ts"
import type { SplatShEncoding } from "../src/splat-data.ts"

// The largest source this tool reads, the default of --max-bytes and
// `maxBytes`: a ten-million-splat .ply with all three SH bands (248 bytes
// a splat) is 2.5 GB. Bun reads a file this large in one readFileSync
// (bun 1.4.5 read a 3 GB file whole), and the tool holds it once: the
// buffer as read, not a copy.
const MAX_SOURCE_BYTES = 3 * 1024 * 1024 * 1024

// The most bytes a .spz inflates to, the default of --max-inflated-bytes
// and `maxInflatedBytes`: a ten-million-splat capture with all three SH
// bands is under it.
const MAX_INFLATED_BYTES = 1024 * 1024 * 1024

// The SH degrees and encodings both forms take.
const SH_DEGREES = [0, 1, 2, 3] as const
const SH_ENCODINGS = ["pq", "u8"] as const

// The options of the converting form.
const CONVERT_OPTIONS = ["sh", "shEncoding", "keepOrientation", "antialiased", "maxBytes", "maxInflatedBytes"]

const USAGE =
  "Usage: sol tool 3d/splat <in.ply|in.splat|in.spz> [-o <out.sol3s>] [--sh <0..3>] [--sh-encoding <pq|u8>] [--keep-orientation] [--antialiased] [--max-bytes <n>] [--max-inflated-bytes <n>]"

type ConvertOptions = {
  keepOrientation: boolean
  antialiased: boolean
  shDegree: number
  shEncoding: SplatShEncoding
  maxBytes: number
  maxInflatedBytes: number
  // The two bounds as the running form spells them, for the messages.
  maxBytesOption: string
  maxInflatedBytesOption: string
}

function usage(error?: string): never {
  if (error) console.error(error)
  console.log(USAGE)
  process.exit(error ? 1 : 0)
}

// A count flag's value; the message and the usage for anything else.
function flagCount(flag: string, value: string): number {
  try {
    return countFlag(flag, value)
  } catch (error) {
    usage(errorMessage(error))
  }
}

// The source's bytes, as read (no copy: a source can be gigabytes): a
// regular file of at most `maxBytes`, its size checked before the read and
// again after it (the file can grow between).
function readSource(path: string, maxBytes: number, option: string): Uint8Array {
  let stat = statSync(path, { throwIfNoEntry: false })
  checkSourceSize(stat && { isFile: stat.isFile(), size: stat.size }, maxBytes, option)
  let bytes = readFileSync(path)
  checkSourceSize({ isFile: true, size: bytes.length }, maxBytes, option)
  return bytes
}

// The one conversion both forms run. `shown` is the name the report puts
// in front: the output a hand run wrote, or nothing in a conversion, whose
// lines the asset stage puts the source's path in front of.
function convertSplat(input: string, output: string, options: ConvertOptions, shown: string | null) {
  let bytes = readSource(input, options.maxBytes, options.maxBytesOption)
  // .spz is gzip-compressed; the parser takes the inflated bytes, as
  // inflated (no copy).
  if (bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b) {
    try {
      bytes = gunzipSync(bytes, { maxOutputLength: options.maxInflatedBytes })
    } catch (e) {
      throw new Error(`The source does not inflate within ${options.maxInflatedBytes} bytes (${options.maxInflatedBytesOption}): ${errorMessage(e)}`)
    }
  }
  let { keepOrientation, shDegree, shEncoding, antialiased } = options
  let started = performance.now()
  let data = parseSplat(bytes, { keepOrientation, shDegree, shEncoding, antialiased })
  let parsed = performance.now() - started
  let encoded = encodeSplat(data)
  writeFileSync(output, encoded)

  let b = data.bounds
  let extent = (i: number) => (b[i + 3]! - b[i]!).toFixed(1)
  let report = data.report!
  console.log(
    `${shown === null ? "" : `${shown}: `}${data.count} splats, bounds ${extent(0)} x ${extent(1)} x ${extent(2)}, SH degree ${data.shDegree}` +
      `${data.shDegree > 0 ? " as " + data.shEncoding : ""}${data.antialiased ? ", antialiased" : ""}, ${(encoded.byteLength / (1024 * 1024)).toFixed(1)} MiB (converted in ${parsed.toFixed(0)} ms)`,
  )
  let pct = (v: number) => (v * 100).toFixed(2) + "%"
  console.log(
    `  ${report.chunks} chunks (the smallest ${report.runMin} splats${report.capped ? "; the chunk limit stopped the precision splits" : ""}); ` +
      `position step over the splat's largest axis: median ${pct(report.positionStep.median)}, ` +
      `99th percentile ${pct(report.positionStep.p99)}, ${pct(report.positionStep.visibleShare)} of splats above ${pct(SPLAT_STEP_VISIBLE)}; ` +
      `${report.shClamped} SH coefficients clamped`,
  )
  if (report.shPalette !== undefined) {
    let steps = (v: number) => v.toFixed(2)
    console.log(
      `  SH palette error per subspace (${SPLAT_SH_SUBSPACES.slice(0, report.shPalette.rms.length).map(s => `${s.plane} ${s.first}-${s.first + s.count - 1}`).join(", ")}), in byte steps: ` +
        `rms per coefficient ${report.shPalette.rms.map(steps).join(" / ")}; 99% of splats within ${report.shPalette.p99.map(steps).join(" / ")}; ${report.shPalette.clamped} chroma differences clamped`,
    )
  }
}

// The converting form: one sentence on failure, which the asset stage
// puts the source's path in front of; a request file that is not one is
// named in front, as the other file it is.
function convertForm(requestPath: string) {
  let request: ConvertRequest
  try {
    request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
  } catch (error) {
    console.error(`${requestPath}: ${errorMessage(error)}`)
    process.exit(1)
  }
  try {
    let o = request.options
    checkConvertOptions(o, CONVERT_OPTIONS)
    let options: ConvertOptions = {
      keepOrientation: booleanOption(o, "keepOrientation", false),
      antialiased: booleanOption(o, "antialiased", false),
      shDegree: choiceOption(o, "sh", SH_DEGREES, 0),
      shEncoding: choiceOption(o, "shEncoding", SH_ENCODINGS, "pq"),
      maxBytes: positiveIntegerOption(o, "maxBytes", MAX_SOURCE_BYTES),
      maxInflatedBytes: positiveIntegerOption(o, "maxInflatedBytes", MAX_INFLATED_BYTES),
      maxBytesOption: "maxBytes",
      maxInflatedBytesOption: "maxInflatedBytes",
    }
    // `source` is a path from the project root: the cwd is the project.
    convertSplat(request.source, request.output, options, null)
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    console.error(errorMessage(error))
    process.exit(1)
  }
}

// The hand-run form: its own flags; a failure names the input in front.
function handRunForm(args: string[]) {
  let input: string | undefined
  let output: string | undefined
  let options: ConvertOptions = {
    keepOrientation: false,
    antialiased: false,
    shDegree: 0,
    shEncoding: "pq",
    maxBytes: MAX_SOURCE_BYTES,
    maxInflatedBytes: MAX_INFLATED_BYTES,
    maxBytesOption: "--max-bytes",
    maxInflatedBytesOption: "--max-inflated-bytes",
  }
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    let value = () => {
      let v = args[++i]
      if (v === undefined) usage("Missing value for " + arg)
      return v
    }
    if (arg === "--help" || arg === "-h") usage()
    else if (arg === "-o" || arg === "--output") output = value()
    else if (arg === "--sh") {
      // A degree is one digit: a choice, as the option "sh" is.
      let given = value()
      let degree = SH_DEGREES.find((d) => String(d) === given)
      if (degree === undefined) usage(`--sh takes a degree 0, 1, 2 or 3, not ${show(given)}`)
      options.shDegree = degree
    } else if (arg === "--sh-encoding") {
      let encoding = value()
      if (encoding !== "pq" && encoding !== "u8") usage(`--sh-encoding takes pq or u8, not ${show(encoding)}`)
      options.shEncoding = encoding
    } else if (arg === "--max-bytes") options.maxBytes = flagCount(arg, value())
    else if (arg === "--max-inflated-bytes") options.maxInflatedBytes = flagCount(arg, value())
    else if (arg === "--keep-orientation") options.keepOrientation = true
    else if (arg === "--antialiased") options.antialiased = true
    else if (arg.startsWith("-")) usage("Unknown option " + arg)
    else if (input === undefined) input = arg
    else usage("Unexpected argument " + arg)
  }
  if (input === undefined) usage("Missing input file")
  let out = output ?? basename(input, extname(input)) + ".sol3s"
  try {
    convertSplat(input, out, options, out)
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
