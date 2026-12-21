#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

// sol tool 3d/splat: bake a captured splat cloud into a .sol3s file - the
// parse, the chunk quantization and SH packing (src/splat-data.ts) run
// once here under bun, the result written in the exact texel layout
// createSplatMesh uploads and the engine sorts, without any per-splat
// work at runtime. Put the output under assets/ so it ships with the app.
// Everything here comes from the runtime-free `@solidrt/3d/splat` entry,
// the same surface an app's own bake script uses.
//
//   sol tool 3d/splat <in.ply|in.splat|in.spz> [-o <out.sol3s>] [--sh <0..3>] [--sh-encoding <pq|u8>] [--keep-orientation] [--antialiased] [--max-bytes <n>]
//
// Inputs: a trainer's .ply, the de-facto .splat interchange, or Niantic's
// .spz (gunzipped here; version 2 or 3). A y-down capture (.ply, .splat)
// is stood up to y-up unless --keep-orientation; .spz is y-up already.
// --sh bakes that many spherical-harmonic bands beyond the base color
// (capped at the capture's; default 0). --sh-encoding picks how they are
// stored: "pq" (default) clusters them into k-means palettes per band and
// per luma or chroma plane (2/4/8 bytes per splat plus a 32 KB palette;
// a minute or two of clustering at a million splats), "u8" keeps a byte
// per coefficient (16/32/48 bytes per splat; exact for an spz). --antialiased marks a capture trained with the
// antialiasing compensation (Mip-Splatting, nerfstudio's antialiased
// mode), which the renderer then applies. The bake is lossy (positions
// and scales quantized against chunks of up to 256 splats, split finer
// where a box would move a splat visibly, SH to bytes or codes) and
// prints what it lost: the chunk count and the smallest chunk, the chunk
// position step against each splat's largest axis (median, 99th
// percentile, the share above a tenth), the SH coefficients clamped, and
// under pq the palette error per subspace.
//
// A .spz inflates to at most --max-bytes (default MAX_INFLATED_BYTES): the
// gzip header is outside input, and a small file can claim gigabytes.
//
// The asset stage runs it as `--convert <request file>` (splat.tool.json:
// every .ply, .splat and .spz under assets/), with the options `sh`,
// `shEncoding`, `keepOrientation`, `antialiased` and `maxBytes` in place of
// the flags.

import { readFileSync, writeFileSync } from "node:fs"
import { gunzipSync } from "node:zlib"
import { basename, extname } from "node:path"
import { checkConvertOptions, convertRequest, convertRequestPath } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { encodeSplat, parseSplat, SPLAT_SH_SUBSPACES, SPLAT_STEP_VISIBLE } from "../src/splat-data.ts"
import type { SplatShEncoding } from "../src/splat-data.ts"

// The most bytes a .spz inflates to: a ten-million-splat capture with all
// three SH bands is under it.
const MAX_INFLATED_BYTES = 1024 * 1024 * 1024

// The options of the converting form.
const CONVERT_OPTIONS = ["sh", "shEncoding", "keepOrientation", "antialiased", "maxBytes"]

type BakeOptions = { keepOrientation: boolean; antialiased: boolean; shDegree: number; shEncoding: SplatShEncoding; maxBytes: number }

function usage(error?: string): never {
  if (error) console.error(error)
  console.log("Usage: sol tool 3d/splat <in.ply|in.splat|in.spz> [-o <out.sol3s>] [--sh <0..3>] [--sh-encoding <pq|u8>] [--keep-orientation] [--antialiased] [--max-bytes <n>]")
  process.exit(error ? 1 : 0)
}

