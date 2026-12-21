---
title: flux web standards fidelity - Headers, Request and Response, console, timers, rejection reporting
description: flux's Headers cannot be iterated and refuses the sequence init, Response accepts any status and fetch takes no Request, console prints a Map as {} and a cycle as [object], setTimeout drops its extra arguments, queueMicrotask allocates per call, and unhandled rejections are reported only when nothing else is running, late or never; make each behave as the standard says.
created: 2026-12-19
completed: 2026-12-21
---

# flux web standards fidelity - Headers, Request and Response, console, timers, rejection reporting

The rule: GUARDRAILS.md section 2, "A standard name keeps the standard's
behaviour". Findings from the flux review of 2026-12-10
([okf/review/flux.md](../review/flux.md)), cited by defect number;
spot-checked on 2026-12-19. The missing globals (`structuredClone`,
`EventTarget`, Web Crypto) have their own items. `Intl` is not provided
and is in no wave (the maintainer's decision of 2026-12-20; its plan
moves to `okf/horizon/`); this item documents the absence (decision
24).

## Defects

(This list was the item's "Findings"; that heading is now the empty
section at the end, which okf fills during the work.)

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
8. **`fetch` and `WebSocket` take a string only.** `fetch`'s first
   argument is read as a Rust `String`, so an object throws
   `Error converting from js 'object' into type 'string'` where the
   standard applies `ToString` to anything that is not a `Request`
   (`standards/fetch.d.ts` declares `url: string`). HTTP client libraries
   build a `URL` per request and pass the object; every request then fails
   as a transport error with the `TypeError` buried as its cause. The
   `WebSocket` constructor's `url` has the same fault.
9. **`TextDecoder` knows UTF-8 only** (`standards_plugins/text.rs`). The
   Encoding Standard's other labels throw a `RangeError`, though the
   standard accepts them: `new TextDecoder("latin1")` (which the standard
   maps to windows-1252) throws. A current WHATWG URL library pulls in a
   byte library that constructs that decoder at module load, so it does
   not load on flux at all.

## Prior art

- **Rejection reporting.** HTML ("notify about rejected promises", run at
  the end of a microtask checkpoint) keeps a list of rejected promises per
  global, holds each promise strongly until it is reported, and reports
  in the order of rejection. Node (`processPromiseRejections`, after the
  microtask queue of each tick) and Deno (after each event loop tick) do
  the same. Shared shape: an ordered list that holds the promise and its
  reason, drained every time the job queue is dry, each entry fired as a
  cancelable `unhandledrejection` event on the global before it is
  reported, and a `rejectionhandled` event for a promise that gets its
  handler after the report. We take all of it (decision 23): event-target
  makes the global an `EventTarget` in this wave.
- **Fetch standard** (Headers, Request, Response, body extraction, the
  `fetch` method) as Chrome, Firefox, Deno and Node (undici) implement it.
  They agree on everything this plan takes: the header list with "sort
  and combine" iteration and separate `set-cookie` entries, the
  `HeadersInit` union, name and value validation, method normalization for
  the six known methods, `RangeError` for a status outside 200 to 599,
  `fetch` as "construct a `Request`, then send it", `clone()` by `tee`,
  `bodyUsed` from the stream's disturbed flag, a `null` body, UTF-8 decode
  (not UTF-8 validation) in `text()`, and a `TypeError` for a network
  error. Redirects: the standard's "HTTP-redirect fetch" (the `redirect`
  mode, a count of 20, the method and body rules per status, the
  credentials dropped across origins) and `Response.redirected`. For
  `redirect: "manual"` the browsers return an opaque response of status
  0, which exists for the origin model; Deno and Node (undici) return
  the 3xx response itself with its `Location`. We take the server
  runtimes' shape (decision 16).
- **Console standard** for the method set, the `Formatter` (`%s %d %i %f
  %o %O %c`), groups, counts and timers. The standard leaves the printing
  of an object to the implementation, so the reference is Node's
  `util.inspect` and Deno's console (which follow each other): constructor
  name prefix, `Map(n) {k => v}`, `Set(n) {v}`, `[Circular *1]`, a depth
  cap printed as `[Object]` or `[Array]`, `... n more items`, `[Getter]`
  for an accessor, a line break per entry when one line is too long.
  Chrome's console is interactive and is not a text model.
- **HTML timers** (`setTimeout(handler, timeout, ...arguments)`) and
  `queueMicrotask` (a throw in the callback is reported, not propagated).
