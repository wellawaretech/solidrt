---
title: Spell out addrs in the flux module surfaces
description: Planned break before the compatibility freeze - flux:net interfaces(), flux:mdns and flux:p2p connInfo() rename `addrs`/`addr` to `addresses`/`address` (types `InterfaceAddress`, `ConnAddress`), and in the same break (decided 2026-12-09) the socket getters `remoteAddr`/`localAddr` become `remoteAddress`/`localAddress` holding the IP, beside new `remotePort`/`localPort`; a hard rename, no alias.
created: 2026-11-16
completed: 2026-12-10
---

# Spell out addrs in the flux module surfaces

## Symptom

The p2p ticket surface spells the word out: `ticket({ addresses })` and
`parseTicket(..).addresses` (okf/done/p2p-ticket-addresses.md). Three older
surfaces abbreviate it, so one module now says both `addrs` and
`addresses`:

- flux:p2p `connInfo()`: `ConnInfo.addrs` (a `ConnAddr[]`), and
  `ConnAddr.addr` in each entry. packages/flux-types/modules/p2p.d.ts;
  built in forge/src/p2p/endpoint.rs (`impl From<ConnInfo> for Value`, and
  `AddrEntry`).
- flux:mdns: a resolved service's `addrs` (the A/AAAA addresses).
  packages/flux-types/modules/mdns.d.ts; built in forge/src/mdns.rs.
- flux:net `interfaces()`: each interface's `addrs` (an `InterfaceAddr[]`).
  packages/flux-types/modules/net.d.ts; built in
  flux/src/forge_plugins/net.rs. Read by packages/cli/src/server/main.ts
  (the LAN address) and examples/screencast/src/index.tsx.

The same abbreviation sits on four socket getters: flux:net `Conn.remoteAddr`,
`Listener.localAddr` and `Udp.localAddr`, and flux:http's server websocket
`ws.remoteAddr`. flux:http already says `SocketAddress.address` for
`server.requestIP(req)`.

## Why not now

Each is an app-visible field: renaming it breaks every app that reads it,
with no compile error in plain JS. It is a surface break, to batch with
other renames or to do with a transition (both names for a while). The
compatibility freeze is that batch.

## Plan

### Decided API

One rule for every flux JS surface: the word is `address`, never `addr`.

| Module | Before | After |
| --- | --- | --- |
| flux:net | `interfaces()[i].addrs: InterfaceAddr[]` | `.addresses: InterfaceAddress[]` |
| flux:mdns | `ServiceInstance.addrs: string[]` | `.addresses: string[]` |
| flux:p2p | `ConnInfo.addrs: ConnAddr[]` | `.addresses: ConnAddress[]` |
| flux:p2p | `ConnAddr.addr: string` | `ConnAddress.address: string` |
| flux:net | `Conn.remoteAddr: string` (`"ip:port"`) | `Conn.remoteAddress: string` (IP) + `Conn.remotePort: number` |
| flux:net | `Listener.localAddr`, `Udp.localAddr` (`"ip:port"`) | `.localAddress: string` (IP) + `.localPort: number` |
| flux:http | `ServerWebSocket.remoteAddr: string \| undefined` | `.remoteAddress` |

Values, types of the values and semantics of the renamed fields do not
change. `InterfaceAddress.ip`, `.prefix`, `.family` and `ConnAddress.kind`,
`.active` stay. The three flux:net getters change form as well (decided
2026-12-09, below): the `"ip:port"` string splits into the address, the IP
alone (IPv6 without brackets), and a numeric port, as Node's `net.Socket`
and the Direct Sockets API have it. Every flux:net address is then an IP
beside a port, like `connect(host, port)`, `send(data, host, port)` and
`Datagram.host`/`.port` already are, and every `*Address` in flux means the
IP, as flux:http's `ws.remoteAddress` (the IP, or a p2p endpoint id) and
`SocketAddress.address` do. An empty `localAddress` with `localPort` 0
marks a closed listener or socket. `Conn`, `ConnInfo`
and `connInfo()` stay: they are names, not this abbreviation.

No knob or observable: this is a naming change with no runtime behaviour.

