---
title: Desktop GPU frame time probe - the tables per stack
description: What alloy/examples/frame_time_probe.rs read on each desktop GL stack - one TIME_ELAPSED span over the frame reads the refresh period on a light frame until a flush follows it; when the GPU is saturated about 1 ms passes at the first command into another target after the rig draw, whatever the target, which reversed the plan's split into two spans; the tables of the three slots, and what is still to read.
created: 2026-12-23
---

# Desktop GPU frame time probe

The probe of
[desktop-gpu-frame-time-includes-buffer-wait](../done/desktop-gpu-frame-time-includes-buffer-wait.md):
`alloy/examples/frame_time_probe.rs`, release only:

```
cargo run -p alloy --release --example frame_time_probe
```

Its doc lists the phases. Each row is 60 warm-up frames and 300 measured
frames at one load (light, half a period, 1.3 periods, and for P and DS
0.9 of a period). The reference of
a load is the rig draw plus the resolve, each in a `TIME_ELAPSED` query
closed by `glFinish`, median of 20. A reading is right when its median is
within the larger of 0.5 ms and 15% of the reference at every load, and
the light load reads under a quarter period. Columns: `content` and
`window` are the two spans of the two-span phases (in A3, `content` is
S1-S0); `S2-S1` is the GPU clock across the step after the rig draw (in A3
the first window command); `cpuSpan`, `cpuFBO0` and `cpuSwap` are CPU
walls.

## Linux, Wayland: NVIDIA RTX 3070, Hyprland, 60 Hz

GLES 3.2 NVIDIA 620.85.02, SDL video driver `wayland`,
`GL_EXT_disjoint_timer_query` listed, `TIMESTAMP` answers, 59.95 Hz.

The reads, 2026-12-23, each run alone with nobody at the desktop:

- **Slot 1** (09:35 to 09:42, the probe of 85ae4f0c): four runs. The
  window was tiled on a workspace with two other windows, one of them a
  browser. Drawable 2560x1440 in run 1, 873x1432 in the other three, the
  same within each run, no resize. That probe's E was the best of C to D3
  plus the flush, which in the full run was D3, not a shipped design; its
  rows are not used below.
- **Slot 2** (10:02 to 10:11, the probe of 17914585): a full run and a
  repeat run (`R A3 L0 L1`), the window alone on an empty workspace, other
  lanes building on the machine (load average 11 to 13). Drawable
  2519x1432 in both, 300 samples in every row, no invalid row, about 45
  presents/s at the over load and 60 at light and half. Both runs ended
  NOT CLEAN for one reason: the light reference moved from 0.503 to 0.471
  and 0.470 ms (-6.3%, -6.5%, 0.03 ms), the half -1.1% and -1.4%, the over
  +0.1% and -0.4%. The over-load lines stand. The probe now bounds a drift
  by the larger of 5% and 0.1 ms, so a light reference this quiet stands.
- **Slot 3** (10:36 to 10:43, the probe of 6fcb4b20): two runs of
  `LM DS LE L1 DF R`, the window alone on an empty workspace (load
  average 12 to 17 from other lanes). Drawable 2519x1432, both runs
  `run: clean`.

The over load across the runs (median [p10 p90], ms):

| run | reference | C | C window | D1 | D1 window | CF | CF window | DF | DF window | A3 S2-S1 |
|---|---|---|---|---|---|---|---|---|---|---|
| slot 1 run 1 (2560x1440) | 20.208 | 21.000 [20.813 21.190] | 0.707 | 20.360 [20.358 20.362] | 0.066 | - | - | - | - | 0.645 |
| slot 1 run 2 | 21.851 | 22.865 [22.472 23.587] | 1.057 | 21.755 [21.657 21.905] | 0.029 | - | - | - | - | 1.033 |
| slot 1 run 3 | 21.693 | 22.902 [22.514 23.241] | 1.058 | 21.901 [21.843 21.913] | 0.029 | - | - | - | - | 1.039 |
| slot 1 full | 20.320 | 21.215 [20.826 22.059] | 1.043 | 20.204 [20.169 20.255] | 0.028 | - | - | - | - | 1.023 |
| slot 2 full | 20.148 | 21.025 [20.959 22.104] | 0.749 | 20.339 [20.329 20.358] | 0.063 | 21.403 [21.088 22.273] | 1.002 | 20.483 [20.474 20.506] | 0.063 | 0.687 |
| slot 2 repeat | 20.260 | - | - | - | - | - | - | - | - | 0.677 |

