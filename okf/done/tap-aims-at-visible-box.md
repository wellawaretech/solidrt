---
title: A tap on a locator aims at the visible part of the node, and the placeholder reports its own box
description: An app test cannot tap an empty TextInput found by its placeholder, because the placeholder is shaped 1e9 wide and tap aims at the centre of the unclipped box; the placeholder becomes anchored text at its natural width, and tap and drag aim at the centre of the box as its clipping ancestors and the window cut it, from one rendertree visibility answer that also says why a node is hidden.
created: 2026-12-22
completed: 2026-12-22
---

# A tap on a locator aims at the visible part of the node, and the placeholder reports its own box

## Problem

An empty `TextInput` with a placeholder cannot be tapped through a locator
that names it by the placeholder's text:

```tsx
test("type into the field", async app => {
  await app.mount(() => <TextInput value="" onInput={() => {}} placeholder="your name" />)
  await app.tap(app.find({ text: "your name" }))
})
// Error: tap: nothing takes a pointer at 500000008, 18.5, the center of text "your name"
//   outline: text "your name" 8,8 1000000000x21
```

Two faults meet here, and each one alone produces the failure.

1. **components: the placeholder's box is 1e9 wide.** The picture is right
   (the field's viewport clips it), but the render tree, `/tree`, the MCP
   render tree, every outline and every locator report a box a billion
   points wide.
2. **test: a gesture aims at the centre of the unclipped box.** `visible`
   already knows the box as its clipping ancestors and the window cut it;
   `pointOf` does not use it. Any node wider or taller than what clips it
   (a long row in a horizontal scroller, a tall list item half under the
   fold) is aimed at a point that is not on the glass.

## Done looks like

- The test above passes, by either fix alone.
- The placeholder's record in the tree is its text's own box: as wide as
  the shaped line, one row high. No literal stands in for "unbounded"
  anywhere in `packages/`.
- `app.tap(locator)` and `app.drag(from, to)` aim at the centre of the
  node's visible box: the painted box cut by every clipping ancestor and
  the window. For a node that nothing cuts, the point is the one it is
  today.
- A gesture on a node with no visible part throws, and the message says
  why: which ancestor clips it away, or that it is faded out, on its way
  out, off the mounted tree, or has no area.
- `/tree` records and `@solidrt/test` read the same visibility answer, so
  an agent that taps through `send_input` can follow the same rule (open
  question 1).
- The tests below exist and run in CI through `bun run sol test` (the
  `--only app` job of `.github/workflows/ci.yml`) and `cargo test -p alloy
  --lib`.

## Findings

Checked on the debug-independent test host with a throwaway app test
(removed again):

```
view 8,8 184x21
  text "your name" 8,8 1000000000x21
tap: nothing takes a pointer at 500000008, 18.5, the center of text "your name"

<view width={200} height={30} overflow="hidden"><d-text anchorX="start" maxLines={1}>
  text "your name\nsecond line" 0,0 101.68x27.24      (one line; the tap lands)

<view width={200} overflow="hidden"><view label="wide" width={5000} .../></view>
tap: nothing takes a pointer at 2500, 20, the center of view labelled "wide"
```

### Fault 1: the huge shaping width

- `packages/components/src/editor-field.tsx:42-44`: `PLACEHOLDER_SHAPE_WIDTH
  = 1e9`, "effectively unbounded, so it never wraps; the viewport clips
  it".
- `packages/components/src/editor-field.tsx:556`: `<d-text
  w={PLACEHOLDER_SHAPE_WIDTH} {...font()} color={theme.color.textMuted}
  maxLines={1}>`. `EditorField` is the shell of both `TextInput`
  (`text-input.tsx`) and `RichTextEditor` (`rich-text-editor.tsx`), single
  line and multiline, so this one site covers every placeholder of both.
- Why the box is 1e9: a d-text's reported bounds are its ink box "unless
  `w`/`h` override a side" (`packages/core/src/types.d.ts:538-547`,
  `alloy/src/rendertree/text/mod.rs:1331-1336`). `w` names the box, so the
  trick that stops the wrap also sets the reported width.
- Core already has the wanted shape: `anchorX="start"` with `w` unset
  "shapes at its natural width (no wrap; `\n` still breaks)"
  (`types.d.ts:549-555`, `text/mod.rs:1345-1356` `shaping_width`), and the
  reported box is then the ink of the placed lines. `maxLines={1}` keeps a
  placeholder with a `\n` to its first line (probe above).
