---
title: Review of the flux crate
description: An engine architect's review of flux, the QuickJS runtime over rquickjs: verdict, strengths, defects with file:line and failure scenarios, layering and style findings, what an app runtime's JS layer still lacks (present, partial, absent with evidence), and prioritized recommendations.
created: 2026-12-10
---

# Review of the flux crate

Scope: `flux/Cargo.toml`, `flux/build.rs`, `flux/README.md`, `flux/CLAUDE.md`,
every module under `flux/src/` (engine, pending, logger, `plugins/`,
`standards_plugins/` including `streams.js`, `forge_plugins/`,
`ore_plugins/`, `alloy_plugins/` including `properties/`, `test_plugins/`
including `test.js`, the three binaries), the in-crate tests
`flux/src/tests/`, the integration binaries `flux/tests/*.rs` and the list
of module tests `flux/tests/*.test.ts`. The root `CLAUDE.md` and
`docs/runtime/index.md` were read for the contract. Line numbers are those
of the working tree on 2026-12-10.

The working tree carried uncommitted edits to `engine.rs`, `isolate.rs`,
`lib.rs`, `plugins/mod.rs`, both binaries and two test files when the
review started; they were committed during the review as 7410b84f ("Size
the JS stack from the UI thread's native stack": `engine_thread`,
`MAX_JS_STACK_SIZE`, `NATIVE_STACK_HEADROOM`, the binaries' engine
thread). Findings in that code are marked "(7410b84f)".

Verification: `cargo test -p flux --lib --features gui` passed, 102 tests,
0 failed. Behaviour probes ran on `target/debug/flux` (built 2026-12-09
without the `http` feature, so `fetch`, `WebSocket` and `flux:http` were
not exercised; the probed code in `time.rs`, `console.rs`, `headers.rs`,
`response.rs`, `engine.rs` is unchanged by 7410b84f except the engine
thread wrapper). The probe scripts and outputs are quoted where a defect
rests on them.

## Verdict

flux is a serious, carefully reasoned embedding, not a toy: the engine
loop has a correct microtask checkpoint and a spec-shaped unhandled
rejection tracker, holds give an exact idleness and settle model, Rust-held
JS values follow one documented lifetime discipline (userdata registries,
never a `Persistent` in a class), buffer borrows go through one `unsafe`
seam with a stated contract, every async binding rejects instead of
throwing and every fire-and-forget callback reports its throw, and the
memory-limit walks in `flux/tests/memory_limit.rs` are the kind of test
most runtimes never write. The plugin layering rule is followed almost
everywhere, and the module surfaces are consistent (OptArg, `api:` error
prefixes, named errors). It is not yet engine-level quality on three
counts: a script can abort the process with `setInterval(fn, 0)` on every
non-GUI engine (headless flux, fluxrt, every isolate, every test engine);
unhandled rejections are reported only at an `idle()` that never comes
while a server, interval or socket is alive, so a headless app's errors
arrive late or never; and the web-standard surface has gaps a fetch-shaped
library trips on at once (a `Headers` that is not iterable and rejects
array init, a `Response` that accepts `status: 999` and `status: "abc"`
silently, `console.log` that prints a `Map` as `{}` and a cycle as
`[object]`). Fix those three and the crate is engine-level for what it
exposes; what it does not expose (structured clone, URL, source maps, an
inspector, Event/EventTarget) is listed under Missing with its weight.

## Strengths

- The run loop (`flux/src/engine.rs:585-676`) is the right shape: exec
  closures from other threads, a `drain_job_queue` after every entry
  (`engine.rs:683-692`) so the next event sees the previous one's microtask
  writes, and `runtime.idle()` as the microtask checkpoint for the unhandled
  rejection flush. The pre-eval drain (`engine.rs:618-621`) makes
  "the world the app starts in" visible at module scope without a race.
- Unhandled rejection tracking is spec-shaped (`flux/src/plugins/mod.rs:67-98`):
  record on `is_handled=false`, remove on `is_handled=true`, report at the
  checkpoint, and the entry promise's duplicate internal rejection is
  deduplicated by message (`engine.rs:737-785`). `mark_observed`
  (`flux/src/plugins/marshal.rs:174-192`) documents and works around
  rquickjs's settled-promise fast path precisely.
