---
title: Assets are baked by hand, one tool run per file
description: A compressed texture or a baked model exists only after the developer runs `sol tool` on its source by hand, so sources and outputs drift; the plan is a stage under flux that binds each file under assets/ to a tool (project rules in solidrt.assets, then the tool's declared patterns), converts it through one process contract (a .tool.json declaration, --convert with a request file), keeps one cache per project that dev, test, render and pack share, and in dev serves the last result while a changed source converts.
created: 2026-09-30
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
   then the tool's declared defaults.** Chose: `solidrt.assets` in the
   project's package.json is a list of rules (`match`, `tool`,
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
17. **The hull mesh bake is not built in this wave; it goes with the
    texture tool of `gpu-compressed-textures`** (plan review,
    2026-12-21). Reasons: (a) a hull needs the sheet's decoded pixels,
    and the decoder the tree has at build time is flux's `decodeImage`
    (the pinned bun has a `Bun.Image`; whether it hands out raw pixels
    was not checked); the tool that holds a sheet's pixels under flux is
    the texture tool of that item, while the map converter of this wave
    (`2d/atlas`) is a bun tool with no decoder. (b) `createAtlas` builds
    the coverage mask from RGBA pixels (`packages/2d/src/atlas.ts`,
    `coverageMask`); a sheet that ships as a KTX2 has no such pixels on
    the device, so a compressed sheet needs the baked hull, and the
    `createAtlas` form that keeps no coverage is designed with the
    loader that takes a KTX2. (c) Building it here would move `2d/atlas`
    to the flux host and put an npm XML parser into every app that uses
    `@solidrt/2d`. Rejected: the atlas converter writes the hulls when
    the sheet is beside the map (this plan's first recommendation).
    What this wave gives that work: the frame table (`FrameEntry` of
    `texture-anchor-and-frame-pivot`, where a baked mesh becomes a
    field) and a contract in which the sheet is an input that is read
    and not consumed (decision 5). Step 8 writes this into step 1 of
    that backlog item ("Compressed textures outside a model"); no new
    backlog item.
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
5. **The hull mesh bake is not built in this wave** (decision 17; the
   item's "third consumer"). Where: `packages/2d/src/frames.ts` builds
   the hulls at cut time, about two seconds for a 2048 sheet on an
   Adreno 610. Recommendation: it is built with the texture tool of
   `gpu-compressed-textures`, which holds the sheet's pixels under flux
   and is where a compressed sheet makes the bake necessary; this wave
   lands the frame table and the read-only input it needs.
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
  "assets": [
    { "match": "assets/sprites/*.xml", "tool": "2d/atlas" },
    { "match": ["assets/scan.ply"], "tool": "3d/splat", "options": { "sh": 2 } },
    { "match": "assets/rigs/*.json", "tool": "./scripts/rig.flux.ts", "timeoutMs": 60000 },
    { "match": "assets/raw/**", "tool": false }
  ]
}
```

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
`gpu-compressed-textures.md` get their pointers updated; step 1 of that
item's list ("Compressed textures outside a model") gains the hull mesh
bake with the three reasons of decision 17.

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
