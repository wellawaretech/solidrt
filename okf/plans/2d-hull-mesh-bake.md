---
title: Bake 2d hull meshes at build time
description: A hull atlas builds each frame's convex mesh on the device when frames are cut (about two seconds for a 2048 sheet on an Adreno 610), and a sheet shipped as KTX2 has no RGBA pixels on the device to build it from; the plan is a flux tool, 2d/hull, that reads the sheet and writes each frame's mesh into the frame table or the grid table (bound by a rule, or chained after 2d/atlas with `then`), and an atlas created with mesh "table" that takes those meshes and builds no coverage. The build from pixels stays for sheets made on the device.
created: 2026-12-21
---

# Bake 2d hull meshes at build time

Added to wave 1 (wave-asset-conversion) on 2026-12-21, by the
maintainer's call on the wave's question 7. The review of the wave had
recommended leaving it to `gpu-compressed-textures`.

## Symptom

A hull atlas (`mesh: "hull"`,
[2d-sprite-hull-meshes](../done/2d-sprite-hull-meshes.md)) builds a
coverage mask of the whole sheet and a convex mesh per frame when frames
are cut (`packages/2d/src/frames.ts`). On an Adreno 610 tablet a
2048-square sheet takes about a second for the coverage mask and another
for 256 frames, at every launch. Unity and TexturePacker build this mesh
at import.

Two more reasons it belongs at build time:

- `createAtlas` builds its coverage from RGBA pixels. A sheet shipped as
  a KTX2 ([gpu-compressed-textures](../backlog/gpu-compressed-textures.md))
  has no RGBA pixels on the device, so a compressed sheet cannot have
  hull meshes at all today.
- The guardrail "Keep the runtime small: convert outside it": the mesh is
  a fact about the art, computed from the same pixels on every launch.

## What the review of the wave found (input for the plan)

- A hull needs the sheet's decoded pixels. The decoder the tree has at
  build time is flux's (`flux:image`), so the bake is a flux tool. The
  atlas map converter (`2d-atlas-map-import`) is a bun tool, because its
  XML parser is bun's; the two stay separate tools.
- The bake needs the frame rects as well as the image. A sheet with a
  frame table (from the atlas converter, or written by hand) has them; a
  sheet cut by a `grid` call in app code does not. The plan decides how
  a grid sheet is covered (a declared grid in the rule, or runtime only).
- The stage binds one tool to a source by path pattern and writes one
  output per source, and a tool reports `inputs` (read) and `consumed`
  (not shipped) separately. The plan decides which file is the source of
  the bake and where the meshes land (a mesh field on `FrameEntry`, in
  the table the converter writes, or a file of its own).
- `createAtlas` gains a form that takes baked meshes and builds no
  coverage. The runtime path that builds meshes from pixels stays only
  if the plan finds a case that needs it.

## What exists (checked in the code)

- `createAtlas(image, { mesh: "hull" })` builds the coverage mask at
  once and keeps it on the atlas (`Atlas.mesh = { kind: "hull",
  coverage }`, `packages/2d/src/atlas.ts`). `frameOf` in `frames.ts`
  calls `hullMesh` for every frame that `grid`, `namedFrames` and
  `fullFrame` cut.
- A layer is a hull layer when one of its atlases has `mesh`
  (`hasMeshAtlas`). That is fixed when the layer is created, before any
  frame exists, so the atlas must say it; a frame cannot.
- A mesh is at most `MESH_VERTICES` (8) points on a lattice of
  `MESH_LATTICE` (255) steps over the frame rect, a strictly convex
  ring, packed into `MESH_FLOATS` (6) floats (`sprite-mesh.ts`,
  `packMesh`). It is in fractions of the frame rect, so it does not
  change when the rect moves on the sheet (`extrudeRects`).
- The coverage reads the alpha byte only: above zero for colour, 128 or
  more for a distance field (`coverageMask`). Premultiplied or straight
  pixels give the same mask.
- `sprite-mesh.ts` and `frames.ts` are pure (no GPU import) and run on
  the bare flux binary today (`tests/sprite-mesh.test.ts`).
- No example and no app in the repository creates a hull atlas; the
  tests do (`tests/hull-meshes.test.tsx`, `tests/sprite-mesh.test.ts`).
- The pinned bun (1.4.5) cannot hand out pixels. Checked here:
  `Bun.Image` has `png`, `jpeg`, `webp`, `avif`, `heic`, `bytes`,
  `buffer`, `metadata`, `resize` and no raw output; `bytes()` and
  `buffer()` of a PNG return PNG bytes. So the pixels come from
  `flux:image` (`decodeImage`), and the tool is a flux tool.
- flux has no XML parser a script can call (no `DOMParser`, no
  `flux:xml`; checked by grep). So a flux tool cannot read a Starling
  map. This is why the hull tool does not read maps (decision 3).
- A KTX2 sheet has no atlas loader yet
  ([gpu-compressed-textures](../backlog/gpu-compressed-textures.md),
  "Compressed textures outside a model": the primitives exist, no tool
  and no loader). An atlas is also a plain record
  (`{ texture, width, height }`), so any texture is an atlas today.

## Prior art

