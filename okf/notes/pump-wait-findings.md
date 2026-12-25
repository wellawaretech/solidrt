---
title: The pump's wait and the pad reads - what was measured and what SDL and CoreFoundation do
description: The reads behind the pump item of 2026-12-24 (how often the pump thread wakes at rest before and after on the TV, the tablet, the Linux desktop, Windows, macOS and the iOS simulator; the stop latency of a windowless run; a quit signal; the remote's back key) and the facts found on the way about SDL 3.4.22 (where its wait polls, its pad drivers, its watchers, its virtual joystick), CoreFoundation's run loop (its timeout timer, the run loop timer, the modes) and how to measure each on every device.
created: 2026-12-24
---

# The pump's wait and the pad reads: measurements and facts

From [pump-wait-and-pad-sampling](../done/pump-wait-and-pad-sampling.md),
where the design and its decisions are. The entries are in the order
they were found; a later one can correct an earlier one, and says so.
"The plan", "the lane" and a decision number refer to that item.


- SDL 3.4.22, the step 3 read: `Wayland_WaitEventTimeout` answers -1 only
  on a poll error other than EINTR and EPIPE or a failed
  `wl_display_read_events` (a broken connection), and
  `X11_WaitEventTimeout` only on a poll error other than EINTR
  (SDL_waylandevents.c:546-587, SDL_x11events.c:2364-2383). In normal use
  neither falls to the 1 ms loop of SDL_events.c:1796-1799.
- `SDL_RunOnMainThread` queues the call, then `SDL_SendWakeupEvent`, which
  does nothing without a video device that has `SendWakeupEvent` and an
  armed wakeup window (SDL_events.c:1126-1142, 1421-1434).
- `SDL_DispatchEventWatchList` holds the watch list's lock while it calls
  the watchers, and `SDL_RemoveEventWatch` takes the same lock
  (SDL_eventwatch.c:59-89, 121-143): once the removal returns, no call of
  that watch runs on any thread.
- The public `SDL_PumpEvents` pumps without the poll sentinel
  (`SDL_PumpEventsInternal(false)`) and runs the queued main-thread calls
  first (SDL_events.c:1499-1549).
- objc2-core-foundation 0.3.2 is not gated by target: its `CFRunLoop`
  module type-checks on Linux (extern declarations only), so a scratch
  crate there checks the run loop code's signatures. The source context's
  `perform` is `Option<unsafe extern "C-unwind" fn(*mut c_void)>`;
  `CFRunLoop::run_in_mode` needs the `CFDate` feature; the mode constants
  are extern statics (an `unsafe` read).
- The Linux notify probe (ore/src/notify/linux.rs) and the portal
  introspection (ore/src/portal.rs) settle their facts on threads of their
  own after the first availability read, each with a queued change that
  ends a wait: a test that waits for one change must let others pass.
- No path of the test or the render host reaches the real main-thread
  bridge from another thread today: `stepped_engine`
  (lattice/src/lib.rs:2106-2117) makes the link, share, haptics, wake,
  notify and clipboard sessions record-only, and those return before the
  bridge (ore/src/link.rs:296, ore/src/clipboard.rs:173, 193, 212, 247); a
  test engine's dialogs are answers-only (lattice/src/lib.rs:1534, so
  ore/src/dialog/session.rs:115 parks with nothing shown); a render
  engine's dialogs are refused, since an offscreen or hidden window sets
  the dialog fact `Unavailable` (ore/src/window/open.rs:20-24,
  ore/src/dialog/session.rs:109); the portal's bridged call
  (ore/src/portal.rs:182-185) needs `dialog_waiting`, which only the
  interactive window's probe sets (ore/src/portal.rs:95-104 through
  `dialog::platform_availability`). The stepped loop
  (alloy/src/stepped.rs:49) never pumps SDL, so a bridged call from such a
  path would stay queued: the guard is the session modes, not the loop.
