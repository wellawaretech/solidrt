---
title: Settle the transform props against CSS - per-axis scalars, a composing scale, a transform frame
description: Decided - keep the per-axis scalar set (x/y, scale/scaleX/scaleY, rotate, originX/originY) as the engine's shape, make `scale` multiply the per-axis scale instead of overwriting it (the one break), and add `transform`, an SVG matrix sextet composed outermost, as the frame the other props work in.
created: 2026-08-14
completed: 2026-12-10
---

# Settle the transform props against CSS

`TransformProps` ([packages/core/src/types.d.ts](../../packages/core/src/types.d.ts))
is decoded in [flux/src/alloy_plugins/properties/view.rs](../../flux/src/alloy_plugins/properties/view.rs)
and composed in `View::compose_user` in
[alloy/src/rendertree/kinds/view.rs](../../alloy/src/rendertree/kinds/view.rs).
Every prop in it was shaped on its own, and the set did not answer one
question consistently: what would a CSS author expect to type?

What we have, against CSS:

| ours | CSS |
| --- | --- |
| `rotate` (scalar, z, radians) | matches - `rotate: 10deg` |
| `scale`, `scaleX`, `scaleY` | `scaleX`/`scaleY` are not CSS properties; the real one is `scale` taking 1-3 values |
| `rotateX`, `rotateY`, `perspective` | bespoke 3D; our `perspective` is the element's own `perspective()` function, not the CSS property (which sets up the children's 3D space) |
| `x`, `y` | our flattening of `translate: 10px 20px` |
| `originX`, `originY` | CSS has `transform-origin` as ONE property; no `-x`/`-y` longhands |
| (none) | `transform: matrix(a, b, c, d, e, f)`; okf/backlog/parse-svg-tree.md wants it |

CSS gives multi-value per-axis syntax for `scale` and `translate`, and none
for rotation (order-dependent, axis+angle). "Make everything a tuple" was
never the answer, and "decide one prop at a time" spends the breakage twice.

## Found while planning