- No other site. A sweep of `packages/{components,core,2d,3d,router,test}/src`
  for large literals and `Infinity` used as a size found only:
  - `editor-field.tsx:286`: `editor.offsetAtX(editor.caretLine(), e.key
    === "Home" ? 0 : 1e9)`, the End key on a multiline field. It is not a
    box and reaches no tree, but it is an unnamed tuning literal beside
    the change. `Infinity` cannot replace it: `offsetAtX`
    (`packages/core/src/text-input.ts:410-422`) picks the stop with the
    smallest `|stop.x - x|`, and every distance to `Infinity` is
    `Infinity`, so no stop wins and the line start comes back.
  - `theme.ts:244` `RADIUS_FULL = 9999`: a named radius the renderer
    clamps to the box; it sets no box. Left alone.
  - `2d/src/layer.ts:114` `SPRITE_DEPTH = 1e4`: a depth range, no box.

### Fault 2: the aim point

- `packages/test/src/index.ts:843-869` `pointOf`: `at` is `record.x +
  record.width / 2, record.y + record.height / 2`, from the unclipped
  record. It serves `tap` (`:1108-1111`) and both ends of `drag`
  (`:1112-1116`); no other verb aims at a node (`key`, `type`, `back` take
  none; `input` takes raw points). `pixel`/`pixels` capture a node and aim
  at nothing.
- `packages/test/src/index.ts:776-782` `locator.visible` and `:849`:
  both call `gui.visible(id)`.
- `flux/src/test_plugins/gui.rs:99-103`: `visible` forwards to
  `RenderTree::is_visible`. Declared in
  `packages/flux-types/gui/test.d.ts:52-59`.
- `alloy/src/rendertree/tree/inspect.rs:196-239` `is_visible`: walks the
  parent chain, cuts the node's `bounding_box_viewport` by each clipping
  ancestor's box per axis (`cut`, `:285-299`) and by the root, multiplies
  opacity, and then throws the cut rect away and answers a bool. The
  clipped rect exists; it is only not returned. Its tests are
  `alloy/src/tests/inspect.rs:84-125`.
