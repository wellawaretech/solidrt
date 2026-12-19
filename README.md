# SolidRT

[![CI](https://github.com/wellawaretech/solidrt/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/wellawaretech/solidrt/actions/workflows/ci.yml)
[![version](https://img.shields.io/npm/v/@solidrt/cli?label=version)](https://www.npmjs.com/package/@solidrt/cli)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20Android%20%7C%20iOS-informational)](#project-status)

The Solid Runtime - a modern toolkit for building cross-platform applications with SolidJS.

<p>
  <a href="apps/player"><img src="images/player.jpg" width="19.8%" alt="The SolidRT client on a phone: the installed apps"></a>
  <a href="packages/3d/demos/src/the-third-dimension.tsx"><img src="images/the-third-dimension.jpg" width="78.2%" alt="The Third Dimension demo: one 3D scene in three views"></a>
</p>

SolidRT is a runtime for applications written in SolidJS. You write components in TypeScript, and SolidRT runs them as native applications on Linux, macOS, Windows and Android, with iOS on the way. Run a single application bundle on every platform, from desktops to budget Android tablets and TV boxes, on the same native runtime everywhere.

```tsx
import { render, windowSize } from "@solidrt/core"

function App() {
  return (
    <window alignItems="center" justifyContent="center">
      <text fontSize={windowSize().width / 3}>Hello, world!</text>
    </window>
  )
}

render(() => <App />)
```

The elements are SolidRT's own: HTML as it might have looked had it started from pixels instead of documents. A handful of shapes, text and textures, a view to group them, flex and grid for layout. How that set came about is written up in [HTML: New Beginnings](https://wellawaretech.com/blog/html-new-beginnings/).

Everything an application needs is built in: HTTP, SQLite, files, subprocesses, peer-to-peer, WebAssembly, local notifications and alarms, camera, microphone, audio and video, a themable set of standard components, and 2D and 3D in the same tree as the interface. When that is not enough, you extend the runtime with native Rust modules of your own.

Development is built for humans and agents working together. One dev server drives the live application on every connected device at once, agents see and control it over MCP, and a built-in test framework runs it headless, in CI as on your desk.

<p>
  <a href="https://github.com/wellawaretech/live-mix"><img src="images/live-mix.jpg" width="78.2%" alt="The Live Mix demo: a video and a camera feed, mixed and encoded live"></a>
  <a href="https://github.com/wellawaretech/solinux"><img src="images/solinux.jpg" width="19.8%" alt="The SoLinux demo on a phone: a Linux shell installing a package"></a>
<!--  <a href="https://github.com/wellawaretech/kitchen-timer"><img src="images/timer.jpg" width="19.8%" alt="The Timer demo on a phone: a kitchen timer dial set to 2 minutes"></a> -->
</p>
<p><sub>Video in Live Mix: Tears of Steel (c) Blender Foundation, <a href="https://mango.blender.org">mango.blender.org</a>, under <a href="https://creativecommons.org/licenses/by/3.0/">CC BY 3.0</a>.</sub></p>

## Quick start

SolidRT development runs on [Bun](https://bun.sh), so install that first. Nothing else is needed: the runtime binary for your platform comes with the CLI. Applications run on SolidRT's own JavaScript runtime, Flux, so a shipped application carries no Bun.

```sh
bun create solidrt@latest my-app
cd my-app
bun run dev
```

<!-- 
To preview the same app on another machine or device, install the tooling there with `bun add -g @solidrt/cli@latest` - that pulls the runtime binary for the platform and gives you the `sol` command - then connect it to your dev server:

```sh
sol client --server <host>:<port>
```
-->

To use an Android device, connect it through `adb`, then run the command below.
This installs and launches the client for you. 
```sh
bun run android
```

To ship the app, give it an `appId` in `package.json` (for example `"com.example.myapp"`), then pack it.

```sh
bun run pack          # one executable for this platform
bun run pack --apk    # an Android APK
```

The executable is a single file that holds the runtime, your app code and its assets. Building an APK needs no Android SDK, Android Studio or Gradle.

## Developing with an agent

> [!IMPORTANT]
> So far only [Claude Code](https://claude.com/claude-code) has been tested. The `.mcp.json` a new project ships is in Claude Code's format. Other agents read their MCP configuration from their own files, which [debugging.md](packages/cli/agents/debugging.md) lists.
>
> Whatever agent you use, check that the `solidrt` MCP server is connected before you start. Agents usually ask once before they start a project's MCP server: approve it, then check the agent's list of servers (in Claude Code, `/mcp`). Without it, the agent can write code but cannot see the application.

SolidRT is built to develop applications together with AI agents.

A new project comes ready for it. `AGENTS.md` is the entry point. It sends the agent on to the guidance that ships inside each package: every package has its own `AGENTS.md`, topic guides the agent reads before a given piece of work, and close to a hundred working examples to copy from. All of it sits in `node_modules`, so it always matches the installed version.

The agent sees the application, not a screenshot. `.mcp.json` registers the `solidrt` MCP server, which is wired into every layer of the runtime. Through it the agent works on every client connected to the dev server at once, from your desktop to a phone, a tablet or a TV. It reads the live render tree, snapshots any part of it, injects debug commands, and drives the application with real keyboard, mouse and gamepad events.

It controls time as well: slow the application down, pause it, and step forward one frame at a time, so an animation or a transition can be inspected frame by frame instead of guessed at. That is the actual state of the application, at the level the renderer sees it, so an agent can build, run and test a complete application with minimal intervention. Developer tooling that shows the same view is on the way.

To start, keep `bun run dev` running and start the agent in the project folder.

## Highlights

**JavaScript decides, Rust and the GPU do the work.** Your application runs on QuickJS, an interpreter with no JIT. That is a deliberate trade: it starts fast, stays small, and runs the same on every platform, including the ones that forbid a JIT. The heavy lifting never runs in JavaScript. The render tree, layout, text shaping, compositing and hit testing are native Rust, and so are HTTP, SQLite, media decoding and encoding, and every other capability. JavaScript describes what should happen, and the runtime carries it out. Where an application needs raw compute, the GPU is directly reachable. You write vertex and fragment shaders as first-class parts of your components, and they compile at runtime from source. Per-pixel and per-vertex work runs on the GPU, not in the interpreter.

**Extensions.** Four optional packages build on the core primitives. `@solidrt/components` is a themable set of standard components. Each one is a function that returns core elements, so you can always drop down underneath it. `@solidrt/2d` binds your atlases together and draws thousands of sprites in a single draw call. `@solidrt/3d` is a scene graph in the spirit of Three.js: meshes, materials and cameras as Solid components. Both render into an ordinary node of the interface tree, so a scene sits next to a button like any other element. `@solidrt/router` makes screens addressable: a typed route tree and a stack. The same path also arrives in a link from the OS, from an agent or from a saved session.

## Built to grow

SolidRT is built to carry an application past the prototype.

**A runtime of your own.** An application starts on the stock runtime and stays there as long as the built-in capabilities are enough. When it needs more, such as a native library or a hot path in Rust, `sol init --runtime` puts a small cargo project next to your app. That project makes the same call as the stock runtime, with native Rust modules of your own added. `sol run`, `sol test`, `sol pack` and `sol android` pick it up from there, so the workflow stays the same. The scope of an application grows one module at a time, without leaving the platform or rewriting what is already there. The same project works the other way, for a smaller application: leave out the capabilities it does not use, such as video, WebAssembly or peer-to-peer, and the runtime it ships with gets smaller.

**Testing, built in.** `sol test` runs your app headless on the real runtime: real layout, real rendering, and the real input pipeline, with taps, drags, keys, gamepads and back going through hit testing and focus as physical input does. Tests are deterministic, with no sleeps and no retries, and need no display, so they run on a plain CI runner as they do on your desk. The system boundary is faked, not your code: a test decides what the camera sees, answers file dialogs, and delivers links as the OS would. Tests name nodes by what the user sees, and a failure lists what was there instead.

## Project status

SolidRT is in alpha and under active development. Expect APIs to change and new surface to land: it is being built in the open, and it is moving.

- **iOS is on the way.** The development client runs in the iOS simulator on the same rendering path as every other platform, ANGLE on Metal, and CI builds and launches it on every push. Device builds, packing an app for iOS, and the iOS side of facilities such as the share sheet, haptics and file dialogs are still to come, and iOS is not part of a release yet.
- **Agents are the best way to take it for a spin today.** The MCP integration already works extremely well: an agent can scaffold, build, run and drive a real application with little intervention.
- **The extension packages move fastest.** `@solidrt/components`, `@solidrt/2d`, `@solidrt/3d` and `@solidrt/router` are younger than the core and will change more than it does.
- **Packaging is not production-ready yet.** `sol pack` makes a single executable per desktop platform and an Android APK, good for trying an app out and handing it around. Code signing for macOS and Windows and Android App Bundles for Google Play are still to come.
- **Over-the-air updates are on the roadmap.** The version store they install into is in place; signed delivery and rollback are still to come.
- **The focus is shifting towards the human experience.** Documentation and developer tooling, the parts of the workflow a person touches directly.

## Documentation

See [docs](docs/) for the full documentation: it is the website content, one
markdown file per page.

Common questions, such as how an interpreted engine keeps up and why the executable is the size it is, are answered in the [FAQ](FAQ.md).

## Repository structure

**Rust crates**

- `ore` - the OS layer: every OS facility behind one contract (windowing, input, the GL surface, audio devices, camera, clipboard, links, share, lifecycle, ...), through SDL where SDL reaches and native code where it stops
- `anvil` - the 2D renderer: GLES draws through glow (GL), with no dependency on the rest of SolidRT
- `alloy` - the window's scene and its rendering: the render tree, layout (taffy), hit testing, compositing and frame timing, drawn through anvil
- `forge` - portable capabilities, the same code on every platform (HTTP, sqlite, fs, subprocess, p2p, audio and video decoding, ...): the capability cores Flux builds on
- `flux` - JavaScript runtime (QuickJS-based): exposes Ore, Alloy and Forge through `flux:*` modules, embeddable and standalone
- `lattice` - the runtime itself: binds Ore, Alloy, Forge and Flux, drives the window and the frame loop, loads and sandboxes the packed app, and adds the `sol:*` modules
- `runtime` - the stock program over Lattice (crate `solidrt`), with two binaries:
  - `solidrt` - what an application ships with
  - `solidrt-go` - the development client: the same runtime, connected to a dev server, with the player and the debug tooling on top. Also built as an Android app, and as an iOS app for the simulator

**npm packages**

- `@solidrt/core` - links SolidJS with Lattice; the main package for application developers
- `@solidrt/cli` - developer tooling
- `@solidrt/test` - tests for a SolidRT app, run headless with `sol test`
- `@solidrt/flux-types` - TypeScript type definitions for the Flux runtime
- `create-solidrt` - project scaffolding (`bun create solidrt@latest`)
- `solidrt` - holds the name on npm; the code lives under the `@solidrt` scope

**npm extension packages**

- `@solidrt/components` - higher-level components built on the core primitives
- `@solidrt/2d` - instanced sprite layer: your atlases bound together, thousands of sprites in a single draw call
- `@solidrt/3d` - retained 3D scene graph: meshes, materials and a camera as Solid components
- `@solidrt/router` - screens as routes: a typed route tree, a stack, links in and the location out

**Platform packages**

- `@solidrt/linux-x64-gnu` - Linux x64 (glibc)
- `@solidrt/linux-arm64-gnu` - Linux arm64 (glibc)
- `@solidrt/darwin-arm64` - macOS arm64
- `@solidrt/win32-x64-msvc` - Windows x64 (MSVC)
- `@solidrt/android-arm64-v8a` - Android arm64
- `@solidrt/android-armeabi-v7a` - Android arm 32-bit
- `@solidrt/android-x86_64` - Android x86_64 (emulators, Chromebooks)
- `@solidrt/ios-arm64` - iOS arm64 devices (preview: `sol` does not use it yet)
- `@solidrt/ios-arm64-sim` - the iOS simulator on Apple Silicon (preview)

## Development

To work on SolidRT itself, see [DEVELOPMENT.md](DEVELOPMENT.md) for prerequisites, setup, and build instructions, and [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines.

## Sponsoring

SolidRT is free and open source. If it is useful to you or your company, consider [sponsoring the project on GitHub](https://github.com/sponsors/wellawaretech) - it helps keep development going.

Sponsorship funds platform support, developer tooling, rendering architecture, performance work, documentation, and the unglamorous maintenance that keeps a project alive between features. SolidRT is developed entirely in the open: everything sponsorship funds ships publicly, for everyone. There is nothing exclusive behind a tier.

## Acknowledgements

SolidRT stands on a lot of excellent work by other people.

The runtime is written in [Rust](https://www.rust-lang.org), on top of [tokio](https://tokio.rs) - every asynchronous capability the JavaScript side reaches for ends up there.

**Core technologies**

- [SolidJS 2.0](https://www.solidjs.com) - the reactivity system and the universal renderer SolidRT plugs into. 
- [QuickJS](https://github.com/quickjs-ng/quickjs) - the JavaScript engine every application runs on, embedded through the [rquickjs](https://crates.io/crates/rquickjs) bindings.
- [SDL3](https://libsdl.org) - windowing, input, audio and camera, on every platform SolidRT targets, through the [sdl3](https://crates.io/crates/sdl3) bindings.
- [lyon](https://crates.io/crates/lyon) - vector path geometry, hit testing and tessellation.
- [taffy](https://crates.io/crates/taffy) - the flexbox and grid layout engine behind every layout node.
- [glow](https://crates.io/crates/glow) - the GL bindings anvil draws through.
- [HarfRust](https://github.com/harfbuzz/harfrust), [skrifa](https://crates.io/crates/skrifa) and [zeno](https://crates.io/crates/zeno) - text shaping, font reading and glyph rasterization.
- [ANGLE](https://chromium.googlesource.com/angle/angle) - OpenGL ES on top of Metal and Direct3D, on macOS, iOS and Windows, where there is no native GL to run on.

**Prior art**

- [pretext](https://github.com/chenglou/pretext) - the idea behind SolidRT's own text layout: measure each segment once, then line breaking is arithmetic over the cached widths.
- [Motion](https://motion.dev) - the model for SolidRT's declarative transitions: enter and exit animations, a curve per direction, and staggered children.
- [Three.js](https://threejs.org) - the model for the 3D extension: scene graphs, materials and cameras.

**Various dependencies**

- [hyper](https://hyper.rs) and [reqwest](https://crates.io/crates/reqwest) - HTTP server and client, with [rustls](https://crates.io/crates/rustls) for TLS
- [fastwebsockets](https://crates.io/crates/fastwebsockets) - WebSocket server and client
- [SQLite](https://sqlite.org) - embedded database, through [rusqlite](https://crates.io/crates/rusqlite)
- [iroh](https://www.iroh.computer) - peer-to-peer connectivity and the dev-server tunnel
- [wasmtime](https://wasmtime.dev) - WebAssembly, compiled to machine code with Cranelift, with [wasmi](https://crates.io/crates/wasmi) as the fallback
- [libvpx](https://chromium.googlesource.com/webm/libvpx) - VP8 and VP9 video, decoding and encoding
- [Opus](https://opus-codec.org), with [opusfile](https://github.com/xiph/opusfile) and [Ogg](https://xiph.org/ogg/) - audio decoding and encoding
- [Basis Universal](https://github.com/BinomialLLC/basis_universal) - KTX2 textures, transcoded to what the GPU supports
- [msdfgen](https://github.com/Chlumsky/msdfgen) - multi-channel signed distance field glyphs, for text that stays sharp at any scale
- [resvg](https://github.com/linebender/resvg) - SVG images
- [image](https://crates.io/crates/image) - raster image decoding
- [rxing](https://crates.io/crates/rxing) - barcode and QR code decoding

**Development tooling**

- [Bun](https://bun.sh) - the toolchain the CLI and dev server run on
- [Babel](https://babeljs.io), with [@solidjs/babel-plugin](https://www.npmjs.com/package/@solidjs/babel-plugin) - compiles every app's JSX and TypeScript
- [MCP TypeScript SDK](https://github.com/modelcontextprotocol/typescript-sdk) - the MCP server agents talk to

The full set is in `Cargo.toml` and `package.json`. Every one of these is worth a look in its own right.

## License

MIT. Copyright (c) 2026 Antoine van Wel.
