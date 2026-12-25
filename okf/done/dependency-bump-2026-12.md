---
title: Bump the dependencies that fell behind
description: 29 of 95 Rust pins and 4 JS packages were behind their newest release (checked 2026-12-21); done 2026-12-25, rechecked that day, one commit per larger jump; wasmtime went to its LTS line, windows 0.62, zbus 5, signal-hook 0.3 and Babel 7 held with reasons, and reqwest 0.13 made every client take a forge::tls config.
created: 2026-12-21
completed: 2026-12-25
---

# Bump the dependencies that fell behind

## Symptom

A check of every exact pin against crates.io and `bun outdated` on
2026-12-21. taffy is not in the list: the layout-divergence lane bumps it
to 0.17.0.

Patch or small minor releases, expected to need no code change:

- cc 1.13.0 -> 1.15.0, hyper 1.13.0 -> 1.13.1, hyper-util 0.1.21 -> 0.1.22,
  jni 0.22.4 -> 0.22.5, libc 0.2.191 -> 0.2.192, notify 9.0.0 -> 9.0.1,
  rustc-hash 2.1.3 -> 2.1.5, serde 1.0.229 -> 1.0.230, serde_json
  1.0.154 -> 1.0.157, socket2 0.6.5 -> 0.6.7, tokio 1.54.1 -> 1.55.0,
  tokio-websockets 0.13.3 -> 0.13.4, unicode-segmentation 1.13.3 -> 1.14.0,
  wasmi 2.0.5 -> 2.0.6, iroh / iroh-base / iroh-relay 1.6.0 -> 1.7.0.
- JS: solid-js, @solidjs/signals and @solidjs/universal 2.0.1 -> 2.0.6,
  typescript 7.0.2 -> 7.1.2.

Larger jumps, which can need code changes:

| Crate | Ours | Newest | Where it shows |
|---|---|---|---|
| windows, windows-registry, windows-sys | 0.62.2, 0.6.1, 0.61.2 | 0.101.0 | ore and forge Windows code |
| wasmtime | 49.0.3 | 52.0.0 | forge wasm |
| zbus | 5.19.0 | 6.8.0 | ore D-Bus |
| reqwest | 0.12.28 | 0.13.5 | forge, lattice |
| rusqlite | 0.40.2 | 0.44.0 | forge sqlite |
| mdns-sd | 0.21.7 | 0.23.1 | lattice |
| glow | 0.17.0 | 0.18.0 | alloy, anvil GL |
| resvg, usvg | 0.50.0 | 0.51.0 | lattice, forge |

## Done looks like

- Every pin above is on the newest release, or the item says why not
  (for example a release too new to be called proven, or one that drops a
  platform we build). wasmtime 52.0.0 came out on 2026-12-21: check its
  support window against wasmtime's release policy before picking it.
- The patch bumps land in one commit. Each larger jump is its own commit
  with the tests of the crate it touches.
- glow: the GPU tests pass, and one desktop run of an example looks
  right. windows crates: the ore and forge tests pass on Windows.
- `bun run sol check` and `bun run sol test` pass after the JS bumps.
- The maintainer runs `make test` once, at the end.
- `.github/TOOLCHAIN.md` is updated if any of these pins are listed there.

## Involves

- The workspace `Cargo.toml` and the member manifests (CLAUDE.md: exact
  `=x.y.z` pins in both), `Cargo.lock`, `package.json` and `bun.lock`.
- Run it after the sessions that are open now have finished, so it does
  not collide with their lock-file changes.

## Outcome (2026-12-25)

Rechecked against crates.io, npm and the toolchain sources on 2026-12-25,
which found more than the list above: sdl3 0.24.0, cc 1.16.0, rustix 1.1.7,
uuid 1.30.0, der, spki and zeroize, @solidjs/babel-plugin 2.0.5 and the CLI's
ranged packages, Rust 1.101.0 and Bun 1.5.0 (both "latest only"), Node
26.15.1 and the Temurin 21.0.13.1+2 respin (CA certificate updates). One
commit each, on a lane branch:

