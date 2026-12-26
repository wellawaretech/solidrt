# Assets, fonts, identity and distribution

Read this before adding an asset or a font, binding a file to a tool,
setting the app's identity, or preparing a build for distribution.

## Assets and inlined imports

Name the source file under `assets/`; the dev server and the build
convert it, and the app receives the runtime's format under that path.

- Everything under `assets/` ships with the app (dotfiles aside): the
  folder is collected wholesale into each build's version manifest (no
  bundler analysis, no registration step). Reference assets by path -
  `file("assets/sounds/x.opus")` from `flux:fs` - and treat them as
  read-only at runtime; writes belong in plain relative paths, which land
  in the app's private data dir.
- The asset stage converts a file a tool is bound to, in every flow: the
  dev server, `sol test`, `sol render`, every `sol pack` form, and `sol
  assets` by hand. The app keeps the source's name: `assets/car.glb` is
  loaded as `loadModel("assets/car.glb")` and the bytes under that path
  are the converted `.sol3m`; a loader tells the format by content, never
  by extension. What a conversion consumed (a `.gltf`'s `.bin` and image
  files, which are inside the `.sol3m`) does not ship, and the dev server
  does not serve it.
- Which tool converts a file: the rules in `solidrt.assets.files` in
  package.json first, the last matching rule winning, then the patterns
  the installed tools declare (`<name>.tool.json`, `sources`):
  `3d/model` takes `.glb` and `.gltf`, `3d/splat` `.ply`, `.splat` and
  `.spz`, `3d/environment` `.hdr`, and `cli/strip-glsl` the shader
  extensions in production flows only. `.xml`, `.json` and `.png` have no
  default; a rule binds them:

  ```json
  "solidrt": {
    "assets": {
      "files": [
        { "match": "assets/sprites/*.xml", "tool": "2d/atlas" },
        { "match": ["assets/scan.ply"], "tool": "3d/splat", "options": { "sh": 2 } },
        { "match": "assets/rigs/*.json", "tool": "./scripts/rig.flux.ts", "timeoutMs": 60000 },
        { "match": "assets/raw/**", "tool": false }
      ]
    }
  }
  ```

  The shape of `solidrt.textures`: the entries of `files` name files by
  pattern, the keys beside it hold for the whole project.

  `match` is a pattern or a list of them (the language of
  `solidrt.textures.files`, paths from the project root); `tool` is an
  installed tool, a project's script by its path (ending in `.ts`, with a
  `.tool.json` beside it: agents/tools.md), or `false` to ship the file
  as it is; `options` go to the tool, which fails on a key it does not
  take; `timeoutMs` bounds the conversion (default ten minutes). A rule
  on a consumed file keeps it shipping: an image a model uses that the
  app also loads needs `"tool": false` on it. `{ "match": "assets/**",
  "tool": false }` turns every conversion off. A pattern that matches no
  file, an unknown key, a tool that does not exist and two tools whose
  defaults claim one file are errors that fail the flow.
- The conversion loop has two bounds beside `files`, each a positive
  integer; null or no key gives the default, and anything else is a
  TypeError naming the key. A loop plans, converts what is stale, and
  plans again until nothing is left:
  `maxConversions` (default 8) is how many times one loop converts one
  source, and `maxBatches` (default 64) how many batches one loop runs.
  Past either, what the loop would still convert is "unsettled", its
  error naming the key: tools that write each other's sources, or a tool
  that writes a new source on every run, stop there. A later change to a
  file it depends on, an explicit reload or `sol assets` converts it
  again. Raise a bound for a project whose conversions really chain that
  far (a generator that writes many sources in steps).
- `maxFilesPerConversion` (default 4096, the same rule: a positive
  integer, null or no key for the default) bounds each list of one
  conversion's result: the files it read (`inputs`), the ones it consumed
  and its cache files. A result that lists more fails the conversion,
  naming the key. Raise it for a source that really reads more files (a
  model of thousands of images).
- `bun run sol assets` converts what is stale and prints one line per
  file that is not plain: its tool and format, and whether it was fresh,
  converted, consumed or failed. `--dev` for the dev profile, `--output
  <dir>` also writes the built tree, `--json` prints it for a script.
  The dev server answers the same at `/__control__/assets` (MCP
  `get_assets`).
