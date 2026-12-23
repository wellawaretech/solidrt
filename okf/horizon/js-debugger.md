---
title: A JavaScript debugger and heap inspection
description: flux has no debugger protocol, no breakpoints and no heap snapshot; the control API inspects the render tree, not JavaScript, so an app developer debugs with logs. QuickJS has no debugger interface of its own, which makes this a project, not an item.
created: 2026-12-23
---

# A JavaScript debugger and heap inspection

From the flux review of 2026-12-10 in [okf/review/](../review/flux.md):
Missing 10. Filed as a direction by the triage of 2026-12-23.

## What is missing

Breakpoints and stepping, a paused call stack with scopes, evaluation in a
frame, a heap snapshot, a CPU profile. The dev tools today are logs
remapped to source positions by the dev server, the control API over the
render tree, `registerDebug` commands and the stats overlay.

## The case for

It is the first thing a developer who comes from the browser or from React
Native looks for. A leak in app code has no tool that names what grows.

## The case against, and the cost

- QuickJS has no debugger interface that rquickjs exposes. The known
  debuggers for it are forks that patch the interpreter loop. A fork is
  against the dependency rule, and hand-written FFI beneath rquickjs's
  safe API is against it too. To confirm before any plan: what the
  quickjs-ng release that rquickjs builds offers today.
- A Chrome DevTools Protocol server is a large surface even when only
  `Debugger`, `Runtime` and `HeapProfiler` are implemented.
- Much of the daily need is met more cheaply: source positions in logs,
  the tree, snapshots.

## Prior art

Hermes (a CDP server in the engine, which React Native's debugger talks
to), Node and Deno (V8's inspector), the quickjs debugger forks and their
VS Code adapter, Bun (the WebKit inspector protocol).

## Cheaper parts that could be split out

- A heap summary as a control API endpoint, from the engine's own memory
  usage report, if rquickjs exposes enough of it to answer "what is
  growing".
- A sampling profile by function name, if the interrupt handler can read
  the current frame.

Each needs a probe first, and is a backlog item if the maintainer wants
it without the debugger.

## What would make it worth doing

Upstream quickjs-ng gaining a debugger interface that rquickjs exposes, or
a decision to run app JS on a second engine in development.
