---
title: Add Event, EventTarget and CustomEvent, and addEventListener where flux has handler properties
description: flux has no Event, EventTarget or CustomEvent, and its event sources (WebSocket, AbortSignal) have handler properties only, so a library written against the standard that subscribes with addEventListener fails; add the three classes and make every standard event source an EventTarget, with the handler properties kept as the standard defines them.
created: 2026-12-19
completed: 2026-12-21
---

# Add Event, EventTarget and CustomEvent, and addEventListener where flux has handler properties

## Symptom

Probed on the flux binary (2026-12-19): `Event`, `EventTarget` and
`CustomEvent` are `undefined`, and `new AbortController().signal
.addEventListener` is `undefined`. `WebSocket` and `AbortSignal` have
handler properties only (`onmessage`, `onabort`) and deliver plain-object
events (`standards_plugins/websocket.rs:33`, `standards_plugins/abort.rs:4`).
Socket and abort helpers in common libraries subscribe with
`addEventListener`, often with several listeners or `{ once: true }`. One
handler property per event cannot express that. The capability-states plan
also met this: it has a sticky event to publish and no `EventTarget` to
publish it on (`okf/plans/capability-states.md`).

## Prior art

- **DOM Standard** (dom.spec.whatwg.org): `EventTarget`, `Event`,
  `CustomEvent`, `AbortController`, `AbortSignal` (`abort`, `timeout`,
  `any`, the "signal abort" steps, abort algorithms, source and dependent
  signals). The dispatch steps for a target with no parent: the path is the
  target alone, `eventPhase` is `AT_TARGET`, the capture listeners run
  first, then the others; the listener list is cloned per pass, and a
  listener removed during dispatch does not run.
- **HTML Standard**: event handler IDL attributes (`on*`), `MessageEvent`,
  `ErrorEvent`. An event handler is one listener in the target's list. Its
  position is the moment the attribute first became non-null: assigning
  another function keeps the position; assigning `null` removes the
  listener, and a later assignment appends a new one at the end. A handler
  that returns `false` cancels the event. A value that is no object reads
  back as `null`.
- **WebSockets Standard** (websockets.spec.whatwg.org): the constructor
  (URL parse, `http`/`https` mapped to `ws`/`wss`, a fragment or another
  scheme is a "SyntaxError" `DOMException`), `binaryType`,
  `bufferedAmount`, `extensions`, the exceptions of `send` and `close`,
  `CloseEvent`.
- **Deno** `ext/web/02_event.js` and `03_abort_signal.js`, **Node**
  `lib/internal/event_target.js` and `lib/internal/abort_controller.js`:
  both write these classes in JS over the engine, with state in private
  slots, and report a listener's throw to the uncaught path without
  stopping the dispatch. **Bun** takes WebKit's native classes. The shared
  shape is the standard's; flux takes it in JS, as Deno and Node do.
- For the socket's `error` event the three runtimes fire an `ErrorEvent`
  with a `message` (the standard fires a bare `Event`); for
  `AbortSignal.timeout` Node's timer never keeps the process alive.
- Server sockets: Bun's `serve({ websocket: { open, message, close } })`
  and uWebSockets, one handler set per server. `flux:http` has this shape
  today.

## Decisions

1. **The classes are JS, evaluated once per engine.** Chose
   `standards_plugins/event_target.js` (`Event`, `EventTarget`,
   `CustomEvent`, `MessageEvent`, `CloseEvent`, `ErrorEvent`), with state
   in a module `WeakMap` as `streams.js` holds it. Rejected: rquickjs
   classes (listener lists are JS values a Rust class must trace, and
   subclassing with `extends EventTarget` must work for app code).