Not read again in source for this plan; these are the documented
behaviours. The stage's and the atlas converter's prior art is in their
plans.

- Unity: the sprite importer makes the mesh ("Tight", from alpha) at
  import and stores it with the sprite, beside its rect and its pivot
  (`Sprite.vertices`, `Sprite.triangles`). The runtime scans no pixels.
  A script can state the mesh itself (`Sprite.OverrideGeometry`). A
  step after the importer is a hook (`AssetPostprocessor`).
- TexturePacker: polygon trim writes `vertices`, `verticesUV` and
  `triangles` per frame into the data file, beside `frame`.
- Unreal Paper2D: the render geometry ("Shrink Wrapped") is made in the
  editor and stored on the sprite asset.
- cocos2d-x: takes the packer's polygons, and also has `AutoPolygon`,
  which builds them from the pixels at runtime.
- Godot, PixiJS, Phaser: no tight geometry.
- Chains of converters: Parcel binds a glob to a list of transformers
  (`.parcelrc`), webpack to a list of loaders (`use`), and every Rollup
  and Vite plugin transforms the result of the one before it.

The shape they share: the mesh is made at import, from the alpha and the
frame's rect, and it is stored in the frame's own data, beside the rect.
The engine that also has a runtime build (cocos2d-x) keeps it for
pictures that exist only at runtime.

Deviations, each a decision below: the stored mesh is our convex ring of
at most 8 lattice points, not a triangle list (it is what the hull layer
draws); the mesh comes from a second tool run after the map converter,
not from the converter itself.

## Decisions

1. **The meshes land in the frame's own data.** Chose a `mesh` field on
   `FrameEntry` (the table `namedFrames` takes), and for a grid sheet a
   `mesh` list in the grid's options. Rejected a mesh file of its own
   beside the table: the app would load two files and join them by name
   or by rect, and the two could come from different runs. Rejected
   meshes on the atlas, keyed by rect: the same join, hidden.
2. **The stored mesh is the ring, not the record field.** Chose
   `mesh: number[]`: the ring's points on the mesh lattice, x then y, in
   ring order (6 to 16 integers, 0 to 255). Rejected the six packed
   floats of the record: they are one layer's encoding of the same
   points, and a person or another tool cannot write them. Rejected
   fractions (0.5): a decimal does not round-trip to the same lattice
   byte by construction; an integer does.
3. **A separate flux tool, `2d/hull`, that takes tables only.** Its
   source is a frame table or a grid table (JSON); its output is the
   same table with the meshes. Rejected reading packer maps in this tool
   too: the JSON forms would work through `@solidrt/2d/atlas-map`, the
   XML form cannot (flux has no XML parser), and a map would then have
   two tools that convert it. `2d/atlas` stays the one reader of maps
   and stays a bun tool.
4. **The source of the bake is the file the app passes to the slicer,
   and the sheet is an input.** Chose: a rule binds the table to
   `2d/hull` with the option `sheet` (the image's path from the project
   root); the tool reports the sheet in `inputs` and not in `consumed`,
   so the sheet ships and a change to it converts again. Rejected the
   sheet as the source: one output per source would replace the image,
   and the texture tool of `gpu-compressed-textures` will be the tool
   bound to the image. Rejected a sidecar that names the sheet and the
   table: a third file per sheet, and it still cannot read the converted
   table of a map.
