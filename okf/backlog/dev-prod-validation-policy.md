---
title: Dev/prod signal for validation
description: Planned - a per-app validation policy ("throw" or "warn") carried in the manifest (release packs default to warn), read as Flux.validation, applied by one helper in flux and one in core to the inputs that have a defined ignore; contract errors keep throwing everywhere.
created: 2026-07-17
---

# Dev/prod signal for validation

Decided convention (2026-07-17): API input validation in solidrt follows
**throw in dev, ignore-with-warning in prod**. A developer should hit a hard
error the moment they pass a wrong option; a shipped app should not crash on
the same mistake, it should log and keep going.

What is missing is the runtime signal: nothing in flux/lattice knows whether
it is running in dev or prod, so validation sites simply throw - the dev
half of the policy. Production packaging now exists (`sol pack`: exe,
folder, .solapp, APK), so the signal has a carrier; see the Plan below.
The original scope:

- introducing the runtime dev/prod bit (probably alongside the app
  manifest / data-root resolution - a pinned production app is prod, a
  dev-server-connected or plain-script run is dev);
- a shared helper the validation sites call (throw vs warn on the signal),
  so the policy is one implementation, not a per-site convention;
- sweeping existing throw sites onto the helper.

First known site: the fetch `cache` option (unknown string values), see
`../plans/fetch-cache.md`.

Update 2026-08-06: the gui property decoders now follow the dev half of the
convention end to end. All ~70 value-decode panic sites in
flux/src/alloy_plugins/properties/ became `Err` through apply_jsx's existing
channel (a bad JSX value throws a catchable JS Error instead of aborting the
process), and `parseColor` in core throws on invalid color strings instead
of silently packing opaque black. Relevant for the future sweep: every
property-decode failure now exits through ONE throw site
(flux/src/alloy_plugins/tree.rs setProperty, `Exception::throw_message`), and
core's renderer (setTreeProperty) already splits name-level rejections
(warn-and-continue, matched on the "Unknown property"/"Detached-only"
prefixes) from value errors (rethrow) - so when the runtime signal lands,
the throw-vs-warn switch for this whole class is those two sites, not 70.

Update 2026-07-25: core's `process.env.NODE_ENV` read (renderer leak
sentinel) migrated to `import.meta.env.DEV`, a bundle-time constant the
sol bundler defines - deliberately NOT this runtime signal, because that
site wants dead-code elimination and a runtime value can never fold. The
two stay separate concerns: `import.meta.env.DEV` = bundle flavor
(compile-time, foldable), this item = deployment context (runtime,
behavioral). A candidate shape noted for when this lands: flux can derive
the bit natively from boot mode (source eval = dev, compiled bytecode =
prod), builder override for embedders; exposure via `flux:process` `env`.
See okf/plans/examples-rescope.md ("Small fix folded in").

## Plan (2026-12-09)

### Decision

The signal is a **per-app validation policy**, `"throw"` or `"warn"`, set
by the build and carried in the app's manifest, as Unity's "development
build" and Godot's debug/release export templates do. It is not derived
from how the runtime booted. `sol pack` without `--dev` writes `"warn"`.
Everything else (dev pushes, source paths, `sol test`, `sol render`,
standalone `flux`, fluxrt packs, old manifests) runs `"throw"`, which is
today's behaviour. flux owns the policy as an engine setting, so isolates
and the background entry inherit it. JS reads it as `Flux.validation`.

The policy covers **inputs with a defined ignore**: a property value that
is not applied (the node keeps its last value, as CSS drops an invalid
declaration), an option left at its default (fetch `cache`), or a setter
that keeps the current setting. **Contract errors throw in both modes.**
These are calls that cannot do their job without the input: a factory that
cannot build its object, a required argument of the wrong type, an unknown
name in a query (`Flux.availability("x")`, a web-style `TypeError`), or
`exit(300)`. Ignoring these would return a fake value, and the failure
would show later and in a less clear place. Prior art draws the same line.
React strips dev warnings but keeps invariants. Flutter strips `assert`
but keeps thrown errors. Godot's `ERR_FAIL_*` logs and returns in release
only because each macro names its return value: no fallback, no ignore.
So the sweep is the few classes below, not the ~250 flux and ~800 package
throw sites.

Name-level property rejections ("Unknown property", "Detached-only") stay
warn-and-continue in both modes, as core's `setTreeProperty` does today.
They come from version skew between a bundle and a runtime, which is a
deployment fact, not a typo. TypeScript already catches the typo.

### API

Breaking: none. Additive: `Flux.validation`, the `solidrt.validation`
project key and the manifest field. Behaviour change: a release pack now
ignores (with a warning) the swept inputs it used to throw on. This is the
already-agreed convention. The swept sites' docs say so.

