// @solidrt/2d/atlas-map: a sheet packer's map to the frame table
// `namedFrames` takes (FrameTable, frames.ts), at build time. The build-time
// entry of the package: no runtime entry (`.`, `./glsl`) reaches this
// module, and it imports nothing but types, the pure map-text.ts and
// @solidrt/core/convert (how a message quotes a value), so `sol
// tool 2d/atlas` runs it under bun, a content server runs it wherever it
// runs, and its test (tests/atlas-map.test.ts) loads it on the bare flux
// binary. It takes parsed input - a TexturePacker JSON value, the
// attributes of a Starling XML map - and holds no parser.
//
// The formats, as Pixi's Spritesheet, Phaser's JSONHash/JSONArray/AtlasXML
// parsers and Starling's TextureAtlas read them:
//
// - TexturePacker JSON (Aseprite writes the same): `{ frames, meta }`, the
//   hash form with `frames` an object keyed by name, the array form with a
//   list whose entries carry `filename`. TexturePacker's "Phaser 3" export
//   writes `{ textures: [{ image, size, scale, frames }], meta }`, a list of
//   sheets, one sheet unless it is a multipack; a sheet's `frames` is read
//   as the root's is, a list or a hash (which of the two TexturePacker
//   writes there is not verified, so both are read). A
//   frame is `{ frame: {x,y,w,h}, rotated, trimmed, spriteSourceSize:
//   {x,y,w,h}, sourceSize: {w,h}, anchor?|pivot?: {x,y} }`; the pivot is a
//   fraction of the untrimmed box.
// - DragonBones texture JSON: `{ name, imagePath, width, height,
//   SubTexture: [...] }`, each entry the Starling attributes below as JSON
//   numbers (dragonBonesFrames); no pivots, which DragonBones keeps in the
//   skeleton. Read against the texture maps of the DragonBones project's
//   sample exports (two maps, 28 frames, 11 of them trimmed; kept outside
//   the repository): every frame's rect and trim equal an independent
//   reading of the format (the rect at x, y, width, height; the packed
//   rect at -frameX, -frameY in a frameWidth x frameHeight box). None of
//   those maps has a rotated frame, so the rotated case is only refused.
// - Starling/Sparrow XML: `<TextureAtlas>` with `<SubTexture name x y width
//   height [frameX frameY frameWidth frameHeight] [pivotX pivotY]
//   [rotated]/>`; the crop offset is stored negated in frameX/frameY, the
//   pivot in pixels of the untrimmed box.
//
// Where the readers differ this module decides, each a rule of its own
// below: Pixi's trim rule for JSON and Starling's for XML, an identity trim
// left out, a stated (0, 0) pivot kept (Starling reads it as "none"), a
// rotated frame and a multi-sheet map rejected, Starling's pivot copy for
// Adobe Animate runs an option. Every error names the frame (`Frame
// 'name' ...`, or `Frame <index> ...` without a usable name); the tool puts
// the file in front. A name or value of the map is quoted cut (`show` and
// `cut` of @solidrt/core/convert).
//
// How a value is read, the same at every site: one reader per kind and
// format, and anything it does not accept is an error, never a default. A
// number is finite (JSON: readFields, and readScale for the one value a
// packer writes as text too; XML: attrNumber, a decimal), and so
// is every number derived from one: the table holds finite numbers only,
// and never -0. A flag is true or false (readFlag, attrFlag). Spacing
// around a value is XML's four characters, no other (stripSpacing). A pair
// is both or neither (readFields, attrPair). A field or attribute name is
// one the reader knows, or the report names it; a known name in another
// case or behind a namespace prefix is an error (sortNames). A name from
// the map is never a lookup key.
import type { FrameEntry, FrameTable } from "./frames.ts"
import { cut, isRecord, plural, show } from "@solidrt/core/convert"
import { stripSpacing } from "./map-text.ts"

export type { FrameTable }

/** What a conversion gives: the table, and counts and notes for the
 * tool's report. */
export type AtlasMapResult = {
  /** The frames, names as written, in the map's order except that names
   * that read as integers (`7`, not `07`) come first, ascending: a JS
   * object's key order. A name twice is an error in the array form and in
   * XML; in the hash form JSON.parse has already kept the last of two equal
   * keys, so it cannot be seen. */
  frames: FrameTable
  /** Frames written with a trim (a crop that is not the whole box). */
  trimmed: number
  /** Frames written with an anchor, from a pivot the map states. */
  anchors: number
  /** What the map holds that the table has no place for, one phrase per
   * kind ("2 animations", "the frame durations"), and the frame and sheet
   * attributes (XML) or fields (JSON) the reader does not know, counted,
   * the first few quoted ('2 frame attributes ("tag", "z")'). Empty:
   * nothing. */
  dropped: string[]
  /** Frames a `spreadPivots` run would give a pivot; 0 when it ran. */
  spreadable: number
}

