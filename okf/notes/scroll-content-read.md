---
title: What a scrolled column of rich text costs on the SM-T500, read
description: Measured 2026-12-23 on the SM-T500 (Adreno 610) with a frame-loop-driven scroll of a 30-message rich text column - the missed presents came from the stats bookkeeping walking the whole mounted tree on every rebuilt frame (2 ms of UI thread at 2783 nodes; without it the column misses what an empty scroller misses); the GPU time per frame is the governor's operating point, 11 to 13 ms whatever is drawn, so a cache of the content does not lower it; frame pacing is not the cause; an opaque window rect costs 4 to 5.6 ms of GPU over a clear; the kgsl busy counter and what it is; a snapshot boundary over the texture limit.
created: 2026-12-23
---

# What a scrolled column of rich text costs on the SM-T500, read

The read that [scroll-content-gpu-cost](../done/scroll-content-gpu-cost.md)
asked for before it picked a mechanism. The symptom there: a hand-scrolled
chat log of rich text misses presents on the SM-T500 with the JS thread
at 2 to 7 ms and `gpuFrameExecMsPerFrame` at 13 to 16 ms of the 16.7 ms
period, and the first reading of that was "the GPU redraws every glyph
quad every frame".

## The probe

`probes/scroll-content-bench.tsx`, its tablet row script
`probes/scroll-content-bench-tablet.sh` and the reader
`probes/scroll-content-bench-sum.ts`. A `ScrollView` over about 30
generated messages (a header, paragraphs with bold and inline-code spans,
bullet lists, code blocks on a rounded fill, each message in a rounded
card) in a 760 pt column, scrolled by a triangle wave computed from the
frame tick: 3000 pt down and up at 600 pt/s, one instant scroll write per
frame from `onFrame` (the finger-drag path). The content is the same in
every variant (a seeded generator, 34,850 glyphs asked for). The
switches: `content` (`rich`: a view per block and spans, 2783 nodes;
`plain`: one `<text>` per block, 456 nodes, the same glyphs; `field`: 40
lines of 16 px prose, one `<text>` each; `empty`: the scroll range with
nothing drawn), `text=0` (every text color transparent: anvil rejects a
glyph run with alpha 0 before it makes a quad), `fills=0`, `bg=0` (no
window background rect), `icons` (vector icons per header), `width`,
`boundary` and `at` (a repaint boundary per message or on the content),
`copies` (k scrollers stacked on one spot, the load ladder), `speed`, and
`drive=native` (each end written once under a linear tween: no JS per
frame, the fling path).

## The method

Release client of `0.0.96-95-g4cda47e1` on the SM-T500 (Android 12,
Adreno 610, 2000 x 1200, scale 1.5; the scroller fills the window, 1333 x
728 pt), on AC, cadence hold off but for one row. Each row is a cold
start, a wait until the GPU zone (`gpu-usr`) reads under 30 C (no row
waited; the zone stayed between 21 and 28 C, thermal status 0), 10 s of
scrolling to settle, then three windows of 10 s. The picture of every
row was checked on the glass (`screencap`) and in the renderer's own
target (`/snapshot`) at one fixed offset before its numbers counted; the
two differ only in the scroll indicator. Rows 1 to 18 ran at 01:10 to
01:39, the rest three hours later; the repeats of both batches agree.

Instruments, and what each is:

- **Missed presents** and frames per window from `/stats`, fps as the
  frame counter's delta over its `timeMs` delta.
- **GPU busy**: `/sys/class/kgsl/kgsl-3d0/gpubusy`, readable from the
  shell. It holds the last completed kgsl sampling interval as "busy
  total" in microseconds; the total is 1.000 to 1.017 s, the pair is
  replaced about once a second, a read in between returns the same pair
  (it is not the time since the last read), and an idle GPU reads `0 0`
  (22 reads in a row with the probe held). Sampled every 0.2 s, distinct
  pairs kept once: the busy share is the summed busy over the summed
  total, and the busy time per frame is the share times 1000 over the
  fps. It is a busy fraction of wall time at whatever clock the governor
  chose; the clock nodes (`gpuclk`, `devfreq/cur_freq`) are
  permission-denied, so it cannot separate clock from work on its own.
  The load ladder does that.
- **`gpuFrameExecMsPerFrame`**: on Android the span from the swap's queue
  to the rendering-complete fence. It reads 9.0 to 14.4 on the empty row
  where the busy time is 7.9 to 8.1 ms, and 15.6 to 16.5 on the snapshot
  rows where the busy time is 12.4 to 13.0: a frame queued behind the
  one before is charged its wait
  ([cadence-hold-capacity](cadence-hold-capacity.md)). It is not a cost
  figure at 60 fps and is never quoted alone here.
- **The compositor's census** (`sol android --census`): works for this
  client, but SurfaceFlinger keeps about 128 frames, so it covers the last
  2 s of a row. Its histogram is present intervals in refreshes
  `[0, 1, 2, 3, 4+]`, its GPU figure the same span as above.
- **Per-thread CPU** from `/proc/<pid>/task/*/stat` around each window. On
  Android the UI thread is not named `sol-ui`: a JNI attach renames it
  `Thread-4`, and another thread has the same name. It is the first
  thread spawned after `sol-raster` (`alloy/src/threads.rs`).

## The runs

Frames, missed and fps are per window; the other columns are ranges over
the windows. `damagePx/f` is the whole viewport (1333 x 728) on every
frame of every row: a scroll never takes the window's partial repaint.
The snapshot column is rasterized / reused / re-rendered / deferred in
the latest walk at each window's end, then the window's
`snapshotRasterMs`.

