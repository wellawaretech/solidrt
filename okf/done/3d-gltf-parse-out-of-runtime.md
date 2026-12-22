---
title: The glTF parse leaves the runtime
description: The runtime entry of @solidrt/3d exports parseGltf and loadGltf (and parseSplat) and the models guide teaches a runtime parse for small models; once the asset build stage serves a named .glb as its baked .sol3m, the outside-format parsers stay in the build-time entries (@solidrt/3d/model, @solidrt/3d/splat) only, loadGltf is deleted, loadModel reads .sol3m only, the examples name assets/model.glb, and fetched content is baked by its producer.
created: 2026-12-21
completed: 2026-12-22
---

# The glTF parse leaves the runtime

Split from [3d-model-loader](../backlog/3d-model-loader.md) on 2026-12-21,
so the wave that builds the asset build stage takes this part and not the
loader's other follow-ups.

## Symptom

`packages/3d/src/index.ts` exports `parseGltf`, `isGlb`,
`gltfExternalUris`, `modelImageUses` and `loadGltf`.
`packages/3d/agents/models.md` calls the runtime parse "fine for small
models" (`createModel(parseGltf(bytes))` on an imported `.glb`, as
`examples/model.tsx` does) and advises parsing a large source in an
isolate. A runtime parse costs every launch on every device (124 ms on
flux for a 32k-vertex model, against 40 ms for the whole baked load),
keeps the images uncompressed (the bake makes KTX2 with mips), and ships
the parser in every app. The guardrail "Keep the runtime small: convert
outside it" (GUARDRAILS.md section 2) rules it out.

## Work

Depends on [asset-build-stage](asset-build-stage.md): the app names the
source `.glb` and receives the baked `.sol3m`. Removing the runtime parse
before that makes authoring worse for no gain, so this lands after it.

- `parseGltf`, `loadGltf`, `isGlb`, `gltfExternalUris` and
  `modelImageUses` leave the runtime entry of `@solidrt/3d`. They stay in
  the build-time entry `@solidrt/3d/model` (`src/model-data.ts`), which
  the bake tool and an app's own bake script already import.
- `loadModel` reads `.sol3m` only, by content, under whatever path the
  app names. `createModel` stays for models the app builds from its own
  geometry.
- `packages/3d/agents/models.md` drops the runtime parse as a path and
  the isolate advice; `packages/3d/examples/model.tsx`, `model-load.tsx`
  and `wireframe.tsx` load through the stage. Their `.d.ts` and the 3d
  AGENTS.md follow.

## Runtime-fetched content

A model the app downloads (user-made levels, a mod browser) is baked
where it is produced: the publisher runs `sol tool 3d/model`, or the
content server runs the same `@solidrt/3d/model` entry under bun, and the
`.sol3m` is the exchange format. Decision, a deviation from Three, Unity
(glTFast) and Godot (GLTFDocument), which all decode glTF at runtime:
those engines load any model from anywhere; a solidrt app knows where its
content comes from, so its producer can convert it, and the device never
pays for a parse, a Draco decoder or uncompressed images. An app whose
content only the device sees (a viewer opening a file the user picks) can
import `@solidrt/3d/model` and run it in an isolate, as its own choice;
the runtime does not advertise that path.

## Prior art

- Three.js: `GLTFLoader` parses on the device at every load; conversion
  ahead of time is a separate command-line step (glTF-Transform, the KTX
  tools).
- Unity: the editor imports a model file into its own mesh and texture
  assets; the app names the source asset and the player ships only the
  imported form. A runtime glTF parse is a separate package (glTFast).
- Godot: the editor imports a `.glb` into a scene resource under
  `.godot/imported`; the code names `res://car.glb` and the export holds
  the imported form. `GLTFDocument` parses at runtime as an opt-in.
- Unreal: the same split (editor import to its own asset; runtime glTF
  only through a plugin).

The shape the engines with an import step share: the app names the source
file, the shipped app holds the engine's own format, and a runtime parser
is not on the default path. We take that shape. Deviation, decided in the
item ("Runtime-fetched content"): our runtime entry exports no glTF
parser at all, where Unity and Godot keep one as an opt-in API. Reason:
one known app knows where its content comes from, and the converter
stays reachable as a build-time library (`@solidrt/3d/model`) for the
app that wants to run it on the device.

