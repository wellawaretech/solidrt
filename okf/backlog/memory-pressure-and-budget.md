---
title: Memory pressure in, memory use out - one observable of what the engine holds and a trim on the OS's warning
description: The engine grows caches for the app (word cache, glyph atlas, snapshot rasters, recordings, GPU targets), each under its own ceiling, but an app cannot read what they hold together and nothing delivers the platform's low-memory warning, so on a low-end Android device the OS kill arrives with no chance to shed; add the observable, the signal and a trim the app can also call.
created: 2026-12-23
---

# Memory pressure in, memory use out - one observable of what the engine holds and a trim on the OS's warning

From the crate reviews of 2026-12-10 in [okf/review/](../review/): alloy
Missing 3 and recommendation 8, ore Missing 7 (the `LOW_MEMORY` part),
forge Missing 9 (the memory-pressure signal). Filed by the triage of
2026-12-23; no item covered it.

## Problem

- alloy holds a word cache (16 MiB budget), the glyph atlas (up to the
  device cap or `set_side_cap`), snapshot boundary rasters under a raster
  budget, recordings and GPU targets. Each has its own ceiling. There is no
  single app-facing number for GPU bytes resident and CPU cache bytes.
- Nothing comes in. SDL delivers `SDL_EVENT_LOW_MEMORY`; ore's
  `lifecycle.rs` names it in a comment but `Lifecycle` has no variant for
  it. [ios-target](ios-target.md) lists `Lifecycle::LowMemory` as "later".
- So an app cannot shed before the OS kills it, and cannot tell a leak of
  its own from the engine's caches.

The API rule (CLAUDE.md, "API design") asks for exactly this pair: the
ceilings are private, but what the runtime did is observable and the app
has a knob.

## Prior art

Android `ComponentCallbacks2.onTrimMemory` with its levels, iOS
`didReceiveMemoryWarning`, Flutter's `SystemChannels.system` memory
pressure message that purges the image cache, Skia's
`GrDirectContext::purgeUnlockedResources` and `getResourceCacheUsage`,
Chrome's `MemoryPressureListener`.

## What it involves

- ore: translate the low-memory event into `Lifecycle::LowMemory` (Android
  and iOS deliver it; desktop has no such event, say so as `null`, do not
  invent one).
- alloy: a `memory()` fact (bytes per cache kind, GPU and CPU) and a
  `trim(level)` that drops what can be rebuilt: unlocked atlas pages, the
  word cache, pooled layers, idle targets.
- lattice: on the event, the default policy trims and then tells the app;
  the app can switch the default off and call the trim itself.
- flux: the reader and the call, in the plugin layer of the crate that
  owns them.

## Done looks like

- An app reads one record of what the engine holds, by kind.
- A low-memory warning reaches the app as an event, and the engine's
  default trim is visible in that record.
- The default is a runtime policy on the runtime-policy convention, with
  its opt-out.
- A test drives a simulated warning and reads the record before and after.
- The low-end device read: resident memory before and after a trim, on the
  release client.