The repeat block at the over load (round medians, ms):

| run | C | D1 | CF | DF |
|---|---|---|---|---|
| slot 2 full | 21.174 21.504 20.860 | 20.487 20.185 20.185 | 21.144 21.100 20.863 | 20.185 20.186 20.186 |
| slot 2 repeat | 20.877 20.878 20.891 | 20.197 20.198 20.200 | 20.883 20.886 20.875 | 20.198 20.200 20.202 |

The slot 2 full run (its `full.txt`):

```
load light (76 iterations): references rig 0.459 + resolve 0.044 ms at the start, period 16.681 ms
  ph       ref   reading med [p10 p90]    n  content   window    S2-S1  cpuSpan  cpuFBO0  cpuSwap   pres/s fenceTO  disj
  A      0.503  16.628 [16.116 17.149]  300        -        -        -    0.040    0.014   16.591     59.9       0     0
  A2     0.503  16.627 [16.122 17.160]  300        -        -        -    0.045    0.012   16.587     59.9       0     0
  A3     0.503  16.627 [16.113 17.120]  300    0.465        -    0.002    0.055    0.009   16.557     60.0       0     0
      marks: S0-Sb 0.001, S1-S0 0.465, S2-S1 0.002, S3-S2 16.165, Se-S3 0.001
  B      0.503     0.526 [0.497 0.527]  300        -        -        -    0.043    0.013   16.598     59.9       0     0
  C      0.503  16.466 [15.887 17.170]  300    0.465   16.012        -    0.078    0.026   16.497     60.0       0     0
  D1     0.503  16.555 [15.960 17.130]  300    0.464   16.092        -    0.060    0.005   16.548     59.9       0     0
  D2     0.503  16.554 [15.870 17.185]  300    0.465   16.090        -    0.062    0.010   16.564     59.9       0     0
  D3     0.503  16.490 [15.861 17.214]  300    0.465   16.031        -    0.076    0.016   16.523     59.9       0     0
  CF     0.503     0.526 [0.496 0.527]  300    0.465    0.061        -    0.063    0.018   16.540     60.0       0     0
  DF     0.503     0.526 [0.496 0.528]  300    0.465    0.061        -    0.058    0.005   16.558     59.9       0     0
  OF     0.503     0.526 [0.496 0.527]  300    0.465    0.061        -    0.051    0.004   16.572     59.9       0     0
  OP     0.503     0.526 [0.497 0.527]  300    0.465    0.061        -    0.067    0.005   16.548     59.9       0     0
  L0     0.547     0.571 [0.539 0.573]  300    0.512    0.059        -    0.085    0.004   16.510     59.9       0     0
  L1     0.547     0.571 [0.539 0.573]  300    0.512    0.059        -    0.071    0.003   16.548     60.0       0     0
  G      0.503     0.582 [0.556 0.602]  300        -        -        -    0.814    0.016   15.834     60.0       0     0

load half (1455 iterations): references rig 7.803 + resolve 0.043 ms at the start, period 16.681 ms
  ph       ref   reading med [p10 p90]    n  content   window    S2-S1  cpuSpan  cpuFBO0  cpuSwap   pres/s fenceTO  disj
  A      7.846  16.618 [16.152 17.127]  300        -        -        -    0.040    0.013   16.591     59.9       0     0
  A2     7.846  16.578 [16.139 17.164]  300        -        -        -    0.044    0.012   16.586     59.9       0     0
  A3     7.846  16.559 [16.141 17.121]  300    7.725        -    0.002    0.048    0.009   16.581     59.9       0     0
      marks: S0-Sb 0.002, S1-S0 7.725, S2-S1 0.002, S3-S2 8.589, Se-S3 0.001
  B      7.846     7.785 [7.782 8.196]  300        -        -        -    0.058    0.017   16.539     59.9       0     0
  C      7.846  16.541 [16.010 17.130]  300    7.726    8.815        -    0.059    0.018   16.525     60.0       0     0
  D1     7.846  16.460 [16.040 16.992]  300    7.728    8.733        -    0.060    0.005   16.540     60.0       0     0
  D2     7.846  16.426 [16.047 17.042]  300    7.728    8.698        -    0.064    0.010   16.509     60.0       0     0
  D3     7.846  16.472 [16.061 16.952]  300    7.728    8.737        -    0.069    0.015   16.511     59.9       0     0
  CF     7.846     7.835 [7.786 8.243]  300    7.772    0.060        -    0.046    0.014   16.583     59.9       0     0
  DF     7.846     7.836 [7.833 7.844]  300    7.775    0.060        -    0.056    0.005   16.546     59.9       0     0
  OF     7.846     7.838 [7.833 7.844]  300    7.775    0.060        -    0.061    0.005   16.568     59.9       0     0
  OP     7.846     7.838 [7.833 7.845]  300    7.777    0.060        -    0.069    0.005   16.518     60.0       0     0
  L0     7.889     7.880 [7.876 8.290]  300    7.822    0.058        -    0.079    0.004   16.527     59.9       0     0
  L1     7.889     7.881 [7.876 8.291]  300    7.822    0.057        -    0.079    0.004   16.533     59.9       0     0
  G      7.846     7.896 [7.877 8.311]  300        -        -        -    8.255    0.015    8.375     60.0       0     0

load over (3803 iterations): references rig 20.105 + resolve 0.043 ms at the start, period 16.681 ms
  ph       ref   reading med [p10 p90]    n  content   window    S2-S1  cpuSpan  cpuFBO0  cpuSwap   pres/s fenceTO  disj
  A     20.148  21.050 [20.985 22.144]  300        -        -        -    0.039    0.013   16.656     45.3       0     0
  A2    20.148  21.064 [21.003 22.152]  300        -        -        -    0.043    0.012   16.675     45.3       0     0
  A3    20.148  21.064 [21.003 22.154]  300   20.310        -    0.687    0.047    0.008   16.662     45.4       0     0
      marks: S0-Sb 0.001, S1-S0 20.310, S2-S1 0.687, S3-S2 0.063, Se-S3 0.001
  B     20.148  21.066 [21.007 22.000]  300        -        -        -    0.084    0.026   16.682     45.2       0     0
  C     20.148  21.025 [20.959 22.104]  300   20.271    0.749        -    0.061    0.018   16.713     45.4       0     0
  D1    20.148  20.339 [20.329 20.358]  300   20.275    0.063        -    0.063    0.005   16.656     45.4       0     0
  D2    20.148  20.352 [20.330 20.511]  300   20.285    0.062        -    0.078    0.011   16.674     45.3       0     0
  D3    20.148  20.347 [20.329 20.511]  300   20.283    0.062        -    0.069    0.014   16.628     45.2       0     0
  CF    20.148  21.403 [21.088 22.273]  300   20.431    1.002        -    0.061    0.017   16.641     44.7       0     0
  DF    20.148  20.483 [20.474 20.506]  300   20.420    0.063        -    0.045    0.004   16.689     45.2       0     0
  OF    20.148  20.487 [20.479 20.511]  300   20.422    0.063        -    0.060    0.004   16.654     45.2       0     0
  OP    20.148  20.486 [20.480 20.511]  300   20.422    0.065        -    0.074    0.005   16.630     44.9       0     0
  L0    20.191  21.222 [21.153 22.306]  300   21.163    0.058        -    0.082    0.004   16.641     44.8       0     0
  L1    20.191  21.492 [21.158 22.303]  300   21.434    0.058        -    0.084    0.004   16.627     44.6       0     0
  G     20.148  21.733 [21.191 22.306]  300        -        -        -   22.082    0.012    0.070     44.6       0     0

```