Sideways in this package: splats already follow the rule in their guide
(`agents/splats.md` teaches `sol tool 3d/splat` and `loadSplat` only), but
the runtime entry exported the capture parser `parseSplat`, and its
module graph held both other parsers: `src/index.ts` and `src/splat.ts`
imported the splat container from `src/splat-data.ts`, which also holds
the `.ply`/`.splat`/`.spz` readers, and `src/environment.ts` and
`src/model.ts` imported `mipLevels`, `levelRoughness` and
`decodeEnvironment` from `src/environment-bake.ts`, beside `decodeHdr`.
Only tree shaking kept that code out, the property decision 4 rejects
for glTF. Both are split the same way (decision 11).

## Decisions

1. Chose to delete `loadGltf`; rejected moving it to `@solidrt/3d/model`
   as the item's "Work" says, because it cannot live there: it imports
   `flux:fs` and calls `createModel` (gui), and that entry is pure by
   contract (`tests/model-data.test.ts` runs it on the bare flux binary).
   Its prefetch is six lines over `gltfExternalUris` and `parseGltf`,
   which `tools/model.flux.ts` already has for itself.
2. Chose to remove `parseGltf`, `isGlb`, `gltfExternalUris`,
   `modelImageUses` and the type `UriResolver` from the runtime entry and
   keep them in `@solidrt/3d/model`; the `Model*` data types stay on both
   entries, because `createModel` and `decodeModel` take and return them.
3. Chose to keep `decodeModel`, `encodeModel`, `createModel` and
   `transcodeModelImages` on the runtime entry; rejected removing
   `encodeModel` too, because the rule is about outside formats, and a
   reader and a writer of the runtime's own container are not a parser of
   one (an app may save geometry it built).
4. Chose to move the `Model*` types, `ModelTexture` and `modelImageUses`
   out of `src/gltf.ts` into a new pure module `src/model-types.ts`, so
   that no module of the runtime entry imports `gltf.ts`; rejected
   leaving them there and relying on the bundler's tree shaking, because
   then "the app ships no parser" is a property of a tool setting and not
   of the module graph, and one new import brings the parser back
   unseen.
5. Chose no change to how `loadModel` tells the format: it already goes
   by content (`decodeModel` checks the "SOLM" magic, `model-file.ts:266`,
   and nothing reads the extension). Chose to make the failure say what
   to do: `loadModel` names the path, and `decodeModel`'s bad-magic error
   says a source model is converted before the runtime. Rejected sniffing
   the glTF magic for a special message, because it puts a second format
   check in the runtime for one sentence.
6. Chose to widen the item to the same fault beside it: `parseSplat` and
   its type `ParseSplatOptions` leave the runtime entry and stay in
   `@solidrt/3d/splat`; `encodeSplat` and `decodeSplat` stay, as in
   decision 3. Rejected leaving it for a later item (GUARDRAILS section 1,
   Scope).
7. Chose that the three examples load `assets/model.glb` with `loadModel`
   under `<Loading>`, with the source moved from `examples/model.glb` to
   `packages/3d/assets/model.glb` (the project of an example run is its
   package: `cd packages/3d && bun run sol run examples/model.tsx
   --project`). Rejected keeping the binary import
   (`import bytes from "./model.glb"`), because it is a second way to name
   a model and it puts base64 of the bake into the bundle. This rests on
   decision 18 of asset-build-stage (a tool is found as a module is
   resolved): `packages/3d/node_modules/@solidrt` holds no `3d`
   (checked), so with discovery in the project's directory only, the
   stage there would bind no tool and ship the `.glb` as it is.
8. Chose to keep all three examples; rejected merging `model.tsx` into
   `model-load.tsx`, because each teaches its own thing (parts by node
   name; the async rules; line geometry) and the guides link them by
   name.