- **Encoding standard**, implemented by `encoding_rs` (the decoder of
  Firefox, and what Deno's `TextDecoder` runs on).

## Decisions

Each one is: chose / rejected / why. This list is what the maintainer
approves.

1. **Where the rejection flush runs.** Chose: the engine loop takes the
   checkpoint itself. A wrapper around the poll of `runtime.idle()`
   resolves when the poll returned `Pending` and the rejection log is not
   empty; the loop then runs the job queue dry and flushes. Rejected: a
   flush task spawned from the tracker (it runs JS jobs from inside a
   scheduler pass, and it adds a task per rejecting turn); a tokio
   interval that polls the log (a timer is not "the first dry point");
   a checkpoint call after each fire-and-forget callback site (about 28
   `report_uncaught` calls)
   (a rule that the next site forgets). Why: one place, the same code
   path as the checkpoint after an exec closure, and no dependency on
   rquickjs internals.
2. **What the rejection log holds.** Chose: the log moves into context
   userdata and holds the promise and the reason as JS values, in a map
   keyed by the promise's identity with a sequence number; the message is
   formatted at the flush, in sequence order. Rejected: a `Persistent`
   in the tracker closure (a runtime-level closure is dropped after the
   context: the teardown assertion of flux/CLAUDE.md); keeping the
   address key with a generation counter (it still does not hold the
   promise). Why: a held promise cannot have its address reused (D9), the
   order is the program's (the `HashMap` drain of today is unordered),
   and a rejection that is handled one microtask later no longer pays for
   a formatted stack.
3. **One mechanism for a per-engine JS source.** Not designed here:
   `flux/src/plugins/js_source.rs` is specified once, in
   [event-target](event-target.md) decision 2 (`build` calls the factory
   and returns its exports; what Rust calls later is under `internals`),
   and lands as the wave's base commit before this lane branches.
   `inspect.js`, `console.js` and `microtask.js` use it as it is there.
   (The draft of this plan had a `build` that returned the factory; the
   overlap review took the other shape.)
4. **The console is JS over one native sink.** Chose: `inspect.js` (the
   value printer) and `console.js` (the Console standard's methods, the
   formatter, groups, counts, timers) with one native function
   `emit(level, text)`; `console.rs` shrinks to that. `flux:test` gets the
   same `inspect` function as an argument and its own printer in
   `test.js` goes. Rejected: a Rust printer over rquickjs values (long,
   and every property read is a marshalling call); keeping two printers.
   Why: walking JS values is short in JS; one way to print a value.
5. **Printer shape.** Chose: the Node and Deno text form (see Prior art),
   with named defaults `INSPECT_DEPTH = 4`, `INSPECT_MAX_ITEMS = 100`,
   `INSPECT_MAX_STRING = 10000`, `INSPECT_BREAK_LENGTH = 80`; the knobs
   are `console.dir(value, { depth })` and the options argument the test
   harness passes (it keeps its 6 and 50). A getter is printed as
   `[Getter]` and never called. The printer never throws: a value that
   throws on inspection (a proxy trap) prints as its tag. Rejected:
   Chrome's form (not a text model); always one line (a tree is
   unreadable). Left out: colors (`%c` is consumed and ignored), the
   state of a `Promise` and the entries of a `WeakMap` (not readable
   from JS), `console.dirxml` as anything but `dir`, `console.clear` as
   anything but a reset of the group stack.
   **The one rule for a class with hidden state** (the wave's rule; the
   other plans refer here). A class whose state is in private fields or
   behind native getters would print as `{}`. Such a class defines a
   method under `Symbol.for("nodejs.util.inspect.custom")`,
   non-enumerable, on its prototype, called as `(depth, options,
   inspect)`. It returns a plain object of the public fields, which the
   printer prints after the class name (`URL { href: "...", ... }`), or
   a string, printed as it is. A throw in it falls back to the default
   form. Chose that key because Node defines it and Deno and Bun honour
   it: a library class that defines it prints well here too, and an app
   can use it for its own classes (it is declared in `console.d.ts`).
   Rejected: a private symbol of ours (library classes stay `{}`, and
   every source would need it passed in); a table of known classes in
   the printer (the next class is forgotten). For a native rquickjs
   class, `inspect::define(ctx, prototype, getters: &[&str])` installs
   the method from a list of getter names. Who applies it: this item for
   `Headers` (the pairs), `Request`, `Response`, `TextDecoder`,
   `TextEncoder`, the stream classes of `streams.js`, and every other
   `#[rquickjs::class]` with getter-only state in the plugin layers
   (found with a search, one line each); url-global for `URL` and
   `URLSearchParams`; blob-formdata-file for `Blob`, `File` and
   `FormData`; event-target for the event classes, `AbortSignal` and
   `WebSocket`.
   Each item tests its own method by calling it; this item tests that
   the printer honours it.
6. **Levels.** Chose: `info` logs at `Log`, `trace` at `Log` with a
   stack, `assert` at `Error`, `table` at `Log`; forge's `LogLevel` stays
   four levels. Rejected: a new `Info` level (every sink in lattice and
   the CLI would change for no reader). Why: Node does the same.
7. **Uncaught values use the same printer.** Chose: a non-Error rejection
   reason and a non-Error thrown value are printed by `inspect` (`Uncaught
   (in promise) { code: 3 }`), with the Rust debug form as the fallback
   when the context has no printer yet. Rejected: leaving `{value:?}`.
8. **`Headers` follows the standard, strictly.** Chose: the full method
   set (`entries`, `keys`, `values`, `Symbol.iterator`, `getSetCookie`),
   "sort and combine" order for `forEach` and the iterators, the sequence
   init, `ToString` on a value, a `TypeError` for an invalid name or
   value (no CR, LF or NUL; a code point above U+00FF), leading and
   trailing whitespace of a value removed. Rejected: keeping "a
   non-string value throws" (the standard accepts `{ "content-length":
   5 }` and libraries write it). A visible change: `forEach` order, and
   a number value no longer throws.
9. **Header values are byte strings on the wire.** Chose: a header value
   crosses forge as bytes, decoded and encoded isomorphically (Latin-1),
   as the standard says. Today a received value that is not visible
   ASCII is dropped without a word (`forge/src/fetch.rs`, the
   `value.to_str().ok()` filter). Rejected: UTF-8 on the wire (not the
   standard; a server that sends Latin-1 would be misread).
10. **Body extraction is one function.** Chose: `body::extract_body`,
    one `match` over the `BodyInit` union that returns the body and its
    default `Content-Type`, used by `Request`, `Response` and `fetch`
    (and lattice's proxy fetch through `Request`). This item creates it
    and gives it the arms string (`text/plain;charset=UTF-8`),
    `BufferSource` (an `ArrayBuffer` and every view, where today only
    `Uint8Array` is taken), `ReadableStream` or async iterable, and
    `URLSearchParams` (`application/x-www-form-urlencoded;charset=UTF-8`,
    through `url::search_params_text`, which this item adds to `url.rs`
    over the `paramsText` internal url-global ships);
    blob-formdata-file adds `Blob` and `FormData` as two more arms and
    nothing else. The constructors and `fetch` set the default type only
    when the headers have no `Content-Type`. Rejected: the three
    extractors of today (`extract_body_value`, `extract_streaming_body`,
    `request_body_from_value`); the `URLSearchParams` arm in
    blob-formdata-file (the first drafts of url-global and of that plan:
    this item makes the function and already has the class).
11. **A value outside `BodyInit` is stringified, as Web IDL says.**
    `BodyInit` ends in `USVString`, so the union conversion applies
    `ToString` to a number, a boolean and also to an object that is none
    of the listed types: `{}` goes out as `"[object Object]"`, a `Date`
    as its string. Chose the standard. Rejected: throwing a `TypeError`
    for an object (the first draft; a deviation that nothing forces, and
    code that passes an object with a `toString` works in every other
    runtime). The mistake it would catch is caught where it belongs:
    `fetch.d.ts` declares `BodyInit` strictly, so `sol check` refuses
    `body: { a: 1 }`. An async iterable that is not a `ReadableStream`
    stays accepted, tested before the string fallback (a flux extension,
    as today, listed in `fetch.d.ts`).
12. **One body type with a state.** Chose: `Body<'js>` in `body.rs`
    replaces the pair (`MessageBody`, `stream` cell) on `Request` and
    `Response`: null, shared bytes, a native stream, a JS stream. It
    answers `used` (bytes taken, or the stream disturbed), `stream`,
    `read_all` and `tee`. Buffered bytes are held shared, so `clone()`
    and, later, a `Blob` do not copy them. `streams.js` gives the
    disturbed flag to Rust through a function its builder returns (no
    new JS surface). Rejected: adding `clone` on top of the split
    state (three places would have to agree on "used").
