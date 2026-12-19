---
title: Review of the forge crate
description: An architect's review of forge, the portable capability layer (HTTP, fs, sqlite, subprocess, p2p, codecs, audio mixer, wasm, barcode, ktx2): verdict, strengths, defects with file:line and failure scenarios, layering and dependency and style findings, the capability gaps against what a shipping desktop and mobile app needs, and prioritized recommendations.
created: 2026-12-10
---

# Review of the forge crate

Scope: `forge/Cargo.toml`, `forge/build.rs`, every module under
`forge/src/` (read in full), the test tree `forge/src/tests/`, the CI
jobs that build and test it (`.github/workflows/ci.yml`), the root
`CLAUDE.md` and `okf/design/platform-layering.md`. Line numbers are those
of the working tree on 2026-12-10.

Verification run: `cargo test -p forge --features
video-encode,wasm-native,http,p2p,p2p-relay,barcode -- --test-threads=1`
(the CI command) passed: 372 tests, 0 failed, 81.9 s. `cargo clippy -p
forge` with the same features plus `ktx2` finished with 0 errors and 17
warnings (6x "Vec<T> is already on the heap", 3x "manual
is_multiple_of", 2x "map_or can be simplified", 2x "doc list item without
indentation", and one each of complex type, loop index, manual checked
division, field assignment after Default). No bare `.unwrap()` exists
outside `src/tests/`.

## Verdict

forge is close to engine-level quality and well above the median for a
crate of its size: the module boundaries are clean (no scripting-engine
type anywhere, every result crosses as a plain value or a `Value`),
cancellation and shutdown are designed rather than bolted on
(`stream::Closing`, `CancellationToken` per socket, epochs in the video
reader), the `unsafe` is confined to hand-written FFI modules with SAFETY
notes and ABI checks at init, the TLS layer is more careful than most
(pins replace the chain check, resumption keyed by trust policy, constant
time token digests), the dependency pins follow the house rule to the
letter, and the test suite is broad and green. What keeps it short of
"ship it and forget it" is a set of robustness holes at the OS and network
edges that a shipping app will hit: an HTTP server whose idle timeout is
silently disabled, a subprocess `output()` that deadlocks on a child that
writes before it reads, an atomic write that is not durable across power
loss, a WAV reader that allocates whatever a corrupt header says, a fetch
client with no timeouts at all, one decode thread shared by every
streaming clip, and compressed-texture tests that CI never runs. None of
these is deep; all are fixable in a day each. The capability set is
strong on networking, media and p2p and thin on cryptography (digest
only), on storage beyond sqlite, and on everything that needs the OS
(notifications, background work), which the layering plan correctly
routes to `ore` but which does not exist yet.

## Strengths

- Engine independence is real, not aspirational: `forge/src/lib.rs:15-18`
  states the contract and the code keeps it. Hosts receive `Value`
  (`forge/src/value.rs:16-25`), `ByteStream` (`forge/src/stream.rs:33`),
  traits (`WsDispatch` at `forge/src/websocket.rs:416`, `AudioSink` at
  `forge/src/video/transport.rs:521`) or plain structs; no hyper, reqwest,
  rusqlite, iroh or libvpx type crosses a public boundary
  (`forge/src/http.rs:4-7`, `forge/src/fetch.rs:4-6`,
  `forge/src/p2p/endpoint.rs:6-11`).
- Cancellation and teardown are first-class. A duplex ends through one
  shared `Closing` whose read half reports end-of-stream or the abort
  reason (`forge/src/stream.rs:153-208`); every socket type has a
  `close()` that releases the fd and unblocks the pending await
  (`forge/src/net.rs:26-32`, `:299-324`, `:563-575`, `:658-663`); the
  video reader interrupts a blocked network read for a seek or close
  (`forge/src/reader.rs` via `source::Handle::interrupt`,
  `forge/src/source.rs:381-409`); the player never blocks its caller and
  publishes `exited` last (`forge/src/video/worker.rs:183-185`,
  `:273-278`).
