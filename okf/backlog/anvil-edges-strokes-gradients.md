---
title: anvil's drawing gaps - a hard clip box edge, miter-only rect strokes, no hairline, no sweep or conical gradient, banding
description: anvil tests the axis-aligned clip box per fragment at pixel centers so a clip edge steps pixel by pixel under an animated scale, draws round and bevel joins on rect strokes as miter with a warn, draws nothing for a zero-width stroke, has linear and radial gradients only, and bands on a long dark gradient; close each against what Skia draws.
created: 2026-12-23
---

# anvil's drawing gaps - a hard clip box edge, miter-only rect strokes, no hairline, no sweep or conical gradient, banding

From the anvil review of 2026-12-10 in [okf/review/](../review/anvil.md):
Missing 3 (the clip box), 4 and 5, and recommendations 7 and 11. The
review parked 4 and 5 as "later, by demand"; GUARDRAILS section 1 does not
park on demand, so the triage of 2026-12-23 filed them. The MSAA half of
Missing 3 is [desktop-msaa-8x](desktop-msaa-8x.md).

## Findings

1. **The clip box edge is hard.** The axis-aligned clip is a per-fragment
   step at pixel centers (`anvil/src/renderer/exec.rs`, ten sites). A clip
   edge at a fractional device coordinate is hard, and under an animated
   scale it steps while the content's edges glide. Skia antialiases a rect
   clip. Coverage AA in general is out of scope by decision
   (okf/done/own-renderer.md); this is the one edge every scroll view has.
2. **Rect and rounded-rect strokes are miter-only.** Round and bevel joins
   warn and draw miter (`anvil/src/renderer/record.rs`); paths get every
   join through lyon.
3. **No hairline.** A stroke width of zero or below draws nothing
   (`anvil/src/renderer/walk.rs`); Skia's zero width is one device pixel at
   any scale.
4. **No sweep, two-point conical or focal radial gradient**
   (`anvil/src/gradient.rs` has `Linear` and `Radial`).
5. **No dithering.** Stops go into a 256-texel ramp in straight-alpha
   sRGB; a long dark gradient bands on an 8-bit target.

## Prior art

Skia (`SkGradientShader::MakeSweep` and `MakeTwoPointConical`, hairline
strokes, antialiased rect clips, its gradient dither), CSS
`conic-gradient`, Impeller's gradient dither.

## Done looks like

- A clip edge at a fractional coordinate has fractional coverage, and a
  scaling clipped view has no stepping edge (a frame check).
- Round and bevel joins on rect strokes draw as on paths, with no warn.
- A zero-width stroke is one device pixel, as Skia's, or the contract says
  it draws nothing and core does not offer it.
- Sweep and two-point conical gradients in the contract, core's gradient
  props and the SVG paint where the format has them.
- A gradient dither with a named amplitude, checked on a dark ramp.
- Each with a pixel test, and the frame cost read on the TV for the clip
  edge and the dither, since both touch every fragment.
