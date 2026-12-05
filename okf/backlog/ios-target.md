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

SDL tracks the gap in two open issues, both on its 3.x milestone with no
pull request: libsdl-org/SDL#8292 (ANGLE for iOS, 2023) and #15310 (proper
ANGLE support on iOS, 2026, "feel free to create a PR"). Others work around
it the way ore does: Kivy (kivy/kivy#8534) and a public SDL3 example create
the window without the OpenGL flag, take SDL's Metal view and hand its layer
to ANGLE's EGL. If SDL ships EGL on UIKit, `metal_surface.rs` goes and iOS
takes the SDL path. SDL accepts no AI-written contributions, so a patch for
it is the maintainer's own.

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
Done in step 4: the goals are `ios-client`, `ios-runtime` and `ios`, with
`IOS_SDK=simulator|device`, and the `build-ios` CI job calls the goal.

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

Done up to the first workflow run; see Findings.

- A separate workflow (`.github/workflows/angle.yml`, started by hand)
  builds it with `scripts/build-angle.sh ios` and keeps the zip
  `angle-ios-<revision, 12 characters>.zip` as an asset of the release
  `angle-<revision, 12 characters>`, behind the `angle` environment's
  approval. It does not run on every CI build. Neither the workflow nor
  the script is iOS's alone: the release is per ANGLE revision with one
  asset per platform, and a platform that stops taking Electron's ANGLE
  is another leg and another branch of the script.
- The pin is `ANGLE_REVISION` beside `ELECTRON_VERSION` in
  `lattice/Makefile`, where every platform's Makefile reads both (they
  were defined in Makefile.darwin and Makefile.windows each). The workflow
  looks the revision up from the Electron version and fails a push where
  the two disagree.
- `lattice/Makefile.ios` fetches that asset with a stamp and a checksum
  (`angle-ios`), the way `angle-darwin` fetches Electron's zip.
  `IOS_ANGLE_DIR` stays as the override for an ANGLE built by hand.
- The zip holds a framework pair per SDK (`simulator/`, `device/`), not an
  xcframework: the bundle is made by make, which copies one SDK's pair. An
  xcframework can be made from the same pairs when an Xcode project needs
  one.
- `scripts/build-third-party-notices.ts`: the ANGLE row covers the iOS
  triples, and the libraries ANGLE links in statically have rows of their
  own, on every platform that ships ANGLE. No iOS goal stages the notices
  yet; that comes with step 5's release job.

### 3. The GL surface on iOS (ore)

Done; see Findings.

- The window is a Metal one (`SDL_WINDOW_METAL`, set explicitly: with no
  graphics flag SDL gives an iOS window its EAGL one). `SDL_Metal_CreateView`
  gives the window a UIView, and `SDL_Metal_GetLayer` its `CAMetalLayer`.
  ANGLE's Metal backend takes the layer as the `EGLNativeWindowType`: an
  `EGL_PLATFORM_ANGLE_ANGLE` display with the Metal type, then
  `eglCreateWindowSurface` and an ES 3 context. ore owns this path on iOS
  in place of `SDL_GL_CreateContext` (`ore/src/gl_surface/metal_surface.rs`);
  `GlSurface` above it keeps its shape.
- The context is created on the main thread and bound by the raster thread
  alone, as on every other platform.
- Pacing: `eglSwapInterval` does nothing in ANGLE's Metal backend on iOS
  and the swap does not wait; the wait is where ANGLE takes the layer's
  next drawable, at the first draw of the frame after. The loop cannot
  outrun the display, so the first version has no pacer. Step 4's first
  run reads the presented frame rate and the swap call's duration on an
  animating app. If latency or cadence is off, the pacer is CADisplayLink,
  and the display vsync source (`ore/src/display_vsync.rs`, Android-only
  today) gets the same CADisplayLink.
- Library lookup: ore loads ANGLE's libEGL itself, from the bundle's
  `Frameworks/`. `lattice/src/gl_libs.rs` and the SDL library hints are
  not used on iOS.
