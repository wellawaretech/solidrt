---
title: flux:ssh - an SSH client in the runtime
description: An app can reach another machine over SSH only by starting the ssh program through flux:subprocess, which iOS forbids and Android does not have; add a flux:ssh client over a forge::ssh core (commands and shells in the shape of flux:subprocess, streams in the shape of flux:net, an explicit host key, key generation), the same on every target, on the russh crate, which the maintainer accepted as an exception to the single-publisher rule.
created: 2026-12-26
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
  only while its own stdout buffer has room. The unread stdout of one command
  is at most `maxUnreadStdout` plus one window (`SSH_WINDOW_BYTES`).
- **An unread stderr never stalls stdout.** Past `maxUnreadStderr` the stream
  gives what it holds and then errors, later bytes are dropped, and stdout
  goes on. An error, not silent loss.
- **An unread stdout is backpressure.** The remote program waits. russh keeps
  both streams of a channel in one ordered queue, so stderr behind a held
  stdout is held too. `stdout.cancel()` drops stdout instead and frees the
  window.
- **The exit status does not use that queue.** forge takes it from russh's
  handler callbacks (`exit_status`, `exit_signal`, `channel_close`), so
  `status()` settles while stdout is held.
- **Another channel, and the keepalive, go on** while one is held. russh does
  this itself, with one exception: each control message takes a slot in the
  held channel's queue, and the session loop waits for a free one. A server
  that sends more of them than `SSH_CHANNEL_SLOTS` stalls its own session.
- **So ending a session never depends on russh's loop.** forge owns the
  transport under russh, with a switch that makes its reads and writes fail.
  `close()`, `signal`, `timeoutMs`, the keepalive bound and the engine
  teardown trip it. russh's own `Handle::disconnect` is the polite path only.

The transport is needed for three more faults of russh alone:

| Case | russh alone | With the transport |
|---|---|---|
| The connect is dropped during the key exchange | The socket stays open (seen 4 s later) | It closes at once |
| The link dies during a write | The keepalive timer does not run; only the OS timeout ends it | A write without progress for the keepalive time fails |
| Large writes on Windows | The kernel takes the whole write | `forge::wire::BoundedWrite`, as every other writer |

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

  type RemoteCommand = {
    line: string
    output(): Promise<RemoteOutput>     // { code, signal, success, stdout, stderr }
    spawn(): Promise<RemoteChild>
  }

  type RemoteChild = {
    stdin: WritableStream<string | Uint8Array>
    stdout: ReadableStream<Uint8Array>
    stderr: ReadableStream<Uint8Array>
    kill(signal?: SignalName): void     // the names of flux:process
    resize(cols: number, rows: number): void
    status(): Promise<{ code: number | null; signal: string | null; success: boolean }>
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
| A server without a key of a pinned type | Rejects with `host-key`, without `hostKey`. |
| Rekey | The server must present the same key again, or the session closes with `host-key`. |
| `auth` | Tried in order. After a partial success the next entry continues. `session.authMethod` is the last one. |
| Keys | Read: OpenSSH, PKCS#8, PKCS#1 and PPK, also encrypted. Written: OpenSSH, with `publicKey` as an `authorized_keys` line. A key that does not read rejects with `key`. |
| `timeoutMs` | Covers the name lookup, TCP, the handshake and the login, without the time spent in the app's own functions. |
| `signal` | Rejects with the signal's reason and closes the socket, in every phase. |
| `keepAlive` | Closes the session with `disconnected` after `maxMissed` unanswered probes. It also bounds a write: one without progress for `intervalMs * (maxMissed + 1)` ends the session. `false` turns both off, and then nothing bounds a dead link. |
| `connectOver` | The stream is spent at once, as with `startTls`. `session.close()` closes it. |
| `closed` | Always settles; `error` is `null` after `close()`. A connection lost during the login is `disconnected`, not `auth`. |
| `banner` | The server's text before the login (RFC 4252, 5.4), cut at `SSH_BANNER_MAX_BYTES`. |
| Reconnect | Never automatic. The app decides on `closed`. |
| Prompts, files, environment | The runtime asks the user nothing. It reads no `~/.ssh`, no agent and no environment variable. |
| Secrets | No error and no log line holds a password, a passphrase or key text. |
| Socket | `TCP_NODELAY` is on. |

### Commands

| Item | Contract |
|---|---|
| `line` | The remote shell reads it. `quotePosix` quotes values for a POSIX shell; it is a separate call because the remote shell can be another one. |
| Opening | `spawn()`, `shell()`, `subsystem()` and `connect()` reject with `timeout` when the server does not answer in `SSH_OPEN_TIMEOUT_MS` (10000), and with `refused` when it says no. A server limits the open channels of a session (OpenSSH: 10). |
| `env` | Most servers refuse variables they do not list, and Dropbear refuses all. A refusal rejects with `refused` and names the variable. |
| `pty` | Off: the bytes arrive unchanged. On: a terminal, with stderr inside stdout. `resize()` without it throws. `shell()` without it is a shell on plain streams. |
| `stdin` | A write waits while the window is full. `close()` sends EOF and the streams stay readable. |
| `kill()` | Closes the channel at once; the session stays open. SSH gives no promise that the remote process ends. |
| `kill("SIGTERM")` | Sends the signal request, which a server may ignore. A name outside RFC 4254, 6.10 (`SIGSTOP`, `SIGCONT`) throws. `status()` reports the same names. |
| `status()` | Settles when the server reports the exit. `{ code: null, signal: null, success: false }` after `kill()` and for a channel closed without a report. Dropbear reports the exit after it sent the last output, so there an unread stdout larger than the window holds it back. |
| `output()` | Rejects with `timeout` after `timeoutMs`, and past `maxOutputBytes` (Node's `maxBuffer`). |
| Lost connection | The streams error, and `status()` rejects with `disconnected`. |
| A dropped `RemoteChild` | forge closes its channel; russh does not. |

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
| `kill(signal?)`, `pty`, `resize` | Own names here: [subprocess-and-worker-control](../backlog/subprocess-and-worker-control.md) plans the same for `Child`. The shapes here are the shapes there. `kill()` closes a channel here and ends a process there; SSH has nothing stronger. |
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
| Name lookup, TCP, `BoundedWrite` | `forge::net` and `forge::wire`, as they are. forge never calls `russh::client::connect`; it gives russh the transport through `connect_stream` |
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

**A `Conn` is tied to the runtime that opened it.** On a current-thread host
a session over one stops while JavaScript runs. The plan settles this: a
plain TCP `Conn` can move to the I/O runtime; for a TLS `Conn` and a
`P2pStream` it finds out whether they can, or the `.d.ts` states the limit.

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
which forge already uses. The cost is real: about 45 new crates with every
algorithm above turned on, and a pin that must move often. The fallback, if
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
| Android tablet (SM-T500, arm64) | 53 ms | 60 ms | 24 ms | 14 ms |

- 24 ms is more than a frame at 60 Hz: the session needs its own thread.
- AES-GCM and AES-CTR are 20 to 30% faster on the tablet, too little to
  change the default order.
- Size on Linux x86-64, stripped, over a program with tokio and AWS-LC:
  2.2 MB with the always-on algorithms and AES, 3.4 MB with ECDH, ML-KEM,
  ECDSA, RSA and encrypted keys. Upper bounds: the program holds a server
  too, and `kex-dh` and `hash-sha1` were not in it.
- Against OpenSSH: public key login, exit status with 100 kB unread, a
  refused `env`, a signal.
- Against Dropbear 2025.89 over WiFi: a wrong pin refused before the login,
  public key login, exit code 127, three commands at once, 16 MiB through
  `cat` unchanged. It offers `ssh-ed25519`, `mlkem768x25519-sha256`,
  `chacha20-poly1305`, AES-CTR and `hmac-sha2-256`, and no AES-GCM.

Not measured: builds for iOS, Windows and macOS; password login against a
real server.

## Steps

1. **Plan**: the forge transport on paper against the table in "The hardest
   requirement", and the `Conn` question of "Placement".
2. `forge::ssh`: transport, connect, host key, login, keys, commands,
   keepalive, with the flux plugin, the feature and the types.
3. `pty`, `shell`, `resize`, `subsystem`.
4. `session.connect` and `connectOver`.
5. `private: true` on `write` in `flux:fs`:

   | Case | Contract |
   |---|---|
   | A new or an existing file | `ore::file_private::write`: owner-only before the content goes in |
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
| stderr filled and not read | stdout goes on; stderr errors past its bound. |
| stdout not read | `status()` of a program that exited settles; another command and the keepalive go on. |
| `stdout.cancel()` on a held stdout | The remote program goes on. |
| A stdin write against a full window | Waits, then resumes. |
| `output()` past `maxOutputBytes` | Rejects; the channel closes. |
| `kill()`, `kill("SIGTERM")` (real) | The channel closes; `signal` is `SIGTERM`. |
| `pty`, `resize`, `shell`, `subsystem` (real) | A program sees the terminal and its new size; each opens and ends. |
| **Host key and login** | |
| Wrong pin | `host-key`, and the server saw no login request. |
| A typed pin, a server with two host keys | The pinned type is negotiated. |
| A rekey with the same key; with another | Goes on; closes with `host-key`. russh's server cannot change its key, so the second needs a server made for the test. |
| Wrong password; keyboard-interactive | `auth`, with `authMethods`; the login passes. |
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
| A server that never answers an open, an `env` or an `exec` | `timeout`. |
| The server opens a channel | Refused. |
| Reload with open sessions | The server sees each one close. |
| **Around it** | |
| A jump through one server to a second (real) | A command runs on the second. |
| `private` on a new file, on a 0644 file, with `atomic` | 0600 at every moment; on Windows the access list names the owner alone. |

Also: a device run on Android, an iOS build of forge with `ssh` (its device
run belongs to [ios-target](../backlog/ios-target.md)), a build without the feature
links no `russh` and has no `"ssh"` capability, and the size row in
[runtime-optimization](../horizon/runtime-optimization.md).

## Platform facts to document

- iOS suspends an app in the background and its sockets die; `closed`
  reports it after the return. It also asks the user before the first
  connection to the local network, and the app's `Info.plist` must give the
  reason. Check what a packed app declares today: the player does.
- Android needs the `internet` use, which is on by default. `internet:
  false` drops the permission and no capability (`lattice/src/manifest.rs`),
  so `flux:ssh` is there and each connect fails with `unreachable`.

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
