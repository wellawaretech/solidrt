---
title: Frame timing
description: The clocks and cadences of a SolidRT client in one place - how a frame signal is produced per platform and pacing mode, how display refreshes are counted, which timeline each consumer runs on (onFrame, timers, transitions, video, the dev clock, playback), the decisions behind each with the alternatives that were rejected, and the known limits with their open items. Read before touching anything that says clock, tick, vsync or pacing.
created: 2026-09-21
---

# Frame timing

Timing questions have come back in every quarter of this project: the paced
clock, the timer lag, the TV fluency hunt, the 51 fps cap on Android, the
idle-tick runaway, the video cadence, and now the tick that hops below the
refresh rate (Sponza feedback, item 28). Each was answered in its own done
record or backlog item, and each new session re-derived the picture from
those fragments. This document is that picture, kept current. The records
it gathers are linked where they carry the measurements; the decisions and
their reasoning are restated here so the fragments do not have to be read to
work safely in this area.

The code this describes: `alloy/src/app.rs` (the main loop),
`alloy/src/vsync.rs` (the vsync source and the release state machine),
`alloy/src/present.rs` (the refresh counter), `alloy/src/raster/frame.rs`
(present, fences, missed-present accounting), `lattice/src/paced_clock.rs`
(the app timelines), `lattice/src/runtime.rs` (the frame verb),
`flux/src/standards_plugins/time.rs` (virtual timers, the Timeline),
`packages/core/src/window.ts` (`onFrame`, `requestAnimationFrame`).

## Vocabulary

- **Refresh, period.** One display scan, and its duration (16.67 ms at 60 Hz,
  11.11 at 90, 20 at 50). The display shows every frame for a whole number
  of refreshes; there is no such thing as a frame shown for 1.4 of them.
- **Present.** A swap: the raster thread hands a finished frame to the
  compositor. The swap may block (queue full, or the previous frame's GPU
  work still running) and returns at an instant that is only loosely tied
  to the refresh the frame will be shown on.
- **Frame signal.** The event that starts the next frame's work on the UI
  thread: `FrameRendered` after a present, or an idle `Tick` when nothing
  was presented for a period. Both run the same per-frame JS work.
- **Reference instant.** The moment a frame signal is stamped with. It is
  the sample the refresh count is derived from, and its noise relative to
  the refresh it follows is the central difficulty of this whole area.
- **Refresh count.** How many display refreshes passed between one frame
  signal and the previous one. One at full rate; more when a frame took
  longer than a period. This is the fact the app timeline advances by.
- **Cadence.** The steady pattern of refresh counts an app settles into: 1
  at full rate, 2 at half, 4-4-4-5 for a 21 fps app on a 90 Hz panel.
- **Demand.** Rendering is demand-driven: a frame is built only when
  something asked for one (a property write, a standing `onFrame`, a
  playing video). No demand, no present, and the idle Tick keeps the
  per-frame logic alive at the refresh cadence instead. Standing demand
  (a callback registered for the next frame, a running transition, a
  playing video) is declared as such and re-latched past the draw gate,
  so between one gate and the next the latch says whether a next frame
  is wanted; the raster thread samples it at present time to tell a
  missed present from an idle gap.

## The chain, per platform and pacing mode

Three threads (alloy/CLAUDE.md): the main loop pumps SDL events and does
frame bookkeeping, `sol-ui` runs JS, layout and paint into display lists,
`sol-raster` owns the one GL context and presents. The main loop blocks on
the SDL queue plus a wake from the raster thread after each present and
from the vsync thread after each signal; it never polls.

**Present.** The raster thread draws, swaps with vsync on (interval 1), and
awaits a GL fence two presents back (`PRESENT_FENCE_DEPTH` 2) so the CPU
never runs more than one frame ahead of the GPU while draw still overlaps
the compositor's latency ([idle-tick-gpu-backlog-runaway], measured on the
TV where depth 1 timed out on every frame). It then sends
`FrameOutput::Presented` to the main loop and records the missed-present
interval ([stats-present-interval-jank]).

**Frame signal, SwapPaced** (desktop, TV, any device without a touch
screen): the main loop emits `FrameRendered` the moment `Presented` arrives.
The blocking swap paces production: the buffer queue fills and the swap
returns once per refresh. Metronomic presentation, one to two frames more
input latency than the alternative. On Wayland with a mailbox compositor
the swap does not block until the queue is full, so the return instant
jitters within the period; this is the noise the refresh counter tolerates
(below). The release keeps a floor under this chain: a present returning
more than a quarter period before the end of its one-period slot is held
to the slot end (`FrameRelease::on_present`, the cadence hold's slot
mechanism at hold 1), so a swap that does not block runs at the refresh
rate on a free-running grid instead of unbounded. A blocking swap returns
inside the slack and is never held; the floor is the guard, not the
pacer.