Slot 3 at the over load (median [p10 p90], ms; run 1 / run 2):

| row | reference | reading | content | window | the step after the rig draw (S2-S1) | the bind of FBO 0 after it |
|---|---|---|---|---|---|---|
| DS (1 px clear of a scratch target) | 20.187 / 20.151 | 21.330 [20.991 22.122] / 21.249 [20.826 21.939] | 21.267 / 21.185 | 0.062 / 0.062 | 0.965 / 1.054 | 0.002 / 0.002 |
| LM (resolve into the layer) | 20.230 / 20.193 | 21.388 [21.032 22.160] / 21.207 [20.860 21.982] | 21.330 / 21.150 | 0.058 / 0.058 | 1.026 / 1.017 | 0.002 / 0.002 |
| L1 | 20.230 / 20.193 | 21.373 [21.027 22.157] / 21.203 [20.855 21.976] | 21.314 / 21.146 | 0.058 / 0.057 | - | - |
| LE (content span ended before the resolve) | 20.187 / 20.151 | 20.346 [20.338 20.365] / 20.183 [20.167 20.194] | 20.287 / 20.126 | 0.058 / 0.058 | - | - |
| DF | 20.187 / 20.151 | 20.225 [20.218 20.250] / 20.189 [20.173 20.200] | 20.161 / 20.126 | 0.065 / 0.063 | - | - |