export type AtlasMapOptions = {
  /** Starling's rule for an Adobe Animate export, which writes a pivot on
   * the first frame of a numbered run only: copy that pivot to every frame
   * whose name starts with the run's name (the name before its trailing
   * digits) and that states none. Default false. */
  spreadPivots?: boolean
}

// A decimal number as an XML attribute (or a scale written as a JSON
// string) writes one. Number() alone also reads "", " ", "0x10" and
// "Infinity", which no packer writes for a number: those are errors here,
// not 0 or 16. Each part is matched once (no digit run can split two
// ways), so a test is linear in the text.
const DECIMAL = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/

// The longest attribute text read as a number, spacing included: a double
// prints in at most 24 characters (`-1.2345678901234567e-123`). A longer
// value is not a number a packer writes, and is an error before any
// pattern reads it.
const NUMBER_TEXT_MAX = 32

// The character codes of the ASCII digits, Starling's run number (`\d`).
const ZERO = "0".charCodeAt(0)
const NINE = "9".charCodeAt(0)

type Rect = { x: number; y: number; w: number; h: number }
type Size = { w: number; h: number }
type Point = { x: number; y: number }

function finite(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value)
}

// A number written as text, the one way this module reads one: a decimal
// of at most NUMBER_TEXT_MAX characters, XML spacing around it allowed,
// whose value is finite ("1e999" is a decimal that Number reads as
// Infinity). Undefined for anything else. "-0" reads as 0 (`+ 0`), so the
// table never holds -0.
function decimal(text: string): number | undefined {
  if (text.length > NUMBER_TEXT_MAX) return undefined
  let trimmed = stripSpacing(text)
  if (!DECIMAL.test(trimmed)) return undefined
  let value = Number(trimmed)
  return Number.isFinite(value) ? value + 0 : undefined
}

// How a message names a frame: by name, else by its place in the map.
function frameLabel(name: unknown, index: number): string {
  return typeof name === "string" && name !== "" ? `Frame '${cut(name)}'` : `Frame ${index}`
}

// A name must be a non-empty string seen once.
function checkName(name: unknown, index: number, seen: Set<string>): string {
  if (typeof name !== "string" || name === "") throw new Error(`Frame ${index} has no name`)
  if (seen.has(name)) throw new Error(`Frame '${cut(name)}' occurs twice in the map`)
  seen.add(name)
  return name
}

// The packed rect: whole within the sheet when the map states its size.
// The sums here and in checkTrim add finite terms that are not negative
// (checked first) and compare with a finite bound: a sum that overflows to
// Infinity fails the comparison, which is true, and throws.
function checkRect(label: string, rect: Rect, sheet: Size | undefined): void {
  let { x, y, w, h } = rect
  if (!(x >= 0 && y >= 0)) throw new Error(`${label} has a negative position (${x}, ${y})`)
  if (!(w > 0 && h > 0))
    throw new Error(`${label} has the size ${w} x ${h}, which is not above zero`)
  if (sheet !== undefined && (x + w > sheet.w || y + h > sheet.h)) {
    throw new Error(
      `${label} [${x}, ${y}, ${w}, ${h}] is not inside the ${sheet.w} x ${sheet.h} sheet the map states`,
    )
  }
}

// The crop's place in its untrimmed box: inside it.
function checkTrim(label: string, rect: Rect, trim: Rect): void {
  if (trim.x < 0 || trim.y < 0 || trim.x + rect.w > trim.w || trim.y + rect.h > trim.h) {
    throw new Error(
      `${label}: the ${rect.w} x ${rect.h} crop at (${trim.x}, ${trim.y}) is not inside its ${trim.w} x ${trim.h} source box`,
    )
  }
}

// One table entry in its fixed key order: the rect, the anchor when the
// map states a pivot, the trim when it crops.
function entryOf(rect: Rect, trim: Rect | undefined, anchor: Point | undefined): FrameEntry {
  let entry: FrameEntry = { x: rect.x, y: rect.y, w: rect.w, h: rect.h }
  if (anchor !== undefined) {
    entry.anchorX = anchor.x
    entry.anchorY = anchor.y
  }
  if (
    trim !== undefined &&
    (trim.x !== 0 || trim.y !== 0 || trim.w !== rect.w || trim.h !== rect.h)
  )
    entry.trim = trim
  return entry satisfies FrameEntry
}

// An own key, whatever the name: `table[name] = ...` would set the
// prototype for a frame named "__proto__".
function put(table: FrameTable, name: string, entry: FrameEntry): void {
  Object.defineProperty(table, name, {
    value: entry,
    enumerable: true,
    writable: true,
    configurable: true,
  })
}

