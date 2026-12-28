---
title: Platform layering
description: Where OS integration lives - our own OS layer (`ore`) that wraps SDL where SDL reaches and our native code where it stops (SDL is the OS abstraction, decided 2026-11-04), with alloy reduced to the window's scene, rendering and frame timing (facts-based; policy stays lattice's) and forge to portable capabilities; the main loop's split along the existing SDL pump, the facts that constrain it (SDL's thread rules, its activity-bound Android helpers, the headless link cost), the test set of platform features an app platform needs (push, scheduled wakes, background sync, secure storage, printing and more), the alternatives rejected, and the landing zone that makes new work land right before any existing code moves. Read before placing any platform or OS feature.
created: 2026-11-04
---

# Platform layering

Every OS feature reopened the same question: alloy or forge? The rule
asked two things - "could the headless `flux` CLI do it" (forge) and "does
it go through SDL" (alloy) - and they disagree whenever SDL wraps something
that needs no window. Each time we either put the feature in the wrong
crate or rewrote tested code: forge's own WAV decoder exists because
`SDL_LoadWAV` "would put a decoder in alloy" (okf/done/audio-unification.md),
and opening a link stalled on the same fork (now okf/done/ore-landing-zone.md).

The cause: both crates were defined by SDL. alloy was "what needs SDL",
forge "what does not". Talking to the OS on the app's behalf had no home,
so each feature landed by its implementation, and swapping the
implementation would move it across crates. Meanwhile a growing set of
platform work (push, scheduled wakes, background sync, secure storage, printing)
was postponed, and every item of it would have hit the same question.

## Decision

SDL is the OS abstraction library (2026-11-04), not the window library
that happens to have extras. We wrap it in our own OS layer: one crate
that is the platform boundary. It uses SDL where SDL reaches and our own
native code (JNI, Win32, Objective-C, D-Bus) where SDL stops, behind one
uniform contract per facility. SDL is an implementation detail of that
crate; no other crate names it.

## The layers

- **OS layer** (crate `ore`: the raw material everything else is refined
  from): every OS facility, one
  contract each. The window and its events, input devices, the GL surface,
  the display's vsync source, the video plane and the video codecs, the
  audio device, the camera, sensors, gamepads, clipboard, dialogs,
  opening a link, locale, power, user
  folders, notifications, scheduled wakes, secure storage, content providers, the
  main-thread bridge, the Android entry points and JNI glue. The window
  part sits behind a `window` feature, so headless `flux` leaves it out.
  Depends on SDL, libc, ndk, jni, windows-sys, objc2; on nothing of ours.
- **alloy**: the window's scene and its rendering. The renderer and raster
  thread, the rendertree (layout, hit testing, pointer routing, damage,
  compositing), the spatial core, and frame timing (`FrameRelease`,
  cadence, refresh counting, liveness), facts-based: it carries out what
  lattice chooses. Uses the OS layer's window, GL
  surface and vsync source; names no SDL type.
- **forge**: portable capabilities. Codecs, sqlite, http, p2p, compression,
  crypto, image, svg, wasm, the audio mixer. Calls the OS layer where a
  capability touches the OS (a `content://` document, the platform's video
  decoder and encoder behind `ore::video_codec`).
- **lattice**: the hosts (GUI, test, render, windowless) and their
  policy.
- **flux**: JS marshalling, one plugin layer per crate it marshals.

```
                     runtime
                        |
                     lattice ----------------+
                    /   |   \                |
                   /    |    \               |
                  |   flux    |              |
                  |  /  :  \  |              |
                  | /   :   \ |              |
                 alloy  :   forge            |
                    \   :   /                |
                     \  :  /                 |
                       ore  <----------------+
                        |
             SDL, libc, ndk, jni, windows-sys, objc2

  edge = "is used by", read upward
  ----  lattice reaches ore directly (hosts, windowless entry)
  :     flux -> ore: ore_plugins (openLink, locale, ...)
        flux -> alloy only with the gui feature
```

- ore: SDL and the OS libraries only. Its `window` feature is enabled
  through alloy.
- alloy: ore with the window part.
- forge: ore without the window part (content providers, the video
  codecs and the video plane, process facts).
- flux: forge and ore; alloy only with `gui`. Plugin layers
  `forge_plugins/`, `alloy_plugins/` and `ore_plugins/`.
- lattice: all four directly. runtime: lattice.