- Idleness is a real model, not a counter: two hold classes
  (`flux/src/pending.rs:6-17`), `settled` that waits one engine turn after
  zero in flight to catch jobs queued by the finishing work
  (`pending.rs:151-186`), the `Notify::enable()` before the check that
  closes the lost-wakeup window (`engine.rs:638-646`), and every binding
  deciding its class by one question (`flux/CLAUDE.md`, "Async results").
- Lifetime discipline for Rust-held JS values is written down once and
  followed: the Persistent-in-userdata pattern (`flux/src/forge_plugins/wasm.rs:63-98`,
  `flux/src/alloy_plugins/raf.rs:692-699`), closures that capture ids only
  (`flux/src/plugins/events.rs:713-738`, `isolate.rs:647-669`), the entry
  namespace handed through `Function.prototype.bind` so a cut run tears
  down cleanly (`engine.rs:559-577`, `attach_entry_handlers`), with a test
  for the cut run (`flux/tests/engine.rs:246-261`).
- `unsafe` is confined: 13 sites in the crate, 5 of them the one buffer
  borrow seam with the contract stated on `JsBytes`
  (`marshal.rs:229-317`), `array_buffer_over` for runtime-owned bytes with
  the no-free-callback reasoning (`marshal.rs:319-342`), the two bytecode
  `Module::load`s (`engine.rs:484`, `:540`), the rest `unsafe impl
  JsLifetime` boilerplate and one documented `from_raw_parts` over a
  CString (`flux/src/alloy_plugins/tree.rs:47-53`).
- The wasm memory aliasing follows the web's `Memory.buffer` contract
  exactly: detach on growth, re-checked at every point JS regains control
  (`wasm.rs:100-124`, `:364-402`), and `writeMemory` stages an overlapping
  source (`wasm.rs:335-349`).
- Isolates are a complete design: shared-nothing `forge::Value` copies with
  a stated contract (`flux/src/plugins/value.rs:1-30`), streams over the
  link, structured error rebuild with `instanceof` preserved
  (`isolate.rs:1028-1061`), `AbortSignal` as the call's signal, kill
  switches fired by the parent context's drop (`isolate.rs:98-109`),
  inherited stack limit with a thread sized for it (`isolate.rs:794-797`,
  7410b84f), seeded `Math.random` children (`isolate.rs:569-570`). The
  tests in `flux/tests/isolate.rs` cover abort, pre-aborted, stream return,
  start failure, memory limit and deep recursion.
- The memory-limit walks (`flux/tests/memory_limit.rs:672-989`) move the
  failing allocation one site at a time through calls, imports and
  registrations and assert no panic and nothing left standing. This is the
  strongest robustness test in the crate.
- Virtual time (`flux/src/standards_plugins/time.rs:14-196`) is a clean
  embedder-driven timer queue with lazy deletion, one firing per advance,
  no rewind, a now-source clamp, and a frozen wall (`time.rs:742-772`) for
  deterministic hosts; `flux/src/tests/time.rs` pins all of it.
- The GUI plugin seam (`flux/src/alloy_plugins/mod.rs:229-288`) and the
  frame protocol (`alloy_plugins/frame.rs`) give the runner four calls and
  hide the plugin order; every plugin owns what it opens and releases it in
  `Drop` (textures `gpu.rs:63-96`, audio `audio.rs:66-98`, camera, video,
  fonts, spatial), so an engine reload leaks nothing by construction.
- The test host (`flux/src/test_plugins/host.rs`) runs every test in its
  own engine, interrupts a busy loop with a watchdog thread
  (`host.rs:223-241`), reads failure details in the interrupted engine, and
  its own tests (`flux/src/tests/test_module.rs`) cover timeouts, uncaught
  errors, seeds and `settle`.
- Validation messages are uniform and name the API, the key and the
  accepted set (`flux/src/alloy_plugins/properties/mod.rs:95-375`, every
  `forge_plugins` module), and the "Unknown property"/"Detached-only"
  prefixes are a stated seam with core (`properties/mod.rs:61-64`).

## Defects

Severity: high = crash or silent loss in a shipping configuration; medium
= wrong or missing behaviour an app hits in normal use; low = latent or
style-level.