| tag | start C | frames | missed | fps | gpuExec ms/f | busy % | busy ms/f | inst/f | calls/f | paint draws | painted (latest/max) | js p50 | js p95 | hold | damagePx/f | raster % | ui % | snapshots rast/reuse/rerend/defer (latest walk at each window end), window raster ms | census |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| empty | 22.7 | 601/600/600 | 0/0/0 | 60.0/59.9/59.9 | 9.0-14.4 | 47-48 | 7.9-8.1 | 1 | 1.0 | 1 | 8/8 | 1.8-1.9 | 2.7-3.0 | 1/1/1 | 970424 | 34 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 8.7/9.2/10.4 |
| empty-nobg | 25.5 | 598/601/599 | 2/0/2 | 59.7/60.0/59.8 | 2.9-7.9 | 14 | 2.4 | 0 | 0.0 | 0 | 7/7 | 1.8 | 2.5-3.0 | 1/1/1 | 970424 | 29 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 2.4/3.3/5.1 |
| field | 25.5 | 600/601/599 | 0/0/2 | 59.9/60.0/59.8 | 12.6-15.9 | 70-71 | 11.7-11.8 | 2345 | 2.0 | 38 | 47-48/48 | 2.4-2.5 | 3.3-3.6 | 1/1/1 | 970424 | 45-47 | 19-20 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 12.4/13.6/15.1 |
| rich | 27.0 | 595/586/598 | 6/15/3 | 59.4/58.5/59.7 | 13.3-15.3 | 70-77 | 11.8-12.9 | 1531-1532 | 18.6-18.7 | 37-41 | 47-58/83 | 2.1-2.2 | 3.2-3.3 | 1/1/1 | 970424 | 44-45 | 27-28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,101,24,0,0] over 2.5 s, gpu p50/p90/max 13.9/14.7/16.1 |
| rich-notext | 27.0 | 595/599/597 | 6/2/4 | 59.4/59.8/59.6 | 12.9-13.9 | 65-66 | 11.0-11.1 | 34 | 4.7-4.8 | 26-35 | 39-70/83 | 2.3-2.4 | 3.6-3.9 | 1/1/1 | 970424 | 33-34 | 29-30 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,117,8,0,0] over 2.2 s, gpu p50/p90/max 12.0/17.7/21.8 |
| rich-nofills | 26.4 | 602/599/599 | 0/2/2 | 60.1/59.7/59.7 | 13.0-14.9 | 60-61 | 10.1-10.2 | 1500 | 2.0 | 31-32 | 37-56/67 | 2.1-2.2 | 3.1-3.4 | 1/1/1 | 970424 | 41-43 | 26-28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 11.9/16.7/18.6 |
| plain | 26.7 | 600/601/601 | 0/0/0 | 59.9/60.0/60.0 | 12.1-12.8 | 71-74 | 11.9-12.3 | 1570-1571 | 8.9 | 11-12 | 22-24/27 | 1.7 | 2.4-2.5 | 1/1/1 | 970424 | 45-46 | 15 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 14.1/14.9/16.6 |
| rich-icons | 28.3 | 593/588/587 | 8/14/14 | 59.2/58.7/58.6 | 12.3-15.4 | 67-75 | 11.2-12.8 | 1531-1532 | 23.2-23.3 | 37-49 | 50-76/99 | 2.1-2.2 | 3.0-3.4 | 1/1/1 | 970424 | 44 | 28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,114,11,0,0] over 2.3 s, gpu p50/p90/max 14.0/14.7/15.5 |
| rich-full | 27.4 | 597/592/594 | 4/8/7 | 59.5/59.0/59.3 | 13.0-14.3 | 71 | 12.0-12.1 | 1779-1783 | 20.8-20.9 | 43-53 | 59-70/87 | 2.1-2.2 | 2.9-3.2 | 1/1/1 | 970424 | 45 | 26-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,118,8,0,0] over 2.2 s, gpu p50/p90/max 12.2/14.4/18.0 |
| rich-x2 | 27.7 | 525/515/509 | 76/85/91 | 52.3/51.4/50.7 | 13.2-13.6 | 64-65 | 12.4-12.9 | 3062-3073 | 37.0-37.6 | 71-91 | 85-135/161-163 | 2.8-2.9 | 4.2-4.6 | 1/1/1 | 970424 | 41 | 33-34 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,22,67,36,1] over 4.5 s, gpu p50/p90/max 21.5/22.4/26.8 |
| rich-x3 | 27.4 | 365/347/565 | 234/254/39 | 36.4/34.6/56.3 | 16.3-18.4 | 63-76 | 13.5-18.3 | 4601-4614 | 55.6-56.3 | 112-139 | 126-213/243 | 2.7-3.9 | 4.8-7.0 | 1/1/1 | 970424 | 35-46 | 35-42 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,10,36,64,16] over 5.6 s, gpu p50/p90/max 28.5/29.7/32.0 |
| rich-fast | 27.4 | 599/589/601 | 1/12/1 | 59.8/58.8/59.9 | 12.5-15.9 | 67-79 | 11.4-13.3 | 1524 | 18.5-18.6 | 35-40 | 50-54/83 | 2.1-2.2 | 3.1-3.4 | 1/1/1 | 970424 | 43-45 | 26-28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,120,5,0,0] over 2.2 s, gpu p50/p90/max 10.9/14.7/16.6 |
| rich-native | 27.4 | 600/597/601 | 2/4/0 | 59.9/59.6/60.0 | 11.8-14.8 | 69-74 | 11.5-12.4 | 1532-1533 | 18.6 | 34-40 | 43-55/83 | 1.3-1.4 | 1.9-2.2 | 1/1/1 | 970424 | 45-46 | 22-24 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,122,3,0,0] over 2.1 s, gpu p50/p90/max 10.6/14.2/20.5 |
| rich-auto | 27.4 | 585/596/599 | 16/6/2 | 58.4/59.5/59.8 | 13.4-15.3 | 72-80 | 12.2-13.3 | 1531-1532 | 18.6-18.7 | 34-42 | 44-59/83 | 2.1-2.2 | 3.1 | 1/1/1 | 970424 | 44-45 | 26-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,112,13,0,0] over 2.3 s, gpu p50/p90/max 14.6/18.7/23.5 |
| snap-msg | 27.4 | 601/601/598 | 0/0/4 | 60.0/59.9/59.6 | 15.9-16.5 | 74-77 | 12.4-12.9 | 3 | 3.1 | 1 | 8/8 | 1.9 | 3.0-3.1 | 1/1/1 | 970424 | 33-34 | 27 | 0/3/0/0, 0.0; 0/2/0/0, 0.0; 0/2/0/0, 0.0 | [0,121,4,0,0] over 2.2 s, gpu p50/p90/max 14.3/17.3/20.2 |
| snap-msg-fast | 27.0 | 599/599/599 | 2/2/2 | 59.8/59.8/59.8 | 13.6-16.3 | 74-76 | 12.5-12.8 | 3 | 3.0 | 1 | 8/8 | 1.7-1.8 | 2.7-3.0 | 1/1/1 | 970424 | 33 | 26 | 0/2/0/0, 0.0; 0/2/0/0, 0.0; 0/2/0/0, 0.0 | [0,125,1,0,0] over 2.1 s, gpu p50/p90/max 17.8/19.4/22.9 |
| rec-msg | 27.0 | 601/599/601 | 0/2/0 | 60.0/59.8/60.0 | 12.3-16.1 | 71-79 | 11.9-13.1 | 1532-1533 | 18.6-18.7 | 3-4 | 8/8 | 1.5-1.6 | 2.1-2.4 | 1/1/1 | 970424 | 46-47 | 23-24 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 10.6/13.9/14.6 |
| rec-content | 27.4 | 593/601/598 | 8/0/4 | 59.2/59.9/59.7 | 13.0-15.6 | 68-76 | 11.3-12.7 | 1533-1534 | 18.7 | 2 | 6/6 | 1.4 | 2.0-2.2 | 1/1/1 | 970424 | 47-49 | 21-22 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,124,2,0,0] over 2.1 s, gpu p50/p90/max 14.7/18.4/20.4 |
| snap-content | 21.4 | 307/348/322 | 291/252/278 | 30.6/34.7/32.1 | 14.0-14.4 | 47-52 | 15.0-15.3 | 1531-1537 | 18.1-18.8 | 855 | 977/977 | 11.8-12.8 | 20.3-21.1 | 1/1/1 | 970424 | 24-26 | 45-48 | 0/0/0/0, 3514.1; 0/0/0/0, 3678.9; 0/0/0/0, 3608.6 | [0,5,24,81,16] over 6.1 s, gpu p50/p90/max 14.4/14.9/24.5 |
| rich-2 | 24.6 | 597/597/592 | 4/4/8 | 59.6/59.6/59.1 | 12.6-15.1 | 70-74 | 11.7-12.4 | 1533-1534 | 18.6 | 34-40 | 43-63/83 | 2.1-2.2 | 3.0-3.2 | 1/1/1 | 970424 | 43-44 | 26-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,123,2,0,0] over 2.1 s, gpu p50/p90/max 13.8/15.7/19.4 |
| empty-2 | 25.8 | 600/599/599 | 0/2/1 | 59.9/59.8/59.8 | 8.9-13.1 | 47-48 | 7.9-8.0 | 1 | 1.0 | 1 | 8/8 | 1.8 | 2.7-2.9 | 1/1/1 | 970424 | 33-34 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 8.7/9.1/10.7 |
| rich-r2 | 24.9 | 595/593/595 | 4/8/6 | 59.3/59.1/59.4 | 12.5-14.8 | 67-71 | 11.3-12.0 | 1532-1534 | 18.6 | 34-43 | 43-67/83 | 2.1-2.2 | 3.1-3.3 | 1/1/1 | 970424 | 44 | 26-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,112,13,0,0] over 2.3 s, gpu p50/p90/max 14.3/16.5/20.9 |
| rich-r3 | 25.8 | 591/597/596 | 10/4/6 | 59.0/59.6/59.5 | 14.0-15.1 | 75 | 12.6-12.7 | 1531-1534 | 18.6-18.7 | 35-38 | 50-55/83 | 2.1-2.2 | 3.0-3.1 | 1/1/1 | 970424 | 44-45 | 26-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,119,6,0,0] over 2.2 s, gpu p50/p90/max 11.3/15.2/18.6 |
| snap-msg-r2 | 26.1 | 601/599/600 | 0/2/2 | 60.0/59.8/59.9 | 15.6-16.4 | 74-77 | 12.4-12.9 | 3 | 3.1 | 1 | 8/8 | 1.8-1.9 | 2.9-3.0 | 1/1/1 | 970424 | 33-34 | 26-27 | 0/3/0/0, 0.0; 0/2/0/0, 0.0; 0/3/0/0, 0.0 | [0,124,1,0,0] over 2.1 s, gpu p50/p90/max 17.6/19.8/22.1 |
| snap-msg-r3 | 25.8 | 595/601/601 | 7/0/0 | 59.4/60.0/60.0 | 14.4-16.5 | 76-78 | 12.7-13.0 | 3 | 3.1 | 1 | 8/8 | 1.8-1.9 | 2.8-3.0 | 1/1/1 | 970424 | 33 | 26-27 | 0/3/0/0, 0.0; 0/1/0/0, 0.0; 0/2/0/0, 0.0 | [0,124,1,0,0] over 2.1 s, gpu p50/p90/max 17.7/19.7/24.7 |
| empty-r2 | 25.8 | 600/599/600 | 0/1/0 | 59.9/59.8/59.9 | 9.0-12.7 | 48 | 8.0 | 1 | 1.0 | 1 | 8/8 | 1.8 | 2.7-3.0 | 1/1/1 | 970424 | 34 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 12.7/14.9/17.4 |
| empty-r3 | 25.5 | 601/599/600 | 0/2/1 | 60.0/59.8/59.9 | 8.9-9.0 | 47-48 | 7.9-8.0 | 1 | 1.0 | 1 | 8/8 | 1.7-1.8 | 2.7 | 1/1/1 | 970424 | 34 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 8.5/9.1/11.5 |
| snap-content-r2 | 23.3 | 316/352/358 | 283/247/241 | 31.5/35.1/35.7 | 13.8-14.3 | 44-51 | 13.8-14.3 | 1530-1541 | 18.0-18.5 | 855 | 977/977 | 11.9-13.0 | 19.9-20.5 | 1/1/1 | 970424 | 24-26 | 48-49 | 0/0/0/0, 3667.3; 0/0/0/0, 3756.1; 0/0/0/0, 3692.0 | [0,2,26,81,16] over 6.0 s, gpu p50/p90/max 14.3/14.8/16.3 |