- `ore/src/threads.rs`: iOS takes the QoS classes macOS takes.

### 4. Entry and bundle

Done for the simulator; see Findings.

- iOS starts inside `UIApplicationMain`. `lattice::main` runs behind
  `ore::app_entry::run`, which on iOS hands the process to SDL with
  `SDL_RunApp`; SDL calls the main function back on the main thread once
  the app has launched, and the loop runs there as on a desktop. The
  command line is the desktop's, so `--dev-server` works as it is.
- `packages/cli/runtime/runtime.mk` builds and stages the executable
  (`dist/ios/<sdk>/`). `lattice/Makefile.ios` makes the `.app` without an
  Xcode project (`ios-app`): the executable, `Info.plist` from the template
  `lattice/ios/Info.plist`, the ANGLE frameworks under `Frameworks/` from
  `IOS_ANGLE_DIR`, and an ad-hoc signature. `ios-run` installs it on a
  simulator and launches it at a dev server.
- `Info.plist` keys: the launch screen (without it UIKit gives a small
  compatibility screen), the four orientations,
  `NSLocalNetworkUsageDescription` and ATS `NSAllowsLocalNetworking`, the
  camera and microphone usage strings.
- Still open: a device build signs with the developer's own Apple team and
  installs with `xcrun devicectl`. The bundle for an app developer (what
  `sol` makes from the staged executable) is not designed yet.

### 5. CI

- `ci.yml`: `build-ios` builds both SDKs and assembles the bundle; the
  simulator leg boots a simulator, installs and launches the client, and
  reads its log for the first frame. Done; the hosted runner's simulator
  has Metal, so a launch with no first frame fails the job (see Findings).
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

- The pump has no blocking wait on iOS: the client at rest takes about 12%
  of one core in the simulator (step 4 findings). The fix is a wait the
  run loop wakes, or SDL's main callbacks; decide with the pacer question
  of step 3.
- How the dev player reaches developers: each builds and signs their own,
  or we publish one through TestFlight.
- Whether macOS, and Windows, move onto ore's own ANGLE path later (ore
  loads EGL and makes the display, the surface and the context, as on
  iOS), once the iOS path has proven itself. It would drop SDL's EGL
  loader, the library path hints and the attribute callback there.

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

### Step 2, 2026-12-05 (ANGLE, built by hand on the Apple Silicon Mac)

- The revision is the one macOS ships: Electron v43.8.0 is Chromium
  150.0.7871.250, whose DEPS pins ANGLE `c5bf49e78850a5335a8fa2a7bfb53b559fbfc927`.
  The iOS pin follows `ELECTRON_VERSION` (now in `lattice/Makefile`).
- The checkout: ANGLE at that revision, `scripts/bootstrap.py`,
  `target_os = ['ios']` in its `.gclient`, `gclient sync --no-history
  --shallow`. It takes 12 GB; VK-GL-CTS, dawn and SwiftShader (4.5 GB) are
  not built.
- The gn args: `target_os = "ios"`, `target_cpu = "arm64"`,
  `target_environment = "simulator"` or `"device"`,
  `ios_deployment_target = "17.0"`, `ios_enable_code_signing = false`,
  `is_debug = false`, `is_component_build = false`, `symbol_level = 0`,
  `angle_enable_metal = true`, and `angle_enable_gl`, `angle_enable_vulkan`,
  `angle_enable_swiftshader`, `angle_enable_null`, `angle_build_tests`,
  `angle_has_rapidjson`, `treat_warnings_as_errors`, `use_remoteexec` all
  false. The targets are `libEGL_framework` and `libGLESv2_framework`; a
  clean build takes 4 minutes and 80 MB. libGLESv2 is 11 MB (simulator) and
  12 MB (device), libEGL 100 KB.
- The device build needs `use_lld = false`. The iOS 27 device SDK's .tbd
  stubs list only `arm64e-ios` and `arm64e.x1-ios`, and Chromium's lld
  refuses the `.x1` architecture ("malformed file"); Apple's linker reads
  them. The simulator SDK still lists `arm64-ios-simulator`.