### D1. `setInterval(fn, 0)` aborts the process on every wall-clock engine (high)

`flux/src/standards_plugins/time.rs:314-339`: on the tokio path
`set_interval` calls `tokio::time::interval(Duration::from_millis(ms))`
(`time.rs:324`) with `ms` from `delay_ms` (`time.rs:564-566`), which maps an
omitted, `undefined`, `null`, negative, NaN or `0` delay to 0. tokio
asserts `period must be non-zero` (`tokio-1.54.1/src/time/interval.rs:74`)
and the panic unwinds through QuickJS, which rquickjs does not catch for
callbacks: the process aborts.

Repro on `target/debug/flux` with `let id = setInterval(() => {}, 0)`:

```
thread 'flux' (386748) panicked at flux/src/standards_plugins/time.rs:324:26:
`period` must be non-zero.
exit=101
```

Affected: headless `flux`, `fluxrt` (every packed headless program), every
isolate child (`flux/src/forge_plugins/isolate.rs:807-833` installs no
virtual time), every `flux:test` engine (`host.rs:277-313` installs none),
and the dev server itself when it runs on flux. The GUI runtime is spared
only because lattice installs virtual time, and `flux/src/tests/time.rs:493-507`
("omitted_delay_means_zero") tests the virtual branch alone. `setInterval(fn)`
with no delay is ordinary web code. Fix: clamp the wall-clock period to at
least 1 ms (browsers clamp to >= 1 ms as well), as a named constant, and
add the test on the tokio path.

### D2. Unhandled rejections are flushed only at an `idle()` that never comes while anything is spawned (high for diagnostics)

`flux/src/engine.rs:633-673`: outside the exec arm, `flush_rejections`
runs only when `runtime.idle()` resolves (`engine.rs:657-671`).
rquickjs's `idle()` resolves `Ok(())` only on `SchedularPoll::Empty`
(`rquickjs-core-0.15.0/src/runtime/async.rs:263-287`), that is when no
`ctx.spawn` future is pending. A server accept loop (`serve.rs:624-656`),
an interval (`time.rs:323-337`), an open WebSocket, a socket read, an
isolate pump or a `requestIdleCallback` all keep the spawner non-empty.
Rejections recorded by the tracker then sit in the log until the next exec
closure (which headless flux never gets) or until the last task ends.

Repro (`laterej.js`): a `Promise.reject` inside a 10 ms timer, beside a
2 s timer:

```
2s mark at +2001ms
Uncaught (in promise) Error: late rejection
    at <anonymous> (main:2:39)
```

The rejection raised at +10 ms is logged after +2001 ms, in the wrong
order relative to the program's own output. With a `serve()` running, it
is never logged until `server.close()`. In the GUI runtime the per-frame
exec closures mask it, but a rejection raised between frames with the clock
paused waits for the next event. This also delays the `on_uncaught` hook
that an isolate uses to forward errors to its parent (`isolate.rs:809-813`)
and that `flux --test` uses to fail the test (`host.rs:291-295`).

Fix: flush after every pass of the scheduler, not only on `Empty`. The
cheapest correct form is to run `flush_rejections` in the exec arm (as now)
and additionally whenever `drain_job_queue` ran because a spawned task
completed: wrap `runtime.idle()`'s poll in a future that, on `Pending`
after progress, flushes. Alternatively poll the tracker's log from a tokio
interval while the spawner is non-empty; the tracker already defers one
checkpoint, so a flush at any later job-queue-dry point is still correct.
Add a test with a standing interval and a rejection in a timer, asserting
the log order.

### D3. `Array::len` aborts the process on an array longer than int32, at several plugin sites (medium)

`flux/src/plugins/marshal.rs:53-61` documents that `Array::len` (and
`Array::iter`) asserts an int32 and aborts the process on
`new Array(2 ** 31)`, and provides `array_length`. The rule is not followed
in: `flux/src/alloy_plugins/tree.rs:56-57` (`to_prop_value`, so any
property write), `tree.rs:605`, `:610` (`createCursor`),
`flux/src/standards_plugins/websocket.rs:662-663` (`protocols`),
`flux/src/forge_plugins/net.rs:377-378` (`generateCertificate.names`),
`flux/src/alloy_plugins/spatial.rs:1132-1133` (`setLod`),
`flux/src/alloy_plugins/gpu.rs:1137-1158` (`createCubeTexture`). Scenario:
`setProperty(id, "points", Object.assign(new Array(2 ** 31), [0, 0]))`
aborts the app. Rare input, but the crate's own rule says it must throw.