Slot 3's repeat block (round medians, ms): C 21.332 21.512 21.506 / 21.235
21.501 21.253 against D1 20.512 20.519 20.523 / 20.188 20.266 20.268; CF
21.497 21.499 21.516 / 21.239 21.240 21.266 against DF 20.522 20.522
20.341 / 20.188 20.269 20.271. CF above DF by 1.042 / 1.006 ms.

What was read:

- **The flush.** Without a flush after the span, every phase reads about
  one period at the light and half loads, whatever the acquire (A, A2,
  A3, C, D1, D2, D3: 16.4 to 16.6 ms in slot 2). With one, the reading is
  the work: D1 16.555 against DF 0.526 ms at light (reference 0.503), D1
  16.460 against DF 7.836 at half (DF's content span 7.775); B reads 0.526
  and 7.785. The A3 marks show the GPU clock idle between S2 and S3 (16.2
  ms at light, 8.6 at half): the resolve's timestamp lands about one
  period after the one before it. The raster thread does not block inside
  the span (`cpuSpan` under 0.1 ms), and the swap's CPU wall is about one
  period. Read as: the span's end stays in the client's command buffer
  until the swap submits it. What inside the swap holds the submission
  back was not read.
- **The flush's placement.** OF (the flush right after the window span,
  then an overlay draw) and OP (the overlay draw, then the flush directly
  before the swap) read the same at every load in slot 2: 0.526 / 0.526,
  7.838 / 7.838, 20.487 / 20.486 ms, window spans at the over load 0.063 /
  0.065. This desktop can show only that the later flush does no harm to
  the reading; the reason to take it (no split window pass on a
  single-sample tiler) cannot be read here. OP is the probe's best case:
  in the product the overlay's rasterization and the window taps sit
  between the span's end and the flush. The product flushes before the
  present; the in-situ read confirms it there.
- **The saturated GPU's millisecond.** At the over load only (at light
  and half 0.002 to 0.003 ms), about 0.65 to 1.05 ms passes on the GPU
  clock at the first command into another target after the rig draw, with
  the CPU not blocking: at A3's clear of FBO 0 (0.65 to 1.04 ms, six
  runs), at DS's clear of a scratch target (0.965, 1.054), at LM's resolve
  into a layer (1.026, 1.017); the bind of FBO 0 after the scratch clear or
  the layer resolve carries 0.002 ms. So it is not a wait for the window's
  buffer: it belongs to the first command into another target after a
  saturated rig draw, whatever the target. What the time is was not
  separated. A burst reference (the rig draw alone, closed by a finish)
  does not contain it; phase G, a CPU wall from finish to finish around
  the whole draw, reads the same or more (21.733 ms in slot 2's full run
  against a reference of 20.148), so the frame does take that time.
- **Why the plan's two spans went.** Decisions 3 and 4 split the frame at
  its first window command and bound FBO 0 between the spans (the
  "acquire"). On the rig route the bind moves the millisecond out of both
  spans, because it lands at the bind's place, the first command into
  another target: C reads 0.64 to 1.11 ms above D1 in five runs, CF above DF
  in every repeat round of four runs (0.67 to 1.18 ms a round, means 0.68
  to 1.04), and in the tables their p10 to p90 ranges never overlap. On a layer route the first such command is the
  resolve into the layer, inside the content span: L0 and L1 both read 0.6 to
  1.3 ms above their reference (slot 2: 21.222 and 21.492 against 20.191
  in the full run, 20.917 and 20.924 against 20.302 in the repeat run), and LE, the content span
  ended before that resolve, reads its reference (slot 3). So the split
  changed a reading only by cutting the measure at that command, and the
  same work read about 1 ms apart by route (L1 against DF). Two spans
  without the bind read as one (B 21.209 against C 21.215 at the over load
  in slot 1). The product times the frame as one span; the figure includes
  the millisecond, as elapsed time does.