- libEGL does not link libGLESv2; it loads
  `<executable dir>/Frameworks/libGLESv2.framework/libGLESv2` at the first
  EGL call (`OpenSystemLibraryAndGetError`, the iOS branch). The bundle
  layout of step 4 must match it.
- A probe (`xcrun simctl spawn` of a bare executable with `Frameworks/`
  beside it, no bundle) on an iOS 27 iPhone simulator: EGL 1.5 on the Metal
  platform type, an ES 3 context on a pbuffer, a clear read back exactly.
  `GL_VERSION` is `OpenGL ES 3.0 (ANGLE 2.1.1 git hash: c5bf49e78850)`, the
  renderer `ANGLE Metal Renderer: Apple iOS simulator GPU`. ES 3.0 is the
  same ceiling as ANGLE's Metal backend on macOS.

### Step 2, 2026-12-05 (the workflow's recipe, run on the same Mac)

- The hand-built libGLESv2 above held ANGLE's WebGPU back end and dawn:
  `angle_enable_wgpu` is on by default. With `angle_enable_wgpu = false`
  libGLESv2 is 5.6 MB (simulator) and 5.9 MB (device), and gn no longer
  reads `third_party/dawn`. Without that argument gn fails once dawn is
  gone from the checkout.
- The checkout the build needs is 4.7 GB, not 12: `custom_deps` drops
  VK-GL-CTS, dawn and SwiftShader, and `custom_vars` turns
  `checkout_angle_dawn_deps` and `checkout_angle_cl_deps` off (llvm's
  sources go with the second). depot_tools with its own python is 0.8 GB
  more. GitHub documents 14 GB for the macOS arm64 runners.
- depot_tools at a pinned commit with `DEPOT_TOOLS_UPDATE=0` needs
  `ensure_bootstrap` run once: nothing else fetches its python.
- `scripts/build-angle.sh ios` from an empty folder to the zip took 4
  minutes 14 seconds on the Mac (Xcode 27). The zip is 3.6 MB.
- With those frameworks, fetched by `angle-ios` from a `file://` URL: the
  probe passes (EGL 1.5, the clear read back as 255 128 64 255), the ore
  test passes, and the client launched by `ios-run` reaches its first
  frame (1206x2622) with the player's home screen on it.
- Besides abseil-cpp, zlib, astc-encoder, xxhash and libc++/libc++abi, the
  standalone build links volk (through the GPU info code), so the iOS
  notice carries volk's license too.