Missed presents per 10 s window, as the mean over a row's windows: `rich`
7.1 (15 windows over five runs, 3 to 17), `rich` with a snapshot boundary
per message 1.7 (9 windows, 0 to 7), `empty` 0.6 (12 windows, 0 to 2).
The other rows are one run of three windows each, so their order among
themselves is not established: `plain` 0, a recording boundary per
message 0.7, `fills=0` 1.3, `drive=native` 2.0, `text=0` 4.0, a recording
boundary on the content 4.0, the full width 6.3, the default cadence
policy 8.0 (the hold stayed at 1), four icons per header 12.

## What it says

Of the client of `4cda47e1`, before any fix:

- **The GPU time per frame is the governor's, not the content's.** Every
  row that draws content reads 11 to 13 ms of GPU busy time per frame at
  a busy share of 65 to 78 percent: 1531 instances in 18.6 draw calls,
  1570 in 8.9, 2345 glyphs in 2 calls, three snapshot quads, and twice
  the column (3070 instances, 12.4 to 12.9 ms at 51 fps). The governor
  moves the clock so the share stays in that band. Only below its lowest
  clock does the figure follow the work: the bare clear 2.4 ms (14
  percent), one opaque window rect 7.9 to 8.1 ms (48 percent), that plus
  all the glyphs 10.1 ms (60 percent), plus the cards and no glyphs 11.0
  ms (65 percent). So at the lowest clock a full-window opaque rect costs
  about 5.6 ms over a clear (the 4x multisampled tiles drawn and
  resolved, where a clear alone resolves nothing), the cards about 3 ms
  for 34 instances, the 1500 glyphs about 2 ms. A GPU figure near the
  period on this tablet is an operating point, as
  [cadence-hold-capacity](cadence-hold-capacity.md) found under a hold.
- **The GPU is not saturated when frames drop.** Two copies run at 51 fps
  with 76 to 91 missed presents per 10 s and the GPU 64 to 65 percent
  busy; three copies at 35 fps and 63 to 76 percent. The frames do not
  fit their deadline; the GPU has time left.
