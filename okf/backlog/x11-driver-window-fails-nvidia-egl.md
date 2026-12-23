---
title: No window under SDL's x11 driver on an NVIDIA Wayland desktop
description: With SDL_VIDEO_DRIVER=x11 (XWayland) on a Hyprland desktop with an NVIDIA RTX 3070 and driver 620.85.02, the runtime's window open fails with "Could not create GLES window surface", although NVIDIA's egl-x11 platform is installed; not traced.
created: 2026-12-23
---

# No window under SDL's x11 driver on an NVIDIA Wayland desktop

## Symptom

On a Wayland desktop (Hyprland) with an NVIDIA RTX 3070, driver
620.85.02, an app that asks SDL for its x11 driver (`SDL_VIDEO_DRIVER=x11`,
so the window goes through XWayland) gets no window. The window open in
ore (`ore/src/window/open.rs`, `open_gl`) fails with:

```
window creation: SDL error: Could not create GLES window surface
```

Seen on 2026-12-23 with `alloy/examples/frame_time_probe.rs`, which opens
its window through ore as the runtime does. The same failure came inside
a lane's user namespace and outside it. NVIDIA's EGL platform for X11
(egl-x11 1.0.6, `libnvidia-egl-xlib` and `libnvidia-egl-xcb`, with their
`/usr/share/egl/egl_external_platform.d/` entries) is installed. Under the
default `wayland` driver the same build opens its window.

## What is known

- ore leaves the driver choice to SDL for an interactive window (it sets
  `SDL_VIDEO_DRIVER` only for the headless chain), and it forces EGL for
  GLES (`SDL_OPENGL_ES_DRIVER`, `configure_opengl`), so the x11 path is
  SDL's EGL on X11, not GLX.
- The failure is `eglCreateWindowSurface` as SDL reports it; which EGL
  config SDL chose for the X visual, and what EGL error came back, were
  not read.

## Done looks like

- The cause is named: the EGL config and visual SDL picks, the EGL error,
  and whether a plain SDL GLES window fails the same way on this stack
  (then it is SDL's or the driver's, and goes to `okf/upstream/`).
- If it is ours (a config attribute ore asks for), the window opens under
  the x11 driver here, and a desktop that offers only X11 is covered.
