#!/usr/bin/env bun

// sol tool cli/strip-glsl: a shader file without its comments, as a
// production build strips the shaders it bundles (src/bundle/glsl-comments.ts):
// the code ships, the intent its comments spell out does not, and every
// line end stays where it was, so a driver's error cites the same line.
// The asset stage runs it on the shaders under assets/ in production flows
// only (strip-glsl.tool.json, "profile": "production"): dev ships them as
// written, comments included, as the dev bundle does.
//
//   sol tool cli/strip-glsl <in.glsl> [-o <out.glsl>]
//
// The CLI's program is typed with bun's own types, so this tool needs no
// reference to @solidrt/cli/tool-env.

import { readFileSync, statSync, writeFileSync } from "node:fs"
import { basename } from "node:path"
import { checkConvertOptions, convertRequest, convertRequestPath } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { stripGlslComments } from "../src/bundle/glsl-comments"

// The largest shader this tool reads: a source is outside input, and a
// shader is kilobytes.
const MAX_SOURCE_BYTES = 16 * 1024 * 1024

const USAGE = "Usage: sol tool cli/strip-glsl <in.glsl> [-o <out.glsl>]"

/** The shader at `path`, without its comments. */
function strip(path: string): string {
  let size = statSync(path).size
  if (size > MAX_SOURCE_BYTES) throw new RangeError(`${path} is ${size} bytes, over the limit of ${MAX_SOURCE_BYTES}`)
  return stripGlslComments([new TextDecoder().decode(readFileSync(path))])[0]!
}

function fail(message: string): never {
  console.error(message)
  process.exit(1)
}

let requestPath = convertRequestPath(process.argv)
if (requestPath !== undefined) {
  try {
    let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
    checkConvertOptions(request.options, [])
    // `source` is a path from the project root: the cwd is the project.
    writeFileSync(request.output, strip(request.source))
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    fail(error instanceof Error ? error.message : String(error))
  }
} else {
  let args = process.argv.slice(2)
  let input: string | undefined
  let output: string | undefined
  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    if (arg === "--help" || arg === "-h") {
      console.log(USAGE)
      process.exit(0)
    } else if (arg === "-o" || arg === "--output") {
      output = args[++i]
      if (output === undefined) fail(`Missing value for ${arg}\n${USAGE}`)
    } else if (arg.startsWith("-")) fail(`Unknown option ${arg}\n${USAGE}`)
    else if (input === undefined) input = arg
    else fail(`Unexpected argument ${arg}\n${USAGE}`)
  }
  if (input === undefined) fail(`Missing input file\n${USAGE}`)
  output ??= basename(input)
  if (output === input) fail(`${input} would be written over itself: pass -o <out.glsl>`)
  try {
    writeFileSync(output, strip(input))
  } catch (error) {
    fail(error instanceof Error ? error.message : String(error))
  }
  console.log(`${output}: ${input} without comments`)
}