- The first run of the ANGLE workflow (2026-12-05) built the iOS zip on
  the macos-15 runner with Xcode 26.3 in 10 minutes and published it as
  `angle-ios-c5bf49e78850.zip` in the release `angle-c5bf49e78850`
  (sha256 `2e8c1cab41176c88d65625bfbd88e9d17eb3d0aef44a77e3370d08d578f3e794`).
  The client launched on the Mac with that zip reaches its first frame
  (1206x2622, the player's home screen).
- On iOS, alloy logged "Partial repaint off: libEGL not loadable
  (libEGL.so ...)": its own EGL lookup used the Linux name. It now loads
  the framework ore loads (`ore::gl_surface::EGL_FRAMEWORK_BINARY`).

### Step 3, 2026-12-05 (ore's GL surface over ANGLE's EGL)

- EGL goes through khronos-egl, the binding alloy already pins, loaded at
  run time from `<executable dir>/Frameworks/libEGL.framework/libEGL`.
  Nothing links ANGLE, so the build needs none.
- The sdl3 crate's Metal view builder is macOS-only and hides the view, so
  the view goes through `sdl3::sys::metal`.
- khronos-egl's error text for a lost context does not hold
  `EGL_CONTEXT_LOST`, which alloy tells a loss by. ore words its own EGL
  failures the way SDL does, with the error's name
  (`ore/src/gl_surface/egl_error.rs`).
- A context loss: `RECOVERY_RECREATES_WINDOW` stays false on iOS. ore
  destroys the surface and the context, terminates its own display and
  makes all three anew, with a new Metal view on the same window. At the
  process end nothing of EGL is destroyed; only the Metal view goes.
- alloy's own EGL lookup (`egl_headless::load_egl`: buffer age, the Android
  frame timestamps, the surface's sample count) found no library on iOS.
  It now takes ANGLE's framework from the bundle, the library ore loaded.
- An ore test (`ore/src/tests/gl_surface.rs`) loads ANGLE, opens the Metal
  display, takes the window config, creates the context with reset
  notification (granted), binds it without a surface and reads
  `GL_VERSION` through `eglGetProcAddress`. It runs as a bare executable:
  `cargo test -p ore --features window --target aarch64-apple-ios-sim
  --no-run`, the binary beside a `Frameworks/` folder, `xcrun simctl
  spawn`. This is the first iOS link of ore: it links, so the builtins
  archive answers `___isPlatformVersionAtLeast` there too.
- The first run of that test after the simulator booted took 60 s inside
  the test; every later run took about a second. Not explained.
- Left for step 4's launch: the Metal window and its view under
  `UIApplicationMain`, `eglCreateWindowSurface` on the layer, the picture,
  the size after a rotation (SDL and ANGLE both set the layer's drawable
  size), touch through the Metal view, the pacing read, and the recovery
  (`GL_CHROMIUM_lose_context`).

### Step 4, 2026-12-05 (the dev client in the iPhone 17 simulator, iOS 27)

A release build, made with `make -C lattice ios-app` and started with
`simctl launch ... --dev-server 127.0.0.1:<port>`; the dev server ran on
another machine behind an ssh reverse tunnel.

- It launched at the first try. No `UIApplicationSceneManifest` key is
  needed under the iOS 27 SDK: SDL supplies its scene delegate in code.
- The picture is right and upright: the player's home screen, and apps a
  dev server pushes. The window is 1206x2622 pixels, 402x874 points; the
  screenshot of the simulator has the same pixel size, and the safe area
  holds the status bar clear.
- Pacing without a pacer: 300 frames in 5.0 s on the 60 Hz display, no
  missed present, one frame step per refresh, wall-clock frame intervals
  16.665 ms on average (deviation 0.65 ms), two frames in flight. The
  wait at the next drawable paces the loop, as step 3 read in ANGLE.
- At rest the client takes about 12% of one core (10 to 13% in three
  reads): SDL's UIKit pump has no blocking wait. See Open.
- A forced context loss (`/gpu?lose=1`, `GL_CHROMIUM_lose_context`)
  recovers on the same window in about 0.25 s: the display terminated and
  initialized again, a new Metal view, frames go on.
- The first launch after the simulator booted took 6 s in ANGLE's display
  init and 6 s more to the first GPU work; a later launch takes 1.2 s from
  start to connected. The 60 s of step 3's test did not come back.
- One hang, not reproduced: the first process, about two minutes after its
  start, took a pushed app and never built a frame (no log line, the
  process in an uninterruptible wait, `simctl terminate` hanging on it).
  Six more pushes on later processes, one of them after 150 s at rest,
  went through.
- `sample` on the hung process, from an ssh session, hung too and wrote
  nothing, so the hang has no stack.
- Not run: rotation, and touch through the Metal view. `simctl` has no
  command for either, and Simulator.app cannot be driven without a login
  session of the build user.

### Step 5, 2026-12-05 (the `build-ios` job on the macos-15 runner)

- The first run (CI run 47560991676, Xcode 26.3, an iPhone 17 simulator on
  iOS 26.2) built both SDKs and launched the debug client: EGL 1.5 on
  ANGLE's Metal backend, `ANGLE Metal Renderer: Apple iOS simulator GPU`,
  the first frame at 1206x2622 about 12 s after the start, the player's
  home screen in the screenshot. The hosted runner's simulator has Metal,
  so the launch step now fails the job.
- ore's window line printed the size asked for (1280x720) as the window's.
  A UIKit window fills the screen; the line now gives both what was asked
  and what the window got.