9. Chose to remove the `*.glb` module declaration from
   `packages/cli/assets.d.ts`. The stage does not convert imports
   (decision 1 of asset-build-stage, settled in the plan review), so an
   import of a `.glb` would hand the app bytes no runtime API takes;
   without the declaration it fails `sol check`. The bundler still
   inlines any binary import, so an app that runs `@solidrt/3d/model`
   itself declares the module in its own code. The `*.sol3m`
   declaration stays. This item makes the edit (step 5), after its
   examples stop importing `./model.glb`; the stage item does not.
10. Chose to keep one paragraph on runtime-fetched content in
    `agents/models.md` (the producer bakes; `.sol3m` is the exchange
    format; a device-only source may import `@solidrt/3d/model` itself);
    rejected keeping the isolate recipe, because the runtime does not
    advertise that path.
11. Chose to split the splat and environment modules as decision 4
    splits glTF (the review's Scope finding): `src/splat-file.ts` (the
    `.sol3s` container, its constants, types and reference decoders) and
    `src/splat-bake.ts` (the capture parsers and the bake), re-exported
    together by `src/splat-data.ts` as `@solidrt/3d/splat`, unchanged;
    `src/environment-file.ts` (`ENV_ROUGH_FACE`, `mipLevels`,
    `levelRoughness`, the `.sol3e` encode and decode) and
    `src/environment-bake.ts` (`decodeHdr`, the cube table,
    `panoramaToCube`, `prefilterCube`). The runtime modules import the
    `-file` modules only. Rejected re-exporting the container names from
    the bake modules (one place per name, as `gltf.ts`). The public
    surface does not change.

## Decisions that need the maintainer

Both approved as recommended (2026-12-22) and built.

- **`loadGltf` is deleted, not moved (decision 1).** The item says it
  stays in `@solidrt/3d/model`. `packages/3d/src/model.ts:586` imports
  `file` from `flux:fs` and ends in `createModel`; the build-time entry
  must load under bun and on the bare flux binary. Scenario: a viewer app
  that opens a `.gltf` the user picks writes the read loop itself
  (`gltfExternalUris`, then `parseGltf` with a resolver). Recommendation:
  delete it.
- **`parseSplat` leaves the runtime entry too (decision 6).** The item
  names only the glTF functions. `packages/3d/src/index.ts:99` exports
  the `.ply`/`.splat`/`.spz` parser from the runtime; no example or guide
  uses it there, only `tests/splat-mesh.test.tsx`. Recommendation: remove
  it in this item; the test imports it from `src/splat-data.ts`.

## Design

### The surface

`@solidrt/3d` (runtime entry, `src/index.ts`) after the change:

```ts
// removed: parseGltf, isGlb, gltfExternalUris, modelImageUses, loadGltf,
//          parseSplat; types UriResolver, ParseSplatOptions
export { decodeModel, encodeModel } from "./model-file.ts"
export { createModel, loadModel, transcodeModelImages } from "./model.ts"
export type { ModelChannel, ModelClip, ModelCurve, ModelData, ModelExtras, ModelImage, ModelImageUse, ModelMarker, ModelMaterial, ModelNode, ModelPart, ModelSkin, ModelTexture } from "./model-types.ts"

/** Read a model and build it. The bytes are a .sol3m, whatever the path
 * is called: the asset build stage serves a source model (.glb, .gltf)
 * named under assets/ as its baked .sol3m. Rejects, naming the path,
 * when the bytes are not a .sol3m. */
export function loadModel(path: string, opts?: ModelOptions): Promise<Model>
```

`@solidrt/3d/model` (`src/model-data.ts`) keeps its list unchanged
(`gltfExternalUris`, `isGlb`, `modelImageUses`, `parseGltf`,
`UriResolver`, the container, the geometry kit); the types and
`modelImageUses` come from `model-types.ts`. `@solidrt/3d/splat` is
unchanged.

### The mechanism

