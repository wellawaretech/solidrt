---
title: Color management and HDR output
description: Output is sRGB 8-bit, blending is in sRGB with no linear step by decision, and nothing reports or selects the display's color space or an HDR swap chain, so wide-gamut displays show sRGB content only and a game cannot output HDR; a direction that reopens a recorded renderer decision.
created: 2026-12-23
---

# Color management and HDR output

From the crate reviews of 2026-12-10 in [okf/review/](../review/): alloy
Missing 4, anvil Missing 11 and the linear-blend option of its
recommendation 11. Filed as a direction by the triage of 2026-12-23.

## What is there, and the decision it rests on

- anvil blends premultiplied color in sRGB with no linear step, by
  decision (okf/done/own-renderer.md: "Textures hold premultiplied
  color... blending happens in sRGB"). No `SRGB8_ALPHA8` target, no output
  transfer function.
- alloy has `rgba16f` as a texture and target format
  (`alloy/src/gpu/texture.rs`) but the window's surface is 8-bit sRGB, and
  nothing asks the display for its color space.
- [headless-color-math](../backlog/headless-color-math.md) moves the oklab
  conversions onto `Color`; it does not change draw-time blending.

## What is missing

1. Reporting the display's color space and range to the app (a fact, with
   `null` where the platform does not say).
2. A wide-gamut surface (Display P3) with colors tagged, so an sRGB color
   stays the same color and a P3 color is reachable.
3. An HDR surface and tone mapping for 3D scenes.
4. Linear-light blending as an option, for 3D compositing and for
   gradients and alpha edges that look right.

## The case for

Every current phone and laptop panel is wide gamut. Web content reaches it
through CSS `color(display-p3 ...)`, and games through HDR swap chains.

## The case against, and the cost

- The sRGB blend is what the web does by default, what Impeller does on an
  RGBA8 target, and what every design tool's output assumes. Changing the
  default would move every existing app's pixels.
- GLES 3.0 with EGL gives little by itself: a wide-gamut or HDR surface
  is an EGL extension (`EGL_EXT_gl_colorspace_display_p3` and its
  relatives), and which of the target devices and ANGLE backends offer
  one is not probed. The floor question is the same one as in
  okf/ideas.md ("Raise the GLES 3.0 floor?").
- It touches every texture decode (an embedded profile), every snapshot
  and every pixel test.

## Prior art

CSS Color 4 and the canvas `colorSpace` option, Skia's `SkColorSpace` on
surfaces and images, Flutter's wide-gamut support on iOS (Impeller, P3
surfaces with extended-range sRGB), Android's `Window.setColorMode`,
Godot's HDR 2D viewport.

## What would make it worth doing

A measured first step is cheap and decides the rest: report the display's
color space through ore, and read what the Pixel 7, the tablet and a Mac
panel show for a saturated sRGB red today (whether the compositor already
treats the surface as sRGB or stretches it to the panel).
