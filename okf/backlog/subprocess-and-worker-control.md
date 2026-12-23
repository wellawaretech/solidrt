---
title: Control over children and queued jobs - a graceful stop, a clean environment, no console window, a terminal, a cancel
description: A spawned child can only be hard-killed through its handle, always inherits the parent's environment, opens a console window when a GUI host on Windows starts a console program, cannot be given a terminal, and a job queued on the worker pool cannot be cancelled.
created: 2026-12-23
---

# Control over children and queued jobs - a graceful stop, a clean environment, no console window, a terminal, a cancel

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
Missing 9 and 10. Filed by the triage of 2026-12-23. Landed since the
review: a signal by name to any pid through `process::kill` (d3e77e9d),
start times and `descendants`. In flight:
okf/plans/subprocess-process-group.md adds `group` and moves the OS code
to `ore::child`; this item builds on that and must follow it.

## Findings

1. **`Child::kill` is a hard kill** (`forge/src/subprocess.rs`). An app
   can send SIGTERM by pid through `flux:process`, but the handle's own
   `kill()` has no signal argument and no "ask, wait, then kill".
2. **No environment clearing.** `env` adds to the inherited environment;
   nothing starts a child with only the variables given.
3. **A console window on Windows.** A GUI host that spawns a console
   program gets a console window flashing up: no `CREATE_NO_WINDOW`.
4. **No pseudo-terminal.** A child that checks `isatty` (a shell, a REPL,
   a tool that colours its output) cannot be driven.
5. **A queued pool job cannot be cancelled** (`forge/src/workers.rs`:
   `Workers::run` has no handle). A decode queued for an image that left
   the screen still runs.

## Prior art

Node's `child_process` (`kill(signal)`, `env`, `windowsHide`), Deno's
`Deno.Command` (`clearEnv`, `signal`, `windowsRawArguments`), Bun's
`Bun.spawn` (`terminal`), node-pty for the pty; `AbortSignal` as the
cancel on every other async API here.

## What it involves

- `kill(signal?)` on the handle with the names `flux:process` already
  takes, and `stop({ graceMs })`: the signal, a bounded wait, then the
  hard kill. On Windows, where there is no SIGTERM, say what happens
  (`CTRL_BREAK` to a group, or the hard kill) instead of pretending.
- `clearEnv: true`.
- `windowsHide`, default on for a GUI host: the observable and the knob
  both, since it is a runtime default.
- A pty behind `ore::child` (openpty on unix, ConPTY on Windows), with
  resize; its own step, and the one part that could be split off.
- An `AbortSignal` on pool jobs: a job not started is dropped, a running
  one finishes (say so).

## Done looks like

- Each option documented with what it does per OS, tested on Linux and on
  a second desktop OS before the review (GUARDRAILS, "Platforms").
- A cancelled queued job never runs, shown by a counter.
- Nothing new of this reaches the OS outside ore.
