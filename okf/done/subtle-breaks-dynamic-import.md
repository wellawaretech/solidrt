---
title: Stop buffer probes from leaving a pending exception that breaks the next dynamic import
description: A native call that asks "is this an ArrayBuffer" of another object, or reads a detached buffer, leaves a QuickJS exception pending on the context; the next dynamic import of a module that is not loaded yet rejects with it ("TypeError - ArrayBuffer object expected"). Every crypto.subtle call does it, and so does a sqlite blob parameter. Fix the probes in marshal.rs, at every site, and make the test host fail a test that leaves an exception pending.
created: 2026-12-22
completed: 2026-12-22
---

# Stop buffer probes from leaving a pending exception that breaks the next dynamic import

## The problem

After any `crypto.subtle` call, the next dynamic `import()` of a `flux:*`
module that is not loaded yet rejects with `TypeError: ArrayBuffer object
expected`. A retry succeeds. A static import, and a module already loaded,
are not affected. A second subtle call breaks the next import again.

```js
crypto.subtle.digest("SHA-256", new Uint8Array(1))
await import("flux:path").then(() => console.log("a: ok"), (e) => console.log("a:", String(e)))
await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign"])
await import("flux:fs").then(() => console.log("b: ok"), (e) => console.log("b:", String(e)))
```

Expected `a: ok`, `b: ok`. A build of main prints the TypeError twice.

It showed with Web Crypto (6a002a64) because every subtle method hands a
plain object to a native, but the fault is older and wider than crypto:

- `db.run("INSERT ...", [new Uint8Array(2)])` (flux:sqlite), then a dynamic
  import: the same TypeError, also on a binary built before 6a002a64.
- `crypto.getRandomValues(view)` or `new TextDecoder().decode(view)` with a
  view of a detached buffer, then a dynamic import: `TypeError: ArrayBuffer
  is detached or resized`.

## Done looks like

- The repro above prints `a: ok`, `b: ok`.
- No native call returns normally with an exception pending on the context:
  not for a value that is no buffer, not for a detached buffer.
- The buffer probes and the byte reads of rquickjs are called in
  `flux/src/plugins/marshal.rs` only; every plugin goes through its helpers.
- A test that ends with an exception pending on its engine fails, and says
  so, in every `*.test.ts` the test host runs.
- The regression tests below exist, fail on the tree before the fix, pass
  after it, and run in CI.
- The upstream fault is written up in `okf/upstream/`.

## Root cause

Three facts, each checked in the source and with a probe on a build of main.

1. **rquickjs's buffer accessors throw and answer `None`.**
   `ArrayBuffer::get_raw` (rquickjs-core 0.15.0,
   `src/value/array_buffer.rs:372`) calls `JS_GetArrayBuffer` and maps a
   null pointer to `None`. QuickJS has thrown by then:
   `js_get_array_buffer` (quickjs.c:60037) throws "ArrayBuffer object
   expected" for any other object, and `JS_GetArrayBuffer` (quickjs.c:60054)
   throws for a detached buffer. Nothing takes the exception off the
   context. `Object::is_array_buffer`, `Object::as_array_buffer`,
   `ArrayBuffer::from_object`, `ArrayBuffer::from_value`,
   `ArrayBuffer::as_raw` and `as_bytes` are all built on it.
   `TypedArray::get_raw_bytes` (`src/value/typed_array.rs:264`) does the same
   for a view whose buffer is detached: `JS_GetTypedArrayBuffer` throws
   (quickjs.c:60528), and `handle_exception(val).ok()?` drops the error and
   leaves the exception. Upstream's main branch has the same code today.

2. **flux calls them as plain questions.**
   `flux/src/plugins/value.rs:188` (`view_bytes`, under `value::from_js` and
   so under every `Neutral` argument) asks `obj.as_array_buffer()` of every
   object it decodes, first. A plain object, an array and a typed array all
   answer `None` and leave the TypeError pending; the native then returns
   normally. `crypto.rs` takes the normalized algorithm record as a
   `Neutral` in `digest`, `generateKey`, `importKey`, `sign` and `verify`,
   which is why every subtle call does it; `getRandomValues` and
   `randomUUID` take none, which is why they do not. The detached face is
   `JsBytes::raw_bytes` (`marshal.rs:400-409`), under `bytes`, `bytes_mut`,
   `elements*` and `copy_bytes`.

