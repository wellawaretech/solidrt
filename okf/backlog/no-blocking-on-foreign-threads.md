---
title: Never block on a thread you do not own - deadlocks, callbacks and shared workers
description: forge's subprocess output() deadlocks on a child that writes while it reads, one decode thread serves every streaming clip, the stats read takes the audio callback's lock, and a doc claims bind runs off the caller's thread; ore probes permissions and posts notifications inside SDL's watch and under a global lock, and dedupes lifecycle events across registrations; alloy deadlocks a stepped run on a simulated context loss.
created: 2026-12-19
---

# Never block on a thread you do not own - deadlocks, callbacks and shared workers

The rule: GUARDRAILS.md section 2, "Never block on a thread you do not
own". Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/), cited as review and defect number; spot-checked
on 2026-12-19.

## Findings

1. **subprocess `output()` deadlock** (forge 1, high). `run_output` writes
   all of stdin before it reads stdout and stderr
   (`forge/src/subprocess.rs`). A child that echoes as it reads fills the
   stdout pipe and blocks; the parent is still in `write_all`. The timeout
   wraps only `wait_with_output`, so the call never returns. Done by
   [subprocess-process-group](../plans/subprocess-process-group.md).
2. **One decode thread for every streaming clip** (forge 5).
   `forge/src/audio/mixer/stream.rs` fills each clip in turn with blocking
   `read` and `seek`. A clip streamed over HTTP can block for 8 s per stall
   and 30 s across reconnects, and silences every other streaming clip.
   The module doc says a stall starves only its own ring.
3. **The stats read takes the audio callback's lock** (forge 12).
   `Shared::stats` (`forge/src/audio/mixer/device.rs`) locks the engine
   mutex from the control thread on every stats read, while the realtime
   callback takes the same mutex.
4. **`bind` on the caller's thread** (forge 13). The p2p endpoint's doc
   says bind runs on a worker thread through `tokio::spawn`, which holds
   only on a multi-thread runtime; flux runs `current_thread`, where the
   Android stall the comment describes is not avoided
   (`forge/src/p2p/endpoint.rs`).
5. **Permission probes inside SDL's watch** (ore 3).
   `permission::on_lifecycle` runs on DID_ENTER_FOREGROUND inside the
   watch, probes five permissions over JNI and runs the embedder's answer
   closures, against `on_lifecycle`'s own "must be quick" rule.
6. **A notification post under the store lock** (ore 9). `due` holds the
   global state mutex while it calls `arm::post`, a JNI round trip on
   Android (`ore/src/notify.rs`). `set`, `clear` and `list` block for it.
7. **Lifecycle dedupe shared across registrations** (ore 2). Each
   `on_lifecycle` call installs a watch and never removes it, while the
   dedupe state is one static: a second registration sees every event as
   repeated. The leaked box per registration is never reclaimed, and a
   comment names an "audio resume check" hook that does not exist
   (`ore/src/platform.rs`).
8. **Stepped run deadlocks on a context loss** (alloy 2). The stepped loop
   keeps the `FrameOutput` receiver alive and never drains it, so
   recovery's `ContextLost { reply }` waits for good, and the UI thread's
   next blocking call hangs with it (`alloy/src/app.rs`,
   `raster/recover.rs`).

## Done looks like

- `output()` writes stdin concurrently with reading, and the timeout covers
  both (done by
  [subprocess-process-group](../plans/subprocess-process-group.md)).
- A stalled network clip cannot delay another clip's fill: a thread per
  network-backed clip, or a non-blocking fill.
- The mixer's counters are atomics; no control-thread read takes the
  realtime lock.
- The bind's blocking part runs on `spawn_blocking`, or the doc is
  corrected.
- ore's watch callback only marks state and wakes the pump; the probe and
  the answers run from the pump. A post runs outside the store lock.
- `on_lifecycle` returns a guard with its own dedupe state, and the
  platform reclaims what it leaked.
- A stepped run answers a context loss (a fresh pbuffer binding) or ends
  with a clear error.
- Tests: a child that echoes 1 MiB, two streaming clips with one stalled,
  two lifecycle registrations, and a context loss in a stepped run.
