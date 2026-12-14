# SolidRT

[![CI](https://github.com/wellawaretech/solidrt/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/wellawaretech/solidrt/actions/workflows/ci.yml)
[![version](https://img.shields.io/npm/v/@solidrt/cli?label=version)](https://www.npmjs.com/package/@solidrt/cli)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20Android-informational)](#project-status)

The Solid Runtime - a modern toolkit for building cross-platform applications with SolidJS.

<p>
  <a href="apps/player"><img src="images/player.jpg" width="9.8%" alt="The SolidRT client on a phone: the installed apps"></a>
  <a href="packages/3d/demos/src/the-third-dimension.tsx"><img src="images/the-third-dimension.jpg" width="38.7%" alt="The Third Dimension demo: one 3D scene in three views"></a>
</p>
<p>
  <img src="images/live-mix.jpg" width="38.7%" alt="The Live Mix demo: a video and a camera feed, mixed and encoded live">
  <img src="images/solinux.jpg" width="9.8%" alt="The SoLinux demo on a phone: a Linux shell installing a package">
<!--  <img src="images/timer.jpg" width="9.8%" alt="The Timer demo on a phone: a kitchen timer dial set to 2 minutes"> -->
</p>
<p><sub>Video in Live Mix: Tears of Steel (c) Blender Foundation, <a href="https://mango.blender.org">mango.blender.org</a>, under <a href="https://creativecommons.org/licenses/by/3.0/">CC BY 3.0</a>.</sub></p>

SolidRT is a runtime for applications written in SolidJS. You write components in TypeScript, and SolidRT runs them as native applications on Linux, macOS, Windows and Android, with iOS on the way. Run a single application bundle on every platform, from desktops to budget Android tablets and TV boxes, on the same native runtime everywhere.

Everything an application needs is built in: HTTP, SQLite, files, subprocesses, peer-to-peer, WebAssembly, camera, microphone, audio and video, a themable set of standard components, and 2D and 3D in the same tree as the interface. When that is not enough, you extend the runtime with native Rust modules of your own.

Development is built for humans and agents working together. One dev server drives the live application on every connected device at once, agents see and control it over MCP, and a built-in test framework runs it headless, in CI as on your desk.

The thinking behind it is written up in [HTML: New Beginnings](https://wellawaretech.com/blog/html-new-beginnings/).

## Quick start

SolidRT development runs on [Bun](https://bun.sh), so install that first. Nothing else is needed: the runtime binary for your platform comes with the CLI.

Bun is a development-time tool only. Applications run on the SolidRT runtime itself, which embeds its own JavaScript engine - a shipped application carries no Bun.

```sh
bun create solidrt@latest my-app
cd my-app
bun run dev
```

`bun run dev` starts the dev server and a local client in one go. The scaffold brings its own `@solidrt/cli`, so no global install is needed.

To preview the same app on another machine or device, install the tooling there with `bun add -g @solidrt/cli@latest` - that pulls the runtime binary for the platform and gives you the `sol` command - then connect it to your dev server:

```sh
sol client --server <host>:<port>
```

For a connected Android device, `sol android` installs and launches the client for you. Run `sol` without arguments for the full command list.

## How it works

**Alloy, the rendering layer.** A Rust core that owns the render tree, so JavaScript describes what to draw and never touches the drawing itself. The render tree is SolidRT's own: layout (flexbox and grid), text layout, compositing with damage tracking and repaint boundaries, and hit testing, with GPU targets, camera and video frames, and 3D scenes as nodes in the same tree. anvil, SolidRT's own 2D renderer, draws the vector content, and the GPU is directly reachable, with vertex and fragment shaders as first-class citizens. One graphics contract runs everywhere: OpenGL ES 3.0, translated by ANGLE where a platform has no native GL. That keeps a single rendering path on every platform and reaches well down into older hardware, from budget Android tablets to Android TV boxes. Below it sits Ore, the OS layer and the one place that touches the platform: windowing, input, the GL surface, and every other facility an application needs from the operating system, through SDL where SDL reaches and native code where it stops.

**Built for 2D and 3D, not just decorated with them.** A spatial core carries both, in the same tree as the interface. The 2D extension binds your atlases together and draws thousands of sprites in a single draw call. The 3D extension is a library in the spirit of Three.js, running directly on the GPU with no web platform in between: scene graphs, materials, cameras. Fragment and vertex shaders compile at runtime, from source, while your application is running. That makes it a foundation for real 3D work: visualization, simulation, modeling, anything where the scene is the application rather than an ornament on top of it.

**Flux, the JavaScript engine.** Built on QuickJS and embeddable on its own, Flux gives your components access to the system: WebAssembly, SQLite, HTTP, peer-to-peer, filesystem, subprocesses, camera, microphone and video, enough to build a video call. The same on every platform, with no plugin per platform. Isolates make parallel work simple: call a function in another context and await the result, or consume an async generator, while the UI keeps rendering.

**Updates without a new binary.** An application is JavaScript and assets on a native runtime, so a new version is a download, not a new binary: no store round trip for every fix. Frameworks that compile your logic into the binary ship a new binary every time. Over-the-air delivery is on the roadmap; dev pushes already install versions the same way.

**A runtime of your own.** The stock runtime is one call into Lattice, the crate that binds Ore, Alloy, Forge and Flux. When it is not enough, `sol init --runtime` puts a small cargo project beside your app that makes the same call with native Rust modules of your own, and `sol run`, `sol test`, `sol pack` and `sol android` pick it up from there.

**One dev server, every device at once.** Connect any client to your development server: an Android phone, a tablet, a TV, a Windows or macOS machine, a Raspberry Pi, or several windows at different sizes on your own desk. No simulators, no emulators, no platform-specific project setup. Agents reach all of them over MCP, so "why is this slow on that device" becomes a question you can hand off rather than one you chase.

**Testing, built in.** `sol test` runs your app headless on the real runtime: real layout, real rendering, and the real input pipeline, with taps, drags, keys, gamepads and back going through hit testing and focus as physical input does. Tests are deterministic, with no sleeps and no retries, and need no display, so they run on a plain CI runner as they do on your desk. The system boundary is faked, not your code: a test decides what the camera sees, answers file dialogs, and delivers links as the OS would. Tests name nodes by what the user sees, and a failure lists what was there instead.

## Agents see the application, not a screenshot

SolidRT ships MCP tooling wired into every layer, and every project is set up for it from the start. An agent can read the live render tree, snapshot any part of it, inject debug commands into a running application, and drive it with real keyboard, mouse, and gamepad events. It controls time as well: slow the application down, pause it, and step forward one frame at a time, so an animation or a transition can be inspected frame by frame instead of guessed at. That is the actual state of the application, at the level the renderer sees it. Agents can build, run, and test complete applications with minimal intervention. Developer tooling exposing the same view is on the way.

## Project status

SolidRT is in alpha and under active development. Expect APIs to change and new surface to land: it is being built in the open, and it is moving.

- **iOS is on the way.** The development client runs in the iOS simulator on the same rendering path as every other platform, ANGLE on Metal, and CI builds and launches it on every push. Device builds, packing an app for iOS, and the iOS side of facilities such as the share sheet, haptics and file dialogs are still to come, and iOS is not part of a release yet.
- **Agents are the best way to take it for a spin today.** The MCP integration already works extremely well: an agent can scaffold, build, run and drive a real application with little intervention.
- **The extension packages move fastest.** `@solidrt/components`, `@solidrt/2d`, `@solidrt/3d` and `@solidrt/router` are younger than the core and will change more than it does.
- **Over-the-air updates are on the roadmap.** The version store they install into is in place; signed delivery and rollback are still to come.
- **The focus is shifting towards the human experience.** Documentation and developer tooling, the parts of the workflow a person touches directly.

## Documentation

See [docs](docs/) for the full documentation: it is the website content, one
markdown file per page.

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
- [ANGLE](https://chromium.googlesource.com/angle/angle) - OpenGL ES on top of Metal and Direct3D, on macOS, iOS and Windows, where there is no native GL to run on.
- [glow](https://crates.io/crates/glow) - GL bindings, loaded from the GL surface Ore makes; anvil, SolidRT's own renderer, draws the render tree through them.
- [taffy](https://crates.io/crates/taffy) - the flexbox and grid layout engine behind every layout node.

**Various dependencies**

- [hyper](https://hyper.rs) and [reqwest](https://crates.io/crates/reqwest) - HTTP server and client, with [rustls](https://crates.io/crates/rustls) for TLS
- [fastwebsockets](https://crates.io/crates/fastwebsockets) - WebSocket server and client
- [HarfRust](https://github.com/harfbuzz/harfrust), [skrifa](https://crates.io/crates/skrifa) and [zeno](https://crates.io/crates/zeno) - text shaping, font reading and glyph rasterization
- [lyon](https://crates.io/crates/lyon) - path building and tessellation for vector shapes
- [SQLite](https://sqlite.org) - embedded database, through [rusqlite](https://crates.io/crates/rusqlite)
- [iroh](https://www.iroh.computer) - peer-to-peer connectivity and the dev-server tunnel
- [wasmtime](https://wasmtime.dev) and [wasmi](https://crates.io/crates/wasmi) - the WebAssembly engines behind `flux:wasm`: wasmtime compiles modules to machine code, wasmi interprets them where generated code cannot run

The full set is in `Cargo.toml` and `package.json`. Every one of these is worth a look in its own right.

## License

MIT. Copyright (c) 2026 Antoine van Wel.