- **A cache of the content does not lower the GPU time.** A snapshot
  boundary per message draws 3 instances in 3 calls and reads 12.4 to
  13.0 ms, a busy share of 74 to 78 percent, a little above the uncached
  row. It lowers the raster thread's CPU (33 percent of a core against
  44) and leaves the UI thread's where it was (26 to 27 percent). Thirty
  message snapshots are 108 MiB of textures at this size (30 boxes of
  1140 px by 408 to 1338 px), and nothing reports them: `/gpu` lists the
  text atlas alone and `/stats` reads `textures: 1`.
- **The missed presents follow the mounted node count.** With the GPU
  time the same in every row, every row over the 2783-node tree misses
  presents (1.7 to 12 per 10 s) with the UI thread at 22 to 30 percent
  of a core, and every row over a few hundred nodes or fewer (`plain`,
  `field`, `empty`) misses 0 to 2 with it at 14 to 20 percent. The
  symptom's own table reads the same: 455 nodes, no miss; 2935 and more,
  never none. The cause is the per-frame walk of the mounted tree named
  below; "The fixes" has its read. `frameWorkMeanMs`, the frame signal
  to the swap call plus the GPU time, is bimodal on this tablet (13 to
  21 ms or 25 to 28 within one row, an empty scroller included) and says
  nothing about a miss.
- **The raster thread's CPU follows the instances, not the draw calls.**
  It reads 42 to 47 percent of a core for 1500 to 2345 instances whether
  they go in 2 calls (`field`, `fills=0`), 8.9 (`plain`) or 18.6
  (`rich`), and 33 to 34 percent for 1, 3 or 34 instances: about 1.8 ms
  a frame for the 1500, over a floor of 5.5 ms that is the swap
  ([android-raster-thread-cpu-per-frame](android-raster-thread-cpu-per-frame.md)).
- **An empty scroller misses presents too**: 0 to 2 per 10 s window with
  one rect drawn, and 2, 0, 2 with nothing drawn at all. That is the
  floor a scroll is read against on this tablet.