lattice reaches ore for host concerns only, never for features:
- the windowless host: ore's pump without the window (lifecycle, the
  main-thread bridge) and, on Android, the windowless entry that loads the
  native side and publishes ndk-context; no alloy runs there;
- init order: the host owns the main thread and makes the first
  `SDL_Init` on it, before alloy or forge start anything;
- app identity: the single-instance hand-off (`ore::link`'s `hand_off`
  and `listen`), called with the app's id, and the app's own scheme handed
  to the engine as a plain value (`OwnScheme`), which the app-facing
  registration (`registerProtocolHandler` in `flux:link`) reads;
- storage roots: the per-app user folders (`storage.rs` and `gl_libs.rs`
  call `ore::folders::pref_dir`).

App-facing facilities (opening a link, locale, notifications, ...) never
pass through lattice: they reach JS through `ore_plugins/` in flux. Routing
host concerns through alloy would send window-free work through the window
crate; routing them through flux would make the marshalling layer a
pass-through for work it has no part in.

Headless `flux` links ore without `window`: the SDL cost measured below.
ore never depends on forge, though the audio device is ore's and the
mixer forge's: forge's mixer opens the device with its own render
callback, and they meet on rendered frames.

Placement, in order:

1. Is it converting values between JavaScript and Rust? flux, and
   nothing else goes there: the logic a plugin reaches lives in one of
   the crates below.
2. Does it reach the OS or SDL - anything per platform, any
   `cfg(target_os)`? OS layer.
3. Is it the scene, rendering, or frame timing? alloy: the facts and
   their execution, never the policy choice.
4. Is it the same code on every platform? forge.
5. Is it how an app is hosted, or a policy choice over alloy's facts?
   lattice.

That makes rule 2 of the platform-layering memory enforceable: platform
differences are normalized at the platform boundary, and a
`cfg(target_os)` outside the OS layer is a smell anyone can grep for. GL
driver quirks stay with the renderer: they are keyed on the driver, not
the OS.

## Facts

### SDL thread rules (SDL 3.4.18 headers)

