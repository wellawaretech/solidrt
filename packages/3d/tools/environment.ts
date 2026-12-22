#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

// sol tool 3d/environment: convert a Radiance .hdr panorama into a .sol3e
// environment file - the six cube faces and their GGX-prefiltered mip
// chain in linear float, the exact chain loadEnvironment uploads as an
// explicit rgba16f cube (no runtime conversion, no generated mipmaps, no
// half-float render support needed). Unity convolves its reflection
// probes at import the same way; Three (PMREMGenerator) and Godot do it
// at runtime every time the sky changes. Put the output under assets/ so
// it ships with the app. Everything here comes from the runtime-free
// `@solidrt/3d/environment` entry, the same surface an app's own
// conversion script uses.
//
//   sol tool 3d/environment <in.hdr> [-o <out.sol3e>] [--size <edge>] [--max-bytes <n>] [--max-pixels <n>]
//
// --size is the cube's face edge: 128 (default) is Unity's probe default
// and enough for every surface short of a mirror; 256 (Godot's radiance
// default, Three's PMREM cap) for a mirror-finish showpiece, at four
// times the bytes (a float32 file is 21 KiB per 1k texels: 2 MiB at 128).
//
// The source is outside input: it is read when it is a regular file of at
// most --max-bytes (default MAX_SOURCE_BYTES), and decoded when its header
// claims at most --max-pixels pixels (default HDR_MAX_PIXELS, a 16K
// panorama), checked before they are allocated.
//
// The asset stage runs it as `--convert <request file>`
// (environment.tool.json: every .hdr under assets/), with the options
// `size`, `maxBytes` and `maxPixels` in place of the flags.

import { readFileSync, statSync, writeFileSync } from "node:fs"
import { basename, extname } from "node:path"
import { checkConvertOptions, choiceOption, convertRequest, convertRequestPath, positiveIntegerOption, show } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { decodeHdr, encodeEnvironment, HDR_MAX_PIXELS, panoramaToCube, prefilterCube } from "../src/environment-data.ts"

// The face edge default and the edges allowed: the powers of two from 16
// to 1024.
const DEFAULT_SIZE = 128
const SIZES = [16, 32, 64, 128, 256, 512, 1024] as const

// The largest source this tool reads, the default of --max-bytes and
// `maxBytes`: a 16K panorama in flat scanlines is 512 MiB.
const MAX_SOURCE_BYTES = 1024 * 1024 * 1024

// The options of the converting form.
const CONVERT_OPTIONS = ["size", "maxBytes", "maxPixels"]

// A count a developer writes on the command line: decimal digits only; no
// sign, spacing, exponent or `0x`.
const DIGITS = /^[0-9]+$/

const USAGE = "Usage: sol tool 3d/environment <in.hdr> [-o <out.sol3e>] [--size <edge>] [--max-bytes <n>] [--max-pixels <n>]"

type ConvertOptions = { size: number; maxBytes: number; maxPixels: number }

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function usage(error?: string): never {
  if (error) console.error(error)
  console.log(USAGE)
  process.exit(error ? 1 : 0)
}

// A whole number of a flag, in decimal digits, of at least 1; a message
// that names the flag for anything else.
function flagInteger(flag: string, value: string): number {
  let n = DIGITS.test(value) ? Number(value) : Number.NaN
  if (!(Number.isSafeInteger(n) && n >= 1)) usage(`${flag} takes a positive whole number in decimal digits, got ${show(value)}`)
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
function convertEnvironment(input: string, output: string, options: ConvertOptions, shown: string | null) {
  let { size } = options
  let started = performance.now()
  let panorama = decodeHdr(readSource(input, options.maxBytes), { maxPixels: options.maxPixels })
  let decoded = performance.now()
  let levels = prefilterCube(panoramaToCube(panorama, size), size)
  let convolved = performance.now()
  let encoded = encodeEnvironment(levels, size)
  writeFileSync(output, encoded)

  console.log(
    `${shown === null ? "" : `${shown}: `}${size} cube, ${levels.length} levels, ${(encoded.byteLength / 1024).toFixed(0)} KiB ` +
      `(${panorama.width}x${panorama.height} panorama decoded in ${(decoded - started).toFixed(0)} ms, convolved in ${(convolved - decoded).toFixed(0)} ms)`,
  )
}

// The converting form: one sentence on failure, which the asset stage
// puts the source's path in front of.
function convertForm(requestPath: string) {
  try {
    let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
    let o = request.options
    checkConvertOptions(o, CONVERT_OPTIONS)
    let options: ConvertOptions = {
      size: choiceOption(o, "size", SIZES, DEFAULT_SIZE),
      maxBytes: positiveIntegerOption(o, "maxBytes", MAX_SOURCE_BYTES),
      maxPixels: positiveIntegerOption(o, "maxPixels", HDR_MAX_PIXELS),
    }
    // `source` is a path from the project root: the cwd is the project.
    convertEnvironment(request.source, request.output, options, null)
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
  let options: ConvertOptions = { size: DEFAULT_SIZE, maxBytes: MAX_SOURCE_BYTES, maxPixels: HDR_MAX_PIXELS }
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    let value = () => {
      let v = args[++i]
      if (v === undefined) usage("Missing value for " + arg)
      return v
    }
    if (arg === "--help" || arg === "-h") usage()
    else if (arg === "-o" || arg === "--output") output = value()
    else if (arg === "--size") {
      let size = flagInteger(arg, value())
      if (!(SIZES as readonly number[]).includes(size)) usage(`--size must be a power of two from ${SIZES[0]} to ${SIZES.at(-1)}, got ${size}`)
      options.size = size
    } else if (arg === "--max-bytes") options.maxBytes = flagInteger(arg, value())
    else if (arg === "--max-pixels") options.maxPixels = flagInteger(arg, value())
    else if (arg.startsWith("-")) usage("Unknown option " + arg)
    else if (input === undefined) input = arg
    else usage("Unexpected argument " + arg)
  }
  if (input === undefined) usage("Missing input file")
  let out = output ?? basename(input, extname(input)) + ".sol3e"
  try {
    convertEnvironment(input, out, options, out)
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
