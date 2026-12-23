---
title: Wave - assets converted outside the runtime
description: Four items, started 2026-12-21 as the first half of a wave split in two - the asset build stage (the app names source files, the dev server and the build convert them), the glTF parse leaving the runtime, image anchors with frame pivots and trim, and the atlas map converter; holds the lanes, the order, the devices and every open question with its recommendation.
created: 2026-12-21
---

# Wave: assets converted outside the runtime

The wave runs by GUARDRAILS.md section 4. This file holds its state and
every open question; the plans are the item files beside it. It is the
first half of a wave split on 2026-12-21; the second half is
[wave-sprites-and-frame-time](wave-sprites-and-frame-time.md).

## Items and lanes

| Lane | Items, in order | Area | Devices |
|---|---|---|---|
| assets | [asset-build-stage](../done/asset-build-stage.md), [3d-gltf-parse-out-of-runtime](../done/3d-gltf-parse-out-of-runtime.md) | cli, core, 3d | desktop; a second desktop OS for the stage's file and process code; one packed run on an Android device (the glTF item's) |
| sprites | [texture-anchor-and-frame-pivot](../done/texture-anchor-and-frame-pivot.md), [2d-atlas-map-import](../done/2d-atlas-map-import.md) | core, alloy, flux, 2d, 3d | desktop |

Why now: the build stage is what makes "Keep the runtime small: convert
outside it" (GUARDRAILS.md section 2) free for an app; the glTF removal
applies that rule; the atlas converter is the rule's first new tool, and
the anchor item gives the frame table it writes a place in the runtime.

Outside this wave: `lane/dev-shutdown` changes the dev server's shutdown
path (no commit yet); the assets lane adds one call there and rebases on
it.

## Base commit

Step 1 of [asset-build-stage](../done/asset-build-stage.md), alone, before any
lane branches. Confirmed by the plan review as complete for the tools of
this wave (`2d/atlas`, and the `--convert` form of the three 3d tools)
and as placed right: the tool packages depend on core and not on the
CLI, and the CLI already imports a core entry, so core is the one
package both sides reach ("Shared logic lives in core"; the precedent is
`@solidrt/core/textures`). It holds:

- `@solidrt/core/convert` (`packages/core/src/convert.ts`, the
  `./convert` line in `packages/core/package.json`): the types
  `ToolDeclaration`, `ConvertRequest`, `ConvertResult` (`inputs`,
  `consumed`, `cache`); the constants `CONVERT_VERSION`, `CONVERT_FLAG`;
  the functions `convertRequestPath`, `toolDeclaration`,
  `convertRequest`, `convertResult`, `checkConvertOptions`; its tests.
  No file access and no runtime import.
- `packages/cli/agents/tools.md` ("Read before writing a tool") with
  its line in `packages/cli/AGENTS.md`.
- `packages/cli/tool-env.d.ts`, taken by a bun tool as
  `/// <reference types="@solidrt/cli/tool-env" />`: the node surface a
  tool may use. It replaces `packages/3d/tools/node-env.d.ts`; the two
  bun tools of 3d reference it.

Added by the review to the planner's step 1: `consumed`, `convertResult`,
`checkConvertOptions` and `tool-env`.

## Order

1. The base commit.
2. The lanes run side by side. assets: the stage, then the glTF item.
   sprites: the anchor item, then the atlas item.
3. The integrator merges an item when it is done. The anchor item and
   the stage item share no code and merge in the order they finish. The
   atlas item needs the anchor item (same lane) and the base commit; its
   one line in the `docs/` page on tools waits for the stage item on the
   integration branch, and the lane rebases there for it. The glTF item
   needs the stage item (same lane).

Files that both lanes edit, all text merges:

| File | Who | Order |
|---|---|---|
| `packages/3d/AGENTS.md` | stage (the tools), glTF (the models line, the pure pieces), anchor (the sprite material) | as merged; no shared lines |
| the `docs/` page on assets and tools | stage creates it; atlas adds one line | stage first |
| `packages/cli/agents/assets.md` | stage rewrites it; glTF removes one word | stage first (same lane) |
| `packages/cli/assets.d.ts` | glTF only (the `*.glb` line), not the stage | after glTF's examples change |
| `packages/3d/tools/*.ts` | base commit (the reference line), stage (the `--convert` form), glTF (two comments) | in that order (same lane) |
| `okf/index.md` | generated | the integrator regenerates it after each merge |

