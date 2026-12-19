---
title: Review of the ore crate
description: An engine-architect review of ore, the OS layer, on 2026-12-10 - correctness, robustness, API design against its contract, layering, tests, documentation and style, then what a cross-platform app runtime still needs from it. Every claim cites a file and line; the test and clippy results are stated as run.
created: 2026-12-10
---

# Review of the ore crate

Reviewed at the working tree of 2026-12-10 (HEAD 9bf62d80, with the local
modifications present). Read in full: `ore/Cargo.toml`, `ore/CLAUDE.md`,
`ore/build.rs`, every file under `ore/src/`, `ore/examples/`, and the root
CLAUDE.md and okf/design/platform-layering.md the crate is measured against.
Verified by running `cargo test -p ore --features window` (147 passed, 0
failed, 0 ignored; doc-tests 0) and `cargo clippy -p ore --features window`
(exit 0, no warnings). Line numbers are those of the reviewed tree.

## Verdict

ore is close to engine quality on the platforms it was grown on (Linux
desktop and Android), and well above the usual bar in its documentation,
its handling of `unsafe` and its one-contract-per-facility shape: the
availability and permission models are consistent and observable, every
facility that a test must stand in for has a session with a record-only
mode, SDL never leaks out of the crate, and the pump, the lifecycle watch
and the main-thread bridge are built on verified SDL facts rather than
assumptions. It is not yet a shipping cross-platform runtime's OS layer:
iOS has a GL surface and a suspend hold but no wake, notification, dialog,
share, haptics or vsync arm; macOS and Windows have no notifications, no
share sheet, no haptics and no real permission request; stylus input is
mis-delivered as a mouse and a touch at once; IME composition, file drops,
locale changes and low-memory signals never reach the app. The defects
found are few and bounded (one input bug, a lifecycle-watch hazard, work
done inside SDL's watch callback, a by-design leak per audio open, a
`Send` handle without a lifetime); none is a data-loss or security hole.
The missing surface is the larger gap, and the design document already
names most of it.

## Strengths

- One contract per facility, the same on every platform, with the
  platform's shortfall said plainly in the module doc (`ore/src/share.rs:1-20`,
  `ore/src/notify.rs:52-70`, `ore/src/wake.rs:29-51`). The availability
  table (`ore/src/availability.rs:1-49`) and the permission table
  (`ore/src/permission.rs:1-93`) are three-state, process-wide, corrected by
  calls, and every change reaches the pump as an event
  (`ore/src/platform/translate_app.rs:26-34`). This is exactly the "explicit
  knob, observable of what the runtime did" rule of the root CLAUDE.md.
- Sessions with a record-only mode for every app-facing facility (link
  `ore/src/link.rs:221-308`, clipboard `ore/src/clipboard.rs:130-261`, dialog
  `ore/src/dialog/session.rs:58-195`, share, haptics, wake, notify), so a
  test host never reaches the OS and an agent reads back what the app asked.
- SDL stays inside: no `sdl3` reference exists in `alloy/src`, `forge/src`,
  `lattice/src`, `flux/src` or `runtime/src` (grep, this review). SDL's
  errors are read through the lossy `sdl_error()` (`ore/src/lib.rs:95-103`),
  never the panicking `sdl3::get_error`.
- The pump and the lifecycle watch rest on checked SDL facts: app events
  reach watchers only and are never queued (`ore/src/lifecycle.rs:16-29`),
  the watch dedupes iOS's double sends (`ore/src/lifecycle.rs:83-103`, tested
  `ore/src/tests/lifecycle.rs`), the suspend hold is taken at push time and
  ended exactly once by drop or expiry (`ore/src/lifecycle.rs:143-254`), and
  the main-thread bridge is `SDL_RunOnMainThread` with the refusal path
  reclaiming the box (`ore/src/main_thread.rs:37-50`).
- `unsafe` discipline: 214 `unsafe` sites against 194 `SAFETY:` lines, the
  difference being `unsafe impl Send` blocks whose justification sits in
  the comment above (`ore/src/gl_surface/surface.rs:38-44`,
  `ore/src/audio.rs:147-149`). Every C callback catches panics before they
  cross into SDL (`ore/src/platform.rs:390-401`, `ore/src/audio.rs:311-313`,
  `ore/src/permission.rs:792-805`). Ownership hand-offs to SDL (clipboard
  data `ore/src/clipboard/sdl.rs:111-144`, dialog userdata
  `ore/src/dialog/desktop.rs:19-69`, permission request
  `ore/src/permission.rs:776-785`) name who frees what on every path.
