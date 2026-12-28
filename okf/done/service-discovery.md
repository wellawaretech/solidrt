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
([ci-macos-15-runner](ci-macos-15-runner.md)).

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

## What the probes showed

Run on 2026-12-28 with a small program per platform: Windows 11 (the `Dns*`
calls), an Android 12 tablet (`NsdManager`) and Linux (Avahi), on one
network. macOS 27 and the iOS 27 simulator (`dns_sd`) ran on a Mac on
another network, so they are not tested against the other three.

| Question | Answer |
|---|---|
| Do Windows, Android and Linux each see the services of the other two, with port, address and TXT? | Yes. |
| macOS and the iOS simulator | Advertise, browse, resolve and lost work, also after the advertising process was killed. The Mac resolved services of other devices on its network. The simulator uses the Mac's own service. |
| Is a lost service reported? | Yes. All three report a clean stop. Linux also saw the service go after its process was killed, on each of the three. Windows reports it as a PTR record with TTL 0, not as an event of its own. |
| Name conflict | A second name comes out, in the style of the platform: `Same(1)` on Windows, `Same (2)` on Android and macOS, `Same #2` on Linux. On Linux Avahi only reports the collision, and the client asks for the next name and registers again. |
| Is the name final after registration? | No. A service that held a name was renamed 5 s later, when another host took the name. |
| Windows: stop after a rename | `DnsServiceDeRegister` with the name that was asked for fails (9701). It needs the instance from the callback. |
| Windows: events | Raw record batches, many times over for one service. We must keep the state and derive the events. |
| Android 12: several services at once | One resolve at a time; the others fail with error 3 (already active). They need a queue. |
| Android: threads and repeats | Callbacks arrive on a thread of `NsdManager`, and one service can be found twice. |
| Android: MulticastLock | Not needed with `NsdManager`. |
| A TXT key without a value | Not portable. Android sends it as an empty value and reads both as null. |
| macOS: events | One found or lost per interface, the loopback included, and addresses per interface: one service came as three. A link-local address has its zone. |
| macOS: threads | Everything arrives on the dispatch queue we give, one call for each address, with a "more coming" flag. |
| Listing all service types | Android gives the type cut in the wrong place. By Apple's TN3179 iOS needs the multicast entitlement for it. |
| Reverse lookup, address to name | `NsdManager` has no call for it. |

One run is not explained: with three hosts claiming one name, Avahi never
listed the Windows service. Two runs with two hosts and one more with three
did not show it again.

## Decisions

1. **The OS service on every platform, in ore** (`ore/src/discovery.rs` with
   an arm per platform). flux marshals it in `ore_plugins/discovery.rs`.
   Rejected: a responder of our own, and `mdns-sd`, for the reasons above.

   | Platform | Reached with | New dependency |
   |---|---|---|
   | Linux | Avahi over D-Bus, `zbus` | none |
   | Windows | `windows-sys`, the feature `Win32_NetworkManagement_Dns` | none |
   | Android | `NsdManager` by `jni`, with a listener class in the runner | none |
   | macOS, iOS | `dns_sd` in libSystem, one thin FFI module of our own | none |

   For Apple no crate meets the dependency rule: `async-dnssd` had its last
   release in 2024, `astro-dnssd` has few users (106,000 downloads in six
   years), `dns-sd-native` is from 2026 and only registers.
2. **The module is `flux:discovery`.** It names the job, as `flux:wake` and
   `flux:notify` do. `flux:mdns` goes, with `services` and the reverse
   `resolve`: the table shows that neither can work everywhere.