## State

- 2026-12-23: rebased onto main (cc94fd52). Maintainer: one variable for
  "this run must have the dev client": main's SOLIDRT_REQUIRE_DEV_CLIENT,
  one helper (clientRequired in packages/cli/tests/run-harness.ts) for
  both harnesses; the wave's SOLIDRT_TEST_EXPECT_CLIENT is gone.
- 2026-12-22: the maintainer kept the four names of the last fix round
  (errorMessage, maxTotalBytes, ore::content::find,
  SOLIDRT_REQUIRE_DEV_CLIENT). Next: rebase onto main
  (`git rebase --rebase-merges main`), rerun the checks, the maintainer
  reviews the branch and merges it with `git merge --no-ff`.
- 2026-12-22: the consolidation's review follow-ups are done, staged for
  the integrator, with the maintainer's three surface decisions: one
  logger spelling (`FluxEngineBuilder::logger(Fn(level, kind, msg))`,
  `LogKind::Plain`, one `Logger::new`); the hand-run count flags and the
  file bounds of all five tools go through `countFlag` and
  `checkSourceSize` of @solidrt/core/convert (one wording each, the
  option named in the message; a missing source and a request file that
  is not one are one rule in all five); sha256Hex, plural, cut and show
  stay in @solidrt/core/convert. The review's findings: the model tool
  quotes a path it decodes and bounds the sum of its files
  (`maxTotalBytes`, `--max-total-bytes`, 2 GiB); a record has its own
  bound (`recordMaxBytes`, cache.ts); rm removes a link to a file on
  Windows by `remove_file` then `remove_dir` (the Windows run is owed)
  and follows the rm rules on a content document; the bun tools read the
  source without a copy (bun 1.4.5 reads a 3 GB file whole, so the
  splat tool's 3 GiB default stays); the guide gives every bound's
  default; a fixture app test fails without a client where CI sets
  `SOLIDRT_REQUIRE_DEV_CLIENT=1`; the tool tests run each command within
  the test's time (`msLeft`, now in run-harness.ts beside
  `withToolProject`); `cut` never splits a surrogate pair. Next: the
  maintainer's surface review.
- 2026-12-22: the consolidation (GUARDRAILS.md section 4 step 4) is
  done in one pass on wave/asset-conversion, staged for the integrator:
  the seven decisions (D1 to D7) and the audit's fixes (F1 to F7). The
  done records carry a "Consolidation" paragraph each where it changes
  what they say. The knob is named `maxFilesPerConversion`, as
  proposed. Next: the maintainer's surface review.
- 2026-12-22: the wave audit is done; the maintainer approved its seven
  recommendations (one quoting helper and option readers in
  @solidrt/core/convert; maxBytes is the source size in every tool, the
  splat inflation bound is maxInflatedBytes, the HDR decoder caps pixels
  with maxPixels; a build-time entry @solidrt/3d/environment; flux:fs
  rm(path, { recursive: true }); console.trace keeps its level and only the
  flux binary routes it to stderr; a knob for the files one conversion may
  list, named maxFilesPerConversion pending the maintainer's word). OS
  code in forge moves to ore now: forge::tty in this consolidation, the
  AMediaCodec side as wave 2's mediacodec-into-ore.
- 2026-12-22: both lanes merged onto wave/asset-conversion, each as a
  merge commit that keeps the item commits: lane/assets (db8997bf), then
  lane/sprites (1aa19e6a), with no conflict. The four items are done
  (okf/done/). Added after the merge: the rule examples of the atlas and
  hull plans and of 2d's AGENTS.md take the `files` shape; the atlas
  converter's test through the stage
  (`packages/cli/tests/atlas-stage.test.ts`: `sol assets`, the dev
  server's /assets/ route, an app test that draws through
  `namedFrames`; it fails without the rule); the `2d/atlas` line in
  docs/guides/assets.md; the splat notes name splat-file.ts and
  splat-bake.ts. Still owed, as far as this file records: the Windows run of the stage (when that
  machine is back) and the macOS confirmation run of the final
  versions. Next: the wave audit (GUARDRAILS.md section 4 step 3), then
  the consolidation and the maintainer's surface review.
- 2026-12-22: maintainer accepted the shape `solidrt.assets: { files:
  [rules], maxConversions, maxBatches }` (as solidrt.textures), and that an
  explicit reload converts before it takes its queue slot. At merge, the
  atlas and hull plans' `"assets": [ ... ]` examples become
  `"assets": { "files": [ ... ] }`.
- 2026-12-22: the sprites lane is done in its lane (anchor dac411ff, atlas
  ad88219e). Maintainer: the stage's two loop limits (conversions per
  source in one loop, batches per loop) get knobs in `solidrt.assets`
  (e.g. `maxConversions`, `maxBatches`), as GUARDRAILS asks for a limit on
  outside input.