// The names a reader knows, and each by its lower case, to tell a known
// name written in another case. A Set and a Map: a name comes from the map.
type Vocabulary = { known: ReadonlySet<string>; byCase: ReadonlyMap<string, string> }

function vocabulary(names: readonly string[]): Vocabulary {
  return { known: new Set(names), byCase: new Map(names.map((n) => [n.toLowerCase(), n])) }
}

// The attributes Starling's reader knows: of a <SubTexture>, and of the
// <TextureAtlas> root (the sheet's file, which the table does not need).
const STARLING_FRAME_ATTRIBUTES = vocabulary([
  "name",
  "x",
  "y",
  "width",
  "height",
  "frameX",
  "frameY",
  "frameWidth",
  "frameHeight",
  "pivotX",
  "pivotY",
  "rotated",
])
const STARLING_SHEET_ATTRIBUTES = vocabulary(["imagePath"])

// The keys of a TexturePacker or Aseprite frame: those the table reads,
// and those the report names by kind (the durations, the 9-slice borders,
// the polygon meshes). The array form adds `filename`.
const JSON_FRAME_KEYS = [
  "frame",
  "rotated",
  "trimmed",
  "spriteSourceSize",
  "sourceSize",
  "anchor",
  "pivot",
  "duration",
  "borders",
  "scale9Borders",
  "vertices",
  "verticesUV",
  "triangles",
]
const JSON_HASH_FRAME = vocabulary(JSON_FRAME_KEYS)
const JSON_ARRAY_FRAME = vocabulary([...JSON_FRAME_KEYS, "filename"])

// The keys that describe the one sheet: in `meta`, or in the Phaser 3
// form's `textures[0]` beside its frames. The table checks the rects
// against `size` and reports a `scale`; `image` and `format` it does not
// need.
const JSON_SHEET_KEYS = ["image", "format", "size", "scale"]
// The keys of `meta` that describe the export, not the sheet: what the
// table does not need (`app`, `version`, `smartupdate`, Aseprite's
// `layers`), what the tool checks (`related_multi_packs`) and what the
// report names by kind (`frameTags`, `slices`).
const JSON_EXPORT_KEYS = [
  "app",
  "version",
  "smartupdate",
  "layers",
  "related_multi_packs",
  "frameTags",
  "slices",
]
const JSON_ROOT = vocabulary(["frames", "textures", "meta", "animations"])
const JSON_META = vocabulary([...JSON_EXPORT_KEYS, ...JSON_SHEET_KEYS])
const JSON_PHASER3_META = vocabulary(JSON_EXPORT_KEYS)
const JSON_PHASER3_SHEET = vocabulary([...JSON_SHEET_KEYS, "frames"])

// How many names of one kind the report quotes; it counts the rest.
const REPORTED_NAMES_MAX = 3

// The names a map uses, by the one rule for both formats: a name its
// reader knows is read (or is the export's own description, which the
// table does not need); any other name goes into `unknown`, which the
// report names. A name equal to a known one except for its case (or, in
// XML, a namespace prefix: `s:rotated`) is an error naming both, never a
// name the report merely lists: `Rotated="true"` would convert as an
// upright frame. `path` is put in front of a JSON field in the message and
// the report (`meta.`).
function sortNames(
  label: string,
  names: string[],
  vocab: Vocabulary,
  xml: boolean,
  unknown: Set<string>,
  path = "",
): void {
  let kind = xml ? "attribute" : "field"
  for (let name of names) {
    if (vocab.known.has(name)) continue
    let local = xml ? name.slice(name.lastIndexOf(":") + 1) : name
    let meant = vocab.byCase.get(local.toLowerCase())
    if (meant !== undefined) {
      throw new Error(
        `${label}: the ${kind} ${show(path + name)} is not ${show(path + meant)}; a name is written in its own case${xml ? ", with no namespace prefix" : ""}`,
      )
    }
    unknown.add(path + name)
  }
}

// The report's phrase for the names of one kind its reader does not know:
// their count, and the first REPORTED_NAMES_MAX, quoted. Undefined for
// none.
function unknownNames(noun: string, unknown: Set<string>): string | undefined {
  if (unknown.size === 0) return undefined
  let quoted: string[] = []
  for (let name of unknown) {
    if (quoted.length === REPORTED_NAMES_MAX) break
    quoted.push(show(name))
  }
  let more = unknown.size - quoted.length
  return `${plural(unknown.size, noun)} (${quoted.join(", ")}${more > 0 ? ` and ${more} more` : ""})`
}

