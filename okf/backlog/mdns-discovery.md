---
title: Service discovery through the OS - advertise and live browse, in place of our own mDNS
description: flux:mdns speaks mDNS on its own socket and gives wrong results (services that are gone, entries with no host or port, addresses that change per run, one interface asked), nothing can advertise, and the go client's Discover leaks and can hang; replace all of it with one ore facility over the OS service (Avahi, dns_sd, NsdManager, the Windows DNS-SD API), and let the player list dev servers with it.
created: 2026-08-01
---

# Service discovery through the OS - advertise and live browse, in place of our own mDNS

Rewritten 2026-12-28 after a review of all the mDNS code. The first version
of this item proposed a responder of our own in `forge::mdns`. That is
rejected, see "Why not our own responder".

## The problem

An app can look for services on the local network but cannot announce one,
so two devices that run the same app cannot find each other by DNS-SD (a
local multiplayer lobby, a companion app). The browse that exists gives
wrong results. The go client's Discover is parked: nothing advertises
`_solidrt._tcp` since the dev server moved into flux, and its button is
commented out (`apps/player/src/parts/connect-panel.tsx`).

There are two mDNS stacks today: `forge::mdns` (behind `flux:mdns`, on
`hickory-proto`, which nothing else of ours names) and the `mdns-sd` crate
(lattice, `go/discover.rs`).

## What the review found

"Probe" means reproduced on Linux on 2026-12-28 with a release `flux`,
against crafted packets, a service published through Avahi, or a network
namespace. "Read" means found in the code and not reproduced.

### `flux:mdns` (`forge/src/mdns.rs`)

| # | Finding | How |
|---|---|---|
| 1 | The correlation reads every section of every message, queries included. A query carries the asker's known answers, so a record another machine only remembers is reported as a live service. The comment in `collect_responses` says that queries carry no answers. | Probe |
| 2 | A goodbye (a record with TTL 0) is reported as a live service. | Probe |
| 3 | A reply with only the PTR record gives an instance with `host: ""` and `port: 0`. No follow-up query asks for the SRV, TXT and address records. | Probe |
| 4 | Addresses are not deduplicated and depend on which packets arrived: three browses of one unchanged service gave 5, 8 (5 unique) and 3 addresses. | Probe |
| 5 | The query leaves on the default route's interface only, although the socket joins the group on every interface. With a VPN as the default route the LAN is not asked. | Probe |
| 6 | TXT: the last of two equal keys wins and an entry with no key is kept. RFC 6763 6.4 says the first wins and an entry with no key is ignored. | Probe |
| 7 | `timeoutMs` of `NaN` or below 0, and an address that is not IPv4, give `[]` and no error. | Probe |
| 8 | With no network the query rejects; the plugin doc promises an empty array. | Probe |
| 9 | One query, no retransmission. | Read |
| 10 | No bound on the replies it collects, and none on `timeoutMs`. | Read |
| 11 | Failed group joins and a socket error during collection are swallowed, and the caller gets a short or empty list. | Read |
| 12 | No MulticastLock on Android and no multicast entitlement on iOS, and no error that says so. | Read |

The surface has two faults of its own. There is no live browse with found
and lost events. `resolve` is a reverse lookup (address to name), which is
not what DNS-SD calls resolve.

The tests do not see any of this: `flux/tests/mdns.test.ts` asserts that a
browse gives an array, and `forge/src/tests/mdns.rs` correlates one complete
reply. The network tests are not registered on macOS
([ci-macos-15-runner](../done/ci-macos-15-runner.md)).

### Discover (`lattice/src/go/discover.rs`)

| Finding | How |
|---|---|
| Dropping the `ServiceDaemon` does not stop it; it needs `shutdown()`. Each Discover leaves one thread and 6 file descriptors behind. The doc on `run` says that the drop stops it. | Probe |
| After `MAX_FAILURES` it waits for the next `ServiceResolved`. `mdns-sd` sends none for an announcement that did not change, so a server that comes back at the same address without a goodbye can leave it in "Searching...". | Probe for the missing event, read for the hang |
| It connects to the first server it hears. With several dev servers on the network the user has no choice. | Read |
| `AVAILABLE` is true on iOS, where raw multicast needs an entitlement. | Read |

