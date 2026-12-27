---
title: flux:ssh - an SSH client in the runtime
description: Done 2026-12-27 - flux:ssh is an SSH client over a forge::ssh core on the russh crate (which the maintainer accepted as an exception to the single-publisher rule), the same on every target - commands and shells in the shape of flux:subprocess, streams in the shape of flux:net, an explicit host key, key generation; write of flux:fs takes private; before, an app reached another machine over SSH only through the ssh program, which iOS forbids and Android does not have.
created: 2026-12-26
completed: 2026-12-27
---

# flux:ssh - an SSH client in the runtime

## Symptom

An app that runs a program on another machine (an embedded Linux device on
the LAN, a server) and exchanges binary data with it has one way today:
`command("ssh", [...])` of `flux:subprocess`.

- iOS lets no app start a process, and Android has no `ssh` program.
- On the desktops the app depends on what is installed, on the user's
  `~/.ssh/config`, and on prompts it cannot answer.
- Every failure (host down, wrong key, refused login) is an exit code 255
  and a line of text on stderr.

## The hardest requirement

**One slow reader stops nothing else, and a session always ends.** A session
carries several commands, and a command carries stdout and stderr in one
flow-control window (RFC 4254, section 5.2: the window counts extended data
too). A subprocess has two pipes and does not have this problem, and code
written for a `Child` will meet it here.

The mechanism, checked against russh 0.67.1 in its source and with a probe
(client, in-process server, OpenSSH):

- **Reading is the credit.** russh returns window to the peer when a message
  is taken out of a channel, and at no other time. forge takes a message out
  only while its own stdout buffer has room. One message can hold a whole
  window, and the credit for it goes back when it is taken. The unread stdout
  of one command is thus at most `maxUnreadStdout` plus two windows
  (`SSH_WINDOW_BYTES`): one in forge's buffer, one in russh's queue.
- **An unread stderr stalls stdout once, for `SSH_STDERR_WAIT_MS`.** Past
  `maxUnreadStderr` stdout waits with it, at most that long after the last
  read. A stderr that the app does read, only slower than the network, is
  thus backpressure. After the wait the stream gives what it holds and then
  errors, later bytes are dropped, and stdout goes on. An error, not silent
  loss.
- **An unread stdout is backpressure.** The remote program waits. russh keeps
  both streams of a channel in one ordered queue, so stderr behind a held
  stdout is held too. `stdout.cancel()` drops stdout instead and frees the
  window.
- **The exit status does not use that queue.** forge takes it from russh's
  handler callbacks (`exit_status`, `exit_signal`, `channel_close`), so
  `status()` settles while stdout is held.
- **Another channel, and the keepalive, go on** while one is held. russh does
  this itself, with one exception: each control message takes a slot in the
  held channel's queue, and the session loop waits for a free one. A correct
  server fills these slots too: it answers stdin with window adjusts. 32 MiB
  of stdin to a server with a 64 KiB window gave 512 of them, and russh's
  default of 100 slots stopped the session. So forge has
  `SSH_CHANNEL_SLOTS` slots, and it holds back stdin while more than
  `SSH_ADJUST_BACKLOG` adjusts are unread. Only a server that floods a held
  channel stalls its own session.
- **So ending a session never depends on russh's loop.** forge owns the
  transport under russh, with a switch that makes its reads and writes fail.
  `close()`, `signal`, `timeoutMs`, the keepalive bound and the engine
  teardown trip it. russh's own `Handle::disconnect` is the polite path only.

The transport is needed for four more faults of russh alone:

| Case | russh alone | With the transport |
|---|---|---|
| The connect is dropped during the key exchange | The socket stays open (seen 4 s later) | It closes at once |
| The link dies during a write | The keepalive timer does not run; only the OS timeout ends it | A write without progress for the keepalive time fails |
| Large writes on Windows | The kernel takes the whole write | `forge::wire::BoundedWrite`, as every other writer |
| Both sides write at once | russh does not read during a write. A server that does the same waits for the client, and the client for the server (64 MiB through an echo server stopped at 0) | It reads ahead while a write waits, up to the credit it gave out |

russh's `inactivity_timeout` is not the fix for the second: it also counts
the time spent in the app's host key function.

## API

```ts
declare module "flux:ssh" {
  export function connect(host: string, options: ConnectOptions): Promise<Session>
  export function connectOver(stream: Conn | P2pStream | SshStream, options: ConnectOptions): Promise<Session>
  export function generateKey(options?: GenerateKeyOptions): GeneratedKey
  export function parsePrivateKey(key: string, options?: { passphrase?: string }): Promise<KeyInfo>
  export function quotePosix(args: string[]): string
  export const defaultAlgorithms: AlgorithmLists
  export const supportedAlgorithms: AlgorithmLists

  type ConnectOptions = {
    username: string
    auth: Auth | Auth[]
    hostKey: HostKeyPin | HostKeyPin[] | ((key: HostKey) => boolean | Promise<boolean>)
    port?: number                       // 22; connect() only
    timeoutMs?: number                  // 10000
    keepAlive?: { intervalMs: number; maxMissed: number } | false  // 15000, 3
    waitForKilledMs?: number            // 1000
    algorithms?: Partial<AlgorithmLists>
    signal?: AbortSignal
  }

  type Auth =
    | "none"
    | { password: string }
    | { privateKey: string; passphrase?: string }
    | { keyboardInteractive: (challenge: Challenge) => string[] | Promise<string[]> }
  type Challenge = {
    name: string
    instructions: string
    prompts: { text: string; echo: boolean }[]
  }

  type HostKeyPin = { fingerprint: string; type?: string }
  type HostKey = { type: string; fingerprint: string; publicKey: string }

  type AlgorithmLists = { kex: string[]; hostKeys: string[]; ciphers: string[]; macs: string[] }
  type NegotiatedAlgorithms = {
    kex: string
    hostKey: string
    cipherIn: string
    cipherOut: string
    macIn: string | null                // null: the cipher authenticates
    macOut: string | null
    strictKex: boolean                  // false: a server without the Terrapin fix
  }

  class Session {
    readonly remoteAddress: string | null       // null over a stream
    readonly hostKey: HostKey
    readonly authMethod: "none" | "password" | "publickey" | "keyboard-interactive"
    readonly algorithms: NegotiatedAlgorithms
    readonly banner: string | null
    readonly closed: Promise<{ error: SshError | null }>
    command(line: string, options?: CommandOptions): RemoteCommand
    shell(options?: ShellOptions): Promise<RemoteChild>
    subsystem(name: string, options?: UnreadLimits): Promise<RemoteChild>
    connect(host: string, port: number): Promise<SshStream>
    close(): void
  }

  type UnreadLimits = {
    maxUnreadStdout?: number            // 1 MiB
    maxUnreadStderr?: number            // 1 MiB
  }
  type Pty = { cols: number; rows: number; term?: string }  // "xterm-256color"
  type ShellOptions = UnreadLimits & { env?: Record<string, string>; pty?: Pty }
  type CommandOptions = ShellOptions & {
    stdin?: string | Uint8Array
    timeoutMs?: number
    encoding?: "buffer" | "utf8"
    maxOutputBytes?: number             // output() only; 64 MiB
  }

  type RemoteStatus = { code: number | null; signal: string | null; success: boolean }
  type RemoteOutput = RemoteStatus & {
    stdout: string | Uint8Array         // Uint8Array with encoding "buffer"
    stderr: string | Uint8Array
  }

  type RemoteCommand = {
    line: string
    output(): Promise<RemoteOutput>
    spawn(): Promise<RemoteChild>
  }

  type RemoteChild = {
    stdin: WritableStream<string | Uint8Array>
    stdout: ReadableStream<Uint8Array>
    stderr: ReadableStream<Uint8Array>
    kill(signal?: SignalName): void     // the names of flux:process
    resize(cols: number, rows: number): void
    status(): Promise<RemoteStatus>
  }

  class SshStream {                     // the shape of flux:net's Conn
    readonly readable: ReadableStream<Uint8Array>
    readonly writable: WritableStream<string | Uint8Array>
    close(): void
  }

  class SshError extends Error {
    readonly code:
      | "unreachable" | "timeout" | "host-key" | "algorithms" | "key" | "auth"
      | "protocol" | "disconnected" | "refused"
    readonly authMethods?: string[]     // "auth": what the server still accepts
    readonly hostKey?: HostKey          // "host-key": what it presented
    readonly serverAlgorithms?: string[]  // "algorithms": its list for the class with no match
    readonly keyProblem?: "encrypted" | "passphrase" | "format"  // "key"
  }

  type KeyType = "ssh-ed25519" | "ecdsa-sha2-nistp256"
  type GenerateKeyOptions = { type?: KeyType; comment?: string }
  type GeneratedKey = KeyInfo & { privateKey: string }
  type KeyInfo = { type: string; publicKey: string; fingerprint: string }
}
```

### Connection