13. **`fetch` is "make a `Request`, send it".** Chose: `fetch(input,
    init)` builds a `Request` with the constructor's algorithm (`input`
    a `Request`, or anything else through `ToString`, so a `URL` object
    works), and lattice's proxy fetch does the same through one public
    function. `client` and `slot` stay `fetch` options only. Rejected:
    a second argument parser in `fetch` beside the constructor's.
14. **`fetch` never throws synchronously, and a network error is a
    `TypeError`.** Chose: a bad argument rejects the returned promise
    (Web IDL, for every operation that returns a promise), and a
    transport failure rejects with a `TypeError` whose message is the
    transport's. Rejected: today's synchronous throw and plain `Error`.
    A visible change; libraries test `error instanceof TypeError`.
15. **`Request` and `Response` members.** Chose, with the standard's
    behaviour: `Request`: `clone()`, `bodyUsed`, `signal`, `cache`,
    `redirect`, a `null` `body` without one, a `TypeError` for a body
    with `GET` or `HEAD`, for a forbidden or invalid method, for a URL
    that does not parse or carries credentials; `duplex` accepted and
    ignored. `Response`: `clone()`, `bodyUsed`, `redirected`, `type`
    (`"default"`, `"basic"` for a fetched one, `"error"`),
    `Response.error()`, `Response.redirect()`, a `RangeError` for a
    status outside 200 to 599, a `TypeError` for an invalid `statusText`
    and for a body with a null body status, a default `Content-Type`
    from the body. Left out, listed in `flux-types`: `mode`,
    `credentials`, `referrer`, `referrerPolicy`, `integrity`,
    `keepalive`, `destination`, `priority` (no origin, no document),
    `Response.type` values `"cors"`, `"opaque"`, `"opaqueredirect"`.
    `blob()` and `formData()` come with blob-formdata-file, later in the
    same lane.
16. **Redirect control is in this item: forge follows redirects itself.**
    Today reqwest follows them inside the client (its default policy),
    with no knob and no observable: a hidden policy, which CLAUDE.md's
    API rules do not allow, and `redirect` and `redirected` are Fetch
    members like the others here. The first draft filed a backlog item;
    GUARDRAILS section 3 does not allow a follow-up in the same area, and
    the overlap review folded it in. Chose: the fetch clients are built
    with `reqwest::redirect::Policy::none()`, and `forge::fetch` runs the
    standard's redirect steps, hop by hop, through the same send path as
    a first request: each hop takes the per-host slot of its own host
    and honours that host's 429 pause; the disk cache stays keyed by the
    request URL and stores the final response (as today). The rules, as
    the standard: statuses 301, 302, 303, 307, 308 with a `Location`;
    the location parsed against the current URL (`forge::url`), a scheme
    other than `http` and `https` is a network error; a POST on 301 or
    302 and any method but GET or HEAD on 303 become GET and drop the
    body and the body headers; a 307 or 308 with a body that cannot be
    sent again (a stream) is a network error; a hop to another origin
    drops the credential headers reqwest drops today (read its list from
    its source; no hop may send more than today); a named count
    `REDIRECT_MAX = 20`, the standard's, then a network error.
    `redirect: "follow"` is the default, `"error"` rejects on the first
    redirect, `"manual"` resolves with the 3xx response itself (status,
    `Location` readable), the shape of Deno and Node; that is the knob,
    also for an app that wants another count (it follows by hand).
    `Response.redirected` is true when at least one hop was followed,
    and `Response.url` is the final URL. Deviation, recorded in
    `fetch.d.ts`: no `"opaqueredirect"` response for `"manual"` (flux
    has no origin model). Rejected: `redirected = (response url !=
    request url)` (a guess; a 303 back to the same URL reads false); a
    per-client reqwest policy that records hops (it cannot tell two
    concurrent requests apart). The media source clients
    (`forge/src/source.rs`) are not `fetch` and keep reqwest's policy.
17. **`Request.signal` is a dependent signal, as the standard says.**
    Chose: every `Request` has its own signal, made by
    `abort::any_of(ctx, &[given])` (or `abort::new_signal(ctx)` when the
    init gives none), which event-target Part A adds with
    `AbortSignal.any`; `clone()` makes a dependent of the request's.
    Rejected: returning the init's signal itself (the first draft: a
    deviation the wave no longer needs, since the dependent-signal
    machinery lands before this item starts). This item calls those two
    functions and edits nothing in `abort.rs`.
18. **Timers.** Chose: extra arguments are bound to the callback once at
    registration, in one helper used by `setTimeout`, `setInterval` and
    `setImmediate`, so the wall-clock and the virtual-time paths do not
    change. Left out, listed: a string handler (it is `eval`), the 4 ms
    clamp of nested timers.
19. **`queueMicrotask`.** Chose: one JS wrapper built at init
    (`microtask.js`): per call it validates the callback (`TypeError`)
    and hands the engine's own `queueMicrotask` a JS closure with a
    `try`; the native reporter runs only on a throw. Rejected: a native
    function per call (today); the engine's `queueMicrotask` bare (a
    throw then ends a job drain as a "job error" and loses the
    callback's label).
20. **`TextDecoder` over `encoding_rs`, in forge.** Chose: a new module
    `forge::encoding` (a decoder by label, `fatal`, BOM handling,
    streaming, and the "UTF-8 decode" the body readers need), with
    `encoding_rs` as a direct dependency of forge, pinned `=0.8.44` (the
    current release; the lock has 0.8.35 today, pulled by rxing behind
    the `barcode` feature, and moves with the pin). Rejected: the
    dependency in flux (flux names only the crates its marshalling is
    written against); a table of our own for windows-1252 only (the standard
    lists many more, and the next library asks for the next one); a JS decoder. A new crate edge: see Open questions.
21. **Who does what in the wave.** The `WebSocket` url `ToString` of
    defect 8 moves to event-target (it owns `websocket.rs`), with the
    `string | URL` declaration in `websocket.d.ts`. This item touches
    neither `websocket.rs` nor `abort.rs`, and adds nothing to
    `js_error.rs` (event-target owns `dom_exception`; a network error
    here is a `TypeError` through the existing `JsTypeResult`). It
    starts after event-target Part A is merged onto `main` (the fetch
    lane rebases after its url-global commit), so `time.rs` is edited
    here on top of Part A's `set_timeout_unheld`, and an aborted fetch
    rejects with Part A's "AbortError" `DOMException`.