- `scale` and `scaleX`/`scaleY` share one field per axis. flux fans a
  `scale` write out to both (`properties/view.rs`: "last write wins if
  scale and scaleX/scaleY are mixed"), and the transition write of
  `AnimProp::Scale` does the same (`rendertree/transitions.rs`). The types
  and the components `StyleProps` document the opposite ("overrides
  `scale` on that axis"). So `scale={pressed() ? 0.95 : 1} scaleX={-1}`
  loses the mirror on the first press, and a `scale` transition and a
  `scaleX` transition fight over the same field.
- The `perspective` doc comment claims "CSS `perspective`"; the composition
  is the `perspective()` transform function on the element itself.
- `packages/core/AGENTS.md` lists `cx/cy` among the `TransformProps`; they
  are not there.

## Plan

### Decision

The JSX transform props stay **flat, per-axis scalars**. That is the
engine's convention for every value it animates on its own: `x`/`y` on
every element, `scrollX`/`scrollY`, `srcX`/`srcY`, `x1`/`y1`, the 2d
camera's `pivotX`/`pivotY`. Native transitions key on a prop name and
animate one scalar track (`TransitionPropName`, `AnimKind::Scalar`),
`onTransitionEnd` reports that name, and a signal drives one number. A
tuple prop would make a bounce on `y` alone, or a flip on `scaleX` alone,
need a new value kind. Tuples stay where they already are: object-update
APIs that are not JSX props (3d `TransformUpdate.scale: Vec3 | number`).

The same set exists in Motion (the React animation library): `x`, `y`,
`scale`, `scaleX`, `scaleY`, `rotate`, `rotateX`, `rotateY`, `originX`,
`originY`, chosen for the same reason. We follow its composition rule for
scale too.

The whole set, with the change marked:

| prop | shape | default | animatable | change |
| --- | --- | --- | --- | --- |
| `x`, `y` | px, the translate | 0 | yes | none |
| `scale` | uniform factor, **multiplies** `scaleX`/`scaleY` | 1 | yes | **breaking** (was: overwrites both axes) |
| `scaleX`, `scaleY` | per-axis factor | 1 | yes | doc only |
| `rotate` | radians, clockwise on screen (y down) | 0 | yes | doc only (unit was undocumented) |
| `rotateX`, `rotateY` | radians | 0 | yes | none |
| `perspective` | px, the element's own `perspective()` | none | yes | doc only (see Decided) |
| `originX`, `originY` | px, `pct()`, keyword | box center; a d-view's local (0,0) | px form | none, now settled |
| `transform` | `[a, b, c, d, e, f]`, SVG/CSS `matrix()` order | identity | no | **new, additive** |

Composition, in point-application order (the order `compose_user` reads in):

    designSize fit (content only)
    -> move origin to (0,0) -> rotate -> scale (scale*scaleX, scale*scaleY)
       -> rotateX -> rotateY -> perspective -> move origin back
    -> translate (x, y)
    -> transform

`transform` is the **outermost** step and is **not** origin-relative: it is
the frame the element sits in, exactly like SVG's `transform` attribute on a
`<g>`, and every other prop works inside that frame. A matrix means what it
says in the box's own coordinates (top-left at 0,0); no hidden centering.

- `<d-view transform={hand.transform} rotate={angle()}>` spins an authored
  group about its authored origin: no arithmetic, no wrapper
  (okf/backlog/parse-svg-tree.md).
- A pinch or a pan composed into a matrix in box coordinates applies as is.
- Inside an anisotropic or skewed frame, `rotate` deforms with the frame.
  For a rigid spin in the parent's space, wrap: `<d-view transform={m}>`
  around a `<d-view rotate>`. Documented.

`transform` rules: a list of exactly six finite numbers, `null` clears it to
identity; anything else throws (the validation policy). Not a
`TransitionPropName`: it is a base, not a value to tween; animate the scalar
props inside it. 2D only; a 4x4 later is additive (a 16-entry list).

The knob and the observable (API design): these are app-set values, not
runtime policy. The observable is the props read-back
(`flux/src/alloy_plugins/properties/read.rs`, the dev tree): it reports
`scale`, `scaleX`, `scaleY` and `transform` as set, so a tool sees what the
view holds rather than a fanned-out guess.

### Breaking vs additive

- Breaking: `scale` together with `scaleX`/`scaleY` now gives the product.
  `scale={2} scaleX={-1}` was `(-1, 2)` or `(2, 2)` by write order; it is now
  `(-2, 2)` always. No caller in the repo sets both (only the components
  `View` forwards both from `style`). Button's
  `scale: (styled().scale ?? 1) * pressScale(...)` needs no change, and a
  caller's `scaleX` flip now survives the press.
- Additive: `transform`. Everything else is documentation.

Migration: an app that relied on `scaleX` replacing `scale` on one axis
divides by `scale` or drops `scale` for `scaleX`/`scaleY`. One line in the
release notes.

### Steps

1. alloy `rendertree/kinds/view.rs`: add `scale: Option<f32>` (the uniform
   factor, its own field) and `transform: Option<[f32; 6]>`, with
   `set_scale` and `set_transform` (Damage::Compose, invalidate the cache,
   like the other matrix setters). In `compose_user`, the scale step uses
   `scale * scale_x` and `scale * scale_y`; after the final translation,
   `then(&Matrix::new_2d(a, b, c, d, e, f))` (euclid's `new_2d` takes
   m11, m12, m21, m22, m41, m42, which is SVG's a..f). `needs_matrix`
   covers `scale` and `transform`. Update the field comments (the "fanned
   out in the plugin layer" note goes; the `perspective` field's "CSS
   `perspective`" becomes the element's own `perspective()` function).
2. alloy `rendertree/composite.rs` `moved_own`: it rounds `translate` as
   the last op of the chain. With a `transform` set, the translate is no
   longer last: round the movement as it lands in the slot frame (the
   translate mapped through the transform's linear part), and leave the
   transform's own e/f alone (static placement, not a movement). The
   existing "left as is when not axis-aligned" rule covers a rotating
   frame.
3. alloy `rendertree/transitions.rs`: `AnimProp::Scale` reads
   `v.scale.unwrap_or(1.0)` and writes `set_scale`. `tree/transitions.rs`
   `scale_transition_factor`: the effective axis is (target or current
   `scale`) times (target or current `scale_x`/`scale_y`).
4. flux `alloy_plugins/properties/view.rs`: `"scale" => set_scale`, drop
   the fan-out comment; `"transform"` decodes a six-entry list through
   `f32_of`, rejects a wrong length or a non-finite entry, null clears.
   `properties/read.rs` `read_view`: report `scale` and `transform`; the
   "read back per axis" comment goes.
5. `packages/core/src/types.d.ts` `TransformProps`: `transform?: [number,
   number, number, number, number, number]` with its doc (outermost, not
   origin-relative, SVG order, not animatable); `scale` documents the
   product; `scaleX`/`scaleY` say "multiplies `scale`"; `rotate` gets its
   unit and direction; `perspective` loses the CSS claim and says what it
   is: the `perspective()` function of this element's own transform, set
   on the element that rotates; on a parent it does nothing for the
   children. `TransitionPropName` unchanged.
6. `packages/components/src/types.ts` `StyleProps`: the `scaleX`/`scaleY`
   comment. `transform` is not added to components (additive when a
   component caller needs it). Run `bun scripts/build-components-docs.ts`.

### Tests

- alloy `src/tests/view.rs`: `scale` and `scaleX` multiply in either write
  order; a `transform` is outermost (a d-view with `transform` translate
  (100, 50) and `rotate` pi/2 maps local (10, 0) to (100, 60)); `transform`
  is not origin-relative on a laid-out view (scale(2) maps (10, 10) to
  (20, 20) whatever the box); extend `none_resets_transform_props_to_unset`
  with `scale` and `transform`.
- alloy `src/tests/hit.rs`: a tap maps through a `transform` (inverse), a
  singular one is a clean miss. `src/tests/cull.rs`: the bounds follow the
  transform. `src/tests/composite.rs`: x/y under a `transform` still move by
  whole device pixels.
- alloy `src/tests/transitions.rs`: a `scale` transition runs while
  `scaleX={-1}` holds, the mirror survives every frame.
- flux `src/tests/properties.rs`: `null_resets_props_to_defaults` checks
  `v.scale`; `transform` rejects five entries, a string and NaN, null
  clears.
- `cargo test -p alloy`, `cargo test -p flux --lib --features gui`,
  `bun run sol check`.

### Docs

- `packages/core/docs/transforms.md`: a "Composition order" section (the
  order above), the CSS mapping (the table in this item, as decided), and
  `transform`.
- `packages/core/AGENTS.md`: the `TransformProps` bullet (drop `cx/cy`,
  add `transform`, say `scale` multiplies).
- `packages/core/agents/painting.md`, "Web reflexes": one bullet -
  `transform: ...` functions -> the scalar props; `translate: a b` -> x/y;
  `scale: a b` -> scaleX/scaleY; `transform-origin` -> originX/originY;
  `perspective` on the parent -> on the rotating element itself;
  `matrix(...)` -> `transform` (outermost, not origin-relative).
- `docs/guides/animation.md`: no change (it names `scale` alone).

Size: small. About 80 lines in alloy, 30 in flux, types and docs, plus the
tests. One change, one release note.

## Rejected

- `scale: number | [sx, sy]`, dropping `scaleX`/`scaleY` (the earlier
  candidate): CSS-shaped, but a tuple is not a scalar track, so a flip on
  one axis or a per-axis spec needs a new transition value kind; every
  consumer that composes scale (Button) must narrow first; and it breaks
  with every other per-axis prop in the engine.
- `translate: [x, y]` replacing `x`/`y`: `x`/`y` is the position name on
  every element and in `transition`, and the drag idiom writes the axes
  separately. CSS's tuple buys nothing an app needs.
- `transformOrigin: [x, y]` or a CSS string: the axes animate on their own
  (`AnimProp::OriginX`/`OriginY`); the split matches `pivotX`/`pivotY` and
  Motion. Settled, not deferred.
- Keep "scaleX overrides scale": cannot hold with one field per axis (order
  decides), and a uniform `scale` transition then erases a flip. A separate
  field that multiplies composes a flip with a press.
- `transform` in CSS order (innermost, origin-relative): rotating an
  authored group then needs its origin computed from e/f, a changed origin
  moves the authored placement, and a raw matrix on a laid-out view is
  conjugated by the box center behind the app's back.
- A CSS transform string or a React Native style ordered list: a parser and
  units in flux for a value that cannot animate per component; the sextet
  is what parseSvg emits and what gradients already take.
- Skew props now: parse-svg-tree.md's reasoning (decomposition would leak
  alloy's composition order into forge). Possible later as an additive
  convenience.

## Decided (2026-12-09)

- `perspective` keeps its name; only its doc changes (steps 1 and 5, and
  the "Web reflexes" bullet). Reason: every prop in the set is named for
  the transform function it flattens (`rotate`, `scale`, `rotateX`), so
  `perspective` for `perspective()` follows the set's own rule, as React
  Native's does. `transformPerspective` would also read as belonging to
  the new `transform` prop, which it does not: `transform` is the
  outermost frame and perspective applies inside it, and the origin props
  are `originX`/`originY`, not `transformOriginX`.
- Accepted cost: a CSS author who sets `perspective` on the parent gets no
  depth on the children. The prop doc and the painting.md bullet say so.
  A shared vanishing point for children, if it is ever wanted, is a new
  prop with its own name.

## Related

- okf/backlog/parse-svg-tree.md: the first consumer of `transform`; its
  stage 1 takes the prop from step 1, 4 and 5 here.
- okf/done/null-resets-numeric-props.md: null on a transform prop resets to
  unset; `transform` follows it.

Source: root TODO.md, migrated 2026-08-14.
