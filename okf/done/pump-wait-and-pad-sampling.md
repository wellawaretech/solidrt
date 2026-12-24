---
title: Block the pump where SDL polls, and read the pads once per turn
description: SDL's event wait polls every 1 ms on iOS (no wait in its UIKit driver), with no video device (the desktop windowless host), on a video driver without a wait, and, on every platform, while a pad is open; ore blocks the pump itself where SDL has no real wait (the main run loop on iOS, a parked thread elsewhere), with a wake that cannot be lost, and takes the pad update out of SDL's pump so pads are read once per pump turn, at least once per refresh.
created: 2026-12-23
completed: 2026-12-24
---

# Block the pump where SDL polls, and read the pads once per turn

Approved by the maintainer on 2026-12-23, built and read on 2026-12-24 on
`lane/pump-wait`. The plan was reviewed twice before any code, the code
three times (the whole diff, the fixes, the run loop timer), each by a
fresh reviewer; the decisions below hold what each round changed. The
reads on every target are in
[pump-wait-findings](../notes/pump-wait-findings.md). This is the "Open"
point of [ios-target](../backlog/ios-target.md) ("the pump has no blocking
wait on iOS"), widened to every place where the same fault exists.

## The fault (read in the SDL 3.4.22 source, our pin)

`SDL_WaitEventTimeoutNS` (src/events/SDL_events.c:1785-1820) blocks only
through a video driver that has both `WaitEventTimeout` and
`SendWakeupEvent`, with a window alive, or through Android's own pump.
Everything else falls to its last loop: pump, then
`SDL_DelayNS(EVENT_POLL_INTERVAL_NS)`, 1 ms. The cases:

1. **iOS.** `UIKit_CreateDevice` sets `PumpEvents` only
   (src/video/uikit/SDL_uikitvideo.m:87). Every turn runs the main run
   loop twice for 2 microseconds (`UIKit_PumpEvents`). Measured in the
   simulator: about 12% of one core at rest (ios-target, step 4).
2. **No video device.** The windowless host on the desktops
   (`lattice/src/windowless_host.rs`, `wait_windowless`). Android is not
   this case: its pump blocks on a semaphore.
3. **A video driver without a wait.** Only cocoa, wayland, x11 and windows
   set both functions. The offscreen, dummy and kmsdrm drivers set
   `PumpEvents` only. A hidden window on one of the four drivers is fine
   (`SDL_find_active_window` takes any window that is not being
   destroyed). No host waits on the other drivers today: the headless
   client is the stepped host, which never calls `wait`
   (`alloy/src/app.rs:282`, `alloy/src/stepped.rs`).
4. **A pad is open, on every platform.** `SDL_events_get_polling_interval`
   caps every wait at 1 ms while `SDL_JoysticksOpened()` and the joystick
   auto update are on, the driver wait and Android's pump included
   (SDL_events.c:1558-1571, 1613, 1770). A TV remote is a pad, so by the
   source the TV client turns its pump about 1000 times a second at rest.
   Not measured yet.

At rest the main loop asks for at most one refresh period per wait (the
idle Tick). With a present deferred the wait can be longer: the end of the
cadence slot (`alloy/src/vsync.rs:349, 461, 468, 550`). So the goal is one
pump turn per refresh at rest in place of 1000, not zero.

## Done looks like

- At rest, the pump thread of an iOS client turns about once per refresh.
- A windowless run on a desktop turns its pump about once per
  `PUMP_WAIT` (100 ms).
- With a pad open, the pump thread turns about once per refresh at rest,
  on the desktops, Android and iOS.
- Pads keep working: connect, disconnect, buttons, axes, the back edge. A
  press that SDL reports is never lost, however short.
- A wake from any thread ends a blocked wait at once, on every path. A
  call through the main-thread bridge runs at once and the wait goes on,
  on every path.
- The release reads before and after are in Findings.

## The hardest requirement

No wake of ours may be lost where ore blocks the pump itself: a `Waker`
wake, a bridged call, a facility's queued change. Three races exist:

- A wake arrives between the last check and the block.
- On iOS a wake's run loop signal is consumed by SDL's own run of the loop
  (`UIKit_PumpEvents` runs `CFRunLoopRunInMode` in the default mode), so
  the block that follows never sees it.
- A wake arrives after the wait cleared its level but before the wait
  drained the channel the wake is for.

The mechanism: levels, not edges. A waker sets a level and then unblocks.
The block returns at once while a level is set, and the unblock is itself
level-triggered (a signalled version 0 source stays signalled until the
loop performs it; the parked wait checks the levels under the lock the
waker takes). Two levels, for two meanings:

- `wake`: "return to the caller". Cleared once per wait call, when the
  block is over and before anything is drained: the SDL queue, ore's own
  channels inside the wait (`translate_app::drain_facts`, `watch.poll`,
  the Android touch samples), then the caller's. Every sender sends first
  and wakes second, so a wake raised before the clear has its message
  drained by this call, and one raised after it keeps the level for the
  next call.
- `pump`: "SDL has work for the pump, or will have in a moment". Cleared
  at the top of each turn of the wait's loop, before the pump: work queued
  before the clear runs in that pump, work queued after it sets the level
  again. A taken `pump` level also starts the settle: until an event is
  found or `PUMP_SETTLE` (1 ms) has passed, no block runs past that
  instant, and the pump runs again at it. This closes the gap in which
  SDL has called its watchers and has not queued the event yet (below).
  The settle is a deadline kept in `Idle`, not a property of one block:
  it survives a block that returns early (a stale run loop signal, a
  spurious return of the condition variable), a break on the `wake`
  level, and the end of the wait call (a zero timeout).

An SDL event pushed from another thread is the one case that is not ours
to make exact. SDL calls its watchers before it queues the event
(SDL_events.c:1839, then 1844), and gives no hook after. The watch sets
the `pump` level; the settle block covers a pusher that is between the two
steps. A pusher preempted there for longer than `PUMP_SETTLE` leaves its
event to the next timeout. The exact fix is a wait in SDL's UIKit driver.

Prior art: winit's UIKit and AppKit backends wake their loop with a
`CFRunLoopSource` that is signalled, then `CFRunLoopWakeUp` (not re-read
for this plan; check it with Apple's pages at step 2). SDL's Cocoa driver
does the equal with a posted application event
(SDL_cocoaevents.m:654-669). A level beside the signal is the usual form
of an eventfd or a condition variable.

## Decisions

Approved by the maintainer, 2026-12-23:

1. ore blocks the pump itself wherever SDL has no real wait. Three ways to
   block: SDL's wait, the main run loop (iOS), a parked thread.
2. On iOS the wake is a version 0 `CFRunLoopSource` on the main run loop,
   in the common modes. The wait blocks in the default mode.
3. Where ore blocks, a `Waker` wake sets the `wake` level and unblocks.
4. The main-thread bridge sets the `pump` level where ore blocks. The
   callback runs inside the wait and the wait goes on, as where SDL waits.
5. An event watch tells the pump of every event SDL pushes, where ore
   blocks (hardware keyboard and mouse events from SDL's dispatch queues
   on iOS, camera events from its camera thread).
6. ore reads the pads: `SDL_AUTO_UPDATE_JOYSTICKS` is off and ore calls
   SDL's joystick update once per pump turn, on every platform.
7. The visible change for pads, accepted on 2026-12-23 and corrected by
   the review (the corrected text needs the maintainer's word, Open
   questions, 2).
8. The windowless case is fixed here, not filed.
9. The activity's stop of a windowless run wakes that run's pump.

Decided after the first review (the coordinator's, on the reviewer's
evidence; the maintainer reads them once and can overturn any):

10. The `wake` level is cleared before the in-wait drains, not after
    (finding 1: a facility's change queued between the drain and the
    clear was lost until the next timeout).
11. Which block a wait uses is decided from what SDL can do, not from a
    host flag (findings 5 and 6). No `PlatformConfig` field.
12. A press is never lost between two updates: the pad table latches a
    button's down event until the next snapshot (finding 3). A wait lasts
    at most one refresh period while a physical pad is open, also under a
    cadence hold. The pad snapshot goes out ahead of the frame signal of
    the same loop turn (found while checking finding 3:
    `alloy/src/app.rs` sends `FrameRendered` in the present drain and the
    snapshot after the events, so a frame would always be built on the
    pad state of the turn before).
13. An SDL event pushed from another thread uses the `pump` level and the
    settle block (finding 9), where the first draft let the wait return
    empty and accepted a longer gap.
14. `Platform::init` returns `Err` when the run loop source cannot be
    made (finding 11). No second, untested iOS path.
15. The lattice tests that this item adds take the test lock that is
    there (`platform_lock` in `lattice/src/tests/wake.rs`). The race of
    those tests on the stop flag (finding 8) was fixed on `main` before
    the lane started, and its backlog item is gone; nothing to fold in.

Decided on the tablet's before read (2026-12-24, the coordinator's, on a
measurement; the maintainer reads it once and can overturn it):

16. The whole stop path of a windowless run is signalled, not polled. The
    read: an app opened during a background run waits 113 to 221 ms for
    the run's end (median 198), not "up to 100 ms" as decision 9 assumed.
    The pump's 100 ms poll is the spread; under it sit the watchdog's
    16 ms poll of the stop, the engine loop's 16 ms tick on the cut, and
    the end of the run joining a watchdog that sleeps a fixed
    `IN_FLIGHT_REPORT_WAIT` (100 ms) although the engine has reported and
    ended. Decision 9 alone would leave about 110 to 130 ms. The same
    pattern as the rest of this item, on the same path.

Decided after the code review (2026-12-24, a fresh reviewer on the whole
diff; the coordinator's, on the reviewer's evidence):

17. The back edge is "a latched back press, or the rise of the level, but
    a press the level already reported is not reported again by its late
    down event". The level and the event are two channels: SDL sets the
    button's level first and pushes the event after, on Android from the
    Java thread, so the two can land in different pump turns, and the
    first form of the latch gave two back requests for one press. The
    latch also takes the back button's up events to know when a press
    is over. The rule in one line: a back press is in progress from its
    first sign (a down event or the level's rise) to its up event, and
    gives one edge. That also covers a mapped pad on Android, which sends
    two down events for one press (the gamepad's and the raw joystick's)
    that the pump's drain can split over two turns.
18. The stop slot's wake is called under the slot's lock, so the host
    cannot drop its platform while another thread is inside the wake.
19. The run loop back end is two halves made in a pair: the signal half
    (`Send + Sync`, the two thread-safe calls only) is shared, the
    blocking half is held by `Idle` and is not `Send`.
20. Where SDL's own wait is in use, a pushed SDL event raises no level
    (the levels are not read there): one lock per wake is saved on the
    present path.
21. The three sibling waker slots in ore recover from a poisoned lock as
    the new one does (one lock-poison policy).

22. One rule chooses the block for both waits, and the window holds the
    choice: SDL's wait while a window on a driver with a wait is alive (a
    guard in the `Window` sets the flag and clears it when the window is
    dropped), ore's block otherwise. The first form passed the choice as
    an argument per wait, so a windowless wait on a platform with such a
    window used ore's block while the wakers, following the flag, raised
    no level.

Decided on the simulator read (2026-12-24, on a measurement):

23. The run loop block is bounded by a run loop timer of ore's own, and
    its `CFRunLoopRunInMode` call has no limit. The first form passed the
    remaining time to the call; CoreFoundation then makes a dispatch
    timer on a workqueue thread for every such call and fires or cancels
    it there, once per pump turn. Read back to back in the simulator, the
    change takes the process from about 1,670 context switches a second
    at rest to about 1,340, and the workqueue threads' samples down by
    two thirds. What remains there is SDL's own pump, which runs the loop
    twice per turn with a short finite interval
    (okf/upstream/sdl-uikit-no-event-wait.md).

Open, for the maintainer (Open questions, 1):

- A SIGINT or SIGTERM in a windowless desktop run is seen within
  `PUMP_WAIT`, 100 ms, where SDL's poll saw it within 1 ms.

Rejected:

- SDL's main callbacks on iOS: SDL drives them from a `CADisplayLink` it
  never pauses (src/main/ios/SDL_sysmain_callbacks.m:45), so the loop
  still turns every refresh, and alloy's loop would be inverted for one
  platform.
- One `CADisplayLink` shared by the wait and a pacer: pacing needs none
  (300 frames in 5.0 s without one, ios-target step 4). The display vsync
  source of ios-target step 7 runs its link on a thread of its own, as the
  Choreographer does.
- `CFRunLoopStop` as the wake: a stop that arrives outside the wait could
  land on UIKit's own run of the loop.
- Mirroring SDL's 1 ms cap while a pad is open; a pad thread at 1 ms.
- A patch to SDL's UIKit driver: SDL takes no AI-written contributions.
  An `okf/upstream/` note holds the facts (step 7).

## Design

### The types (`ore/src/platform/idle.rs`, new; not on Android)

Names can change in review; the split may not.

- `Wake`: the half any thread holds. `Send + Sync`.
  - `wake()`: sets `wake`, unblocks.
  - `pump()`: sets `pump`, unblocks.
  - `event_pushed()`: the watch's rule. Off the pump thread: `pump()`. On
    the pump thread while the block runs (a callout of the run loop):
    unblock only; the same thread queues the event, if SDL queues it at
    all, before the block returns. On the pump thread otherwise: nothing;
    the next pump finds the event. `Wake` holds the pump thread's id for
    this. SDL never queues the app lifecycle events and `LOW_MEMORY`
    (watchers only): for those the unblock costs one pump turn and the
    wait goes on. A lifecycle transition does not end the wait on its
    own; it reaches the host through `on_lifecycle`, and alloy wakes
    itself for the return to the foreground.
- `Idle`: the half the pump thread holds. Not `Send`
  (`PhantomData<*const ()>`), bound to the thread that made it.
  - `Idle::new() -> Result<Idle, String>`.
  - `wake_handle() -> Wake`.
  - `wait(&self, timeout: Duration, pump: impl FnMut() -> bool)`: the loop
    below. `pump` pumps SDL once and answers whether SDL has an event.

```
deadline = now + timeout
loop {
  if settle_until has passed: settle_until = none   // this pump is the settle pump
  if take the pump level: settle_until = now + PUMP_SETTLE
  has_events = pump()
  if has_events: settle_until = none
  if has_events or the wake level is set: break
  if now >= deadline: break
  block(until min(deadline, settle_until))
        // at once while a level is set; else until an unblock, a
        // handled source, or the instant
}
clear the wake level
```

`settle_until` is a field of `Idle` and outlives the call.

`pump` is a closure so that the unit tests run the loop with no SDL.

Two private back ends behind `Idle`, no trait:

- **Run loop** (`target_os = "ios"`; also compiled for the macOS unit
  tests, beside the parked one that macOS really uses).
  `objc2-core-foundation`: the run loop is `CFRunLoop::current()` of the
  binding thread, the source a version 0 `CFRunLoopSource` with a perform
  callback that does nothing, added in `kCFRunLoopCommonModes`. Unblock:
  `source.signal()`, then `run_loop.wake_up()`. `block`: return if a
  level is set, else
  `CFRunLoop::run_in_mode(kCFRunLoopDefaultMode, NO_LIMIT, true)`; every
  result means "check again". The block is bounded by a run loop timer of
  ore's own, in the common modes as the source is and parked far ahead,
  whose fire date a block with a deadline sets and parks again after, and
  whose fire signals the source. The common modes are a measured choice:
  with the timer in the default mode alone the client made about 7% more
  context switches at rest (Findings). The run has no limit of its own because CoreFoundation
  bounds a run with a finite interval by a dispatch timer on a global
  queue, made and cancelled once per run, which fires or is released on a
  workqueue thread. The source and the timer are removed on drop. The crate
  does not mark `CFRunLoop` and `CFRunLoopSource` thread safe
  (src/thread_safety.rs:204-208, "uncertain"), so `Wake` is `Send + Sync`
  by an `unsafe impl` of ours. Its `SAFETY:` line quotes Apple's
  Threading Programming Guide, "Thread Safety and Run Loop Objects" (read
  2026-12-24): "The functions in Core Foundation are generally
  thread-safe and can be called from any thread." `Wake` reaches
  `CFRunLoopSourceSignal` and `CFRunLoopWakeUp` and nothing else. The
  page of `CFRunLoopSourceSignal` gives the pair: "After signaling a
  version 0 source, you need to call CFRunLoopWakeUp on one of the run
  loops in which the source is registered to get the source handled
  immediately."
- **Parked** (every other target but Android). The levels under a `Mutex`
  and a `Condvar`. Unblock: lock, set, `notify_one`. `block`: under the
  lock, return when a level is set, else `wait_timeout`. Poison:
  `into_inner`.

### The platform (`ore/src/platform.rs`)

- `Platform::init` makes the `Idle` (not on Android). An `Idle` that
  cannot be made is an `Err`.
- Which block a wait uses:

  | Wait | Target | Block |
  |---|---|---|
  | either | Android | SDL |
  | either | iOS | ore: run loop |
  | either, a window alive on a driver that has a wait | others | SDL |
  | either, no window, or a window on any other driver | others | ore: parked |

  "Has a wait" is the name `SDL_GetCurrentVideoDriver` gives, against a
  named list (`cocoa`, `wayland`, `x11`, `windows`), read from the pinned
  SDL's driver tables. `open_window` decides it once, stores it in a flag
  the `Waker` shares, and logs the block in force with the driver's name.
  The window holds the flag through a guard (`idle::SdlWaitGuard`), which
  clears it when the window goes.
  The list is re-read at every SDL bump: a line in
  `.github/TOOLCHAIN.md` beside the SDL pin says so. An unknown driver
  takes ore's block, which loses nothing on any driver; a driver that
  reads its input in its pump (kmsdrm's evdev, not a target of ours) is
  then read once per wait, and the log line says which block is in
  force. Read at step 3: whether the Wayland or the X11 wait can answer
  -1 in normal use, in which case SDL falls to its 1 ms loop
  (SDL_events.c:1796-1799) behind a driver the list calls good.
- `Waker` (off Android): the SDL event sender, a `Wake`, and the shared
  "SDL waits" flag. `wake()` sets the level and unblocks, and pushes the
  SDL event too while SDL waits. `open_window`, when it sets the flag,
  pushes one event itself if the `wake` level is set, so a wake raised
  just before the switch is not lost. The order is what closes that race,
  and both sites say so in a comment: the waker sets the level first and
  reads the flag second; `open_window` sets the flag first and reads the
  level second; both sequentially consistent, so at least one side sees
  the other. While SDL waits nobody clears the `wake` level: it stays
  set, and nothing reads it. On Android the `Waker` is the event sender,
  as today.
- `pub(crate) Waker::pump_queued()`: sets the `pump` level and unblocks;
  nothing where SDL waits, which wakes itself for a queued callback.
- One private `block(&mut self, timeout) -> Option<Event>` that `wait` and
  `wait_windowless` both call in place of `wait_event_timeout_ms`:
  - SDL's block: `wait_event_timeout_ms`, as today.
  - ore's block: `idle.wait(timeout, pump)`, then `None`; the existing
    `poll_iter` drain takes the events. `pump` is
    `EventPump::pump_events()` (the public `SDL_PumpEvents`, which pushes
    no poll sentinel) and `SDL_HasEvents` over the whole range (no
    wrapper in the sdl3 crate, so through `sdl3::sys`).
  - A zero timeout does not block; on ore's path it still runs one turn
    of the loop, so the level is cleared in one place.
- The event watch (off Android, for the platform's life):
  `SDL_AddEventWatch` in `init` with a leaked `Wake` as userdata,
  `SDL_RemoveEventWatch` and the reclaim in `Drop`. It calls
  `event_pushed()` and returns true. It takes no SDL lock and never
  blocks, so it is safe inside the lifecycle watcher's 400 ms wait. SDL
  skips watchers for the poll sentinel.
- `Platform::init` sets `SDL_AUTO_UPDATE_JOYSTICKS` to `0`, with the
  reason in the comment.
- `wait` caps its timeout at one refresh period of the window's display
  while a physical pad is open (the watch already tracks the rate), on
  SDL's block and on ore's. This is mechanism, the rate at which the pads
  are read, not a policy an app reasons about: no knob. The surface
  review can overturn that.

### The bridge (`ore/src/main_thread.rs`)

`main_thread::set_waker(waker)`, the pattern of `redraw`, `touch`,
`availability` and `permission`, set in `Platform::init`. After
`SDL_RunOnMainThread` took a call from another thread, `run` calls
`waker.pump_queued()`. The callback runs in the next pump, at once, and
the wait goes on.

### The pads (`ore/src/gamepad.rs`, `alloy/src/app.rs`)

- `Gamepads::update(&self)`: `JoystickSubsystem::update()` of the sdl3
  crate when the table has SDL's subsystems, nothing on a synthetic
  table. The platform's `wait` calls it once, after the block and before
  the drain, so the events it pushes come out of the same call. The update
  also runs every driver's `Detect` (SDL_joystick.c:2745-2828), so hot
  plug still works, and the rumble expiry (ore uses no rumble).
- The press latch. Today the snapshot and the back edge read the pad's
  level when they are taken, and `handle_event` only marks the table
  dirty. With one update per turn, a down and an up that come out of one
  update would read "released". `handle_event` records each button's down
  event (the gamepad button events for a mapped pad, the joystick button
  and hat events for a raw one). The next snapshot reports a latched
  button pressed even when its level is up again, and the table stays
  dirty so the released state follows in the next turn. The back edge
  fires on a latched back press. On Android the latch also takes the
  joystick button-down of `RAW_BACK_INDEX` on a mapped pad, for the back
  edge only and not for the snapshot: a TV remote's mapping can lack the
  back entry, which is why `take_back_edge` reads that raw button today.
  The mute clears the latch. The latch is
  a plain type with unit tests of its own. Axes stay level-read.
- alloy sends the pad snapshot and the back edge right after
  `platform.wait` returns (the mute applied first), ahead of the present
  drain that sends `FrameRendered`. The `AlloyCommand::Gamepad` path is
  unchanged.

### The windowless stop (`lattice/src/wake.rs`, `windowless_host.rs`)

`wake.rs` gets a slot beside `WINDOWLESS_STOP`: an
`Arc<dyn Fn() + Send + Sync>`, set by the windowless host to its
platform's wake for the length of its run and cleared at its end.
`request_windowless_stop` sets the flag, then calls the slot. The host
reads the flag once after it set the slot and before its first wait, so a
stop that came in between is not slept through. `PUMP_WAIT` stays: it is
the bound for what has no wake (SDL's signal flag and SDL's other work
that runs only in the pump) and it times `ENGINE_STOP_WAIT`. Its doc says
so.

The rest of the path (decision 16), all in `windowless_host.rs`:

- The watchdog waits, it does not sleep. One wait covers its three
  reasons to act: the stop, the deadline, the run being over. The host
  signals it when it sets the stop, and the run's end signals it when it
  sets `over`. A `Mutex` and a `Condvar` (poison: `into_inner`), with the
  deadline as the wait's timeout; no `HOOK_TIMER_PUMP` poll.
- After a cut the watchdog still gives the engine `IN_FLIGHT_REPORT_WAIT`
  before it interrupts the JS: that bound is for JS that never yields.
  But it waits on the same condition, so a run that is over ends the
  wait at once and the join at the run's end does not sleep.
- The engine loop learns of the cut by a notification from the watchdog
  (a `tokio::sync::Notify` beside the `cut` value), not at its next
  16 ms tick. The tick stays for what it also reads (`exited`).
- What must not change: the outcome of every run (Ended, Stopped,
  Deadline, Exited, Failed), the in-flight report and its log lines, the
  interrupt of JS that never yields after the report wait.

### Behaviour that changes

- Pads, on a driver SDL polls (the desktops, iOS, and a pad SDL takes
  through HIDAPI on Android, which the Android build compiles in:
  `SDL_build_config_android.h:152`): the first input after the app was at
  rest can land up to one refresh period later. Pads on Android's own
  driver are not affected: `ANDROID_JoystickUpdate` is empty and their
  events are pushed from Java.
- Pads, on a driver that reads state and keeps no history: a press
  shorter than one refresh period can be missed, where today the bound is
  1 ms. By the reviewer's read of the source these are XInput on Windows
  (SDL_xinputjoystick.c:393), IOKit on macOS and MFi on iOS; the Windows
  raw input, GameInput and WGI drivers and the Linux evdev read loop were
  not read. Step 5 reads them all and writes the list into Findings. A
  driver that queues its reports (evdev, HIDAPI) loses nothing: the
  latch.
- With frames running, the frame is built on the pad state read in its
  own loop turn (decision 12).
- A quit signal in a windowless desktop run: within 100 ms in place of
  1 ms (Open questions, 1). The same bound holds for SDL's other work
  that runs only in its pump (audio and camera device changes).
- An app opened during a background run on Android no longer waits up to
  100 ms for that run to notice the stop.

### Known limits

- An SDL event pushed from another thread by a pusher that is preempted
  between SDL's watchers and its queue for longer than `PUMP_SETTLE`: at
  the next timeout.
- SDL's own off-thread `SDL_RunOnMainThread` (its audio-device-gone
  callback, the UIKit message box) has no wake: it runs at the next pump.
- The block is in the default mode. Sources of UIKit's tracking mode run
  in SDL's pump, once per turn. The runtime has no view that scrolls in
  this process. A callout that runs the loop itself inside ore's block
  would consume the signal; none exists in SDL or ore. Both are read with
  the first controller ore presents in this process (ios-target step 7).
- A callout inside the run loop block that itself runs the loop, in the
  default mode or in another common mode (a nested run from a timer, an
  observer or a block; UIKit's tracking mode), can perform the source or
  take the timer's fire; the outer run then has no bound of its
  own until another source is handled. Nothing in SDL or ore nests such a
  run, and the same has always held for a wake, whose levels are read
  only before the block.

- SDL's HIDAPI layer keeps a bounded queue of reports and drops the
  oldest: 64 on Windows, 30 on macOS, 16 on Android (Findings). At one
  update per refresh a pad that reports at 1000 Hz overruns Android's 16.
  The newest reports stay, so the state is right; a press that lies whole
  inside the dropped reports, a few milliseconds long, is lost.

Each is bounded by the wait's timeout.

## Placement

ore: the idle types, the watch, the driver list, the bridge's waker, the
pad update and latch. They reach the OS (CoreFoundation) and SDL. alloy:
the order of two sends in its loop, which is the scene's frame timing.
lattice: the stop slot, which is how an app is hosted. flux and forge do
not change (neither holds a `Waker`).

## Dependencies

No new crate. `objc2-core-foundation` `=0.3.2`:

- an iOS dependency of ore, not optional and not behind `window`, with
  the features `CFRunLoop` and `CFDate`;
- a macOS dev-dependency of ore with the same features, for the run loop
  back end's unit tests (CI's macOS job runs `cargo test -p ore` without
  `window`, where today's optional macOS entry is off).

## Steps

One lane, one worktree, branched from `main` after
[platform-cfg-remainder-outside-ore](platform-cfg-remainder-outside-ore.md)
has landed: that work is in the tree now and touches ore and
`platform-layering.md`.

1. `idle.rs` with the parked back end, the loop and its unit tests.
2. The run loop back end and its tests (macOS, on the Mac mini). The Mac
   mini was in use on 2026-12-24: the code is written with the rest and
   stays uncompiled until the Mac is free; the lane does not merge before
   that.
3. `platform.rs`: the `Idle`, the driver decision in `open_window`, the
   `Waker`, `block`, the watch. The windowless integration test.
4. `main_thread.rs`: the waker and `pump_queued`. Check whether any path
   of the stepped or the render host reaches the real bridge from another
   thread: nothing pumps SDL there, so such a call would stay queued. If
   one does, it is the same fault and is fixed here (the stepped loop
   pumps).
5. The pads: the hint, `Gamepads::update`, the latch, the cap in `wait`,
   alloy's send order, the pad integration test. Read each pad driver of
   the targets for "queues its reports" or "reads state" (Findings).
6. lattice: the stop slot, the flag read before the first wait, the
   signalled stop path of decision 16.
7. The words:
   - ore: the docs of `platform.rs` (module, `Waker`, `wait`,
     `wait_windowless`), `main_thread.rs` ("1 ms poll with no window"),
     `gamepad.rs` (the table, `take_back_edge`), `redraw.rs:18`,
     `touch.rs:45`, `window/reported_scale.rs:27` (a waker that "pushes an
     event"), `lifecycle/ios.rs:39-43` (it calls `SDL_RunOnMainThread` an
     event push that waits on the watch-list mutex; it is neither),
     `ore/CLAUDE.md` "Threads".
   - alloy: `gpu_gate.rs:312-319`, `raster/frame.rs:393-398`,
     `app.rs:263-265` and `488-493`, `vsync.rs:51`, and the snapshot's
     comment.
   - `docs/architecture/index.md:78`; `packages/core/AGENTS.md` where it
     describes pad state.
   - `okf/design/platform-layering.md`: the pump, and in "The main-thread
     bridge" only the "polls every 1 ms" line.
   - `okf/upstream/sdl-uikit-no-event-wait.md`: the facts, status
     `unfiled`, no patch text.
   - `.github/TOOLCHAIN.md`: the driver list beside the SDL pin.
   - ios-target: its "Open" entry and its order of work.
8. The reads (below), written into Findings as they are taken.

## Tests

Each test is planted once: break what it guards, see it fail.

Unit, `ore/src/tests/idle.rs`, every desktop target:

- A wake before the wait: it returns at once.
- A wake from another thread during a long wait: it returns well inside
  the timeout.
- No wake: it returns at the timeout, and `pump` ran a bounded number of
  times.
- `pump` reports an event on its second call: the wait returns then.
- Many wakes: one return, then the next wait blocks.
- A wake raised inside `pump` ends that wait and is cleared by it (its
  message is drained by this call); a wake raised after the wait returned
  keeps the level, and the next wait returns at once.
- A `pump` level from another thread during a long wait: `pump` runs
  again at once, once more within `PUMP_SETTLE`, and the wait goes on to
  its timeout.
- A `pump` level raised while `pump` runs: the block returns at once and
  `pump` runs once more.
- The settle survives: a block that returns early with no level set, and
  a zero-timeout wait with the `pump` level set, are each followed by a
  wait whose first block ends at the settle instant, not at the timeout.
- `event_pushed` on the pump thread outside the block sets no level.
- Run loop back end (macOS): `pump` runs the loop once in the default
  mode after a wake, and after a `pump` level (SDL's pump consuming the
  signal); the wait still acts on the level.

Unit, the press latch (`ore/src/tests/gamepad.rs`): a down and an up in
one batch give one pressed snapshot, then a released one; the back edge
fires once; the mute clears it.

Integration, `ore/tests/pump_wait.rs`, no `window` feature, so it runs in
`cargo test -p ore` on the three desktop CI jobs
(`.github/workflows/ci.yml:171-173`). `harness = false` and the cases in
sequence, each with a platform of its own: a process holds one platform
at a time. `Platform::init`, then `wait_windowless` with a long timeout,
from threads:

- `Waker::wake` ends it early.
- An SDL event pushed from a thread ends it early (the watch).
- A bridged call runs promptly and the wait goes on to its timeout.
- An availability change ends it early and comes out of that call
  (finding 1). The trigger must be public, since the test links ore from
  outside: `video_codec::report_encoder`, the call forge sets the
  video-encode fact with. The implementer confirms it queues a change on
  a CI box.

Integration, `ore/tests/pad_update.rs`, the `window` feature,
`harness = false` (SDL video starts on the main thread on macOS), a
headless window, SDL's virtual joysticks (`SDL_AttachVirtualJoystick`):
a mapped one and a raw one (an arcade stick, for which SDL keeps no
mapping). Its cases: the pad opens from its Added event and a button set
on it shows after one wait (without `Gamepads::update` it fails); a press
and a release inside one wait show pressed once, then released, on the
mapped pad, the raw pad and the hat; a back press the level already
reported gives one edge, and a short re-press a second; nothing is
latched while muted; a pad removed with a press latched leaves nothing to
the next pad in its slot; with a pad open, waits end at the refresh
period (three waits that returned nothing and lasted one period, so a
probe's wake cannot stand in for the cap). CI runs it without a step of its own: the Linux job's
workspace test step builds ore with `window` (feature unification), which
meets the test's `required-features`, and that step already runs alloy's
offscreen GL tests.

lattice, for decision 16 (`tests/windowless.rs`): a run that is stopped
while its JS is idle ends well inside `IN_FLIGHT_REPORT_WAIT` (today it
cannot: the join sleeps); a run whose JS never yields is still
interrupted after the report wait; a run that reaches its deadline still
ends `Deadline`. Plant: put the fixed sleep back, see the first one fail.

lattice (`tests/wake.rs`, `tests/windowless.rs`), each under the
`platform_lock` that is there: a stop request calls the slot
once (the slot is a closure, so the test counts); an empty slot is a
no-op; a stop set before the host's first wait is seen before that wait.
The last one is asserted by structure (the host's stop is set when the
first `wait_windowless` is called, seen through a counter or a hook), not
by elapsed time: the engine thread's start alone can pass 100 ms in a
debug build.

Existing: `cargo test -p ore`, `cargo test -p lattice --features go`,
`cargo test -p flux --lib --features gui`, `bun run sol test`. The last
does not go through `wait` (the stepped host), so it guards nothing of
this item but the pad table. Never `make test`.

Second desktop OS before the final review: the ore tests on Windows and
on macOS.

## Reads (release builds, before and after)

The counter is the pump thread's voluntary context switches over 10 s at
rest (`/proc/<pid>/task/<tid>/status`; on the Mac,
`top -stats pid,cpu,idlew`). It does not depend on the profile; CPU
figures are release only.

| Read | Where | Expect before | Expect after |
|---|---|---|---|
| Client at rest, no pad | Linux desktop | about the refresh rate | the same |
| A window, a pad open, at rest | Linux desktop | about 1000/s | about the refresh rate |
| Windowless run | Linux desktop | about 1000/s | about 10/s |
| Client at rest, the remote as pad | the TV | about 1000/s | about the refresh rate |
| Client at rest | iOS simulator, Mac mini | about 1000/s, 12% | about the refresh rate |

The pad read on the desktop: the dev tools' synthetic pads open no SDL
joystick, so they do not show the fault, and `/dev/uinput` is root only
here. A scratch probe (not checked in) opens a window, attaches SDL's
virtual joystick and waits as the main loop does. A real pad replaces it
if the maintainer has one at hand.

Function, on the same runs:

- Desktop: a dev push at rest, a bridged call at rest (clipboard read),
  quit.
- TV: the remote navigates, the back edge works, the pad shows after a
  cold start.
- Android (the tablet): the app opened during a background run; the time
  from the activity's yield line to the run's end line, 12 trials, before
  and after. Before: 113 to 221 ms, median 198. After, with decisions 9
  and 16: the engine's teardown alone, expected well under 50 ms.
- iOS simulator: 300 frames in 5 s while animating, the lifecycle
  sequence of ios-target step 6 (the transitions now arrive inside our
  block), a dev push at rest, a forced context loss (`/gpu?lose=1`).
- Windowless desktop: a wake run ends with its outcome; a SIGTERM stops
  it.

Not verifiable now:

- A real touch ending the block (the headless simulator cannot be
  touched; no iPhone).
- A real pad on Windows and on iOS at one update per turn.
- A HIDAPI pad on Android.

## Devices

- The Mac mini, about two hours, nobody present.
- The TV, about half an hour, on the maintainer's word that it is free.
- The tablet or the phone, about half an hour, on the same word.
- The Windows PC for the ore tests, a few minutes.

## Open questions

Answered by the maintainer on 2026-12-24: 1, keep the 100 ms; 2, the
corrected pad change is accepted. 3 stays a look to take.

1. (Measured after the maintainer's answer, 2026-12-24: with the
   signalled stop path the run is gone 13 to 96 ms after a SIGTERM,
   median 40; before the lane it took 105 to 123 ms, because the old
   stop path slept a fixed 100 ms. The 100 ms bound is real, and a quit
   signal still ends the run sooner than before in every trial.)
   The quit signal in a windowless desktop run: 100 ms, or at once. SDL's
   handler only sets a flag that its pump reads (SDL_quit.c:37-57). But
   SDL installs it without `SA_RESTART` (SDL_quit.c:73-87) and its
   Wayland and X11 waits return on the interrupted call
   (SDL_waylandevents.c:559-580, SDL_x11events.c:2377), so with a window
   on Linux a signal that lands on the main thread ends the wait at
   once. The parked block does not return on a signal. The exact fix is
   a thread that waits on SIGINT and SIGTERM and sets the `pump` level
   (signal-hook is ore's already; its `iterator` feature is off), a
   console handler on Windows, and their order against SDL's own
   handlers. Recommendation: keep the 100 ms, on cost alone: it is the
   last 100 ms of a background run that a signal is ending, against new
   signal machinery on two platforms. It is a 100-fold change in one
   host, so it needs the maintainer's word either way.
2. The corrected pad change (decision 7, "Behaviour that changes"). What
   was approved: the first input from rest one frame later on polled
   drivers, Android not affected. What is true: Android pads that SDL
   takes through HIDAPI are polled too; and on a driver that reads state
   with no history (XInput on Windows, IOKit on macOS, MFi on iOS, by
   the source), a press shorter than one refresh period can be
   missed, where the bound is 1 ms today. Recommendation: accept. One
   sample per refresh is what the Web Gamepad API and the engines that
   sample pads per frame give, the cap in `wait` keeps it at the display's
   rate also when the app's frames are slow, and the latch keeps every
   press a driver reports.
3. A physical pad on the desktop, on Windows and on Android (a HIDAPI
   one). The virtual joystick covers the counter and the update path. A
   real press from rest and a fast tap are looks only the maintainer can
   take. Recommendation: take them once, with the TV look, where a pad is
   at hand; they do not gate the merge.

## Findings

Cut into [pump-wait-findings](../notes/pump-wait-findings.md).
