# Flux

Flux embeds a JavaScript runtime built on QuickJS (via the `rquickjs` crate).
These conventions are flux-specific; the repo-wide rules in the root CLAUDE.md
still apply.

## Plugin layering

Plugins are thin FFI layers: marshal arguments and results between JavaScript and
Rust, nothing more. Domain logic belongs in the owning module (forge / ore /
alloy), exposed as methods the plugin forwards to.

Four plugin layers, crate-level siblings under `flux/src/`, named for what
they marshal:

- `standards_plugins/`: web-standard JS APIs installed as globals (`console`
  (plain JS in `console.js` over the value printer `inspect.js`, which
  `flux:test` and the uncaught-value log share, and `forge::console`),
  `fetch`, the Fetch types `Headers`/`Request`/`Response`/`Body`, `Blob`/
  `File`/`FormData` (plain JS in `blob.js` over `forge::blob`), the streams
  `ReadableStream`/`WritableStream`/`TransformStream` (plain JS in
  `streams.js`, a per-engine JS source like `test.js`), `URL`/`URLSearchParams`
  (plain JS in `url.js`, a per-engine JS source over `forge::url`), timers,
  the `WebSocket` client (plain JS in `websocket.js` over the
  `forge::websocket` client), `TextEncoder`/`Decoder`, `Event`/`EventTarget` and the
  event classes (`event_target.js`), `AbortController`/`AbortSignal`
  (`abort.js` over the native signal), `crypto`/`Crypto`/`SubtleCrypto`/
  `CryptoKey` (plain JS in `crypto.js` over `forge::crypto`), `navigator`,
  and, behind the `intl` feature, ECMA-402's `Intl` with
  `getCanonicalLocales` and `DateTimeFormat` (plain JS in `intl.js` and
  `intl_datetime.js` over `forge::intl`; the `toLocaleString` family stays
  the engine's)), whatever backs them.
- `forge_plugins/`: the `flux:*` capability modules, imported as `flux:http`,
  `flux:sqlite`, `flux:subprocess`, ... - marshalling over the forge capability
  cores.
- `ore_plugins/`: the `flux:*` modules over ore, the OS layer (`flux:link`):
  the platform's own facilities. An ore facility with a web-standard surface
  (`navigator.languages`) goes in `standards_plugins/` instead.
- `alloy_plugins/` (behind the `gui` feature, and re-exported as `flux::gui`
  to pair with the feature name): the alloy-backed render-tree, capture, media
  and input bindings. The runner (lattice) supplies the host instances via
  `gui::install`; flux owns which plugins exist and their registration order,
  and `gui::frame` owns the frame protocol: `advance` steps the native
  motion (clip players, node transitions) ahead of the frame's JS and fixes
  the order the per-frame hooks run in, `deliver` hands the frame to JS,
  `draw` runs the transition ticks (the render tree's, and the spatial
  starts and flush), the demand gate and the draw phases over the tree,
  `idle` runs the idle period after the frame. A runner drives a frame with
  those four calls, never the per-plugin hooks or the tree handle (both
  crate-private).

A fifth layer, `test_plugins/` (behind the `test` feature, which only the
`flux` binary turns on): `flux:test`, which is no web standard and marshals
neither forge, ore nor alloy but flux's own facilities. Its surface is plain JS
embedded in the crate (`test.js`), exported by a native module definition.
Beside it sits the test host (`host.rs`, exported as `flux::test`): it runs
a test file by evaluating it once to list its tests and once more per test,
every test in an engine of its own, and the `flux` binary's `--test` mode
is that host. A failed test's record carries details read in its engine
(what is in flight, plus what an embedder's `DetailsHook` adds).

The flux module tests are `flux/tests/*.test.ts`, run by `bun run sol test
--only flux` on that host, typed against `packages/flux-types`. A module
test's isolate modules are `flux/isolates/<id>.js`, read through the assets
mount (`--assets flux`), as an app's are. `flux/tests/*.rs`
holds only what Rust observes about an engine and a test inside it cannot
(the logger, uncaught reporting, idleness, exit, the embedding API, isolate
spawning, the websocket wire against a raw client); a test that only checks
what a module call returns belongs in the `.test.ts` file beside it.

Placement rule: is the JS surface a web standard? `standards_plugins/`,
regardless of what backs it (`fetch` marshals forge but is a standard).
Otherwise the crate it marshals decides: `forge_plugins/`, `ore_plugins/` or
`alloy_plugins/`.
`packages/flux-types` keeps its own reader-facing `modules/`/`standards/`/`gui/`
split (import, global, GUI); do not "fix" the asymmetry.

Binding style in `alloy_plugins/`: every module export is a free `fn`
taking `Ctx` first and reading its plugin state from userdata through the
module's `state(&ctx)` accessor (stashed by its `store_state` before any
import), and `evaluate` is one `exports.export(name, Function::new(ctx.clone(),
name)?)` line per export. The host handles (the alloy context, the platform)
live once in the shared `Gui` state `install` stores first: a plugin state
with data of its own holds it as `gui: Rc<Gui>`, a plugin with none has no
state and calls `gui(&ctx)` (spatial, microphone, audio); never store a
handle copy per plugin. Do not bind exports as capturing closures: they
repeat the state clones per binding and need the HRTB coercion below for a
`'js`-bound return. The one place a closure is right is a method on a
per-instance handle (a player's `close`, a track's `ended`): it captures
only the instance id and forwards to a free `*_impl` fn. Models:
`spatial.rs`, `gpu.rs`, `tree.rs`.

`plugins/` holds what the layers share: `js_error.rs` + `marshal.rs` +
`options.rs` + `value.rs` + `seekable.rs`, the marshalling toolkit
(`options.rs` reads the fields of an options argument, each with a
`TypeError` that names the call and the field); `js_source.rs`, the
loader of the per-engine JS sources (below); `events.rs`, the event
bus mechanism (listener registry, sticky cache, standing hold) with no JS
surface of its own, which forge plugins and lattice build their `on`/`once`
surfaces on; and `mod.rs`, which builds the JS context and registers the
layers. `value.rs` is where
`forge::Value` meets JS: a forge result type implements `From<T> for Value` in
forge and the plugin returns `Neutral(result.into())`; do not hand-write a
per-type `IntoJs` for plain data results.

A surface that is short in JS and long in rquickjs (the streams, `URL`, the
event classes, abort, the console and its value printer, `queueMicrotask`,
`flux:test`) is a per-engine JS source, loaded through
`plugins/js_source.rs` only. The
source is one file, `<name>.js` beside the Rust file that owns it, in one of
build.rs's `SOURCE_DIRS`: a module whose one export is the default, a factory
`export default (deps) => ({ ...exports })`, where `deps` is one object of
named natives and of other sources' exports, formatted with the repo's
prettier. build.rs compiles every source on the host to bytecode, the module
`flux:<name>` (what its stack frames cite, with their lines) in the one
bytecode format of `src/bytecode.rs` (what `fluxc` writes too), source text
kept for `Function.prototype.toString`; a change to a source or to rquickjs
reruns it, and a test checks that its engine fingerprint is the runtime's.
`include_source!("<name>")` embeds the bytecode; `js_source::build` loads it,
evaluates the module and calls the factory; `install_globals`
defines the exports a standard names as globals the way Web IDL defines an
interface object (writable, configurable, not enumerable). `webidl.js` is
built first, and every source takes its exports in `deps` (`webIdl`, the
brand check, the argument and dictionary checks, the conversions). What Rust
calls later (a brand check, a constructor for a native value, a dispatch)
the factory returns under the one key `internals`;
`js_source::store_internals::<Tag>` keeps the exports in context userdata
under the source's tag type (a `Persistent` in userdata, as below), and
`js_source::call::<Tag, R>` calls an internal by name. A native class or
function is installed the same way: `define_class` defines a class's
constructor as an interface object and names its members as Web IDL does
(`name_members`), and a native class's methods and getters take
`marshal::Branded<Self>` (or `BrandedOrReject` for an operation that
returns a promise) in place of `&self`, so a foreign `this` is the
"<Class>.<member>: Illegal invocation" `TypeError` at no extra cost;
`install_operation(s)` defines a global
operation (writable, enumerable, configurable). A source reaches another
source's internals only through `deps`, never through a global an app can
replace. Models: `streams.rs`, `url.rs` (internals in userdata),
`test_plugins/mod.rs`.

JS buffer bytes (an `ArrayBuffer` or typed array argument) are borrowed
through `marshal::JsBytes` and its helpers - `bytes_of`, `elements_of`,
`elements_mut_of` for a synchronous in-place read (they throw
`"<api>: detached buffer"`), `CopyBytes::copy_bytes` for bytes that outlive
the call - never `as_raw`/`as_bytes` plus `from_raw_parts` in a plugin.
"Is this an ArrayBuffer" is `marshal::array_buffer_of`, never
`as_array_buffer`, `is_array_buffer`, `ArrayBuffer::from_value` or
`from_object`: rquickjs's buffer accessors answer `None` after QuickJS
threw, and leave that exception pending
(okf/upstream/rquickjs-buffer-accessors-leave-exception.md); the helpers
in marshal.rs are the one place that calls them, and take it. The rule
under it: a native that returns normally leaves no exception pending. A
dropped rquickjs `Err` (`.ok()`, `let _ =`, `if let Ok`) of a call that
can throw (a `get` that runs a getter, a `call`) leaves one the same way.
A native that returns `rquickjs::Result` propagates the throw with `?`, as
Web IDL's dictionary conversion does: read an option as a `Value`, then
check its type, so a wrong type can still read as absent. Where no caller
is left to see the failure (a fire-and-forget settle, a cleanup, a
function with no `Result`), read the call through `marshal::quiet`, which
takes the exception. The test host
fails a test whose engine ends with one pending, and a file whose
evaluation leaves one ("A native call left an exception pending").
The borrow is engine memory that only stays valid while no JS runs; that
contract is stated once, on `JsBytes`, and the read helpers are the only
`unsafe` for it; the write helpers (`bytes_mut`, `elements_mut`,
`elements_mut_of`) are `unsafe fn`, and each call site states in a SAFETY
comment that nothing else borrows the bytes and no JS runs while the slice
lives. An argument of a Web IDL buffer type (`BufferSource`,
`AllowSharedBufferSource`) converts through `marshal::buffer_source_bytes`
with its `BufferType`, which follows webidl.js's `bufferKind`, the one
rule for shared and resizable buffers; a JS source uses `bufferKind` and
the predicates over it.

## Module surface

Prefer focused `flux:` modules over growing the `Flux.*` global. Web-standard
APIs stay global; flux features live behind `flux:` imports.

The `Flux` global is reserved for runtime introspection/metadata, not feature
APIs: `Flux.version`, `Flux.capabilities`. Capability checks branch on the
feature, not the OS (`Flux.capabilities.includes("subprocess")`); to test for an
external binary use `which` from `flux:subprocess`, not a platform check.

## Surface changes

Any change to what JS can see - a `decl.declare`/`exports.export`, a
`globals.set`, a `#[rquickjs::methods]` signature, or behavior a doc comment
describes - updates `packages/flux-types` (the matching `.d.ts` under
`modules/`/`standards/`/`gui/`) in the same change: those declarations are the
documentation, since the website generates the Runtime reference from them.
The only prose page is `docs/runtime/index.md`, which lists the modules,
globals and capabilities by name: touch it when one of those is added or
removed, and nothing else. Flux
projects compile with no lib.dom and no Node/Bun types: flux-types is the only
thing telling TypeScript what exists, and nothing verifies parity
automatically yet.

A new `flux:*` module additionally registers in `plugins/mod.rs` (resolver +
loader) and in `BASE_CAPABILITIES` (or `GUI_CAPABILITIES`), and its `.d.ts`
is referenced from flux-types `index.d.ts`.

## Threading model

All JS of one runtime runs on one thread; `flux:isolate` spawns further
runtimes, each on its own thread with its own heap, reached by calls whose
arguments and results are `forge::Value` copies (see `forge_plugins/isolate.rs`).
Within a runtime the
rules below hold unchanged. JS values (`Function`, `Object`, `Value`, any
`'js`-bound handle) are `!Send`; a future that touches one must be spawned
with `ctx.spawn`, which runs it on the JS executor. `tokio::spawn` is only for
pure native work whose future is `Send`; its results come back to JS by
resolving a `Promised` or via a channel a `ctx.spawn` task drains. The one way
into the engine from another thread is `ExecHandle::exec`, which queues a
closure the run loop executes with `Ctx` in hand (see `alloy_plugins/events.rs` for the
pattern at scale).

## Ctx and the `'js` lifetime

A helper that builds and returns a `'js`-bound rquickjs value (`Object`, `Value`,
`Function`, `Array`, a `Class` instance) takes `Ctx<'js>` BY VALUE and returns
`...<'js>`, so the result's lifetime is the context's `'js`. Taking `&Ctx<'js>`
instead ties the result to the borrow, and since `Object` (and friends) is
invariant over `'js`, it will not unify with the caller's `'js` ("lifetime may
not live long enough"). See `build_file`, `build_dir`, `serve_impl`.

A plain fn item (like `build_file`) passed to `Function::new` gets the
`for<'js> Fn(Ctx<'js>) -> Result<Object<'js>>` HRTB for free. A CAPTURING
closure (needed when you must hold extra state) does NOT infer it - again
because `Object` is invariant over `'js` - and fails with "lifetime may not live
long enough". Force the HRTB with a coercion helper:

    fn object_builder<F>(f: F) -> F
    where F: for<'js> Fn(Ctx<'js>) -> rquickjs::Result<Object<'js>> { f }

    Function::new(ctx.clone(), object_builder(move |ctx| build_child(ctx, &spec)))

