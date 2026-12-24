---
title: On Windows a refused second client is not told which process holds the app
description: lattice's test second_client_of_one_app_is_refused fails on Windows, on main and every run - the refusal reads "Another client is running com.example.a" without the "(pid N)" the test asserts, because the holder's run.pid cannot be read by a second opener while the holder locks it there.
created: 2026-12-24
---

# On Windows a refused second client is not told which process holds the app

Seen on the Windows PC on 2026-12-23, on main (c25f7bd6) with and without
the change of okf/done/platform-cfg-remainder-outside-ore.md:
`cargo test -p lattice --features go --lib -- second_client_of_one_app_is_refused`
fails at `lattice/src/tests/storage.rs:78` every run. The message is
"Another client is running com.example.a in ...\client0; two clients of
one app on one data tree corrupt its versions and data ...", with no
"(pid N)" after "client".

## Why

`claim_app` (`lattice/src/storage.rs`) reads the holder's pid from the
locked `run.pid` to name it in the refusal, and leaves it out when the
read gives nothing. A file another process holds an exclusive lock on
reads on unix and does not on Windows, so there the refusal names no
holder. The refusal itself works: the second client is refused.

## Done looks like

- The refusal names the holding process on Windows too (the pid where a
  second opener can read it: beside the locked file, or the lock taken on
  a byte range past the pid), or the contract says plainly that Windows
  names none and the test asserts that.
- `cargo test -p lattice --features go` passes on Windows.