- Bounded resources where it matters: the p2p accept backlog and pending
  handshake pool (`forge/src/p2p/endpoint.rs:99-134`), the recorder's
  input channel and live sink (`forge/src/video/record.rs:35`, `:101`),
  the reader's byte cap (`forge/src/video/reader.rs:37`), the WebM
  element cap checked before any allocation (`forge/src/video/webm.rs:74`,
  `:905-910`), the cache header cap (`forge/src/cache.rs:26`), the fixed
  worker pools for CPU-bound codecs (`forge/src/workers.rs`,
  `forge/src/compression.rs:35`, `forge/src/ktx2/mod.rs:167`, `:344`).
- The per-host fetch limiter is a small, correct piece of engineering:
  permits ride the response body, HTTP/2 hosts skip the cap, a lowered cap
  is honoured through a ledger of owed permits, 429 cooldowns extend and
  never shorten (`forge/src/fetch.rs:241-524`).
- `source.rs` is a model streaming byte source: generations make a
  restart race-free, reconnects are bounded by backoff and an outage
  budget, a producer must refuse a source that changed under it
  (`forge/src/source.rs:93-102`, `:525-598`, `:667-715`).
- TLS: pin verifier and per-host trust that still verify handshake
  signatures (`forge/src/tls.rs:9-23`, `:588-595`, `:689-737`), session
  resumption keyed by the full options identity so a session verified
  under one trust policy never serves another (`:31-38`, `:95-167`),
  certificate renewal in place (`:294-323`), and relay tokens compared as
  digests with no early exit (`forge/src/p2p/relay.rs:348-382`). Relay URL
  parsing refuses every ambiguity (`forge/src/p2p/endpoint.rs:1535-1583`)
  and never echoes the secret.
- Hand-written FFI is done the way the dependency rule asks: one `ffi.rs`
  per library, opaque structs, the ABI version checked at init
  (`forge/src/video/vpx/ffi.rs:21-24`, `:117-122`), struct sizes asserted
  at compile time (`:274-281`), every `unsafe` block carrying a SAFETY
  note (`forge/src/video/vpx/mod.rs`, `forge/src/wasm/native.rs:326-337`,
  `:417-425`). The wasm native backend's re-entrancy design (published
  caller and handler with a restoring guard) is subtle and correctly
  argued (`forge/src/wasm/native.rs:6-20`, `:253-271`).
- The audio engine keeps the realtime rules in its core: no allocation,
  no lock, no log in `apply`/`render` (`forge/src/audio/mixer/engine.rs:1-6`),
  a lock-free SPSC ring with a seqlock for the discard point
  (`forge/src/audio/mixer/ring.rs`), sample-accurate ramps, and voices
  freed on the control thread (`:741-752`).
- Error messages are specific and name the field at fault
  (`forge/src/tls.rs:515-570`, `forge/src/p2p/relay.rs:85-145`); kinds an
  app can key on exist where it matters (`forge/src/video/mod.rs:79-96`).
- Tests: 372 in-crate tests covering decoders against fixtures with
  recorded provenance (`forge/src/tests/data/README.md`), the HTTP and
  WebSocket paths against a real hyper server, TLS against a private CA,
  the p2p relay end to end, the live player's buffering rule, and pure
  functions (mDNS correlation, WebM seek index, audio sync) in isolation.
  Module docs explain the why, not just the what, and cite the `okf/`
  notes they come from.

## Defects

Severity: High = data loss, hang or crash reachable from ordinary app
use; Medium = robustness or security hole reachable by a hostile peer or
a plausible edge; Low = correctness or quality issue with a narrow blast
radius.

### High

1. `forge/src/subprocess.rs:120-133`, `run_output` writes the whole stdin
   before it starts reading stdout and stderr. Scenario: an app runs
   `output()` with a 1 MiB stdin through a filter that echoes as it reads
   (`sort`, `gzip`, `cat`, any formatter). The child fills the 64 KiB
   stdout pipe and blocks on write; the parent is still blocked in
   `write_all` on stdin at `:122`; neither side progresses. The timeout at
   `:128` wraps only `wait_with_output`, so with or without a timeout the
   call never returns. Fix: spawn the stdin write as a task (or
   `tokio::join!` it with `wait_with_output`), and put the timeout around
   both.