5. **A packer map gets its meshes by a chain: `then` in the rule.**
   Chose: the rule that binds `assets/hero.xml` to `2d/atlas` names one
   more conversion of that tool's output, `"then": { "tool": "2d/hull",
   "options": { "sheet": ... } }`. The stage runs the two in order and
   ships the last output under the map's path. This is a change to the
   stage's plan (see "Overlap with the wave"). Rejected: (a) the hull
   tool starts the atlas tool as a process: a tool does not know where
   another tool or its host is; (b) one flux tool for both, with an XML
   parser reachable from flux (`@xmldom/xmldom` as a dependency of
   `@solidrt/2d`, or a `flux:xml` module): it turns over the atlas
   plan's decisions 13 and 17 and the stage's reason 17(c), and it is a
   new dependency or a new runtime module; (c) converting the map by
   hand first and keeping the table as the source: the table then
   drifts from the map, which is what the stage exists to stop.
   (Maintainer question 1.)
6. **A grid sheet is covered by a grid table: the grid stated in a
   file.** Chose `GridTable` (`cols`, `rows` and the `GridOptions`
   fields) as a JSON file under `assets/`, bound to `2d/hull` like a
   frame table; the output is the same table with `mesh`, one entry per
   cell in cell order. The app reads it and calls `grid(atlas,
   table.cols, table.rows, table)`, so the tool and the app cut by the
   same numbers. Rejected the grid in the rule's options: a rule needs
   a source file, and the grid's numbers would then be in package.json
   and in the `grid` call. Rejected "runtime only" for grid sheets: the
   measured two seconds were a grid sheet (256 cells of 128 px).
   Rejected a new `grid(atlas, table)` signature: the call above needs
   none.
7. **`createAtlas` gets a second value, `mesh: "table"`.** Chose: an
   atlas whose frames take their mesh from the table they are cut by. It
   builds no coverage and reads no pixel. The record is `mesh: { kind:
   "table" }`, so an atlas literal over any texture (a KTX2 sheet) is a
   hull atlas too. Rejected `mesh: "hull"` plus `coverage: false`: two
   options for one choice. Rejected building the coverage lazily at the
   first cut that needs it: the atlas would have to keep the decoded
   pixels (16 MiB for a 2048 sheet), and a KTX2 sheet has none.
8. **The runtime build from pixels stays, as `mesh: "hull"`,
   unchanged.** The case that needs it: a sheet whose pixels exist only
   on the device (drawn or packed in code, cut from a picture the user
   picks). Nothing can convert it before. It is the same module the tool
   runs, so there is no second implementation. The docs say to convert
   every sheet that is a file. Rejected removing it: the case above
   would lose its meshes.
9. **A table's mesh wins over the coverage.** On a `mesh: "hull"` atlas
   an entry with a `mesh` takes it and scans nothing; an entry without
   one is built from the pixels. On an atlas without `mesh` the table's
   meshes are not used (the atlas says quads), as today.
10. **A `mesh: "table"` atlas refuses a table that was not converted.**
    `namedFrames` over a table in which no entry has a mesh, and `grid`
    without a `mesh` list, throw and name the tool. Rejected drawing
    quads without a word: the app would run with full overdraw and no
    sign of it. An entry without a mesh in a converted table is a frame
    with no covered texel and draws its quad. `fullFrame` gives no mesh
    there.
11. **The mesh is bounded when it is read back.** A ring is 3 to
    `MESH_VERTICES` points, integers 0 to `MESH_LATTICE`, every turn
    positive (strictly convex, wound as the hulls are). A grid's list
    has exactly `cols * rows` entries. Anything else throws and names
    the frame or the cell. No allocation depends on a number in the
    file.
12. **The tool bounds its inputs.** The table's size is checked before
    the read (`MAX_TABLE_BYTES`, option `maxBytes`), the sheet's too
    (`MAX_SHEET_BYTES`, option `maxSheetBytes`). A grid whose cells are
    smaller than one texel is an error, so the cell count cannot pass
    the sheet's texel count. Every rect must lie inside the sheet, which
    is how the wrong sheet shows.
13. **Equality is by construction and by test.** The tool and the
    runtime call the same `coverageMask` and `hullMesh` on pixels from
    the same decoder (forge's, in the flux binary and in the runtime).
    Tests compare the packed fields float for float (see "Tests").
14. **The pure half is a build-time entry, `@solidrt/2d/hull`.**
    `hullFrameTable` and `hullGridTable` take decoded pixels and a
    table, with no decoder and no file access, as `@solidrt/2d/atlas-map`
    does for maps (that plan's decision 1). A content server or an app
    whose sheets only the device sees runs the same function.
15. **`sol tool 2d/hull` needs `-o`.** The output has the source's
    format, so a default name in the current directory would be the
    source's name. Rejected a `.hull.json` suffix by default: the app
    names the table, and a second name is a second path to keep.
16. **`hull.tool.json` declares no default pattern.** `.json` has no
    single meaning (the stage's decision 3); a rule binds the tool.
17. **A sheet that ships as a KTX2 gets its meshes from the source
    image.** The tool reads the file under `assets/`, which is the
    source also when another tool converts it. The mesh then hugs the
    source's alpha, and a lossy codec may leave a faint texel outside
    it. Unity and TexturePacker have the same property. Accepted.
18. **Not changed:** the mesh itself (budget, lattice, record field),
    the shaders, the layers, picking, tile layers, sprite fonts.

## Decisions that need the maintainer

The plan goes ahead with each recommendation.

1. **A rule can chain a second tool (`then`), a new key of
   a rule in `solidrt.assets.files`.** Where: `assets/hero.xml` is bound to `2d/atlas`
   (bun, because of `Bun.XML.parse`). The hull needs that tool's table
   and the sheet's pixels (flux, because bun hands out no pixels). The
   stage binds one tool to a source and gives no tool the converted
   form of another file. Scenario: a Starling pack with hull meshes has
   no path through the stage as planned. Recommendation: `then` on a
   rule, built in the stage item (decision 5). Its costs: one rule per
   sheet, because the table does not name its image; and the stage's
   key, loop and record handle a list of steps. The other choice is one
   flux tool that reads the map and the sheet: `2d/atlas` moves to flux
   and parses XML with `@xmldom/xmldom` (a new dependency of
   `@solidrt/2d`, the atlas plan's second choice). It needs no chain,
   and one glob rule covers every pack, because a map names its image.
   It turns over two reviewed decisions and adds a package to every app
   that uses 2d.
2. **The new public names.** `createAtlas(image, { mesh: "table" })` and
   `Atlas.mesh = { kind: "table" }`; `FrameEntry.mesh` (the ring);
   `GridOptions.mesh` and the type `GridTable`; the entry
   `@solidrt/2d/hull` with `hullFrameTable`, `hullGridTable`,
   `HullOptions`, `HullResult`; the tool `2d/hull` with the options
   `sheet`, `sdf`, `maxBytes`, `maxSheetBytes`. "Convert" is the word in
   the docs; "bake" stays out of the names. Recommendation: these.
3. **A grid sheet gets converted meshes only when its grid is a file.**
   Scenario: `grid(atlas, 16, 16)` with the numbers in code keeps the
   build on the device (with `mesh: "hull"`), or throws (with `mesh:
   "table"`). The app moves `{ "cols": 16, "rows": 16 }` to
   `assets/tiles.grid.json` and writes one rule. Recommendation: accept
   it; the stage converts files, and the grid then has one place.
4. **The build from pixels stays in the runtime** (decision 8).
   Recommendation: keep it for sheets made on the device.
5. **The tablet.** The launch measurement needs the SM-T500 for about
   30 minutes, twice (before the item and after it), with nobody there
   (see "Device runs and measurements").

## Design

All of it is TypeScript in `packages/2d`. No Rust change, no shader
change, no change to a record layout. Placement: the table and the mesh
are 2d's, and a tool ships with the package that owns its output (as
`3d/model` and `2d/atlas` do); not core, because no second package reads
a frame table. The chain (`then`) is stage code in `packages/cli` and is
built by [asset-build-stage](../done/asset-build-stage.md).

No GPU work: no pass, target, extension, attribute or GLSL changes. No
entry of `okf/notes/gpu-driver-faults.md` applies.

### The runtime: `packages/2d/src/sprite-mesh.ts`

```ts
/** A sheet's mesh source, on the atlas. "hull": the coverage of its
 * texels, from which a frame cut later gets its hull. "table": no
 * source on the atlas; a frame takes the mesh its table states. */