- **The frame loop reproduces the symptom at a lower rate than a hand
  does.** The item read 11 to 39 missed presents per 5 s under a finger;
  the loop reads 3 to 17 per 10 s. What a finger adds (the touch batch,
  the pan recognizer, a fling's start) was not measured.

## Where the CPU went, read on the desktop

Read on the client of `4cda47e1`, before the fixes of the next section
but one; the code is described as it was then.

The same six variants on a desktop release client with symbols (x86, an
RTX 3070, 1280 x 720 at scale 1, 607 frames per 10 s in every variant, no
missed present), per-thread CPU per frame from `schedstat` and a `perf`
profile of each thread. The tablet's pattern reproduces at about a
twentieth of the scale: with a snapshot boundary per message the UI
thread still costs 1.37 times the empty row (2.05 times on the tablet).

- **The UI thread walked the whole mounted tree on every rebuilt frame.**
  `lattice/src/plugins/draw.rs` called `flux::gui::tree::node_counts` in
  the stats bookkeeping of every `Commit::Build` frame and kept only the
  total; the other half of the pair is `RenderTree::mounted_count`, a
  stack walk from the root with a hash lookup per node, whose own doc
  says it is not for per-frame use. It ran after the frame's phases were
  recorded, so neither the phases nor the critical-path percentiles held
  it. On the desktop it was 0.046 to 0.052 ms per frame at 2783 nodes and
  0.008 at 456 (about 17 ns a node), 79 percent of what the snapshot and
  recording rows cost over the empty one. The frame record made a
  second walk of the kind, of every cell of every residency grid, for
  two cumulative counters.
- **The raster thread paid for fresh memory every frame.** `walk()` in
  `anvil/src/renderer/walk.rs` built a new `Walked` per draw, so the
  instance vector (192 bytes an instance) was grown from nothing each
  frame, and the upload is a `glBufferData(STREAM_DRAW)` of the whole
  run. On the desktop that was about 640 KB of pages unmapped and mapped
  again and 135 minor page faults per frame, against 0.04 in the
  snapshot and empty rows; the rich row costs 0.40 ms more raster-thread
  CPU per frame than the snapshot row (1.8 ms on the tablet), of which
  our walk is 0.076, the two copies 0.07, the driver 0.07 and the kernel
  0.19. Whether Android's allocator and the Adreno driver fault the same
  way was not measured.
- **What splits the batches.** One `rich` frame is 21 draws: Fill 5,
  Rounded 10, Glyph 324, then Shape 1 and Glyph for each of three
  bullets, Rounded 5, Fill 2, Glyph 451, Rounded 8, Fill 3, Glyph 167,
  and three more bullets. One atlas, one coverage policy, no clip, no
  stencil, no layer. Twelve of the 21 are the six list bullets: an oval
  takes the shape program (`KIND_OVAL` is neither `plain_fill` nor
  `rounded_fill`), so each opens a Shape batch, and the item text after
  it opens a new Glyph batch, because `push_glyphs` joins the last batch
  only. The rest are rounded fills that come after a text run:
  `join_before_last` looks back exactly one batch, so the rim and the
  plain pieces of a split fill join only when the batch before the glyph
  run happens to be of their program. `plain` is 8 draws, `fills=0` 2.

## The pacing mode and the window background

A second batch the next morning (the same client, 16 rows; `sp-` rows
under `SOLIDRT_FRAME_PACING=swapPaced`, `vl-` rows under the touch
default, `vsyncLocked`; `/policies` checked per row):

| tag | start C | frames | missed | fps | gpuExec ms/f | busy % | busy ms/f | inst/f | calls/f | paint draws | painted (latest/max) | js p50 | js p95 | hold | damagePx/f | raster % | ui % | snapshots rast/reuse/rerend/defer (latest walk at each window end), window raster ms | census |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| vl-rich-dbg | 23.3 | 594/596/592 | 7/5/10 | 59.3/59.5/59.0 | 12.3-14.1 | 69-76 | 11.7-12.8 | 1532-1533 | 18.6 | 33-41 | 42-63/83 | 2.0-2.1 | 3.0-3.1 | 1/1/1 | 970424 | 42-43 | 26 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,113,13,0,0] over 2.3 s, gpu p50/p90/max 14.4/18.7/21.4 |
| vl-rich | 28.3 | 593/593/588 | 9/8/14 | 59.1/59.1/58.6 | 12.7-14.3 | 71-73 | 12.0-12.5 | 1532-1533 | 18.5-18.6 | 40-42 | 57-59/83 | 2.1-2.2 | 3.1-3.3 | 1/1/1 | 970424 | 43-44 | 26-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,121,4,0,0] over 2.2 s, gpu p50/p90/max 10.8/18.7/21.8 |
| sp-rich | 23.0 | 592/589/591 | 9/13/11 | 59.0/58.7/59.0 | 13.3-13.8 | 75-78 | 12.8-13.1 | 1531-1532 | 18.6-18.7 | 36-41 | 41-59/83 | 2.1-2.2 | 3.1-3.3 | 1/1/1 | 970424 | 44 | 27-28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,121,4,0,0] over 2.1 s, gpu p50/p90/max 10.6/11.4/15.2 |
| sp-rich-r2 | 26.1 | 590/587/592 | 12/15/9 | 58.8/58.5/59.0 | 12.7-13.3 | 67-75 | 11.4-12.7 | 1532 | 18.6 | 38-45 | 50-55/83 | 2.2 | 3.0-3.2 | 1/1/1 | 970424 | 44-45 | 27-28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,117,8,0,0] over 2.2 s, gpu p50/p90/max 14.0/14.6/19.5 |
| sp-rich-r3 | 27.4 | 588/598/592 | 14/3/10 | 58.7/59.6/59.0 | 12.7-13.8 | 67-77 | 11.3-13.0 | 1532 | 18.6 | 39-45 | 52-56/83 | 2.0-2.2 | 2.9-3.2 | 1/1/1 | 970424 | 38-43 | 24-28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,117,8,0,0] over 2.2 s, gpu p50/p90/max 14.2/15.2/20.0 |
| sp-rich-dbg | 26.4 | 583/586/591 | 18/16/11 | 58.1/58.5/59.0 | 13.8-14.4 | 77-80 | 13.2-13.5 | 1532-1533 | 18.6 | 35-43 | 40-65/83 | 2.1-2.2 | 3.0-3.4 | 1/1/1 | 970424 | 44-45 | 27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,121,4,0,0] over 2.1 s, gpu p50/p90/max 14.3/15.2/17.8 |
| sp-rich-x2 | 23.3 | 540/539/540 | 61/62/62 | 53.8/53.8/53.9 | 13.3-13.4 | 68 | 12.6-12.7 | 3061-3067 | 37.5-37.7 | 63-105 | 69-155/163 | 3.0 | 4.3-4.5 | 1/1/1 | 970424 | 43 | 36 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,82,42,0,1] over 2.8 s, gpu p50/p90/max 15.7/16.6/19.1 |
| sp-rich-x3 | 26.4 | 471/475/478 | 132/126/123 | 46.9/47.3/47.6 | 14.3-14.7 | 67 | 14.0-14.2 | 4591-4598 | 56.0-56.5 | 112-148 | 126-213/243 | 3.6-3.7 | 5.3-5.5 | 1/1/1 | 970424 | 42-43 | 41 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,41,81,3,0] over 3.5 s, gpu p50/p90/max 20.3/21.2/23.1 |
| sp-empty | 26.7 | 598/600/600 | 2/1/2 | 59.7/59.9/59.9 | 11.9-13.9 | 48 | 8.0 | 1 | 1.0 | 1 | 8/8 | 1.9-2.0 | 3.0-3.2 | 1/1/1 | 970424 | 33 | 14-15 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,124,1,0,0] over 2.1 s, gpu p50/p90/max 12.1/14.8/22.7 |
| vl-nofills | 25.8 | 599/597/600 | 2/4/1 | 59.7/59.6/59.8 | 11.3-13.8 | 60-61 | 10.1-10.2 | 1499-1500 | 2.0 | 28-36 | 32-65/67 | 2.1 | 3.0-3.4 | 1/1/1 | 970424 | 41-42 | 26-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,1,0,0] over 2.1 s, gpu p50/p90/max 12.6/15.9/19.9 |
| vl-nofills-nobg | 27.4 | 595/599/596 | 6/1/6 | 59.4/59.8/59.4 | 9.6-11.5 | 37 | 6.2 | 1498-1499 | 1.0 | 28-33 | 37-60/66 | 2.1-2.2 | 3.4 | 1/1/1 | 970424 | 39-40 | 27-28 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,121,5,0,0] over 2.2 s, gpu p50/p90/max 7.2/12.0/14.6 |
| vl-rich-nobg | 25.2 | 602/598/594 | 0/4/7 | 60.0/59.6/59.3 | 11.8-14.2 | 56-58 | 9.4-9.6 | 1530-1532 | 19.1 | 37-40 | 51-54/82 | 2.0-2.2 | 3.1-3.3 | 1/1/1 | 970424 | 41-44 | 25-27 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,120,5,0,0] over 2.2 s, gpu p50/p90/max 10.6/15.0/16.1 |
| vl-plain-r2 | 25.8 | 601/601/601 | 0/0/0 | 60.0/60.0/60.0 | 12.3-12.5 | 71-72 | 11.9 | 1571 | 8.9 | 12-14 | 22-25/27 | 1.7-1.8 | 2.5 | 1/1/1 | 970424 | 42-45 | 15-16 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 14.1/15.0/16.1 |
| vl-plain-r3 | 25.8 | 601/601/602 | 0/0/0 | 60.0/60.0/60.1 | 11.8-12.4 | 70-72 | 11.7-12.0 | 1570-1571 | 8.9 | 11-12 | 21-22/27 | 1.7-1.8 | 2.4-2.5 | 1/1/1 | 970424 | 44-45 | 15-16 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 17.3/19.3/22.1 |
| vl-rec-msg-r2 | 26.1 | 601/601/597 | 0/0/4 | 59.9/60.0/59.6 | 15.3-16.0 | 70-78 | 11.6-13.1 | 1532 | 18.6 | 3-4 | 8/8 | 1.5-1.6 | 2.4-2.5 | 1/1/1 | 970424 | 46 | 24 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.4/11.1/12.8 |
| vl-rec-msg-r3 | 26.1 | 598/597/599 | 3/4/2 | 59.7/59.6/59.8 | 13.4-14.1 | 73-75 | 12.2-12.6 | 1532-1533 | 18.6 | 2-4 | 8/8 | 1.5 | 2.1-2.3 | 1/1/1 | 970424 | 45 | 22-23 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 13.3/16.7/19.1 |

- **The pacing mode is not the cause.** Under `vsyncLocked` the frame
  signal fires 8.0 ms after the vsync in every second
  (`[alloy] pacing: signal delay`, the input-arrival floor of
  `PacingBudget::delay`); under `swapPaced` 0.0. The rich row misses 7,
  5, 10 and 9, 8, 14 presents per window under the first and 9 to 18
  under the second (12 windows, mean 11.8); two copies run at 53.8 fps
  under `swapPaced` against 51. The raster thread's 1/s line reads draw
  3.3 to 4.9 ms and present 3.8 to 5.8 ms in both.
- **The window background costs 4 ms of GPU in a frame with content.**
  Text alone on the background reads 10.1 to 10.2 ms (60 percent busy),
  the same text with `bg=0` 6.2 ms (37 percent); the rich row with
  `bg=0` 9.4 to 9.6 ms against 12.0 to 12.5.
- **Less GPU time alone does not end the misses**: the text-only row at
  6.2 ms still misses 6, 1, 6, over the 2783-node tree.
- `plain` misses nothing in two more runs (9 windows in all); a
  recording boundary per message 0, 0, 4 and 3, 4, 2 (9 windows, mean
  1.7).

## The fixes, read on the tablet

