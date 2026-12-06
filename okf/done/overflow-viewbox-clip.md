---
title: overflow + viewBox clips the wrong rectangle
description: The overflow clip rect took the element's box extent as a raw number and applied it in the child's design (pre-viewBox) space, so a magnifying fit escaped the clip entirely and a minifying one cropped content early. Fixed 2026-08-08 - the clip is emitted in box space, under the user chain before the fit, on both the paint and hit paths, pinned at both scales.
created: 2026-08-08
completed: 2026-08-08
---

# overflow + viewBox clips the wrong rectangle

## The rule

> The `overflow` clip rectangle takes its extent from the element's box **as a
> raw number** and applies it in the child's **design (pre-`viewBox`)
> coordinate space**. It is never divided by the viewBox fit scale
> `s = box / design`.

The origin is correct - (0,0) is the same point in both spaces - so only the
extent is wrong, and the sign of the error flips with `s`:

| `s` | Clip extent vs design space | Symptom |
| --- | --- | --- |
| `> 1` (magnifying) | too large | nothing clips; content escapes the box |
| `< 1` (minifying) | too small | content cropped early (a scene fit to 75% of the box shows only 75% of itself) |
| `= 1` (no viewBox) | exact | correct - why `overflow` works everywhere else |

The `s > 1` direction also explains two puzzling details of that case: negative coordinates still clip (the origin is right, only the far
edge is wrong), and small static cases do not reproduce (content must
overhang past the raw box *number* in design units before anything clips).

## Symptoms

- `s > 1`: `overflow: "hidden"` does not clip a detached subtree past the
  box's bottom edge. The extent IS the box's - it is just never converted
  into design space.
- The trigger is viewBox on the clipping node itself: detachedness is not
  it, overflow alone clips fine, and viewBox on an inner view clips fine.
  The failing combination is exactly the documented fixed-aspect authoring
  shape.
- `s < 1`: content is cropped early. With both directions in hand the root
  cause follows.

## Root cause in code

In `alloy/src/rendertree/composite.rs`, `record_node` emitted the overflow
clip AFTER the viewBox fit transform (`View::build` applies the composed
fit-then-user matrix in one call), so the box-sized rect `(0,0,w,h)` was
interpreted in design units. Meanwhile `draw_cached_recording` - the
Recording-boundary composite path - applied its hoisted clip BEFORE the
cached fitted content, i.e. in box space, correctly. The two paths disagreed,
which is the likely reason `sol render` could clip correctly while the
client did not (boundary vs non-boundary recording, so environment- and
version-dependent). The hit-side overflow gate mirrored the
recorded (wrong) form and carried a comment calling the semantics unsettled.

## Fix (2026-08-08)

Settled: **the overflow clip means the element's layout box, in box space, on
every path.**

- **Paint** (`composite.rs`): on a fit-carrying View, `record_node` splits
  the composed matrix around the clip - user chain, clip, then fit - the
  order `draw_cached_recording` already used, so the three record/composite
  paths now agree. Rounded clip radii stay in box units by construction.
- **Hit** (`hit.rs`): the overflow gate maps the design-space local point
  forward through the fit before comparing against the box, mirroring the
  paint side; the "unsettled" comment is gone.
- **Tests, both scales** (every prior repro was one-directional, and a fix
  validated only at `s > 1` could have shipped leaving `s < 1` broken):
  - hit gate at `s = 0.5` and `s = 2`:
    `alloy/src/tests/hit.rs` (`overflow_gate_is_box_space_under_*`);
  - the rendering counterpart as a pixel-asserting example capturing a
    parent that composites one clipping plate per direction:
    `alloy/tests/overflow_design_size.rs`. Verified to fail on the pre-fix
    code at exactly the minifying symptom (minifying: bottom-right of the
    box transparent; the hit test fails there too).
  - `flux/src/tests/properties.rs` already pins the overflow+viewBox props
    round-trip (the tooling half).

## Follow-up (2026-08-08, same day): scroll settled, record order linearized

Review of the fix found the identical divergence shape one op over: scroll on
a viewBox view was applied in box pixels by the Recording-boundary composite
(before the cached fit) but in design units by the non-boundary and snapshot
recordings (after the fit) and by the hit descent - so a scrolled viewBox
view would jump by the fit ratio when gaining or losing
`repaintBoundary="recording"`.

Settled: **scroll means box pixels on every path** (it pairs with the
box-space clip; one scroll pixel slides content one box pixel regardless of
fit scale). Paint applies the raw translate between clip and fit; the hit
descent, locals projection and bounding-box ascent convert with
`View::content_scroll` (offset divided by the fit scale, since those walk in
design space). Pinned at both scales by `scroll_is_box_pixels_under_*` in
`alloy/src/tests/hit.rs` and `bounding_box_scrolled_view_box_ancestor` in
`alloy/src/tests/tree.rs`.

With clip and scroll both under the user chain, `record_node` collapsed to
one linear record order - user matrix, clip, scroll, fit, children - where a
hoist is always a prefix of the first three and the fit is never hoisted
(it is content, recorded into caches and captures at every hoist level).
`View::build` no longer applies any matrix: the compositor owns the split
(`composite::own_matrix` + the recorded fit), so no composed-transform path
can put the clip or scroll in the wrong space again. The View matrices also
now resolve against the border box on every path, closing the View half of
[[padding-box-divergence]].

## Adjacent, not tracked here

- The tooling gap that made the bug undiagnosable (`props: true` omitting
  `overflow`) was fixed under [[mcp-verification-surface]] 2026-08-08.
- Related asks, unfiled as of this writing: a paint-time warning when a painted rect
  exceeds its clip box, a painted-extent/`clipped` flag in
  `get_render_tree`, the `Scene` width/`pixelRatio` split in `@solidrt/3d`,
  and the viewBox/`<texture>` unit wording in the docs.
