---
title: Run the app's JS with no window
description: "Push, alarms, background sync and media session start or keep the app's process without a window (on Android a receiver, service or worker, never the activity), and the app's JS must run there. The 2026-12-07 probe found SDL loads and initializes with no activity after SDL.setupJNI(), and that one process holds one SDL pump. Decided: a separate background entry (solidrt.background) runs in a flux engine of its own on every wake; one ore::Platform per process, held by a lease; with no host the windowless host makes it (Android SolidRTReceiver, solidrt --windowless), under the GUI host the engine uses the live one and the window gets a wake notification."
created: 2026-12-07
---

# Run the app's JS with no window

Step 4 of okf/design/platform-layering.md ("Migration"). Push, alarms,
background sync and media session all wait on it: each one hands the app
an event in a process the OS started or kept without a window. On Android
that process starts in a receiver, a service or a worker, not in
`SolidRTActivity`. Desktop has no OS cold start for these. There the run
mode is the same binary started with no window, and each feature states
its desktop contract on its own.

It does not wait on the rest of step 3 (forge's OS modules). The one
overlap is `ore::android::with_activity`, below.

## What the probe found (2026-12-07)

A throwaway APK (the dev player, its own app id) with a broadcast
receiver and a small C library over the player's `libSDL3.so` (SDL
3.4.22), started by an explicit broadcast into a force-stopped process,
so no activity ran. Samsung SM-T500, Android 12. Each step ran in a cold
process.

