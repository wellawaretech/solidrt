---
title: Read anvil on macOS
description: The own renderer is read on Linux, three Android devices and Windows, not on macOS, where it draws through ANGLE over Metal. Render the reference set against Linux, run the stage 6 bench routes in a window, and have the maintainer look; the explicit multisampled layer path Windows took is likely here too.
created: 2026-12-03
---

# Read anvil on macOS

The [own-renderer](../done/own-renderer.md) plan merged with its macOS read
moved here. Linux, the TV, the tablet, the Pixel 7 and Windows are read
(own-renderer Findings, stage 7); macOS is not. There anvil draws through
ANGLE over Metal, a translation layer no read has met.

## What applies from the register

Before the read, check the GPU against
[gpu-driver-faults](../notes/gpu-driver-faults.md). The entries named now:

- present: `eglSwapInterval(1)` does not block the swap on ANGLE over
  Metal, and SDL's macOS swap wait covers only CGL (open,
  okf/upstream/sdl-macos-egl-swap-unpaced-on-angle.md). The bench's frame
  counts and missed presents read the pacing.
- msaa: if ANGLE lists no `EXT_multisampled_render_to_texture` there,
  layers resolve explicitly, the path whose scissor fault Windows found
  (fixed, `LayerPool::finish`). The fade, blend and glass probes are the
  check.
- context: the ANGLE libraries stay loaded for the process life; the
  headless EGL pbuffer context, as on Windows.

## Done looks like

- The reference set (`sol render --settle`, the entries that settle)
  rendered on a Mac and diffed against Linux, each difference explained.
- The stage 6 bench routes (fade, glass, shadow) at 12 cards and the mover
  probe in a window, three windows of 10 s, against the display's rate.
- The maintainer's look at the fade and glass routes.
- The frame time's windowed read, which the Linux and Windows reads took
  and macOS still owes: `gpuFrameExecMsPerFrame` of a GPU-bound frame at
  vsync with the flush before the present, and the product phase of
  `frame_time_probe`
  ([desktop-gpu-frame-time-probe](../notes/desktop-gpu-frame-time-probe.md)).
- A packed app's start with its GL libraries carried in the executable:
  `ore::gl_surface::preload_library` writes ANGLE into the app's cache,
  loads it and points SDL at the files by full path
  (okf/done/platform-cfg-remainder-outside-ore.md). The load is
  unit-tested on the Mac mini with a file that is no library; the start
  of a real packed app needs the window.
- What the read finds goes into the register.

Every windowed step here needs a Mac whose screen session the login can
draw in. The Mac mini is reached over ssh only, and a window opened from
there fails, so this read waits for such a Mac.

The CI matrix already builds the client on macOS (`ci.yml`), so a build
failure shows there before the read.
