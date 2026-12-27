---
title: Runtime optimization - what the binary weighs and how to shrink it
description: The runtime is 61 MB at release (about 40 MB at release-opt) and size already decides what ships - speech recognition is compiled out of every build for it; this collects the measured weights and the ways down, starting with a per-crate size audit nobody has run yet.
created: 2026-09-29
---

# Runtime optimization - what the binary weighs and how to shrink it

The runtime binary is one file that carries everything: `solidrt` is 61 MB
and `solidrt-go` 71 MB at the `release` profile on linux-x64 (2026-09-29,
unstripped), about 40 MB at `release-opt` (fat LTO, one codegen unit,
stripped; 39.7 MB measured 2026-07-19). Every capability added lands in
every app's download on every platform, and size has already started
deciding what ships:

- **Speech recognition is a runtime module, not a build knob.** It runs
  out of tree over the microphone ring
  ([speech-out-of-tree](../done/speech-out-of-tree.md)). The in-tree
  Whisper plus wake-word lane it replaced was about 12 MB of code and put
  two inference engines in one build, so that 12 MB is not a size
  threshold anything else can be judged against.
- **Video ships a decoder only.** libvpx's VP9 encoder is 1.28 MB of
  linked binary (1732 KiB with it, 448 KiB without) and is configured out
  in forge/build.rs.
- **Compressed textures cost about 1.8 MB** as landed
  ([gpu-compressed-textures](../backlog/gpu-compressed-textures.md)):
  encoder and transcoder both in every runtime, for now.

This item is the list of ways down. Nothing here is started.

## Measure first

No per-crate breakdown of the runtime exists; every figure above came
from a one-off investigation. The first step is an audit of the
`release-opt` runtime by crate and by section, kept as a note and re-run
when a dependency lands, so the rest of this list is ranked by measured
weight instead of by what was looked at last. Candidates the audit should
settle, none measured yet: the TLS and HTTP stack, the p2p stack, sqlite,
the image formats, SVG.

The wasm engine is measured (2026-10-03, linux-x64-gnu builder,
`release-opt`, four builds of `make runtime` on one working-tree base):

| what | size |
|---|---|
| wasmi 2.0.0 as linked today, exclusive of shared `wasmparser` | 1.39 MB |
| wasmi's `simd` feature, on since 2026-10-04 | +0.61 MB |
| swapping wasmi for wasmtime 48.0.5 with Cranelift | +7.80 MB |

The swap figure is the one that matters for
[wasm-native-execution](../done/wasm-native-execution.md), which carries the full
table and the caveats. Two method notes worth keeping: an isolated probe
crate predicted the in-tree swap to within half a megabyte, because
Cranelift's bulk is ISLE-generated code that is all reachable and so
survives fat LTO; and the delta compresses better than the binary average
(zstd-19 0.247 against 0.333), so it is +1.93 MB on the wire and the full
+7.80 MB on disk.

The SSH client is measured (2026-12-27, linux-x64-gnu, `make runtime`,
stripped, with and without the `ssh` feature: russh 0.67.1 over the AWS-LC
that is there already, `forge::ssh` and the plugin):

| what | size |
|---|---|
| at `release-opt` | 69.0 MB to 72.2 MB, +3.2 MB |
| the same with gzip | 30.3 MB to 31.6 MB, +1.3 MB |
| at `release` | 80.6 MB to 85.1 MB, +4.5 MB |

Two results from earlier audits are worth keeping in mind as method:
a default feature of one crate (rxing pulling `image` with every format)
weighed on the whole workspace through feature unification, and a linker
flag (`/OPT:NOREF,NOICF` on Windows) cost 14 MB on its own. Both were
found by measuring, neither by reading code.

## Ways down, by subject

### Compressed textures (Basis Universal)

Measured 2026-09-29, x86_64:

| what | size |
|---|---|
| transcoder, every output format (v2.50, compiled alone, -O2) | 1323 KiB |
| transcoder, legacy formats off (what forge builds) | 978 KiB |
| transcoder, as linked through the 0.3.1 crate (Basis 1.16) | 881 KiB |
| encoder on top of that (same measurement) | 924 KiB |
| `solidrt-go` at `release` (unstripped), before and after `ktx2` | 71.26 MB to 75.42 MB, +4.15 MB |

The last row is symbols included and no LTO, so it overstates what a
published `release-opt` build gains; that figure is not measured yet.

