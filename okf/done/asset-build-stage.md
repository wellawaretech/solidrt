---
title: Assets are baked by hand, one tool run per file
description: A compressed texture or a baked model exists only after the developer runs `sol tool` on its source by hand, so sources and outputs drift; the plan is a stage under flux that binds each file under assets/ to a tool (project rules in solidrt.assets, then the tool's declared patterns), converts it through one process contract (a .tool.json declaration, --convert with a request file), keeps one cache per project that dev, test, render and pack share, and in dev serves the last result while a changed source converts.
created: 2026-09-30
completed: 2026-12-22
---

# Assets are baked by hand, one tool run per file

What it looks like when you hit it: the project holds `Sponza.gltf` and
its images, the app loads `assets/sponza.sol3m`, and the second exists
only because somebody ran `sol tool 3d/model ... --ktx2` and waited a
minute. Change `solidrt.textures` in package.json and nothing happens
until every model is baked again, by hand, one at a time. A model whose
source changed and was not rebaked ships stale.

Unity and Godot import by themselves: the app names the source, the
editor keeps the imported form beside it and redoes it when the source
or its settings change. Three leaves it to a command-line tool
(glTF-Transform, the KTX tools), which is where we are.

From [gpu-compressed-textures](../backlog/gpu-compressed-textures.md),
decided 2026-09-30 to be a plan of its own. It was an ideas.md line
waiting "on an actual transform to exist"; compressed textures are that
transform.

## The goal: the app names the source file

The app refers to the file the artist exported (`assets/car.glb`,
`assets/hero.xml`, `assets/tiles/ground.png`), and the device receives
the runtime's own format for it (a `.sol3m`, a frame record, a KTX2).
The conversion happens in the dev server and in the build, never on the
device. This is what runtime parsing gives an author (drop a file in,
save it in the editor, see it in the app, nothing to re-run, no baked
copy that drifts from its source) without its costs on every device: a
parse at every launch (124 ms on flux for a 32k-vertex glTF, against
40 ms for the whole baked load), uncompressed images, and a parser in
every bundle. It is the import pipeline of Unity and Godot, run by the
dev server and `sol` instead of an editor.

The guardrail "Keep the runtime small: convert outside it" (GUARDRAILS.md
section 2) is the rule; this stage is what makes it free for the app.
When it lands, the runtime parsers go: `parseGltf` and `loadGltf` leave
the runtime entry of `@solidrt/3d`
([3d-gltf-parse-out-of-runtime](3d-gltf-parse-out-of-runtime.md)), and packer atlas maps are read
only by their converter ([2d-atlas-map-import](2d-atlas-map-import.md)).

## What it involves

- **How an app names a baked file.** The decision everything else hangs
  on, and the reason this is designed BEFORE compressed textures outside
  a model are built: if the stage turns `assets/tiles/ground.png` into a
  KTX2, the path the app wrote must still work. So a loader takes a path
  and tells the format by content (`isKtx2`), never by extension. The
  same holds for a model and an atlas map: the app names
  `assets/sponza.glb` and `loadModel` receives the `.sol3m` bytes under
  that path; the app names `assets/hero.xml` and receives the frame
  record. A source the code imports (`import bytes from "./x.glb" with
  { type: "binary" }`) goes through the bundler, which converts it the
  same way; the plan decides whether such imports stay or every asset
  goes through `assets/`.
- **The manifest.** A plain copy can be dumb, a re-encode cannot: Sponza
  bakes in 65 s. Per staged directory, keyed by the source's hash and
  the settings that applied to it (so a change to `solidrt.textures`
  rebakes what it touches and nothing else).
  [build-output-dirs](../done/build-output-dirs.md) has the staging
  this sits on and names the manifest as its consequence.
- **What dev serves.** The dev server resolves assets live from the
  project root. Either it bakes on the fly in its asset route, or it
  folds into the same staging with a watcher. What a developer tests
  is what ships. A slow bake (Sponza's 65 s) cannot block every reload:
  the manifest's cache serves the last result, and the plan decides what
  the app sees while a changed source rebakes.
- **Tools declare what they take.** A stage can only run a bake it knows
  the inputs of. `sol tool` discovery lists tools and nothing more
  (and, today, only under `@solidrt/*`: see the plan's "Tools of
  third-party extensions"). A tool needs a declared contract: which
  files it takes, what it writes.
- **Atlas meshes, a third consumer.** A tight mesh per atlas frame
  ([2d-sprite-hull-meshes](../done/2d-sprite-hull-meshes.md)) is built at
  runtime today, when frames are cut; Unity and TexturePacker build it
  at import. The runtime cost is real: on an Adreno 610 tablet a
  2048-square sheet takes about a second for the coverage mask and
  another for 256 frames. Baking it needs the frame rects as well as the image: a
  sheet with an exported frame table (TexturePacker JSON) has them, a
  sheet cut by a `grid` call in app code does not. So a tool's declared
  inputs may be more than files.
- **Text transforms, a fourth consumer.** Not every bake is an encode.
  A `.glsl` file the code imports (`with { type: "text" }`) loses its
  comments in a production build
  ([strip-glsl-comments](../done/strip-glsl-comments.md)); the same
  file under `assets/`, read at runtime, ships byte for byte, comments
  included. The stage runs the same stripper on the copy.
- **Where it runs.** Every bake that encodes textures runs under flux
  (the encoder is the runtime's), and so does everything that matches
  the patterns of `solidrt.textures.files`: bun's matcher and ours
  differ.

## Prior art

- **Godot** (`EditorImportPlugin`, `ResourceImporter`). An importer
  declares the extensions it takes (`_get_recognized_extensions`), the
  format it saves (`_get_save_extension`) and its options
  (`_get_import_options`). The imported file goes to a cache
  (`.godot/imported/<name>-<md5>.<ext>`). The app keeps the source's
  name (`res://car.glb`), and an export ships the imported file under
  that name and leaves the source out. One importer per file, chosen by
  extension, with "Import As" per file.
- **Unity** (`AssetImporter`, `ScriptedImporter`, the Asset Database).
  `[ScriptedImporter(version, ext)]` binds an importer to an extension
  and carries the importer's version. The artifact cache (`Library/`) is
  keyed by the source's hash, the importer's version, the settings and
  the declared dependencies (`AssetImportContext.DependsOnSourceAsset`).
  A build ships the artifacts, never the sources.
- **Vite, Rollup, esbuild, Parcel.** A plugin or transformer is bound to
  files by pattern (`.parcelrc` maps globs to transformers). It reports
  the extra files it read (`this.addWatchFile`, esbuild's `watchFiles`,
  Parcel's `invalidateOnFileChange`), and the dev server reconverts when
  one changes. Parcel keeps a cache on disk that the dev server and the
  build share.
- **Make and Ninja.** A rule's dependencies that are only known after it
  ran come back in a depfile, and the next run checks them.
- **Three.js** has no stage: glTF-Transform and the KTX tools are run by
  hand. That is where we are today.

The shape they share, which this plan takes:

1. A converter is bound to a source by a pattern on its path, with a
   project override per file.
2. The app keeps the source's name. The build ships the converted file
   under it and does not ship what the conversion consumed.
3. One cache of converted files, keyed by the source's content, the
   converter's identity, its options and its settings. The dev loop and
   the build share it.
4. The converter reports what else it read. Those files join the key.

Deviations, each a decision below: no sidecar file per source (Godot's
`.import`, Unity's `.meta`); a default pattern only where an extension
has one meaning; dev serves the last result while a changed source
converts, where the two editors block.

## Decisions

1. **Named assets are converted; imports are not.** Chose: only files
   under `assets/` go through the stage. An import
   (`with { type: "binary" }`, `with { type: "text" }`) keeps inlining
   the file's bytes as written. Rejected: converting imports in the
   bundler by the same rules, because (a) every `.png` and `.wav` import
   in the tree feeds `decodeImage` or the audio decoder and must stay as
   it is, so imports would need a second rule set, (b) a slow conversion
   inside the bundle blocks the reload it belongs to (decision 11 cannot
   apply: there is no "last result" of a bundle), and (c) a converted
   model inlined as base64 is the large file the assets guide already
   says to keep out of the bundle. Rejected: refusing such imports. An
   import is the file's bytes; `loadModel` given `.glb` bytes already
   fails by content.
2. **A tool is bound to a source by pattern: the project's rules first,
   then the tool's declared defaults.** Chose: `solidrt.assets.files` in
   the project's package.json is a list of rules (`match`, `tool`,
   `options`); a later rule wins, as in `solidrt.textures.files`. With
   no rule, a tool's declared `sources` patterns apply. Rejected: a
   sidecar per source (Unity, Godot): the app is one known project, its
   settings already live in package.json, and a sidecar per file is
   litter that drifts. Rejected: binding by content sniffing (an XML
   whose root is `TextureAtlas`): that is a guess.
3. **A default pattern exists only where the extension has one meaning
   in a solidrt app.** `.glb`, `.gltf`, `.ply`, `.splat`, `.spz`, `.hdr`
   and the shader extensions get one. `.xml`, `.json` and `.png` get
   none: an atlas map and a rig export are bound by a project rule.
   Two tools whose defaults claim one file is an error that names both
   and asks for a rule.
4. **One output per source, under the source's path.** Chose: a
   conversion writes exactly one file, and the device receives it at the
   path the app wrote. Rejected: several outputs per source: every
   further file would need a path the app never wrote. A tool that
   produces several things (a rig's buffers and clips) writes one
   container, as `.sol3m` does.
5. **What a conversion consumed is not shipped; what it only read
   is.** A tool reports two lists: `inputs`, every file it read, and
   `consumed`, the inputs whose content is now inside the output (a
   glTF's `.bin` and images). A consumed file under `assets/` leaves the
   shipped set; a project rule on that file (`tool: false`, or a tool)
   keeps it. An input that was only read (a sheet image a tool measures,
   an atlas map a rig refers to) joins the key and ships as before.
   Rejected (plan review, 2026-12-21): one list, where every reported
   input stops shipping. That is right for the model tool and wrong for
   every tool that reads a file the app also loads, and the stage cannot
   tell the two apart; the tool can. The listing of `sol assets` names
   each consumed file and what consumed it.
6. **The tool contract is a declaration file plus one process
   protocol.** Chose: `<name>.tool.json` beside the tool's script
   declares what it takes; the stage runs the tool as a process with
   `--convert <request file>` and reads a result file. Rejected: a
   module contract (`export default convert(ctx)`): a tool runs under
   bun or under flux, so a module contract needs a second implementation
   of the context per host, and the stage could not read a flux tool's
   declaration without bundling it. Rejected: the declaration in the
   tool package's package.json: a project's own script has no
   package.json of its own, and the sidecar works for both.
7. **Dependencies are reported, not declared.** The result file lists
   every file the tool read besides the source (the depfile shape), and
   which of them it consumed (decision 5). The
   project settings a tool reads are declared, as groups of the
   `solidrt` key (`"settings": ["textures"]`).
8. **A tool keeps its own partial results; the stage gives it the
   place.** Chose: the request names a cache directory of the tool, and
   the result lists the cache files the conversion used. A change to a
   declared settings group reruns every tool that declares it, and the
   model tool then encodes only the images whose setting changed (cache
   key: image hash and resolved setting). Rejected: a "fingerprint"
   call per source that returns the resolved settings: it limits a
   rerun to whole files, and it does nothing for the common case, a
   model whose mesh changed and whose 70 images did not (65 s again).
9. **One cache per project, shared by every flow.**
   `.solidrt-data/assets/` holds the records and the converted files.
   Dev, `sol test`, `sol render` and every `sol pack` form read the same
   converted file, so what a developer tests is what ships by
   construction. Rejected: a manifest per staged directory (the item's
   first sketch): `sol pack` after a dev session would convert
   everything again, and the staged directories are wiped by their
   flows.
10. **The stage runs under flux.** Chose: the stage is a flux module.
    The dev server (a flux script) runs it in process; `sol assets`,
    `sol pack`, `sol render` and `sol test` run it as a flux script and
    read its JSON. Rejected: a bun library: rule patterns would be
    matched by bun's matcher while `solidrt.textures.files` is matched
    by flux's `matchesGlob`, two pattern languages in one package.json
    (the textures item already found that they differ).
11. **Dev serves the last result while a changed source converts.** A
    reload never waits for a source that has an earlier result: the
    push carries the earlier file, the conversion runs in the
    background, and a second push follows when it ends. A source with
    no result at all (first conversion) holds the push until it is
    converted, because the runtime cannot read the source and an app
    that fails on a missing file is a false error. Rejected: blocking
    every reload on every conversion (Unity, Godot): a code edit would
    wait a minute for a model it does not touch. Rejected: pushing with
    the unconverted source left out. A failed background conversion
    keeps the last result and logs the tool's error; a failed first
    conversion is a build failure (the BSOD path).
12. **A tool's identity is the hash of its bundle.** Every package
    version in the tree is `0.0.0`, so a version cannot tell a changed
    tool. The stage bundles each tool it will run (6 ms measured for
    the model tool) and keys on the bundle's sha256.
13. **`sol bundle` stays code only.** The item's first text had `sol
    bundle` stage assets. It writes no assets today and its output is
    not an app-shaped directory. The explicit way to write a converted
    tree is `sol assets --output <dir>`, which the demos build uses.
   The sibling plan `3d-gltf-parse-out-of-runtime` is aligned to this:
   its packed checks use `sol pack --folder`, and it reads `sol bundle`
   for the code only.
14. **The shader comment stripper becomes a tool, `cli/strip-glsl`,
    with `"profile": "production"`.** The same switch as the bundler's:
    dev ships shader files with their comments, a production flow
    strips them.
15. **A conversion has a bound.** `CONVERT_TIMEOUT_MS` (600 000), with
    `timeoutMs` on a rule. A tool still running then is killed and the
    conversion fails. Conversions of flux tools run one at a time (the
    texture encoder is parallel inside); bun tools run
    `BUN_CONVERSIONS_IN_FLIGHT` (4) at a time.
16. **Not built here, and why.** The standalone texture tool (PNG to
    KTX2 outside a model) stays with
    [gpu-compressed-textures](../backlog/gpu-compressed-textures.md): it
    needs loaders that take a KTX2, which is GPU work of that item. The
    contract carries it (a rule on the PNG, the `textures` settings
    group). Discovery of tools outside `@solidrt/*` by name stays with
    the same backlog item; a rule already reaches any tool by its path.
17. **The hull mesh bake is not built in this wave; it is its own item,
    [2d-hull-mesh-bake](../backlog/2d-hull-mesh-bake.md), in the next wave**
    (maintainer, 2026-12-21). It needs the sheet's decoded pixels, which
    only flux has at build time, while the map converter (`2d/atlas`) is
    a bun tool; that item plans a flux tool `2d/hull` and asks this stage
    for a chain (`then`), which it adds then. Rejected: the atlas
    converter writes the hulls (it would move `2d/atlas` to flux and put
    an npm XML parser into every app that uses `@solidrt/2d`). What this
    wave gives that item: the frame table (`FrameEntry` of
    `texture-anchor-and-frame-pivot`, where the mesh becomes a field)
    and a contract in which the sheet is an input that is read and not
    consumed (decision 5).
18. **A tool is found the way a module is resolved.** Chose: an
    installed tool `<pkg>/<name>` is
    `node_modules/@solidrt/<pkg>/tools/<name>.ts` in the project's
    directory or the nearest directory above it that has that package
    (Node's resolution, the nearest wins per package). One pure function
    in `packages/cli/src/tool/pick.ts` does it; `sol tool` and the stage
    both call it. Rejected: the project's directory only (`sol tool`
    today, `discover` in `tool/main.ts`). Checked: `packages/3d` and
    `packages/3d/demos` hold no `node_modules/@solidrt/3d`, and a
    project that is a member of a bun workspace has its packages
    hoisted to the workspace root. In each of them no default pattern
    would apply, and `assets/model.glb` would ship unconverted with no
    message. `sol tool` then lists what the project resolves, which is
    what an `import` in it gets.
19. **One declaration of the bun surface a tool may use,
    `@solidrt/cli/tool-env`.** Chose: `packages/cli/tool-env.d.ts`
    (`node:fs`, `node:path`, `process`), which a bun tool takes with
    `/// <reference types="@solidrt/cli/tool-env" />`, the shape of
    `vite/client`. It replaces `packages/3d/tools/node-env.d.ts`.
    Rejected: one copy per tool package (3d has one, the 2d tools of
    this wave and the next would add a second). The 2d and 3d programs
    already name `@solidrt/cli` in their `types`.

20. **`solidrt.assets` is an object: the rules in `files`, the loop's
    bounds beside them** (fix round 6, 2026-12-22; the maintainer decided
    that each loop bound gets a knob). Chose: `{ "files": [rules],
    "maxConversions": 8, "maxBatches": 64 }`, the shape of
    `solidrt.textures` (`{ compress, ..., files: [{ match, ... }] }`):
    the per-file entries named `files`, a later one winning, and the
    project-wide keys beside them, so one concept has one shape in both
    groups. A bound is a positive integer, else a TypeError naming the key
    and the values it takes; null or absent is the default. Rejected:
    `rules` for the list (a second name for what textures calls `files`);
    sibling keys of `solidrt` (`assetLimits`), which split one group in
    two; accepting a bare list as well (two spellings of one thing).
21. **An explicit reload converts before it takes its place in the
    rebuild queue** (maintainer, 2026-12-22, review finding 1). Chose: the
    reload runs the stage's loop on everything not fresh outside the
    queue, then queues; in its turn its loop takes only what went stale
    since (not the failed and unsettled ones it ran already). A save asked
    for meanwhile goes ahead with the earlier results and only bundles, so
    decision 11 holds for it. Rejected: the reload converting inside its
    slot, where a save behind it waited for its conversions (5.9 s
    measured by the review behind a 6 s conversion, against 0.7 s).
22. **A reload's turn takes the plan its loop ended with, from an idle
    queue** (lead, 2026-12-22, from open question 4). Chose: the
    turn uses the last plan of the reload's own loop while nothing a plan
    could see happened since that loop's last batch began (a mark the
    events clear: Findings, "An explicit reload plans once from an idle
    queue"), and plans again otherwise, after a loop that failed, and when
    that plan still leaves it something to take. Rejected: planning twice
    (one more hash of the tree per reload, 0.6 s per GiB measured); a
    hash cache by modification time (coarse file systems); a flag set
    only while a rebuild runs or waits, which misses a change that lands
    while the loop's last plan runs.

## Decisions that need the maintainer

The plan goes ahead with each recommendation.

1. **New public names.** The command `sol assets`; the package.json key
   `solidrt.assets`; the declaration file `<name>.tool.json`; the tool
   flag `--convert`; the core entry `@solidrt/core/convert` (its
   exports are listed under "The contract"); the type reference
   `@solidrt/cli/tool-env`; the control endpoint `/__control__/assets`
   and the MCP tool `get_assets`.
   "Convert" is the guardrail's word; the code says "bake" for the same
   thing today (`sol tool 3d/model` "bakes"). Recommendation: the names
   above, and "convert" in every new name and doc.
2. **Files under `assets/` change what they ship as, with no rule
   written.** Where: the default `sources` of the 3d tools. A project
   that today ships `assets/car.glb` and calls `loadGltf` on it will
   ship a `.sol3m` under that name, and `loadGltf` fails on it; the
   images and `.bin` of a `.gltf` stop shipping; an `assets/sky.hdr`
   ships as a `.sol3e`. In this wave `loadGltf` leaves the runtime, so
   the first case ends as intended. Recommendation: defaults on, as
   Godot and Unity do; `{ "match": "assets/**", "tool": false }` is the
   whole opt-out, and `sol assets` lists what happened to each file.
3. **Dev holds the push for a first conversion and serves the last
   result otherwise** (decision 11). Scenario: a cold checkout with a
   70-image model; `sol run` shows nothing for about a minute, with a
   progress line in the log every few seconds, once per source version
   per checkout. Recommendation: as decided. The dev badge on the client
   (`MUTED`, `INSTALLING`) could show `CONVERTING`; this plan does not
   add it (it is Rust in lattice); say so if it is wanted.
4. **`sol bundle` does not stage assets** (decision 13), against the
   item's first "done" text. Recommendation: as decided.
5. **The hull mesh bake is not built in this wave** (decision 17).
   Settled by the maintainer on 2026-12-21: it is the item
   `2d-hull-mesh-bake` of the next wave.
6. **`sol tool` finds tools above the project's directory** (decision
   18). Scenario: `cd packages/3d && bun run sol tool` prints "No tools
   installed" today, and the stage there would ship `assets/model.glb`
   as a glTF. Recommendation: Node's resolution for both. The visible
   change: `sol tool` in a workspace member lists the workspace's tools.

## Design

All of it is JavaScript in `packages/cli`, plus one runtime-free entry
in `packages/core`. No Rust changes. Placement: the stage is developer
tooling (packages/cli); the contract's types are shared by the stage and
by the tool packages (3d, 2d), so they live in core ("shared logic lives
in core"), in an entry that imports nothing of the runtime, as
`@solidrt/core/textures` does. Checked in the plan review: the tool
packages depend on core and not on the CLI (`peerDependencies` of
`@solidrt/2d` and `@solidrt/3d`), and the CLI already imports a core
entry (`lib/project.ts` reads `@solidrt/core/textures`), so core is the
one package both sides reach and no new package edge appears.

### The contract: `@solidrt/core/convert`

`packages/core/src/convert.ts`, exported as `./convert`.

```ts
/** The protocol version a declaration and a request carry. */
export const CONVERT_VERSION = 1
/** The flag the stage passes: `<tool> --convert <request file>`. */
export const CONVERT_FLAG = "--convert"

/** `<name>.tool.json`, beside `<name>.ts` or `<name>.flux.ts`. */
export type ToolDeclaration = {
  /** The protocol version the tool speaks. */
  convert: 1
  /** A short name of the format it writes, for listings ("sol3m"). */
  writes: string
  /** Patterns (matchesGlob's language, paths from the project root)
   * of the sources this tool converts when no project rule names the
   * file. Absent or empty: only a rule binds the tool. */
  sources?: string[]
  /** The groups of the project's `solidrt` key the tool reads. A change
   * to one reruns the tool on every source it converts. */
  settings?: string[]
  /** "production": the tool runs in production flows only, and dev
   * ships the source as it is. Absent: every flow. */
  profile?: "production"
}

/** What the stage writes to the request file. Every path is absolute
 * except `source`. The tool's cwd is `project`. */
export type ConvertRequest = {
  version: 1
  project: string
  /** The source, as its path from the project root, written with "/". */
  source: string
  /** Where the tool writes its one output file. */
  output: string
  /** Where the tool writes its ConvertResult, as JSON. */
  result: string
  /** The rule's `options` for this source; {} without a rule. */
  options: Record<string, unknown>
  /** A directory of this tool, kept between runs, for partial results. */
  cache: string
  profile: "dev" | "production"
}

export type ConvertResult = {
  /** Every file the tool read besides the source and package.json, as
   * paths from the project root, written with "/". Each joins the key:
   * a change to one converts the source again. */
  inputs: string[]
  /** The entries of `inputs` whose content is now inside the output.
   * A consumed file under assets/ is not shipped. An input that is not
   * listed here ships as before. */
  consumed: string[]
  /** The names of the files under `cache` this conversion read or
   * wrote. A cache file no record lists is deleted. */
  cache: string[]
}

/** The request file's path when `argv` asks for a conversion. */
export function convertRequestPath(argv: readonly string[]): string | undefined
/** A checked declaration. Throws a TypeError that names the key. */
export function toolDeclaration(json: unknown): ToolDeclaration
/** A checked request. Throws on another version or a missing field. */
export function convertRequest(json: unknown): ConvertRequest
/** A checked result (the stage reads it; a tool is outside code).
 * Throws on a missing list, a path that leaves the project, or a
 * consumed path that is not an input. */
export function convertResult(json: unknown): ConvertResult
/** Throws a TypeError that names the first key of `options` that is
 * not in `known`. Every tool calls it, so the rule "an unknown option
 * fails the conversion" has one implementation. */
export function checkConvertOptions(options: Record<string, unknown>, known: readonly string[]): void
```

The entry holds no file access: a tool reads its request and writes
its result with its host's own calls (`node:fs` under bun, `flux:fs`
under flux), and the entry checks the values.

The process protocol:

- The stage runs `<host> <tool bundle> --convert <request file>` with
  the project root as cwd.
- Success is exit code 0 with `output` and `result` written. The tool
  writes nothing else outside `cache`.
- Any other exit code is a failure. The tool's stderr is the message.
- stdout is progress. The stage prints each line with the source's path
  in front.
- Unknown `options` keys fail the conversion and name the key (the
  tool checks them with `checkConvertOptions`; the stage cannot know
  them).
- A tool keeps its command-line form (`sol tool 3d/model <in> -o
  <out>`). Both forms call one function in the tool.

### The project's rules: `solidrt.assets`

```json
"solidrt": {
  "assets": {
    "files": [
      { "match": "assets/sprites/*.xml", "tool": "2d/atlas" },
      { "match": ["assets/scan.ply"], "tool": "3d/splat", "options": { "sh": 2 } },
      { "match": "assets/rigs/*.json", "tool": "./scripts/rig.flux.ts", "timeoutMs": 60000 },
      { "match": "assets/raw/**", "tool": false }
    ],
    "maxConversions": 8,
    "maxBatches": 64
  }
}
```

`maxConversions` and `maxBatches` bound the stage's conversion loop
(decision 20, Findings "One convert loop").

```ts
type AssetRule = {
  match: string | string[]            // matchesGlob patterns from the project root
  tool: string | false                // an installed tool, a script path, or "ship as it is"
  options?: Record<string, unknown>   // handed to the tool
  timeoutMs?: number                  // a positive number; default CONVERT_TIMEOUT_MS
}
```

- A later rule wins. Without a matching rule, the declared `sources` of
  the installed tools apply.
- `tool` ending in `.ts` is a script path from the project root (the
  rule `sol tool` already has); a tool of a package outside `@solidrt`
  is named by its path under `node_modules`.
- Errors, each naming the key or the pattern: an unknown key; a pattern
  that matches no file (as `unmatchedTextureFiles` does); a tool that
  does not exist or has no `.tool.json`; two default tools on one file.
- `PROJECT_KEYS` and `ProjectConfig` in `packages/cli/src/lib/project.ts`
  gain `assets`. The rules are read and checked by the stage.

### The stage: `packages/cli/src/assets/`

Flux modules, no node builtins.

- `rules.ts`: read and check `solidrt.assets`; bind each file under
  `assets/` to a tool or to none. Pure, takes `matchesGlob` as a
  parameter.
- `tools.ts`: the installed tools with their `<name>.tool.json`, and
  the prepared tools. Discovery itself is one pure function in
  `tool/pick.ts` (decision 18): `installedTools(projectDir, names)`
  walks from the project's directory upward, reads
  `node_modules/@solidrt/*/tools/` at each level through the `names`
  function it is given (node's `readdirSync` in `sol tool`, `flux:fs`
  here), and keeps the nearest copy of each package. `discover` in
  `tool/main.ts` becomes a call to it.
- `cache.ts`: the cache directory.
- `stage.ts`: plan and convert.
- `main.ts`: the flux script the bun flows run.

```ts
type AssetState = "plain" | "consumed" | "fresh" | "stale" | "missing" | "converting" | "failed"

type PlannedAsset = {
  path: string            // "assets/car.glb"
  state: AssetState
  tool: string | null     // "3d/model"
  writes: string | null   // "sol3m"
  consumedBy: string | null
  file: string | null     // absolute file to ship: the source, or the cache object
  sha256: string | null   // of `file`
  size: number | null
  error: string | null    // the tool's stderr, state "failed"
}

type Stage = {
  /** Hash the tree, read the records, decide each file's state. Converts nothing. */
  plan(): Promise<PlannedAsset[]>
  /** Convert what `plan` found stale or missing; `only` limits it. */
  convert(assets: PlannedAsset[], only?: "missing"): Promise<{ converted: string[]; failed: string[] }>
  /** Kill running conversions and refuse new ones. */
  stop(): void
}
function createStage(opts: { project: string; profile: "dev" | "production"; log: (line: string) => void }): Stage
```

States: `plain` has no tool. `consumed` is in the `consumed` list of a
conversion and is not shipped (an input that was only read stays
`plain`, or whatever its own tool makes it). `fresh` has a record whose
key and inputs match.
`stale` has an earlier result under another key. `missing` has none.

The key of a conversion is the sha256 of the canonical JSON (sorted
keys) of: `STAGE_VERSION`, the tool's name and bundle hash, the rule's
options, the profile when the tool declares one, the `solidrt.<group>`
value of each declared settings group, and the source's sha256. A
record is fresh when its key matches, every recorded input still has
its recorded sha256, and its object exists.

The cache, `<project>/.solidrt-data/assets/`:

```
records/<sha256 of the asset path>.json   { path, tool, key, inputs: [{ path, sha256 }], consumed: [..], cache: [..], output, size }
objects/<sha256 of the output>            the converted files
tools/<name>.<host>.js                    the prepared tool bundles
cache/<tool name>/                        each tool's own partial results
work/<pid>-<n>/                           request, result and output of one running conversion
```

- A record and an object are written to a temporary name and renamed
  (`write(..., { atomic: true })`), so two processes (a dev server and a
  `sol pack`) never see half a file. There is no shared index and no
  lock: at worst both convert the same source.
- A conversion's `work` directory is removed when it ends, on every
  outcome.
- After a `convert` that left nothing stale, the stage deletes records
  of paths that are gone, objects no record names, and cache files no
  record lists. An earlier result stays until its replacement is
  written: dev serves it meanwhile.
- A corrupt record reads as no record.

Prepared tools: the stage needs each tool as one plain-JS file and its
hash. Only bun bundles, so the stage runs `sol assets --prepare <out
dir> <tool>...` (bun, `packages/cli/src/assets/prepare.ts`) once per
stage (a command's run, a server's lifetime), for the tools the plan
binds. It writes `tools/<name>.<host>.js` (`buildFluxScript` for a flux
tool, `Bun.build` with target `bun` for a bun tool) and prints
`[{ name, host, script, sha256 }]`. A conversion is then `flux <script>
--convert <request>` or `bun <script> --convert <request>`, with
`fluxScriptEnv`.

### `sol assets`

`packages/cli/src/assets/command.ts` (bun; the command's `main`), which
runs the flux script (`dist/stage.js` in a published CLI, built per
launch in a checkout, as the dev server is).

```
sol assets                  Convert what is stale. Print one line per file that is not plain.
sol assets --dev            The same, for the dev profile (default: production).
sol assets --output <dir>   Also write the built tree to <dir>/assets/.
sol assets --json           One AssetsOutput object on stdout (the contract of pack, render and test).
```

```ts
// packages/cli/src/types/assets.d.ts, shared by the bun and flux sides
export type BuiltAsset = { path: string; file: string; sha256: string; size: number }
export type AssetsOutput = { assets: BuiltAsset[] }
```

The listing: `assets/car.glb  3d/model -> sol3m  converted in 4.1 s`,
`assets/car.bin  used by assets/car.gltf, not shipped`, `assets/a.glsl
cli/strip-glsl  fresh`. A failure prints the tool's stderr and exits 1.
`--output` refuses a directory that is not empty and holds no earlier
output of it, as `sol bundle` does.

### The build flows

`packages/cli/src/lib/assets.ts` (bun):

```ts
/** The project's assets as built: converted where a tool is bound.
 * Empty without a project or without an assets/ folder (nothing runs). */
export async function buildAssets(projectDir: string | null, profile: "dev" | "production"): Promise<BuiltAsset[]>
```

- `collectAssets(dir, built)` in `lib/project.ts` takes the built list
  instead of walking `assets/`; `walkAssets` goes. The font and icon
  checks read the built list.
- `bundleWith` and `bundleSolid` take `assets: BuiltAsset[]` for the
  manifest.
- `pack/layout.ts` (`buildPackFolder`), `render/main.ts` and
  `test/main.ts` (`stageApp`) copy each asset from `file`. The folder,
  the single file, `--app`, the APK and the iOS bundle all go through
  `buildPackFolder`, so they need no change of their own.
- Profiles: `sol pack` and `sol render` are production; the dev server
  and `sol test` are dev.

### The dev server

- `rebuild.ts`, `rebuildAndBroadcast`:
  1. `stage.plan()`.
  2. If a file is `missing`: log `[cli] Converting <n> asset(s) before
     the first run: <paths>`, `stage.convert(plan, "missing")`, a line
     every `CONVERT_PROGRESS_INTERVAL_MS` (5000) with the seconds so
     far. A failure returns the build error (the BSOD), with the tool's
     stderr.
  3. Write the built list to `<cacheDir>/assets/built.json` and run
     `sol bundle --json --dev --assets-json <file>`.
  4. Latch and send as today. `state.assetFiles` maps each manifest
     path to its file.
  5. If a file is `stale`: start the background conversion unless one
     runs. When it ends with something converted, queue a rebuild
     through the watcher's one path (`building`, `dirty`).
- `main.ts`, the `/assets/` route: a path in `state.assetFiles` is
  served from that file (range requests as today); any other path is a
  404, so a consumed file is not reachable in dev either.
- `watcher.ts`: beside the `assets/` tree, watch the recorded inputs
  that lie outside it.
- `control.ts`: `GET /__control__/assets` returns `{ assets:
  PlannedAsset[] }` (without `file`); `mcp/main.ts` adds `get_assets`.
- Shutdown: `release()` calls `stage.stop()` beside `stopWatcher()`.
  The stage holds a `Child` for every process it starts and gives every
  `output()` call a `timeoutMs`.
- `server/args.ts`: `--raw-assets` serves `assets/` as it is and
  converts nothing; it is in the usage text of `run` and `server` (a
  knob is documented, not hidden). `sol demo` passes it: a
  shipped demos project holds built assets and has no tool installed.
  `packages/cli/Makefile` builds a demo's assets with `sol assets
  --output $(@D)` in place of `cp -r`.
- A prebuilt entry (`.sol.js`) is no special case: its assets are the
  project's, converted like any other run.

### The tools

- `packages/3d/tools/model.tool.json`: `{ "convert": 1, "writes":
  "sol3m", "sources": ["**/*.glb", "**/*.gltf"], "settings":
  ["textures"] }`. `model.flux.ts` gains the `--convert` form; options
  `{ compress?: boolean }`. It reports the external `.bin` and image
  files as inputs and as consumed. Each encoded image is kept in `cache` under the
  sha256 of (image bytes, codec, quality, srgb), and a hit skips the
  encode.
- `splat.tool.json`: `sources` `**/*.ply`, `**/*.splat`, `**/*.spz`;
  options `sh`, `shEncoding`, `keepOrientation`, `antialiased`.
- `environment.tool.json`: `sources` `**/*.hdr`; options `size`.
- `packages/cli/tools/strip-glsl.ts` and `strip-glsl.tool.json`:
  `sources` `**/*.glsl`, `**/*.vert`, `**/*.frag`, `"profile":
  "production"`. It calls `stripGlslComments` of
  `src/bundle/glsl-comments.ts`. `packages/cli/tools/` is a new folder:
  `"tools/"` joins `files` in `packages/cli/package.json`, or the
  published CLI ships no `cli/strip-glsl`.
- The bun tools of 3d (`splat.ts`, `environment.ts`) reference
  `@solidrt/cli/tool-env` (decision 19) from the base commit on.
- The loaders need no change: `loadModel`, `loadSplat` and
  `loadEnvironment` read by content already (checked: none looks at the
  extension).

### Docs

`packages/cli/agents/assets.md` (the stage, the rules, the opt-out,
what dev serves), a new `packages/cli/agents/tools.md` ("Read before
writing a tool": the contract) with its line in `packages/cli/AGENTS.md`,
the scaffold `AGENTS.md`, `packages/3d/AGENTS.md` and its models guide
for the tool side (the loader side is the sibling item's), `sol tool`
and `sol assets` in `lib/usage.ts`, the pages under `docs/` that
describe assets and tools (Simplified Technical English), the comment
block of `lib/project.ts`, `.github/workflows/release.yml` (`make -C
packages/cli dist/server.js dist/stage.js`; look up each action's
current release when touching the file) and `packages/cli/Makefile`.
`okf/done/build-output-dirs.md` and the backlog item
`gpu-compressed-textures.md` get their pointers updated.

One sentence for every guide of the wave, written once in
`packages/cli/agents/assets.md`: "Name the source file under `assets/`;
the dev server and the build convert it, and the app receives the
runtime's format under that path." The models guide of 3d and the
atlas section of 2d's AGENTS.md link it and do not explain the stage
again.

Not this item's edit: the `*.glb` line of `packages/cli/assets.d.ts`
and the matching word in `agents/assets.md` are removed by
`3d-gltf-parse-out-of-runtime`, after its examples stop importing a
`.glb` (removing it here breaks `sol check` on `examples/model.tsx`).
The bundler keeps inlining any binary import (decision 1); the typed
list drops `.glb` because no runtime API takes those bytes.

## Overlap with the wave

- **The tool contract is the wave's base commit** (confirmed by the
  plan review, 2026-12-21). `2d-atlas-map-import` (its `2d/atlas`
  tool), `2d-skeletal-sprites` in the next wave (its rig tool) and
  `3d-gltf-parse-out-of-runtime` (through the 3d tools) all write
  against it. The base is step 1 below, alone:
  - `@solidrt/core/convert` (`packages/core/src/convert.ts`, the
    `./convert` line in `packages/core/package.json`): the three types,
    the two constants, the five functions; its tests;
  - `packages/cli/agents/tools.md` with its line in
    `packages/cli/AGENTS.md`;
  - `packages/cli/tool-env.d.ts` (decision 19: the content of
    `packages/3d/tools/node-env.d.ts` plus `statSync(path): { size:
    number }`), `"tool-env.d.ts"` in the CLI's `files`, the two
    reference lines in `packages/3d/tools/splat.ts` and
    `environment.ts`, and `node-env.d.ts` removed.
  It has no dependency on the stage, so every lane can write and
  unit-test a tool (`--convert` with a request file) before the stage
  exists. Checked for the tools of this wave: `2d/atlas` (one source,
  one output, options `spreadPivots` and `maxBytes`, no input besides
  the source, the bun host) and the three 3d tools (the model tool's
  external files as inputs and consumed, its image cache, the
  `textures` settings group) need nothing the contract lacks. This item
  owns the contract; a lane that needs a field asks here.
- **`2d-atlas-map-import`.** Its tool declares no `sources` (decision
  3): `.xml` and `.json` are not its alone. A project rule binds it;
  the tool's own look at the first bytes is its input check, not a
  claim (decision 2 rejects binding by content). Its docs show the
  rule. Its output under `assets/hero.xml` is the frame table as JSON.
  Its command-line form stays. It needs the base commit and not the
  stage: its `--convert` test hands the tool a request file, as
  `model-convert.test.ts` does here. Its line in the `docs/` page on
  tools goes in after this item's docs are on the integration branch.
  The XML parser is that item's; it stays a bun tool (decision 17).
- **`2d-skeletal-sprites`.** The rig tool writes one container
  (decision 4). A Spine or DragonBones `.json` needs a rule; a format
  with its own extension may declare it.
- **`3d-gltf-parse-out-of-runtime`.** This item adds the `--convert`
  form and the declarations of the three 3d tools, because the stage
  cannot be tested end to end without one real tool. That item owns the
  runtime entry, the examples and the loader side of the docs. Its
  examples must load from a project's `assets/`: a file served on its
  own (`--file`) has no assets and no stage, and
  `packages/3d/examples/model-load.tsx` today relies on an untracked
  file in the repo root's `assets/`. Order in the lane: this item
  first. That item's examples run with `packages/3d` as the project,
  which works through decision 18. It owns the lane's one packed run
  on an Android device, and the `*.glb` typing (see "Docs").
- **`texture-anchor-and-frame-pivot`.** No shared code. Its frame
  table (`FrameEntry`) is what a baked hull mesh extends later
  (decision 17).
- **Files that two lanes edit** (text merges; the integrator takes
  them in the merge order of the wave file): `packages/3d/AGENTS.md`
  (this item's tool side, the glTF item's loader side, the anchor
  item's sprite material), `packages/cli/src/init/scaffold/AGENTS.md`
  (this item; the anchor item only if it names `anchor`), the `docs/`
  page on assets and tools (this item creates it; the atlas item adds
  one line).
- **`lane/dev-shutdown`, outside the wave.** As of today the lane has
  no commit; its plan is in the lane's worktree copy of its item. It
  rewrites `release` and the end of the shutdown in `server/main.ts`
  and `server/control.ts`, kills the children the server holds a handle
  for, and reaps leftover descendants before `exit`. This plan adds one
  call to `release()` (`stage.stop()`) and touches the `/assets/` route
  and `rebuild.ts`, which that lane does not. The assets lane rebases
  on it when it lands; the stage's rule (a handle for every child, a
  timeout on every `output()`) is that lane's rule C4. The dev test of
  this item checks that no process is left after a shutdown during a
  conversion.

## Tests

- `packages/core/tests/convert.test.ts`: the declaration, request and
  result checks (each wrong key throws and names it; a consumed path
  that is not an input throws), `convertRequestPath`,
  `checkConvertOptions`; the entry loads on the bare flux binary.
- `packages/cli/tests/tool.test.ts`: `installedTools` over a fake
  directory listing: a tool in the project's own `node_modules`, one
  found two levels up, the nearer copy of a package winning, none.
- `packages/cli/tests/asset-rules.test.ts`: later rule wins, defaults
  apply without a rule, `tool: false`, two defaults on one file, an
  unmatched pattern, an unknown key.
- `packages/cli/tests/asset-stage.test.ts`: a fixture project
  (`tests/fixtures/assets-app/`) copied to a temporary folder, with two
  script tools of its own (one bun, one flux) that count their runs.
  Runs the real `sol assets --json` through `flux:subprocess`. Cases: a
  first run converts and the object's bytes are right; a second run
  starts no tool; a changed source, a changed reported input, changed
  options and a changed settings group each rerun exactly the bound
  sources; a consumed input is not in the list and comes back with
  `tool: false`; an input that was read and not consumed stays in the
  list, and a change to it reruns the source; a failing tool fails the
  command with its stderr; a
  tool past `timeoutMs` is killed; the prune removes an orphan object
  and an unlisted cache file; a production-only tool does not run with
  `--dev`; `--output` writes the tree.
- `packages/cli/tests/asset-flows.test.ts`: `sol pack --folder` and the
  render stage on the fixture: each manifest entry's sha256 is the
  hash of the file in the output, a converted file holds the converted
  bytes, a consumed file is absent.
- `packages/cli/tests/dev-assets.test.ts`: a real `sol server
  --project` on the fixture with a temporary `HOME` (the setup the
  dev-shutdown lane's test uses). `/assets/<path>` returns converted
  bytes; a consumed path is 404; with a tool that waits (an option),
  the first push comes only after the conversion; after a change to the
  source, `/assets/<path>` returns the earlier bytes while
  `/__control__/assets` says `converting`, then the new bytes and a new
  generation; a shutdown during a conversion leaves no process.
- `packages/3d/tests/model-convert.test.ts`: the model tool with a
  request on a small `.gltf` with an external image: the output decodes
  (`decodeModel`), the result lists the image and the `.bin`, a second
  request with the same cache lists the same cache file and reads it.
- `packages/cli/tests/strip-glsl-tool.test.ts`.
- Every test removes its temporary folder through a guard, on every
  outcome.
- Commands: `bun run sol test` (all of the above run on the `flux`
  binary; `make -C flux flux` first), `bun run sol check`,
  `bun scripts/audit.ts`. No Rust tests change.
- Each new test file is first run against a planted fault (a key that
  ignores the options, a prune that keeps orphans) to prove it fails.

## Device runs and measurements

- No device run. Nothing in the runtime changes, and the loaders read
  by content already. The wave's "one packed run on an Android device"
  belongs to `3d-gltf-parse-out-of-runtime`, whose examples then load
  through the stage. For this item an APK is checked on the desktop:
  the payload holds `assets/<model>.glb` with the `.sol3m` magic and no
  consumed file.
- Second desktop OS (file and process code): the stage, flow and dev
  tests on Windows (`ssh evelien`, if the maintainer says the PC is
  free; else the CI `windows` job of `test-js`), before the final
  review. Things to watch there: paths with `\\`, `rename` over an
  existing object, killing a tool at its timeout.
- Measurements, release binaries, before and after, in the report:
  - the reload round trip of a dev server (change a source file, time
    to the latched push) on a project with no `assets/`, with 200 plain
    assets, and with one fresh converted model. The plan step hashes
    every asset per reload, as `walkAssets` does today.
  - `sol pack --folder` on the same three projects (the flux start the
    stage adds).
  - one cold and one warm conversion of a model with many images, and
    the rerun after a change to one `files` rule (expected: one image
    encoded).

## Done looks like

- An app that names `assets/car.glb` gets a `.sol3m` under that path in
  `sol run`, `sol test`, `sol render` and every `sol pack` form, with
  no command run by hand. The same holds for a `.hdr`, a splat capture,
  and a file bound by a rule to a project's own script.
- Saving the source in the editor reloads the app with the new result.
  Until the conversion ends the app keeps the earlier one.
- A second run of any flow converts nothing. A change to
  `solidrt.textures` encodes only the images it touches.
- A shader under `assets/` ships without comments from a production
  flow and with them in dev.
- `sol assets` and `/__control__/assets` say what each file ships as
  and why.
- `sol tool <name> <in> -o <out>` works as before.
- The tests above pass on Linux and on a second desktop OS; the
  measurements are in the report; docs and AGENTS files are updated;
  the item is in `okf/done/` with the index regenerated.

## Steps

1. `@solidrt/core/convert` with its tests, `agents/tools.md`, and
   `@solidrt/cli/tool-env` with the 3d tools moved to it. The wave's
   base commit (its full content is under "Overlap with the wave").
2. `assets/rules.ts`, `ProjectConfig.assets`, the rules tests.
3. `installedTools` in `tool/pick.ts` with `sol tool` on it;
   `assets/tools.ts`, `assets/prepare.ts` (`sol assets --prepare`),
   `assets/cache.ts`.
4. `assets/stage.ts` (plan, key, convert, bounds, prune), `main.ts`,
   the command, `dist/stage.js` in the Makefile and the release
   workflow, the stage tests with the fixture's script tools.
5. The 3d tools: declarations, the `--convert` form, the image cache;
   `cli/strip-glsl`; their tests.
6. The bun flows: `lib/assets.ts`, `collectAssets`, pack, render, test;
   the flow tests.
7. The dev server: plan and hold in `rebuild.ts`, the route, the
   background conversion, the watcher, `/__control__/assets`,
   `get_assets`, `stage.stop()`, `--raw-assets` and the demos build;
   the dev test.
8. Docs, usage text, AGENTS files.
9. Measurements, the second OS run, the review; then `git mv` to
   `okf/done/` and the index.

## Findings

Recorded while building steps 2 to 9 (2026-12-22).

- **flux prints warnings and errors on stderr.** The flux binary (and
  fluxrt) printed every console level on stdout, so a flux script whose
  stdout is a contract could not keep its log off it. Decided by the
  maintainer (2026-12-22) and done here: "log" and "debug" on stdout,
  "warn" and "error" on stderr (`forge::tty::write_error_line`), as Node,
  Deno and Bun do. The stage script prints its built tree as JSON on
  stdout with `--json` and its listing on stderr then; `sol assets`, pack,
  render and test run it so, and `sol assets --json` passes the JSON on.
  A failed tool's message is its stderr under both hosts. flux test runs
  are untouched (their console goes into the records), and the dev server,
  `sol tool` and `sol run` pass both streams through. What printed on
  stdout and now does not: every `console.warn` and `console.error` of a
  flux script (the dev server's `[cli]` errors, a flux tool's messages),
  a failed `console.assert`, a `console.trace` (at "error" now, as Node,
  Deno and Bun give it; it was "log"), and an uncaught error's report.
  `sol assets` prints its listing on stderr (stdout is the JSON's).
- **flux:fs removes files only.** No directory removal, so a
  conversion's work files are flat (`work/<pid>-<n>.request.json`,
  `.result.json`, `.output`) and removed one by one; the prune removes
  the work files of a pid that is gone. Tests remove their folders with
  `rm -rf` / `cmd /c rmdir /s /q` through flux:subprocess, as the
  dev-shutdown lane's harness does.
- **Two type programs, two folders.** The stage is a flux program and
  `sol assets` a bun command, and `sol check` types an entry by the
  nearest tsconfig. So the flux half is `packages/cli/src/stage/` (its
  own flux-typed tsconfig, excluded from the cli's bun program, like
  `src/server/`) and the bun half `packages/cli/src/assets/` (the
  command, `prepare.ts`). The contracts between them (`BuiltAsset`,
  `PlannedAsset`, `PreparedTool`) are in `src/types/assets.d.ts`.
- **`Bun.build({ metafile: true })` lists a build's inputs** (relative to
  the cwd). `sol assets --prepare` reports them, and the stage re-prepares
  a tool when one changed (size or mtime): a project's own tool script,
  or a package source in a workspace, converts its sources again without
  a server restart. The dev server watches those files too.
- **The manifest left `bundleWith`.** Only the callers that ship a bundle
  (bundle --json, render, test) build one, from the stage's built tree,
  so `sol check` and the module probe of `lib/runtime.ts` convert
  nothing.
- **A tool's identity does not cover its host.** The key holds the
  prepared bundle's hash, not the flux or bun binary that runs it; a
  release that changes only the texture encoder converts nothing again.
  The model tool's image cache carries `IMAGE_CACHE_VERSION` for a change
  of its own encode call. flux reports no version of its own to key on.
- **Measurements** (release flux of the main checkout for both sides,
  `SOLIDRT_HOME` there; "before" is the main checkout's CLI at 4935270d,
  "after" this branch; medians):

  | | before | after |
  |---|---|---|
  | dev reload round trip, no assets/ (7 runs) | 787 ms | 787 ms |
  | dev reload round trip, 200 plain assets of 16 KiB | 767 ms | 797 ms |
  | dev reload round trip, one fresh converted model | 786 ms | 726 ms |
  | `sol pack --folder`, no assets/ (5 runs) | 648 ms | 630 ms |
  | `sol pack --folder`, 200 plain assets | 606 ms | 664 ms |
  | `sol pack --folder`, one fresh converted model | 643 ms | 620 ms |

  The plain-asset cost is the stage's start (the stage script built per
  run in a checkout; a published CLI ships it) and the hashing of every
  file, about 30 ms in a reload and 60 ms in a pack. A 24-image glTF
  (512x512 images): the hand-run bake on main 6.3 s every time; through
  the stage 4.7 s cold, 85 ms for a second run (fresh, nothing runs),
  0.65 s after one `solidrt.textures.files` entry changed (1 image
  encoded, 23 read from the cache).

Recorded in the review's fix rounds (2026-12-22); each replaces what an
earlier round wrote on the same subject.

- **When a source is stale: one rule for everything a conversion
  depends on.** A conversion depends on its source, its tool's prepared
  bundle, package.json when the tool declares a settings group, and every
  input it reported. Before each run the stage reads each one's time and
  then its content; the key is made of the source's and the bundle's
  hashes and the settings, so a record names the bytes that were
  converted, not the ones the plan saw (a source saved while it waited in
  its lane and restored before the next plan was recorded fresh with the
  wrong output before). After the run a known file moved when its time
  differs and its content too, so a tool that writes back the bytes it
  read settles in one run; a file new to the run moved when its time is
  not more than `MTIME_CLOCK_SLACK_MS` (100 ms) before the run's start. A
  reported input is hashed, then its time read, so a write after the tool
  read it shows in one of the two. Anything that moved runs the
  conversion again once the files held still for `CONVERT_QUIET_MS` (100
  ms, the watch's debounce, as webpack's aggregateTimeout;
  `CONVERT_QUIET_LIMIT_MS`, 2 s, at most per wait), so a burst of saves
  ends before the rerun and the rerun reads its last bytes;
  `CONVERT_ATTEMPTS` (3) runs at most, whether the run succeeded or
  failed. A failed run reports no inputs, so every file under `assets/`
  counts as one, and is known for the rerun. The fixed dependencies (the
  source, the tool's bundle, package.json) are kept by their role, never
  in a map keyed by a name, and the inputs by their paths, apart: a tool
  bound as `scripts/x.ts` that reports `scripts/x.ts` as an input (a
  script that reads itself), and a script under assets/ bound to itself
  as `tool: "assets/tools/up.ts"` (the tool's name is its source's path),
  each compared one file with another and ended "kept changing (3 runs)"
  before. The other maps of the stage are keyed by one role each (a
  source's path, a tool's name, an input's path), or by a file whose
  content is the same whatever role reads it (the plan's and the batch's
  hash memos).
- **Limits of that rule.** A file changed and changed back to the same
  bytes within one run reads as not moved, and the output may hold the
  bytes in between (content decides once the time moved). An input new to
  a run is judged by its time against the wall clock less 100 ms: on a
  file system whose timestamps are coarser than that (FAT's 2 s, HFS+'s
  1 s) a write during the run can carry an earlier time and be missed; the
  next change to it converts again. A failed first run reports no inputs
  and the stage watches only `assets/`, so a fix to a file outside
  `assets/` that the tool read (a rule's script reads a shared table)
  converts nothing until a reload or a save of the source.
  `hashFile` throws for a file that is there and cannot be read (a
  directory, no read permission), so null means only "did not exist": a
  shipped file the plan cannot read fails the plan naming it; a recorded
  input that cannot be read now compares as changed in a plan (the source
  is stale); an input a run reports that cannot be read fails that
  conversion with a message that names the input, and the failure keeps
  what the other inputs were (that one as unreadable), so a change to one
  of them converts again. It failed before with the bare hash error and
  kept nothing, so no input change converted it again.
- **Settled outcomes.** A conversion ends converted (a record), failed,
  or unsettled (its dependencies still moved in its last run). The last
  two write no record and are kept per source with `seen`: the times and
  contents, read after the last run, of the files it may have read (the
  inputs its result reported; after a failed run every file under
  `assets/` and the inputs reported before). Either is planned stale (or
  missing) again once one of them moves after that (time, then content),
  a file under `assets/` is new after a failed run, or the key changes;
  an unsettled source's key is that of what is on disk after its last
  run. So a tool that writes its own input stays unsettled (its write is
  before `seen`), and a save after it converts: the review's case, an
  input saved every half second through a 1.5 s tool's runs and once more
  later, now converts the later save in dev. A fresh record outranks the
  outcome kept here (another process may have converted what failed
  here), and the outcome of a source that is gone or no longer bound is
  dropped. The error names the files and blames no tool.
  `RecordedInput.sha256` null means only "did not exist".
- **One convert loop.** `Stage.settle(take, hooks)` makes its own first
  plan, converts what `take` takes, plans again, until nothing it takes is
  left. A caller passes what to take, never a plan: the dev server's
  background loop was handed the plan from before `sol bundle` (0.7 s or
  more), so a source a reload had converted meanwhile converted twice.
  The cap counts per source: a source this loop has not converted yet is
  always taken (failed and unsettled ones too, once), and one converted
  `MAX_SETTLE_CONVERSIONS` (8) times that is stale again is made
  unsettled when the loop ends, under the key and `seen` of that moment,
  with an error naming the others capped with it. Before, the loop counted
  batches: an exporter writing twelve sources one after another, each
  saved while the one before it converted, left the ninth unsettled with
  a false "still stale after 8 conversions", and in one run with its old
  bytes. Tools that write each other's sources still stop (one of them
  reaches its cap; the other is fresh then), and the dev server's own
  pushes do not start them again (they ran 771 times in 45 s before the
  cap); a change after that, an explicit reload, or `sol assets` does.
  The cap per source does not bound a loop on its own, since a source the
  loop has not converted yet is always taken: a tool that writes a new
  source under `assets/` on every run (a generator with a counter in its
  file name) kept one loop going for as long as it did. Decided by the
  guardrails (bound everything that comes from outside), so a loop runs
  `MAX_SETTLE_BATCHES` (64) batches at most; past that every source it
  would still take is unsettled, its error naming the limit ("not
  converted, since the conversion loop ended after 64 batches
  (solidrt.assets.maxBatches)"), as the cap leaves its own; a failed or
  unsettled source among them keeps its own error (the loop's end is not
  why it did not convert). Only another loop of the same process makes a
  source failed that a loop has not run yet, so a dev test reaches that
  case: `maxBatches` 1, a reload's loop held in its first batch, and the
  background loop failing a source that was fresh at the reload's first
  plan; the reload's second batch would take it. Batches are counted, not the sources that appear in
  a loop or its conversions: a batch takes everything that went stale or
  appeared since the one before, so files copied in while a loop runs
  take one or two batches however many they are (a ceiling on new sources
  would leave the ones past it unsettled), the twelve-source exporter
  about a dozen and tools that write each other's sources about twice the
  cap. Both bounds are knobs (decision 20): `solidrt.assets.maxConversions`
  and `solidrt.assets.maxBatches`, read with each plan, the defaults
  `MAX_SETTLE_CONVERSIONS` and `MAX_SETTLE_BATCHES` in `rules.ts`; each
  error names its key, and a test sets each and counts the runs. The
  tests' chain
  (the flux fixture tool, release flux) reaches it in about a second of
  `sol assets`. The dev server's three paths are three `take`s: the held
  first push (no result yet), an explicit reload (everything not fresh; a conversion of an
  older save that runs now is waited for, and the next batch converts the
  current bytes), and the background after a push (stale with an earlier
  result, a push after each batch that converted; the push's plan only
  says whether to start it). `sol assets` takes everything not fresh. A
  change during a background batch needs no wake-up: the loop plans again
  when the batch ends. `hooks.before` gets what a batch takes (the dev
  server's "Converting n asset(s)" lines name what the loop's own plan
  took), `hooks.after` its outcome and the plan after it.
- **One rebuild at a time.** A save's rebuild and an explicit reload ran
  `rebuildAndBroadcast` at once (the watcher serialized only its own), and
  each latched when its bundle ended: a save that planned with a source
  stale (its earlier result listed) could push after a reload that had
  converted it, so the app kept the earlier bytes and nothing converted
  them again (fresh). Both also wrote the one `built.json` their bundles
  read. Decided by the guardrails (a correctness fault), so rebuilds run
  one at a time, in the order they took their places: one asked for while
  one runs waits for it; a save joins the rebuild waiting to start, which plans
  after its change and does as much or more (several waiting saves are one
  rebuild); an explicit reload converts first, outside the queue, then
  takes its place, never joins a waiting one, and plans for itself when it
  runs (a `/load` sets the entry before it asks; decision 21), or takes the
  plan its loop ended with from an idle queue (decision 22). The first
  push's hold and the background loop are as before: the background
  converts beside the queue and its push is a save's. The cost is a reload
  that meets a running rebuild: it answers after that one's push and its
  own. Only the bundle separates a rebuild's last plan from its push, so
  the stale latch itself depends on two bundles' times and no fixture wait
  forces it; the test forces the order instead: a save's push held for a
  slow first conversion whose source then goes, and a reload asked for
  meanwhile. Without the queue the reload pushes first, every run; with it
  the save's push comes first (with the new bytes, which the reload
  converted before it queued), the reload's next and before it answered,
  no later push goes back to the earlier bytes, and the latched push
  serves the new ones. A second test holds a reload's conversion 6 s and
  saves a code file meanwhile: the save's push comes within 3 s with the
  earlier result (behind the reload in its slot it came after the
  conversion), and the reload's push after it with the new bytes.
  A shutdown ends the queue: every rebuild asked for or queued then
  answers "The server is shutting down" at once (a reload answers 503,
  not `ok`), and the one running skips its bundle or its push. Before,
  six queued reloads kept a shut-down server alive 3.7 s, one bundle
  each. A failed or unsettled result is logged once per outcome: a rerun
  of it that fails the same way (an explicit reload after the
  background's failure) adds no line; a batch that takes it after a
  change does.
- **An explicit reload plans once from an idle queue.** Since decision 21
  a reload with nothing to convert planned in its loop before the queue
  (`convertForReload`) and again in its turn (`planAssets(true)`), so it
  hashed every file under `assets/` twice (+0.57 s on a 1 GiB tree,
  measured at 504cb580). Now (decision 22) `convertForReload` hands its
  loop's last plan to its turn under a mark, `reloadMark` in
  `server/rebuild.ts`. The loop sets the mark as it starts and as each of
  its own batches starts (it plans again after it). These clear it
  (`forgetReloadPlan`): every watched change (`watcher.ts` `onChange`,
  while reload-on-save is paused too, and the rebuild main.ts asks for a
  listed file that is gone); each batch of a rebuild's loop or the
  background's, as it starts and ends, and that loop's end; a save's
  rebuild that takes its place or joins the waiting one; every turn's
  start and end; the shutdown. Another reload's loop only takes the mark
  for its own, as it starts and as each of its batches starts; its batch
  ends and its loop's end clear nothing. The turn takes the plan only
  while the mark holds, and only when the plan leaves it nothing to take
  (else its loop would take it: the plan only stands in for the loop's
  first one). So from a busy queue the turn always plans again (the
  rebuild ahead of it ended), and from an idle one nothing but promise
  jobs ran between the loop's end and the turn, and nothing but `cap` ran
  in the loop after its last plan (it reads records and files when a
  source is over its bound): the plan is as new as one made there. A
  change while that plan ran or after it clears the mark only when it is
  to a watched path and its event arrives before the turn starts. The
  reuse is right all the same: the plan started after the reload was
  asked, so it holds every change made before the request, and a change
  made while the reload runs races it whichever plan the turn takes (one
  of the turn's own can miss it too); the mark only narrows that race. No
  modification time is trusted, and no plan outlives its reload.
  Tests (`dev-reload-plan.test.ts`, the rebuild path in the test's
  process, `dev-in-process.ts`, on a stage that counts its plans and
  names the end of a reload's loop, which no server line marks): a no-op
  reload plans once (twice without the reuse); with reload-on-save
  paused, a change that lands once an idle reload's loop ended, its event
  in before the turn, makes the turn plan again and push the new bytes
  (without the watcher's guard the turn takes the plan and pushes the
  earlier ones: from an idle queue only that event clears the mark, and a
  paused watch clears it too); a save, and a background batch with
  reload-on-save paused, that land while a reload waits behind a held
  rebuild make its turn plan again and push the new bytes (with the turn
  always taking the plan, its push carries the earlier ones). Behind a
  held rebuild the turn's start and end and the event each clear the
  mark, so those two tests fail only with both guards gone. Measured (release flux, a `sol server` of each side with a
  HOME of its own in a scratch project on tmpfs outside the repo, a
  one-line app, `POST /__control__/reload` with nothing to convert, 3
  rounds of 7 after two warm-ups, the sides alternated; "before" the CLI at
  bcbe80b6, "after" with this change; medians, the range in brackets; load
  average 8 to 13): 200 plain files of 16 KiB, 214 ms (202 to 231) before
  and 194 ms (186 to 207) after; 64 plain files of 16 MiB (1 GiB), 1352 ms
  (1310 to 1435) before and 757 ms (724 to 973) after, -0.60 s: the one
  hash of the tree less.
- **A tool's stderr.** On a failure it is the message; on a success its
  lines are logged after the exit, each after the source's path, within
  the same `MAX_ERROR_LENGTH` (64 Ki characters, then a line says it was
  cut). Since flux prints `console.warn` on stderr, a flux tool's warnings
  were dropped before (`agents/tools.md` says so now).
- **A tool's output after its exit.** A tool that starts a process of its
  own passes its stdout and stderr on, and they end only when the last
  holder exits. The stage waits for the exit status, then reads the
  output `OUTPUT_DRAIN_MS` (500 ms) more at most (after a kill, not at
  all), and accepts the result: a tool that exits 0 and leaves a child
  converts. The child itself lives on: flux:subprocess kills the one
  process it started (open question 3).
- **No incremental digest, so hashing is bounded by a lane.** flux:fs
  reads a file whole (`bytes()`, or `read(offset, length)`), and Web
  Crypto has no incremental digest: a file is hashed from one buffer. A
  plan hashed every file at once, so its peak memory was the size of the
  tree. `cache.ts` hashes through one lane per process,
  `HASHES_IN_FLIGHT` (8) files and `HASH_BYTES_IN_FLIGHT` (64 MiB) at
  once; a larger file is hashed alone. Measured on release flux,
  "before" the stage at ecc36667 (the stage script run directly, 3 runs
  each, the tree in the page cache, load average 5): a tree of 300 plain files of 4 MiB peaked at 1171 to
  1231 MiB resident before and at 63 MiB after, in 0.80 s before and
  0.78 s after. The dev reload round trip with 200 plain assets of
  16 KiB (7 runs, twice): 787 and 777 ms before, 787 and 777 ms after.
  A conversion hashes its source and its bundle before each run, and its
  known inputs (the earlier record's, or the last run's) too. Measured by
  the review (release flux, a 512 MiB source): a cold `sol assets --dev`
  went from 1272 to 1330 ms to 1875 to 1893 ms, an all-fresh run from 665
  to 688 ms to 663 to 672 ms: about +1.2 s per GiB per conversion
  attempt. The known inputs' hash before the run, measured here (release
  flux, the stage script of the lane's head against this one, a bun tool
  that reports a 512 MiB input it does not read, 6 runs each, load
  average 10 falling to 2): after a change to the source 1791 to 1814 ms
  before, 1770 to 1814 ms after (the plan no longer hashes the inputs of
  a record whose key differs, which pays for it); after a change to the
  input 1808 to 1837 ms before, 2388 to 2435 ms after, the same +1.2 s
  per GiB. A cache of hashes by modification time across plans would save
  it, at the cost of trusting an unchanged time on a coarse file system
  across a plan; not done.
- **One read of a file per batch.** A failed run depends on every file
  under `assets/`, so each failing source hashed all of them after its
  run, and again before each rerun: 25 failing sources beside 512 MiB of
  plain files took 15 to 16 s per run. `convert()` now keeps one read of
  each file per batch (its time and size, then its content), hashed again
  only when its time or size changed; it is dropped with the batch, so a
  time is trusted within one batch only, as the staleness rule trusts it
  between a run's two reads. A plan checks a failed source's files
  through its own one-hash-per-file memo. Measured (release flux, the
  stage script run directly on a project of 25 failing sources and 8
  plain files of 64 MiB, the head of the lane against this change, 3 runs
  each, load average 12 to 16, falling to 4 at the end): with bun tools
  15.6 to 16.0 s before, 1.86 to 1.89 s after; with flux tools 15.6 to
  16.1 s before, 1.97 to 2.04 s after; without the large files 150 to
  172 ms and 304 to 340 ms before, 132 to 142 ms and 259 to 284 ms after.
  What is left is three hashes of the tree: the plan, the batch's
  failures, the plan after the batch.
- **The watch is armed before the server says so.** The watch on
  `assets/` was added after an `exists()` check that resolved later, so
  a save in the first moments after "Reload on save is on" could be
  missed. `armWatcher` is async now, and the line prints once the watch
  is whole. The dev tests wait for "[cli] Change detected" after each
  save instead of a fixed time.
- **The prune guards.** It could delete what a second process (a dev
  server beside a `sol pack`) had stored and not yet recorded, and the
  earlier results the clients of the last push still fetch. It does
  nothing while a live process has a work file younger than the longest
  a conversion can run (`CONVERT_ATTEMPTS` times the longest bound of
  the project's rules, plus `PRUNE_GRACE_MS`): an older one was left by
  a crashed process whose pid was taken since, and goes. It keeps
  objects and cache files younger than `PRUNE_GRACE_MS` (60 s), and it
  says whether it ran: the dev server keeps it due until one did. It
  leaves the temporaries of atomic writes alone (`.<name>.<pid>.<n>.tmp`
  in `records/` and `pins/`, flux:fs's): it removed every name in
  `pins/` that did not end in `.json`, and every record it could not
  read, which took another process's write in progress (its rename then
  failed). One a crash left stays; it is no larger than a record. A
  `sol assets` or `sol pack` deleted an older object a running dev
  server still served (its record replaced): a live process now pins
  what it serves or ships, `pins/<pid>.json` naming the objects, which
  every prune keeps while that pid lives and removes after. The dev
  server pins each push's files and drops its pin at shutdown; a bun flow
  has the stage pin the built tree for the bun process (`--pin <pid>`)
  and removes the pin when it exits, after its copy. A pid taken by
  another process after a crash keeps its objects until that one ends.
  The dev server's pin is best effort: a pin it cannot write is a warning
  and the push goes out (a failed write ended reload-on-save before: the
  rebuild threw, and the watcher's `building` stayed set). The watcher's
  rebuild ends in a `finally` (a rebuild that throws is a failed one; the
  test makes the built tree's list a folder, so its write throws), a
  change made during a rebuild queues the next under its own name, and one
  a pause during the rebuild dropped is dropped with its name (a later
  "Change detected" line named it before). A bun flow's pin is tested
  while the flow runs: `sol assets --json` with its stdout unread waits in
  its write of the tree, after the stage, and the pin `pins/<its pid>.json`
  names the converted files.
  The dev server's `/assets/` route queues a rebuild when a listed file
  is gone all the same (deleted by hand), which converts it again; while
  reload-on-save is paused that rebuild waits, as every change does, for
  the next reload (a push then would carry the agent's unfinished edits),
  and the file answers 404 until then, which the log line says.
- **A signal to a bun flow.** `sol assets`, pack, render and test catch
  SIGINT and SIGTERM while the stage runs and after: they send the
  signal to the stage script, which stops its tools (`Stage.stop`) and
  exits with 128 and the signal's number; after `STAGE_STOP_MS` (5 s)
  the stage is killed. Then they remove their pin and their
  `sol-assets-*` folder and exit the same way. Before, the stage and its
  tool ran on after the bun process, its pin named a dead pid, and its
  folder stayed. flux:process signals are Unix only, so on Windows bun's
  kill ends the stage without its tools (open question 3).
- **flux:test stops a test at 30 s, a file at 120 s.** A test stopped
  there reports a bare "Timed out" and never runs its finally blocks;
  its engine's drop kills the processes it started, not theirs (a `sol
  server` launcher's flux server lived on). The asset tests bound every
  wait by what is left of the 30 s less `TEARDOWN_MS` (5 s), so they fail
  with the command's output, and every dev server gets a detached reaper
  that ends it once the test process or the test's project is gone (the
  runner empties the sandbox before the next test). The dev tests are in
  two files (`dev-assets`, `dev-convert`) to stay well inside 120 s.
- **The fixture's own app test runs on a copy.** In the fixture's
  `tests/` it ran in place under every `sol test` and left a stage cache
  there, which the harness then copied into every later test (stale
  results, a first push that never waited). It is in `app-tests/` now,
  which no discovery reads; `asset-flows.test.ts` runs it under `sol
  test` on a copy, and the copy never takes `.solidrt-data/`. Without a
  dev client (the CI job of the flux tests builds none) that test checks
  the staged tree only; the CI job of the app tests builds flux and
  fluxc beside its client and runs `asset-flows.test.ts` again, where it
  fails unless the app reads the converted assets on a real client.
- **Deviations from the design above.** `convert()` no longer prunes,
  takes no `only` and is not on `Stage`: settle() is its one caller.
  `Stage.prune()` is a call of its own (`sol assets`
  after a run that converted and left everything plain, consumed or
  fresh; the dev server after a push whose plan is all of those, when a
  conversion ended since the last prune that ran), and every caller
  converts through `Stage.settle(take, hooks)`, which plans itself. An
  explicit reload waits for every source that is not fresh. `AssetState`
  has an eighth state, "unsettled". A source failed or unsettled after
  `sol assets` fails the command (one the loop capped is unsettled), and
  its listing line says so (it said "converted in" for a source the loop
  converted and then capped). `Stage.pin(files)` (a no-op once stopped)
  and an async `Stage.stop()` (it drops the pin) are new. The stage
  script takes `--json` (the tree on stdout, the listing on stderr) and
  `--pin <pid>` in place of `--json-file`, and stops on SIGINT and
  SIGTERM.

### Consolidation (2026-12-22, the wave audit)

The audit's decisions change four findings above. `console.trace` keeps
its old level, "log", in every host; only the flux binaries print it on
stderr, by its kind (`forge::logger::LogKind::Trace`). The engine's log
sink is one closure, `FluxEngineBuilder::logger(Fn(level, kind, msg))`,
and `Logger::new` takes the same shape; a host that files by level
alone (lattice) ignores the kind. flux:fs removes a tree now:
`rm(path, { recursive: true, force: true })`, Node's `fs.rm` (forge
`fs::rm`), and the tests use it in place of `rm -rf` and `rmdir`. A
symlink goes by `remove_file`, else `remove_dir` (a link to a directory
on Windows); a content document goes by its provider under the same
rules (`ore::content::find` tells a missing one), and every error
starts `rm <path>: `. The bound of the files one conversion may list,
4096 per list, is the knob `solidrt.assets.maxFilesPerConversion`
(rules.ts `MAX_FILES_PER_CONVERSION`), and the result's byte bound
follows it (`resultMaxBytes`, `BYTES_PER_LISTED_FILE`, cache.ts). A
record has a bound of its own, above the result's by a hash per input
and a fixed part for the source's path and the tool's name
(`recordMaxBytes`), so every record the stage writes reads back. A
failure message of the converting form names no source (the stage puts
it in front) and names only another file, a request file that is not
one among them, in every tool; the fixture tools print so. The option
readers, `countFlag` (a hand-run count flag), `checkSourceSize` (the
bound on every file a tool reads, with one wording),
`errorMessage`, `show`/`cut`/`plural`/`isRecord` and `sha256Hex` are
`@solidrt/core/convert`'s, and stay there; `maxBytes` is the source
file's size in every tool. A fixture app test fails on a missing dev
client where the CI step sets `SOLIDRT_REQUIRE_DEV_CLIENT=1`
(assets-harness.ts, `appTestPassed`). Open question 2 is answered so: the splat tool's inflation bound
is `maxInflatedBytes` (`--max-inflated-bytes`), and `maxBytes`
(`--max-bytes`) bounds the source file, as in every tool.

## Open questions

1. **A path a source names, made a project path.** A tool that reads a
   file its source names (`tex/base%20color.png` beside a `.gltf`) has to
   turn it into a result's `inputs` entry: a path from the project root,
   with "/" and no "..". The model tool does it with a local helper
   (`projectPath` in `packages/3d/tools/model.flux.ts`). The next wave's
   rig tool reads the atlas pages its source names and needs the same.
   Recommendation: a function `inputPath(source, reference)` in
   `@solidrt/core/convert` beside `convertResult`, added with the rig
   tool (a new public name, so not in this item); the model tool moves
   to it then.
2. **`maxBytes` on `3d/splat`.** The inflate of a `.spz` is bounded now
   (`MAX_INFLATED_BYTES`, 1 GiB), and the bound has the knob the
   guardrails ask for: `--max-bytes` and the converting option
   `maxBytes`, the name the atlas tool of this wave gives its own input
   bound. The plan listed the splat options without it. Recommendation:
   keep it.
3. **A tool's own children outlive a kill** (pending maintainer). When
   the stage kills a tool (its bound, a dev server's shutdown), a process
   the tool started lives on; only the output wait ends (Findings). The
   fix is a process-group kill: a new `flux:subprocess` spawn option that
   starts the child in a group of its own and makes `kill()` end the
   group, with ore doing the per-OS part (a process group on POSIX, a job
   object on Windows) and flux marshalling it. A new public option and a
   new ore facility, so not in this item. Until then the test of a tool
   that leaves a child kills the child itself. Recommendation: a backlog
   item for the option; the stage uses it for every tool once it lands.