3. **The surface:**

   | Call | Gives |
   |---|---|
   | `advertise({ type, port, name?, txt?, timeoutMs? })` | `Promise<Advertisement>`, when the OS has registered it |
   | `Advertisement.name` | the name it has now |
   | `Advertisement.onRename(callback)` | a function that removes the callback |
   | `Advertisement.closed` | a promise: resolves after `close()`, rejects when the OS ended it for good |
   | `Advertisement.close()` | `Promise<void>`, when the goodbye is handed to the OS; a second call gives the same promise |
   | `browse(type, { maxServices?, timeoutMs? })` | `Promise<Browser>`, when the OS listens; the services come after that |
   | `Browser.services` | the services that are there now, sorted by name; empty at first, and after `close()` |
   | `for await (let event of browser)` | `{ kind: "found" \| "changed" \| "lost", service }` |
   | `Browser.close()` | `void`, as `Listener.close()`; it ends every loop |

   A `Service` is `{ name, type, host, port, addresses, txt }`. The async
   iterator is the shape of `Listener` in `flux:net`; the current set beside
   the changes is the shape of Apple's `NWBrowser`; `closed` is the shape of
   `WebTransport.closed` (nobody has to handle it). Without `name` the
   device's name is used: the one Avahi and `dns_sd` use, the computer name
   on Windows, the device name setting on Android.

   **There is no event queue.** Each loop keeps what it has reported and
   compares that with the services that are there now. So a loop starts with
   a "found" for each service that is there, two loops do not take events
   from each other, a slow loop gets the latest state once, and the memory
   is bound by `maxServices`.

   Rejected: an answer after a timeout, as `browse` gives today, because it
   cannot report a lost service. Left out: a call that changes the TXT of a
   running advertisement. Windows and Android have none, so it would be a
   lost and a found there; an app closes and advertises again.
4. **A service appears once it can be used**: with a port and at least one
   address. The state table below decides it. Addresses are IPv4 first; a
   link-local IPv6 address carries its zone or is left out. A key with no
   value reads as `""`; of two equal keys the first wins.
5. **An app sees its own service** in its browse, as every platform reports
   it. The docs show how to leave it out by `Advertisement.name`.
6. **Errors.** `Flux.availability("discovery")` is a new facility: "unknown"
   on Linux until Avahi answers, "unavailable" without it. A call where it
   is unavailable rejects with `NotSupportedError`, a denied permission with
   `NotAllowedError`, no answer in `timeoutMs` with `TimeoutError`, and a
   wrong type, port, name (63 bytes) or TXT entry (255 bytes) with a
   `TypeError`. `Flux.permission` gets no new name: no platform we target
   has a permission for it that an app can read today.
   When the service of the OS restarts, ore registers and browses again: the
   services are lost and found again, and no loop ends.
7. **The app declares its types** in package.json,
   `solidrt.discovery: ["_mygame._tcp"]`. The way to the engine is the way of
   `uses`: `PROJECT_KEYS` and both manifest writers, `Manifest.discovery`,
   the payload and the go store, and a call into flux beside
   `exclude_capability`. An isolate gets the list of its parent. In a
   project without the key the facility is excluded, as with
   `"notify": false`: it reads "unavailable" and a call rejects with
   `NotSupportedError`. A type that is not in the list rejects
   the same way and the message names the key. A file with no project has no
   check. `sol pack` and `sol run --ios` write the types to
   `NSBonjourServices`. The key with `"internet": false` is a config error.
8. **Tests.** Under `sol test` the discovery stays in the engine: an
   `advertise` is visible to a `browse` of the same test, and nothing
   reaches the network, as `flux:notify` does it. The Linux CI job installs
   and starts Avahi, pinned and in `TOOLCHAIN.md`, and its test fails, not
   skips, when Avahi is absent. The other arms run on a device.
9. **The dev server advertises `_solidrt._tcp` with `--lan` only.** TXT
   carries the project's name; the service is named after the computer. The p2p ticket stays
   out: whoever holds it can connect. It prints the name it has, and
   `--no-discovery` turns it off. Where discovery is unavailable the server
   runs on and prints one line. `go/discover.rs`, `mdns-sd`, and
   `discover`, `canDiscover` and `searching` in `sol:dev` go.
