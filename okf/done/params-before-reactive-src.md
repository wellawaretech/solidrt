---
title: Constant params throw when src is reactive
description: Done 2026-12-26 - a <texture> and a <shader> hold the params and textures given before their first src and check them when it arrives (an unknown name throws there), and a texture's params go along to the next target after a change of src; before, constant params beside src={id()} threw "set src before params" whatever the order in the JSX.
created: 2026-12-26
completed: 2026-12-26
---

# Constant params throw when src is reactive

`<d-shader src={s()} params={{ uA: 1 }} />` threw "params needs a paint
shader to check against: set src before params", and the error window replaced
the app. `<d-texture src={id()} params={{ ... }} />` did the same, also with
`params={undefined}`. The JSX compiler sets constant props first and reactive
ones in an effect, so the order in the source did not help. `src={id()}` is
the ordinary form with `createShaderTextureMemo`, so this met normal code.

A second fault sat behind it: a texture's constant params were written to one
target only. When `src={id()}` moved on to a rebuilt target, the new one never
got them.

## What landed

- The rendertree's `Shader` and `Texture` hold what they are given and know
  whether a program took it yet. A params write with no src succeeds.
- The write of the first `src` checks the held values strictly: an unknown
  name or a wrong component count throws, names the uniform, and leaves the
  element without the src.
- A later `src` gets the held values and skips the names it lacks, without a
  report. This was the rule for `<shader>` already; `<texture>` now has the
  same one (`Context::carry_target_params`).
- `createShaderTextureMemo` uses that rule too, for params that change while a
  rebuild compiles, through `carryTargetParams` in `flux:gpu` (core does not
  export it). Its own copy, a try per name in JS, is gone; that copy hid a
  malformed value until the swap, which now throws at the write.
- `undefined`, `null` and an empty object clear what the element holds. On a
  texture they write nothing: the values are the target's, which has no unset.

## Decided

- One order stays: when `src` and `params` change in the same update, `src`
  comes first in the JSX. The compiler puts all reactive props of an element
  in one effect and writes them in source order, so the order is the app's to
  state. The alternative is to put the check off to the end of the effect.
  Rejected: it needs a hook after every reactive prop write of every element,
  or an error outside the effect that no `<Errored>` catches.
- A skipped name is not reported at a change of `src`: with `src` first and
  `params` second, the held values are the old ones for a moment, and a
  warning there would be wrong each time.

Tests: `packages/core/tests/params-before-src.test.tsx` (the constant and the
reactive form of each element, on the client) and `flux/src/tests/properties.rs`.