- **The acquire's form.** D2 (a one-pixel clear) and D3 (the clear and a
  flush) read within 0.013 ms of D1 at the over load in slot 2, and within
  0.03 ms in slot 1.
- **The references.** In slot 1's full run the half reference read 8.337
  ms while every content span at that load read 7.80 to 7.81 ms at the
  same 4179 iterations, about 0.5 ms (7%) high; in slots 2 and 3 the light
  reference moved by about 6% (0.03 ms) between the start and the end of a
  run. The cause (the GPU's clock state during the reference's burst) was
  not read.

What ships (decision 7 decided the flush; decisions 3 and 4 are reversed,
see the plan):

- One span from the frame's first command to the end of its window draw.
- The flush on a single-sample window, directly before the present.

Still to read here (one desktop slot, with the in-situ reads):

- P, the product phase, at four loads (light, half, near 0.9 of the
  period, over), windowed and full screen, twice each: the verdict the
  probe is about, and whether full screen differs (the throttle, the
  millisecond).
- DS at the near load: whether a frame that fits (0.9 of the period) also
  carries the millisecond, which decides whether a frame that fits can
  read as one that does not.

The runs: the default run (P, A, A3, DS, G, about two and a half
minutes) and `P DS` (about a minute), each windowed and with
`--fullscreen`. `--fullscreen` asks for desktop (borderless) full screen;
exclusive full screen on Windows is not what it reads. How the printouts
decide:

- **The flush:** P reads right at light, half and near while A reads
  wrong there (about one period), in both windowed runs.
- **The near load:** P against its reference, and DS's S2-S1 there. If the
  millisecond appears at 0.9 of a period, the texts (the register entry,
  D9, debugging.md, the tool text) say from what load it appears; if it
  does not, they say it appears only when the GPU is saturated.
- **Full screen:** the same lines, against the spread between the two runs
  of each mode; valid only if the header shows full screen in effect (the
  drawable equal to the display's mode). A run whose last lines say full
  screen was not in effect decides nothing about it.
- **The over load:** P against G within the row's tolerance (the frame
  does take its time).
- A run that ends NOT CLEAN on a drawable change is repeated.

## Linux, XWayland: dropped

SDL's x11 driver opens no window on this desktop
([x11-driver-window-fails-nvidia-egl](../backlog/x11-driver-window-fails-nvidia-egl.md)),
so the XWayland read is not possible here.

## Windows, ANGLE over D3D11: GTX 1650, 60 Hz

Read on 2026-12-23: ANGLE 2.1.1 over Direct3D11 (`D3D11-30.0.15.1252`),
OpenGL ES 3.0, 1920x1080 at 60 Hz. `GL_EXT_disjoint_timer_query` is
listed, but `TIMESTAMP` answers no, so no row has an S2-S1 and the A3
against DS reading cannot be taken on this stack.

**The display must be on.** The PC's display turns off after 10 minutes
without input, and with it off every window presents at 32.9 per second:
the rows are marked unpaced and decide nothing. The first six runs were
read that way. The rows below were read with the display held on (a
process holding `ES_DISPLAY_REQUIRED`), at 60.0 presents per second.

The product phase P against its reference, median in ms:

| Load | Windowed: reference | P | Full screen: reference | P |
|---|---|---|---|---|
| light | 0.500 | 2.150 (p10 0.408) | 0.503 | 1.762 (p10 0.586) |
| half | 6.444 | 6.451 | 8.332 | 8.354 |
| near | 11.652 | 11.671 | 15.007 | 15.089 |
| over | 16.832 | 18.753, 53.9/s | 21.666 | 22.364, 44.2/s |

The same span without the flush (A) against P, one windowed run:

| Load | Reference | A (no flush) | P |
|---|---|---|---|
| light | 0.500 | 2.165 | 2.164 |
| half | 6.746 | 6.488 | 6.438 |
| over | 16.689 | 16.970, 56.2/s | 18.878, 52.8/s |