2. `forge/src/fs.rs:330-351`, `write_atomic` renames the temporary file
   without `sync_all` on it (and without syncing the directory). The doc
   at `:324-326` promises that a crash mid-write leaves the old file
   whole; that holds for a process crash, not for a power loss, where
   ext4 and f2fs (every Android device) can commit the rename before the
   data and leave a zero-length file at the target. Scenario: the app
   saves its state file with `write_atomic`, the phone's battery dies, the
   next launch finds an empty settings file. Fix: `file.sync_all()` before
   the rename (behind an explicit knob if the cost matters for hot paths).

### Medium

3. `forge/src/http.rs:487` and `:547`, the `http1::Builder` is built
   without `.timer(TokioTimer::new())`, and `:543` the same for `http2`.
   hyper 1.13 then disables its default 30 s header read timeout with a
   `warn!` ("timeout header_read_timeout has default, but no timer set",
   hyper `src/common/time.rs:73-79`). There is also no idle keep-alive
   timeout and no cap on accepted connections in `accept_loop`
   (`:566-580`). Scenario: a `serve` on the LAN (the dev tunnel, a kiosk
   app) receives connections from a client that sends nothing; each holds
   a task and a socket forever; a few thousand of them exhaust fds and
   the server stops accepting. Fix: set the timer, a header read timeout,
   an idle timeout, and a connection semaphore with an explicit knob.

4. `forge/src/audio/wav.rs:105`, `vec![0u8; size as usize]` with `size`
   the `fmt ` chunk's declared length, read straight from the file. A
   corrupt or hostile WAV (one downloaded, or one a user picked in a
   dialog) declaring `0xFFFFFFF0` asks for a 4 GiB allocation; Rust aborts
   the process on allocation failure. The `data` chunk is clamped at
   `:111-121` but no other chunk is. Fix: cap `fmt ` (and any chunk read
   into memory) at a named constant well under the file size, as
   `video/webm.rs:74` does for EBML.

5. `forge/src/audio/mixer/stream.rs:124-139`, one `sol-audio-decode`
   thread fills every streaming clip in turn, and `Job::fill` calls the
   decoder's blocking `read` and `seek`. A clip streamed over HTTP
   (`source::Reader::read` blocks up to `STREAM_STALL_MS` 8 s per stall
   and up to `RECONNECT_OUTAGE_MS` 30 s across reconnects,
   `forge/src/source.rs:65-71`) blocks the fill of every other streaming
   clip, including local ones, until it returns. The module doc at
   `stream.rs:5-6` ("a decoder that stalls starves its own ring and
   nothing else") does not hold. Scenario: background music streamed
   from a server that stalls silences the local ambience loop within half
   a second. Fix: one thread per network-backed clip, or make the fill
   non-blocking by moving network decoders to their own thread.

6. `forge/src/fetch.rs:52-53` and `:63-68`, the reqwest client has no
   `connect_timeout`, `timeout` or `read_timeout`, and `do_fetch` adds
   none. The same for the WebSocket client's `TcpStream::connect` and TLS
   handshake at `forge/src/websocket.rs:835`, `:855-858`. A fetch to a
   black-holed address waits the kernel SYN timeout (about two minutes on
   Linux), and a server that accepts and never answers holds the request
   for good unless the host drops the future. `source.rs` has stall
   detection (`:600-611`); fetch has none. Fix: a connect timeout and a
   stall timeout with defaults and an opt-out, per the API design rule
   that a default never ships without a knob.

7. `forge/src/image.rs:28`, `image::load_from_memory` runs with the
   crate's default limits (no width or height cap, 512 MiB allocation
   cap, image 0.25 `src/io/limits.rs:49-55`), then `to_rgba8()` and the
   premultiply pass copy again. A 16384 x 16384 PNG from a URL costs about
   1 GiB on a phone with 2 GiB free. Fix: an explicit `Limits` with a
   dimension cap, as a named constant, and a way for the host to raise it.