- `src/model-types.ts` (new; packages/3d; placement: the package's own
  data vocabulary, pure, on the `@solidrt/3d/model` path): the types
  `ModelMaterial`, `ModelExtras`, `ModelNode`, `ModelPart`, `ModelSkin`,
  `ModelChannel`, `ModelMarker`, `ModelCurve`, `ModelClip`, `ModelData`,
  `ModelImage`, `ModelImageUse`, `ModelTexture`, and the function
  `modelImageUses`, moved as they are from `gltf.ts`. `gltf.ts` keeps the
  parser, `isGlb`, `gltfExternalUris`, `UriResolver` and imports the
  types. No re-export from `gltf.ts`: one place per name.
- Importers move to `./model-types.ts`: `src/clip.ts`, `src/region.ts`,
  `src/mixer.ts`, `src/model.ts`, `src/model-file.ts`, `src/index.ts`,
  `src/model-data.ts`, `tests/region.test.tsx`, `tests/gltf.test.ts`.
  After that nothing under `src/` imports `gltf.ts` but `model-data.ts`.
- `src/model.ts`: `loadGltf` and its imports go. `loadModel` wraps the
  decode so the error reads
  `loadModel: <path>: <decodeModel's message>`. The header comment, the
  `autoFree` doc (line 108), the `transcodeModelImages` doc (line 185)
  and the KTX2 error text (line 299) stop naming `loadGltf` and a
  runtime parse.
- `src/model-file.ts`: the bad-magic message becomes
  `decodeModel: not a .sol3m model file. A source model (.glb, .gltf) is
  converted before it reaches the runtime: name it under assets/, or run
  sol tool 3d/model`. The version-mismatch messages keep their "re-bake"
  advice; with the stage a stale bake cannot be served, so the implementer
  checks their wording against the stage's cache rule.
- `tools/model.flux.ts`: comments only (lines 4 and 155 name `loadGltf`).
  Its declared contract (takes `.glb`/`.gltf`, writes one `.sol3m`, reads
  `solidrt.textures`) is added by asset-build-stage, in the form that
  item defines.

### Every call site

| Site | Change |
|---|---|
| `packages/3d/src/index.ts:89-92, 99, 128` | drop the five glTF names, `UriResolver`, `parseSplat`, `ParseSplatOptions`; types from `model-types.ts` |
| `packages/3d/src/model-data.ts:18-19` | same names, types and `modelImageUses` from `model-types.ts`; header comment unchanged in meaning |
| `packages/3d/src/model.ts:29, 276, 586-598` | import `modelImageUses` from `model-types.ts`; delete `loadGltf` |
| `packages/3d/src/gltf.ts:20, 252` | comments: no `loadGltf`; types imported |
| `packages/3d/tools/model.flux.ts:31, 103, 159, 164` | code unchanged (imports from `model-data.ts`); two comments |
| `packages/3d/examples/model.tsx` | `loadModel("assets/model.glb")` in a memo under `<Loading>`, the shell above the boundary; taps on parts as now; header rewritten |
| `packages/3d/examples/wireframe.tsx` | the same load; the line geometry and helpers built in the memo after the read |
| `packages/3d/examples/model-load.tsx` | path `assets/model.glb`; the bake command and the `loadGltf` remark leave the header |
| `packages/3d/examples/environment.tsx` | no change (names `model-load.tsx` only) |
| `packages/3d/examples/model.glb` | `git mv` to `packages/3d/assets/model.glb`; `package.json` `files` gains `assets/model.glb` so the published examples keep their source |
| `packages/3d/examples/README.md:216-220, 238-244` | the two entries say "loaded through the asset stage"; no manual bake |
| `packages/3d/README.md:103` | `loadModel` only |
| `packages/3d/agents/models.md` | see below |
| `packages/3d/AGENTS.md:207-211` | the pure pieces list gains `model-types.ts`; the index line for models.md says "source models named under assets/" |
| `packages/3d/tests/gltf.test.ts:13-14` | parser from `../src/gltf.ts`, `modelImageUses` and types from `../src/model-types.ts` |
| `packages/3d/tests/model-data.test.ts` | pins the build entry's parser names (see Tests) |
| `packages/3d/tests/splat-mesh.test.tsx:18` | `parseSplat` from `../src/splat-data.ts` |
| `packages/3d/src/splat.ts:537` | comment already says "parseSplat at bake"; no change |
| `packages/cli/assets.d.ts:58`, `packages/cli/agents/assets.md:20` | drop `*.glb` from the typed binary imports (decision 9) |
| `okf/backlog/3d-model-loader.md`, `okf/notes/3d-roadmap.md:81` | the lines that state the runtime parse as current say where the parse lives now |
| `docs/`, `apps/`, `examples/`, `packages/3d/demos`, other packages, the scaffold | no call site (checked by grep) |