- Platform normalization at the boundary: logical points from SDL's mixed
  window units (`ore/src/platform/translate.rs:318-330`,
  `ore/src/window.rs:548-572`), the W3C key vocabulary
  (`ore/src/platform/keymap.rs`), the pointer-lock coordinate freeze
  (`ore/src/platform/translate.rs:332-372`), Android's own touch path with
  sample times (`ore/src/touch.rs`), the safe-area unit fix
  (`ore/src/window.rs:548-572`), the back triggers collapsed into one request
  (`ore/src/platform/translate.rs:46-61`).
- The hard-won device knowledge is written down where it bites: the camera
  init that can burn two cores forever (`ore/src/camera.rs:156-195`), the
  NVIDIA-Wayland destroy fault behind `discard_lost`
  (`ore/src/gl_surface/surface.rs:216-231`), the ANGLE library pin on
  Windows and macOS (`ore/src/window/open.rs:232-260`), the RGB565 window
  buffer (`ore/src/window/open.rs:295-302`), the Android chroma mend
  (`ore/src/camera.rs:556-579`).
- Style: no bare `.unwrap()` outside tests (grep), ASCII only (grep),
  tunables named with a comment on what they tune (`ore/src/platform/watch.rs:16-20`,
  `ore/src/portal.rs:41-45`, `ore/src/threads.rs:18-27`), sentence-case
  messages.
- Tests: 147 unit tests over the pure parts (schedule arithmetic and file
  format `ore/src/tests/wake.rs`, the store and the alarm flow
  `ore/src/tests/notify.rs`, the dedupe and the hold `ore/src/tests/lifecycle.rs`,
  the unit conversions `ore/src/tests/window.rs`, the availability
  correction `ore/src/tests/availability.rs`), plus one real timer test and
  one real dummy-driver audio test. All pass; clippy is clean.

## Defects

Severity: high (wrong behaviour an app user meets), medium (a hazard
that bites under a plausible sequence, or a resource that grows), low (a
contract or doc gap, or a corner case).

1. Stylus input arrives twice and never as a pen. Medium (high for a
   drawing or note app). `Platform::init` turns off SDL's touch-to-mouse
   and mouse-to-touch synthesis (`ore/src/platform.rs:115-121`) but not
   `SDL_PEN_MOUSE_EVENTS` and `SDL_PEN_TOUCH_EVENTS`, both on by default
   in the pinned SDL (SDL_mouse.c:188 `SDL_GetStringBoolean(hint, true)`;
   SDL_hints.h documents pen-to-touch as default "1"). The translation has
   no pen arm (`ore/src/platform/translate.rs:66-289`), so a pen contact
   on Windows, Linux or Android arrives as a `PointerDown` of type `Mouse`
   with `pointer_id` 0xFFFFFFFE (`SDL_PEN_MOUSEID`, translate.rs:153-164)
   and again as a `PointerDown` of type `Touch` with the pen's touch id,
   and `PointerType::Pen` (`ore/src/input.rs:11-15`) is never produced.
   Scenario: a stylus tap on a button fires two pointer sequences, a drag
   draws two strokes, and a hover-capable pen moves the "mouse".
2. The lifecycle watch's dedupe is process-wide and shared across
   registrations. Medium as an API hazard, latent today. `on_lifecycle`
   installs one SDL watch per call and never removes it
   (`ore/src/platform.rs:216-229`), while the dedupe state is one static
   (`ore/src/platform.rs:340`, read at 366). Two registrations on one
   platform fire for the same push; the first consumes the transition, the
   second sees "repeated" and drops it (`ore/src/lifecycle.rs:83-97`). Today
   there is one caller (`alloy/src/app.rs:310`), and a new `Platform` resets
   the state (`ore/src/platform.rs:141`) after SDL's `SDL_StopEventLoop`
   cleared the watch list, so the hazard needs a second registration within
   one platform's life. The leaked `Box` per registration is never
   reclaimed even after SDL dropped the watch (platform.rs:217-218): a small
   leak per `Platform` of a process (the Android GUI-after-windowless case).
   The comment at `ore/src/platform.rs:203` names "the audio resume check"
   as a hook the watch runs; no such hook exists (platform.rs:390-398 run
   haptics, permission and notify).