- The hit test already honours the clips and the window (the "nothing
  takes a pointer" above), so a point inside the visible box is a point a
  user can touch.
- The not-visible message (`index.ts:850-852`) prints the unclipped box
  and no reason.
- Sideways:
  - The MCP `send_input` tool and POST `/input` take points only
    (`packages/cli/src/mcp/main.ts:763`); they aim at no node. The agent
    computes the point from a `/tree` record, whose box is the unclipped
    one (`flux/src/alloy_plugins/inspect.rs:19-34`,
    `packages/cli/agents/debugging.md:178-190`), so it misses the same
    way. `/tree?at=` is the hit test as a read and is right.
  - `packages/components/src/focus-nav.ts:177-253` scores focus
    candidates by `getBoundingBoxViewport`. That is navigation geometry,
    not aiming; a different concept, not changed here.
  - No other package aims a pointer at a node's centre.

### Prior art

- Placeholder: Chrome's UA style for `input::placeholder` is `white-space:
  pre; overflow: hidden` - one unwrapped line, clipped by the field, no
  ellipsis unless the author asks. Natural width, clipped by the viewport,
  is that shape.
- Aim point: WebDriver's "in-view center point" is the centre of the
  element's rect intersected with the viewport, and an element click
  fails when the element is not in view. Playwright clicks the centre of
  the element's quad after scrolling it into view, and fails when
  another element takes the point. We take the shared shape (centre of
  the in-view part, then the hit check we already have) and deviate in
  one place: no implicit scroll (GUARDRAILS, nothing implicit at the low
  levels; a test scrolls with a drag or a wheel event, as a user does).

## Plan

### 1. components: the placeholder is anchored text

`packages/components/src/editor-field.tsx` (package `components`; app-level
code, no crate question):

- Line 556 becomes `<d-text anchorX="start" {...font()}
  color={theme.color.textMuted} maxLines={1}>`. No `w`.
- Delete `PLACEHOLDER_SHAPE_WIDTH` and its comment (`:42-44`). The comment
  at the d-text says what holds now: the placeholder shapes at its natural
  width and the viewport clips it.
- Line 286: name the literal. `END_OF_LINE_X`, a constant beside
  `CARET_WIDTH` with a comment: an x past any line's end, so `offsetAtX`
  answers the line's last stop; finite because `offsetAtX` compares
  distances. (A `lineEnd` on the core editor layout would be a new public
  name in `@solidrt/core`; not needed for this item.)

Picture: unchanged. Start-anchored text at `x` 0 draws where the boxed,
left-aligned text drew. Public surface: none (`placeholder` keeps its
meaning). Docs: none; `packages/components/AGENTS.md:76` and the generated
component docs describe the prop, not its box.

### 2. alloy: one visibility answer, with the box and the reason

`alloy/src/rendertree/tree/inspect.rs` (alloy: the scene's own facts;
engine-independent, native types only):

```rust
/// What `RenderTree::visibility` answers for a node.
pub enum Visibility {
  /// Painted where a user could see it: the bounds of the painted quad as
  /// every clipping ancestor and the window cut it, a point inside that
  /// part, and whether anything cut it, in window coordinates.
  Visible { bounds: Rect, aim: Point, cut: bool },
  Hidden(Hidden),
}

pub enum Hidden {
  /// No such node, or it is off the mounted tree.
  Unmounted,
  /// The node or an ancestor is `display: none`; the nearest such node.
  NotDisplayed(u64),
  /// The node or an ancestor is on its way out.
  Exiting,
  /// The opacity multiplied up the chain is 0; the id is the nearest
  /// node (itself or an ancestor) whose own opacity is 0.
  Transparent(u64),
  /// Its own painted box has no area.
  Empty,
  /// This ancestor (the root: the window) cut the last of it away.
  Clipped(u64),
}

pub fn visibility(&self, id: u64) -> Visibility
```

`visibility` is the walk that `is_visible` was, keeping the cut part and
naming the first cause it meets; `is_visible` is removed (no production
caller; the tests match on `visibility`). The cut is made on the painted
quads (see Outcome). Export `Visibility` and `Hidden` from
`alloy::rendertree` beside `Match` and `NodeQuery`. Opacity is compared to
0 exactly as before; no new threshold.

### 3. flux: marshal it

`flux/src/test_plugins/gui.rs` (flux: marshalling only):

- Replace `visible(id)` with `visibility(id)`, returning JSON text as the
  other records of this module do: `{"box":{"x","y","width","height"}}`
  (rounded by the shared `round2`) or `{"hidden":"unmounted" | "exiting" |
  "transparent" | "empty" | "clipped","by":<id>}` (`by` only for
  transparent and clipped). The shaping function sits in
  `flux/src/alloy_plugins/inspect.rs` beside `node_record`, so `/tree` can
  use the same one (open question 1).
- `packages/flux-types/gui/test.d.ts:52-59`: `visible` goes, `visibility`
  comes with the record shape documented.

`gui.visible` is removed, not kept beside it: one way to say a thing, and
no backwards compatibility before the freeze.

### 4. test: aim at the visible box

`packages/test/src/index.ts` (package `test`):

- A private `visibilityOf(id)` parses `gui.visibility(id)`.
- `locator.visible` (`:776-782`): `"box" in visibilityOf(id)`. Meaning
  unchanged.
- `pointOf` (`:843-869`):
  - hidden: throw `${verb}: ${describeNode(record)} is not visible:
    <reason> (its painted box is W x H at X, Y)`, the reason one of
    - `${describeNode(by)} clips it away` / `it is outside the window`
      (clipped by the root),
    - `${describeNode(by)} is faded out` / `it is faded out`,
    - `it is on its way out`,
    - `its painted box has no area`,
    - `it is not mounted`.
  - visible: `at` is the centre of `box`. The hit check and the two
    errors after it stay; where the visible box is smaller than the
    painted box they say "the center of its visible part" in place of
    "its center" / "the center of", so the point in the message can be
    understood. For an uncut node both messages read as today (the
    existing `is covered at its center (50, 20)` assertion in
    `packages/test/tests/app.test.tsx:124` holds unchanged).
  - Update the comment above `pointOf`.
- Doc comments: `Locator.visible` (`:122-128`) unchanged; the `tap` and
  `drag` entries of the `TestApp` interface say where a locator is aimed.
- `packages/test/AGENTS.md:49-55` and `packages/cli/agents/testing.md:104-109`:
  one sentence each: a gesture on a locator lands at the centre of the
  part of the node that is visible (clipped by scrollers and the window),
  throws when no part is, and never scrolls.

No `Locator` field is added (open question 2).

### 5. /tree carries the same answer (open question 1, recommended)

`flux/src/alloy_plugins/inspect.rs` `node_record`, on every record (with
or without `props=true`; `node_record` takes the live tree always and a
`props` flag for the fields that read the live node): a `visible` field,
written exactly when a clipping ancestor or the window cut the node's
painted quad (as `quad` is written only when it is not the box): `{ x, y,
width, height }`, the bounds of what is left; `false` when hidden. A
top-level `aim: { x, y }`, the point a tap reaches the node at
(unrounded), is written wherever it is not the center of the box: a cut
node, a text or a span (aimed in its glyphs; a span's box is its text's
frame), a line (on its stroke), a turned box. Absent means the whole box is visible. `packages/cli/agents/
debugging.md` documents both fields in the `/tree` record list (the one
place the record is documented), and it and the `send_input` and
`get_render_tree` MCP texts say "tap `aim` when the record has one, the
center of the box otherwise". `packages/test`'s `NodeRecord` gains both
optional fields. The outline keeps the painted box only: tests pin it as
a string.

Cost: the visibility walk is O(depth) per node; `/tree` and `find` are
on-demand dev reads, not a per-frame path, so no measurement is owed.

## Tests

- **components**, `packages/components/tests/text-input.test.tsx` (app
  tests, on the dev client by `bun run sol test`; CI `--only app`):
  - "the placeholder reports its text's box": mount an empty `TextInput`
    with `layout={{ width: FIELD_WIDTH }}` and a short placeholder; its
    box is narrower than the field and one row high, and starts at the
    viewport's left edge. The same with `multiline`.
  - "a placeholder longer than the field is one clipped line": a long
    placeholder and one with a `\n`; the box is wider than the field
    (natural width, not wrapped), one row high, and `visible` is true.
  - "an empty field takes a tap aimed at its placeholder": the test of the
    problem statement, then `app.type("a")` reaches `onInput` (the tap
    focused the field).
- **test**, `packages/test/tests/app.test.tsx`:
  - "a tap on a node wider than its scroller lands on its visible part":
    `<view width={200} height={100} overflow="hidden"><view label="wide"
    width={5000} height={40} flexShrink={0} onPointerDown=...>`; the tap
    counts, and the down event's x is 100. The same node with `scrollX`
    on the scroller so its left edge is cut, and one cut by the window's
    right edge. A `drag` from and to locators cut the same way.
  - "a gesture on a node with no visible part says why": below the fold
    of a labelled `overflow="hidden"` view (`view labelled "list" clips it
    away`), under `opacity={0}` (`is faded out`), outside the window, and
    a zero-size node; `tap` and `drag` both.
  - The existing "visible is painted" and "covered node" tests pass
    unchanged.
- **alloy**, `alloy/src/tests/inspect.rs` (`cargo test -p alloy --lib`):
  `visibility` returns the cut rect for a node cut on one axis, on both,
  and by the window; each `Hidden` variant with the right id; the cases
  `is_visible` had, matched on `visibility`.
- **flux**: `cargo test -p flux --lib --features gui` and `--features
  test` build with the renamed export; if open question 1 is taken, a
  record test for the `visible` field beside the existing `node_record`
  tests.
- `bun run sol check` for the types; `bun scripts/audit.ts` on the staged
  change. Never `make test` or `cargo test --workspace`.

## Decisions

Chosen:

- **Placeholder: `anchorX="start"`, no `w`.** It is core's own spelling of
  "natural width, no wrap", the picture is identical, and the box is the
  text's.
- **One rendertree answer (`visibility`) with the box and the reason.** The cut rect is already computed
  there; the reason costs nothing more and makes the error say what to
  fix.
- **`gui.visible` replaced by `gui.visibility`.** One interface for one
  concept; no compatibility shim before the freeze.
- **Aim at the centre of the visible box, then keep the hit check.**
  WebDriver's in-view centre point; an uncut node keeps today's point and
  today's messages.
- **No implicit scroll into view.** A hidden node throws with the reason;
  the test scrolls as a user would. Nothing implicit at the low levels.
- **Both faults fixed, though either cures the symptom.** The 1e9 box is
  wrong for every reader of the tree; the aim rule is wrong for every
  node larger than its clip.
- **The End-key `1e9` gets a name.** Adjacent unnamed tuning literal;
  `Infinity` does not work there.

Rejected:

- **Placeholder boxed at the viewport's width with `maxLines={1}`.** It
  wraps first and then drops the wrapped words, so a long placeholder is
  cut at a word boundary instead of at the field's edge: a visible
  change, and it needs the viewport's width read back for no gain.
- **Placeholder as a laid-out `<text>` with nowrap.** It would join the
  viewport's layout and change the field's intrinsic width with the
  placeholder's length.
- **Clipping the box in the node record itself (`x`/`y`/`width`/`height`
  become the visible part).** The record's box is the painted box by
  contract; layout assertions and outlines pinned in tests depend on it.
- **Computing the clipped box in TypeScript from the records of the
  ancestors.** The rule already lives in the rendertree; a second copy in
  JS would drift (and `overflow` per axis is not in the default record).
- **Trying several points until one hits (corners, a grid).** A covered
  centre is a real finding today; a search would hide it.
- **A threshold for "visible enough" (a minimum area or opacity).** A
  heuristic; any area and any opacity above 0 counts, as today.

## Open questions

Answered by the maintainer on 2026-12-22, each as recommended:

1. **`/tree` records gain `visible` (plan step 5): taken.** The field is
   written on every record, with or without `props=true`: the scenario
   (an agent reading a plain `/tree` and tapping through `send_input`) is
   the case it is for, so `node_record` takes the live tree always and a
   `props` flag for the fields that read the live node. In a later round
   the maintainer added `aim` beside it, the point a tap reaches the node
   at, since under a rotation the center of `visible` can miss the node.
2. **A public `locator.visibleBox`: not added.** `locator.record.visible`
   carries the part where it is cut.
3. **A multiline field's placeholder stays one clipped line.**


## Outcome (2026-12-22)

Built as planned, with these changes from the plan, from the
review rounds:

- **The cut follows the hit test's gates.** `RenderTree::visibility`
  carries the node's box up the chain (`chain_polygon`, the walk behind
  the painted quad and the bounds too) and cuts it by each clipper in the
  clipper's own frame, as the hit test's overflow gate does
  (`hit::clip_box`: the axis-aligned box, per axis; a zero-height box
  that clips x still has its strip), before the clipper's matrix, and at
  every perspective at the eye's near plane. It answers `Visible { bounds,
  aim, cut, centered, region }`: the bounds of the cut part, a point the
  hit test takes the node at, whether anything cut the box at all (a cut
  can keep the bounds: a corner snipped off), whether the aim is the
  box's own center, and the region the aim is in. An uncut upright node
  answers its `bounding_box_viewport` exactly. Box against box (the plan's
  first build), a rotated node or clipper was aimed beside itself and the
  tap went to the page under it.
- **Hitting and aiming share one source.** alloy's hit code exposes the
  region a node takes a pointer by, `RenderTree::pointer_region`, built
  from what the hit tester itself tests: the painted box for a view, a
  window or a shape (whose point test, a path's or a stroke's hole,
  decides in the end); for a text or a span, the placed runs of its
  glyphs (`Text::placed_runs`, the one iterator `hit_run` also looks a
  point up in) cut to the text's hit frame (`hit::in_frame`, the
  half-open frame test, against the laid-out box or a detached text's
  inherited frame); for a stroked line, the bands around its stroke; for
  a design-size view, the design rect its fit letterboxes in its box (the
  hit test takes it nowhere else). `visibility` clips that region
  by the same clippers and the window and aims at the centroid of the
  first piece left; a text with no run laid out (empty, or changed since
  its last paint) is aimed in its frame, where it is hit too. Nothing left
  hides the node: `Hidden::NoGlyphs` (a span with no glyph laid out: a
  `maxLines` cut it off) or `Clipped`. A text paints past the frame it is
  hit in, so glyphs seen only outside it (a label drawn beside a marker)
  are not hidden: `Visibility::OutOfReach { bounds, cut, by }`, painted
  where no pointer reaches them, `by` the text whose frame it is. Three
  review rounds found the aim and the hit computed by two copies of the
  rules (a rotation, a path's shape, a text's frame); this ends that.
- **The gates are shared too.** The overflow clip per axis
  (`hit::clip_axes`), the exiting gate (`hit::exiting`) and the
  pointer-events cascade (`hit::pointer_events_in_force`, from
  `hit::ROOT_POINTER_EVENTS`) are one set of functions in `hit.rs` that
  `hit_recursive`, `visibility` and `pointer_events` all call; `display:
  none` is `Element::is_hidden` for both. Two rules are `visibility`'s
  alone: opacity (the hit test takes a node at opacity 0) and the window
  clip (the hit test is never handed a point outside the window).
- **A line takes the pointer near its stroke only** (approved by the
  maintainer; it changes what an app's taps hit). `ElementKind::is_in_bounds`
  sent a line to the frame test, so its own stroke test (`HIT_SLOP`) was
  never reached and a line took every tap in the frame it is drawn in. A
  stroked line's region is the band around its stroke the point test
  takes (`PointerRegion::Stroke`); a line painting no stroke keeps its box,
  like a path's, with its point test deciding. It is aimed inside the
  first of its stroke bands (`Line::stroke_bands`: each segment inflated by its hit reach,
  `Line::hit_reach`, the constant the stroke test measures by) left
  inside the clippers and the window, at the centroid of what is left;
  nothing left is Clipped. That holds for every shape the kind draws:
  vertical, diagonal, thick, dashed (the hit takes the gaps too),
  polylines and closed ones, and a thick diagonal whose middle a clipper
  cuts away. A zero-length segment (a dot) takes the pointer in a circle,
  so its band is the square inscribed in that circle: a dot a clipper's
  corner cuts is aimed inside what is left of the circle, never in a
  corner of a bounding square the hit test does not take. A line is
  `cut` exactly when a clipper or the window took part of its bands.
- **Perspective is hit through its projection** (approved by the
  maintainer). `View::transform_to_local` applied the 4x4 inverse at z = 0,
  which is not the inverse of the projection paint draws, so under
  `rotateX`/`rotateY`/`perspective` hit and paint disagreed. It now
  inverts the plane's homography (the x, y and w rows and columns of the
  paint matrix), exactly, in f64; a point behind the eye or too near it
  (w at most `NEAR_W`, the one near plane the geometry walk cuts at too)
  or a collapsed plane (|det| at most `PLANE_SINGULAR_EPSILON`) is a
  miss. A plane with no perspective keeps
  the 2D affine inverse in f32, and a view with no matrix prop only moves
  by its translate. Every window-to-local mapping (the hit descent,
  `locals_along_path` for the local coordinates delivered in events and
  drags, `/tree?at=`) goes through that one function. A node the
  pointer has no point of (behind the eye of a perspective on its chain,
  or a collapsed transform) gets `localX`/`localY` null, and a node whose
  parent has none `parentX`/`parentY` (decided by the maintainer; -Infinity
  before, and a delta of two of those is NaN, which a summed offset never
  leaves). The 2d and 3d events' `x`/`y` follow. A wheel event, a tap and a
  recognizer's `at` always have a point and stay `number`: the first is hit
  live, and no gesture starts or taps on no point. Core's pan, long press
  and transform, the slider, the card and the editor field skip a move
  without one.

  Paint follows the documented flat contract now (decided by the
  maintainer; packages/core/src/types.d.ts, CSS `transform-style: flat`):
  it chained the full 4x4 matrices of nested 3D views, so a parent's
  perspective or 3D turn gave its children depth that the contract, the
  hit test and the geometry walk did not. Each view's composed matrix
  drops its depth (`flatten` in kinds/view.rs: the z its plane comes out
  at is 0, the z input kept so the matrix stays invertible), so paint, hit
  and geometry carry a plane into its parent's the same way, nested 3D
  included, wherever no point is behind the eye at more than one level:
  the hit test and the geometry walk drop a point behind the eye at each
  level, while the GPU clips on the composed w only, so a point behind
  the eye at two levels can still be drawn
  ([nested-3d-paint-behind-the-eye](../backlog/nested-3d-paint-behind-the-eye.md)).
  The strip between w = 0 and `NEAR_W` is drawn too, far out past the
  window, and taken by neither; the perspective doc, the `/tree` docs of
  `quad` and `visible` and the `PlaneInverse` doc state both. A
  single 3D view's picture is unchanged: the snapshots of a
  card in perspective and of a turned card holding a 2D child hash the
  same, byte for byte, from the build before and after. No entry of
  okf/notes/gpu-driver-faults.md applies: the change is matrix math in the
  recording, no new pass, state or GLSL. An app test
  (packages/core/tests/transform-3d.test.tsx) samples the snapshot of a
  red leaf under an outer perspective={500} rotateY={0.8} and an inner
  rotateX={0.9}, the same orthographic, and under one 3D view: every red
  pixel with red all around takes a hit on the leaf and no bare one does;
  on the build before, the two nested cases failed and the single one
  passed.

  On the inspection side the clippers cut on the walk up the chain
  (`chain_polygon`), each in its own frame as the axis-aligned strips of
  the hit test's overflow gate (`hit::clip_box`, which the hit test now
  uses too), before its matrix; at every perspective the polygon is cut at
  the hit test's near plane (`NEAR_W`, w at least a thousandth, which
  keeps the coordinates bounded) and its points projected directly, in f64 until
  the window clip. So a box partly behind the eye is the part in front, a
  clipper reaching behind the eye cuts exactly as it hits, and the painted
  quad and box a record reports are the part in front too. A first try cut
  in window space against the clippers' painted shapes (with the eye's
  plane at w = 1e-9 and crossings rounded to f32), which lost the part in
  front at random and clipped both axes of a one-axis clipper; the review
  found a card in perspective={150} rotateY={1} painted and tappable but
  answered "no area". A turned box nothing cut is aimed at its shape's
  centroid (the center of its bounds can sit on an edge within float
  noise).

  Local coordinates delivered in events changed at float-noise level for
  2D apps too: a translate-only view maps a point by subtracting its
  translate, and paint now composes such a view as the translate alone
  (it added and took back the rotation center, an ulp off), the same
  formula; a turned or scaled 2D view maps by the 2D affine inverse, which
  the review measured within 1.4e-3 points of the old path when well
  conditioned and 0.07 near a collapsed scale.

  The cost, release builds before and after on one desktop core, run
  alternately, best of three runs each (a probe since removed; painted
  trees of 20 101 nodes, 100 rows of 100 cells with a rect each; 500
  points per hit case):

  | Case | Before | After |
  |---|---|---|
  | hit test, no transform | 4.1 us | 4.1 us |
  | hit test, every row turned and every cell scaled | 7.7 us | 8.8 us |
  | hit test, every row and cell in 3D (every hit walks all of it) | 583 us | 796 us |
  | hit test, one polyline of 10 000 points | 0.04 us | 26 us |
  | one path to locals, no transform / turned / 3D | 0.047 us | 0.048 / 0.068 / 0.072 us |
  | paint walk, 10 000 views moved, no transform / turned / 3D | 13.0 / 10.9 / 9.6 ms | 12.0 / 11.1 / 9.5 ms |
  | a word changed in a text of 2000 spans | 159 us | 168 us |

  The 3D hit pays for the exact projection in f64 (the build before
  answered other nodes there); the polyline for a point test over its
  segments, where any point of its box hit it before. A hit test runs per
  pointer event, and once per drawn frame for each pointer that hovers
  (`refresh_hover`). The text case read 243 us as first merged: each sync
  filled a std map of the spans' runs anew. It is a `NodeMap` the text
  keeps and refills now.
- **A miss is a type.** `transform_to_local` answers `Option<Point>`:
  None (behind the eye, a collapsed transform, a result that is not a
  finite point) ends the hit descent for that subtree, where a sentinel at
  negative infinity once went on down and came back from a child's
  projection as NaN, which passed every comparison: a rect under nested
  3D views took a third of the window's taps. Every kind's point test is
  NaN-safe too. `locals_along_path` keeps a frozen gesture's deliveries
  for such a node, at negative infinity, so the arrays stay parallel.
- **A line's bands decide.** A thin stroke takes the pointer in its slop
  past its painted box, so a line whose box a clipper cut away is still
  Visible where its bands reach inside. The hit test's paint-envelope
  gate (`cull::envelope`, which skips a subtree whose painted extent does
  not hold the point) counts a line's extent out to its hit reach, so the
  slop is taken under a wrapper whose box holds neither the stroke nor
  the point too; no other kind takes the pointer past its paint outside
  a laid-out ancestor's box. An app test taps such a line.
- **What took the box is named.** `Hidden::BehindEye` (record
  `behind-eye`) when what was left of the box is behind the eye of a
  perspective, the eye's plane named even after a clipper cut part of it
  (the walk reports that it cut at the eye, not inferred from what is
  left); a node whose own box has no area is `Empty` before the walk, so
  a zero-size node under a faded or exiting ancestor says so;
  the visibility record carries `region` (`box`, `design`, `glyphs`,
  `stroke`), which the test package words its messages from.
- **A hair left by a cut counts as cut away.** A part thinner than
  `MIN_PART_THICKNESS` (0.003 points, its area over its half perimeter)
  is `Clipped`: the hit test resolves the aim in f32 through every frame,
  and with scrolls thousands of points out its error reaches a few ten
  thousandths of a point. A random-box test (20 000 cases in the suite,
  200 000 run once; slivers from a millionth of a point to a point at a
  clipper's edge, scrolls to 5000, rotations and scales, and rotateX/rotateY
  under perspectives from 50 points, strong enough to put clipper and box
  partly behind the eye) has every aim hit its node, and a grid scan finds
  no point landing on a node answered Hidden (but for faded ones, which the
  hit test takes, and hairs thinner than a pointer is aimed into), now
  with design sizes and rounded-rect, oval and diamond-path leaves, and a
  scan of Visible nodes for hits outside the polygon they are painted as;
  at a minimum of 0 it missed 61 of 20 000. The review's own four-level
  fuzz (views, design sizes, lines; 70 000 chains) has no miss and no
  wrong Hidden on this build.
- **A text's spans cost its runs once per read.** `RenderTree::reading`
  (its cache dropped by a guard however the read ends) keeps each text's
  placed runs for one inspection read (a `/tree`
  answer, a test's find or record), and a span picks its own out of them
  by a binary search over the text runs it owns (`Text::span_runs`, kept
  with the runs in `sync_text`): the in-flow placed runs follow the text
  runs in order. `visibility` over every span of one text, release build,
  one 800-wide text of N spans, best of five:

  | Spans | Before | After |
  |---|---|---|
  | 500 | 4.40 ms | 0.51 ms |
  | 2000 | 100.97 ms | 2.88 ms |
  | 8000 | 1816 ms | 13.5 ms |

  Outside a read a span still pays its text's run check (the layout's
  fingerprint compares every run), once per call.
- **`Hidden::NotDisplayed(by)`**, the nearest `display: none` node, named
  before the other causes ("<node> is not displayed").
- **`is_visible` is removed**; the tests match on `visibility`.
- **A gesture lands on the node or throws.** The hit must reach the node
  or something in it. Reaching its container counts only when the node is
  `pointerEvents="none"`, or the container captures (`pointerEvents="all"`,
  which the hit test stops at; `RenderTree::pointer_events`, the hit
  test's cascade). Otherwise it throws: covered by another node, or, where
  the container takes the pointer because the node's own shape misses its
  center (a path), naming that container. Aiming on a path's shape was
  not built: no cheap point-on-shape answer exists, and throwing says
  what to do.
- **`flux:test/gui`**: `visibility` answers `{ box, aim, cut }`, `{ box,
  aim: null, cut, by }` (painted out of reach) or `{ hidden, by? }`
  (`not-displayed`, `no-glyphs` added), the
  box rounded like a record's and the aim unrounded (rounded, the center
  of a sliver at a clipper's edge lands on the edge); `pointerEvents(id)`
  is new. The maintainer approved both names.
- **`/tree` records**: `visible` is the bounds of the cut part, written
  exactly where the quad was cut (alloy's `cut`), and `aim` the point a
  tap reaches the node at, written wherever it is not the center of the
  box (alloy's `centered`: a cut or turned node, a text or a span aimed in
  its glyphs, a line on its stroke); approved by the maintainer. It is
  `null` for a text painted where no pointer reaches it: `visible` and
  `locator.visible` are about paint alone.
- **Pointers between tests and engines.** A test's mouse left the test
  host's `InputState` holding its position, and the next test hovered
  from it: `InputState::clear` runs in the per-test reset. That leak also
  hid a second fault: the resampler was restarted at a new engine's first
  frame, which dropped a move fed before it (a mouse tap right after the
  mount lost its hover). The restart now runs at the engine swap, before
  the new engine exists.
- **Decided no (the maintainer):** no reset of the window's cursor shape
  at the engine swap, and no release of the pointer lock at boot. Window
  state survives an engine reload by design: alloy reports the pointer
  lock to the new engine at its init (`alloy/src/app.rs`, "Pointer lock
  survives an engine reload"), and the next app's first hover sets the
  cursor.

Verified: `cargo test -p alloy --lib` (rotated node and clipper cases
against the box-against-box point, zero-height and zero-width one-axis
clips, a cut that keeps the bounds, each hidden cause, the cascade, and
the text cases: an end-anchored label running out of its cell, a big word
past its frame, a span in a scrolled clipper, a one-span text wider than
its cell, glyphs wholly outside the frame and a span a `maxLines` cut off;
each aim hit-tested back to its node; a rect, an oval, a texture and a
shader placed by `anchorX`/`anchorY`, aimed where the anchor puts them;
lines missed 46 points off the
stroke, hit on it and within its slop, every line shape aimed on its
stroke; the card in perspective hit just inside its child's painted quad
and missed just outside; the random-box test with perspective and random anchors, 20 000
cases in the suite and 200 000 run once), `cargo test -p flux --lib
--features gui` (the record's `visible` and `aim`, the visibility record
with `cut`, the unrounded aim), `cargo test -p lattice --lib` eight runs
in a row, and `bun run sol test` on the release dev client and flux
binary (the reviewer's repros as taps: rotations, the zero-height anchor,
the sliver, the capturing container, the spans and labels out of their
cells, the span cut off by `maxLines`, the path that throws, the cut that
keeps the bounds, the not-displayed and pointer-events cases, the hover
pair, the line tapped on its stroke and not 46 points off it, the child
of the card in perspective). The scroller and window aiming tests failed on the code before the
fix; the rotation repros failed on the box-against-box code in the
review, and the alloy rotation tests check that the box-against-box point
misses.

The maintainer looked at a nested-3D example on a desktop display
(2026-12-27) and found it right. Not verified: a device; a real mouse
across a dev reload.
