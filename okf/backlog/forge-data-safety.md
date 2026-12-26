---
title: forge data safety - an atomic write survives a power loss, the fetch cache never serves one user's response to another
description: write with atomic renames its temporary file without syncing it, so on ext4 and f2fs a power loss can leave an empty file where the doc promises the old one; the fetch disk cache keys on the URL alone and ignores credentials and Vary, so with ForceCache a response fetched with one user's Authorization is served to another request; sync before the rename and key the cache on what made the response.
created: 2026-12-19
---

# forge data safety - an atomic write survives a power loss, the fetch cache never serves one user's response to another

From the forge review of 2026-12-10 ([okf/review/forge.md](../review/forge.md),
defects 2 and 10); spot-checked on 2026-12-19.

## Findings

1. **`write` with `atomic` is not durable** (2, high). `forge/src/fs.rs` renames
   the temporary file without `sync_all` on it and without syncing the
   directory. The doc promises that a crash mid-write leaves the old file
   whole, which holds for a process crash, not for a power loss: ext4 and
   f2fs (every Android device) can commit the rename before the data. A
   phone whose battery dies during a save can start next time with an
   empty settings file.
2. **The fetch cache ignores credentials** (10). The disk cache is keyed
   by URL alone and ignores request headers and `Vary`
   (`forge/src/fetch.rs`). With `ForceCache`, a GET sent with user A's
   `Authorization` is stored and then served for user B's request, or for
   a request with no credentials.

## Done looks like

- `write` with `atomic` syncs the temporary file before the rename and
  the directory after it. A `durable: false` option exists for a hot path that
  accepts the risk, and the doc states both forms plainly.
- The fetch cache honours `Vary` and does not store a response to a
  request that carried `Authorization` or `Cookie`, as browsers' HTTP
  caches treat a credentialed request, unless the response says
  `Cache-Control: public`. Or the app supplies the cache key explicitly.
  The plan picks one and says why.
- Tests: the sync calls are made (a test file system or a syscall count),
  a credentialed request is not served from the cache to a different one,
  and `Vary` separates entries.

## Involves

- Prior art: SQLite's and LMDB's write ordering for durability, and the
  HTTP caching standard (RFC 9111) on `Authorization` and `Vary`.