Three clients, each one change on top of the one before, the same rows
(`s1-`: the frame record reads the node total without the walk, and the
residency counters without a walk of every grid cell; `s2-`: anvil keeps
its walk's buffers between draws; `s3-`: an opaque rect over the whole
target as a frame's first draw becomes the frame's clear color):

| tag | start C | frames | missed | fps | gpuExec ms/f | busy % | busy ms/f | inst/f | calls/f | paint draws | painted (latest/max) | js p50 | js p95 | hold | damagePx/f | raster % | ui % | snapshots rast/reuse/rerend/defer (latest walk at each window end), window raster ms | census |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| s1-rich | 28.0 | 603/603/609 | 0/1/0 | 59.9/59.9/60.0 | 12.2-16.0 | 71-83 | 11.8-13.8 | 1532 | 18.6 | 32-51 | 36-78/83 | 2.1-2.3 | 3.0-4.0 | 1/1/1 | 970424 | 41-46 | 16-17 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.7/14.6/17.0 |
| s1-rich-r2 | 25.8 | 606/608/607 | 0/0/0 | 60.0/59.9/60.1 | 12.7-16.1 | 75-79 | 12.5-13.2 | 1532 | 18.6 | 36-41 | 49-56/83 | 2.1-2.4 | 3.0-3.5 | 1/1/1 | 970424 | 45-47 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.5/14.1/16.8 |
| s1-rich-r3 | 26.4 | 603/602/602 | 0/0/0 | 59.9/59.9/59.9 | 12.3-15.9 | 71-76 | 11.9-12.6 | 1532 | 18.6 | 35-39 | 49-51/83 | 2.1-2.3 | 3.0-3.5 | 1/1/1 | 970424 | 44-47 | 16-17 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 15.8/19.8/23.5 |
| s1-empty | 26.7 | 601/601/606 | 1/1/1 | 59.9/59.9/59.9 | 9.0-11.9 | 46-48 | 7.7-8.0 | 1 | 1.0 | 1 | 8/8 | 1.3-1.8 | 2.5-2.9 | 1/1/1 | 970424 | 25-34 | 11-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 12.6/15.0/16.6 |
| s1-snap-msg | 26.4 | 603/603/601 | 0/0/3 | 60.0/60.0/59.8 | 14.0-16.4 | 74-77 | 12.4-12.8 | 3 | 3.1 | 1 | 8/8 | 1.6-2.0 | 2.7-3.2 | 1/1/1 | 970424 | 31-36 | 13-15 | 0/2/0/0, 0.0; 0/2/0/0, 0.0; 0/2/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 14.5/18.5/20.6 |
| s1-icons | 26.7 | 606/604/601 | 1/0/1 | 59.9/60.0/59.8 | 11.8-13.2 | 68-75 | 11.4-12.6 | 1532 | 23.2 | 42-43 | 60-64/99 | 2.1-2.2 | 3.0 | 1/1/1 | 970424 | 46-47 | 17 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 12.8/15.0/18.9 |
| s1-x2 | 26.7 | 599/597/598 | 4/4/5 | 59.6/59.4/59.5 | 14.3-15.3 | 71-72 | 12.0-12.1 | 3062-3065 | 37.6-37.7 | 69-81 | 83-101/163 | 3.0-3.1 | 3.9-4.1 | 1/1/1 | 970424 | 50-51 | 21 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 15.0/16.5/19.6 |
| s1-nofills | 28.6 | 600/602/602 | 1/1/2 | 59.8/60.0/59.9 | 11.9-15.1 | 60-62 | 10.1-10.3 | 1499-1500 | 2.0 | 28-32 | 44-47/67 | 2.2 | 3.2-3.5 | 1/1/1 | 970424 | 42-44 | 17 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,1,0,0] over 2.1 s, gpu p50/p90/max 10.4/11.1/15.7 |
| s2-rich | 29.8 | 599/600/605 | 1/1/0 | 59.7/59.8/60.1 | 12.0-14.2 | 69-74 | 11.5-12.5 | 1532 | 18.6-18.7 | 33-46 | 39-69/83 | 2.1-2.3 | 3.0-3.4 | 1/1/1 | 970424 | 44 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 14.2/16.8/19.8 |
| s2-rich-r2 | 25.8 | 605/603/606 | 1/0/0 | 59.9/60.0/60.1 | 13.4-16.4 | 70-82 | 11.7-13.6 | 1532 | 18.6 | 36-37 | 49-54/83 | 2.2-2.5 | 3.3-3.7 | 1/1/1 | 970424 | 43-45 | 17-19 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 17.8/19.6/21.9 |
| s2-rich-r3 | 26.7 | 601/600/602 | 0/2/0 | 60.0/59.8/60.0 | 14.9-16.0 | 73-77 | 12.2-12.9 | 1532 | 18.6 | 40 | 55-58/83 | 2.3-2.4 | 3.5-3.6 | 1/1/1 | 970424 | 44-45 | 18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 14.0/16.5/18.1 |
| s2-empty | 26.4 | 604/606/604 | 1/0/0 | 59.9/60.1/60.0 | 8.8-14.6 | 47-48 | 7.9-8.0 | 1 | 1.0 | 1 | 8/8 | 1.6-1.9 | 2.6-3.0 | 1/1/1 | 970424 | 33-34 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 8.4/9.1/11.7 |
| s2-snap-msg | 26.4 | 603/601/602 | 0/0/0 | 59.9/59.9/60.0 | 13.2-13.9 | 76-78 | 12.7-13.0 | 3 | 3.1 | 1 | 8/8 | 1.7-1.8 | 2.6-2.8 | 1/1/1 | 970424 | 34-36 | 14 | 0/3/0/0, 0.0; 0/2/0/0, 0.0; 0/1/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 17.5/19.7/21.5 |
| s2-icons | 27.0 | 601/600/599 | 0/2/2 | 59.9/59.8/59.7 | 11.4-16.3 | 65-79 | 10.9-13.3 | 1532-1533 | 23.2 | 39-54 | 49-90/99 | 2.3-2.5 | 3.2-3.8 | 1/1/1 | 970424 | 44-46 | 18-19 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 13.9/16.6/18.4 |
| s2-x2 | 27.4 | 597/600/598 | 4/2/4 | 59.5/59.8/59.6 | 13.7-15.3 | 72 | 12.0-12.1 | 3062-3063 | 37.6-37.7 | 65-95 | 79-147/163 | 3.0-3.1 | 4.2 | 1/1/1 | 970424 | 48 | 22 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,124,1,0,0] over 2.1 s, gpu p50/p90/max 12.8/16.5/19.5 |
| s2-nofills | 28.3 | 601/601/600 | 0/0/0 | 59.9/60.0/59.8 | 10.6-15.4 | 59-62 | 9.9-10.3 | 1499 | 2.0 | 31-32 | 37-44/67 | 2.2-2.3 | 3.3-3.6 | 1/1/1 | 970424 | 39-41 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.5/11.4/13.4 |
| s3-rich | 26.4 | 602/601/599 | 0/0/3 | 60.0/59.9/59.7 | 10.2-14.9 | 58-59 | 9.7-9.9 | 1531 | 19.1-19.2 | 34-53 | 40-79/83 | 2.1-2.3 | 3.2-3.7 | 1/1/1 | 970424 | 42-44 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.0/10.8/13.3 |
| s3-rich-r2 | 25.8 | 601/601/601 | 0/0/0 | 59.9/60.0/60.0 | 14.8-14.9 | 56-58 | 9.4-9.7 | 1531 | 19.1-19.2 | 33-40 | 42-56/83 | 2.2 | 3.3-3.5 | 1/1/1 | 970424 | 43-44 | 17 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 16.4/18.1/20.9 |
| s3-rich-r3 | 26.4 | 600/599/602 | 2/2/1 | 59.8/59.8/60.0 | 12.1-14.9 | 58 | 9.6-9.7 | 1531 | 19.2 | 38-40 | 47-58/83 | 2.2-2.3 | 3.4-3.6 | 1/1/1 | 970424 | 43-44 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 16.9/19.2/22.0 |
| s3-empty | 27.0 | 600/599/599 | 0/2/1 | 59.9/59.8/59.8 | 2.7-9.5 | 13 | 2.2 | 0 | 0.0 | 1 | 8/8 | 1.8-1.9 | 2.7-3.3 | 1/1/1 | 970424 | 30-31 | 14-15 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 7.0/9.1/10.6 |
| s3-snap-msg | 25.8 | 602/601/601 | 0/0/1 | 60.0/59.9/59.9 | 9.3-13.4 | 50 | 8.4 | 2 | 2.1 | 1 | 8/8 | 1.8-1.9 | 2.9-3.2 | 1/1/1 | 970424 | 34-35 | 14-15 | 0/3/0/0, 0.0; 0/2/0/0, 0.0; 0/2/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 12.9/14.3/16.8 |
| s3-icons | 28.3 | 599/601/601 | 2/0/0 | 59.7/59.9/59.9 | 13.0-14.6 | 59 | 9.8-9.9 | 1531-1532 | 23.6-23.7 | 38-51 | 51-79/99 | 2.4-2.5 | 3.6-3.7 | 1/1/1 | 970424 | 44-45 | 18-19 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 13.7/15.7/18.8 |
| s3-x2 | 27.0 | 600/594/600 | 2/8/2 | 59.8/59.2/59.8 | 12.7-13.9 | 71-72 | 11.8-12.0 | 3062-3065 | 38.0-38.2 | 67-83 | 77-131/163 | 2.4-3.0 | 3.9-4.3 | 1/1/1 | 970424 | 36-49 | 18-22 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,120,5,0,0] over 2.2 s, gpu p50/p90/max 15.5/17.3/19.5 |
| s3-nofills | 28.0 | 599/601/601 | 2/0/0 | 59.8/60.0/59.9 | 7.0-12.2 | 38 | 6.3-6.4 | 1499 | 1.0 | 29-31 | 37-49/67 | 2.2-2.4 | 3.5-3.8 | 1/1/1 | 970424 | 38-40 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.6/12.6/14.2 |