2. **One mechanism for per-engine JS sources:**
   `flux/src/plugins/js_source.rs`. This decision is the one spec of it
   for the wave; the other plans refer here. It lands as the wave's base
   commit (Work, step 1), before the lanes branch, because `url.js` and
   this lane's sources both start on it.
   - A source is one file, `<name>.js` beside the Rust file that owns it,
     holding one expression: a factory `(deps) => ({ ...exports })`.
     `deps` is one object of named natives and of other sources' exports.
   - `js_source::build(ctx, &JsSource { name, source }, deps) -> Object`
     evaluates the source under the file name `flux:<name>` (what a stack
     frame cites) and calls the factory. It returns an error, it does not
     panic: a module (`flux:test`) throws it, context setup `expect`s it.
   - `js_source::install_globals(ctx, &exports, names)` sets the globals.
   - What Rust calls later (a brand check, a constructor for a native
     value, a dispatch) the factory returns under the one key `internals`,
     and the plugin keeps it in context userdata as its own type (a
     `Persistent` in userdata, the pattern of flux/CLAUDE.md, never inside
     a class). This is the "hooks object" of blob-formdata-file, the
     `paramsText` of url-global, the `isDisturbed` of `streams.js` and
     the `inspect` function of flux-standards-fidelity: one shape.
   - A source reaches another source's internals only through `deps`,
     never through a global an app can replace.
   The users in this wave: `streams.js` and `test.js` (moved in the base
   commit), `url.js`, `inspect.js`, `console.js`, `microtask.js`,
   `blob.js`, `event_target.js`, `abort.js`, `websocket.js`.
   Rejected: each plugin keeps its own `eval_with_options` copy; a
   `build` that returns the factory for the caller to call (the second
   draft in flux-standards-fidelity: every caller would repeat the call
   and the global loop); a bundling step for flux sources (the test
   harness plan decided against one); a registry of sources (nothing
   lists them).
3. **`AbortSignal` stays a native instance; its behaviour moves to JS.**
   The instance is still the rquickjs class (so `fetch.rs`, `isolate.rs`
   and `video.rs` keep taking `Class<AbortSignal>` and `on_abort` /
   `subscribe`), its prototype chains to `EventTarget.prototype`, and
   `abort.js` holds `AbortController`, the statics, `onabort` and the
   signal-abort steps over three native functions. Rejected: a full JS
   class over a native core (every Rust consumer would need a JS call to
   find the core); all of it in Rust (`any` needs weak references to JS
   objects and event dispatch on each dependent).
4. **`WebSocket` becomes a JS class over a native connection handle**
   (`websocket.js`, `class WebSocket extends EventTarget`). The native
   side takes one `deliver` function and calls it per event; JS builds the
   event and calls `dispatchEvent`. Rejected: the native class with a
   chained prototype (its constructor returns before the instance exists,
   so the connection task has no target to dispatch on; no Rust code takes
   a `WebSocket` as an argument, so nothing needs the native instance).
5. **The `on*` properties are the HTML event handler attributes**, defined
   once by `defineEventHandlers(prototype, names)` in `event_target.js`:
   one listener slot per name, ordered by first assignment as in Prior
   art, `return false` cancels. Rejected: calling the handler after (or
   before) the listeners, which is what a separate path gives.
6. **Dispatch as the DOM standard for a parentless target.** `capture` is
   part of a listener's identity and capture listeners run first; `once`,
   `passive` and `signal` work; `handleEvent` objects work; a duplicate
   add is ignored; `dispatchEvent` throws an "InvalidStateError"
   `DOMException` on an event that is being dispatched; a listener's throw
   goes to `report_uncaught` and the dispatch continues. Left out, and
   listed in `events.d.ts`: the legacy members (`srcElement`,
   `returnValue`, `cancelBubble`, `initEvent`, `initCustomEvent`,
   `window.event`); `isTrusted` is a prototype getter, not an unforgeable
   own property. `composedPath()` is in: `[target]` during dispatch, `[]`
   outside.
7. **`DOMException` everywhere the standards name one.** The engine has
   the class (probed 2026-12-20: `new DOMException("m", "AbortError")`
   has `name`, the legacy `code` 20, and is an `Error`).
   `js_error::named_error` becomes `js_error::dom_exception` and builds a
   real `DOMException`, so its 15 call sites (share, clipboard, dialog,
   link, wake, notify, camera, microphone) change with it; `.name` stays,
   `instanceof DOMException` becomes true. The default abort reason is an
   "AbortError" `DOMException`, a timeout's is a "TimeoutError". Rejected:
   keeping `Error` objects with a `name`.
   Why the name, where flux has no DOM: `DOMException` is Web IDL's error
   type, not a part of the document model. Every standard flux follows
   names it for its failures (`AbortError`, `TimeoutError`,
   `InvalidStateError`, `NotReadableError`, `SyntaxError` of the socket);
   Node, Deno and Bun expose the same global with no DOM either; and
   libraries test `error instanceof DOMException` and `error.name`. A
   name of our own would break those tests for no gain.
   This item is the one owner of the helper and of `js_error.rs` in the
   wave: `dom_exception` lands in Part A, which merges before
   flux-standards-fidelity starts (Work, "Order"). The fetch lane only
   calls it: blob-formdata-file for "NotReadableError", and nothing else
   in that lane edits `js_error.rs` (a network error is a plain
   `TypeError`, through the existing `JsTypeResult`).