- The TV before the change (2026-12-24, TPM171E, a release client of
  ce8177a8 at its home screen, at rest, no frames drawn): the pump thread
  (`SDLThread`) wakes 936 to 938 times a second (`voluntary_ctxt_switches`
  over 10 s, three reads) and takes 3.4% of a core (schedstat). The UI
  thread wakes 49 times a second, the idle Tick at the display's 50 Hz.
  Six pads are open from the start (the remote's inputs and a USB
  receiver), all mapped, so SDL's 1 ms poll is always on there. `top -H`
  on this TV repeats its first sample; schedstat is the CPU read to use.
- The tablet before the change (2026-12-24, SM-T500, a packed probe of
  ce8177a8, a copy of the wake example): from the activity's yield line
  to the windowless run's end line, 12 trials, 113 to 221 ms, median 198;
  every run ended `Stopped`. The run was started with a broadcast to the
  app's receiver and the app opened 1 to 2 s into it. The probe, the
  scripts and the logs are in `../run-pump-wait/`, beside the checkout.
- The same tablet with the probe's window open and at rest, no pad: the
  pump thread wakes 54.9 times a second on a 60 Hz display (three reads)
  and takes 1.9% of a core. Without a pad SDL's 1 ms poll is off, as the
  source says.
- Seen in that read and not looked into: the app's main Java thread wakes
  about 50 times a second at rest, and the log has a sensor line for the
  accelerometer at a 20 ms rate. It is not the pump and not this item.
- The pad drivers of our targets in SDL 3.4.22, step 5's read: does an
  update hand out every queued report or event in order (a short press
  survives as a down and an up, which the latch keeps), or read the
  current state only (a press shorter than one update is lost at the
  driver)? Paths under src/joystick/.
  - Linux evdev: queued. `HandleInputEvents` reads every `input_event`
    from the device in order and sends each key (linux/SDL_sysjoystick.c:1951-1972);
    the classic js driver does the same (2149). Only a kernel buffer
    overrun (`SYN_DROPPED`) falls back to a read of the state (2016-2027).
  - HIDAPI (every desktop, Android): queued. Each driver's `UpdateDevice`
    reads until no report is left, in order (`while (SDL_hid_read_timeout(..., 0) > 0)`,
    e.g. hidapi/SDL_hidapi_xbox360.c:376, SDL_hidapi_ps4.c:1320,
    SDL_hidapi_ps5.c:1600, SDL_hidapi_switch.c:2798). The queue below it
    is bounded and drops the oldest: 64 reports on Windows
    (src/hidapi/windows/hid.c:1192), 30 on macOS (src/hidapi/mac/hid.c:960),
    16 on Android (src/hidapi/android/hid.cpp:588-591); on Linux the
    kernel's hidraw queue (not read here). A pad that reports at 1000 Hz
    fills Android's 16 in about one 60 Hz refresh.
  - Windows raw input: queued, and not by the update. Each `WM_INPUT` is
    one report, handled in order on SDL's joystick thread
    (windows/SDL_rawinputjoystick.c:2167-2178; the thread's message loop,
    windows/SDL_windowsjoystick.c:206); the update reads only the
    correlated XInput or WGI state (`RAWINPUT_UpdateOtherAPIs`, 2041-2044).
    Off by default (`SDL_HINT_JOYSTICK_RAWINPUT`, 1025).
  - Windows XInput: state. `XInputGetState`, then an update only when the
    packet number changed (windows/SDL_xinputjoystick.c:393, 409).
  - Windows DirectInput (not in the first list): queued where the device
    buffers (`GetDeviceData`, up to `INPUT_QSIZE` 128 entries,
    windows/SDL_dinputjoystick.c:1040-1056), state otherwise (1118-1122).
  - Windows GameInput: state. `GetCurrentReading`
    (gdk/SDL_gameinputjoystick.cpp:939). Off by default outside GDK (31-35).
  - Windows WGI: state. `IRawGameController::GetCurrentReading`
    (windows/SDL_windows_gaming_input.c:855). Off by default as a driver
    of its own (589).
  - macOS IOKit: state. `GetHIDElementState`, `IOHIDDeviceGetValue` per
    element (darwin/SDL_iokitjoystick.c:1024, 185).
  - macOS GCController and iOS MFi (one driver): state. `isPressed` of
    each button (apple/SDL_mfijoystick.m:1071), but the tvOS menu button's
    pulse is held by SDL for one read (1072-1074).
  - Android's own driver: queued, and not by the update.
    `ANDROID_JoystickUpdate` is empty (android/SDL_sysjoystick.c:718-720);
    every key and hat event is sent from Java as it comes
    (`Android_OnPadDown`, 225-237; `Android_OnHat`, 287).