3. **QuickJS reads the pending exception when it loads a module.**
   `js_host_resolve_imported_module` (quickjs.c:31101) checks
   `JS_HasException` after it found the module not loaded, and returns NULL.
   The dynamic import job takes the stale exception as the reason and
   rejects. That takes it off the context, so the retry succeeds. A module
   already loaded returns before the check. A static import is linked
   before any app code ran.

The same stale exception also reaches the `ctx.has_exception()` reads in
`js_error.rs:154` and `clipboard.rs:536`, where it is taken for the failure
of the call just made.

Probes (scripts in the session scratchpad, run on a release build of main
at 4935270d and, for the second, on a binary built before 6a002a64):

- the repro above: `a:` and `b:` print the TypeError;
- sqlite blob parameter, then `import("flux:fs")`: the TypeError, then
  `retry: ok`, on both binaries;
- a view of a grown wasm memory (detached) into `crypto.getRandomValues`
  and into `TextDecoder.decode`, then an import: `TypeError: ArrayBuffer is
  detached or resized` each time;
- `getRandomValues`, `randomUUID`, `TextEncoder.encode`, `Blob#text`, then
  an import: ok.

## The plan

Prior art: QuickJS's own API contract. A C function that returned NULL or
`JS_EXCEPTION` has an exception pending, and the caller either returns the
exception or takes it (`JS_GetException`). Every QuickJS embedder follows
it; rquickjs breaks it in these accessors.

Placement: converting values between JavaScript and Rust is flux, question
1 of CLAUDE.md. The helpers go in `flux/src/plugins/marshal.rs`, the shared
marshalling toolkit, where `JsBytes` already states the buffer contract.
Nothing moves to another crate; forge, ore and alloy are not touched.

### 1. One place that calls the accessors: `flux/src/plugins/marshal.rs`

- A private helper that takes the exception a `None` answer left
  (`if ctx.has_exception() { drop(ctx.catch()) }`), with a comment that
  names the rquickjs fault and the `okf/upstream/` note.
- `JsBytes::raw_bytes` for `ArrayBuffer` and for `TypedArray<T>` goes
  through it. This covers `bytes`, `bytes_mut`, `elements`, `elements_mut`,
  the `*_of` forms and `CopyBytes` at once, and with them every plugin that
  reads a detached buffer.
- A new `pub fn array_buffer_of<'js>(value: &Value<'js>) ->
  Option<ArrayBuffer<'js>>`: the one "is this an ArrayBuffer" question,
  through the helper. It answers as rquickjs does (an `ArrayBuffer` or a
  `SharedArrayBuffer`, detached reads as none), so no call site changes
  what it accepts.
- `buffer_source_bytes` (marshal.rs:567) and `array_buffer_over`
  (marshal.rs:697) use `array_buffer_of`.
- The doc comment on `JsBytes` gains one sentence: a `None` leaves nothing
  pending.

### 2. Every other site

- `flux/src/plugins/value.rs:188`, `view_bytes`: `array_buffer_of`, and the
  typed array checks first (`as_typed_array` asks `JS_GetTypedArrayType`,
  which does not throw), so a view, the common bytes argument, costs no
  thrown error.
- `flux/src/forge_plugins/wasm.rs:448` and `:460` (`value_to_bytes`,
  `value_bytes`): `array_buffer_of`. Both throw their own error after a
  miss today, which replaces the stale one, so they are not broken; they
  change so that the rule has no exception.
- The implementer greps the tree again before staging
  (`as_array_buffer`, `is_array_buffer`, `ArrayBuffer::from_value`,
  `ArrayBuffer::from_object`, `.as_raw()`, `.as_bytes()`, `as_slice::<`
  on a buffer, in `flux/` and `lattice/`, the two crates that link
  rquickjs) and leaves none outside marshal.rs. The other session's Intl
  files are read for the pattern and reported, not edited.
- The swallowed-result sweep: about 40 sites in `flux/src` and
  `lattice/src` drop an rquickjs `Result` (`.ok()`, `let _ =`, `if let Ok`)
  from a call that can run JS or throw (`get`, `call`, `from_js`). A
  dropped `Error::Exception` is the same fault by another road. Each site
  is read; one that can drop an exception takes it off the context.
  `isolate.rs` already has `quiet` for this; it moves to marshal.rs as the
  shared helper and the sites use it.