| Item | Contract |
|---|---|
| `hostKey` | Required, no default. It is checked before any login data leaves the device. The function is for a first connection; the app stores `session.hostKey` and passes it as the pin from then on. |
| `fingerprint` | `SHA256:` and unpadded base64, as `ssh-keygen -l` prints it. Another form throws. |
| A pin with `type` | Only that key type is offered. Without it, a server with several keys can present another one than the pinned one after an update of either side, and a correct server looks like an attack. OpenSSH orders its offer by `known_hosts` for this reason. |
| `type` of an RSA key | `ssh-rsa`, the key format (RFC 4253, 6.6). The offer is then `rsa-sha2-512` and `rsa-sha2-256`; the SHA-1 signature, also named `ssh-rsa`, only when `algorithms.hostKeys` lists it. |
| Several pins | The offer is the union of their types. With `algorithms.hostKeys` too it is what both hold; nothing left throws. |
| A server without a key of a pinned type | Rejects with `host-key`, without `hostKey`. A server that has a key of the type and signs with it only in a way that was not offered (SHA-1) rejects with `algorithms`: the app can list the name. |
| An RSA host key over 8192 bits | Rejects with `host-key`, without `hostKey`, and the message says that the key cannot be checked: the `rsa` crate verifies no larger one. A pin with another `type` connects when the server has a key of that type. |
| Rekey | The server must present the same key again, or the session closes with `host-key`. |
| `auth` | Tried in order. After a partial success the next entry continues. `session.authMethod` is the last one. |
| `keyboardInteractive` | One answer for each prompt; another count rejects with a `TypeError`. A request without prompts (OpenSSH with PAM sends one after the password) is answered by forge. When it has text, the function gets it first with `prompts: []`, and its answer is not used. |
| Keys | Read: OpenSSH, PKCS#8, PKCS#1, SEC1 and PPK. Encrypted: OpenSSH, PKCS#8, PPK, and PKCS#1 with AES-128-CBC (what `ssh-keygen -m PEM` writes). Another encryption rejects with `format` and names `ssh-keygen -p`, which rewrites the key. A passphrase for a key without one is not used. Written: OpenSSH, with `publicKey` as an `authorized_keys` line. A key that does not read rejects with `key`, before the connection opens. An RSA key over 8192 bits is `format`. So is a key whose passphrase costs too much to check: the bounds are at about 5 s on a desktop, far over what `ssh-keygen`, OpenSSL and PuTTY write. |
| Several encrypted keys | The process decrypts one at a time, so their memory does not add up. The others wait. |
| `timeoutMs` | Covers the name lookup, TCP, the handshake and the login, without the time spent in the app's own functions. It starts after the keys of `auth` are read. |
| `signal` | Rejects with the signal's reason and closes the socket, in every phase, at once. The read of a key that is under way goes on to its own end in the background, and its result is dropped. |
| `keepAlive` | Closes the session with `disconnected` after `maxMissed` unanswered probes. It also bounds a write: one without progress for `intervalMs * (maxMissed + 1)` ends the session. `false` turns both off, and then nothing bounds a dead link. |
| `waitForKilledMs` | The most time that `output()`, `spawn()`, `shell()` and `subsystem()` wait for the programs that were killed before them, from the last kill on. 0: they do not wait, and a server can refuse them (`refused`). OpenSSH did not run what it refused; Dropbear 2022.83 can have run it ("Platform facts to document"). It does not change how long the channel of the killed program stays open (`SSH_KILLED_LINGER_MS`). The wait ends when that channel is gone, so more than 1000 has an effect only when the server is slow to answer. |
| `connectOver` | The stream is spent at once, as with `startTls`. `session.close()` closes it. A session over a `P2pStream` waits while JavaScript runs on a host with one thread (the `flux` binary, an isolate, a windowless run); over the two others it does not. |
| `closed` | Always settles; `error` is `null` after `close()`. A connection lost during the login is `disconnected`, not `auth`. |
| `close()` | `closed` settles at once. The socket stays for at most 250 ms more, so the server gets the goodbye also when it is still sending. `signal`, `timeoutMs` and a dead link close it at once. |
| A dropped `Session` | Closes, as a dropped `Conn` does. A `RemoteChild` or an `SshStream` of it keeps it open. |
| `banner` | The server's text before the login (RFC 4252, 5.4), cut at `SSH_BANNER_MAX_BYTES`. |
| Reconnect | Never automatic. The app decides on `closed`. |
| The app's own functions | One that throws or rejects gives `connect` its own error. An answer of another type rejects with a `TypeError`. A server that goes while the function runs ends the login with `disconnected`: forge reads ahead then, since russh does not. What the function does after that goes nowhere. |
| A wrong option | A `TypeError`, thrown by the call and not by its promise. It names the option and never shows the value. A bound or a time is a positive integer or `Infinity`. |
| `remoteAddress` | The IP alone, as in `Conn`. |
| `Session`, `SshStream`, `SshError` | Classes for `instanceof`. Their constructors throw, as that of `Conn`. |
| Prompts, files, environment | The runtime asks the user nothing. It reads no `~/.ssh`, no agent and no environment variable. |
| Secrets | No error and no log line holds a password, a passphrase or key text. forge wipes its own copies after use. russh makes a copy of a password and does not wipe it. |
| Socket | `TCP_NODELAY` is on. |

### Commands

| Item | Contract |
|---|---|
| `line` | The remote shell reads it. `quotePosix` quotes values for a POSIX shell; it is a separate call because the remote shell can be another one. |
| Opening | `spawn()`, `shell()`, `subsystem()` and `connect()` reject with `timeout` when the server does not answer in `SSH_OPEN_TIMEOUT_MS` (10000), and with `refused` when it says no. A server limits the open channels of a session (OpenSSH: 10). |
| `env` | Most servers refuse variables they do not list, and Dropbear refuses all. A refusal rejects with `refused` and names the variable. |
| `pty` | Off: the bytes arrive unchanged. On: a terminal, with stderr inside stdout. `resize()` without it throws. `shell()` without it is a shell on plain streams. |
| `stdin` | A write waits while the window is full, and while a held stdout keeps `SSH_ADJUST_BACKLOG` window adjusts unread. `close()` sends EOF and the streams stay readable. |
| `stderr` | One that is full and not read holds stdout back for `SSH_STDERR_WAIT_MS` (2000), once. Then it gives what it holds and fails with an `Error` that names `maxUnreadStderr`, and stdout goes on. An app that wants no stderr calls `stderr.cancel()` at the start: nothing waits then. |
| `kill()` | Asks the server for `SIGKILL`, after the signals that were asked before, and ends the app's side at once: `status()` settles, the streams end, and a write that waits or comes later rejects with `refused`. The session stays open. A program that does not end gets a second `SIGKILL` after half of `SSH_KILLED_LINGER_MS`, and the runtime closes the channel after all of it. The next program of the session waits for that, for `waitForKilledMs` at most ("Closing", section 4). A program whose end the server reported gets no signal. SSH does not promise that the program ends. |
| `kill("SIGTERM")` | Sends the signal request, which a server may ignore. Dropbear loses one that comes before the program runs: wait for its first output. A name outside RFC 4254, 6.10 (`SIGSTOP`, `SIGCONT`) throws. After the server reported the end it does nothing. `status()` reports the same names. A signal still goes out when `kill()`, `session.close()` or the drop of the child follows at once. |
| `status()` | Settles when the server reports the exit. `{ code: null, signal: null, success: false }` after `kill()`, after the `timeoutMs` of `spawn()`, and for a channel closed without a report. Dropbear reports the exit after it sent the last output, so there an unread stdout larger than the window holds it back. |
| `output()` | Rejects with `timeout` when `timeoutMs` has passed since the call: the time to open the channel and to start the program counts. Rejects with an `Error` when stdout or stderr passes `maxOutputBytes` (Node's `maxBuffer`, which counts each one too). In both cases the program is killed as `kill()` does it. It closes `stdin` after the option's bytes; `spawn()` leaves it open. |
| `timeoutMs` with `spawn()` | `kill()` when the program has run for that long, as in `flux:subprocess`. |
| Lost connection, `session.close()` | The streams error, and a `status()` that did not settle rejects with `disconnected`. The signals that were asked before `close()` go out first, inside its 250 ms. The other programs get none. |
| A dropped `RemoteChild` | forge closes its channel; russh does not. The program gets the signals that the app asked for and no `SIGKILL`: one that was started to go on by itself does. |

### Algorithms

Default lists hold modern algorithms only: `mlkem768x25519-sha256`,
`curve25519-sha256` and `ecdh-sha2-nistp256`; `ssh-ed25519`, ECDSA and
`rsa-sha2-256/512`; `chacha20-poly1305@openssh.com`, AES-GCM and AES-CTR;
HMAC-SHA2; no compression. forge builds these lists itself and never uses
russh's defaults, which hold the SHA-1 `ssh-rsa`.

Older names (`ssh-rsa`, `diffie-hellman-group14-sha1`, `hmac-sha1`) work
only when the app lists them. A list replaces the default of its class, so
an app adds a name with
`{ kex: [...defaultAlgorithms.kex, "diffie-hellman-group14-sha1"] }`. An
unknown name throws.

russh treats strict key exchange (the Terrapin fix) and `ext-info-c` as
entries of the `kex` list, so a list without them turns them off. forge adds
both to every list, and an app list that names them throws.

## Decisions

| Chosen | Rejected, and why |
|---|---|
| `session.command(line).output()` and `.spawn()`, the shape of `flux:subprocess` | `session.exec(line)`: a second interface for "run a program" (GUARDRAILS, "One concept, one interface"). The members a `RemoteChild` shares with `Child` match; `pid`, `group` and `leftover` have no remote counterpart. |
| `spawn()` is async | Sync as in `flux:subprocess`: the server must first accept the channel, and it can refuse. |
| `command` takes one string | An args array: the protocol carries one string, and quoting it silently would guess the remote shell. |
| `hostKey` pin is a record | A bare `SHA256:...` string: it cannot carry the key type (see the table). |
| An unread stderr errors past its bound | To let it stall stdout, as Go and Node do: a program that logs would stop for a stream the app never looked at. |
| `kill(signal?)`, `pty`, `resize` | Own names here: [subprocess-and-worker-control](../backlog/subprocess-and-worker-control.md) plans the same for `Child`. The shapes here are the shapes there. |
| `kill()`, a `timeoutMs` that passes and `output()` over its bound ask for `SIGKILL`, then close the channel | To close the channel alone, which the first version of this plan chose because "SSH has nothing stronger". That is wrong. Without a signal the program lives on, and at OpenSSH it keeps one of the 10 places of the session (`MaxSessions`), so ten timeouts make a session useless. `kill()` of `flux:subprocess` also means the end of the program. |
| The next program waits until the killed ones are gone, until `waitForKilledMs` after the kill at most (default 1000, 0 for no wait). The time of the killed channel is a bound of its own, which no option changes | One time for both: with 0 a `SIGKILL` that was lost would not go out again. To start the next program at once by default, which a server can refuse: at OpenSSH the killed program can still have its place, and Dropbear 2022.83 closes a channel whose program is starting when another program ends. To try again after a refusal: the command could then run twice. |
| `generateKey` is sync and stores nothing | As `generateCertificate` in `flux:net`. |
| `connectOver(stream)` | A `proxyJump` option: `session.connect()` gives a stream and `connectOver` takes one, so a jump host needs no option of its own. |
| `connectOver` takes the runtime's own streams | Any `{ readable, writable }` pair: every packet would pass through JavaScript. |

Prior art: Go's `x/crypto/ssh` (the host key callback is required, `Dial`
and `NewClientConn` over any connection, `SupportedAlgorithms`), Node's
`ssh2`, OpenSSH's client options, and `flux:net` and `flux:subprocess` here.

## Placement

| Piece | Where |
|---|---|
| Session, transport, channels, buffers, keys, `quotePosix` | `forge::ssh`: the same code on every platform |
| Name lookup, TCP, `BoundedWrite` | `forge::net` and `forge::wire`; `net` gains the call that takes a `Conn` apart, which `start_tls` then uses too. forge never calls `russh::client::connect`; it gives russh the transport through `connect_stream` |
| Values, streams, errors, `SshError` | `flux/src/forge_plugins/ssh.rs`, marshalling only |
| The feature | `ssh` in forge, flux and lattice, in lattice's `default` and `go`, in `FLUX_FEATURES` and `FLUXRT_FEATURES`, and in the feature lists of `ci.yml`; the `"ssh"` capability ([module-feature-flags](../backlog/module-feature-flags.md)) |
| Private files | `ore::file_private`, reached through `flux:fs` (step 5) |

