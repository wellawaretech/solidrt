---
title: flux web standards fidelity - Headers, Request and Response, console, timers, rejection reporting
description: flux's Headers cannot be iterated and refuses the sequence init, Response accepts any status and fetch takes no Request, console prints a Map as {} and a cycle as [object], setTimeout drops its extra arguments, queueMicrotask allocates per call, and unhandled rejections are reported only when nothing else is running, late or never; make each behave as the standard says.
created: 2026-12-19
---

# flux web standards fidelity - Headers, Request and Response, console, timers, rejection reporting

The rule: GUARDRAILS.md section 2, "A standard name keeps the standard's
behaviour". Findings from the flux review of 2026-12-10
([okf/review/flux.md](../review/flux.md)), cited by defect number;
spot-checked on 2026-12-19. The missing globals (`structuredClone`,
`EventTarget`, Web Crypto, `Intl`) have their own items.

## Findings

1. **Unhandled rejections are reported late or never** (D2, high for
   diagnostics). `flush_rejections` runs only when `runtime.idle()`
   resolves, which needs no spawned future pending
   (`flux/src/engine.rs`). With a server, an interval or a socket alive, a
   rejection waits until the next exec closure or until everything ends.
   The isolate's error forwarding and `flux --test`'s failure path wait
   with it. Probed: a rejection at +10 ms logged after +2001 ms.
2. **The rejection log keys on pointer identity** (D9). A collected
   promise's address reused before the flush can remove an unreported
   entry (`flux/src/plugins/mod.rs`).
3. **`Headers`** (D4). No `entries`, `keys`, `values` or
   `Symbol.iterator`; the sequence init `[["a", "b"]]` throws; `forEach`
   keeps insertion order and duplicates instead of the standard's sorted,
   combined order (`standards_plugins/headers.rs`).
4. **`Request` and `Response`** (D5). `status` is read with `.ok()`, so
   999 is accepted and `"abc"` becomes 200; `method` is uppercased for
   every value; `fetch` takes a string only, not a `Request`; there is no
   `clone()`, `bodyUsed`, `redirected`, `type`, `signal`,
   `Response.redirect` or `Response.error`.
5. **`console` formatting** (D6). It falls back to `JSON.stringify`, then
   to `"[object]"`: a `Map` and a `Set` print `{}`, a cycle prints
   `[object]`, `NaN` and `Infinity` print `null`, `%s` and `%d` are not
   substituted. Only four methods exist.
6. **`setTimeout` drops extra arguments** (D11). `setTimeout(cb, ms, a, b)`
   calls `cb()`.
7. **`queueMicrotask` allocates a native function per call** (D10), on the
   reactive scheduler's per-flush path.

## Done looks like

- A rejection is reported at the first point the job queue is dry after
  it, whatever else is running, in program order. The log keys on the
  promise itself, held until the flush. A test with a standing interval
  asserts the order.
- `Headers`, `Request` and `Response` behave as the Fetch standard for
  everything they expose: iteration and order, the sequence init, status
  validation with a `RangeError`, method normalization for the known
  methods, `fetch(request)`, `clone()` and `bodyUsed`. What stays out is
  listed in `packages/flux-types`.
- `console` formats like a browser's: `Map`, `Set`, `Date`, `RegExp`,
  `Symbol`, `BigInt`, `-0`, `NaN`, functions, `[Circular]`, a depth cap,
  and the `%s %d %i %f %o %O %c` substitutions; `info`, `debug`, `table`,
  `group`, `time` and `assert` exist. The formatter in `test.js` moves to
  a shared JS source and both use it.
- Timers forward extra arguments; `queueMicrotask` uses one cached
  trampoline.
- Tests cover each point.