- One cache per project, `.solidrt-data/assets/`, shared by every flow:
  a source converts again only when its bytes, its tool, the rule's
  options, a settings group the tool declares (`solidrt.textures` for
  `3d/model`) or a file the tool reported reading changed. A second run
  of any flow converts nothing, and a change to `solidrt.textures`
  encodes only the images it touches (the model tool keeps each encoded
  image in the cache).
- In dev a reload on save never waits for a source that has an earlier
  result: the app gets that result, the conversion runs in the
  background, and a second reload follows when it ends (a source saved
  again meanwhile converts next). An explicit reload (MCP `reload`,
  `/__control__/reload`, the repl's `reload` and `load`) waits for a
  conversion of the current bytes of every source that is not fresh
  instead, so what it pushes is what `get_assets` reports. It converts
  before it takes its place among the rebuilds, which run one at a time:
  a save meanwhile pushes the earlier results at once, never waiting for
  those conversions, and the reload's push comes after it; a reload asked
  for while a save's rebuild runs pushes after it. A reload the server's
  shutdown overtakes answers 503 with the shutdown, not `ok`. A failed
  or unsettled result is logged once per outcome: a rerun that fails the
  same way adds no line. A source
  with no result yet holds the push until it is converted, with a progress
  line every few seconds in the server's log; its failure is a build
  failure (the BSOD). `--raw-assets` (run, server) serves `assets/` as it
  is and converts nothing; `sol demo` passes it, as a shipped demos
  project holds built assets.
- A conversion depends on its source, its tool, package.json (for a
  tool that declares a settings group) and every file it reported
  reading. One whose content changed while it ran converts it again,
  once the files held still for a tenth of a second (a burst of saves
  ends first), three runs at most; one that still changes leaves the
  source `unsettled` (its `error` names the file). A failed conversion
  keeps the earlier result in dev and logs the tool's message. Either
  converts again once a file it depends on changes after its last run
  (after a failure: any file under `assets/`, since a failed run reports
  no inputs; a file outside `assets/` that it read and never reported is
  not watched: reload, or save the source), and on an explicit reload or
  `sol assets`. A tool that writes a file it reads stays unsettled: its
  own write is not a change after its run. Sources whose conversions keep
  making each other stale (tools that write each other's sources) are
  `unsettled` once one of them converted eight times by default
  (`maxConversions`) in one loop and is stale again, and the dev server's
  own reloads do not start them again; sources saved one after another
  while others convert each convert, as many as there are. One loop runs
  64 batches by default (`maxBatches`) at most (a batch converts what
  went stale or appeared since the one before): past that, a tool
  that writes a new source on every run leaves the source it wrote last
  `unsettled`, and its `error` names the limit. `sol assets` and the
  build flows fail on a failed or unsettled source, so a build never
  ships without it.
- `sol assets` prints its listing on stderr (stdout carries the JSON of
  `--json`). A running dev server, and a build flow until it has copied
  them, pin the converted files they use: `sol assets` or `sol pack` in
  the same project never deletes a file a dev server still serves. A
  converted file that is gone all the same (deleted by hand) answers 404
  and the dev server converts it again; while reload on save is paused,
  at the next reload.

- Only files under `assets/` are converted. An import (`with { type:
  "binary" }`, `with { type: "text" }`) inlines the file's bytes as
  written.
- Small text-like assets (SVG documents, shaders) can instead be inlined via
  imports. An import attribute picks the form and works on any extension:
  `import src from "./effect.glsl" with { type: "text" }` yields the file's
  contents as a string, `with { type: "binary" }` yields a Uint8Array. `.svg`
  is text-loaded with no attribute needed. The types come from `@solidrt/cli`
  (its `assets.d.ts`, named in tsconfig `types` next to `@solidrt/flux-types`):
  the common extensions (`.svg`/`.glsl`/`.vert`/`.frag` as text, `.png`/`.jpg`/
  `.wav`/`.opus`/`.sol3m`/`.wasm`/... as bytes) typecheck without setup, and any
  other extension gets a `declare module "*.ext"` of the same shape in a `.d.ts`
  of the project. Inlining trades update granularity for zero I/O - keep big or
  streamable files (audio, images) in `assets/`.
- A production build (`sol pack`, `sol bundle`, `sol render`; not `--dev`)
  removes the comments from the app's shaders: every template tagged with
  SolidRT's `glsl` (from `@solidrt/core/gpu`, or from
  `@solidrt/core/shaders` in a module without GPU imports), and every
  `.glsl`/`.vert`/`.frag` file imported as text.
  The shipped app carries the code, not the intent its
  comments spell out; every line stays where it was, so a compile error cites
  the same line as in dev. A tag of your own and an untagged string keep
  their comments; a shader file under `assets/` loses them in a
  production flow through `cli/strip-glsl`, and keeps them in dev.
- `bun run sol bundle` writes `dist/bundle/` (or `--output <dir>`):
  `<name>.sol.js` plus the app's isolate modules as `isolates/<id>.js`; with
  `--compile`, bytecode (`.fluxbc`) instead. Move the dir, not the
  bare file - a bundle loaded without its isolates/ dir loses them
  (`--stdout` cannot carry them at all). Isolates (`"use isolate"` modules)
  exist in projects only, not for a file served on its own.
- `bun run sol bundle` writes the code and no assets; `sol assets
  --output <dir>` writes the built assets tree.
- `bun run sol bundle --json` is the dev server's rebuild contract: one JSON
  object (code, sourcemap, manifest, isolates) on stdout, the manifest
  listing the assets the server built (`--assets-json`). Not for humans.

## Fonts, identity and distribution

- The default fonts are the runtime's: the stock runtime carries Noto Sans,
  Noto Serif and Noto Sans Mono under the role aliases `sans`/`serif`/`mono`,
  and a custom runtime lists its own in `runtime/src/lib.rs` (`fonts()`,
  one `.with` per face, the Notos as `lattice::fonts::NOTO_SANS`/
  `NOTO_SERIF`/`NOTO_SANS_MONO`). The binary carries exactly the faces
  listed: `false` in package.json drops a role for the app but never
  shrinks the runtime, so to save the bytes delete the line in `fonts()`
  (pack hints when an app drops or replaces a face its project's runtime
  compiles in; the stock runtime always carries all three). Custom fonts of the
  app go in `assets/fonts/` and are declared in the `solidrt.fonts` map in
  package.json (alias -> file path replaces the runtime's font under that
  alias or adds one selectable via fontFamily; `false` drops the runtime's
  so that role resolves to `sans` like an unknown family; `true` is the
  runtime's). Only registered faces draw: there is no system font fallback.
  A static family ships its files as an array under one alias
  (`"display": ["assets/fonts/Display-Regular.ttf",
  "assets/fonts/Display-Bold.ttf"]`): `fontWeight`, `fontStyle` and
  `fontStretch` pick the file as CSS font matching does (`fontWeight={700}`
  draws the bold file, and so do the components' 600/700 roles), and
  synthetic bold or italic applies only where no file of the family covers
  the request. A variable font covers every weight under one alias (and
  italic, when it has an italic axis).
  The dev client, `sol render` and a pack all apply the same map over the
  same runtime set, and a pack ships only the files the app binds: a
  default app packs no font. A `true`/`false` on an alias the runtime does
  not bind fails the command (the stock roles, or the `fonts.txt` a custom
  runtime's build lists); the client logs at startup which fonts it
  registered and where each came from. A newly added or changed font
  registers on the next reload.
- The `solidrt` key in package.json is the app's identity: set a stable
  reverse-DNS `appId` before distributing - it keys the app's storage
  folder, defaults from the package name in dev, and `sol pack` warns
  while defaulted. `org` and `displayName` are optional display metadata
  (future player/window naming) with no storage meaning.
- `bun run sol pack` builds a single-file executable (the runner with the
  bytecode, manifest, assets and fonts appended as a trailer);
  `bun run sol pack --folder` writes the flat app folder
  (runner + manifest.json + bundle + assets/, plus the runner's GL
  libraries on Windows and macOS) to `dist/pack/`.
- A packed app contains the SolidRT runtime, and with it third-party
  software whose licenses ask that their notices travel with every copy.
  They are in
  `node_modules/@solidrt/<platform>/THIRD-PARTY-NOTICES.txt` (one per
  platform package, generated for the binaries beside it). Ship that file
  with the app you distribute - next to the executable, or wherever the
  app shows its licenses - together with the notices of whatever npm
  packages the app itself bundles. `sol pack` does not add it for you.