- **Observable**: `Flux.validation: "throw" | "warn"`. It is frozen with
  `Flux` and is the same in every engine of the app (the window, isolates,
  the background entry). Each input the runtime ignored is one warning in
  the log, once per site key per engine:
  `Ignored invalid input (<key>): <message>`.
- **Knob**: the `solidrt.validation` key in package.json, `"throw"` or
  `"warn"`. The CLI checks it in `loadProject`. Both manifest writers copy
  it into the manifest as `"validation"`, the same way they handle `uses`,
  so `sol run` with `"warn"` previews release behaviour. With no key, the
  pack manifest gets `"warn"` unless `--dev` was given, and the dev
  manifest gets nothing. An absent or unknown field means `"throw"`.
- **flux (Rust)**: `pub enum Validation { Throw, Warn }` (default
  `Throw`), a field of `EngineConfig` (copied by `from_config`, so an
  isolate child inherits it), and `FluxEngineBuilder::validation(v)` for
  embedders. The helper, in `flux/src/plugins/js_error.rs`:

  ```rust
  /// An API input with a defined ignore. Throw: the JS error, as the site
  /// threw before. Warn: logs `message` once per `key` in this engine
  /// (through the engine's logger) and returns `fallback`. `key` names
  /// the site, never the value ("fetch.cache", "<view>.opacity").
  pub fn invalid<T>(ctx: &Ctx<'_>, key: &str, message: &str, fallback: T) -> rquickjs::Result<T>
  ```

  The once-per-key set is engine userdata (`WarnedInputs`). Keys are site
  names, so the set needs no ceiling.
- **core (TS)**: `invalid<T>(key: string, message: string, fallback: T): T`
  in `packages/core/src/warn.ts`, beside `warnOnce`. It reads
  `Flux.validation`, throws `new Error(message)` or warns once per key
  with the call-site stack and returns `fallback`. It is exported from
  `@solidrt/core/internal` (2d, 3d, router and components use it), and it
  is not app API: the freeze does not cover its signature.
- **fluxrt** stays `"throw"`. A flux pack is a command-line program that
  already exits nonzero on any uncaught error, so a loud failure is right
  there. An embedder can change it with `.validation()`.

### Sweep (first and complete set)

1. **Render-tree property values**, the one site from the 2026-08-06
   update: `set_property` in `flux/src/alloy_plugins/tree.rs` routes a
   `try_edit` error. A name-level rejection throws as now (core warns). A
   value rejection goes through `invalid(ctx, "<kind>.<prop>", msg, ())`,
   which in warn mode leaves the property unapplied. The prefix test is one
   helper, `is_name_rejection`, beside the prefix comment in
   `flux/src/alloy_plugins/properties/mod.rs`. Core's `setTreeProperty` is
   unchanged: in warn mode it only ever sees name rejections.
2. **Font options of measureText/prepareText** (`apply_font_options` in
   the same file): a bad option is skipped, so the text is measured with
   that option at its default.
3. **fetch `cache`** (`flux/src/standards_plugins/fetch.rs`): an unknown
   mode falls back to `None` (plain network), the same as `"default"`.
4. **core setters that keep the current setting**: `setQuality`
   (`quality.ts`), `setSliceBudget` (`slice.ts`), `setCadenceHold`
   (`cadence.ts`).

