---
title: Bump the dependencies that fell behind
description: 29 of 95 Rust pins and 4 JS packages are behind their newest release (checked 2026-12-21); bump the patch releases together and each larger jump on its own, after the sessions now running have finished, and run make test once at the end.
created: 2026-12-21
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
