---
title: Read zip and tar archives, and zstd streams
description: forge compresses and decompresses gzip, deflate and brotli streams but cannot open a zip or a tar or decode zstd, so an app that downloads a content pack has to ship its own reader in JavaScript.
created: 2026-12-23
---

# Read zip and tar archives, and zstd streams

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
Missing 8. Filed by the triage of 2026-12-23. Landed since the review:
brotli decode for HTTP bodies (5e0d6ea2). Still absent, checked that day:
no zstd, zip or tar dependency in `forge/Cargo.toml`.

## Problem

An app that fetches a pack of levels, a model set or an offline bundle
gets one archive. Today it unpacks in JavaScript, on the engine thread,
holding the whole archive in memory.

## Prior art

The web's `DecompressionStream` (gzip, deflate, deflate-raw; a proposal
adds zstd and brotli), Deno's and Bun's archive helpers, Android's asset
packs and Unity's addressables for the need itself.

## What it involves

- zstd as a `DecompressionStream` format and as fetch's content decoding,
  through the reference C library behind a maintained binding (the
  dependency rule's first choice), looked up at the plan.
- A zip reader over a `flux:fs` file handle: list the entries, open one as
  a stream. Reading only; random access through the central directory, so
  a large archive is never whole in memory.
- A tar reader over a stream: entries in order, each a stream.
- Everything from outside is bounded: entry count, name length, a
  decompressed-size cap per entry and per archive (the zip bomb), and
  entry paths refused when they leave the destination (`..`, absolute,
  symlinks), each a named default with a knob.
- The asset stage (`sol tool`) is the place to build a pack; the runtime
  only reads.

## Done looks like

- An app extracts a zip and a tar to a directory, or reads one entry,
  without the archive in memory.
- zstd bodies decode in fetch and in `DecompressionStream("zstd")` if the
  name is settled in the standard by then; otherwise under fetch only,
  documented.
- Tests: a bomb, a traversal name, a truncated archive, each an error
  that names the bound.
- The runtime size delta recorded, and the modules behind a feature
  ([module-feature-flags](module-feature-flags.md)).