export type AtlasMesh = { kind: "hull"; coverage: Uint32Array } | { kind: "table" }

/** A mesh from the ring a table states: the points on the mesh lattice,
 * x then y, in ring order. Throws on anything but 3 to MESH_VERTICES
 * points of integers 0..MESH_LATTICE with every turn positive. */
export function ringMesh(ring: readonly number[]): FrameMesh
/** The ring of a mesh, as a table states it: the inverse of ringMesh. */
export function meshRing(mesh: FrameMesh): number[]
```

`packMesh` ends in the same packer `ringMesh` uses (one function writes
the six floats), so a mesh read from a table and a mesh built from
pixels cannot differ in the encoding. Both are internal; `index.ts` does
not export them.

### The runtime: `packages/2d/src/frames.ts`

```ts
export type FrameEntry = {
  x: number; y: number; w: number; h: number
  anchorX?: number
  anchorY?: number
  trim?: { x: number; y: number; w: number; h: number }
  /** The frame's mesh, as `sol tool 2d/hull` writes it: the ring's
   * points on the mesh lattice (0..255 over the rect), x then y, 3 to
   * 8 points, convex. Used over an atlas created with `mesh`. Absent:
   * no covered texel (the frame draws its quad), or a table that was
   * not converted. */
  mesh?: number[]
}

export type GridOptions = {
  cellW?: number
  cellH?: number
  spacing?: number
  marginX?: number
  marginY?: number
  /** The cells' meshes, row-major, one per cell (null: no covered
   * texel), as `sol tool 2d/hull` writes them. */
  mesh?: readonly (readonly number[] | null)[]
}

/** A grid stated as data: what `sol tool 2d/hull` converts, and what
 * the app reads back to call `grid(atlas, t.cols, t.rows, t)`. */
export type GridTable = GridOptions & { cols: number; rows: number }

/** The pixel rects of a grid's cells, row-major. What grid() cuts by
 * and what the hull tool measures: one function for both. Throws as
 * grid() does today. Internal (not in index.ts). */
export function gridRects(width: number, height: number, cols: number, rows: number, opts?: GridOptions): [number, number, number, number][]
```

- `frameOf(atlas, x, y, w, h, ring?)`: with a mesh source on the atlas
  and a ring, the mesh is `ringMesh(ring)`; with `kind: "hull"` and no
  ring, it is `hullMesh(...)` as today; else none.
- `namedFrames` passes `entry.mesh`. A bad ring throws with the entry's
  name in front. Over a `kind: "table"` atlas, a table with no `mesh` in
  any entry throws: `namedFrames: the atlas takes its meshes from the
  table (mesh: "table") and this table has none. Convert it with sol
  tool 2d/hull, or create the atlas with mesh: "hull".`
- `grid` cuts by `gridRects` and passes `opts.mesh[i]`. A list whose
  length is not `cols * rows` throws. Over a `kind: "table"` atlas, a
  call without the list throws the same message.
- `fullFrame` over a `kind: "table"` atlas gives no mesh. The layers'
  default frame (`layer.ts`, `records.ts`) then costs no scan; their
  comments say so.
- `Frame` and `isFrame` do not change.

### The runtime: `packages/2d/src/atlas.ts`, `extrude.ts`

```ts
export type AtlasOptions = SamplerOptions & {
  /** "hull": keep the sheet's coverage and build each frame's hull from
   * the pixels when it is cut. For a sheet made on the device; about a
   * second per four million texels on a low-end tablet.
   * "table": the frames take the mesh their table states (a sheet
   * converted with `sol tool 2d/hull`); nothing is read from the pixels.
   * Either makes a layer that declares the atlas a HULL layer. */
  mesh?: "hull" | "table"
  // label, sdf, autoFree as today
}
```

- `createAtlas`: `"table"` sets `atlas.mesh = { kind: "table" }` and
  builds nothing. Another value throws and names both.
- `checkAtlases`: a `mesh` is `{ kind: "table" }` or `{ kind: "hull" }`
  with a coverage of the atlas's size; else the throw of today.
- `extrudeGrid` keeps `source.mesh` in the options it returns.
  `extrudeRects` copies each entry (the anchor item), so the mesh goes
  with it. A mesh is in fractions of the rect, so both are right.

### The build-time entry: `packages/2d/src/hull-table.ts`

Pure: imports `sprite-mesh.ts` and `frames.ts` only. Exported as
`"./hull": "./src/hull-table.ts"`, reached from no runtime entry. It
sits in `src/`, not `tools/`, because `sol tool` lists every `.ts` in
`tools/` as a tool.

```ts
/** Decoded RGBA8 pixels (a `decodeImage` result). */
export type SheetPixels = { data: Uint8Array; width: number; height: number }
export type HullOptions = {
  /** The sheet is a distance field: the covered texels are the edge. */
  sdf?: boolean
}
export type HullResult<T> = {
  table: T
  /** Frames that got a mesh, and frames with no covered texel. */
  meshes: number
  empty: number
}
/** Whether a parsed table is a grid table (numeric cols and rows). */
export function isGridTable(table: unknown): table is GridTable
/** The table with each entry's mesh set from the sheet's pixels. An
 * earlier mesh is replaced. Throws, naming the frame, on an entry that
 * is not a rect inside the sheet. */