### D4. `Headers` is not iterable and rejects the sequence init (medium, web fidelity)

`flux/src/standards_plugins/headers.rs:20-84` implements get/set/has/
delete/append/forEach only: no `entries()`, `keys()`, `values()`,
`[Symbol.iterator]`. `header_pairs_from_init` (`headers.rs:92-130`) treats
an array as a plain object and throws on its first value. Probed:

```
new Headers([["a", "b"]])  -> Error converting from js 'init' into type 'Headers': value for '0' must be a string
for (let [k, v] of h)      -> iter: value is not iterable
typeof h.entries           -> undefined
```

Both forms are what every fetch-shaped library (an API client, a cookie
jar, a proxy) writes first. `forEach` also iterates in insertion order with
duplicates separate (`headers.rs:65-67`), which it documents but which
differs from the standard's sorted-and-combined order. The `flux-types`
header (`packages/flux-types/standards/fetch.d.ts:3`) lists `clone()` as
missing but not iteration.

### D5. `Response`/`Request` init is not validated and `fetch` takes no `Request` (medium)

`flux/src/standards_plugins/response.rs:520-525`: `status` is read with
`.ok()`, so `new Response("x", { status: 999 })` is accepted (probed:
`999`) and `{ status: "abc" }` becomes 200 silently (probed: `status abc
-> 200`); the standard throws a `RangeError` outside 200..599. This
contradicts the root `CLAUDE.md` policy ("throw in dev"). `request.rs:243-248`
reads `method` with `.ok()` the same way and uppercases every method
(the standard normalizes only the known ones). `fetch` (`fetch.rs:559`)
takes `url: String`, so `fetch(new Request(...))` fails conversion instead
of using the request; `Request` has no `signal`, `clone()` or `bodyUsed`
(`request.rs:272-316`), `Response` no `clone()`, `redirected`, `type`,
`Response.redirect`/`Response.error` (all probed `undefined`). A body can
be read once; a library that logs a response body before handing it on
cannot.

### D6. `console` formatting loses values (medium)

`flux/src/standards_plugins/console.rs:42-56` falls back to
`JSON.stringify` and then to the literal `"[object]"`. Probed:

```
console.log(new Map([[1,2]]), new Set([1]), Symbol("s"), 10n, {a:undefined}, () => 1, NaN, -0, Infinity)
-> {} {} [object] [object] {} [object] null 0 null
console.log(cyclic) -> [object]
console.log("%s is %d", "x", 5) -> %s is %d x 5
```

A `Map`, a `Set`, a cyclic object (every DOM-like tree) and a `BigInt`
print as nothing useful; `NaN` and `Infinity` print as `null`. The types
file documents "other values JSON-stringified"
(`packages/flux-types/standards/console.d.ts:4-5`), so the contract is
honest, but for the one debugging channel an app has, this is a loss. No
`console.info`, `table`, `group`, `time`, `assert` (`console.d.ts:1-3`).

### D7. `serve()` binds `0.0.0.0` by default (medium, API design and exposure)

`flux/src/forge_plugins/serve.rs:594-595`: `host` defaults to `"0.0.0.0"`.
On a phone or laptop on a shared network, an app that starts a local
server for its own UI bridge or a dev tool is reachable by every peer on
the network unless the author knew to pass `host`. Bun and Deno default the
same, but the "single known app" lens of the root `CLAUDE.md` argues the
other way: loopback by default, `host: "0.0.0.0"` as the explicit knob, and
the bound host observable (`server.host` already is).

### D8. `compile_source` exits the process on a compile error (medium, library API)

`flux/src/lib.rs:129-152`: a `pub fn` of the library logs and calls
`std::process::exit(1)` when the module does not compile or write. An
embedder (a packer, a dev server, a test harness compiling fixtures) cannot
report the error itself, clean up, or try another input. Return
`Result<Vec<u8>, String>` and let `fluxc` exit.

