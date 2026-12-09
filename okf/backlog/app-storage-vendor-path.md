---
title: A shipped app stores its data under its own vendor, not under solidrt
description: Packed apps land in <pref>/SolidRT/<app-id>/, which puts the engine's name into an end user's filesystem. Planned rule - <pref>/<org>/<app-id>/ when solidrt.org is declared, <pref>/<app-id>/ when it is not, never a forced vendor level; the desktop player takes the same rule under its own app id, <pref>/com.solidrt.player/. org turns from display metadata (defaulted to displayName) into an optional, path-safe storage key that the pack manifest carries only when declared; lattice reads it into the payload and StorageSpec. No migration - old SolidRT/ trees are left in place. Android is unaffected (its pref path is the files dir).
created: 2026-08-13
---

# A shipped app stores its data under its own vendor, not under solidrt

An installed packed app currently resolves its storage through
`ore::folders::pref_dir("SolidRT", app_id)` (`lattice/src/storage.rs`), so
an end user gets `~/.local/share/SolidRT/com.example.app/`. That files
someone else's product under the name of the engine that happened to build
it.

The test that settles it: Unreal games do not all land in an `unreal/`
folder. How an app was built is an implementation detail, and it should not
be visible in the filesystem of someone who just installed a program.

## The rule

```
<pref>/<org>/<app-id>/        when solidrt.org is declared
<pref>/<app-id>/              when it is not
<pref>/com.solidrt.player/    the desktop player: identity/, config.json, logs/, apps/<id>/...
```

`<pref>` is the platform's per-user data root as SDL's `SDL_GetPrefPath`
names it: `~/.local/share` (XDG), `%APPDATA%`, `~/Library/Application
Support`. Never a forced `SolidRT/` level. The vendor grouping is opt-in
and belongs to the app's publisher: a vendor with five apps gets one folder
holding five, a vendor with one app can skip it.

The player is an app like any other and takes the same rule under its own
app id, the one it already has on Android (`com.solidrt.player`,
`lattice/android/app/build.gradle`). That removes the odd `SolidRT/go/`
split, an artifact of SDL's `get_pref_path(org, app)` signature.

## What exists (checked 2026-12-09)

- `solidrt.org` is in the project config (`packages/cli/src/lib/project.ts`,
  `PROJECT_KEYS`), described as "display metadata (publisher)".
  `loadAppIdentity` defaults it to `displayName` and `checkField` only
  rejects separators, empty and over-long values, so `"Example Corp"` passes.
- The pack manifest already carries it: `buildPackFolder`
  (`packages/cli/src/pack/layout.ts`) writes `org: identity.org`, and that
  manifest is trailer section 1, so it reaches every packed payload
  (single-file, `.solapp`, folder, APK). The dev manifest (`buildManifest`)
  has no `org`.
- lattice parses it (`Manifest::org` in `lattice/src/manifest.rs`) and drops
  it: `FactoryPayload` (`lattice/src/payload.rs`) has no `org`, and
  `StorageSpec` takes only `app_id`.
- Three sites compute the packed app's pref dir, each with `"SolidRT"`:
  `storage::resolve` (through `storage::pref_dir`), the link hand-off in
  `entry.rs` (`storage::pref_dir(&payload.app_id)`) and
  `gl_libs::provision` (its own `ore::folders::pref_dir("SolidRT", ..)`
  for `cache/gl/`).
- SDL omits the org level when `org` is empty, on Linux, Windows and
  macOS/iOS alike (`SDL_SYS_GetPrefPath` in each backend). On Android SDL
  ignores both names, and ore does too: `ore::folders::pref_dir` returns
  the app's files dir. So Android is already correct and stays as it is.
- No JS API names the storage path. The observable today is the cwd: a
  packed app is anchored in `<app dir>/data`, `fs.realpath(".")` returns it,
  and lattice logs `[sol] working directory set to ...` at startup.

## Plan

### Decisions

1. **Key by app id, not display name.** The folder is `appId`, stable and
   path-safe by construction. An author who wants a pretty folder picks a
   pretty id. Same for `org`.
2. **`org` becomes a storage key.** It is optional, has no default, and
   follows the app id's rule: `^[A-Za-z0-9._-]+$`, not `.` or `..`, at most
   255 bytes (the Rust `safe_component`). `"Example"` or `"example.com"`
   pass; `"Example Corp"` fails the command. It stops being display
   metadata: nothing displays it today except the pack report line.
