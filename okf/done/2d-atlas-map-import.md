---
title: Convert TexturePacker and Starling atlas maps with sol tool 2d/atlas
description: Most sprite packs ship a TexturePacker JSON or Starling/Sparrow XML map, and nothing turns one into the record namedFrames takes, so every app writes its own parser; add a build-time sol tool that converts a map, pivots and trim included, into that record as an asset file. The runtime reads no packer format.
created: 2026-12-21
completed: 2026-12-22
---

# Convert TexturePacker and Starling atlas maps with sol tool 2d/atlas

## Symptom

2d's `namedFrames` (`packages/2d/src/frames.ts`) takes a
`{ name: [x, y, w, h] }` record. Sprite packs ship their sheet with a
packer's map instead: TexturePacker JSON (hash or array form) or
Starling/Sparrow XML (`<TextureAtlas><SubTexture name x y width height
.../>`). An app writes its own regex over the XML to get from one to the
other, and drops what the map carries beyond the rect: the pivot and the
trim.

## Decision: convert at build time, not at runtime

The map belongs to the art and does not change after export. Parsing it
in the app would ship a parser in every bundle, parse the same file at
every launch, and make each packer format part of the engine's surface,
with the input bounds that outside data needs. So the runtime keeps one
contract, the frame record, and the conversion is a `sol tool` that
writes that record as a file for the assets folder. The tool runs under bun on the
developer's machine. The asset build stage
([asset-build-stage](asset-build-stage.md)) lands in the same wave: the
app names the map itself (`assets/hero.xml`), a rule in the project's
`solidrt.assets` binds it to this tool, and the dev server and the build
run the converter and serve the record under that path; the app runs no
tool. The tool speaks the contract that stage defines
(`@solidrt/core/convert`, the wave's base commit).

## Prior art

Read in source on 2026-12-21: Pixi's `Spritesheet` (`_processFrames`),
Phaser's `JSONHash`, `JSONArray` and `AtlasXML` texture parsers, and
Starling's `TextureAtlas.parseAtlasXml`, the reference reader of the XML
format.

The formats:

- TexturePacker JSON, hash form: `{ frames: { "<name>": F }, meta }`.
  Array form: `{ frames: [ F + { filename } ], meta }`. `F` is
  `{ frame: {x,y,w,h}, rotated, trimmed, spriteSourceSize: {x,y,w,h},
  sourceSize: {w,h}, pivot?: {x,y} }`. The Pixi and Phaser exporters of
  TexturePacker write the pivot as `anchor`. `meta` has `image`, `size:
  {w,h}`, `scale`. Aseprite writes the same two forms.
- Starling/Sparrow XML: `<TextureAtlas imagePath>` with `<SubTexture
  name x y width height [frameX frameY frameWidth frameHeight] [pivotX
  pivotY] [rotated]/>`.

The shape the readers share:

| Fact | TexturePacker JSON | Starling XML | Readers |
|---|---|---|---|
| Rect in the sheet | `frame` | `x y width height` | all the same |
| Untrimmed size | `sourceSize` | `frameWidth frameHeight` | Pixi `orig`, Phaser `setTrim`, Starling `frame` |
| Crop offset in the untrimmed box | `spriteSourceSize.x/.y` | `-frameX`, `-frameY` (stored negative) | Pixi `trim`, Phaser `setTrim` |
| Trim applies when | `trimmed` is not `false` and the fields exist (Pixi); `trimmed` is true (Phaser) | `frameWidth > 0 && frameHeight > 0` (Starling); `frameX` exists (Phaser) | - |
| Pivot | `anchor`, else `pivot`: 0..1 of the untrimmed box (Phaser reads `anchor || pivot`; Pixi reads `anchor`) | `pivotX pivotY`: pixels in the untrimmed box (Starling) | Phaser's XML reader drops the pivot |
| Rotation | `rotated: true`, `frame.w/.h` are the upright size | `rotated="true"`, `width/height` are the size on the sheet | Pixi, Phaser and Starling draw it |
| Name | the key or `filename`, kept as written | `name`, kept as written | all the same |

All pivots and trims are top-left origin, y down, the same as our
texture pixel contract.

Two more facts from Starling's reader. It treats a pivot of (0, 0) as "no
pivot", because Starling's default pivot is the top-left corner. And
Adobe Animate writes `pivotX`/`pivotY` on the first frame of a run only
(`walk0001`), so Starling copies that pivot to every frame whose name
starts with the same text before the trailing digits and has no pivot.

Deviations, each a decision below: a rotated frame is an error (all three
readers draw it); the pivot copy for Animate runs is an option, not the
default; `meta.scale` is not applied (Pixi divides by it to get logical
units; our record stays in sheet pixels, which `namedFrames` divides by
the atlas size).

For the import model: Unity and Godot convert at import and keep the
imported form; Pixi and Phaser parse the map at load. The item's decision
above takes the first.

## Decisions

1. Chose one bun tool, `packages/2d/tools/atlas.ts`, over a pure mapping
   module `packages/2d/src/atlas-map.ts`, which is the build-time entry
   `@solidrt/2d/atlas-map` and is reached from no runtime entry (`.`,
   `./glsl`). Changed in the plan review (2026-12-21); this plan first
   kept the module private, because an entry makes each packer format an
   API of the engine. Reasons for the entry: 3d's converters are
   build-time entries (`@solidrt/3d/model`, `@solidrt/3d/splat`), and one
   concept has one shape in every package; the guardrail says the
   converters stay build-time libraries, so that a content server runs
   the same converter and an app whose content only the device sees may
   run one itself; and the tool's command line already makes the two
   formats a surface. The entry takes parsed input (a JSON value, XML
   attributes) and holds no parser.
2. Chose that the tool tells the format of the file it is given by
   content (first character `{` is JSON, `<` is XML; inside JSON,
   `frames` as an object is the hash form and as an array the array
   form); rejected the file extension because `.json` and `.xml` say
   nothing. This is the tool's check of its input, not how a file gets
   to the tool: the stage binds a tool by path pattern (its decision 2,
   which rejects binding by content as a guess), so a `.json` that a
   rule hands to this tool by mistake fails here with "Not an atlas
   map".
3. Chose the trim rule of Pixi for JSON (`trimmed` is not `false`, and
   `sourceSize` and `spriteSourceSize` exist) and of Starling for XML
   (`frameWidth` and `frameHeight` above zero), and to leave the trim
   out of the record when it is the identity (offset 0, source size equal
   to the rect); rejected Phaser's `Math.abs(frameX)` because it hides a
   positive `frameX`, which is a crop outside its source box: that is an
   error here.
4. Chose `anchor`, else `pivot`, for JSON (Phaser's order) and `pivotX`,
   `pivotY` divided by the untrimmed size for XML, both written as the
   entry's `anchorX` and `anchorY` (the names of
   texture-anchor-and-frame-pivot; "pivot" stays the word for what a
   map states); they are written only when the map states a pivot.
   Rejected Starling's "(0, 0) means none": there it is the
   default, here the default is the center, so a stated (0, 0) stays
   (0, 0).
5. Chose to make Starling's pivot copy for Animate runs an option,
   `--spread-pivots`, off by default, with a hint line when the map has
   the pattern (a pivot on a name with trailing digits, none on the
   other names of that run); rejected on-by-default because it is a rule
   over names, and the tool does not guess; rejected leaving it out
   because an Animate export then draws frame 1 anchored and the rest
   centered.
6. Chose to reject a rotated frame with an error that names the frame
   and says to export without rotation (the item's decision; kept).
7. Chose to read the one sheet of TexturePacker's "Phaser 3" form
   (`textures: [{ image, size, scale, frames }]`, its `frames` read as
   the root's are, a list or a hash, its `size` as the sheet size, its
   `scale` as `meta.scale` is), and to reject a multi-sheet map (a `textures` list of more than
   one sheet, or a non-empty `meta.related_multi_packs`) with an error
   that says to convert one map per sheet; rejected writing several
   records from one run because a record belongs to one atlas, and the
   stage's rule is one source, one output. Which of the two forms of
   `frames` TexturePacker writes in a sheet of this form is not verified
   (no export or reader of the form is in the tree), so both are read.
8. Chose to keep frame names as written (`hero.png` stays `hero.png`),
   as Pixi, Phaser and Starling do; rejected stripping extensions
   because two frames can differ only in the extension, and the packer
   has its own option for it. A name that occurs twice is an error.
9. Chose to leave out what the record has no place for: `meta.scale`,
   `duration`, `animations`, `meta.frameTags`, `meta.slices`, 9-slice
   borders, polygon `vertices`/`verticesUV`/`triangles`, and every frame
   or sheet name the reader does not know (rule 8). The tool prints one
   line that names the kinds it dropped and counts the unknown names,
   the first three quoted; nothing is dropped without a word. Rejected
   growing the record: animations and 9-slice are not frame geometry.
10. Chose to check each rect against the sheet size when the map states
    one (`meta.size`, or the Phaser 3 form's `textures[0].size`), so a
    map that does not match its sheet fails at build time. Starling's
    reader reads no sheet size. Whether TexturePacker's Starling export
    writes `width` and `height` on `<TextureAtlas>` is unverified (no
    export of it and no documentation of the format is in the tree);
    a root `width` or `height` is reported by rule 8, not applied.
11. Chose the output file `<map name>.frames.json` in the current
    directory, `-o` for another path: the same default rule as
    `3d/model` and `3d/splat`. Rejected "next to the map" because a
    JSON map `hero.json` in the current directory must not be at risk,
    and because one rule for all tools is easier. The `.frames.json`
    suffix keeps the record apart from a packer's `hero.json`.
12. Chose that the app names the map and reads the table as an asset:
    `namedFrames(atlas, await file("assets/hero.xml").json())`, with
    the rule `{ "match": "assets/sprites/*.xml", "tool": "2d/atlas" }`
    in `solidrt.assets.files`. This is the path the docs teach. The hand-run
    form (decision 11, then `file("assets/hero.frames.json").json()`)
    is the primitive under the stage and the way to not use it, as
    `sol tool 3d/model` is for models. Rejected documenting a JSON
    `import`: it inlines the table into the bundle. Cost: the frame
    names are not a checked key union; AGENTS.md already documents that
    for a `Record<string, ...>` table.
13. Chose `Bun.XML.parse` for the XML, pending the maintainer (question
    below); rejected a regex or a hand-written parser (the item), and a
    flux `flux:xml` module (an XML parser in the runtime for a build
    tool).
14. Chose to bound the input: the file size is checked before the read
    against `MAX_MAP_BYTES` (knob `--max-bytes`), and an XML map with a
    `<!DOCTYPE` is rejected, which removes entity expansion (checked:
    `Bun.XML.parse` expands internal entities). An atlas map never
    carries a DOCTYPE.
15. Chose the tool's place in the stage (plan review, 2026-12-21, on
    the contract of asset-build-stage): `packages/2d/tools/atlas.tool.json`
    is `{ "convert": 1, "writes": "frames" }` with no `sources`, because
    `.xml` and `.json` have no single meaning in an app (the stage's
    decision 3); a project rule binds the tool. The `--convert` form
    reads the request, takes the options `spreadPivots` (boolean) and
    `maxBytes` (number), rejects any other key with
    `checkConvertOptions`, writes the table to the request's `output`,
    and reports no input besides the source. Rejected: a claim by
    content ("is this file mine"), which this plan first asked the
    stage for.
16. Chose not to write hull meshes into the table. Rejected the
    stage plan's first suggestion (the converter writes the hulls when
    the sheet is beside the map): a hull needs the sheet's decoded
    pixels, the decoder at build time is flux's, and this tool is a bun
    tool because of its XML parser; the bake goes with the texture tool
    of `gpu-compressed-textures` (decision 17 of asset-build-stage).
17. Chose the shared declaration `@solidrt/cli/tool-env` (the base
    commit, decision 19 of asset-build-stage) for the node surface;
    rejected a `packages/2d/tools/node-env.d.ts` copy of 3d's. The
    shape of `Bun.XML.parse` that the tool uses is declared in
    `atlas.ts` itself: it is this tool's alone.

## Decisions that need the maintainer

**The XML parser: a built-in of bun, or a new npm dependency.** The item
asks for "a proven, maintained npm parser" as a new dependency of
`@solidrt/2d`. The pinned bun (1.4.5, `.bun-version`) has `Bun.XML.parse`
built in, documented, new in bun 1.4.0 (2026-08-20). Checked here on
1.4.5: it is strict (no lenient mode; an unclosed tag, a duplicate
attribute, an unquoted value, text after the root and an undeclared
entity each throw a `SyntaxError` with a message; 200000 nested elements
throw a `RangeError`), it decodes UTF-8, UTF-16 and ISO-8859-1 bytes, and
`{ compact: false }` gives a plain element tree. The npm candidates
(registry and download counts read 2026-12-21):

| Package | Version, date | Licence | Deps | Unpacked | Weekly downloads | Note |
|---|---|---|---|---|---|---|
| `@xmldom/xmldom` | 0.9.12, 2026-08 | MIT | 0 | 440 KB | 102 M | DOM (`DOMParser`), the shape Phaser's reader uses; one maintainer; 0.x |
| `fast-xml-parser` | 5.12.1, 2026-11 | MIT | 6 | 1.3 MB | 118 M | object output; one maintainer; six small dependencies |
| `sax` | 2.0.0, 2026-12-18 | BlueOak-1.0.0 | 0 | 773 KB | 148 M | SAX events; 2.0.0 is three days old |
| `saxes` | 6.0.0, 2021-11 | ISC | 1 | 164 KB | 185 M | strict SAX, used by jsdom; no release since 2021 |
| `htmlparser2` | 12.0.0, 2026-03 | MIT | 4 | 235 KB | 157 M | lenient by design, does not reject malformed XML |
| `txml` | 6.0.4, 2026-12 | MIT | 0 | 149 KB | 0.4 M | small user base |
| `xml2js`, `xml-js` | 2023, 2019 | MIT | sax | - | - | not maintained |

Recommendation: `Bun.XML.parse`. The tool runs under bun and nowhere
else, the tree already holds bun at an exact pin, and no package is then
installed into every app that uses `@solidrt/2d` for a tool most apps
never run. Its cost: the parser is four months old, and the XML path of
the tool needs bun 1.4 or later (the tool says so when `Bun.XML` is
missing). If the maintainer wants the longer track record, the second
choice is `@xmldom/xmldom` pinned at exactly 0.9.12 in `dependencies` of
`@solidrt/2d`: no dependencies, MIT, and the whole conversion then also
runs in the flux tests. The mapping module takes parsed attributes, not
XML text, so the choice touches one function of the tool. The plan goes
ahead with `Bun.XML.parse`. Seen again in the plan review on bun
1.4.5: `Bun.XML.parse(text, { compact: false })` returns
`{ name, attributes, children }` per element.

**The build-time entry `@solidrt/2d/atlas-map` (decision 1).** It adds
a public entry to `@solidrt/2d` with two functions and three types. The
other choice keeps the mapping module private and the tool as the only
surface; then 2d and 3d differ on whether a converter is a library, and
`2d-skeletal-sprites` follows whichever is chosen here. Recommendation:
the entry.

## Design

No GPU work, so no entry of `okf/notes/gpu-driver-faults.md` applies. No
runtime code: nothing here is imported by `packages/2d/src/index.ts`.

### The command

```
sol tool 2d/atlas <map> [-o <out.frames.json>] [--spread-pivots] [--max-bytes <n>]
```

- `<map>`: a TexturePacker JSON map (hash or array form) or a
  Starling/Sparrow XML map.
- `-o`, `--output`: the record's path. Default: the map's base name
  without its extension, plus `.frames.json`, in the current directory.
- `--spread-pivots`: Starling's rule for Adobe Animate maps (decision 5).
- `--max-bytes`: the input size limit, default `MAX_MAP_BYTES` (16 MiB;
  a map of 10000 frames is about 2 MiB), a positive integer in decimal
  digits (no sign, spacing, exponent or `0x`: `Number` alone reads
  `0x10` and ` 1e3 `). The `--convert` form's `maxBytes` is a JSON
  number that is a positive integer.
- `-h`, `--help`: the usage. An unknown option or a missing value prints
  the error and the usage and exits 1, as `3d/splat` does.

On success it prints one line, and a second when it dropped something:

```
hero.frames.json: 24 frames, 18 trimmed, 24 with an anchor
  Not in the record: 3 animations, the frame durations, 1 frame attribute ("tag")
```

Every failure prints `<map>: <what is wrong>` and exits 1 without
writing the output. Messages are sentence-case. The entry errors name
the frame: `hero.xml: Frame 'arm_upper' is rotated. Export the sheet
without rotation.`

The stage's form is `atlas.ts --convert <request file>` (decision 15).
Both forms call one function. In that form the report lines go to
stdout (the stage prints them as progress), a failure is exit 1 with
the message on stderr, and the result file is
`{ "inputs": [], "consumed": [], "cache": [] }`. The rule an app
writes:

```json
"solidrt": {
  "assets": {
    "files": [
      { "match": "assets/sprites/*.xml", "tool": "2d/atlas", "options": { "spreadPivots": true } }
    ]
  }
}
```

### The record

The tool writes one JSON object, a `FrameTable`
(`{ "<name>": FrameEntry, ... }`), in the map's order, one frame per
line (a stable diff), with a final newline. `FrameEntry` and
`FrameTable` are the types `namedFrames` takes, owned by
[texture-anchor-and-frame-pivot](texture-anchor-and-frame-pivot.md) and
exported from `packages/2d/src/frames.ts`. The mapping module imports
them as types and builds its output `satisfies FrameTable`, so a change
of the entry breaks the tool's typecheck. This plan defines no record
type of its own. The owner's shape (aligned in the plan review; this
plan was first written against a `FrameRecord` with `pivot: { x, y }`):

