---
title: Add iOS as a build target
description: iOS is a new build target, not a port. With Impeller gone, every native dependency builds for iOS upstream; what is left is our own wiring (toolchain targets, SDL in ore, libvpx's target, compiler-rt), ANGLE on Metal built from source with an EGL surface ore makes on SDL's Metal view, an app bundle assembled by make, CI on the macOS runners, and the lifecycle seams the app contracts already reserve.
created: 2026-09-10
---

# Add iOS as a build target

iOS has been a target since the start. Every app-facing contract is written
for Android, desktop and iOS at once, and apps must not change when iOS
builds arrive. The renderer was the one native dependency that refused iOS:
the impellers crate's build script panics there
([replacing-impeller](../notes/replacing-impeller.md)). The own renderer
removes it ([own-renderer](../done/own-renderer.md)). Every native
dependency that remains (SDL, ANGLE, QuickJS, libvpx, opus, msdfgen, Basis)
builds for iOS upstream. Nothing here needs a workaround or an upstream fix.
It is wiring we have not done yet.

## Decision: ANGLE on Metal from the start

SDL's UIKit driver has no EGL. SDL 3.4's CMakeLists sets
`SDL_FRAMEWORK_OPENGLES` (EAGL, Apple's deprecated GLES) on iOS and
`SDL_VIDEO_OPENGL_EGL` only on macOS, so the macOS route (the
`SDL_OPENGL_ES_DRIVER` hint, ANGLE beside the binary) has nothing to bind
to. EAGL would work with no new native build, but it caps at GLES 3.0, it is
deprecated, and it puts a second GL implementation under the one contract
([graphics-backend-strategy](../notes/graphics-backend-strategy.md)). So iOS
uses ANGLE on Metal, as macOS does, and ore makes the EGL surface itself.

## Done looks like

- `make ios-client` builds the dev client for the simulator or a device and
  assembles an `.app`. The simulator build installs and launches with
  `xcrun simctl`, and connects to a dev server.
- `ci.yml` builds the simulator target on every push. `release.yml` stages
  an unsigned `packages/ios-arm64`.
- The app contracts (`onSuspend`, `onQuit`, `exit`, `env.launch`,
  `env.visibility`) are unchanged, and their iOS halves are filled.

## Decision: iOS 17.0 as the minimum

The year of the macOS 14 floor, the iPhone XS/XR (2018) and later; nothing
in this plan needs a newer API. It is `IPHONEOS_DEPLOYMENT_TARGET` and the
OBJCFLAGS target in the iOS build's environment, and `Info.plist`'s
`MinimumOSVersion` once there is a bundle.

## Decision: the iOS environment lives in runtime.mk

The iOS build sets `IPHONEOS_DEPLOYMENT_TARGET` and
`OBJCFLAGS=--target=arm64-apple-ios17.0[-simulator]` (see Findings). They
go into `packages/cli/runtime/runtime.mk` as `IOS_ENV`, beside
`ANDROID_ENV`, so a custom runtime's iOS goals get them as its Android ones
get the NDK setup; `.cargo/config.toml` keeps `MACOSX_DEPLOYMENT_TARGET`.
Until step 4 adds the goals, the `build-ios` CI job sets them itself.

## Steps

### 1. Compile

- `rust-toolchain.toml`: add `aarch64-apple-ios` and
  `aarch64-apple-ios-sim`.
- `ore/Cargo.toml`: a `cfg(target_os = "ios")` table with
  `sdl3 = { version = "=0.22.1", features = ["build-from-source-static"] }`.
  Every other OS has one; iOS has none, so ore does not compile there.
- `ore/build.rs`: link `libclang_rt.ios.a` (device) or
  `libclang_rt.iossim.a` (simulator) the way it links `libclang_rt.osx.a`
  today. The static SDL has the same `@available` checks, so fat LTO most
  likely loses `___isPlatformVersionAtLeast` here too.
- `forge/build.rs` `libvpx_target`: iOS falls to `generic-gnu` today, with
  no NEON and no iOS SDK. A device build takes libvpx's `arm64-darwin-gcc`
  (the un-numbered darwin target is iOS). libvpx has no arm64 simulator
  target, only `x86_64-iphonesimulator-gcc`, so the simulator build passes
  the cc crate's target flags (`-target arm64-apple-ios-sim`, the simulator
  sysroot) into configure itself. Decide in this step whether that is
  `arm64-darwin-gcc` with the simulator sysroot or `generic-gnu` with the
  flags.
- The rest of the dependency graph is unknown until something compiles it
  (iroh, sysinfo, netdev, rquickjs's bindgen against the iOS sysroot). The
  first CI job is `cargo build -p lattice --target aarch64-apple-ios-sim`.
  Whatever it finds goes in this file's Findings.
- `forge` already keeps iOS on wasmi (`emit_wasm_native_cfg`; store policy
  forbids runtime codegen, see [wasm](../design/wasm.md)). Nothing to do.

### 2. ANGLE for iOS

Electron releases, where `lattice/Makefile.darwin` takes the macOS ANGLE,
do not ship iOS. Google's ANGLE builds for iOS with gn and ninja: the Metal
backend only, for device and simulator, packaged as an xcframework of
`libEGL` and `libGLESv2`.

- A separate workflow builds it, pinned to an ANGLE revision, and keeps the
  result as a release asset. It does not run on every CI build.
- `lattice/Makefile.ios` fetches that asset with a version stamp, the way
  `angle-darwin` fetches Electron's zip.
- `scripts/build-third-party-notices.ts`: the ANGLE `only` predicate covers
  `apple`, which already matches the iOS triples. Confirm that the notice
  ships.

### 3. The GL surface on iOS (ore)

- `SDL_Metal_CreateView` on the window gives a `CAMetalLayer`. ANGLE's
  Metal backend takes it as the `EGLNativeWindowType`: an
  `EGL_PLATFORM_ANGLE_ANGLE` display with the Metal type, then
  `eglCreateWindowSurface` and an ES 3 context. ore owns this path on iOS
  in place of `SDL_GL_CreateContext`; `GlSurface` above it keeps its shape.
- The context is still released for the raster thread, as on every other
  platform.
- Pacing: the macOS swap pacer is CVDisplayLink
  (`ore/src/gl_surface/display_link.rs`), because the ANGLE-Metal swap does
  not block. Measure whether it blocks on iOS. If it does not, the iOS pacer
  is CADisplayLink. The display vsync source (`ore/src/display_vsync.rs`,
  Android-only today) gets the same CADisplayLink.
- Library lookup: `lattice/src/gl_libs.rs` and `ore/src/window/open.rs`
  look for ANGLE beside the executable on macOS. On iOS it is in the
  bundle's `Frameworks/`.
- `ore/src/threads.rs`: the QoS classes are gated `macos`; iOS uses the
  same ones.

### 4. Entry and bundle

- iOS starts inside `UIApplicationMain`. The runtime's `main` hands control
  to SDL with `SDL_RunApp`, as the Android cdylib enters through SDL.
- `lattice/Makefile.ios` assembles the `.app` without an Xcode project: the
  executable, `Info.plist`, the ANGLE frameworks under `Frameworks/`, and a
  signature (ad-hoc, `codesign -s -`, for the simulator).
- `Info.plist` keys: `NSLocalNetworkUsageDescription` and ATS
  `NSAllowsLocalNetworking`, so the dev client reaches `ws://<lan>:34884`;
  the camera and microphone usage strings `ore/src/permission.rs` asks for.
- A device build signs with the developer's own Apple team and installs
  with `xcrun devicectl`.

### 5. CI

- `ci.yml`: a `macos-15` job that builds the simulator target, boots a
  simulator, installs and launches the client. Whether the hosted runners
  give the simulator Metal is not known. If they do not, the job builds and
  does not launch.
- `release.yml`: a `build-ios` job that stages an unsigned
  `packages/ios-arm64` (the runtime and the ANGLE xcframework), beside
  `build-darwin`. The release signs nothing. An app developer signs with
  their own team when they pack, on a Mac, as `sol pack --apk` patches a
  per-ABI runner on Android.
- Secrets are needed only to sign a dev player we publish ourselves
  (TestFlight). Fork PRs get no secrets, so such a job runs on push or
  release only.

### 6. The lifecycle seams

The app contracts reserve these; iOS fills them behind the seam.

- **The suspend hold.** `ore::lifecycle::SuspendHold` is taken inside ore's
  lifecycle watch at `WILL_ENTER_BACKGROUND` and dropped when the suspend
  hook answers or times out. On iOS it is a UIKit background task
  assertion: begin in `take`, end in `Drop`, and end again in the
  expiration handler. The hook's deadline (`SUSPEND_HOOK_DEADLINE` in
  lattice/src/lib.rs, 10 s) must sit inside what the assertion buys.
- **The quit signal.** iOS gives none on a force quit and rarely fires
  `applicationWillTerminate`; SDL maps that to `TERMINATING`, which is
  already `AlloyEvent::Quit`. The docs already say suspend is the
  persistence moment. Nothing to add.
- **`exit()`.** Never reached on iOS: no app-initiated exit, no back
  gesture. The native branch in `ExitPolicy::exit` needs no iOS arm.
- **The launch fact.** `env.launch` is `"fresh" | "restored"`. Android's
  source is `savedInstanceState`. iOS has no equivalent by default: either
  always report `"fresh"`, or keep a runtime marker written at suspend and
  cleared at a clean end. Decide against what iOS restores.
- **No GPU work in the background.** iOS kills an app that touches the GPU
  while backgrounded. `WINDOW_BACKGROUNDED` (alloy/src/lib.rs, set at
  `WILL_ENTER_BACKGROUND`) already stops window frames. The offscreen work
  at the top of the raster `frame` (`flush_dirty`, shader-target writes)
  and the texture uploads queued behind it must hold too.
- **Visibility.** `DID_ENTER_BACKGROUND` and foreground map to
  `env.visibility` as on Android; SDL's UIKit backend sends the same events.

### 7. Facilities on the desktop branch

These compile on iOS today and take a branch that is not iOS's. Each gets
its iOS half when a feature touches it, not as part of this item:

- haptics, the share sheet, the video plane and the display vsync source
  are gated `android` / `not(android)`, so iOS takes the desktop branch;
- dialogs report `Unavailable` on iOS (`ore/src/dialog.rs`);
- the link facility reports `Unknown` on iOS (`ore/src/link.rs`).

## What must not change

`onSuspend`, `onQuit`, `exit`, `env.launch` and `env.visibility` keep their
shape and meaning. If a seam does not fit, the fix is behind the seam, and
the app contract is reconsidered only with that evidence in hand.

## Open

- How the dev player reaches developers: each builds and signs their own,
  or we publish one through TestFlight.

## Findings

### Step 1, 2026-12-05 (Xcode 27, Rust 1.96, on an Apple Silicon Mac)

`cargo build -p lattice --features go` compiles for `aarch64-apple-ios-sim`
and `aarch64-apple-ios`. The Rust graph needed no change: iroh, sysinfo,
netdev and rquickjs's bindgen all build for iOS as they are.

- ore: the iOS sdl3 table, and the darwin builtins archive per platform
  (`libclang_rt.ios.a`, `libclang_rt.iossim.a`). rustc cannot read
  `libclang_rt.iossim.a` to bundle it into ore's rlib ("Unsupported
  archive identifier"), so the iOS archives are linked `-bundle` and the
  final link takes them from the search path. Nothing links a binary yet,
  so the `___isPlatformVersionAtLeast` need is still unproven on iOS.
- libvpx: the device takes `arm64-darwin-gcc` (NEON on). Its objects carry
  a minimum of iOS 7.0, which libvpx's darwin target hard-codes; older
  objects link into a newer app. The simulator takes `generic-gnu` with the
  `cc` crate's flags as CFLAGS and LDFLAGS and the target compiler as LD
  (NEON off, multithreading on, objects for the simulator platform).
- The deployment target. Without `IPHONEOS_DEPLOYMENT_TARGET`, the C builds
  target the SDK's own version (iOS 27). The `MACOSX_DEPLOYMENT_TARGET` that
  `.cargo/config.toml` sets for every build breaks the iOS one: the `cmake`
  crate passes the target flags for C, C++ and ASM but not for OBJC, so
  SDL's Objective-C compiler check targets `macosx14.0-simulator` and the
  link fails. clang refuses both variables at once, and an empty
  `MACOSX_DEPLOYMENT_TARGET` stops rustc for the host build scripts. The
  builds above set `OBJCFLAGS=--target=arm64-apple-ios17.0[-simulator]`.
- Not a finding for iOS, a trap for a local build: with
  `CARGO_PROFILE_DEV_DEBUG=0` cargo strips the build-time crates, and Xcode
  27's strip leaves proc-macro dylibs rustc cannot load (E0463), as the
  release profile note in `.cargo/config.toml` describes. Keep
  `build-override` unstripped.
