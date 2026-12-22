---
title: One build-output root with per-flow subdirs
description: Landed 2026-08-21: dist/ is the build root with one subdir per flow (render/, pack/, bundle/), render stages isolates and assets so isolate() works headless, and single-file deliverables land in the dist/ root. Revised 2026-10-18 - dist/ holds deliverables only, render and test staging moved to .solidrt-data/, render frames to a new renders/<app>-<time>/ per run. Asset pre-processing on top of the staged dirs is an ideas.md line.
created: 2026-08-21
completed: 2026-08-21
---

# One build-output root with per-flow subdirs

## Symptom

`sol render` does not support isolates. The bundler builds one bundle per
"use isolate" module, but only the dev-server path writes them to disk
(`.solidrt-data/isolates/`); render writes just the main bundle and passes the
project root as `--assets`, so the runtime's `isolates/<id>.js` lookup finds
nothing and `isolate(id)` rejects with "no such isolate module in this app".

Underneath it: build outputs are scattered. Render drops `<entry>.sol.js`
next to the source, `pack --folder` dumps runner + manifest + assets straight
into `dist/` root, the single-file exe lands next to the source, and dev
isolate bundles live in `.solidrt-data/`. There is no place a flow can stage a
complete app-shaped directory.

## Decision

(Revised 2026-10-18, below: `dist/` keeps only what ships.)