A new site uses the helper when, and only when, it has a defined ignore.
The CLAUDE.md rule says this from now on (step 6). The remaining sites in
2d/3d (component props that run in render effects with a "keep the last
value" outcome) move to the helper as features touch them, under the same
rule. They are not a separate sweep.

### Steps

1. flux: `Validation`, the `EngineConfig` field, the builder method, the
   `from_config` copy (`flux/src/engine.rs`, re-exported in `lib.rs`);
   `Flux.validation` beside `Flux.version` (`flux/src/plugins/mod.rs`);
   `invalid` and `WarnedInputs` (`flux/src/plugins/js_error.rs`);
   `Flux.validation` in `packages/flux-types/index.d.ts`.
2. flux sweep: items 1 to 3 above (`tree.rs`, `properties/mod.rs`,
   `fetch.rs`). Update the `cache` doc in
   `packages/flux-types/standards/fetch.d.ts`.
3. lattice: `Manifest.validation` (`lattice/src/manifest.rs`, serde field
   plus `fn validation(&self) -> flux::Validation`); carried where
   `excluded_capabilities` is carried. This means `FactoryPayload`
   (`payload.rs`, trailer, folder, .solapp and APK alike), the `--assets`
   manifest and `crate::start`'s argument list (`entry.rs`, `lib.rs`),
   `WindowlessArgs` (`entry.rs`), and per app in the go client
   (`go::store::app_validation` beside `app_excluded_capabilities`, applied
   on `Reload` and reset to `Throw` on `Stop`). It is set on the two engine
   builders, `lib.rs` (the window's engine) and `windowless_host.rs`.
   The field travels inside the `EngineSettings` struct planned in
   [[app-runtime-config]] (with `logLevel` and `fetchCacheBytes`), not
   as a parallel argument; whichever item lands first creates it.
4. CLI: `validation?: "throw" | "warn"` on `ProjectConfig`, checked in
   `loadProject` (`packages/cli/src/lib/project.ts`);
   `manifestValidation(projectDir, release)` spread by `buildManifest`
   (release false) and `buildPackFolder` (release `!values.dev`,
   `packages/cli/src/pack/layout.ts`).
5. core: `invalid` in `warn.ts`, its export from `internal.ts`, and sweep
   item 4. Each setter's doc comment changes from "throws otherwise" to
   "throws in dev; a release pack ignores it with a warning".
6. Docs and rules: the `validation` key and the release default in
   `packages/cli/src/pack/docs.md` (beside `uses`); one trap line in
   `packages/core/AGENTS.md` under "Errors never halt the app" ("A bad
   property value throws under `sol run` and is ignored with a log warning
   in a release pack: read the log"); the root CLAUDE.md "API input
   validation" paragraph (the defined-ignore scope, the two helpers, and
   no more "no runtime signal exists yet"); the dev/prod line in
   `okf/backlog/runtime-policy-registry.md`; the comment in
   `flux/src/tests/properties.rs` that links this file. Then `git mv` to
   `done/`.

### Tests

- flux (`flux/src/tests/`, a new `validation.rs`): a Throw engine returns
  `Err` from `invalid`. A Warn engine returns the fallback and logs once
  per key (two calls, one log line). `Flux.validation` reads each value.
  An isolate child built `from_config` inherits Warn.
- flux properties (`flux/src/tests/properties.rs`): in a Warn engine, a bad
  value leaves the previous value and an unknown name still throws. The
  existing Throw tests stay as they are.
- fetch: a Warn engine with `cache: "bogus"` makes a plain request (Rust
  test; `flux/tests/*.test.ts` runs on the Throw default and keeps the
  throw case).
- lattice (`lattice/src/tests/manifest.rs`): `"warn"`, `"throw"`, absent
  and unknown parse to Warn, Throw, Throw, Throw.
- CLI (`packages/cli/tests/project-validation.test.ts`, modelled on
  `project-uses.test.ts`): key checking; the pack manifest defaults to
  `"warn"`, `--dev` leaves it out, the key wins in both writers.
- core: `invalid` under the test host's Throw default throws with the
  site's message; the warn branch is a pure function of the policy, tested
  directly.

### Size

About two days: around 150 lines of Rust (half of them plumbing the field
through lattice beside `excluded_capabilities`), 60 lines of TS, and the
docs. There is no migration for app code: no app API changes shape.

### Rejected

- **Bytecode means prod** (the 2026-07-25 candidate): `sol pack --dev` and
  `sol bundle --compile` also produce bytecode. It ties an encoding to a
  policy and leaves no knob.
- **`import.meta.env.DEV` as the only signal**: native sites cannot read a
  bundle constant, isolates and the background entry run without core, and
  `sol render` bundles with the production flavor but must stay strict. The
  two stay separate: the bundle's flavor is a compile-time value, the
  validation policy is a runtime value.
- **`Flux.dev` boolean, or a key in `flux:process` `env`**: a deployment
  bit invites unrelated branching (feature flags), while the observable the
  API rule asks for is the behaviour itself. `env` is the OS environment
  snapshot and must not hold a synthetic key.
- **A runtime command-line flag or env var**: a packed runner passes
  everything after the executable to the app, and a hidden env override
  is the policy-without-a-knob the API rule forbids.
- **A JS setter (`setValidation`)**: the policy must hold from the first
  line of top-level code, in isolates and in the background entry. A setter
  would race the top level and miss engines that are already built.
- **Sweeping every throw**: see Decision; most have no defined ignore.

### Open questions for the maintainer

1. The scope narrowing: the convention becomes "throw in dev, ignore with
   a warning in prod, **where an ignore is defined**; contract errors throw
   in both". This changes the CLAUDE.md rule as written. Recommended.
2. Should `sol run` honour `solidrt.validation: "warn"` (a release
   preview, as planned), or should the key apply to packs only, so dev
   always throws? Recommended: honour it, so one key means one thing
   everywhere.
