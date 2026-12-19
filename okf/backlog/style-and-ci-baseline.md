---
title: Style and CI baseline - ASCII, named literals, no bare unwraps, clippy clean, ktx2 tests in CI
description: forge and flux carry em-dashes, alloy, forge and flux carry unnamed tuning literals, flux has 40 bare unwraps, alloy runs with 232 clippy warnings and forge with 17 so a real warning is invisible, and CI never runs forge's compressed-texture tests; bring the crates to the written rules and make CI hold them there.
created: 2026-12-19
---

# Style and CI baseline - ASCII, named literals, no bare unwraps, clippy clean, ktx2 tests in CI

This is wave 0 (GUARDRAILS.md section 4): one session, before the first
wave, while no other work is in flight. Commit the mechanical reformat on
its own and list it in `.git-blame-ignore-revs`. The rules: CLAUDE.md "Code
style" and GUARDRAILS.md section 5, "Before you stage".
`bun scripts/audit.ts --all` lists the line-level findings (82 on
2026-12-19: 40 bare unwraps, 24 `const`s, 18 non-ASCII lines). It also
counts the 101 platform `cfg`s outside ore; those are the migration
remainder, which moves when a feature touches it, not part of wave 0. Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/); spot-checked on 2026-12-19.

## Findings

1. **Non-ASCII** (forge "Style", flux D14): nine em-dashes in
   `forge/src/net.rs`, one in `flux/src/forge_plugins/net.rs`.
2. **Unnamed tuning literals** (alloy 5, forge "Style", flux "Style"):
   - alloy: the slow-frame log threshold (`raster/frame.rs`), the swap
     outlier factor and the pacing floor (`vsync.rs`), the recent-interval
     window (`cadence.rs`), the 64-pixel tile alignment (`gl/draw.rs`),
     slerp's lerp cutoff (`spatial/transitions.rs`);
   - forge: channel depths in `http.rs` and `fetch.rs`, the trailer layout
     sizes (`trailer.rs`), the WebM header reserve, the WebSocket close
     codes;
   - flux: the inline timeouts in `forge_plugins/net.rs`, the microphone's
     default sample rate, a gain fallback beside `DEFAULT_GAIN`, and a
     fetch cache cap whose comment calls it a placeholder.
3. **Bare `.unwrap()`** (flux D12): 40 outside tests, in `time.rs`,
   `console.rs`, `events.rs` (three at call time), `plugins/mod.rs` and
   `engine.rs` (`on_shutdown`, a public fn).
4. **No clippy baseline** (alloy "Layering and style", forge): alloy 232
   warnings, forge 17, exit 0, no `-D warnings` in CI. A new real warning
   is invisible.
5. **forge's ktx2 tests never run in CI** (forge 9): the tests are gated
   on the `ktx2` feature, and neither forge test command in
   `.github/workflows/ci.yml` enables it.
6. **TypeScript is not formatted by anything.** `package.json` holds a
   prettier config (no semicolons, width 100), but prettier is not a
   dependency, and no hook or CI step runs it. Rust has `make format`, the
   pre-commit check and a CI step; TypeScript has none.
7. **`const` where the rule says `let`**: 24 sites, from the audit. Some
   look deliberate (the removed-API stubs in `packages/core/src/index.ts`,
   the router's contexts); each is converted or the rule gets a stated
   exception.
8. **Untestable seams** (ore "Layering and style", alloy Missing 10):
   ore's event translation (key mapping, the back chord, the wheel sign,
   the pointer freeze) has no test because it takes `&Window`; alloy's
   raster command loop (batching, load shedding, resync refusal) is
   reached only through GL tests that cannot assert order.

## Done looks like

- No non-ASCII in any crate's sources.
- Every tuning literal named, with a comment on what it tunes.
- No bare `.unwrap()` outside tests.
- Each crate clippy-clean, or with a short crate-level allow list whose
  entries each give a reason, and `-D warnings` in CI for ore, alloy,
  anvil, forge and flux.
- ktx2 is in both forge test commands in CI.
- prettier is an exact-pinned dev dependency (its current release looked
  up first); `make format` formats TypeScript beside Rust, and the
  pre-commit hook and CI check both. The whole tree is formatted in one
  commit, listed in `.git-blame-ignore-revs`.
- `bun scripts/audit.ts --all` reports no findings, and CI runs
  `bun scripts/audit.ts --base` on each push.
- ore's translation takes a small `WindowFacts` value and is unit-tested;
  alloy's raster loop runs over a fake frame sink in a lib test.
- CI checks the ASCII rule, so it cannot regress.
- Before adding a GitHub action version, look up its latest release (the
  global rule for workflows).