8. **`AbortSignal.timeout(ms)` runs on the timer queue of `setTimeout`**
   (the virtual timeline where a host installed one), and takes no hold on
   the engine: the work a timeout bounds holds the engine, the timeout
   does not. Rejected: a wall-clock sleep of its own (the standard counts
   active time, as timers do); holding the engine while a listener is
   attached (Deno; it needs the hold to follow `any` chains, and no app
   need was found for it). The declaration states the rule.
9. **`AbortSignal.any` as the standard**: sources and dependents are held
   weakly; a dependent with an `abort` listener or a native consumer is
   kept alive by its sources until they are collected or it aborts.
   `event_target.js` gives an internal listener-count hook for this.
10. **The socket's `error` event is an `ErrorEvent`** with `message` and
    `error` (an `Error`). A deviation from the standard's bare `Event`,
    shared by Deno, Node and Bun; it keeps the reason of a failed connect
    readable. `MessageEvent` carries `data`, `origin` (the socket URL's
    origin), `lastEventId` `""`, `source` `null`, `ports` `[]`.
11. **The socket throws what the standard throws**: the constructor
    applies `ToString` to `url` (takes
    [flux-standards-fidelity](flux-standards-fidelity.md) finding 8),
    parses it with `forge::url`, maps `http`/`https`, and throws a
    "SyntaxError" `DOMException` for a bad URL, a fragment or a bad
    subprotocol (a JS `SyntaxError` today); `send` while CONNECTING throws
    "InvalidStateError"; `close` throws "InvalidAccessError" for the code
    and "SyntaxError" for the reason. `url` reads back serialized.
    `bufferedAmount` and `extensions` (`""`) exist. `send` takes any
    `ArrayBuffer` or view. The options object as second argument stays (a
    flux extension, documented).
12. **`binaryType`, default `"blob"`** (open question 1). Binary frames
    arrive as a `Blob`, or as an `ArrayBuffer` after `binaryType =
    "arraybuffer"`; never as a `Uint8Array`. `send(blob)` works, in order
    with the sends after it: this item owns it (Part B), since it owns
    `websocket.rs`; blob-formdata-file gives `blob_of` and `new_blob` and
    does not list the socket as left out.
13. **Standard names that become `EventTarget`s now:** `WebSocket` and
    `AbortSignal`. Checked and not changed: `navigator` (the standard
    fires `languagechange` on the window, flux has no such event),
    `navigator.clipboard` (flux has no clipboard events, as
    `clipboard.d.ts` says), `performance` (an engine intrinsic with no
    events here), the streams (not event targets in the standard). No
    `MessageChannel`, `BroadcastChannel`, `Worker` or `PermissionStatus`
    exists.
14. **`flux:*` and `sol:*` keep their shapes.** `ServerWebSocket`
    (`flux:http`) is Bun's per-server handler set, is not named
    `WebSocket` and takes `data`, topics and backpressure the standard
    class has no place for. `sol:events`, `flux:process` and `flux:tty`
    keep `on(event, cb)` returning the unsubscribe function: one shape
    over the event bus, the return value is what `onCleanup` takes, and
    sticky replay has no `EventTarget` equivalent. `flux:isolate` is
    calls, not messages. core has handler props and no registry.
    [capability-states](capability-states.md) needs nothing from this
    item: it landed `Flux.permission` and the sticky `permission` event
    and dropped the status object.
15. **core stops working around the single handler.**
    `packages/core/src/input-map.ts` chains `signal.onabort` by hand; it
    moves to `addEventListener("abort", ..., { once: true })`.