**The thread.** A session runs on forge's I/O thread, not on the engine's.
The GUI host has a multi-thread runtime, but the `flux` binary, an isolate
and the windowless host have a current-thread one, where a session would
wait for JavaScript and JavaScript for the session (the probe below). The
I/O runtime is private to `forge/src/source.rs` today; it moves to a module
of its own and both use it. Decrypting a key's passphrase runs on the
blocking pool.

**A `Conn` moves to the I/O thread, a `P2pStream` cannot.** A socket belongs
to the runtime that opened it. Checked with a probe on a current-thread host
that blocks for 900 ms: a plain and a TLS `Conn` moved to the I/O runtime
went on (more than 50,000 round trips), and not moved they stopped. A QUIC
stream runs on its endpoint's tasks, which are on the host's runtime, so
there the `.d.ts` states the limit.

An engine teardown (reload, isolate end) ends the engine's sessions.

## The library

Looked up on 2026-12-26. No candidate passes the dependency rule as written.

| | `russh` 0.67.1 | `ssh2` 0.9.7 (libssh2) | our FFI on libssh2 | `libssh-rs` 0.3.8 |
|---|---|---|---|---|
| Language | Rust, async on tokio | C, one lock per session | C, non-blocking | C |
| Publishers | **one** | several, a rust-lang repository | - | **one** |
| Last release | 2026-12-22 | 2026-11-05 | libssh2 1.11.1, **2024-10-16** | 2026-07-05 |
| Security record | 45 advisories, 40 since May 2026, each fixed in a release; none open | carries libssh2 master of 2026-11-05 | 1.11.1 has **pre-login memory faults without a fixed release** (CVE-2026-55200, CVE-2026-66035); only a pin on a master commit has the fixes | not checked |
| Crypto | `aws-lc-rs`, which forge has, plus RustCrypto | OpenSSL, a third crypto library; without it on Windows (WinCNG) no Ed25519 | can build on AWS-LC | OpenSSL or others |
| Beside iroh | resolves; moves the two dalek crates from a release candidate to final releases | not checked | no conflict | not checked |

**Decided (the maintainer, 2026-12-26): `russh`, as a named exception to
"never single-publisher".** It is the only candidate with current releases
that contain its fixes, its faults of this year are mostly denial of service
and logic faults and not memory corruption, and it runs on tokio and AWS-LC,
which forge already uses. The cost is real: 47 new packages in `Cargo.lock`
with every algorithm above turned on, and a pin that must move often. The fallback, if
it goes quiet, is our own FFI on libssh2 over AWS-LC; `forge::ssh` therefore
names no russh type in its interface.

Required with it:

- 0.67.1 or later: eight advisories are fixed from 0.67.0 (yanked) on,
  among them the missing host key check on a rekey.
- Every channel the server opens is refused by our handler, not left to
  russh's defaults: one of those eight was a default that accepted them.
- `default-features = false` with `aws-lc-rs`, `cipher-aes-ctr`,
  `cipher-aes-gcm`, `kex-ecdh`, `kex-mlkem`, `kex-dh`, `key-ecdsa`,
  `key-rsa`, `key-encryption` and `hash-sha1`; the last and `kex-dh` serve
  the opt-in names only.
- russh's `window_size`, `channel_buffer_size`, `max_channels` and
  `maximum_packet_size` are named constants of forge.
- The pin and its advisory feed get a line in `.github/TOOLCHAIN.md`. The
  `rsa` crate comes with it and has a history of timing faults; 0.10.0 has
  no open advisory.

## Probe results (2026-12-26)

A throwaway client and server on russh 0.67.1, release builds, each on a
thread of its own over loopback. One 4 MiB message, median;
`chacha20-poly1305`.

| | Send | Receive | Longest hold-up of the client's thread | Connect and login |
|---|---|---|---|---|
| Desktop (x86-64, under other load) | 3.0 ms | 3.0 ms | 0.9 ms | 0.9 ms |
| Android tablet (arm64) | 53 ms | 60 ms | 24 ms | 14 ms |

- 24 ms is more than a frame at 60 Hz: the session needs its own thread.
- AES-GCM and AES-CTR are 20 to 30% faster on the tablet, too little to
  change the default order.
- Size on Linux x86-64, stripped, over a program with tokio and AWS-LC:
  2.2 MB with the always-on algorithms and AES, 3.4 MB with ECDH, ML-KEM,
  ECDSA, RSA and encrypted keys. Upper bounds: the program holds a server
  too, and `kex-dh` and `hash-sha1` were not in it.
- As built, the production runtime on Linux x86-64 grows from 69.0 to
  72.2 MB at `release-opt` (1.3 MB more with gzip), and from 80.6 to
  85.1 MB at `release`, stripped. About 1 MB of the second is `forge::ssh`
  and the plugin, not the library.
- As built, from JavaScript against `forge::ssh` alone, over the loopback
  (x86-64, release): 4 MiB out 4.6 ms against 2.9 ms, 4 MiB in 5.1 ms
  against 2.9 ms, a 32-byte round trip 45 us against 33 us, a login 0.5 ms
  in both.
- Against OpenSSH: public key login, exit status with 100 kB unread, a
  refused `env`, a signal.
- Against Dropbear 2025.89 over WiFi: a wrong pin refused before the login,
  public key login, exit code 127, three commands at once, 16 MiB through
  `cat` unchanged. It offers `ssh-ed25519`, `mlkem768x25519-sha256`,
  `chacha20-poly1305`, AES-CTR and `hmac-sha2-256`, and no AES-GCM.

The same 4 MiB through `forge::ssh` (commit 5), on the desktop, beside russh
alone in one run, median of 51:

| | Send | Receive | Round trip of 32 bytes | Connect and login |
|---|---|---|---|---|
| russh alone, on the caller's thread | 2.9 ms | 2.9 ms | 24 us | 1.1 ms |
| `forge::ssh` | 2.9 ms | 2.9 ms | 34 us | 1.7 ms |

The caller of `forge::ssh` is on another thread than the session, so a round
trip has two changes of thread more. The memory of 1000 programs that were
killed with a full window stays at one level (27 MiB).

The plan's probes, same day, over loopback:

