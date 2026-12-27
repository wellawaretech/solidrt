# SolidRT

[![CI](https://github.com/wellawaretech/solidrt/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/wellawaretech/solidrt/actions/workflows/ci.yml)
[![version](https://img.shields.io/npm/v/@solidrt/cli?label=version)](https://www.npmjs.com/package/@solidrt/cli)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20Android%20%7C%20iOS-informational)](#project-status)

The Solid Runtime - a modern toolkit for building cross-platform applications with SolidJS.

<table>
  <tr>
    <td width="22%" align="center" valign="top">
      <a href="apps/player"><img src="images/player.jpg" width="100%" alt="The SolidRT client on a phone: the installed apps"></a>
      <br><sub>The SolidRT player</sub>
    </td>
    <td width="78%" align="center" valign="top">
      <a href="packages/3d/demos/src/the-third-dimension.tsx"><img src="images/the-third-dimension.jpg" width="100%" alt="The Third Dimension demo: one 3D scene in three views"></a>
      <br><sub>The Third Dimension: one 3D scene in three views</sub>
    </td>
  </tr>
</table>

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

<table>
  <tr>
    <td width="78%" align="center" valign="top">
      <a href="https://github.com/wellawaretech/live-mix"><img src="images/live-mix.jpg" width="100%" alt="The Live Mix demo: a video and a camera feed, mixed and encoded live"></a>
      <br><sub>Live Mix: a video and a camera feed, mixed and encoded live</sub>
    </td>
    <td width="22%" align="center" valign="top">
      <a href="https://github.com/wellawaretech/solinux"><img src="images/solinux.jpg" width="100%" alt="The SoLinux demo on a phone: Alpine Linux on an emulated RISC-V CPU, installing a package"></a>
      <br><sub>SoLinux: Alpine Linux on an emulated RISC-V CPU</sub>
    </td>
<!--  <a href="https://github.com/wellawaretech/kitchen-timer"><img src="images/timer.jpg" width="19.8%" alt="The Timer demo on a phone: a kitchen timer dial set to 2 minutes"></a> -->
  </tr>
</table>
<p><sub>Video in Live Mix: Tears of Steel (c) Blender Foundation, <a href="https://mango.blender.org">mango.blender.org</a>, under <a href="https://creativecommons.org/licenses/by/3.0/">CC BY 3.0</a>.</sub></p>

## Quick start

Install [Bun](https://bun.sh) first. You do not need other software, because the CLI includes the runtime binary for your platform. Bun is necessary only for development. Your app runs on Flux, the JavaScript runtime of SolidRT, and does not contain Bun.

To make a new app and run it, use these commands:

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

To use an Android device, connect it through `adb`. Then run this command. It installs the development client on the device and starts it.

```sh
bun run android
```

To ship the app:

1. Set `appId` in the `solidrt` section of `package.json`, for example `"com.example.myapp"`.
2. Pack the app with one of these commands:

```sh
bun run pack          # one executable for this platform
bun run pack --apk    # an Android APK
```

The executable is one file. It contains the runtime, your app code and its assets. You do not need the Android SDK, Android Studio or Gradle to build an APK.

## Developing with an agent

> [!IMPORTANT]
> We have tested only [Claude Code](https://claude.com/claude-code). The `.mcp.json` file in a new project has the format of Claude Code. Other agents read their MCP configuration from different files. [debugging.md](packages/cli/agents/debugging.md) lists these files.
>
> Before you start, make sure that the `solidrt` MCP server is connected:
>
> 1. Start your agent. Most agents ask for your approval before they start the MCP server of a project.
> 2. Approve the server.
> 3. Look at the server list of the agent. In Claude Code, use `/mcp`.
>
> Without this server, the agent can write code, but it cannot see the app.

SolidRT is built to develop applications together with AI agents.

A new project contains the files that an agent needs. The agent starts with `AGENTS.md`. This file refers to the documentation in the SolidRT packages:

- Each library package has its own `AGENTS.md`.
- Topic guides give the details for one type of work. The agent reads the applicable guide before it starts that work.
- Approximately 100 examples show code that the agent can copy.

These files are in `node_modules`, so they always agree with the installed version.

The agent sees the application, not a screenshot. `.mcp.json` registers the `solidrt` MCP server, which is wired into every layer of the runtime. Through it the agent works on every client connected to the dev server at once, from your desktop to a phone, a tablet or a TV. It reads the live render tree, snapshots any part of it, injects debug commands, and drives the application with real keyboard, mouse and gamepad events.

It controls time as well: slow the application down, pause it, and step forward one frame at a time, so an animation or a transition can be inspected frame by frame instead of guessed at. That is the actual state of the application, at the level the renderer sees it, so an agent can build, run and test a complete application with minimal intervention. Developer tooling that shows the same view is on the way.

To start:

1. Run `bun run dev`, and do not stop it.
2. Start the agent in the project folder.

## Highlights

**JavaScript decides, Rust and the GPU do the work.** Your application runs on QuickJS, an interpreter with no JIT. That is a deliberate trade: it starts fast, stays small, and runs the same on every platform, including the ones that forbid a JIT. The heavy lifting never runs in JavaScript. The render tree, layout, text shaping, compositing and hit testing are native Rust, and so are HTTP, SQLite, media decoding and encoding, and every other capability. JavaScript describes what should happen, and the runtime carries it out. Where an application needs raw compute, the GPU is directly reachable. You write vertex and fragment shaders as first-class parts of your components, and they compile at runtime from source. Per-pixel and per-vertex work runs on the GPU, not in the interpreter.

**Extensions.** Four optional packages build on the core primitives. `@solidrt/components` is a themable set of standard components. Each one is a function that returns core elements, so you can always drop down underneath it. `@solidrt/2d` binds your atlases together and draws thousands of sprites in a single draw call. `@solidrt/3d` is a scene graph in the spirit of Three.js: meshes, materials and cameras as Solid components. Both render into an ordinary node of the interface tree, so a scene sits next to a button like any other element. `@solidrt/router` makes screens addressable: a typed route tree and a stack. The same path also arrives in a link from the OS, from an agent or from a saved session.

## Built to grow

SolidRT is built to carry an application past the prototype.

**A runtime of your own.** An application starts on the stock runtime and stays there as long as the built-in capabilities are enough. When it needs more, such as a native library or a hot path in Rust, `sol init --runtime` puts a small cargo project next to your app. That project makes the same call as the stock runtime, with native Rust modules of your own added. `sol run`, `sol test`, `sol pack` and `sol android` pick it up from there, so the workflow stays the same. The scope of an application grows one module at a time, without leaving the platform or rewriting what is already there. The same project works the other way, for a smaller application: leave out the capabilities it does not use, such as video, WebAssembly or peer-to-peer, and the runtime it ships with gets smaller.

**Testing, built in.** `sol test` runs your app headless on the real runtime: real layout, real rendering, and the real input pipeline, with taps, drags, keys, gamepads and back going through hit testing and focus as physical input does. Tests are deterministic, with no sleeps and no retries, and need no display, so they run on a plain CI runner as they do on your desk. The system boundary is faked, not your code: a test decides what the camera sees, answers file dialogs, and delivers links as the OS would. Tests name nodes by what the user sees, and a failure lists what was there instead.

## Project status

SolidRT is in alpha, and we develop it in the open. The APIs can change, and we add new features frequently.

- **iOS support is a preview.** On a Mac, `sol run --ios` runs your app in the iOS simulator. `sol pack --ios --simulator` packs your app for the simulator. The renderer is the same as on the other platforms, and uses ANGLE on Metal. Each release includes preview packages for iOS. You cannot use `sol` to install or pack an app for an iOS device yet. The share sheet, haptics and file dialogs are not available on iOS yet.
- **We recommend that you try SolidRT with an agent.** The MCP integration works well. An agent can make, build, run and control an app with little help from you.
- **The extension packages change most.** `@solidrt/components`, `@solidrt/2d`, `@solidrt/3d` and `@solidrt/router` are newer than the core. Their APIs will change more than the API of the core.
- **Packaging is not ready for production.** `sol pack` makes one executable for each desktop platform, and an APK for Android. Use them to try an app and to share it with testers. Code signing for macOS and Windows is not available yet. Android App Bundles for Google Play are not available yet.
- **Over-the-air updates are not available yet.** The version store that will hold the updates is complete. Signed delivery and rollback are not.
- **Our next priority is the developer experience.** We will improve the documentation and the developer tools.

## Documentation

See [docs](docs/) for the full documentation: it is the website content, one
markdown file per page.

Common questions, such as how an interpreted engine keeps up and why the executable is the size it is, are answered in the [FAQ](FAQ.md).

## Repository structure

**Rust crates**

- `ore` - the OS layer. It gives one contract for each OS facility, such as windows, input, the GL surface, audio devices, the camera, the clipboard and links. It uses SDL where possible, and native code for the rest.
- `anvil` - the 2D renderer. It draws with OpenGL ES through glow, and does not depend on the other crates.
- `alloy` - the scene of the window and its rendering. It contains the render tree, layout (taffy), hit testing, compositing and frame timing. It draws through anvil.
- `forge` - the portable capabilities, with the same code on all platforms. Examples are HTTP, SSH, SQLite, files, subprocesses, peer-to-peer, and audio and video decoding.
- `flux` - the JavaScript runtime, built on QuickJS. It makes Ore, Alloy and Forge available through the `flux:*` modules. You can embed it or use it alone.
- `lattice` - the SolidRT runtime. It connects Ore, Alloy, Forge and Flux, and controls the window and the frame loop. It loads the packed app in a sandbox, and adds the `sol:*` modules.
- `runtime` - the stock program that uses Lattice (crate `solidrt`). It has two binaries:
  - `solidrt` - the production runtime. A packed app contains this binary.
  - `solidrt-go` - the development client. It is the same runtime, with the player, the debug tools and a connection to a dev server. It is also available as an Android app and as an iOS app (preview).

**npm packages**

- `@solidrt/core` - the main package for app developers. It connects SolidJS to Lattice.
- `@solidrt/cli` - the developer tools, with the `sol` command
- `@solidrt/test` - the test library for apps. `sol test` runs the tests without a display.
- `@solidrt/flux-types` - TypeScript type definitions for the Flux runtime
- `create-solidrt` - makes a new project (`bun create solidrt@latest`)
- `solidrt` - reserves the name on npm. The code is in the `@solidrt` packages.

**npm extension packages**

- `@solidrt/components` - standard components, made from the core elements
- `@solidrt/2d` - a sprite layer. It draws thousands of sprites in one draw call.
- `@solidrt/3d` - a 3D scene graph, with meshes, materials and cameras as Solid components
- `@solidrt/router` - screens as routes, with a typed route tree, a stack and links

**Platform packages**

- `@solidrt/linux-x64-gnu` - Linux x64 (glibc)
- `@solidrt/linux-arm64-gnu` - Linux arm64 (glibc)
- `@solidrt/darwin-arm64` - macOS arm64
- `@solidrt/win32-x64-msvc` - Windows x64 (MSVC)
- `@solidrt/android-arm64-v8a` - Android arm64
- `@solidrt/android-armeabi-v7a` - Android arm 32-bit
- `@solidrt/android-x86_64` - Android x86_64 (emulators, Chromebooks)
- `@solidrt/ios-arm64` - iOS arm64 devices (preview). `sol` does not use this package yet.
- `@solidrt/ios-arm64-sim` - the iOS simulator on Apple Silicon (preview). `sol run --ios` and `sol pack --ios --simulator` use this package.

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
