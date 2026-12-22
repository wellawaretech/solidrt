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
// sheet of the Phaser 3 form; an Aseprite export is the same) or a
// Starling/Sparrow XML map, told apart by its first character. The text is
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
  convertRequest,
  convertRequestPath,
  cut,
  plural,
  positiveIntegerOption,
  show,
} from "@solidrt/core/convert"
import type { ConvertRequest, ConvertResult } from "@solidrt/core/convert"
import { starlingFrames, texturePackerFrames } from "../src/atlas-map.ts"
import type { AtlasMapResult } from "../src/atlas-map.ts"
import { stripSpacing } from "../src/map-text.ts"

// The largest map this tool reads, the default of --max-bytes and
// `maxBytes`: a map is outside input. A map of 10000 frames is about
// 2 MiB.
const MAX_MAP_BYTES = 16 * 1024 * 1024

// The suffix of the hand-run form's default output.
const OUTPUT_SUFFIX = ".frames.json"

// The longest XML declaration read for its encoding, in characters:
// `<?xml version="1.0" encoding="ISO-8859-1" standalone="yes"?>` is 59, and
// the rest is room for spacing. A longer one is an error, not a guess.
const XML_DECLARATION_MAX = 256

// The most bytes UTF-8 or UTF-16 spends on one character: the first
// XML_DECLARATION_MAX characters and the byte order mark before them fit
// in MAX_CHAR_BYTES * (XML_DECLARATION_MAX + 1) bytes.
const MAX_CHAR_BYTES = 4

// The encodings an XML declaration may name (IANA names, any case), by the
// decoding each takes. US-ASCII is UTF-8's first half. A Map: the name
// comes from the map, and an object would answer "constructor" too.
const DECLARED_ENCODINGS = new Map<string, "utf-8" | "utf-16" | "iso-8859-1">([
  ["utf-8", "utf-8"],
  ["us-ascii", "utf-8"],
  ["utf-16", "utf-16"],
  ["utf-16le", "utf-16"],
  ["utf-16be", "utf-16"],
  ["iso-8859-1", "iso-8859-1"],
])

// What bun 1.4 parses XML with; declared here, the one tool that uses it
// (bun's own types cannot join the flux-typed program, agents/tools.md).
// The nodes `Bun.XML.parse(text, { compact: false })` gives, as bun 1.4.5
// gives them: an element always has `attributes` and `children` (empty
// when it has none); text is a string (a CDATA section and entities are
// part of it); a comment is `{ comment }`; a processing instruction is
// `{ target, data }`. Nothing before or after the root element is given.
type XmlElement = { name: string; attributes: Record<string, string>; children: XmlNode[] }
type XmlComment = { comment: string }
type XmlInstruction = { target: string; data: string }
type XmlNode = XmlElement | string | XmlComment | XmlInstruction
declare let Bun:
  { XML?: { parse(input: string, options: { compact: false }): XmlElement } } | undefined

// A byte count a developer writes (--max-bytes): decimal digits only, as
// a map's numbers are decimals; no sign, spacing, exponent or `0x`.
const DIGITS = /^[0-9]+$/

const USAGE =
  "Usage: sol tool 2d/atlas <map> [-o <out.frames.json>] [--spread-pivots] [--max-bytes <n>]"

// `json`: the map was JSON, where --spread-pivots has nothing to do.
type Converted = { table: string; result: AtlasMapResult; json: boolean }

// ISO-8859-1: each byte is the code point of the same number. (TextDecoder
// reads that label as windows-1252, which differs in 0x80 to 0x9F.)
function decodeLatin1(bytes: Uint8Array): string {
  let wide = new Uint8Array(bytes.length * 2)
  for (let i = 0; i < bytes.length; i++) wide[i * 2] = bytes[i]!
  return new TextDecoder("utf-16le").decode(wide)
}

// The encoding an XML declaration at the start of `head` names, or
// undefined without a declaration or without an encoding in it.
function declaredEncoding(head: string): string | undefined {
  // XML's spacing is space, tab, CR and LF (`\s` takes more).
  if (!/^<\?xml[ \t\r\n]/.test(head)) return undefined
  let end = head.indexOf("?>")
  if (end < 0)
    throw new Error(
      `The XML declaration does not end within its first ${XML_DECLARATION_MAX} characters`,
    )
  let found = /[ \t\r\n]encoding[ \t\r\n]*=[ \t\r\n]*(?:"([^"]*)"|'([^']*)')/.exec(
    head.slice(0, end),
  )
  return found === null ? undefined : (found[1] ?? found[2])
}