16. **The global object is an `EventTarget`, and an uncaught error is an
    event first** (open question 2; decided in the overlap review: it is
    the same area as this item and as the rejection rework of
    flux-standards-fidelity, so GUARDRAILS section 3 folds it in and no
    backlog item is filed). As HTML: `globalThis` has `addEventListener`,
    `removeEventListener` and `dispatchEvent`; an uncaught error (a
    listener's throw, a timer callback's, every `report_uncaught` site)
    fires a cancelable `ErrorEvent` named `error` on it, and
    `reportError(value)` does the same; an unhandled rejection fires a
    cancelable `PromiseRejectionEvent` named `unhandledrejection`, and a
    handler attached after that report fires `rejectionhandled`. The
    handler properties `onerror` (with HTML's special call: `(message,
    source, lineno, colno, error)`, and `return true` cancels),
    `onunhandledrejection` and `onrejectionhandled` come from
    `defineEventHandlers`. The host's contract does not change shape: an
    event that no listener cancelled goes on to the log and the host's
    `on_uncaught` hook exactly as today, and a cancelled one stops there
    (the app said it handled it). A throw inside an `error` listener goes
    straight to the host (no second event, HTML's "in error reporting
    mode"). The split: this item (Part A) makes the global a target,
    adds the two event classes, `reportError`, the handlers and the
    `error` path in `logger.rs`; flux-standards-fidelity fires the two
    rejection events from its `rejections::flush` through the helper
    this item gives. `ErrorEvent.filename`, `lineno` and `colno` are the
    standard's defaults (`""`, 0, 0): the engine does not report a
    position apart from the stack, and that is said in `events.d.ts`.
    Rejected: leaving it out with a backlog item (a follow-up in the
    same area); an event the host cannot see (the host still gets every
    uncancelled one).
17. **Console printing of this item's classes** follows the wave's one
    rule, specified in flux-standards-fidelity decision 5: a class whose
    state is not in own properties defines a method under
    `Symbol.for("nodejs.util.inspect.custom")`. Here: `Event` and its
    subclasses (type and the public fields), `EventTarget` (no state
    shown), `AbortSignal` (`aborted`, `reason`), `AbortController`,
    `WebSocket` (`url`, `readyState`, `protocol`, `binaryType`). A
    `DOMException` is an `Error`, which the printer prints already.

## Work
## Work

Order (the wave file has the whole picture):

- **Base.** Step 1 alone, as one commit on a branch `wave/base`. Both
  lanes of the wave branch from it, and the integrator merges it first.
- **Part A** (steps 2 to 10) runs beside url-global. It merges
  onto `main` before flux-standards-fidelity starts: the fetch lane
  rebases onto `main` after its url-global commit. Fidelity then builds
  on `dom_exception`, `any_of` (for `Request.signal`), the global's
  events and the `time.rs` this part leaves.
- **Part B** (steps 11 to 13, the socket) needs `forge::url` from
  [url-global](url-global.md) and `Blob` from
  [blob-formdata-file](blob-formdata-file.md) (decision 12): it starts
  from `main` after the fetch lane is merged.

### Part A: the mechanism, the classes, abort

1. **The base commit.** `flux/src/plugins/js_source.rs` (new; the shared
   toolkit, `plugins/`), as decision 2 specifies it:
   `pub(crate) struct JsSource { pub name: &'static str, pub source:
   &'static str }`, `pub(crate) fn build<'js, A: IntoArgs<'js>>(ctx:
   &Ctx<'js>, source: &JsSource, deps: A) -> rquickjs::Result<Object<'js>>`,
   `pub(crate) fn install_globals(ctx: &Ctx<'_>, exports: &Object<'_>,
   names: &[&str]) -> rquickjs::Result<()>`. Move
   `streams.rs::init_streams` and `test_plugins/mod.rs` onto it; the file
   names in stack frames (`flux:streams`, `flux:test`) do not change.
   flux/CLAUDE.md, "Plugin layering": one paragraph on the convention
   (the factory, `deps`, `internals`, the file name). Nothing else is in
   the base commit. Run for it: `cargo test -p flux --lib --features
   test`, `bun run sol test --only flux`.
2. `flux/src/plugins/js_error.rs`: `pub(crate) fn dom_exception<'js>(ctx:
   &Ctx<'js>, name: &str, message: &str) -> rquickjs::Result<Value<'js>>`
   over the engine's `DOMException` constructor, captured at context setup
   in userdata. Remove `named_error`; change every call site.
3. `flux/src/logger.rs`: `pub(crate) fn report_uncaught_value(ctx,
   value: Value, context: &str)` for a caught JS value, sharing the
   formatting of `report_uncaught`. Both go through one place that fires
   the global's `error` event first (decision 16):
   `event_target::dispatch_error(ctx, &value, message) -> bool` (true
   when a listener cancelled it); only an uncancelled error reaches
   `report_error` and the host hook. With no `EventInternals` in the
   context yet (an error during context setup), and while an `error`
   event is being dispatched, the event is skipped.
4. `flux/src/standards_plugins/event_target.js` (new) and
   `event_target.rs` (new; not `events.rs`, which is the bus). The factory
   takes `{ reportUncaught, now }` and returns the seven classes (the six
   of decision 1 and `PromiseRejectionEvent`) plus `internals`:
   `adopt(target)` (brands a native instance, or the global, as a
   target), `defineEventHandlers(prototype, names)`, `fire(target, event)`
   (a trusted dispatch), `watchListeners(target, type, fn)` (decision 9),
   `bindAbort(hooks)` (how `addEventListener`'s `signal` reaches
   `abort.js` without a cycle), and for decision 16 `fireError(value,
   message)`, `fireRejection(promise, reason)` and
   `fireRejectionHandled(promise, reason)`, each returning whether the
   event was cancelled. `pub(crate) fn init_event_target(ctx)` installs
   the globals (the classes, `reportError`, and the three `EventTarget`
   methods and three handler properties on `globalThis`) and stores
   `internals` as userdata (`EventInternals`, a `Persistent<Object>`).
   Rust entry points for the other plugins: `dispatch_error` (step 3),
   and `pub(crate) fn dispatch_rejection(ctx, promise: &Value, reason:
   &Value) -> bool` and `pub(crate) fn dispatch_rejection_handled(ctx,
   promise: &Value, reason: &Value)`, which flux-standards-fidelity's
   rejection log calls. Tuning values are named constants. The classes
   define their inspect method (decision 17).
5. `flux/src/standards_plugins/abort.rs` and `abort.js` (new).
   Rust keeps `AbortSignal` (`aborted`, `reason`, `throwIfAborted`, the
   throwing constructor, `on_abort`, `subscribe`) and loses `onabort`,
   the static `abort`, `do_abort` and the `AbortController` class. Native
   functions handed to the factory: `create() -> AbortSignal`,
   `markAborted(signal, reason) -> bool` (sets the state, runs the native
   consumers, false when already aborted), `setUnheldTimeout(fn, ms)`.
   `abort.js` holds `AbortController`, `AbortSignal.abort`, `.timeout`
   (`ms` validated as the standard's `[EnforceRange] unsigned long long`),
   `.any`, `onabort`, and the signal-abort steps. For Rust callers:
   `pub(crate) fn new_signal(ctx) -> rquickjs::Result<Class<AbortSignal>>`
   and `pub(crate) fn any_of(ctx, signals: &[Class<AbortSignal>]) ->
   rquickjs::Result<Class<AbortSignal>>`, which `Request.signal` of
   flux-standards-fidelity uses.
6. `flux/src/standards_plugins/time.rs`: `Timers::set_timeout_unheld(ctx,
   cb, ms) -> u32`, the body of `set_timeout` without the standing hold,
   on both the wall and the virtual path (`VirtualTime::schedule` takes
   the hold as a parameter). This is the first edit of `time.rs` in the
   wave; flux-standards-fidelity (timer arguments, `queueMicrotask`)
   edits the file after Part A is merged, so the two never meet in a
   merge.
7. `flux/src/plugins/mod.rs`: `init_event_target` before `init_abort`,
   both before `init_fetch` reads a signal. The module doc of
   `standards_plugins/mod.rs` and flux/CLAUDE.md name the new sources and
   `js_source.rs`.
8. `packages/flux-types/standards/events.d.ts` (new; its reference line
   in `index.d.ts` goes directly after the `abort.d.ts` line, away from
   the lines the fetch lane adds): `Event`, `EventInit`, `EventTarget`,
   `EventListener`, `EventListenerObject`, `AddEventListenerOptions`,
   `CustomEvent<T>`, `MessageEvent<T>`, `CloseEvent`, `ErrorEvent`,
   `PromiseRejectionEvent`, `reportError`, the global's
   `addEventListener` overloads for `error`, `unhandledrejection` and
   `rejectionhandled` and its three handler properties, `DOMException`
   (the engine's class has no declaration today), with the left-out list
   of decision 6 and the position fields of decision 16 in its header.
   `abort.d.ts`: `AbortSignal extends EventTarget`, typed
   `addEventListener("abort")`, `timeout`, `any`, the hold rule of
   decision 8; `AbortEvent` goes. The declarations of the modules whose
   rejections became `DOMException`s (share, clipboard, dialog, link,
   wake, notify, camera, microphone) say so where they name the error.
   `docs/runtime/index.md`: `Event`, `EventTarget`, `CustomEvent` and
   `DOMException` join the list of globals, and a short section says
   how an uncaught error and an unhandled rejection are reported (the
   event first, then the host), in Simplified Technical English.
   `packages/flux-types/README.md`: the new globals.
9. `packages/core/src/input-map.ts`: decision 15.
10. Measure the engine start on a release `flux` binary before and after
    (an empty script, many runs); record it under Findings. Every isolate
    pays it. The same measurement is taken once more for the whole wave
    (every new source: `url.js`, `inspect.js`, `console.js`, `blob.js`,
    `websocket.js`) by the integrator after the last merge,
    and recorded in the wave file; a rise that the audit judges too high
    is fixed in the wave's consolidation step.

### Part B: the socket

11. `forge/src/websocket.rs`: `parse_ws_url` over `forge::url` (returns
    the `WsTarget` and the serialized URL; an error is one kind, the
    caller's "SyntaxError"); `ClientSocket::close` returns `Result<(),
    CloseError>` with `CloseError::{Code, Reason}`;
    `ClientSocket::buffered_amount() -> usize`, raised by `send` and
    lowered by `ClientWriter` after a write. No JS types.
12. `flux/src/standards_plugins/websocket.rs`: the class and `Handlers`
    go. A native `connect(url, protocols, client, deliver) -> handle`
    whose handle has `send`, `close`, `readyState`, `protocol`,
    `bufferedAmount`; `JsClientDispatch` holds `deliver` and calls it with
    an event kind and plain values. Errors go out as `dom_exception`.
    `websocket.js` (new): `class WebSocket extends EventTarget`, the
    constants, `defineEventHandlers` for `open`, `message`, `error`,
    `close`, `binaryType`, the argument conversions, the events. A binary
    frame becomes a `Blob` through `blob::new_blob` (no copy of the
    received bytes) or an `ArrayBuffer`. `send(blob)` takes the Blob's
    `forge::blob::Blob` through `blob::blob_of`; a memory Blob is queued
    as it is, a file-backed one is read first, and the send keeps its
    place in the queue while it is read (the sends after it wait). A
    Blob larger than the socket's message cap rejects nothing silently:
    the socket fails as it does today for an oversized message.
    Every user of a socket's binary `data` in this repository (the
    packages, the examples, `flux/examples/`) is found with a search and
    moved to `binaryType = "arraybuffer"` or `await data.bytes()`.
13. `packages/flux-types/standards/websocket.d.ts`: `WebSocket extends
    EventTarget`, `url: string | URL`, `binaryType`, `bufferedAmount`,
    `extensions`, `send(data: string | BufferSource | Blob)`,
    `WebSocketEventMap`; the four plain event types go.
    `flux/examples/ws_client_test.js` follows. `index.d.ts`: Part B is
    the last merge of the wave, so it rewrites the comment above the
    standards references once, naming every global the wave added (no
    other item edits that comment). `docs/runtime/index.md`: what a
    binary message is, and `binaryType`.

## Tests

All in `flux/tests/*.test.ts`, run by `bun run sol test --only flux` (CI
runs it with the `http` feature).

- `event-target.test.ts` (new): listener order; a duplicate add; `once`;
  removal of a later listener while dispatching (it does not run) and an
  add while dispatching (it does not run in this dispatch); `capture`
  identity and order; `signal` removal and an already aborted `signal`;
  `handleEvent`; `stopImmediatePropagation`; `preventDefault` with and
  without `cancelable`, and under `passive`; the return value of
  `dispatchEvent`; a re-entrant dispatch throws; a throwing listener does
  not stop the next one; `target`, `currentTarget` and `eventPhase` during
  and after; `CustomEvent.detail`; a subclass of `EventTarget`; handler
  order (set, replace, null, set again) and `return false`; the event
  constructors' init dictionaries; the inspect method of an `Event`.
- `global-events.test.ts` (new): a throw in a timer callback fires
  `error` on the global with the thrown value as `event.error`;
  `preventDefault()` keeps it from the log, and without it the log has
  the line; `onerror` gets the five arguments and `return true` cancels;
  `reportError(value)`; a throw inside an `error` listener reaches the
  log and fires no second event. In `flux/tests/promises.rs` (Rust sees
  the hook): `on_uncaught` is not called for a cancelled error and is
  called for an uncancelled one. (The rejection events are tested in
  flux-standards-fidelity, which fires them.)
- `abort.test.ts` (new): two listeners plus `onabort`; the reason types;
  `abort` twice; `AbortSignal.abort()`; `timeout` fires with a
  "TimeoutError" and rejects a bad `ms`; an engine with only a timeout
  pending ends (a `flux/tests/*.rs` engine test, since Rust observes
  exit); `any` with an aborted source, with a later abort, with a chain of
  `any`, and a dependent that is only reachable through its listener
  after `gc`; `fetch` aborted through an `any` signal.
- `websocket.test.ts`, `websocket-tls.test.ts` (changed): a socket with
  two `message` listeners and `onmessage`; `MessageEvent`, `CloseEvent`
  and `ErrorEvent` instances; `binaryType` both ways; `send` of an
  `ArrayBuffer`, a `DataView` and a `Blob` in order; `bufferedAmount`; a
  `URL` object and an `https:` URL; each `DOMException` name.
- `forge/src/tests/`: `parse_ws_url` and `CloseError` units.
- `cargo test -p flux --lib --features test` and `--features gui` stay
  green (the `named_error` sites); `bun run sol check`.

## Done looks like

- `Event`, `EventTarget` and `CustomEvent` as the DOM standard defines
  them for a target with no parent (decision 6), with what is left out
  listed in `packages/flux-types/standards/events.d.ts`.
- `WebSocket` and `AbortSignal` are `EventTarget`s. Their events are
  `Event` instances (`MessageEvent`, `CloseEvent`, `ErrorEvent` for the
  socket), and the `on*` properties are the standard's event handler
  attributes on the same listener list.
- `AbortSignal.timeout` and `AbortSignal.any`; abort reasons are
  `DOMException`s.
- The socket takes `string | URL`, throws the standard's exceptions, and
  has `binaryType`, `bufferedAmount` and `extensions`.
- Every other standard surface in `standards_plugins/` is checked
  (decision 13), and no `flux:*` module changed shape (decision 14).
- Per-engine JS sources load through `plugins/js_source.rs` only.
- The global is an `EventTarget`: an uncaught error fires `error` there
  first and reaches the host only when no listener cancelled it, and
  `reportError` exists.
- Rejections that name a `DOMException` are one (15 sites), built by one
  helper.
- The tests above exist and pass; `packages/flux-types`,
  `docs/runtime/index.md` and flux/CLAUDE.md describe the result.

## Open questions

1. **Binary frames change type** (`websocket.rs` `on_binary`; an app that
   reads `event.data[0]` today). The standard's default is a `Blob`, and
   libraries that set `binaryType = "arraybuffer"` then test `instanceof
   ArrayBuffer` or build a `DataView`, which a `Uint8Array` fails.
   Recommendation: the standard, default `"blob"` (decision 12). It makes
   Part B wait for blob-formdata-file. The alternative is a default of
   `"arraybuffer"` as a recorded deviation, which frees Part B from the
   `Blob` (not from url-global).
2. **The global becomes an `EventTarget` with `error`,
   `unhandledrejection`, `rejectionhandled` and `reportError`** (decision
   16). Where: `logger.rs` `report_uncaught` (about 28 sites reach it)
   and the rejection flush. Scenario: an app adds
   `addEventListener("unhandledrejection", (e) => { show(e.reason);
   e.preventDefault() })`; today the name does not exist, and after this
   change a cancelled event no longer reaches the host's `on_uncaught`
   hook (lattice's error screen), which is what the standard says a
   cancel means. An app that adds no listener sees no change. It is a
   new public surface and a visible behaviour, so it waits for the
   maintainer's yes. Recommendation: yes, in this wave, split over this
   item and flux-standards-fidelity as decision 16 says; the work that
   does not depend on it goes on, and on a no the global stays as today
   and `events.d.ts` lists the three events as left out.
3. **`named_error` becomes a `DOMException`** at 15 sites outside this
   lane's files (decision 7). `.name` checks keep working. Recommendation:
   yes; it is one function, and the standards these sites follow name a
   `DOMException`.

## Findings

- Landed in the wave of
  [wave-flux-web-standards](../plans/wave-flux-web-standards.md), with
  its consolidation, the crate-boundary pass and the Windows fixes; the
  wave file holds the findings that span items.