- OpenSSH 10.6 and 9.6, and Dropbear 2022.83 (the last two are Ubuntu
  24.04's packages): key login (Ed25519, RSA), password login right and
  wrong, exit 127, stderr, a refused `env`, `SIGTERM`, `SIGUSR2`, a terminal
  and its resize, `sftp` and an unknown subsystem, a refused and an accepted
  `connect`, a jump, 16 MiB through `cat`, a rekey. All as this item says.
- OpenSSH with PAM sends a second keyboard-interactive request without
  prompts after a right password.
- OpenSSH refuses the 11th session of a connection; Dropbear took 51.
- A signal on a channel without a program does nothing at both servers.
  OpenSSH also ignores one for a subsystem and for a forced command.
- OpenSSH sends a signal to the process group of the program. Dropbear sends
  it to the first process only.
- A tripped transport ends a caller in under 0.1 ms in every phase, and the
  server sees the socket close.
- A login that russh reports as a failure without methods is either a
  refusal of the last method or a lost connection. Only the later
  `disconnected` event tells which one.
- An open that the caller gave up leaves the channel open at the server.

Not measured: builds for iOS, Windows and macOS.

## Steps

1. **Plan**: done, see "Implementation plan".
2. `forge::ssh`: transport, connect, host key, login, keys, commands,
   keepalive, with the flux plugin, the feature and the types.
3. `pty`, `shell`, `resize`, `subsystem`.
4. `session.connect` and `connectOver`.
5. `private: true` on `write` in `flux:fs`:

   | Case | Contract |
   |---|---|
   | A new or an existing file | Opened by `ore::file_private`: owner-only before the content goes in |
   | With `atomic` | The temporary is made owner-only, and the commit does not copy the old file's mode onto it, as it does today |
   | Windows | An access list for the owner alone, new in `ore::file_private`; today it relies on the folder |
   | A `Blob` | The same private open |
   | A `content://` document | Rejects: it has no mode |

6. Docs: `docs/runtime`, the flux-types README, an example that runs a
   command on a host the user types in.

## Done looks like

Each row is a test. Rust tests in forge run against an in-process russh
server on every desktop OS in CI; the rows that need JavaScript (streams,
`SshError`, reload) reach that server through a `flux:test` helper. Rows
marked "real" also run against OpenSSH and Dropbear, on Linux. The test
server writes through channel halves: russh's `server::Handle::data` stalls
its other channels while one is blocked.

| Test | Result |
|---|---|
| **Data and exit** | |
| 16 MiB of random bytes through `cat` (real) | The same bytes return. |
| `exit 127` (real) | `code` is 127. |
| stderr filled and not read | stdout goes on after one wait; stderr errors past its bound. |
| stderr first read long after it is full, within `SSH_STDERR_WAIT_MS` | Every byte arrives. After the wait it is the row above. |
| stdout not read | `status()` of a program that exited settles; another command and the keepalive go on. |
| `stdout.cancel()` on a held stdout | The remote program goes on. |
| A stdin write against a full window | Waits, then resumes. |
| 64 MiB through an echo server that writes before it reads | The same bytes return. |
| 32 MiB of stdin to a server with a 64 KiB window, stdout held | A ping is answered, and `status()` settles. |
| `output()` past `maxOutputBytes` | Rejects; the program gets `SIGKILL` and the channel closes. |
| `kill("SIGTERM")` (real) | `signal` is `SIGTERM`. |
| `kill()`, `kill("SIGTERM"); kill()`, a `timeoutMs` that passes (real) | The signals arrive in this order, `SIGKILL` last, and no program is left. |
| Ten killed `sleep`, then a program (real) | It runs. |
| 50 programs that are killed right after `spawn()` (real) | No program is left. |
| A program that loses its first `SIGKILL` | It gets a second one, and the next program starts then. |
| A killed program that left one in a session of its own, eleven times (real) | The next program starts long before the kill wait is over: the goodbye ends with the report of the end. |
| `output()` that times out while it waits for a killed program | `timeout`, the text says it, and no channel opened. |
| A child that the app drops (real) | The program lives on, and got no `SIGKILL`. |
| `kill()`, then `session.close()` (real) | No program is left. |
| `kill()` with a server that does not answer | `status()`, the streams and the writes settle at once; the channel is given up after its bound. |
| A program that ignores `SIGKILL` | Its channel closes after `SSH_KILLED_LINGER_MS`, and the next program starts then, or sooner after `waitForKilledMs`. |
| `pty`, `resize`, `shell`, `subsystem` (real) | A program sees the terminal and its new size; each opens and ends. |
| **Host key and login** | |
| Wrong pin | `host-key`, and the server saw no login request. |
| A typed pin, a server with two host keys | The pinned type is negotiated. |
| A rekey with the same key; with another | Goes on; closes with `host-key`. russh's server cannot change its key, so the second needs a server made for the test. |
| Wrong password; keyboard-interactive, also with a last request without prompts (real) | `auth`, with `authMethods`; the login passes. |
| A generated key in `authorized_keys` (real) | `authMethod` is `publickey`. |
| An encrypted key, right and wrong passphrase | Logs in; `key` with `keyProblem`. |
| Every rejection above | No secret in the error or the log. |
| **Algorithms** | |
| An app `kex` list | `strictKex` stays true. |
| A server with only older names | `algorithms`, with its list; works when the app lists the name. |
| An unknown name | Throws. |
| **Ending** | |
| The link drops without a FIN, idle and during a 4 MiB write | `closed` and each `status()` settle within `intervalMs * (maxMissed + 1)`. |
| `signal` aborted, and `timeoutMs` passed, in each phase | Rejects at once, and the server sees the socket close. |
| A flood of control messages on a held channel | `close()` settles `closed`, and the server sees the socket close. |
| A program that reports its end twice, with a long text | `protocol`; the server could send no more than a few MiB. |
| A server that never answers an open, an `env` or an `exec` | `timeout`. |
| The server opens a channel | Refused. |
| Reload with open sessions | The server sees each one close. |
| **Around it** | |
| A jump through one server to a second (real) | A command runs on the second. |
| `connectOver` on a plain and a TLS `Conn`, the host's thread blocked | The session answers in that time. The same over a `P2pStream`: a command runs. |
| `private` on a new file, on a 0644 file, with `atomic` | 0600 at every moment; on Windows the access list names the owner alone; on macOS no entry of the folder's list. |
| `private` on a file of another user, on a pipe, a write that fails | Rejects with the content untouched; no new file stays. |

Also: a device run on Android, an iOS build of forge with `ssh` (its device
run belongs to [ios-target](../backlog/ios-target.md)), a build without the feature
links no `russh` and has no `"ssh"` capability, and the size row in
[runtime-optimization](../horizon/runtime-optimization.md).

## Platform facts to document

- iOS suspends an app in the background and its sockets die; `closed`
  reports it after the return. It also asks the user before the first
  connection to the local network, and the app's `Info.plist` must give the
  reason. The player does this; a packed app does not, and this item adds it.
- Android needs the `internet` use, which is on by default. `internet:
  false` drops the permission and no capability (`lattice/src/manifest.rs`),
  so `flux:ssh` is there and each connect fails with `unreachable`.
- A server can lose a signal that comes as the program starts. Dropbear does
  before the program runs (15 of 15 sent at once, none sent after the first
  output). OpenSSH does before the program has its process group (`killpg: No
  such process` in its log): on a busy machine 4 of 200 programs outlived a
  `kill()` right after `spawn()`. With the second `SIGKILL` none did, at
  either server. A `kill()` with `session.close()` right behind it has no
  second one: at the very start of a program both can be lost to it.
- `kill()` is a request. A server can ignore it. Dropbear signals the first
  process of the command line only, so what a shell started can live on; a
  line that starts with `exec` has one process.
- At OpenSSH a program that lives on after `kill()` keeps its place in the
  session. A session has 10 places by default (`MaxSessions`), and the next
  program is `refused` when all are taken. What the program started keeps no
  place: OpenSSH reports the end of the first process, and frees the place
  when this side closes the channel.
- Dropbear 2022.83 can refuse a program that starts at the moment another one
  ends ("the server closed the channel at the command"). The command usually
  did not run, and in rare cases it did: right after ten kills and without a
  wait, 1132 of 1200 were refused, and 4 of those had run. So nothing
  here starts a refused command again. Newer versions do not do this. A
  program that starts after a `kill()` waits, so it does not meet this, unless
  `waitForKilledMs` is too short. One that starts beside programs that end by
  themselves can.
- An RSA key over 8192 bits does not work: a user's key is `key` with
  `format`, and a host key is `host-key` without `hostKey`.
- A session over a `P2pStream` waits while JavaScript runs on a host with one
  thread (the `flux` binary, an isolate, a windowless run).
- `status()` after the `timeoutMs` of `spawn()` has no code and no signal, as
  after `kill()`.

## Not in scope

- **An SSH server.** Another surface with its own security questions.
- **`known_hosts`, `~/.ssh/config`, `ssh-agent`.** Files and services of a
  user's shell. An app has its own pins and keys.
- **Host and user certificates, GSSAPI, X11, compression.**
- **Encrypting a generated key.** Reading an encrypted key works.

## Decided by the maintainer (2026-12-26)

1. **The library is `russh`**, an exception to the single-publisher rule for
   this crate only. Whether the rule has exceptions in general stays open in
   [single-publisher-dependencies](../backlog/single-publisher-dependencies.md).
2. **SFTP and remote forwarding are not in this item.** SFTP is a file API
   of its own, to be shaped after `flux:fs`, on top of `subsystem("sftp")`;
   until then `cat > file` with `stdin` uploads a file. Remote forwarding
   (the server listens for the app) is additive.
3. **`flux:fs` gets `private: true` on `write` in this item.** An app cannot
   write a file only its owner reads today, and `generateCertificate` has
   the same gap. The platform key stores (Keychain, Android Keystore) are a
   separate item.
4. **The code reviews of this item run on Fable at high effort**, each by a
   fresh agent. This replaces the review row of the pipeline table in
   GUARDRAILS.md for this item only.

## Implementation plan

Planned on 2026-12-26 against russh 0.67.1. "The probe" is the plan's
throwaway program; its results are in "Probe results". `forge::ssh` names no
russh type in its public interface.

### Files

| File | Holds |
|---|---|
| `forge/src/io_runtime.rs` (new) | `handle() -> &'static tokio::runtime::Handle`, moved unchanged from `forge/src/source.rs` (412-431) |
| `forge/src/ssh/mod.rs` | The public interface and its docs, the constants |
| `forge/src/ssh/transport.rs` | `Transport`, `Switch`, `End` |
| `forge/src/ssh/client.rs` | The russh `Handler`, connect and login, `Carrier`, `Connecting`, `Session` |
| `forge/src/ssh/hello.rs` | What the server says in the clear, to name a host key that is too large |
| `forge/src/ssh/channel.rs` | `ChannelState`, the pump, `Child`, `ChannelStream`, `ChannelIo`, `output` |
| `forge/src/ssh/keys.rs` | Generate, parse, fingerprints, pins |
| `forge/src/ssh/algorithms.rs` | The lists, the russh `Preferred`, `Negotiated` |
| `forge/src/ssh/error.rs` | `SshError`, the mapping from russh |
| `forge/src/ssh/quote.rs` | `quote_posix` |
| `forge/src/ssh/test_server.rs` | The in-process server, `cfg(any(test, feature = "ssh-test-server"))` |
| `forge/src/ssh/test_program.rs` | What it runs: the command line is the script |
| `flux/src/forge_plugins/ssh.rs`, `ssh.js` | Marshalling; the `SshError` class |

### 1. The transport

```rust
trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}   // blanket impl
struct Transport { switch: Switch, ahead: VecDeque<u8>, credit: Arc<AtomicUsize>, stall: Option<Duration>, armed: Option<Pin<Box<Sleep>>> }
#[derive(Clone)]
struct Switch(Arc<SwitchInner>);        // Mutex<{ stream, parting: Option<Box<dyn Duplex>>, read, write: Option<Waker>, ahead, after }>, watch::Sender<{ end: Option<End>, lingers, cut: bool }>
enum End { Closed, Timeout, Stalled, KeepAlive, Failed(SshError), Gone }
```

| Call | Contract |
|---|---|
| `Switch::trip(end)` | Takes the stream out under the lock and drops it after the lock, wakes both wakers, and records `end` when none is recorded. The first reason wins. Callable from any thread. |
| `Switch::close()` | Records `Closed` and leaves the stream for the goodbye. Only after this does the stream linger. |
| `Switch::linger(grace, goodbye)` | Sends the goodbye, waits until russh lets go of the stream, ends the write side, and reads and drops what comes until the peer ends its side. After `grace` the stream closes in any case. |
| `Switch::ended()` | A future that resolves with the recorded `End`. Every wait in `forge::ssh` selects on it: russh does not wake a write that waits for window, and a held caller does not see the end by itself. |
| `Switch::peer_left()` | A future that resolves when the peer ended its side or the stream is gone. It reads ahead meanwhile. The login selects on it while the app answers: russh waits for the answer in its loop, or in its handler, and reads nothing. |
| `poll_read` | Gives `ahead` first, then the stream. |
| `poll_write`, `poll_flush` | A ready result clears `armed`. A pending one reads ahead into `ahead` and polls the stall timer. |
| Read-ahead | Up to `SSH_AHEAD_BASE_BYTES` + `credit`; `credit` is `SSH_WINDOW_BYTES` for each open channel. A peer cannot have more data under way than its credit, so two sides that write at once always go on. An end of stream or an error while reading ahead is kept and given by the next `poll_read` after `ahead`. |
| Stall | A write or flush without progress for `intervalMs * (maxMissed + 1)` trips `Stalled`. Without `keepAlive` there is no timer. |
| `poll_shutdown` | One attempt on the stream, then the stream is taken away: it closes, or after `close()` it lingers. Then always `Ok(())`: russh calls `Handler::disconnected` only after a shutdown that succeeds. It records no reason. |

- The stream is `BoundedWrite<TcpStream>`, a TLS stream, a `ConnIo`, or a
  channel of another session.
- russh's `keepalive_interval` and `keepalive_max` are set from `keepAlive`.
  They run only after the login and not during a write; the stall timer
  covers the second.
- The deadline (`timeoutMs`) is one `Sleep` in the login task. It stops when
  an ask goes out and starts again with the time that was left. It trips
  `Timeout`.
- `Session::close()` records `Closed` at once, so `closed` settles. A task
  then sends the signals that wait on the channels, sends russh's
  `disconnect` and lingers, for `SSH_CLOSE_GRACE_MS` in all. A socket that closes with unread bytes is reset, on every OS, and the
  reset overtakes the goodbye: a server that was still sending never saw it.
  An abort, a timeout and a stall do not linger.
- `SessionGuard` is an `Arc` that `Session`, `Child` and `ChannelStream`
  hold. Its drop does what `close()` does. An engine teardown drops the JS
  handles, so it needs no hook of its own.

Rejected: a `CancellationToken` around russh's future (dropping it leaves the
socket open during the key exchange), `inactivity_timeout` (it counts the
app's time), a fixed read-ahead size (either too small for many channels or
a guess).

### 2. The I/O runtime and the engine's side

- `connect_stream`, the login task, each pump and each stdin write run in
  `io_runtime::handle().spawn(..)`. `connect_stream` spawns russh's loop on
  the runtime it is called on.
- A write runs in a task of its own and the caller awaits its `JoinHandle`: a
  russh write that is dropped midway loses its credit.