- **Without the per-frame tree walk the rich column misses what the
  empty scroller misses**: 1 present in 9 windows (the empty row 1, 1,
  1), where it missed 7 to 9 per window; four icons per header 1, 0, 1
  where it read 8, 14, 14; two copies hold 59.5 fps with 4, 4, 5 misses
  where they ran at 51 fps with 76 to 91. The UI thread falls from 26 to
  28 percent of a core to 16 to 17: the walk was about 1.7 ms a frame
  at 2783 nodes on this tablet (0.05 ms on the desktop).
- **Kept walk buffers change nothing the tablet shows**: the raster
  thread reads 43 to 45 percent before and after. On the desktop its
  minor page faults per frame fall from 135 to 64 in the rich row; the
  rest is the driver's own, in the upload's `glBufferData`.
- **The clear in place of the background rect takes a fifth off the
  GPU time** (the `s3-` rows were read with the clear unscissored, which
  also colored the one glass column outside the renderer's target; the
  final build's rows below are the ones that count): the rich row from 11.5 to 13.6 ms to 9.4 to 9.9 (a busy
  share of 56 to 59 percent), the empty scroller from 8.0 to 2.2, the
  snapshot row from 12.7 to 8.4. The misses do not move; they were at
  the floor. The rich row draws one instance fewer in half a draw call
  more (19.1 against 18.6): without the background's fill batch a later
  plain fill has no batch to join.

## The final build, read on the tablet and on Windows

The same rows on the build with everything in (the clear scissored to
the renderer's target, a snapshot over the texture limit painting as if
it had no boundary, snapshot textures in the inventory, engine threads
keeping their names), every picture checked on the glass:

