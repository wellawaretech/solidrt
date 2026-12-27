---
title: Storage gaps in forge - sqlite rows in one buffer with no interrupt or backup, no file copy, temp file or lock, a fetch cache with no revalidation
description: flux:sqlite buffers every result set in memory and cannot interrupt a query or back a database up, flux:fs has no copy, temporary file or lock, and the fetch disk cache has no freshness model and never revalidates with an ETag; fill each against what Node, Deno and Bun offer.
created: 2026-12-23
---

# Storage gaps in forge - sqlite rows in one buffer with no interrupt or backup, no file copy, temp file or lock, a fetch cache with no revalidation

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
Missing 4. Filed by the triage of 2026-12-23. Checked against the code
that day: `fs::rm` with `recursive` exists since (ae47dd27); the rest
stands. Durability and the cache key are
[forge-data-safety](forge-data-safety.md); where the cache lives is
[fetch-cache-out-of-forge](fetch-cache-out-of-forge.md).

## Findings

1. **sqlite** (`forge/src/sqlite.rs`): a query answers its whole result
   set in one buffer; no row iteration, no `interrupt`, no backup or
   serialize, no interactive transaction (the module doc says so), no user
   functions. A large export or a runaway query has no way out.
2. **fs** (`forge/src/fs.rs`): `write` (with `atomic` and `private`), `rm`
   and `rename` exist; copy, a temporary file or directory, and a file
   lock do not.
3. **Fetch cache** (`forge/src/fetch.rs`: "No freshness model"): a cached
   body is served as long as it is there. No `Cache-Control` max-age, no
   `ETag` or `Last-Modified` revalidation.
4. **Key-value store**: the review lists it as absent. sqlite is the
   store; whether a thin key-value module over it is wanted is the open
   question below, not a finding.

## Prior art

better-sqlite3 and `bun:sqlite` (`iterate`, `backup`, `serialize`), Deno's
`Deno.copyFile`, `makeTempFile` and `FsFile.lock`, Node's `fs.cp` and
`fs.mkdtemp`, the HTTP cache of RFC 9111 and the fetch standard's `cache`
modes.

## Done looks like

- A query can be iterated row by row with a bound on what is held, and
  interrupted; a database can be backed up while open.
- `flux:fs` has copy, a temporary file and directory (removed by a guard),
  and an advisory lock where the platform has one (`null` where not).
- The fetch cache honours max-age and revalidates with `If-None-Match`,
  and `fetch`'s `cache` option keeps the standard's names for the modes
  built; the rest documented as left out.
- Each on the second desktop OS before its review (file locks and temp
  paths differ there).

## Open

- A key-value module: recommended not to build one; document the three
  lines over sqlite in the fs or sqlite agents file instead.
- Encryption at rest: needs a place for the key (the platform's secure
  storage, which ore does not have), so it is not part of this item.