8. `forge/src/websocket.rs:443` and `:891`, `FragmentCollectorRead` keeps
   fastwebsockets' default 64 MiB message cap (nothing calls
   `set_max_message_size`), the server never pings and has no idle
   timeout, and the outgoing queues are unbounded (`:209`, `:892`): the
   backpressure value is reported (`:235-250`) but never enforced, so a
   host that ignores `-1` and keeps publishing to a stalled client grows
   memory without bound. Fix: a message size knob, a server-side ping
   interval, and a hard queue cap that closes the socket.

9. `forge/src/tests/mod.rs:18-19` gates the ktx2 tests on the `ktx2`
   feature, and the CI command at `.github/workflows/ci.yml:146,148` does
   not enable it. The compressed-texture codec (the transcoder, the
   encoder, the zstd path, the fixture from another writer) is never
   tested in CI; it is only `cargo check`ed through `flux/ktx2` at
   `ci.yml:60`. Fix: add `ktx2` to both forge test commands.

10. `forge/src/fetch.rs:648-650`, `:669-683`, the disk cache is keyed by
    URL alone and ignores request headers and `Vary`. With `ForceCache`,
    a GET sent with user A's `Authorization` is stored and then served to
    a GET for the same URL with user B's credentials (or none). Fix: fold
    the credential-bearing headers (or an explicit cache key the app
    supplies) into the key, or refuse to cache responses to requests that
    carried `Authorization` or `Cookie`.

11. `forge/src/wasm/native.rs:69-89` and `forge/src/wasm/interp.rs:55-59`,
    neither engine sets fuel, epoch interruption or a memory limiter. A
    guest `loop {}` hangs the host thread for good (`forge/src/wasm/mod.rs:252`
    is synchronous), and `memory.grow` can take the whole 4 GiB a module
    declares. Fix: an epoch deadline per `call` and a `ResourceLimiter`
    with defaults and knobs; report in the same `String` error channel.

### Low

12. `forge/src/audio/mixer/device.rs:77`, `Shared::stats` takes the
    engine mutex from the control thread while the audio callback takes
    the same mutex blocking at `:94`. The header comment at `:9-12` says
    nothing else locks it while the device is open; `audio_stats`
    (`forge/src/audio/mixer/mod.rs:743-757`) does, on every stats read.
    The hold is short, but it is a blocking lock on the realtime thread.
    Fix: publish the two counters as atomics.

13. `forge/src/p2p/endpoint.rs:609-612` and `:635`, the doc says bind
    "runs on a worker thread (`tokio::spawn`), not the caller's thread",
    which is true only on a multi-thread runtime; flux's binaries run
    `current_thread` (`forge/src/source.rs:15-17`), where `tokio::spawn`
    runs on the caller's thread and the Android stall the comment
    describes is not avoided. Fix: `spawn_blocking` for the blocking part,
    or correct the comment.

14. `forge/src/fs.rs:96-99`, `is_asset_path` checks the prefix and
    `resolve` then does `base.join(path)`, so `assets/../x` reads outside
    the mounted directory while being treated as an asset path (and
    refused for writes by `check_writable`). The mount is about
    relocation, not sandboxing, and the paths are the app's own, so this
    is a consistency issue, not a boundary breach. Fix: reject `..` in an
    asset path, or clean and prefix-check as `path::resolve_within` does.

15. `forge/src/sqlite.rs:291-296` and `:307-319`, the update hook and
    authorizer are installed with `.expect(..)` on the actor thread after
    `open_tx` has already answered `Ok` (`:279`). A failure there panics
    the thread and every later call reports only "database is closed".
    Fix: install the hooks before answering the open, and answer with the
    error.