| Step | No activity |
|---|---|
| `System.loadLibrary("SDL3")`, `"main"` | loads (`JNI_OnLoad` only registers natives) |
| Any SDL JNI call before `SDL.setupJNI()`, `SDL_GetAndroidActivity` included | aborts the process (null `jclass`) |
| `SDL.setupJNI()` (static, from the receiver's thread) | works; marks SDL ready |
| `SDL_Init`, events, sensor, audio, camera, video | initialize |
| Opening the default playback device, playing 200 ms | works |
| The pump and `SDL_RunOnMainThread` (events only, no window) | the callback runs on the pumping thread, 0.2 to 1.2 ms after it is queued |
| `SDL_GetPreferredLocales` | works |
| Our own JNI with the application context (`getFilesDir`) | works |
| `SDL_GetAndroidActivity` after `setupJNI` | null |
| `SDL_GetPrefPath` | fails cleanly ("Couldn't get Android context!") |
| `SDL_OpenURL` | returns false |
| `SDL_GetPowerInfo` | aborts (`registerReceiver` on a null context) |
| Joystick or gamepad init | aborts (a file read through the APK assets needs the context) |
| Haptic init | initializes, then aborts on first poll (`SDL.initialize()` makes the Java handler, and it was not called) |

Both process orders:

- **The receiver first, then the activity**, after the receiver's SDL
  thread had ended: the activity reused the process and ran normally
  (window, GL, first frame).
- **The activity first, then a receiver** that pumps on its own thread:
  the receiver's thread is not SDL's main thread (`SDL_IsMainThread` is
  false; the video thread is the main thread once video is up), yet a
  callback queued with `SDL_RunOnMainThread` ran on the receiver's
  thread. The event queue is process-wide too, so two pumps would take
  each other's events. A second `SDL.setupJNI()` under the running
  activity did not crash, but it replaces SDL's lifecycle mutexes while
  the activity uses them.

So the windowless start does not need to avoid SDL. Every helper that asks
SDL for the context has to go through ore with the application context,
and **one process holds one pump**.

## What it involves

- **Java entry points** beside `SolidRTActivity`, in the stock runner:
  a receiver, a service and a worker base. Each one loads the libraries,
  calls `SDL.setupJNI()` once per process (never a second time under a
  running activity), and hands the application context to native. The
  vendored SDL files stay untouched.
- **The Android context in ore.** `init_context` publishes the
  application context in ndk-context, not the activity: a windowless
  process has no activity, and ndk-context takes one publish per process.
  `with_activity` splits: a `with_context` for what needs any `Context`
  (content providers, locale, haptics, the pref path) and an activity
  reach that answers the facility's `Unavailable` when there is no
  activity (dialogs, the share sheet, permission prompts). The helpers on
  `SolidRTActivity` that need only a context move to a class that takes
  one. forge's content providers are the only caller outside ore; they
  move into ore with this change (step 3 for that one module).
- **No context-bound SDL call in ore on Android.** `SDL_GetPowerInfo`
  goes through our own JNI (the `BATTERY_CHANGED` sticky intent on the
  application context). Gamepads, joysticks and haptics start only with
  the window part. The pref path comes from `getFilesDir`.
- **The windowless host in lattice**, beside the GUI, test and render
  hosts: ore's `Platform` without a window, the main-thread bridge, the
  app's JS, and no alloy. On desktop the same host runs from the binary
  with no window.
- **One pump per process.** The decision to take: what happens when the
  activity starts while the windowless host runs, and when an event
  arrives while the activity runs. Recommendation: the process holds one
  `ore::Platform` and one pump. An event that arrives while the GUI host
  runs goes to that host's JS, with no second host. The GUI host started
  while the windowless host runs takes the pump over after the windowless
  run ends, or the windowless host becomes the GUI host. Which of the two
  depends on whether the windowless run's JS is the app's main JS or a
  separate context (the web's answer is a service worker: a separate
  context). Decide that before any code.

## Done looks like

- A broadcast into a force-stopped app starts the app's JS with no
  window, runs a handler and ends, and the process neither aborts nor
  opens a window. That is testable with `am broadcast`, as the probe did.
- The activity started during and after a windowless run works, and
  events reach the GUI host's JS while the activity runs.
- No ore facility aborts with no activity: each one works or answers
  `Unavailable`.
- The desktop windowless host runs the same handler from the command
  line.
- The design doc's open question on the windowless Android start is
  answered from this item.

## Findings

- A flux event listener is a standing hold on its engine (the event bus
  keeps the loop alive while an event has listeners), so the background
  entry's own `on("wake")` would hold every run to its deadline. The
  windowless host evaluates the entry with `eval_module_or` and drops the
  `wake` listeners (`flux::clear_listeners`) once its top level has run:
  the run's one wake has reached them by then (sticky, at subscribe), and
  the run ends when the work the handler started is done. An entry that
  subscribes later (after a top-level await's continuation, from a
  callback) holds the run to its deadline again.
- The sdl3 crate refuses a second `register_custom_event` for a type in one
  process ("The same event type can not be registered twice"), so the
  second `Platform::init` of a process (a windowless run, then the GUI
  host; two windowless runs) failed. SDL's user event counter survives
  `SDL_Quit`, so ore registers its wake event once per process and later
  platforms reuse the id.
- `SDLActivity.onCreate` ends the process (`System.exit(0)`) when SDL's main
  finished earlier in the process and recreation is not allowed, so a GUI
  start after a finished activity always gets a fresh process; a windowless
  run in a surviving process only happens between a finish and the next
  launch.
- ore's audio subsystem init is once per process (a `OnceLock` in
  `audio.rs`, likewise the camera's start), but `SDL_Quit` between two
  platforms of one process takes the subsystem down: a second platform
  that opens audio after the first one used it would fail. Neither host
  path uses audio in the windowless run today; it matters once a
  background feature plays sound (pre-existing for any second platform in
  a process).
- `sol bundle --flux` kept only `flux:*` external, so a background entry
  (which imports `sol:events`) did not bundle; it now keeps every runtime
  scheme (`sol:`, `runtime:`) external, and such an import on the bare
  `flux` binary fails at load instead of at bundle time.
- `flux::in_flight` lists in-flight work only, not standing holds (a timer,
  a listener), so a run cut at its deadline by a `setInterval` logs no
  in-flight line; the outcome line says `Deadline`.
- Desktop (Linux, release, this machine): a windowless run of the example's
  bundled `.js` entry ends in about 0.5 s (exit 0), a `.solapp`'s bytecode
  entry in about 0.025 s; `exit()` ends a run in about 0.025 s, a throw in
  about 0.025 s (exit 1), a `setInterval` at `--deadline 2` in 2.1 s
  (exit 3).
- Back-to-back broadcasts (review, 2026-12-07): one receiver thread per
  broadcast serialized on the lease, so a second broadcast queued behind a
  run escaped the activity's yield (the stop was per run) and overran its
  own receiver budget. Decided: one windowless run at a time and none
  queued; a broadcast that arrives while one runs is refused (logged, the
  broadcast finished at once), since a queued run could only start with
  what is left of its own budget, counted from its receipt. The activity's
  stop is sticky until the GUI host takes the lease (a run that finds it
  set ends at once, `Stopped`, with no platform), and a quit from the pump
  stops only the run it reached. The budget passed to `nativeRun` is what
  is left at the run thread's start, and the host subtracts its wait for
  the lease.
- The GUI host holds the lease well before it registers its background
  entry (storage first, then the engine loop). A wake in that window is
  held and runs once the entry is registered (or is dropped, logged, when
  the app has none); a wake after the host's end is answered "no GUI host",
  so the receiver runs it windowless once the lease frees. A notification
  that arrives between two engines (a reload) waits for the next build.
- Device run (a 2020 Android 12 tablet, 2026-12-07): every block of the
  device test passed.
  - A cold broadcast into a force-stopped app ends in about half a second,
    of which under 0.2 s is the run itself (the rest is the process start).
  - Android delivers manifest-receiver broadcasts of one queue one after
    the other: a second plain broadcast waits for the first run to end and
    then gets its full budget. The refusal is only reached by a broadcast
    on the other queue (`am broadcast --receiver-foreground`).
  - The activity's yield took about 0.25 s, and the window came about
    1.2 s later in the warm process.
  - Back does not finish the activity (onStop only), and a real finish
    ends the process (SDL's main returning ends it), so a windowless run
    in a process that survived a finish does not occur on Android 12.
  - A GUI start in a process where a windowless run already ran calls
    `SDL.setupJNI()` a second time (SDLActivity.onCreate's own call, after
    the run ended, with no SDL user active): observed benign.
  - Several windowless runs in one surviving process work (a `Platform::init`
    per run).
  - A persisted content grant reaches the application context in a
    windowless run: a document the window picked reads there.
  - `feedback()` reports nothing back, and the example's log once said
    "played" for every call, also where `haptics` read `unavailable`; it now
    logs what `feedbackSupport()` says the device plays.