**Frame signal, macOS**: SwapPaced like every desktop, but the swap has to
be made to block. ANGLE over Metal returns from `eglSwapBuffers` at once
with the interval at 1 (measured 2026-09-25 on an M1 mini at 60 Hz with the
0.0.62 client: 1575 presents/s, `present 0.0ms`, window in front or display
asleep alike; the refresh counter still read 60), and SDL's own
display-link pacing lives on its native CGL path only, which the GLES
driver ore forces (`configure_opengl` in `ore/src/window/open.rs`) never
takes. So ore reproduces SDL's pacing one layer up, inside the GL
surface's swap (`ore/src/gl_surface/display_link.rs`, the transcription of
`SDL_cocoaopengl.m`): a `CVDisplayLink` over the active displays whose
callback counts ticks into a condvar, and the window swap waits for the
next tick before swapping. Above it nothing is macOS-specific. A
`VsyncSource` backend on the link was tried first and rejected: the link
calls back mid-period, about one and a half periods ahead of the vsync it
prepares for (measured: output vsync 24.7 ms ahead at a 16.67 ms period),
so the Choreographer's "callback = vsync, answer the next one" contract
does not transfer (two phase variants ran at 40 and 32 fps with fallback
releases). SDL's tick wait never asks where the callbacks sit. Without a
link (no display) the floor above holds the rate. The gap is SDL's to
close (its EGL path could pace like its CGL path):
[sdl-macos-egl-swap-unpaced-on-angle].

**Frame signal, VsyncLocked** (touch devices, Android with a Choreographer):
the present's signal is deferred to the display vsync. `VsyncSource` arms
one Choreographer callback per request on its own looper thread; the
callback fires at the vsync, the thread sleeps the pacing delay and sends
the signal. `FrameRelease` (a pure state machine, unit-tested in
`alloy/src/tests/release.rs`) decides per present whether it emits now or
waits, arms the next request at emission time (not at present return,
which lost the re-arm race and halved the rate), keeps a fallback deadline
of request + period + delay + 4 ms for a lost signal, and banks a signal
that arrives while the frame it should release is still in the swap so the
present releases on return ([frame-production-capped-at-50hz],
[android-vsync-release-chain]). `PacingBudget` picks the delay from the
worst recent emission-to-present cost so the frame starts as late as it
can and samples the freshest input ([frame-pacing]). Frames phase-lock to
the clock Android batches touch on; touch is then resampled per frame from
a short history ([frame-pacing], stage 3; [frame-batched-pointer-input]).

**Why two modes.** VsyncLocked exists for finger-to-glass latency and is
right for a tablet. On the TV its release chain's jitter beat the queue's
slack about 1.4 percent of the time and dropped a latch; swap pacing on the
same device measured 0.00-0.04 percent, because a saturated queue absorbs
the jitter. Policy is chosen in lattice from the input-modality fact (touch
present or not), re-evaluated on hotplug ([frame-pacing-fluency]). The
fact itself needed fixing: SDL over-reports touch on TV boxes, so the touch
fact is gated on Android's touchscreen feature.

**Idle Tick.** When no frame signal fired for a period and nothing is in
flight, the main loop emits `Tick` so timers, the reactive flush and the
camera pump keep running. "Nothing in flight" means no present awaiting its
vsync signal, no frame between emission and present, an empty raster
queue, and a JS executor that is not running a closure (the flux engine's
busy flag, `SetUiBusyFlag`); the queue condition is what stopped the
runaway where ticks fed a backlogged raster thread more work per period
than it retired ([idle-tick-gpu-backlog-runaway]), and the busy flag is
what stopped a JS-bound app under VsyncLocked from running two frames per
present (the fallback deadline gave the in-flight window up mid-build and
Ticks resumed while JS was still building; [cadence-hold], stage 0). A
SwapPaced desktop client once ticked at 2-3 Hz when the picture did not
change; measured again on 2026-09-24 it ticks at the refresh rate, as the
TV does ([idle-onframe-tick-rate]).

**Collapsing.** Lattice drains the alloy event channel per batch and keeps
only the newest frame signal (`lattice/src/lib.rs`): a frame is a request
for the newest state, and two signals in one batch mean one frame was
missed, not that two are owed. The survivor carries the superseded
signals' refresh counts (`runtime::coalesce_frame_signals`), because the
display went through those refreshes whether or not a frame ran for them.
This matters more than it looks: a JS-bound app leaves the main loop idle
in its own terms, so idle Ticks keep firing at the refresh rate while JS is
busy and two or three signals collapse per frame; without the carry the
timeline ran at a third of wall time at 20 fps.

## The clocks

Seven clocks exist, and most timing bugs were one consumer riding the wrong
one.

| clock | where | what runs on it |
| --- | --- | --- |
| wall | `performance.now()`, `Date.now()`, `Instant` | measuring work; calendar time; the timer reading's source |
| refresh count | alloy, per frame signal | the fact the app timeline advances by |
| animation timeline | `PacedClock::now_ms` (lattice) | `onFrame` tick, `requestAnimationFrame`, the render event, element and node transitions, silent video streams |
| timer timeline | `PacedClock::timer_now_ms` | `setTimeout`, `setInterval` in a GUI app |
| input reading | `PacedClock::input_at_ms`, `input_frame_ms` | the `timeStamp` of input events (pointer, wheel, key, pad state) |
| stepped clock | frame / fps (lattice, `sol render` and `sol test`) | everything above, deterministically, when a headless host steps the frames |
| audio sink | forge audio position | video streams with audio (master clock; the picture follows) |
| element and node time | an element's `timeScale` (alloy rendertree, `RenderTree::set_time_scale`) or a spatial node's (alloy spatial, `set_time_scale`) | the native motion under that element or node: element transitions with their delays, enters, exits, stagger slots and layout slides; node transitions with their holds, enters, exits and stagger slots, weights tracks, the clip players clocked on it - at `rate` times the animation timeline's step |