`okf/done/*` records and `okf/backlog/gpu-compressed-textures.md` name
`loadGltf` as history or as a plan of their own; they are not edited
here, except that the reviewer checks the compressed-textures item does
not plan new work on `loadGltf`.

### agents/models.md

- "Three layers" becomes two runtime layers: `createModel` (data to a
  Group) and `loadModel` (a path under `assets/`). The `parseGltf`
  section moves under a heading "What the bake reads" and keeps the
  facts an author needs (the subset, pruning, reuse, the Draco error),
  told as what the stage accepts, not as an API to call.
- "loadGltf and loadModel" becomes "loadModel": the app names
  `assets/<name>.glb` (or `.gltf` with its files beside it); the stage
  serves the `.sol3m`; the numbers stay as the reason. The sentence
  "the runtime parse is fine for small models" and the binary-import
  recipe go.
- "Compressed textures": `sol tool 3d/model` is named as the primitive
  under the stage; `loadGltf` leaves the last paragraph.
- "Async loading": "Loading is async" (no binary-import exception); the
  isolate advice goes.
- New short section "Models that arrive at runtime" (decision 10).
- "Not in the subset" and the traps: "re-bake" wording follows the
  stage; the `parseGltf never folds those` trap says "the bake".

### What this item needs from asset-build-stage

1. Dev, project mode: a read of `assets/model.glb` on the client
   (`file(path).bytes()`, the `/assets/` route) returns the `.sol3m`
   bytes of that source, under the path as written.
2. Packed (every `sol pack` form, `sol render`, and `sol test` for an
   app test): the app's `assets/model.glb` entry holds the `.sol3m`
   bytes under the same path; the source bytes do not ship. `sol bundle`
   is not in this list: it writes the code and no assets (decision 13
   of asset-build-stage); `sol assets --output <dir>` writes a
   converted tree.
3. A `.gltf` source works: the tool reads its `.bin` and images beside
   it and reports them as inputs and as consumed (decision 5 of
   asset-build-stage): a change to one rebakes, and they do not ship as
   files of their own unless a project rule keeps them.
4. The settings that key the cache include `solidrt.textures`, and
   `files[].match` keeps meaning the source path
   (`assets/hero.glb#lut`), as `packages/core/src/textures.ts` documents.
5. A file that is already a `.sol3m` passes through untouched (an app's
   own geometry bake).
6. The app never receives raw glTF bytes from a staged path: the dev
   server holds the first push until a source with no earlier result is
   converted (decision 11 of asset-build-stage), and a failed first
   bake (Draco, a missing image) is a build error that names the
   source.
7. The stage's cache does not dirty a package tree: an example run in
   `packages/3d` writes nothing that git sees.
8. Its decision on imports (`import bytes from "./x.glb" with { type:
   "binary" }`): they are not converted (its decision 1), so decision 9
   here holds.
9. Tools found from `packages/3d` as the project (its decision 18), so
   that the default pattern of `3d/model` binds `assets/model.glb`
   there.

All nine are met by asset-build-stage as corrected in the plan review of
2026-12-21.

File mode (`--file`) has no assets and no stage; nothing to ask.

## Overlap with the wave

- **asset-build-stage** owns the tool contract of `3d/model`, the dev
  route, the staging and the import decision (the nine needs above).
  It rewrites `packages/cli/agents/assets.md`. This item lands after it
  in the lane and makes the two edits of decision 9 itself (the `*.glb`
  line of `assets.d.ts`, the word in `assets.md`): made in the stage
  item they would break `sol check` on `examples/model.tsx`, which
  imports a `.glb` until step 2 here.