### 3. The net: the test host fails a test that leaves an exception pending

`flux/src/test_plugins/` (the test host is flux's own facility; it runs
every flux module test and, through lattice's test host, every app test).
When a test ends, the host reads `ctx.has_exception()` on its engine. A
pending exception is taken and fails the test with the message "A native
call left an exception pending: <the exception's text>". A test's own error
stays the one named when it has one.

This is what keeps the class closed: a new plugin that makes the same
mistake fails its own tests, whatever the exception and whoever reads it
next.

### 4. Docs

- `flux/CLAUDE.md`, the "JS buffer bytes" paragraph: the probes join the
  list of what a plugin never calls (`as_array_buffer`, `is_array_buffer`,
  `ArrayBuffer::from_value`), with `array_buffer_of` named, and one line
  on the rule under it: a native that returns normally leaves no exception
  pending.
- `okf/upstream/rquickjs-buffer-accessors-leave-exception.md`, status
  `unfiled`: the accessors, the two QuickJS throw sites, a repro in plain
  rquickjs (`Object::new(ctx).is_array_buffer()`, then
  `ctx.has_exception()` is true), versions 0.15.0 and main as of
  2026-12-22. Filing it is the maintainer's (see the open questions).
- `packages/cli` AGENTS/testing docs, where the test results a developer
  can see are listed: the new failure message.
- The `.d.ts` files that describe what changed: `modules/test.d.ts` (the
  host's new failure, for a test and for a file) and `standards/text.d.ts`
  (`encodeInto` into a detached view). No new API.

### Tests

All fail on the tree before the fix (the first was run as a draft on the
main build: it fails with "TypeError: ArrayBuffer object expected").

- `flux/tests/crypto.test.ts`: "a subtle call leaves the next dynamic
  import alone": `digest`, then `await import("flux:path")`; `generateKey`,
  then `await import("flux:fs")`. Each test has an engine of its own, so
  the modules are not loaded yet; the file must not import them statically.
- `flux/tests/sqlite.test.ts`: a blob parameter, then a dynamic import of a
  module the file does not import.
- `flux/tests/text.test.ts` (or `crypto.test.ts` beside its `detachedView`):
  `TextDecoder.decode` and `getRandomValues` of a detached view, then a
  dynamic import.
- `flux/src/tests/marshal.rs` and `flux/src/tests/value.rs` (lib tests):
  after `array_buffer_of` of a plain object, of an array and of a typed
  array, after `bytes` of a detached buffer and of a view of one, and after
  `value::from_js` of each, `ctx.has_exception()` is false.
- `flux/src/tests/test_module.rs`: the net. A test body that leaves an
  exception pending (a native registered by the Rust test that throws and
  returns normally) gets a failed result with the message above; a clean
  body passes. This is also the proof that the check can fail.

CI: `.github/workflows/ci.yml` runs `cargo test -p flux --lib --features
test,http` (lines 189 and 408) and `sol test --only flux` on a `flux`
binary built there, on four systems; both sets are covered with no workflow
change. Locally: `cargo test -p flux --lib --features test` and `bun run
sol test --only flux`, through the lane's wrapper. Never `make test`.

Measurement: `value::from_js` is a per-call path (isolate messages, sqlite
parameters). The change removes a thrown TypeError per typed array decoded
and adds one `JS_GetException` per plain object or array decoded. The
implementer reports a release measurement before and after of decoding a
nested record and a row of parameters.

## Decisions

Chosen:

- **Fix in flux's marshalling toolkit, one helper family in marshal.rs.**
  The fault is in how JS values are read; that is flux's concern and
  marshal.rs already owns the buffer contract.
- **Take the exception after a `None`, through rquickjs's safe API**
  (`has_exception`, `catch`). It is the QuickJS contract for a failed call
  and needs no FFI.
- **Fix both faces, the non-buffer probe and the detached read**, and every
  call site, also the two in wasm.rs that are not broken today. Same fault,
  same primitive.
- **Sweep the dropped rquickjs results in flux and lattice**, with one
  shared `quiet` in marshal.rs. A dropped `Error::Exception` leaves the
  same pending exception.
- **A net in the test host** rather than only tests for today's sites: the
  class is "a native left an exception", and only a check at the end of
  every test sees a new member of it.
- **Typed arrays before the buffer probe in `view_bytes`**: the probe that
  cannot throw goes first.
- **An `okf/upstream/` note for rquickjs.** The real defect is upstream;
  our helper is the workaround and its comment names the note.

Rejected:

- **Clear the pending exception in the module loader or resolver before a
  load.** It hides the stale exception from one reader and leaves it for
  the others (`has_exception` reads, the next `catch`); it could also drop
  a real one.
- **A class check through raw `qjs` (`JS_IsArrayBuffer`,
  `JS_GetClassID`).** CLAUDE.md forbids reaching beneath a trusted crate's
  safe API; it would also not match rquickjs's answer for a
  `SharedArrayBuffer`, and QuickJS has no public call for "detached" that
  does not throw, so the take would stay anyway.
- **Ask webidl.js (`bufferKind`) from `value::from_js`.** A JS call per
  decoded object on a per-call path, and it changes what a `Neutral`
  argument accepts.
- **Change crypto.rs alone** (pass the algorithm as strings in place of a
  `Neutral` record). It moves the symptom; sqlite, isolates and every
  later `Neutral` argument keep it.
- **Patch or fork rquickjs in the tree, or wait for an upstream release.**
  A fork of a pinned dependency is a new maintenance line; the release
  cannot wait.
- **An audit.ts rule for the accessor names in this item.** A change to
  the audit rules is the maintainer's; see the open questions (answered:
  the rule was added).

Needs the maintainer:

- No new API, no new dependency, no new crate edge.
- The visible behaviour change the plan proposed: `flux:test` and app
  tests gain a failure, "A native call left an exception pending" (and a
  file whose evaluation leaves one fails to load with it). It can only fire
  on a runtime defect, never on app code.

Chosen in the review rounds, beyond the approved plan; each is a visible
behaviour change, reported to the maintainer at landing:

- **A throwing option getter throws out of the call**, where it was read as
  "absent" and its exception left pending: `serve()` (`fetch`, `error`,
  `routes` keys, the `websocket` handlers), `server.upgrade()` (which now
  returns its boolean through a `Result`), the gpu option checks,
  `prepareText` (`carets`, `runs`, a run's `start` and `end`), `breakLines`
  (`length`), `setTextRendering` (`coverage`), `setTextInputActive` (its
  hints), a font's array-like argument (`length`, the entries), an audio
  emitter's `listener.id`, a sqlite transaction's statement params, a body
  iterator's `done`, and the construction of a native class
  (`new.target.prototype`). Reason: Web IDL's dictionary conversion
  propagates a getter's throw; reading it as absent hid the app's own
  error, and taking it quietly would hide it too. A value of the wrong
  type still reads as before.
- **`TextEncoder.encodeInto` into a view of a detached buffer returns
  `{ read: 0, written: 0 }`**; it threw "detached buffer". Reason: a
  standard name keeps the standard's behaviour (the Encoding Standard, WPT
  `encoding/encodeInto.any.js`).
- **A fetch whose result cannot be built rejects** with what was thrown
  (the engine out of memory), where its promise never settled. Reason: a
  promise an app awaits must settle.
- **An ArrayBuffer a script gave `Object.prototype` decodes as an empty
  `Map`** in a `Neutral` argument, where it decoded as bytes. Reason: a
  data object is then recognised without a thrown buffer probe, which made
  every record decode pay for a throw; the edge needs a script to disguise
  a buffer as a plain object, and is stated in value.rs and tested.

## Answers

The maintainer approved all three recommendations:

1. The net fails the test, with "A native call left an exception pending:
   <the exception's text>". It sits in flux's test host (`host.rs`, the
   turn after a test's end), which the dev client's app tests run through
   too (lattice drives `flux::test::FileRun`). A test's own error, then an
   uncaught one, is named before it.
2. `scripts/audit.ts` reports `as_array_buffer`, `is_array_buffer`,
   `ref_array_buffer`, `ArrayBuffer::from_value`/`from_object`/`from_js`
   and `.as_slice::<` in any Rust file other than marshal.rs; AUDIT.md has
   the rule, and says the shared names (`as_raw`, `as_bytes`, a bare
   `as_slice`) stay with the reviewer.
3. `okf/upstream/rquickjs-buffer-accessors-leave-exception.md`, unfiled.

## Outcome

- `array_buffer_of` and `quiet` in marshal.rs; `JsBytes::raw_bytes` takes
  the exception after a detached read. isolate.rs's `quiet` moved there.
- `value::from_js` asks a view, then an array, then whether the prototype
  is the realm's `Object.prototype` (a data object, no probe); only a null
  prototype or another prototype is asked whether it is an ArrayBuffer.
  The edge, stated in value.rs: an ArrayBuffer a script gave
  `Object.prototype` decodes as an empty `Map`.
- The swallowed-result sweep: in a native that returns `rquickjs::Result`,
  a thrown getter now propagates with `?`, the value read as a `Value` and
  its type checked after (gpu's option presence checks, serve's `fetch`,
  `error`, `routes` keys and `upgrade` options, which now returns a
  `Result`, websocket's handlers, sqlite's statement params, a body
  iterator's `done`, tree's `coverage`, `carets`, `runs`, a run's `start`
  and `end`, `breakLines`' `length` and the text input hints
  (`setTextInputActive` now returns a `Result`), font's `carets` and its
  array-like argument, an audio emitter's `listener.id`, `Constructing`'s
  read of `new.target.prototype`). Where no caller is left to see the
  failure, `quiet` takes the exception (only after an `Error::Exception`):
  the settles in isolate and fetch, `mark_observed`, `cancel_stream`,
  `return_iterator`, the brand check's read of a function's `name`, the
  host's read of a thrown error, the event payload conversion, a symbol's
  description in the logger, a stream's abort reason.
- fetch: a result that cannot be built (out of memory) rejects the fetch
  with what was thrown and logs its text, so the promise always settles.
  No JS path reaches it short of exhausting memory, so it has no test.
- `TextEncoder.encodeInto` into a view of a detached buffer returns
  `{ read: 0, written: 0 }`, as the Encoding Standard and WPT
  `encoding/encodeInto.any.js` have it; it threw before. The other
  standard native with a destination view, `crypto.getRandomValues`,
  already returned the view unfilled, as Web Crypto has it.
- The net checks the listing engine too: a file whose evaluation leaves an
  exception pending fails to load with the same message.

## Verified

- Lib tests: `cargo test -p flux --lib` with `test` 98 passed, `gui` 139,
  `test,http` 99; `--test isolate` 18 and `--test promises` 22.
- `bun run sol test --only flux` on a release `flux` built from the final
  code: 1040 passed (102 files). `bun run sol test --only app` on a release
  `make client` of the final code: 572 passed (104 files). The net found no
  other leak in either.
- On the `flux` binary of main before the change, the new tests fail: 7 of
  84 in crypto, sqlite, text and http (the four import tests with "TypeError:
  ArrayBuffer object expected" or "...is detached or resized", encodeInto
  with "detached buffer", the sqlite and serve getter tests).
- Each check proved it can fail: with the take made a no-op, the three
  marshal and value lib tests fail; with `left_pending` forced to none, the
  net's test and the listing test fail.
- `bun scripts/audit.ts` reports planted probes and FromJs routes
  (`as_array_buffer`, `ArrayBuffer::from_value`, a turbofish, `<ArrayBuffer
  as FromJs>`, an `ArrayBuffer<'js>` and an `OptArg<ArrayBuffer>` parameter,
  `get::<_, ArrayBuffer>` and `get::<_, Option<ArrayBuffer>>`, the
  elided-lifetime bindings `let b: ArrayBuffer = ..` and
  `let b: Option<ArrayBuffer> = ..`, `get::<&str, ArrayBuffer>`), does not
  report an import, a path, a return type or a `Persistent`, and is clean
  on the staged change. A `git grep` that fails (a bad pattern, a git
  without PCRE) fails the audit instead of reading as clean.
- Release measurement of `value::from_js`, interleaved before (main's
  value.rs) and after, best of 40 x 50k decodes per round, on a machine
  under heavy load from other work (load average 44 to 80), so the numbers
  are relative: a nested record 2070-2119 ns before, 1312-1322 after; a
  parameter row `[1, 'text', 2.5, Uint8Array(8), null]` 742-773 before,
  321-333 after; a flat object `{ a, b, c }` 732-782 before, 556-575 after;
  a `Uint8Array(64)` 203-217 before, 59-96 after.

## Not verified

- No second desktop OS and no device run: the change is in JS value
  marshalling and the test host, with no OS-sensitive code.
- The fetch path that rejects a result it could not build is reached only
  when the engine is out of memory; it is read, not run.