// The whole map in a UTF encoding, strict: a byte sequence the encoding
// does not allow (a Latin-1 byte in UTF-8, an unpaired surrogate or an odd
// byte count in UTF-16) is an error, not a U+FFFD in a frame name. A mark
// at the start is removed.
function decodeStrict(bytes: Uint8Array, encoding: "utf-8" | "utf-16le" | "utf-16be"): string {
  try {
    return new TextDecoder(encoding, { fatal: true }).decode(bytes)
  } catch {
    throw new Error(`The map is not valid ${encoding === "utf-8" ? "UTF-8" : "UTF-16"}`)
  }
}

// The map's bytes as text, decoded as XML 1.0 (Appendix F) says: a byte
// order mark (UTF-8, UTF-16) or "<?" in UTF-16 without one decides the
// encoding, and a declaration must agree with it; else the declaration
// names it, UTF-8 when there is none. JSON has no declaration: UTF-8, or
// UTF-16 by its mark. Bytes that are not valid in that encoding are an
// error (ISO-8859-1 has none: every byte is a character). The tool checks
// and parses this one text, so no parser decodes the bytes another way.
function decodeText(bytes: Uint8Array): string {
  let b = bytes
  let marked: "utf-8" | "utf-16le" | "utf-16be" | undefined
  if (b[0] === 0xef && b[1] === 0xbb && b[2] === 0xbf) marked = "utf-8"
  else if (
    (b[0] === 0xff && b[1] === 0xfe) ||
    (b[0] === 0x3c && b[1] === 0 && b[2] === 0x3f && b[3] === 0)
  )
    marked = "utf-16le"
  else if (
    (b[0] === 0xfe && b[1] === 0xff) ||
    (b[0] === 0 && b[1] === 0x3c && b[2] === 0 && b[3] === 0x3f)
  )
    marked = "utf-16be"
  // The start, in the marked encoding (its mark removed) or, unmarked and
  // so ASCII-compatible, as Latin-1, to read the declaration from. Not
  // strict: the cut can split a character; the whole text is checked
  // below.
  let head =
    marked === undefined
      ? decodeLatin1(b.subarray(0, XML_DECLARATION_MAX))
      : new TextDecoder(marked)
          .decode(b.subarray(0, MAX_CHAR_BYTES * (XML_DECLARATION_MAX + 1)))
          .slice(0, XML_DECLARATION_MAX)
  let declared = declaredEncoding(head)
  let decoding = declared === undefined ? undefined : DECLARED_ENCODINGS.get(declared.toLowerCase())
  if (declared !== undefined && decoding === undefined) {
    throw new Error(
      `The map declares the encoding ${show(declared)}; the tool reads UTF-8, UTF-16 and ISO-8859-1`,
    )
  }
  if (marked !== undefined) {
    let family = marked === "utf-8" ? "utf-8" : "utf-16"
    if (decoding !== undefined && decoding !== family) {
      throw new Error(
        `The map is ${family.toUpperCase()} by its first bytes but declares the encoding ${show(declared)}`,
      )
    }
    return decodeStrict(b, marked)
  }
  if (decoding === "utf-16")
    throw new Error(`The map declares the encoding ${show(declared)} but is not UTF-16`)
  return decoding === "iso-8859-1" ? decodeLatin1(b) : decodeStrict(b, "utf-8")
}

// The frames of a Starling map: the <SubTexture> children of the root, in
// document order. A Starling map holds nothing else, so the root and each
// frame are read node by node, narrowed by kind: a comment, a processing
// instruction and spacing are skipped; text is an error; an element is a
// frame where the root holds it and is spelled so, and an error anywhere
// else (`<x:SubTexture>`, `<subtexture>`, `<sprite>`, any element inside
// a frame). An error element is not looked into: the message counts the
// ones the root and the frames hold, and names the first. A node of none
// of the four kinds (the parser gives the kind by shape alone) is an
// error, not a node read as another kind.
function frameElements(root: XmlElement): XmlElement[] {
  let frames: XmlElement[] = []
  let strays = 0
  let first: { name: string; parent: string } | undefined
  let read = (parent: XmlElement, holdsFrames: boolean) => {
    for (let node of parent.children) {
      if (typeof node === "string") {
        if (stripSpacing(node) !== "") {
          throw new Error(
            `The map has the text ${show(node)} inside <${cut(parent.name)}>, where a Starling map holds none`,
          )
        }
      } else if ("name" in node) {
        if (holdsFrames && node.name === "SubTexture") frames.push(node)
        else {
          strays++
          first ??= { name: node.name, parent: parent.name }
        }
      } else if (!("comment" in node) && !("target" in node)) {
        throw new Error(`The XML parser gave a node of an unknown kind: ${show(node)}`)
      }
    }
  }
  read(root, true)
  for (let frame of frames) read(frame, false)
  if (first !== undefined) {
    throw new Error(
      `The map has ${plural(strays, "element")} that ${strays === 1 ? "is not a frame" : "are not frames"}, the first <${cut(first.name)}> inside <${cut(first.parent)}>: a frame is a <SubTexture> element directly inside <TextureAtlas>, spelled so, with no element inside it`,
    )
  }
  return frames
}

