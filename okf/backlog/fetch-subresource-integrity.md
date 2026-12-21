---
title: Check fetch's integrity metadata (Subresource Integrity)
description: fetch rejects a non-empty `integrity` with a TypeError because flux does not check it; implement the Fetch standard's integrity check (sha256, sha384, sha512 over the whole body, a mismatch is a network error) so an app that pins a download's hash gets the check it asked for.
created: 2026-12-21
---

# Check fetch's integrity metadata (Subresource Integrity)

## Symptom

`RequestInit.integrity` is part of the Fetch standard: metadata such as
`"sha384-<base64>"` that the response body must match, or the fetch
fails. flux accepts the member's type but checks nothing, so since
2026-12-21 a non-empty `integrity` rejects with a TypeError (the
maintainer's decision: an app that asks for a check must not silently
get none). An app that wants to pin a download (an update bundle, a
model file, a script it evaluates) has to hash the body itself.

## Done looks like

- `fetch(url, { integrity })` parses the metadata as the Subresource
  Integrity spec says (a space-separated list of `alg-base64` with
  optional `?options`; unknown algorithms ignored; the strongest
  algorithm present wins), and checks the whole body against it after it
  is read and decoded of its content coding, before the response
  resolves; a mismatch is a network error (a TypeError), as the Fetch
  standard's main fetch steps say.
- sha256, sha384 and sha512, over `sha2` (already in forge).
- The body is read whole before the response resolves, so `maxBytes`
  (the read cap) bounds it; documented in fetch.d.ts.
- `Request.integrity` is exposed (it is in the left-out list today).
- Tests: a match, a mismatch, several hashes with the strongest winning,
  an unknown algorithm only (then no check, per the spec), a coded body.

## Involves

- The check sits in forge's fetch (the hashing over plain bytes), the
  option in flux's request.rs.
- Prior art: browsers' SRI (Chromium's `SubresourceIntegrity`), Node's
  and Deno's fetch (both implement `integrity`).