- The engine's side holds handles of channels, buffers and watches only. The
  tests assert `Send + 'static` for `Connecting`, `Session`, `Child` and
  `ChannelStream`. No `unsafe impl`.

```rust
pub fn connect(host: &str, port: u16, options: ConnectOptions) -> Connecting;
pub fn connect_over(carrier: Carrier, options: ConnectOptions) -> Connecting;
impl Connecting { pub async fn next(&mut self) -> Step; }       // dropping it trips
pub enum Step {
  HostKey(HostKey, Answer<bool>),
  Challenge(Challenge, Answer<Vec<String>>),
  Done(Result<Session, SshError>),
}
impl<T> Answer<T> { pub fn give(self, value: T); }              // a oneshot sender
```

flux drives this loop in one `ctx.spawn` task, as `open_impl` in
`flux/src/alloy_plugins/video.rs` does: it calls the app's function, marks
the promise observed, awaits it, checks the type of the value, and gives the
answer. It races the `AbortSubscription` of `signal`. An abort, a throw or a
rejection drops `Connecting` and rejects with the signal's reason or the
app's own error.

The login task, in order:

1. Parse every key of `auth` on the blocking pool, so a bad key costs no
   connection. The deadline starts after this.
2. Look up the name and connect (`net::tcp_connect`), or take the carrier.
3. `connect_stream`. `check_server_key` compares the pins, or sends
   `Step::HostKey` and waits for the answer. russh has checked the server's
   signature at that point. A rekey keeps russh's default: the same key.
4. Each `auth` entry in turn. A `Failure` with `partial_success` goes on to
   the next entry; without it too.
5. A `Failure` without methods and without partial success is ambiguous.
   Wait for `ended()`: russh's `NoAuthMethod` is `auth` with an empty list,
   anything else is `disconnected`.

| `auth` entry | Call |
|---|---|
| A key | `authenticate_publickey_with` and a signer of forge that signs on the blocking pool. russh's own signature runs in its loop, on the shared I/O thread: 80 ms with an RSA key of 8192 bits. A key that cannot sign (numbers that do not fit) is `key` with `format`. |
| RSA key | The hash of `best_supported_rsa_hash`. No answer from the server: SHA-512. The server takes only `ssh-rsa`: skip the key, unless `algorithms.hostKeys` lists `ssh-rsa`. That list is read before typed pins narrow it: a pin says nothing about the user's key. |
| Keyboard-interactive | A request with prompts goes to the app. One without prompts gets an empty answer; with text the app sees it first. |

### 3. `connectOver`

`Conn::take(&self, api) -> Result<Carrier, String>` in `net.rs` is the part
of `start_tls` (436-450) that takes both halves out and closes the view;
`start_tls` uses it. It joins the halves again: `reunite` for TCP,
`ReadHalf::unsplit` for TLS. `forge::ssh::Carrier` has one case for each
stream below. `ConnectOptions` name no server, so an error names the peer of
the stream.

| Carrier | On the I/O runtime |
|---|---|
| TCP | `rehome(&mut TcpStream)`: `SockRef::try_clone`, nonblocking, `TcpStream::from_std` inside the I/O runtime, and the new socket replaces the old one in place |
| TLS | The same on `get_mut().0` of the TLS stream |
| `P2pStream` | `Stream::take_io(&self, api) -> Result<ConnIo, String>`, new in `forge/src/p2p/endpoint.rs`; its QUIC tasks stay on the host's runtime |
| `SshStream` | `ChannelStream::take(&self, api) -> Result<ChannelIo, String>`: the view of its stdout buffer, and writes through the stdin gate; russh runs it on the I/O runtime already |

Rejected: russh's `make_writer` for the `SshStream`. A write of it that waits
for window ends neither with the channel nor with the session, so the
session above would hang with its first one.

`ChannelIo` closes its channel when it is dropped, also when the app still
holds the spent `SshStream`. It keeps the session under it open.

Rejected: to run all of `flux:p2p` on the I/O runtime. It lifts the limit
(22,700 round trips in the probe), but it takes the GUI host's p2p from
several threads to one.

### 4. Channels

`ChannelState`, one per channel, shared by the pump, the handler and the
views:

| Field | Written by | Read by |
|---|---|---|
| `stdout`, `stderr`: `Mutex<Buffer>`, with the waker of the view, and a `Notify` for the pump; `Buffer` is a queue of `Bytes`, `discards`, `end` and the number of its view | The pump | The views |
| `end: ChannelEnd` (`channel/state.rs`): the exit, whether the server reported the end, when this side killed the program, and the names of the signals that were not sent yet, each once. All in one `watch`, and each event is one change of it | `Handler::exit_status`, `exit_signal` and `channel_close` report. `kill()`, a timeout and the last drop. `signal()`. A name goes out of the list after it was sent, and one task sends at a time | `status()`; the controls, the goodbye of the pump and `Session::close()`, which send the signals; the next program |
| `adjusts: AtomicUsize` and a `Notify` | `Handler::window_adjusted` adds, the pump takes away | The stdin gate |
| `size: watch<(u32, u32)>` | `resize()` | The controls, which send the latest |
| `asked: AtomicBool` | The pump, when the request for the program is on its way | Who sends signals: without a program there is none to signal |
| `waits: AtomicBool` | The task, while programs that were killed before are not gone | The text of the timeout of `output()` |
| `closing: CancellationToken` | `kill()`, a timeout, the last drop | The pump |
| `gone: CancellationToken` | The end of the pump | The next program |
| `over: CancellationToken` | With `closing`, `Handler::channel_close`, the end of the pump | The writes: russh wakes a write that waits for window neither when the channel closes nor when the session ends |

**The pump** waits for room in `out` (or `discard`), then takes one message.

| Message | Action |
|---|---|
| `Data` | Into `out`. Without room before it the pump does not take it. |
| `ExtendedData`, type 1 | Into `err` (below). Another type is dropped. |
| `WindowAdjusted` | One adjust fewer. russh drops an adjust that finds no slot, so an empty queue sets the count to 0. |
| `Eof` | Both views end after what they hold. |
| `Close` | As `Eof`; `exit` becomes null, null, false when it is empty. |
| `None` | The session ended. |

**The controls** (`resize`, signals, `timeoutMs`) run beside the pump, not in
it: the pump would wait for russh's loop while the loop waits for a slot of
the queue that only the pump empties.

**Small messages** (under `JOIN_BELOW_BYTES`) join in the buffer. The bound
counts bytes, and a message of one byte would take a hundred.

**The end of the session.** The pump takes what is left in the queue without
waiting for room: the server sends no more than its window, and russh's loop
can wait for a slot. So output that came before the end is not lost, and the
error comes after it.

**One report of the end.** russh puts an `exit-signal` into the queue with
the server's texts, up to 256 KiB, before it calls the handler, and no window
counts them: 16384 slots of a held channel took gigabytes. So `Channels`
keeps the ids of the channels that reported an end, and a second report,
`exit-status` or `exit-signal`, ends the session with `protocol`. The set is
apart from the state of the channel: the queue is there before the pump knows
that the channel is open. After the pump the queue refuses messages. The
other messages of the queue are data, which the window counts, or small.

**A full stderr.** russh merges consecutive data into one message of up to a
window, and the credit goes back at once. So a bound alone also hits an app
that does read stderr, only slower than the network or after a late start (a
first read 5 ms after the start lost 2 of 3 MiB). With `maxUnreadStderr`
reached, the pump keeps the message it took and waits for room, at most
`SSH_STDERR_WAIT_MS` without a read, whether or not the view was read before.
Then the view errors after what it holds, later bytes are dropped, and stdout
goes on. That end comes once, so there is one such wait in a channel.
`stderr.cancel()` turns it off. The error is a `StderrOverflow` inside the
`io::Error`, so flux tells it from an `SshError` by its type; it becomes an
`Error`, as `output()` past its bound.

A connection (`session.connect`) has no stderr: the state discards from the
start what a server sends as one.

**The views** are `ByteStream`s. flux gives them to `byte_stream_readable`;
`cancel()` drops the stream there, and the drop sets `discards` and empties
the buffer. A second view of a stream ends the first and goes on where that
one was. The child, its views and its futures share one `Held`, whose drop
closes the channel, and which keeps the session.

**Opening** runs in a task: `channel_open_session`, then `env` and `pty` with
`want_reply`, then `exec`, `shell` or `subsystem`. The replies of `env` and
`pty` are awaited before the last request goes out, so a refused variable
never runs the command. A `Failure` closes the channel and is `refused` with
the name. The task keeps the time: past `SSH_OPEN_TIMEOUT_MS` the caller gets
`timeout`, and the task waits on, to close a channel that is confirmed later.
Its read-ahead ends with the timeout, since the server can leave it waiting
for the session's life, and comes back with a late confirm.
The server's text for a refusal is only in `Handler::channel_open_failure`,
with a channel id that russh never gives to the opener. So the texts wait in
the order of the refusals, and an opener takes the first one with its reason.

**stdin.** A lock keeps the order: the `stdin` option first, then the writes,
then `eof()`. A write goes in parts of `SSH_STDIN_CHUNK_BYTES`; before each
part it waits while `adjusts` is over `SSH_ADJUST_BACKLOG`. A write after the
channel closed, or after this side asked for that, is `refused`: its bytes
would be lost.

**The end of a program** is one value (`channel/state.rs`), because three
sides change it from their own threads: the server reports the end, this side
kills the program, or it lets go of it. Whoever sees the exit of a killed
program has to see the kill too, or the next program would not wait. And a
report takes back every signal that waits, and one that is asked for later
does not go out, since the number of the process can be another's by then.
Rejected: a field for each fact, where each pair needs an order that only a
comment asks for.

**Closing.** On `closing` the pump sends the signals that wait. For a program
that was killed it then sends the end of stdin, which ends many programs that
get no signal, and waits until the server reports the end or closes the
channel. Half of `SSH_KILLED_LINGER_MS` after the kill it sends `SIGKILL` again,
and it waits until all of that time passed. Then it sends `close()`, takes and
drops messages until `send_ping()` answers, empties the queue once more, and
drops the read half. Without this russh keeps up to a window of bytes for the
session's life.
All of it takes at most `SSH_OPEN_TIMEOUT_MS`, and `SSH_KILLED_LINGER_MS`
more for a killed program. What the app holds settles before it.

A program (a command, a shell, a subsystem) opens its channel when the
programs that were killed before it are gone, and at the latest
`waitForKilledMs` after the last kill. Gone means that the ping behind the
close is answered: OpenSSH frees the place of a program that ended only after
it handled the close. A server that does not answer holds the next program up
for that time, and not for the goodbye. A connection through the
server waits for none: it has no program and takes no place. The wait counts
for the timeout of `output()`, whose error then says it, and not for
`SSH_OPEN_TIMEOUT_MS`, the time of the server. A program that is given up
while it waits opens no channel.