### D9. Rejection log keyed by pointer identity can lose a report (low)

`flux/src/plugins/mod.rs:42-49`: the key is the promise's tag plus pointer
bits. Between two checkpoints, a promise rejected unhandled, collected, and
its address reused by a promise that rejects and is handled before the
flush, removes the first promise's entry (`mod.rs:86-88`). The first
rejection is then never reported. Needs a GC between two rejections in one
turn; low probability, but the tracker could key on a `Persistent` of the
promise (released at flush) instead of its address.

### D10. `queueMicrotask` allocates a native wrapper per call (low, performance)

`flux/src/standards_plugins/time.rs:510-537`: the comment says this is the
reactive scheduler's per-flush path and enqueue cost matters, then builds
a new `Function::new(MutFn...)` on every call. One JS-side wrapper
(`(cb) => native(() => { try { cb() } catch (e) { report(e) } })`) or a
cached native trampoline taking the callback as an argument would avoid
the per-call allocation.

### D11. `setTimeout` extra arguments are dropped (low, documented)

`time.rs:572-580`: `setTimeout(cb, ms, a, b)` calls `cb()` with no
arguments (probed: `args: undefined undefined`). Documented in
`packages/flux-types/standards/time.d.ts:2-3`, but it is a one-line
`Rest<Value>` away from the standard and it breaks ported code silently.

### D12. Startup-time `unwrap()`s (low, style rule)

40 bare `.unwrap()` outside `src/tests/`: `time.rs` (18, `:580-667`),
`console.rs` (10, `:92-104`), `events.rs` (7, `:655`, `:682`, `:685`, `:694`,
`:707`, `:743`, `:757`), `plugins/mod.rs` (4, `:189`, `:195`, `:207`, `:232`),
`engine.rs:93` (`on_shutdown`, a public fn that panics if no hooks
userdata exists). All are init-time or "cannot fail" by construction, but
the root `CLAUDE.md` forbids a bare unwrap, and `events.rs:655/682/685`
run at call time, not init time.

### D13. Documentation drift (low)

- `flux/README.md:121-128` shows `Database.connect("app.db")`, `stmt.first(42)`
  and `dir("./src").list()`; the code has `Database.open` (`sqlite.rs:408-417`),
  `get` (`sqlite.rs:554`) and `entries()` (`dir.rs:478-490`). The README's
  JavaScript API table omits streams, AbortController, compression,
  `navigator`, `Flux.availability`/`permission` and every `flux:*` module
  but three.
- `docs/runtime/index.md` says "Some APIs are not there, on purpose: `URL`,
  `crypto`, `Blob` and `FormData`" while `crypto.subtle.digest` exists
  (`flux/src/standards_plugins/crypto.rs:196-212`) and the README lists it.

### D14. Non-ASCII character (low, style rule)

`flux/src/forge_plugins/net.rs:680`: an em dash in a doc comment
(the dash between "`host:port`" and "a multicast group"). The only
non-ASCII in `flux/src`; the
test files `flux/tests/web_api.test.ts:121-138` carry UTF-8 test data,
which is legitimate.

## Layering and style

