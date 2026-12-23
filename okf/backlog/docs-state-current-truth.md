---
title: Docs state what is true now - contracts, crate docs and READMEs that disagree with the code
description: anvil's draw clears less than its contract says and its crate doc reads as a changelog, ore's locale doc promises an event that does not exist, forge's ICMP doc promises an Unsupported answer Windows does not give, flux's README shows APIs by old names, and CLAUDE.md lists anvil's dependencies wrongly; make each document match the code.
created: 2026-12-19
---

# Docs state what is true now - contracts, crate docs and READMEs that disagree with the code

The rule: GUARDRAILS.md section 2, "Docs and comments state what is true
now". Findings from the crate reviews of 2026-12-10 in
[okf/review/](../review/), cited as review and defect number or section.

## Findings

1. **anvil's clear and its contract** (anvil 2). `contract.rs` says `draw`
   replaces the target's contents, cleared first; the clear is scissored
   to the walk's union, relying on every caller having cleared the whole
   target. A new caller with a reused framebuffer keeps last frame's
   picture outside the list's footprint.
2. **anvil's crate doc and shader comments read as a changelog** (anvil,
   "Layering and style"): "Stage 4, step 1 adds", "eleven before stage 5
   step 2c". There is no README, and `Executor::draw` is about 720 lines.
3. **ore's locale contract promises a change event** (ore 8):
   `ore/src/locale.rs` says one comes with the pump; nothing translates
   `SDL_EVENT_LOCALE_CHANGED`. The SDL version in comments and in
   `okf/design/platform-layering.md` is 3.4.18; the build uses 3.4.22.
4. **forge's ICMP doc promises `Unsupported` on Windows** (forge 17); the
   socket can open there and the failing send reports `Timeout`, so
   "cannot ask" and "host silent" look the same.
5. **flux's README** (flux D13). The README shows `Database.connect`,
   `stmt.first` and `dir().list()` where the code has `Database.open`,
   `get` and `entries()`, and its API table omits most modules.
6. **CLAUDE.md on anvil's dependencies** (anvil, "Layering and style"):
   "glow and euclid only", while anvil pins `log` and lyon, and lyon is
   part of its public surface.
7. **Broken links in okf.** 116 relative links in okf point at files that
   moved (counted 2026-12-19): items went from backlog/ to done/ or plans/
   and the links to them were not updated.
8. **A stale comment and a doubled `#[cfg(test)]` in alloy's spatial
   module** (alloy "Layering and style", filed 2026-12-23).
   `alloy/src/spatial/mod.rs` carries a comment about the linear
   narrowphase above a `clips` re-export it does not describe, and two
   `#[cfg(test)]` lines on the `pick` re-export below it.
9. **forge has no index of its modules** (forge "Style", filed
   2026-12-23). The crate has no README, and the crate doc in
   `forge/src/lib.rs` does not list `intl` and `share`, both added after
   the review. A newcomer reads the manifest comments to learn which
   feature brings which module.
10. **ore's CLAUDE.md states the old migration rule** (found 2026-12-23).
    `ore/CLAUDE.md` says OS code in the other crates "moves here when a
    feature touches it, not as a sweep"; the root CLAUDE.md says it moves
    now (c5e0ee68).

## Done looks like

- anvil's contract says what `draw` does (or `draw` clears the whole
  target), and the crate doc describes the current renderer; the stage
  history is in okf; a README gives the program table, the instance layout
  and the coordinate conventions; `Executor::draw` is split into the step
  handlers its comments already name.
- ore translates the locale change (or the doc stops promising it), and
  every SDL version mention matches the pin.
- forge's ICMP answers `Unsupported` where it cannot ask, or the doc says
  what Windows does.
- The flux README matches the API.
- CLAUDE.md names anvil's dependencies.
- alloy's spatial re-exports carry the comment that describes them, once.
- forge's crate doc lists every module with its feature.
- ore's CLAUDE.md states the migration rule as the root CLAUDE.md does.
- Every relative link in okf resolves, and `scripts/build-okf-index.ts
  --check` fails on a broken one, so a move that forgets its links fails the
  pre-commit hook and CI.
- A search of the five crates' module docs for other promises the code
  does not keep finds none left.
