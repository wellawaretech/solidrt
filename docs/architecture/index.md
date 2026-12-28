# Architecture

This page shows the structure of the native side. The native side has six
Rust crates, and a small program on top of them. You can use each crate
without the crates above it.

```
runtime   the stock program: the solidrt and solidrt-go binaries
lattice   application shell: hosts a SolidRT app on desktop and mobile
flux      JavaScript runtime: QuickJS, plus plugins that marshal to the crates below
alloy     the scene of the window: rendertree, layout, compositing, frame timing
forge     portable capabilities: fs, http, sqlite, subprocess, p2p, wasm, ...
anvil     2D renderer: draws with OpenGL ES
ore       OS layer: window, input, GL surface, devices, notifications, ...
```

- **ore** is the platform boundary. It gives one contract for each OS
  facility: the window, input, the GL surface, the audio devices, the
  camera, the clipboard, dialogs, links, notifications, and services on the
  local network. It uses SDL
  where possible, and native code for the rest. No other crate uses SDL.
- **anvil** draws 2D content with OpenGL ES, through glow. It does not use
  the other crates.
- **forge** contains the capabilities that have the same code on all
  platforms. It has no scripting engine in it. It has the filesystem, HTTP
  and fetch, SQLite, subprocesses, peer-to-peer, sockets, image and
  SVG decoding, the audio mixer, video decoding, WebAssembly, and isolates.
  It calls ore when a capability must use the OS.
- **alloy** controls the scene of the window and its pixels. It contains
  the rendertree, which makes frames from a node graph. It also contains
  the raster thread, the spatial core, and the frame timing. It draws
  through anvil. It gets the window, the input, and the devices from ore.
- **flux** embeds QuickJS and gives JavaScript access to the layers below
  it. Its plugins are in four groups. Each group marshals a different
  layer. `standards_plugins/` is for the web standards (`fetch`, `console`,
  timers). `forge_plugins/` is for the `flux:*` modules of forge.
  `ore_plugins/` is for the `flux:*` modules of ore, for example
  `flux:link`. `alloy_plugins/` is for the GUI bindings. A separate group,
  `test_plugins/`, is for `flux:test`.
- **lattice** combines ore, forge, alloy and flux into the runtime that
  hosts an app. It controls the window lifecycle, storage, the dev-server
  connection, and the `sol:*` modules that an app gets in addition to Flux
  (`sol:render`, `sol:events`, `sol:dev`, `sol:app`).
- **runtime** is the program that starts lattice. A
  [custom runtime](/guides/custom-runtime/) is the same program with your
  own modules.

Two rules keep the layers correct. These rules are necessary for the
structure. They are not only a matter of style.

- Plugins only marshal. A plugin marshals arguments and results between
  JavaScript and Rust. Then it calls a method on the crate that owns the
  logic.
- The rendertree has no JavaScript references. It takes and returns native
  Rust types. Thus, a different engine can also control it.

## From JSX to pixels

1. Your JSX compiles to fine-grained reactive updates. There is no virtual
   DOM and no diff.
2. When a signal changes, it writes one property on one node. The write
   goes through the flux plugin boundary.
3. The rendertree marks the changes and requests a frame.
4. Layout runs only where it is necessary. The tree records a display list,
   and the raster side draws it.

The JavaScript runtime and the rendering pipeline do not operate in
lockstep. Drawing does not wait for JavaScript work, and JavaScript work
does not wait for drawing.

## Demand-driven rendering

The runtime does not use a continuous render loop. A change requests a
frame. An app without animation draws nothing. Thus, an idle app does not
use battery power to draw.

This decision has an effect on these parts:

- **Repaint boundaries.** A marked subtree records its own display list.
  The runtime uses that list again until a change occurs inside the
  subtree. The runtime applies transform, scroll, and opacity changes on a
  boundary during compositing. These changes do not cause a new recording.
- **Display list reuse.** The runtime does not record an unchanged subtree
  again.
- **Detached elements.** The `<d-*>` elements are outside of layout. An
  animation of one of these elements causes no reflow.

## Threads

All GL work occurs on one raster thread. No other thread uses the GL
context.

The main thread does not poll. It waits for an event. SDL does this wait
on Android and on the desktop video drivers that can wait. On iOS and on
the other video drivers, the runtime does the wait itself. The main thread
continues when one of these occurs:

- input,
- a frame request,
- a deadline that it set (an idle tick, a vsync fallback),
- the next display refresh, when a gamepad is connected.

The runtime reads the gamepads one time in each wait.

JavaScript, layout, and paint run on a different thread. That thread owns
the engine.

## Platforms

SolidRT operates on these platforms, from the same source and the same
crates:

- Desktop: Linux x64 and arm64, macOS on Apple silicon, Windows x64.
- Android: arm64, armv7 and x86_64.
- iOS: a preview, in the simulator on a Mac with Apple silicon.

Platform differences show as named capabilities, not as OS checks. This is
true in the Rust layers and in the JavaScript API.

Pages for each crate are not available yet. Longer descriptions of the
topics above are also not available yet.
