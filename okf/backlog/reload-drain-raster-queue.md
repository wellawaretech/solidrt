---
title: Reload does not drain the raster queue
description: The raster command channel is unbounded and filled directly by app calls (a texture upload copies its pixels into a command), so a fast producer grows memory without limit and a reload inherits the backlog; bound it by bytes and count with blocking backpressure and the wait observable, then drop a finished engine's commands at reload only if a reading still shows inherited lag.
created: 2026-07-27
---

# Reload does not drain the raster queue

## Decided (2026-12-19)

The section below holds the outcome of the 2026-12-19 review of the parked items, as the maintainer accepted it. Where it and the older text disagree, it wins. This is an engine: the item is decided on its merits, not on demand (GUARDRAILS.md section 1).

Wider than the title: the raster channel is `mpsc::channel::<RasterCmd>()`,
unbounded (alloy/src/threads.rs), and app calls enqueue directly with no
throttle; `Context::update_texture` copies the whole upload into the command
(alloy/src/context/texture.rs). A timer-driven producer is not paced by the
frame signal, so the queue and its memory can grow without bound (read from the
code; the flood was not run). Only frames are superseded in the raster loop.
GUARDRAILS.md section 2: "put a bound on every queue". The same rule for
forge's queues is [bound-external-input](bound-external-input.md).

Scope:
1. Bound the raster queue by bytes in flight (uploads dominate) and by command
   count, with bounded blocking backpressure on the UI thread when it is full
   (the flow control of Chrome's command buffer), never dropping: a dropped
   upload or pass would break the app's picture. The defaults are private named
   constants (an internal ceiling), and the time spent waiting is an
   observable in `/stats`.
2. At reload, a warning when the inherited depth is non-trivial.
3. Only if a reload reading after 1 still shows inherited lag: drop the
   finished engine's discardable commands (frames, passes, uploads, readbacks
   for resources its teardown destroys) at the swap; its destroys still run.
   A dropped command's reply sender must surface as an error at its caller,
   not a panic.

Done looks like: a probe that floods `updateTexture` from a 0 ms timer keeps
the raster queue and the process memory flat at the bound, on desktop and the
TV; a reload after the flood shows the new app's first frame within one frame
of a fresh start; a test of the bound in alloy.


Split out of idle-tick-gpu-backlog-runaway.md.

Observed repeatedly during that session: once the raster thread was far enough
behind, `load` and `reload` did not recover it. A freshly loaded app inherited
the previous one's frame period - at one point a newly loaded probe's first
frame arrived **2 m 16 s** after the load, and a restored app inherited a 50 s
period. The only reliable recovery was `am force-stop` plus relaunch.

The cause is structural rather than a bug in reload: replacing the app swaps out
the JS side, but the queued `RasterCmd`s are already in the raster channel and
nothing drops them. So the new app's first frames queue behind the old app's
work.

Why this is worse than it sounds for a dev: the symptom is "my app is slow", the
instinct is to edit and reload, and reloading is exactly what does not help.
During the original investigation this contaminated several measurements before
it was understood - configurations that measure fine from a fresh process
measured as catastrophic when they followed a collapsed one, which sent the
diagnosis down a wrong path for a while.

## Why deferred rather than open

The runaway that made clients wedge in the first place is fixed (see the parent
item: queue-depth-gated idle ticks plus per-shader params load-shedding), and it
was the only known way to build a backlog deep enough for this to bite. So this
is now defensive: worth doing so the failure mode cannot silently reappear
behind some future expensive-pass workload, but no longer blocking anyone.

## Shape of the fix

Drop or drain pending raster commands on engine teardown, so a reload starts
against an empty channel. The queue-depth counter added for the idle-tick gate
(`RasterSender` in alloy/src/raster.rs) already tracks exactly what would need
to be cleared, and would make the drain observable. Care needed around commands
with a `reply` channel - a dropped command must not leave a caller waiting
forever.

A cheaper interim: log a warning on reload when queue depth is non-trivial, so
the dev at least learns that restarting the client is the move.

Related: dev-state-across-reloads.md, gpu-pass-timing.md.