Rules that follow, each learned the hard way:

- Animation reads the animation timeline, never the wall. A wall read inside
  a tick inherits the tick's execution jitter even when presents are
  metronomic; video frame selection on `Instant::now()` held and
  double-stepped 20 percent of frames on a clean 50 Hz cadence
  ([video-playback], frame scheduling).
- Timers read the timer timeline, never the animation one. Under slow
  frames the animation timeline used to lag by up to a second and every
  `setTimeout` fired that late ([timer-deadlines-lag-frame-timeline]).
  Timers stay frame-quantized (at least the delay, at most one frame late)
  and wall-accurate; a timer due during a background stretch fires on the
  resume frame, browser-style. The wake-at-earliest-deadline half is
  deliberately unbuilt: waking a saturated JS thread to run timer work is
  the backlog loop the tick gate exists to prevent.
- Input events are stamped with the input reading, which is neither
  timeline ([event-timestamp]), and the stamp is the input's own time, not
  its delivery's. Every input event travels with when it happened: the
  platform's event time (SDL's event timestamp; on Android each touch
  sample's `MotionEvent` time, through a touch path of our own, because
  SDL's carries none), and for a move the time of the position it carries.
  Touch is resampled by time against the frame signal's reference instant,
  as Android and Flutter do (alloy's `resample.rs`); mouse and pen dispatch
  their newest sample. So a lift is read against when the pointer was last
  really somewhere else, at any frame rate. The reading advances by counted
  refreshes as the animation timeline does, lives through a suspension as
  the timer timeline does (two taps on either side of a background stretch
  are far apart), and has a value for any instant: the latched reading
  plus the instant's distance from the signal's grid instant, where
  alloy's refresh count places the signal. The grid advances by exactly
  the counted refreshes, so an instant reads the same whichever tick it is
  read after and no tick's execution jitter reaches a stamp. A stamp can
  go back in one case: a touch move predicted across a late delivery
  (`predicted` on the event, which recognizers keep out of their velocity),
  followed by the real position when the finger had stopped. Package logic
  takes input time from the event and never reads `performance.now()`.
- `performance.now()` is on none of these: real elapsed time, advancing
  through a paused dev clock. An app that times its animation off it under
  `sol render` plays at the wrong speed (Sponza feedback item 28 tried it).
- The dev clock control (`/clock?scale=`, `?step=`) gates frame delivery
  at scale 0, advances both timelines `period * scale` otherwise, and a
  step advances both exactly one period. The stepped mode (`sol render`,
  `sol test`) is the same idea taken to determinism: frame `k` is at
  `k / fps`, whatever the machine does.
- Transitions are stamped once per frame from the animation timeline, and
  time lives on the track, not on a clock: a tween carries how far it has
  run, a spring integrates a step, a held write counts its hold down. The
  stamp only says what app time it is; each advance hands every track the
  app time since it was last advanced. A write of the value a property is
  already on its way to changes nothing (CSS's rule, and the spatial
  arena's), so only another target starts a tween again. A shift of a
  scroll offset (`RenderTree::shift_scroll`, `Scroll.shiftBy`) moves a
  running track with it: the present value, the start and the destination
  move by the delta, elapsed time and velocity stay, as Chrome's
  `ScrollOffsetAnimationCurve::ApplyAdjustment` does. So a target written before the
  first frame begins its full duration at the first frame that runs (the
  first stamp is time zero for everything that exists;
  [transition-clock-startup-anchor]), and an element's or a node's
  `timeScale` is a factor on that step rather than a second clock
  ([native-motion-time-scale], [view-time-scale]): a subtree at 0 holds
  while the rest moves, the nearest declaring ancestor wins (Godot's
  process_mode shape, never a product), and an element or node changing
  rate or parent just takes a different step next frame: no start time is
  ever shifted. The dev clock scales app time underneath; the rate
  multiplies on top. A frozen track is not frame demand. Both trees apply
  the same factor, read from the animated element or node, and agree on
  when a write takes effect: a scale takes effect from the latest stamp,
  the step up to it at the old rate - from frame N's stamp when written in
  frame N's JS, from the previous frame's when written between frames (a
  tap's flush). The spatial arena gets this by advancing before the JS;
  the render tree advances in `frame::draw`, after it, so a rate change
  banks the old-rate time up to the stamp on the element's tracks and
  holds (`Transitions::rebase`), and a resume never applies the frozen
  span at once.

## Decisions

### D1. The app timeline advances by counted display refreshes, not by wall samples

The tick an app animates from must be smooth at full rate and honest below
it. Four designs have been tried or considered, in this order:

1. **Raw wall time at present return.** Visible stutter with idle CPU and
   GPU: on Wayland/Mesa mailbox the swap return jitters by more than half a
   period, and an animation stepping by that jitter judders even though the
   display shows one frame per refresh.
2. **A JS-side moving average of wall time.** Masks the jitter without
   removing it; rejected.
3. **`round(dt / period)` whole-period quantization per frame.** Worse than
   raw: with noise over half a period a single sample cannot tell one late
   refresh from two early ones, so consecutive frames flipped between 0, 1
   and 2 periods.
4. **One period per present, slow-corrected toward wall time** (`GAIN`
   0.05, shipped 2026-06 to 2026-09). Metronomic at full rate, since the
   compositor shows one present per refresh and the present count is the
   steady signal even when the timestamp is not. It carried a hidden
   assumption: that the true cadence is one refresh per present. Below the
   refresh rate the timeline settled at a lag of `(interval - period) /
   GAIN`; below about 24 fps at 60 Hz that exceeds the 500 ms stall snap,
   so the model snapped and the app saw either a skipped half second or a
   hop, while running at a fraction of real speed in between. The timer
   split (D3) was the first casualty of this lag; the Sponza fly-through
   on a Pixel 7 at 21 fps was the second ([timer-deadlines-lag-frame-timeline],
   a Sponza viewer's feedback report, outside the repo, item 28).

The decision, 2026-09-21, implemented the same day
([frame-signal-refresh-count]): the platform reports **how many refreshes
passed since the previous frame signal**, and the timeline advances by
exactly that. This is the browser and Choreographer
model (a `requestAnimationFrame` timestamp is a vsync time; deltas below the
refresh rate are whole multiples of the period) and what Unity moved to in
2020.2, Godot ships as delta smoothing, and Croteam's frame-timing work
describes. Below the refresh rate the app sees the display's own cadence
(4-4-4-5 at 21 fps on 90 Hz); smoothing that further is the app's choice, as
it is in every browser, not the runtime's.

How the count is obtained without a presentation-timing source: a
cumulative drift estimator, `after = measured - counted - 1` where
`measured` is the reference instant's distance from an anchor in periods
and `counted` the refreshes reported so far; the signal counts as one
refresh unless `after` exceeds a tolerance either way, in which case it
counts as `1 + ceil(after - tolerance)` or as zero. The tolerance is 0.75
period, the same bound the missed-present accounting already assumes for
swap-return noise. Because the drift is measured against a cumulative
anchor, noise never accumulates, and because the band is wider than the
noise range, a full-rate app counts exactly 1 every signal with no
correction term, while a 2:1 cadence counts 2 every frame and a 4.3:1
cadence settles into 4-4-4-5 within two frames. Over any span the count
tracks wall time within 1.75 periods, which replaces the slow correction
entirely. The failure of design 3 does not recur: that design quantized one
sample; this one quantizes a cumulative measurement with hysteresis.

What the app timeline is therefore not: it is not a smoothing layer, it
carries no lag, and its long-run rate is wall rate by construction.

### D2. The three tiers, and where we stand

The industry-grade stack has three tiers. Tier 2 is the decision above;
this document is updated as the other two land.

1. **True presentation timestamps.** `wp_presentation` on Wayland, DXGI
   frame statistics or the sync-control extensions on ANGLE, `CVDisplayLink`
   on macOS (in use to pace the swap since 2026-09-25, not yet as a
   presentation timestamp), Choreographer frame times and
   `EGL_ANDROID_get_frame_timestamps` (in use for the frame's GPU term, not
   yet for the present time) on Android. Where a vsync callback releases
   the frame signal they are the reference itself and the count sits on
   the grid: Android under VsyncLocked, on the Choreographer frame time
   since 2026-09-21. Where the signal is released at swap return they
   arrive too late to decide the count; there they calibrate the anchor
   and validate the count (D8). Per platform; the Choreographer half
   landed, the rest is open ([presentation-feedback]).
2. **An honest clock that advances by whole refreshes.** D1.
3. **Stable cadence selection** when the app cannot make the refresh rate:
   Android's Frame Pacing library (Swappy) is the reference. It holds a
   swap interval that is a whole number of refreshes, so a 21 fps app runs
   a metronomic 22.5 (every fourth refresh) instead of a 4/5 wobble. Policy,
   fed by the honest count; costs frame rate for regularity. D9, built
   2026-09-21 ([cadence-hold]; the deadline framing it grew out of is
   [frame-driver-pacing-contract], stage 2).

### D3. Timers are wall-anchored; animation is not

See the clocks table. The two readings share the pause, step and scale
policy and differ in anchoring. Do not unify them: the animation reading
skips a suspension (one period across a background stretch) and the timer
reading lives through it. `okf/done/timer-deadlines-lag-frame-timeline.md`
has the measurements and the two regressions the split introduced and fixed
(cold-start early fire, stale deadline bases).

### D4. Pacing policy follows input modality

VsyncLocked for touch, SwapPaced for everything else, chosen in lattice from
alloy's `InputDevices` fact ([frame-pacing-fluency]). Facts in alloy,
policy in lattice; alloy never keys behavior on a device. SwapPaced needs a
swap that blocks; where the driver's does not (macOS) ore makes it block
on the display link rather than changing the policy (the macOS paragraph
above). The touch fact picks only the runtime default: the policy is a
runtime policy ([runtime-policy-registry]), enumerable and app-overridable.
The app's choice goes over the default (`setFramePacing("vsyncLocked" |
"swapPaced" | null)` in core, over `sol:app`; `null` hands it back) and
ends with the app; `SOLIDRT_FRAME_PACING=vsyncLocked|swapPaced` goes over
both, for measurements. `framePacing()` reads `{ mode, source }` from the
sticky `runtimePolicies` event lattice emits. Lattice's
`policy::RuntimePolicies` (`lattice/src/policy.rs`) keeps the three layers
in a `policy::Layered` and sends `AlloyCommand::SetFramePacing` only when
the mode in force changes.

### D5. Suspension: skip for animation, live through for timers

A gap over `SUSPEND_MS` (500 ms) between frame signals is a suspension (app
backgrounded, system stall), not a slow frame. The animation timeline
advances one period across it, so nothing replays time the app never lived
through; timers fire what came due. After D1 this threshold exists only in
lattice: alloy reports the honest count and lattice decides what a count
worth more than 500 ms means.

### D6. A stepped host is deterministic

`sol render` and `sol test` drive frame `k` at `k / fps`, deliver exactly
one frame signal per frame they step, bypass pacing, put both timelines on
the same clock, and take the wall out of the engine (`performance.now()`
reads 0, the calendar is a fixed epoch plus frame time, `Math.random` is
seeded; test-harness D5, D34). Anything timing-related must keep a stepped
path that does not touch the wall.

### D7. The present fence is two deep, unconditionally

One frame in flight overlaps draw with the compositor's present latency;
the driver queue's two to three ahead-of-glass frames are never reached.
The desktop input-to-photon cost of the second frame is accepted until
observed; an adaptive fallback is specified in
[adaptive-present-fence-depth]. On ANGLE/D3D11 the wait never blocks
([angle-present-fence-pacing]).

### D8. What the reference instant is, per signal

The reference instant is: the raster thread's present-return instant for
a SwapPaced release; the Choreographer frame time of the signal for a
VsyncLocked release, banked releases included (carried through the vsync
channel as an Instant and kept with the bank, so every VsyncLocked
reference sits on the vsync grid; a fallback release without a signal
uses the wake minus the armed delay); the tick deadline for an idle Tick.
Mixing a swap-return reference into the vsync-grid stream (the banked
release before this was settled) cost a 2 percent flap rate at full rate
on the Pixel 7: the throttle wait between vsync and swap return is a
variable 3-19 ms. The Choreographer's `frameTimeNanos` is the app's
wake-up time, a constant `Display.getAppVsyncOffsetNanos()` off the true
vsync ([choreographer-vsync-phase-offset]); a constant phase offset does
not change a refresh count, so it is left uncorrected there, and a
consumer that needs the absolute phase takes it from the video plane's
sampler, which corrects at its source.

Presentation feedback (tier 1) cannot replace the reference on a platform
where the frame signal is released at swap return: the feedback for frame
k arrives after frame k+1's signal has been counted. There it calibrates
the anchor and validates the count; only a vsync-released signal knows
its refresh at signal time ([presentation-feedback]).

### D9. Below the refresh rate the frame interval is held to whole refreshes

Tier 3 (D2), built 2026-09-21 ([cadence-hold]). A frame that cannot make
the refresh rate is otherwise shown for a varying number of refreshes (3
and 4 alternating at 25 fps on 90 Hz), which reads as judder although the
timeline is honest. The hold is applied at the frame signal, not at the
swap: the frame after a present starts at the beginning of its slot (the
previous frame's start plus `hold` periods), so it samples input as late
as the slot allows. Under VsyncLocked the release skips the vsync
callbacks inside the slot; under SwapPaced the present defers to the slot
end as a timer deadline. A frame that outruns its slot releases at once
and starts a new grid there. The count is unchanged by any of this: a
held release is referenced on the grid it defines and counts `hold`
refreshes, and the app sees a constant delta.

The controller (`alloy/src/cadence.rs`) reads two facts per demanded
present: the interval the display showed the previous frame for (the
honest count) and the frame's work time (emission to swap call, plus the
GPU time of the last retired window draw: on Android the compositor's
rendering-complete timestamp for the frame, `alloy/src/frame_timestamps.rs`,
because the timer query around the window draw reads the frame interval
on Adreno, [android-frame-gpu-time-from-egl-timestamps]; elsewhere one
timer span from the frame's first command to the end of its window draw,
with a flush before the present on a single-sample window, without which
the span read one period on a light frame. The span is GPU time elapsed:
when the GPU is saturated it includes about 1 ms (5% on the desktop
measured) at the first command into another target after the rig draw,
which a burst reference without such a command does not contain; the
cause is not separated, and a CPU wall from finish to finish reads the
same or more, so the frame does take that time; whether the frame fits
the period is what the controller asks, [desktop-gpu-frame-time-probe]).
Up and down use different evidence on purpose. A hold that is
too short shows itself as an interval longer than the hold, so it rises on
measured intervals, with no prediction and no margin - but only on a
sustained need: a third of the last 30 presents longer than the hold, to
the median of those, so a startup burst or one heavy mount (a 453 ms
first frame and four slow ones on the A7) does not hold the app for the
rest of its run ([cadence-hold-app-control]). The first three presents
after any change are not evidence, because they show the pipeline
re-forming. Under an unheld swap-paced chain the pipeline hides the work
(a 21 ms frame shows 1,1,2 at 60 Hz), so there the pipelined estimate
`max(cpu, gpu)` also counts as evidence for a rise, as in the Frame
Pacing library, but only within thirty presents of a measured long
interval: a pipelined chain's CPU and GPU readings are stretched by its
own fence and buffer waits (the 50 Hz TV read 19 and 20 ms for a 7 ms
frame at a clean 50 fps), so without a long interval they prove nothing.

A hold that is too long shows nothing, so the step down is a prediction:
`max(cpu, gpu) + 2 ms` fitting one slot fewer for a whole second of
presents (an isolated non-fit is a spike and is tolerated, two in a row
close the window). It reads the frame as the pipeline runs it, not the
sum, and the pacing delay a vsync-locked frame starts after is latency,
not slot use (every frame starts at the same phase; the Pixel made 1896
of 1897 refreshes at 90 Hz with 3.9 ms of CPU from 6.7 ms into the
period, where counting the delay held it at 45 fps): the swap returns at the queue and the GPU finishes while the
next frame's CPU side runs, under VsyncLocked too (the A7 completed 96%
of its frames after the next had begun, every refresh made with 21 ms of
summed work at 60 Hz). Down only on proof, unless forced: the prediction
stays pessimistic because the device lowers the capacity it measures
under a hold (the A7's governor clocks the GPU down, 13.1 ms busy per
frame at hold 1 against 29.4 at hold 3; the Pixel's scheduler moves the
frame's threads to the little cores, a 6.0 ms CPU term against 12.8), so
it steps down as far as it can prove, which for a heavy frame is often
hold 2, and never on a guess. A wrong step stutters once: inside its
revert span two consecutive long intervals revert it without waiting for
the share, and a reverted step sets a floor the step down does not cross
again until an idle gap, a reset or a policy change. The rest is the
app's: `resetCadenceHold()` at a phase start, after it has loaded. The
first controller predicted both directions with a quarter-period margin
and counted the pacing delay as slot use, and held an empty full-rate
frame at half rate on the Pixel (6.7 ms of delay plus the margin leave
1.6 ms of a 90 Hz period); the rise is measured since, and the step down
no longer counts the delay.

The policy is lattice's, in three layers (`lattice/src/cadence.rs`,
`CadencePolicy`, over `policy::Layered`); alloy is told the policy in force
(`AlloyCommand::SetCadenceHold`: Off, Auto with a maximum slot length,
Fixed) and carries it out. The runtime default is chosen from the
input-modality fact beside the pacing policy: Auto where fluency beats
frame rate, touch clients and clients with neither touch nor mouse; Off
where a mouse is present, because a pointer-driven client pipelines and
a sequential hold costs it more than the boundary rounding. The app's
choice goes over it (`setCadenceHold("off" | "auto" | n | null)` in
core, over `sol:app`; `null` hands it back): it applies at once, starting
unheld, survives an input device change, and ends with the app (lattice
clears it and resets the hold for every new engine).
`SOLIDRT_CADENCE_HOLD=off|auto|<k>` goes over both, for measurements. The
app reads the policy in force and the hold through `cadenceHold()` (the
sticky `cadenceHold` event, `AlloyEvent::CadenceHold`), and who chose it
(`source`: runtime, app or env) from lattice's sticky `runtimePolicies`
event beside it. The maximum is 50 ms, lattice's (no hold slower than 20
fps; a workload that needs more is held at the maximum and its longer
intervals are misses, Swappy's rule; dropping to unheld beyond it flapped
on a workload sitting on the maximum). The expected interval for the miss
accounting is the hold: a held interval is not a miss.

Two facts had to be made true for the controller to see anything, and
both are general fixes: the idle Tick is gated on the JS executor's busy
flag (set by the flux engine around each closure it runs, handed to alloy
as `SetUiBusyFlag`), which ended the double frame signal per present of a
JS-bound app under VsyncLocked; and standing demand is declared by its
sources and re-requested past the draw gate, because the gate consumed
the frame-request latch after `onFrame` had re-registered, so at present
time the latch read false for exactly the apps that animate (the earlier
miss counts had come out right only because the stray Ticks re-set it).

### D10. A frame's JS publishes to the engine before the paint, not at the microtask after it

The frame's JS is one task: timers, rAF, the `onFrame` callbacks, the
reactive flush and `renderFrame()`, whose paint and submit happen inside
the call; the engine's microtask checkpoint comes after the whole task.
Anything an extension staged for a microtask (a scene's record bytes and
lights, a sprite layer's style and count, a tile bake) therefore landed
one frame after the paint that should have shown it, while the engine's
own spatial flush already ran ahead of the paint - so a record mesh
written in `onFrame` painted its new count over its old bytes. Core's
`onBeforeRender` is the frame's late update (Unity's LateUpdate), and
its publish pass (`{ publish: true }`) runs after it and again after every
post-layout round (D11): extensions sync there, and the microtask remains
for writes made outside a frame. Rejected: applying a record mesh's
count inside its sync (ends the count-ahead flash, keeps the lag); a
pre-paint event emitted from the draw (it runs past the demand gate, so
a first write after idle still slips a frame); a sync with no microtask
at all (a paused clock paints through `render_now` without JS, so a
write made while paused would never publish). Three's `render()` and
Unity's `Application.onBeforeRender` are the models. Record:
[before-render-phase].

### D11. Measurements settle before the paint, in bounded post-layout rounds

A size is known only after a layout pass, and what depends on it must be in
the paint of the same frame. After the element tracks have stepped (the
scroll offset of the frame exists from there) a rebuild runs: layout; the
observed sizes and scroll offsets that changed (`onResize`, `onScroll`);
`postLayout` (the `onLayout` handlers, the reactive flush, the publish
pass); and the same again while the handlers left the layout dirty or an
observed value changed. Then the paint and the hover refresh follow. A round
without a change is the last one, so a frame whose handlers change nothing
runs them once, as it did before the rounds.

The bound is lattice's (`POST_LAYOUT_ROUNDS`, 4): a policy over alloy's
facts (`layout_dirty`, `observations`). `postLayout` says whether the round
is the last one, so that core has no copy of the number. At the bound the frame paints what
is laid out, logs one rate-limited warning, and hands the rest to the next
frame, which it asks for and which is a build even when nothing else is
written. `/stats` carries the rounds. Every host that draws takes the same
loop (`RenderInner::render`). The one exception is flux's direct `render()`
export, the draw of a program without a runner: it has no hook between the
phases, so it lays out once, paints, and leaves what the observed nodes have
to hear to the next frame of a runner (`Build::carry_over`,
`Frame::resume`).

What a handler mounts is in that frame's paint as if the frame's own
callbacks had mounted it. An element's enter (`from`) starts from the advance
or, for a node attached after it, from the paint pass ahead of its layout
(`RenderTree::start_enters`), so that the first paint of a node is at its
`from` wherever in the frame it was attached; a scene node's starts in the
start pass, which core runs after the flush of every round. Rejected:
starting the enters at the end of each round, which leaves out a node that
is mounted in `onTransitionEnd`, a frame stopped at the bound and the direct
`render()`, and starts a node that a later round takes out. A track that
starts in the paint asks for the next frame there (`Build::paint`): the
demand gate is behind it. The model is `@starting-style` in CSS, for an
element that a `ResizeObserver` callback inserts.

The model of the loop is `ResizeObserver`, whose delivery
runs after layout and before paint in a loop with a bound. Rejected: one
extra pass whose result no handler sees (what the frame had before), and
a loop without a bound.

### D12. The frame threads run on the fast cores

A frame thread works in bursts, so its average load is low, and a scheduler
that places by the average puts it on the slow cores, where the bursts miss
their frames. alloy keeps `sol-ui` and `sol-raster` on the cores above the
smallest capacity (`alloy/src/frame_threads.rs`, over
`ore::threads::ThreadRef`). It places them by thread id from one place, and
makes the placement again when it is 500 ms old and input or a present says
that frames flow, because Android takes it away when the app changes its
scheduling group. A worker does not inherit it (`ore::threads::spawn_worker`).
lattice chooses, by the power preference, a runtime policy with
`"high-performance"` as the default. The cadence hold is separate: it reads
the frames that come of the placement. The readings and what was rejected:
[frame-thread-on-fast-cores](../done/frame-thread-on-fast-cores.md).

### D13. Garbage is collected at rest, or at a bound of growth

QuickJS collects cycles in one pass over the whole heap that cannot be split:
51 to 62 ms with 65,000 objects on an SM-T500 tablet. Its own rule runs the pass
inside whatever allocation passes a threshold, which put one into every other
fling. flux now leaves the moment to its host: it counts the heap in its
allocator (`flux/src/heap.rs`), and moves the engine's threshold out of the way,
to twice the headroom, as the last resort for one long piece of work.

lattice picks the moment after each frame signal's work
(`lattice/src/collections.rs`): at rest (200 ms in which no frame was
produced or demanded, no pointer moved and nothing was pressed) when the heap
grew by 2 MB, or at the headroom, 32 MB, whatever the app does. A produced frame
counts by itself: the draw gate has taken the request for it by the time the
question is asked. Idle ticks keep the question asked at rest. A stepped run and
a paused dev clock never collect at rest, only at the headroom: a rest would
follow the wall clock, and app time stands still. `garbageCollection` is the
runtime policy over it. No attempt is made to fit a pass into a frame's idle
time, as V8 does: ours is longer than a frame on the devices where it matters.

A late frame of another cause still hides the pointer's motion from a velocity
that reads one position per frame. A move therefore carries every position it
stands for (`resample::Coalesced`, `getCoalescedEvents()`), at most the
resampler's 100 ms. The readings and what was rejected:
[garbage-collection-pauses-a-fling](../done/garbage-collection-pauses-a-fling.md).

## Known limits and open items

- Presentation timestamps are modeled, not measured: [presentation-feedback].
- The cadence hold runs a sequential chain: a frame whose CPU and GPU
  halves would pipeline into a shorter slot is held to their sum, and a
  held frame starts at its slot's first vsync plus the pacing delay rather
  than as late as its budget allows. Both are follow-ons listed in
  [cadence-hold]; the second is what would give the Pixel's 20 ms frame
  its third slot back (held at four today).
- A display mode change is not observed on Android: [android-refresh-rate-change-unobserved].
- The pacing budget samples the swap's throttle wait as pipeline cost, so
  the vsync delay sits at its floor: [pacing-budget-samples-swap-throttle].
- Transitions written before the first frame anchor at clock 0: [transition-clock-startup-anchor].
- The Android main loop rarely sleeps: [android-main-loop-rarely-sleeps].
- Frames carry no deadline, so an overrunning critical path wobbles between
  one and two refreshes instead of degrading to a stable cadence: the same
  [frame-driver-pacing-contract].

## Measuring

- On Android the only trustworthy present meter is `dumpsys SurfaceFlinger
  --latency` on the app's own layer, over 90 s or longer because drops
  cluster; `screenrecord` and the engine's fps stat both lie on the TV
  ([frame-pacing-fluency], [android-surface-swap-latency]).
- `atrace gfx view sched` puts the vsync ticks, the app's threads and the
  swap in one clock; the recipe is in [android-vsync-release-chain].
- In the client, `/stats` `missedPresents` over the window is the jank
  figure; `slowFrames` judges the JS critical path only; averages hide
  single frames ([stats-present-interval-jank]).
- A GPU counter that looks plausible can be wrong; measure saturation
  before building on a number ([tv-gpu-measurement-postmortem]).
- Probes that exist for this area: `probes/tick-reload-probe.tsx`,
  `probes/timer-deadline-probe.tsx`, `probes/onframe-probe.tsx`,
  `probes/vsync-cadence-probe.tsx`, `examples/spin/src/pacing.tsx`.

## Records this gathers

Done: [frame-pacing], [frame-pacing-fluency], [timer-deadlines-lag-frame-timeline],
[onframe-tick-reset-on-reload], [idle-tick-gpu-backlog-runaway],
[frame-production-capped-at-50hz], [choreographer-vsync-phase-offset],
[android-surface-swap-latency], [frame-batched-pointer-input],
[android-frame-gpu-time-from-egl-timestamps].
Notes: [android-vsync-release-chain], [tv-gpu-measurement-postmortem].
Open: listed above.

[frame-pacing]: ../done/frame-pacing.md
[sdl-macos-egl-swap-unpaced-on-angle]: ../upstream/sdl-macos-egl-swap-unpaced-on-angle.md
[frame-pacing-fluency]: ../done/frame-pacing-fluency.md
[timer-deadlines-lag-frame-timeline]: ../done/timer-deadlines-lag-frame-timeline.md
[onframe-tick-reset-on-reload]: ../done/onframe-tick-reset-on-reload.md
[idle-tick-gpu-backlog-runaway]: ../done/idle-tick-gpu-backlog-runaway.md
[frame-production-capped-at-50hz]: ../done/frame-production-capped-at-50hz.md
[choreographer-vsync-phase-offset]: ../done/choreographer-vsync-phase-offset.md
[android-surface-swap-latency]: ../done/android-surface-swap-latency.md
[frame-batched-pointer-input]: ../done/frame-batched-pointer-input.md
[android-vsync-release-chain]: ../notes/android-vsync-release-chain.md
[tv-gpu-measurement-postmortem]: ../notes/tv-gpu-measurement-postmortem.md
[stats-present-interval-jank]: ../backlog/stats-present-interval-jank.md
[frame-driver-pacing-contract]: ../backlog/frame-driver-pacing-contract.md
[presentation-feedback]: ../backlog/presentation-feedback.md
[idle-onframe-tick-rate]: ../done/idle-onframe-tick-rate.md
[event-timestamp]: ../done/event-timestamp.md
[android-refresh-rate-change-unobserved]: ../backlog/android-refresh-rate-change-unobserved.md
[pacing-budget-samples-swap-throttle]: ../backlog/pacing-budget-samples-swap-throttle.md
[transition-clock-startup-anchor]: ../done/transition-clock-startup-anchor.md
[native-motion-time-scale]: ../done/native-motion-time-scale.md
[view-time-scale]: ../done/view-time-scale.md
[android-main-loop-rarely-sleeps]: ../backlog/android-main-loop-rarely-sleeps.md
[android-frame-gpu-time-from-egl-timestamps]: ../done/android-frame-gpu-time-from-egl-timestamps.md
[desktop-gpu-frame-time-probe]: ../notes/desktop-gpu-frame-time-probe.md
[adaptive-present-fence-depth]: ../backlog/adaptive-present-fence-depth.md
[angle-present-fence-pacing]: ../backlog/angle-present-fence-pacing.md
[runtime-policy-registry]: ../done/runtime-policy-registry.md
[video-playback]: ../backlog/video-playback.md
[frame-signal-refresh-count]: ../done/frame-signal-refresh-count.md
[cadence-hold]: ../done/cadence-hold.md
[cadence-hold-app-control]: ../done/cadence-hold-app-control.md
[vsync-locked-js-bound-double-signal]: ../done/vsync-locked-js-bound-double-signal.md
[before-render-phase]: ../done/before-render-phase.md
