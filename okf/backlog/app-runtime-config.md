---
title: App-level runtime configuration
description: Planned - two start-only project keys beside the planned `validation`, `solidrt.logLevel` (the system log's level) and `solidrt.fetchCacheBytes` (the fetch disk cache cap), carried by the manifest and read back as `Flux.logLevel` and `Flux.fetchCacheBytes`; the JS stack size and the word cache stay private, and the engine threads' native stacks are fixed to hold the JS limit.
created: 2026-08-17
---

# App-level runtime configuration

## Problem

Every runtime tunable is a `const` in some crate. An app author cannot
change any of them:

- `JS_STACK_SIZE` (lattice/src/lib.rs) is no longer a tunable: since
  step 1 it is flux's `MAX_JS_STACK_SIZE` (16 MiB, the largest limit
  rquickjs passes to QuickJS), held below the UI thread's native stack by
  `NATIVE_STACK_HEADROOM`. It stays private (see the decision below).
- The word cache, since 2026-11 a byte budget (`PROTECTED_BYTES` 4 MiB +
  `PROBATION_BYTES` 12 MiB, alloy/src/rendertree/text/words.rs), no longer
  an entry count.
- `FETCH_CACHE_MAX_BYTES = 256 MiB` (flux/src/standards_plugins/fetch.rs),
  doc comment: "placeholder cap until a real default is decided".
- Log level exists only as the `SOLIDRT_LOG` env var
  (alloy/src/logging.rs `install_logger`); a packed app cannot ship one.