10. **The player has a "Nearby" card on its Connect screen**, above the
    manual address, on every platform, in JavaScript over `flux:discovery`.
    It lists the servers by project, computer, address and port while the
    screen is open; the names come from a peer, so they are cut to a length
    and shown without control characters. A press connects to the address
    that is shown, as the manual card does. It never connects
    by itself, also with one server in the list: any machine can announce
    itself under any name, and a connection runs its code. An empty list
    says to start the server with `--lan`. Where discovery is unavailable
    the card is not there. The player's own `Info.plist` names
    `_solidrt._tcp`.

Approved by the maintainer on 2026-12-28, with the runs on the Windows PC,
the tablet and the Mac mini.

## The state table

One pure table in ore, the same for every arm. The key is the name and a
scope: one interface and one address family.

| Fact from an arm | Effect |
|---|---|
| seen (name, scope) | the arm starts to resolve; nothing is shown |
| record (name, scope, host, port, addresses, TXT) | replaces the record of that scope |
| record gone (name, scope) | removes the record; the scope stays |
| gone (name, scope) | removes the scope |

What is shown for a name follows from its records. The newest record decides
the host and the port. A record with another host or port gives no address:
it is an older owner of the name. A loopback record counts only when there
is no other. No usable record means not shown. A name that starts to show is
"found", one that stops is "lost", and any other difference is "changed".

| Arm | Seen and gone | Record, and where a change comes from |
|---|---|---|
| Linux | `ServiceBrowser` | a `ServiceResolver` that stays open; its failure is "record gone" |
| Windows | the PTR records of the browse batches, TTL 0 is gone | a standing query for the TXT record, and `DnsServiceResolve` for host, port and interface (see Findings) |
| Apple | `DNSServiceBrowse` | `DNSServiceResolve` and `DNSServiceGetAddrInfo` that stay open |
| Android 34 and later | `discoverServices` | `registerServiceInfoCallback` |
| Android before 34 | `discoverServices` | `resolveService` again every 15 s for each service that is shown, and at each repeated "found" |

The need for this is in the probe with three hosts: Avahi never removed the
loopback entry of a service that had lost its name, and Android 12 kept the
port of the old owner for 12 s, until the name was gone.

## Lifetime rules

- **An OS callback gets an id, never a pointer.** The id is looked up in a
  table under a lock; a late callback finds nothing and does nothing. The
  Windows browse callback comes once more after a cancel (status 1223), and
  Android reports "stopped" and "unregistered" after the request.
- **Windows**: the request and its strings live until the last callback. The
  instance of the register callback is kept for the deregistration and freed
  after it.
- **Apple**: one shared connection and one queue. A `DNSServiceRef` is
  deallocated on that queue only.
- **Android**: one resolve at a time for the whole process, with a timeout,
  so one silent service does not stop the others. A listener is used once.
- **The engine's session owns its advertisements and browsers.** When the
  engine ends (a dev reload, another app in the player, an isolate that is
  done) they are closed, so a reloaded app gets its name back. At the exit
  of the process the OS says goodbye for us, as the kill probes showed.

| Limit | Default | Knob |
|---|---|---|
| Services of one browser | 256 | `maxServices`; more are left out with one warning |
| TXT of one received service | 64 entries, 8 KiB | none, internal |
| Start of an advertise or a browse | 10 s | `timeoutMs` |
| One resolve on Android | 5 s, then the next in the queue | none, internal |

## Not tested

- macOS or iOS against another platform. That needs a Mac on the same
  network as the other machines.
- Android 14 and later against another machine: those versions ran in an
  emulator only, which has a network of its own.
- A restart of mDNSResponder itself. The lost connection was forced from our
  side.
- The CI jobs on GitHub's machines. The Avahi script ran in a container with
  Ubuntu 24.04; whether multicast works on the hosted Windows and macOS
  runners shows with the first run.
