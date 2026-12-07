---
title: What a process without a window does on Android and in SDL
description: Facts found while building the windowless run mode - a flux event listener holds its engine; SDL's custom event type and audio subsystem across two platforms in one process; SDLActivity ends a process whose main finished; Android serializes manifest-receiver broadcasts per queue; Back does not finish the activity; a second SDL.setupJNI after a run is benign; content grants reach the application context; run times on desktop and a 2020 Android 12 tablet.
created: 2026-12-07
---

# What a process without a window does on Android and in SDL

Found while building [windowless-run-mode](../done/windowless-run-mode.md).
The probe of SDL with no activity is in that record.

## flux

- A flux event listener is a standing hold on its engine: the event bus
  keeps the loop alive while an event has listeners. A background entry's
  own `on("wake")` would hold every run to its deadline, so the windowless
  host drops the `wake` listeners (`flux::clear_listeners`) once the
  entry's top level has run. An entry that subscribes later (after a
  top-level await's continuation, from a callback) holds the run to its
  deadline again.
- `flux::in_flight` lists in-flight work only, not standing holds (a
  timer, a listener). A run cut at its deadline by a `setInterval` logs no
  in-flight line; the outcome line says `Deadline`.

## SDL, two platforms in one process

- The sdl3 crate refuses a second `register_custom_event` for a type in
  one process ("The same event type can not be registered twice"). SDL's
  user event counter survives `SDL_Quit`, so ore registers its wake event
  once per process and later platforms reuse the id.
- ore's audio subsystem init is once per process (a `OnceLock` in
  `audio.rs`, likewise the camera's start), but `SDL_Quit` between two
  platforms takes the subsystem down. A second platform that opens audio
  after the first one used it fails. No windowless path uses audio today;
  it matters once a background feature plays sound.
- Several windowless runs in one surviving Android process work, with a
  `Platform::init` per run.

## Android process lifetime

- `SDLActivity.onCreate` ends the process (`System.exit(0)`) when SDL's
  main finished earlier in the process and recreation is not allowed, so
  a GUI start after a finished activity always gets a fresh process.
- Back does not finish the activity (onStop only), and a real finish ends
  the process (SDL's main returning ends it). So a windowless run in a
  process that survived a finish does not occur on Android 12.
- A GUI start in a process where a windowless run already ran calls
  `SDL.setupJNI()` a second time (SDLActivity.onCreate's own call, after
  the run ended, with no SDL user active): observed benign.
- Android delivers manifest-receiver broadcasts of one queue one after the
  other: a second plain broadcast waits for the first run to end and then
  gets its full budget. Only a broadcast on the other queue
  (`am broadcast --receiver-foreground`) arrives while a run is going.
- A persisted content grant reaches the application context in a
  windowless run: a document the window picked reads there.

## Run times

Desktop (Linux, release):

| Run | Time |
|---|---|
| A bundled `.js` entry | about 0.5 s, exit 0 |
| A `.solapp`'s bytecode entry | about 0.025 s |
| `exit()` | about 0.025 s |
| A throw | about 0.025 s, exit 1 |
| A `setInterval` at `--deadline 2` | 2.1 s, exit 3 |

A 2020 Android 12 tablet:

- A cold broadcast into a force-stopped app ends in about half a second,
  of which under 0.2 s is the run itself; the rest is the process start.
- The activity's yield of the lease took about 0.25 s, and the window came
  about 1.2 s later in the warm process.