Breaking: yes, every row. A hard rename with no alias period (see Rejected).
Migration for an app is a search and replace of the left column; a
TypeScript app gets a `sol check` error at each read, because the d.ts
drops the old names. A plain JS read of an old name gets `undefined`, and
every in-repo pattern (`.flatMap(i => i.addrs).find(..)`, `.addrs.some`)
then throws a TypeError at that line.

Prior art for the socket getters: Bun's `ServerWebSocket.remoteAddress`
(flux:http follows Bun's serve shape: `requestIP`, `ws.data`,
`publish`/`subscribe`), the Direct Sockets API's
`TCPSocketOpenInfo.remoteAddress`/`localAddress` (the readable/writable
socket shape flux:net `Conn` has), Cloudflare `connect()`'s
`SocketInfo.remoteAddress`/`localAddress`, and Node's `net.Socket`. Deno
alone says `remoteAddr`/`localAddr`. For the interface list, Node's
`os.networkInterfaces()` and Deno's `Deno.networkInterfaces()` both say
`address`.

### Rust side

forge's struct fields that are the JS shape take the JS name, so each
`From<..> for Value` reads key equals field. Rust locals and methods keep
the Rust idiom (std's `SocketAddr`, `local_addr()`, `peer_addr()`):
`remote_addr()`/`local_addr()` and `let addrs` locals stay.

- `forge::net::NetInterface.addrs` -> `addresses`; `IfAddr` ->
  `InterfaceAddress`.
- `forge::mdns::ServiceInstance.addrs` -> `addresses`.
- `forge::p2p::ConnInfo.addrs` -> `addresses`; `AddrEntry` -> `ConnAddress`,
  its `addr` -> `address`.

### Steps, in order

1. forge (one commit with the rest; nothing ships between steps):
   - forge/src/net.rs: `NetInterface.addrs`, `IfAddr` and their uses in
     `interfaces()` (lines ~827-865).
   - forge/src/mdns.rs: `ServiceInstance.addrs`, the `From` key and its doc
     line (52-66), the struct literal at 278, the `iface.addrs` read at 160.
   - forge/src/p2p/endpoint.rs: `AddrEntry`/`ConnInfo` and both `From`
     impls with their doc comments (1065-1091), the builder in `conn_info`
     (1003-1027).
   - forge/src/p2p.rs re-exports `endpoint::*`, so nothing to change there.
   - Comment only: forge/src/http.rs:166 (`ws.remoteAddr`).
2. flux plugins:
   - flux/src/forge_plugins/net.rs: module doc (35), `interfaces` doc
     (487), the `Conn` doc (500), `iface_to_js` (830-850: the
     `"addresses"` key and the field read), and the three
     `#[qjs(get, rename = ..)]` getters at 559 (`remoteAddress`), 655 and
     742 (`localAddress`), each returning the `SocketAddr`'s `ip()` as a
     string, plus a `remotePort`/`localPort` getter beside each from its
     `port()` (closed: `""` and 0).
   - flux/src/forge_plugins/websocket.rs: the getter at 183
     (`remoteAddress`) and the doc at 59.
   - flux/src/forge_plugins/p2p/endpoint.rs: the `connInfo` doc (231).
   - flux/src/standards_plugins/request.rs: doc at 50.
3. Types, packages/flux-types/modules/:
   - net.d.ts: `InterfaceAddr` (188) -> `InterfaceAddress`,
     `NetInterface.addrs` (212), `Conn.remoteAddr` (236) -> `remoteAddress`
     + `remotePort`, `Listener.localAddr` (292) and `Udp.localAddr` (313) ->
     `localAddress` + `localPort`; the doc lines say "the IP" and "the
     port" (the OS-assigned one when 0 was requested).
   - mdns.d.ts: `ServiceInstance.addrs` (27).
   - p2p.d.ts: `ConnAddr` (100-106) -> `ConnAddress` with `address`,
     `ConnInfo.addrs` (227).
   - http.d.ts: `remoteAddr` (102).
4. In-repo readers:
   - packages/cli/src/server/main.ts: `lanAddressOf` (59), the two log
     lines (288, 353).
   - packages/cli/src/server/control.ts: 150 (`ws.remoteAddress`; the
     emitted JSON field is already `address`).
   - website/src/build.ts: `lanAddress` (334).
   - examples/screencast/src/index.tsx: 79, 138, 144; `ticketFor` takes
     `listener.localPort` instead of slicing the string. Not tracked in git
     today; update the local copy so it keeps running.
5. Tests:
   - flux/tests/net.test.ts: 38 (`addresses`); the `portOf(x.localAddr)`
     reads become `x.localPort` and the `portOf` helper goes. One new case:
     a connection's `remoteAddress` is "127.0.0.1" and its `remotePort` a
     number, a listener on `"::1"` reports `localAddress` "::1" (no
     brackets), and a closed listener reports `""` and 0.
   - flux/tests/p2p.test.ts: 142.
   - flux/tests/net-tls.test.ts, flux/tests/http-client.test.ts:39: the
     same `portOf` removal; flux/tests/websocket.test.ts:62,81 and
     packages/core/tests/record.test.tsx:465: `Number(...split(":").pop())`
     becomes `listener.localPort`.
   - forge/src/tests/net.rs:43, forge/src/tests/mdns.rs:77.
6. Verify:
   - `grep -rIn --exclude-dir=node_modules --exclude-dir=target -E
     '\baddrs\b|"addr"|\b(remote|local)Addr\b|ConnAddr\b|InterfaceAddr\b'
     packages flux/src flux/tests forge/src website/src` finds only Rust
     locals and Rust method names.
   - `cargo test -p forge` (the net and mdns tests),
     `cargo test -p flux --lib --features gui`, `make -C flux flux`, then
     `bun run sol test` on net, net-tls, http-client, websocket, p2p and
     mdns; `bun run sol check` at the root.

Size: mechanical, about 20 files and 50 changed lines, half of them test
reads. One sitting.

### Docs

No page under docs/, no AGENTS.md and no agents/ topic names these fields
(checked). The website reference pages come from the d.ts, so step 3 updates
them. At release, CHANGELOG "Breaking changes" takes one bullet:
"**`addrs`/`addr`/`remoteAddr`/`localAddr` spelled out** - `addresses`,
`address`, `remoteAddress`, `localAddress` in flux:net, flux:mdns, flux:p2p
and flux:http."

### Rejected

- **Both names for one release** (an alias getter or a duplicate key). The
  objects built through `forge::Value::map` are plain data, so an alias is
  a second key on every object or a different marshalling path for a
  warning getter; there is no dev/prod signal to throw in dev only; and the
  alias's removal is a second break after the freeze. Before the freeze, a
  hard rename is the cheap one.
- **Keep `addrs`, rename the ticket's `addresses` to match.** The newer
  surface, the CLI's `--tunnel-addresses`, flux:http's
  `SocketAddress.address` and every JS runtime above spell it out.
- **Only the three named fields, not the socket getters.** It leaves
  `remoteAddr` beside `addresses` in flux:net and `ws.remoteAddr` beside
  `SocketAddress.address` in flux:http, and a second break for them later.
  Decided 2026-12-09: the getters join (below).
- **Rename the Rust internals too** (`remote_addr()`, locals). Rust's own
  idiom is `addr`; only the fields that mirror a JS key move.

### Decided (2026-12-09)

- The four socket getters join this break: `remoteAddr`, `localAddr` ->
  `remoteAddress`, `localAddress`, all seven table rows in one change.
  Reason: one rule ("the word is `address`") holds only if no surface is
  left out, and after the freeze the getters could not follow; the name
  matches Bun (whose serve shape flux:http follows), Node, Cloudflare and
  the Direct Sockets API, and only Deno says `Addr`.
- The flux:net getters split in the same break: `remoteAddress` +
  `remotePort` on `Conn`, `localAddress` + `localPort` on `Listener` and
  `Udp`, the address being the IP alone. Reason: every reader in the repo
  parses the port back out of the `"ip:port"` string (three test files
  carry a `portOf` helper for it), IPv6 needs brackets in that form, the
  rest of flux:net already passes host and port apart, and after the
  rename `remoteAddress` would otherwise mean "ip:port" in flux:net and
  "IP" in flux:http. Node and the Direct Sockets API have the same split.