- The local network permission of macOS and iOS: a program started over ssh
  is exempt, and the simulator showed no question. The prompt, the answer
  "no" and a type that `NSBonjourServices` does not name need an app on a
  real device with somebody at its screen. Until then the Apple arm maps
  the documented errors, and this stays on the list of
  [ios-target](../backlog/ios-target.md).

## Known limits, for the docs

- A device that loses power or leaves the network sends no goodbye. It can
  stay listed until its records expire (the PTR record has 75 minutes).
- On Linux it needs a running Avahi.
- Android before API 34 gives one address per service.
- An app that targets Android 17 (API 37) needs the runtime permission
  `ACCESS_LOCAL_NETWORK` for all local network use, sockets included. The
  runner targets 36, where `INTERNET` covers it. That belongs to the move to
  37, not to this item.

## Order of work

1. ore: the contract, the state table with its tests, the in-engine session,
   and the Linux arm.
2. `flux:discovery`: the plugin, the types, the flux tests, the availability
   facility, the declaration from package.json to the engine and its
   isolates, the reference page and the guides.
3. The change probes, then the Windows arm and the Android arm, each run
   against Linux.
4. The Apple arm, run on a Mac and in the iOS simulator.
5. The dev server and the player's card.
6. `sol pack` and `sol run --ios`; the permissions table (Flatpak: Avahi on
   the system bus). The Linux CI job.
7. The removal, when every arm has passed: `forge::mdns` and
   `hickory-proto` (and the comment on `url` in `forge/Cargo.toml`, the doc
   in `forge/src/net.rs`), `flux:mdns` with its types and tests,
   `go/discover.rs` and `mdns-sd`, `DevCmd::Discover`,
   `ConnState::Searching`, `discover` and `canDiscover` in `plugins/dev.rs`
   and `dev.d.ts`, `searching` in the player, the exception in
   `okf/design/platform-layering.md`, `module-feature-flags`, the index
   pages.

The hardest requirement is one meaning of found, changed and lost over four
services that report differently. It is settled by the state table in ore:
each arm only feeds it facts (a name seen, a name gone, a resolved record),
and the table alone makes the events. It is tested without a network, with
the sequences the probes recorded.

## Done looks like

- An app on one device advertises a service, and an app on a second device
  sees it appear, change and disappear, on every platform we build for
  (within 15 s for a change on Android before 34).
  `avahi-browse` and `dns-sd` see the same service.
- A rename by the OS reaches the app, and `close()` after a rename removes
  the service.
- A machine with no service gives an error that says so.
- `forge::mdns` and `mdns-sd` are gone, and `hickory-proto` is no dependency
  of ours.
- The player lists the dev servers that run with `--lan` and connects to
  the one that is picked.
- The reference page, the types, the permissions table of `sol pack` and
  the guides describe it.

Related: [forge-network-gaps](../backlog/forge-network-gaps.md),
[module-feature-flags](../backlog/module-feature-flags.md),
[ios-target](../backlog/ios-target.md),
[android-dev-server-persistence](../backlog/android-dev-server-persistence.md).

## Review of the plan

Reviewed on 2026-12-28 by a fresh agent (Fable), before any code: "ready
after the listed fixes". The state table, the lifetime rules, the limits,
the way of the declaration and the CI step are the result. It also
found that the plan said more than the saved outputs show: the rename on
macOS was seen (two services on one Mac, with different ports), but its
output was not kept, so it is run again with the Apple arm.

## Findings

What the build showed that the plan did not know. Each one was seen on a
machine, not only read.

**Linux**