16. `forge/src/cache.rs:82`, the tee channel into the cache writer is
    unbounded; a fast network and a slow disk hold up to the per-entry
    cap (`max_bytes / 4`) in memory per in-flight store. Bounded by
    design, but the bound is a quarter of the cache cap per concurrent
    download, which on a 256 MiB cache is 64 MiB each. Fix: a bounded
    channel that drops the entry (not the consumer's bytes) when the
    writer falls behind.

17. `forge/src/net.rs:720-730` documents `Unsupported` for Windows, but
    `Socket::new(ICMPV4, DGRAM)` can succeed there and the failing
    `send_to` at `:743` reports `Timeout`; a caller cannot tell "host
    silent" from "cannot ask" on that platform as the doc promises.

18. `forge/src/process.rs:184-190`, `exit` runs no destructors, so an
    `sqlite` actor mid-transaction, a `WebmWriter` mid-clip and an audio
    device stay as they are. Documented (`:181-183`), but the mixer's
    `close` and the recorder's `stop` exist for this; a host-level
    "shutting down" hook would let them run.

## Layering, dependencies and style

### Layering

The crate honours "names no scripting-engine type" everywhere, and it
reaches `ore` where the design says it should (content providers at
`forge/src/fs.rs:137-180`, the audio device at
`forge/src/audio/mixer/device.rs:152-178`, process facts at
`forge/src/process.rs:62-64`, the video-encode fact at
`forge/src/video/encode.rs:94-108`). `lib.rs:10-14` acknowledges the OS
code it still holds (AMediaCodec, the terminal). The full list of
platform conditionals outside tests, each a candidate for `ore` under
rule 1 of `okf/design/platform-layering.md`:

- `forge/src/process.rs:128-178` (`cfg(unix)` signal streams), `:195-220`
  (glibc `mallopt`, `cfg(all(target_os = "linux", target_env = "gnu"))`),
  `:229` and `forge/src/process/crash.rs:124-199` (the Win32 last-chance
  exception filter). The allocator setting and the crash filter are
  process-wide OS facilities with no portable half; they belong in `ore`.
- `forge/src/subprocess.rs:159-162` (process group / creation flags),
  `:194` (`CREATE_NEW_PROCESS_GROUP`), `:312-339` (exit signal names).
- `forge/src/tty.rs:23-31`, `:161` (foreground job check, Windows ANSI).
- `forge/src/video/transport.rs:128-141` (`CLOCK_MONOTONIC` through
  rustix on unix): the one clock that must match Android's
  `releaseOutputBufferAtTime`; a clock facility is `ore`'s by the design
  doc's own list.
- `forge/src/video/mod.rs:35-45`, `:59-73`, `forge/src/video/encode.rs:56-69`,
  `:113-144`, `forge/src/video/texture.rs:62-82`,
  `forge/src/video/mediacodec/` and `forge/src/video/plane.rs`: the
  AMediaCodec halves, acknowledged in `lib.rs:11`. The JNI-free NDK calls
  are a defensible exception, but `plane.rs` takes a `NativeWindow` and
  `encode.rs:134-143` spawns a probe thread: both are the kind of OS fact
  the design doc assigns to `ore`.
- `forge/src/net.rs:618` (`SO_REUSEPORT` on unix) and
  `forge/src/p2p/endpoint.rs:1526-1530` (the Android GSO workaround): the
  first is a socket option difference, the second a transport fact of a
  dependency; both are small and well commented.

None of these is new work landing in the wrong crate; they are the
"existing OS code moves when a feature touches it" debt the design doc
names. The mallopt and crash-filter pair are the clearest misplacements
because they have nothing portable in them.

### Dependencies

- Every requirement in `forge/Cargo.toml` is an exact `=x.y.z` pin
  (checked by grep; the only `version = "0.0.0"` is the crate's own), the
  workspace entries it inherits (`log`, `tokio`, `ore`) are pinned too,
  and no pre-release string is present. Features are pruned deliberately
  (`default-features = false` with named features on reqwest, rustls,
  rcgen, usvg, image, rxing, wasmtime) and each choice is explained in a
  comment.
- The vendored C libraries (libvpx 1.17.0, opus 1.5.2, ogg 1.3.6,
  opusfile 0.12, basis_universal v2_50) are the "proven library, our own
  thin FFI" path the dependency rule prefers, pinned by submodule tag and
  checked by ABI version at runtime (`forge/src/video/vpx/ffi.rs:21-24`).
  `build.rs` refuses to guess (it panics with the submodule command when a
  vendor dir is empty, `:187-191`, `:229-234`) and records the CRT and
  MSVC reasoning (`:40-56`).
- Crates that sit uneasily with "battle-tested, maintained, not
  single-publisher": `rxing 0.9.4` (a one-maintainer port of ZXing;
  `Cargo.toml` justifies it by a decode-tolerance probe, not by maturity),
  `netdev 0.48.1` and `path-clean 1.0.1` (single publisher, small). Each
  is behind a safe API and `rxing` is behind a feature, so the exposure
  is bounded; they are still worth a line in the backlog naming the
  alternative if one of them goes quiet.
- `fastrand` is used only for backoff jitter (`forge/src/fetch.rs:645`);
  nothing in forge offers a CSPRNG, which matters for the crypto gap
  below.

### Style

- ASCII: `forge/src/net.rs` carries nine em-dashes (lines 12, 67, 96,
  635, 703, 717, 772, 826, 841), the only non-ASCII in the crate's
  sources. The rule in `CLAUDE.md` is "ASCII characters only. No
  em-dashes."
- Magic numbers: mostly exemplary (every tuning literal is a named,
  commented `const`), with a few leftovers: channel depths `16` at
  `forge/src/http.rs:80` and `forge/src/fetch.rs:113`; the trailer layout
  sizes `8 + 4`, `12`, `22` at `forge/src/trailer.rs:65`, `:75-77`,
  `:87-96`; the `+ 16` header reserve at `forge/src/video/webm/writer.rs:263`;
  the close codes `1001`, `1005`, `1006` at `forge/src/websocket.rs:456`,
  `:404`, `:489`, `:709`, `:885`, `:910` (RFC constants, but the rule
  would have them named once).
- `unwrap`: none outside tests. `expect` is used for lock poisoning and
  for startup-only failures, with messages, and several hot paths use
  `unwrap_or_else(PoisonError::into_inner)` instead, which is the better
  pattern for a lock a realtime or worker thread may have poisoned
  (`forge/src/source.rs:190`, `forge/src/barcode.rs:73`).
- User-facing messages are sentence-case where they are sentences; the
  `[flux]`, `[forge::video]` prefixes are consistent within a module but
  the crate uses three spellings (`[flux]`, `[forge]`, `[forge::...]`,
  `[video]` at `forge/src/video/record.rs:491`, `:505`).
- Documentation: module docs are thorough and current; the crate has no
  README (none expected by the layout, but a one-page index of modules to
  features would help a newcomer more than the manifest comments do).
  Public items that cross to flux carry doc comments throughout.

## Missing

Status: present, partial, absent. Ordered by how much a shipping desktop
and mobile app needs it.

1. Cryptography (absent beyond digests). `forge/src/crypto.rs:13-19`
   offers SHA-256/384/512 and nothing else: no HMAC, no AES-GCM or
   ChaCha20-Poly1305, no ECDH/ECDSA/Ed25519 sign and verify (the key
   material exists in `tls.rs` and `p2p`, but no app-facing API), no
   HKDF/PBKDF2, no CSPRNG. Every app that stores a token, signs a request
   or encrypts a file at rest needs these; ring is already linked through
   rustls, so the cost is marshalling, not a dependency.
2. Timeouts and resource limits as policy knobs (partial). Fetch has none
   (defect 6), the HTTP server's are disabled (defect 3), WebSocket has
   no size or idle limits (defect 8), wasm has no fuel or memory limiter
   (defect 11), image decode has no dimension cap (defect 7). The design
   rule "a default never ships as a hidden policy alone" asks for each to
   be a named default plus a knob.
3. Secure storage, notifications, scheduled wakes, push, background sync,
   media session (absent). All are `ore` facilities by
   `okf/design/platform-layering.md` (its test set table), and none exists
   yet; forge correctly has no half of them, but an app platform without
   them is incomplete, and forge will own the portable halves (payload
   formats, retry policy) when they land.
4. Storage beyond sqlite (partial). `sqlite.rs` buffers every result set
   in memory (`:404-419`), has no interactive transactions (`:14-17`
   acknowledges), no `interrupt`, no backup/serialize, no user functions,
   no encryption at rest. There is no key-value store, no structured file
   store with versioning, and `fs.rs` lacks copy, recursive remove, temp
   files, permissions and file locking. The fetch cache has no freshness
   model (`forge/src/fetch.rs:584-590`: "no freshness model") and no
   `ETag`/`If-None-Match` revalidation.
5. Networking (present, with gaps). Present: HTTP/1.1 and HTTP/2 client
   over rustls with webpki roots, pins, mTLS and extra CAs; HTTP/1.1 and
   HTTP/2-over-TLS server with WebSocket upgrade; WebSocket client with
   subprotocols; TCP and UDP sockets with TLS upgrade; mDNS browse and
   resolve; ICMP echo; iroh p2p with a self-hosted relay. Partial or
   absent: UDP and ICMP are IPv4-only (`forge/src/net.rs:611-627`,
   `:719`); no HTTP/3; no proxy configuration beyond reqwest's environment
   defaults; no mDNS advertising (only queries, `forge/src/mdns.rs:15-19`);
   no cookie jar; no `redirect: manual` surface in `fetch::send`
   (`:129-175`); no DNS API (`lookup_host`) for apps; WebSocket has no
   permessage-deflate and no RFC 8441 (documented at
   `forge/src/http.rs:497-499`).
6. Media (present by decision, narrow by design). Image decode PNG, JPEG,
   WebP, GIF, BMP, ICO and encode PNG, JPEG (`forge/Cargo.toml`, image
   features); no AVIF or HEIC decode (`okf/backlog/avif-decode.md`), no
   animation frames (first frame only via `load_from_memory`), no EXIF
   orientation, no resize or color management. Video is VP8/VP9 + Opus in
   WebM only (`forge/src/video/mod.rs:1-30`), decode and encode; no
   H.264/HEVC/AAC/MP4 by the royalty decision, which means a user's own
   camera roll clips do not play without transcoding. Audio clips are
   WAV and Opus only (`forge/src/audio/mod.rs:9-12`); no MP3, AAC, FLAC
   or Vorbis, so user-supplied music does not play. Audio capture and the
   camera are `ore`'s and present there, not reviewed here.
7. Audio mixer (present, strong). Clips, streams, PCM sinks, buses, master,
   fades, pan, rate, spatial parameters, a low-pass for occlusion
   (`forge/src/audio/mixer/`). Absent: any other effect (reverb, EQ),
   per-voice metering, a mix tap for recording (the recorder's taps live
   in alloy), audio session policy (ducking, interruption, route change)
   which is `ore`'s.
8. Compression (present, minimal). gzip, deflate, deflate-raw streams
   (`forge/src/compression.rs`); no brotli or zstd (common on CDNs; reqwest
   negotiates none since the `gzip`/`brotli` features are off), no zip or
   tar archive reading, which an app that downloads content packs needs.
9. Subprocess and process (present). `subprocess.rs` has spawn, output,
   streaming stdio, kill, detached; absent: a graceful signal (SIGTERM,
   `:251-255` is SIGKILL only), environment clearing, pty, Windows
   `CREATE_NO_WINDOW` for a GUI host spawning console children. `process.rs`
   has platform facts, rss, signals, kill, alive; absent: memory-pressure
   and thermal signals (ore), uptime.
10. Background work (partial). `workers.rs` is a fixed CPU pool; isolates
    exist in `isolate.rs`. Absent: a scheduled or deferred task API, a
    way to run work when the app is backgrounded (ore), a cancellable job
    handle for the pools (`Workers::run` cannot be cancelled once queued,
    `forge/src/workers.rs:40-58`).
11. Barcode (partial). QR decode only (`forge/src/barcode.rs:22-48`
    filters to `QR_CODE`); no other symbologies, no generation.
12. SVG (partial). Paths, fills, strokes, gradients; no `<text>`,
    clipPath, mask, filter or pattern (`forge/src/svg.rs:8-10`).
13. Wasm (present). Both lanes, cache, re-entrant host calls; absent: WASI,
    limits (defect 11), multi-value and reference types across the host
    boundary (documented scope, `forge/src/wasm/mod.rs:35-43`).

## Recommendations

Ordered by value per day of work.

1. Fix the two High defects this week: run the stdin write concurrently
   with `wait_with_output` and put the timeout around both
   (`forge/src/subprocess.rs:120-133`); `sync_all` the temporary file in
   `write_atomic` before the rename (`forge/src/fs.rs:345`), with a
   `durable: bool` knob if a hot path needs the fast form.
2. Give the HTTP server its timer, a header read timeout, an idle timeout
   and a connection cap (`forge/src/http.rs:487`, `:543`, `:547`,
   `:566-580`), each a named constant and a `serve` option.
3. Add connect and stall timeouts to the fetch client and the WebSocket
   client (`forge/src/fetch.rs:52-68`, `forge/src/websocket.rs:835-858`),
   and a WebSocket message-size cap and server ping (`:443`, `:891`),
   all as defaults with knobs.
4. Cap every allocation driven by a file header: the WAV `fmt ` chunk
   (`forge/src/audio/wav.rs:105`) and image dimensions
   (`forge/src/image.rs:28`); add a fuzz-style test per decoder with a
   header that declares an absurd size.
5. Add `ktx2` to both CI test commands (`.github/workflows/ci.yml:146,148`)
   so the compressed-texture suite runs; while there, add `cargo clippy
   -p forge -D warnings` to CI and clear the 17 warnings.
6. One thread per network-backed streaming clip in the mixer's decoder,
   or a non-blocking fill (`forge/src/audio/mixer/stream.rs:124-139`), and
   a test that stalls one clip's source while another plays.
7. Fold request credentials into the fetch cache key or refuse to cache
   credentialed requests (`forge/src/fetch.rs:648-695`).
8. Give wasm an epoch deadline per call and a memory limiter with knobs
   (`forge/src/wasm/native.rs:69-89`, `forge/src/wasm/interp.rs:55-59`).
9. Add a `crypto` module worth the name over ring (already linked):
   `getRandomValues`, HMAC, AES-GCM, ECDH/ECDSA, HKDF/PBKDF2, in the Web
   Crypto shapes the design rules ask for.
10. Move the pure OS code to `ore` when next touched, starting with the
    pair that has no portable half: `return_large_allocations` and
    `report_crashes` (`forge/src/process.rs:195-231`,
    `forge/src/process/crash.rs`), then `monotonic_ns`
    (`forge/src/video/transport.rs:128-141`).
11. Housekeeping: replace the nine em-dashes in `forge/src/net.rs`; name
    the channel depths at `forge/src/http.rs:80` and `forge/src/fetch.rs:113`
    and the trailer layout sizes in `forge/src/trailer.rs`; publish the
    mixer's stats counters as atomics so the control thread never takes
    the engine lock (`forge/src/audio/mixer/device.rs:77`); correct or
    implement the "bind runs on a worker thread" claim
    (`forge/src/p2p/endpoint.rs:609-612`); install the sqlite hooks before
    answering the open (`forge/src/sqlite.rs:279-319`).
12. For the capability gaps that are `ore`'s by design (secure storage,
    notifications, scheduled wakes, background work), start with the
    forge-side contract (payload types, retry policy, the `Value` shapes)
    so the OS halves land against a fixed seam, as `fs::content` did for
    content providers.