export function hullFrameTable(table: FrameTable, sheet: SheetPixels, opts?: HullOptions): HullResult<FrameTable>
/** The grid table with its `mesh` list set. Throws on a grid that does
 * not fit the sheet or whose cells are under one texel. */
export function hullGridTable(table: GridTable, sheet: SheetPixels, opts?: HullOptions): HullResult<GridTable>
```

Mechanism: one `coverageMask(data, width, height, sdf)`, then per rect
`hullMesh(...)` and `meshRing(...)`. These are the calls `createAtlas`
and `frameOf` make on the device.

### The tool: `packages/2d/tools/hull.flux.ts`, `hull.tool.json`

```
sol tool 2d/hull <table.json> --sheet <image> -o <out.json> [--sdf] [--max-bytes <n>] [--max-sheet-bytes <n>]
```

- Thin: the arguments, the two size checks, the reads (`flux:fs`),
  `decodeImage` (`flux:image`, the default premultiplied form, as the
  app decodes it), `JSON.parse`, `isGridTable`, the call into
  `hull-table.ts`, the write, the report.
- Output: the table in the source's order, one frame per line and a
  final newline (the layout `2d/atlas` writes), so the table of a chain
  differs from the table without it only by the `mesh` fields.
- The report: `hero.frames.json: 24 frames, 23 with a mesh, 1 empty`.
  A failure prints `<table>: <what is wrong>` and exits 1 without
  writing. Messages are sentence-case.
- `hull.tool.json`: `{ "convert": 1, "writes": "frames" }`, no
  `sources`.
- The `--convert` form: options `sheet` (required, a path from the
  project root), `sdf`, `maxBytes`, `maxSheetBytes`, checked with
  `checkConvertOptions`. The result is `{ "inputs": [<sheet>],
  "consumed": [], "cache": [] }`. As a later step of a chain its
  `source` is a file in the stage's work directory, so it resolves the
  sheet from the project root (the cwd), never from the source's
  directory.
- `MAX_TABLE_BYTES` 16 MiB (the atlas tool's `MAX_MAP_BYTES`);
  `MAX_SHEET_BYTES` 64 MiB (the raw size of a 4096-square RGBA sheet;
  its encoded file is smaller).

What an app writes:

```json
"solidrt": {
  "assets": {
    "files": [
      { "match": "assets/hero.xml", "tool": "2d/atlas",
        "then": { "tool": "2d/hull", "options": { "sheet": "assets/hero.png" } } },
      { "match": "assets/tiles.grid.json", "tool": "2d/hull", "options": { "sheet": "assets/tiles.png" } }
    ]
  }
}
```

```ts
let hero = createAtlas(decodeImage(await file("assets/hero.png").bytes()), { mesh: "table" })
let frames = namedFrames(hero, await file("assets/hero.xml").json())