`dist/` is the build root, in the spirit of Cargo's `target/`: one gitignored
directory (already in the scaffold gitignore and the bundler's SKIP_DIRS),
one subdir per flow, and each flow owns - and may wipe - only its own subdir:

```
dist/
  render/    staged run dir: <name>.sol.js + isolates/<id>.js + assets/
  pack/      the canonical pack folder (current --folder output, moved down)
  <format>/  future pack formats, one subdir each (e.g. steam/)
```

- **render** builds into `dist/render/` and passes that dir as `--assets`.
  This is the same shape as an installed version dir (`assets/` plus
  `isolates/` under one root, what `AssetsBase::Dir` expects), so no runtime
  or forge changes - and it fixes both the isolate gap and the source-adjacent
  `.sol.js` wart. Assets are copied in (reuse `collectAssets`, as pack does);
  the subdir is wiped first so removed isolates and deleted assets cannot go
  stale.
- **pack --folder** defaults to `dist/pack/` instead of `dist/`. Pack will
  grow more formats (a Steam depot layout, for instance); the root must not
  be any single format's output or the first new format collides.
- **Single-file deliverables** (the packed executable, `.solapp`, `.apk`,
  and `--flux` exes) also default into `dist/`, as root-level files named
  by the appId's last segment (revised 2026-09-02 from "next to the
  source": deliverables in `src/` polluted the tree). Files in the root do
  not collide with the per-flow subdirs; `--output` overrides.
- **dev stays in `.solidrt-data/`** for now. Its isolate bundles are dev-server
  serving state tied to a running server, closer to runtime data than build
  output. Revisit when asset pre-processing exists (below).

## Revised 2026-10-18: what ships, what the tool keeps, what the user keeps

In a JavaScript project `dist/` reads as "what you distribute", and the
`target/` reading had put two other kinds of output in it: render's staged
run dir and the test stage, and the frames and failure snapshots people
open. Generated files now split by who wants them:

| Kind | Where | Lifetime |
|---|---|---|
| Shipped: the packed exe, `.solapp`, `.apk`, `pack/`, `bundle/` | `dist/` | rebuilt by each pack or bundle |
| Automated, volatile: render's staged run dir; an app test's stage, data sandbox and failure snapshots | `.solidrt-data/render/`, `.solidrt-data/test/`, beside the dev server's own state | wiped by the flow that owns it |
| User-initiated, kept: render frames, and the images of a `sol snapshot` when one exists | `renders/`, `snapshots/` in the build root | never wiped or written over by a tool |

- Render writes each run to a new `renders/<app>-<YYYY-MM-DD-HHMMSS>/` (the
  appId's last segment, local time; a rerun in the same second gets `-N`)
  and prints its path. It used to write into the cwd, where a shorter rerun
  left the longer run's tail frames behind. `-o <dir>` must be missing or
  empty and outside the staging dir; the path-prefix form is gone from the
  CLI (the runtime's `--out` keeps it). This closes the staging-wipe half of
  [render-data-and-output-safety](../backlog/render-data-and-output-safety.md).
- A snapshot command follows the same rule: one new
  `snapshots/<app>-<time>.png` per call.
- The scaffold's gitignore covers `dist/` and `.solidrt-data/` and leaves
  `renders/` and `snapshots/` out: whether kept output is committed is the
  app author's call. The bundler's walk skips them like `dist/`.

## Why this shape also carries asset pre-processing

Built since as the asset stage
([asset-build-stage](../plans/asset-build-stage.md)): one cache per
project (`.solidrt-data/assets/`) that every flow and the dev server's
`/assets/` route read, rather than a manifest per staged directory. What
follows is the sketch it started from.

Once flows read assets from a staged `dist/<flow>/assets/` instead of the raw
project tree, the copy step is a pipeline stage: image minimization, SVG
minification, atlasing slot in there and the runtime never knows - the
contract stays "a dir containing assets/". Consequences, deferred but known:

- Incrementality becomes mandatory at that point (plain copy can be dumb,
  re-encoding cannot): a hash/mtime manifest per subdir deciding what to
  reprocess. The wipe-own-subdir rule is what invalidates it.
- One shared "build assets into <dir>" step used by every flow, deterministic,
  parameterized by profile if formats ever diverge.
- Dev is the odd one out (it resolves assets live from the project root).
  When a transform actually exists, dev either processes on the fly in the
  dev server's asset route or folds into the same staging with a watcher.
  Until then it stays a raw mount.

## State

Landed 2026-08-21: `sol render` stages `dist/render/` (bundle + isolates/ +
copied assets) and passes it as `--assets`; verified by
probes/isolate-render-probe.tsx (frame and log show the isolate reply).
`pack --folder` defaults to `dist/pack/`. Render no longer writes `.sol.js`
next to sources.

Also landed 2026-08-21: `sol bundle` no longer drops isolate bundles, and is
a directory flow like the others. Output goes to `dist/bundle/` (or
`--output <dir>`, refused when the dir is non-empty and not a previous
bundle output - the writePackFolder rule): the bundle plus `isolates/<id>.js`
(`.bin` with --compile). The `.js` and `.bin` forms share the isolates/ dir,
so a rebuild clears only the form it rewrites. Prebuilt `.sol.js` loads
(server startup, repl `load`) read the sibling isolates/ dir back and
republish through the dev flow; `--stdout` warns that it carries only the
main bundle.

`sol bundle --flux` carries isolate modules too. Standalone flux resolves by
location, not directive - the contract moved from `<entry dir>/<id>.js` to
`<entry dir>/isolates/<id>.js` (flux.rs resolver; flux/examples/isolates/) -
so bundling preserves the shape: everything under the entry's isolates/ dir
is built bare and lands as isolates/<id>.js next to the bundle, and a
bundled flux script runs from dist/bundle/ unchanged. A worker may be .ts
when bundling (built to .js), unlike running from source.

Bugs fixed en route: `isSource` matched any `.js` so the server re-bundled a
prebuilt `.sol.js` as source (prebuilt branch was dead code).

The flux bytecode/pack gaps are closed (okf/done/flux-packed-isolates.md):
the flux resolver reads .bin first, `--flux --compile` emits isolate
bytecode, and packed flux exes carry and resolve isolates via the shared
section trailer. Known gap left: repl `load x.fluxbc` pushes bytecode
without a manifest, so isolates cannot travel on that path.

The asset pre-processing pipeline above (with its incrementality manifest)
and folding dev into the same staging both wait on an actual transform to
exist; they are an ideas.md line.
