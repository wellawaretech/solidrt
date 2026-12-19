---
title: Add structuredClone
description: flux has no structuredClone, so an app has no deep copy that keeps Date, Map, Set, RegExp, typed arrays and cycles; add the standard function for the types the structured clone algorithm defines that exist in flux, throwing DataCloneError for the rest.
created: 2026-12-19
---

# Add structuredClone

## Symptom

Probed on the flux binary (2026-12-19): `typeof structuredClone` is
`undefined`. An app copies state with `JSON.parse(JSON.stringify(x))`,
which drops `undefined`, turns a `Date` into a string, a `Map` or a `Set`
into `{}`, and throws on a cycle. Libraries that snapshot state call
`structuredClone` when it exists. The isolate link's `forge::Value`
contract (`flux/src/plugins/value.rs`) is narrower on purpose and is not a
substitute in the same engine.

## Done looks like

- `structuredClone(value, { transfer })` for the types the structured
  clone algorithm defines that flux has: primitives except symbols,
  `Boolean`, `Number`, `BigInt` and `String` wrappers, `Date`, `RegExp`,
  `ArrayBuffer`, every typed array and `DataView`, `Map`, `Set`, `Array`,
  plain objects, and `Error` types. Shared references and cycles are kept.
- Functions, symbols, class instances' prototypes and host objects throw a
  `DataCloneError` (a `DOMException`), as the standard says.
- `transfer` detaches the listed `ArrayBuffer`s, or the item states that it
  is not supported yet and throws for it.
- Tests cover each type, a cycle, shared references, and each error.

## Involves

- A JS implementation evaluated once per engine, as `streams.js` is.
  QuickJS has no native clone to expose.
- When isolates gain `transfer()` ([isolate-transfer-and-abort](isolate-transfer-and-abort.md)),
  the two should share one definition of "transferable".