// A JSON `{ x, y, w, h }` (or `{ w, h }`, or `{ x, y }`) of finite numbers:
// the one way the JSON path reads a number of a frame, every field or an
// error, so a pair (`{ x, y }`) is never half read. A copy of the fields,
// each `+ 0`, so a -0 of the map reads as 0.
function readFields<K extends string>(
  label: string,
  key: string,
  value: unknown,
  fields: readonly K[],
): Record<K, number> {
  let shape = `"${key}" must be { ${fields.join(", ")} } of finite numbers`
  if (!isRecord(value)) throw new Error(`${label}: ${shape}, got ${show(value)}`)
  // The field itself, not the whole object: JSON would write a 1e999 that
  // JSON.parse read as Infinity as null.
  let wrong = fields.find((f) => !finite(value[f]))
  if (wrong !== undefined)
    throw new Error(`${label}: ${shape}; its "${wrong}" is ${show(value[wrong])}`)
  let read = {} as Record<K, number>
  for (let f of fields) read[f] = (value[f] as number) + 0
  return read
}

// A JSON flag: true, false, or absent (undefined). A packer writes
// booleans here. The readers differ on anything else (Pixi and Phaser read
// a truthy `rotated` as rotated; Pixi reads a `trimmed` that is not false
// as trimmed, Phaser a truthy one), so anything else is an error, not a
// reading.
function readFlag(label: string, f: Record<string, unknown>, key: string): boolean | undefined {
  let value = f[key]
  if (value !== undefined && typeof value !== "boolean")
    throw new Error(`${label}: "${key}" must be true or false, got ${show(value)}`)
  return value
}

// The sheet's scale, which the table leaves out (it stays in sheet
// pixels): a finite number, or the same as decimal text (TexturePacker
// writes "1"). The one JSON value that may be either, so the one JSON
// number not read by readFields; its text goes through `decimal`, as XML's.
function readScale(key: string, value: unknown): number {
  let scale = finite(value) ? value : typeof value === "string" ? decimal(value) : undefined
  if (scale === undefined)
    throw new Error(`The sheet's "${key}.scale" must be a finite number, got ${show(value)}`)
  return scale + 0
}

/** A TexturePacker JSON map, hash or array form, already parsed (an
 * Aseprite JSON export is the same). Throws an Error naming the frame
 * that is wrong. */
