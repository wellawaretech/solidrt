---
title: Make sol check name a use of a left-out Intl constructor
description: TypeScript's ESNext library declares every Intl constructor and Intl.supportedValuesOf, and flux's en-US Intl holds only getCanonicalLocales and DateTimeFormat (without formatRange), so sol check passes code that throws a TypeError on its first run; scan the program with TypeScript 7's checker (async API), with dominating guards and a package.json polyfills opt-out, and close the false positives and negatives three reviews found.
created: 2026-12-22
---

# Make sol check name a use of a left-out Intl constructor

## Symptom

```ts
let sorter = new Intl.Collator("en")
```

type-checks: TypeScript's `lib: ["ESNext"]` declares every `Intl`
constructor, and `sol check` reports nothing. On flux it throws
`TypeError: not a constructor`, because the en-US `Intl`
([intl-en-us](../done/intl-en-us.md)) holds only `getCanonicalLocales`
and `DateTimeFormat`: every other constructor (`Collator`,
`NumberFormat`, `PluralRules`, `ListFormat`, `Locale`, `Segmenter`,
`RelativeTimeFormat`, `DisplayNames`, `DurationFormat`),
`Intl.supportedValuesOf`, and `DateTimeFormat`'s `formatRange` and
`formatRangeToParts` are left out. The player
has the same `Intl`, so the app sees the error on its first run in dev;
the check could name it before.

A declaration file cannot take the constructors back: `RelativeTimeFormat`,
`DisplayNames`, `Segmenter` and `DurationFormat` are each `const X: {
new (...) }` with an inline type, which no later declaration can change
(checked on TypeScript 7.0.2), and the lib files mix shipped and left-out
parts.

## What was learned (the intl-en-us item, three review rounds)

The scan was built twice and taken out of that item by the maintainer's
decision (2026-12-22): it did not converge.

- **A regex over transpiled code** (Bun.Transpiler, numbered markers for
  the line) gave false positives (a parameter named `Intl`, `lib.Intl`,
  guarded code) and then false negatives. Do not take that route.
- **TypeScript's checker** is the base that works: TypeScript 7 exposes
  `typescript/unstable/async` (the async API over the project's own
  tsgo; the sync API reads a Node-only `stdout._handle.fd` and fails
  under Bun). `API` -> `updateSnapshot({ openProject: config })` ->
  `project.program` and `project.checker`; `getSymbolAtLocation` on the
  `Intl` of `Intl.X` resolves to the library's global (its declarations
  in `lib.*.d.ts`) or to a local binding. `isSourceFileDefaultLibrary`
  and `isSourceFileFromExternalLibrary` are async there (an unawaited
  promise is truthy and silently skips every file). Run it inside the
  typecheck, over the same transient config, and only for an entry
  whose own inputs name a left-out member: it is a second program.
- **A use** is `Intl.X`, `Intl["X"]`, or either through `globalThis`,
  `window`, `self`, `global`, in a form that throws: `new`, a call, a
  member read, `extends`, the right side of `instanceof`. A left-out
  method of a kept constructor (`formatRange` on a `DateTimeFormat`) is
  a call on an instance, which only the checker's types reach: the scan
  needs the method's symbol, not the `Intl.X` shape.
- **Guards** that held: a branch of an `if`, a conditional or
  `&&`/`||`/`??` whose condition mentions the same `Intl.X`; an earlier
  `if` of the block that tests it and returns or throws; a `try` with a
  `catch`.
- **Gaps the reviews found**, each to close or to document:
  - a `declare namespace Intl { ... }` augmentation in the app makes the
    symbol's declarations include an app file, which silenced the scan;
  - `new (Intl as any).Collator()` and `(<any>Intl.Collator)()`: an
    assertion between the access and the throwing form hid the use;
  - the polarity of a test: `typeof Intl.X === "undefined"` guards the
    else branch, not the then branch, and a guard in the wrong branch
    was taken as a guard;
  - the `try` rule crossed function boundaries (a callback defined in a
    `try` and called later is not guarded);
  - `"Collator" in Intl` was no guard;
  - `updateSnapshot` can throw (a config the API cannot open), and the
    exception was uncaught: the check must report it as a skipped scan,
    not crash;
  - the test split paths on `/` only, which breaks on Windows.
- **Not seen by design**: a destructured or aliased constructor
  (`let { Collator } = Intl`), a computed member that is no string
  literal.

## Proposed opt-out

An app that bundles a polyfill for one names it in its package.json:
`"solidrt": { "polyfills": ["Intl.Collator"] }`, a list of the left-out
names, an unknown name failing the config check like every other key.

## Done looks like

- `sol check` names each throwing, unguarded use with its file and line,
  through the real command over fixture projects, the gaps above among
  them, on Linux, macOS and Windows.
- The polyfills key lets a listed constructor through.
- check/docs.md says what the scan sees and what it does not.