What this stack shows:

- **In the probe, the span's end is not held to the swap here.** A reads
  its reference at half without a flush, and the flush moves nothing: at
  the over load C and CF read 18.939 and 18.937 ms, D1 and DF 18.937 and
  18.989 (three rounds each, spread 0.155). The real client says
  otherwise (the in-situ table below): before the change its span read
  the period on this stack too. So the probe's frame (a rig drawn and
  resolved into the window) does not reproduce the client's reading here,
  and which of the client's commands held its span was not traced. The
  flush stays.
- **The bind of FBO 0 moves no time** (C against D1, above).
- **The over load reads about 1.9 ms above the rig's reference whenever
  the frame draws into the window after the rig** (P, C, D1, CF, DF: 18.7
  to 18.9 ms; A, which stops at the resolve: 16.97). The present rate
  falls with it (52.8 to 54.3 against 56.2 per second), so the time is
  the frame's, as on Linux, where about 1 ms passes at the first command
  into another target after a saturated draw.
- **The light load reads about 1.5 to 2.2 ms against a reference of
  0.5,** with and without the flush, windowed and full screen, and the
  extra is inside the rig draw (DS's content span alone reads 1.788). Its
  p10 sits at the reference. Not traced; a GPU clock that steps down on
  light paced frames, while the reference is taken in a tight loop, would
  read so. The light reference also drifted by about 20% within the runs,
  so the probe marks them NOT CLEAN there. The figure is under a quarter
  of the period, and it is not the buffer wait.
- **Windowed against full screen:** the same verdicts. The windowed
  references undershoot their targets (the 640x360 calibration gave 6.4,
  11.6 and 16.8 ms for 0.5, 0.9 and 1.3 periods); full screen hit 8.3,
  15.0 and 21.7.
- G is INVALID in every run (its window is hidden on this stack), so P
  against G at the over load was not read.

In situ, release clients, the tree before against the tree after, display
held on, one run per scene (60 presents per second, 0 missed presents, 0
fence timeouts, cadence hold 1 in every row):

| Scene | `gpuFrameExecMsPerFrame` before | after | raster draw / present ms before | after |
|---|---|---|---|---|
| light | 15.91 | 1.53 | 0.6 / 16.0 | 0.6 / 15.9 |
| effects, fade | 15.92 | 1.84 | 0.9 / 15.7 | 0.8 / 15.6 |
| effects, glass | 16.23 | 3.81 | 1.9 / 14.7 | 1.9 / 14.6 |
| effects, shadow | 1.44 | 1.47 | 0.6 / 16.0 | 0.6 / 15.8 |

The before figure reads the period on this stack too, in the client.
The GPU-bound scene (after tree) reads as on Linux: the
window frame 0.18 to 0.36 ms while the shader target's own pass reads 15
to 192 ms and the present rate falls from 60 to 5.4 per second; the shader
target is a pass of its own, outside the window frame's span. Under
`SOLIDRT_CADENCE_HOLD=auto` the light scene stays at hold 1. The client's
snapshot of the window node is pixel-equal before and after. On the glass
the fade, glass and shadow routes and 5,000 moving sprites moved smoothly
(the maintainer's look).

## Not read yet

macOS (ANGLE over Metal) is a probe run: the default run (P, A, A3, DS, G)
and C and D1 by name. No Mac whose screen a login can draw in is at hand,
so the read waits in
[macos-renderer-read](../backlog/macos-renderer-read.md). What it decides:
if the stack reads right with a flush and wrong without, the flush stays.
The reading that would reopen the split of decisions 3 and 4 on a stack:
A3's S2-S1 large at the clear of FBO 0 while DS's stays near zero (the
time tied to the window, not to the switch). On a stack whose swap does
not block (ANGLE over Metal without the display link's wait) every light,
half and near row is marked unpaced: its verdicts still print, the span's
end is not held by such a swap, so the flush comparison decides nothing
there, and the over load still reads.

The TV (Mali-T860) is not a probe run: no way to run an alloy example on
it is known. Its read is the real client's stats (`gpuFrameExecMsPerFrame`
against the refresh, which route its window takes, whether its frame
timestamps are armed).
