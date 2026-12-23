# SolidRT app - agent notes

This project uses SolidRT: a custom SolidJS renderer that paints through a Rust
runtime. No DOM, no HTML, no CSS cascade. If you are an AI assistant, read this
whole file before writing or editing code here - it is short on purpose. The
depth lives in the topic files listed under "Read before you", one of which you
should open whenever the work matches its trigger.

## Levels: core, and extensions on top

- @solidrt/core is the low-level foundation: host intrinsics (`<window>`,
  `<view>`, `<text>`, the detached `d-*` drawing primitives) with flat props
  that feed the layout and paint engine directly. An app can be written
  entirely at this level. Laid-out `<view>`/`<text>` are the default
  building blocks for a screen; the detached `d-*` forms are for drawn
  geometry and animation hot spots, not general structure (core's AGENTS.md
  has the rule). d-* elements go under anything; laid-out elements
  only under laid-out parents (a `<view>` inside a `<d-view>` throws), so a
  component's doc comment says which kind it renders.
- Extensions build on core. The first-party ones are @solidrt/components
  (UI components), @solidrt/2d (2D graphics), @solidrt/3d (3D graphics) and
  @solidrt/router (screens as routes).
  None is privileged - an extension is just functions returning core JSX,
  and an app can use a third-party one or grow its own.

Match the level the code you are editing already uses. package.json shows
the choice this app made: only the extensions listed there are installed -
do not add one for a change core covers.

Convention: every @solidrt package describes itself in
node_modules/@solidrt/<name>/AGENTS.md, carries its prose in docs/, and
ships working code in examples/. AGENTS.md is the reference for the package;
open it before using anything from the package, and read the extensions'
files only when they are installed. Where a package holds more than one
file should, its AGENTS.md indexes topic files in its agents/ folder.

## Read before you

The authoritative references ship inside the installed packages. Open the one
that matches the work; do not work from memory of what a web framework does.

- write any reactive code (signals, effects, control flow) ->
  node_modules/solid-js/CHEATSHEET.md - the SolidJS 2.0 model
- touch elements, props, events, gestures or text ->
  node_modules/@solidrt/core/AGENTS.md, and
  node_modules/@solidrt/core/src/types.d.ts + jsx-runtime.d.ts (source of truth)
- style a screen: a background, a gradient, a shadow, an effect, vector art,
  a chart -> node_modules/@solidrt/core/agents/painting.md
- write per-frame code, an animation, synchronous work heavy enough to
  freeze the UI (a big parse, a simulation step - isolates take it off
  the thread), or anything writing properties in a loop ->
  node_modules/@solidrt/core/agents/performance.md
- make the device respond to a tap, a toggle, an error or a hit (touch
  feedback) -> node_modules/@solidrt/core/agents/haptics.md
<!-- components:begin -->
- build a screen from widgets, or theme it ->
  node_modules/@solidrt/components/AGENTS.md and its examples/
<!-- components:end -->
<!-- 2d:begin -->
- draw 2D: sprites, sprite layers, tile maps ->
  node_modules/@solidrt/2d/AGENTS.md, then the agents/ file it names for
  the work, and its examples/
<!-- 2d:end -->
<!-- 3d:begin -->
- draw 3D: scenes, meshes, models, cameras ->
  node_modules/@solidrt/3d/AGENTS.md, then the agents/ file it names for
  the work, and its examples/
<!-- 3d:end -->
<!-- router:begin -->
- add screens or navigation between them ->
  node_modules/@solidrt/router/AGENTS.md
<!-- router:end -->
- persist data (a settings file, a database, anything that must survive a
  restart) -> node_modules/@solidrt/flux-types/modules/fs.d.ts and
  sqlite.d.ts (`flux:fs`, `flux:sqlite`; a relative path is the app's own
  persistent storage folder), and node_modules/@solidrt/core/src/data.ts
  (`createQuery`/`createQueryRow` from `@solidrt/core/data`, reactive reads
  over a `flux:sqlite` database; an editable list keys its `<For>` by the
  primary key, see data.ts)
- debug a running app, or drive it over MCP to verify a change ->
  node_modules/@solidrt/cli/agents/debugging.md
