# @solidrt/core - agent notes

Dense, self-contained facts for writing a SolidRT app. The prose lives in
docs/ (also the website); when this conflicts with it, trust this file and
the types in src/types.d.ts and jsx-runtime.d.ts.

SolidRT is a custom SolidJS renderer: it paints through a Rust runtime, not the
DOM. There is no HTML, no CSS cascade, no `className`.

Six companion files carry the depth this one leaves out; read the one that
matches the work before starting it:
- agents/painting.md - what you paint with, and what replaces each CSS
  reflex. Read before styling a screen: a background, a gradient, a shadow,
  an effect, vector art, a chart.
- agents/performance.md - the performance model, in order of leverage. Read
  before writing any per-frame code, any animation, or anything that writes
  properties in a loop, and before choosing a frame-rate policy (the
  cadence hold, frame pacing).
- agents/haptics.md - touch feedback by intent, the support query and the
  capability. Read before making the device respond to a tap, a toggle,
  an error or a hit.
- agents/platform-facts.md - what this platform has (`availability(name)`),
  what the user allows (`permission(name)`), their states and the
  show-unless-unavailable rule. Read before gating a feature on the
  platform or on the user's answer: a file dialog, a link, the share
  sheet, the clipboard image, haptics, a camera, a microphone.
- agents/glyph-atlas.md - `flux:font` mask cells, the glyph rasterizer
  behind a grid drawn in one shader pass. Read before drawing text the app
  lays out itself: a terminal grid, a code editor, thousands of cells that
  change every frame.
- agents/runtime-policies.md - the behaviours the runtime picks for the
  app (frame pacing, the cadence hold, the snapshot raster budget, the
  power preference, the garbage collection, the touch tuning, the text
  rendering) and how to read or override one. Read
  before overriding a runtime default, or reading which value is in force.

When SolidRT itself gets in the way (a bug, a missing export, a doc that
misled you, a trap nothing warned about), append it to SOLIDRT-FEEDBACK.md
in the project root, creating the file if needed: what you hit, and what
you expected instead. Write about SolidRT only, and leave out everything
about the app being built: its name, purpose, features, domain, data and
code. When a repro helps, write a minimal snippet with generic names, not
code taken from the app.

## The window is device-sized - design fluid

A SolidRT window is host-sized and resizable, and the SAME app runs on phones,
tablets, and desktops. There is no default "desktop" size to design against.
Design fluid by default: derive sizing and layout from the live window, do not
hardcode desktop pixels.

- Size the layout from `windowSize()` / `capabilities.windowSizeClass`, not from
  fixed pixel widths. Let flex (`flex`, `flexWrap`, `gap`) and percentages carry
  the layout so it reflows on resize instead of clipping or leaving dead space.
- Gate hover-only affordances on `capabilities.hover`. Hover-zoom, hover-reveal,
  and tooltips are dead on a touch device with no pointer that can rest. When
  `capabilities.touch`, provide a tap/press path to the same action.
- `windowSizeClass` uses Material 3 width breakpoints (logical px): `compact`
  (<600), `medium` (600-840), `expanded` (>=840). Drive column counts / layout
  switches off it (see the responsive-grid example).

Exception - fixed-aspect content. For content with fixed internal geometry
(diagrams, slides, dashboards, games, emulators), do not branch on window size
at all: author everything in one design space and let `designSize` fit it.
`<view flex={1} designSize={[1280, 800]}>` uniformly scales and centers the
children (letterboxed), pointer events on them arrive in design coordinates,
and the same code runs unchanged from a desktop window to a phone. Laid-out
children (flex, percentages, text wrap) resolve against the design size too,
so a whole panel scales into a smaller box without reflowing; the view itself
sizes like a replaced element whose intrinsic size is the design size. One
trap from flexbox, not from designSize: in a flex row a width-only design-size view
is stretched to the line's height under the default alignment, so give the
view `alignSelf="flex-start"` (or the row a non-stretch `alignItems`) to get
the design aspect - `aspectRatio` does not override stretch. Reach for
`windowSizeClass` branching only when the layout genuinely reflows across
form factors.

To ask for a window size on desktop, declare `<window size={{ width, height }}>`
in logical points. It applies when the value changes and does nothing on
Android or the TV. It is not a constraint: a user drag is not fought and does
not write back, so re-declaring the same size does not snap the window back,
and a tiling compositor may ignore it. Read the actual size from `windowSize()`;
the dev tree's `size` prop is the declared one. The size a window opens at
is the project's `"solidrt": { "windowSize": { width, height } }` key in
package.json; the prop is for a change while the app runs.

`env` and `capabilities` (both exported from `@solidrt/core`) are the two
objects that expose this. They are plain objects with REACTIVE GETTERS, not
functions - read them as `capabilities.windowSizeClass`, `env.displayScale`
(NOT `capabilities()`); the getter reads reactive state underneath, so a read
inside JSX / a memo / an effect re-runs when it changes. (`windowSize()` and
`safeArea()` from `./window` ARE functions - call those.)

```ts
import { env, capabilities } from "@solidrt/core"

env.windowSize        // { width, height } (same value as windowSize())
env.displayScale      // device pixel ratio (hi-DPI factor)
env.safeArea          // inset distances from each edge
env.systemTheme       // "dark" | "light" | "unknown" (resolves after startup)
env.orientation       // "portrait" | "landscape" | ... | "unknown"

capabilities.windowSizeClass   // "compact" | "medium" | "expanded"
capabilities.hover             // a pointer can rest over content (mouse/trackpad)
capabilities.touch             // direct touch input present
capabilities.precisePointer    // pixel-precise pointing (mouse/trackpad)
capabilities.keyboardNav       // hardware-key navigation available
```

Read behavior decisions through `capabilities`; read `env` directly only when
you need the raw fact (e.g. `env.displayScale` for asset sizing below).

### Vectors vs raster, and hi-DPI

Because the drawn size is fluid and the display DPI varies, asset format is a
real design decision, not an afterthought:

- Prefer VECTORS (`parseSvg` draws mapped to `<d-path>` in a `designSize` view)
  whenever the render size is fluid or DPI varies - they stay crisp at any
  size x `displayScale()`.
- RASTER (`<texture>` / `createImage`) needs source resolution >= displayed size
  x `env.displayScale`, or it softens on hi-DPI. Author raster at 2-3x the
  largest size you will ever draw it. A 256px PNG blown up large on a hi-DPI
  tablet will look soft; the same art as SVG will not.

## Setup

```sh
bun add @solidrt/core        # the renderer
bun add -d @solidrt/cli      # the `sol` tool (see its AGENTS.md)
```

Core primitives alone are enough to build a full app. The optional extensions
(each with its own AGENTS.md) build on it: `@solidrt/components` (themed
widgets), `@solidrt/2d` (2D graphics and games), `@solidrt/3d` (scene graph).

tsconfig.json - the two load-bearing lines are jsx + jsxImportSource:

```json
{ "compilerOptions": {
  "jsx": "preserve",
  "jsxImportSource": "@solidrt/core",
  "moduleResolution": "bundler",
  "strict": true
} }
```

Peer deps @solidjs/signals and @solidjs/universal must match (currently
2.0.6); bun resolves them from peerDependencies. On a version bump,
`bun install` only warns ("incorrect peer dependency") and keeps the old
ones, and so does deleting their node_modules copies first (bun 1.3.14
reinstalls them from bun.lock). `bun update solid-js @solidjs/signals
@solidjs/universal` does not read the pin either: it adds all three to
package.json at the registry's `latest` tag, whatever version that is.
The recipe that works pins all three explicitly at the new version:
`bun add solid-js@2.0.6 @solidjs/signals@2.0.6 @solidjs/universal@2.0.6`.
It moves exactly those three lock entries and nothing else. An app `sol
init` wrote has the three pinned in package.json already (the scaffold
carries them, and release.yml takes the pins from core's peerDependencies
at publish), so there the upgrade is the pins edited and `bun install`.
Do not delete `bun.lock` or its entries to force it: bun then re-resolves
every dependency, and a package that floats elsewhere fails the typecheck
in a way that reads exactly like Solid fallout. A Solid bump in this repo
moves core's peerDependencies and the scaffold's pins
(packages/cli/src/init/scaffold/package.json) together.