3. **The manifest carries `org` only when declared.** No `displayName`
   fallback: that fallback would give every app a two-level path, the
   opposite of the rule.
4. **The player is `<pref>/com.solidrt.player/`.** Its app id, not its
   binary name (`solidrt-go`): binary and product names have changed
   before (launcher, go, player), app ids are the stable identity, and the
   desktop and Android players then agree. The CLI refuses
   `com.solidrt.player` as an `appId` or `org` (case-insensitive, since
   macOS and Windows filesystems are), because an org-less app with that id
   would share the player's folder. That is the only name left in the
   shared top-level namespace.
5. **No migration.** Old `<pref>/SolidRT/<app-id>/` and
   `<pref>/SolidRT/go/` trees stay where they are, unread; nothing moves,
   copies or probes them. Pre-1.0, with no known installed base, the same
   call `okf/plans/client-storage-updates.md` made for its own moves. What
   is lost once on desktop, per installed packed app: its `data/` (sqlite,
   `file()` writes), `cache/`, the wake schedule and notification store in
   its root, and its p2p identity; per desktop player: recents
   (`config.json`), installed apps and their data, and `identity/p2p.key`
   (a dev server sees a new node id once). A user can move the old folder
   by hand; the release notes say where it was and where it goes.

### API

Knob: `solidrt.org` in package.json (opt-in vendor level) and `appId` (the
folder). Default: no vendor level. Observable: unchanged and sufficient,
the cwd (`fs.realpath(".")`) and the startup log line, plus a new line in
the pack report at build time:

```
>> app: com.example.app (Example App)
>> storage: <user data>/Example/com.example.app/
```

No new JS API.

Breaking, config and disk only: a declared `org` with spaces or other
characters now fails `sol pack` and every command that loads the project
(`"solidrt": "org" must match /^[A-Za-z0-9._-]+$/ (it names the vendor
folder of the app's storage)`); installed desktop apps and the desktop
player start with empty storage once. No app source changes. Pack
manifests of apps without a declared `org` change bytes (the defaulted
`org` goes), which only matters for version identity, not for data.

### Steps

1. **ore** (`ore/src/folders.rs`): `pref_dir(org: Option<&str>, app: &str)`;
   `None` passes `""` to SDL, which omits the level. SDL documents an empty
   org as a "historical mistake", so the `Option` makes the choice explicit
   at the call site. Android keeps ignoring both.
