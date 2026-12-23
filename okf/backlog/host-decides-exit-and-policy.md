---
title: The host decides - no process exit or hidden policy inside the libraries
description: alloy exits the process at three sites against its own contract, flux's compile_source exits on a compile error, ore reads an environment variable to change set_size, forge's exit skips every teardown, and serve binds every interface by default; turn each into an error or event the host handles, and each hidden choice into an API knob with an observable.
created: 2026-12-19
---

# The host decides - no process exit or hidden policy inside the libraries

The rule: GUARDRAILS.md section 2, "The host decides" and "Nothing
implicit at the low levels". Findings from the crate reviews of 2026-12-10
in [okf/review/](../review/); each is cited as review and defect number.
The sites were spot-checked on 2026-12-19 and still stand.

## Findings

1. **alloy exits the process** (alloy 1, 10). `alloy/src/app.rs` documents
   that alloy never exits, yet three sites call `std::process::exit(1)`:
   after `PRESENT_FAILURE_EXIT_THRESHOLD` consecutive present failures
   (`raster/frame.rs`), when context recovery fails (`raster/mod.rs`), and
   in the panic hook after `stop_raster` (`app.rs`). Two failures a minute
   apart still count as consecutive. A compositor restart ends the app
   without its quit hook and without flushing its state.
2. **flux's `compile_source` exits** (flux D8). A `pub fn` of the library
   logs and exits on a compile or write error (`flux/src/lib.rs`), so a
   packer, the dev server or a test harness cannot report or recover.
3. **ore reads an environment variable for behaviour** (ore 12).
   `SOLIDRT_RESIZE_VIA_LIMITS` (`ore/src/window.rs`) changes `set_size`
   from the process environment. The observable (`SizeRequest::Forced`)
   exists; the knob does not. The hints `Platform::init` sets
   (touch-mouse separation, cursor DPI scaling, the headless audio driver)
   are the same kind of hidden choice.
4. **forge's `exit` runs no teardown** (forge 18). `forge/src/process.rs`
   ends the process with no destructors, so an sqlite transaction, a WebM
   writer mid-clip and the audio device stay as they are. The mixer's
   `close` and the recorder's `stop` exist for this.
5. **`serve()` binds `0.0.0.0` by default** (flux D7,
   `flux/src/forge_plugins/serve.rs`). An app that starts a local server
   for its own use is reachable by every peer on the network. For one
   known app the safe default is loopback, with `host: "0.0.0.0"` as the
   explicit knob and `server.host` as the observable.
6. **alloy reads an environment variable for behaviour** (found by the
   review of the parked items, 2026-12-19). `SOLIDRT_WINDOW_PATCH`
   (`alloy/src/raster/buffer_age.rs`) switches the window's partial repaint
   off, and okf/backlog/live-texture-content-damage.md documents it as the
   app's switch. `alloy/src/logging.rs` reads `SOLIDRT_LOG` for the log
   level the same way (found 2026-12-23);
   [app-runtime-config](app-runtime-config.md) plans the app's key for it.
7. **ore's cadences and deadlines have no knob, and thread placement no
   observable** (ore Missing 13, filed 2026-12-23). The power poll and the
   refresh safety net (`ore/src/platform/watch.rs`), the wheel step
   (`platform/translate.rs`), the portal and notification deadlines
   (`portal.rs`, `notify/linux.rs`) and the thread tiers (`threads.rs`)
   are constants an embedder cannot set. `threads::raise` returns nothing,
   so a host cannot tell what the OS granted: it is a debug log line.

## Done looks like

- No `std::process::exit` in alloy, ore, forge or the flux library. A fatal
  condition reaches the embedder as a typed error or event
  (`FrameOutput::Fatal`, an `AlloyEvent` with a reason), and lattice
  decides to exit.
- The present-failure threshold and its time window are embedder settings
  with the current values as defaults.
- `compile_source` returns `Result`, and `fluxc` exits.
- `SOLIDRT_RESIZE_VIA_LIMITS` is a `WindowConfig` field, and
  `SOLIDRT_WINDOW_PATCH` an alloy setting the embedder passes, with the docs
  that name it updated. The `Platform::init` hints are `PlatformConfig`
  fields with today's values as defaults. alloy takes its log level from
  the embedder, and no library crate reads the environment for behaviour.
- ore's cadences and deadlines are `PlatformConfig` fields with today's
  values as defaults, and `threads::raise` returns what the OS granted.
- A process exit through forge runs a shutdown hook first, so registered
  teardowns (mixer, recorder, sqlite) run.
- `serve()` binds loopback unless `host` says otherwise. The docs and the
  types say so.
- Tests cover the fatal path reaching the embedder, the compile error
  result, and the default bind address.
