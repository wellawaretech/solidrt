# FAQ

## Is it a web view, like Electron?

No. There is no browser inside SolidRT: no HTML, no CSS, no DOM, and no Chromium to ship. The interface is a tree of native elements that SolidRT's own renderer draws on the GPU, and your JavaScript drives that tree through SolidJS. An application is one process, so there is no IPC between the interface and the system: components import the runtime modules and call them directly.

## How does it compare to React Native and Flutter?

Like React Native, you write the application in JavaScript or TypeScript. Unlike React Native, SolidRT does not map your components onto each platform's native widgets. It draws everything itself, so an application looks and behaves the same everywhere.

Like Flutter, SolidRT owns its renderer. Unlike Flutter, the application is JavaScript on a native runtime instead of compiled Dart, and every capability (HTTP, SQLite, camera, video, peer-to-peer, ...) is built into that runtime, the same on every platform, instead of coming from a plugin per platform. 2D, 3D and shaders live in the same tree as the interface.

## Can I use HTML, CSS or npm packages?

Not HTML or CSS. The elements combine parts of HTML, SVG and canvas, the layout is flexbox and a subset of CSS grid with the CSS prop names, and styling is props on elements, not stylesheets.

npm packages that use only standard JavaScript and the web APIs (such as `fetch`) work as usual. Packages that need the browser DOM do not, because there is no `document`, and neither do packages that need Node's built-in modules (`fs`, `path`, `crypto`, `Buffer`). The runtime has its own modules for those jobs, such as `flux:fs` and `flux:subprocess`.

## Isn't interpreted JavaScript slow?

Running plain JavaScript, yes: SolidRT runs your application on QuickJS, an interpreter with no JIT, and a JIT engine such as V8 runs the same compute-heavy code many times faster. But in a SolidRT application, JavaScript is rarely where the time goes.

- **The heavy work is native.** The render tree, layout, text shaping, compositing and hit testing are Rust, and so are HTTP, SQLite, media decoding and encoding, and every other capability. JavaScript describes what should happen, and the runtime carries it out.
- **Reactivity is fine-grained.** In SolidJS, a change updates only the nodes that depend on it, with no virtual DOM to diff. The JavaScript work per frame stays small.
- **Raw compute has a fast path.** Vertex and fragment shaders run per-pixel and per-vertex work on the GPU. WebAssembly is compiled to machine code on desktop and 64-bit Android. And a [runtime of your own](README.md#built-to-grow) adds native Rust modules when even that is not enough.
- **JavaScript runs in parallel.** Spin up isolates: each one runs a module on its own thread, and you call its exports as async functions or consume an async generator. Several isolates use several cores, and the UI thread stays free to render.

The interpreter also brings real advantages: it starts fast, uses little memory, and runs the same on every platform, including the ones that forbid a JIT.

## Why is the executable so large?

Because everything is built in. The stock runtime is around 70 MB stripped, and it carries every capability an application can reach: a WebAssembly compiler, video and audio codecs, SQLite, a TLS stack, an SSH client, peer-to-peer networking, and image, SVG and barcode decoders, on top of the renderer and the JavaScript engine. Nothing is a plugin you install per platform.

If your application does not need all of that, a [runtime of your own](README.md#built-to-grow) builds in only the features it uses, and gives a smaller binary.

## Do I need to know Rust?

No. An application is TypeScript and SolidJS, and the stock runtime comes prebuilt with the CLI. Rust only comes in when you build a runtime of your own, to add native modules or to leave features out.

## Do I need the Android SDK?

No. To run your app on an Android device during development, `bun run android` needs only adb, from Android Platform Tools. The CLI looks for adb on your PATH and in your Android SDK, if you have one. If it finds none, it offers to download Google's platform-tools (about 15 MB) into `~/.solidrt`.

To ship, `bun run pack --apk` builds an APK on any platform, with no Android SDK and no Gradle. It signs the APK with a development key, which is enough to sideload it. Google Play needs an Android App Bundle signed with your own key, and `sol pack` does not make one yet.

## Do I need an AI agent?

No. `bun run dev` gives you the live application on every connected device, with or without an agent. But the workflow is built for one: an agent sees the live application over MCP, drives it with real input, and steps it frame by frame. See [Developing with an agent](README.md#developing-with-an-agent).

## What does it run on?

- Windows x64
- macOS on Apple silicon
- Linux x64 and arm64 (glibc)
- Android 8.0 and later: arm64, 32-bit arm and x86_64

The graphics requirement is OpenGL ES 3.0. On macOS and Windows, ANGLE provides it on top of Metal and Direct3D. On Android, that reaches well down into older hardware, from budget tablets to TV boxes. iOS is on the way.

## Does it run in a browser?

No. SolidRT is a native runtime, and there is no web target.

## Does it support accessibility and screen readers?

Not yet. There are no accessibility props, and screen readers cannot read a SolidRT application. This is a known gap.

## Is it ready for production?

Not yet. SolidRT is in alpha: APIs change, iOS is not part of a release, and signed over-the-air updates are still to come. It is built to get there, with [a runtime of your own and built-in testing](README.md#built-to-grow), but today it is best for trying out, prototypes, and projects that can move with it. See [Project status](README.md#project-status).