**`output()`** opens with no stderr bound of its own and reads both buffers
at once, on the I/O runtime, up to `maxOutputBytes` each. Over the cap,
and after its timeout, it kills the program and rejects. A stdin that the program does not take is no
error of `output()`.

| flux member | Hold (`PendingOps`) |
|---|---|
| `connect`, `connectOver`, `output`, `spawn`, `shell`, `subsystem`, `session.connect`, `parsePrivateKey`, a write | in flight |
| `status()`, `session.closed`, a read of a view | standing |
| A login that asks the app's own function | standing, for as long as the app likes. The job that settles the answer takes the hold in flight: the login has work again before its task is polled, and `settle()` can look between the two |

`session.closed` is a getter. It makes its promise at the first access, and
the future holds the `ended` watch, not the `SessionGuard`.

### 5. Errors

| Source | `code` |
|---|---|
| Name lookup, TCP | `unreachable` |
| The deadline, an open without an answer, `output()` past `timeoutMs` | `timeout` |
| A pin that does not match, the function says no, `UnknownKey` on a rekey | `host-key`, with `hostKey` |
| `WrongServerSig` (the server cannot prove the key), a host certificate, `NoCommonAlgo` of kind key when no name of the server has a pinned type | `host-key`, without `hostKey` |
| `WrongServerSig` with an RSA key over `SSH_RSA_MAX_BITS` | The same, with a message of its own. russh gives no sign of the size, so forge keeps the first bytes of the server until the handshake is done and reads the key in them |
| Another `NoCommonAlgo { theirs }`, also of kind key when the server names a pinned type | `algorithms`, with `serverAlgorithms` |
| A key that does not read | `key`, with `keyProblem` |
| No `auth` entry left | `auth`, with `authMethods` |
| `ReceivedDisconnect`, `Disconnect`, `HUP`, `IO`, `SendError`, `RecvError`, `KeepaliveTimeout`, `Stalled`, `Closed` | `disconnected` |
| `ChannelOpenFailure`, a request's `Failure`, `RequestDenied`, a write to a closed channel | `refused` |
| A second report of a program's end | `protocol`, and the session ends |
| Every other russh error | `protocol` |

- A recorded `End` goes before the russh error it caused.
- A stream that ends without a goodbye (`UnexpectedEof`) reads as "the
  connection was closed". An IPv6 address stands in brackets.
- A message names the phase and the server's own text, cut at
  `SSH_MESSAGE_MAX_CHARS`. It never holds a value of `auth`.
- A wrong option is a `TypeError` (`Result<_, String>` from forge, thrown
  before the promise): a fingerprint, an algorithm, a signal, a variable
  name, a line with a NUL.

In flux:

| Change | Where |
|---|---|
| `trait ThrowJs { fn throw(self, ctx) -> rquickjs::Error }`, for `String` as today; `JsResult<T, E = String>` | `flux/src/plugins/js_error.rs:10` |
| `with_hold(hold, future)`, generic in the error; `with_in_flight` and `with_standing` call it with `String`, so their 45 callers stay | `flux/src/plugins/marshal.rs:243` |
| `SinkFuture<E = String>`, `writable_to<E: ThrowJs>` | `flux/src/standards_plugins/streams.rs:121` |
| `byte_stream_readable_with(.., throw: fn(&Ctx, &io::Error) -> rquickjs::Error)`; the old function passes the one of today. An `SshError` or a `StderrOverflow` travels inside the `io::Error`, as `BlobError` does | `flux/src/standards_plugins/body.rs:658` |
| `"src/forge_plugins"` in `SOURCE_DIRS` | `flux/build.rs:25` |
| `class SshError extends Error` and its internal maker from the native fields | `flux/src/forge_plugins/ssh.js`, built when the module evaluates |

### 6. Keys and algorithms

russh gives no usable reason when a key does not read: an encrypted PKCS#8
key without a passphrase is a DER error, and a passphrase for a plain PKCS#8
key fails. forge reads the envelope first:

| Envelope | Encrypted | Cost, read before decrypting |
|---|---|---|
| `OPENSSH PRIVATE KEY` | `ssh_key::PrivateKey::is_encrypted` | `kdf()`: the bcrypt rounds |
| `ENCRYPTED PRIVATE KEY` | Yes | `pkcs8`'s `EncryptedPrivateKeyInfoRef`: PBKDF2 iterations, scrypt N, r, p |
| `RSA PRIVATE KEY`, `EC PRIVATE KEY` | A `DEK-Info` line. RSA with `AES-128-CBC` decrypts; the others are `format` | One MD5 pass |
| `PuTTY-User-Key-File-2`, `-3` | The `Encryption:` line | The `Argon2-Memory`, `-Passes` and `-Parallelism` lines |

- Encrypted without a passphrase: `encrypted`. Not encrypted: russh gets
  `None`. A failure to decrypt: `passphrase`. All else: `format`.
- A cost over the constants below is `format`, with the cost in the message.
  A key is input from outside: an Argon2 memory of 4 GiB aborts the process.
  Argon2 has a bound on the memory times the passes too: 256 MiB and 1000
  passes, each allowed alone, take 3 minutes together. The worst key that is
  accepted takes about 5 s on a desktop. These bounds are private: an app
  meets them only in a message.
- One encrypted key is decrypted at a time in the process (`DECRYPTION`, a
  semaphore), so the memory of several does not add up. A caller that is
  dropped leaves the queue. The work itself cannot be stopped, and holds its
  turn until it ends.
- An RSA key over `SSH_RSA_MAX_BITS` is `format`. OpenSSH and PPK keys decode
  without arithmetic, so the check comes after. For PKCS#1 and PKCS#8 forge
  reads the modulus from the DER first; an encrypted one has a bound on its
  length.
- A PEM block inside another one is refused: russh goes by the last label,
  and forge by the first, whose costs it checks.
- A key type outside `supportedAlgorithms.hostKeys` (DSA, a hardware key) is
  `format`.
- `generateKey` is `PrivateKey::random` with russh's `keys::key::safe_rng`
  (under 0.1 ms, so sync). A comment with a line break throws.
- Key text and passphrases are held as `Zeroizing<String>`.

`supportedAlgorithms` is a list of names in forge, in OpenSSH's order; a test
holds each name against russh's `ALL_KEX_ALGORITHMS`, `ALL_CIPHERS` and
`ALL_MAC_ALGORITHMS`. It leaves out `none` and `clear`. forge adds
`ext-info-c` and `kex-strict-c-v00@openssh.com` to the end of `kex`.
russh names a MAC for an AEAD cipher too; forge gives `null` for
`macIn` and `macOut` when the cipher is GCM or ChaCha20.

russh's `Config`: `window_size`, `maximum_packet_size` and
`channel_buffer_size` from the constants; `max_channels` 0, which refuses the
server's channels before the handler; `client_id` `SSH_CLIENT_ID`;
`preferred.host_key_certificates` empty; `preferred.compression` only `none`. Each `server_channel_open_*`
of the handler refuses explicitly.

### 7. `private: true`

- `ore::file_private::open(path) -> io::Result<Opened { made, file }>` gives
  an empty file that only the owner reads, and says whether it made it. It
  makes the file with `create_new` first, and opens the existing one only
  when that answers `AlreadyExists`. `write` calls it.
- An existing file is checked before anything about it changes: a regular
  file, on a file system that keeps permissions, of this user (unix: the
  effective user id; Windows: `TokenUser` or `TokenOwner`, so an elevated
  process can write its own file again). Else the open fails and the file
  keeps its content: another owner can open the file up again.
- A failure after the file was made removes it, so no empty key stays. The
  guard for that is `ore::file_new::NewFile`: it removes the file only while
  the path still names the one that was made (`ore::file_id`), so another
  writer's file, renamed over it meanwhile, stays.
- Windows, all through `windows-sys` 0.101.0 with the added feature
  `Win32_Security_Authorization`:

  | Step | Calls |
  |---|---|
  | The user's SID | `OpenProcessToken`, `GetTokenInformation(TokenUser)` |
  | A list with one entry, `FILE_ALL_ACCESS` for that SID | `InitializeAcl`, `AddAccessAllowedAce` |
  | A new file has it from the start | `SetSecurityDescriptorDacl`, `SetSecurityDescriptorControl(SE_DACL_PROTECTED)`, `CreateFileW(CREATE_NEW, FILE_FLAG_OPEN_REPARSE_POINT)` with that descriptor |
  | The owner of an existing file | `GetSecurityInfo(OWNER)`, `EqualSid` |
  | Whether the volume keeps lists | `GetVolumeInformationByHandleW`, `FILE_PERSISTENT_ACLS` |
  | An existing file gets the list before it is cut | `SetSecurityInfo(SE_FILE_OBJECT, DACL + PROTECTED_DACL)`, then `set_len(0)` |

  Rejected: the SDDL name "owner rights", because the owner of a file that an
  elevated process makes is the group of administrators.
- macOS and iOS: a folder hands the inheritable entries of its access list to
  a new file, and they hold beside the mode 0600 (seen on macOS). A new file
  is made with `openx_np` and an empty list that inherits nothing, an
  existing one loses its list with `acl_set_fd_np`. The libc crate has none
  of these calls, so the module declares them.
- `forge::fs`: `WriteOptions { atomic, private }` replaces the `atomic`
  argument of `write_blob` and the second function that `write` had for it.
  An `AtomicWrite`, private or not, makes its temporary under a name nothing
  has, in at most `MAX_TEMPORARY_NAMES` tries, and removes only what it made.
  `commit` of a private one does not copy the target's permissions. A
  `content://` path rejects.
- flux reads `private` with `bool_opt` (`flux/src/forge_plugins/file.rs`).
- The two tunnel keys, `lattice/src/go/tunnel.rs` (the dev client) and
  `packages/cli/src/server/tunnel.ts` (the dev server), are private files,
  written with `atomic`. The first load of a run writes the key back, which
  makes the file of an earlier build private. When the write is refused, a new
  key is not written at all: it holds for that run.

### 8. Features and manifests

