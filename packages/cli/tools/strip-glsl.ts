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
import {
  checkConvertOptions,
  checkSourceSize,
  convertRequest,
  convertRequestPath,
  countFlag,
  errorMessage,
  positiveIntegerOption,
} from "@solidrt/core/convert"
import type { ConvertRequest, ConvertResult } from "@solidrt/core/convert"
import { stripGlslComments } from "../src/bundle/glsl-comments"

// The largest shader this tool reads, the default of --max-bytes and
// `maxBytes`: a source is outside input, and a shader is kilobytes.
const MAX_SOURCE_BYTES = 16 * 1024 * 1024

const USAGE = "Usage: sol tool cli/strip-glsl <in.glsl> [-o <out.glsl>] [--max-bytes <n>]"

/** The shader at `path`, without its comments: a regular file of at most
 * `maxBytes`, its size checked before the read and again after it (the
 * file can grow between). `option` is the bound as the running form
 * spells it. */
function strip(path: string, maxBytes: number, option: string): string {
  let stat = statSync(path, { throwIfNoEntry: false })
  checkSourceSize(stat && { isFile: stat.isFile(), size: stat.size }, maxBytes, option)
  let bytes = readFileSync(path)
  checkSourceSize({ isFile: true, size: bytes.length }, maxBytes, option)
  return stripGlslComments([new TextDecoder().decode(bytes)])[0]!
}

function fail(text: string): never {
  console.error(text)
  process.exit(1)
}

let requestPath: string | undefined
try {
  requestPath = convertRequestPath(process.argv)
} catch (error) {
  fail(`${errorMessage(error)}\n${USAGE}`)
}
if (requestPath !== undefined) {
  // A request file that is not one is named in front, as the other file
  // it is.
  let request: ConvertRequest
  try {
    request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
  } catch (error) {
    fail(`${requestPath}: ${errorMessage(error)}`)
  }
  try {
    checkConvertOptions(request.options, ["maxBytes"])
    let maxBytes = positiveIntegerOption(request.options, "maxBytes", MAX_SOURCE_BYTES)
    // `source` is a path from the project root: the cwd is the project.
    // A failure is one sentence, which the asset stage puts the source's
    // path in front of.
    writeFileSync(request.output, strip(request.source, maxBytes, "maxBytes"))
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    fail(errorMessage(error))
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
      try {
        maxBytes = countFlag(arg, value)
      } catch (error) {
        fail(`${errorMessage(error)}\n${USAGE}`)
      }
    } else if (arg.startsWith("-")) fail(`Unknown option ${arg}\n${USAGE}`)
    else if (input === undefined) input = arg
    else fail(`Unexpected argument ${arg}\n${USAGE}`)
  }
  if (input === undefined) fail(`Missing input file\n${USAGE}`)
  output ??= basename(input)
  if (output === input) fail(`${input} would be written over itself: pass -o <out.glsl>`)
  try {
    writeFileSync(output, strip(input, maxBytes, "--max-bytes"))
  } catch (error) {
    fail(`${input}: ${errorMessage(error)}`)
  }
  console.log(`${output}: ${input} without comments`)
}