- **Encoder out of the production runtime.** Only a bake encodes, and a
  bake runs on the developer's machine. Split forge's `ktx2` feature into
  `ktx2` (transcoder) and `ktx2-encode`, the second on for the flux
  binary that hosts the bake and off for the runtimes; `encodeTexture`
  throws where it is absent. About 0.9 MB. The same split takes zstd
  from the whole library (`zstd/zstd.c`, 669 KiB of text compiled alone)
  to its decoder (`zstd/zstddeclib.c`, 131 KiB) in the runtimes.
- **Transcoder down to the four paths in use.** We call ETC1S and UASTC,
  each to ETC2 and BC7. The transcoder also carries UASTC HDR, ASTC HDR,
  XUASTC (its own entropy coder and deblocking filter), a full ASTC LDR
  decoder and a DDS reader, and the switches for those no longer compile
  in v2.50, so they cannot be configured out. Options: a patch we carry
  across release bumps (a 46,000 line file), or asking upstream to repair
  the switches, which costs nothing to try first. Estimated 400 to 500
  KiB left, not measured.
- **The conversion tables are the floor.** ETC1S reaches each target by
  table lookup; the BC7 table alone is 174 KiB of source. That is the
  price of a fast transcode and not a target.

### Web Crypto (AWS-LC)

Since [web-crypto](../done/web-crypto.md), forge's crypto runs on AWS-LC
(`aws-lc-rs` =1.20.0) in every build, because `crypto` is a standard
global. The stripped release `flux` with default features (no `http`)
grew from 21,027,432 bytes on ring and p256 to 23,437,080 bytes on
AWS-LC, measured 2026-12-21 on linux x86-64 (the table is in
[module-feature-flags](../backlog/module-feature-flags.md)). Before
web-crypto that build linked almost no crypto code.

flux calls a small part of AWS-LC: the SHA digests, HMAC, ECDSA on P-256
and P-384, and the random generator. AWS-LC is a whole libcrypto (a
BoringSSL fork), and its generic key parsing (`EVP_parse_private_key`
behind `EcdsaKeyPair::from_pkcs8`, the SPKI path of `ParsedPublicKey`)
dispatches through a table of every key type it knows (RSA, DSA, DH,
Ed25519, X25519, ML-KEM, ML-DSA and their ASN.1 code), so the linker
keeps them all. That is the expected cause of most of the 2.4 MB, not a
measured one. In `http` and p2p builds the cost mostly disappears once
[ring-out-of-tls-quic-dns](../backlog/ring-out-of-tls-quic-dns.md) puts
TLS on aws-lc-rs: those builds carry AWS-LC for TLS anyway. The build
without TLS is where it counts.

- **Measure** what AWS-LC contributes, by object file or symbol group,
  in an unstripped release `flux`.
- **AWS-LC trimmed.** Build private keys only through
  `EcdsaKeyPair::from_private_key_and_public_key` and public keys only
  from SEC1 points, never through `from_pkcs8` or an SPKI parse; the
  outer DER is already ours (`spki`, `pkcs8`), the inner ECPrivateKey
  would need a reader on `der` again. Check that aws-lc-sys compiles with
  `-ffunction-sections -fdata-sections` and that the link garbage-collects
  sections, and what LTO does for the C objects.
- **RustCrypto for `forge::crypto`** (`p256`, `p384`, `ecdsa`, `hmac`,
  `sha2`, all maintained), which links only what is used. Against it: an
  `http` build then carries two crypto libraries (RustCrypto for Web
  Crypto, AWS-LC for TLS), and `forge::random` needs its own backend.

### Speech recognition

The engine cannot shrink to fit (the models are the feature), so it left
the tree and comes back as an external runtime module in the custom
runtime of an app that wants it
([speech-out-of-tree](../done/speech-out-of-tree.md)). A custom runtime is the
route for anything heavy and rare: it adds what one app needs and, once
modules are features ([module-feature-flags](../backlog/module-feature-flags.md)),
leaves out what it does not. Loading a capability on demand beside the
stock runtime stays open only if an app must reach one without a runtime
of its own.

### Build configuration

- `release-opt` is the publish profile and takes the runtime from about
  60 MB to about 40 MB; see
  [make-goals-and-dist-profile](../backlog/make-goals-and-dist-profile.md). Open
  there: verifying the darwin and Android publish builds.
- Feature unification: audit every dependency's default features the way
  rxing was (`default-features = false` plus the features named), since
  one crate's defaults are paid by the workspace.
- A runtime chooses its capabilities as lattice cargo features in its
  own Cargo.toml, the stock set by default and the player carrying all of
  them: [module-feature-flags](../backlog/module-feature-flags.md), wasm first.

## Not the goal

Shrinking by removing web-standard surface, or by swapping a
battle-tested dependency for a smaller unproven one. Reliability decides
a dependency (CLAUDE.md); size ranks the work, it does not pick the
library.