- **asset-build-stage** describes the stage in guides and writes one
  sentence for all of them in cli `agents/assets.md` ("Name the source
  file under `assets/`; the dev server and the build convert it, and
  the app receives the runtime's format under that path"). This item's
  `agents/models.md` links it and does not repeat how the stage works.
- **2d-atlas-map-import** applies the same rule to atlas maps: the
  converter is a build-time library (`@solidrt/2d/atlas-map`, as
  `@solidrt/3d/model` is here), the runtime entry exports none. Its
  guide links the same sentence.
- **texture-anchor-and-frame-pivot** (the sprites lane) edits
  `packages/3d/src/{material,mesh,scene}.ts` and adds the sprite anchor
  to `packages/3d/AGENTS.md` and `agents/materials.md`. This item edits
  `AGENTS.md` at the pure pieces list and the models line: a text merge
  for the integrator, no shared code.
- **The lane's Android run is this item's**: it is the last item of the
  assets lane, and its packed rover example is the run.
- **2d-skeletal-sprites** (the next wave): its rig bake is a tool under
  the same contract; no shared code with this item. It moves the clip
  types to core; it then takes them out of `src/model-types.ts`, which
  this item lands first.

Order inside the assets lane: step 1 below does not need the stage and
can land before it; steps 2 to 6 need it (the examples must keep
loading a model).

## Tests

- `packages/3d/tests/model-data.test.ts` (flux): the build entry exports
  `parseGltf`, `isGlb`, `gltfExternalUris`, `modelImageUses`; it still
  loads on the bare flux binary.
- `packages/3d/tests/runtime-entry.test.tsx` (new, app test): the
  namespace of `../src/index.ts` has none of `parseGltf`, `loadGltf`,
  `isGlb`, `gltfExternalUris`, `modelImageUses`, `parseSplat`, and has
  `loadModel`, `createModel`, `decodeModel`, `transcodeModelImages`.
- `packages/3d/tests/model-load.test.tsx` (new, app test): bytes from
  `encodeModel` written to a private path named `rover.glb` load with
  `loadModel` (format by content, not by name); raw `.glb` bytes under a
  path named `x.sol3m` reject with a message that holds the path and
  "converted before it reaches the runtime". The files are removed by a
  guard. An app test writes and reads its private folder, so both cases
  run through `loadModel`.
- The module graph (decision 4), checked on a built bundle:
  `packages/cli/tests/bundle-parsers.test.ts` runs `sol bundle --json`
  for `packages/3d/examples/model.tsx` in `packages/3d`; its `inputs`
  (every module the bundler loaded) hold no `src/gltf.ts`, and its code
  holds no `"parseGltf:"` string (every parser error starts with it).
  Planted faults that fail it: see Findings.
- `packages/3d/tests/model-examples.test.tsx` (new, app test): the three
  examples loaded whole get every part of the rover from
  `assets/model.glb` through the stage of `sol test`, and the wireframe
  example cycles its three modes with every part (Findings).
- `packages/3d/tests/gltf.test.ts` and `splat-mesh.test.tsx` pass with
  the moved imports.
- Commands: `bun run sol check` (every example and test typechecks; a
  left-over `parseGltf` import from `@solidrt/3d` fails here),
  `bun run sol test packages/3d` (or the repo-wide `bun run sol test`),
  `bun scripts/audit.ts` on the staged change.

## Device runs and measurements

No GPU work: no entry of `okf/notes/gpu-driver-faults.md` applies.

- Desktop, dev: from `packages/3d`, `bun run sol run examples/model.tsx
  --project --port 34899`; the tree holds the scene, a snapshot of the
  scene node shows the rover (not an empty clear color), `/logs` holds
  no error. The same for `wireframe.tsx` (its `wire` debug command
  cycles the modes) and `model-load.tsx`. Save `assets/model.glb`
  unchanged and changed: the app reloads with the new model.
- Desktop, packed: from `packages/3d`, `sol pack --folder` with
  `examples/model.tsx` as the entry; the folder's `assets/model.glb`
  starts with "SOLM". `sol bundle` of the same entry gives the code:
  it holds no parser string. Record the bundle size before and after
  (bytes; not a timing).
- Android: this item owns the lane's one packed run. The packed rover
  example (an APK from the same `sol pack`) shows the rover on the
  device, checked by a snapshot of the scene node and not by eye; the
  device is asked for through the wave file when the lane reaches this
  step.
- No timings are quoted; the 124 ms and 40 ms in the guide are the
  existing release numbers.

## Done looks like

- `import { parseGltf } from "@solidrt/3d"` (and `loadGltf`, `isGlb`,
  `gltfExternalUris`, `modelImageUses`, `parseSplat`) fails
  `bun run sol check`; the same names resolve from `@solidrt/3d/model`
  (`parseSplat` from `@solidrt/3d/splat`); `loadGltf` exists nowhere.
- No module reached from `packages/3d/src/index.ts` imports
  `src/gltf.ts`; a bundle of a 3d example holds no glTF parser.
- `model.tsx`, `model-load.tsx` and `wireframe.tsx` call
  `loadModel("assets/model.glb")`, run with no manual bake in dev and
  packed, and show the rover.
- `loadModel` on bytes that are not a `.sol3m` rejects with the path and
  what to do.
- `agents/models.md`, `AGENTS.md`, both READMEs and the cli asset typings
  describe one path; `grep -rn "loadGltf" packages/` finds nothing, and
  `parseGltf` appears outside `gltf.ts`, the tool, the build entry and
  their tests only as "what the bake reads".
- `bun run sol check`, the 3d tests and `bun scripts/audit.ts` pass; the
  item is in `okf/done/` and the index is regenerated.

## Steps

1. `src/model-types.ts`: move the types and `modelImageUses`; update the
   nine importers. No surface change. `sol check`, 3d tests.
2. (Needs the stage.) `git mv examples/model.glb assets/model.glb`;
   `package.json` `files`; the three examples on
   `loadModel("assets/model.glb")`; examples README.
3. Runtime entry: drop the glTF names, `UriResolver`, `parseSplat`,
   `ParseSplatOptions`; delete `loadGltf`; the `loadModel` and
   `decodeModel` messages; code comments; the `splat-mesh.test.tsx`
   import.
4. Tests: `runtime-entry.test.tsx`, `model-data.test.ts`,
   `model-load.test.tsx`.
5. `agents/models.md`, `AGENTS.md`, `README.md`; the `*.glb` line of
   the cli typings and the `assets.md` word (decision 9; this item's
   edits, after the stage item's rewrite of that file); the two okf
   lines.
6. The bundle check with its planted failure; the desktop dev and packed
   runs; the lane's Android run (this item's); bundle size before and
   after in the report. Move the item to `okf/done/`, regenerate the
   index.

## Findings

Recorded while building (2026-12-22).

- **Where the stage as built differs from what this plan assumed.** The
  stage wins, and this item follows it: `solidrt.assets` is `{ files:
  [rules], maxConversions, maxBatches }`, not a bare list; only files
  under `assets/` are converted, never an import (so the `*.glb`
  declaration left `packages/cli/assets.d.ts`, and cli `agents/assets.md`
  lists `.sol3m` where it listed `.glb`); `sol bundle` writes code only,
  and the packed flows are `sol pack` (every form), `sol render` and `sol
  test`; tools are found from the project's folder upward, as Node
  resolves a package, so a run in `packages/3d` binds `3d/model` to
  `assets/model.glb`; the stage item gave the 3d tools their
  `.tool.json` and `--convert` form. The nine needs above hold as built.
- **The 3d tests stage the package's assets.** `sol test packages/3d` now
  has an `assets/` to stage: each app test's stage holds the converted
  `assets/model.glb`, from the one project cache (`.solidrt-data/`,
  ignored by git), so the first run converts it once.
- **Every parser module is checked, not only glTF.** The bundle check
  asserts, for each of `src/gltf.ts`, `src/splat-bake.ts` and
  `src/environment-bake.ts`, that the module is not in `inputs` while its
  runtime container (`model-file.ts`, `splat-file.ts`,
  `environment-file.ts`) is, and that the code holds none of its error
  prefixes (`parseGltf:`, `parseSplat:`, `decodeHdr:`). Planted faults
  that fail it: `src/splat.ts` importing the container from
  `splat-data.ts` again (names `splat-bake.ts`), and `src/model.ts` using
  `decodeHdr` (names `environment-bake.ts`).
- **The module graph is checked, not only the code.** The bundle check
  (`packages/cli/tests/bundle-parsers.test.ts`) runs `sol bundle --json`
  on `examples/model.tsx` in `packages/3d` and reads `inputs`, every
  module the bundler loaded: no `src/gltf.ts` there, and no
  `"parseGltf:"` in the code. Planted faults: a re-export of `parseGltf`
  from `src/index.ts` (which tree shaking drops from the code) and a used
  import in `src/model.ts` both fail it, naming `src/gltf.ts`; an unused
  import does not, because TypeScript elides it and the bundler never
  loads the module, so it is no edge of the graph.
- **The failure messages.** `loadModel` rethrows a decode failure as
  `loadModel: <path>: <decodeModel's message>` with the original as
  `cause`. `decodeModel`'s bad-magic and too-short messages both say
  "not a .sol3m model file" and what to do (one constant,
  `SOURCE_MODEL_HINT`). The version mismatch says " - re-bake with sol
  tool 3d/model", the shape `decodeSplat` and `decodeEnvironment` use:
  with the stage a source under `assets/` converts again when its tool
  changes (the prepared tool is in the cache key), so the message only
  meets a `.sol3m` baked by hand. `decodeSplat`'s bad magic keeps its
  text: `loadSplat` was never handed a capture by the examples or the
  guide, and this item did not change the splat load.
- **The examples, as built.** All three are a `Rover` component under
  `<Loading>` with the shell above it, as `model-load.tsx` teaches, and
  take the turn as a reactive value (`turn={t() / 3}`), not an accessor.
  `wireframe.tsx` keeps its mode as an App signal (the space key and the
  `wire` command write it) that an effect applies to the loaded parts.
  It had a fault of its own, before this item and unrelated to the
  load: the wheels are a population (one part, several placing nodes,
  an InstancedMesh), and the one plain `unlit` line material it swapped
  onto every part threw "the material declares no instanceBuffers" at
  the first mode change. Each part now takes the instanced variant when
  it has `instances`. `tests/model-examples.test.tsx` loads the three
  examples whole, waits for every part's buffers, and cycles the
  wireframe modes; it fails without the fix.
- **The in-repo run.** From `packages/3d` a bare file path is refused
  (the folder is a project), so `examples/README.md` gives `bun run sol
  run examples/model.tsx --project`.
- **Bundle size** (`sol bundle --stdout`, production, bytes; before is
  the lane at b25b3664): `model.tsx` 534406 to 453185 (the parser and
  the base64 of the model leave), `wireframe.tsx` 559278 to 479080,
  `model-load.tsx` 452498 to 452948 (it never shipped the parser; the
  longer messages and the decode wrapper add 450 bytes).

### Consolidation (2026-12-22, the wave audit)

The runtime-graph guard moved into the package it guards:
`packages/3d/tests/bundle-parsers.test.ts` (it runs `sol bundle --json`
of the checkout through `packages/cli/tests/run-harness.ts`), as 2d's
guard is in `packages/2d/tests`. The environment side has a build-time
entry of its own, `@solidrt/3d/environment` (`src/environment-data.ts`,
`tests/environment-data.test.ts`), which the environment tool imports;
`decodeHdr` caps the pixels a header claims before it allocates
(`HDR_MAX_PIXELS`, the option `maxPixels`). The model tool bounds the
model and each file it names by `maxBytes` (`--max-bytes`, 1 GiB by
default) and all of them together by `maxTotalBytes`
(`--max-total-bytes`, 2 GiB by default), and its messages name no
source; a path decoded from the model is quoted with `cut` where a
message prints it. The splat and environment tools read the source as
bun gives it, without a copy: bun 1.4.5 reads a 3 GB file in one
readFileSync, so the splat tool's 3 GiB default stays.