## Element model (the parts that are easy to get wrong)

- `render(() => <App />)`. The returned root MUST be a `<window>` or it throws.
  Call render once, at the top level.

- Errors never halt the app. One thrown while computing an element's props or
  a child expression is contained at that element: it keeps its last good
  value, one `Contained error` log line names the node and the .tsx line,
  and it recovers when the expression computes again. Anything unclaimed
  beyond that (a throwing `createEffect`, an error while mounting) reaches
  render()'s root boundary, which replaces the app's window with an error
  window (message, stack, a Reset button that retries the failed
  computations) and logs `Uncaught error`. `<Errored>` gives a subtree its
  own in-place fallback.
  An `onFrame` (or `onBeforeRender`) callback is its own boundary,
  event-listener style: a throw is caught and logged (`Error in onFrame
  callback`, repeating every frame), the subscription stays, and THE REST OF THAT CALLBACK IS
  ABANDONED - what it wrote before the throw lands, what came after never
  does, frame after frame while the app keeps presenting. A partial frame
  is therefore a live possibility: every sprite drawn after the throwing
  line simply stops appearing, which reads on screen as a logic bug, not a
  crash. Check the logs before reasoning about a rendering symptom.

- Two kinds of element:
  - Containers - `<window>`, `<view>`. Do layout + transform + pointer events.
    THEY DO NOT PAINT. A `<view>` has no background/fill prop.
  - Draw primitives - `<rect>`, `<oval>`, `<path>`, `<texture>`, `<shader>`,
    `<text>`. These paint. To give a view a background, render a draw primitive (e.g.
    `<d-rect>`) as a child, behind the content.

- Paint color is the `color` prop (a CSS color string). There is NO `fill`,
  `stroke`, or `background` prop (some older doc examples are wrong about this).
  Outlines: `drawStyle="stroke"` (or "stroke-and-fill") plus `strokeWidth`
  on a shape; `outline={{ color, width }}` on a `<text>`, which has no stroke
  props. A `<texture>` has no `color`: `opacity` fades it.
  A `<rect>` that takes its geometry from its box (no `x`/`y`/`w`/`h`)
  paints its stroke at a whole number of device pixels, rounded down, at
  least one: 1 px at a 1.5x display is 1 device pixel.
  Corner radius on draw primitives: `radius` (number or [tl, tr, br, bl]);
  on `texture` too, drawn as a rounded image in one draw - use it instead of
  a rounded `clipRadius` around an image, which tiled GPUs pay dearly for.
  On `shader` it clips the paint shader's quad to the rounded box.

- Registered JSX intrinsics: `window`, `view`, `text`, `span`, `rect`, `oval`,
  `line`, `path`, `texture`, `shader`, plus the `d-` variants
  `d-view`, `d-rect`, `d-oval`, `d-line`, `d-path`, `d-texture`, `d-shader`,
  `d-text`. Line endpoints (`x1`/`y1`/`x2`/`y2`) exist only on `d-line`; a
  laid-out `<line>` has no endpoint props and spans its layout box corner to
  corner. `points` (a flat `[x0, y0, x1, y1, ...]` array, plus `closed`)
  turns either form into a polyline and wins over the endpoints while set.
- Nesting rule: d-* elements go under anything; laid-out elements only under
  laid-out parents. A detached subtree is entirely detached, and the insert
  throws otherwise (`<view> cannot be a child of <d-view>: ...`). So a
  component that renders any laid-out element is a LAYOUT component and
  cannot be used inside a d-* subtree, and a component meant for d-* trees
  renders d-* only. Say which in the component's doc comment: the types
  cannot tell (every JSX expression is the same `Element`).

