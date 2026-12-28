---
title: The platform cfg sites still outside ore - alloy's and lattice's
description: 68 lines in alloy (17) and lattice (51) choose by platform; what is per platform moves to ore (the GL library locations and preload, the loss fact, nine JNI exports, the owner-only file, the quit budget, the link listener's Android answer), alloy's Android gate on the frame timestamps goes for the extension check, lattice's Android host entry and its mDNS discovery are gathered into two files named as exceptions, and the audit fails on any site outside that list.
created: 2026-12-23
---

# The platform cfg sites still outside ore - alloy's and lattice's

From the ore review of 2026-12-10 in [okf/review/](../review/ore.md):
"Layering and style" and recommendation 12 ("finish or ring-fence the
remainder; list the allowed exceptions"). The rule: CLAUDE.md, "Projects"
("their existing OS code moves to ore now, not when a feature touches it").

## The count

`bun scripts/audit.ts --all` reads 68 on main after the wave that took
forge's and flux's sites: alloy 17 (`egl_headless.rs` 8,
`frame_timestamps.rs` 8, `app.rs` 1) and lattice 51 (`lib.rs` 20,
`entry.rs` 11, `go/connection.rs` 7, `wake.rs` 5, `gl_libs.rs` 4, and one
each in `storage.rs`, `runtime.rs`, `go/tunnel.rs`, `go/control.rs`).

## What is platform code and what is not

The placement question asks "is it per platform", not "does it call
libEGL". alloy's EGL code (the pbuffer context, the buffer age and the
damage region, the sample count read, the frame timestamps) is the same
code on every platform: it is rendering code and stays in alloy, with its
`khronos-egl` and `libloading` dependencies. Only three things in alloy
are per platform, and each is small.

## Decisions

### alloy

1. **The GL library locations move to ore.** `egl_headless.rs` holds the
   library names per platform and the candidate paths (next to the
   executable first, then the loader's own search; a name with a
   directory in it only beside the executable). ore's `gl_surface`
   already owns "where the GL libraries come from". It gains
   `gl_surface::egl_library_candidates()` and
   `gl_surface::gles_library_candidates()`, each a `Vec<PathBuf>`: the
   halves meet on plain paths. alloy keeps `load_egl`, `load_gles` and
   everything above them, over those two calls. ore's iOS loader
   (`metal_surface.rs`) takes its one path from the same function, and
   `EGL_FRAMEWORK_BINARY` stops being public if nothing else names it.
   Rejected: moving the pbuffer context, the buffer age and the frame
   timestamps into ore as `GlSurface` methods (they are not per
   platform); handing alloy a loaded `khronos_egl` instance (a library
   type in ore's interface where a path does).
2. **The Android gate on the frame timestamps goes.** `probe()` already
   asks for `EGL_ANDROID_get_frame_timestamps` in the extension string, so
   it runs on every target and answers `Unsupported` where the extension
   is absent, the way `raster/buffer_age.rs` probes without a `cfg`. The
   clock is `ore::time::monotonic_ns()` (CLOCK_MONOTONIC on unix, the
   extension's clock); `now_ns` and alloy's `libc` dependency go. The
   `cfg_attr` on `State::Armed` goes with the gate.
   Check: the extension must be absent on desktop (the line
   `[alloy] EGL display extensions:` names them) on Linux, Windows and
   macOS. If a desktop stack advertises it, stop and report: the
   process-relative clock off unix would be the wrong one.
3. **What a loss takes with it is ore's fact.**
   `RECOVERY_RECREATES_WINDOW` becomes `ore::gl_surface::LOSS_TAKES_DISPLAY`
   (a public const, with the measured reasons that stand in alloy's
   comment today), `Window::recreate_gl()` loses its argument and reads
   it, and alloy's log line reads the const.

### lattice, to ore

4. **The GL library preload.** `ore::gl_surface::preload_library(path,
   bytes) -> Result<(), String>`: refresh the file only when its content
   differs, load it and keep it loaded for the process, and on macOS
   point SDL at the file by full path (`set_library_path`, by the file's
   name). Nothing on a target where the runner ships no GL library
   (documented in the function). `lattice/src/gl_libs.rs` keeps the
   folder choice, the name check of the untrusted trailer and the
   fail-soft loop with its log lines, without a `cfg`; lattice drops
   `libloading`.
5. **Nine JNI exports**, each one line into ore today, move beside their
   facility: the keyboard inset and the hardware keyboard (`window.rs`),
   the display density (`window/reported_scale.rs`), the video plane's
   loss and vsync (`video_plane.rs`), the dialog result
   (`dialog/android.rs`), the share result (`share.rs`), the touch
   (`touch.rs`) and the redraw request (`redraw.rs`). What they called
   becomes private where nothing else calls it
   (`dialog::android_result_raw` goes). A dependency's `#[no_mangle]`
   lands in the cdylib (the `android_entry!` doc says so, and lattice's
   exports rely on it today). Check: the `Java_` symbols and `SDL_main`
   of `libmain.so` (`llvm-nm -D --defined-only`) are the same list before
   and after.
6. **The owner-only file.** `ore::file_private::write(path, bytes) ->
   io::Result<()>`: on unix the file is created with mode 0600 and an
   existing file is set to 0600 before the write, so the content is
   never readable by another user; on Windows a plain write, the file
   taking its folder's access list (documented). `go/tunnel.rs` writes
   the p2p key through it. Today the key is written first and restricted
   after.
7. **The quit budget.** `ore::lifecycle::QUIT_BUDGET: Option<Duration>`:
   `Some(1000 ms)` on Android (`SDLActivity.onDestroy` joins the SDL
   thread that long), `None` where the platform sets no bound. lattice
   derives its deadline: the budget less a named margin for the process
   end (300 ms, so 700 ms as now), or its own 2 s without a budget.
8. **The link listener answers for Android itself.**
   `ore::link::listen` does nothing on Android (the activity is
   singleInstance), so lattice's gate is `not(feature = "go")` alone and
   the dead-code attribute on `runtime.rs`'s `send` goes.

### lattice, gathered

9. **`lattice/src/android.rs`**, behind one line in `lib.rs`
   (`#[cfg(target_os = "android")]` on a `#[doc(hidden)] pub mod
   android;`): `android_main` and `android_windowless` in both feature
   shapes, the argument parsing, `PACKED_PAYLOAD_ASSET`, the three
   windowless exports with their result constants, `open_schedule` and
   `wake_for_run`. `android_entry!` stays in `entry.rs` (a custom runtime
   carries the line on every target) with one `cfg` line around both of
   its exports, calling `$crate::android::`.
10. **`lattice/src/go/discover.rs`**: the mDNS discovery (`mdns-sd` is
    not built for Android: receiving multicast there needs a
    `WifiManager.MulticastLock`), its Android answer (the warning and the
    idle state) and `AVAILABLE`, which feeds `can_discover`.
    `connection.rs` and `control.rs` call it without a `cfg`.
    Rejected: moving discovery onto `forge::mdns`, which is
    [service-discovery](../plans/service-discovery.md)'s work.
11. **Named lines**: the `mod android` line and the quit path in
    `lib.rs` (`if cfg!(target_os = "android")`: the activity finishes by
    `SDL_main` returning, a desktop process exits), and the one line in
    `android_entry!`.

### The audit (`scripts/audit.ts`, untracked: edited in place, never staged)

- An exception can be a whole file: `lattice/src/android.rs` (the Android
  host entry) and `lattice/src/go/discover.rs` (a dependency's gate).
- A line that is only `#[cfg_attr(<predicate>, allow(dead_code))]` is not
  a platform cfg: it selects no code.
- The three named lines join the line exceptions.
- The remainder count goes: a site outside the list is a finding under
  `--all` too.
- The check proves it can fail: plant a `cfg(target_os)` in alloy, see
  the finding, remove it.

### Left out

`SOLIDRT_WINDOW_PATCH` (an environment read in `raster/buffer_age.rs`)
and the `std::process::exit` in the quit path are
[host-decides-exit-and-policy](../backlog/host-decides-exit-and-policy.md)'s.

## Built

The decisions as written, with these additions:

- The window's opening (`ore/src/window/open.rs`) held two more copies of
  the GL library names (its pin and its missing-library hint). It reads
  the one table in `ore/src/gl_surface/libraries.rs` now.
- `Window::recreate_gl()` reads `gl_surface::LOSS_TAKES_DISPLAY` itself;
  alloy names the const only in its log line.
- The entries are `lattice::android::main` and
  `lattice::android::windowless` (they were `lattice::android_main` and
  `lattice::android_windowless`); `android_entry!` is their one caller.
- The pause before a reconnect to a dev server is one named constant
  (`RECONNECT_PAUSE`), read by the direct connection and by discovery.
- `alloy/CLAUDE.md` and `ore/CLAUDE.md` said which platform conditionals
  alloy keeps and that OS code moves "when a feature touches it"; both
  state what holds now.

## Verified

- **The audit.** `bun scripts/audit.ts --all` reports no platform site
  outside ore and no remainder line; the change alone audits clean. Two
  planted sites were reported (a `cfg(target_os)` in alloy, a second
  Android gate in `lattice/src/lib.rs`), a planted lint-only attribute
  was not.
- **Linux.** ore 225 tests with the window feature (189 without), alloy
  1315, lattice 157, flux 143; `cargo check` of lattice in its four
  feature shapes; `sol test` 2309 passed, and the 4 that failed in the
  full run (two dev-server files, timing-bound, at a load of 50 to 70
  from other work on the machine) pass alone. A window on the desktop:
  the display does not advertise `EGL_ANDROID_get_frame_timestamps`
  (NVIDIA's EGL on Wayland), the client logs "frame GPU time from the
  timer query", the frame's GPU time reads from the timer query and
  partial presents count up.
- **Android.** Both shapes build (the dev client and the production
  runtime), and both `libmain.so` export the thirteen
  `Java_com_solidrt_app_*` natives and `SDL_main` (`llvm-nm -D
  --defined-only`). On the tablet (SM-T500), through the natives now in
  ore: a touch reaches the app, a cancelled file dialog and a dismissed
  share sheet answer it, a density change moves its display scale, the
  window shows after the held redraw; the frame timestamps arm ("queue
  to rendering complete"). No JNI link error in logcat.
- **The frame cost on the tablet.** A client of main without the change
  and one with it, two minutes each of a screen that presents every
  frame (cadence hold off): the same two modes in both, at the same
  medians (0.98 to 1.0 ms of GPU time and 6.8 to 6.9 ms of frame work in
  one, 6.3 ms and 18.2 to 18.4 ms in the other, the GPU's busy time 3
  percent in both), 7202 frames without the change and 7195 and 7198
  with it, 3, 9 and 3 presents missed. The two modes are the tablet's
  ([scroll-content-read](../notes/scroll-content-read.md) has them); the
  change adds no frame cost.
- **macOS** (the Mac mini, headless): ore 211 tests with the window
  feature, among them the preload's refusal of a file that is no
  library; alloy 1315; lattice compiles; ore and alloy compile for iOS.
- **Windows.** ore 201 tests with the window feature (the preload's
  refusal among them); alloy 1314 passed and one failed (a text atlas
  test, once in the full run; it passed three times alone, with and
  without the change); the client, flux and the production runtime
  build. lattice: 154 passed and `second_client_of_one_app_is_refused`
  failed, as it does on main
  ([windows-client-claim-names-no-pid](../backlog/windows-client-claim-names-no-pid.md)).
  A packed app (`sol pack` of `examples/hello-world`, one executable that
  carries ANGLE): at its first start the app's cache holds `libGLESv2.dll`
  and `libEGL.dll`, the process has both loaded from that folder, and the
  window opens on ANGLE over Direct3D 11. The display does not advertise
  `EGL_ANDROID_get_frame_timestamps` there either. `sol test`: the
  failures are main's. Every one is in the CLI's dev-server and
  asset-stage tests; run alone, twice, on main and with the change,
  `dev-reload-plan`, `dev-rebuild` and `dev-cache` fail the same three
  tests each and `dev-server-run-shutdown` passes
  ([windows-cli-stage-and-dev-server-tests-fail](../backlog/windows-cli-stage-and-dev-server-tests-fail.md)).

## Not verified

- **The keyboard inset on the tablet** reads 0 with the keyboard shown,
  as before the change
  ([android-keyboard-inset-zero](../backlog/android-keyboard-inset-zero.md)),
  so `nativeKeyboardInset` is seen exported and linked, not seen
  delivering a height.
- **The video plane's two natives** (`nativeVideoPlaneLost`,
  `nativeVideoPlaneVsync`): exported, not driven; no video ran (a line
  in okf/tiny.md asks for it at the next video run on a device).
- **A packed app's start with its GL libraries on macOS**: the Mac mini
  opens no window
  ([macos-renderer-read](../backlog/macos-renderer-read.md)). Windows
  has it (above).

## Texts

- CLAUDE.md, the ore entry: the GL library locations and preload, the
  owner-only file and the quit budget.
- okf/design/platform-layering.md: "Today" and "Migration" state what is
  true now; "Exceptions" lists lattice's two files and three lines.
- The crate docs of ore, alloy and lattice, okf/design/wasm.md and
  okf/design/frame-timing.md where they name a moved path.

## Done looks like

- Every platform cfg outside ore is in the exceptions list of
  okf/design/platform-layering.md with its reason, and the audit fails on
  one that is not.
- alloy holds no platform cfg.
- Built on Android and on a second desktop OS before the review.
