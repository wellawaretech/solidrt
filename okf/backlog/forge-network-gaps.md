---
title: Networking gaps in forge - IPv4-only UDP and ICMP, no cookie jar, no proxy setting, no DNS lookup, no WebSocket compression
description: UDP sockets bind 0.0.0.0 and ICMP echo is IPv4 only, fetch keeps no cookies between requests, a proxy can only come from reqwest's environment defaults, an app cannot resolve a host name, and WebSocket has no permessage-deflate; fill each, and record HTTP/3 as not built.
created: 2026-12-23
---

# Networking gaps in forge - IPv4-only UDP and ICMP, no cookie jar, no proxy setting, no DNS lookup, no WebSocket compression

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
Missing 5. Filed by the triage of 2026-12-23. Landed since the review:
`redirect: "manual"` in fetch (5e0d6ea2). mDNS advertising is
[service-discovery](../plans/service-discovery.md).

## Findings

1. **UDP and ICMP are IPv4 only** (`forge/src/net.rs`: `udp_bind` binds
   `Ipv4Addr::UNSPECIFIED`; the echo doc says "IPv4 only"). On an
   IPv6-only mobile network a LAN protocol or a reachability probe fails.
2. **No cookie jar.** A session cookie from a login response is not sent
   on the next request unless the app copies the header.
3. **No proxy configuration.** reqwest reads the environment; an app
   cannot set a proxy, and by "The host decides" a library reading the
   environment for behaviour is itself a finding
   ([host-decides-exit-and-policy](host-decides-exit-and-policy.md)).
4. **No DNS lookup for apps** (`lookup_host`).
5. **No permessage-deflate** on WebSocket (documented in
   `forge/src/http.rs`); chatty JSON protocols pay for it on mobile data.
6. **Proxy, cookie and environment reads are policy**: each default that
   stays implicit needs its knob and its observable.

## Not built, recorded

HTTP/3: reqwest's support is behind an unstable flag, and the dependency
rule excludes pre-release software. Revisit when it is stable.

## Prior art

Node (`dgram` with `udp6`, `dns.lookup`), Deno (`Deno.resolveDns`,
`Deno.createHttpClient({ proxy })`), the fetch standard's `credentials`
modes for the jar, RFC 7692 for the extension.

## Done looks like

- A UDP socket binds a family the caller names, and the echo takes an
  IPv6 address.
- `fetch` has a jar the app turns on and can read, with `credentials`
  keeping the standard's names; off stays the default, documented.
- A proxy is an option on the client, the environment read is the host's
  choice, and what was used is readable.
- `flux:net` resolves a name to its addresses, with a timeout.
- permessage-deflate negotiated on client and server, with its window
  bounds named, or recorded as left out with the measured reason.
- The socket tests run on a second desktop OS before the review.
