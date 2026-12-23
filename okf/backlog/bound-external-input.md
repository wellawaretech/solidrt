---
title: Bound everything that comes from outside - timeouts, size caps and queue bounds
description: forge has no timeouts on fetch, WebSocket or the HTTP server (whose header timeout is silently off), allocates what a WAV header declares, decodes images with no dimension cap, lets wasm guests loop and grow without limit, keeps unbounded queues, and ore's wait wraps a long timeout to zero; give each a named default limit with a knob, and an error instead of an abort or a hang.
created: 2026-12-19
---

# Bound everything that comes from outside - timeouts, size caps and queue bounds

The rule: GUARDRAILS.md section 2, "Bound everything that comes from
outside". Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/), cited as review and defect number; spot-checked
on 2026-12-19.

## Findings

1. **HTTP server** (forge 3). Partly landed (238be224 and its follow-ups,
   2026-12-21): `HEADERS_TIMEOUT` (30 s) and `KEEP_ALIVE_TIMEOUT` (10 s)
   are `ServeLimits` in `forge/src/http.rs`, the second a `serve` option.
   Left: no cap on accepted connections, so enough clients that connect
   and wait out the header timeout still exhaust the fds.
2. **WAV header** (forge 4). `forge/src/audio/wav.rs` allocates the `fmt `
   chunk's declared size (`vec![0u8; size as usize]`). A corrupt file that
   declares 4 GiB aborts the process. Only the `data` chunk is clamped.
3. **fetch and WebSocket clients** (forge 6). Partly landed (5e0d6ea2,
   2026-12-21): the WebSocket client's connect, TLS handshake and upgrade
   run under `CONNECT_TIMEOUT` (10 s, `forge/src/websocket.rs`). Left: the
   reqwest client and `do_fetch` set no connect, read or overall timeout
   (`forge/src/fetch.rs`); only the app's own `AbortSignal` ends a request.
   A black-holed address waits the kernel's SYN timeout; a server that
   never answers holds the request for good.
4. **Image decode** (forge 7). `forge/src/image.rs` calls
   `image::load_from_memory` with the crate's default limits: no width or
   height cap, a 512 MiB allocation cap, then copies twice more. A
   16384 x 16384 PNG costs about 1 GiB.
5. **WebSocket limits** (forge 8). Partly landed (5e0d6ea2):
   `MESSAGE_MAX_BYTES` bounds a message in, and `SEND_BUFFER_MAX_BYTES`
   fails a connection whose queue passes it. Left: the server never pings
   and has no idle timeout, and neither cap is an option at the API: both
   flux plugins pass the defaults.
6. **wasm guests** (forge 11). Neither engine sets fuel, an epoch deadline
   or a memory limiter (`forge/src/wasm/native.rs`, `interp.rs`). A guest
   `loop {}` hangs the host thread; `memory.grow` can take 4 GiB.
7. **Asset paths** (forge 14). `is_asset_path` checks the prefix and
   `resolve` joins, so `assets/../x` reads outside the mounted directory
   while it is treated as an asset path (`forge/src/fs.rs`).
8. **Cache tee channel** (forge 16). The channel into the cache writer is
   unbounded (`forge/src/cache.rs`); a fast network and a slow disk hold up
   to a quarter of the cache cap in memory per download.
9. **ore's pump wait** (ore 6). `timeout.as_millis() as u32`
   (`ore/src/platform.rs`, `wait_ms`) wraps above `u32::MAX` ms, so
   `Duration::MAX` waits almost nothing and the loop spins.
10. **The terminal's input queue** (found 2026-12-23).
    `ore::tty::open_input` reads stdin on its own thread into an unbounded
    channel (`ore/src/tty.rs`, moved from forge in 3afc8d49): "input
    arriving while nobody receives queues in the channel", so a pipe that
    feeds a process which never reads grows it without limit.

The same rule for alloy's raster command queue, which app calls fill
directly, is [reload-drain-raster-queue](reload-drain-raster-queue.md). Plan
the two in one wave; they touch different crates.

## Done looks like

- Every wait on a peer has a timeout, and every allocation and queue that
  outside data drives has a bound. Each is a named constant with a comment,
  and each is an option at the API that exposes the capability (`serve`,
  `fetch`, `WebSocket`, `flux:wasm`, `decodeImage`).
- A limit that is hit ends in an error with the limit's name and value, not
  in an abort, a hang or a silent drop.
- `wait_ms` saturates.
- An asset path with `..` is refused, or cleaned and prefix-checked as
  `path::resolve_within` does.
- Tests: a WAV and an image whose headers declare absurd sizes, a server
  that never answers, a client that never sends, a guest that loops, a
  queue that fills.

## Open

- The default values: the HTTP header and idle timeouts, the connection
  cap, fetch's connect and stall timeouts, the WebSocket message cap and
  ping interval, the image dimension cap, the wasm deadline and memory
  limit. The plan proposes each from the platforms' and browsers' defaults.