export function texturePackerFrames(map: unknown, opts?: AtlasMapOptions): AtlasMapResult {
  // `opts` holds no rule for JSON: the run rule is Starling's, for
  // Animate's XML, and TexturePacker writes a pivot per frame.
  if (!isRecord(map)) throw new Error("Not an atlas map: the root is not a JSON object")
  // The keys of the root, `meta` and the Phaser 3 form's sheet that the
  // reader does not know, and those of the frames, for the report.
  let sheetUnknown = new Set<string>()
  let frameUnknown = new Set<string>()
  sortNames("The sheet", Object.keys(map), JSON_ROOT, false, sheetUnknown)
  let phaser3 = map.textures !== undefined
  let meta = map.meta
  if (meta !== undefined && !isRecord(meta))
    throw new Error(`Not an atlas map: "meta" is not an object`)
  if (meta !== undefined) {
    let vocab = phaser3 ? JSON_PHASER3_META : JSON_META
    sortNames("The sheet", Object.keys(meta), vocab, false, sheetUnknown, "meta.")
  }
  let multi = meta?.related_multi_packs
  if (multi !== undefined && !(Array.isArray(multi) && multi.length === 0)) {
    throw new Error(
      "The map is one of several sheets (related_multi_packs). Convert one map per sheet",
    )
  }
  // Where the frames, the sheet size and the scale are: the root and its
  // `meta`, or the one sheet of the Phaser 3 form, `textures[0]`.
  let holder: Record<string, unknown> = map
  let sheetInfo = meta
  let sheetKey = "meta"
  if (phaser3) {
    let textures = map.textures
    if (!Array.isArray(textures) || textures.length === 0)
      throw new Error(`Not an atlas map: "textures" is not a list of sheets`)
    if (textures.length > 1)
      throw new Error(
        `The map lists ${textures.length} sheets (a multipack). Convert one map per sheet`,
      )
    if (map.frames !== undefined)
      throw new Error(`Not an atlas map: it states both "frames" and "textures"`)
    let only = textures[0]
    if (!isRecord(only)) throw new Error(`Not an atlas map: "textures[0]" is not an object`)
    sortNames(
      "The sheet",
      Object.keys(only),
      JSON_PHASER3_SHEET,
      false,
      sheetUnknown,
      "textures[0].",
    )
    holder = only
    sheetInfo = only
    sheetKey = "textures[0]"
  }
  let sheet: Size | undefined
  if (sheetInfo?.size !== undefined) {
    let size = readFields("The sheet", `${sheetKey}.size`, sheetInfo.size, ["w", "h"])
    if (!(size.w > 0 && size.h > 0)) {
      throw new Error(
        `The sheet size "${sheetKey}.size" must be { w, h } above zero, got ${show(size)}`,
      )
    }
    sheet = { w: size.w, h: size.h }
  }
  let given = holder.frames
  let list: [unknown, unknown][]
  let frameKeys = Array.isArray(given) ? JSON_ARRAY_FRAME : JSON_HASH_FRAME
  if (Array.isArray(given)) list = given.map((f) => [isRecord(f) ? f.filename : undefined, f])
  // The map's own keys and their values: a name is never looked up.
  else if (isRecord(given)) list = Object.entries(given)
  else throw new Error(`Not an atlas map: no "frames" object or list`)
  if (list.length === 0) throw new Error("The map has no frames")

  let frames: FrameTable = {}
  let seen = new Set<string>()
  let trimmed = 0
  let anchors = 0
  let durations = false
  let borders = false
  let polygons = false
  list.forEach(([rawName, f], index) => {
    let label = frameLabel(rawName, index)
    if (!isRecord(f)) throw new Error(`${label} is not an object`)
    let name = checkName(rawName, index, seen)
    sortNames(label, Object.keys(f), frameKeys, false, frameUnknown)
    let rotated = readFlag(label, f, "rotated")
    let trimmedFlag = readFlag(label, f, "trimmed")
    if (rotated === true) throw new Error(`${label} is rotated. Export the sheet without rotation`)
    let r = readFields(label, "frame", f.frame, ["x", "y", "w", "h"])
    let rect = { x: r.x, y: r.y, w: r.w, h: r.h }
    checkRect(label, rect, sheet)
    // Pixi's rule: a trim applies unless `trimmed` is false, when both
    // boxes are there. Its size is the rect's; spriteSourceSize.w/.h are
    // not read. TexturePacker and Aseprite write both boxes on every
    // frame, so one without the other is an error, not an untrimmed frame.
    let trim: Rect | undefined
    if (trimmedFlag === true) {
      for (let box of ["spriteSourceSize", "sourceSize"]) {
        if (f[box] === undefined) throw new Error(`${label} is trimmed but has no "${box}"`)
      }
    }
    if (
      trimmedFlag !== false &&
      (f.spriteSourceSize === undefined) !== (f.sourceSize === undefined)
    ) {
      let [stated, missing] =
        f.sourceSize === undefined
          ? ["spriteSourceSize", "sourceSize"]
          : ["sourceSize", "spriteSourceSize"]
      throw new Error(`${label} states "${stated}" without "${missing}"`)
    }
    if (trimmedFlag !== false && f.spriteSourceSize !== undefined && f.sourceSize !== undefined) {
      let crop = readFields(label, "spriteSourceSize", f.spriteSourceSize, ["x", "y"])
      let source = readFields(label, "sourceSize", f.sourceSize, ["w", "h"])
      trim = { x: crop.x, y: crop.y, w: source.w, h: source.h }
      checkTrim(label, rect, trim)
    }
    // Phaser's order: `anchor` (the Pixi and Phaser exporters), else
    // `pivot`; a fraction of the untrimmed box either way.
    let key = f.anchor !== undefined ? "anchor" : "pivot"
    let anchor: Point | undefined
    if (f[key] !== undefined) {
      let p = readFields(label, key, f[key], ["x", "y"])
      anchor = { x: p.x, y: p.y }
    }
    let entry = entryOf(rect, trim, anchor)
    if (entry.trim !== undefined) trimmed++
    if (anchor !== undefined) anchors++
    if (f.duration !== undefined) durations = true
    if (f.borders !== undefined || f.scale9Borders !== undefined) borders = true
    if (f.vertices !== undefined || f.verticesUV !== undefined || f.triangles !== undefined)
      polygons = true
    put(frames, name, entry)
  })

  let dropped: string[] = []
  let count = (value: unknown) =>
    Array.isArray(value) ? value.length : isRecord(value) ? Object.keys(value).length : 0
  if (count(map.animations) > 0) dropped.push(plural(count(map.animations), "animation"))
  if (count(meta?.frameTags) > 0) dropped.push(plural(count(meta?.frameTags), "frame tag"))
  if (count(meta?.slices) > 0) dropped.push(plural(count(meta?.slices), "slice"))
  if (durations) dropped.push("the frame durations")
  if (borders) dropped.push("the 9-slice borders")
  if (polygons) dropped.push("the polygon meshes")
  // The record stays in sheet pixels, which namedFrames divides by the
  // atlas size; a scale is lost only when it is not 1.
  if (sheetInfo?.scale !== undefined && readScale(sheetKey, sheetInfo.scale) !== 1)
    dropped.push(`the scale ${show(sheetInfo.scale)}`)
  for (let phrase of [
    unknownNames("frame field", frameUnknown),
    unknownNames("sheet field", sheetUnknown),
  ])
    if (phrase !== undefined) dropped.push(phrase)
  return { frames, trimmed, anchors, dropped, spreadable: 0 }
}

