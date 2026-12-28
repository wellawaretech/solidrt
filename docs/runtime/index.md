---
nav: Runtime
---

# Flux

Flux is the JavaScript runtime below SolidRT. It is QuickJS and a set of
capability modules. It is small, and you can embed it in other programs.
It has the same function that Bun or Deno have in other environments. It
is a general-purpose runtime. SolidRT uses it to run a UI, but no part of
Flux is specific to UI. It can also run a server, a build script or a
command-line tool.

A Flux script builds this site.

## Two types of API

The web-standard APIs are global. They have the names and the shapes that
you know from the web:

- `fetch`, `Request`, `Response` and `Headers`.
- `Blob`, `File` and `FormData`.
- `ReadableStream`, `WritableStream` and `TransformStream`.
- `CompressionStream` and `DecompressionStream`.
- `console`.
- `setTimeout`, `setInterval`, `setImmediate`, `requestIdleCallback` and
  `queueMicrotask`.
- `performance`.
- `WebSocket`.
- `TextEncoder` and `TextDecoder`, with `TextEncoderStream` and
  `TextDecoderStream`.
- `atob` and `btoa`.
- `crypto`, with `getRandomValues`, `randomUUID` and `subtle` (`digest`,
  `generateKey`, `importKey`, `exportKey`, `sign` and `verify`). `Crypto`,
  `SubtleCrypto` and `CryptoKey` are their classes.
- `URL` and `URLSearchParams`.
- `AbortController` and `AbortSignal`.
- `Event`, `EventTarget` and `CustomEvent`, with `MessageEvent`,
  `CloseEvent`, `ErrorEvent` and `PromiseRejectionEvent`. The global
  object is an `EventTarget` too.
- `DOMException` and `reportError`.
- `navigator`, with `navigator.languages` and `navigator.language`: the
  locales of the user, as BCP 47 tags. It also has `navigator.share`:
  the share sheet of the platform. Only Android has a share sheet for
  now. `Flux.availability("share")` tells if this platform has it.

`Intl` has one locale: en-US. The locale `en` uses the same data. A
request for a different locale gives en-US. `Intl` has two parts:

- `Intl.DateTimeFormat`: dates and times in the Gregorian calendar. It
  knows all time zones of the IANA database. It uses the time zone
  database of the device. If the device has no time zone database, it
  uses the copy in the runtime. It has `format`, `formatToParts`,
  `resolvedOptions` and `supportedLocalesOf`.
- `Intl.getCanonicalLocales`.

All other parts of `Intl` are not there, on purpose. These include
`Intl.NumberFormat`, `Intl.PluralRules`, `Intl.ListFormat`,
`Intl.Locale`, `Intl.Collator`, `Intl.supportedValuesOf` and
`formatRange`. An app that needs one of them bundles a polyfill. It loads
the polyfill before the code that uses it. These parts are not there in
the player either, so an app shows the error on its first run. An option
that flux does not have (for example `hourCycle: "h24"`) causes a
`RangeError`.

The `toLocaleString` methods of `Date`, `Number`, `BigInt` and the
arrays do not use `Intl`. Also `toLocaleDateString` and
`toLocaleTimeString` do not use it. These methods do not use their
`locales` and `options` arguments. Thus they do not use a `timeZone`
option. To show a time in a different time zone, use
`Intl.DateTimeFormat` with the `timeZone` option. `localeCompare` does
not use its `locales` and `options` arguments.

`Intl` and `Date` use the same time zone. `Intl` gets the offsets of
this zone from the same function that `Date` uses. On Linux, macOS, iOS
and Android, the `TZ` variable comes first. If the system zone changes
while the app runs, `Intl` and `Date` stay together. On Linux, both keep
the zone that they read first, and `Intl` keeps its name. `packages/flux-types/README.md` has
the full list of the parts that are there and the parts that are not
there.

`fetch` follows a redirect, up to 20 redirects. The `redirect` option
changes this: `"error"` rejects the fetch, and `"manual"` gives the
redirect response. A read of a full body (`text()`, `json()`, `bytes()`
or `arrayBuffer()`) stops at 64 MiB and rejects. To set a different
limit, give `{ maxBytes }` to the read. To read a larger body, read
`body` as a stream.

A `Blob` or a `FormData` is a body for `fetch`. Flux sends it with a
`Content-Length`. A `FormData` goes as `multipart/form-data`. To upload a
file from the disk, get a `File` with `file(path).blob()`. Flux reads the
bytes of the file while it sends them. The bytes do not go through
JavaScript. If the file changes after `blob()`, the upload fails with a
`NotReadableError`.

`blob()` and `formData()` read a body back. `formData()` reads
`multipart/form-data` and `application/x-www-form-urlencoded`. It stops
at 64 MiB and at 1000 entries, and rejects. To set different limits, give
`{ maxBytes, maxParts }` to the read.

A `WebSocket` gives a text message as a string. It gives a binary
message as a `Blob`. To get an `ArrayBuffer` instead, set `binaryType` to
`"arraybuffer"`. `send` takes a string, an `ArrayBuffer`, a view of an
`ArrayBuffer`, or a `Blob`. Flux sends the messages in the order of the
calls. Flux reads a `Blob` from the disk when its turn comes. `close()`
sends the queued messages first, then the close frame. A `Blob` of
more than 64 MiB fails the connection. A received message of more than 64
MiB fails the connection too. A send fails the connection also
when `bufferedAmount` becomes more than 256 MiB. Then the socket gets an
`error` event and a `close` event.

