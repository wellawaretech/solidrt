---
title: Web Crypto beyond digest - randomness, UUIDs, ECDSA P-256 and P-384 and HMAC
description: flux's crypto had subtle.digest only, so an app had no unpredictable randomness, no standard unique id, and no way to hold a signing key; it now has getRandomValues, randomUUID, the Crypto, SubtleCrypto and CryptoKey interfaces, SHA-1 beside the SHA-2 digests, and ECDSA P-256 and P-384 and HMAC keys (generate, import, export, sign, verify) over AWS-LC (aws-lc-rs), so an app can sign proof-of-possession (DPoP) headers for authenticated remote connections.
created: 2026-12-19
completed: 2026-12-21
---

# Web Crypto beyond digest - randomness, UUIDs, ECDSA P-256 and P-384 and HMAC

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

- `forge::crypto` (forge/src/crypto/) holds the operations, the
  normalization table (which algorithms each operation knows and the
  members of their parameters) and the key material; flux's
  `standards_plugins/crypto.rs` marshals them, and `crypto.js` is the Web
  IDL side (conversions, normalization over the table, the classes, the
  promises).
- AWS-LC through aws-lc-rs (`=1.20.0`, not FIPS; aws-lc-sys builds the C
  with the C compiler, NASM on x86-64 Windows) generates, signs and
  verifies, hashes and computes HMAC, and is forge's random source
  (`forge::random`, a generator the OS seeds). It is forge's one crypto
  library: the WebSocket SHA-1, the TLS pin's and the wasm artifacts'
  SHA-256 moved to it, and forge no longer depends on ring, p256 or sha2.
  The TLS, QUIC and DNS stacks still bring ring in http and p2p builds:
  [ring-out-of-tls-quic-dns](../backlog/ring-out-of-tls-quic-dns.md).
- The outer DER of spki and pkcs8 is checked with RustCrypto's `der`,
  `spki` and `pkcs8` (already in the tree); AWS-LC reads the key inside.

## Decisions

- **A key that must survive a restart**: the app exports an extractable
  key as JWK, stores it itself, and imports it again with `extractable:
  false` to sign (the recipe is in `crypto.d.ts`). Rejected: a key handle
  that flux keeps in the app's storage (not the standard, and no better
  protected than the app's own copy). A key in the platform's keystore
  (Android Keystore, Secure Enclave and Keychain, CNG and DPAPI,
  libsecret) is an ore secure-storage facility, listed in
  `okf/review/ore.md` (item 10) and `okf/design/platform-layering.md`; the
  CryptoKey here holds a native handle, the shape such a key fits.