- Plain vs `d-` variant (the `d-` prefix means "detached" - detached from the
  layout engine, Taffy): a plain element (e.g. `rect`) is `RectProps &
  LayoutProps`, so it draws AND is laid out by Taffy. The detached variant
  (`d-rect`) is `RectProps` only - it draws but is NOT in the layout pass; you
  place it yourself with `x`/`y` (omit them and it fills the parent, which is
  how backgrounds work). Laid-out elements are the DEFAULT for building a
  screen: structure, cards, panels, labels - anything flex/gap/padding
  should place - is `<view>`/`<text>` and plain primitives. Reach for `d-`
  only with a concrete reason: a background/underlay, free-form drawn
  geometry (a chart's marks, a diagram, vector art), an overlay pinned at
  coordinates, or as a performance lever for many directly-positioned,
  often-animating elements (e.g. hundreds of balls), where `d-` skips the
  per-element layout plain elements would incur. Hand-positioning what flex
  would place - a card built from d-rects and d-texts at computed offsets -
  forfeits wrapping, sizing and resize behavior for nothing: inside a chart
  the marks and axis labels are d-*, but the card around it is a `<view>`.
  A `designSize` view is NOT a reason to go detached - laid-out children
  resolve in design units too.

- Transform origin on a `d-view`: with `originX`/`originY` unset, scale/rotate
  pivot at the view's local (0,0) - the origin its children's coordinates are
  authored against - not at a box center (a laid-out view pivots at its own
  box center; a d-view has no box). To scale a detached group around its
  content's center, set the origin explicitly in pixels, e.g.
  `originX={100} originY={50}` for content drawn in a 200x100 local space.
  Avoid pct()/keyword origins on a d-view - they resolve against the box
  inherited from the nearest laid-out ancestor.

- Transforms live on views only. A draw primitive (`d-rect`, `d-text`,
  `d-path`, ...) paints in its parent's space and has no `rotate`, `scale`
  or origin of its own; to spin or scale one in place, wrap it in a `d-view`
  carrying the transform, with the origin set in pixels as above. So a
  rotating glyph is two nodes, the view at the pivot and the text placed
  around it - `<d-view x={cx} y={cy} rotate={r}><d-text anchorX="middle"
  y={-h / 2}>{ch}</d-text></d-view>`.

- A detached box (`d-rect`, `d-oval`, `d-texture`, `d-shader`) sits on
  `x`/`y` by its top-left corner; `anchorX`/`anchorY` (fractions of the
  box, default 0, any finite number) name another point of it to sit
  there: `anchorX={0.5} anchorY={1}` stands a picture on its feet. Paint,
  hit testing and bounds use the placed box; `fit` maps pixels inside it.
  A cut-out figure is one `d-view` per joint with each part at 0, 0 and
  its anchor on the joint, so it turns about the joint with no offset
  arithmetic (docs/detached.md, "The anchor"). Layout forms have no
  anchor (their box is their layout box).

- A `d-text` label is anchored, not boxed: `anchorX="start" | "middle" |
  "end"` makes `x` a point on the line (SVG's text-anchor), the text shapes
  at its natural width (no wrap) and its lines align to the anchor's side.
  Without `anchorX` a d-text is a paragraph box wrapping at `w` or at the
  inherited box, and `textAlign` aligns inside that width - so
  `textAlign="right"` on a `w`-less d-text aligns to the ancestor's right
  edge, not to `x`. Reach for `anchorX` on chart, axis and diagram labels.

- Layout-affecting vs not (this matters for per-frame work). Props fall in three
  buckets, split by where they take effect:
  - `LayoutProps` - width/height, min/max sizes, margin, padding, `position` and
    its `top`/`right`/`bottom`/`left` offsets, flex*/gap/display, grid*,
    aspectRatio, overflow. Changing ANY of these triggers a Taffy reflow of the
    node and its subtree.
  - `TransformProps` - x, y, scale/scaleX/scaleY (scale multiplies the axes),
    rotate/rotateX/rotateY, perspective, originX/originY, transform (an
    outermost matrix sextet), scrollX/scrollY. Applied at paint/composite; NO reflow.
  - Paint - color, blendMode, drawStyle, strokeWidth, radius, a text's
    outline, a texture's opacity. Also no reflow.
  So to MOVE or animate an element - dragging, transitions, per-frame motion -
  translate it with the transform `x`/`y` (or scale/rotate), never by animating
  `left`/`top`/`margin`/`width`. Common trap: `left`/`top` read like "position"
  but they are LAYOUT offsets (for `position:absolute`), so driving them every
  frame reflows the tree (and on a repaint boundary re-makes its cache every
  frame). Anchor the element once with layout (e.g. `position:absolute` at
  `left:0,top:0`, or just let normal flow place it) and then translate it
  with `x`/`y`.

- Repaint boundaries are view props. `repaintBoundary={true}` keeps the
  subtree's recorded draw list and `repaintBoundary="snapshot"` keeps its
  pixels as a texture, each reused until something inside changes.
  Transforms and opacity on the boundary or any ancestor apply at
  composite time and keep the cache; under a moving scale a snapshot is
  composited stretched, re-rasterized only past a ratio of 1.5 and once at
  rest. Fence the static bulk next to the animators: content that changes
  every frame re-rasterizes a snapshot every frame, which costs more than
  no boundary. Switching the mode is
  cheap (snapshot, off, snapshot with nothing changed inside reuses the
  texture), so turn a boundary off while its content is live.
  `antialias={false}` rasterizes a snapshot without its 4x multisampling:
  cheaper, with hard-edged vector content (the old
  `repaintBoundary="snapshot-no-aa"` throws and names this). `freeze` on a
  snapshot view holds its picture while the subtree keeps changing,
  stretched under any scale, until `freeze={false}`: for a gesture over
  live content (a zoom-out over live tiles, a page transition, a heavy
  card dragged); the live-tile pattern is
  `repaintBoundary={live() ? false : "snapshot"} freeze={!live()}`. The
  trap: layout and hit testing stay live inside a frozen view, so taps
  reach the live targets, not what the picture shows (`pointerEvents="all"`
  on the frozen view takes them as one target). Both props are inert off a
  snapshot boundary. agents/performance.md rules 5 and 6 have the scale
  rule, the switch, the freeze's other traps and what each costs.

- Measuring layout: never re-derive an element's position with your own
  arithmetic - the layout engine already knows, so ask it.
  `getBoundingBox(ref)` returns the node's laid-out box
  ({x, y, width, height}, transforms composed, relative to the nearest
  `position="relative"` ancestor, else the window);
  `getBoundingBoxViewport(ref)` is always window-relative (the space pointer
  `clientX`/`clientY` report in). Both are snapshot reads of the last
  computed layout, not reactive - read them in `onLayout(fn)` (fires after
  layout, before paint) or in an event handler. `getLayoutBox(ref)` is the
  box in the parent's frame with no transform composed, and
  `getScrollOffset(ref)` the offset a `<view>` is painted at now ({x, y},
  the animated value while a scrollX/scrollY transition runs; in a frame
  callback the last frame's, in onLayout this frame's). What one element
  measures needs no poll: `onResize={e => ...}` (every laid-out element;
  `{ width, height }`, the getLayoutBox size) fires when a layout pass gave
  it another size, the first layout included, and `onScroll={e => ...}` (a
  `<view>`; `{ x, y }`, the painted offset) in every frame in which its
  offset changed, a step of a transition included. Both run after layout and
  before paint, ahead of the onLayout handlers, on that element only, and
  what they write is in this frame. When handlers change the layout or an
  observed value, layout runs again and so do they, up to four rounds in a
  frame, so sizes that depend on each other settle before the paint. So an
  onLayout handler can run more than once per frame, sees the result of its
  own write, and must settle: write only what differs. One that never does
  is cut off at the bound with a log line, and goes on in the next frame
  (`window.postLayoutRoundsMax` and `postLayoutStopped` in the stats). The
  canonical shape: let flex place the boxes, measure them in onLayout, and
  drive DETACHED drawing from the result - a d-path connector between two cards, a badge pinned to
  a bar. Two rules keep it to one round: write the measurement only to props
  that do not affect layout (a `d` string, a d-* position, a transform), and
  call `flush()` after the write so it lands in this frame's display list.
  See examples/on-layout-connect.tsx. A draw target that sizes to the
  element showing it (a scene or a 2d view filling its pane, a shader
  backdrop behind a card) is this pattern with one more input, the
  display scale, which changes without a layout: `followBox(what, () =>
  leaf, box => ..., { deps?, missing? })` measures the leaf after every
  layout and again when the display scale or `deps` change, and hands
  `apply` the box in the leaf's own units (`layout`) and in device pixels
  (`device`, unrounded: display scale, designSize fits and ancestor
  transforms composed), so the consumer keeps only its size decision
  (`setTargetSize(tex, round(device.width), round(device.height))`). It
  warns once, naming `what`, for a leaf laid out at zero size (a
  size-contained leaf under an unsized parent) and, with `missing`, for a
  leaf that never arrives. @solidrt/3d's and @solidrt/2d's fill modes are
  built on it.

- A flex item never shrinks below its content on its own (CSS `min-height:
  auto`, the same here): in a column, a content-sized child - a paragraph, a
  list, a multiline field - keeps its content height and overflows a parent
  that is too short, whatever `flexGrow`/`flexShrink` say, because the
  automatic minimum size pins it. Give the child that should fit
  `minHeight={0}` (`minWidth={0}` in a row), or make it a scroll container
  (`overflow="hidden"` or `"scroll"`, whose automatic minimum is 0). A
  `flexGrow: 1` child that ends up TALLER than its parent is this trap, not
  a broken grow.

- Text `lineHeight` is a MULTIPLIER of fontSize (1.3-1.6 is typical), not
  pixels. A CSS-reflex value like 22 makes each line box 22x the font size:
  the text becomes blank space and the parent balloons.

- JSX text children collapse whitespace (ordinary JSX semantics): runs of
  spaces become one, so space-padding a mono label collapses silently. An
  expression container preserves it - `<d-text>{"one    two"}</d-text>` - and
  `\n` inside one produces a hard line break.

- Rich text: `<span>` inside `<text>` restyles a run (`color`, `fontFamily`,
  `fontSize`, `fontWeight`, `fontStyle`, `lineHeight`,
  `textDecoration="underline"`); spans nest and
  inherit inward from the `<text>`. Never lay a paragraph out word by word in
  a wrapping row to mix styles - one `<text>` with spans wraps as a whole.
  A span is content, not a box (no layout or `d-` form, no size, no
  bounding box; it takes its parent's form). A `<span>` takes
  pointer handlers (a link is a span, hit per line it spans), and any other
  element child of `<text>` (`<view>`, `<texture>`, `<path>`, ...) is an
  inline atom flowing with the words as one unbreakable box on the baseline;
  give it margins for spacing, since JSX trims the whitespace around it.

- A text style for a subtree: `withTextDefaults(() => ({ color, fontFamily,
  fontSize, fontWeight, fontStyle, fontStretch, letterSpacing, lineHeight }),
  () => <view>...</view>)` returns what the second function builds and writes
  the values on each `<text>` and `<d-text>` built in it that does not set
  them itself (a `<span>` is left to its `<text>`); nothing else inherits
  across the tree. The first function is reactive, the second runs once.
  `<TextDefaults>` in @solidrt/components is the same as an element. Nested
  calls merge per key, the nearest wins, and
  `null` clears a key to the engine default. An explicit prop wins; set back
  to null or undefined it hands the key back. The scope is lexical (the
  owner tree, not the mount): a portaled text keeps the defaults of where
  it was written, and an element built before the call (children resolved
  with `children()` in the component body) is outside it. Call it under an
  owner: its scope ends with the surrounding one. `measureText`/
  `prepareText`/`warmText` do not read it: spread `textDefaults()` into
  their options.

- A `<text>` whose content changes is prepared, broken and drawn again
  from the last paragraph that starts before the change (a paragraph ends
  at a `\n`), and a long text draws only the lines near the screen:
  appending to a long text costs its last paragraph plus what was added.
  What still grows: one paragraph with no line break in it is done whole
  on every change, a new width or a font change breaks every line, and
  the whole string crosses from JS on every change. Streamed or long
  content can also go in one `<text>` per paragraph or block, a `<For>`
  over the blocks where only the last one changes: nothing of a finished
  block is touched, and a change costs a cache lookup per sibling block in
  the same container, so keep that container to hundreds of blocks (one
  container per message, not one for the whole history)
  (examples/text-stream.tsx).

  `textWrap="balance"` is for a few lines: a text of more than
  `balanceMaxLines` lines (default 6) breaks as `wrap`.

- App-side line breaking, for text a `<text>` box cannot express: text
  poured into a shape, parting around an obstacle that is not in the flow,
  continued across columns, fitted to a box by size, or placed glyph by
  glyph. `prepareText(text, font)` shapes the words once (through the
  shared word cache) into COLUMNS, not objects: `prepared.length` units,
  unit `i` at `prepared.advance[i]`, `width[i]` (ink), `ascent[i]`,
  `descent[i]`, `start[i]`/`end[i]` (into `prepared.text`), `hardBreak[i]`.
  `layoutNextLine(prepared, cursor, width)` is the greedy breaker,
  returning one line and the `cursor` for the next, at whatever width you
  hand it per call (a chord of a circle, a slot beside an obstacle, the next
  column); `breakLines(prepared, width)` breaks the whole text at one width
  in one native call (the `<text>` breaker, `textWrap` included) and
  returns line columns with each line's top `y`. Draw each line as a
  `<d-text>` of exactly its text with the same font. Re-breaking every frame
  is arithmetic plus cache hits, so a moving or breathing shape re-flows at
  frame rate; only the first shaping cost anything. A long text (thousands
  of distinct words: a document, license notices) costs that first shaping
  for every distinct word, half a second or more on a phone in one call:
  prepare it per paragraph as the reader reaches it (docs/line-breaks.md,
  "Long texts").
  `carets: true` adds every unit's per-grapheme x positions as one table
  (`prepared.carets.first[i]` to `first[i + 1]` index `offset` and `x`) -
  the ONLY kerned per-glyph source; per-character `measureText` drops
  kerning and visibly drifts on pairs like AV/TA. Styled runs come from
  `runs` (draw such a line with a `<span>` per run). See
  examples/text-flow.tsx and examples/text-glyphs.tsx. For a grid of glyphs
  drawn in a shader pass, see agents/glyph-atlas.md.

- Events: there is NO `onClick`/`onPress`. A "button" is a `<view>`/`<rect>`
  with `createTap`'s handlers (below), never a bare `onPointerUp`: the up
  arrives on the down's path, so a drag that starts on a row in a
  scroller would activate the row. Handlers: onPointerDown/Up/Move/Enter/Leave, onWheel,
  onKeyDown/Up, onTextInput, onFocus/onBlur. `pointerEvents` gates hit
  testing and cascades like CSS: "none" on a container also disables its
  subtree until a descendant sets "auto" (or "all", which makes the element
  one target and skips its children). An event's `localX`/`localY` are the
  pointer in the running node's frame; they are null when no point of
  the node is there: mid-press or on a leave, with the pointer behind the
  eye of a `perspective` on its chain or a transform on it collapsed (a
  scale of 0). Skip such an event in a drag of your own; the recognizers
  below do. Text entry: focus a node with an
  `onTextInput` handler. Focus alone never raises the on-screen keyboard: a
  tap on the focused node (or explicit startTextInput()) does, and never
  while a physical keyboard is attached; on keyboard-equipped platforms the
  session starts invisibly at focus so text flows immediately. A press
  outside the focused node blurs it; a control that acts on the field being
  edited (a formatting button) calls `e.preventDefault()` in its
  `onPointerDown`, which skips both steps.
  `textInputHints` on the node configures the IME (type/capitalize/
  autocorrect) - identifier fields and terminals want
  `{ capitalize: "none", autocorrect: false }` (OS default auto-capitalizes). Key
  events start at the focused node and bubble leaf->root to the window (with
  nothing focused, the window alone), so `<window onKeyDown>` is the
  app-global shortcut point; `stopPropagation()` ends the walk. `focusable`
  declares focus-navigation candidacy (enumerate via getFocusables()).
  Every pointer, wheel and key event carries `timeStamp` (ms): when the
  input happened. Time anything about input with it (a press length, the
  gap between two taps, a speed from two positions), never with
  `performance.now()` in the handler: that is when the handler ran, and
  it does not follow the dev clock, `sol render` or a test. The stamp is
  the input's own time, not its delivery's: a move carries the time the
  pointer was at the position it reports, however late the frame that
  delivers it; a down, up, wheel or key the time the platform recorded.
  Compare stamps only with each other.
  A pointer move also carries `predicted` (false on every other event).
  Touch arrives in batches, and a batch can miss the frame it belongs to;
  the runtime then bridges the gap with one predicted step so a drag does
  not stall and jump, and that move has `predicted: true`. DRAW with it,
  like any move; do NOT MEASURE with it: leave it out of a velocity, a
  path or a stroke you keep. If the finger had in fact stopped, the next
  move reports where it really is with the time it got there, which is
  EARLIER than the predicted move's `timeStamp` - the one case where
  stamps go back. The recognizers below already do this.
  A move is delivered once per frame, so one behind a slow frame stands
  for many positions. `e.getCoalescedEvents()` (the web's name) lists them,
  oldest first, each with its own `timeStamp` and coordinates, the move's
  own position last; empty for a predicted move. DRAW A STROKE and MEASURE
  with the list, or a late frame straightens the curve and loses the
  speed; a plain drag needs only the move.

- Gesture recognizers, shared by every package: `createPan` (single-pointer
  drag, axis-aware slop, per-event dx/dy) and `createTransform` (merged
  pan + pinch + rotate over the whole pointer set, Flutter-Scale style: streams
  `{ dx, dy, scale, rotation, x, y, pointers }` once per FRAME. Frames, both
  recognizers: slop and span gates are finger travel and measure in window
  pixels; dx/dy are measured in the handler node's PARENT frame (the frame
  its own x/y live in) so they apply 1:1 to the node or to content inside
  it under any scaled ancestor (a designSize fit); the transform's focal
  x/y is in the node's LOCAL frame, the zoom-about anchor. Positions
  update per event, but the cross-pointer measure waits for the
  `pointerFrame` batch terminator, when every pointer is the same age; one
  finger degrades to a plain pan, and `pointers` is how a consumer gives one-
  and two-finger translation different meanings - dx/dy alone cannot tell
  them apart).
  Both ends carry the lift velocity (`onPanEnd(velocity)`,
  `onTransformEnd(velocity)`: parent-frame px/s from `createVelocityTracker`
  (`push(x, y, e.timeStamp)`, `velocity(up.timeStamp)`: it reads no clock;
  push every position, `for (let p of e.getCoalescedEvents())`, which leaves
  predicted ones out),
  a least-squares fit over the last 100 ms of positions, never the last
  two samples - the final sample before a lift is often stationary and
  frame batching makes the last delta a frame old; a pause over 40 ms
  cuts the history, so only the motion after it counts; zero after a
  50 ms rest, when that motion covers under 8 px (a finger leaving the
  panel shifts a pixel or two, which is not a fling), or under
  `FLING_MIN_VELOCITY`), the fling fact for whoever animates
  on. The discrete recognizers: `createSwipe({ directions?, onSwipe(direction,
  velocity), onSwipeMove?, onSwipeEnd? })` (a pan classified at the lift:
  24 px of travel at 300 px/s within 30 degrees of an axis, direction by
  the velocity; `directions` sets the pan's axis, so a horizontal swipe
  inside a vertical ScrollView takes only horizontal drags), `createLongPress({
  ms?, onLongPress(at), onLongPressMove?, onLongPressEnd? })` (500 ms
  within 10 px; arms silently, steals at the timer - a press under it
  retracts, a pan that won first keeps the finger - then streams moves:
  drag-after-hold), `createDoubleTap({ onDoubleTap(at) })` (second down
  within 300 ms and 100 px of the first tap, at least 40 ms after it;
  fires on that down), `createTap({ onTap(at) })` (a primary-button down
  and an up over the node; returns `{ pressed, ref, handlers, cancel }`:
  attach `ref` for the bounds, read `pressed()` for feedback. A button's
  rule, not a slop rule: a drag off the node retracts `pressed` and back
  in restores it, and only a pan, transform or long-press stealing the
  pointer cancels it - so a row in a `createPan` scroller scrolls). `at`
  is a `PointerPoint`, the down's coordinates (the up's for `createTap`)
  in every frame, copied - the event object is rewritten as it bubbles.
  Spread the returned `.handlers` onto the receiving element. They
  arbitrate through the exported `arena` (ONE per app): a tap claims its
  pointer provisionally, movement evidence steals and resolves it, the loser's
  `cancel()` retracts its feedback. One relation beyond claims: a
  double-tap `arena.pend`s a decision on its first tap's pointer and
  `decide`s it later, and a press that resolved at the lift
  `arena.defer`s its firing on that (run when the decision is lost,
  dropped when won; false and fire now when nothing is pending) - so a
  single tap fires late only on a node that also has a double-tap.
  `createTap` is that press; components' `createPress` builds on it.
  A claim lasts at most to the pointer's next press: a recognizer whose
  node leaves the tree mid-press never sees the up, so core drops a claim
  still standing when a down arrives with no button held on that pointer
  and calls its owner's `cancel()`. A second mouse button during a press
  is a chord: its down and up route along the press's path, the claim
  stands, and the press lasts until the last button lifts (recognizers
  ignore non-primary ups). Still release on unmount, as the built-in
  recognizers do.
  Custom recognizers should join the arena
  rather than track pointers ad hoc, or they will double-handle against
  scrollers and pressables.
  The px figures above are the touch fallbacks in logical points, and a
  logical point is not a physical size: a custom recognizer reads the
  touch tuning in effect from `runtimePolicies.touch` (or `touch()`;
  `source` says platform, runtime or app; `setTouch` overrides it), never
  a constant of its own;
  `pastSlop(e, down)` is the tap slop test core's recognizers use (the
  fixed fallback for a mouse or pen).
  `env.pointsPerMm` is null wherever the OS does not know the display's
  size (iOS, X11, more than one display on Wayland, a display without
  a size), so handle null; there is no nominal fallback.

- The input map (input-map.ts) is how anything drives a control:
  ARCHITECTURE.md's rule is that a control (a camera, a character
  controller) consumes a device-free abstraction and never handles events
  or reads a device itself, and the map is the named, typed layer between
  devices and consumers - Godot's InputMap and Unity's action maps in
  reactive form. `createInputMap({ look: "vec2", move: "vec2", zoom:
  "axis", jump: "button" })` declares the app's actions once; devices bind
  to them by name (`input.bind("look", pointer.drag, gamepad(0).rightStick)`,
  `input.bind("move", keyboard.wasd, gamepad(0).leftStick)`); consumers
  read the action, never the device. Every axis/vec2 action carries TWO
  channels: the RATE (the sum of every bound source's current value,
  clamped - an axis to -1..1, a vec2 to unit length - reactive, sampled per
  frame by the consumer and integrated over dt at its own speed) and the
  DELTAS (immediate amounts a gesture produced, in device-free units: a
  drag in element heights, a wheel notch or a pinch in octaves, a twist in
  turns, with begin/end brackets around a finger's gesture and the focal
  point as a fraction of the element). Values use the screen convention
  throughout: x right, y down, a stick pushed up reads y = -1, and a
  consumer that means "forward" by a vec2 reads -y. A button source may
  bind to an axis action (1 while pressed); a vec2 source on an axis
  action throws.
  Devices are the nouns: `keyboard.key("Space")`, `keyboard.axis("KeyQ",
  "KeyE")`, `keyboard.vec2({ up, down, left, right })`, `keyboard.wasd`,
  `keyboard.arrows`, a spec with modifiers ahead of the key
  ("Shift+Tab", "Ctrl+KeyS": the most specific spec in a source wins a
  down, an up releases on the bare key) (key events reach them through
  `input.handlers`, spread on `<window>` for app-global keys or on the
  leaf that should hold focus for them - keys bubble to the window, so a
  TextInput's consumed keys never arrive); `gamepad(slot)`, `gamepad()`
  for every pad, or `gamepad.next()` for the next unclaimed pad to press
  any button (split screen seats players in pick-up order; its `slot`
  resolves reactively and frees when the creating scope is disposed),
  with `leftStick`, `rightStick`, `dpad`, `triggers` (right minus left),
  `shoulders`, `axis(name)`, `button(name)`, reactive over gamepads() so a
  stick wakes a control's frame loop (pad state is sampled once per frame,
  at least once per display refresh while a pad is connected; a press
  shorter than one sample is not lost where the pad's driver reports it:
  one snapshot shows it pressed, the next released);
  `createPointerFeed()` for the one device that is not global - a pointer
  event belongs to the element under it, so the feed is per element:
  spread `feed.handlers` on the
  leaf (`<Scene pointer>`, `<View3d pointer>`, `<SpriteLayer pointer>` and
  `<View2d pointer>` take a feed and spread it on their built-in leaf) and
  bind its gestures `drag` (one pointer), `pan` (two), `pinch`, `twist`,
  `wheel` and `mouseDelta` (raw motion while pointerLocked()). One
  merged recognizer serves them, so they arbitrate in the arena as one.
  Each gesture takes a chord in the key-spec grammar: `pointer.drag("Ctrl")`
  fires only when the event that opens the gesture carries Ctrl, and then
  instead of the bare `drag` (the most specific bound chord wins, as a
  key spec does), held for the whole gesture - so plain drag on `rotate`
  and `drag("Ctrl")` on `pan` is one binding each, the every-viewport
  default. A bracketed spec may end in its button (`drag("Right")`,
  `drag("Shift+Middle")`; bare means Left), a discriminator rather than
  a modifier: a right drag feeds only Right specs. Touch carries no
  modifiers or buttons: a chord is the desktop path, the bare binding
  stays for fingers. The discrete gestures are button sources that pulse
  (pressed for one task, so onPress fires once): `pointer.swipe("Left")`
  (the direction is the trailing word, as a drag's button is;
  `swipe("Ctrl+Right")`), `pointer.longPress`, `pointer.doubleTap`, each
  chordable; ids `pointer:swipe:Left`, `pointer:longPress:Ctrl`. They
  run on the feed's own events, no second arena claimant. A drag's `end`
  carries the release velocity in element heights per second when the
  finger lifted at speed (`GestureListener.end(velocity)`,
  `AxesHooks.onEnd(name, velocity)`, `input.end(action, velocity?)` by
  name), which is how the cameras fling. A
  detached d-* leaf has no layout box: give the feed `{ layout }` or it
  throws at the first press. `invert(source)` and `scale(source, k)` are
  the value processors: keys and sticks move the CAMERA where a drag moves
  the content, so a preset binds arrows or a stick to `pan`/`rotate`
  through invert() and the action keeps one meaning. `hold(source, ms)`,
  `tap(source, ms)`, `doubleTap(source, gapMs, tapMs)` and
  `chord(...sources)` are the interactions (Unity's Hold/Tap/MultiTap):
  button sources made from button sources, so a charged attack is
  `hold(pad.button("west"))` on one action next to the plain press on
  another; a tap reads pressed for one task, enough for onPress. `tap`
  and `doubleTap` time a press with the source's own `changedAt()` (the
  `timeStamp` of the event behind each edge; keyboard keys and pad
  buttons carry it), so a custom button source has to provide it to sit
  under one, and they throw on one that does not (a pointer pulse, a
  `hold`). A key lost to a blur is no tap.
  Consumers with the axes contract (`createAxes({ rotate: "vec2", zoom:
  "axis" }, { onNudge, onBegin, onEnd })`, what every camera control
  exposes as `.axes`) are connected by name with `input.drive(control.axes,
  names?)`: each axis takes the action of the same name, or the one
  `names` gives it (null skips one), both channels; the camera components
  take the map as their `input` prop and do exactly that. Injection by
  name is the wire for scripts, debug commands, peers and replays:
  `input.set("move", [0, -1])` holds a rate, `press`/`release` a button,
  `nudge`/`begin`/`end` feed the delta channel. `bindings()` lists what is
  bound, `unbind` removes one. Every source has a `label` (display) and
  an `id` (serializable, no device instance: `keyboard:key:Space`,
  `gamepad:button:south`, `pointer:drag:Ctrl+Right`,
  `invert(gamepad:leftStick)`, `hold(400,keyboard:key:Space)`) plus its
  `device`. A settings screen is `input.save()` (ids per action, JSON it)
  and `input.load(saved, { keyboard, gamepad, pointer })` (resolves
  through the devices given, all-or-nothing, throws on an unknown id),
  `input.rebind(action, devices, { signal?, replace?, part? })` (a
  promise of the next fitting input bound: a key down captured through
  the map's handlers, a pad button/trigger/stick, a pointer gesture's
  first movement; `replace` (default) swaps that device's bindings on
  the action; `part: "up"` etc. swaps one key of the bound keyboard
  composite on a vec2/axis action; `signal` is an AbortSignal), and
  `input.device()` (reactive: the device that last moved anything bound,
  the button-prompt switch - show `bindings(action)` where
  `source.device === input.device()`; glyph images are the app's, keyed
  by id). A
  preset (`orbitBindings`, `firstPersonBindings` in @solidrt/3d,
  `camera2dBindings` in @solidrt/2d) is a plain bindings list the app
  applies and edits - nothing binds unless the app says so (the one
  built-in default is the UI set inside components' createFocusNav, the
  platform's own layer). The map is an instance: two pads on two views is
  two maps. Contexts are a switch per action: `input.disable("move",
  "jump")` / `enable(...)` (a set is a list of names, so
  `disable(...Object.keys(gameActions))` when a menu opens); a disabled
  action reads neutral, drops its deltas and closes the gesture it had
  open, while its sources keep their state so a key still held when it
  comes back reads at once; `enabled(name)` is reactive. Create maps and
  feeds in an owned scope (a component body): onPress/onRelease run
  effects under it and the feed's recognizer registers its cleanup there. The vocabulary the
  controls share, one kind and unit per word: `pan` vec2 (view heights),
  `zoom` axis (octaves, positive in), `rotate` vec2 (orbit turns), `roll`
  axis (turns about the view axis), `focus` axis (a nudge at a focal: a
  double tap's point), `look` vec2 (turns), `move` vec2 ([right,
  forward], forward = -y), `rise` axis (up). The runtime-free
  half (`createInputMap`, `createAxes`, `keyboard`, the processors) is
  importable as `@solidrt/core/input` for headless checks;
  tests/input-map.test.ts runs it on the bare flux binary, and
  tests/input-gamepad.test.ts drives the gamepad device and the join
  order over a signal of pad snapshots (input-gamepad-device.ts is
  runtime-free; input-gamepad.ts hands it gamepads()). The pointer
  feed's discrete pulses (`doubleTap`, `longPress`) bound to an AXIS
  action nudge 1 with the gesture's focal (where the tap landed) and
  contribute NO rate (a one-task press is not a rate to integrate),
  which is how the orbit camera's `focus` learns its point and the 2d
  camera's double tap zooms one octave. The camera
  controls' shared math - the ease, the framing of a followed point
  (dead zone, hard limits, per-axis damping, lookahead) and the lanes
  (offset, shakes), the activity gate every control's `active()` runs
  on, and the shot blender (`createShotBlend`: several cameras, a
  priority, a timed blend, over the packages' `createShots`) - is
  `@solidrt/core/camera-control`, pure, pinned by
  tests/camera-control.test.ts; okf/design/camera-controls.md is the
  pipeline the 2d and 3d controls run over it.

- Reactivity is SolidJS 2.0 (`@solidjs/signals`), NOT Solid 1.x. `createSignal`
  is as you expect, but `createEffect` takes the 2.0 two-function shape: a
  TRACKED compute that reads signals and returns a value, then an UNTRACKED
  effect that receives it - `createEffect(() => count(), (c) => ...)`. The 1.x
  single-callback form `createEffect(() => { ...count()... })` does NOT track
  here.
  Reading a signal/prop/store at the top level of a component body (not
  inside JSX, a `createMemo`, or an effect's compute phase) reads it
  untracked: it silently freezes at the initial value.
  Writing a signal or store from inside an owned scope (a component body, a
  `createMemo`, an effect's compute phase, a `ref` callback) throws
  `REACTIVE_WRITE_IN_OWNED_SCOPE` in dev; a loader kicked off in the
  component body or a ref that reports progress through a signal is the
  classic reflex that hits this. `untrack` does NOT exempt a write (the
  guard is owner-based, and untrack only stops tracking). Move the write
  into an event handler, an effect's apply phase, or `onSettled`; opt in
  narrowly with `createSignal(v, { ownedWrite: true })` for a signal that
  genuinely is internal state.
  Signal writes flush on a microtask: a handler that sets a signal and
  immediately reads it back gets the OLD value. Read it in an effect, or
  call `flush()` (from @solidjs/signals) to force it through.

- A node lives while it is mounted, or while the reactive scope (memo,
  effect, root, boundary) that built it lives. Native nodes are not garbage
  collected; this is their lifetime. So a node can be removed and inserted
  again at any later time while that scope lives: a node kept in a variable
  and shown again after an `await`, an `<Errored>` reset, a `<Loading>`
  re-arm. When the scope disposes (a `<For>` row removed, a `<Show>` branch
  switched, a memo re-run, a retried suspend) its nodes are freed at the
  end of that tick, or when they are removed if they are still mounted.
  Solid 2.0 has no per-component scope: a node built in a component body
  belongs to the computation that rendered the component (the parent's
  insert, a control flow branch, the render root). A `children()`-resolved
  slot is built by the lazy memo `children()` makes: under a wrapper that
  remounts it keeps its nodes (and their state) only while something else
  reads the memo meanwhile; with the wrapper as its only reader the memo
  goes idle with it and builds the slot afresh on the way back. A node
  built outside any scope (an event handler, a timer, an effect's apply
  phase) is freed at the end of the tick it is removed in, and so is one
  built in a ref callback, `onSettled` or a `createTrackedEffect` body:
  those scopes cannot hold a node (dev reports
  `CLEANUP_IN_FORBIDDEN_SCOPE` once for it), so build nodes in the
  component body instead. To keep a node longer than the scope that would
  build it, build it in a root of its own and dispose the root when done:
  `let icon = createRoot(dispose => { disposeIcon = dispose; return <view /> })`.
  Inserting a node after it was freed throws `insertNode: <view> #N was
  freed: ...`. A text node is a value, not a node you keep: it is freed
  when it is removed. A removed node keeps no focus and is not in
  `getFocusables()` until it is mounted again. In `get_stats`,
  `app.parkedNodes` counts the nodes of detached subtrees a live scope
  holds (removed for later, or built and not yet inserted) and
  `app.looseNodes` those nothing holds: the leak sentinel's count, a leak
  if it grows. `orphanNodes` is the native tree's figure, not the leak
  figure: while the error window shows, the app window's whole subtree
  counts there.

- An element-valued prop (children, a content/icon slot) compiles to a getter
  that builds a fresh native subtree on EVERY read. Each extra read is
  rebuilt work, and memory held until the reading scope disposes (it is
  freed with its scope, see above, so it is not a permanent leak). Read such
  props exactly once, at the place they are mounted. To inspect
  children (a typeof probe, counting), resolve them first with the
  `children()` helper (re-exported from @solidrt/core) and probe the resolved
  memo - never `typeof props.children` on the raw prop.

- Keep the simulation out of the renderer: app or game state as plain
  TypeScript with no @solidrt imports, with the JSX reading it and the
  per-frame hook doing one state step plus a handful of property writes.
  That shape runs under bun with no window (tests, audits, replaying a whole
  session in seconds) and it is what keeps per-frame work cheap. For a game
  it is the tuning loop itself: minutes of play run headless in a fraction
  of a second, so a difficulty curve or a spawn table is tuned against
  scripted policies in seconds instead of by playing, and the design bugs
  that only show at scale surface there first.
- Animation is target-shaped first: declare `transition` on the element and
  write targets, and the runtime animates natively with no per-frame JS.
  Enter and exit are per-property entries on that same spec: `from` is the
  value the property animates in from at first attach, `exit` the value it
  animates to on removal. An exit reaches the whole unmounted subtree: every
  `exit` declared under the node that unmounts plays, and the node stays
  painted until the last of them settles, then frees - a panel's contents
  leave with `exit` beside their `from`, no closing signal, held mount or
  settle cue (no AnimatePresence equivalent needed). One rule in both
  trees: a node animating out is a ghost, painted and nothing else -
  hit-test invisible here, and in the spatial arena (a @solidrt/2d sprite,
  a @solidrt/3d node, whose `destroy` verbs carry the same `exit`)
  invisible to every pick, raycast, overlap and sweep - while an entering
  node is live from its first frame, whatever `from` it passes through.
  Either endpoint takes
  `{ value, curve?, duration?, bounce?, delay? }` to own its direction's
  motion (an ease-out enter, an ease-in exit). `stagger` (ms) goes on an
  ANCESTOR, never on the animating elements: it delays each descendant's
  enter/exit by `index * stagger`, and cascades nothing unless the
  descendants declare `from`/`exit`. An enter plays once per mount; to
  replay it, remount the subtree (`<Show when={epoch()} keyed>` around it,
  then bump `epoch`). See examples/stagger.tsx. The companion to the exit
  pop-out is `layout` on the same spec: an element declaring it slides
  from the box it was painted at to the box a layout gives it (a row
  removed above it, one inserted, a `<For>` reorder, a card growing to fit
  more content), position and size, instead of jumping; it retargets if
  the layout changes again mid-slide, and is painted, clipped, hit-tested
  and backdrop-filtered at the box it is drawn at. While its size is in
  flight its children are laid out against that box every frame (text
  re-wraps, rows re-flow, like a CSS width transition), and a child's own
  `layout` slide yields to the parent's motion. It is parent-relative, so
  declare it on every level that should glide; `layout: true` borrows the
  `all` motion, and `all` alone never slides. See
  examples/layout-slide.tsx.
  `timeScale` pauses or slows the native motion of a subtree: transitions
  with their delays, enters (`from`), exits, `stagger` slots and `layout`
  slides. 0 freezes, 1 is app time, other values are slow or fast motion;
  `null` (or no prop) declares nothing. The nearest declaring ancestor
  wins, never a product: in a frozen panel a child with `timeScale={1}`
  keeps running, and an element's own transitions follow its own
  declaration. A frozen subtree asks for no frames (`settle` resolves); the
  write that resumes it brings the frame. Writes while frozen behave as
  always: undeclared properties snap, declared ones retarget and wait, an
  element mounted frozen sits at its `from`, and a frozen element is at
  rest for pixel snapping. A removed subtree leaves at the rate of the tree
  it leaves from: it waits under a frozen ancestor, and removing the frozen
  element itself never strands it. A negative, NaN or infinite scale
  throws a TypeError. Not covered: your own `onFrame` logic, timers, video
  and audio - multiply your step by `timeRate(ref)`, the effective rate
  (null once the element is gone). The dev clock (`/clock?scale=`) scales
  app time underneath. Put the scale on the part that plays the sequence,
  not on a screen of controls: a switch or button under it freezes too.
  Pixel snapping and motion: boxes, text and movements are rounded to
  whole device pixels where they are drawn, so static UI is crisp. A
  RUNNING transition that moves an element (x, y, scale, rotate, origin,
  perspective, `layout`) turns the rounding off for its subtree until it
  settles, then the element lands on its pixel (once, by at most a
  device pixel: half for its own rounding, half more under a translate). A value written directly (per-frame, a drag) and a write
  held by a `delay` are not motion and stay rounded: a directly written
  translate or scroll moves by whole device pixels, so to move smoothly
  go through a transition. `pixelSnap={false}` (any element, inherited,
  a one-way off) turns the rounding off for a subtree in motion AND at
  rest: animated display type or drawn art then ends its motion exactly
  where the motion put it, with no step. The cost is softer text and
  two-row hairlines at rest, so not for body text or 1 px lines.
  Per-frame work is for genuinely procedural motion, and a game or a
  simulation is that in full: its natural shape is ONE `onFrame` doing one
  sim step and N property (or sprite) writes, which is not a smell but the
  budget the runtime is built for - agents/performance.md rule 4 has the
  rules, @solidrt/2d's notes the measured write costs at scale.
  `onFrame((tick, frame, rate) => {})` is the native hook (runtime-paced,
  returns a cleanup, auto-cleaned inside an owned scope; from an effect's
  apply, return it so the loop runs only while the condition holds); `rate` is the
  display's nominal refresh rate in Hz, which a fixed-timestep loop needs
  (see @solidrt/cli agents/debugging.md on stepping); `requestAnimationFrame`
  exists as a web-standard one-shot but is not the preferred driver.
  `onFrame(fn, { demand: false })` is the same hook without the standing
  frame request: it runs on every frame the runtime delivers and the app
  presents only when the body writes, for a loop that follows time but
  seldom changes the picture. `requestFrame()` asks for one more frame
  without registering anything, for work deferred to the next frame that
  no write of this one stands for (a bake budget spent with chunks still
  waiting); a write or a frame callback never needs it, they ask already.
  `onBeforeRender(fn)` is the frame's late
  update: it runs after every onFrame callback and the reactive flush,
  when the frame's state is final, for what must see everything the frame
  wrote and write once more (a camera follow, a fit to a measured box;
  Unity's LateUpdate) - native motion (a clip player, a node transition)
  steps before the frame's callbacks and starts what they declared after
  them, so a follow of an animated scene node reads the pose this frame
  draws (an element's `transition` steps later, right before layout: follow
  an animated element from onLayout or onScroll);
  its signal writes are flushed before the paint too, the way onLayout's
  are. `onBeforeRender(fn, {
  publish: true })` runs after those, and again after every round of the
  frame's onLayout, onResize and onScroll handlers: the pass where an
  extension hands the engine what the frame wrote into its mirrors (a scene its record buffers and lights, a sprite
  layer its style and count), so a write made anywhere in the frame's JS
  is in that frame's picture, never the next. `frameTime()` is the current frame's `tick`
  read from anywhere (not reactive, requests nothing): the app's own
  clock for code with no tick in hand, where `performance.now()` would
  ignore the dev clock, `sol render` and tests. A JS
  tween loop or an animation library pushing interpolated values through
  signals is the single most expensive mistake available here - read
  agents/performance.md before writing either.
  Window state: the functions onResize(fn) (the window's size; the prop of
  the same name is an element's), onLayout, onWindowFocus, onWindowBlur
  exist, but prefer the reactive reads (`env`/`capabilities` above, or the
  accessors
  `windowSize()`, `safeArea()`, `displayScale()`, `windowFocused()`,
  `keyboardHeight()`, `pointerLocked()`) for reading window state;
  onLayout's real job is the measure-then-draw pattern above. For mouse
  look, `lockPointer(true)` enters relative mouse mode (cursor hidden and
  confined, positions freeze) and pointer events keep reporting motion
  through `movementX`/`movementY`.

- `createPortal` cannot mount during the app's initial render (it throws
  "no mount target"): gate portal content behind a signal that starts false
  and open it after startup - overlay content is opened, not born open.
  `createScroll` containers need an explicit main-axis size (a height, or
  flex inside a sized parent); with neither they resolve to 0 and the
  content silently vanishes (`maxHeight` alone does not size it). The
  runtime warns when this happens. Its `offset()` is the destination of the
  skin's motion, `position()` (a snapshot) where the content is drawn now;
  `range()` and `viewportSize()` are reactive. When content ahead of the
  viewport changes size, `shiftBy({ y })` keeps what is on screen in place:
  the offset, the motion in flight and its destination move by the delta.
  `scrollTo({ y: Infinity })` is the end; a NaN throws. Offsets are 32-bit
  floats, as the runtime holds them: compare with a tolerance, or against
  `range()`, not against a number you computed.

- A list of hundreds of rows or more mounts only the rows near its viewport:
  `<VirtualList>` in @solidrt/components, or `createVirtualizer(scroll,
  options)` here under a scroller of your own. `options` has `count` and
  `key` (the data), `size` (known sizes) or `estimatedSize`, `overscan`,
  `pinned` (a row that stays mounted), `leading` and `trailing` (a header
  and a footer) and `initialState`. The skin has three duties: render
  `rows()` in order in a `<For>`, each with its `gap` as the margin ahead of
  it, and a spacer of `tail()` behind them (a row is the same object while
  it is mounted, and its `index` and `gap` are reactive); pass the
  viewport's `onScroll` to `scrolled`; pass each row's `onResize` to
  `resized(row.key, size)`. The rows on the screen then stay in place when
  one ahead of them is measured, resized, inserted or removed.
  `scrollToIndex(index, { align, behavior })` reaches a row that is not
  mounted; `visible()` and `mounted()` are reactive ranges with an exclusive
  `end`. src/virtualizer.ts documents each member.

- Device/GPU access via subpath imports: @solidrt/core/camera, /microphone,
  /audio, /video, /gpu. Image flow: `decodeImage(bytes)` ->
  `createTexture(data,w,h)` -> `<texture src={id} />`. Sampling (`filter`,
  `wrap`, `mipmap`) is declared at creation on every create* helper and
  follows the id everywhere; `setTextureSampling` changes all of it but
  `mipmap` later; agents/performance.md rule 2 says when to set which.
  Pixels are premultiplied alpha from decode onward (the GPU contract);
  `decodeImage(bytes, { alpha: "straight" })` keeps the file's color under
  transparent pixels for CPU work, and `encodeImage` converts back to
  straight for the file.

- Write every inline GLSL source with the `glsl` tag:
  ``createPaintShader(glsl`...`)``. This holds for whole shaders and for
  the pieces you splice into one (`prelude`, `surface`, a shared
  function). Import it from `@solidrt/core/gpu`, or from
  `@solidrt/core/shaders` in a module that must stay pure: that entry has
  no GPU or UI imports, so the module still runs in a flux test. Never
  leave a shader untagged, or define a tag of your own, to avoid the
  import. The tag returns the source unchanged; editors highlight by it,
  and a production build leaves the comments in an untagged string.

- Compressed textures, for anything that holds many or large textures (a
  3D model, a tile set): ship ONE KTX2 file per image and let each device
  turn it into the block format its GPU samples, a quarter of the memory
  of the decoded image. `encodeTexture(decodeImage(bytes), { codec, srgb,
  mipmap })` makes the file at bake time (slow, never at load);
  `transcodeTexture(ktx2)` -> `createTexture(t.data, t.width, t.height,
  { format: t.format, mipmap: t.mipmap })` loads it, picking the
  device's format by itself. Start a transcode per texture and await
  them together: the runtime runs four at a time. Such a texture is
  sample-only (no upload into it, no readback, no generated mips: the
  chain comes from the file). Block compression is lossy and damages
  sharp art and text, so it is not for UI images. The runtime-free half
  is `@solidrt/core/textures`, importable under bun by a bake script or
  an extension's pure modules: `isKtx2(bytes)` tells such a file from a
  PNG or JPEG, and `textureSettings(packageJson)` reads how an app
  wants its textures compressed, declared under `solidrt.textures` in
  its package.json, so every bake, whoever wrote it, honors the same
  settings. Three levels, the narrower one winning: `compress` for the
  app (on unless it says otherwise), `compress` / `codec` / `quality`
  per kind of texture, and `files`, a list of entries that each name
  files by glob pattern (`match`, a path from the project root) and set
  the same three for them, a later entry winning over an earlier one.
  The kinds say what the texels ARE, not what draws them:
  `color` (sRGB color the eye sees), `normal` (directions), `data`
  (other linear values that tolerate a small error: a mask, a
  roughness). An extension maps its own uses onto them. Values that
  must come back exact (a lookup table, a distance field) are none of
  the three and are not block compressed: an entry with
  `"compress": false` keeps them as their file. A bake asks per
  texture, and checks the patterns before it encodes anything, passing
  the runtime's matcher and scan in (the entry itself has no runtime):

  ```ts
  import { glob } from "flux:fs"
  import { matchesGlob } from "flux:path"
  import { textureSettings, textureSettingFor, unmatchedTextureFiles } from "@solidrt/core/textures"

  let settings = textureSettings(await file("package.json").json())
  let unmatched = await unmatchedTextureFiles(settings, (pattern) => glob(pattern, { cwd: "." }))
  if (unmatched.length > 0) throw new Error("No file matches " + unmatched.join(", "))
  let setting = textureSettingFor(settings, "color", { file: "assets/tiles/ground.png" }, matchesGlob)
  if (setting.compress) bytes = await encodeTexture(decodeImage(bytes), { codec: setting.codec, quality: setting.quality, srgb: true, mipmap: true })
  ```

  A texture embedded in another file (an image inside a .glb) is
  `{ file, name }`, and a pattern picks it as `<file>#<name>`;
  `unmatchedTextureNames` reports the names a file does not have.
- Clips and the mixer are core's, one shape for every package that
  animates spatial nodes: `Clip`, `ClipChannel`, `ClipMarker`,
  `ClipCurve`, the pure `sampleChannel` and `channelElements`, and the
  engine `createClipMixer` (play, stop, crossfade, layers, masks, sync
  groups, markers, curves) with its `ClipMixer` type and the `Clip*`
  types of its options (`ClipMixerOptions`, `ClipPlayOptions`,
  `ClipLayerOptions`, `ClipMaskSpec`, `ClipMarkerEvent`); @solidrt/2d and
  @solidrt/3d re-export the ones their API names under the same names
  (AUDIT "Complete exports"). An app does not call
  `createClipMixer`: it calls the face of its package, @solidrt/3d's
  `createMixer(model)` (which adds root motion and curve routes) or
  @solidrt/2d's `createMixer(skeleton)`, and reads their agents files
  (3d's agents/animation.md, 2d's agents/skeletons.md).

## Minimal app, core primitives only (verified to render)

```tsx
import { render } from "@solidrt/core"
import { createSignal } from "@solidjs/signals"

function App() {
  let [count, setCount] = createSignal(0)
  return (
    <window flexDirection="column" alignItems="center" justifyContent="center" gap={24}>
      <d-rect color="#0b0f17" />                  {/* window background */}
      <text color="#1f6feb" fontSize={48} fontWeight={800}>{count()}</text>
      <view onPointerDown={() => setCount((c) => c + 1)}
        padding={16} alignItems="center" justifyContent="center">
        <d-rect color="#1f6feb" radius={12} />    {/* button background, underlays the label */}
        <text color="#ffffff" fontSize={20}>increment</text>
      </view>
    </window>
  )
}

render(() => <App />)
```

Note the two `<d-rect>` underlays: a `<view>`/`<window>` does not paint, so a
background is a draw-primitive child placed behind the content.

To run and verify (incl. headless), see @solidrt/cli (its AGENTS.md).