22. **Reading a whole body has a size cap.** Found by
    blob-formdata-file: no reader of a body that comes from outside
    (`text`, `json`, `bytes`, `arrayBuffer`, and that item's `blob` and
    `formData`) stops at any size; a peer that sends without end fills
    memory until the process dies (GUARDRAILS section 2, "Bound
    everything that comes from outside"). It is not in
    [bound-external-input](../backlog/bound-external-input.md) (read
    2026-12-20: its fetch finding is timeouts only), and it belongs
    here, where the one `Body` type is made. Chose: every reader takes
    `options?: { maxBytes?: number }`, a positive integer or `Infinity`
    (the vocabulary of `setHostLimit`), a `TypeError` for anything else;
    the named default is `forge::stream::BODY_READ_MAX_BYTES` = 64 MiB
    (the WebSocket message cap). A body with a declared `Content-Length`
    above the cap rejects before a byte is read; otherwise the drain
    stops at the cap and cancels the source. The rejection is a
    `TypeError` (the standard's type for a failed body read) that names
    the limit and its value. It holds on the client and in a `flux:http`
    handler (the same classes). Reading through `.body` has no cap: the
    app paces a stream itself. The argument is an extension of the
    standard methods, as `slot` and `client` are on `RequestInit`; a
    standard caller passes nothing and gets the default. One parser,
    `body::read_limits`, which blob-formdata-file extends with
    `maxParts` for `formData()`; that item has no byte constant of its
    own. Rejected: a per-fetch option (a server's `Request` has no
    fetch call); an app-wide setter (global state for a per-read
    bound); no default (the rule asks for one). A visible change: see
    Open questions.
23. **Unhandled rejections are events first.** event-target (decision
    16 there) makes the global an `EventTarget` and gives
    `event_target::dispatch_rejection` and `dispatch_rejection_handled`.
    Chose: the flush fires `unhandledrejection` (a cancelable
    `PromiseRejectionEvent` with `promise` and `reason`) per entry, in
    order, and reports to the log and the host's `on_uncaught` hook only
    the entries no listener cancelled; a promise that was reported and
    gets a handler later fires `rejectionhandled`. The reported promises
    are remembered weakly (a JS `WeakSet` the log keeps), as HTML's
    "outstanding rejected promises". Rejected: leaving the events out
    and listing them (the first draft, written when no global target
    was planned). With no event internals in the context, the flush
    reports directly.

## Work
24. **`Intl` is absent, and the docs say so** (the maintainer's
    decision, 2026-12-20: flux ships no ECMA-402 for now). ECMA-262
    allows an engine without it: `toLocaleString`,
    `toLocaleDateString`, `toLocaleTimeString`, `localeCompare`,
    `toLocaleLowerCase` and `toLocaleUpperCase` then use the host
    locale and leave their `locales` and `options` arguments unused,
    which is what the engine does today, so nothing changes in code.
    What was wrong is that nothing said so, and that a project's
    `lib: ["ESNext"]` declares `Intl`, so `sol check` accepts code that
    throws `ReferenceError` at run time. This item writes the absence
    down in the three places an app developer or an agent reads (Work,
    step 10), with the route an app takes: a polyfill that it bundles,
    loaded before the code that needs it. Rejected: a stub `Intl` that
    throws (a library's feature test is `typeof Intl`); a note in one
    place only.

## Work

Order: each step builds and tests alone. Placement: every JS surface
here is a web standard, so the marshalling is in
`flux/src/standards_plugins/`; the engine loop is `flux/src/engine.rs`;
the shared toolkit is `flux/src/plugins/`; byte and header conversion
that names no engine type is forge.

### 1. Per-engine JS sources

Nothing to build: `flux/src/plugins/js_source.rs` is the wave's base
commit (event-target, Work step 1), with `streams.rs` and
`test_plugins/mod.rs` already on it. Steps 3 and 4 call
`js_source::build` and keep what Rust calls later from `internals`.

### 2. Rejection log and flush (defects 1, 2)

- `flux/src/plugins/rejections.rs` (new; the tracker moves out of
  `mod.rs`):
  - `pub(crate) struct RejectionLog<'js>` in context userdata: entries
    `{ seq: u64, promise: Value<'js>, reason: Value<'js> }` in a map
    keyed by `value_identity(&promise)`; sound because the entry holds
    the promise.
  - `pub(crate) struct RejectionsPending(Arc<AtomicBool>)`: set by the
    tracker on an insert, read by the engine loop, cleared by the flush.
  - `pub(crate) fn install(runtime: &AsyncRuntime, pending:
    RejectionsPending)`: the tracker; it reaches the log through
    `ctx.userdata`.
  - `pub(crate) fn flush(ctx: &Ctx<'_>)`: takes the entries out first
    (formatting and listeners can run JS), sorts by `seq`, and for each
    calls `event_target::dispatch_rejection(ctx, &promise, &reason)`
    (decision 23); an entry no listener cancelled is formatted
    (`Uncaught (in promise) ...`) and reported through
    `logger::report_error`, which already calls the `on_uncaught` hook.
    Every flushed promise joins the weak set of reported promises; the
    tracker's "handled" operation on a member fires
    `dispatch_rejection_handled` and removes it.
- `flux/src/engine.rs`:
  - `async fn checkpoint(context: &AsyncContext)`: the job drain of
    `drain_job_queue` followed by `rejections::flush`; replaces the
    three `drain_job_queue` + `flush_rejections` pairs.
    `flush_rejections` and its `Logger`/hook parameters go.
  - `enum IdlePass { Drained(Result<(), JobError>), Checkpoint }` and
    `fn idle_pass(runtime: &AsyncRuntime, pending: &RejectionsPending)
    -> impl Future<Output = IdlePass>`: polls `runtime.idle()`; on
    `Pending` with the flag set it resolves `Checkpoint`. The select arm
    runs `checkpoint` on `Checkpoint` and keeps today's code on
    `Drained`. The flag is clear after a flush, so the arm does not
    spin.
  - `init_context` returns `RejectionsPending` in place of
    `RejectionLog`.
- `flux/src/logger.rs`: `format_thrown` prints a non-Error value through
  `inspect` (step 3), with the debug form as the fallback.

### 3. Printer and console (defect 5)

- `standards_plugins/inspect.js` (new): `(deps) => ({ inspect })`,
  `inspect(value, options?)` with `options.depth`, `options.maxItems`,
  `options.quoteStrings`; the four named defaults of decision 5.
  Covers: primitives (`-0`, `NaN`, `10n`, `Symbol(s)`), strings (quoted
  when nested), arrays with holes, typed arrays, `ArrayBuffer`,
  `DataView`, `Map`, `Set`, `WeakMap`, `WeakSet`, `Date`, `RegExp`,
  boxed primitives, functions and classes, errors (name, message,
  stack, `cause`, own properties), `Promise`, a null prototype, symbol
  keys, accessors, class instances, `[Circular *n]`.
  The custom method of decision 5 is read first for every object;
  `INSPECT_CUSTOM` is the one named constant for its key.
- `standards_plugins/inspect.rs` (new): `init_inspect(ctx)` builds it
  through `js_source::build` and stores its `internals` in userdata;
  `pub(crate) fn define(ctx: &Ctx<'_>, prototype: &Object<'_>, getters:
  &[&str]) -> rquickjs::Result<()>` installs the custom method on a
  native class (decision 5), called by each class's `init_*`;
  `pub(crate) fn inspect_value(ctx: &Ctx<'_>, value: &Value<'_>) ->
  Option<String>`; `pub(crate) fn function<'js>(ctx: &Ctx<'js>) ->
  rquickjs::Result<Function<'js>>`.
- `standards_plugins/console.js` (new): `(inspect, emit, now) =>
  console`. Methods: `log`, `info`, `debug`, `warn`, `error`, `trace`,
  `assert`, `dir`, `dirxml`, `table`, `group`, `groupCollapsed`,
  `groupEnd`, `count`, `countReset`, `time`, `timeLog`, `timeEnd`,
  `clear`. The standard's `Formatter` for the first argument; the group
  indent is a named constant.
- `standards_plugins/console.rs`: `init_console` builds the object with
  the native `emit(level: String, text: String)`; `format_value` and
  `format_error` go. The `.unwrap()`s there become `.expect(..)`.
- `plugins/mod.rs`: `init_inspect` runs before `init_console`.
- `test_plugins/test.js`: the builder becomes `(inspect) => { ... }`;
  `tagOf` stays for `equals`; `format`, `formatItems` and the two
  `FORMAT_*` constants go, replaced by one local `format = (value) =>
  inspect(value, { depth: 6, maxItems: 50, quoteStrings: true })` (the
  two numbers as the named constants they are today).
  `test_plugins/mod.rs` passes `inspect::function(ctx)`.
- Failure messages of `expect` change text where the printers differ
  (`Map(1) {..}`, an error's form); `flux/src/tests/test_module.rs` and
  `packages/cli` reporter tests that match the old text are updated.

### 4. Timers and microtasks (defects 6, 7)

- `standards_plugins/time.rs` (after event-target Part A, which adds
  `set_timeout_unheld` there; decision 21):
  - `fn with_arguments<'js>(cb: Function<'js>, args: Rest<Value<'js>>)
    -> rquickjs::Result<Function<'js>>`: `cb` itself with no arguments,
    else `cb.bind(undefined, ...args)`. `setTimeout`, `setInterval`,
    `setImmediate` take `Rest<Value>` and call it.
  - `standards_plugins/microtask.js` (new): `(native, report) =>
    queueMicrotask`. `init_timers` builds it with the engine's
    `queueMicrotask` and a native `report(error)` that calls
    `report_uncaught`; `NativeQueueMicrotask` and `schedule_microtask`
    go. The `.unwrap()`s of `init_timers` become `.expect(..)`.

### 5. Header bytes in forge (decision 9)

- `forge/src/http/` (the module that owns header conversion; today the
  filter sits in `forge/src/fetch.rs`): `pub fn header_value_text(value:
  &HeaderValue) -> String` (isomorphic decode) and `pub fn
  header_value_bytes(text: &str) -> Result<HeaderValue, String>`
  (isomorphic encode; an error names a code point above U+00FF), used
  by the client (`fetch.rs`), the server's request and reply paths and
  the websocket handshake headers. No site keeps `to_str().ok()`.

### 6. `Headers` (defect 3)

- `standards_plugins/headers.rs`:
  - `header_pairs_from_init`: `Headers`, then a sequence (any iterable
    of two-item sequences, read through `Symbol.iterator`, a pair of
    another length is a `TypeError`), then a record; values through
    `ToString`; every pair validated and normalized by one `fn
    checked_pair(name, value) -> Result<(String, String), String>`,
    which `append` and `set` also use.
  - `fn sorted_combined(&self) -> Vec<(String, String)>`: the
    standard's "sort and combine" (`set-cookie` entries stay separate,
    in order).
  - Methods: `entries`, `keys`, `values`, `[Symbol.iterator]` (an
    iterator object over a snapshot index, as the standard's iterable
    declaration behaves), `getSetCookie`; `forEach` iterates
    `sorted_combined`.

### 7. Bodies (decisions 10 to 12)

- `forge::encoding::utf8_decode` (step 9) is needed here: build step 9's
  forge module before this step.
- `standards_plugins/body.rs`:
  - `pub(crate) struct Extracted<'js> { pub body: Body<'js>, pub
    content_type: Option<String> }` (owned from the start: a `FormData`
    boundary needs it) and `pub(crate) fn extract_body<'js>(ctx:
    &Ctx<'js>, value: &Value<'js>, api: &'static str) ->
    rquickjs::Result<Extracted<'js>>`, with the arms of decision 10; the
    last arm is `ToString` (decision 11).
  - `pub(crate) struct ReadLimits { pub max_bytes: Option<u64> }` and
    `pub(crate) fn read_limits(ctx, options: Option<&Object>, api:
    &'static str) -> rquickjs::Result<ReadLimits>` (decision 22; `None`
    is `Infinity`). `forge/src/stream.rs`: `pub const
    BODY_READ_MAX_BYTES: u64`, with its comment.
  - `pub(crate) struct Body<'js>` with `null()`, `bytes(..)`,
    `incoming(ByteStream)`, `fn used(&self, ctx) -> bool`, `fn
    stream(&self, ctx) -> rquickjs::Result<Option<Object<'js>>>`, `fn
    read_all(&self, ctx, limits: &ReadLimits) ->
    rquickjs::Result<BodyRead<'js>>` (`drain_stream` and
    `drain_async_iterable` take the cap and cancel the source at it; an
    incoming body carries its declared length for the early check), `fn
    tee(&self, ctx) -> rquickjs::Result<Body<'js>>`, `fn
    into_request_body(self, ctx) -> rquickjs::Result<Option<
    RequestBody>>` (what `fetch` sends), and its `Trace`.
  - `pub(crate) fn chunk_bytes(value, api)`: a stream chunk (a string
    or a `BufferSource`), the one use left of `extract_body_value`
    (`drive_async_iterable`, `writable_to`).
  - `collect_text` decodes with `forge::encoding::utf8_decode` (BOM
    removed, U+FFFD for an invalid sequence); `attach_body`'s `text`
    and `json` the same.
- `standards_plugins/streams.js`: a disturbed flag on `ReadableStream`
  (set by the first read or cancel), and `isDisturbed(stream)` in the
  builder's result; `streams.rs` keeps it in userdata behind
  `pub(crate) fn is_disturbed(ctx, stream) -> bool`.

### 8. `Request`, `Response`, `fetch` (defects 4, 8)

- `standards_plugins/request.rs`:
  - `pub fn from_input(ctx: Ctx<'js>, input: Value<'js>, init:
    Option<Object<'js>>) -> rquickjs::Result<Request<'js>>`: the
    standard's constructor steps; the constructor is this function.
    The URL goes through the parser url-global adds (below).
  - `fn normalize_method(method: &str) -> Result<String, String>`.
  - Fields: `body: Body<'js>`, `signal: Class<'js, AbortSignal<'js>>`
    (decision 17), `cache: Option<CacheMode>`, `redirect:
    RedirectMode`. Getters and methods of decision 15; `text`, `json`,
    `bytes` and `arrayBuffer` take the options of decision 22, on
    `Response` too.
- `standards_plugins/response.rs`: `parse_init` validates (`status`
  through a number conversion that throws, then the range);
  `error()`, `redirect(url, status)`, `clone()`, `bodyUsed`, `type`,
  `redirected`; `response_from_parts` sets `"basic"`, `redirected` and a
  null body for a null body status.
- `forge/src/fetch.rs` (decision 16): `pub enum RedirectMode { Follow,
  Error, Manual }` as a field of the request the send path takes;
  `ResponseData.redirected: bool`; `const REDIRECT_MAX: u32`; both
  client builders get `redirect(Policy::none())`; the hop loop sits
  where `do_fetch` and `do_fetch_cached` meet, so the slot, the 429
  pause and the retry of each hop are the first request's code;
  `RequestBody::try_clone(&self) -> Option<RequestBody>` (bytes yes, a
  stream no) decides whether a 307 or 308 can resend. Unit tests beside
  it for the method and header rules.
- `standards_plugins/fetch.rs`:
  - `pub struct FetchParts { pub url: String, pub method: String, pub
    headers: Vec<(String, String)>, pub body: Option<RequestBody>,
    pub cache: Option<CacheMode>, pub redirect: RedirectMode }` and `pub fn fetch_parts<'js>(ctx:
    &Ctx<'js>, input: Value<'js>, init: Option<&Object<'js>>) ->
    rquickjs::Result<(FetchParts, Option<Class<'js, AbortSignal<'js>
    >>)>`: builds the `Request` and takes it apart. `init_fetch` and
    `lattice/src/go/proxy.rs` both call it; `request_body_from_value`
    and the `header_pairs_from_init` export for lattice go from
    `flux/src/lib.rs` if nothing else uses them.
  - Every path settles a promise: an argument error becomes a
    rejection, a transport error a `TypeError` (`JsTypeResult`, and
    `settle_fetch` builds a `TypeError`).
- Needs from url-global (it lands first in the lane), by the names that
  plan gives: `forge::url::parse(input, None)` for the absolute URL of a
  `Request`, of `Response.redirect` and of a redirect's `Location`, and
  the `paramsText` internal of `url.js`, over which this item adds
  `standards_plugins::url::search_params_text(ctx, &value)` for the
  `URLSearchParams` arm.
- Needs from event-target Part A (merged before this item starts):
  `abort::new_signal(ctx)`, `abort::any_of(ctx, &[signal])`, and on
  `AbortSignal` what exists today (`subscribe()`, `reason(ctx)`,
  `aborted()`); `event_target::dispatch_rejection` and
  `dispatch_rejection_handled` (step 2).

### 9. `TextDecoder` (defect 9)

- `forge/Cargo.toml`: `encoding_rs = "=0.8.44"`, not optional;
  `.github/TOOLCHAIN.md` only if it lists crate pins.
- `forge/src/encoding.rs` (new):
  - `pub struct Decoder`; `pub fn Decoder::for_label(label: &str,
    fatal: bool, ignore_bom: bool) -> Option<Decoder>` (`None` for an
    unknown label and for the `replacement` encoding, as the standard's
    constructor); `pub fn name(&self) -> &'static str` (lower case);
    `pub fn decode(&mut self, bytes: &[u8], stream: bool) ->
    Result<String, Malformed>` (a non-stream call flushes and resets).
  - `pub fn utf8_decode(bytes: &[u8]) -> String` for the body readers.
- `standards_plugins/text.rs`: `TextDecoder` holds a
  `RefCell<forge::encoding::Decoder>`; `DecoderState` and `decode_utf8`
  go; `label` and the options are read with errors that throw
  (`RangeError` for the label, `TypeError` for a fatal decode);
  `input_bytes` takes every `BufferSource` (any view, a `DataView`),
  through `marshal::CopyBytes`. `TextEncoder` gains `encodeInto(source,
  destination)` (the standard's other method; in place, through
  `marshal::bytes_of`'s mutable sibling).
- Measure: the size of the release `flux` binary before and after
  (`make -C flux flux`), recorded in Findings.

### 10. Declarations and docs

- `packages/flux-types/standards/fetch.d.ts`: `HeadersInit` (sequence,
  record), `BodyInit` (with `BufferSource`, `URLSearchParams`; strict,
  decision 11), the new members, `redirect` and `redirected`, the
  `{ maxBytes }` option of the readers, `RequestInfo = string | URL |
  Request`, `declare function fetch(input: RequestInfo, init?:
  RequestInit)`, and the header comment rewritten as the list of what is
  left out (decision 15), the one deviation (`"manual"`, decision 16)
  and the extensions (an async iterable body, `maxBytes`, `slot`,
  `client`). The comment keeps "no Blob, FormData" until
  blob-formdata-file removes it.
- `console.d.ts` (the method set, and the custom inspect key of decision
  5 as a declared symbol method an app class may define), `text.d.ts`
  (every label, `encodeInto`), `time.d.ts` (`...args`, the "differ in
  one way" sentence goes; string handlers and the nested clamp listed as
  left out), `streams.d.ts` unchanged. `events.d.ts` is event-target's;
  this item adds nothing to it (the rejection events are declared there
  with the global's).
- `packages/flux-types/README.md`: the sentences on fetch and console
  that state an old behaviour.
- **`Intl` (decision 24).** `packages/flux-types/README.md`: a
  paragraph that `Intl` is not provided, that the `toLocale*` methods
  and `localeCompare` ignore their locale and options arguments (as
  ECMA-262 allows without ECMA-402), that TypeScript's own library
  still declares `Intl`, and the polyfill route.
  `packages/cli/src/init/scaffold/AGENTS.md`: the same as one trap
  line. `docs/runtime/index.md`: this item owns the final text of the
  "Some APIs are not there, on purpose" paragraph. url-global has taken
  `URL` out before it. Here it becomes: the APIs not there are `Intl`,
  `Blob` and `FormData`; `crypto` leaves the list (it exists:
  `standards/crypto.d.ts`, and `typeof crypto` is `"object"` on the flux
  binary); two sentences on `Intl` follow (flux has no locale data; an
  app that needs `Intl` bundles a polyfill and loads it first; the
  `toLocale*` methods do not use their locale arguments).
  blob-formdata-file then only strikes `Blob` and `FormData` from the
  list, which leaves the paragraph about `Intl` alone.
- `docs/runtime/index.md`: no global is added or removed. Add, in
  Simplified Technical English: the body read cap and its option, and
  the `redirect` option, in the part on `fetch`; correct any sentence
  there that states an old behaviour.
- `packages/cli/src/init/scaffold/AGENTS.md` and
  `packages/cli/agents/*.md`: every sentence that states an old
  behaviour (console prints JSON, timers drop arguments, UTF-8 only) is
  corrected; found with a search, not from memory.
- No backlog item is filed (decision 16).

## Tests

Module tests run by `bun run sol test --only flux`; Rust tests one
binary at a time. Never `make test` or `cargo test --workspace`.

- `flux/tests/promises.rs` (what only Rust sees, on the real tokio path):
  - `rejection_is_reported_while_an_interval_stands`: a 5 ms interval
    logs ticks, a timer rejects at 10 ms, the script clears the
    interval at 100 ms; the error line sits between ticks, before the
    last one.
  - `rejection_is_reported_while_a_server_stands` (feature `http`).
  - `rejections_are_reported_in_order`: three in one turn.
  - `a_rejection_handled_in_the_same_checkpoint_is_not_reported`, from
    inside a timer callback.
  - `a_collected_promise_is_still_reported`: reject, drop, allocate
    many promises that reject and are handled, in one turn.
  - `on_uncaught_sees_it_before_the_engine_ends`: the hook's time
    against a standing timer.
  - `a_cancelled_unhandledrejection_is_not_reported` and
    `an_uncancelled_one_is`: the hook and the log, with a listener that
    calls `preventDefault()` and one that does not.
- `flux/tests/promises.test.ts`: the `unhandledrejection` event carries
  `promise` and `reason`, in rejection order; `onunhandledrejection`;
  `rejectionhandled` fires for a handler attached after the report and
  not for one attached before it.
- `flux/tests/console.rs`: one case per row of a table of (source,
  expected line): `Map`, `Set`, cycle, `NaN`, `-0`, `10n`, symbol,
  function, class instance, getter not called, depth cap, item cap,
  nested error, each substitution, `%%`, surplus arguments, `group`
  indent, `count`, `assert` (true is silent), `table`, `time` (the
  label only), levels of `info`, `debug`, `trace`; a throwing proxy
  does not throw; a class with the custom inspect method prints what
  it returns, a method that throws falls back; `Headers`, a `Response`,
  a `URL`, an `Event`, an aborted `AbortSignal` and a `DOMException`
  each print their fields, not `{}`.
- `flux/tests/web_api.test.ts`: `Headers` (sequence init, a pair of
  three items throws, iteration order and combining, `set-cookie` and
  `getSetCookie`, number value, invalid name and value, whitespace
  trimmed); `Response` (status 199, 600, `"abc"`, 204 with a body,
  `error()`, `redirect()` and its bad status, `clone()` reads twice,
  `clone()` after a read throws, `bodyUsed` for bytes and for a stream
  read through `.body`, `null` body, default `Content-Type`, invalid
  UTF-8 in `text()`); `Request` (method normalization, `patch` kept,
  `TRACE` throws, a body with `GET`, `URL` object input, `Request`
  input with an init override, `signal` with and without one, a
  relative URL throws); body types (`ArrayBuffer`, `DataView`,
  `Uint16Array`, `URLSearchParams` with its default `Content-Type` and a
  given one kept, a plain object is `"[object Object]"`, a number is
  stringified); `Request.signal` is not the given signal, aborts with
  it, and a clone's signal follows the request's.
- `flux/tests/http-client.test.ts` (against a `flux:http` server):
  `fetch(new URL(..))`, `fetch(request)`, `fetch(request, init)`, a bad
  argument rejects and does not throw, a refused connection is a
  `TypeError`, a Latin-1 header value arrives both ways, a 204 has a
  null body, `response.clone()` of a streamed body; redirects: a 302
  chain is followed and `redirected` is true with the final `url`, a
  303 after a POST arrives as a GET without a body, a 307 resends a
  bytes body and rejects for a stream body, `redirect: "error"`
  rejects, `"manual"` resolves with the 302 and its `Location`, a loop
  rejects after `REDIRECT_MAX`, an `Authorization` header does not
  reach another origin; the read cap: a body over `maxBytes` rejects
  with a `TypeError` that names the limit (with a `Content-Length` and
  chunked), `Infinity` reads it, a bad option value is a `TypeError`,
  the default is asserted against a body one byte over it produced by a
  streaming handler, and the same cap holds for `req.text()` in a
  handler.
- `flux/tests/time.test.ts`: arguments of `setTimeout`, `setInterval`,
  `setImmediate`; `queueMicrotask` with a non-function throws.
  `flux/tests/time.rs`: a throw in a `queueMicrotask` callback is
  reported with its label and the next microtask still runs. `flux/src/
  tests/time.rs`: the arguments under virtual time.
- `flux/tests/text.test.ts` (new; the `TextEncoder`/`TextDecoder` cases
  of `web_api.test.ts` move here): `latin1` is windows-1252 (byte 0x80
  is the euro sign), `utf-16le` with and without a BOM, `shift_jis`,
  `gbk`, label case and whitespace, `replacement` and an unknown label
  throw a `RangeError`, `fatal`, `ignoreBOM`, a multi-byte sequence
  split across `stream` calls for `utf-8` and `shift_jis`, a
  `DataView` input, `encodeInto` with a short destination,
  `TextDecoderStream("utf-16le")`.
- `forge`: unit tests in `encoding.rs` and for the two header functions.
- `flux/src/tests/test_module.rs`: the failure message of a `Map`
  mismatch (the printer `flux:test` now shares).
- Run for the item: `cargo test -p forge --lib`, `cargo test -p flux
  --lib --features gui`, `cargo test -p flux --lib --features test`,
  `cargo test -p flux --test promises`, `--test console`, `--test
  time`, `bun run sol test --only flux`, `bun run sol check`, `cargo
  clippy -p flux -p forge -p lattice`, `bun scripts/audit.ts`.

## Done looks like

- A rejection is reported at the first point the job queue is dry after
  it, whatever else is running, in program order. The log keys on the
  promise itself, held until the flush. A test with a standing interval
  asserts the order.
- `Headers`, `Request` and `Response` behave as the Fetch standard for
  everything they expose: iteration and order, the sequence init, name
  and value validation, status validation with a `RangeError`, method
  normalization for the known methods, `fetch(request)`, `clone()`,
  `bodyUsed`, a `null` body, `Response.error` and `Response.redirect`.
  One function extracts a body, for the whole `BodyInit` union this item
  has classes for. `fetch` rejects and never throws, with a `TypeError`
  for a network error. `Request.signal` is a dependent signal, and a
  body value outside `BodyInit` is stringified. Redirects are followed
  by forge under `redirect`, and `redirected` reports it. What stays
  out, and the one deviation (`"manual"`), are listed in
  `packages/flux-types`.
- Every whole-body reader stops at `maxBytes` (default 64 MiB, an option
  per call) with an error that names the limit.
- An unhandled rejection fires `unhandledrejection` on the global first;
  `rejectionhandled` exists.
- The absence of `Intl` and what the `toLocale*` methods do without it
  are stated in `packages/flux-types/README.md`, the scaffold AGENTS
  file and `docs/runtime/index.md`.
- A header value that is not ASCII crosses the wire as Latin-1 bytes in
  both directions; none is dropped.
- `console` formats like a browser's: `Map`, `Set`, `Date`, `RegExp`,
  `Symbol`, `BigInt`, `-0`, `NaN`, functions, `[Circular]`, a depth cap,
  and the `%s %d %i %f %o %O %c` substitutions; the Console
  standard's whole method set exists. The formatter in `test.js` moves to
  a shared JS source and both use it.
- Timers forward extra arguments; `queueMicrotask` uses one cached
  trampoline.
- `fetch(input)` stringifies a non-`Request` input as the standard does,
  and its declaration takes `string | URL | Request`. (`new
  WebSocket(url)` is event-target's, decision 21.)
- Every class with hidden state that this item owns prints its fields
  on the console (decision 5).
- `TextDecoder` decodes every encoding the Encoding Standard lists, with
  its labels, `fatal` and `ignoreBOM`, for every `BufferSource`
  (`TextEncoder` stays UTF-8, as the standard says, and has
  `encodeInto`).
- Tests cover each point.

## Open questions

1. **A new crate edge: forge to `encoding_rs`** (GUARDRAILS 6). Where:
   `forge/Cargo.toml`, used by the new `forge/src/encoding.rs`; scenario:
   `new TextDecoder("latin1")` at a library's module load. The crate is
   in the lock today only behind forge's `barcode` feature (through
   rxing), so headless flux gains it. Under the dependency rule: it is
   the Encoding standard's reference implementation in Rust, shipped in
   Firefox, maintained (0.8.44, 2026-10-30), one of the most downloaded
   crates; its 0.x number is its stable line, not a pre-release. Cost:
   the legacy tables add to every binary; the number comes from step 9's
   measurement. Recommendation: approve, pinned `=0.8.44`, not behind a
   feature (a standard global that exists in one build and throws in
   another is the fault this item removes).
2. **Visible behaviour changes** (GUARDRAILS 6), all toward the
   standard: decisions 8 (`forEach` order, values stringified), 11 (a
   number or an object body is stringified where it threw), 14 (`fetch`
   rejects where it threw; a network error is a `TypeError`), 15 (`body`
   is `null` without a body; a body with `GET` throws; `patch` is no
   longer uppercased), 17 (`request.signal` is no longer the given
   object), 23 (a rejection whose `unhandledrejection` event is
   cancelled does not reach the host) and the changed text of console
   output and of `expect` failure messages. Recommendation: approve
   them as one; each is the standard's behaviour under a standard name,
   and there is no compatibility promise before the API freeze.
3. **A default cap on whole-body reads** (decision 22). Where:
   `body.rs`, every reader of `Request` and `Response`. Scenario: an app
   downloads a 200 MiB file with `await response.bytes()`; today that
   works (and a hostile peer can fill memory the same way); after this
   change it rejects at 64 MiB unless the call says `{ maxBytes:
   Infinity }` or a larger number, or the app streams `.body`. The
   option name and the default are public surface. Recommendation:
   approve `maxBytes` with the 64 MiB default; the rule asks for a named
   default with a knob, and 64 MiB is the cap the socket already has.
4. **Redirects move from reqwest into forge** (decision 16). Where:
   `forge/src/fetch.rs`. Scenario: `fetch(url, { redirect: "manual" })`
   and `response.redirected` do not exist today, and reqwest follows up
   to 10 hops unseen. After the change the count is the standard's 20,
   and `"manual"` gives the 3xx response itself (not the browsers'
   opaque one). Recommendation: approve; it replaces a hidden policy
   with the standard's knob and observable, and no new dependency.

## Findings

- Landed in the wave of
  [wave-flux-web-standards](../plans/wave-flux-web-standards.md), with
  its consolidation, the crate-boundary pass and the Windows fixes; the
  wave file holds the findings that span items.