- **Backend: aws-lc-rs, not ring** (maintainer). AWS-LC is maintained by
  AWS and is rustls's default provider. ring signs P-384 with SHA-384 only
  and has no way to export a private scalar, parse key DER or decompress a
  point in public, so the first version needed p256 beside it; AWS-LC does
  all of it, for P-256 and P-384 with SHA-256, SHA-384 and SHA-512. ring's
  "unmaintained" advisory (RUSTSEC-2025-0007) was withdrawn once the
  rustls team got access to it ("back to normal"). rustls itself moves
  away from ring: 0.23.48 (2026-12-03, "Deprecate ring", rustls PR #3487)
  deprecates `rustls::crypto::ring::default_provider()` "because ring does
  not support post-quantum algorithms", the provider `forge::tls::provider()`
  builds (the tree is on rustls 0.23.46 still).
- **Curves**: P-256 and P-384 (maintainer). P-384 is the stronger choice
  where a server allows it, P-256 the most widely accepted. P-521 and any
  other curve are `NotSupportedError` in generateKey and importKey (its
  first step); a key whose own curve differs from the requested one is a
  `DataError`.
- **ECDSA hashes**: SHA-256, SHA-384 and SHA-512 on both curves. SHA-1 is
  `NotSupportedError` (AWS-LC has no ECDSA with SHA-1).
- **Points**: compressed and uncompressed are read (raw, spki, inside
  PKCS#8); the first byte and the length are checked first, so the hybrid
  forms, the identity and any other shape are a `DataError` (SEC1 2.3.4).
  A key keeps and exports its point uncompressed.
- **PKCS#8**: the export is in the standard's form, its ECPrivateKey with
  the curve and the public key (150 bytes on P-256, 194 on P-384). An
  import without the public key is read (AWS-LC computes the point). Every
  private key held is rebuilt from its scalar and uncompressed point, so
  what an import carried never reaches an export.
- **The DER split**: the spki and pkcs8 crates check the outer structure
  exactly (no trailing bytes, id-ecPublicKey, a named curve equal to the
  requested one, no unused bits); AWS-LC reads the ECPrivateKey with
  BoringSSL's leniency, as Chrome does: a private key with leading zeros
  dropped, `[0]` given as the explicit form of the named curve.
- **A JWK import checks that x and y are the point of d** (as Chrome
  does; Deno does not). `key_ops` is checked in linear time and bounded
  (`MAX_JWK_KEY_OPS`, 64 entries; a longer list is a `DataError`). Every
  JsonWebKey member is converted as Web IDL says, RSA's included, and
  RSA's are dropped after.
- **The extractable rule is in the type**: a private key that may not be
  exported is held `Sealed`, which signs and has no way to the scalar; an
  HMAC key that may not be exported keeps no bytes.
- **Wiping**: the key bytes forge holds and the copies it makes (an
  imported JWK's `d` and `k`, an exported key's bytes before they are
  copied into the ArrayBuffer) are wiped when dropped. Out of reach: the
  strings and buffers in the JS heap, and AWS-LC's own temporaries.
- **HMAC import checks a zero length first**: the editor's draft's step 1
  ("If the length member of normalizedAlgorithm is present and is zero,
  then throw a DataError") comes before the usages (step 3), so a review
  finding that asked to drop the early check was not taken.
- **Algorithms**: HMAC is in. AES-GCM, ECDH and HKDF are left out
  (maintainer).
- **Left out, as `crypto.d.ts` says**: encrypt, decrypt, deriveKey,
  deriveBits, wrapKey and unwrapKey (no algorithm has them); every other
  algorithm and P-521; ECDSA with SHA-1; the newer `QuotaExceededError`
  class (a `DOMException` of that name, as Node, Deno and Bun throw); a
  `CryptoKey` across `flux:isolate` or `structuredClone`, and IndexedDB; a
  generated HMAC key longer than 65536 bytes (an `OperationError`, a bound
  of this implementation).
- **Shared and resizable buffers, one rule at every site.** webidl.js's
  `bufferKind` classifies a value once (fixed, shared, shared view,
  resizable), and every conversion follows it: the JS sources (crypto,
  Blob and File, the compression streams) and, through marshal.rs's
  `buffer_source_bytes` with the Web IDL type of the site, the native ones.
  Visible changes: a `BufferSource` (a Fetch body of `Request`, `Response`
  and `fetch`, `WebSocket.send`, a Blob part, a compression chunk, the
  crypto arguments) refuses a view of a SharedArrayBuffer and a resizable
  buffer or a view of one with a `TypeError`, where a SharedArrayBuffer
  itself converts by the union's other member (a body's string, an empty
  `JsonWebKey`). `TextDecoder.decode` (`AllowSharedBufferSource`) keeps
  taking shared buffers and refuses resizable ones, which it took before;
  `TextEncoder.encodeInto`'s `[AllowShared] Uint8Array` destination
  refuses one over a resizable buffer. Stream chunks and the flux modules'
  byte arguments have no Web IDL buffer type and take any buffer, as
  before.
- **The write helpers of `marshal::JsBytes` are `unsafe fn`**
  (`bytes_mut`, `elements_mut`, `elements_mut_of`, maintainer): a safe
  `&mut` out of a shared handle let two of them alias; each call site now
  states why its borrow is the only one.