| tag | start C | frames | missed | fps | gpuExec ms/f | busy % | busy ms/f | inst/f | calls/f | paint draws | painted (latest/max) | js p50 | js p95 | hold | damagePx/f | raster % | ui % | snapshots rast/reuse/rerend/defer (latest walk at each window end), window raster ms | census |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| f-rich | 23.6 | 602/601/601 | 0/0/0 | 59.9/59.9/59.9 | 12.4-15.4 | 63-64 | 10.5-10.6 | 1531-1532 | 19.1-19.2 | 32-45 | 39-70/83 | 2.3 | 3.4-3.5 | 1/1/1 | 970424 | 43-44 | 18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 14.1/16.8/18.7 |
| f-empty | 25.8 | 601/601/600 | 0/0/0 | 60.0/60.0/59.9 | 3.8-6.0 | 19 | 3.2 | 0 | 0.0 | 1 | 8/8 | 1.8 | 2.7-3.0 | 1/1/1 | 970424 | 31 | 14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 3.3/4.2/5.7 |
| f-rich-r2 | 24.9 | 601/601/601 | 0/0/0 | 60.0/60.0/60.0 | 11.0-13.3 | 62-63 | 10.4-10.6 | 1531 | 19.1-19.2 | 34-41 | 44-60/83 | 2.2-2.3 | 3.2-3.5 | 1/1/1 | 970424 | 41-43 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 14.3/16.6/18.7 |
| f-snap-msg | 26.1 | 601/602/602 | 0/0/0 | 59.9/60.0/60.0 | 11.9-15.2 | 56-57 | 9.4-9.5 | 2 | 2.1 | 1 | 8/8 | 1.9 | 3.1-3.3 | 1/1/1 | 970424 | 34-35 | 15 | 0/3/0/0, 0.0; 0/2/0/0, 0.0; 0/2/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 9.3/10.1/12.1 |
| f-rich-r3 | 25.8 | 602/601/602 | 0/0/0 | 60.1/60.0/60.0 | 10.9-11.0 | 62 | 10.4 | 1531 | 19.1-19.2 | 33-43 | 42-63/83 | 2.1-2.2 | 3.0-3.3 | 1/1/1 | 970424 | 41-42 | 17 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.9/11.7/12.7 |
| f-nofills | 26.1 | 600/601/602 | 1/0/0 | 59.8/60.0/60.1 | 7.0-12.3 | 39-40 | 6.5-6.6 | 1498-1499 | 1.0 | 29-31 | 38-47/67 | 2.2-2.4 | 3.5-4.0 | 1/1/1 | 970424 | 38 | 17-19 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.5/12.9/14.8 |
| f-rec-msg | 26.7 | 602/601/601 | 0/0/0 | 60.0/60.0/59.9 | 11.1-15.8 | 63-64 | 10.5-10.7 | 1531-1532 | 19.1-19.2 | 3-4 | 8/8 | 1.5-1.7 | 2.5-2.7 | 1/1/1 | 970424 | 42-45 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.9/11.5/12.4 |
| f-x2 | 26.4 | 600/596/602 | 2/6/0 | 59.8/59.4/60.0 | 15.5-15.9 | 74-75 | 12.5 | 3062-3064 | 38.1-38.2 | 67-87 | 79-133/163 | 3.1-3.2 | 4.4-4.5 | 1/1/1 | 970424 | 49 | 22-23 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 16.2/17.8/20.9 |
| f-icons | 27.4 | 601/602/601 | 0/0/1 | 59.9/60.0/59.9 | 11.0-15.4 | 63-64 | 10.5-10.6 | 1531-1532 | 23.6-23.7 | 38-50 | 51-75/99 | 2.2-2.3 | 3.3-3.5 | 1/1/1 | 970424 | 42-44 | 18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 10.9/11.6/13.4 |
| f-empty-r2 | 26.7 | 601/601/601 | 0/0/0 | 60.0/60.0/60.0 | 3.7 | 19 | 3.2 | 0 | 0.0 | 1 | 8/8 | 1.8 | 2.6-2.7 | 1/1/1 | 970424 | 31 | 14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 3.2/4.0/5.3 |
| f-snap-content | 25.5 | 601/601/602 | 0/0/0 | 60.0/60.0/60.0 | 10.9-15.4 | 62-64 | 10.4-10.6 | 1531 | 19.1-19.2 | 33-43 | 41-63/83 | 2.2-2.3 | 3.3-3.7 | 1/1/1 | 970424 | 42-44 | 17-18 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,125,0,0,0] over 2.1 s, gpu p50/p90/max 10.8/11.8/12.7 |
| f-rec-msg-r2 | 26.1 | 601/601/600 | 0/0/1 | 59.9/60.0/59.9 | 11.1-14.0 | 63 | 10.5-10.6 | 1531-1532 | 19.1-19.2 | 3-4 | 8/8 | 1.6 | 2.5-2.6 | 1/1/1 | 970424 | 43 | 13-14 | 0/0/0/0, 0.0; 0/0/0/0, 0.0; 0/0/0/0, 0.0 | [0,126,0,0,0] over 2.1 s, gpu p50/p90/max 14.6/17.6/19.1 |

- **The rich column misses no present**: 0 in nine windows over three
  runs, the empty scroller 0 in six, where the first client missed 7 to
  9 per window. A recording boundary per message 0, 0, 0 and 0, 0, 1,
  four icons per header 0, 0, 1, two copies 2, 6, 0 at 59.4 to 60 fps.
- **The scissored clear keeps most of what the fold gains**: the empty
  scroller reads 3.2 ms of GPU busy time per frame (8.0 as a rect, 2.2
  with the clear unscissored), the rich row 10.4 to 10.6 (11.5 to 13.6
  before the fold), text alone 6.5 to 6.6 (9.9 to 10.3). On this tablet
  the scissor is one column short of the surface
  ([window-edge-column-undrawn](../backlog/window-edge-column-undrawn.md)).
- **The glass is what it was before the fold.** The rightmost column, x
  1999 over the app surface's height, reads black in all twelve rows
  (989 black pixels, 99 of a translucent system overlay at (75,75,75), 4
  edge pixels), as on every client before the fold; column 1998 and ten
  points away from content read the background, (15,19,24).
- **The fold on ANGLE over D3D11** (a GTX 1650, the commit `afae6fcb`):
  the GL pixel test passes in all eleven cases, the three that compare
  storage larger than the target among them, and in a real window the
  window's own framebuffer (read through the window tap by a one-frame
  `record`) holds the theme's background before and after a tap on the
  theme switch, also on a frame whose only op is the background, which
  drew 0 instances in 0 calls. The glass was not read there: the PC's
  desktop was locked.
- **Thread names**: `/proc/<pid>/task/*/comm` reads `sol-raster`,
  `sol-ui` and `sol-vsync` and no `Thread-N`. A second, nearly idle
  thread also reads `sol-ui` (the third thread after `sol-raster`): a
  thread spawned from the UI thread with no name of its own.

## A snapshot boundary over the texture limit

`boundary=snapshot at=content` asks for one snapshot of the whole content:
17,024 pt, 25,537 px on the tablet, over its `maxTextureSize` of 16,384.
On the client of `4cda47e1` the tablet painted it inline with no culling
on every frame (977 nodes and 855 draws against 47 to 58 and 37 to 41),
spent about 360 ms of UI-thread time per second in the raster attempts
(`snapshotRasterMs` 3514 to 3756 per 10 s window), and ran at 31 to 36
fps with a correct picture and no warning in the log but the slow-frame
line. On the desktop (limit 32,768, a content of 41,879 px) the same
case logged "snapshot rasterization failed ... offscreen framebuffer
incomplete: 0x8cd6; painting inline" and a latched GL error on every
frame. The
limit a device reports is in `/clients` under `clients[].gpu.limits`, not
in `/gpu`.


With the over-limit path in (the final build above) the same row paints
41 to 63 nodes per frame at 60 fps with no raster attempt and no missed
present, the tree record of the content node reads `snapshotInline:
true`, and the client's log holds one line for it ("Node 11 is a snapshot
boundary of 2000x25535 texels, over the GPU's texture limit of 16384: it
paints as if it had no boundary"; on Android that is logcat, not the dev
server's `/logs`). A snapshot per message reads 30 texture entries
labelled `snapshot` in `/gpu`, each with its node, 113,452,800 bytes in
the group, and `textures: 31` in `/stats`: a root `/snapshot` paints
every message once, and a snapshot keeps its texture for as long as its
node lives.

## Not measured

- The GPU clock: the kgsl clock nodes are permission-denied, so the
  clock is inferred from the load ladder.
- A profile of the two threads on the tablet (`simpleperf`): the walk's
  cost there is read from the before and after, the page faults not at
  all.
- The TV. It was not available; only the tablet and the desktop were
  read.
- A hand on the glass: every row is driven by a frame loop.
- Kernel stacks on the desktop (`perf_event_paranoid` 2), and the
  driver's own split of draw validation, upload and swap (stripped).