- 2026-12-22: texture-anchor-and-frame-pivot passed review (lane/sprites
  dac411ff). Maintainer: the stage's cap counts per source (a source
  converted N times in one loop and stale again becomes unsettled; a
  source not yet converted in the loop is always taken) and every loop
  starts from a plan it makes itself; the atlas converter gets one more
  round written as rules (every XML number finite, every flag true/false
  or an error, every root child a SubTexture or an error, a typed XML
  node walk, own-property lookups). The macOS run of both lanes (at
  c3ff7261 and 31cb90cc) passed; the final versions get a confirmation
  run.
- 2026-12-22: the maintainer accepted every recommendation of the
  questions raised during the lanes: flux prints error and warn on stderr
  (done in the stage's next round); reaping a killed tool's children is
  wave 2's subprocess-process-group; frozen frames from the slicers (the
  anchor item's next round); the Mac mini runs only when no one else is
  active on it; centered 3d sprites pick by their quad; the anchor item
  splits: a small fix now, the core billboard bound is wave 2's
  3d-billboard-bound-in-core; unsettled gets the rule failed has, with a
  quiet wait before a rerun; dev latches a capped loop. The machine
  crashed and rebooted once; the object store checked sound.
- 2026-12-22: base commit dc4e0663 (reviewed, one fix round); lanes
  lane/assets and lane/sprites branched from it. Devices, maintainer:
  the Windows PC is not available; the Mac mini (ssh mikmac) is the
  second desktop OS for the stage's file and process tests; the tablet
  (SM-T500) is connected and available for the glTF item's packed run.
  The Windows run of the stage is owed when that machine is back.
- 2026-12-21: the maintainer approved the wave: every open question
  below as recommended. 2d-hull-mesh-bake was planned and moved to
  wave-sprites-and-frame-time (it needs no change to the base commit).
  Next: the base commit, then the lanes.
- 2026-12-21: 2d-hull-mesh-bake added to the sprites lane (question 7).
- 2026-12-21: items moved to plans; all plans written (step 1). The wave
  was split in two.
- 2026-12-21: the side-by-side review is done and the four plans are
  corrected to agree. Next: the maintainer approves the decisions at the
  end of this file, once.

## Open questions for the maintainer

Each with its recommendation; the plans go ahead with it.

**asset-build-stage: the new public names.** The plan adds the command
`sol assets`, the package.json key `solidrt.assets` (`{ files:
[rules], maxConversions, maxBatches }`, each rule `{ match, tool,
options, timeoutMs }`; fix round 6), the declaration file
`<name>.tool.json` beside a tool, the tool flag `--convert <request
file>`, the core entry `@solidrt/core/convert` (its exports are listed
under "Base commit"), the type reference `@solidrt/cli/tool-env`, the
server flag `--raw-assets`, the control endpoint `/__control__/assets`
and the MCP tool `get_assets`. The guardrail says "convert"; the code
says "bake" today for the same thing. Recommendation: these names, and
"convert" in every new name and doc.

**asset-build-stage: files under `assets/` change what they ship as,
with no rule written.** The 3d tools declare default patterns (`.glb`,
`.gltf`, `.ply`, `.splat`, `.spz`, `.hdr`), and the shader extensions
lose their comments in a production flow. A project that ships
`assets/car.glb` today then ships a `.sol3m` under that name; the `.bin`
and images a `.gltf` reads stop shipping; `assets/sky.hdr` ships as a
`.sol3e`. `.xml`, `.json` and `.png` get no default: an atlas map or a
rig export is bound by a project rule. Recommendation: defaults on, as
Godot and Unity do; `{ "match": "assets/**", "tool": false }` is the
opt-out, and `sol assets` lists what each file ships as.

**asset-build-stage: what dev serves during a conversion.** A source
that has an earlier result never holds a reload: the push carries the
earlier file, the conversion runs in the background, a second push
follows. A source with no result yet (a cold checkout with a 70-image
model, about a minute) holds the push until it is converted, with a
progress line in the log, once per source version per checkout.
Recommendation: as written. A `CONVERTING` word on the client's dev
badge is not in the plan (it is Rust in lattice); say so if wanted.

**asset-build-stage: `sol bundle` does not stage assets.** The item's
first text had `sol bundle` copy converted assets into `dist/bundle/`.
`sol bundle` writes no assets today and its output is not an app-shaped
directory. Recommendation: it stays code only; `sol assets --output
<dir>` writes a converted tree, and the demos build uses it. The glTF
plan is aligned: its packed checks use `sol pack --folder`.

**asset-build-stage: a file a tool only read keeps shipping.** The
planner's contract had one list, `inputs`, and every file in it left
the shipped set. That is right for a `.gltf` (its `.bin` and images are
inside the `.sol3m`) and wrong for a tool that reads a file the app also
loads: the rig tool of the next wave reads the atlas pages its source
names, and they would stop shipping until the app wrote a `tool: false`
rule for each. Recommendation: the result has two lists, `inputs` (read;
a change converts again) and `consumed` (inside the output; not
shipped). The plan goes ahead so.

**asset-build-stage: `sol tool` finds tools above the project's
directory.** `discover` in `packages/cli/src/tool/main.ts` reads
`node_modules/@solidrt/*/tools/` in the current directory only. The
stage on that rule binds no tool in a project whose packages sit
higher: `packages/3d` and `packages/3d/demos` here (checked: neither
holds `node_modules/@solidrt/3d`), and any app that is a member of a bun
workspace. There `assets/model.glb` would ship as a glTF with no
message, and `cd packages/3d && bun run sol tool` prints "No tools
installed" today. Recommendation: one rule for `sol tool` and the stage,
Node's module resolution (the project's directory, then each directory
above it, the nearest copy of a package wins). The visible change: `sol
tool` in a workspace member lists the workspace's tools. The plan goes
ahead so.