3. Permission re-probing runs inside SDL's event watch. Medium.
   `permission::on_lifecycle` (`ore/src/permission.rs:263-273`) runs on
   DID_ENTER_FOREGROUND, which on Android is pushed from `Android_OnResume`
   on SDL's main thread inside the watch (`ore/src/platform.rs:393`). It
   probes all five permissions synchronously (`checkSelfPermission`, a
   SharedPreferences read and the activity's rationale per permission,
   `ore/src/permission.rs:573-616`) and then runs `answer_deferred`
   (`ore/src/permission.rs:749-754`), which calls the embedder's answer
   closures, so app-level work (a flux responder) runs under SDL's watch
   lock, contrary to `on_lifecycle`'s own "f must be quick and must not
   call back into the pump" (`ore/src/platform.rs:204`). Scenario: a slow
   content provider or a responder that reaches the pump stalls SDL's
   resume path; every resume pays about ten JNI round trips before the
   first frame.
4. Each playback device open leaks its render closure. Medium (growth),
   by design. `Playback::open` leaks an `Arc<Inner>` holding the boxed
   render callback "for the process" (`ore/src/audio.rs:193-195`, 209-210),
   and `Drop` only destroys the stream (`ore/src/audio.rs:244-254`). SDL's
   `SDL_DestroyAudioStream` waits for a callback in progress and fires none
   after (the comment at audio.rs:249-250 relies on it), so the Arc could
   be reclaimed after the destroy. forge opens the device per engine and
   closes it at engine end (`forge/src/audio/mixer/mod.rs:286`, 290-294), so
   every reload leaks one `Inner` plus whatever the mixer's render closure
   captured. Scenario: a dev session with hundreds of reloads grows
   monotonically; a runtime that restarts its engine on a wake does too.
5. `GlSurface` is `Send` over raw pointers with no lifetime tie. Medium.
   The surface holds `*mut SDL_Window` and `SDL_GLContext`
   (`ore/src/gl_surface/surface.rs:27-36`) and the `Send` impl rests on
   "the Window outlives every use" (surface.rs:38-44). `recreate_gl`
   destroys the old window (`ore/src/window.rs:484-494`, from
   `let old = self.window.take()` to `drop(old)`) and hands out a new
   surface; a stale surface still held on the raster thread then points at
   a freed window. Soundness depends on alloy's protocol, which ore cannot
   check. A failed `recreate_gl` leaves `window: None` for good, and every
   later call panics through `expect(WINDOW_HELD)` (`ore/src/window.rs:137`,
   199-205). Scenario: a context loss during which window creation fails
   (a driver mid-update) turns the next `set_title` into a panic on the
   main thread instead of an error the host can show.
6. `wait_ms` wraps for a long timeout. Low. `timeout.as_millis() as u32`
   (`ore/src/platform.rs:334-336`) truncates above u32::MAX ms; a caller that
   passes `Duration::MAX` as "wait until something happens" gets a
   near-zero wait and a spinning loop. The hosts pass bounded values today.
7. The single-instance socket silently gives up on a deep app dir. Low.
   `listen` binds `dir/link.sock` (`ore/src/link/instance.rs:116-144`); a
   Unix socket path above the 108-byte `sun_path` limit fails the bind,
   which is logged at warn and the app runs multi-instance with a second
   window per link. The stale-endpoint check connects synchronously on the
   caller's thread (instance.rs:121).
8. The locale contract promises a change event that does not exist. Low.
   `ore/src/locale.rs:7-8` says "a change event comes with the event pump";
   nothing translates `SDL_EVENT_LOCALE_CHANGED` (no match in `ore/src`), so
   an app that reads `navigator.languages` once never learns of a change.
9. A notification post runs under the process store lock. Low. `due`
   holds `state()` while it calls `arm::post` (`ore/src/notify.rs:472-491`);
   on Android that is a JNI round trip under the global `STATE` mutex, so
   `set`, `clear` and `list` from the JS thread block for its duration, and
   an arm that ever called back into the store would deadlock.
10. The desktop wake timer does not notice a suspend or a clock jump.
    Low to medium for alarm-like apps. The timer computes one monotonic
    timeout from the wall clock (`ore/src/wake/desktop.rs:62-72`); a laptop
    that sleeps past a due `at` fires it only when the monotonic timeout
    expires after resume, and nothing re-evaluates at resume because ore
    has no desktop sleep or resume signal (see Missing).
