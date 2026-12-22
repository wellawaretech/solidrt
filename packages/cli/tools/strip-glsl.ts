#!/usr/bin/env bun

// sol tool cli/strip-glsl: a shader file without its comments, as a
// production build strips the shaders it bundles (src/bundle/glsl-comments.ts):
// the code ships, the intent its comments spell out does not, and every
// line end stays where it was, so a driver's error cites the same line.
// The asset stage runs it on the shaders under assets/ in production flows
// only (strip-glsl.tool.json, "profile": "production"): dev ships them as
// written, comments included, as the dev bundle does.
//
//   sol tool cli/strip-glsl <in.glsl> [-o <out.glsl>] [--max-bytes <n>]
//
// The shader is outside input: it is read when it is a regular file of at
// most --max-bytes (default MAX_SOURCE_BYTES); the converting form takes
// the option `maxBytes` in place of the flag.
//
// The CLI's program is typed with bun's own types, so this tool needs no
// reference to @solidrt/cli/tool-env.

import { readFileSync, statSync, writeFileSync } from "node:fs"
import { basename } from "node:path"
import { checkConvertOptions, convertRequest, convertRequestPath, positiveIntegerOption, show } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { stripGlslComments } from "../src/bundle/glsl-comments"

// The largest shader this tool reads, the default of --max-bytes and
// `maxBytes`: a source is outside input, and a shader is kilobytes.
const MAX_SOURCE_BYTES = 16 * 1024 * 1024

// A count a developer writes on the command line: decimal digits only; no
// sign, spacing, exponent or `0x`.
const DIGITS = /^[0-9]+$/

const USAGE = "Usage: sol tool cli/strip-glsl <in.glsl> [-o <out.glsl>] [--max-bytes <n>]"

/** The shader at `path`, without its comments: a regular file of at most
 * `maxBytes`, its size checked before the read and again after it (the
 * file can grow between). */
function strip(path: string, maxBytes: number): string {
  let stat = statSync(path)
  // A directory, a device or a pipe: its size says nothing, and a read can
  // block or fail.
  if (!stat.isFile()) throw new Error("The source is not a regular file")
  if (stat.size > maxBytes) throw new RangeError(`The source is ${stat.size} bytes, over the limit of ${maxBytes}`)
  let bytes = readFileSync(path)
  if (bytes.length > maxBytes) throw new RangeError(`The source is ${bytes.length} bytes, over the limit of ${maxBytes}`)
  return stripGlslComments([new TextDecoder().decode(bytes)])[0]!
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function fail(text: string): never {
  console.error(text)
  process.exit(1)
}

let requestPath: string | undefined
try {
  requestPath = convertRequestPath(process.argv)
} catch (error) {
  fail(`${message(error)}\n${USAGE}`)
}
if (requestPath !== undefined) {
  try {
    let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
    checkConvertOptions(request.options, ["maxBytes"])
    let maxBytes = positiveIntegerOption(request.options, "maxBytes", MAX_SOURCE_BYTES)
    // `source` is a path from the project root: the cwd is the project.
    // A failure is one sentence, which the asset stage puts the source's
    // path in front of.
    writeFileSync(request.output, strip(request.source, maxBytes))
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    fail(message(error))
  }
} else {
  let args = process.argv.slice(2)
  let input: string | undefined
  let output: string | undefined
  let maxBytes = MAX_SOURCE_BYTES
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    if (arg === "--help" || arg === "-h") {
      console.log(USAGE)
      process.exit(0)
    } else if (arg === "-o" || arg === "--output") {
      output = args[++i]
      if (output === undefined) fail(`Missing value for ${arg}\n${USAGE}`)
    } else if (arg === "--max-bytes") {
      let value = args[++i]
      if (value === undefined) fail(`Missing value for ${arg}\n${USAGE}`)
      maxBytes = DIGITS.test(value) ? Number(value) : Number.NaN
      if (!(Number.isSafeInteger(maxBytes) && maxBytes > 0)) fail(`--max-bytes takes a positive whole number in decimal digits, got ${show(value)}\n${USAGE}`)
    } else if (arg.startsWith("-")) fail(`Unknown option ${arg}\n${USAGE}`)
    else if (input === undefined) input = arg
    else fail(`Unexpected argument ${arg}\n${USAGE}`)
  }
  if (input === undefined) fail(`Missing input file\n${USAGE}`)
  output ??= basename(input)
  if (output === input) fail(`${input} would be written over itself: pass -o <out.glsl>`)
  try {
    writeFileSync(output, strip(input, maxBytes))
  } catch (error) {
    fail(`${input}: ${message(error)}`)
  }
  console.log(`${output}: ${input} without comments`)
}
