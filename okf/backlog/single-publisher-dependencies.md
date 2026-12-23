---
title: Three forge dependencies sit uneasily with the dependency rule - name each one's fallback
description: rxing (a one-maintainer port of ZXing, justified by a decode-tolerance probe), netdev and path-clean are single-publisher crates, which the dependency rule excludes however safe their API; record for each why it stays and what replaces it if it goes quiet, or replace it now.
created: 2026-12-23
---

# Three forge dependencies sit uneasily with the dependency rule - name each one's fallback

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
"Dependencies", third point. Filed by the triage of 2026-12-23; the
versions in `forge/Cargo.toml` are unchanged since the review. The rule:
CLAUDE.md, "Dependencies" ("Never a young, single-publisher, unmaintained
... crate, however safe its Rust looks").

## The three

1. **rxing**: a port of ZXing by one maintainer, behind the `barcode`
   feature. `Cargo.toml` justifies it by a decode-tolerance probe, not by
   maturity. The rule's own order would be the proven native library
   (ZXing-C++ behind a thin FFI, or the platform's scanner through ore:
   ML Kit on Android, Vision on Apple) before a port.
2. **netdev**: network interface enumeration. Alternatives to weigh:
   what the tree already holds (iroh's own interface code, `sysinfo`), or
   the OS calls in ore, where interface facts belong by the placement
   rules anyway.
3. **path-clean**: lexical path normalization, a few dozen lines.
   `forge/src/path.rs` already owns path rules; the function can live
   there with its tests.

## What it involves

For each: look up the crate's current release, publisher count and
activity at its source (not from memory), then either replace it, or
write the reason it stays and the named fallback into the comment beside
its pin and into `.github/TOOLCHAIN.md` if it is part of a release.

## Done looks like

- Each of the three is replaced, or its pin carries the reason and the
  fallback.
- If rxing stays, the decode-tolerance probe that justified it is a test
  in the tree, so a replacement can be measured against it.
- No behaviour change for `flux:net` interface listing or path cleaning,
  shown by the existing tests.

## Open

Whether an exception list for the dependency rule should exist at all, or
every exception ends in a replacement. That is a change to a rule in
CLAUDE.md, so it is the maintainer's.