- The patch and minor bumps together (the list above plus the new ones).
- The toolchain: Rust 1.101.0, Bun 1.5.0, Node 26.15.1, Temurin
  21.0.13.1+2 (setup-java takes it as `21.0.13+1.2`), rust-cache one commit
  further (#410). Rust 1.101 adds a `bool::then` clippy warning at four
  sites, fixed with `then_some` (pure float arithmetic, so eager
  evaluation changes nothing); it drops twelve `is_multiple_of` ones.
- wasmtime 49.0.3 to **48.0.12**, not 52. wasmtime supports every 12th
  major (an LTS) for 24 months and the others for 2: 49 was out of support
  since about 2026-11-20, and 52 would be within the three-month rule the day
  it lands. The reason is in forge's manifest.
- rusqlite 0.44 (SQLite 3.55.0): `ToSql` writes through an `Assign`; text
  and blobs are bound transient, as rusqlite's own impls do.
- resvg and usvg 0.51: the resolvers moved out of `Options`. resvg's
  filters now run on filtra 0.1, the resvg maintainers' own engine (first
  published 2026-11-20), taken as a transitive crate of resvg. It is built
  into the dev client only (resvg is `go`-only, for the window icon).
- mdns-sd 0.23.1: no code change; nothing advertises `_solidrt._tcp`
  ([mdns-discovery](../backlog/mdns-discovery.md)), so the browse had
  nothing live to test against.
- reqwest 0.13.5, which leaves one reqwest in the tree (iroh already took
  0.13) and drops the old quinn stack and a windows-sys copy. reqwest is
  built with `rustls-no-provider`: 0.12's `rustls-tls` brought its own ring
  provider, and a 0.13 client that builds its own TLS config without a
  provider panics (the fetch tests showed it). Every reqwest client now
  starts from `forge::fetch::reqwest_builder` on a `forge::tls` config
  (the same webpki roots, the same ALPN list); `HttpSource` keeps its
  redirect following, `fetch::Client` its `Policy::none()`.
- glow 0.18.0: no code change.
- windows-sys and windows-registry 0.101 in ore (ipconfig 0.3.5 took
  windows-registry 0.101 too). A source comparison of the 95 windows-sys
  items ore uses found one real change, `DynamicDaylightTimeDisabled` from
  `bool` to `u8`, a field ore does not read.
- sdl3 0.24.0, still SDL 3.4.22; its breaking fix (sdl3-rs#558) is in
  functions ore does not call.
- JS: solid-js, @solidjs/signals and @solidjs/universal 2.0.6,
  @solidjs/babel-plugin 2.0.5, typescript 7.1.2, @types/bun 1.5.0 and the
  CLI's ranged packages. @clack/prompts 1.9 returns `typeof CANCEL_SYMBOL`
  instead of `symbol`, which `prompt.ts`'s `unwrap` now names.

Held, each with its reason:

- `windows` 0.62.2: netwatch, sysinfo and wmi all require `< 0.63`, so
  0.101 would be a second copy of the largest crate in the Windows build.
- zbus 5: ore's manifest gives the reason (6.x rests on a new runtime
  crate).
- signal-hook 0.3: the version crossterm already pulls in.
- Babel 8: @solidjs/babel-plugin still depends on Babel 7 packages
  ([upstream note](../upstream/solid-babel-plugin-babel7-deps-under-babel8.md)).

The five dependabot pull requests (#116, #118, #119, #120, #124) are
covered: #119 proposed wasmtime 51, which this replaces with the LTS line.

Verified on Linux: the CI workspace check, `cargo test` for ore, anvil,
alloy, forge (on the wasmtime lane; the wasmi lane built), flux (lib with
test/http/intl and with gui, capabilities, intl_zone) and lattice (lib,
with and without `go`), the four windowed GL tests of alloy on a
desktop display, `bun run sol check` and `bun run sol test` on Bun 1.5.0 (2313 tests, on a
CI-profile client; on a debug client pixel-snap-motion fails intermittently,
as it does with the old JS packages too: a race the flake fix looks at).
Not verified here: the Windows build and tests of the windows-sys,
windows-registry and reqwest changes (they need the Windows PC), the
Android and iOS builds, and `make test`, which the maintainer runs.