| Area | Functions | Thread rule |
|---|---|---|
| filesystem (pref path, user folders, glob) | 11 | any thread |
| cpuinfo | 19 | any thread |
| audio | 58 | any thread (one call: the stream's own thread) |
| camera | 15 | any thread |
| log, hints, time, asyncio | 46 | any thread |
| process | 9 | 5 any thread, 4 not thread safe |
| locale (`SDL_GetPreferredLocales`) | 1 | not thread safe |
| power (`SDL_GetPowerInfo`) | 1 | not thread safe |
| misc (`SDL_OpenURL`) | 1 | main thread only |
| clipboard, dialog, messagebox, tray | 40 | main thread only |

"Not thread safe" means one caller at a time, not a thread affinity: a
lock in the OS layer covers it. Main thread only is real affinity.
`SDL_RunOnMainThread(callback, userdata, wait)` (SDL 3.2+) runs a callback
on the main thread during event processing, or at once when already on it.

Where JS runs:
- GUI host: JS on `sol-ui`; the main thread pumps SDL events (alloy's
  three-thread model).
- Headless `flux`: `#[tokio::main(flavor = "current_thread")]`, so JS runs
  on the main thread and a main-thread call runs directly.

### SDL on Android is activity-bound

SDL's Android OS helpers go through the activity singleton:
`SDLActivity.openURL` calls `mSingleton.startActivity`, and the library
loading and JNI setup run from `SDLActivity.onCreate`. A process the OS
starts for a receiver, a service or a worker (push, scheduled wakes, background
sync) has no activity, so these helpers are not available there. Our own
JNI through ndk-context with the application context is. The hosts publish
the application context in ndk-context (never the activity): the GUI host
from SDL's activity (`ore::android::init_context`), the windowless entry
from the receiver (`ore::android::publish_raw`). ore reaches Java through
`with_context` (any `Context`: content providers, haptics, the permission
bits, the battery, the pref path) or `with_activity`, which answers
`NoActivity` in a windowless process, and each facility maps that to its
own `Unavailable`.

A probe on 2026-12-07 (okf/done/windowless-run-mode.md) confirmed this.
SDL's library loads with no activity. After a static `SDL.setupJNI()`,
`SDL_Init`, the events, audio, sensor and camera subsystems, the pump and
`SDL_RunOnMainThread` all work there. Every SDL JNI call before
`setupJNI` aborts the process. After it, the helpers that ask for the
context fail or abort (power, gamepad init). SDL's event queue and
main-thread callbacks are process-wide, so one process holds one pump.

### The headless link cost

Measured with a throwaway crate linking `sdl3 =0.19.0`
(`build-from-source-static`), release, stripped, Linux x86_64:

| Binary | Size |
|---|---|
| baseline (no SDL) | 0.34 MB |
| pref path, power, locale, user folder, `SDL_OpenURL`, no `SDL_Init` | 4.35 MB |
| `SDL_Init` of events, audio, camera, sensor, plus locale | 4.34 MB |

- About 4 MB, whatever is called: the static archive pulls in most of
  SDL either way. Against the 59.6 MB release `flux` binary, about 7%.
- Building SDL from source took about 2 minutes on this machine (16
  cores, balanced power profile, 8 jobs; a rough figure). The `flux`
  target builds it once per target directory and feature set, as the
  client already does.
- On CI the first run with ore linked into headless `flux` added about a
  minute to the `test-flux` jobs (Linux 137 to 180 s, Linux arm64 109 to
  165 s, macOS 117 to 193 s, Windows 273 to 282 s; 2026-11-04, warm
  caches for everything but SDL).
- `SDL_Init` of events, audio, camera and sensor succeeds with no display
  (`DISPLAY` and `WAYLAND_DISPLAY` unset): the window-free subsystems
  work headless.

## The main loop

The split landed 2026-11-12 (okf/done/ore-pump-and-window.md); the
table's "Before" column records the state before it. The interactive loop
(`App::run` in `alloy/src/app.rs`) is one function with five jobs:

| Job | Before | Layer |
|---|---|---|
| Wait and drain: `wait_event_timeout_ms`, `poll_iter`, `translate_event`, the Android touch side channel, the background event watch, the `PlatformWatch` polls (keyboard, power, refresh rate), gamepads | raw SDL in the loop | OS |
| Wake: `FrameReady` pushed by the raster and vsync threads | SDL custom event | OS (mechanism) |
| Frame signals: `FrameRelease`, vsync arming, refresh counting, cadence, idle tick, `FrameRendered`, liveness, redraw | alloy | alloy |
| Raster results: presents, context loss (`recover_gl` rebuilds the window and GL) | mixed | alloy, calling the OS layer for the rebuild |
| Commands: window operations (title, icon, fullscreen, cursor, pointer lock, text input, minimize), dialog | SDL calls in the loop | OS; the pacing commands stay alloy |

The split stays on the existing SDL pump. The OS layer is the pump, as a
plain function; alloy keeps its loop and carries out the pacing lattice
chooses. No
inverted callback framework:

```rust
impl Platform {
  // The pump: a block (SDL's wait or ore's own, below) plus the drain,
  // translated and timestamped; runs queued main-thread callbacks as SDL
  // does. Behind the `window` feature: translation reads the window's
  // scale, size and safe area, per event.
  fn wait(&mut self, timeout: Duration, window: &Window) -> Vec<(PlatformEvent, Instant)>;
  // Any thread: wake the wait (the raster and vsync threads).
  fn waker(&self) -> Waker;
  // Synchronous lifecycle (the Android background watch), on the pushing
  // thread. WillBackground carries the suspend hold, taken by the OS layer.
  fn on_lifecycle(&self, f: impl Fn(Lifecycle) + Send + Sync + 'static);
  // The `window` feature. The window is its own value: a windowless host
  // builds a Platform and never opens one.
  fn open_window(&self, config: WindowConfig<'_>) -> Result<Window, String>;
}
// The Choreographer is the feature-free module `ore::display_vsync`: a
// `Source` opened on the thread that waits on it.

impl Window {
  // title, icon, cursor, lock, text input, ...
  fn create_gl_surface(&mut self) -> Result<GlSurface, String>; // Send, for the raster thread
  // After a context loss. Whether the window must go too is a driver
  // fact, so the renderer says it.
  fn recreate_gl(&mut self, recreate_window: bool) -> Result<GlSurface, String>;
}
```

alloy's loop is the old loop with `platform.wait(remaining, &window)` in
place of `event_pump.wait_event_timeout_ms(ms)` and the `poll_iter` drain,
and `window.set_title(..)` in place of the SDL calls. The send-then-wake
ordering stays: a thread sends on its own channel first and wakes the
pump second.

Which block a wait uses is ore's choice, per target and video driver.
SDL's wait blocks only through a video driver that has a wait of its own
(`WaitEventTimeout` and `SendWakeupEvent`), with a window alive, or on
Android, whose pump blocks on a semaphore; everywhere else it pumps every
millisecond (okf/upstream/sdl-uikit-no-event-wait.md). Where SDL has no
real wait, ore blocks the pump itself:

| Wait | Target | Block |
|---|---|---|
| either | Android | SDL's wait |
| either | iOS | ore's: the main run loop |
| either, while a window is alive on a driver in `DRIVERS_WITH_WAIT` (cocoa, wayland, x11, windows) | the others | SDL's wait |
| either, with no window, or a window on any other driver | the others | ore's: a parked thread |

`open_window` decides it from the driver's name and logs the block in
force. The window holds that choice (`idle::SdlWaitGuard`), so ore's
block is back once the window is gone. A `Waker` raises the `wake` level and unblocks ore's block, and
while SDL's wait is in use it also pushes its wake event onto SDL's
queue; on Android it only pushes that event. Two levels: `wake` ("return
to the caller"), cleared once per wait after the block and before any
drain, and `pump` ("SDL has work"), raised by a call through the
main-thread bridge and by an event watch for every event SDL pushes from
another thread. A raised `pump` level has the wait pump SDL again at once
and through a short settle after, since SDL calls its watchers before it
queues the event. Levels, not edges, so no wake is lost to a race with the block or
to SDL's own run of the iOS run loop: `ore/src/platform/idle.rs`.

ore reads the pads, not SDL's pump: `SDL_AUTO_UPDATE_JOYSTICKS` is off
(with it on, SDL caps every wait at 1 ms while a pad is open, its own
block included), and `wait` runs SDL's joystick update once per call,
after the block and before the drain, and lasts at most one refresh period
of the window's display while a physical pad is open. A pad driver that
SDL polls is read at that rate, so pad input does not end the block there.
A button press is latched until the next snapshot (`ore/src/gamepad.rs`),
and alloy sends the pad snapshot ahead of the frame signals of the same
loop turn.

- Into the OS layer went all platform normalization: `translate_event`
  (`event.rs`), the pointer-lock coordinate freeze (SDL does not freeze
  x/y in relative mode), the touch side channel (`touch.rs`),
  `PlatformWatch`, gamepads, cursors, the Choreographer source (`vsync.rs`'s
  backend), window and GL setup (`setup_video`, `recover_gl`'s SDL half)
  and, inside the GL surface, the CVDisplayLink swap pacer
  (`display_link.rs`: the macOS swap waits on it; it is not a vsync
  source).
- Stayed in alloy: `FrameRelease`, cadence, refresh counting, the idle
  tick, liveness, redraw, the input mute and the resampler, the stepped
  loop.
- Gone from alloy: every `sdl3::` type, and the `cfg(target_os =
  "android")` lines in the loop. The audio device hooks on background and
  foreground became the OS layer's own business, since the audio device
  lives there.

This is rule 5 of the platform-layering memory: alloy is facts-based,
policy is lattice's. The vsync source and `FrameRelease` are alloy's; the
pacing mode and the cadence-hold policy `FrameRelease` carries out are
lattice's choice.

The main-thread bridge comes with the pump, in the GUI host and in
headless `flux` alike (`ore::main_thread`, confirmed 2026-11-04 in the SDL
3.4.18 source and with a probe on Wayland, X11 and offscreen):

- Queuing a callback from another thread wakes a blocked wait: SDL sends
  the video driver's wakeup with a shown window, a lifecycle wake on
  Android, and where ore blocks the pump the bridge raises its `pump`
  level (`Waker::pump_queued`).
- The callback runs inside the wait, 0.1 to 0.8 ms after it is queued,
  and the wait does not return for it: no event comes out. A bridge call
  answers through what its callback captures, never through a turn of the
  loop, so the loop needs no change.
- On the main thread, or while `SDL_INIT_EVENTS` was never initialized,
  the callback runs at once on the calling thread. Headless `flux` never
  initializes events and runs JS on its main thread, so a call from its
  JS runs directly; a call from an isolate thread there runs on that
  thread (fine for `SDL_OpenURL` on every platform).

## Positional audio

The worked example of a feature across the layers. Spatial audio already
splits along them:

- Scene half, alloy: `spatial/emitters.rs`. Listeners and emitters sit on
  spatial nodes; a pass at the end of `flush` reads their transforms and
  derives distance, lateral angle, doppler from the motion and occlusion
  against the culling occluders.
- Mixer, forge: `forge/src/audio/mixer/` (voices, buses, the spatial
  layers, the low-pass, the resampler). It applies gain, pan, rate and the
  cutoff, ramped, and never sees a node or a transform. Portable code.
- Audio device, OS layer: opening the device, its callback that pulls
  from the mixer, the Android background and foreground restarts.
- Seams: alloy's flush hands back a list of `EmitterWrite`s (voice,
  pan, gain, rate, cutoff, ramp), which flux's spatial glue
  (`flux/src/alloy_plugins/spatial.rs`) applies to the mixer as
  `SpatialParams` through `set_audio_spatial`, releasing the emitter of a
  voice that ended; and the device callback pulling rendered frames from
  the mixer. alloy does not depend on forge: the halves meet on plain
  values in flux, the one crate naming both.

Once `flux:audio` moves to `forge_plugins/`
(okf/backlog/flux-audio-headless.md), headless `flux` plays sounds, buses
and fades with no window, but has no emitters or listeners: those are
positions in a scene. A script that wants panning sets it directly with
`setPan`.

## Today

OS integration is spread over three crates:

- **alloy**: names no SDL type since okf/done/ore-pump-and-window.md, and
  holds no platform `cfg`. Its EGL code (the headless pbuffer context,
  the buffer age and the damage region, the frame timestamps) is the same
  code on every platform, so it is rendering code and stays; it asks an
  extension, never the platform, and loads libEGL from the places ore
  names (`ore::gl_surface::egl_library_candidates`). The mixer and
  `barcode.rs` moved to forge (okf/done/mixer-and-barcode-to-forge.md).
- **forge**: the WAV decoder in place of `SDL_LoadWAV`.
  `process::home_dir` delegates to `ore::folders::home_dir` (still a slice
  of `SDL_GetUserFolder` rebuilt from `HOME`/`USERPROFILE`). It holds no
  OS code: the conditionals it keeps are its named exceptions (see
  "Exceptions").
- **lattice**: builds `ore::Platform` on the main thread before alloy or
  forge start, and reaches ore for host concerns only. Nothing of the
  storage roots: the pref path is `ore::folders::pref_dir`. Its platform
  code is the Android host entry (`android.rs`) and the named exceptions
  (see "Exceptions"); the activity's natives that report to a facility
  are ore's, beside that facility.
- **ore** took the content providers from forge with the windowless run
  mode (`ore::content`, on the application context); forge's `fs` maps
  them to its types. It took the terminal from forge too (`ore::tty`:
  the stdin check, lines and raw-mode keys, raw mode, the line writes),
  marshalled by `flux:tty` in flux `ore_plugins/`. And it took the OS
  half of forge's subprocess and process modules: a child's process group
  (`ore::child`: a process group with a lifeline guard on Unix, a job
  object on Windows, beside the detached spawn's flags and the exit
  signal's name), the allocator's return threshold (`ore::heap`) and the
  crash line (`ore::crash`), with the time zone fact forge's `intl` read
  as a `cfg` (`ore::timezone::offset_follows_date`). It took forge's video
  codecs too (`ore::video_codec`: the AMediaCodec decoder and encoder,
  behind one contract on every target), with the video plane on every
  target and the codecs' release clock (`ore::time::monotonic_ns`).

A headless `flux` script reads the locale (`navigator.languages`) and
opens a link (`flux:link`), but has no per-app data directory and no
power info.

## Exceptions

A platform `cfg` outside the OS layer is a smell (CLAUDE.md's placement
question 2, "Does it reach the OS or SDL"). The exceptions are listed
here, and `scripts/audit.ts` fails on a platform `cfg` outside ore that
is not one of them. alloy has none. forge has five; none calls the OS:
each configures a portable crate around a fact of the build or of a
dependency.

- `p2p/endpoint.rs`, no GSO on Android (`cfg(target_os = "android")`):
  the workaround for a dependency's defect
  (okf/upstream/noq-udp-android-gso-eio-first-call-stall.md). It goes
  when the upstream fix is released; an ore fact for it would be an
  API made to be deleted.
- `net.rs`, `set_reuse_port` under `cfg(unix)`: socket2 has the call
  only on unix, so the gate is the crate's own.
- `path.rs`, `cfg!(windows)` in `is_separator`: path syntax, the rule
  of `std::path::is_separator`.
- `video/vpx/ffi.rs`, the struct size asserts under
  `target_pointer_width`: an ABI check of the binding.
- `cfg(vpx)` and `cfg(wasm_native)`: build facts that `forge/build.rs`
  emits (where libvpx links, which wasm engine links).

lattice has two files and three lines. They are host concerns (how an
app is hosted on a platform), which is lattice's by placement question 5:

- `android.rs`, the whole file: the Android host entry (`main` for the
  activity, `windowless` for the receiver, the three windowless natives
  that reach lattice's own wake registry). Its declaration in `lib.rs`
  is the one gated line of the crate's modules.
- `go/discover.rs`, the whole file: the dev client's mDNS discovery.
  `mdns-sd` is not built for Android (receiving multicast there needs a
  `WifiManager.MulticastLock`), so the gate is a dependency's, and the
  file holds the answer for Android beside it. It goes with
  okf/plans/service-discovery.md.
- `lib.rs`, the quit path (`if cfg!(target_os = "android")`): the
  activity finishes by `SDL_main` returning, a desktop process exits.
- `entry.rs`, the one line in `android_entry!`: a runtime's cdylib
  exports its two entries on Android only, and carries the macro line on
  every target.

Build scripts and tests are not OS code either, and a
`cfg_attr(.., allow(dead_code))` line selects no code. `scripts/audit.ts`
allows all three. It allows a named file whole, and a named line as one
line of its file, by the line's text, while it is the only line of that
text in the file (forge's last two are no platform cfg to it). A second
site of the same spelling, or any other platform cfg in those files,
fails it.

## Test set

The platform features an app platform needs; every row is an OS layer
facility. Columns: whether it needs the window part; whether it needs
code running with no window (a cold start by the OS); whether `sol pack`
must add something (manifest, entitlement, Gradle dependency); what SDL
covers; the web name to borrow, if any.

| Feature | Window | Windowless | Packaging | SDL | Web shape |
|---|---|---|---|---|---|
| Open a link | no | no | no | `SDL_OpenURL` (main thread; Android via activity) | none |
| Deep links, macOS | no | no | Info.plist scheme | none | `registerProtocolHandler` |
| Clipboard image | yes | no | no | `SDL_SetClipboardData` | `navigator.clipboard` |
| Share sheet | no | no | FileProvider | none | `navigator.share` |
| Location | no | later (background location) | permission | none | `navigator.geolocation` |
| Gamepad haptics | no | no | no | `SDL_RumbleGamepad` | `GamepadHapticActuator` |
| Desktop widget window | yes | no | no | window flags | none |
| Locale | no | no | no | `SDL_GetPreferredLocales` | `navigator.languages` |
| Power and battery | no | no | no | `SDL_GetPowerInfo` | Battery Status |
| Device haptics | no | no | Android permission | one-shot only (`SDL_OpenHaptic`); own JNI instead | `navigator.vibrate` |
| Wake lock | yes | no | Android permission | `SDL_DisableScreenSaver` | Screen Wake Lock |
| Local notifications | no | delivery yes | notify and alarm permissions, the wake receiver's NOTIFY action (okf/plans/notify.md) | none | Notifications API |
| Scheduled wakes | no | yes | exact-wake permission (SCHEDULE_EXACT_ALARM), own receiver (okf/plans/scheduled-wakes.md) | none | none (Notification Triggers dropped) |
| Push notifications | no | yes | Firebase Gradle setup, APNs entitlement | none | Push API |
| Background sync | no | yes | WorkManager / BGTaskScheduler | none | Background Sync |
| Secure storage | no | no | none | none | none |
| Printing | yes (dialog) | no | none | none | `window.print()` |
| Biometrics | yes (prompt) | no | permission | none | WebAuthn (partly) |
| In-app purchases | no | no (verification server side) | Play Billing dependency | none | Payment Request (partly) |
| Review prompt | yes | no | Play Core dependency | none | none |
| Media session | no | yes (background audio) | foreground service | none | Media Session API |
| Badge count | no | no | none | none | Badging API |
| App shortcuts | no | no | shortcuts XML | none | manifest `shortcuts` |

What the set says:

1. **SDL covers little of it.** The OS layer is SDL where it reaches and a
   large body of our own native code beside it, behind the same kind of
   contract. That is the layer's purpose, not a gap in the decision.
2. **Windowless execution is a run mode of the app, not a separate
   binary.** Push, scheduled wakes, background sync and media session start or keep
   the app's process without a window, on Android into a receiver, service
   or worker, not the activity. The app's JS must run there. OS facilities
   cannot be tied to the window, and the windowless host is a lattice
   concern beside the GUI, test and render hosts.
3. **Every feature with a packaging column touches `sol pack` and the
   Android project template** beside the Rust. The existing pattern (a
   `Flux.capabilities` entry, the camera capability adding the permission)
   extends to it.
4. **Desktop has no equivalent for several** (push, scheduled wakes without a
   running process). Each needs its desktop contract stated plainly, one
   behavior.

## Pieces the OS layer carries

- **Main-thread bridge**: one way to run a main-thread-only call from any
  thread: `SDL_RunOnMainThread`, processed by the pump (above).
- **Windowless run mode**: `SolidRTWindowless` (Java, beside
  `SolidRTActivity`) loads the native libraries, runs `SDL.setupJNI()`
  once per process and hands the application context to native
  (`ore::android::publish_raw`); `SolidRTReceiver`, an exported receiver
  behind `android.permission.DUMP`, is its first caller (the service and
  worker bases come with the features that need them). The host is
  `lattice/src/windowless_host.rs`: ore's platform without a window, pumped
  by `Platform::wait_windowless` (the window-free events only), and the
  app's background entry (`solidrt.background`) in a flux engine of its
  own, with the wake as a sticky `wake` event. The desktop command line
  runs the same host (`solidrt --windowless`). The vendored SDL files stay
  untouched.
- **Packaging half**: capabilities to manifest entries, entitlements and
  Gradle dependencies. A library goes into the stock runner, as everything
  does (the stock runtime carries every capability; a custom runtime is
  how a developer gets less). `sol pack` patches manifest entries into a
  copy of that runner and runs no Gradle, and a custom runtime swaps only
  `.so` files into it, so the Java side cannot change per app or per
  runtime (okf/backlog/android-per-app-libraries.md).
- **Permissions**: one model across camera, microphone, location,
  notifications and exact wakes; today `ore::permission` holds the
  camera and the microphone (`request` prompts ahead of use on Android
  only). The camera's prompt is SDL's own at the device
  open, read back through `ore::camera::Camera::permission`, and whether a
  backend prompts at all is `ore::camera::permission_prompts`.
- **Availability**: whether a facility can be used here, one of three
  states per facility (`ore/src/availability.rs`): available (a call is
  expected to work), unavailable (a call rejects with the facility's
  `Unavailable`), unknown (not settled yet, or only a call can tell). A
  call corrects the fact before it answers, and a change reaches the pump
  as `PlatformEvent::Availability`, drained by the watch poll. The app
  rule is "offer the feature unless it is unavailable".
- **Web shapes**: per feature, the standard name and the simplified
  contract (the solidrt lens), recorded in its backlog item.

## Alternatives rejected

- **A. forge holds all OS services and links SDL; alloy is the window.**
  One placement question, but SDL stays spread over two crates (alloy for
  the window, forge for the rest), and the OS boundary stays mixed with
  the portable libraries. The platform boundary is still not one place.
- **B. A crate for the window-free OS services only, beside alloy and
  forge.** Drawn this way, its line runs through forge's modules (fs except
  content providers, video except AMediaCodec) and leaves SDL in alloy for
  the window. D is B done right: the boundary includes the window and all
  of SDL.
- **C. Merge alloy and forge behind a `window` feature.** One placement
  question, enforced by the compiler, but one very large crate (iroh,
  sqlite and the codecs with the renderer and ANGLE), worse incremental builds,
  `cargo test -p` granularity lost, and still no single platform boundary.

## Migration

New work lands right first. Existing OS code outside the OS layer moves
now, not when a feature touches it (maintainer decision of 2026-12-22):
the terminal and the video codecs moved so.

1. **Landing zone.** Create the OS crate with the main-thread bridge and
   its first facilities, opening a link and locale. SDL init stayed in
   alloy then (it is `ore::Platform::init` since
   okf/done/ore-pump-and-window.md): the OS crate's first facilities are
   window-free SDL calls that work without alloy's context, and headless
   `flux` initializes what it needs on its main thread, which is also its
   JS thread.
2. **Rule.** Rewrite the placement rule (all six places are listed in
   okf/done/ore-landing-zone.md, work step 6): new
   work that reaches SDL or the OS goes into the OS crate; nothing new of
   that kind lands in alloy, forge or lattice.
3. **Moves.** Landed: the pump and window
   interface, the audio device, the camera and the microphone, the Android
   glue and the pref-path calls moved (okf/done/ore-first-moves.md,
   okf/done/ore-pump-and-window.md). The scheme registration and the
   single-instance hand-off (`links.rs`) moved with the link facility
   (okf/done/ore-landing-zone.md). The mixer and `barcode.rs` moved to
   forge (okf/done/mixer-and-barcode-to-forge.md). The terminal moved
   from forge (`ore::tty`), the OS half of its subprocess and process
   modules with the time zone fact (`ore::child`, `ore::heap`,
   `ore::crash`, `ore::timezone::offset_follows_date`;
   okf/done/subprocess-process-group.md), and its video codecs with their
   release clock (okf/done/mediacodec-into-ore.md). Nothing is left in
   forge but its named exceptions (see "Exceptions"). The last of alloy's
   and lattice's moved too (okf/done/platform-cfg-remainder-outside-ore.md):
   the GL library locations and the preload of a carried one, what a
   context loss takes with it, the activity's natives, the owner-only
   file and the quit budget. Nothing is left to migrate: what stands
   outside ore is named under "Exceptions".
4. **Windowless run mode** (okf/done/windowless-run-mode.md), before
   push, scheduled wakes or background sync.

## How the two hosts share a process

Decided with the windowless run mode (okf/done/windowless-run-mode.md).
One `ore::Platform` (one SDL init, one pump) is alive per process at a
time, held by a process-wide lease in lattice (`wake.rs`). Every wake runs
the app's background entry in a flux engine of its own, never in the GUI's
engine: the main bundle cannot run without the window (core imports the
GUI modules at its top level), and a separate engine cannot reach the GUI
by construction. What differs is who owns the platform:

- No host runs (a cold process, or the activity finished and the process
  stayed): the windowless host makes the platform, runs the engine, drops
  the platform (SDL_Quit) and gives the lease back.
- The GUI host runs: the engine runs on a thread of its own under the live
  platform, one run at a time (later wakes queue), and the GUI's engine
  gets the same wake as a plain `wake` event, a notification that it can
  refresh what the background entry stored.
- The activity starts during a windowless run: `SolidRTActivity.onCreate`
  stops the run and waits for it (bounded) before SDL's own setup, and the
  GUI host's lease waits for the platform to go before its `SDL_Init`. The
  vendored `SDLActivity.onCreate` still calls `SDL.setupJNI()` itself, so
  after a windowless run in the same process SDL's JNI setup runs a
  second time; the probe saw no crash from it, but it replaces SDL's
  lifecycle mutexes, so a run that outlives the bounded wait is a residual
  risk.

## Open

- The Java libraries the platform features need (Firebase for push, Play
  Billing, WorkManager) ship in the stock runner; a custom runtime can
  neither drop nor add one, and per-app configuration (a Firebase
  project) has to reach stock code at run time:
  okf/backlog/android-per-app-libraries.md.
- The SDL main thread: confirm that the first `SDL_Init` fixes it (the
  bridge's wake and run are confirmed, see "The main loop").
- iOS (a future target): APNs, BGTaskScheduler and entitlements fit the
  same pieces; not checked further. The wakes take one path there: SDL
  owns `UIApplicationMain`, so the GUI host's platform exists while the
  process lives, and every wake (a `BGAppRefreshTask` or
  `BGProcessingTask` handler, a silent push, a launch into the background
  with no scene) runs the background entry in its own engine under the
  live platform, its budget from the task's expiration handler. The
  windowless host is Android's and the command line's.
- None of the test-set features has a backlog item except those already
  in `backlog/` (deep-links, location-module, gamepad-haptics,
  desktop-widget-window), opening a link, now part of
  okf/done/ore-landing-zone.md, the share sheet, now
  okf/done/share-sheet.md, and the clipboard image, now
  okf/done/clipboard-image.md (its Windows bitmap rest is
  okf/backlog/clipboard-image-windows-bitmap.md).