- write or repair a test (`bun run sol test`) ->
  node_modules/@solidrt/cli/agents/testing.md (the method) and
  node_modules/@solidrt/test/AGENTS.md (the API)
- add an asset or font, bind a file to the tool that converts it
  (`solidrt.assets`), set the app's identity, or build for distribution ->
  node_modules/@solidrt/cli/agents/assets.md. Name the source file under
  `assets/`; the dev server and the build convert it, and the app receives
  the runtime's format under that path (`assets/car.glb` arrives as the
  converted model)
- run, bundle, typecheck or render headlessly ->
  node_modules/@solidrt/cli/AGENTS.md
- copy a working pattern -> node_modules/@solidrt/core/examples/ (see its
  README.md index)

<!-- Claude Code auto-imports these; other tools read the paths above. -->
@./node_modules/solid-js/CHEATSHEET.md
@./node_modules/@solidrt/core/AGENTS.md
@./node_modules/@solidrt/cli/AGENTS.md

## The three traps that cost the most (this is not React/DOM)

Each package's AGENTS.md carries its own trap list; these three are
platform-wide and bite in every app:

1. Reading a signal/prop/store at the top level of a component body (not
   inside JSX, a `createMemo`, or an effect's compute phase) reads it
   untracked - it silently freezes at the initial value. `createEffect` is
   two-argument here: `(compute, apply)`; the Solid 1.x single-arg form does
   not track.
2. Writing a signal or store from inside an owned scope - a component body,
   a `createMemo`, an effect's compute phase - throws
   `REACTIVE_WRITE_IN_OWNED_SCOPE` in dev; `untrack` does NOT exempt a
   write. Move the write into an event handler, an effect's apply phase, or
   `onSettled`; opt in with `createSignal(v, { ownedWrite: true })` for
   internal state. A `ref` callback (an element's or a component's) runs
   outside any owner, so a setter passed straight in (`ref={setLayer}`) is
   fine; a component handing out a handle delivers it with `callRef`.
3. An element-valued prop (children, a content/icon slot) builds a fresh
   native subtree on EVERY read. A node lives while it is mounted or while
   the reactive scope that built it lives, so each extra read is rebuilt
   work and memory held until that scope disposes. Read such props exactly
   once, where they mount; inspect them through the `children()` helper.

`Intl` is en-US only (`en` too; any other locale resolves to en-US) and
holds only `Intl.DateTimeFormat` (every IANA zone; no `formatRange`) and
`Intl.getCanonicalLocales`. Every other constructor (`NumberFormat`,
`PluralRules`, `ListFormat`, `Locale`, `Collator`, ...) and
`supportedValuesOf` are absent although TypeScript declares them, so
`sol check` passes and a use throws a `TypeError` on the first run (the
player has the same Intl); an app that needs one bundles a polyfill. The
`toLocale*` methods are the engine's: they ignore their locales and
options, `timeZone` too, so convert zones with `Intl.DateTimeFormat`
and `formatToParts`. A left-out option value (`hourCycle: "h24"`) throws
a `RangeError`. `localeCompare` ignores its locale arguments.

## Run / verify

- FIRST check whether a dev server and its clients (possibly several) are
  already running and build against those; do not start a second `sol run`
  when one is up. Call `list_clients`; its `key` must be this project's
  root. Without MCP, read `~/.solidrt/servers/*/live.json` (one record per
  server: pid, port, key, projectDir) and take the record whose `key` (or
  `projectDir`) is this project's root; the registry is machine-wide. A
  record whose pid is gone, or whose port does not answer, is a crashed
  server's leftover, not a live server. Do not use `ps` for this. `reload`
  reaches every connected client; the per-client tools are listed in
  debugging.md.
- The dev loop (reload, logs, snapshots, the holds on reload-on-save and on
  the user's input), typechecking, headless rendering and the MCP tools:
  node_modules/@solidrt/cli/AGENTS.md and its agents/debugging.md. Read it
  before the first reload. The `.mcp.json` here is Claude Code's convention;
  if your client lists no `solidrt` tools, debugging.md has the entry to add
  to its own config.
- Tests: `bun run sol test` or `bun run test` (not `bun test`, which is Bun's
  own runner and cannot load them). They live in tests/; to write one, see
  the test entry under "Read before you".