2. **lattice storage** (`lattice/src/storage.rs`):
   - `StorageSpec` gains `org: Option<String>` (packed identity, from the
     manifest).
   - `const PLAYER_APP_ID: &str = "com.solidrt.player"` with a comment (the
     player's pref folder, its Android application id).
   - `pref_dir(app)` becomes `app_home(org: Option<&str>, app_id: &str) ->
     Option<PathBuf>`: the one place that builds the pref path. The app id
     goes through `checked_component` as today; an unsafe org is warned and
     dropped (no vendor level), never replaced by `default`.
   - `resolve`: the packed branch calls `app_home(spec.org, app_id)`, the
     player branch `app_home(None, PLAYER_APP_ID)`.
   - `open_schedule` (Android): `ore::folders::pref_dir(None, "")` as now.
   - Rewrite the header comment's layout block to the rule above.
3. **lattice payload** (`lattice/src/payload.rs`): `FactoryPayload` gains
   `org: Option<String>` from `manifest.org` in `load` and
   `load_adjacent_folder`. Update the `Manifest::org` comment in
   `manifest.rs` (the storage vendor level, pack-only).
4. **lattice entry** (`lattice/src/entry.rs`): every `StorageSpec` built
   from a payload passes `org: payload.org` (the Android packed entry, the
   Android windowless entry, the desktop `--windowless` and GUI packed
   paths, the `.solapp` source path); the `--assets` manifest branch takes
   `manifest.org` with `manifest.app_id`; the player and dev specs pass
   `None`. The link hand-off calls `storage::app_home(payload.org, ..)`.
5. **gl_libs** (`lattice/src/gl_libs.rs`): `provision(org, app_id, libs)`
   resolves through `storage::app_home`, so `cache/gl/` lands in the same
   app dir as everything else.
6. **CLI** (`packages/cli/src/lib/project.ts`):
   - `AppIdentity.org: string | null`, no default.
   - Export `checkStorageKey(value, what): string | null` (the
     `APP_ID_PATTERN` rule plus the reserved player id), used for a
     declared `appId` and `org`; derived app ids keep `sanitizeAppId`.
   - Header comment: `"org"` is the optional vendor folder.
   - `pack/layout.ts`: spread `org` only when non-null.
   - `pack/main.ts`: the report prints `displayName` and the storage line.
   - `buildManifest` (dev) unchanged: dev and player trees key apps under
     `apps/<id>/`, where `org` has no meaning.
7. **Constants note**: when this lands, update the `SolidRT` / `go` line in
   `okf/backlog/shared-config-constants.md` to `PLAYER_APP_ID`, which now
   exists in Rust and in the CLI's reserved check.

### Tests

- `lattice/src/tests/storage.rs`: replace `player_tree_has_no_client_level`
  with one Linux test that sets `XDG_DATA_HOME` once and checks, in
  sequence (the env var is process-wide, so one test reads it): the player
  at `<root>/com.solidrt.player/` with `apps/default/data`; a packed app
  without org at `<root>/com.example.app/data`; with org
  `<root>/Example/com.example.app/data`; an unsafe org (`"a/b"`) dropped to
  `<root>/com.example.app/`.
- `packages/cli/tests/project-identity.test.ts`: `checkStorageKey` accepts
  `Example`, `example.com`; refuses `Example Corp`, `a/b`, `..`, empty,
  over-long, `com.solidrt.player` and `COM.SolidRT.Player`.
- Manual: `sol pack` an example with and without `org`, run it on Linux,
  check the folder and the report line.

### Docs

- `packages/cli/src/pack/docs.md`: add `"org"` to the `solidrt` JSON
  example and a short paragraph with the rule and the three platform
  roots.
- `docs/guides/basics.md` step 4: one STE sentence that the folder name is
  the id, and that `org` adds a folder above it.
- `packages/cli/agents/assets.md`: `org` is the optional vendor folder,
  not display metadata.
- `packages/cli/src/init/scaffold/package.json`: no change (most apps
  skip `org`).
- `okf/plans/client-storage-updates.md` layout section: point the packed
  and player trees at this rule.

Size: small. About 60 lines of Rust over four files, 30 lines of
TypeScript, one test each side, docs.

### Rejected

- **Keep `SolidRT/` as a vendor level** (today): advertises the engine in
  the user's filesystem. Unity does this with `DefaultCompany` until the
  author sets one; Godot puts projects under `Godot/app_userdata/<name>`
  unless `use_custom_user_dir` is set. Both are the hidden default this
  item removes.
- **A vendor level by default from `displayName` or from the app id's
  middle segment** (`com.example.app` -> `example`): guesses the
  publisher, and a reverse-DNS id already namespaces the folder. Tauri
  (`<data>/<identifier>`) and Flutter on Linux and macOS key by the
  identifier alone, with no vendor level.
- **Display name as the folder** (SDL's suggestion, Electron's
  `productName`): changes between releases and brings spaces and Unicode.
- **`solidrt-go` for the player**: a binary name; see decision 4.
- **Migrate the old folder on first start** (move or copy
  `SolidRT/<app-id>`): code that probes a stale path forever, for an
  installed base that does not exist yet. Revisit only if a shipped app
  appears before the change lands.
- **Allow spaces in `org`** (SDL permits them): would need a second
  validation rule on both sides for a cosmetic gain; the folder name is an
  identifier, not a label.

Known limit: SDL notes that an empty org omits the level "on platforms
where this would make your app fail certification" (its console targets).
SolidRT ships none of those; revisit if it does.

## Open

- **The player's folder name.** This plan picks `com.solidrt.player` (its
  Android id) over the earlier `solidrt-go` proposal. Confirm, since it is
  the one name an end user sees in their data folder for the player.

Related: `okf/plans/client-storage-updates.md` (the plan that set the
current layout and its Flatpak-style vendor grouping, which this partially
reverses - the grouping stays available, it just stops being ours to
impose), `okf/done/parallel-dev-servers.md` (dev clients moved to
`~/.solidrt/clients/` via `--data-root`, which is why this does not touch
dev trees).