The app-author config surface is the `solidrt` key of the project's
`package.json`, read once by `loadProject`
(packages/cli/src/lib/project.ts) and carried to the runtime by the
version manifest (lattice/src/manifest.rs) for dev pushes and packs.
Note: `solidrt.runtime` is TAKEN since custom runtimes landed (the path to
the project's own runtime binaries), so the block this item first proposed
cannot have that name.

## Plan (2026-12-09)

### Decision

Two new **flat, start-only keys** in the `solidrt` object, beside the
planned `validation` ([[dev-prod-validation-policy]]) and the existing
`windowSize`: `logLevel` and `fetchCacheBytes`. The manifest carries them
as top-level fields; lattice applies them when the app is activated (a dev
push's reload, a packed boot, a background run); each engine reports the
value in force on `Flux`. No group object: the name `runtime` is taken,
two keys do not need one, and `validation`/`windowSize` are already flat
start-only settings of the same kind.

The JS stack size and the word cache are **not** keys. Both are internal
ceilings (the API rule keeps those private). The stack size also cannot be
set safely by an app: the JS limit must sit below the native stack of the
thread the engine runs on, which the app cannot see. Reading the code for
this showed that it is broken today (see step 1).

### Config, policy or private

The rule this item adds, to keep it apart from
[[runtime-policy-registry]]:

- **Config** (this item): a value that must hold before the app's first
  line runs and be the same in every engine of the app (the window's,
  isolates, the background entry), with no device fact to follow. The
  build knows it. It is a package.json key and a manifest field. It is
  read as a plain frozen value on `Flux`. It never changes while the app
  runs.
- **Runtime policy** ([[runtime-policy-registry]]): a choice the runtime
  makes from a device fact or a constant that the app may make or change
  while it runs (a phase, a stylus). A reactive reader with `source`, a
  setter where `null` hands it back.
- **Private**: an internal ceiling no app reasons about.

| tunable | kind | why |
|---|---|---|
| `validation` | config ([[dev-prod-validation-policy]]) | holds from the first line in every engine; the build defaults it |
| `logLevel` | config | top-level logs, isolates and the background entry need it from their first line; an app that wants a live toggle filters its own console in JS |
| `fetchCacheBytes` | config | every engine opens its own `Cache` over the one per-app folder (isolates copy `cache_dir` through `from_config`), so a setter in one engine could not reach the others; it must hold before the first fetch |
| `windowSize` | config (exists) | the window's size before it opens |
| JS stack size | private | bounded by native thread reservations; see step 1 |
| word cache | private | an internal cache ceiling, the API rule's own example |
| layout caches (`MEASURE_ENTRIES`, `MAX_CACHED_WIDTHS`) | private | as the word cache |
| frame pacing, cadence hold, snapshot raster budget, touch tuning, text rendering | policy | [[runtime-policy-registry]] |
| MSAA, swap interval | neither | the go client's window outlives its apps; swap pacing is the frame pacing policy |
| JS memory limit | config, later | not set today (rquickjs defaults); it joins as a flat key when an app needs it |
| Garbage collection | not config | a runtime policy, `setGarbageCollection` of @solidrt/core |
| 2d/3d instance capacity and growth, 3d `MAX_LIGHTS` | library options | per-object create options (`createSpriteLayer({ capacity })`), not runtime config; their own items when asked |

### API (additive)

package.json:

```json
{
  "solidrt": {
    "logLevel": "warn",
    "fetchCacheBytes": 67108864
  }
}
```

- **`logLevel`**: `"debug" | "info" | "warn" | "error" | "off"`, default
  `"info"` (today's level). It is the lowest level written to the system
  log (the terminal, logcat, a packed app's stderr), for the app's console
  and the runtime's own lines alike: one level for the process, as
  `SOLIDRT_LOG` sets today. `console.log` and `console.info` are
  `"info"`. A connected dev server still receives every console line
  whatever the level (the go dev logger forwards before the level filter,
  as now). `SOLIDRT_LOG` wins over the key when set (a developer's
  measurement override beats the app's default, the policy registry's
  env layer); its `"trace"` reads back as `"debug"`.
- **`fetchCacheBytes`**: a whole number of bytes, 0 or more, default
  256 MiB (`DEFAULT_FETCH_CACHE_BYTES`, now the documented default, not a
  placeholder). The cap of the disk store behind `fetch`'s
  `cache: "force-cache"`/`"reload"`; a single entry may use a quarter of
  it, as now. `0` opens no store: every request goes to the network and
  nothing is written. The cap is enforced on each write, so a lowered cap
  trims the store at the next cached response.
- **Observables**, frozen on `Flux` like `Flux.capabilities` and the
  planned `Flux.validation`, the same in every engine of the app:
  - `Flux.logLevel: "debug" | "info" | "warn" | "error" | "off"`: the
    level in force (the env var's when set). A standalone `flux` engine,
    which filters nothing, reports `"debug"`.
  - `Flux.fetchCacheBytes: number`: the cap in force; `0` when the engine
    has no store (the key is 0, or the host gave no cache folder, as in
    standalone `flux` without `cache_dir`).
- **Validation**: `loadProject` fails the command on a bad value with a
  sentence-case message naming the key (`"solidrt": "logLevel" must be one
  of "debug", "info", "warn", "error", "off"`; `"solidrt":
  "fetchCacheBytes" must be a whole number of bytes, 0 or more`). This is a
  build tool input with no defined ignore, so it throws in every mode. The
  runtime trusts the manifest: an absent or unknown value means the
  default, so a manifest from an older CLI loads.
- `sol run` honours both keys, as for `validation`: one key means one
  thing everywhere.

Breaking: none. No behaviour changes for an app that sets neither key.

### Steps

1. **Done (2026-12-09): the JS stack, fixed and kept private.** Isolate
   threads and the `sol-bg` threads ran on Rust's default 2 MiB native
   stack while their engines got lattice's 64 MiB limit. Worse, rquickjs
   0.15 (`RawRuntime::set_max_stack_size`, its `MAX_SANE`) maps any limit
   above 16 MiB to 0, which turns QuickJS's check off: 64 MiB meant no
   check at all, and deep recursion anywhere ran into the native guard
   page and aborted the process. What landed: flux caps the limit at
   `MAX_JS_STACK_SIZE` (16 MiB; `.stack_size()` panics above it or at 0),
   adds `NATIVE_STACK_HEADROOM` (8 MiB) and `engine_thread(name, limit)`,
   which reserves `limit + headroom`; the isolate threads, both `sol-bg`
   spawns and the `flux`/`fluxrt` binaries (moved off the main thread
   onto an engine thread) use it. alloy exports `UI_THREAD_STACK_SIZE`,
   and lattice's `JS_STACK_SIZE` is the cap, held below that reservation
   by the headroom. A flux test (`flux/tests/isolate.rs`) has an isolate
   that recurses without end reject with `RangeError`.
2. **flux.** `EngineConfig` gains `log_level: log::LevelFilter` (default
   `Trace`: filters nothing, reported as `"debug"`) and
   `fetch_cache_bytes: u64` (default `DEFAULT_FETCH_CACHE_BYTES`), with
   builder methods `.log_level(..)` and `.fetch_cache_bytes(..)`, both
   copied by `from_config` (flux/src/engine.rs). `init_fetch` reads the
   cap and opens no `Cache` at 0 (fetch.rs). `Flux.logLevel` and
   `Flux.fetchCacheBytes` are set beside `Flux.version`
   (flux/src/plugins/mod.rs). flux only reports the level: the filter is
   the host's log sink. Types in packages/flux-types/index.d.ts; the
   `cache` doc in packages/flux-types/standards/fetch.d.ts names the cap
   and the key.
3. **lattice.** Manifest fields `logLevel` and `fetchCacheBytes`
   (lattice/src/manifest.rs, serde `default`), read through one
   `Manifest::engine_settings() -> EngineSettings`. `EngineSettings` is
   the one struct carried from the manifest to the engine builders,
   wherever `excluded_capabilities` is carried (payload.rs, entry.rs,
   `start` in lib.rs, `WindowlessArgs`, wake.rs, and per app in the go
   client through `go::store::app_engine_settings` beside
   `app_excluded_capabilities`). The validation plan's `validation` is
   its third field: whichever of the two items lands first creates the
   struct. `EngineSettings::apply(builder)` is the one application site,
   called by the window's engine build (lib.rs, beside
   `.stack_size(JS_STACK_SIZE)`) and windowless_host.rs. It resolves the
   level (env, else the manifest, else `Info`), calls
   `log::set_max_level`, and sets both builder fields. The env read moves
   out of `install_logger` into `alloy::logging::env_level()` so lattice
   and the logger share one parse. Each activation sets the level again,
   so a go client that switches apps never keeps the last app's level.
4. **CLI.** `ProjectConfig.logLevel` and `fetchCacheBytes`, `PROJECT_KEYS`,
   the checks in `parseProjectConfig`, and the header comment's key list
   (packages/cli/src/lib/project.ts). `manifestSettings(projectDir)`
   (written only when set) is spread right after `manifestUses` by
   `buildManifest` and by packages/cli/src/pack/layout.ts. The scaffold's
   package.json (packages/cli/src/init/scaffold/package.json) ships both
   keys as visible nulls.
5. **Docs.** packages/cli/src/pack/docs.md, beside `uses` and
   `validation`: the two keys, their defaults, the env override and the
   dev-server note. docs/runtime/index.md: a short STE paragraph where the
   project keys are described. packages/core/AGENTS.md: one line under
   errors/logs ("`console.debug` is not in the system log unless
   `solidrt.logLevel` is `"debug"`; the dev server gets it anyway").

### Tests

- CLI: new packages/cli/tests/project-runtime-config.test.ts (modelled on
  project-uses.test.ts): each bad value fails with its message; null is
  unset; both manifest writers carry the set keys and write nothing for
  absent ones.
- lattice (lattice/src/tests/manifest.rs): values, absent and an unknown
  `logLevel` parse to the settings and defaults. The level resolution
  (env, manifest, default) is a pure function, tested directly.
- flux (flux/src/tests/): `Flux.logLevel` and `Flux.fetchCacheBytes` read
  the builder's values and the defaults; an isolate built `from_config`
  reports the same; with `fetch_cache_bytes(0)` a `force-cache` request
  goes to the network and writes no file.
- The step 1 recursion test.

### Size

Small: about a day. Some 80 lines of Rust (half of it plumbing shared with
the validation item), 20 for the stack fix, 40 of TS, the tests and docs.

### Rejected

- **A `solidrt.runtime` group** (the original shape): the name is taken by
  the custom runtime path. Another group name (`engine`, `tuning`) for two
  keys would also move `validation` into it or leave the kind split in
  two places; the flat keys follow `windowSize` and `validation`.
- **`jsStackSize` as a key**: raising it above the thread's native stack
  crashes the process. Node's `--stack-size` is the known example: it is
  documented to segfault when it exceeds the real stack. Lowering it buys
  nothing (the reservation is address space, committed only as used). The
  runtime must size the native stacks and the limit together (step 1).
- **`wordCacheSize`**: an internal ceiling; the API rule keeps those
  private, and the budget is now bytes tuned on measurement.
- **Log level as a runtime policy** (`setLogLevel`): it would race the top
  level and miss isolates and the background entry, as the validation
  plan found for `setValidation`. A live toggle of the app's own lines is
  a console wrapper in JS (Unity's `filterLogType` and Android's
  `Log.isLoggable` are app-side filters of the same kind).
- **The fetch cap as a create option per call or a policy**: the store is
  per app on disk, shared by every engine; a per-engine setter would give
  isolates a different cap over the same files. OkHttp's
  `Cache(dir, maxSize)` and iOS's `URLCache(diskCapacity:)` also set it
  once, at construction.
- **Filtering in flux's console** (all sinks, the dev stream included):
  it would hide `console.debug` from `sol run` and the MCP log tools by
  default, a regression in dev for no gain in a pack.
- **Env-var mirrors and a separate config file**: the env layer stays
  the developer's (`SOLIDRT_LOG` only); package.json is the one app
  config file.

### Open questions for the maintainer

1. The JS stack size leaves the app surface (no key; step 1 fixes the
   isolate and background thread stacks instead). This drops what the
   item first named as its "done" case. Recommended.
2. Flat keys rather than a group, since `solidrt.runtime` is taken.
   Recommended; the alternative is an `engine` group that also takes
   `validation`.

## Compile-time limits (added 2026-12-21)

The maintainer's decision (2026-12-21, from the web-standards wave): the
runtime's limits on outside input are configurable at compile time, the
knob GUARDRAILS asks for beside each named default. Not start-only keys
and not per-call options: a build that needs other limits sets them, and
every engine of that build has them. Not decided yet: the mechanism
(the custom runtime's crate, as the module features are chosen
([[module-feature-flags]]), a build-time environment value read by a
build script, or a config file of the project read by `sol pack` and the
runtime build), and how a running engine reports the values in force.

The limits to cover, as the wave left them (each a named constant today):

| limit | default | where |
|---|---|---|
| whole-body read cap (`maxBytes` default) | 64 MiB | `forge::stream::BODY_READ_MAX_BYTES` |
| form parts (`maxParts` default) | 1000 | `forge::multipart::FORM_DATA_MAX_PARTS` |
| multipart part header, boundary length | 16 KiB, 70 | `forge::multipart::PART_HEADER_MAX_BYTES`, `BOUNDARY_MAX_LEN` |
| in-memory copy of a self-overlapping or document blob | 64 MiB | `forge::fs::BLOB_COPY_MEMORY_MAX_BYTES` |
| redirects followed | 20 | `forge::fetch::REDIRECT_MAX` |
| concurrent fetches per host | 6 | flux `engine.rs` `FETCHES_PER_HOST` |
| WebSocket message (incoming, and a Blob sent) | 64 MiB | `forge::websocket::MESSAGE_MAX_BYTES` |
| WebSocket send queue | 256 MiB | `forge::websocket::SEND_BUFFER_MAX_BYTES` |
| WebSocket connect and handshake | 10 s | `forge::websocket::CONNECT_TIMEOUT` |
| WebSocket wait for the peer's close | 10 s | `forge::websocket::CLOSE_ANSWER_GRACE` |
| WebSocket close flush stall, server stop flush | 3 s, 3 s | `forge::websocket::CLOSE_GRACE`, `STOP_FLUSH_MAX` |
| WebSocket failure close frame | 1 s | `forge::websocket::FAIL_CLOSE_TIMEOUT` |
| isolate error name, message, stack | 256 B, 64 KiB, 64 KiB | flux `forge_plugins/isolate.rs` |

The per-call options that exist stay (`maxBytes` and `maxParts` on the
body readers, `backpressureLimit`); a compile-time value changes their
default. The socket's limits get no per-call option (the maintainer's
decision): the earlier proposal `maxMessageBytes`, `maxBufferedBytes`,
`timeoutMs` and `closeTimeoutMs` on `WebSocketOptions` is rejected.

## Neighbours

[shared-config-constants](../done/shared-config-constants.md) collects the
cross-crate NAMES and identities (cache file names, the client identity)
that need one code-level home, not an app surface; the fetch cache cap
leaves that list once this lands. [fetch-cache-out-of-forge](fetch-cache-out-of-forge.md)
moves the store; the cap moves with it.

## Done looks like

An app sets `solidrt.logLevel: "warn"` and `fetchCacheBytes: 0` in
package.json; `sol run` and `sol pack` both apply them, `Flux.logLevel`
and `Flux.fetchCacheBytes` read them back in the window, an isolate and
the background entry, and `SOLIDRT_LOG=debug` overrides the level. A bad
value fails the command with a sentence-case message naming the key. An
isolate that recurses without end throws `RangeError` (step 1, done).
