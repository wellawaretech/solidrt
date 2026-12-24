---
title: SDL's event wait polls every 1 ms where the video driver has no wait
description: SDL 3.4.22's UIKit video driver has no WaitEventTimeout and no SendWakeupEvent, so SDL_WaitEventTimeout pumps every 1 ms on iOS; the same loop runs with no video device and on the offscreen, dummy and kmsdrm drivers, and SDL's joystick auto update caps every wait at 1 ms while a pad is open. ore blocks the pump itself there and reads the pads once per wait.
created: 2026-12-24
status: unfiled
project: SDL (libsdl-org/SDL)
versions: SDL 3.4.22 (sdl3-src 3.4.22, sdl3-sys 0.7.4+SDL-3.4.22)
link:
---

# SDL's event wait polls every 1 ms where the video driver has no wait

Our record of the SDL facts behind ore's own pump block
(okf/done/pump-wait-and-pad-sampling.md). SDL takes no AI-written
contributions: this note holds facts and what ore does about them, not a
report or a patch for SDL.

All paths are under `src/` of SDL 3.4.22, our pin.

## The wait

`SDL_WaitEventTimeoutNS` (events/SDL_events.c:1703-1822) blocks in one of
two ways only:

- On Android, its own loop: `Android_PumpEvents(delay)` blocks on the
  lifecycle semaphore (1760-1783).
- Elsewhere, through the video driver, when the device sets both
  `WaitEventTimeout` and `SendWakeupEvent` and a window is alive
  (1785-1801). `SDL_find_active_window` takes any window that is not
  being destroyed (1673-1682), so a hidden window counts.

Everything else falls to the last loop (1803-1820): pump, peek, then
`SDL_DelayNS(EVENT_POLL_INTERVAL_NS)`, which is 1 ms (60). A driver wait
that answers -1 falls to the same loop (1795-1799); the Wayland and X11
waits answer -1 only on a poll error other than EINTR (and EPIPE on
Wayland) or a broken connection (video/wayland/SDL_waylandevents.c:546-587,
video/x11/SDL_x11events.c:2364-2383).

## Which drivers have a wait

The device tables of 3.4.22:

- Both functions: cocoa (video/cocoa/SDL_cocoavideo.m:90-92), x11
  (video/x11/SDL_x11video.c:172-174), windows
  (video/windows/SDL_windowsvideo.c:333-336), wayland
  (video/wayland/SDL_waylandvideo.c:632-634).
- `PumpEvents` only: uikit (video/uikit/SDL_uikitvideo.m:87), offscreen
  (video/offscreen/SDL_offscreenvideo.c:81), dummy
  (video/dummy/SDL_nullvideo.c:108, and its evdev variant at 160), kmsdrm
  (video/kmsdrm/SDL_kmsdrmvideo.c:712).

With no video device (a process that never starts video) there is no
driver at all, so the 1 ms loop runs on every desktop.

On iOS each turn of that loop runs the main run loop in the default mode
and in `UITrackingRunLoopMode` for 2 microseconds each
(`UIKit_PumpEvents`, video/uikit/SDL_uikitevents.m:150-179). Measured in
the iPhone simulator before ore's block: about 12% of one core at rest
(okf/backlog/ios-target.md, step 4).

## The joystick cap

With `SDL_HINT_AUTO_UPDATE_JOYSTICKS` on (the default,
events/SDL_events.c:408-413), `SDL_events_get_polling_interval` caps every
wait at 1 ms while a joystick is open (1558-1571). The cap applies to the
driver wait (1613) and to Android's loop (1770) too, so with a pad open
the pump turns about 1000 times a second at rest on every platform. The
pump reads the joysticks in `SDL_PumpEventMaintenance` only while that
hint is on (1484-1488).

## No hook after an event is queued

`SDL_PushEvent` calls the event watchers first and queues the event after
(events/SDL_events.c:1839, then 1844). No call runs after the queue. A
watcher on another thread's push therefore runs before the event can be
read. `SDL_DispatchEventWatchList` holds the list's lock for the whole
dispatch, and `SDL_RemoveEventWatch` takes the same lock in
`SDL_RemoveEventWatchList` (events/SDL_eventwatch.c:51-89, 121-143).

## The main-thread call's wakeup

`SDL_RunOnMainThread` from another thread queues the call under
`SDL_main_callbacks_lock` and then calls `SDL_SendWakeupEvent`
(events/SDL_events.c:1408-1434). That pushes no event. On Android it
sends the lifecycle WAKE; elsewhere it calls the driver's
`SendWakeupEvent` only when the driver has one and a wait armed its
wakeup window (1126-1142). On a driver without a wait, and with no video
device, nothing wakes the pump for the call. The public `SDL_PumpEvents`
runs the queued calls first (1499-1549).

## What ore does on our side

- Where SDL has no real wait, ore blocks the pump itself
  (`ore/src/platform/idle.rs`): in the main run loop on iOS, on a parked
  thread on the other targets. Both pumps take SDL's wait on Android, and
  elsewhere only while a window `open_window` opened on a driver in
  `DRIVERS_WITH_WAIT` is alive (`ore/src/platform.rs`), so off Android a
  run without a window takes ore's block.
- A `Waker` raises a level and unblocks ore's block. An event watch tells
  the block of every event SDL pushes from another thread, and a short
  settle (`PUMP_SETTLE`) covers the gap between the watchers and the
  queue. A call through the main-thread bridge pumps the block at once
  (`ore/src/main_thread.rs`).
- `SDL_AUTO_UPDATE_JOYSTICKS` is off. ore runs SDL's joystick update once
  per wait and caps the wait at one refresh period while a physical pad
  is open (`ore/src/gamepad.rs`, `Platform::wait`).
- `.github/TOOLCHAIN.md` asks for the driver list to be read again at
  every SDL bump.

- ore's own block runs the loop with no limit and bounds it with a run
  loop timer of its own, so it makes no dispatch timer per turn. SDL's
  pump still does: `UIKit_PumpEvents` runs the loop twice per call with a
  finite interval of 2 microseconds (`src/video/uikit/SDL_uikitevents.m`,
  the two `CFRunLoopRunInMode` loops), and CoreFoundation makes a
  dispatch timer on a workqueue thread for each run with a finite
  interval and cancels it there when the run returns. Read in the
  simulator on 2026-12-24: with ore's block changed, the samples that
  remain on the workqueue threads at rest sit under these two runs.

ore's iOS run loop block goes when SDL's UIKit driver gets a wait of its
own (both `WaitEventTimeout` and `SendWakeupEvent`): the driver then joins
`DRIVERS_WITH_WAIT`.