**asset-build-stage: the hull mesh bake.** Settled 2026-12-21 by the
maintainer: the bake is its own item,
[2d-hull-mesh-bake](../backlog/2d-hull-mesh-bake.md), in
[wave-sprites-and-frame-time](wave-sprites-and-frame-time.md). Its plan
needs no change to this wave's tool contract; it adds a chain (`then`)
to the stage, which that wave decides. This wave's plans stand as
reviewed (stage decision 17, atlas decision 16, no mesh field on
`FrameEntry`).

**3d-gltf-parse-out-of-runtime: `loadGltf` is deleted, not moved.** The
item says `loadGltf` stays in the build-time entry `@solidrt/3d/model`.
It cannot: `packages/3d/src/model.ts:586` imports `flux:fs` and ends in
`createModel`, and that entry must load under bun and on the bare flux
binary. A viewer app that opens a `.gltf` the user picks writes the read
loop itself (`gltfExternalUris`, then `parseGltf` with a resolver, both
from `@solidrt/3d/model`). Recommendation: delete it; the plan goes
ahead so.

**3d-gltf-parse-out-of-runtime: `parseSplat` leaves the runtime entry
too.** The item names only the glTF functions, but
`packages/3d/src/index.ts:99` exports the `.ply`/`.splat`/`.spz` capture
parser from the runtime, the same fault. No example or guide uses it
there; one test does, and imports it from `src/splat-data.ts` instead.
It stays in `@solidrt/3d/splat`; `encodeSplat` and `decodeSplat` (the
runtime's own container) stay where they are. Recommendation: remove it
in this item; the plan goes ahead so.

**3d-gltf-parse-out-of-runtime: two examples stop being one file.**
`packages/3d/examples/model.tsx` and `wireframe.tsx` import
`./model.glb` as bytes today, so `sol run <file> --file` shows them.
After the item they call `loadModel("assets/model.glb")`, as
`model-load.tsx` does now, and run only in a project that has that file
under `assets/` (in the repository: `cd packages/3d`, then `--project`;
the source moves to `packages/3d/assets/model.glb`). An app developer
who runs a published example copies the model into the app's `assets/`.
Recommendation: accept it; a binary import of a model is a second way
to name one, and it puts the model into the bundle. The plan goes ahead
so.

**texture-anchor-and-frame-pivot: the name, and the text rename.** Core
`d-text` has `anchor` (keywords, x only) and 2d text runs have `anchor`
and `anchorY` (keywords). A numeric `anchor` on boxes would give one
word two shapes in core; `anchorX`/`anchorY` on boxes would sit beside
text's `anchor`. Recommendation: `anchorX`/`anchorY` everywhere (a
fraction of the box on boxes, sprites and frames; the keywords stay on
text), text's `anchor` renamed to `anchorX` in core and 2d, and the
frame's value named `anchorX`/`anchorY`, not `pivot`. The rename breaks
every `d-text anchor=` and 2d `anchor:` call site; `sol check` finds
them. The plan goes ahead so.

