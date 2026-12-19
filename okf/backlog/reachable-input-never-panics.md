---
title: Reachable input never panics - zero intervals, long arrays, unknown ids, one poison policy
description: setInterval(fn, 0) aborts every headless flux engine, Array::len aborts at six plugin sites despite the crate's own helper, alloy's public edit panics on an unknown id and a text with no runs panics by design, sqlite's hooks panic after the open answered, and lock poisoning is handled two ways; validate and throw or return, and recover from poisoning everywhere.
created: 2026-12-19
---

# Reachable input never panics - zero intervals, long arrays, unknown ids, one poison policy

The rule: GUARDRAILS.md section 2, "Reachable input never panics".
Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/), cited as review and defect number; spot-checked
on 2026-12-19.

## Findings

1. **`setInterval(fn, 0)` aborts the process** (flux D1, high). On the
   wall-clock path `set_interval` passes a zero period to
   `tokio::time::interval`, which panics; the panic crosses QuickJS and
   aborts (`flux/src/standards_plugins/time.rs`). An omitted, `null`,
   negative or NaN delay maps to 0 as well. Affected: headless flux,
   fluxrt, every isolate and every `flux:test` engine. The only test
   covers the virtual-time path.
2. **`Array::len` aborts on an array longer than int32** (flux D3).
   `marshal.rs` documents the trap and provides `array_length`, but
   `alloy_plugins/tree.rs` (every property write), `createCursor`,
   WebSocket `protocols`, `generateCertificate.names`, `setLod` and
   `createCubeTexture` call `Array::len` directly.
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
   thread from native methods, where a panic aborts the app.

## Done looks like

- The wall-clock interval period has a named minimum (1 ms, as browsers
  clamp), with a tokio-path test for `setInterval(fn)` and
  `setInterval(fn, 0)`.
- Every `Array::len` and `Array::iter` in flux goes through
  `array_length`, and a clippy `disallowed-methods` entry keeps it so.
- `edit` is `pub(crate)` or returns `Result`.
- A text with no runs is a `debug_assert` plus an empty paragraph.
- sqlite installs its hooks before it answers the open, and answers with
  the error.
- Every lock in ore, alloy, anvil and forge recovers from poisoning the
  same way.
- A sweep of the four crates and flux for other panics on reachable input
  (`expect` on a value from outside, `unreachable!` on an input enum)
  finds none left, or each is listed with its invariant.