let tiles = createAtlas(decodeImage(await file("assets/tiles.png").bytes()), { mesh: "table" })
let table: GridTable = await file("assets/tiles.grid.json").json()
let cells = grid(tiles, table.cols, table.rows, table)
```

### Files

- `packages/2d/src/sprite-mesh.ts`, `frames.ts`, `atlas.ts`,
  `extrude.ts`; comments in `layer.ts` and `records.ts`.
- `packages/2d/src/hull-table.ts`: new.
- `packages/2d/src/index.ts`: export the type `GridTable`.
- `packages/2d/tools/hull.flux.ts`, `hull.tool.json`: new.
- `packages/2d/package.json`: `"./hull"` joins `exports`. (`"tools/"`
  in `files` and the tsconfig exclude are the atlas item's.)
- `packages/2d/tests/`: see "Tests".
- `packages/2d/AGENTS.md`: the hull paragraph of "Atlases and frames"
  (convert a sheet that is a file, `mesh: "table"`; `mesh: "hull"` for a
  sheet made on the device, with its cost), the hull line of "Bringing
  a sprite pack in" (the atlas item's section), the tool in the tool
  list, `hull-table.ts` in the pure pieces. `agents/records.md` and
  `agents/materials.md`: "an atlas with a `mesh`" where they say
  `mesh: "hull"`. `README.md`: the tool, one line.
- The `docs/` page on assets and tools (the stage item creates it): one
  line for `2d/hull`, Simplified Technical English, after the stage
  item is on the integration branch.
- `okf/backlog/gpu-compressed-textures.md`, step 1: one sentence, that
  an atlas loader for a KTX2 sheet makes its atlas with
  `mesh: { kind: "table" }`.

## Overlap with the wave

The other four plans are reviewed. These are the changes this plan asks
of them. A second review pass applies them; this plan edits none.

**asset-build-stage** owns the stage and builds the chain.

- Decision 17, old: "The hull mesh bake is not built in this wave; it
  goes with the texture tool of `gpu-compressed-textures` ..." (the
  whole decision). New: "17. **The hull mesh bake is an item of this
  wave, [2d-hull-mesh-bake](2d-hull-mesh-bake.md)** (the maintainer's
  call, 2026-12-21). It is a flux tool, `2d/hull`, that a rule binds to
  a frame table or a grid table, or chains after `2d/atlas` (decision
  20). It reads the sheet as an input that is not consumed (decision
  5). `2d/atlas` stays a bun tool."
- Decision 2, add at its end: "A rule may name one more conversion of
  its tool's output with `then` (decision 20)."
- New decision 20: "**A rule may chain tools with `then`.** Chose: a
  rule's `then` is `{ tool, options?, timeoutMs?, then? }`. The stage
  runs the tools in order, the output of one is the source of the next,
  and the last output is the one file the source ships as (decision 4
  holds). Needed where the steps of one conversion need different
  hosts: a packer map is read under bun, its sheet's pixels under flux.
  Parcel and webpack bind a pattern to a list of converters. Rejected:
  a tool that starts another tool (it does not know where a tool or a
  host is); a request for the converted form of another source (an
  order between sources, and a second kind of input); a list in `tool`
  (the options of two tools would share one object, and each tool
  rejects a key it does not know)."
- "Decisions that need the maintainer", item 5: replaced by "Settled:
  see 2d-hull-mesh-bake"; item 1 gains the key `then`.
- Design, "The project's rules": `AssetRule` gains `then?: AssetStep`,
  with `type AssetStep = { tool: string; options?: Record<string,
  unknown>; timeoutMs?: number; then?: AssetStep }`. Errors: an unknown
  key in a step; `then` on a rule with `tool: false`; a step's tool that
  does not exist. A tool bound by its default pattern has no chain.
- Design, "The stage": the key takes, per step and in order, the tool's
  name and bundle hash, the step's options, the profile when the tool
  declares one, and its settings groups. `convert` runs the steps one
  after the other, each in the class of its host (flux one at a time,
  bun four) and under its own timeout; a failed step fails the
  conversion. The request of a later step has `source` set to the
  earlier step's output in the conversion's `work` directory, as its
  path from the project root. A step whose tool is production-only is
  left out in dev. The record's `inputs` and `consumed` are the union
  of the steps'; its `cache` names are per tool; `tool` is the chain
  (`"2d/atlas, 2d/hull"`), and `PlannedAsset.writes` is the last
  tool's. The whole chain runs again when any part of the key changes;
  no result between the steps is kept.
- `packages/cli/agents/tools.md` (the base commit): one sentence, "A
  tool may run as a later step: its source is then a file in the
  stage's work directory, so resolve every other file from the project
  root, not from the source's directory." No type of
  `@solidrt/core/convert` changes.
- Tests, `asset-rules.test.ts`: `then` parses, an unknown key in a step
  and `then` under `tool: false` throw. `asset-stage.test.ts`: a chain
  of the fixture's bun tool and flux tool gives the second tool's
  bytes; changed options of either step rerun the chain; an input the
  second step reports reruns it; a failing second step fails the
  command and leaves the earlier result.
- Docs: the sentence that step 1 of `gpu-compressed-textures` "gains
  the hull mesh bake with the three reasons of decision 17" goes; this
  item writes its own line there. `agents/assets.md` documents `then`.
- "Overlap with the wave", the texture-anchor bullet: "is what a baked
  hull mesh extends later (decision 17)" becomes "is what
  2d-hull-mesh-bake extends with a `mesh` field".

**texture-anchor-and-frame-pivot** owns `FrameEntry` and `FrameTable`.

- No numbered decision changes. This item adds one field to the type
  that item lands: `mesh?: number[]` (shown under "Design"), and the
  ring check in `namedFrames`. That item ships the type without it.
- "Overlap with the wave", old: "**The hull mesh bake** is not in this
  wave (decision 17 of asset-build-stage). `FrameEntry` gets no mesh
  field here; the hull is cut from the packed rect at runtime as today.
  When the bake is built (with the texture tool of
  `gpu-compressed-textures`), the baked mesh becomes a field of this
  entry." New: "**2d-hull-mesh-bake** (same lane, after the atlas item)
  adds `mesh?: number[]` to `FrameEntry` and `mesh` to `GridOptions`.
  `FrameEntry` gets no mesh field in this item. `extrudeRects` copies
  every field of an entry, so that field goes through it."
- What this item needs from it and has: `extrudeRects` copies an entry
  and moves only `x`/`y`; `namedFrames` rejects a rect outside the
  atlas; the mesh of a trimmed frame is over the packed rect.

**2d-atlas-map-import** owns `2d/atlas`.

- Decision 16, old: "Chose not to write hull meshes into the table.
  Rejected the stage plan's first suggestion ...; the bake goes with
  the texture tool of `gpu-compressed-textures` (decision 17 of
  asset-build-stage)." New: "16. Chose not to write hull meshes in this
  tool: a hull needs the sheet's decoded pixels, the decoder at build
  time is flux's, and this tool is a bun tool because of its XML
  parser. `2d/hull` of [2d-hull-mesh-bake](2d-hull-mesh-bake.md) adds
  them to this tool's table, as the `then` step of the same rule
  (decision 20 of asset-build-stage). Rejected the converter writing
  the hulls when the sheet is beside the map."
- "Overlap with the wave", old: "**Atlas meshes at bake time** ...: not
  in this wave and not in this tool (decision 16)." New: "... : in
  2d-hull-mesh-bake, not in this tool (decision 16)."
- Nothing else. The table's layout (one frame per line, the map's
  order) is what `2d/hull` keeps. Shared files, text merges in lane
  order: `packages/2d/package.json` (`exports`), `packages/2d/AGENTS.md`
  ("Bringing a sprite pack in" gets one paragraph on `then` and
  `mesh: "table"`), `README.md`.

**The wave file**, outside this plan's two sections: the lines
"asset-build-stage 17" (new text as above) and a new "20. (review) A
rule may chain a second tool with `then`; not a tool that starts a
tool"; "2d-atlas-map-import 16" ("(review) No hull meshes written by
this tool; `2d/hull` adds them as a `then` step"); under
texture-anchor, "`FrameEntry` gets no hull mesh field in this wave"
becomes "`FrameEntry` gets its hull mesh field in 2d-hull-mesh-bake".

**3d-gltf-parse-out-of-runtime**: none.

**The next wave.** `2d-skeletal-sprites` reads `sprite-mesh.ts` and the
layers; this item changes no record and no shader. Its rig tool may use
`then` and need not.

## Tests

- `packages/2d/tests/sprite-mesh.test.ts` (flux, pure): `meshRing` then
  `ringMesh` gives the same `packed`, float for float, for every mesh
  of the random shapes the file already makes, the padded rings and the
  thin-shape box included. `ringMesh` throws on: 2 points, 9 points, an
  odd count, a fraction, 256, -1, a reflex point, a collinear point, a
  ring wound the other way, a repeated point.
- `packages/2d/tests/frames.test.ts` (flux, pure): `gridRects` equals
  the rects `grid` cut before (the existing cases); `namedFrames` and
  `grid` over a `kind: "table"` atlas take the stated meshes, throw on
  a table with none and on a list of the wrong length, and name the
  frame of a bad ring; over a `kind: "hull"` atlas a stated mesh wins
  and an entry without one is built; over a plain atlas no frame has a
  mesh; `fullFrame` over a table atlas has none.
- `packages/2d/tests/hull-table.test.ts` (flux, pure), the equality
  proof. For seeded random sheets (colour and distance field) and
  random tables (whole and fractional rects, rects at the sheet's edge,
  trimmed entries, an empty frame) and grids (spacing, margins):
  `hullFrameTable` / `hullGridTable`, then the result through
  `JSON.stringify` and `JSON.parse`, then `namedFrames` / `grid` over a
  table atlas. Each frame's `mesh.packed` equals, float for float, the
  one from the same call over a coverage atlas of the same pixels, and
  an empty frame has none on both sides. Also: a second run over the
  output changes nothing; a rect outside the sheet and a cell under one
  texel throw; the entry is imported by its package path, so the test
  shows it loads on the bare flux binary.
- `packages/2d/tests/extrude.test.ts`: `extrudeRects` and `extrudeGrid`
  keep the meshes.
- `packages/2d/tests/hull-tool.test.ts` (flux, through
  `flux:subprocess`): the real tool, run the way the stage item's
  `model-convert.test.ts` runs a flux tool. A PNG written with
  `encodeImage` into a temporary directory, a frame table and a grid
  table: the hand-run form and the `--convert` form write the same
  file; its meshes equal the ones built from `decodeImage` of that PNG;
  the result file lists the sheet in `inputs` and nothing in
  `consumed`; `hull.tool.json` passes `toolDeclaration`. Each of these
  exits 1, names the file and writes nothing: no `sheet`, a missing
  sheet, a file that is not an image, a table over `maxBytes`, a sheet
  over `maxSheetBytes`, a rect outside the sheet, an unknown option
  key, no `-o`. A guard removes the directory on every outcome.
- `packages/2d/tests/hull-meshes.test.tsx` (app test, dev client): one
  more case. The same sheet drawn by a layer over a `mesh: "hull"`
  atlas and by a layer over a `mesh: "table"` atlas with the converted
  table: `getSprite` gives the same mesh, and the two targets are equal
  pixel for pixel (`readTexture`).
- `packages/2d/tests/hull-stage.test.ts` (flux, after the stage item is
  on the integration branch): a fixture project with a Starling map, a
  sheet and the `then` rule; `sol assets --json`; the shipped file is a
  table whose meshes equal the runtime build's, and the sheet ships
  unchanged. A change to the sheet converts again.
- Each new test file is first run against a planted fault (a ring
  point off by one, a mesh from the neighbour cell) to see it fail.
- Commands: `bun run sol test packages/2d` (`make -C flux flux` and
  `make client` first), `bun run sol check packages/2d/tools/hull.flux.ts`,
  `bun run sol check` at the root, `bun scripts/audit.ts` on the staged
  files. Never `make test`.

## Device runs and measurements

Release builds for every timing.

- **Tablet (SM-T500, Adreno 610), the launch measurement.** Only when
  the maintainer has said in the session that the tablet is free; check
  `adb devices` first. A probe app, not checked in: a 2048-square sheet
  made by a script (16 x 16 cells of 128 px, a seeded irregular shape
  per cell, written as a PNG), its grid table, the rule. The probe
  marks, with `performance.now()`: the read and decode of the sheet,
  `createAtlas`, the read and parse of the table, `grid`, and the first
  frame after the sprites are added. Three reads, five cold starts
  each, the median and the range:
  1. before: the release client of the lane's base, `mesh: "hull"`;
  2. after: the item's release client, `mesh: "hull"` (it must not
     move);
  3. after: the item's release client, `mesh: "table"` with the
     converted table.
  Expected from the done record: about 0.95 s in `createAtlas` and
  0.9 s in `grid` for 1 and 2; for 3, `createAtlas` is the upload alone
  and `grid` a few milliseconds.
- **The picture.** This is not a renderer change: the records a layer
  writes are the same floats. The probe checks that on the device: in
  read 3 it also builds the meshes from the pixels and compares every
  `packed` field with the converted one, and it logs the count of
  differences (0 expected). One `/snapshot` of the smallest node in
  reads 2 and 3 is compared pixel for pixel. No look by the maintainer
  is needed.
- Stop and report if the tablet drops or gets hot. Afterwards: the
  probe uninstalled, `adb reverse` removed, the server stopped.
- **Desktop, release:** the tool's time for the same sheet (decode,
  mask, 256 hulls, write), and the three reads above on the desktop
  client, in the same report.
- **Second desktop OS:** the tool reads and writes files and the tool
  test starts a process, so `hull-tool.test.ts` runs on Windows before
  the final review (the CI `windows` job of the JS tests, or the PC
  over ssh if the maintainer says it is free).

## Done looks like

- A hull atlas whose sheet and table sit under `assets/` draws with the
  meshes the stage converted: for a Starling or TexturePacker map
  (`then`), a hand-written frame table and a grid table. `createAtlas`
  with `mesh: "table"` builds no coverage, and no slicer scans a pixel.
- The converted meshes equal the runtime build's, float for float
  (`hull-table.test.ts`, `hull-tool.test.ts`), and the picture is the
  same (`hull-meshes.test.tsx`).
- A table that was not converted throws on a table atlas and names the
  tool. A bad ring throws and names the frame.
- `mesh: "hull"` works as before for a sheet made on the device.
- An atlas literal `{ texture, width, height, mesh: { kind: "table" } }`
  over any texture is a hull atlas; the backlog item of the KTX2 loader
  says so.
- `sol tool` lists `2d/hull`; `@solidrt/2d/hull` loads without the
  runtime.
- The tablet's three reads and the desktop's are in the report.
- The tests pass on Linux and the tool test on a second desktop OS;
  `sol check` and the audit are clean; AGENTS, README and the docs line
  are updated; the item is in `okf/done/` with the index regenerated.

## Steps

1. Take the "before" read on the tablet (when it is free) and on the
   desktop, from the lane's base.
2. `sprite-mesh.ts`: the shared packer, `ringMesh`, `meshRing`, the
   `AtlasMesh` union; their tests.
3. `frames.ts`: `gridRects` with `grid` on it (no behaviour change;
   the existing tests pass), then `FrameEntry.mesh`, `GridOptions.mesh`,
   `GridTable`, the table-atlas throws; `atlas.ts`: `mesh: "table"`,
   `checkAtlases`; `extrude.ts`; their tests.
4. `hull-table.ts`, the `./hull` export, `hull-table.test.ts`. Plant
   the two faults first.
5. `tools/hull.flux.ts` (the hand-run form), `hull.tool.json`, the
   `--convert` form on the base commit's `@solidrt/core/convert`;
   `hull-tool.test.ts`.
6. The app test case in `hull-meshes.test.tsx`.
7. AGENTS, the agents files, README; the backlog sentence.
8. After the stage item with `then` is on the integration branch (the
   lane rebases there): `hull-stage.test.ts` and the `docs/` line.
9. The "after" reads, the Windows run, the review; then `git mv` to
   `okf/done/` and the index.