- `request_windowless_stop` has one caller outside the tests, the
  activity's `nativeStop` (lattice/src/android.rs:317-322), and
  `release_windowless_stop` one, `nativeStopEnded` (327-333).
- `run_engine` runs under two kinds of stop: the windowless host's own,
  one per run, and `GUI_BACKGROUND_STOP` (lattice/src/wake.rs), which every
  background run under a GUI host shares, set at the host's end and cleared
  at the next GUI lease; a runner of an earlier generation can still be
  winding down on it when the next host clears it.
- `windowless_host::run` cannot run past its platform in a lattice unit
  test without side effects on the test binary: `storage::enter` publishes
  the process's storage once (a `OnceLock`), moves the process's working
  directory into the data dir, and opens the wake schedule there.
- tokio 1.54.1: a `Notified` dropped after a `notify_one` reached it but
  before it completed hands the notification on, to the next waiter or as
  the stored permit (src/sync/notify.rs:1361-1370), so a `select!` arm that
  is dropped loses no `notify_one`.
- `flux::end_runtime` is tokio's `shutdown_timeout` (flux/src/engine.rs:83-85):
  it returns as soon as the runtime's blocking tasks end; the timeout only
  bounds a task that does not.
- Debug build, Linux desktop, after step 6 (the lattice tests): an idle
  background run ends 0.6 to 0.8 ms after its stop, a run at its deadline
  1 ms after the deadline (its engine build included), and a stopped run
  whose JS never yields 101 ms after the stop (the report wait, then the
  interrupt).
- The TV after the change (2026-12-24, the lane at 7b537eb1, the same
  read): the pump thread wakes 49.5 times a second, once per refresh at
  50 Hz, and takes 0.9% of a core (936 to 938 and 3.4% before). In the
  background it wakes 0 times in 10 s. The six pads open as before, five
  single keys from rest each drew frames, the lifecycle lines of a
  background and foreground cycle appear once each. The lane's Android
  code built for armeabi-v7a and arm64-v8a with no warning.
- The tablet after the change (2026-12-24, 7b537eb1): the app opened
  during a background run, yield line to end line, 24 trials: 4 to 44 ms,
  median 5.5 (113 to 221, median 198 before). All runs `Stopped`; the
  runtime's log lines are the same before and after. A run left alone
  still ends `Deadline` at its 9 s budget, a run of the default entry
  `Ended`. With the window open and no pad the pump is unchanged (55
  wakes a second, 1.8%).
- The Linux desktop (2026-12-24, Wayland, a 60 Hz display, release builds
  of ce8177a8 and 7b537eb1, the pump thread's wakes a second, three reads
  of 10 s): the dev client at rest with a window and no pad 60 before and
  60 after (CPU 0.2% both); a window with SDL's virtual pad open 990
  before and 60 after (0.8% and 0.2%); a windowless run 950 before and
  10.0 after (0.38% and 0.03%). The lane's client logs
  `[ore] pump block: SDL's wait (video driver wayland)`. On the lane's
  client: a dev push at rest is taken at once, a clipboard read through
  the bridge answers in 7 ms, a real key reaches the app, a closed window
  ends the process in 80 ms.