// The checks of the values both forms take; a message for a wrong one.
function shDegreeOf(value: unknown): number {
  let degree = Number(value)
  if (!(Number.isInteger(degree) && degree >= 0 && degree <= 3)) throw new RangeError(`sh takes a degree 0..3, got ${String(value)}`)
  return degree
}
function shEncodingOf(value: unknown): SplatShEncoding {
  if (value !== "pq" && value !== "u8") throw new RangeError(`sh encoding takes pq or u8, got ${String(value)}`)
  return value
}
function maxBytesOf(value: unknown): number {
  let bytes = Number(value)
  if (!(Number.isInteger(bytes) && bytes > 0)) throw new RangeError(`max bytes takes a positive whole number, got ${String(value)}`)
  return bytes
}

// The one conversion both forms run. `shown` is the file the report names:
// the output a hand run wrote, or the source a conversion took (its output
// is a work file of the stage, which means nothing to a reader).
function bake(input: string, output: string, options: BakeOptions, shown = output) {
  let bytes = new Uint8Array(readFileSync(input))
  // .spz is gzip-compressed; the parser takes the inflated bytes.
  if (bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b) {
    try {
      bytes = new Uint8Array(gunzipSync(bytes, { maxOutputLength: options.maxBytes }))
    } catch (e) {
      throw new Error(`${input} does not inflate within ${options.maxBytes} bytes (${e instanceof Error ? e.message : String(e)})`)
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
    `${shown}: ${data.count} splats, bounds ${extent(0)} x ${extent(1)} x ${extent(2)}, SH degree ${data.shDegree}` +
      `${data.shDegree > 0 ? " as " + data.shEncoding : ""}${data.antialiased ? ", antialiased" : ""}, ${(encoded.byteLength / (1024 * 1024)).toFixed(1)} MiB (baked in ${parsed.toFixed(0)} ms)`,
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

function fail(error: unknown): never {
  console.error(error instanceof Error ? error.message : String(error))
  process.exit(1)
}

let requestPath = convertRequestPath(process.argv)
if (requestPath !== undefined) {
  try {
    let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
    let o = request.options
    checkConvertOptions(o, CONVERT_OPTIONS)
    for (let flag of ["keepOrientation", "antialiased"]) {
      if (o[flag] !== undefined && typeof o[flag] !== "boolean") throw new TypeError(`Option "${flag}" must be true or false`)
    }
    // `source` is a path from the project root: the cwd is the project.
    bake(request.source, request.output, {
      keepOrientation: o.keepOrientation === true,
      antialiased: o.antialiased === true,
      shDegree: o.sh === undefined ? 0 : shDegreeOf(o.sh),
      shEncoding: o.shEncoding === undefined ? "pq" : shEncodingOf(o.shEncoding),
      maxBytes: o.maxBytes === undefined ? MAX_INFLATED_BYTES : maxBytesOf(o.maxBytes),
    }, request.source)
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    fail(error)
  }
} else {
  let input: string | undefined
  let output: string | undefined
  let options: BakeOptions = { keepOrientation: false, antialiased: false, shDegree: 0, shEncoding: "pq", maxBytes: MAX_INFLATED_BYTES }
  let args = process.argv.slice(2)
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    let value = () => {
      let v = args[++i]
      if (v === undefined) usage("Missing value for " + arg)
      return v
    }
    try {
      if (arg === "--help" || arg === "-h") usage()
      else if (arg === "-o" || arg === "--output") output = value()
      else if (arg === "--sh") options.shDegree = shDegreeOf(value())
      else if (arg === "--sh-encoding") options.shEncoding = shEncodingOf(value())
      else if (arg === "--max-bytes") options.maxBytes = maxBytesOf(value())
      else if (arg === "--keep-orientation") options.keepOrientation = true
      else if (arg === "--antialiased") options.antialiased = true
      else if (arg.startsWith("-")) usage("Unknown option " + arg)
      else if (input === undefined) input = arg
      else usage("Unexpected argument " + arg)
    } catch (error) {
      usage(error instanceof Error ? error.message : String(error))
    }
  }
  if (input === undefined) usage("Missing input file")
  try {
    bake(input, output ?? basename(input, extname(input)) + ".sol3s", options)
  } catch (error) {
    fail(error)
  }
}