**texture-anchor-and-frame-pivot: core takes the anchor on detached
forms only, and on all four box elements.** The item says `<texture>`
and `<d-texture>`. A layout `<texture>` has no `x`/`y`, and an anchor
there would paint outside its layout box (hit test and bounds would
disagree with the picture). `d-rect`, `d-oval` and `d-shader` share the
box rule and the need (an oval centered on a point). Recommendation:
`anchorX`/`anchorY` on `d-rect`, `d-oval`, `d-texture`, `d-shader`,
typed off the layout forms as `x`/`y` are. The plan goes ahead so.

**texture-anchor-and-frame-pivot: the frame table loses the tuple.**
`namedFrames` and `extrudeRects` take `{ name: [x, y, w, h] }` today.
The table that carries anchors and trims is
`{ name: { x, y, w, h, anchorX?, anchorY?, trim?: { x, y, w, h } } }`
(`FrameEntry`, `FrameTable`). Recommendation: objects only, no tuple
beside them (one spelling; a table read from JSON does not type as a
tuple). No app or example in the repository calls either function. The
plan goes ahead so.

**texture-anchor-and-frame-pivot: record layers and tile layers get no
anchor and no trim.** On a record layer `anchorX`/`anchorY` throw (as
`renderOrder` and `visible` do), and a trimmed frame throws at the
write on a record layer and a tile layer, with a message that says to
use a node layer or export without trim. Giving them the feature costs
4 floats in every record of the raw path and a new field in alloy's
`RecordExtent`. Recommendation: node layers only. The plan goes ahead
so.

**texture-anchor-and-frame-pivot: the 3d sprite's anchor is a material
option.** `sprite({ anchorX, anchorY })`, the per-entry uniform
`uAnchor`, a per-mesh `params` override: the shape the screen-size
clamp has there. `anchorY` counts from the top of the picture, as in
core and 2d, not from the bottom as Three's `Sprite.center`.
Recommendation: as stated. The plan goes ahead so.

**2d-atlas-map-import: the XML parser.** The item asks for a proven npm
XML parser as a new dependency of `@solidrt/2d`, for a tool
(`packages/2d/tools/atlas.ts`) that runs under bun only. The pinned bun
(1.4.5) has `Bun.XML.parse` built in: documented, strict (checked here:
malformed input throws, no lenient mode), new in bun 1.4.0 (2026-08-20).
Using it means no new dependency and no package installed into every
app that uses 2d; its cost is a parser four months old and bun 1.4 as
the minimum for XML maps. The npm alternative is `@xmldom/xmldom`
pinned at exactly 0.9.12 (MIT, no dependencies, 102 M downloads a week,
one maintainer, 0.x); the plan's table has the other candidates.
Recommendation: `Bun.XML.parse`; the mapping code takes parsed
attributes, so a later change of parser touches one function. The plan
goes ahead with it.
The review ran the call on bun 1.4.5 and
saw the element tree; it did not read bun's documentation again. The
tool stays a bun tool (see the hull question), so this recommendation
stands.