// One <SubTexture> as read, before the pivot spread.
type StarlingFrame = {
  name: string
  label: string
  rect: Rect
  trim: Rect | undefined
  pivot: Point | undefined
}

// An attribute as a number, the one way the XML path reads one:
// undefined when absent; an error when present and not a finite decimal.
function attrNumber(label: string, attrs: Record<string, string>, key: string): number | undefined {
  let value = attrs[key]
  if (value === undefined) return undefined
  let number = decimal(value)
  if (number === undefined)
    throw new Error(`${label}: "${key}" is not a finite number: ${show(value)}`)
  return number
}

// An attribute as a flag, the one way the XML path reads one: undefined
// when absent; "true" or "false" in any case, XML spacing around it
// allowed; anything else ("1", "yes", a typo, a no-break space) is an
// error, not "false".
function attrFlag(label: string, attrs: Record<string, string>, key: string): boolean | undefined {
  let value = attrs[key]
  if (value === undefined) return undefined
  let text = stripSpacing(value).toLowerCase()
  if (text === "true") return true
  if (text === "false") return false
  throw new Error(`${label}: "${key}" must be true or false, got ${show(value)}`)
}

function attrRequired(label: string, attrs: Record<string, string>, key: string): number {
  let value = attrNumber(label, attrs, key)
  if (value === undefined) throw new Error(`${label} has no "${key}"`)
  return value
}

// Two attributes that come together, the one way the XML path reads a
// pair (frameX and frameY, frameWidth and frameHeight, pivotX and pivotY):
// both numbers, or neither.
function attrPair(
  label: string,
  attrs: Record<string, string>,
  a: string,
  b: string,
): [number, number] | undefined {
  let first = attrNumber(label, attrs, a)
  let second = attrNumber(label, attrs, b)
  if (first === undefined && second === undefined) return undefined
  if (first === undefined || second === undefined)
    throw new Error(
      `${label} states "${first === undefined ? b : a}" without "${first === undefined ? a : b}"`,
    )
  return [first, second]
}

function readSubTexture(
  attrs: Record<string, string>,
  index: number,
  seen: Set<string>,
  unknown: Set<string>,
): StarlingFrame {
  let label = frameLabel(attrs.name, index)
  let name = checkName(attrs.name, index, seen)
  sortNames(label, Object.keys(attrs), STARLING_FRAME_ATTRIBUTES, true, unknown)
  if (attrFlag(label, attrs, "rotated") === true)
    throw new Error(`${label} is rotated. Export the sheet without rotation`)
  let rect = {
    x: attrRequired(label, attrs, "x"),
    y: attrRequired(label, attrs, "y"),
    w: attrRequired(label, attrs, "width"),
    h: attrRequired(label, attrs, "height"),
  }
  checkRect(label, rect, undefined)
  // Starling's rule: a trim applies when the untrimmed box has a size; a
  // frameWidth or frameHeight of 0 states no box, and the frame is
  // untrimmed. The offset frameX and frameY is a pair of numbers either
  // way, and only with a box; a box without an offset sits at (0, 0), as
  // Starling reads it. The crop offset is stored negated; `0 - x` keeps a
  // 0 a 0 and not -0.
  let trim: Rect | undefined
  let box = attrPair(label, attrs, "frameWidth", "frameHeight")
  let offset = attrPair(label, attrs, "frameX", "frameY")
  if (box === undefined) {
    if (offset !== undefined) {
      throw new Error(
        `${label} states "frameX" and "frameY" without "frameWidth" and "frameHeight"`,
      )
    }
  } else {
    let [bw, bh] = box
    if (bw < 0 || bh < 0)
      throw new Error(`${label} has the source box size ${bw} x ${bh}, which is below zero`)
    let [fx, fy] = offset ?? [0, 0]
    if (bw > 0 && bh > 0) {
      trim = { x: 0 - fx, y: 0 - fy, w: bw, h: bh }
      checkTrim(label, rect, trim)
    }
  }
  let pivot = attrPair(label, attrs, "pivotX", "pivotY")
  return {
    name,
    label,
    rect,
    trim,
    pivot: pivot === undefined ? undefined : { x: pivot[0], y: pivot[1] },
  }
}

// A run's name by Starling's rule, the text before a name's trailing
// digits (`walk_01` is in the run `walk_`), or undefined when the name
// does not end in digits after at least one character. Scanned back from
// the end: a pattern such as `^(.+?)\d+$` is quadratic in a long name
// that only nearly ends in digits.
function runName(name: string): string | undefined {
  let end = name.length
  while (end > 1 && isDigit(name.charCodeAt(end - 1))) end--
  return end < name.length ? name.slice(0, end) : undefined
}

function isDigit(code: number): boolean {
  return code >= ZERO && code <= NINE
}

