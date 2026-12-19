---
title: Web Crypto beyond digest - randomness, UUIDs and ECDSA P-256
description: flux's crypto has subtle.digest only, so an app has no unpredictable randomness, no standard unique id, and no way to hold a signing key; add getRandomValues, randomUUID and ECDSA P-256 generateKey, exportKey, importKey, sign and verify over ring, which the tree already links, so an app can sign proof-of-possession (DPoP) headers for authenticated remote connections.
created: 2026-12-19
---

# Web Crypto beyond digest - randomness, UUIDs and ECDSA P-256

## Symptom

Probed on the flux binary (2026-12-19): `crypto` has one key, `subtle`,
and `subtle` has `digest` only. There is no `crypto.getRandomValues` and no
`crypto.randomUUID`, so a nonce, a token or an id comes from `Math.random`,
which is neither unpredictable nor unique. There is no key API at all, so
an app that authenticates a remote connection with a proof-of-possession
header (DPoP: an ECDSA P-256 key pair, the public half as a JWK, each
request signed) cannot run.

## Done looks like

- `crypto.getRandomValues(typedArray)` with the standard's 65536-byte limit
  and its `QuotaExceededError`.
- `crypto.randomUUID()`, a version 4 UUID.
- `crypto.subtle.generateKey`, `exportKey`, `importKey`, `sign` and
  `verify` for `{ name: "ECDSA", namedCurve: "P-256" }` with
  `{ hash: "SHA-256" }`. Keys are `CryptoKey` objects with `type`,
  `extractable`, `algorithm` and `usages`. Export and import take `"jwk"`,
  `"spki"`, `"pkcs8"` and `"raw"` (public only), as the standard allows.
- Every other algorithm rejects with `NotSupportedError`, and the types
  say which ones exist.
- A non-extractable private key cannot be exported, as the standard says.
- Tests cover a sign and verify round trip, JWK export against the RFC
  7517 shape, the extractable rule, and a signature checked against a
  known vector.

## Involves

- ring 0.17 is in the tree already, through rustls (forge's TLS and the
  p2p relay). It offers `SystemRandom` and ECDSA P-256 signing and
  verifying, so this needs no new dependency. A forge `crypto` module
  holds the operations; `standards_plugins/crypto.rs` marshals them.
- The entropy source is ring's `SystemRandom` (the OS source on every
  platform). This closes the `getRandomValues` line from `okf/ideas.md`.

## Open

- A key that must survive a restart. Browsers keep a non-extractable
  `CryptoKey` in IndexedDB, and flux has no IndexedDB. Until secure
  storage exists (an ore facility, see the ore review's missing list), the
  choices are an extractable key that the app stores itself, or a
  persistent key handle that flux keeps in the app's storage. The first
  needs nothing new; the second is closer to what the standard intends.
- HMAC, AES-GCM, ECDH and HKDF: in this item or later. ring has them, so
  each is mostly marshalling.
