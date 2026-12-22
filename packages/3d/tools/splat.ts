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
  choiceOption,
  convertRequest,
  convertRequestPath,
  positiveIntegerOption,
  show,
} from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { encodeSplat, parseSplat, SPLAT_SH_SUBSPACES, SPLAT_STEP_VISIBLE } from "../src/splat-data.ts"
import type { SplatShEncoding } from "../src/splat-data.ts"

// The largest source this tool reads, the default of --max-bytes and
// `maxBytes`: a ten-million-splat .ply with all three SH bands (248 bytes
// a splat) is 2.5 GB.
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

// A count a developer writes on the command line: decimal digits only; no
// sign, spacing, exponent or `0x`.
const DIGITS = /^[0-9]+$/

const USAGE =
  "Usage: sol tool 3d/splat <in.ply|in.splat|in.spz> [-o <out.sol3s>] [--sh <0..3>] [--sh-encoding <pq|u8>] [--keep-orientation] [--antialiased] [--max-bytes <n>] [--max-inflated-bytes <n>]"

type ConvertOptions = {
  keepOrientation: boolean
  antialiased: boolean
  shDegree: number
  shEncoding: SplatShEncoding
  maxBytes: number
  maxInflatedBytes: number
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function usage(error?: string): never {
  if (error) console.error(error)
  console.log(USAGE)
  process.exit(error ? 1 : 0)
}

// A whole number of a flag, in decimal digits, from `min`; a message that
// names the flag for anything else.
function flagInteger(flag: string, value: string, min: number): number {
  let n = DIGITS.test(value) ? Number(value) : Number.NaN
  if (!(Number.isSafeInteger(n) && n >= min)) usage(`${flag} takes a whole number of at least ${min} in decimal digits, got ${show(value)}`)
  return n
}

// The source's bytes: a regular file of at most `maxBytes`, its size
// checked before the read and again after it (the file can grow between).
function readSource(path: string, maxBytes: number): Uint8Array {
  let stat = statSync(path)
  // A directory, a device or a pipe: its size says nothing, and a read can
  // block or fail.
  if (!stat.isFile()) throw new Error("The source is not a regular file")
  if (stat.size > maxBytes) throw new RangeError(`The source is ${stat.size} bytes, over the limit of ${maxBytes}`)
  let bytes = new Uint8Array(readFileSync(path))
  if (bytes.length > maxBytes) throw new RangeError(`The source is ${bytes.length} bytes, over the limit of ${maxBytes}`)
  return bytes
}

// The one conversion both forms run. `shown` is the name the report puts
// in front: the output a hand run wrote, or nothing in a conversion, whose
// lines the asset stage puts the source's path in front of.
function convertSplat(input: string, output: string, options: ConvertOptions, shown: string | null) {
  let bytes = readSource(input, options.maxBytes)
  // .spz is gzip-compressed; the parser takes the inflated bytes.
  if (bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b) {
    try {
      bytes = new Uint8Array(gunzipSync(bytes, { maxOutputLength: options.maxInflatedBytes }))
    } catch (e) {
      throw new Error(`The source does not inflate within ${options.maxInflatedBytes} bytes (${message(e)})`)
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
// puts the source's path in front of.
function convertForm(requestPath: string) {
  try {
    let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
    let o = request.options
    checkConvertOptions(o, CONVERT_OPTIONS)
    let options: ConvertOptions = {
      keepOrientation: booleanOption(o, "keepOrientation", false),
      antialiased: booleanOption(o, "antialiased", false),
      shDegree: choiceOption(o, "sh", SH_DEGREES, 0),
      shEncoding: choiceOption(o, "shEncoding", SH_ENCODINGS, "pq"),
      maxBytes: positiveIntegerOption(o, "maxBytes", MAX_SOURCE_BYTES),
      maxInflatedBytes: positiveIntegerOption(o, "maxInflatedBytes", MAX_INFLATED_BYTES),
    }
    // `source` is a path from the project root: the cwd is the project.
    convertSplat(request.source, request.output, options, null)
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    console.error(message(error))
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
      let degree = flagInteger(arg, value(), 0)
      if (!(SH_DEGREES as readonly number[]).includes(degree)) usage(`--sh takes a degree 0..3, got ${degree}`)
      options.shDegree = degree
    } else if (arg === "--sh-encoding") {
      let encoding = value()
      if (encoding !== "pq" && encoding !== "u8") usage(`--sh-encoding takes pq or u8, got ${show(encoding)}`)
      options.shEncoding = encoding
    } else if (arg === "--max-bytes") options.maxBytes = flagInteger(arg, value(), 1)
    else if (arg === "--max-inflated-bytes") options.maxInflatedBytes = flagInteger(arg, value(), 1)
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
    console.error(`${input}: ${message(error)}`)
    process.exit(1)
  }
}

let requestPath: string | undefined
try {
  requestPath = convertRequestPath(process.argv)
} catch (error) {
  usage(message(error))
}
if (requestPath !== undefined) convertForm(requestPath)
else handRunForm(process.argv.slice(2))