```ts
/** One entry of the table namedFrames takes. Plain JSON. Atlas pixels,
 * top-left origin, y down. */
export type FrameEntry = {
  x: number; y: number; w: number; h: number
  /** 0..1 of the untrimmed box; values outside are valid. */
  anchorX?: number
  anchorY?: number
  /** Where the rect sits in its untrimmed box (x, y) and the size of
   * that box (w, h). Absent: the rect is the whole box. */
  trim?: { x: number; y: number; w: number; h: number }
}
export type FrameTable<K extends string = string> = Record<K, FrameEntry>
```

Example. The Starling entry `x=0 y=0 width=10 height=10 frameX=-10
frameY=-10 frameWidth=30 frameHeight=30 pivotX=15 pivotY=30` and the
TexturePacker entry `frame {0,0,10,10}, spriteSourceSize {10,10,10,10},
sourceSize {30,30}, pivot {0.5,1}` both give
`{"x":0,"y":0,"w":10,"h":10,"anchorX":0.5,"anchorY":1,"trim":{"x":10,"y":10,"w":30,"h":30}}`.

### The mapping module: `packages/2d/src/atlas-map.ts`

Pure TypeScript, no node, bun or flux import, so the flux tests run it.
It is the entry `@solidrt/2d/atlas-map` (`"./atlas-map":
"./src/atlas-map.ts"` in the package's `exports`, decision 1).
Placement: `packages/2d`, because the table is 2d's and the tool ships
with the package that owns its output (as `3d/model` does); not core,
because no second package reads packer maps. It lives in `src/`, not
`tools/`, because `sol tool` lists every `.ts` in `tools/` as a tool
(`isToolFile`, `packages/cli/src/tool/pick.ts`).

```ts
import type { FrameTable } from "./frames.ts"

/** What a conversion gives: the table, and what the map held that the
 * table has no place for (for the tool's report). */
export type AtlasMapResult = {
  frames: FrameTable
  trimmed: number
  /** Frames that got an anchor from a pivot the map states. */
  anchors: number
  dropped: string[]
  /** Frames a --spread-pivots run would give a pivot (0 when it ran). */
  spreadable: number
}

export type AtlasMapOptions = { spreadPivots?: boolean }

/** A TexturePacker JSON map, hash or array form, already parsed. */
export function texturePackerFrames(map: unknown, opts?: AtlasMapOptions): AtlasMapResult

/** A Starling map: the attributes of its <TextureAtlas> and of each
 * <SubTexture>, in document order. */
export function starlingFrames(
  atlas: Record<string, string>,
  subTextures: Record<string, string>[],
  opts?: AtlasMapOptions,
): AtlasMapResult
```

Both throw an `Error` whose message starts with the frame (`Frame
'<name>' ...`, or `Frame <index> ...` when it has no name); the tool
puts the file in front.

### How a map is read: the rules

Each rule holds at every site, in both formats where it applies, and
each has tests at every site it names.

1. **Numbers are finite.** Every number read from a map is finite, and
   so is every number derived from one. One reader per format does the
   check, and nothing reads a number another way: JSON `readFields` (an
   object of finite-number fields, read whole; the frame rect, both trim
   boxes, the pivot, the sheet size) and XML `attrNumber` (a decimal of at
   most `NUMBER_TEXT_MAX` characters, spacing around it allowed (rule 2),
   whose value is finite). The sheet's scale, the one JSON value a packer
   writes as a number or as text (`"1"`), is a finite number or decimal
   text by the same `decimal` reader (`readScale`). `1e999` passes the
   decimal pattern and `JSON.parse`; both read it as Infinity, so the
   finite check is separate from the pattern. The anchor of an XML frame
   is the pivot divided by its box, which can overflow (a pivot of 1e300
   over a box of 1e-300): the quotient is checked. The sums of the rect
   and trim checks add finite terms that are not negative (checked first)
   and compare them with a finite bound, so a sum that overflows fails
   the comparison and the frame is an error. The table holds finite
   numbers only, and never -0: both readers give a -0 of the map as 0
   (`value + 0`, in `decimal` and in `readFields`' copy), and so does
   the anchor quotient of an XML frame, which can underflow to -0 (a
   pivot of -5e-324 over a box of 4).
2. **Flags are true or false; spacing is XML's.** JSON `rotated` and
   `trimmed` are booleans when present (`readFlag`); XML `rotated` is
   `"true"` or `"false"` in any case, spacing around it allowed
   (`attrFlag`). Anything else (`"1"`, `"yes"`, `1`, a typo) is an
   error, never read as false. Spacing, wherever map text may have it
   (around a number or a flag, between elements, before the first
   character, inside the XML declaration), is XML 1.0's four
   characters: space, tab, CR and LF, which are JSON's whitespace too.
   One helper strips it, `stripSpacing` (`show.ts`); JS's `trim` and the
   pattern `\s` take more (a no-break space, U+3000, U+2028, U+2029, a
   byte order mark, VT, FF), so `x="&#xA0;1"` and
   `rotated="&#xA0;true"` are errors.
3. **Pairs are both or neither.** XML: one pair reader, `attrPair`, for
   `frameWidth`/`frameHeight`, `frameX`/`frameY` and `pivotX`/`pivotY`;
   half a pair is an error that names both. An offset pair without a box
   pair is an error; a box pair without an offset pair sits at (0, 0), as
   Starling reads it. JSON: a pair is an object read whole by
   `readFields`, and `spriteSourceSize` with `sourceSize` is the box pair
   (one without the other is an error unless `trimmed` is false).
4. **A Starling map holds only frames.** Every element child of the
   `<TextureAtlas>` root is a `<SubTexture>`, spelled so, and a frame
   holds no element. Any other element (`<x:SubTexture>`,
   `<subtexture>`, `<sprite>`, a `<group>`, an element inside a frame)
   is an error that counts them and names the first and the element it
   sits in; an error element is not looked into. Text other than XML
   spacing (space, tab, CR, LF), in the root or in a frame, is an error;
   a CDATA section is text. Comments and processing instructions are
   skipped by their kind.
5. **The XML tree is a typed node union.** `atlas.ts` declares the nodes
   `Bun.XML.parse(text, { compact: false })` gives on bun 1.4.5: an
   element `{ name, attributes, children }` (both always present, empty
   when there are none), text as a string, a comment `{ comment }`, a
   processing instruction `{ target, data }`. The walk narrows each
   node by kind (`typeof`, then `"name" in`, `"comment" in`, `"target"
   in`); a node of none of the four kinds is an error, not a node read as
   another.
6. **A key from the map is never looked up in an object.** The declared
   encoding is looked up in a `Map`; the hash form's names come with
   their values from `Object.entries`; names are checked for a repeat in
   a `Set`, and the table writes each as an own property. So
   `encoding="constructor"` is an unknown encoding, and a frame named
   `constructor` or `__proto__` is a frame.
7. **Quoting never throws, and a message is one line.** Every outside
   value in a message goes through `show` (a number as JS writes it,
   else its JSON, else `String`, cut), and `show` is total: a value
   neither JSON nor String can write (an array nested 100000 deep
   overflows the stack in both) is the fixed phrase `(a value that
   cannot be quoted)`. Outside text goes through `cut`, which `show`
   uses too: it cuts the text at `SHOWN_TEXT_MAX` characters and escapes
   the C0 controls, DEL, the C1 controls (NEL among them), U+2028 and
   U+2029 (`\n`, `\r`, `\t`, else `\uXXXX`), so a frame name with ESC,
   BEL or a newline neither drives the terminal nor forges a log line.
8. **A name is known, or it is reported.** Every attribute of a
   `<SubTexture>` is one of the names Starling's reader knows (`name`,
   `x`, `y`, `width`, `height`, `frameX`, `frameY`, `frameWidth`,
   `frameHeight`, `pivotX`, `pivotY`, `rotated`), and every attribute
   of `<TextureAtlas>` is `imagePath`; every field of a JSON frame is
   one the reader reads or reports by kind (`frame`, `rotated`,
   `trimmed`, `spriteSourceSize`, `sourceSize`, `anchor`, `pivot`,
   `duration`, `borders`, `scale9Borders`, `vertices`, `verticesUV`,
   `triangles`; `filename` in the array form), and every field of the
   root (`frames`, `textures`, `meta`, `animations`), of `meta` and of
   the Phaser 3 form's sheet is one it reads or that describes the
   export (`image`, `format`, `size`, `scale`; `app`, `version`,
   `smartupdate`, `layers`, `related_multi_packs`, `frameTags`,
   `slices`; in the Phaser 3 form the sheet's `image`, `format`, `size`
   and `scale` are `textures[0]`'s, not `meta`'s). Any other name is
   reported under "Not in the record": its kind (frame or sheet,
   attribute or field) counted, the first three quoted (`show`), JSON's
   with their place (`meta.mode`). A name equal to a known one except
   for its case, or in XML for a namespace prefix (`Rotated`, `PivotX`,
   `s:rotated`, `ImagePath`), is an error naming both: read as unknown,
   `Rotated="true"` would give an upright frame. One function,
   `sortNames`, applies the rule at the six sites (an XML frame, the
   XML root, a JSON frame, the JSON root, `meta` and `textures[0]`); the
   known names are Sets, the names by case a Map (rule 6).

The checks, each with a test:

- the root: `frames` is an object or an array (JSON); the root element
  is `TextureAtlas` (the tool checks it);
- a multi-sheet map (decision 7);
- a name: present, a non-empty string, not seen before;
- the rect: four finite numbers (rule 1), `x >= 0`, `y >= 0`, `w > 0`,
  `h > 0`; inside `meta.size` when the map has one. An empty,
  non-numeric, non-finite or longer than `NUMBER_TEXT_MAX` (32
  characters) XML attribute is an error (Starling's `parseFloat(...) ||
  0` would turn a typo into 0);
- rotation: a rotated frame is an error (decision 6); the flag is read
  by rule 2, where Pixi and Phaser read a truthy value;
- the trim: finite numbers (rule 1), read as pairs (rule 3); the crop
  lies inside its source box (`x >= 0`, `y >= 0`, `x + w <= sourceW`,
  `y + h <= sourceH`). In JSON, one of `spriteSourceSize` and
  `sourceSize` without the other is an error unless `trimmed` is false
  (TexturePacker and Aseprite write both on every frame). In XML, a
  `frameWidth` or `frameHeight` of 0 states no box (Starling's rule) and
  the frame is untrimmed, a negative one is an error, and
  `frameX`/`frameY` are a pair of numbers in both cases;
- the pivot: two finite numbers, a pair (rules 1 and 3); the anchor an
  XML pivot gives is finite (rule 1);
- the sheet's scale: a finite number or decimal text (rule 1);
- a name: known, reported, or a known name in another case or behind a
  namespace prefix, which is an error (rule 8).

No check reads outside text in more than linear time: the decimal
pattern matches each part once and runs on at most `NUMBER_TEXT_MAX`
characters, a run's name is found by a backward scan over the trailing
digits, and the pivot spread is one sorted sweep (below).

`spriteSourceSize.w/.h` are not read; the rect's size is the crop's
size (Pixi's rule). The pivot spread is one helper used by the Starling
path only, with Starling's name rule (the text before the trailing
digits, a prefix match, only frames without a pivot): each frame without
a pivot takes the pivot of the first frame, in document order, whose
run's name starts its name. Starling finds that with a loop over the
pivots inside a loop over the frames; here the run names and the names
without a pivot are sorted together and swept once with a stack of the
run names that start the current name.

### The tool: `packages/2d/tools/atlas.ts`

Runs under bun (no `.flux` suffix: it needs no runtime facility). Thin:
the arguments, the size check (`statSync` before the read), the read,
the decode, the format sniff, the parse, the call into the mapping
module, the write, the report. The decode follows XML 1.0 Appendix F (a
byte order mark or `<?` in UTF-16 decides, else the declaration: UTF-8,
US-ASCII, UTF-16, ISO-8859-1; any other is an error; JSON is UTF-8 or
UTF-16 by its mark), and a UTF decode is strict: bytes the encoding does
not allow end in `The map is not valid UTF-8` (or UTF-16), not in a
U+FFFD. XML: reject a `<!DOCTYPE` in the decoded text, then
`Bun.XML.parse(text, { compact: false })` on that same text, check the
root's name, read the root and each frame node by node (rules 4 and 5),
and hand the `attributes` of the root and of each `SubTexture` child to
`starlingFrames`. A missing `Bun.XML` ends
in `XML maps need bun 1.4 or later`. JSON: `JSON.parse` of the decoded
text. A parse failure of either prints the parser's message, cut, after
the file name; an option value of the `--convert` form is quoted cut as
well (`show`, `packages/2d/src/show.ts`).

The node surface (`node:fs` with `statSync`, `node:path`, `process`)
comes from `/// <reference types="@solidrt/cli/tool-env" />`, the one
declaration the base commit puts in the CLI (decision 17). `atlas.ts`
declares the shape of `Bun.XML.parse` it uses (`declare let Bun`, in
the module), with the node union of rule 5. The request and the options of the `--convert` form are
checked with `convertRequest` and `checkConvertOptions` of
`@solidrt/core/convert`.

### Files

- `packages/2d/src/atlas-map.ts`: new, the mapping module.
- `packages/2d/tools/atlas.ts`, `packages/2d/tools/atlas.tool.json`:
  new.
- `packages/2d/package.json`: `"tools/"` joins `files`; `"./atlas-map"`
  joins `exports`.
- `packages/2d/tsconfig.json`: `"exclude": ["tools"]`, with 3d's comment.
- `packages/2d/tests/atlas-map.test.ts`, `atlas-tool.test.ts`,
  `atlas-map-draw.test.tsx`, and `packages/2d/tests/fixtures/atlas/`.
- `packages/2d/AGENTS.md`: "Bringing a sprite pack in" under Atlases
  and frames (export without rotation, put the map under `assets/`,
  write the rule, `namedFrames` on the read; then the hand-run form),
  with a link to the stage's sentence in the CLI's `agents/assets.md`;
  a short "Maps that arrive at runtime" (the producer converts; a
  server runs the tool or `@solidrt/2d/atlas-map`); the tool in the
  package's tool list. `packages/2d/README.md`: the tool, one line.
- `docs/`: no page lists the `sol tool` tools today (checked by grep).
  asset-build-stage writes the page on assets and tools; this item adds
  the `2d/atlas` line to it, in Simplified Technical English, after
  that item is on the integration branch.

## Overlap with the wave

Aligned in the plan review of 2026-12-21; what each owner decided is
stated here as fact.

- **The frame table (texture-anchor-and-frame-pivot owns it).** It
  gives `FrameEntry` and `FrameTable` (shown under "The record"), and
  meets what this item needs from it:
  1. an exported, named entry type that is plain
     JSON, so the tool can write it and `file(...).json()` can feed it
     to `namedFrames` with no conversion;
  2. object fields, not a tuple, for the rect: a table from a JSON
     source types its arrays as `number[]`, which a tuple type rejects;
  3. the anchor (`anchorX`, `anchorY`, flat) normalized to the
     untrimmed box, top-left origin, y down, values outside 0..1 valid;
  4. the trim as the crop's offset in the untrimmed box plus that box's
     size, in sheet pixels;
  5. `namedFrames` rejecting a rect that lies outside the atlas, which
     is how a record converted for another sheet shows at runtime
     (`extrudeRects` already has this check);
  6. `extrudeRects` taking and returning the same table, so a
     converted table goes through the mip extrude with its anchors and
     trims.
  The field names live in one place here, the two `FrameEntry` literals
  of `atlas-map.ts`.
- **The tool contract (asset-build-stage owns it; the wave's base
  commit holds it).**
  1. One source file in, one output out, served under the source's
     path (the app names `assets/hero.xml` and reads the table).
  2. The stage binds by path pattern and not by content. This tool
     declares no default pattern; a project rule binds it (decision
     15). Its look at the first bytes is its own input check.
  3. A per-file option is the rule's `options` (`spreadPivots`,
     `maxBytes`); the stage puts them in the key with the source's
     hash.
  4. The contract is a process protocol: the bun host, exit code 0 or
     the message on stderr.
  This item needs the base commit only, not the stage: the `--convert`
  form is tested with a request file. Its one wait on the stage item is
  the `docs/` line (see "Files").
- **The tools' environment declaration.** One file,
  `@solidrt/cli/tool-env`, in the base commit; no `node-env.d.ts` in 2d
  (decision 17).
- **Atlas meshes at bake time** (asset-build-stage, "a third
  consumer"): not in this wave and not in this tool (decision 16).
- **3d-gltf-parse-out-of-runtime**: the same rule for models. Both
  guides link the one sentence the stage item writes in the CLI's
  `agents/assets.md`.
- **2d-skeletal-sprites** (the next wave): its rig bake is a second
  tool of `@solidrt/2d` under `packages/2d/tools/`. This item adds what
  both need: the `files` entry and the tsconfig exclude. Its readers
  follow decision 1 here (a build-time entry).

## Tests

- `packages/2d/tests/atlas-map.test.ts` (flux, `flux:test`): the
  mapping module on parsed input. The hash form, the array form and the
  Starling attributes of one sheet give the same table; the worked
  example above; trim left out when identity; `trimmed: false` ignored;
  `anchor` before `pivot`; a stated (0, 0) pivot kept; the pivot spread
  on and off, and the `spreadable` count; the dropped kinds. One test
  per error in the list of the Design section, each checking that the
  message names the frame. One test per reading rule, over every site it
  names: `1e999` and `-1e999` in each numeric attribute and JSON field
  (the sheet size and the scale included), a pivot over a tiny box, sums
  that overflow; the scale as `"0x1"`, `""`, `true`, `[1]`; `rotated` as
  `"1"`, `"yes"`, `""`, a typo; each half of each pair; names
  `constructor`, `toString`, `__proto__` in the hash form; a value nested
  100000 deep at four quoting sites; unknown names reported (counted,
  three quoted, cut and escaped) and each case or prefix variant of a
  known name an error, at every site of rule 8; a no-break space,
  U+3000, U+2028, U+2029, a byte order mark, VT and FF around a number,
  a flag and the scale; ESC, BEL, a newline, DEL, NEL and U+2028 in a
  name and a value, escaped in every message; -0 in XML attributes,
  JSON fields and an underflowing anchor quotient, read as 0. The module is imported through the entry's
  path, so the test also shows that the entry loads on the bare flux
  binary.
- `packages/2d/tests/atlas-tool.test.ts` (flux, through
  `flux:subprocess`): runs `bun tools/atlas.ts` on the fixtures (a test
  runs in its package's directory). The three fixture maps each write a
  file equal to the fixture `hero.frames.json`; the default output
  name; the `--convert` form with a request file in a temporary
  directory (the output equals the fixture, the result file holds three
  empty lists, the option `spreadPivots` is applied, an unknown option
  key exits 1 and names the key); `atlas.tool.json` passes
  `toolDeclaration` and has no `sources`; the XML fixture holds a comment
  and a processing instruction inside the root and inside a frame (rule
  5); a rotated map, a malformed XML (unclosed tag), a malformed
  JSON, a DOCTYPE, a file over `--max-bytes`, a missing file, invalid
  bytes for the encoding, a declared encoding named `constructor`,
  `__proto__`, `toString` or `hasOwnProperty`, an element other than a
  frame (`<group>`, `<SUBTEXTURE>`, `<x:SubTexture>`, `<sprite>`, a
  frame inside a frame), text or CDATA in the root or a frame, `1e999`
  in XML and JSON, an overflowing anchor, `rotated="1"`, half a pair and
  a JSON value nested 100000 deep each exit 1, name the
  file on stderr and write no output; crafted maps (a 400000-digit
  attribute, a pivoted name that nearly ends in digits, 100000 frames of
  pivoted runs) convert or fail within a named bound. The bounds are
  one-sided and far from both sides: two thirds of the run's timeout
  (20 s) in the tool test, 20 s in the module test, where the linear
  forms take up to a quarter of a second (bun) and a second (flux) on a
  desktop and the quadratic forms they replace take from half a minute
  (bun, the spread) to hours; a slower runner only widens the gap on the
  quadratic side. Unknown attributes of a frame and of the root named in
  the report; a JSON and an XML frame name with control characters
  printed as one escaped line of stderr; a no-break space, U+3000 and
  U+2028 around an XML value an error; `--max-bytes` given as `0x10`,
  `1e3`, ` 1e3 `, `+16`, `1.5`, `0` and others an error, and `maxBytes`
  as `"16"`, `0`, `-16`, `1.5` or `true`. The spread is bounded in the module test as well,
  where its quadratic form takes about five minutes. Rejected: a ratio of
  two sizes (N against 2N), which a load spike in either run of a shared
  runner flips. No runtime entry
  bundles the mapping module: the test reads bun's module path comments
  (`// src/atlas-map.ts`, `// src/show.ts`) in each runtime entry's
  bundle, with an entry that imports one function as the control.
  Outputs go to the test's sandbox and are removed in a `finally`.
- `packages/2d/tests/atlas-map-draw.test.tsx` (app test, on the dev
  client): a sheet built in code with two trimmed frames of one
  animation and one pivoted part; the fixture record through
  `namedFrames` into a sprite layer. A marker texel of the animation
  stays on the same view pixel in both frames, and the pivoted part's
  pivot texel lands on the sprite's position. This test needs the
  anchor item's runtime.
- Fixtures: `packages/2d/tests/fixtures/atlas/hero.json`,
  `hero-array.json`, `hero.xml`, `hero.frames.json`, hand-written with
  neutral names and numbers, in each packer's real layout.

Commands: `bun run sol test packages/2d` (needs `make -C flux flux` and
`make client`), `bun run sol check packages/2d/tools/atlas.ts`, `bun run
sol check` at the root for the test files, `bun scripts/audit.ts` on the
staged change. Never `make test`.

## Device runs and measurements

None. The tool runs on the developer's machine, and the item adds no
runtime code and no per-frame path. The draw test runs on the desktop
dev client in its headless test mode. The tool test spawns `bun`, so it
runs on every platform CI runs the flux tests on; the implementer
checks the first CI run on Windows (the spawn of `bun` by name).

## Done looks like

- `sol tool` lists `2d/atlas`; `sol tool 2d/atlas --help` prints the
  usage.
- The three fixture maps (TexturePacker hash, TexturePacker array,
  Starling XML) of one trimmed and pivoted sheet convert to the same
  `hero.frames.json`.
- That record draws through `namedFrames` in a sprite layer with the
  animation aligned and the part anchored (the draw test).
- A rotated frame, a multi-sheet map, a malformed map, a DOCTYPE and an
  oversized file each end in exit 1 with a message that names the file,
  and the frame where there is one. No output is written.
- No file that the runtime entries of the package (`.`, `./glsl`)
  reach imports `atlas-map.ts`; `@solidrt/2d/atlas-map` resolves and
  loads without the runtime.
- The tool converts through the contract: `--convert` with a request
  file writes the table and the result file.
- 2d's AGENTS.md says how to bring a sprite pack in, with the map
  named under `assets/` and the rule.
- The tests above pass, `sol check` and the audit script report clean,
  the item moved to `okf/done/` and the index is regenerated.

## Steps

1. After the anchor item lands in the lane: import its `FrameEntry` and
   `FrameTable` (the field names are already those of this plan).
2. `packages/2d/src/atlas-map.ts` with `texturePackerFrames`, and its
   tests (the JSON half of `atlas-map.test.ts`).
3. `starlingFrames` and the pivot spread, with their tests.
4. The fixtures; `packages/2d/tools/atlas.ts` on
   `@solidrt/cli/tool-env`; the `files` and `exports` entries and the
   tsconfig exclude; `atlas-tool.test.ts`. Plant one failing
   expectation first to see the subprocess test fail.
5. `atlas-map-draw.test.tsx`.
6. `atlas.tool.json` and the `--convert` form, on the base commit's
   `@solidrt/core/convert`; their cases in `atlas-tool.test.ts`.
7. AGENTS.md and README.md; `sol check`, the audit script. The `docs/`
   line after asset-build-stage is on the integration branch (the lane
   rebases there for it); then move the item to `okf/done/` and
   regenerate the index.

## Findings

- A flux test under `sol test` runs in its package's sandbox,
  `<package>/.solidrt-data/test/data` (the cwd, emptied before every
  engine), not in the package directory. A test that needs the package's
  own files by absolute path (a tool to spawn, fixtures outside
  `assets/`) finds the package three folders up and checks its
  package.json name (`tests/atlas-tool.test.ts`). flux:fs has no
  directory removal and no temporary directory, so a test that writes
  files uses the sandbox itself and removes each file in a `finally`.
- `JSON.parse` keeps the last of two equal keys without a word, so a
  TexturePacker hash map that names a frame twice reaches the mapping
  module with one frame. Only the array form and the XML can be checked
  for a name twice.
- A JS object lists integer-like keys first, in ascending order: a frame
  named `7` comes ahead of `walk` in the table file and in namedFrames'
  result, whatever the map's order. Every other name keeps the map's
  order.
- The mapping module writes each frame as an own property
  (`Object.defineProperty`), so a frame named `__proto__` is a frame of
  the table. `namedFrames` in frames.ts assigns `out[name] = frame`,
  which for that one name sets the result's prototype instead of a key
  (`Object.keys` then omits it).
- `Number()` reads `""`, `" "`, `"0x10"` and `"Infinity"` as numbers;
  the XML attributes are matched against a decimal pattern first, so
  those are errors, not 0 or 16.
- Seen on bun 1.4.5: `Bun.XML.parse(text, { compact: false })` gives
  the root element as `{ name, attributes, children }`, `attributes` and
  `children` always present (empty when there are none), and four kinds
  of child: an element of the same shape, text as a string (spacing
  between elements included; a CDATA section and decoded entities join
  the text), a comment as `{ comment }` and a processing instruction as
  `{ target, data }`. Comments and processing instructions outside the
  root are not given. It expands an internal entity declared in a
  DOCTYPE (hence the DOCTYPE check before it). A walk that takes every
  non-string child for an element crashes on the first comment
  (`<!-- ... -->`), which packers write.
- Decision 7 is widened (fix round, 2026-12-22): TexturePacker's
  "Phaser 3" export writes `textures: [{ image, size, scale, frames }]`
  for one sheet too, so a `textures` list of one sheet is read (its
  `frames` as the root's, a list or a hash (decision 7), its `size` as
  the sheet size, its `scale` as `meta.scale` is). A list of more than one sheet, and
  `related_multi_packs`, stay errors that say to convert one map per
  sheet.
- `Bun.XML.parse` on bytes detects the encoding itself (a BOM, `<?` in
  UTF-16, the declaration), so a DOCTYPE check on a text decoded another
  way can miss what the parser then expands (a UTF-16 map without a BOM
  that declares UTF-16). Given a string, it parses that string and
  ignores the declaration's encoding (checked on 1.4.5). The tool decodes
  once, as XML 1.0 Appendix F says (a BOM or `<?` in UTF-16 decides, else
  the declaration: UTF-8, US-ASCII, UTF-16, ISO-8859-1; any other is an
  error), and checks and parses that one text. ISO-8859-1 is decoded
  byte for byte: `TextDecoder("iso-8859-1")` is windows-1252 (WHATWG),
  which differs in 0x80 to 0x9F.
- Fix round 2 (2026-12-22): two patterns of the first version were
  quadratic on a crafted map of 400 KB, `^[+-]?(\d+\.?\d*|\.\d+)...$`
  on a long digit attribute that ends in a letter (8 s for 80000 digits)
  and `^(.+?)\d+$` on a pivoted name that nearly ends in digits (past
  40 s), and Starling's nested pivot spread took half a minute or more on 100000 frames
  (7 MB, under the default `--max-bytes`). All three are linear now (see
  the Design section). `TextDecoder` without `fatal` turned invalid bytes
  into U+FFFD in a frame name without a word. A tree-shaken bundle keeps
  only the strings of the functions it uses, so a marker string of one
  function does not show that the module is in a bundle; bun's module
  path comment does.
- `Number("1e999")` and `JSON.parse("1e999")` give Infinity, and the
  decimal pattern accepts the text, so a finite check after the read is
  what rejects it. `JSON.stringify` writes Infinity and NaN as `null`:
  a message that quoted the object would say the map holds null, so the
  JSON reader names the field and `show` writes a number with `String`.
  `JSON.stringify` and `String` of an array nested 100000 deep both
  throw (stack overflow), in bun and in flux; `JSON.parse` in bun reads
  it.
- Measured on a Ryzen 9 5900X (release builds): the 100000-frame spread
  map converts in about 0.2 s in the tool (bun) and 1 s in the module on
  flux; Starling's nested spread on the same names takes about 46 s on
  bun and 325 s on flux (timed over 500 of the 50000 pivots and scaled).
- Fix round 3 (2026-12-22): a frame attribute the reader did not know
  was skipped without a word, so `Rotated="true"`, `PivotX` and
  `s:rotated="true"` converted as an upright frame with no pivot (rule
  8). Bun 1.4.5 gives an attribute's name as written, its namespace
  prefix included (`s:rotated`), and a character reference in a value
  decoded (`&#xA0;`, `&#10;`). JS's `trim` strips a no-break space,
  U+3000, U+2028 and a byte order mark, so `x="&#xA0;1"` read as 1
  (rule 2). `JSON.stringify` escapes the C0 controls but leaves DEL,
  the C1 controls and U+2028/U+2029 raw, and `cut` printed names raw:
  a frame name with ESC, BEL and a newline wrote a second, forged line
  into stderr (rule 7). `Number("-0")`, `JSON.parse("-0")` and a
  negative quotient that underflows give -0 (rule 1). `Number` read
  `--max-bytes 0x10` as 16 and ` 1e3 ` as 1000.
- The parsers' messages quote the input unbounded: bun's XML parser puts
  a 200000-character element or entity name in full into its message
  (JSON.parse cuts its own). The mapping module and the tool quote every
  outside value through one cut, `packages/2d/src/show.ts`, a build-time
  module of the package that no entry exports.

### Consolidation (2026-12-22, the wave audit)

The quoting helper is one, in `@solidrt/core/convert` (`show`, `cut`,
`plural`, `isRecord`), built from `packages/2d/src/show.ts`, which is
gone; `stripSpacing` stays in 2d as `src/map-text.ts`, and the bundle
guard looks for that module. The tool reads its options with the
contract's readers (`booleanOption`, `positiveIntegerOption`). Its
converting form prints no source in front of a failure or of its
report (the stage puts the source's path there); a request file that is
not one is named, as the other file it is, as in every tool. The
hand-run form reads `--max-bytes` with `countFlag`, and the map's bound
and a missing map print `checkSourceSize`'s wording (`The map does not
exist`, `... over the limit of <n> (--max-bytes)`). An XML map needs bun
1.4 or later (2d AGENTS.md, docs/guides/assets.md).