All other APIs are explicit imports of `flux:*` modules. Each capability
has a name. A program gets a capability only when it imports it:

```js
import { file, dir } from "flux:fs"
import { serve } from "flux:http"

let config = await file("config.json").json()

serve({
  port: 3000,
  routes: {
    "/hello/:name": (req) => `Hello, ${req.params.name}`,
  },
})
```

## Modules

| Module | What it does |
| --- | --- |
| `flux:fs` | Files, directories, canonical paths, the files that match a glob pattern, and the removal of a directory tree (`rm`). |
| `flux:path` | Join paths, check if a path contains a different path, split a path (`basename` / `dirname` / `extname`), find the path from one location to a different location, and match glob patterns. |
| `flux:http` | HTTP and WebSocket servers, with routing. |
| `flux:net` | TCP and UDP sockets, and TLS sockets with the `tls` capability. |
| `flux:p2p` | Direct peer-to-peer connections, with no server between the peers. |
| `flux:ssh` | Log in to a different computer: run programs there, with their input and output as streams, open a terminal, and connect through it. Refer to [SSH](/runtime/ssh/). |
| `flux:discovery` | Announce a service on the local network, and find the services that are there. `Flux.availability("discovery")` tells if this device can do it. Refer to [Services on the local network](#services-on-the-local-network). |
| `flux:sqlite` | SQLite. It runs on its own thread. |
| `flux:subprocess` | Start and control processes. |
| `flux:process` | Arguments, environment, platform, executable path, memory usage, garbage collection, signal handlers, a check if a process runs, and `exit`. |
| `flux:tty` | Read lines or key presses from the terminal, and set its raw mode. |
| `flux:wasm` | Run WebAssembly modules. A build has one of two engines. wasmi is an interpreter, and it runs on all targets. On compute, it is 4x to 88x faster than JavaScript. wasmtime (the `wasm-native` feature) compiles a module to machine code. On compute, it is 18x to 960x faster than JavaScript. |
| `flux:isolate` | Run a module on its own thread, and call it as an object. |
| `flux:link` | Open a link in the app of the platform that handles it: a browser, the mail app, a store. `Flux.availability("link")` tells if this platform has an opener. |
| `flux:haptics` | Give touch feedback on the haptic actuator of the device. The app names the event, for example `toggleOn`, `error` or `impact`. The platform plays its own effect for that event and obeys the settings of the user. Where nothing plays, a call does nothing. `Flux.availability("haptics")` tells if this device has an actuator. |
| `flux:wake` | Wake the app at a time, one time or again and again. The background entry gets the `wake` event when the time comes. `Flux.availability("wake")` tells if this platform has scheduled wakes. |
| `flux:notify` | Show a notification to the user, now or at a time, one time or again and again. A tap on it gets to the app as the `wake` event. `Flux.availability("notify")` tells if this platform shows notifications. |
| `flux:image` | Decode and encode images. Transcode and encode compressed textures (KTX2). |
| `flux:svg` | Parse an SVG document into draw data. |
| `flux:test` | Tests for a flux program: `test` and `expect`. Only the `flux` binary has this module. It runs a test file with `--test`, and each test runs in its own engine. `sol test` runs on this module. |

A GUI build of Flux adds the device modules and the rendering modules.
SolidRT runs on a GUI build. These are the modules that it adds:

- `flux:rendertree`: the native tree that `@solidrt/core` controls.
- `flux:gpu`: textures, shaders and draw targets.
- `flux:spatial`: a native transform hierarchy that supplies draw entries.
- `flux:camera`, `flux:microphone`, `flux:audio` and `flux:video`.
- `flux:font`: the glyph engine. The shaper of the runtime shapes a
  registered font. The engine rasterizes the glyphs into an atlas texture,
  and a consumer draws from that texture.
- `flux:dialog`: the open, save and folder pickers of the platform. The
  pickers resolve to `flux:fs` handles. `Flux.availability("dialog")`
  tells if this platform can show a picker.

A GUI build also adds `navigator.clipboard` and `ClipboardItem`, because
the clipboard needs a windowing platform. `readText` and `writeText` copy
and paste text. `read` and `write` copy and paste a PNG image.
`Flux.availability("clipboard-image")` tells if this platform can copy
and paste an image.

The `create*` primitives in Core add reactivity to these modules. The
modules are the imperative layer below the primitives.

When a standard exists, Flux uses the names of the standard. But Flux
makes the semantics simpler: it gives what one known application needs,
not what the full web needs. The documentation tells you about each
simplification. Flux does not hide them.

## Uncaught errors

An error that no code catches goes to the global object first. A throw
in a listener, a timer or a different callback fires an `error` event on
`globalThis`. A throw at the top level of the program does the same, and
so does `reportError(value)`. A listener can call `preventDefault()` on
the event. Then the error is handled: the runtime does not log it, and
the host does not see it. When no listener cancels the event, the
runtime logs the error and tells the host. The host can show an error
screen, or a test can fail.

A promise that rejects with no handler goes to the global object too.
When no job waits, the runtime fires an `unhandledrejection` event for
each of these promises, in the order that they rejected. This occurs
also while a timer, a server or a socket stays open. A listener can call
`preventDefault()` on the event. Then the runtime does not log the
rejection, and the host does not see it. When the promise gets a handler
later, the runtime fires a `rejectionhandled` event.

## Native code

Some code needs more than the JavaScript interpreter. There are two routes
for that code, and the sandbox decides which route to use:

- `flux:wasm`, for portable compute. One `.wasm` module has the same bytes
  on all targets, and it runs in a sandbox. A proven C, C++ or Rust library
  that has a wasm build runs here. You do not have to port it.
- A custom runtime, for code that uses a native library, a platform SDK or
  engine state. A custom runtime is your own build of the runtime. It
  registers your module next to the built-in modules. You make one build
  for each target where the app runs. The app stays a usual portable
  `.solapp`. Only the runtime below it is different.

[Performance](/guides/performance/) shows where the other types of work
belong.

On purpose, app code cannot load a shared library. A shared library is
specific to one platform. Thus, the app payload would also be specific to
one platform. Also, on Android, the only native code that can run is the
code in the APK. Thus, the library must be part of a build anyway.

### A custom runtime

The runtime is a set of Rust crates. The stock `solidrt` binary is one call
into `lattice`, the crate that binds these crates together. A custom
runtime is a cargo project, `runtime/`, next to the app. It makes the same
call with its modules. `sol init` writes this project:

```sh
sol init my-app --runtime   # a new app with its runtime
sol init --runtime          # a runtime added to the app in the current folder
```

It writes only files that belong to the project:

```
runtime/
  Makefile              one line: include ../node_modules/@solidrt/cli/runtime/runtime.mk
  Cargo.toml            the crate, its two binaries, lattice at the release tag
  Cargo.lock            the release's, settled by the first build; commit it
  src/lib.rs            modules(), fonts() and program(): the modules, the fonts, the embedded screens
  src/hello.rs          runtime:hello, the starter module (hello(): string)
  src/bin/solidrt.rs    the production runtime: lattice::main(program())
  src/bin/solidrt-go.rs the player, the same program behind the `go` feature
  types/hello.d.ts      declare module "runtime:hello", included by tsconfig.json
tests/runtime.test.tsx  imports runtime:hello; runs on the app's own player
```

It also writes `"solidrt": { "runtime": "runtime/dist" }` in package.json.
`sol run`, `sol test`, `sol pack` and `sol android` get the app runtime
from this folder.

The one line in the Makefile is the full build. All other parts of the
build, except the crate, come from the `@solidrt/cli` package and change
with it. Thus, to upgrade, change these items to the new version together:

- The lattice tag.
- The `@solidrt` packages.
- The Solid pins in package.json: solid-js and the two @solidjs packages,
  which `sol init` writes.

No file that `sol init` wrote becomes out of date. Then use these
commands:

```sh
make -C runtime           # the player and the runtime for this host
make -C runtime android   # the player and runtime .so for ANDROID_ABI (arm64-v8a)
make -C runtime help      # every goal and flag
```

Each goal is one cargo build, or one `cargo ndk` run for Android. The goal
puts the result into `runtime/dist/`, in the layout that sol reads:

```
dist/<platform>/solidrt-go, solidrt     platform: linux-x64-gnu, linux-arm64-gnu,
                                        darwin-arm64, win32-x64-msvc (the npm
                                        platform package name, not the Rust triple)
dist/android/<abi>/libmain.so           the player .so, with libSDL3.so (and
                                        libc++_shared.so when a staged lib links it)
dist/android-runtime/<abi>/libmain.so   the runtime .so, the same beside it
dist/fonts.txt                          the aliases of the program's font set, one per
                                        line (`solidrt --fonts`), written by the host goals
```

On Windows and macOS, the build copies the ANGLE libraries from the
platform package next to the binaries.

On Android, you do not supply the APKs. Sol makes them from the stock
APKs, and puts each `.so` file from the folder into them. Thus, a module
can bring its own shared library, for example a C++ library or a vendor
SDK. Put the library in the folder, and it goes into the APK. The build
puts the C++ runtime of the NDK, `libc++_shared.so`, into the folder only
when a staged library links it. All C++ modules link it.

Each staged library must have a 16 KB page alignment, because Android 15
and later refuse other libraries. The build links each library with this
alignment and checks the result. Sol checks again before it makes an APK.

On the device, the derived player is a separate app, `<appId>.player`,
with the label "<displayName> Player". Thus, it installs next to the stock
Player and next to the players of your other projects. It does not replace
them. It also has a name that is different from your packed app. Thus, the
`"appId"` in package.json must be an Android application id, in
reverse-DNS format (`com.example.app`). Without this id, sol does not make
the player. On the desktop, no step needs this id. The derived runner
keeps the stock placeholders. `sol pack --apk` replaces them with the
values of the app.

If you did not build a target, sol uses the stock binary for that target
and shows a notice. This is possible only if the app imports none of your
modules. When the bundle imports a `runtime:*` module, a missing binary for
the target is an error. The error gives the path where sol looked for the
binary. `sol run`, `sol test`, `sol pack` and `sol android` all give this
error, because the stock binary would fail at that import.

The lattice tag in Cargo.toml and the `@solidrt` packages of the app have
the same version. The runtime embeds two screens: the player and the
failure screen (`apps/player` in the checkout). At release, these screens
go into the `@solidrt/cli` package, under `player/`, for the runtime of
that release. `lib.rs` includes them from there. If the tag is different
from the installed `@solidrt/cli`, the build stops and gives the two
versions. Thus, you cannot do only half of an upgrade. `lattice::VERSION`
is that tag. The client reports it, and each log line contains it.

#### The fonts

The runtime contains the start set of fonts for each app on it. The player
and a packed app both register these fonts. The `solidrt.fonts` map of an
app goes on top of them:

- A file replaces the font under its alias, or adds a font.
- An array of files is one family under one alias. `fontWeight`,
  `fontStyle` and `fontStretch` select the file, as CSS font matching
  does.
- `false` removes a font.

`sol pack` includes only the files that the app binds. The stock set is
Noto Sans, Noto Serif and Noto Sans Mono, under the role aliases `sans`,
`serif` and `mono`. Lattice gives each stock face as a static:
`lattice::fonts::NOTO_SANS`, `NOTO_SERIF` and `NOTO_SANS_MONO`. `fonts()`
in `lib.rs` lists the set, one face on each line. The binary contains only
the faces in this list. To change the set, edit the list:

```rust
// runtime/src/lib.rs
pub fn fonts() -> lattice::Fonts {
  lattice::Fonts::none()
    .with("sans", include_bytes!("../fonts/Brand.ttf"))      // the brand face is the default
    .with("serif", lattice::fonts::NOTO_SERIF)               // the stock serif
    .with("display", include_bytes!("../fonts/Display.ttf")) // selectable as fontFamily "display"
}
```

In this set, `mono` is not in the list. Thus the binary does not contain
Noto Sans Mono, and the mono role resolves like `sans`. In `fonts()`, each
alias has one face. `with` on an alias that is already in the set replaces
the face. For a family with many weights, use a variable font. If you
remove a role from the runtime, you also remove it for its apps. No step
adds a stock font back.

`false` in `solidrt.fonts` does not make the runtime smaller. It removes
the font from the set that the app registers, but the font stays in the
binary. To remove the bytes, remove the line in `fonts()`. When an app
removes or replaces a font that the runtime of the project contains,
`sol pack` gives a hint.

The host goals write the set to `dist/fonts.txt`. They get the set from
the binary that they staged (`solidrt --fonts` prints the aliases, one per
line). Sol reads this file:

- If the `solidrt.fonts` of an app sets `true` or `false` on an alias that
  the runtime does not bind, the command fails.
- `sol pack` reports the fonts that the app binds and the fonts that the
  runtime contains.

If this file is not there (because you did not build the runtime on this
host), sol accepts the alias. At startup, the runtime then tells which
fonts it registered. It also gives a warning for a dropped alias that it
did not bind.

#### Write a module

A module is an rquickjs `ModuleDef` (`lattice::flux::rquickjs`).
`modules()` registers it under a `runtime:*` name, on each engine that the
runtime builds:

```rust
// runtime/src/lib.rs
mod physics;

pub fn modules() -> lattice::Modules {
  lattice::Modules::new().add("runtime:physics", physics::PhysicsModule)
}
```

`runtime:` is the scheme of all modules that a runtime adds. `flux:` and
`sol:` are the schemes of the platform. Thus, the import shows who supplies
the module. Also, a built-in module that SolidRT adds later cannot have the
same name as your module. If several apps link a crate, the crate puts a
scope in its name, for example `runtime:acme/physics`. Thus, two crates
cannot use the same name.

The name after the scheme can contain lowercase letters, digits, `-`, `_`
and `.`, and a maximum of one `/`. `Modules::add` panics on these names:

- A name with other characters.
- A name with a platform scheme.
- A name that is already registered.

`Flux.capabilities` lists the module by its full name, here
`runtime:physics`. Thus, an app checks for it in the same way as for a
built-in module, and it cannot confuse the two. The dev client reports the
module to the dev server, together with the stock capabilities.

An app bundle does not resolve `runtime:*` imports. The runtime resolves
them, as it does for `flux:*` and `sol:*` imports. Thus, no build
configuration names your modules. If a test imports one of your modules,
`sol test` runs the test on the player of your runtime. Put the types of
the module in a `declare module "runtime:physics"` file in
`runtime/types/`.

lattice is the only dependency. It supplies rquickjs as
`lattice::flux::rquickjs`, with its macros, and tokio as
`lattice::flux::tokio`. Thus, the runtime does not pin these crates. The
macros find their crate by the name in your manifest. Your manifest has no
`rquickjs` line, thus you must give each macro the alias:

- Put `use lattice::flux::rquickjs;` one time in each module body.
- Then use `#[rquickjs::class(crate = "rquickjs")]`,
  `#[rquickjs::methods(crate = "rquickjs")]`,
  `#[rquickjs::function(crate = "rquickjs")]` and
  `#[rquickjs::module(crate = "rquickjs")]`.
- Use `#[qjs(crate = "rquickjs")]` below a
  `derive(Trace, JsLifetime, FromJs, IntoJs)`.

A `#[rquickjs::module]` body is a separate scope. It must have the `use`
line again. A function in it must also have the option, because the module
does not give the option to it. The module that the macro makes is
`js_<name>`. It is a `ModuleDef` for `Modules::add`.

Some modules must do work at the rate of the frames. Examples are a
physics world with a fixed timestep, or a device that you read one time
for each frame. Such a module registers a tick with
`lattice::flux::gui::frame::on_advance`. The tick runs each frame with the
app time, before the callbacks of the frame. Thus, the pause and the step
of the dev clock also control the tick, and a headless render replays it.
If the tick returns true, it demands the next frame, as an animation does
while it runs.

A module that uses the state of the renderer (for example a texture or a
camera) gets the alloy `Context` from
`lattice::flux::gui::alloy_context(ctx)`. It gets the alloy types through
`lattice::flux::alloy`.

A module that reads camera frames (for example for inference, hand
tracking or OCR) uses `camera_frame_tap(textureId)` to get a tap on the
open camera. The key is the texture id that the app has as `cam.texture`.
The module waits on the tap from its own thread:

- `wait_newer` gives the newest upright RGBA8 frame, with the capture
  timestamp from SDL.
- If the module is slower than the camera, it gets only the newest frame.
- The wait ends with `Closed` when the camera closes or the engine
  reloads.

A module can read microphone audio, for example for speech recognition or a
keyword spotter. It uses `microphone_tap(id)` to get its own reader on the
open session. The key is the id that the app has as the `id` of the
session. The module waits on the reader from its own thread:

- `wait` blocks until a chunk is in the buffer.
- `read_into` gives all the samples since the last read of this reader.
  Thus, the module and the `read()` of the app both get all the samples.
- If a reader is slower than the 10 s window of the session, it gets the
  number of samples that it lost.
- The wait ends with `Closed` when the session closes or the engine
  reloads.

A camera module sends its results with the frame tick, because a camera
that streams demands frames. A microphone does not demand frames. Thus, a
microphone module sends its results as an async iterable
(`attach_async_iterator`) or as a promise (`with_in_flight`). These wake JS
without a frame.

Bindings use the marshalling toolkit of flux, which `lattice::flux`
exports. The plugins of flux use the same toolkit:

- `bytes_of(&ctx, &array, "name")` gives the bytes of a JS buffer in
  place. `elements_of` gives the typed view, and `elements_mut_of` gives a
  view that you can write into. These are valid only during the call. When
  JS runs again, the buffer can change. Thus, copy the bytes that you must
  keep after the call. `elements_mut_of` is an `unsafe fn`: while its view
  lives, make sure that no other view of the same bytes exists and that no
  JS runs.
- `with_in_flight(&ctx, "name", future)` is the async binding. It returns
  the promise for a future of `Result<T, String>`. Until the future
  settles, the engine counts it as work in flight (a reload and the settle
  of the test host wait for it). An `Err` rejects the promise with its
  message.
- `with_standing` is the same, for a wait with no limit, for example a
  socket read. Nothing waits for it.
- `Step`, `iter_result` and `attach_async_iterator` make an object into a
  Rust-backed async iterable (`for await`).
- `string_opt` reads a field of an options object.
- `OptArg<T>` is an optional argument that accepts `undefined` as absent.

With `use lattice::flux;`, a binding has one of two shapes.
`lattice/examples/custom_runtime.rs` runs the two shapes:

```rust
/// checksum(bytes: Uint8Array): number
fn checksum<'js>(ctx: Ctx<'js>, bytes: TypedArray<'js, u8>) -> rquickjs::Result<f64> {
  let data = flux::bytes_of(&ctx, &bytes, "checksum")?;
  Ok(data.iter().map(|&b| b as u64).sum::<u64>() as f64)
}

/// digest(bytes: Uint8Array): Promise<number>, the sum on a thread of its own
fn digest<'js>(ctx: Ctx<'js>, bytes: TypedArray<'js, u8>) -> rquickjs::Result<impl IntoJs<'js>> {
  let data = flux::bytes_of(&ctx, &bytes, "digest")?.to_vec();
  Ok(flux::with_in_flight(&ctx, "digest", async move {
    let (send, recv) = flux::tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
      let _ = send.send(data.iter().map(|&b| b as u64).sum::<u64>());
    });
    recv.await.map(|sum| sum as f64).map_err(|_| "digest: the worker ended early".to_string())
  }))
}
```

Export a binding with `Function::new(ctx.clone(), checksum)`. The two
bindings are named functions on purpose. In rquickjs, a closure cannot
take both `Ctx<'_>` and a value parameter, because the lifetimes do not
unify. Thus, a binding with arguments must be a named generic function. A
binding with several arguments takes one options object (a `FromJs`
struct), not a parameter list.

A module that brings a native library must select its threads for that
library. On Android, a library built with `-fopenmp -static-openmp` has
its own libomp. Most prebuilt NDK inference libraries are of this
type. This libomp stops when the last thread that ran OpenMP ends. Then, if
a new thread starts OpenMP again, the libomp aborts (in
`__kmp_create_affinity_none_places`). Run such a library on one thread
that lives as long as the process. Do not use a thread for each job or for
each object.

#### Build the runtime

The build flags are the flags of the stock program
(`make -C runtime help`):

- `PROFILE` is `release` by default. This is the fast build. It keeps the
  symbols of the desktop binaries for the dev loop.
- `PROFILE=release-opt` is for a release build: fat LTO, one codegen unit,
  and stripped. This build takes much more time.
- `TEST=0` builds the player without the test host.

The build strips the Android libraries at all profiles. The reason is that
sol puts the libraries from the folder into the APK as they are.
The player `.so` goes from 70 MB to 52 MB. The symbols stay in `target/` for ndk-stack.

The capabilities are not flags. They are the cargo features of lattice,
which you select in the `Cargo.toml` of the runtime. The usual line that
`sol init` writes uses the default set of lattice. This is the set of the
stock runtime:

- `video`: playback.
- `video-encode`: recording, the `record` function of `flux:video`. It
  includes `video`. `Flux.availability("video-encode")` tells if the
  device has an encoder. The `codec` option of `record` selects VP9 or
  VP8. The default is VP9 when the device has a VP9 encoder, else VP8.
  The `codec` field of the recording tells which one the runtime took.
- `ktx2`: compressed textures.
- `http`: `fetch`, the `WebSocket` client, and `flux:http`, with TLS.
  Without it, an app cannot load an image or a video from a URL. It
  includes `tls`.
- `tls`: the TLS sockets of `flux:net` (`connectTls`, `startTls` and
  `listenTls`).
- `p2p`: `flux:p2p`, and the `p2p` option of `serve` in `flux:http`.
- `p2p-relay`: `serveRelay` of `flux:p2p`, the self-hosted relay.
- `wasm-native`: `flux:wasm` on wasmtime, which compiles a module to
  machine code. Some targets do not support wasmtime (armeabi-v7a, x86
  Android, iOS). On these targets, the build uses wasmi. `wasm` alone is
  wasmi, the interpreter, on all targets.
- `intl`: the `Intl` global for en-US. Without it, `Intl` is not there.
  The `toLocaleString` methods never use their arguments, with or
  without `intl`.
- `ssh`: `flux:ssh`, the SSH client. It adds approximately 3 MB to the
  runtime (1.3 MB with gzip).

A runtime that needs fewer capabilities changes the line. The line must
then name all the features that the runtime keeps:

```toml
lattice = { git = "...", tag = "v...", default-features = false, features = ["video", "wasm-native"] }
```

The player (`solidrt-go`) has all capabilities, independent of the list of
the runtime. Thus, during development, you do not see an import that a
reduced runtime does not have. You see the problem only on the device.
There, `Flux.capabilities` gives the correct list.

A release has four builds: the player and the runtime, for the host and
for Android. Each build compiles all of lattice. These are the times on a
laptop with eight parallel jobs:

- The player: 5 minutes.
- The runtime: 9 minutes. It has its own target dir, and it shares
  nothing.
- The Android player: 5.5 minutes. It shares the target dir of the desktop
  player, thus it gets the host-side crates from there.

After lattice is built, a change to only the module rebuilds in
approximately fifteen seconds. During development, set `GO_TARGET_DIR` and
`RUNTIME_TARGET_DIR` in a second project to use the cache of a project
that is already built. `make -C runtime clean` removes the `target/` and
`dist/` folders of the runtime.

These items belong to the checkout:

- The toolchain pin.
- The cargo configuration (the Android 16 KB page link flag, the rpaths,
  the profiles).
- The cmake toolchains for Android and MSVC.

The `@solidrt/cli` package contains them under `runtime/`, and the build
uses them from there:

- The Makefile sets `RUSTUP_TOOLCHAIN` from the pin. If the toolchain is
  not installed, rustup installs it. The Android goals also add their
  target.
- The Makefile gives the configuration to cargo with `--config`.
- The Makefile gives the cmake files to `cargo ndk`, with the NDK
  environment (`NDK_HOME`). The default is the newest NDK in
  `$ANDROID_HOME/ndk`, else `/opt/android-ndk`.

The project does not repeat these items. Only the editor does not use
make. The rust-analyzer of an IDE uses the default toolchain, unless the
project has its own `rust-toolchain.toml`. This file is a copy of the file
in the package.

The lock file is part of the project. `sol init` makes
`runtime/Cargo.lock` from the lock file of the release. The first build
adjusts it to the manifest of the runtime. When you commit it, it sets the
crates that a build on a different computer uses. The JavaScript engine is
one of these crates. When `CI` is set, the Makefile builds with
`--locked`. Use `LOCKED=1` to do this on all computers, or `LOCKED=0` to
stop it. Thus, if the lock file does not agree with `Cargo.toml`, the
build fails. It does not resolve the crates again.

The engine is important because `sol pack` compiles the app with its own
`fluxc`, and the runtime must load that bytecode. The host build writes
the fingerprint of the engine in `dist/engine.txt` (`solidrt --engine`).
`sol pack` refuses a runtime if its fingerprint is different from the
fingerprint of the compiler.

In the checkout, `runtime/` is the stock program. It is this crate with no
modules, and it has the same one-line Makefile.
`lattice/examples/custom_runtime.rs` is the smallest example of a module.
It has a tick, a bytes binding and an async binding. It runs as all custom
runtimes run.

## Capabilities, not platforms

Not all modules work on all platforms. For example, a headless Flux build
has no camera, microphone, audio or GPU. To find if a capability is
available, use its feature name. Do not guess from the OS:

```js
if (Flux.capabilities.includes("camera")) { /* ... */ }
```

`Flux.capabilities` holds build facts only. It holds the modules that
the build put into the runtime. It does not hold a name that the project does
not use: when `package.json` has `"uses": { "camera": false }`, the list
has no `camera`. The list is frozen. It does not change while the process
runs.

The list does not tell if a device or a service is there. It also does not
tell if the user gives permission. These are different questions. A name
in the list means that the module is present. It does not mean that each
call to the module succeeds.

To find if this platform has a facility, use `Flux.availability(name)`.
The names are `link`, `dialog`, `share`, `clipboard-image`, `haptics`,
`camera`, `microphone`, `audio`, `video-encode`, `wake`, `notify` and
`discovery`. A different name causes a `TypeError`. The value is one of three states:

- `"available"`: the platform has the facility. A call usually
  works.
- `"unavailable"`: a call cannot work on this platform. The call rejects
  with a `NotSupportedError`.
- `"unknown"`: the runtime cannot tell yet. A probe is not complete, or
  only a call can tell.

```js
if (Flux.availability("dialog") !== "unavailable") { /* show the button */ }
```

Show a feature when its state is not `"unavailable"`. Catch the
`NotSupportedError` of the call. A call corrects the state: after a call
fails because the facility is not there, the state is `"unavailable"`.
The state can change while the process runs. The sticky `availability`
event of `sol:events` sends all the states at start and after each
change. In a SolidRT app, `availability(name)` from `@solidrt/core` reads
the state and updates the UI when it changes.

To find if the user gives permission for a device, use
`Flux.permission(name)`. The names are `camera`, `microphone`,
`exact-wake`, `notify` and `alarm`. A different name, or a name that the project does not use,
causes a `TypeError`. The answer is `"granted"`, `"denied"` or `"prompt"`.
With `"prompt"`, the platform asks the user when the app opens the device.
There is no request call: the app asks when it opens the device. For
`exact-wake`, the answer is `"granted"` or `"denied"`, and an exact
`scheduleWake` asks. For `notify`, the first `notify` asks. For `alarm`,
the answer is `"granted"` or `"denied"`, and a `notify` of the alarm kind
asks. The
web has `navigator.permissions` for this question. Flux keeps the
names and the states of the web, but not the shape. The answer is one
synchronous read, as for `Flux.availability`. It is not a status object
with its own events. The sticky `permission` event of
`sol:events` sends all the states at start and after each change. In a
SolidRT app, `permission(name)` from `@solidrt/core` reads the state and
updates the UI when it changes.

## Run a program

The Flux binary runs a JavaScript file directly. To run TypeScript
sources, bundle them for the bare runtime:

```sh
sol bundle --flux src/main.ts   # -> dist/bundle/main.flux.js
sol pack --flux src/main.ts     # standalone executable
```

[Tools](/tools/) describes the two commands.

### Run with no window

An app can have a background entry (`solidrt.background` in
package.json): a TypeScript file over the flux modules, with no Solid and
no window. The runtime runs it in a JavaScript engine of its own when the
app gets a wake. The entry gets each wake as a `wake` event of
`sol:events`, with `reason` and `data`:

```ts
import { on } from "sol:events"
on("wake", ({ reason, data }) => console.log(reason, data))
```

Start the runtime with no window to run the background entry on the
desktop:

```sh
sol bundle --flux src/background.ts
solidrt --windowless --wake test --wake-data note=hello dist/bundle/background.flux.js
solidrt --windowless --wake test app.solapp
```

- Give a `.js` file to run that file as the background entry. Give a
  `.solapp` to run its background entry in the storage of the app.
- `--wake <reason>` sets the reason. The default is `command-line`.
- `--wake-data <key>=<value>` adds one item to `data`. You can use it more
  than one time.
- `--deadline <seconds>` sets the time limit. The default is 30 seconds.

The run ends when the engine has no more work, when the entry calls
`exit()` from `sol:app`, or at the time limit. The exit code
shows how the run ended:

| Exit code | Cause |
| --- | --- |
| 0 | The run ended on its own or with `exit()`. |
| 1 | An uncaught error occurred. |
| 2 | There is no background entry. |
| 3 | The run got to the time limit. |

On Android, an explicit broadcast to `com.solidrt.app.SolidRTReceiver`
wakes the app. If the app is not open, the background entry runs with no
window. If the app is open, the background entry runs beside the window,
and the app gets the same `wake` event as a notification. The app runs one windowless run at a
time. If a broadcast arrives while a windowless run is going, the app
refuses it, and the sender must send it again. The scheduled wakes of the
app do not use this receiver. They use
`com.solidrt.app.SolidRTWakeReceiver`, which only the system and the app
can reach.

#### Scheduled wakes

A scheduled wake runs the app at a time. Set it with `scheduleWake` from
`flux:wake`:

```ts
import { scheduleWake } from "flux:wake"
await scheduleWake("daily-sync", { at: Date.now() + HOUR, every: DAY, data: "sync" })
```

```ts
import { on } from "sol:events"
on("wake", (wake) => {
  if (wake.action !== undefined) return // a notification, see below
  if (wake.id !== undefined) console.log(wake.id, wake.at, wake.data)
})
```

- `at` is the time in milliseconds since the epoch.
- `every` repeats the wake. The next time is the last time plus whole
  periods. The app does not get the periods that went by while it did not
  run.
- A second `scheduleWake` with the same id replaces the wake.
- `cancelWake(id)` removes the wake. `scheduledWakes()` gives all the
  scheduled wakes.

When the time comes, the background entry runs. It gets one `wake` event
with the reason `schedule` for each time that came, with `id`, `at` and
`data`. Only these events and the events of a notification have an `id`.
Only the runtime can use the reason `schedule`. It refuses
`--wake schedule` and other wakes with this reason.
The wakes come after the top level of the background entry has run. Thus,
a top level that waits for a long operation also delays the wakes. If the app is open, the window also gets these events. If the app
has no background entry, the window gets them.

On Android, the system starts the app at the time, also when the app is
closed. Android calls a scheduled wake an alarm. After a restart of the
device, the runtime sets the wakes again. On the desktop, no system
service starts the app. A scheduled wake occurs only while the runtime
runs. A wake that did not occur at its time comes when the app starts
again. Such a wake keeps its first `at`, so the app can see that it is
late.

A scheduled wake can occur some minutes late. To wake at the exact time,
set `exact: true`. On Android 12 and later, this needs the `exact-wake`
permission. Set `"exact-wake": true` in `uses`, because it is off by
default. If the user did not give the permission, `scheduleWake` opens the
settings of the device. The record that `scheduleWake` gives back has
`exact: false` when the platform did not set the wake as exact.

#### Notifications

A notification is a message that the platform shows to the user for the
app. Show it with `notify` from `flux:notify`:

```ts
import { notify } from "flux:notify"
await notify("standup", {
  title: "Standup",
  body: "In five minutes",
  at: Date.now() + HOUR,
  every: DAY,
  actions: [{ id: "snooze", label: "Snooze" }],
})
```

- Without `at`, the platform shows the notification immediately.
- `at` is the time in milliseconds since the epoch. `every` repeats the
  notification, as for a scheduled wake. `every` needs `at`.
- A second `notify` with the same id replaces the notification. If the
  platform shows it, the platform changes it.
- `cancelNotification(id)` removes the notification. It also removes the
  notification from the screen. `notifications()` gives the
  notifications that wait for their time. A notification that the
  platform shows is not in this list.
- `sound` is `"default"`, `"alarm"` or `"none"`.
- `actions` adds buttons, three or fewer.
- `quiet: true` stops the notification when the app is in the
  foreground at its time. Only Android and iOS tell the runtime about the
  foreground. On the desktop, `quiet` has no effect. For the same result,
  do not call `notify` when the window has the focus.

When the user taps the notification, the app gets a `wake` event with the
reason `notify`, the `id` of the notification, and `action`. `action` is
`null` for a tap on the text. For a button, `action` is the id of the
button. Only the runtime can use the reason `notify`.

```ts
import { on } from "sol:events"
on("wake", (wake) => {
  if (wake.action !== undefined) console.log(wake.id, wake.action)
})
```

On Android, a tap on the text starts the window. A button runs the
background entry with no window. To start the window for a button, set
`opens: true` on the button. On Android 13 and later, the app needs the
`notify` permission. The first `notify` asks the user. If the user
refuses, `notify` rejects with a `NotAllowedError`. A notification with
`at` occurs also when the app is closed and after a restart of the device.
On the desktop, the app shows a notification only while the runtime runs.
A notification that did not occur at its time occurs when the app starts
again. On Linux, the app needs a notification server on the session bus.
Windows, macOS and iOS do not show notifications yet.

`kind: "alarm"` makes an alarm clock. At the time, Android shows the
window on the lock screen and plays the alarm sound, also in silent mode.
The app shows its alarm screen when it gets the `wake` event.
`cancelNotification(id)` stops the sound. An alarm needs two permissions:
`alarm` (to show the window on the lock screen) and `exact-wake`. Set
`"alarm": true` and `"exact-wake": true` in `uses`, because they are off by
default. If the user did not give the `alarm` permission, `notify` shows a
usual notification and opens the settings of the device. The record that
`notify` gives back has `kind: "notification"` when the platform does not
show an alarm. The desktop has no alarms.

#### Services on the local network

An app can announce a service on the local network, and find the services
that other devices announce. This is DNS-SD, also called Bonjour. The
runtime uses the service that the platform has for this. `flux:discovery`
has the functions.

First, name the types of your services in `package.json`:

```json
"solidrt": { "discovery": ["_mygame._tcp"] }
```

A type is an underscore, a name of 1 to 15 letters, digits and hyphens, and
`._tcp` or `._udp`. iOS and macOS show an app only the types that it names.
Thus, the runtime rejects a different type on all platforms, with a
`NotSupportedError`. Without the key, `Flux.availability("discovery")` is
`"unavailable"`.

Announce a service when its server listens:

```ts
import { advertise } from "flux:discovery"
let advertisement = await advertise({ type: "_mygame._tcp", port, txt: { level: "3" } })
```

- Without `name`, the service has the name of the device.
- Windows cannot announce each name. It changes a `.` to a `-`. It changes a
  name with a character that is not ASCII to lower case.
- When a different service has the name, the platform changes the name of
  your service. Read `advertisement.name` to get the name that it has. The
  name can also change later: `advertisement.onRename(callback)` tells you.
  On Windows, a service keeps the name that it started with.
- `advertisement.close()` removes the service. The runtime also removes it
  when the app stops or reloads.

Find the services of a type:

```ts
import { browse } from "flux:discovery"
let browser = await browse("_mygame._tcp")
for await (let { kind, service } of browser) {
  console.log(kind, service.name, service.addresses[0], service.port)
}
```

- `kind` is `"found"`, `"changed"` or `"lost"`. The loop starts with a
  `"found"` for each service that is there.
- `browser.services` is the list of the services that are there now.
- `browser.close()` stops the browser and ends the loop.
- The browser follows a maximum of 256 names. More names wait until one of
  these is gone. To change the maximum, use the option `maxServices`.
- On iOS and macOS, the user can refuse access to the local network. Then
  the loop throws a `NotAllowedError`.
- The browser also finds the service of the app itself. To ignore it,
  compare `service.name` with `advertisement.name`.
- A device that loses its power or its network does not tell the other
  devices. Its services can stay in the list for more than an hour. Thus,
  an app must accept that a connection fails.
- Any device can announce any name. Do not trust the name or the `txt` of a
  service, and let the user select the service.

On Linux, the app needs the Avahi daemon, version 0.8 or later. When the
daemon does not run, a call rejects with a `NotSupportedError`. On Android 13
and earlier, a service has one address, and a change of a service can take 15
seconds to get to the app. In `sol test`, nothing goes to the network: a browser finds
the services of the same test only.

## Reference

The reference has one page for each declaration file. The pages are in
four groups:

- [Modules](/runtime/modules/): the `flux:*` capabilities.
- [Standards](/runtime/standards/): the web-standard globals.
- [GUI](/runtime/gui/): the render tree, the devices and the GPU surface.
- [Lattice](/runtime/lattice/): the `sol:*` modules, which only a SolidRT
  app gets.

The pages show the declarations. `@solidrt/flux-types` has a doc comment on
each member. Thus, the text that your editor shows on hover is also the
text of this reference.