- Avahi 0.8 sends the answer of a resolver directly after the reply of
  `ServiceResolverPrepare`, before `Start`, when it knows the answer already,
  and does not send it again. A subscription to the path of the resolver
  misses it, so a service that was there before the browse was never found.
  Avahi 0.9 fixes it (its commit 9f8780384, "Emit the ServiceResolver
  Found/Failure signals at the correct time"). Ubuntu 24.04 has 0.8; a
  machine with 0.9 does not show the fault. One subscription for all
  resolvers is made before the first of them, and `ore/src/discovery/routes.rs`
  sorts the signals by path.

**Windows**

- A dot in a service name splits the name into DNS labels, on the wire, so
  other platforms do not find the service. A name we advertise gets `-` for
  each dot. The dotted names of others are found and shown as they are.
- A name with a letter outside ASCII comes back in lower case. The arm
  lowers it before it registers, so `Advertisement.name` is the name that
  others see.
- `DnsServiceResolve` cuts an attribute at its second `=`. The attributes
  come from a standing query (`DnsStartMulticastQuery`) instead, which also
  reports a change at once. The resolve gives host, port and interface only.
- Our service keeps its name when another host claims it later. The other
  platforms rename.
- A registration that is still probing is stopped with
  `DnsServiceRegisterCancel`; a deregistration needs an instance that is
  built again with the name of now.
- A registration that follows a withdrawal of the same name at once got the
  name with a number, in two ways: while the withdrawal ran, and, less often,
  just after it, because Windows heard its own last announcement come back
  and took it for another host's. So a registration waits for the withdrawal
  and for one probe interval (250 ms) more. This is what a dev reload does.
- The last callback of a standing query (status 1223) comes before the call
  that stops it returns; a second stop gives status 87.

**Android**

- Before API 34 a resolve of a service that is gone never answers, and the
  next one fails for as long. Resolves run on an `NsdManager` of their own
  that is replaced after the timeout.
- A silent name is asked again less often each time, so a network full of
  stale names does not hold up the live ones. After about two hours it is
  not asked for again until it is seen again.
- Android 12 takes 10 requests for each `NsdManager` and refuses the next
  (error 4); Android 15 took 221 at once. Before 15 the arm opens another
  one for each 10.
- Each `NsdManager` that was left keeps a thread for the life of the process.
  Before Android 13, one more request, refused on that thread, ends it. From
  13 on `NsdManager` can come with a system update, and the newer one (15)
  refuses nothing and answers on a thread that the whole process shares. So
  there the thread stays, a few for each silent name.
- Android 12 reports a rename late: after it said that the first name was
  registered.
- `NsdServiceInfo.getHostname` exists from API 36 only; the call ended the
  app on Android 15. `Service.host` is therefore `string | null`, and null before Android 16.
- A service is shown only once its attributes are known, so nobody sees one
  with an empty `txt` that fills later.

**macOS and iOS**

- On a conflict the registration answers with the asked name first, and the
  new name follows after about 4 s, through `onRename`. A name that another
  host claims later is renamed the same way.
- When the connection to mDNSResponder ends, the arm registers and browses
  again after 1 s: lost at once, found again, and no loop ends.

**All platforms**

- Limits on what a peer can fill: 256 names a browser (`maxServices`), 1024
  names that wait for room, 16 addresses, 64 TXT entries and 8 KiB of TXT a
  service. A name past the 256 is not dropped: most platforms report a name
  once, so it waits and is taken in when another goes.
- `Session::rename_local` and `fail_local` let a test do what only the OS
  does. `flux/tests/discovery.rs` uses them.

**The dev server and the player**

- The name of the service is the computer's name on every platform, so the
  plan's second attribute with the computer's name said the same thing twice.
  Only `project` is left.
- The player is a project with a manifest when it is served, so it declares
  `_solidrt._tcp` in its package.json as any app does.
- `--no-discovery` is an error without `--lan`: there is nothing to turn off.

**Tested.** The same integration test (`ore/tests/discovery.rs`) passes on
Linux, Windows 11 and macOS, and its steps in a small app on Android 12 and
in an Android 15 emulator. On the desktop the real player listed a real
server, dropped it when the server stopped, listed it again after the
restart, and a press connected.