Layering. The four layers are real and the rule ("web standard by surface,
else the crate marshalled") is followed in placement: `fetch`, streams,
clipboard, share, `navigator` in `standards_plugins/`; forge modules in
`forge_plugins/`; ore sessions in `ore_plugins/` with
`availability`/`permission` overrides kept engine-side; alloy bindings in
`alloy_plugins/`. `plugins/` holds only the toolkit and the bus
(`plugins/mod.rs:1-16`). The thin-marshalling rule holds for the large
majority of bindings (every `forge_plugins` module forwards to a forge core
and encodes a `Value`; `gpu.rs` and `spatial.rs` are long because the
option vocabularies are, not because they compute). Borderline cases where
domain logic lives in the plugin layer:

- `flux/src/alloy_plugins/camera.rs:237-256` spawns the `sol-qr` scanner
  thread and runs the frame poll loop; `camera.rs:263-291` runs the
  pending/hold poll. The thread loop belongs in forge or alloy with the
  plugin holding a handle.
- `flux/src/alloy_plugins/spatial.rs:93-117` (`flush_spatial`) applies the
  spatial core's emitter writes to the mixer and unbinds on failure: two
  halves meeting on a value, as the root `CLAUDE.md` wants, but the
  unbind-on-failure policy is domain logic.
- `flux/src/alloy_plugins/font.rs:1369-1406`, `:1728-1807`, `:1953-2007`:
  request chunking, per-request landing and settle ordering are policy
  ("cells land per request") implemented in the plugin.
- `flux/src/standards_plugins/random.rs:211-296`: a PRNG (xorshift64* over
  splitmix64) implemented in the standards layer; small, but it is an
  algorithm, not marshalling, and forge is where it would be reusable.
- `flux/src/forge_plugins/serve.rs:333-361` (`handle_request`) and
  `:90-110` decide static-route serving, 405 with `Allow`, and the
  string-return-is-200-text rule. Reasonable as "the JS shape of a reply",
  but it is routing policy.
- `flux/src/forge_plugins/isolate.rs:248-319`, `:396-489` (the call pump
  state machine) is heavy for a marshalling layer; it is the protocol's
  parent half, which `forge::isolate` could own with a trait for the
  settle.

Rendertree independence and `flux:*` naming rules are respected; nothing
in `alloy` is named from a plugin in a way that leaks rquickjs back.

Style. Magic numbers: `net.rs:74` (`1000`), `:87` (`10_000`), `:481`
(`1000`) are inline default timeouts while `TLS_TIMEOUT_MS` at `:122` is
named; `flux/src/alloy_plugins/microphone.rs:571` (`16000` default sample
rate); `flux/src/alloy_plugins/audio.rs:222` (`unwrap_or(1.0)` beside
`DEFAULT_GAIN` at `:32`); `flux/src/standards_plugins/fetch.rs:545-546`
(`FETCH_CACHE_MAX_BYTES` is named but its comment says "placeholder cap
until a real default is decided"); `flux/src/forge_plugins/websocket.rs:171`
(`1000` close code, a protocol constant forge exports as `CLOSED`-style
names elsewhere). Everything else tuning-like is a named constant with a
comment (`IDLE_PERIOD_MAX_MS`, `OPEN_POLL_MS`, `OPEN_TIMEOUT_MS`,
`FETCHES_PER_HOST`, `MAX_DEPTH`, `MAX_CAUSE_DEPTH`, the font and spatial
constants). Unwraps: see D12. Unsafe: see Strengths. Dependencies: every
requirement in `flux/Cargo.toml` is an exact pin, including the three
rquickjs companion crates with the reason stated (`Cargo.toml:71-76`).
Messages are sentence-case and prefixed by API. `let` vs `const` does not
apply to Rust; `streams.js` and `test.js` use `let` and ALL_CAPS consts as
the rule asks.

Testing. 102 in-crate tests pass. The integration binaries cover the
embedding API, isolates, memory pressure, the websocket wire, the bus,
console, process exit, permissions, capabilities and availability; 34
`.test.ts` files cover the modules through `sol test`. Gaps the defects
expose: no test runs a timer on the tokio path with a zero or omitted
delay (D1); no test asserts when an unhandled rejection is reported while
a standing task exists (D2); no test of `console` formatting beyond
strings, numbers, JSON objects and errors (D6); no test of `Headers`
iteration or sequence init (D4); no test of `Response` status validation
(D5); nothing verifies `packages/flux-types` against the exports
(`flux/CLAUDE.md` says so itself: "nothing verifies parity automatically
yet").

Documentation. `flux/CLAUDE.md` is the best document in the crate: the
lifetime traps, the HRTB coercion, the hold classes and the
`mark_observed` rule are each stated once with the reason. Module headers
are thorough. The README and `docs/runtime/index.md` have drifted (D13).

## Missing

Against what an app runtime's JS layer needs, ordered by how often a
shipping app hits the gap. "Present" means usable as the web defines it
within the solidrt lens; "partial" means the shape exists with documented
simplifications that still cut off common code; "absent" means the name
does not exist.

1. Reliable error reporting: present, with D2. The hook, tracker and
   fire-and-forget reporting exist (`logger.rs:250-303`); the flush timing
   is the gap. An app in production has no other way to learn about a
   rejected promise.
2. `Headers`/`Request`/`Response` fidelity: partial (D4, D5). Iteration,
   sequence init, status validation, `clone()`, `bodyUsed`, `fetch(Request)`.
3. `console`: partial (D6). Four methods, JSON-or-"[object]" formatting.
4. Timers: present with D1 (zero interval aborts) and D11 (no extra
   arguments). `requestIdleCallback`, `setImmediate`, `queueMicrotask`
   present (`time.rs:293-312`, `:383-417`, `:523-537`). Virtual time present.
5. structured clone: absent (`typeof structuredClone` is `undefined`). The
   `forge::Value` contract (`value.rs:1-30`) is narrower on purpose (no
   `Date`, `Map`, `Set`, `RegExp`, `undefined` kept, cycles), which is right
   for the isolate link but leaves no in-engine deep copy for apps.
6. `Event`/`EventTarget`/`CustomEvent`: absent. Every event surface is a
   handler property or the bus (`abort.rs:1-9`, `websocket.rs:629-636`);
   libraries that call `addEventListener` on an `AbortSignal` or a
   `WebSocket` fail (probed: `addEventListener: undefined`).
7. `AbortSignal.timeout`, `AbortSignal.any`: absent (`abort.rs:7`, probed
   `undefined`). `AbortController`/`AbortSignal.abort`/`throwIfAborted`
   present (`abort.rs:122-201`), consumed by fetch, isolate calls and
   video open.
8. `URL`/`URLSearchParams`: absent, deliberately (`docs/runtime/index.md`).
   Every app that builds a query string or parses a link writes its own.
9. Source maps: absent. Stack frames cite the bundle (`main:2:39`);
   `ENTRY_MODULE` is documented as "what a sourcemap for it is keyed by"
   (`engine.rs:53-56`), so the mapping is left to the CLI. Nothing in flux
   maps a frame back, and the uncaught messages carry no column remap.
10. Debugger/inspector: absent. No DevTools protocol, no breakpoints, no
    heap snapshot; the control API lives in lattice and inspects the render
    tree, not JS. `Error.captureStackTrace` and `Error.stackTraceLimit`
    (probed: present, limit 10) are the engine's own.
11. Modules: partial. ES modules run (source or bytecode), `flux:`/`sol:`/
    `runtime:` are provided by the runner, and the bundler inlines the rest
    (`lib.rs:106-130`). A relative `import("./other.js")` fails at runtime
    (probed: "Error resolving module './other.js'"), import maps are
    absent, `import.meta.url` is `undefined` (probed). Right for a bundled
    app; a plugin or lazy chunk model has no path.
12. Streams: present as a documented subset (`streams.js:10-13`): no BYOB
    or byte streams (`streams.js:253`, `:288-290`), count-only queuing
    strategy (`:73-82`), no `pipeTo` options (`:440-445`). `tee`,
    `pipeThrough`, `from`, text and compression streams present.
13. `TextEncoder`/`TextDecoder`: present for UTF-8 (`text.rs`); no
    `encodeInto`, `decode` takes only `Uint8Array`/`ArrayBuffer`
    (`text.rs:467-480`, probed), no other labels.
14. `crypto`: partial. `subtle.digest` SHA-256/384/512 only
    (`crypto.rs:153-159`, probed: SHA-1 rejected); no `getRandomValues`,
    `randomUUID`, HMAC, AES, ECDH, key import/export (probed `undefined`).
    A token or a nonce needs `getRandomValues` at least.
15. `Blob`/`File`/`FormData`: absent, deliberately; `ClipboardItem`
    (`clipboard.rs:239-325`) and `navigator.share` files take `Uint8Array`
    and `flux:fs` handles instead. Multipart upload has no helper.
16. `performance`: `now()` and `timeOrigin` present (`time.rs:727-736`);
    `mark`, `measure`, `getEntries` absent (probed).
17. Worker-like isolates: present (`flux:isolate`), shared-nothing copies,
    no `transfer()` yet (`plugins/mod.rs:262-268` reserves the word; the
    backlog item is named there), no `SharedArrayBuffer` sharing.
18. `WebAssembly` global: absent; `flux:wasm` (`wasm.rs`) is the module
    form, synchronous, scalar-only signatures, with the memory contract
    done well. Code targeting the standard `WebAssembly.instantiate` needs
    a shim.
19. `WebSocket`: present (`standards_plugins/websocket.rs`) with handler
    properties only, no `binaryType`, `bufferedAmount`, `extensions`.
20. `atob`/`btoa`/`DOMException`/`queueMicrotask`: present from the
    engine, pinned by `flux/src/tests/intrinsics.rs`.
21. `navigator`: `languages`, `language`, `share`, `clipboard` (gui) present;
    `userAgent`, `onLine`, `hardwareConcurrency` absent.
22. `Intl`, `Temporal`: not checked here (engine-provided or not); worth a
    probe in `intrinsics.rs`.

## Recommendations

1. Clamp the wall-clock interval period to a named minimum (1 ms) in
   `time.rs:314-339`, and add a tokio-path test for `setInterval(fn)` and
   `setInterval(fn, 0)` in `flux/tests/engine.rs` (D1). One line of code;
   the highest-value fix in this review.
2. Flush the rejection log after every scheduler pass, not only at
   `SchedularPoll::Empty`: wrap `runtime.idle()` so a `Pending` return after
   progress flushes (`engine.rs:657-671`), or poll the log on a timer while
   the spawner is non-empty. Add a test with a standing interval and a
   rejection in a timer asserting the log order (D2).
3. Make `Headers` iterable (`entries`, `keys`, `values`, `Symbol.iterator`,
   standard sort-and-combine order) and accept the sequence init; validate
   `Response` status to 200..599 with a `RangeError` and throw on a
   non-string method; accept a `Request` in `fetch`; add `clone()` and
   `bodyUsed` on both (buffered bodies clone trivially, a stream body via
   `tee`). Update `fetch.d.ts` (D4, D5).
4. Give `console` a real formatter: `Map`/`Set`/`Date`/`RegExp`/`Symbol`/
   `BigInt`/`-0`/`NaN`/functions, cycle detection with `[Circular]`, depth
   cap. `test.js:637-690` already has one; move it to a shared JS source
   evaluated once (as `streams.js` is) and use it from `console.rs` (D6).
5. Route every `Array::len` through `marshal::array_length` (D3); a clippy
   `disallowed-methods` entry for `rquickjs::Array::len` would keep it so.
6. Default `serve()` to loopback; keep `host: "0.0.0.0"` explicit (D7).
7. Return `Result` from `compile_source`; exit in `fluxc` (D8).
8. Forward extra `setTimeout`/`setInterval` arguments (`Rest<Value>`); it
   removes a documented deviation for one line (D11). Consider a cached
   trampoline for `queueMicrotask` (D10).
9. Replace the 40 init-time unwraps with `expect("...")` per the repo rule
   (D12); remove the em dash at `net.rs:680` (D14); name the inline
   defaults at `net.rs:74/87/481`, `microphone.rs:571`, `audio.rs:222`.
10. Fix the README examples and the `docs/runtime/index.md` crypto line
    (D13), and add a parity check between `packages/flux-types` and the
    module `declare` lists (a test that imports every `flux:*` module and
    compares `Object.keys` with the `.d.ts` exports would do).
11. Then fill the missing surface in this order: `crypto.getRandomValues`
    and `randomUUID` (forge has the RNG), `structuredClone` (QuickJS has
    no native one; a JS implementation over the `value.rs` rules plus
    `Date`/`Map`/`Set`/`RegExp` is small), `AbortSignal.timeout`/`any`,
    `addEventListener` on `AbortSignal` and `WebSocket` (a minimal
    `EventTarget` in JS, as `streams.js` is), `URL`/`URLSearchParams`
    (forge's `fetch` already parses URLs; expose the parser), and a
    source-map-aware frame remap in the uncaught reporter keyed on
    `ENTRY_MODULE`.
12. Move the camera scanner thread loop (`camera.rs:237-291`) and the PRNG
    (`random.rs`) to forge, and consider moving the isolate parent-side pump
    (`isolate.rs:248-319`, `:396-489`) into `forge::isolate` behind a settle
    trait, so the plugin layer is marshalling only, as `flux/CLAUDE.md`
    states.
