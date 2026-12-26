---
title: Constant params throw when src is reactive
description: A texture or shader element applies constant props before reactive ones, so params={{ ... }} beside src={id()} is checked against no shader and throws "set src before params", whatever the order in the JSX; the element should hold the params until src is set.
created: 2026-12-26
---

# Constant params throw when src is reactive

`<d-shader src={s()} params={{ uA: 1 }} />` throws "params needs a paint
shader to check against: set src before params", and the error window replaces
the app. `<d-texture src={id()} params={{ ... }} />` does the same. The JSX
compiler sets constant props first and reactive ones in an effect, so the
order in the source does not help. `src={id()}` is the ordinary form with
`createShaderTextureMemo`, so this meets normal code.

`params={undefined}` beside a reactive `src` on a texture throws in the same
way. After a value, `undefined` does not clear it: the last values stay.

The element should hold `params` and `textures` until it has a `src`, then
check them against that program. An unknown name still throws, at the moment
the `src` is written.

The same check has a second trap: when one effect writes a new `src` and
another writes `params`, the params are checked against whichever program is
there at that moment.

Done looks like: both forms above render, an unknown name still throws and
names the uniform, a test covers the constant and the reactive form of each,
and the note on the order leaves `packages/core/docs/shader.md` and
`texture.md`.
