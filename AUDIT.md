# Audit

What to check when auditing solidrt. One section per rule: the rule, where it
is stated, and how to check it. This file holds the checks only. Findings are
work: file them in `okf/` (`tiny.md` or `backlog/`), not here.

## No outside project is named

Rule: CLAUDE.md "Never name an outside project". Nothing in the repository
names or points at a project that uses SolidRT (an app, a game, a client's
product or the maintainer's own): not its name, path, ids, assets or
screenshots, and no code or tuning values copied from it. A problem found
there is described by its shape and reproduced here with neutral names.
The one exception: README.md may name and link the official demo apps in
public repositories of the `wellawaretech` GitHub organization.

Scope: the whole tree, `okf/` and the tests included, and the commit
messages since the last audit.

How to check:

- Ask the maintainer for the names and paths of the projects built on
  SolidRT. Keep that list out of the repository: it is what the rule
  forbids.
- `git grep -il <name>` each of them over the tree, and
  `git log -i --grep=<name>` over the history.
- Read the provenance phrases added to `okf/` since the last audit ("seen
  in", "found in", "reported by"): one that points outside is a finding
  even where it gives no name.

Not a violation:

- Third-party software, dependencies and prior art named for comparison.
- The examples, demos and apps that live in this repository.

## Flux plugins marshal only

Rule: CLAUDE.md "Plugins should be thin FFI layers", `flux/CLAUDE.md` "Plugin
layering". A plugin decodes JS arguments into native types, calls the owning
crate (forge, ore, alloy), and encodes the result back. Domain logic belongs
in the owning crate, exposed as a method the plugin forwards to.

Scope: `flux/src/standards_plugins/`, `forge_plugins/`, `ore_plugins/`,
`alloy_plugins/`, the Rust files and the per-engine JS sources (`*.js`)
alike.

How to check:

- Read the diff of the plugin layers since the last audit, then the largest
  plugin files (`wc -l flux/src/*_plugins/*.rs | sort -n`). Logic grows in
  the large files.
- Flag code that computes rather than converts: geometry or pixel math,
  thread loops and pumps, state machines, queues, caches, retry or timing
  policy, tuning constants that are not about the JS surface.
- For each flag, ask: could the owning crate expose this as a method that
  takes and returns native types? If yes, it is a finding.

Not a finding:

- Argument validation and option decoding (defaults, exclusive options,
  error messages naming the API).
- Engine resource bookkeeping: tracking created ids so engine teardown
  releases them, `Persistent` registries, `PendingOps` holds.
- Logic of the JavaScript engine itself, which no other crate can own
  (forge names no engine types): timer and idle-callback scheduling, child
  runtimes for `flux:isolate`.
- One-line adapters from one crate's trait to another crate's handle, where
  flux is the only place both crates meet.

## Core exports no component of its own

Rule: CLAUDE.md "Placement: core is the low level, components the high
level". `packages/core` exports elements and functions. A generic component
goes in `packages/components`, over a low-level function of core where it
needs one.

Scope: `packages/core/src`.

How to check:

- List the capitalized functions core exports:

  ```sh
  git grep -nE '^export (default )?(function|let|const) [A-Z][a-z]\w*' packages/core/src
  ```

  Each one that returns elements is a finding.
- Read the diff of `packages/core/src/index.ts` since the last audit for a
  capitalized name that comes from another file.

Not a finding:

- `<Logo>`, the one named exception.
- What core passes through from `solid-js` (`For`, `Show`, `Loading`), and
  the `never` stubs of names Solid 2 removed.

## rquickjs buffer accessors are called in marshal.rs only

Rule: `flux/CLAUDE.md` "JS buffer bytes". rquickjs's buffer accessors
answer `None` after QuickJS threw and leave the exception pending
(`okf/upstream/rquickjs-buffer-accessors-leave-exception.md`). Only
`flux/src/plugins/marshal.rs` calls them; a plugin asks `array_buffer_of`
and reads bytes through `JsBytes`.

How to check:

- `bun scripts/audit.ts` reports, in any Rust file other than marshal.rs
  (comment lines skipped):
  - the probes `as_array_buffer`, `is_array_buffer`, `ref_array_buffer`;
  - `ArrayBuffer::from_value`, `from_object`, `from_js`, a turbofish form
    (`ArrayBuffer::<'js>::from_value`) included, and
    `<ArrayBuffer as FromJs>::from_js`;
  - `.as_slice::<`;
  - the implicit FromJs route: a parameter or binding typed `ArrayBuffer`,
    with a lifetime or without, bare or as the first argument of `Opt`,
    `OptArg`, `Option` or `Either` (`buf: ArrayBuffer<'js>`,
    `let b: ArrayBuffer = o.get("k")?`, `opt: OptArg<ArrayBuffer<'js>>`),
    and `get::<K, ArrayBuffer>` or `get::<K, Option<ArrayBuffer>>` with
    any key type.

  The same check without the script (it also lists comment lines, which
  are no finding):

  ```
  git grep -nP '\b(as_array_buffer|is_array_buffer|ref_array_buffer)\b|\bArrayBuffer\s*::\s*(<[^>]*>\s*::\s*)?(from_value|from_object|from_js)\b|<\s*(rquickjs::)?ArrayBuffer(<[^>]*>)?\s+as\s+(rquickjs::)?FromJs\b|\.as_slice::<|(?<!:):\s*((Opt|OptArg|Option|Either)\s*<\s*)?(rquickjs::)?ArrayBuffer\b(?!\s*::)|\bget::<[^,>]+,\s*(Option\s*<\s*)?(rquickjs::)?ArrayBuffer\b' -- '*.rs' ':!flux/src/plugins/marshal.rs'
  ```

  Not reported: an import (`use rquickjs::{ArrayBuffer, ..}`), a path
  (`ArrayBuffer::new`), a return type (`-> Result<ArrayBuffer<'js>>`), a
  `Persistent<ArrayBuffer>` and a reference to one (`&mut
  Option<ArrayBuffer>`). Reported although no conversion: a struct field
  typed `ArrayBuffer`; hold it as a `Persistent` instead.
- The reviewer reads the diff of `flux/` and `lattice/` for what a grep
  cannot tell apart: `as_raw`, `as_bytes` and a bare `as_slice` called on
  an `ArrayBuffer` or a `TypedArray` (the names are shared with
  `Ctx::as_raw`, `str::as_bytes`, `Vec::as_slice`), an `ArrayBuffer` in a
  later position of a generic list (`Either<String, ArrayBuffer>`), a type
  alias for one, and a binding whose type is inferred.

## 2d and 3d speak one language

Rule: `packages/2d/CLAUDE.md`, `packages/3d/CLAUDE.md`. A concept both
packages have carries one name, one shape and one meaning on both sides,
and behavior that is not about the dimension lives in core. Each package
lands features on its own, so the two drift apart between passes
(`okf/done/2d-3d-vocabulary-drift.md`,
`okf/done/2d-3d-record-layers-one-model.md`).

Scope: `packages/2d`, `packages/3d`, and the core modules they share
(`@solidrt/core` residency, camera-control, input, the shot blend).

How to check:

1. One concept, one name. Pair the root exports of
   `packages/2d/src/index.ts` and `packages/3d/src/index.ts` by role:
   handles, events, options, verbs, constants, components. Flag a pair
   that differs by more than the dimension marker (`Camera2d` against
   `OrbitCamera` is fine, `RayHit` against `Hit` was not). Reading state
   follows one convention: clock state is a method, a description is a
   field.
2. Same verb, same shape. A verb both packages export takes and returns
   the same shape: argument names, single-or-list, option bags, the
   handle type it accepts.
3. Same component, same props. Compare the Props types of the
   components with a counterpart: `Scene`/`SpriteLayer`/`TileLayer` and
   `View3d`/`View2d` (size, fill, `output`, `oversample`, `maxPixels`),
   `Group`, `Shot`/`Shots`, `Region`/`RegionGrid`, and the node props
   (`visible`, `renderOrder`, `timeScale`, transitions, pointer
   handlers). A prop with the same name means the same thing and takes
   the same unit.
4. Complete exports. Every type a public function or component takes or
   returns is exported from the package root, `components/index.ts`
   included. Core functions the docs tell an app to call are re-exported
   by both packages or by neither.
5. Dimension-free code goes to core. For each file name present in both
   `src/` trees, count the lines the two copies share. A high share asks
   the CLAUDE.md question: is this behavior about the dimension? If not,
   it is a finding to move it down. Materials and GLSL are about the
   dimension and stay. "Core" is two layers, and a piece goes to the
   lowest one that owns it:
   - The Rust spatial core (`alloy/src/spatial/`): per-node or
     per-frame work over arena state that needs no JS. Reusable by any
     extension built on the arena, and by any engine.
   - `@solidrt/core` TS: generic orchestration that must call app JS
     (async loads, generator builds) or Solid lifecycle. It takes
     package things as plain values or type parameters (a `NodeId`, a
     handle type `R`), never as an interface the package implements.
   - The package: anything that touches its own representation (its JS
     mirrors of arena nodes, its GPU resources, its byte measure).
   The smell: a move into core that needs a callback bag describing the
   package's object model belongs lower or is not generic. Hooks that
   say WHEN (events) are fine; operations that say HOW are the smell.
   Ask also whether a third-party 2d or 3d extension could use the
   piece unchanged; if only our two packages can, it is shared package
   code, not core.
6. Tests mirror. A behavior both packages have is tested on both sides
   under the same file name (`records`, `native-motion`, `fill-knobs`,
   `time-scale`, ...). List `tests/` on both sides and flag a test whose
   concept exists on the other side without one.
7. Cross-references resolve. Every "@solidrt/3d's X" in the 2d docs
   (`AGENTS.md`, `agents/*.md`, `README.md`) names a live 3d export or
   doc section, and the reverse:
   `grep -n "@solidrt/3d" packages/2d/AGENTS.md packages/2d/agents/*.md`.

Not a finding (settled; the reason is the model, not history):

- Creation grammar and removal. A slot-bound thing is added into its
  owner and can only be destroyed: 2d `addSprite`/`addGroup`/`addText`,
  3d `addInstance`. A free-standing node is created, then added, and can
  be detached: 3d `createMesh` + `add`, `remove`. A sprite cannot exist
  outside its layer, so 2d has no detach; a sprite that should come back
  is hidden.
- One bag for a sprite, one setter per aspect for a mesh. Both pose
  writes are bags (`setSprite`, `setTransform`). A mesh's other aspects
  cost differently (a material swaps the pipeline; layers and shadows
  have their own passes), so each has its own setter; a sprite's aspects
  are all cheap record writes.
- Shared names. Same concept, same name, even though the two roots then
  export the same identifiers (`Sprite`, `Group`, `worldPosition`,
  `records`, `createShots`, ...); an app importing both aliases one. The
  finding is the reverse: a shared name with two meanings.
- `pick` returns `Sprite[]` in 2d and `Hit[]` in 3d. A 2d pick is a point
  in a rect, so a distance or a normal would be invented; a 3d pick is a
  camera ray. 2d `raycast` returns `Hit[]` like 3d's.
- The mixer's `clips` is a field. It describes the model; clock state
  (`playing()`, `frame()`) is a method on both sides.
- A 3d `blend` implies `transparent` and the back-to-front sort; a 2d
  layer has no depth and draws in record order.
- 2d camera drivers take one target or a list (`createCamera2d`,
  `createShots`), 3d's one. A 2d scene is several layers, each with its
  own view, sharing one camera; a 3d scene is one draw.

## The release toolchain is pinned and supported

Rule: CLAUDE.md "Release toolchain". Everything a release is built with is
pinned to an exact version, and every version is actively supported by its
upstream, with more than three months of support left.

Scope: `.github/` (workflows, actions, scripts, toolchains),
`rust-toolchain.toml`, `.bun-version`, `lattice/android/` (Gradle wrapper,
the Android Gradle plugin, `ndkVersion`), the Makefiles' downloaded tools
(`ELECTRON_VERSION`), `.gitmodules`, `Cargo.toml`, `bun.lock`.

How to check:

- Every row of `.github/TOOLCHAIN.md` against its source today: the latest
  supported version and the end of support. A row out of date is a finding,
  and so is a pin the file does not list.
- `git grep -nE "runs-on:|-version|@v?[0-9]|latest|stable"` over `.github/`:
  every hit is a SHA, an exact version or a named image. A floating label,
  range or major-only version is a finding.
- Every tool a build step downloads or installs (curl, `cargo install`,
  `pacman`, `sdkmanager`) names an exact version or is recorded in
  `.github/toolchains/`. The apt packages are the exception: their versions
  are listed in the release job summary, not checked.
- The last release run's toolchain manifests matched without a change nobody
  looked at: each change to `.github/toolchains/` came in its own commit.