The dev server listens on loopback unless it runs with `--lan`
(`packages/cli/src/server/main.ts`), so advertising has a use only there.

## Why not our own responder

Every desktop and mobile OS already runs a responder. A second one in our
process, written by us or taken from `mdns-sd`, has these problems:

- Port 5353 can be shared for multicast, but a unicast reply reaches only
  one of the sockets.
- Two responders can answer for the same `.local` host name.
- iOS needs an entitlement that Apple must approve for raw multicast.
  Registering through Bonjour does not.
- Android needs a MulticastLock.

The OS service does the probing, the renaming on a conflict, the
announcement after a network change and the goodbye. The old argument for
our own stack ("no external binary, no root") holds only on Linux, where
Avahi is a separate daemon.

## Direction

1. **One facility in ore**, with one contract and a backend per platform.
   ore, not forge: it reaches the OS on every platform (placement
   question 2). flux marshals it in `ore_plugins/`.

   | Platform | Service | Reached with |
   |---|---|---|
   | Linux | Avahi over D-Bus | `zbus`, in ore today |
   | macOS, iOS | `dns_sd` (`DNSServiceRegister`, `DNSServiceBrowse`) | a proven binding, or one thin FFI module |
   | Windows | `DnsServiceRegister`, `DnsServiceBrowse` | `windows-sys`, in ore today, with its DNS feature |
   | Android | `NsdManager` | `jni`, in ore today |

2. **`advertise`**: a service type, a port, an optional name and TXT
   attributes. It gives a handle with the name that was really registered
   (the OS renames on a conflict) and a `close()`.
3. **A live `browse`**: found, changed and lost events until the app closes
   it. An instance is reported only when its host, port and addresses are
   known.
4. **Errors, not empty lists.** No service on this machine (Linux without
   Avahi), a denied permission and no network are each an error that the
   app can tell apart. Invalid arguments throw.
5. **Remove** `forge::mdns` with `hickory-proto`, and `go/discover.rs` with
   `mdns-sd`. Remove `discover`, `canDiscover` and the `searching` state
   from `sol:dev`.
6. **Drop `services` and the reverse `resolve`.** Not every platform is
   expected to support them; the plan checks this before the cut.
7. **The dev server advertises `_solidrt._tcp` with `--lan` only**, and the
   player shows the servers it finds as a list, in JavaScript over the
   module. TXT carries what tells two servers apart (the project's name).

## First stage: a probe

The API coverage on Windows and Android is the main risk, so the probe runs
in the plan step, before the approval. On each of the two: advertise,
browse from a second machine, stop, and see the lost event. It also answers
the open points below that need a device.

## Open points

- **Android**: which API levels give TXT attributes, all addresses and more
  than one resolve at a time, and which permission the local network needs
  on current versions.
- **Windows**: the oldest version with the API, and whether it reports a
  lost service and a renamed one.
- **Linux**: `systemd-resolved` as a second backend for a machine without
  Avahi. Recommendation: Avahi only, and a clear error without it.
- **Permissions in `sol pack`**: `NSBonjourServices` must name each service
  type on macOS and iOS, and Flatpak and snap need access to Avahi on the
  system bus. The app declares its service types once, beside `uses`.
- **The module's name**: `flux:mdns` names the protocol, not what the
  module does. Recommendation: a name for the job, such as `flux:discovery`.
- **Tests**: CI needs a responder. Avahi in the Linux job covers one
  backend; the others need a device run.

## Done looks like

- An app on one device advertises a service, and an app on a second device
  sees it appear and disappear, on every platform we build for. Tools of
  the OS (`avahi-browse`, `dns-sd`) see the same service.
- A machine with no service gives an error that says so.
- Neither `forge::mdns`, `hickory-proto` as our own dependency, nor
  `mdns-sd` is in the tree.
- The player lists the dev servers that run with `--lan`, and connects to
  the one that is picked.
- The reference page, the types, the permissions table of `sol pack` and
  the guides describe it.

Related: [forge-network-gaps](forge-network-gaps.md),
[module-feature-flags](module-feature-flags.md),
[ios-target](ios-target.md),
[android-dev-server-persistence](android-dev-server-persistence.md).
