/// <reference types="@solidrt/cli/tool-env" />

// Reading an atlas map's text at build time, bun only: which form the map
// is (TexturePacker JSON, DragonBones texture JSON, Starling XML), its
// encoding, the JSON parse and bun's XML parser with the walk of its
// nodes, handed to the mapping functions of `@solidrt/2d/atlas-map`. The
// one reader of maps of `sol tool 2d/atlas` and `sol tool 2d/skeleton`
// (which reads the map a skeleton names): in no package entry and not in
// tools/ (where every `.ts` is a tool).

import { cut, errorMessage, plural, show } from "@solidrt/core/convert"
import { dragonBonesFrames, starlingFrames, texturePackerFrames } from "./atlas-map.ts"
import type { AtlasMapOptions, AtlasMapResult } from "./atlas-map.ts"
import { stripSpacing } from "./map-text.ts"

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
    throw new Error(cut(errorMessage(error)))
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
    throw new Error(cut(errorMessage(error)))
  }
}

/** The largest map a tool reads by default (`maxBytes` of `2d/atlas`,
 * `maxMapBytes` of `2d/skeleton`): a map is outside input. A map of 10000
 * frames is about 2 MiB. */
export const MAX_MAP_BYTES = 16 * 1024 * 1024

/** Which form a map is: a TexturePacker JSON map, a DragonBones texture
 * atlas JSON map (a root `SubTexture` list), a Starling XML map. */
export type AtlasMapForm = "texturepacker" | "dragonbones" | "starling"

/**
 * A map's bytes to its table: the text decoded (decodeText), the form told
 * by its first character and, for JSON, its root, then the mapping
 * function of that form. Throws with the reason; the caller puts the file
 * in front. The caller bounds the bytes.
 */
export function readAtlasMap(bytes: Uint8Array, opts: AtlasMapOptions = {}): { result: AtlasMapResult; form: AtlasMapForm } {
  let text = decodeText(bytes)
  let first = stripSpacing(text)[0]
  if (first === "{") {
    let map = parseJson(text)
    if (typeof map === "object" && map !== null && !Array.isArray(map) && "SubTexture" in map) return { result: dragonBonesFrames(map, opts), form: "dragonbones" }
    return { result: texturePackerFrames(map, opts), form: "texturepacker" }
  }
  if (first === "<") return { result: readStarling(text, opts.spreadPivots === true), form: "starling" }
  throw new Error("Not an atlas map: a TexturePacker or DragonBones JSON map starts with {, a Starling XML map with <")
}