**2d-atlas-map-import: the mapping module is a build-time entry.** The
planner kept `packages/2d/src/atlas-map.ts` private ("the tool is the
surface"), so that a packer format is not an API of the engine. 3d does
the opposite for the same concept: its converters are the entries
`@solidrt/3d/model` and `@solidrt/3d/splat`, and the guardrail says the
converters stay build-time libraries (a content server runs the same
converter). The next wave's rig tool follows whichever is chosen here.
Recommendation: the entry `@solidrt/2d/atlas-map` (two functions, three
types, parsed input, no parser), reached from no runtime entry. The plan
goes ahead so.

**asset-build-stage (review of ecc36667): flux prints error and warn on
stdout.** The flux binary prints every console level on stdout
(`flux/src/bin/flux.rs`), so a failing flux tool (3d/model) has an empty
stderr and the stage loses its message; the stage's `--json-file` is a
workaround for the same routing. Node, Deno and Bun print `error` and
`warn` on stderr. Recommendation: flux prints `error` and `warn` on
stderr (a visible behaviour change). Meanwhile the fix round takes the
last stdout lines as the message.

**asset-build-stage (review of ecc36667): a killed tool's own children.**
A tool killed at its timeout leaves any process it started running. The
fix round stops the hang (the stage no longer waits on the pipes after a
kill), but the grandchild is not reaped. Reaping needs a process-group
option on `flux:subprocess` (Node: `detached`), with ore doing the
per-OS part (process group, job object on Windows). Recommendation: a
separate small item in wave 2 (a new public option and per-OS code).

**texture-anchor-and-frame-pivot (review of ea0678d9): frozen frames.**
`setSprite({ frame })` over 30,000 node sprites costs about +29% JS
against the base (record layers about +10 to +18%). The fix round removes
the part that needs no decision (about half). Cutting the rest to about
+5% needs frames validated once, at slicing, which is sound only if a
frame cannot change afterwards: `grid`, `namedFrames` and `fullFrame`
would return frozen frames, so `frames[3].anchorX = 1` throws and a
derived frame is `{ ...frame, anchorX: 1 }`. It also fixes the trim
object being shared by reference. Recommendation: frozen frames. If no,
the item ends near +15% and the docs point mass flipbooks at the raw
record path.

**texture-anchor-and-frame-pivot (fix round 2): centered 3d sprites
pick by their quad.** Once the 3d index bound held the quad at any
facing, a box pick of a wide centered sprite hit far above and below the
drawn quad. `scene.pick` now tests every sprite against its quad (hits
carry the quad's normal); the camera-free `raycast`, volume queries and
collisions still use the box. A visible change for centered sprites.
Recommendation: keep it (the docs already promised that pick tests the
quad).

**texture-anchor-and-frame-pivot (fix round 2): a billboard bound in the
core.** The 3d sprite's index bound is recomputed on the sprite's own
scale writes, so a non-uniformly scaled ancestor, or a scale transition
between two aspects in flight, can leave part of the quad outside it
(culled while visible). A bound derived at flush from the world columns
needs a new core API (e.g. `setBillboardBounds(node, mx, my)` in
flux:spatial). Recommendation: a small item in wave 2, beside
2d-group-axis-scale.

**asset-build-stage (review 3, not converged): what "unsettled" means
for a developer's own saves.** After three runs whose dependencies kept
moving, a source is unsettled, and in dev nothing converts it again
until an explicit reload: an artist saving a texture during a slow model
conversion keeps the old result (or a BSOD) after the last save.
Recommendation: unsettled gets the rule failed has (stale again when a
dependency moves after the last run; "moved" decided by content), the
message stops blaming the tool, and a save that lands during the last
run is caught by a short named quiet wait before a rerun (the watchers'
debounce, as webpack's aggregateTimeout).

**asset-build-stage (review 3, not converged): dev latches a capped
loop.** Two sources whose tools rewrite each other run without end in
dev (771 runs in 45 s): the capped loop's own push starts the next loop.
Recommendation: the dev server latches capped sources (as unsettled,
naming them) and does not restart them from its own push, only on a
reload or a change that arrives while nothing converts.

**Consolidation follow-ups: four names the decisions did not give.** The
follow-up pass needed a name in four places, and took these. (1) The
five tools' `message(error)` copies became one export of
@solidrt/core/convert, `errorMessage(error)` (an Error's message, else
String), beside the two helpers M2 named, `countFlag` and
`checkSourceSize`. (2) The model tool's bound on the sum of its files
is the option `maxTotalBytes` and the flag `--max-total-bytes`, default
`MAX_TOTAL_BYTES` (2 GiB): a knob, as every bound on outside input
has one, named as `maxInflatedBytes` is. (3) ore's content providers
answer "no such document" apart from a failure through
`ore::content::find(uri) -> Result<Option<ContentStat>, String>`;
`stat` is `find` with none an error, and forge's `rm` and `remove`
use it so `force` and a missing document agree with a path. (4) The CI
step that runs the fixture app tests beside a client sets
`SOLIDRT_REQUIRE_DEV_CLIENT=1`, which makes a client `sol test` cannot
find fail the test (an env var: the harness cannot tell a missing
client from a machine without one). Recommendation: these four names.

## Decisions for approval

One approval covers these. Each line: what the plan chose; "not" is what
it rejected. A line marked (review) was set or changed by the plan
review. The numbers are the plans' own.

### asset-build-stage

1. Only files under `assets/` are converted; not imports.
2. A tool is bound by path pattern: the project's rules in
   `solidrt.assets` first (a later rule wins), then the tool's declared
   defaults; not a sidecar per file, not by content.
3. A default pattern only where an extension has one meaning (`.glb`,
   `.gltf`, `.ply`, `.splat`, `.spz`, `.hdr`, the shader extensions);
   none for `.xml`, `.json`, `.png`. Two defaults on one file is an
   error.
4. One output per source, served under the source's path; not several.
5. (review) What a conversion consumed is not shipped, what it only
   read is: the result lists `inputs` and `consumed`; not one list.
6. The contract is `<name>.tool.json` plus a process protocol
   (`--convert <request file>`, a result file); not a module contract,
   not a package.json key.
7. Dependencies are reported by the tool; settings groups are declared.
8. A tool keeps its own partial results in a directory the stage gives
   it; not a fingerprint call per source.
9. One cache per project (`.solidrt-data/assets/`), shared by dev,
   test, render and pack; not a manifest per staged directory.
10. The stage runs under flux; not as a bun library.
11. Dev serves the last result while a changed source converts, and
    holds the first push for a source with no result; not blocking
    every reload.
12. A tool's identity is the hash of its bundle; not its version.
13. `sol bundle` stays code only; `sol assets --output <dir>` writes a
    converted tree.
14. The shader comment stripper is a tool, `cli/strip-glsl`, production
    only.
15. Every conversion has a timeout (`CONVERT_TIMEOUT_MS`, `timeoutMs`
    on a rule); flux tools run one at a time, bun tools four.
16. Not built here: the standalone texture tool and tool discovery
    outside `@solidrt/*` (both stay in `gpu-compressed-textures`).
17. (review, then maintainer) Not built here: the hull mesh bake; it is
    the item 2d-hull-mesh-bake of the next wave; not the atlas converter.
18. (review) A tool is found as a module is resolved (upward from the
    project, nearest wins), by one function `sol tool` and the stage
    share; not the project's directory only.
19. (review) One declaration of the bun surface for tools,
    `@solidrt/cli/tool-env`; not a copy per package.

Also set by the review: `--raw-assets` is in the usage text; the CLI
ships its new `tools/` folder; the `*.glb` typing is the glTF item's
edit.

### 3d-gltf-parse-out-of-runtime

1. `loadGltf` is deleted; not moved to `@solidrt/3d/model`.
2. `parseGltf`, `isGlb`, `gltfExternalUris`, `modelImageUses` and
   `UriResolver` leave the runtime entry and stay in
   `@solidrt/3d/model`.
3. `decodeModel`, `encodeModel`, `createModel` and
   `transcodeModelImages` stay on the runtime entry.
4. The `Model*` types and `modelImageUses` move to a new pure
   `src/model-types.ts`, so no runtime module imports `gltf.ts`; not
   tree shaking.
5. `loadModel` keeps telling the format by content; its error names the
   path and says a source is converted first; no sniff of the glTF
   magic.
6. `parseSplat` and `ParseSplatOptions` leave the runtime entry too and
   stay in `@solidrt/3d/splat`.
7. The three examples call `loadModel("assets/model.glb")`, the source
   moves to `packages/3d/assets/`; not the binary import. (review) This
   rests on the stage's decision 18.
8. All three examples stay.
9. (review) The `*.glb` module declaration leaves
   `packages/cli/assets.d.ts`, as this item's own edit; the bundler
   still inlines any binary import.
10. One paragraph on models that arrive at runtime (the producer
    converts); not the isolate recipe.

Also set by the review: the packed checks use `sol pack --folder`, not
`sol bundle`; the lane's Android run is this item's.

### texture-anchor-and-frame-pivot

1. The name is `anchorX`/`anchorY`, two numbers, in core, 2d and 3d;
   not `anchor: [x, y]`, `pivot` or `origin`.
2. The unit is a fraction of the box from its left and top edge, any
   finite number; not pixels, not `pct()`.
3. Text's `anchor` is renamed `anchorX` in core and 2d; its values stay
   keywords.
4. All four detached box elements take it (`d-rect`, `d-oval`,
   `d-texture`, `d-shader`), through one box rule in alloy.
5. Detached forms only; not the layout `<texture>`.
6. The anchor places the box and nothing else; `fit` and
   `originX`/`originY` are untouched.
7. Each package keeps its default: core 0, 2d and 3d 0.5.
8. The anchor is not a transition property.
9. The frame's value is `anchorX`/`anchorY` too; not `pivot`.
10. A sprite's anchor is `number | null`; `null` follows the frame's,
    else the center.
11. One flip rule: `flipX`/`flipY` mirror about the anchor.
12. A sprite's `w`/`h`, pick, queries and culling use the untrimmed
    box; not the crop.
13. One composed record field `iBox` (4 floats) on node layers; not a
    second node per sprite, not separate anchor and trim attributes.
14. Node layers only: a record layer throws on an anchor, record and
    tile layers throw on a trimmed frame.
15. One frame table of objects, `FrameEntry` and `FrameTable`; the
    `[x, y, w, h]` tuple goes.
16. The trim never reaches core; the docs give the formula.
17. `frameSize(frame, atlas)` gives the untrimmed size; not pixel
    fields on `Frame`.
18. A new GLSL function `spritePlace` that every vertex stage calls;
    `shaderMaterialClass` throws on a stage without it.
19. In 3d the anchor is an option of the `sprite()` material (`uAnchor`,
    a per-mesh override); `anchorY` counts from the top.
20. 3d's `InstancedMeshOptions.anchor` stays as it is.

Also set by the review: `pointInPlacedBox` is the one point test of a
placed sprite and the next wave keeps it; a zero determinant is a miss;
`orderBy: "y"` sorts by the anchor point, with a test; `FrameEntry` gets
no hull mesh field in this wave.

### 2d-atlas-map-import

1. (review) One bun tool over a pure mapping module that is the
   build-time entry `@solidrt/2d/atlas-map`; not a private module.
2. (review) The tool tells JSON from XML by content, as its input
   check; how a file reaches the tool is the stage's rule (a pattern).
3. Trim by Pixi's rule for JSON and Starling's for XML; an identity
   trim is left out; a crop outside its source box is an error.
4. (review) The pivot is `anchor`, else `pivot`, for JSON and
   `pivotX`/`pivotY` over the untrimmed size for XML, written as
   `anchorX`/`anchorY`; a stated (0, 0) stays.
5. Starling's pivot copy for Animate runs is the option
   `--spread-pivots`, off by default, with a hint.
6. A rotated frame is an error that names the frame.
7. A multi-sheet map is an error.
8. Frame names stay as written; a name twice is an error.
9. What the table has no place for is dropped and reported (scale,
   durations, animations, 9-slice, polygons).
10. Rects are checked against the sheet size when the map states one.
11. The hand-run form writes `<map name>.frames.json` in the current
    directory, `-o` for another path.
12. (review) The app names the map (`assets/hero.xml`) with a rule in
    `solidrt.assets` and reads the table as JSON; the hand-run form is
    the primitive under it; not a JSON import.
13. `Bun.XML.parse` for the XML; not an npm parser, a regex or a flux
    module.
14. The input is bounded (`MAX_MAP_BYTES`, `--max-bytes`); a DOCTYPE is
    rejected.
15. (review) `atlas.tool.json` declares no default pattern; the
    `--convert` form takes the options `spreadPivots` and `maxBytes`;
    not a claim by content.
16. (review) No hull meshes in the table.
17. (review) The node surface comes from `@solidrt/cli/tool-env`; not a
    `node-env.d.ts` in 2d.