Do not put an explicit `-> rquickjs::Result<Object<'_>>` on the closure; that
pins two separate anonymous lifetimes and fails regardless. See
`flux:subprocess` `spawn` for the worked example.

## Persistent handles and classes

Never store a `Persistent` inside an rquickjs class. The class finalizer that
would release it runs during `JS_FreeRuntime`, after userdata is cleared, and
trips QuickJS's shutdown assertion (`gc_obj_list` not empty). Keep Persistents
in a context-userdata registry keyed by an id, and have the class hold ONLY
the id - a clone of the registry Rc kept in the class pins the Persistents
just as fatally. Userdata drops with the context, before the runtime is
freed, so everything releases in order. See `WasmHandlers` (flux:wasm) for the
worked pattern.

The same holds for `Function::new` closures that stay reachable from JS at
teardown (a method set on a long-lived object): a captured `Object`/`Value`
is released by the closure's finalizer, too late, and trips the same
assertion. Capture only Rust state; reach the object through `This`. See
`attach_iterator` (flux:isolate), where `[Symbol.asyncIterator]` returns
`this` instead of a captured iterator.

## Async results and errors

Fallible async work returns a `Promised` future whose `Output` is
`JsResult<T>` (from `crate::plugins::js_error`), wrapping a `Result<T, String>`.
The error message becomes a clean JS `Error` inside `JsResult`'s `IntoJs`.
An error with a class of its own implements `ThrowJs` and travels as the `E` of
`JsResult<T, E>`; `with_hold` and `writable_to` take it, and
`byte_stream_readable_with` takes the function that throws a failed read.

