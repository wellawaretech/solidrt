---
title: Make the standards JS sources hold up against changed built-ins
description: The JS halves of flux's web standards (url, streams, abort, event_target, webidl, inspect, console, blob, websocket, crypto, microtask) read built-ins such as Array.prototype[Symbol.iterator], Object.assign or Promise.prototype.then when they run, so an app that replaces one changes or breaks the standard; move them to the captured-intrinsics helper the en-US Intl item added, after a release measurement of what it costs on the per-call paths.
created: 2026-12-22
---

# Make the standards JS sources hold up against changed built-ins

## Symptom

In a browser or Node, `URL`, streams, `AbortController`, `EventTarget`
and the other web standards are native code: an app that replaces a
built-in does not reach them. In flux, part of each one is JavaScript
in `flux/src/standards_plugins/*.js`, and that JavaScript reads the
same built-ins as the app when it runs. After an app runs, for example:

```js
Array.prototype[Symbol.iterator] = function* () {};
Object.assign = () => ({});
Math.floor = (x) => x;
```

a standard that loops over its own arrays with `for..of`, merges options
with `Object.assign` or rounds with `Math.floor` gives a wrong result or
throws, where the native implementations are unaffected. The review of
the en-US `Intl` item found this in the `Intl` sources (`intl.js`,
`intl_datetime.js`), which now read
every built-in through a helper that captures them at engine start
(`flux/src/standards_plugins/intrinsics.js`, built by `intrinsics.rs`,
[intl-en-us](../done/intl-en-us.md)); the other sources still have
the pattern.

A rough count on 2026-12-22, over the 11 sources (5,282 lines): about
130 static built-in calls (`Object.keys`, `JSON.stringify`, ...), about
155 prototype method calls (`push`, `slice`, `get`, `then`, ...), 33
`for..of` loops and about 20 constructions of our own `Map`, `Set` and
`Promise`. The heaviest are `streams.js`, `event_target.js`,
`inspect.js` and `webidl.js`; `websocket.js` and `microtask.js` need
almost nothing.

## Prior art

Node's own JavaScript reads built-ins only through its "primordials"
(`ArrayPrototypePush`, `ObjectKeys`, `SafeMap`, `SafePromiseAll...`),
captured before any user code runs; Deno's `ext/` sources use the same
`primordials` set. The helper the `Intl` item added is that shape.

## Work

1. **Measure first.** QuickJS-ng has no JIT, so a call through a
   captured, uncurried method costs one more function call. Streams,
   event dispatch and `fetch` bodies are per-call paths. Take release
   measurements of a stream pipe, an event dispatch loop and a URL parse
   before and after converting one hot site per file. If the cost is
   noticeable on streams or events, bring the numbers to the maintainer
   before the rest.
2. **Convert each source** to the helper: static calls and prototype
   methods through captured functions, our own maps and sets as safe
   ones, our own arrays walked with index loops. Extend the helper with
   what the sources need; one helper, no second copy.
3. **Keep the app's iterator where the standard says so.** A loop over
   a value the app passed in (`new Headers(init)`, `ReadableStream.from`,
   a WebIDL sequence, `FormData` entries) must call that value's own
   iterator, as the standard requires: only loops over our own values
   change. Check each of the 33 loops against its standard's text.
4. **Promises in streams.** The Streams standard reacts to promises
   through PerformPromiseThen, which a replaced
   `Promise.prototype.then` does not reach: use the captured `then` on
   our own promises, and check the steps that resolve with an app's
   thenable.
5. **A check that keeps it so**, if one can be written without false
   positives: a rule in `scripts/audit.ts` for the standards sources
   (for example, no bare `for..of` and no `Object.`/`Array.` static
   calls outside the helper).

## Done looks like

- One test per source that replaces the built-ins it reads, then runs
  its standard's main paths, and gets the results it gets without the
  replacement; the existing standards tests (url WPT, streams, abort,
  events, blob) still pass.
- The release measurements before and after are in this item's report.
- The audit rule exists and catches a planted violation, or this item
  says why no rule could be written.