11. Poison policy is inconsistent, and the strict variant sits on JNI
    entry points. Low. Most modules recover a poisoned lock with
    `unwrap_or_else(PoisonError::into_inner)`; `touch.rs:47`, 66, 72, 80,
    `redraw.rs:21`, 28-29, 35, `camera.rs:102`, 117, 149, `audio.rs:211`,
    234, 248 and `display_link.rs:100-106`, 128 use `.expect(...)`. `touch::push`
    and `redraw::request` are called from the Android UI thread's native
    methods; a panic there after any poisoning aborts the app.
12. A runtime knob read from the environment. Low, a rule violation.
    `SOLIDRT_RESIZE_VIA_LIMITS` (`ore/src/window.rs:139-153`) changes
    `set_size`'s behaviour from the process environment, invisible to the
    embedder; the observable (`SizeRequest::Forced`) exists, the knob does
    not, where the root CLAUDE.md asks for both beside the default.

Not defects, but noted: `translate.rs` reads the keyboard modifier state
at translation time for pointer events (`mod_state()`, translate.rs:150,
162, 174, 188), not the state at the event's time, so a modifier released
between the event and the drain is lost; `event_instant` on Windows always
answers the receipt (`ore/src/time.rs:14-18`), which is a stated decision;
the SDL version named in comments is 3.4.18 (`ore/src/clipboard/sdl.rs:112`,
okf/design/platform-layering.md:131) while Cargo.lock builds sdl3-src
3.4.22.

## Layering and style

- Layering, inward: ore depends on SDL, the OS crates, log, tokio, serde,
  zbus and nothing of ours (`ore/Cargo.toml`), as the contract says. It
  names no scripting-engine type (grep for `rquickjs`, `flux`: none).
- Layering, outward: no crate outside ore names `sdl3` (grep over
  `alloy/src`, `forge/src`, `lattice/src`, `flux/src`, `runtime/src`). The
  remaining `cfg(target_os)` outside ore, which the design document calls
  a grep-able smell, is 100 occurrences (non-test): `lattice/src/lib.rs`
  18, `flux/src/alloy_plugins/video.rs` 15, `forge/src/video/texture.rs` 13,
  `alloy/src/egl_headless.rs` 8, `alloy/src/frame_timestamps.rs` 7,
  `forge/src/video/encode.rs` 6, `lattice/src/go/connection.rs` 6,
  `lattice/src/entry.rs` 5, `forge/src/video/mod.rs` 6, `lattice/src/gl_libs.rs`
  2, `lattice/src/storage.rs` 1, `forge/src/p2p/endpoint.rs` 1. The design
  document accepts these as migration remainder (the AMediaCodec side, the
  headless EGL context, the Android entry); they are the measure of how
  far the boundary still has to move.
- Who reaches ore: lattice for host concerns (the platform, the lease,
  wakes and notifications' store and fires, the Android JNI exports: 48
  `c_void` sites in lattice), as the design allows; forge for the audio
  device, content providers, the pref dir and the encoder fact; alloy for
  the window, GL surface, camera, threads and input vocabulary; flux
  `ore_plugins/` for availability, dialog, haptics, link, notify,
  permission, wake, and `standards_plugins/` for clipboard, share and
  locale (allowed by `ore/CLAUDE.md`). No crate reaches around ore to SDL.
- Facts and policy: ore reports facts (availability, permission,
  `SizeRequest`, `Record::armed_exact`) and leaves the choice to lattice,
  with one exception, the env-var policy in defect 12, and one grey zone:
  `Platform::init` hardcodes hints that are policy (touch-mouse
  separation, cursor DPI scaling, the headless dummy audio driver,
  `ore/src/platform.rs:115-137`), reasonable defaults with no knob.
- Style rules: no bare `.unwrap()` outside `src/tests/` (grep); 24
  `.expect(...)` with messages, all on lock poisoning or invariants; ASCII
  only (grep over `ore/`); tunables named with a comment, with a few
  inline literals left: `32767.0` (`ore/src/gamepad.rs:165`), `1000` in
  `wait_ms` (`ore/src/platform.rs:335`), `1_000_000_000` in `touch.rs:95`
  while `display_vsync.rs:69` names the same value `NANOS_PER_SECOND`.
  Messages are sentence-case. `let` is not a rule in Rust here.
