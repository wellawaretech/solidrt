---
title: Add iOS as a build target
description: iOS is a new build target, not a port. With Impeller gone, every native dependency builds for iOS upstream; what is left is our own wiring (toolchain targets, SDL in ore, libvpx's target, compiler-rt), ANGLE on Metal built from source with an EGL surface ore makes on SDL's Metal view, an app bundle assembled by make, CI on the macOS runners, the lifecycle seams the app contracts already reserve, the iOS half of every ore facility, and `sol pack --ios` on the runner and the pack folder inside the bundle.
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
- `ci.yml` builds the simulator target on every push.
- The app contracts (`onSuspend`, `onQuit`, `exit`, `env.launch`,
  `env.visibility`) are unchanged, and their iOS halves are filled.
- Every ore facility does on iOS what it does on Android: no facility
  takes the desktop branch on iOS by default.
- `sol pack --ios` makes a signed app of the project, for the simulator
  and for a device (step 8).

## Order of the remaining work

1. The lifecycle seams (step 6), first: the GPU work in the background and
   the suspend hold can get the app killed on a device, and every later
   step runs on top of the lifecycle.
2. The pump's wait: done
   (okf/done/pump-wait-and-pad-sampling.md). ore blocks the pump in the
   main run loop; read in the simulator on 2026-12-24. Not with the
   pacer: pacing needs no pacer (step 4: 300 frames in 5.0 s without
   one), and the display vsync source of step 7 runs its CADisplayLink on
   a thread of its own, as the Choreographer does.
3. The facilities (step 7).
4. The pack (step 8). Stages 1 (the simulator) and 3 (a project's own
   runtime) are done; the device stage, 2, waits for an iPhone and an Apple
   team, and shares its signing with `sol run --ios` on a device.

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
`IOS_SDK=simulator|device`, and CI's `macos` job calls the goal.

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
  `packages/cli/src/ios/Info.plist` (shared with `sol run --ios`), the
  ANGLE frameworks under `Frameworks/` from `IOS_ANGLE_DIR`, and an ad-hoc
  signature. `ios-run` installs it on a simulator and launches it at a dev
  server.
- `Info.plist` keys: the launch screen (without it UIKit gives a small
  compatibility screen), the four orientations,
  `NSLocalNetworkUsageDescription` and ATS `NSAllowsLocalNetworking`, the
  camera and microphone usage strings.
- **The local network permission with service discovery**: the prompt, the
  answer "no", and a type that `NSBonjourServices` does not name, on a real
  device. The simulator does not show them. From
  [service-discovery](../plans/service-discovery.md).
- Still open: a device build signs with the developer's own Apple team and
  installs with `xcrun devicectl`. The bundle for an app developer (what
  `sol` makes from the staged executable) is not designed yet.

### 5. CI

- `ci.yml`: `build-ios` builds both SDKs and assembles the bundle; the
  simulator leg boots a simulator, installs and launches the client, and
  reads its log for the first frame. Done; the hosted runner's simulator
  has Metal, so a launch with no first frame fails the job (see Findings).
- Taken out of `ci.yml` on 2026-12-16: the macOS arm64 runners were
  short, and a job that got none failed CI, which gates the release.
  Back on 2026-12-18 as build steps of the one `macos` job (the darwin
  test suites before them), so CI asks for no second macOS runner. Build
  only, both SDKs at debug and the bundle; the simulator launch is in the
  history of `.github/workflows/ci.yml` (removed in the commit "CI:
  build-ios out until iOS is released").
- The release, done 2026-12-18 as a preview: `release.yml`'s
  `build-ios` job, beside `build-macos`, runs `make -C lattice ios-dist`,
  which stages one package per SDK, as one per Android ABI:
  `packages/ios-arm64` (device) and `packages/ios-arm64-sim`, each
  with `solidrt-go`, ANGLE's framework pair and the notices of its own
  triple, unsigned. A job of its own, not steps of `build-macos`, so the
  two run at the same time (the first release run: 25 minutes for
  `build-ios`, 35 for `build-macos`). A release is rare, so its second
  Mac runner is not CI's problem of short runners. No xcframework: the
  bundle is made by make, which takes one SDK's pair. The release signs nothing; an
  app developer signs with their own team when they pack. Secrets are
  needed only to sign a dev player we publish ourselves (TestFlight), on
  push or release only.
- The runtime executable (`solidrt`) is packaged beside the player since
  step 8, stage 1: the runner `sol pack --ios` lays the app beside.
- `sol run --ios`, the first consumer of the simulator package, done
  2026-12-19: the project's `@solidrt/ios-arm64-sim` dev dependency
  (added after asking, as the Android targets are), or a checkout's
  `dist/ios/`, makes the `.app` (`packages/cli/src/ios/bundle.ts`, the
  `Info.plist` template moved there), installed in the booted simulator
  (`--device` picks one of several); the server launches it with `simctl
  launch --console-pty` in place of the desktop client and terminates it
  on shutdown. The Player's identity is its own (a package at a release
  version is the published Player, else the dev one), and its
  `MinimumOSVersion` is the executable's `minos` (`vtool -show-build`). A
  second run on a served project is refused before the install, which
  would replace the running Player. The stock Player only: an app that
  imports a module of its own runtime is refused.
- Next: the device: signing and `xcrun devicectl`, with the pack's
  (step 8, stage 2).

### 6. The lifecycle seams

Decided 2026-12-07; the app contracts are unchanged. SDL delivers its
app events to event watchers only (never queued, every SDL 3.4 we
pinned), so ore's lifecycle watch is the one source of the lifecycle,
and it is deduplicated there (SDL's scene delegate and its notification
observer can both send a transition on iOS).

- **The suspend hold.** `ore::lifecycle::SuspendHold` is a UIKit
  background task assertion on iOS: begun on the main thread inside the
  watch at WILL_ENTER_BACKGROUND (legal while still active), ended once
  through the main-thread bridge when the last clone drops or by the
  expiration handler, whichever first (`BackgroundTask`, end-once under
  a mutex). The hook deadline stays the constant 10 s: the budget cannot
  be read at resign-active, and the budget's end is a fact the hold
  reports (`expired`), which lattice logs. objc2-ui-kit, pinned.
- **No GPU work in the background.** alloy's `gpu_gate` replaces
  `WINDOW_BACKGROUNDED`, in the platform's two steps. At
  WILL_ENTER_BACKGROUND frames stop (no window draw, no present: the
  picture holds), and every other GPU command still runs, so a UI thread
  waiting on a GPU reply is answered and the suspend handlers run. At
  DID_ENTER_BACKGROUND the gate closes: the raster thread lets a batch the
  UI thread is inside finish (its busy flag, bounded), drains (glFinish)
  and parks; the main thread waits for the acknowledgment, bounded
  (400 ms, under SDL's 500 ms surface wait on Android). At
  DID_ENTER_FOREGROUND the gate opens, the held commands run in order,
  frames drop until the rebind, and the first visible frame is drawn whole
  after it. The same on Android. No idle Tick while closed. The residual:
  a blocking GPU request from JS outside a batch the drain waited for (a
  network callback creating a texture, a suspend handler that creates GPU
  resources) waits for the foreground, with the UI thread blocked.
- **Visibility.** hidden = DID_ENTER_BACKGROUND, visible =
  DID_ENTER_FOREGROUND, both from the watch (visible routed through
  alloy's loop so liveness rebinds). SDL's synthetic WINDOW_MINIMIZED /
  RESTORED are not visibility on Android and iOS. A resign-active
  (Control Center, the switcher, a call) is not hidden: the window
  blurs, `onSuspend` runs, frames stop, the picture holds.
- **The quit signal.** TERMINATING reaches `onQuit` through the watch
  (`Lifecycle::Terminating`); before this it reached nothing. A
  suspended app gets no signal; suspend is the persistence moment.
- **`exit()`.** Reachable on iOS and ends the process, as on desktop;
  no iOS arm. `background()` does nothing on iOS (no API; ore says so).
- **The launch fact.** iOS reports "fresh" always: nothing distinguishes
  a system reclaim from the user's swipe-kill, and a marker would restore
  a session the user ended.
- Later: LOW_MEMORY as `Lifecycle::LowMemory` for a cache trim.
- Later: non-blocking GPU creates (ids are UI-allocated already) retire the
  residual.
- Later: visibility is the one window fact seeded into an engine built
  while the pump is blocked; the geometry still comes through
  EmitInitEvents, answered when the loop next turns. The same seeding
  pattern applies if a host needs another fact there.

### 7. The facilities

Every facility works on Android, the desktops and iOS, so each gets its
iOS half in this item. Most are gated `android` / `not(android)` and so
take the desktop branch on iOS, which on a phone is the wrong answer.
A read of ore on 2026-12-07:

Wrong on iOS today (a desktop or Linux branch that does not fit):

- **Haptics** (`ore/src/haptics.rs`): the desktop's `Support::none()`.
  A phone has a haptic engine: UIFeedbackGenerator or Core Haptics.
- **Share** (`ore/src/share.rs`): answers `Unavailable`. iOS has the share
  sheet, `UIActivityViewController`.
- **Dialogs** (`ore/src/dialog.rs`): `Unavailable`. SDL has no file dialog
  on UIKit, so ore presents `UIDocumentPickerViewController` itself.
- **Content** (`ore/src/content.rs`): every call errors off Android. The
  documents the picker gives are security-scoped URLs, which need a start
  and stop of their access around each use; content is the picker's other
  half, as on Android.
- **Link, opening** (`ore/src/link.rs`): iOS takes the Linux probe (xdg-open,
  the portal), finds neither and reads `Unavailable`, so an open is refused
  before it reaches `SDL_OpenURL`, which works on UIKit. iOS takes the
  Windows, macOS and Android probe.
- **Link, the own scheme** (`ore/src/link/registration.rs`): iOS takes the
  freedesktop branch (`all(unix, not(macos, android))`) and would write a
  .desktop file. On iOS, as on macOS, the bundle declares the scheme
  (`CFBundleURLTypes` in `Info.plist`); a link that opens the app arrives
  through the app delegate, which the link's incoming side must take.
- **Display vsync source** (`ore/src/display_vsync.rs`): none off Android.
  CADisplayLink, on a thread of its own (Order, 2).

To verify on iOS (through SDL or shared with macOS, so most likely right):

- the camera (SDL's CoreMedia backend) and the permission probe and request
  (the AVFoundation code macOS shares, `ore/src/permission.rs`);
- the clipboard, the audio devices, gamepads, power, the locale, the system
  theme, text input (the on-screen keyboard over the Metal view), the pref
  folder (inside the app's container);
- the video plane: off Android, video decodes into a texture; iOS keeps
  that path, a plane is not needed for the contract.

### 8. Pack

`sol pack --ios` follows `sol pack --apk`: a stock runner from the platform
package, the app laid in beside it, the identity written, signed. What
differs is where the payload sits and who signs.

**The payload is the pack folder, inside the bundle.** The desktop trailer
does not fit: bytes appended to a Mach-O break its code signature. But the
stock entry already boots a pack folder next to its executable
(`lattice::payload::load_adjacent_folder`: `manifest.json`, the bundle it
names, `assets/`), and on iOS the executable sits at the root of the
`.app`. So the bundle is the `--folder` layout (`pack/layout.ts`) plus
`Info.plist`, `Frameworks/` and the signature, and no Rust change is
expected. The manifest lists its own files, so the bundle's other files
do not disturb it. To check in stage 1: that `current_exe()` names the
executable inside the bundle, and that a read-only bundle is fine (assets
are read, never written; storage is the container's, by the app id).

**Stage 1: the simulator, signed ad hoc.** Done 2026-12-19 (see
Findings). Needs no Apple account, so it runs on the Mac mini end to end.

- The runner ships. `ios-dist-sdk` also builds `ios-runtime` and copies
  `solidrt` into `packages/ios-arm64{,-sim}/` beside `solidrt-go`; the
  packages' `files` list it. Its own target dir means a second full
  compile per SDK in the release's `build-ios` job (25 minutes today);
  CI's `macos` job builds the simulator runner only.
- `lib/artifacts.ts` resolves the runner as it resolves the Player
  (`SOLIDRT_HOME/dist/ios/<sdk>/`, then the package), and `ios/bundle.ts`
  makes either app: executable, frameworks, `Info.plist`, extra files.
- `sol pack --ios --simulator` writes `dist/<name>.app`; on a host other
  than a Mac it is refused (`codesign`, `plutil` and `actool` are
  Xcode's). The pack target is the project's `@solidrt/ios-arm64-sim`,
  added after asking, as for `sol run --ios`.
- `Info.plist` from the identity: `CFBundleIdentifier` is the `appId`,
  checked against Apple's rule (letters, digits, `-` and `.`; Android's
  `_` is not allowed, so such an id is refused with the reason),
  `CFBundleDisplayName` the `displayName`, the version the package
  `version`. `uses` writes the iOS column of the table in `pack/docs.md`:
  the camera and microphone purpose strings, from the display name
  ("<displayName> uses the camera."); `wake` and `alarm` say "later" and
  are noted, as there (only when the app turns one on: `wake` is on by
  default).
- The icon: `assets/icon.png`, the Android convention, compiled by
  `actool` into `Assets.car` from a one-size `AppIcon` set, and its
  partial plist merged. Without one, the system's blank icon and a note.
- Verify: `simctl install` and `launch` of a packed probe app; it boots its
  payload, loads an asset and a font, keeps a value in storage across a
  relaunch, and sits beside the dev Player. A test for the plist and the
  id rule, as `pack-android.test.ts`.

**Stage 2: a device, signed with the developer's team.** Shared with
`sol run --ios` on a device, which signs the Player the same way.

- The identity: the signing identities `security find-identity -v -p
  codesigning` lists and the provisioning profiles Xcode keeps
  (`~/Library/Developer/Xcode/UserData/Provisioning Profiles`), decoded
  with `security cms -D`; the profile whose app id matches the bundle id,
  with a certificate of a listed identity. Explicit knobs beside the
  pick, as the API rule asks: `ios.team` and `ios.profile` in the
  project's `solidrt` config, and a report of what was chosen.
- The bundle: `embedded.mobileprovision`, the entitlements taken from the
  profile, `codesign --sign <identity> --entitlements`, frameworks first.
- `sol pack --ios` (no `--simulator`) writes an `.ipa` (`Payload/<name>.app`,
  zipped) for TestFlight and the App Store; `ios.buildNumber` is
  `CFBundleVersion`, which must only ever grow, as `android.versionCode`.
  The upload itself stays the developer's (Transporter, `altool`).
- `sol run --ios --device <id>`: the Player under a bundle id in the
  developer's team (`<appId>.player`, as the project Player on Android,
  since `com.solidrt.player.dev` belongs to nobody's team), installed with
  `xcrun devicectl device install app` and launched with `devicectl
  device process launch`; the device dials the LAN address, so the server
  needs `--lan`, as on Android.
- Verify on an iPhone: the pack installs and boots; the suspend hold's
  expiry, which the simulator never enforces (step 6 findings), is read
  there too.

**Stage 3: a project's own runtime on iOS.** Done 2026-12-19 (see
Findings). `runtime.mk` already has the iOS goals; `lib/runtime.ts`
resolves `<runtime>/ios/<sdk>/solidrt` and `solidrt-go` (`iosBinary`, with
the notice, the error and the version check of the other targets), the
frameworks come from the stock target, and `sol run --ios` and the pack
take them. `sol run --ios` bundles in memory to know a `runtime:*` import
(`neededModule`, moved from `sol android` into `lib/runtime.ts`); the
project's Player installs as `<appId>.player` named "<displayName> Player",
as on Android, and the server refuses a runtime import only on the stock
Player (`--ios-own`). The build hint in the notices now names the goal
(`make -C runtime ios-client`, and for Android `android-client` or
`android-runtime`, with `ANDROID_ABI` off the default ABI), where it said
`make -C runtime` for every target.

Not in this step: the own link scheme in `Info.plist` (`CFBundleURLTypes`)
comes with the link's iOS half (step 7); the launch screen's colour with
the splash; `wake` and `alarm` with their iOS facilities.

## What must not change

`onSuspend`, `onQuit`, `exit`, `env.launch` and `env.visibility` keep their
shape and meaning. If a seam does not fit, the fix is behind the seam, and
the app contract is reconsidered only with that evidence in hand.

## Open

- The pump's run loop block on a device. In the simulator the main
  thread blocks in the run loop and the process makes about 1,340
  context switches a second at rest where it made about 7,900
  (okf/notes/pump-wait-findings.md). Not read yet, for want of an iPhone:
  a real touch ending the block, and the same counters on a device. They
  go with the device stage (step 8, stage 2).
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
  the framework ore loads (`ore::gl_surface::egl_library_candidates`).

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
- A context loss: `ore::gl_surface::LOSS_TAKES_DISPLAY` stays false on iOS. ore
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

### Step 6, 2026-12-07 (the lifecycle seams, iPhone 17e simulator, iOS 27)

A debug build, made with `make -C lattice ios-app IOS_SDK=simulator
PROFILE=debug` and launched with `simctl launch ... --dev-server`; the dev
server ran on another machine behind an ssh reverse tunnel. A probe app
with a counter on `onFrame`, an `onSuspend` that answers after 3 s, and a
second one whose `onSuspend` never answers. The app was sent to the
background by launching Settings with `simctl`, and brought back by
launching it again. The figures are functional reads of a debug build.

- The objc2-ui-kit 0.3.2 features are `UIResponder` (the class is behind
  its superclass's feature), `UIApplication` and `block2`. In this version
  `beginBackgroundTaskWithExpirationHandler:` is a safe method.
- First read, the one-level gate. The sequence is as designed, once per
  transition: `will background`,
  `suspend hold begun (background task 2)`, `GPU paused: 1 commands held,
  drained in 0 ms`, `[sol] suspend`, the handler's 3 s, `suspend handler
  finished in 3012 ms; hold released`, `suspend hold released after
  3020 ms`, then `did background`, `GPU pause acknowledged in 0 ms`,
  `visibility: hidden`, and at the return `did foreground`, `GPU resumed
  after 16.7 s: 0 held commands run, 1 frames dropped`, `visibility:
  visible`. Between the pause and the resume no other `[alloy]` line.
- SDL sends every transition twice on iOS, as F3 of the plan expected.
  At debug level each of `will background`, `did background` and `did
  foreground` is followed within 1 to 8 ms by `repeated ... dropped`, so
  without the dedupe each would begin a second hold and pause twice.
- iOS sends DID_ENTER_FOREGROUND at launch as well (the first
  `applicationDidBecomeActive`); the gate is open then, and the
  visibility repeats `visible`, which the contract tolerates.
- In the simulator DID_ENTER_BACKGROUND came 1 to 14 s after
  WILL_ENTER_BACKGROUND when Settings was launched over the app. The
  suspend handler often finished before it.
- `backgroundTimeRemaining` read at DID_ENTER_BACKGROUND was unlimited
  (`over 3600 s`) in every run, also with the hold still taken.
  The simulator enforces no budget, so the expiration path was not seen.
- The never-answering handler: `suspend handler did not finish within
  10000 ms`, then `suspend hold released after 10003 ms`.
- The system log shows our task (2) created at resign-active and ended
  once, with no complaint about a task running too long or an invalid
  identifier, and no Metal activity of the process between the pause and
  the resume.
- Two screenshots 1 s apart after the return show the counter advancing
  (556, then 659): the first frames after the rebind are live.
- `env.launch` read `fresh` on every launch, also after `simctl
  terminate`.
- `exit()` in the dev client goes back to the player, as documented; the
  process-ending branch is the standalone runtime's and was not run.
  `applicationWillTerminate` cannot be driven from `simctl` (its
  `terminate` kills), so `Lifecycle::Terminating` was not seen.
- First read (the gate closed at WILL_ENTER_BACKGROUND), found once:
  backgrounded about 1 s after the mount, the UI thread was inside a
  paint that waited on a GPU request held behind the closed gate
  (`Slow frame: 17872.9 ms ... paint 17872.3, wordShapes 1`). The JS side
  did not run in the background at all: the suspend handler started only
  at the resume, 18 s later. The review made this the design defect it
  is (the same holds on Android for the quit hook), and the gate became
  the two-level one in step 6 above.
- Second read, the two-level gate, the same simulator: `GPU frames off`
  at will background, the handler starting at once (`probe: suspend
  start` in the same millisecond as `[sol] suspend`, before `did
  background`), and at did background `GPU gate closing`, `GPU paused: 1
  commands held, drained in 0 ms`, `GPU pause acknowledged in 0 ms`. Seven
  runs backgrounded 0 to 1.5 s after the mount, five with the
  never-answering handler and two with the 3 s one: the 3 s handler
  finished about 2 s into the background (`suspend handler finished in
  3005 ms`), and the never-answering one hit its 10 s deadline in the
  background in four of five runs. The resumed line read `0 held
  commands run, 1 frames dropped during resume` in every run. The system
  log has no complaint about the background tasks.
- In one of those runs the whole process logged nothing for 16 s in the
  background, the main thread included, with our task still held, and
  the 10 s deadline fired late (`hold released after 19105 ms`). Two
  facts exclude a GPU request held by the gate: the deadline fired
  0.66 s before `did foreground` and before the gate opened, and the
  resumed line says `0 held commands run`. It reads like the simulator
  suspending the process despite the task; not seen again; no
  expiration line. The device read settles it.
- Third read, after the frame signal was also gated on the GPU gate (no
  FrameRendered while closing or closed): a probe that draws a new random
  word at a random size every frame, so the glyph atlas grows under every
  paint, with the never-answering handler. Five runs backgrounded 0.5 to
  1.5 s after the mount:
  - every run: `probe: suspend start` before `did background`, `0 held
    commands run` at the resume, and no paint between the pause and the
    resume;
  - three runs: the deadline fired in the background at 10004 to
    11313 ms;
  - two runs: the deadline came late (15079 and 15345 ms), with the
    whole process silent in the system log for 13 s and 9 s, the same
    pattern as the second read, and before the gate opened;
  - one run: the UI thread was still inside a batch 400 ms after did
    background (debug build, paints of up to 135 ms back to back). The
    main thread warned `GPU pause not acknowledged within 400 ms`, and the
    raster thread paused at the same bound. Nothing was held: `0 held
    commands run`.
- Android, 2026-12-07 (the SM-T500, release dev client, a home press and
  a return, the 3 s handler and the churn one):
  - WILL and DID arrive back to back inside `nativePause`. The log reads
    `will background`, `GPU frames off`, `did background`, `[sol]
    suspend`, `GPU gate closing`, `GPU paused`, the ack, then `[sol]
    visibility: hidden`. The handler starts before the pause and runs in
    the background (`finished in 3054 ms`, the churn one's deadline at
    10021 to 10027 ms).
  - At the return: `did foreground`, `GPU resumed ... held commands run`,
    `visibility: visible`. hidden and visible each come once per cycle;
    the queued MINIMIZED no longer repeats hidden. The picture after
    every return is live, also after a 60 s background.
  - A dev push while hidden mounts the new app in the background; at the
    resume `1 held commands run`, and the pushed content is on screen.
    The new engine first read `env.visibility` as `visible` while the app
    was hidden. Fixed: lattice replays the last delivered visibility into
    every engine it builds, beside the launch fact (alloy's EmitInitEvents
    is answered only when the main loop turns, which it does not while the
    Android pump is blocked). Core's visibility signal now starts at the
    replayed value, so a read in the same pass sees it. On the tablet, a
    push while hidden now mounts with `visibility: hidden`.
  - `/stats` after four cycles: `gpuPauses` 4, `gpuHeldCommands` 1.
  - Dismissing the app from recents is the platform's kill:
    ActivityManager `remove task` SIGKILLs the process 1 ms after
    `onDestroy()`, so no quit hook runs. The suspend hook had already run
    at the background.
  - The first background after a cold start timed out the ack
    (`GPU pause not acknowledged within 400 ms`, 7 of 7 tries). The cause
    was not the swap but SDL's event-watch mutex. A debug line on the
    pause named what the raster thread did before it (`frame: present,
    begun 447 ms ago, ended 0 ms ago`, with no slow swap logged): the
    thread was stuck after the swap, in the wake it sends with the frame's
    report, an SDL event push. SDL runs event watchers with the watch
    list's mutex held (SDL_DispatchEventWatchList), and every
    SDL_PushEvent takes that mutex. Our wait for the acknowledgment runs
    inside the lifecycle watch, so the wake blocked until the wait gave
    up. Fixed: the raster thread wakes the main loop only while the gate
    allows it (`gpu_gate::wakes_allowed`: Open and Resuming), since the
    loop drops a frame signal while the gate is not open anyway. The swap
    and make-current go through SDL's GL hooks and SDL's log through its
    own lock, so neither takes the event mutex. Re-read: four cold starts
    and two warm cycles all acknowledge in 0 to 13 ms. A frame that passed
    the top-of-frame gate also re-reads it right before its swap and skips
    the swap when frames went off.
  - Residual: a wake push that read Open a moment before WILL's
    `stop_frames` can still be caught by the WILL and DID dispatch: the
    watch-list mutex is held for the whole dispatch, so a push arriving
    meanwhile waits on it. The ack then times out,
    bounded by the 400 ms and warned, and the raster thread parks when
    the callback returns. On iOS, the hold's end hop (SDL_RunOnMainThread,
    an event push) can wait on the same mutex while the main thread is in
    the DID watch, bounded the same way, and harmless.

### Step 8, stage 1, 2026-12-19 (`sol pack --ios --simulator`, iPhone 17 simulator, iOS 27)

A debug runner (`make -C runtime ios-runtime IOS_SDK=simulator
PROFILE=debug`) and a probe project: an asset, a counter in storage, the
camera in `uses`, `assets/icon.png`.

- No Rust change: the runner compiles for the simulator as it is, and the
  stock entry boots the pack folder beside it in the bundle
  (`load_adjacent_folder`). The storage folder is the app's own
  (`.../SolidRT/com.example.iosprobe/data`), the asset reads from the
  bundle, and the counter went 1, 2, 3 over three launches.
- The bundle holds the runner, the pack folder, `Frameworks/`,
  `Assets.car` with actool's icon files, `Info.plist` and
  `_CodeSignature`; the camera purpose string and actool's
  `CFBundleIcons` keys are in the plist, `MinimumOSVersion` 17.0 from the
  runner's `minos`. The home screen shows the compiled icon, beside
  Player.dev.
- A fresh clone's runtime build needs `make player-bundle` first: the
  runtime crate embeds the player bundles (`runtime/build.rs`), even for
  the runtime binary. `ios-dist-sdk` has them as prerequisites, so only a
  direct `make -C runtime ios-runtime` meets it.
- The runner warns `Cannot listen for links` at start: the link facility's
  desktop branch on iOS (step 7).
- The device-SDK runtime, the release-opt build and the `ios-dist-sdk`
  staging of both executables are not run here (the Mac mini's disk);
  `make -n` shows the goal's commands, and CI's `macos` job runs the
  simulator's on the next push.

### Step 8, stage 3, 2026-12-19 (a project runtime, iPhone 17 simulator, iOS 27)

A probe project declaring `"runtime": "runtime/dist"`, with a freshly
built simulator runner and the step 6 Player staged in
`runtime/dist/ios/simulator/`, and a stock package holding the frameworks
only.

- `sol pack --ios --simulator` took the project's runner (`>> runner: ...
  (the project's runtime)`); the packed app booted its payload from it.
- `sol run --ios` installed `com.example.iosprobe.player`, "iOS Probe
  Player", which connected.
- No project Player and a `runtime:hello` import: refused before anything
  is installed, naming `make -C runtime ios-client`. No project Player and
  no import: the notice, then the stock Player. The project Player and the
  import: installed, and the server does not refuse.
- Not run: a real custom runtime built for iOS (the probe stages the stock
  executables in its place, so the module itself was not loaded).
