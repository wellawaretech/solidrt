---
title: Wave - the web standards flux is missing or bends
description: Four items that give flux the web-standard globals a networking library assumes (URL and URLSearchParams, EventTarget, Blob, File and FormData) and make the existing ones (fetch, Headers, Request, Response, TextDecoder, console, timers) behave as their standards say; two lanes and a base commit, no device.
created: 2026-12-20
---

# Wave - the web standards flux is missing or bends

Started from five reports of libraries that do not load or do not work on
flux: a URL global, `fetch` with a `URL` object, `FormData` and `Blob`,
`Intl`, and `addEventListener` on `WebSocket`. Four map onto an item; the
fetch report widened the fidelity item, and a `TextDecoder("latin1")` that
throws at module load joined it. `Intl` is out of the wave (the
maintainer's decision, 2026-12-20: flux ships no ECMA-402 for now); the
fidelity item documents its absence.

## Items

| Item | Why now | Lane | Devices |
|---|---|---|---|
| [url-global](url-global.md) | Networking libraries fail at module load without `URL` and `URLSearchParams` | fetch | none |
| [flux-standards-fidelity](flux-standards-fidelity.md) | `fetch` rejects a `URL` object; `Headers`, `Request`, `Response`, `TextDecoder`, console and timers bend their standards | fetch | none |
| [blob-formdata-file](blob-formdata-file.md) | `instanceof FormData` throws on every request; no upload is possible | fetch | none |
| [event-target](event-target.md) | Socket and abort helpers subscribe with `addEventListener` | events | none |

## Lanes and merge order

Agreed in the overlap review (2026-12-20). Each arrow is a dependency
that was checked in the plans.

1. **Base**: one commit on a branch `wave/base`: `flux/src/plugins/
   js_source.rs` with `streams.rs` and `test_plugins/mod.rs` moved onto
   it (event-target, Work step 1). Both lanes branch from it; the
   integrator merges it onto `main` first.
2. In parallel: **events Part A** (the classes, abort, `DOMException`,
   the global's events, `set_timeout_unheld`) and **fetch: url-global**.
3. The integrator merges events Part A onto `main`. The fetch lane
   rebases onto `main` after its url-global commit.
4. **fetch: flux-standards-fidelity**, then **blob-formdata-file**.
   Fidelity needs Part A (`abort::any_of` for `Request.signal`, the
   rejection events, `time.rs` after Part A's edit); blob needs
   `js_error::dom_exception`.
5. The integrator merges the fetch lane onto `main`.
6. **events Part B** (the socket) starts from `main`: it needs
   `forge::url` and `Blob`. It is the last merge, and it rewrites the
   comment above the standards references in `index.d.ts` once.
7. The integrator measures the engine start of a release `flux` binary
   against the commit before the base and records it under Findings.

File ownership where two items meet: `websocket.rs`, `abort.rs`,
`js_error.rs` and `events.d.ts` are event-target's; `body.rs`,
`request.rs`, `response.rs`, `fetch.rs` and `forge/src/fetch.rs` are the
fetch lane's, in item order; `time.rs` is edited by Part A first, then
by fidelity. `index.d.ts` reference lines: `url.d.ts` after
`base64.d.ts`, `file.d.ts` after `fetch.d.ts`, `events.d.ts` after
`abort.d.ts`. `docs/runtime/index.md`: each item adds its own globals;
the "not there, on purpose" paragraph has one owner for its final text,
fidelity (it becomes the paragraph about `Intl`); url-global and blob
only strike their own names.

## What the overlap review settled

One spec each; the other plans refer to it.

- **Per-engine JS sources**: `js_source::build` and `install_globals`,
  the factory convention and `internals` for what Rust calls later.
  Spec: event-target decision 2. The "hooks object" of blob and of
  event-target, `paramsText` of url-global and `isDisturbed` of streams
  are that one shape.
- **Body extraction**: fidelity creates `extract_body`, `Body` and
  `Extracted`, with the `URLSearchParams` arm; blob adds the `Blob` and
  `FormData` arms and a Blob-backed state, nothing else.
- **One query parser**: `forge::url::parse_query(&[u8])` (url-global);
  the urlencoded `formData()` calls it.
- **One UTF-8 decode**: `forge::encoding::utf8_decode` (fidelity); blob
  writes none.
- **One read cap**: `maxBytes` on every whole-body reader, default
  `BODY_READ_MAX_BYTES` (fidelity decision 22); `formData()` adds
  `maxParts` to the same parser. Nothing goes to bound-external-input.
- **Console printing of classes with hidden state**: a method under
  `Symbol.for("nodejs.util.inspect.custom")` (fidelity decision 5),
  applied by each item to its own classes.
- **`DOMException`**: one helper, `js_error::dom_exception`, owned by
  event-target (decision 7), in Part A.
- **Deviations removed from fidelity**: a non-`BodyInit` object is
  stringified (Web IDL), and `Request.signal` is a dependent signal.
- **No follow-up items**: redirect control is in fidelity (decision
  16); the global's `error` and rejection events are in event-target
  (decision 16) and fidelity (decision 23).
- **The socket and Blob**: `binaryType` and `send(blob)` are event-target
  Part B, not left out of blob.
- **Verified**: `url` 2.5.9 is in every forge build through
  `hickory-proto` (`cargo tree -p forge --no-default-features -i url`);
  the engine has `DOMException`, `WeakRef` and `toWellFormed`;
  `named_error` has 15 call sites; `crypto` exists, so the docs sentence
  that lists it as absent is wrong today; `encoding_rs` 0.8.44, `url`
  2.5.9 are the current releases.

## Decisions for the maintainer

Approved by the maintainer on 2026-12-20: every decision below, and the
recommendation of each open question. The lanes merge onto an
integration branch `wave/integration` in a worktree of its own (the
rebases in steps 3 and 6 need commits between merges); the final result
goes onto `main` staged.

Per item: chose / rejected. The plan has the reasons.

### url-global

- JS classes (`url.js`) over five native functions / two rquickjs
  classes.
- Parsing in a forge core, `forge::url`, over the `url` crate / flux
  naming the `url` crate.
- forge's `url` dependency becomes unconditional (already in every
  build) / keeping it behind `p2p`.
- Components cross as strings from `url::quirks` / offsets into `href`.
- A setter reparses; only the `href` setter throws / a Rust object per
  `URL`.
- The whole surface of `URL` and `URLSearchParams`, with the live
  binding / a subset.
- Left out: `URL.createObjectURL`, `revokeObjectURL`, `URLPattern`.
- `URLSearchParams` as a body is fidelity's arm / an arm here or in
  blob.
- The WPT URL data vendored whole with an expected-failures list / a
  hand-picked subset.
- One `TypeError`, `Invalid URL: <input>` / the crate's error text.
- No size cap of its own (the input is the app's string).

### flux-standards-fidelity

- The engine loop takes the rejection checkpoint itself, at every dry
  job queue / a flush task, a polling timer, a call per callback site.
- The rejection log holds the promise and the reason, in order / the
  address key.
- Unhandled rejections fire `unhandledrejection` first, and
  `rejectionhandled` exists / events left out.
- The console is JS (`inspect.js`, `console.js`) over one native sink,
  shared with `flux:test` / a Rust printer, two printers.
- Node's and Deno's text form with four named defaults; the custom
  inspect key is Node's / Chrome's form, a private symbol.
- `info` and `trace` log at `Log`, `assert` at `Error` / a new level.
- `Headers` strictly as the standard (iteration, sort and combine,
  sequence init, values stringified and validated) / today's subset.
- Header values are Latin-1 bytes on the wire / UTF-8, dropping them.
- One `extract_body`, one `Body` type / three extractors, split state.
- A value outside `BodyInit` is stringified / a `TypeError` for an
  object.
- `fetch` is "make a `Request`, send it"; it never throws
  synchronously, and a network error is a `TypeError` / a second
  argument parser, plain `Error`.
- `Request` and `Response` members as the standard: `clone`,
  `bodyUsed`, `signal` (a dependent signal), `cache`, `redirect`,
  `redirected`, `type`, `error()`, `redirect()`, the validations / the
  given signal as `signal`.
- forge follows redirects itself, 20 hops, `redirect: "follow" |
  "error" | "manual"`; `"manual"` gives the 3xx response / a backlog
  item, reqwest's hidden policy, a guessed `redirected`.
- Every whole-body reader takes `{ maxBytes }`, default 64 MiB / no
  cap, a per-fetch option, a global setter.
- Timer arguments bound once in one helper; string handlers and the
  nested clamp left out.
- `queueMicrotask` is one JS wrapper built at init / a native function
  per call.
- `TextDecoder` over `encoding_rs` in `forge::encoding`, every label /
  a windows-1252 table of our own, the dependency in flux.
- `Intl` stays absent and is documented in three places / a stub that
  throws.

### blob-formdata-file

- JS classes (`blob.js`) over a native handle, so an app can subclass /
  rquickjs classes.
- The bytes live in forge as immutable parts, memory or a file range /
  bytes in a JS `ArrayBuffer`.
- `FluxFile.blob(options?)` resolves to a `File` snapshot / a FluxFile
  that is itself a Blob, a guessed MIME type.
- A changed file fails the read with a "NotReadableError"
  `DOMException`.
- `FluxFile.write` and `append` take a Blob, streamed in Rust.
- Two arms on fidelity's `extract_body` / an extractor of its own.
- A `FormData` body is a Blob of known length; Blob bodies go out with
  a `Content-Length`, streamed / flattening to one buffer.
- Our own multipart encoder and parser in forge, no new dependency /
  `multer` (pre-release, parser only).
- `formData({ maxBytes, maxParts })`: the readers' cap plus 1000 parts
  / a byte constant of its own, an app-wide setter.
- `ClipboardItem` holds Blobs; `Uint8Array` values are no longer taken.
- `navigator.share` keeps `FluxFile[]`.
- Left out: `createObjectURL`, `new FormData(form)`, `endings:
  "native"`, `FileReader`, a BYOB stream, a Blob as a media source or
  over the isolate link.

### event-target

- The classes in JS (`event_target.js`) / rquickjs classes.
- `js_source.rs` as the wave's base commit.
- `AbortSignal` stays a native instance, its behaviour moves to
  `abort.js` / a full JS class, all in Rust.
- `WebSocket` becomes a JS class over a native connection handle / the
  native class with a chained prototype.
- The `on*` properties are HTML's event handler attributes, in the
  listener list / a separate handler path.
- Dispatch as the DOM standard for a parentless target; the legacy
  members left out.
- `DOMException` wherever a standard names one, at the 15 sites of
  `named_error` / `Error` objects with a `name`. The name is Web IDL's,
  not the document model's; Node, Deno and Bun have it without a DOM.
- `AbortSignal.timeout` runs on the timer queue and does not hold the
  engine / a wall-clock sleep, a hold while a listener is attached.
- `AbortSignal.any` as the standard, sources and dependents held
  weakly.
- The socket's `error` event is an `ErrorEvent` with a message (as
  Deno, Node, Bun) / the standard's bare `Event`.
- The socket throws the standard's exceptions, takes `string | URL`,
  has `bufferedAmount` and `extensions`.
- `binaryType`, default `"blob"`; `send(blob)` works / `Uint8Array`
  data.
- The global is an `EventTarget`: `error`, `unhandledrejection`,
  `rejectionhandled`, `reportError`; a cancelled event does not reach
  the host / a backlog item.
- `flux:*` and `sol:*` modules keep `on(event, cb)`; `ServerWebSocket`
  keeps its shape.
- core's `input-map.ts` moves to `addEventListener`.

## Open questions

Each is a GUARDRAILS section 6 stop: the problem first, then one
recommendation. The work that does not depend on an answer goes on.

1. **A new crate edge: forge to `encoding_rs` =0.8.44, in every build** (it brings `core_detect` 1.0.0, x86 only, and `multiversion_no_op` 1.0.0)
   (fidelity, open question 1). `new TextDecoder("latin1")` throws
   today, at a library's module load. The crate is in the lock only
   behind forge's `barcode` feature (0.8.35, through rxing); headless
   flux gains it, with its legacy tables (the size is measured in the
   item). Recommendation: approve, not behind a feature.
2. **forge's `url` =2.5.9 and `fastrand` =2.5.0 become unconditional**
   (url-global decision 3, blob decision 9). Neither is a new crate:
   `url` is in every forge build through `hickory-proto` (checked),
   `fastrand` is optional today. Recommendation: approve.
3. **The WPT URL test data is vendored** (url-global decision 9):
   `urltestdata.json` and `setters_tests.json`, BSD-3-Clause, with the
   licence and the commit, in `flux/tests/data/wpt-url/`.
   Recommendation: approve; third-party test data, not code we ship.
4. **Visible changes toward the standard in fetch, Headers and console**
   (fidelity, open question 2): `Headers.forEach` order and stringified
   values; a number or an object body is stringified where it threw;
   `fetch` rejects where it threw, and a network error is a
   `TypeError`; `body` is `null` without a body; a body with `GET`
   throws; `patch` is no longer uppercased; `request.signal` is not the
   given object; `text()` and `json()` decode invalid UTF-8 to U+FFFD
   where they rejected; the text of console output and of `expect`
   failures. Recommendation: approve as one.
5. **A default cap on whole-body reads** (fidelity decision 22). An app
   that downloads 200 MiB with `await response.bytes()` works today;
   after the change it rejects at 64 MiB unless it passes `{ maxBytes }`
   or streams `.body`. A peer that never stops sending fills memory
   today. Recommendation: approve the option name `maxBytes` and the 64
   MiB default (the socket's message cap).
6. **Redirects move from reqwest into forge** (fidelity decision 16).
   Today reqwest follows up to 10 hops with no knob and no observable.
   After: the standard's 20, `redirect`, `redirected`, and `"manual"`
   resolving with the 3xx response itself (the server runtimes' shape,
   not the browsers' opaque response). Recommendation: approve.
7. **The custom inspect key is public** (fidelity decision 5): an app
   or library class that defines
   `[Symbol.for("nodejs.util.inspect.custom")]` controls how the
   console prints it. Recommendation: approve Node's key; Deno and Bun
   honour it too.
8. **The global becomes an `EventTarget`** (event-target decision 16,
   fidelity decision 23). An app that listens for `error` or
   `unhandledrejection` and calls `preventDefault()` keeps that error
   from the host's `on_uncaught` hook (lattice's error screen); an app
   with no listener sees no change. Recommendation: approve, in this
   wave; on a no the three events are listed as left out.
9. **Binary socket frames change type** (event-target open question 1).
   `event.data` is a `Uint8Array` today; after, a `Blob` by default or
   an `ArrayBuffer` after `binaryType = "arraybuffer"`, as the
   standard. An app that reads `event.data[0]` breaks. Recommendation:
   the standard's default, `"blob"`.
10. **`named_error` becomes a `DOMException` at 15 sites** (event-target
    open question 3): share, clipboard, dialog, link, wake, notify,
    camera, microphone. `.name` checks keep working, `instanceof
    DOMException` becomes true. Recommendation: approve.
11. **New public names in blob-formdata-file**: `FluxFile.blob(options?)`,
    `formData({ maxBytes, maxParts })`, `write` and `append` taking a
    Blob, and `ClipboardItem` taking Blobs only (a `Uint8Array` value
    now throws). Recommendation: approve as written in that plan's
    decisions 3, 5, 10 and 13.

Answered by the maintainer on 2026-12-21: 12 yes (`brotli-decompressor`
=6.4.2, the current release); 13 yes (ring =0.17.14 direct in forge, for
the boundary's randomness and the `Sec-WebSocket-Accept` check); 14 no
per-call socket options: the limits are configurable at compile time,
recorded in [app-runtime-config](../backlog/app-runtime-config.md) ("Compile-time
limits"), not implemented in this wave; 15 yes (bytecode, rquickjs as a
build-dependency of flux).

12. **Brotli for `fetch`** (fidelity, raised during its first fix
    round). `fetch` now decodes `Content-Encoding: gzip` and `deflate`
    as the standard says, on the `flate2` forge already pins, and offers
    only those two in `Accept-Encoding`. A server that sends `br`
    anyway (one that ignores `Accept-Encoding`) delivers compressed
    bytes, and `fetch.d.ts` says so. Decoding `br` needs a crate the
    tree does not have. Recommendation: add `brotli-decompressor` to
    forge, exact pin at its current release, behind the same decoder.

13. **The multipart boundary needs an unpredictable random source**
    (blob-formdata-file review). `FormData` bodies get a 24-character
    boundary from `fastrand`, which is not a cryptographic generator: a
    server that sees boundaries can predict the next one, and field text
    an attacker supplies could then forge parts (the class of undici's
    CVE-2025-22150). flux has no OS random source today (no
    `getRandomValues`). ring is in every forge build with `http`
    (through rustls and rcgen), and [web-crypto](../backlog/web-crypto.md)
    plans ring's `SystemRandom` as flux's entropy source.
    The `WebSocket` client has the same need for SHA-1: it does not
    check the server's `Sec-WebSocket-Accept` (RFC 6455 4.1 says fail
    on a wrong value; a peer that answers 101 with any value gets
    `open`), and forge has SHA-1 only through fastwebsockets. ring
    offers SHA-1 too. Recommendation: forge depends on ring directly
    (same `=0.17.14` pin), one function `forge::random::fill` over
    `SystemRandom`, used by the boundary now and by `getRandomValues`
    when web-crypto lands, and ring's SHA-1 for the accept check.
14. **App knobs for the socket's limits** (event-target Part B). The
    socket has three limits an app cannot change: the size of one
    incoming message (64 MiB; also the largest Blob it sends), the send
    queue (256 MiB; past it the connection fails, as the standard's
    "buffer is full"), and the connect plus handshake timeout (10 s, new:
    a peer that accepts TCP and never answers held the socket in
    CONNECTING for good). The server side (`flux:http` `WebSocketHandlers`)
    has the same message cap. GUARDRAILS wants a knob for each, and each
    is a new public name. Recommendation, in the wave's vocabulary for
    caps (`maxBytes` on body readers: a positive integer or `Infinity`,
    a `TypeError` naming the limit) and `flux:net`'s for time:
    `WebSocketOptions.maxMessageBytes`, `.maxBufferedBytes` and
    `.timeoutMs`, and `maxMessageBytes` in `WebSocketHandlers` beside
    `backpressureLimit`. Visible already: a `flux:http` server send that
    would take its queue past 256 MiB is dropped, returns 0 and fails the
    connection (before, the queue had no bound); `modules/http.d.ts`
    says so.
    The same holds for the wait for the peer's close answer (a named
    10 s): recommended `closeTimeoutMs` beside `timeoutMs`.

15. **Precompile the per-engine JS sources to bytecode** (wave audit).
    Every engine and isolate parses and compiles about 154 KB of JS at
    start: 3.5 ms of a 9.1 ms start (5.45 ms before the wave). As
    bytecode the same load is 0.35 ms. The tree already ships host-built
    bytecode (`fluxc`, `engine_fingerprint`, `sol pack`). Building it in
    flux's `build.rs` needs rquickjs as a build-dependency of flux (the
    same `=0.15.0`; a second QuickJS build for the host): a new crate
    edge. Recommendation: approve; the sources become `export default`
    modules, compiled little-endian with debug info, loaded by
    `js_source::build` through one `Module::load`, with a test that the
    build's fingerprint equals `engine_fingerprint()`.

Not open: `Intl`. It is out of the wave by the maintainer's decision;
fidelity decision 24 documents the absence.

## Findings

- Base commit (f3ac0364 on `wave/base`): `js_source` gained `export` and
  `internals` beside the spec's `build` and `install_globals`;
  `install_globals` takes one lifetime (the spec's two do not compile).
- Before the wave: `cargo clippy -p flux --tests` stops on an error in
  `flux/src/plugins/marshal.rs` (`elements_mut`), and `streams.js` and
  `test.js` are not prettier-formatted. Both are wave 0's
  ([style-and-ci-baseline](../backlog/style-and-ci-baseline.md)) unless
  the wave touches them anyway.
- `scripts/audit.ts` reads only `+++ b/` diff headers, so with git's
  `diff.mnemonicPrefix` set (`+++ i/`, `+++ w/`) it checks nothing and
  reports clean. The lanes run it with the setting off; the script
  itself is the maintainer's (untracked) and unchanged.
- Merges on `wave/integration`: base f3ac0364, events Part A 18829cf8
  (two fix rounds; the final review's verdict was to merge), url-global
  a6e8393d (one fix round). The rebase of url-global onto Part A
  conflicted only in the three hand-kept lists of standards
  (`standards_plugins/mod.rs` header, flux/CLAUDE.md, the flux-types
  README): both lanes added their globals; resolved as the union. Part A
  also moved `fetch.rs` onto `abort::subscribe`, a file of the fetch
  lane, as the plans foresaw.
- Engine start of a release `flux` (empty script): 5.47 ms before Part
  A, 6.35 ms after, about 0.65 ms of it the parse and compile of the
  two new sources. Precompiling the per-engine sources to bytecode in
  `js_source::build` is the lever; decided on the whole-wave number.

## For the consolidation

Held from the item reviews; fixed in the consolidation pass (GUARDRAILS
4, step 4), not as backlog items.

- `logger.rs` `DESCRIBING` is a thread-local whose correctness rests on
  one engine per thread at a time; carry it in the context's userdata.
- The isolate crossing of a thrown value puts no bound on `name` (nor,
  already, on `message`).
- `js_error::is_dom_exception` reads an exception from `instanceof` as
  true and leaves it pending (a Proxy whose `getPrototypeOf` throws).
- The Web IDL shaping helper exists twice (`url.js` `webIdl`,
  `event_target.js` `webIdl`); one shared source.
- `packages/flux-types/index.d.ts` is not prettier-formatted; format it
  once all lanes have merged.
- Bytecode for the per-engine sources (above).
- Fidelity (60e85ba5, two fix rounds, merged): three dead-code warnings
  under `--features gui,test` in `body.rs` (`drive_async_iterable`,
  `DriveError`), new with its last round; `Reflect.construct(Headers,
  [], Object)` throws (rquickjs cannot tell it from `Headers.call`;
  document it in the `Constructing` doc); gzip trailing bytes that
  start like a member but are none fail instead of being ignored.
- Engine start after fidelity: 8.15 ms against 7.00 ms after url-global
  (release, empty script).
- blob-formdata-file (9f0d9feb, two fix rounds, merged): `ore::file_id`
  is the canonical path off unix, so on Windows a hard link (or a subst
  or UNC spelling) of the target is not detected; use
  `GetFileInformationByHandle` (volume serial + file index) through the
  `windows-sys` ore already depends on, drop the `Canonical` variant,
  un-gate the hard-link test (needs a Windows build to compile).
- On a `content://` target every file-backed blob is read into memory
  (64 MiB cap, no knob); plan decision 5 says streamed. Read first only
  the `content://` parts; stream plain-path parts. A `content://` part
  written to a path target is treated as "may read the target" (read
  first). Reword the append over-cap error; a dangling symlink under
  `atomic` creates the link's target as in place does.
- event-target Part B (965059fc, two fix rounds, merged): the socket
  writer never flushes (`FrameWriter::write` / `write_close`), so over
  wss the tail written under backpressure (about 76 KB) stays in the
  rustls buffer: lost on close, late without one. Flush after the close
  frame, after the echo and when the queue runs empty, count a
  completed flush as progress; a throttled TLS test.
- The close flush phase has no total bound on the server-stop path (a
  slow client held a stopping server 45 s with 24 MiB queued): keep an
  absolute bound there.
- After our close frame is written, wait a named `CLOSE_ANSWER_GRACE`
  (10 s) for the peer's close instead of `CLOSE_GRACE` (3 s); keep 3 s
  on the server-stop path. Its app option joins open question 14.
- Web IDL conversions written more than once: `toUSV` (url.js,
  blob.js, websocket.js), `toDOMString` (event_target.js,
  websocket.js), the [Clamp] rounding (blob.js, websocket.js); one
  shared source with `webIdl`.

From the wave audit (2710e75d..965059fc, audit script clean):

- A child isolate can make the parent construct any global:
  `build_error` (forge_plugins/isolate.rs) runs `new globals[e.name]
  (e.message)` with values the child chose (a child error named
  `WebSocket` made the parent open a connection). Rebuild only from an
  allow-list of the ECMAScript error constructors captured at setup,
  plus the `DOMException` path; anything else is an `Error` with that
  name. With the `name` bound above.
- One `webidl.js` source, built first and taken through deps by every
  source: `webIdl`, the argument-count check, `dictionary`, the
  constants loop, the pair iterator with `forEach` and `@@iterator`,
  `%IteratorPrototype%`, the inspect key, the sequence check, the
  string and integer conversions, and one brand check ("Illegal
  invocation", not the engine's private-field text).
- Native classes defined through `Class::define` (Headers, Request,
  Response, TextEncoder, TextDecoder, AbortSignal) are enumerable
  globals; `reportError` and `queueMicrotask` are non-enumerable
  operations. One helper defines interface objects as
  `install_globals` does; operations are enumerable.
- One internals plumbing: `js_source::store_internals::<Tag>` and
  `js_source::call::<Tag, R>` replace each plugin's `XInternals` and
  `call_internal`.
- `chunk_bytes` (body.rs) and `message_payload`
  (forge_plugins/websocket.rs) skip `usv_string`; serve.rs sends such a
  string as an empty body; the stale "(and the client's send)" comment.
- `console.time` measures on the frame timeline; use `perf_now`. Fix
  the "time origin's clock" comment in event_target.js.
- One limit parser (`marshal::limit_option`) for body.rs `bound`,
  host_limit.rs, `backpressureLimit` (read with `.ok()` today) and the
  coming socket knobs; one `MAX_SAFE_INTEGER`.
- HTTP whitespace and header value rules in `forge::header` only
  (mime.rs, headers.rs, multipart.rs); `sorted_combined`, the form
  parser choice and `drain_stream` move from plugins to forge.
- `js_error::throw_dom_exception`; one BlobError mapping (four now).
- Docs: `crypto` in the list of globals; the Intl paragraph says one
  thing; the flux-types README lists the async-iterable body and the
  WebSocket options.
- Test helpers shared (`rejection`, `withServer`/`serving`); one
  `MAX_PROTOTYPE_CHAIN`; one default AbortError text.
- Engine start, release, empty script: 5.45 ms at the wave start, 9.12
  ms at its head (+3.67 ms); binary +1.04 MB. Parsing the nine
  per-engine sources is about 3.5 ms; as bytecode 0.35 ms. See open
  question 15.


- Bytecode (8290df32): engine start 9.6 -> 6.4 ms (release, empty
  script); `.rodata` +503 KB, of which 346 KB is the source text QuickJS
  keeps per nested function (`[class X]`, `toString`). In a git worktree
  flux's build script reruns on every build: `version()` watches
  `../.git/HEAD`, which a worktree does not have (`.git` is a file
  there); older than this wave.

- The crate-boundary pass (2026-12-21, under the maintainer's new rule on
  per-engine JS sources, CLAUDE.md "Plugins ... thin FFI layers"):
  ac1a22c9 moved the engine-free rules of the wave's plugins into forge
  (method and status rules, `HeaderList`, `encode_into`, Blob slice
  ranges, isolate error caps, read caps, MIME constants, `forge::console`
  for group indent and the table layout). Decided to stay in JS, each for
  a measured or observable reason: the `URLSearchParams` list (a native
  list cost +30% on `append` and +73% on iteration, release, 1e5 loops;
  the bar was 3%), console counts and timers (Rust strings cannot hold a
  lone surrogate, so two such labels would share one counter), the
  console formatter and the inspect printer and `FormData`'s entry list
  (they work on JS values). Found and fixed on the way: every console
  method threw on a lone surrogate. d58af9da: forge takes `base64`
  =0.23.1 (the maintainer: proven packages over our own code; recorded
  in GUARDRAILS section 2).

- Windows PC, 2026-12-21, at d58af9da: flux's bytecode build script,
  ring, brotli and base64 build under MSYS2; `cargo test -p flux --lib
  --features test` 89 passed (the bytecode loader and fingerprint), ore
  112 passed, a `flux.exe` script over the new globals right. Four forge
  tests new in this wave failed and are being fixed: an atomic write over
  a read-only target (Windows refuses the replace), two stalled-writer
  WebSocket tests (timeout), the wss slow-reader close (1006 for 1000).
  flux on Windows has three dead-code warnings in marshal.rs
  (`FIXED_LENGTH`, `array_buffer_over`, `bool_opt`), older than the wave.

- Result arrays and objects flux builds for JS define their elements and
  fields (CreateDataProperty), as browsers build Web API results: a setter
  on `Array.prototype` or `Object.prototype` never runs, and a `__proto__`
  key from outside (an sqlite column) is an own field. Accepted above the
  3% bar the coordinator had set for the boundary pass: sqlite `all()` of
  1e4 rows +4.9% (partly build-to-build layout drift; a control without
  result objects moved +1.6%), Headers iteration +4.7% (rquickjs's define
  costs about 40% more per field than a set). Defining every field
  outright had cost +21% and +11%; the two hot paths use cheaper routes
  to the same own data fields.
- 2026-12-21: an agent ran `git stash pop` twice in a lane (the stash list
  is shared by every worktree). The stash was restored as the same commit
  objects in the same order; no file of the main checkout was touched.

## State (for a session that continues the wave)

- 2026-12-21: the wave is done and staged on `main` (equal to
  `wave/integration` at 60f321c1 in `../wt-integration`), with the four
  maintainer answers implemented (brotli, ring, bytecode; the socket
  limits went to [app-runtime-config](../backlog/app-runtime-config.md)),
  the crate-boundary pass, and the Windows fixes checked on the Windows PC.
  All four items are in `okf/done/`.
- Waiting on the maintainer: the surface review (step 5), the commit, and
  Developer Mode on the Windows PC for the one read-only-symlink test that
  needs it.
- After the commit: remove the worktrees `../wt-events`, `../wt-fetch`,
  `../wt-integration` and the branches `wave/base`, `wave/events`,
  `wave/fetch`, `wave/integration`.
