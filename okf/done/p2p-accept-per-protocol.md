---
title: Route p2p accepts by protocol
description: Two concurrent accept loops on one endpoint, each for a different protocol, race on the one iroh accept queue, and the loop that takes the other protocol's connection closes it, so the dialer reads "connection lost"; serve over p2p races the same way.
created: 2026-12-06
completed: 2026-12-06
---

# Route p2p accepts by protocol

## Symptom

An endpoint created with several protocols, with one `accept(protocol)`
loop per protocol, loses streams. The dialer's read fails with
`connection lost`, and the matching accept loop never yields. With one
accept loop on the endpoint, the same exchange works. The order in which
the loops start does not matter.

```js
import { Endpoint } from "flux:p2p"
const PROTOCOLS = ["a/1", "b/1"]
let srv = await Endpoint.create({ protocols: PROTOCOLS })
let cli = await Endpoint.create({ protocols: PROTOCOLS })
let loop = async (p) => {
  for await (let s of srv.accept(p)) {
    let w = s.writable.getWriter(); await w.write("pong\n"); w.releaseLock()
  }
}
loop("a/1"); loop("b/1")            // without loop("a/1") it works
let s = await cli.connect(await srv.ticket({ addresses: "all" }), "b/1")
let w = s.writable.getWriter(); await w.write("ping\n"); w.releaseLock()
await s.readable.getReader().read() // rejects: connection lost
```

p2p.d.ts promises that each `accept(protocol)` iterator receives the
streams dialed with its protocol. An app can work around it today only by
using one protocol and routing on the first message.

## Cause

`accept_one` (forge/src/p2p/endpoint.rs) runs its own `ep.accept()` on the
shared iroh endpoint for every call. Whichever loop pulls the next incoming
connection takes it. A loop that gets a connection with the other
protocol closes it (`alpn mismatch`) and waits again. `accept_io`, which
`serve({ p2p })` uses (forge/src/http.rs), goes through the same function.
So an HTTP-over-p2p server and an `accept()` loop on one endpoint also
close each other's connections.

## Done looks like

- The script above prints `pong` for a dial on either protocol, with both
  loops running. This is a `flux/tests/*.test.ts` test.
- A forge test: two concurrent `Acceptor::next` calls on different
  protocols each get the connection dialed on their own protocol.
- `serve({ p2p })` and an `accept()` loop for another protocol on the same
  endpoint both get their connections.
- Two loops on the same protocol share its connections. Each connection
  goes to exactly one loop.
- Routing starts at `Endpoint.create` for an endpoint with `protocols`: a
  dial on a listed protocol waits in its queue until an `accept` takes it.
- `endpoint.close()` still ends every accept iteration (`done`).
- `accept(protocol)` and `serve({ p2p })` for a protocol the endpoint was
  not created with throw (dev validation, see
  dev-prod-validation-policy.md). Before, `accept` waited forever.
- A dial closed by a limit reads why: "Accept queue full", or "No stream
  opened" after `firstStreamTimeoutMs` (default 10 s, 0 for none).

## Original plan

The final design differs; see "What was done".

A router inside forge's `Endpoint`, so the plugin layer stays thin:

- The first `accept_one` or `accept_io` starts one task that pulls from
  `ep.accept()`. Starting it on first use keeps an endpoint that only dials
  as it is now: nothing accepts its incoming connections.
- Each incoming handshake runs in its own task, so a slow peer does not
  hold up the others. The finished connection goes into the queue for its
  protocol: one queue per protocol given at bind.
- `accept_one(alpn)` and `accept_io(alpn)` take from their protocol's queue
  and open the first bi-stream, as now.
- Close ends the task. The queues then drain to `None`, and the iterators
  end.
- Each queue has a private bound. A connection for a protocol that nobody
  accepts is closed when its queue is full. This is an internal ceiling,
  not a knob.

## What was done

forge's `Endpoint` runs iroh's `protocol::Router`, started at bind when the
endpoint has protocols; an endpoint that only dials starts nothing. One
handler per protocol does all its work in `on_accepting`: it waits for the
handshake and the first stream, and puts the connection into its
protocol's queue, so a dial waits there from bind on even before anyone
accepts. `Endpoint::acceptor(protocol)` hands out the queue (`None` for a
protocol not given at bind); its `next`/`next_io` replace `accept_one` and
`accept_io`, and the HTTP server's p2p accept loop takes one.

`ACCEPT_BACKLOG` bounds each queue (a full queue closes the newest
connection, reason "Accept queue full"). `ACCEPT_PENDING_MAX` bounds the
connections still in their handshake or waiting for their first stream,
across all protocols; a queued connection holds no slot. iroh's
keep-alive keeps a silent connection up, so the first-stream timeout
(`BindOptions::first_stream_timeout`, JS `firstStreamTimeoutMs`, default
10 s, 0 for none) closes one that opens no stream ("No stream opened") and
frees its slot. Each of these closes and rejections logs a warning.
`incoming_filter` is not used: a slot taken there is not given back when
the handshake fails. p2p error messages carry their causes, so a dialer
reads the peer's close reason ("connection lost: closed by peer: Accept
queue full"). `close` shuts the router down, which drops the queues'
senders, so every accept ends. `accept` and `serve({ p2p })` throw for a
protocol the endpoint was not created with.