- A SIGTERM in a windowless desktop run, the signal to the process gone,
  20 trials at random offsets per build: 13 to 96 ms after (median 40;
  the time follows the offset modulo 100 ms, the host's `PUMP_WAIT`), 105
  to 123 ms before (median 113.5, whatever the offset).
- Windows (2026-12-24, MSVC, 7b537eb1, native): `cargo test -p ore`, the
  same with `window`, `pump_wait`, lattice's and alloy's tests all pass,
  and five repeats of each new test group pass. `pad_update` needs
  ANGLE's `libEGL.dll` and `libGLESv2.dll` beside the test executable on
  Windows and failed without them; with them it passes.
- SDL sets a button's level before it pushes the button's event
  (`SDL_SendJoystickButton`, src/joystick/SDL_joystick.c around 2690),
  and on Android's own driver that runs on the Java thread: a reader of
  the level and a reader of the events can see one press in two
  different pump turns. SDL sends a removed pad's up events before its
  removed event.
- SDL keeps no gamepad mapping for a virtual joystick that is not of the
  gamepad type (an arcade stick): it is a raw pad for a test. SDL's
  virtual driver sends only its current state at each update, and SDL
  drops pad down events while no window has keyboard focus unless
  `SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS` is set.
- With two pads, a back press on one pad while back is held on the other
  gives no edge: the table has one back state, as the level rule before
  the lane had.
- The remote's back key on the TV (2026-12-24, the lane at 65394604, the
  client at its home screen, where a back request sends it to the
  background): the TV's own key log shows 17 presses of back. 12 came
  while the client was in front, and each gave exactly one back request
  (one start of the home screen from the client's uid, 8 to 26 ms after
  the key log's line). The other 5 were the second press of a quick pair
  and went to the launcher, the client being in the background by then.
  No press gave two requests. The same build reads 49.5 pump wakes a
  second at rest and built for armeabi-v7a with no warning.
- How to count back requests on a device: the runtime logs nothing for a
  back request at its default level; Android logs one
  `START u0 {act=android.intent.action.MAIN cat=[android.intent.category.HOME] ...} from uid <the app's uid>`
  per request that reaches the home screen. An `adb shell input keyevent 4`
  arrives as a key, not through the pad.
- Windows again on the final code (2026-12-24, MSVC, 9a2227cd, native):
  `cargo test -p ore` (194 unit tests, `pump_wait` 4 of 4), the same with
  `window` (230), `pad_update` (10 of 10, with ANGLE's two DLLs beside
  the test executable), lattice (160) and alloy (1315) all pass; five
  repeats of the idle, gamepad, `pump_wait`, `pad_update`, windowless and
  wake groups pass 5 of 5; clippy on ore and on lattice gives no warning
  in a file of the lane.
- The Mac (2026-12-24, an M1, macOS 27.2, Xcode 27.0, 9a2227cd). The
  lane's iOS code compiles: `cargo check -p ore --features window` for
  `aarch64-apple-ios-sim` and for `aarch64-apple-ios`, no warning; clippy
  for the simulator target gives none in a file of the lane. macOS:
  `cargo test -p ore` passes (206 unit tests, the 15 idle cases among
  them on the parked and on the run loop back end, with the two cases in
  which the pump takes the signal; `pump_wait` 4 of 4), five repeats of
  the idle tests and of `pump_wait` pass; lattice (161), ore with
  `window` (242), alloy (1315) pass; the windowless and wake tests pass 5
  of 5. `pad_update` needs ANGLE's two dylibs beside the test executable
  on macOS, as on Windows (`make -C lattice angle-darwin` fetches them);
  with them it passes 10 of 10.
- The iOS simulator (2026-12-24, an iPhone 17 simulator on iOS 27.0,
  release clients of ce8177a8 and 9a2227cd at their home screen, at
  rest, the Mac's load at 2 to 4). Where `sample` finds the main thread:
  before, in `SDL_WaitEventTimeoutNS`, `nanosleep` (2044 of 2449
  samples); on the lane, in `Platform::block`, `CFRunLoopRunInMode`,
  `mach_msg2_trap` (3179 of 3229). The process's context switches: 7916
  to 7930 a second before, 1673 to 1679 on the lane. Its CPU: 14% of a
  core before, 5.5% on the lane; the main thread alone 7.8% and 2.2%.
  The lane's client logs
  `[ore] pump block: ore's own (video driver uikit has no wait in SDL)`.
  The simulator has a mapped pad open, so the one-refresh cap of the
  wait is in force there. top's idle wakeups give no usable figure for a
  simulator process (0 to 1 a second on both builds).
- The lane's client in the simulator, through a tunnelled dev server: a
  reload at rest is taken at once and its first frame comes 46 ms after
  the engine starts; 300 frames in 5.0 s while animating, none missed,
  as before the lane; two background and foreground cycles give each
  lifecycle line of ios-target's step 6 once per transition; a forced
  context loss recovers in 90 ms; a clipboard read through the bridge at
  rest answers in 0 to 54 ms.
- `ore/tests/signal.rs` fails under `nohup` (SIGHUP is ignored at the
  start, which one of its tests reads): run ore's tests without it.
- The lane's client in the iOS simulator at rest, with the block's bound
  as the `seconds` of `CFRunLoopRunInMode`: about 1,600 context switches a
  second stay in the process, which `sample` puts on three libdispatch
  workqueue threads (`_dispatch_source_invoke`, `_dispatch_client_callout`,
  `CFRunLoopWakeUp`; `_dispatch_source_cancel_callout`, `_Block_release`):
  CoreFoundation's own timeout timer, one per block.
- The run loop timer, read in the simulator (2026-12-24, the lane without
  it at 9a2227cd and with it at a6bbc81a, the same simulator, six reads
  back to back in both orders, the Mac's load between 2 and 172): the
  process's context switches at rest, three reads of 10 s each: 1,648 to
  1,703 a second without, 1,311 to 1,360 with, on the expected side in
  all 18 reads whatever the load. Samples on the libdispatch workqueue
  threads in 5 s: 13 to 17 without, 4 to 6 with. The `dispatch_channel_cancel`
  samples under `__CFRunLoopRun` of ore's block are gone; those under
  `UIKit_PumpEvents` remain. The main thread sits in the block's
  `mach_msg2_trap` in 95 to 98% of its samples on both. On macOS the
  idle tests pass on the run loop back end with the new deadline cases
  (18 tests, five repeats), ore compiles for both iOS targets, and on the
  new client a reload at rest, 300 frames in 5.0 s, a background and
  foreground cycle, a forced context loss and a clipboard read through
  the bridge behave as before.
- In the simulator a process in the background does not run although
  `ps` shows it sleeping, not stopped: a debug call sent then is answered
  within about a second of the return, and a reload is acknowledged by
  the server at once and mounted at the return. The same on the build
  before the lane. (On Android a push while hidden mounts in the
  background.)
- CPU figures of a simulator process do not hold under load (1.5 to 5.3%
  for one build as the Mac's load went from 172 to 3); the context switch
  counter does.
- The run loop timer's mode, read in the simulator (2026-12-24, the timer
  in the common modes at a6bbc81a against the default mode alone at
  7335d6ed, six reads back to back in both orders, the Mac's load from 5
  to 182): 1,331 to 1,370 context switches a second at rest with the
  common modes, 1,426 to 1,459 with the default mode alone, the gap in
  every read. No cause found; the workqueue stacks and the main thread's
  samples do not differ. The timer stays in the common modes.
- On macOS, with the line that parks the timer again taken out of the
  block, exactly two idle cases fail: the block after an early wake ends
  191 ms before its second wake, and the block after a foreign run of
  the loop ends 200 ms before its deadline. A run of the loop with a
  zero interval does fire a due timer and leaves the source signalled.
- The final code on the Mac (2026-12-24, 1448b80c, the timer in the
  common modes again): the idle tests pass five times and the whole of
  `cargo test -p ore` once; the plant fails the same two cases (200 ms
  and 197 ms early); ore compiles for both iOS targets with no warning.
  In the simulator, six reads back to back over three builds: 1,325 to
  1,357 context switches a second on 1448b80c, 1,331 to 1,365 on
  a6bbc81a, 1,416 to 1,472 on 7335d6ed. A reload at rest, 300 frames in
  5.0 s and a reload after 60 s of rest behave as before.
- Not read, for want of the hardware: a real touch ending the run loop
  block (the headless simulator cannot be touched; no iPhone), a real pad
  on Windows, macOS and iOS at one update per turn, and a pad that SDL
  takes through HIDAPI on Android. The first is in ios-target's Open
  list; the pads are looks for the maintainer.