function readStarling(text: string, spreadPivots: boolean): AtlasMapResult {
  // A DOCTYPE can declare entities, which the parser expands: an atlas map
  // never carries one.
  if (/<!DOCTYPE/i.test(text))
    throw new Error("The map has a DOCTYPE, which an atlas map never carries")
  if (typeof Bun === "undefined" || Bun.XML === undefined)
    throw new Error("XML maps need bun 1.4 or later")
  let root: XmlElement
  try {
    root = Bun.XML.parse(text, { compact: false })
  } catch (error) {
    // The parser's message quotes the map: cut it.
    throw new Error(cut(message(error)))
  }
  if (root.name !== "TextureAtlas")
    throw new Error(`Not an atlas map: the root element is <${cut(root.name)}>, not <TextureAtlas>`)
  // An element Starling would not read is an error, beside frames it
  // reads or alone: the table would miss it without a word.
  let subTextures = frameElements(root).map((frame) => frame.attributes)
  return starlingFrames(root.attributes, subTextures, { spreadPivots })
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text)
  } catch (error) {
    // The parser's message can quote the map: cut it.
    throw new Error(cut(message(error)))
  }
}

// One map to its table, as the file's text: one frame per line, in the
// map's order, with a final newline. Throws with the reason; the caller
// puts the file in front.
function convertMap(path: string, maxBytes: number, spreadPivots: boolean): Converted {
  let stat: { size: number; isFile(): boolean }
  try {
    stat = statSync(path)
  } catch (error) {
    let code = (error as { code?: string }).code
    throw new Error(
      code === "ENOENT" ? "No such file" : error instanceof Error ? error.message : String(error),
    )
  }
  // A directory, a device or a pipe: its size says nothing, and a read can
  // block or fail.
  if (!stat.isFile()) throw new Error("The map is not a regular file")
  let size = stat.size
  if (size > maxBytes) throw new Error(`The map is ${size} bytes, over the limit of ${maxBytes}`)
  let bytes = readFileSync(path)
  // The file can grow between the two calls.
  if (bytes.length > maxBytes)
    throw new Error(`The map is ${bytes.length} bytes, over the limit of ${maxBytes}`)
  let text = decodeText(bytes)
  let first = stripSpacing(text)[0]
  let result: AtlasMapResult
  if (first === "{") result = texturePackerFrames(parseJson(text), { spreadPivots })
  else if (first === "<") result = readStarling(text, spreadPivots)
  else
    throw new Error(
      "Not an atlas map: a TexturePacker JSON map starts with {, a Starling XML map with <",
    )
  let lines = Object.entries(result.frames).map(
    ([name, entry]) => `  ${JSON.stringify(name)}: ${JSON.stringify(entry)}`,
  )
  // Never empty: both mapping functions throw on a map with no frames.
  let table = `{\n${lines.join(",\n")}\n}\n`
  return { table, result, json: first === "{" }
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

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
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
    console.error(`${requestPath}: ${message(error)}`)
    process.exit(1)
  }
  try {
    checkConvertOptions(request.options, ["spreadPivots", "maxBytes"])
    let spread = booleanOption(request.options, "spreadPivots", false)
    let maxBytes = positiveIntegerOption(request.options, "maxBytes", MAX_MAP_BYTES)
    // `source` is a path from the project root: the cwd is the project.
    let converted = convertMap(request.source, maxBytes, spread)
    writeFileSync(request.output, converted.table)
    let done: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(done))
    for (let line of report(null, converted, spread, `the option "spreadPivots"`))
      console.log(line)
  } catch (error) {
    console.error(message(error))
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
      maxBytes = DIGITS.test(value) ? Number(value) : Number.NaN
      if (!(Number.isSafeInteger(maxBytes) && maxBytes > 0))
        usage(`--max-bytes takes a positive integer in decimal digits, got ${show(value)}`)
    } else if (arg.startsWith("-")) usage("Unknown option " + arg)
    else if (input === undefined) input = arg
    else usage("Unexpected argument " + arg)
  }
  if (input === undefined) usage("Missing map file")
  if (output === undefined) output = basename(input, extname(input)) + OUTPUT_SUFFIX
  try {
    let converted = convertMap(input, maxBytes, spread)
    writeFileSync(output, converted.table)
    for (let line of report(output, converted, spread, "--spread-pivots")) console.log(line)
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
