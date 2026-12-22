#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

// sol tool 3d/environment: bake a Radiance .hdr panorama into a .sol3e
// environment file - the six cube faces and their GGX-prefiltered mip
// chain in linear float, the exact chain loadEnvironment uploads as an
// explicit rgba16f cube (no runtime conversion, no generated mipmaps, no
// half-float render support needed). Unity convolves its reflection
// probes at import the same way; Three (PMREMGenerator) and Godot do it
// at runtime every time the sky changes. Put the output under assets/ so
// it ships with the app.
//
//   sol tool 3d/environment <in.hdr> [-o <out.sol3e>] [--size <edge>]
//
// --size is the cube's face edge: 128 (default) is Unity's probe default
// and enough for every surface short of a mirror; 256 (Godot's radiance
// default, Three's PMREM cap) for a mirror-finish showpiece, at four
// times the bytes (a float32 file is 21 KiB per 1k texels: 2 MiB at 128).
//
// The asset stage runs it as `--convert <request file>`
// (environment.tool.json: every .hdr under assets/), with the option
// `size` in place of the flag.

import { readFileSync, writeFileSync } from "node:fs"
import { basename, extname } from "node:path"
import { checkConvertOptions, convertRequest, convertRequestPath } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { decodeHdr, panoramaToCube, prefilterCube } from "../src/environment-bake.ts"
import { encodeEnvironment } from "../src/environment-file.ts"

// The face edge default and its allowed range (powers of two).
const DEFAULT_SIZE = 128
const MIN_SIZE = 16
const MAX_SIZE = 1024

// The options of the converting form.
const CONVERT_OPTIONS = ["size"]

function usage(error?: string): never {
  if (error) console.error(error)
  console.log("Usage: sol tool 3d/environment <in.hdr> [-o <out.sol3e>] [--size <edge>]")
  process.exit(error ? 1 : 0)
}

// The face edge from either form, or a message for a wrong one.
function sizeOf(value: unknown): number {
  let size = Number(value)
  if (!Number.isInteger(size) || size < MIN_SIZE || size > MAX_SIZE || (size & (size - 1)) !== 0) {
    throw new RangeError("size must be a power of two from " + MIN_SIZE + " to " + MAX_SIZE + ", got " + String(value))
  }
  return size
}

// The one conversion both forms run. `shown` is the file its report names:
// the output a hand run wrote, or the source a conversion took (its output
// is a work file of the stage, which means nothing to a reader).
function bake(input: string, output: string, size: number, shown = output) {
  let started = performance.now()
  let panorama = decodeHdr(new Uint8Array(readFileSync(input)))
  let decoded = performance.now()
  let levels = prefilterCube(panoramaToCube(panorama, size), size)
  let baked = performance.now()
  let encoded = encodeEnvironment(levels, size)
  writeFileSync(output, encoded)

  console.log(
    `${shown}: ${size} cube, ${levels.length} levels, ${(encoded.byteLength / 1024).toFixed(0)} KiB ` +
      `(${panorama.width}x${panorama.height} panorama decoded in ${(decoded - started).toFixed(0)} ms, baked in ${(baked - decoded).toFixed(0)} ms)`,
  )
}

function fail(error: unknown): never {
  console.error(error instanceof Error ? error.message : String(error))
  process.exit(1)
}

let requestPath = convertRequestPath(process.argv)
if (requestPath !== undefined) {
  try {
    let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
    checkConvertOptions(request.options, CONVERT_OPTIONS)
    // `source` is a path from the project root: the cwd is the project.
    bake(request.source, request.output, request.options.size === undefined ? DEFAULT_SIZE : sizeOf(request.options.size), request.source)
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    fail(error)
  }
} else {
  let input: string | undefined
  let output: string | undefined
  let size = DEFAULT_SIZE
  let args = process.argv.slice(2)
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    if (arg === "--help" || arg === "-h") usage()
    else if (arg === "-o" || arg === "--output") {
      output = args[++i]
      if (output === undefined) usage("Missing value for " + arg)
    } else if (arg === "--size") {
      let value = args[++i]
      if (value === undefined) usage("Missing value for --size")
      try {
        size = sizeOf(value)
      } catch (error) {
        usage("--" + (error instanceof Error ? error.message : String(error)))
      }
    } else if (arg.startsWith("-")) usage("Unknown option " + arg)
    else if (input === undefined) input = arg
    else usage("Unexpected argument " + arg)
  }
  if (input === undefined) usage("Missing input file")
  try {
    bake(input, output ?? basename(input, extname(input)) + ".sol3e", size)
  } catch (error) {
    fail(error)
  }
}