- Documentation: every module opens with a contract paragraph that states
  the platform behaviour and its gaps; `ore/CLAUDE.md` is a good index.
  There is no README, which is fine given CLAUDE.md, but the public API
  has no rendered overview of "which facility is at which state on which
  platform" (the table in this review's Missing section is reconstructed
  by hand from a dozen module docs).
- Tests: 147, all over pure logic; nothing exercises `translate.rs` (key
  mapping, the back chord, the wheel sign, the pointer freeze, the mouse
  scale), `gamepad.rs` (slots, mute, back edge), `threads.rs`, or the
  pump itself; the bridge is short-circuited under `cfg(test)`
  (`ore/src/main_thread.rs:29-34`), so queued delivery is never tested.
  The Android and iOS arms are untested by construction. The lack of a
  fake-window seam is what keeps translation untested.

## Missing

Ordered by what a cross-platform runtime shipping real apps needs first.

1. iOS as a platform. Present: the app entry (`ore/src/app_entry.rs`), the
   Metal-backed GL surface (`ore/src/gl_surface/metal_surface.rs`), the
   suspend hold (`ore/src/lifecycle/ios.rs`), the permission probe. Absent
   or `Unavailable`: wakes (`ore/src/wake.rs:43-48`, 680-687),
   notifications (`notify.rs:62-66`), dialogs
   (`ore/src/dialog.rs:209-212`), share, haptics, a vsync source
   (`ore/src/display_vsync.rs:6-7`), a clipboard image, a permission
   request. Deep links, badge, media session and push wait on it too.
2. A real permission request off Android. `request` answers the standing
   state at once on every other platform (`ore/src/permission.rs:317-332`):
   no `AVCaptureDevice.requestAccess`, no `UNUserNotificationCenter`
   authorization, no Windows capability prompt. An app cannot ask ahead
   of use, and `notify` reads `Denied` for good on macOS, iOS and Windows
   (`permission.rs:60-73`).
3. Notifications on macOS and Windows (`notify.rs:67-70`), the share
   sheet off Android (`share.rs:1-11`), haptics off Android
   (`haptics.rs:8-18`), gamepad rumble (no `Rumble` in `ore/src`;
   okf/backlog/gamepad-haptics.md). The facilities exist as contracts
   with record-only sessions; the arms are missing.
4. Pen and stylus: defect 1, plus pressure, tilt and hover in the event
   vocabulary (`ore/src/event.rs:74-115` has none).
5. Text input completeness: `SDL_EVENT_TEXT_EDITING` (composition preview
   for CJK and dead keys) and `SDL_EVENT_KEYMAP_CHANGED` are not translated;
   `TextInput` alone reaches the app (`ore/src/platform/translate.rs:240`).
6. File drag and drop: a dropped path is discarded on purpose
   (`ore/src/platform/translate_app.rs:11-24`, translate.rs:280-284); no
   `DropBegin`/`DropPosition`/`DropText`, no drop coordinates.
7. Desktop system signals: no sleep/resume, no `LOW_MEMORY` delivery (named
   in `lifecycle.rs:17` but not a `Lifecycle` variant), no locale change
   (defect 8), no `CLIPBOARD_UPDATE` (an app cannot show "paste" state), no
   display connect/disconnect, no DPI-change event separate from `Resize`.
8. Window and display control: no display enumeration or placement, no
   always-on-top, borderless or tool window (okf/backlog/desktop-widget-window.md),
   no window position API beyond centered, no min/max size knob except
   the forced-size workaround, no exclusive-fullscreen choice, no desktop
   vsync source (`display_vsync.rs` is Android only; the macOS pacer lives
   inside the swap).
9. Screen wake lock (`SDL_DisableScreenSaver`, none in `ore/src`), native
   message box or alert (`SDL_ShowMessageBox`), system tray and menu bar
   (`SDL_Tray`), an app menu on macOS.
10. The design document's test set, all absent: location
    (okf/backlog/location-module.md), sensors (SDL has them; none wrapped),
    secure storage (Keychain, Keystore, DPAPI, libsecret), biometrics,
    push, background sync, media session and background audio, badge
    count, app shortcuts, printing, in-app purchase, review prompt.
11. Clipboard: text only on Android (`clipboard.rs:5-6`), no image on
    iOS, the Windows bitmap left to the layer above (backlog), no
    clipboard-change event, no rich text or file list.
12. Audio and camera device choice: playback opens the default device only
    (`ore/src/audio.rs:182-187`); no output device list or selection, no
    device-change event beyond availability; camera has no torch, zoom or
    focus; hotplug is absent on macOS and Windows (`ore/src/event.rs:170-178`).
