---
title: A transition on a path's d interpolates as CSS does
description: In core, `d` on a `<d-path>` is a plain string that `transition` cannot target, so an app that animates an outline rebuilds the string in JS every frame and the runtime parses and tessellates it again; CSS interpolates `d: path()` between paths of the same command structure and swaps discretely otherwise. The first step is the measurement of what a native interpolation saves.
created: 2026-12-23
---

# A transition on a path's d interpolates as CSS does

## Problem

`d` on `<d-path>` is a string. `transition` does not target it, so an app
that animates an outline (a morphing icon, a gauge, a wave) writes a new
string every frame: the JS builds it, the runtime parses it and
tessellates it again. The web platform interpolates `d: path(...)` (CSS
Shapes, the `d` property) between two paths with the same command
structure, and switches discretely when the structures differ. A
standard name should keep the standard's behaviour.

This is not the bend of a limb: interpolating a curved outline with its
mirror collapses it to a straight line halfway. A bending textured part is
a 2d skeleton's bend part (okf/plans/2d-skeletal-sprites.md, decisions 20
and 21), which decided this item is worth building and keeps it apart.

## What done looks like

- A `transition` on `d` interpolates in the rendertree's transitions
  between paths of the same structure (command by command, the CSS rule:
  arcs' flags discrete), and swaps at the end otherwise (or at the
  midpoint, as CSS's discrete animation does; to be decided against the
  spec).
- No JS per frame while it runs; the tessellation per frame is the
  rendertree's.
- The measurement below, before and after, on the desktop and the tablet.

## First step: the measurement

Measure what an app pays today against what the native interpolation
would cost: a probe that animates `d` of 1, 50 and 500 short paths by a
JS string per frame, read for `jsMs`, the paint time and the frame time
(release builds), then the same paths re-tessellated per frame with no
JS. The item proceeds when the second is cheaper, which the analysis
expects (it removes the JS and the parse and keeps the tessellation).

## Rough work

The rendertree's transition lanes (a path lane beside the numeric ones),
the path parser's command list as the interpolated value, the structure
check, the tests in the rendertree, and the docs of `d` and `transition`.