// One string of the pivot spread's sweep: a run's name, with the index of
// the first frame that states a pivot for the run, or the name of a frame
// that states none, with its own index.
type SweepKey = { text: string; run: boolean; index: number }

// Starling's copy of an Animate run's pivot, in pixels: each frame that
// states no pivot takes the pivot of the first frame, in document order,
// that states one and whose run's name starts its name. Applies the copy
// when `apply`, and gives the number of frames it reaches either way.
//
// Starling loops over the pivots and, for each, over every frame, which is
// quadratic: half a minute on a crafted map of 100000 frames. Here the run
// names and the names without a pivot are sorted together and swept once.
// Every run name that starts a name sorts before it, and every string
// between the two starts with the run name too, so a stack of the run
// names that start the current string holds all of them when a name
// comes.
function spreadPivots(frames: StarlingFrame[], apply: boolean): number {
  let first = new Map<string, number>()
  frames.forEach((f, index) => {
    if (f.pivot === undefined) return
    let run = runName(f.name)
    if (run !== undefined && !first.has(run)) first.set(run, index)
  })
  if (first.size === 0) return 0
  let keys: SweepKey[] = [...first].map(([text, index]) => ({ text, run: true, index }))
  frames.forEach((f, index) => {
    if (f.pivot === undefined) keys.push({ text: f.name, run: false, index })
  })
  // A run name before a frame name equal to it, which it starts.
  keys.sort((a, b) =>
    a.text < b.text ? -1 : a.text > b.text ? 1 : Number(b.run) - Number(a.run),
  )
  // The run names that start the current string, each with the first
  // pivot frame of its run and the runs below it.
  let stack: { text: string; source: number }[] = []
  let reached = 0
  for (let key of keys) {
    while (stack.length > 0 && !key.text.startsWith(stack[stack.length - 1]!.text)) stack.pop()
    let top = stack[stack.length - 1]
    if (key.run) {
      let source = top === undefined ? key.index : Math.min(top.source, key.index)
      stack.push({ text: key.text, source })
    } else if (top !== undefined) {
      reached++
      if (apply) frames[key.index]!.pivot = frames[top.source]!.pivot
    }
  }
  return reached
}

/** A Starling (Sparrow) XML map: the attributes of its <TextureAtlas> and
 * of each <SubTexture>, in document order. Throws an Error naming the
 * frame that is wrong. */
export function starlingFrames(
  atlas: Record<string, string>,
  subTextures: Record<string, string>[],
  opts?: AtlasMapOptions,
): AtlasMapResult {
  // `atlas` (the root's attributes) states the sheet's file, imagePath,
  // and no size Starling reads: no rect check against the sheet here.
  // Any other root attribute is reported, not applied.
  let sheetUnknown = new Set<string>()
  let frameUnknown = new Set<string>()
  sortNames("The sheet", Object.keys(atlas), STARLING_SHEET_ATTRIBUTES, true, sheetUnknown)
  if (subTextures.length === 0) throw new Error("The map has no frames")
  let seen = new Set<string>()
  let read = subTextures.map((attrs, index) => readSubTexture(attrs, index, seen, frameUnknown))
  let spread = opts?.spreadPivots === true
  let reached = spreadPivots(read, spread)
  let frames: FrameTable = {}
  let trimmed = 0
  let anchors = 0
  for (let f of read) {
    // The pivot is in pixels of the untrimmed box; the anchor a fraction
    // of it. Both are finite, but the quotient can overflow (a pivot of
    // 1e300 over a box of 1e-300): the table holds finite numbers only.
    let box = f.trim ?? f.rect
    let anchor: Point | undefined
    if (f.pivot !== undefined) {
      // `+ 0`: a tiny negative quotient underflows to -0.
      anchor = { x: f.pivot.x / box.w + 0, y: f.pivot.y / box.h + 0 }
      if (!(Number.isFinite(anchor.x) && Number.isFinite(anchor.y))) {
        throw new Error(
          `${f.label}: the pivot (${f.pivot.x}, ${f.pivot.y}) over the ${box.w} x ${box.h} source box is not a finite fraction`,
        )
      }
    }
    let entry = entryOf(f.rect, f.trim, anchor)
    if (entry.trim !== undefined) trimmed++
    if (anchor !== undefined) anchors++
    put(frames, f.name, entry)
  }
  let dropped: string[] = []
  for (let phrase of [
    unknownNames("frame attribute", frameUnknown),
    unknownNames("sheet attribute", sheetUnknown),
  ])
    if (phrase !== undefined) dropped.push(phrase)
  return { frames, trimmed, anchors, dropped, spreadable: spread ? 0 : reached }
}