13. Explicit knobs and observables the API rule asks for: the power poll
    (10 s) and refresh safety net (1 s) cadences (`ore/src/platform/watch.rs:16-20`),
    the wheel step (`translate.rs:17`), the portal and notify deadlines
    (`portal.rs:45`, `notify/linux.rs:46`), the thread tiers
    (`threads.rs:22-27`) have no embedder-facing knob, and `threads::raise`
    returns nothing, so a host cannot observe what the OS granted (it is a
    debug log line, `threads.rs:57-72`). The resize workaround is an env var
    (defect 12).
14. Desktop windowless wakes exist only while the process runs
    (`wake.rs:40-42`); no launchd, systemd timer or Task Scheduler arm, so
    "wake me at 9" on a desktop means "if I am running".
15. A rendered availability matrix: facility by platform by state, kept
    beside the code, so an app developer does not reconstruct it from
    module docs.

## Recommendations

1. Fix pen input now (defect 1): set `SDL_PEN_MOUSE_EVENTS` and
   `SDL_PEN_TOUCH_EVENTS` to "0" in `Platform::init` and translate SDL's
   pen events to `PointerType::Pen` (down, motion, up, with pressure and
   tilt in the event); until then, at least map `which == SDL_PEN_MOUSEID`
   to `Pen`.
2. Give translation a seam and tests: make `translate` take a small
   `WindowFacts` (scale, size in pixels, window size, safe area, locked)
   instead of `&Window`, then unit-test the key mapping, the back chord,
   the wheel sign, the mouse scale and the pointer freeze. This is the
   largest untested surface and the one every app touches.
3. Take work out of the lifecycle watch (defect 3): at DID_ENTER_FOREGROUND
   only mark "permissions stale" and wake the pump; probe and answer the
   deferred requests from the pump's watch poll (or a worker), not inside
   SDL's callback.
4. Make `on_lifecycle` one-shot per platform or per-registration deduped
   (defect 2): return a guard, or store the dedupe state in the leaked box;
   reclaim the box at `Platform` drop; fix the stale "audio resume check"
   comment.
5. Reclaim the audio `Inner` in `Playback::drop` after `SDL_DestroyAudioStream`
   (defect 4), or hand the device a `Weak` and keep only the stream alive.
6. Tie `GlSurface` to its context (defect 5): a generation counter checked
   by `make_current`/`swap`, or an `Arc` the Window holds too; make a
   failed `recreate_gl` return a typed error that keeps the old window
   rather than leave `window: None`.
7. One poison policy (defect 11): `unwrap_or_else(PoisonError::into_inner)`
   everywhere, first on the JNI-native entries `touch::push` and
   `redraw::request`.
8. Move `SOLIDRT_RESIZE_VIA_LIMITS` into `WindowConfig` (defect 12) and
   make the hints of `Platform::init` fields of `PlatformConfig` with the
   current values as defaults; expose the cadences and deadlines the same
   way or state them as internal ceilings in the module doc.
9. Translate the cheap missing events (`LOCALE_CHANGED`, `LOW_MEMORY` as a
   `Lifecycle` variant, `KEYMAP_CHANGED`, `TEXT_EDITING`, `CLIPBOARD_UPDATE`,
   real `DropFile`) and fix the locale doc; add `wait_ms` saturation.
10. Desktop permission request arms (`AVCaptureDevice.requestAccess`,
    `UNUserNotificationCenter.requestAuthorization`), then the macOS and
    Windows notification arms, then share and haptics parity; each is a
    contract already written, only the arm is missing.
11. Plan iOS as one item: wakes on `BGTaskScheduler`, notifications on
    `UNUserNotificationCenter`, a `CADisplayLink` vsync source, dialogs on
    `UIDocumentPickerViewController`, share on `UIActivityViewController`,
    haptics on `UIFeedbackGenerator`; the design document's "Open" section
    already sketches the wake path.
12. Finish or ring-fence the `cfg(target_os)` remainder outside ore (100
    sites): move the AMediaCodec and headless-EGL halves when video and GPU
    work next touches them, and list the ones that stay (the Android entry
    in lattice) as allowed exceptions in okf/design/platform-layering.md.
13. Bring the SDL version in comments and the design document to the pinned
    3.4.22, and publish the availability matrix (Missing 15) as a note.