| File | Change |
|---|---|
| `forge/Cargo.toml` | `ssh = ["dep:russh", "pkcs8/encryption"]`, `ssh-test-server = []` (acts only with `ssh`); `russh = { version = "=0.67.1", default-features = false, features = [..], optional = true }` with the features of "The library"; `socket2` is pinned already |
| `forge/src/wire.rs:116` | `into_inner` also under `ssh` |
| `flux/Cargo.toml` | `ssh = ["forge/ssh"]`; `ssh-test-server = ["ssh", "test", "forge/ssh-test-server"]`, apart from `test`, because the dev client has `flux/test` and needs no SSH server |
| `flux/src/plugins/mod.rs` | `flux:ssh` in the resolver and loader (76), `"ssh"` in `BASE_CAPABILITIES` (291) |
| `flux/Makefile:40`, `:46` | `ssh` in both lists, `ssh-test-server` in the list of the `flux` binary, but not with the publish profile |
| `lattice/Cargo.toml` | `ssh = ["flux/ssh"]`, in `default` and `go` |
| `ore/Cargo.toml:162` | `Win32_Security_Authorization` |
| `.github/workflows/ci.yml` | `flux/ssh` at 69 and 102; `ssh` at 165, 167, 479, 485 (done, with commit 4), 222, 493; `russh` and `ssh-key` in the tree check at 82 |
| `.github/TOOLCHAIN.md` | A row for russh: the pin, its advisory feed (RustSec and the GitHub advisories of the project), "bump at each advisory" |
| `scripts/build-third-party-notices.ts:41` | `ssh` in flux's list; lattice's has it through `go` |

`Cargo.lock` changed as follows in a trial: 47 packages are new, all from
russh's tree. `curve25519-dalek` goes from 5.0.0-rc.0 to 5.1.0,
`ed25519-dalek` from 3.0.0-rc.0 to 3.0.0 and `hybrid-array` from 0.4.12 to
0.4.16; iroh uses the first two, so the p2p tests run in this commit.
`num-bigint` is there twice (0.4.6 and 0.5.1). No other crate is new.

### 9. Types, docs, example

| File | Change |
|---|---|
| `packages/flux-types/modules/ssh.d.ts` (new), `index.d.ts` | The API above with its contracts |
| `packages/flux-types/modules/fs.d.ts:85` | `private` |
| `packages/flux-types/README.md:52` | `flux:ssh` |
| `docs/runtime/index.md` | The module table (133) and the feature list (560) |
| `docs/guides/custom-runtime.md:88` | The feature, with its size. "A runtime without TLS" does not change: SSH has its own encryption |
| `docs/guides/coming-from-electron.md:69` | `ssh2` is `flux:ssh` |
| `okf/backlog/module-feature-flags.md`, `okf/horizon/runtime-optimization.md` | A section; the measured size row |
| `examples/ssh/` (new), in the form of `examples/wake/` | Host, user and password fields, the fingerprint to accept, a command, its output |

The scaffold lists no modules, so it does not change.

A packed iOS app gives no reason for the local network today; only the player
does. Add `internet` to `USAGE_DESCRIPTIONS` (`packages/cli/src/ios/plist.ts`)
with `NSLocalNetworkUsageDescription` and "the local network", its row in
`packages/cli/src/pack/docs.md`, and its test. `flux:net` needs it as much.

### 10. Tests

| Layer | File | Runs |
|---|---|---|
| Transport, session, channels, keys | `forge/src/tests/ssh/{transport,session,channel,keys,algorithms}.rs` | `cargo test -p forge --lib --features ssh ssh`, every desktop OS |
| Real servers | `forge/src/tests/ssh/real.rs`, `#[ignore]` | A Linux step of `test-forge`: `cargo test -p forge --lib --features ssh -- --ignored ssh::real --test-threads=1`. One thread, because logins at the same time meet the login limits of the servers |
| JavaScript | `flux/tests/ssh.test.ts` | `bun run sol test flux/tests/ssh.test.ts` |
| `private` | `ore/src/tests/file_private.rs`, `forge/src/tests/fs.rs`, `flux/tests/write.test.ts` | Their usual steps; ore's file also in the Windows step that runs `timezone` |
| The capability | `flux/tests/capabilities.rs` | "Test flux without capabilities" |

**The server.** `test_server.rs` runs russh's server on a thread and runtime
of its own, so a blocked test thread does not stop it. Its options are the
host keys, the login rules, the algorithm lists, the window, the variables,
the subsystems and the shell. A command line is its own script
(`test_program.rs`): `out 1000; say done; exit 3`. It records logins, open
sockets, received bytes, commands, signals and channel closes. A `SIGKILL`
ends a program at any step. A line with `deaf` needs two, and one with
`stubborn` does not end.
JavaScript reaches it as the module `flux:test/ssh-server` (`startServer`),
behind the feature `ssh-test-server` of a `flux` that is not published, typed
in `flux/tests/ssh-server.d.ts` beside `pem.d.ts`, and not in the published types.

**What russh's server cannot do.** The server that goes silent in a chosen
phase, or hangs up, is an option of `test_server.rs` (`Fault`). The server
that changes its host key on a rekey is written by hand
(`forge/src/tests/ssh/rekey_peer.rs`, one algorithm of each class): nothing
can stand between two sides whose keys belong to both.

| Row of "Done looks like" | Test | Break it with |
|---|---|---|
| 16 MiB, `exit 127`, terminal, shell, subsystem, generated key, jump | `real.rs`, both servers; the same in `channel.rs` | - |
| stderr not read | `channel.rs`: two floods of stderr with stdout between; a case that reads slowly and one that starts late, which lose nothing; a dropped view | Drop the overflow; drop the wait; wait again for an ended stream |
| Two reports of an end | `channel.rs`: a flood with long texts on a held channel, with the bytes the server sent; two reports as the channel opens; `Channels` alone | No count; count only channels with a state |
| stdout not read | `channel.rs`: `status()`, a second command, a ping | Take `exit` from the pump |
| `cancel()` | `ssh.test.ts` | Do not set `discards` |
| A full window, the echo server, the 64 KiB window | `channel.rs` | No read-ahead; 100 slots; no gate |
| `maxOutputBytes`, `kill`, a timeout | `channel.rs`, `ssh.test.ts`: the signals and the closed channel in the server's record. `real.rs`: no process is left | Do not close; close without the signals; `SIGKILL` first |
| A dropped child, `session.close()` after `kill()` | `channel.rs`, `ssh.test.ts`, `real.rs` | `SIGKILL` on the drop; a close without the signals |
| The program after a killed one | `channel.rs`: one that ends at its signal, at its stdin's end, and never; an open timeout shorter than the wait. `channel_end.rs`: the wait ends when the program is gone, not at the report. A session with no wait, with a short one, and with one that is longer than the channel stays open. `ssh.test.ts`: the option arrives. `real.rs`: ten killed programs, and one that leaves another behind; without a wait, OpenSSH did not run what it refused | No wait; one time for the wait and for the channel, in both directions; an option that is not used; a wait for the report; a wait to the end of the goodbye; a goodbye that is shorter than the wait; a goodbye that the report does not end, before the second `SIGKILL` and after it; the time of the server from before the wait; an open after it was given up |
| A second `SIGKILL` | `channel.rs`: a program that ignores the first one; one whose end is reported gets no other. `channel_end.rs`: when the second one goes out and when the wait ends, for a report at each time; a kill, a report and a close in every order, and what a waiter sees in the moment of each | No second one; one also after the end; no wait after it; a drop that counts as an end; the exit before the kill, or the signal after it; a signal that stays after the report, or comes after it |
| Pins, rekey, logins, prompts | `session.rs` | Accept every key; skip step 5 of the login |
| A goodbye past unread bytes | `transport.rs`: over a socket, the peer still sends; a peer that never closes gets the grace | Close at once |
| A login with a key | `session.rs`: the signature is made on another thread than the I/O thread | Sign in russh's loop |
| Encrypted keys | `keys.rs`: each envelope, with no, a wrong and the right passphrase, and one over each cost bound | Give the key to russh directly |
| No secret | `session.rs`: a logger that keeps all lines at trace, and every error text, of logins and of commands with a secret in the line, a variable and stdin | Put the password, the line or a variable into a message |
| Algorithms | `algorithms.rs`, `session.rs` | Leave out the strict entry |
| A link without FIN | `transport.rs`: a relay that stops to forward, idle and in a 4 MiB write | No stall timer |
| `signal` and `timeoutMs` in each phase | `session.rs` with the faults of the server; `ssh.test.ts` for `signal` | Drop russh's future in place of a trip |
| A flood, a silent server, a server that opens a channel | `session.rs`, `channel.rs` | Trip through russh's loop; no open timeout; accept |
| Reload | `ssh.test.ts`: an isolate ends with a session, with a login, and while a function of the app is asked; a session, a program and a stream that are collected | Keep a `SessionGuard` in the watch |
| The app's own functions | `ssh.test.ts`: they throw, reject, answer with a wrong type, answer never and answer late. `session.rs`, `transport.rs`: the server goes meanwhile | Leave out `peer_left`; settle the login with the wrong error |
| `connectOver`, a jump | `over.rs`: a `Conn` of a current-thread runtime that nobody runs, plain and TLS; a p2p stream; a session through a session, and the end of each one | Leave out `rehome`; keep the channel after the drop; writes that do not see the end |
| `private` | The mode, or on Windows one entry with the user's SID and the protected flag | `std::fs::write`; copy the permissions |

**Real servers in CI.** `.github/scripts/ssh-test-servers.sh` installs
`openssh-server` 9.6p1 and `dropbear-bin` 2022.83, makes a user with a
password and a key, starts both on loopback ports, and writes the address, the
fingerprint of the host key, the user and the key path to `$GITHUB_ENV`.
`real.rs` reads them and fails when one is not there. The package versions are
exact pins, and they come from a dated snapshot of the Ubuntu archive
(`snapshot.ubuntu.com`): the live archive drops a version with its next
update, and a pin to it would break CI on that day. `.github/TOOLCHAIN.md`
holds the pins. The step runs on the x64 Linux runner only: what differs from
server to server is the protocol, not the machine. Locally the script runs in
an Ubuntu container, never on the developer's own account. The script masks
the password in the log. While it installs, a policy file keeps the package
from starting the distribution's server on port 22. The step fails when no
test ran. The plan ran its
probe against both this way.

### Constants

