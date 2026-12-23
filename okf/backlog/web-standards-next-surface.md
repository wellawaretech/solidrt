---
title: Web standard surface still left out - performance marks, navigator facts, a Temporal probe
description: After the web standards wave three small parts of the flux review's Missing list stay left out with no item - performance.mark and measure, navigator.userAgent, onLine and hardwareConcurrency, and a pinned answer to whether the engine has Temporal; decide each and build what is in.
created: 2026-12-23
---

# Web standard surface still left out - performance marks, navigator facts, a Temporal probe

From the flux review of 2026-12-10 in [okf/review/](../review/flux.md):
Missing 16, 21 and 22. Filed by the triage of 2026-12-23. What the web
standards wave built is in okf/done/flux-standards-fidelity.md and its
siblings; `structuredClone` is [structured-clone](structured-clone.md).

## Findings

1. **`performance.mark`, `measure` and the entry list** are documented as
   left out (`packages/flux-types/standards/time.d.ts`); `now()` and
   `timeOrigin` exist. Libraries and app code that instrument themselves
   call `mark` and `measure` unguarded.
2. **`navigator.userAgent`, `onLine`, `hardwareConcurrency`** do not exist
   (`flux/src/standards_plugins/navigator.rs` has `language`, `languages`,
   `share` and `clipboard`).
   - `hardwareConcurrency` is a fact forge has (the worker pool sizes
     itself by it).
   - `userAgent` is a string libraries sniff: the solidrt lens says one
     plain value naming the runtime and its version, documented.
   - `onLine` is a guess on most platforms (an interface is up, which says
     little). By "No guessing" it stays out unless ore can report a real
     reachability fact; then it is `null`-able, which the standard's
     boolean is not. Record the decision either way.
3. **Temporal** is not in the engine, by the test262 expectations file
   (`flux/tests/data/test262-intl402/expected-failures.json`), but no test
   in `flux/src/tests/intrinsics.rs` pins that, so an engine bump that
   adds it would pass unnoticed.

## Not in this item

- The `WebAssembly` global and relative dynamic `import()`: each needs the
  maintainer's decision first; no item.
- AES-GCM, ECDH and HKDF: left out by the maintainer's decision
  (okf/done/web-crypto.md).
- The streams subset: documented in `streams.js`, no change asked.

## Done looks like

- `performance.mark`, `measure`, `clearMarks`, `clearMeasures` and
  `getEntriesByName`/`ByType` behave as the standard says, with a bound on
  the entry buffer (a named default, as the standard's buffer has).
- `navigator.hardwareConcurrency` and `navigator.userAgent` exist and are
  documented; `onLine` is built on a real fact or recorded as left out
  with the reason.
- An intrinsics test states whether `Temporal` exists.
- The `.d.ts` left-out lists match.
