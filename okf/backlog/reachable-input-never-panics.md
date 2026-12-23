---
title: Reachable input never panics - long arrays, unknown ids, one poison policy
description: Array::len aborts at plugin sites despite the crate's own helper, alloy's public edit panics on an unknown id and a text with no runs panics by design, sqlite's hooks panic after the open answered, and lock poisoning is handled two ways; validate and throw or return, and recover from poisoning everywhere.
created: 2026-12-19
---

# Reachable input never panics - long arrays, unknown ids, one poison policy

The rule: GUARDRAILS.md section 2, "Reachable input never panics".
Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/), cited as review and defect number; spot-checked
on 2026-12-19.

## Findings

1. **`setInterval(fn, 0)` aborted the process** (flux D1, high). Landed
   with the web standards wave (5e0d6ea2, 2026-12-21): the wall-clock
   period is clamped to `MIN_INTERVAL_MS`
   (`flux/src/standards_plugins/time.rs`), with a tokio-path test in
   `flux/tests/time.rs`. Nothing is left of it here.
2. **`Array::len` aborts on an array longer than int32** (flux D3).
   `marshal.rs` documents the trap and provides `array_length`, but
   `alloy_plugins/tree.rs` (every property write), `createCursor`,
   `generateCertificate.names`, `setLod` and `createCubeTexture` call
   `Array::len` directly. The WebSocket `protocols` site is gone (a Web
   IDL `sequence` since 5e0d6ea2). That same commit added three direct
   `Array::iter` sites for `console.table` rows and columns
   (`standards_plugins/console.rs`), found by the status check of
   2026-12-23: without the clippy entry below, new code repeats the fault.
3. **alloy's public `edit` panics on an unknown id** (alloy 3).
   `RenderTree::edit` calls `node_mut`, which panics; the checked twin
   `try_edit` exists, but `edit` is public and its doc does not say it
   panics.
4. **A text with no runs panics** (alloy 11), by documented design
   (`rendertree/text/mod.rs`), relying on two callers to keep the
   invariant.
5. **sqlite hooks panic after the open answered** (forge 15). The update
   hook and the authorizer are installed with `.expect` after `open_tx`
   already answered `Ok` (`forge/src/sqlite.rs`); a failure kills the
   actor, and every later call reports only "database is closed".
6. **Two lock-poison policies** (ore 11, alloy 8). Most modules recover
   with `PoisonError::into_inner`; `ore/src/touch.rs`, `redraw.rs`,
   `camera.rs`, `audio.rs`, `display_link.rs` and `alloy/src/resample.rs`
   use `.expect`. `touch::push` and `redraw::request` run on Android's UI
   thread from native methods, where a panic aborts the app. Three more
   sites, found on 2026-12-23: alloy's target counters
   (`alloy/src/raster/frame.rs`, `alloy/src/raster/mod.rs`, there before
   the review), and `ore/src/window/reported_scale.rs` (added after it,
   b0073501), whose `set_density_dpi` lattice calls from a JNI native
   method.
7. **The terminal's reader thread** (found on 2026-12-23).
   `ore::tty::open_input` ends in `.expect("spawn stdin reader thread")`
   (`ore/src/tty.rs`, moved from forge in 3afc8d49): a process at its
   thread limit panics in library code where the function already answers
   `Option`.

## Done looks like

- Every `Array::len` and `Array::iter` in flux goes through
  `array_length`, and a clippy `disallowed-methods` entry keeps it so.
- `edit` is `pub(crate)` or returns `Result`.
- A text with no runs is a `debug_assert` plus an empty paragraph.
- sqlite installs its hooks before it answers the open, and answers with
  the error.
- Every lock in ore, alloy, anvil and forge recovers from poisoning the
  same way.
- `open_input` answers the failed spawn instead of panicking.
- A sweep of the four crates and flux for other panics on reachable input
  (`expect` on a value from outside, `unreachable!` on an input enum)
  finds none left, or each is listed with its invariant.