// The keys DragonBones writes in a texture atlas JSON: the sheet's root
// (its name, file and size; `scale` when the export scaled it) and each
// <SubTexture> entry, Starling's attributes as JSON numbers.
const DRAGONBONES_SHEET = vocabulary(["name", "imagePath", "width", "height", "scale", "SubTexture"])
const DRAGONBONES_FRAME = vocabulary(["name", "x", "y", "width", "height", "frameX", "frameY", "frameWidth", "frameHeight", "rotated"])

// A DragonBones number: absent (undefined), or a finite number; `+ 0` so a
// -0 reads as 0.
function dbNumber(label: string, f: Record<string, unknown>, key: string): number | undefined {
  let value = f[key]
  if (value === undefined) return undefined
  if (!finite(value)) throw new Error(`${label}: "${key}" must be a finite number, got ${show(value)}`)
  return value + 0
}

// Two DragonBones keys that come together: both numbers, or neither.
function dbPair(label: string, f: Record<string, unknown>, a: string, b: string): [number, number] | undefined {
  let first = dbNumber(label, f, a)
  let second = dbNumber(label, f, b)
  if (first === undefined && second === undefined) return undefined
  if (first === undefined || second === undefined) throw new Error(`${label} states "${first === undefined ? b : a}" without "${first === undefined ? a : b}"`)
  return [first, second]
}

/** A DragonBones texture atlas JSON map (`{ name, imagePath, width,
 * height, SubTexture: [...] }`, its entries Starling's attributes as JSON
 * numbers), already parsed. The trim follows Starling's rule (the crop
 * offset stored negated in frameX/frameY, a frameWidth or frameHeight of 0
 * states no box); DragonBones keeps pivots in the skeleton, so the table
 * has no anchors. Throws an Error naming the frame that is wrong. */
export function dragonBonesFrames(map: unknown, opts?: AtlasMapOptions): AtlasMapResult {
  // `opts` holds no rule for DragonBones: the pivot spread is Starling's,
  // and a DragonBones sheet states no pivots.
  void opts
  if (!isRecord(map)) throw new Error("Not an atlas map: the root is not a JSON object")
  let sheetUnknown = new Set<string>()
  let frameUnknown = new Set<string>()
  sortNames("The sheet", Object.keys(map), DRAGONBONES_SHEET, false, sheetUnknown)
  let list = map.SubTexture
  if (!Array.isArray(list)) throw new Error(`Not an atlas map: no "SubTexture" list`)
  if (list.length === 0) throw new Error("The map has no frames")
  let sheet: Size | undefined
  if (map.width !== undefined || map.height !== undefined) {
    let size = readFields("The sheet", "the root", { w: map.width, h: map.height }, ["w", "h"])
    if (!(size.w > 0 && size.h > 0)) throw new Error(`The sheet size must be above zero, got ${show(size)}`)
    sheet = size
  }
  let frames: FrameTable = {}
  let seen = new Set<string>()
  let trimmed = 0
  list.forEach((f: unknown, index: number) => {
    let label = frameLabel(isRecord(f) ? f.name : undefined, index)
    if (!isRecord(f)) throw new Error(`${label} is not an object`)
    let name = checkName(f.name, index, seen)
    sortNames(label, Object.keys(f), DRAGONBONES_FRAME, false, frameUnknown)
    let rotated = readFlag(label, f, "rotated")
    if (rotated === true) throw new Error(`${label} is rotated. Export the sheet without rotation`)
    let r = readFields(label, "SubTexture", f, ["x", "y", "width", "height"])
    let rect = { x: r.x, y: r.y, w: r.width, h: r.height }
    checkRect(label, rect, sheet)
    let trim: Rect | undefined
    let box = dbPair(label, f, "frameWidth", "frameHeight")
    let offset = dbPair(label, f, "frameX", "frameY")
    if (box === undefined) {
      if (offset !== undefined) throw new Error(`${label} states "frameX" and "frameY" without "frameWidth" and "frameHeight"`)
    } else {
      let [bw, bh] = box
      if (bw < 0 || bh < 0) throw new Error(`${label} has the source box size ${bw} x ${bh}, which is below zero`)
      let [fx, fy] = offset ?? [0, 0]
      if (bw > 0 && bh > 0) {
        trim = { x: 0 - fx, y: 0 - fy, w: bw, h: bh }
        checkTrim(label, rect, trim)
      }
    }
    let entry = entryOf(rect, trim, undefined)
    if (entry.trim !== undefined) trimmed++
    put(frames, name, entry)
  })
  let dropped: string[] = []
  if (map.scale !== undefined && readScale("the root", map.scale) !== 1) dropped.push(`the scale ${show(map.scale)}`)
  for (let phrase of [unknownNames("frame field", frameUnknown), unknownNames("sheet field", sheetUnknown)]) if (phrase !== undefined) dropped.push(phrase)
  return { frames, trimmed, anchors: 0, dropped, spreadable: 0 }
}
