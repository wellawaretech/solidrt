---
title: Move the TLS, QUIC and DNS stacks off ring
description: forge's own crypto runs on AWS-LC (aws-lc-rs) since web-crypto, but every http and p2p build still compiles and links ring 0.17.14 through rustls, tokio-rustls, reqwest, rustls-webpki, rcgen, x509-parser, quinn-proto, noq-proto, hickory-proto, tokio-rustls-acme and tokio-websockets; move each onto aws-lc-rs so the tree has one maintained crypto library.
created: 2026-12-21
---

# Move the TLS, QUIC and DNS stacks off ring

## Symptom

`cargo tree -p lattice --features go -e normal -i ring` lists ring 0.17.14
under forge's TLS stack (rustls 0.23.46 on its ring provider, which
`forge::tls::provider()` builds explicitly, through tokio-rustls,
hyper-rustls and reqwest 0.13.5; rustls-webpki; rcgen 0.14.12 and its
x509-parser), iroh's QUIC (quinn-proto, noq-proto), its DNS
(hickory-proto), the relay's ACME (tokio-rustls-acme) and lattice's dev
WebSocket (tokio-websockets). aws-lc-rs is rustls's default provider, and
rustls 0.23.48 (2026-12-03, "Deprecate ring", rustls PR #3487) deprecates
`rustls::crypto::ring::default_provider()`, "because ring does not support
post-quantum algorithms": the provider `forge::tls::provider()` builds
(the tree is on 0.23.46).
Since forge::crypto, forge::random and the WebSocket SHA-1 moved to
aws-lc-rs ([web-crypto](../done/web-crypto.md)), an http or p2p build
links two crypto libraries: ring's C and assembly beside AWS-LC's, two
builds per target, and the size of both
([module-feature-flags](module-feature-flags.md)).

## Done looks like

- `cargo tree -e normal -i ring` finds nothing for lattice (default, go
  and every dist feature set), flux (default, http, p2p, p2p-relay and
  the flux Makefile's set) and runtime, on every release target.
- `forge::tls::provider()` builds rustls's `CryptoProvider` from
  aws-lc-rs, explicitly; the TLS, fetch, WebSocket, p2p and relay tests
  pass on Linux and a second desktop OS; a device run checks TLS and p2p
  on Android and iOS.
- No crate in the tree turns on a ring feature; each aws-lc-rs feature
  is named in the manifest that turns it on, with a comment, pinned
  exactly.
- module-feature-flags.md states the new sizes; THIRD-PARTY-NOTICES no
  longer lists ring.

## Involves

- First, a `cargo tree -e features -i ring` survey per feature set,
  written into this item: for each edge, the feature that pulls ring.
- rustls (`aws_lc_rs`, its default provider), tokio-rustls,
  rustls-webpki (`aws-lc-rs`), rcgen (`aws_lc_rs`), and the x509-parser
  feature rcgen turns on.
- reqwest needs no step of its own: since 2026-12-25 it is 0.13.5 on
  `rustls-no-provider`, and every client takes a forge::tls config
  (`forge::fetch`'s crate-private `reqwest_builder`), so it moves with
  `forge::tls::provider()`.
- iroh's tree: quinn-proto and noq-proto (their aws-lc-rs rustls
  features), hickory-proto (the dnssec feature iroh enables),
  tokio-rustls-acme (iroh-relay's server). Check which of these iroh
  1.7 lets forge's manifest choose, and which need an iroh release.
- tokio-websockets in lattice's `go` feature: its SHA-1 and random
  backends.
- rustls's aws-lc-rs feature turns on aws-lc-rs's `prebuilt-nasm`;
  forge's manifest leaves it off (NASM comes from the pinned MSYS2 on
  Windows). Decide whether the TLS move keeps it off.