| Name | Value | Reason |
|---|---|---|
| `SSH_WINDOW_BYTES` | 2 MiB | OpenSSH's own; 20 MB/s at 100 ms |
| `SSH_MAX_PACKET_BYTES` | 32 KiB | What every server takes (RFC 4253, 6.1) |
| `SSH_CHANNEL_SLOTS` | 16384 | Room for the adjusts and requests of a held channel; 80 bytes each, allocated on use |
| `SSH_ADJUST_BACKLOG` | `SSH_CHANNEL_SLOTS / 2` | The other half is for one stdin part and the other messages |
| `SSH_STDIN_CHUNK_BYTES` | 256 KiB | The gate acts between parts |
| `SSH_AHEAD_BASE_BYTES` | 4 MiB | Framing and control messages beside the credit |
| `SSH_STDERR_WAIT_MS` | 2000 | Longer than a busy frame or a slow start, short for a stdout that waits |
| `SSH_OPEN_TIMEOUT_MS` | 10000 | As the connect |
| `SSH_WAIT_FOR_KILLED_MS` | 1000 | The default of `waitForKilledMs`. A killed program is gone after one round trip. Longer only holds up the program after one that ignores its signals |
| `SSH_KILLED_LINGER_MS` | 1000 | How long the channel of a killed program waits for the report of the end. The second `SIGKILL` goes out after half of it |
| `SSH_TERM` | `xterm-256color` | The default `TERM` of a terminal |
| `SSH_ORIGIN` | `127.0.0.1`, port 0 | Where a connection through the server says it comes from (RFC 4254, 7.2); for the server's log, and no address of the device |
| `SSH_CONNECT_TIMEOUT_MS`, `SSH_KEEPALIVE_MS`, `SSH_KEEPALIVE_MISSED` | 10000, 15000, 3 | The defaults of the API; the last is OpenSSH's |
| `SSH_CLOSE_GRACE_MS` | 250 | One round trip on a slow link: the goodbye, and the server's own close |
| `SSH_UNREAD_MAX_BYTES` | 1 MiB | The default of both unread bounds |
| `SSH_OUTPUT_MAX_BYTES` | `BODY_READ_MAX_BYTES` | One cap for whole reads |
| `SSH_BANNER_MAX_BYTES` | 16 KiB | Text for a person |
| `SSH_MESSAGE_MAX_CHARS` | 512 | The server's text in an error |
| `SSH_KEY_TEXT_MAX_BYTES` | 64 KiB | The largest key, RSA with 8192 bits, has 6.4 KiB; the rest is for text around it |
| `SSH_RSA_MAX_BITS` | 8192 | What the `rsa` crate verifies, for a host key; for a user's key the same, 80 ms for a signature |
| `SSH_BCRYPT_MAX_ROUNDS` | 1024 | 5.5 ms a round on a desktop; `ssh-keygen` writes 16 to 32 |
| `SSH_PBKDF2_MAX_ITERATIONS` | 10,000,000 | OpenSSL writes 2048 |
| `SSH_KDF_MAX_MEMORY_BYTES`, `SSH_KDF_MAX_PARALLELISM` | 256 MiB, 16 | scrypt and Argon2; PuTTY writes 8 MiB and 1 |
| `SSH_ARGON2_MAX_PASSES`, `SSH_ARGON2_MAX_WORK_BYTES` | 1000, 6 GiB | The passes alone, and the memory times the passes: 5 s on a desktop. PuTTY writes about 20, 170 MiB in all |
| `SSH_DEFAULT_PORT` | 22 | RFC 4253, 4.1 |
| `SSH_CLIENT_ID` | `SSH-2.0-SolidRT` | No version of a library on the wire |

### Commits

Each one builds, passes its tests and gets its review.

1. **I/O runtime and `Conn::take`.** `forge/src/{io_runtime,source,net,wire,lib}.rs`
   and their tests. No behaviour change.
2. **`private`.** `ore/src/file_private.rs`, `ore/Cargo.toml`,
   `forge/src/fs.rs`, `flux/src/forge_plugins/file.rs`, `fs.d.ts`, tests, the
   Windows CI step.
3. **russh, keys, algorithms, errors, quoting.** The manifests of section 8
   for forge, `Cargo.lock`, `TOOLCHAIN.md`,
   `forge/src/ssh/{mod,keys,algorithms,error,quote}.rs`, their tests.
4. **Transport, connect, login, close.** `transport.rs`, `client.rs`,
   `test_server.rs`, the scripted peers, `transport.rs` and `session.rs` of
   the tests.
5. **Commands.** `channel.rs`: exec, stdin, the buffers, `output`, `kill`,
   `pty`, `shell`, `resize`, `subsystem`. Then the release measurement:
   4 MiB each way against the numbers of "Probe results".
6. **`session.connect` and `connect_over`.** `ChannelStream`, the carriers,
   `Stream::take_io`.
7. **Real servers in CI.** The script, `real.rs`, the step.
8. **flux error plumbing.** The first five rows of the flux table in section
   5. No behaviour change.
9. **`flux:ssh`.** The plugin, `ssh.js`, `flux:test/ssh-server`, the features
   of flux and lattice, the types, `ssh.test.ts`, `capabilities.rs`, the CI
   lists.
10. **Docs and example**, the reason for the local network in a packed iOS
    app, the size row, the iOS build, and the Android run: a transfer, and a
    live clip paced at the floor (`LIVE_MIN_LATENCY_US`) beside 16 to 48 busy
    channels and several logins at once, with the underrun counter and how
    long the I/O thread is held. The item moves to `okf/done/`.

### Behaviour this plan adds

Decided by the coordinator on 2026-12-26. For the maintainer to read, and to
overturn, with the surface review. The item did not say these.

| Behaviour | Why |
|---|---|
| An app function that throws rejects `connect` with the app's own error | An `SshError` would hide it |
| A full stderr that is not read holds stdout for up to 2 s, once, also when nobody ever read it. `stderr.cancel()` turns it off | Without it a program with much stderr fails for an app that reads it slowly or starts late |
| A program that reports its end twice ends the session with `protocol` | A server could fill the memory with the texts of the reports |
| A connection that is lost while the user is asked ends `connect` at once | The user would answer for a server that is gone; OpenSSH's own server hangs up after two minutes |
| `close()` and `abort()` on an `SshStream` that `connectOver` took do nothing | As on a `Conn` that was taken: the connection has another owner |
| `authMethods` is `[]` when the server ends the login | It names none |
| `output()` past `maxOutputBytes` is an `Error`, not an `SshError` | It is the app's own bound; no code fits |
| `kill()`, a timeout and `output()` over its bound send `SIGKILL`; a dropped child gets none | A program that lives on keeps its place in the session. One that the app lets go can be meant to go on |
| `kill()` sends the end of stdin too | Servers that ignore the signal, and processes that Dropbear does not signal, often end with their stdin |
| After `kill()` the next program of the session starts up to 1 s later | Without the wait the server can refuse it |
| Signals that were asked before `session.close()` still go out | The app asked for them |
| A key with an extreme cost is `format` | Input from outside |
| Every packed iOS app with `internet` has a text for the local network prompt | iOS shows it only when the app connects there |
| `private` rejects for a file of another user and on a file system that keeps no permissions (FAT, some mounts and shares). The dev player and the dev server then keep a new tunnel key for that run only, have a new identity (a new ticket) on the next run, and log one warning | Such a file is not private, whatever the write sets. A plain file in its place would hide that |
| The server sees `SSH-2.0-SolidRT` | russh would show its name and version |

### Risks

- **Second systems.** The SSH tests ran on Windows and macOS, and the iOS
  builds passed, the example app in the simulator included. Not seen: a real
  iOS device with its prompt for the local network, and the tests with
  symlinks on Windows, which need a privilege that CI's runner has.
- **The I/O thread is shared** with the media sources. A 4 MiB message held
  it for 24 ms on the tablet, and busy channels with logins beside them for
  10 to 17 ms on the desktop, both in release. The Android run
  (Android 12, arm64, release, over USB at 31 to 35 MiB/s) settled it: a live
  clip at the 0.15 s floor had no buffering and no underrun beside a 64 MiB
  transfer each way, 48 busy channels, or 8 logins at once, three runs each.
  The longest stretch of the thread without a wait was 51 ms, and a source
  that stalls for 130 ms does not buffer either. SSH gets no thread of its
  own. A faster link than USB was not measured.
- **Very small packets.** A server that sends one byte per packet has more
  framing than `SSH_AHEAD_BASE_BYTES` allows for. The read-ahead then stops,
  and the stall timer ends a session where both sides wait.
- **russh's internals.** The slots, the credit at the take and the late
  `disconnected` are not documented by russh. The tests of commit 4 and 5
  hold them, so a bump that changes one fails there.

## Follow-up of 2026-12-27: `close()` of a program

An app that ran a launcher on a device (stop a service, run a program, start
the service again) had no way to end one program and let the launcher clean
up: `kill()` sends SIGKILL, for which no shell runs its `trap`, and
`session.close()` ends every program of the session.

| Decision | Reason |
|---|---|
| `child.close()` closes the channel and sends no signal, as `SshStream.close()` and a dropped child do | The three are one mechanism in `forge::ssh` (`ChannelState::close`) |
| `kill()` after `close()` does nothing, with a name or without one | Its signal would go out or not by when the task of the channel ends |
| The next program does not wait for a closed one | Nobody asked it to end, so its end is not near |
| The `timeoutMs` of a command and `maxOutputBytes` still kill | An app that needs a clean end has a timer of its own and `close()` |
| `close()` sends CHANNEL_CLOSE and nothing is read after it. Rejected: end stdin, and go on reading and dropping the output until the program ends | A program that never ends would send its output over the network unseen for the life of the session. The app can ask for that way itself: close `stdin`, cancel both outputs, wait for `status()` |

Seen at OpenSSH 9.6 and Dropbear 2022.83, with a script that has a
`trap ... EXIT`:

| | OpenSSH | Dropbear |
|---|---|---|
| `child.close()`, `session.close()` | It cleans up | It cleans up |
| `child.kill()` | It does not | It does not |
| Output after `close()` | SIGPIPE, which ends a script that does not ignore it before it cleans up | Goes on for the window (2 MiB). Then the program stops until the session ends: Dropbear still counts the window, and russh forgot the channel |
| `close()` with a terminal | SIGHUP | The program gets nothing, no end of stdin either |

### Upload to Dropbear over WiFi

The question was whether an upload over WiFi is slower than with OpenSSH's
`ssh`, 3 MiB at a time. It is not. An ARMv7 device with two cores and Dropbear 2025.89, over WiFi
(6 ms round trip), release, the two clients in turns, median (range):

| | `-W` of Dropbear | `flux:ssh` | `ssh` |
|---|---|---|---|
| On an open connection, 9 each | default | 756 ms (689 to 823) | 842 ms (764 to 888) |
| The same | 262144 | 190 ms (156 to 223) | 212 ms (179 to 285) |
| With a login for each, 8 each | default | 908 ms (820 to 980) | 1007 ms (953 to 1072) |
| The same without the login, in writes of 16 KiB, 8 | default | 643 ms (634 to 699) | |
| The same without the login, in one write, 8 | default | 724 ms (642 to 778) | |
| The login alone, 16 and 8 | default | 178 ms (172 to 202) | 213 ms (199 to 228) |

The time of `ssh` has the start of its program in it, and on an open
connection the start of the channel too. So `flux:ssh` is not
slower here, and the table does not show that it is faster.

The window of Dropbear (24 KiB by default) is the limit of both clients: 3 MiB
is 128 windows, and each one takes a round trip. The same on the desktop, with
`netem` on the loopback, median of 6: 271 ms at a delay of 1 ms each way and
669 ms at 2.5 ms, where 128 round trips are 256 and 640 ms (`ssh`: 284 and
855 ms; the last is more than its start explains, and nobody looked for the
cause).