Why not return `rquickjs::Error` from the future: a `Promised` future cannot
capture `Ctx` (the future outlives the closure's borrow), and
`rquickjs::Error::Io` renders to JS as `IO Error: ...`. Converting in `into_js`
runs on the JS thread with `ctx` in hand, so the rejection is a plain `Error`.

- Sync argument validation (where you already hold `Ctx`) throws directly with
  `Exception::throw_message(&ctx, msg)`.
- Hold the engine while the async op lasts, with a `PendingOps` hold
  (`pending.rs`), released when it is dropped. A hold has a class and names
  its kind: `in_flight("fetch")` for work that completes by itself (what
  `settle` waits for), `standing("server")` for what lasts until its owner
  or the outside world ends it (a listener, an open socket, a read waiting
  on a peer, a running child, a timer). Take it where the work is started,
  before the future is built, not inside it; `with_in_flight` and
  `with_standing` (`marshal.rs`) do both for a plain fallible future. A new
  async binding decides its class by one question: does it end without
  anyone else acting? Work that waits for an answer of the app is standing
  meanwhile, and in flight again from the job that settles the answer on
  (`on_settled`), not from the next poll of its task: a `settle` can end
  between the two. See `LoginHold` in `forge_plugins/ssh.rs`.

## Never panic on JS input

rquickjs does not catch panics in callbacks: a panic unwinds through QuickJS
and aborts the whole process. Anything a script can pass is untrusted input -
validate and throw (`Exception::throw_message`) or return `Err`, never
`panic!`/`expect` on it. `expect` is for infallible init-time work (building
registration objects, storing userdata), not for decoding values that arrived
from JS.

## Awaiting a JS promise natively

A JS-returned promise read through `MaybePromise`/`into_future` counts as
handled from the first poll on: `PromiseFuture::poll` attaches a reaction to
a pending promise, and rquickjs marks a rejected one as handled when it reads
the result. A promise that is polled in the turn that made it needs nothing.

Call `mark_observed` (`plugins/marshal.rs`) when the first poll can come after
the turn ends, or not at all: the future waits behind other work, or is
dropped in a `select`. Until then QuickJS's unhandled-rejection tracker
reports a rejection you are about to handle as if nobody looked at it. The
handler it attaches is a real no-op function - NOT `undefined`, since
`.then(_, undefined)` yields a derived promise that re-rejects with the same
reason and is itself unhandled.

## Fire-and-forget callbacks

When Rust invokes a JS callback with no JS caller above it (timers, event
listeners, rAF), report a throw with `report_uncaught` (`crate::logger`): it
pulls the pending exception off the context so the message and stack reach
the log instead of a bare "Exception generated by QuickJS". Never discard the
`Err` - that swallows the user's exception silently. A caught JS value goes
to `report_uncaught_value`. Both fire the global's cancelable `error` event
first (`event_target::dispatch_error`); only an error no listener cancelled
reaches the log and the host's `on_uncaught` hook.