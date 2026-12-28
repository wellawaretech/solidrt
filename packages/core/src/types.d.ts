/// <reference types="@solidrt/flux-types" />

import type { Gradient } from "./color"
import type { CursorId, CursorName } from "./cursor"
import type { PaintShaderId, ProgramId, TextureBindings, TextureId } from "flux:gpu"
import type { TextInputHints } from "flux:rendertree"
import type { Element } from "solid-js"

export type { TextInputHints }

// The "sol:*" lattice runner modules are declared by @solidrt/flux-types
// (its lattice/ files), which every project names in its tsconfig `types`,
// so they reach a program whatever it imports first - also a bare type import
// of one core subpath such as @solidrt/core/gpu.

declare global {
  interface ImportMeta {
    /**
     * Build-mode constants, substituted textually by the sol bundler (Vite
     * vocabulary). `DEV` is true in dev bundles and false in production
     * bundles, where the substituted constant lets the minifier fold
     * dev-only code away entirely.
     */
    readonly env: { readonly DEV: boolean }
  }
}

// JSX value model. The element type is solid-js's (its control-flow components
// like <For> return it, so JSX.Element must match). @solidjs/signals ships no
// JSX namespace and solid-js defines no ElementChildrenAttribute, so we supply
// that here - its single key tells TS which prop receives JSX children.
export type { Element }
export interface ElementChildrenAttribute {
  children: {}
}

type Children = Element

// Doc-comment policy for this file: JSX props mostly mirror CSS/DOM, which any
// developer or agent already knows, so a comment restating standard semantics
// is noise. Add one only where a prop deviates from that standard, is bespoke
// to this engine, or has an interaction that isn't decidable from the type
// alone (e.g. shorthand-vs-longhand precedence, a subsetted value range).

interface FlexboxProps {
  gap?: LengthPercentage
  rowGap?: LengthPercentage
  columnGap?: LengthPercentage
  /** Shorthand; overridden by flexGrow/flexShrink/flexBasis when they're also set. */
  flex?: number | "none" | "auto" | (string & {})
  flexGrow?: number
  flexShrink?: number
  flexBasis?: Dimension

  flexDirection?: "row" | "column" | "row-reverse" | "column-reverse"
  flexWrap?: "nowrap" | "wrap" | "wrap-reverse"
  alignSelf?: "start" | "end" | "flex-start" | "flex-end" | "center" | "baseline" | "stretch"
  alignItems?: "start" | "end" | "flex-start" | "flex-end" | "center" | "baseline" | "stretch"
  alignContent?: "start" | "end" | "flex-start" | "flex-end" | "center" | "stretch" | "space-between" | "space-evenly" | "space-around"
  justifyContent?: "start" | "end" | "flex-start" | "flex-end" | "center" | "stretch" | "space-between" | "space-evenly" | "space-around"
}

/** CSS grid subset: line-based placement only, no named lines, no grid-template-areas, and auto tracks take a fixed size (no minmax/fr/keyword). */
interface GridProps {
  gridAutoFlow?: "row" | "column" | "row-dense" | "column-dense"
  gridAutoColumns?: number
  gridAutoRows?: number
  gridColumnStart?: number
  gridColumnEnd?: number
  gridRowStart?: number
  gridRowEnd?: number
  gridTemplateColumns?: string
  gridTemplateRows?: string
}

/**
 * A layout length: a bare number is pixels, `pct(n)` is a percentage of the
 * containing block, plus "auto" and the `"50%"` string form (kept for paste).
 */
type Dimension = number | Pct | "auto" | `${number}%`

/** Like {@link Dimension} without "auto" (e.g. gap, which has no auto value). */
type LengthPercentage = number | Pct | `${number}%`

/** A scroll offset in layout px: how far the content is moved up/left. */
export interface ScrollOffset {
  x: number
  y: number
}

/** Payload of `onResize`: the size of the element's layout box, in the units of `getLayoutBox`. */
export interface BoxResizeEvent {
  width: number
  height: number
}

/** What every laid-out element reports of its layout box. */
export interface ResizeProps {
  /**
   * A layout pass gave this element another layout box size; the first
   * layout counts. Not on a move, and not for a transform: the size is the
   * one layout solved, whatever scale the element is drawn at. A handler
   * put on an element that is laid out already hears the next change. While
   * the element is hidden (`display="none"`) nothing fires, and it fires on
   * the way back only when the size is another than the last one reported.
   *
   * Runs after the layout and before the paint, ahead of the `onLayout`
   * handlers: a write made here is in this frame, laid out again first
   * when it changes the layout (see `onLayout` for how often). Delivered to
   * this element only, no bubbling. Not to be confused with the window
   * function `onResize(fn)`.
   */
  onResize?: (event: BoxResizeEvent) => void
}

export interface LayoutProps extends FlexboxProps, GridProps {
  display?: "block" | "flex" | "grid" | "none"
  /**
   * No "fixed" or "sticky". An absolute element resolves against its parent,
   * whatever the parent's own position is.
   */
  position?: "relative" | "absolute"
  /**
   * CSS size containment: the element sizes as if it had no content. A
   * texture or text measures as zero on every axis layout does not hand it,
   * and a view's children add nothing to its box; they lay out inside
   * whatever box it gets. The one CSS `contain` value with a meaning here.
   * The element still needs a size from its own props or its parent (a
   * `flexGrow` in a sized column), or it comes out empty.
   *
   * What takes the place of the web's `minHeight={0}` escape from the flex
   * automatic minimum, declared on the element whose content would
   * otherwise pin its ancestors: a fill-mode `<Scene>` or `<SpriteLayer>`
   * leaf sets it, so the target that follows the leaf's box never feeds its
   * pixel size back into layout.
   */
  contain?: "size"

  top?: Dimension
  right?: Dimension
  bottom?: Dimension
  left?: Dimension

  width?: Dimension
  height?: Dimension
  minWidth?: Dimension
  minHeight?: Dimension
  maxWidth?: Dimension
  maxHeight?: Dimension
  aspectRatio?: number | (string & {})

  padding?: Dimension
  paddingTop?: Dimension
  paddingRight?: Dimension
  paddingBottom?: Dimension
  paddingLeft?: Dimension

  margin?: Dimension
  marginTop?: Dimension
  marginRight?: Dimension
  marginBottom?: Dimension
  marginLeft?: Dimension

  overflow?: "visible" | "clip" | "hidden" | "scroll"
  overflowX?: "visible" | "clip" | "hidden" | "scroll"
  overflowY?: "visible" | "clip" | "hidden" | "scroll"

  /**
   * As an inline atom (an element child of <text>): leave the flow and sit
   * against that side of the text, at the top of the line where the atom
   * occurs; the lines it overlaps wrap around its margin box. Same-side
   * floats overlapping vertically sit beside each other. The text's height
   * includes the float. Meaningless outside a <text>.
   */
  float?: "left" | "right"
  /**
   * As an inline atom: start a new line below the text's earlier floats on
   * that side (a floated atom goes below them instead of beside). An empty
   * `<view clear="both" />` is the section break after an image.
   */
  clear?: "left" | "right" | "both"
}

/**
 * A CSS color string: hex (`#rgb`, `#rrggbb`, `#rrggbbaa`), `rgb()`/`rgba()`,
 * `hsl()`/`hsla()`, `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`,
 * `color(srgb ...)`, or a named color. `color-mix()` and `currentColor` throw
 * `Invalid color`. To mix two colors, `mixColors(a, b, t)` (oklab, returns
 * hex); for a color at a given opacity, `withAlpha(color, a)` (returns
 * `#rrggbbaa`); `parseColor` gives the packed u32 the prop also accepts.
 */
export type Color = string

export type BlendMode = "clear" | "source" | "destination" | "source-over" | "destination-over" | "source-in" | "destination-in" | "source-out" | "destination-out" | "source-atop" | "destination-atop" | "xor" | "plus" | "modulate" | "screen" | "overlay" | "darken" | "lighten" | "color-dodge" | "color-burn" | "hard-light" | "soft-light" | "difference" | "exclusion" | "multiply" | "hue" | "saturation" | "color" | "luminosity"
export type DrawStyle = "fill" | "stroke" | "stroke-and-fill"
export type StrokeCap = "butt" | "round" | "square"
export type StrokeJoin = "miter" | "round" | "bevel"

/** What every shape paints with. */
export interface PaintProps {
  // A solid color, or a gradient from createLinearGradient/createRadialGradient.
  color?: Color | Gradient
  /** How the shape blends with what is beneath it; default "source-over". */
  blendMode?: BlendMode
}

/** The stroke of a shape. On a `rect` and an `oval` the cap is the ends of
 * the dashes; neither has a joint to choose (see StrokeJoinProps). */
export interface StrokeProps {
  /** Default "fill"; "stroke" on line, whose segment has no interior (see LineProps). */
  drawStyle?: DrawStyle
  strokeCap?: StrokeCap
  /**
   * Stroke thickness in logical px; default 1 (SVG's). 0 draws no stroke at
   * all, like CSS `border-width: 0` - never a hairline - so a stroke-only
   * shape (or a line) at 0 draws nothing. A `rect` that takes its geometry
   * from its box (no `x`/`y`/`w`/`h`) paints its stroke at a whole number
   * of device pixels, rounded down, at least one: 1 at a 1.5x display is 1
   * device pixel.
   */
  strokeWidth?: number
}

/** The corners of a stroke that has some: a `line` with `points`, a `path`. */
export interface StrokeJoinProps {
  strokeJoin?: StrokeJoin
  /** How far a miter corner may reach, in stroke widths; past it the corner is a bevel. */
  strokeMiter?: number
}

/**
 * A drop shadow behind a shape (CSS box-shadow field semantics, one shadow):
 * the shape's outer geometry, offset by x/y, grown by `spread`, softened by
 * `blur` (a CSS-style radius in logical px), painted in `color` under the
 * shape. It casts from the shape's outer box whatever the draw style (strokes
 * paint inside, so the box is the outer edge) - except on `path`, where the
 * shadow mirrors the element's own fill/stroke silhouette and `spread` is
 * rejected (an arbitrary path cannot be inflated exactly). `color` is
 * required; there is no currentColor to inherit. Animates as one value
 * under `transition={{ shadow }}`: offset, blur, spread and color move
 * together (the color in oklab), an unset shadow counts as none (zero,
 * transparent), so a shadow fades in from nothing and a `null` write
 * fades it out.
 */
export interface ShadowProps {
  x?: number
  y?: number
  blur?: number
  spread?: number
  color: Color
}

/**
 * The filter amounts of a view's `backdropFilter` (the CSS filter
 * functions, object form): the pixels beneath the view are blurred, then
 * run through the set color operations - fused into one color matrix,
 * applied in the fixed order grayscale, sepia, saturate, hueRotate,
 * brightness, contrast, invert. `blur` is a CSS-style radius in logical
 * px; `hueRotate` is radians (this API's angle convention); the rest are
 * the CSS amounts (1 = unchanged for saturate/brightness/contrast, 0 =
 * unchanged for the others; grayscale, sepia and invert saturate at 1).
 * There is no `opacity` key. Hit testing is unaffected.
 */
export interface FilterProps {
  blur?: number
  grayscale?: number
  sepia?: number
  saturate?: number
  hueRotate?: number
  brightness?: number
  contrast?: number
  invert?: number
}

/** A percentage value, from `pct(50)`. A layout length resolves it against the
 * containing block, an origin against the element's box. */
export type Pct = { readonly __unit: "pct"; v: number }

// One axis of the transform origin (the point rotate/scale/3D pivot around),
// split per axis to match the engine's x/y prop convention. A bare number is
// pixels; `pct(50)` is a fraction of the box, so a percentage origin tracks the
// layout size with no reactive wiring. Unset defaults to the axis center on a
// laid-out view; on a d-view (no box of its own) it defaults to the view's
// local (0,0) - the origin its children's coordinates are authored against, so
// the pivot never depends on the inherited box. To pivot a d-view around its
// content's center, set the origin explicitly in pixels; pct()/keywords on a
// d-view resolve against the inherited box, which is rarely what you want.
type OriginX = number | Pct | "left" | "center" | "right"
type OriginY = number | Pct | "top" | "center" | "bottom"

export interface TransformProps {
  // Rotation about the origin, in radians, clockwise on screen (y points
  // down). CSS `rotate: 10deg` is `rotate={10 * Math.PI / 180}`.
  rotate?: number
  // Uniform scale about the origin. Multiplies `scaleX` and `scaleY`: the
  // effective factors are `scale * scaleX` and `scale * scaleY`, so a
  // `scaleX={-1}` mirror survives a `scale` press or transition. Default 1.
  scale?: number
  // Per-axis scale about the origin; multiplies `scale` on that axis (CSS
  // `scale: a b`). A flip is `scaleX={-1}`. Default 1.
  scaleX?: number
  scaleY?: number
  // 3D rotation about the horizontal axis, in radians (a top/bottom tilt). Like
  // rotateY, reads as 3D only with `perspective` set.
  rotateX?: number
  // 3D rotation about the vertical axis, in radians, for a card-flip. Reads as a
  // real flip only with `perspective` set; on its own it is an orthographic
  // squash (like scaleX).
  rotateY?: number
  // Perspective viewing distance in pixels: the `perspective()` function of
  // this element's own transform, applied around its origin. Set it on the
  // element that rotates. It is not CSS's `perspective` property: on a parent
  // it gives the children no depth and no shared vanishing point. Larger
  // values give a shallower effect. Every element's transform is flat (CSS
  // `transform-style: flat`): a child turned in 3D is drawn, and takes the
  // pointer, on its parent's plane, which the parent's own transform then
  // carries. Paint and the pointer agree except in two places: a point behind
  // the eye of perspectives at two levels, and the thin strip just in front of
  // the eye, can be painted but take no pointer.
  perspective?: number
  // Subtree translation in pixels, composited post-layout (no re-record, no
  // layout). Unlike the draw primitives' detached-only x/y, these exist on
  // layout views too - the drag/thumb idiom animates them freely. CSS
  // `translate: a b` is `x={a} y={b}`.
  x?: number
  y?: number
  originX?: OriginX
  originY?: OriginY
  // The frame the other transform props work in: an affine 2D matrix as the
  // SVG/CSS `matrix(a, b, c, d, e, f)` sextet, `x' = a*x + c*y + e`,
  // `y' = b*x + d*y + f`. Composed OUTERMOST and not origin-relative: it means
  // what it says in the box's own coordinates (top-left at 0,0), like SVG's
  // `transform` on a `<g>`, and `rotate`, `scale`, `x`/`y` and the origin
  // all apply inside it. A parseSvg group's matrix or a pinch composed in box
  // coordinates goes here as is; a `rotate` inside an anisotropic or skewed
  // frame deforms with the frame (wrap a `<d-view transform={m}>` around a
  // `<d-view rotate={r}>` for a rigid spin in the parent's space). Exactly
  // six finite numbers; null clears it to identity; anything else throws.
  // Not animatable (not a `TransitionPropName`): it is a base, animate the
  // scalar props inside it.
  transform?: [number, number, number, number, number, number]
  // Group opacity in 0..1: children are composited together, then faded as a
  // whole (CSS `opacity`). Does not affect hit testing. Costs a compositing
  // layer (save_layer around the subtree) while below 1, except on a
  // repaintBoundary view, where it is hoisted to composite time for free. To
  // fade a single primitive, put the alpha in its `color` (rgba) instead -
  // paint alpha costs nothing.
  opacity?: number
  scrollX?: number
  scrollY?: number
}

// Window-relative pointer coordinates are reported as clientX/clientY (matching
// the DOM MouseEvent). pointerType distinguishes mouse from touch; button is the
// pressed button on down/up (0 = primary) and absent on a cancel; the modifier
// flags mirror the DOM.
export interface PointerEvent {
  /**
   * When the event happened, in milliseconds. Every input event carries one,
   * on one clock, so two stamps subtract to the time between two events: a
   * tap's length, the gap of a double tap, the age of the last move at a
   * lift. It is the input's own time, not its delivery's: a move carries the
   * time the pointer was at the position it reports, however late the
   * frame that delivers it, and a down, an up, a wheel or a key the time
   * the platform recorded for it. A `predicted` move runs ahead of its
   * pointer, so the real move after it can carry an earlier time. Use it
   * where you would reach for `performance.now()` in a handler: that one
   * measures when the handler ran, not when the input happened, and it does
   * not follow the dev clock, `sol render` or a test. The origin is
   * arbitrary (compare stamps with each other, not with `performance.now()`,
   * a timer or the `onFrame` tick).
   */
  timeStamp: number
  /**
   * True for a move whose position the pointer was never reported at. Touch
   * is delivered in batches, and a batch can miss the frame it belongs to;
   * the runtime then bridges the gap with one predicted step, so a drag
   * does not stall and jump. Draw with it, as with any move. Do not measure
   * with it: leave it out of a velocity or a path. If the finger had in
   * fact stopped, the next move reports where it really is, with the time
   * it got there, which is earlier than the predicted move's. False on
   * every other event.
   */
  predicted: boolean
  /**
   * The positions this move stands for, oldest first, each as an event of
   * its own with its `timeStamp`: where the pointer was reported since the
   * previous move, and this move's own position last. A move is delivered
   * once per frame, so one that waited for a slow frame has several. Draw a
   * stroke or measure a path with them; for a drag, the move alone is
   * enough. The list covers the last 100 ms before the move: what lies
   * further back in a longer pause is not in it. The coordinates are in the
   * frames of the node whose handler is running, as they were when the move
   * was delivered. Empty for a `predicted` move, which stands for no real
   * position, and on every event that is not a move.
   */
  getCoalescedEvents: () => PointerEvent[]
  clientX: number
  clientY: number
  /**
   * Pointer position in the coordinate frame of the node whose handler is
   * running (its transform chain undone), so it differs per node as the event
   * bubbles. Exact even when the pointer is not over the node: a drag routed
   * along the frozen down-path keeps reporting true local coordinates after
   * leaving it. Null, both together, when no point of the node is under the
   * pointer: the pointer is behind the eye of a `perspective` on the node or
   * an ancestor, or a transform on that chain collapsed (a scale of 0). That
   * happens only to a node the pointer was on before: on an event of a press
   * in flight (a move, the up, a cancel, a second button) and on a leave.
   */
  localX: number | null
  localY: number | null
  /**
   * Pointer position in the frame the running node's own x/y coordinates live
   * in: its parent on the hit path (the window for the root). The drag idiom
   * is `x = parentX - grab offset`, with the grab offset taken from
   * localX/localY at pointer down. The path parent skips
   * pointerEvents="none" ancestors, so it is the layout parent in ordinary
   * trees. Null, both together, when the parent's localX/localY are.
   */
  parentX: number | null
  parentY: number | null
  /**
   * Pointer movement since the previous move event, in logical pixels. Mouse
   * reports hardware deltas (summed, never lost, and the only motion signal
   * while the pointer is locked); touch reports position diffs. 0 on
   * non-move events.
   */
  movementX: number
  movementY: number
  /** Node id whose handler is currently running (bubbling changes it per call). */
  currentTarget: number
  /** Deepest node id of the event's path (the hit leaf). */
  target: number
  pointerId: number
  pointerType: "mouse" | "touch" | "pen" | (string & {})
  button?: number
  shiftKey: boolean
  ctrlKey: boolean
  altKey: boolean
  metaKey: boolean
  // Stops the event from reaching ancestor handlers. Events dispatch leaf->root
  // (bubbling), so calling this in a child prevents the enclosing node from
  // seeing it (e.g. a slider claiming a drag so an ancestor scroller ignores it).
  stopPropagation: () => void
  /**
   * On a pointer down, keeps the press from what the runtime does with focus
   * after the handlers: it does not blur a focused node outside the press,
   * and does not start the text session (the on-screen keyboard) of a
   * focused node under it. For a control that acts on a text field while
   * the user edits it: a formatting button, a button that reveals a
   * password. The handlers around this one still run. No effect on any
   * other pointer event.
   */
  preventDefault: () => void
}

export interface WheelEvent extends PointerEvent {
  deltaX: number
  deltaY: number
  // A wheel goes to what is under the pointer now, so it always has a
  // point in every frame.
  localX: number
  localY: number
  parentX: number
  parentY: number
}

// Key events use the W3C UI Events vocabulary: `key` is the logical,
// layout-dependent value ("a", "!", "Enter", "ArrowLeft"); `code` is the
// physical, layout-independent key position ("KeyA", "Digit1", "NumpadEnter").
// Printable characters for text entry arrive via onTextInput, not here.
// Routing: keydown/keyup dispatch along the focused node's ancestor chain,
// leaf->root, always ending at the window root; with nothing focused they go
// to the window root alone. <window onKeyDown> is therefore the app-global
// shortcut point. An Escape keydown nobody consumed then runs the back
// handler stack (onBack) without its platform default, so a control that
// takes Escape itself calls stopPropagation.
export interface KeyEvent {
  /** When the key event happened, in milliseconds, on the clock of
   * `PointerEvent.timeStamp`. */
  timeStamp: number
  key: string
  code: string
  repeat: boolean
  shiftKey: boolean
  ctrlKey: boolean
  altKey: boolean
  metaKey: boolean
  /** Node id whose handler is currently running (bubbling changes it per call). */
  currentTarget: number
  /** Node id the dispatch started at: the focused node, or the window root when nothing is focused. */
  target: number
  /**
   * Stops the event from reaching ancestor handlers. A component that consumed
   * the key calls this so enclosing handlers (and app-global shortcuts on the
   * window) do not also act on it.
   */
  stopPropagation: () => void
}

export interface TextEvent {
  text: string
}

export interface NodeProps {
  /**
   * A stable name for the node, for whoever has to find it again with
   * nothing visible to find it by: a test (`find({ label })` from
   * `@solidrt/test`) or a dev tool (the tree record carries it and the
   * tree query matches it). Never affects layout, paint or input. Prefer
   * finding a node by its text where it has one: such a test breaks when
   * what the user sees breaks.
   */
  label?: string
  /**
   * `false` turns pixel snapping off for this element and everything under
   * it. By default a box, a text and a movement are rounded to whole device
   * pixels where they are drawn, so edges and text are crisp; a running
   * transition that moves an element (a translate, a scale, a rotation, a
   * layout slide) turns the rounding off by itself for as long as it runs,
   * and the element moves onto its pixel, by at most one device pixel,
   * when the transition ends. Under `pixelSnap={false}` nothing is rounded,
   * in motion or at rest, so content ends its motion exactly where the
   * motion put it, with no step. A width is not a position: a rect's stroke
   * width is still floored to whole device pixels (see `strokeWidth`). The cost is at rest: text on a fraction
   * of a pixel is drawn softer, and a 1 px line can spread over two rows.
   * Use it for animated display type and drawn art, not for body text or
   * hairlines. It is a one-way off: `pixelSnap={true}` further down does
   * not turn the rounding back on.
   */
  pixelSnap?: boolean
}

export interface InputProps extends NodeProps {
  onPointerDown?: (event: PointerEvent) => void
  onPointerUp?: (event: PointerEvent) => void
  /**
   * The system took the pointer away: a system gesture (the back swipe,
   * the notification shade), palm rejection, the window losing the touch.
   * The last event for that pointer, and no up follows it, so a press
   * ends without firing and a drag ends without a fling. Routed along the
   * pressed path like an up, with the pointer's last known position and
   * no `button`.
   */
  onPointerCancel?: (event: PointerEvent) => void
  onPointerMove?: (event: PointerEvent) => void
  onPointerEnter?: (event: PointerEvent) => void
  onPointerLeave?: (event: PointerEvent) => void
  onWheel?: (event: WheelEvent) => void
  onFocus?: () => void
  onBlur?: () => void
  onKeyDown?: (event: KeyEvent) => void
  onKeyUp?: (event: KeyEvent) => void
  onTextInput?: (event: TextEvent) => void
  /**
   * IME behavior for this node's text-entry sessions (keyboard type,
   * capitalization, autocorrect); read when a session starts. Without it the
   * OS defaults apply - notably sentence auto-capitalization, which
   * identifier fields and terminals want off:
   * `textInputHints={{ capitalize: "none", autocorrect: false }}`.
   */
  textInputHints?: TextInputHints
  /**
   * Declares the element a candidate for focus navigation, enumerable via
   * getFocusables(). Candidacy only - it changes no behavior by itself; focus
   * still moves through setFocus.
   */
  focusable?: boolean
  /**
   * Hit testing, with CSS pointer-events inheritance: unset inherits the
   * nearest ancestor's value (root: "auto"). "none" makes the element and
   * its subtree transparent and drops it from the bubble path; a descendant
   * that sets "auto" or "all" opts back in. "auto" hits the element's box
   * with children deepest-first. "all" (not CSS's) hits the box as one
   * target and never descends: the whole element is the target whatever its
   * children's shapes, nothing outside the box is captured.
   */
  pointerEvents?: "auto" | "none" | "all"
  /**
   * The mouse cursor while this element is hovered: a platform shape by its
   * CSS name, `"none"` to hide it, or a createCursor handle for an image.
   * The innermost hovered element that sets one wins; none on the path
   * means the default arrow. Mouse and pen; touch shows no cursor.
   */
  cursor?: CursorName | CursorId
}

/**
 * Detached-only geometry, in paint-space pixels. Never affects layout: these
 * props exist only on the d-* forms, where there is no layout box and the
 * element owns its geometry. The layout forms of the draw primitives derive
 * their geometry from the layout box instead (size it with width/height).
 */
export interface PositionProps {
  /** Horizontal offset of the drawn geometry; defaults to 0. */
  x?: number
  /** Vertical offset of the drawn geometry; defaults to 0. */
  y?: number
}

/**
 * Detached-only, like x/y: which point of the element's box sits on x/y,
 * as a fraction of the box from its left and top edge. 0 (the default) is
 * the top-left corner, 0.5 the middle, 1 the far edge; any finite number
 * is valid (a point outside the box). The anchor places the box and
 * nothing else: `fit` maps a texture's pixels into the placed box, and
 * `originX`/`originY` of an enclosing `d-view` are untouched, so a part at
 * x = 0, y = 0 under a `d-view` turns about its anchor. null resets. Not a
 * transition property. On d-rect, d-oval, d-texture and d-shader.
 */
export interface AnchorProps {
  anchorX?: number | null
  anchorY?: number | null
}

/** See {@link PositionProps}: detached-only, never affects layout. */
export interface GeometryProps extends PositionProps, AnchorProps {
  /** Drawn width; defaults to the inherited box width. */
  w?: number
  /** Drawn height; defaults to the inherited box height. */
  h?: number
}

/** See {@link PositionProps}: detached-only, never affects layout. */
export interface OvalGeometryProps extends PositionProps, AnchorProps {
  /** Bounding box width of the ellipse (not a radius); defaults to the inherited box. */
  w?: number
  /** Bounding box height of the ellipse (not a radius); defaults to the inherited box. */
  h?: number
}

/**
 * See {@link PositionProps}: detached-only, never affects layout. A d-text
 * is boxed or anchored. Boxed (no `anchorX`): it wraps at `w`, or at the box
 * inherited from the nearest laid-out ancestor, and `textAlign` aligns
 * lines inside that width - so a right-aligned label needs a `w`. Anchored:
 * `x` is a point on the line (SVG's text-anchor), which is what a label on a
 * chart, an axis or a diagram wants. Either way the reported bounds
 * (getBoundingBox, the tree) are the laid-out paragraph - widest line by
 * line stack - unless `w`/`h` override a side.
 */
export interface TextGeometryProps extends PositionProps {
  /**
   * Where `x` sits on each line: its start, middle or end. With `w` unset
   * the text shapes at its natural width (no wrap; `\n` still breaks), and
   * `textAlign` defaults to the anchor's side. With `w` set, the `w`-wide
   * box is what gets anchored at `x`.
   */
  anchorX?: "start" | "middle" | "end"
  // Shaping (wrap) width; unset, boxed text wraps at the inherited box and
  // anchored text does not wrap.
  w?: number
  // Reported-bounds height override only; paragraph height always falls out
  // of the text.
  h?: number
}

/**
 * See {@link PositionProps}: detached-only, never affects layout. The
 * endpoints (or `points`) are the line's own geometry; `x`/`y` offset all of
 * it, the way a `d-path`'s offset its `d`, so one write moves a polyline. A
 * line's reported bounds (getBoundingBox, the tree, a detached capture) are
 * its painted box: the geometry's extent plus the stroke's reach, not the
 * inherited box.
 */
export interface LineGeometryProps extends PositionProps {
  /** Endpoints default to spanning the box: (0,0) to (box width, box height). */
  x1?: number
  y1?: number
  x2?: number
  y2?: number
}

// Native transitions (okf/done/native-transitions.md): declared once on
// the element, applied by the runtime to every later write of the covered
// properties. JS hands over targets; Rust interpolates every frame, so a
// running animation costs no JS per frame.

/** A cubic-bezier timing curve: a CSS name or [x1, y1, x2, y2] control values. */
export type TransitionCurve = "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | [number, number, number, number]

/**
 * The object form of `from`/`exit`: the endpoint value plus that
 * direction's own motion, so an ease-out enter pairs with an ease-in exit
 * instead of playing the entry's curve backwards. Every field but `value`
 * is optional and falls back to the entry's (`delay` included, so a
 * staggered list needs no change), except that naming a `curve` or a
 * `bounce` decides the kind outright: `{ value: 0, curve: "ease-in" }` on a
 * spring entry is a tween of the entry's duration.
 */
export interface TransitionEndpoint {
  value: number | string | ShadowProps | null
  duration?: number
  curve?: TransitionCurve
  bounce?: number
  delay?: number
}

/**
 * A perceptual spring - the default kind: a bare `{ duration }` is a
 * critically damped spring. `duration` (ms) is the perceptual settling
 * time, `bounce` in (-1, 1] the springiness - 0 (the default) settles
 * without overshoot, positive values overshoot, negative values settle
 * sluggishly. A new target while the spring runs keeps position and
 * velocity, so the motion stays continuous - use springs for anything
 * retargeted while moving. A write of the target it already moves to changes
 * nothing.
 */
export interface TransitionSpring {
  duration: number
  bounce?: number
  /** Hold each write for this long (ms) before it applies; a write of another value during the hold replaces it and restarts the delay. */
  delay?: number
  /**
   * Mount-time enter animation: at the element's first attach the property
   * snaps to this value and animates to the value it mounted with. The first
   * frame that paints the element shows it at this value, wherever in the
   * frame it was mounted (an `onLayout` or `onResize` handler included).
   * Numbers
   * for the scalar properties; the color property takes a CSS color string
   * or packed number; the shadow property a {@link ShadowProps} object or
   * `null` for none; or a {@link TransitionEndpoint} giving the enter its
   * own curve, duration, bounce or delay. Per-property entries only (not
   * under `all`); a later move or reorder re-runs nothing.
   */
  from?: number | string | ShadowProps | null | TransitionEndpoint
  /**
   * Removal exit animation: when an element unmounts, every `exit`
   * declared on it or under it animates its property to this value
   * (honoring `delay`), and the unmounted element stays visible, subtree
   * and all, until the last of them settles, then frees. An element that
   * was never painted has nothing to animate away and frees at once. Same
   * value forms as `from`, per-property only. A move never plays it, the exiting
   * subtree is hit-test invisible, and no onTransitionEnd fires (the
   * components are already disposed). An exiting element leaves the layout
   * flow at once: its siblings reflow as if it were gone, and it is painted
   * at its last box, which follows its parent's moves but not the parent's
   * own reflow. The {@link TransitionEndpoint} form gives the exit its own
   * motion: an ease-out enter reads wrong played backwards, so pair it with
   * `exit: { value, curve: "ease-in" }`.
   */
  exit?: number | string | ShadowProps | null | TransitionEndpoint
}

/**
 * A duration/curve tween, opted into by naming the curve (a tween is
 * always a specific curve; without one the spec reads as a spring).
 * Duration in ms. A new target while the tween runs restarts it from the
 * current value with the full duration (CSS semantics) - designer-timed,
 * one-shot motion. A write of the target it already moves to changes
 * nothing: the tween runs on.
 */
export interface TransitionTween {
  duration: number
  curve: TransitionCurve
  /** Hold each write for this long (ms) before it applies; a write of another value during the hold replaces it and restarts the delay. */
  delay?: number
  /**
   * Mount-time enter animation: at the element's first attach the property
   * snaps to this value and animates to the value it mounted with. The first
   * frame that paints the element shows it at this value, wherever in the
   * frame it was mounted (an `onLayout` or `onResize` handler included).
   * Numbers
   * for the scalar properties; the color property takes a CSS color string
   * or packed number; the shadow property a {@link ShadowProps} object or
   * `null` for none; or a {@link TransitionEndpoint} giving the enter its
   * own curve, duration, bounce or delay. Per-property entries only (not
   * under `all`); a later move or reorder re-runs nothing.
   */
  from?: number | string | ShadowProps | null | TransitionEndpoint
  /**
   * Removal exit animation: when an element unmounts, every `exit`
   * declared on it or under it animates its property to this value
   * (honoring `delay`), and the unmounted element stays visible, subtree
   * and all, until the last of them settles, then frees. An element that
   * was never painted has nothing to animate away and frees at once. Same
   * value forms as `from`, per-property only. A move never plays it, the exiting
   * subtree is hit-test invisible, and no onTransitionEnd fires (the
   * components are already disposed). An exiting element leaves the layout
   * flow at once: its siblings reflow as if it were gone, and it is painted
   * at its last box, which follows its parent's moves but not the parent's
   * own reflow. The {@link TransitionEndpoint} form gives the exit its own
   * motion: an ease-out enter reads wrong played backwards, so pair it with
   * `exit: { value, curve: "ease-in" }`.
   */
  exit?: number | string | ShadowProps | null | TransitionEndpoint
}

/**
 * The shorthand string: `"<duration>ms [curve] [<delay>ms]"` - `"300ms"` is
 * a bounce-0 spring, `"300ms ease-out"` a tween, `"300ms ease-out 100ms"`
 * delayed (first time value the duration, second the delay; ms only).
 * Bounce, bezier control values and `from` need the object form.
 */
export type TransitionShorthand = string

export type Transition = TransitionSpring | TransitionTween | TransitionShorthand

/**
 * The property names a transition can cover: the numeric scalars, `color`
 * (solid colors, in oklab) and `shadow` (the whole {@link ShadowProps}
 * value).
 */
export type TransitionPropName =
  | "x"
  | "y"
  | "w"
  | "h"
  | "x1"
  | "y1"
  | "x2"
  | "y2"
  | "scrollX"
  | "scrollY"
  | "opacity"
  | "originX"
  | "originY"
  | "perspective"
  | "clipRadius"
  | "srcX"
  | "srcY"
  | "srcW"
  | "srcH"
  | "onLength"
  | "offLength"
  | "dashOffset"
  | "rotate"
  | "rotateX"
  | "rotateY"
  | "scale"
  | "scaleX"
  | "scaleY"
  | "strokeWidth"
  | "radius"
  | "color"
  | "shadow"

/**
 * Payload of onTransitionEnd: which animated property finished. `"layout"`
 * is the layout slide settling on its box.
 */
export interface TransitionEndEvent {
  property: TransitionPropName | "layout"
}

export interface TransitionProps {
  /**
   * A runtime-side transition of one of this element's properties reached
   * its target (natural settles only; a cancelled or retargeted animation
   * does not fire until it finally settles). Delivered to this element
   * only, no bubbling.
   */
  onTransitionEnd?: (event: TransitionEndEvent) => void
  /**
   * Animate later writes of the listed properties instead of snapping:
   * `transition={{ x: { duration: 400, bounce: 0.2 }, opacity: "200ms ease-out" }}`.
   * `all` covers every animatable property the element has, and a bare
   * string is shorthand for it: `transition="300ms ease-out"`. Only
   * properties the element carries animate (a d-rect has x, a view's x is
   * its transform); the initial values (every write before the element's
   * first paint) never animate unless the entry sets `from` (an enter
   * animation), and a write the property cannot animate (null on a scalar,
   * a gradient color) cancels the running animation and snaps; `shadow`
   * alone animates to and from `null`, its none. `null` clears the
   * declaration; already-running animations finish. A spec built in a
   * conditional widens `curve` to `string` for TypeScript; write
   * `satisfies Transition` on the branch.
   */
  transition?:
    | ({
        all?: Omit<TransitionSpring, "from" | "exit"> | Omit<TransitionTween, "from" | "exit"> | TransitionShorthand
        /**
         * Group stagger (ms): every descendant enter (`from`) or exit that
         * begins in the same frame under this element gets `index * stagger`
         * of extra delay, in occurrence order (enters and exits cascade
         * separately). Nearest declaring ancestor wins; it orchestrates
         * descendants only - ordinary writes and this element's own
         * lifecycle are unaffected. Adds on top of a per-entry `delay`.
         */
        stagger?: number
        /**
         * Layout slide: when a layout moves or resizes this element (a row
         * removed above it, one inserted, a `<For>` reorder, a card growing
         * to fit more content, a window resize), it slides from the box it
         * was painted at to its new box on this motion instead of jumping,
         * position and size, and is painted, clipped, hit-tested and
         * backdrop-filtered at the box it is drawn at. While its size is in
         * flight its children are laid out against that box every frame
         * (text re-wraps, rows re-flow), as under a CSS width transition; a
         * child's own `layout` slide yields to the parent's motion. A reflow
         * mid-slide retargets (a spring keeps its velocity). Its first
         * layout, a reparent and a `display: none` toggle snap. The slide is
         * parent-relative: a parent that moves carries its children at
         * once, so declare it on every level that should glide. `true`
         * borrows the `all` entry's motion (an error without one); `all`
         * alone never slides. Settles with onTransitionEnd property
         * `"layout"`.
         */
        layout?: Omit<TransitionSpring, "from" | "exit"> | Omit<TransitionTween, "from" | "exit"> | TransitionShorthand | boolean
      } & {
        [P in TransitionPropName]?: Transition
      })
    | TransitionShorthand
    | null
  /**
   * Pause or slow down the native motion of this subtree: transitions with
   * their delays, enters (`from`), exits, `stagger` slots and `layout`
   * slides. 0 freezes, 1 is app time, other values are slow or fast
   * motion; `null` (or no prop) declares nothing. The nearest declaring
   * ancestor wins, never a product: in a frozen panel a child with
   * `timeScale={1}` keeps running, and an element's own transitions follow
   * its own declaration. A frozen subtree asks for no frames (`settle`
   * resolves); the write that resumes it brings the frame. Writes while
   * frozen behave as always: undeclared properties snap, declared ones
   * retarget and wait, an element mounted frozen sits at its `from`, and a
   * frozen element is at rest for pixel snapping. A removed subtree leaves
   * at the rate of the tree it leaves from: it waits under a frozen
   * ancestor, and removing the frozen element itself never strands it. A
   * negative, NaN or infinite scale throws a TypeError. Not covered: your
   * own `onFrame` logic, timers, video and audio - multiply your step by
   * `timeRate(ref)`. Put it on the part that plays the sequence, not on a
   * screen of controls: a switch or button under it freezes too.
   */
  timeScale?: number | null
}

// Primitives

export interface WindowProps extends LayoutProps, ResizeProps, InputProps, TransitionProps {
  children?: Children
  title?: string
  fullscreen?: boolean
  /**
   * Ask for a window size, in logical points (the unit windowSize() reports).
   * Desktop only: on Android and the TV the app is the whole screen and this
   * does nothing. It applies when the value changes; the same value declared
   * again (an object literal re-built by a reactive re-run, a reload) does
   * nothing. It is not a constraint: a user drag is not fought and does not
   * write back, so re-declaring the same size does not snap a dragged window
   * back. A fullscreen or maximized window applies it when it returns to
   * normal; a tiling compositor may ignore it. On Hyprland, the client needs
   * SOLIDRT_RESIZE_VIA_LIMITS=1 in its environment for the size to apply.
   * Null removes the declaration and leaves the window as it is. The dev tree reads back the declared
   * size, while windowSize() reports the actual one. The headless test host
   * ignores it.
   */
  size?: { width: number; height: number } | null
  /**
   * Run the window's finished frame through a GPU program as the last step
   * before it reaches the screen. While declared, the frame renders into a
   * runtime-owned layer texture the program samples; removing the prop
   * restores the direct path and frees the layer. Everything else about the
   * program (compiling, linking, lifetime) is the raw shading layer's:
   * see compileFragmentProgram, or compileShader/linkProgram for a vertex
   * stage of your own.
   */
  shader?: WindowShaderProps | null
}

/**
 * A window shader declaration. The program reads the frame through
 * `uniform sampler2D uSource` (top-left origin, like every sampled texture)
 * and is drawn attributeless as triangles, `vertexCount` vertices fetched
 * via gl_VertexID. A compileFragmentProgram program reads `vUV` top-left
 * over the window, as at every other use: the runtime's vertex stage
 * orients it. A raw program's own vertex stage flips the v coordinate when
 * it maps the frame onto the window (the window's framebuffer is y-up).
 * `iResolution`, the window size in physical pixels (the pass covers
 * exactly that), is filled by name into a uniform the program declares
 * itself or gets from its header. The window is cleared to opaque black
 * first, so geometry that does not cover it still presents a defined frame.
 */
export interface WindowShaderProps {
  /** Linked program handle from compileFragmentProgram or linkProgram. */
  program: ProgramId
  /**
   * Uniforms filled by name, paced to the next real repaint. A number drives
   * a scalar (`float`/`int`); a flat number array (or a Float32Array /
   * Float64Array) drives the declared GLSL type: 2/3/4 for
   * `vec2`/`vec3`/`vec4`, 16 (column-major) for `mat4`. An undefined or null
   * entry is skipped.
   */
  params?: Record<string, number | number[] | Float32Array | Float64Array>
  /** Extra sampler2D inputs: uniform name to texture id, or `{ id, filter?, wrap? }` for a per-binding sampling override. An undefined or null entry is skipped. */
  textures?: TextureBindings
  /** Vertices drawn (attributeless triangles). Default 3, the covering triangle. */
  vertexCount?: number
  /**
   * Retain the last frame as a second layer the program samples as
   * `uniform sampler2D uPrevious` (one-frame history: motion echo, frame
   * differencing). Costs one extra window-sized texture while declared.
   * Until a second frame exists uPrevious samples opaque black. Only declare
   * the uPrevious uniform together with this flag - without it the uniform
   * stays at unit 0 and aliases uSource. Default false.
   */
  previous?: boolean
}

// Everything a view offers besides layout: d-view uses this directly (a
// detached view has no taffy presence, so layout props would be rejected at
// runtime); the layout `view` adds LayoutProps below.
export interface ViewOwnProps extends TransformProps, InputProps {
  children?: Children
  /**
   * Design-space size `[w, h]` (both positive) for the children: everything
   * under the view - layout, paint, input - happens in that coordinate space,
   * which is uniformly scaled to fit and centered in the element's box (SVG's
   * viewBox with its default preserveAspectRatio, generalized off the graphics
   * format and onto a layout element; the fit is always "contain"). Laid-out
   * children resolve flex, percentages and text wrapping against the design
   * size, so a subtree scales into any box without reflowing. The view itself
   * sizes like a replaced element: its intrinsic size is the design size, one
   * sized axis derives the other from the design aspect, layout props
   * override, and it always shrinks to fit (its min-content size is zero). As
   * a flex item it still stretches like any other under the default alignment:
   * a width-only design-size view in a row takes the line's height, not the
   * design height, unless the row's alignItems or its own alignSelf is not
   * "stretch" (CSS's rule for an <img> in a flex row). Composed innermost: the
   * transform props still operate in box space, and pointer events on children
   * arrive in design coordinates. The overflow clip and scrollX/scrollY stay
   * box properties: the clip rect is the layout box and scroll offsets are box
   * pixels, regardless of fit scale. The natural wrapper for parseSvg draws,
   * any d-* subtree authored in fixed design units, or a whole panel that
   * should scale rather than reflow.
   */
  designSize?: [number, number]
  /**
   * Corner radii for the clip applied when overflow is non-visible (hidden,
   * clip, scroll on both axes). A single number rounds all four corners; an
   * array is [top-left, top-right, bottom-right, bottom-left]. Without overflow
   * clipping this has no effect.
   */
  clipRadius?: number | [number, number, number, number]
  /**
   * Marks a repaint boundary: the subtree is recorded into its own retained
   * display list and reused until something inside it changes. Place around
   * heavy static content that sits next to frequently changing content.
   *
   * "snapshot" additionally retains the rasterized pixels as a GPU texture,
   * skipping rasterization entirely. Costs texture memory and re-rasterizes
   * on layout-size or display-scale changes. Content painted outside the
   * element's layout box is cropped, and ancestor scale animations smear the
   * bitmap; best for screen-aligned, static, raster-expensive content. On a
   * d-view the box is the inherited frame (the nearest laid-out
   * ancestor's box, or the design size under a designSize view), same as a
   * capture. How the snapshot rasterizes is `antialias`.
   *
   * A snapshot boundary's pixels are available to the GPU stack as a live
   * texture id through `snapshotTexture(ref)`.
   *
   * Over the GPU's texture limit (`limits.maxTextureSize`) a snapshot
   * boundary paints as if it had none: no crop to its box, no `shader` pass,
   * nothing for `freeze` to hold, and its tree record reads
   * `snapshotInline: true`.
   */
  repaintBoundary?: boolean | "snapshot"
  /**
   * How a repaint boundary's snapshot rasterizes (the web canvas name).
   * true, the default, is 4x multisampled. false rasterizes it without
   * antialiasing: cheaper (no multisampled scratch, one render pass), but
   * svg paths and rotated edges come out hard-edged. Text, axis-aligned
   * rects, ovals and rounded corners look identical (their edges are
   * smoothed either way), so prefer it for plain UI panels. A write re-renders a kept snapshot once, at its next
   * paint as a snapshot.
   *
   * Inert off a snapshot boundary (repaintBoundary={false} or {true}): it
   * does not throw there, and a boundary switched back to "snapshot" takes
   * the value in force then.
   */
  antialias?: boolean
  /**
   * Hold a snapshot boundary's picture while its subtree changes: "show this
   * as it is now, until I say otherwise", for a gesture over live content (a
   * zoom-out over live tiles, a page transition, a heavy card dragged).
   *
   * The picture is taken at the boundary's first snapshot paint after the
   * write: the state at the end of that frame's writes, whatever their
   * order. A boundary that is not painted then (offscreen) takes it when it
   * is first painted. All the boundaries frozen in one frame are rasterized
   * in that frame, so freezing many at once over content that was live costs
   * one hitch. From then on the picture is held: a write inside repaints
   * nothing and damages nothing, and the held texture is shown at any scale
   * and any box, stretched, never rasterized again. Its own transform and
   * opacity, its own shader and its backdrop stay live, and a
   * change of its box (a relayout, a `layout` transition) stretches the
   * picture to the new box. A shader write that needs other storage (an
   * outset change, `previous` toggled, a shader first declared on the frozen
   * view, a shader with an outset withdrawn) rasterizes the live subtree
   * once and holds that picture. A snapshot boundary inside a frozen view
   * takes its own picture only when the frozen view repaints, and
   * snapshotTexture(ref) of a frozen view shows the held picture.
   *
   * freeze={false} repaints only what changed: the boundary once, when its
   * subtree changed while frozen, and nothing otherwise. When the scale or
   * the box moved during the freeze, the usual snapshot rules re-rasterize it
   * (at once past a large scale change, else once the scale rests).
   *
   * Layout and hit testing stay live inside a frozen subtree, so taps go to
   * the live targets, which need not match the picture: pointerEvents="all"
   * on the frozen view catches them as one target, pointerEvents="none" passes
   * them through. Content that moves outside the frozen view's box while it
   * is frozen may not be hit there until the unfreeze. Hover is not
   * re-evaluated for motion inside a frozen view until the pointer moves:
   * enter and leave follow the next pointer event. A node mounted inside
   * while frozen is not painted until the unfreeze, so a transition written
   * on it snaps.
   *
   * Over the GPU's texture limit (`limits.maxTextureSize`) the boundary has
   * no snapshot, so there is nothing to hold: it paints live, as if it had
   * no boundary, and its tree record reads `snapshotInline: true`.
   *
   * Inert off a snapshot boundary (repaintBoundary={false} or {true}): it
   * holds nothing there and warns once per write, and does not throw, so it
   * can be written with the mode in either order:
   * `<view repaintBoundary={live() ? false : "snapshot"} freeze={!live()}>`.
   */
  freeze?: boolean
  /**
   * Run this view's rasterized subtree through a GPU program and composite
   * the result in its place. Requires a snapshot boundary
   * (repaintBoundary="snapshot"; the cost is snapshot semantics, kept
   * explicit; declared without one the shader is ignored with a warning).
   * The pass is region-sized and split from content invalidation: a
   * params-only change re-runs just the pass against the cached snapshot,
   * so animating an effect over a static subtree never re-rasterizes it.
   *
   * The effect samples only the subtree's own pixels - grading, warping or
   * dissolving the panel works; anything needing what is behind it does not.
   * Sampling outside the content clamps to the edge, and the output is
   * cropped to the layout box like any snapshot. Hit-testing stays on layout
   * geometry: a distortion moves pixels, not hit targets. The view's own
   * transform and opacity apply after the effect, so the program sees
   * unrotated, opaque content. Over the GPU's texture limit
   * (`limits.maxTextureSize`) the boundary has no snapshot and the pass does
   * not run: the subtree paints as if it had no boundary, and its tree
   * record reads `snapshotInline: true`.
   */
  shader?: ViewShaderProps | null
  /**
   * Filters the pixels already painted BENEATH the view's box, in place,
   * before the view's own content draws - frosted glass over live content
   * (CSS `backdrop-filter`). The keys are the CSS filter functions
   * (`FilterProps`): blur, grayscale, sepia, saturate, hueRotate (radians),
   * brightness, contrast, invert. The region is the layout box; give the
   * view an overflow clip with `clipRadius` for rounded glass. Costs an
   * offscreen capture of the pixels beneath at that point in the frame, so
   * treat it as a deliberate panel, not a casual style. Inside a
   * `repaintBoundary="snapshot"` subtree it sees only that boundary's own
   * offscreen content, never what is behind the boundary (the same
   * containment `blendMode` has there). An ancestor's `opacity` is not a
   * containment: the glass keeps its blur through the fade (the runtime
   * re-filters the window ahead of the fading group at the group's
   * opacity), so a panel entering with `from: { opacity: 0 }` frosts in as
   * it appears. That re-filter is an approximation: the group's sharp
   * pixels then draw over the blurred ones at its opacity, so mid-fade the
   * glass reads partly sharp, most at a low opacity; exact group blending
   * would need the capture inside the group's layer, which the renderer
   * cannot do.
   */
  backdropFilter?: FilterProps
}

/**
 * A boundary shader declaration. The program contract matches shader targets:
 * the subtree's rasterization binds as `uniform sampler2D uSource` (top-left
 * origin, like every sampled texture) and the pass draws the covering
 * triangle attributeless, with no flip either way: `vUV` from
 * compileFragmentProgram and a raw program's own `vUV = p` are both
 * top-left. `iResolution`, the boundary in physical pixels, is filled by
 * name into a uniform the program declares itself or gets from its header.
 */
export interface ViewShaderProps {
  /** Linked program handle from compileFragmentProgram or linkProgram. */
  program: ProgramId
  /**
   * Uniforms filled by name, paced to the next real repaint. A number drives
   * a scalar (`float`/`int`); a flat number array (or a Float32Array /
   * Float64Array) drives the declared GLSL type: 2/3/4 for
   * `vec2`/`vec3`/`vec4`, 16 (column-major) for `mat4`. An undefined or null
   * entry is skipped.
   */
  params?: Record<string, number | number[] | Float32Array | Float64Array>
  /** Extra sampler2D inputs: uniform name to texture id, or `{ id, filter?, wrap? }` for a per-binding sampling override. An undefined or null entry is skipped. */
  textures?: TextureBindings
  /**
   * Transparent margin in logical px on every side of the layout box, for
   * the effect to write into - glow, drop shadow, blur that bleeds past the
   * edge. Grows the rasterized canvas and the composited quad; the subtree's
   * own paint stays clipped to the layout box either way. The pass sees only
   * the bigger iResolution - declare an app uniform if the program needs the
   * margin size. Default 0.
   */
  outset?: number
  /**
   * Retain the prior rasterization of the subtree as
   * `uniform sampler2D uPrevious`. Source history, not output history: it
   * rotates when the content actually re-rasterizes, not per frame - on a
   * content change uPrevious holds exactly the old look (transition
   * material: cross-dissolve old into new), while for a static subtree with
   * animated params uPrevious equals uSource. Feedback/accumulation is not
   * this; that stays with manual targets. Costs one extra canvas-sized
   * texture while declared; transparent until the first rotation, and reset
   * to transparent by a size or scale change. Only declare the uPrevious
   * uniform together with this flag - without it the uniform stays at unit 0
   * and aliases uSource. Default false.
   */
  previous?: boolean
}

export interface ViewProps extends ViewOwnProps, LayoutProps, ResizeProps {
  /**
   * The scroll offset this view is painted at changed in this frame, by
   * whatever moved it: a step of a transition, a write of
   * `scrollX`/`scrollY`, a shift. The payload is the painted offset, not
   * the destination of a transition. A view mounted at an offset other than
   * 0 reports it in its first frame.
   *
   * Runs after the layout and before the paint, as `onResize` does, so what
   * depends on the offset (the rows of a list, a header that collapses)
   * follows in the same frame. Delivered to this view only, no bubbling.
   */
  onScroll?: (event: ScrollOffset) => void
}

// draw primitives

// A stroked rect paints inside its box, like a CSS border: the stroke's outer
// edge sits on the box edge rather than straddling it, so nothing bleeds past
// the box for a clip to cut. `path` and `line` strokes stay centered on their
// geometry - there the geometry is the stroke, not a box. A dashed stroke
// dashes that same inset outline (see DashProps).
export interface RectProps extends PaintProps, StrokeProps, InputProps, DashProps {
  // Corner radius, measured on the box (the stroke's outer edge). A single
  // number applies to all four corners; an array is [top-left, top-right,
  // bottom-right, bottom-left] (CSS border-radius order).
  radius?: number | [number, number, number, number]
  shadow?: ShadowProps
}

// Strokes paint inside the box, same as `RectProps`.
export interface OvalProps extends PaintProps, StrokeProps, InputProps, DashProps {
  shadow?: ShadowProps
}

/**
 * A stroke's dash pattern, on every stroked primitive (`rect`, `oval`,
 * `line`, `path`). Both lengths must be set to dash; with either unset, or
 * a gap of 0, the stroke is solid. A box primitive dashes its inset
 * outline, the pattern starting where SVG's does (a rect on the top edge
 * after the top-left corner, an oval at 3 o'clock) and running clockwise;
 * its dashes stay inside the box like the solid stroke.
 */
export interface DashProps {
  /**
   * The drawn length, in local units. The pattern runs continuously along
   * the geometry - through a polyline's vertices and along a path's curves,
   * restarting at each subpath of a path; 0 draws a dot per period (given
   * round or square caps).
   */
  onLength?: number
  /** The gap length, in local units. */
  offLength?: number
  /**
   * Distance into the dash pattern at which the stroke starts, in local
   * units (SVG stroke-dashoffset). Wraps around the pattern's period;
   * negative values allowed. Raising it marches the dashes toward the
   * geometry's start: write it every frame for marching ants, or transition
   * it for a one-shot slide. Default 0.
   */
  dashOffset?: number
  /**
   * What the geometry's length counts as, in the pattern's units (SVG
   * pathLength): when set, `onLength`, `offLength` and `dashOffset` are
   * scaled by the actual length over it. `pathLength={1}` makes them
   * fractions: `onLength={0.77} offLength={1}` draws the first 77%, and
   * transitioning `onLength` from 0 to 1 draws the geometry on. Must be
   * positive; unset, the pattern is in local units.
   */
  pathLength?: number
}

// A line's geometry is numbers, not a path string: the primitive to reach
// for when the geometry moves (each endpoint is one property write, a
// polyline is one array write; a path animates by rebuilding its `d` string).
// Two forms: the segment, whose endpoints (x1/y1/x2/y2) exist on the
// detached `d-line` only, and the polyline (`points`), which exists on both.
// A laid-out `<line>` without points is practically a rule - give it a thin
// box (length x strokeWidth); in general it draws its layout box's
// top-left-to-bottom-right diagonal. For arbitrary angles and connectors use
// `d-line`; for curves, a path. A line's stroke is centered on its geometry,
// so it straddles the box (a rect's paints inside), and the bounds it
// reports are the painted box: geometry plus stroke, on both forms.
//
// The paint defaults to `drawStyle="stroke"` (the box primitives default to
// fill). On a polyline "fill" and "stroke-and-fill" fill the polygon
// (nonzero, implicitly closed) and hit-test its interior; on the two-point
// form fill has no effect, a segment has no interior.
//
// A line takes the pointer near its stroke only, not anywhere in its box:
// within half its strokeWidth of its segments, and at least 2 points from
// them (a thin line stays tappable), dashes' gaps included; a filled
// polyline also inside its polygon. A line that paints no stroke (a
// strokeWidth of 0) takes none by it.
export interface LineProps extends PaintProps, StrokeProps, StrokeJoinProps, InputProps, DashProps {
  /**
   * Polyline vertices as a flat [x0, y0, x1, y1, ...] in the element's local
   * space (the space x1..y2 use). Takes precedence over the endpoints while
   * set. Content, not box geometry: a laid-out <line points> measures its
   * box from the points' extent, like a <path> from `d`, and draws them
   * unscaled. Fewer than two points draws nothing; an odd count throws. Not
   * covered by transitions: animate by writing a new array.
   */
  points?: number[] | Float32Array | Float64Array
  /**
   * Close the polyline's stroke: the segment back to the first point, joined
   * there instead of capped. A fill always covers the polygon (closed
   * implicitly), so this is a stroke distinction. Default false.
   */
  closed?: boolean
}

/**
 * `d` is an SVG path string; the stroke is centered on the geometry. The
 * bounds a path reports (getBoundingBox, the tree, a detached capture) are
 * its painted box: the geometry's tight extent (curve extrema, not control
 * points) plus the stroke's reach, at a `d-path`'s x/y - not its layout box
 * or the inherited one.
 */
export interface PathProps extends PaintProps, StrokeProps, StrokeJoinProps, InputProps, DashProps {
  d?: string
  fillRule?: "nonzero" | "evenodd"
  /** Shadows the drawn silhouette (fill and/or stroke); `spread` is rejected here. */
  shadow?: ShadowProps
}

/**
 * A font role ("sans", "serif", "mono": the font the app packages for it,
 * or the runtime's own Noto) or a registered family name; an unknown
 * family falls back to sans. A character the family's font lacks is drawn
 * from the next registered font that has it, roles first; one no
 * registered font has draws as the font's missing-glyph box. Whitespace
 * and control characters never draw a box: a tab advances like a space.
 */
export type FontFamily = "sans" | "serif" | "mono" | (string & {})
export type FontStyle = "normal" | "italic"
export type FontWeight = 100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900
export type TextDecoration = "none" | "underline"
export type TextAlign = "left" | "right" | "center" | "justify"
export type TextOverflow = "clip" | "ellipsis" | (string & {})

/**
 * Per-run text style: the paragraph default on <text>, an override on <span>.
 * The cascade is intra-paragraph only: a span inherits from its enclosing
 * span, then from the <text>. Across the tree, `withTextDefaults` is the
 * one default: it writes its values on each <text> and <d-text> built in it
 * that does not set them itself.
 */
export interface TextRunProps {
  fontFamily?: FontFamily
  /**
   * Logical px per em. 0 draws nothing (as CSS font-size: 0); a negative
   * or non-finite size throws.
   */
  fontSize?: number
  /**
   * Line height as a MULTIPLIER of fontSize, not pixels (the theme uses
   * 1.3-1.6). A CSS-reflex pixel value like 22 makes each line box 22x the
   * font size, rendering the text as blank space.
   */
  lineHeight?: number
  fontStyle?: FontStyle
  fontWeight?: FontWeight
  /**
   * Width as a percentage of normal (CSS font-stretch: 100 normal, 75
   * condensed, 125 expanded), set on the font's width axis and clamped to
   * its range; a font without one draws at its one width. Default 100.
   */
  fontStretch?: number
  /**
   * Extra advance after every character (grapheme cluster) in pixels, the
   * last one included, as CSS letter-spacing; negative tightens. Default 0.
   */
  letterSpacing?: number
  /**
   * Underline in the run's own color, drawn straight through descenders
   * (no skip-ink). Position and thickness come from the font's own metrics
   * unless overridden.
   */
  textDecoration?: TextDecoration
  /** Pixels from the baseline to the top of the underline. */
  textUnderlineOffset?: number
  /** Underline thickness in pixels. */
  textDecorationThickness?: number
}

/**
 * A styled run inside <text>. Inline text only: children are text and other
 * spans. `color` takes what a text's color takes (solid or gradient).
 * Pointer handlers fire for the boxes of the run's own text on each line it
 * spans and bubble to the enclosing spans and text.
 */
export interface SpanProps extends TextRunProps, InputProps {
  children?: Children
  color?: Color | Gradient
}

/**
 * A line around the letters of a text: `width` is in logical px, the units
 * of `fontSize`, all of it outside the letters' edge, with round corners.
 */
export interface TextOutline {
  color: Color
  width: number
}

/**
 * The blend modes of a text: all but the ones that clear what is beneath a
 * text's whole area and not only beneath its letters, which throw.
 * "destination-out" is the one that cuts a text out of what is beneath it.
 */
export type TextBlendMode = Exclude<
  BlendMode,
  "clear" | "source" | "source-in" | "source-out" | "destination-in" | "destination-atop" | "modulate"
>

export interface TextProps extends InputProps, TextRunProps {
  children?: Children
  // A solid color, or a gradient from createLinearGradient/createRadialGradient.
  color?: Color | Gradient
  /**
   * How the text blends with what is beneath it (default "source-over"), as
   * one picture: its letters, spans, underlines and outline together, so a
   * mode applies once where they overlap. Any other mode than the default
   * draws the text through a layer. The elements in its lines blend for
   * themselves.
   */
  blendMode?: TextBlendMode
  /**
   * A line around the letters, under all of them; a width of 0 or `null` is
   * none, a negative or non-finite one throws. It never shows through a
   * letter, whatever the alpha of `color`: a transparent text with an
   * outline is hollow. The spans and the underlines take it too. It changes
   * no layout, hit test or reported bounds. Not animatable: each width is a
   * new set of glyphs to make, a color costs nothing.
   */
  outline?: TextOutline | null
  textAlign?: TextAlign
  maxLines?: number
  /**
   * What happens to text cut off by maxLines: "clip" (default), "ellipsis"
   * (a U+2026 at the end of the last line), or any other string to use as
   * the ellipsis. Drawn in the paragraph's default style.
   */
  textOverflow?: TextOverflow
  /**
   * A word (wrap unit) wider than the line: "anywhere" (default) splits it
   * at grapheme boundaries so it stays inside the box, "normal" keeps it
   * whole and lets it overflow (CSS's default).
   */
  overflowWrap?: "normal" | "anywhere"
  /**
   * First-line indent in pixels. Negative hangs: the first line starts at 0
   * and every following line is indented by the magnitude. A hard break does
   * not start a new first line.
   */
  textIndent?: number
  /**
   * How lines are chosen beyond greedy fitting (CSS text-wrap): "wrap"
   * (default) is greedy; "balance" evens the line lengths while keeping the
   * line count (headings, captions); "pretty" is greedy except that a lone
   * word on the last line pulls one down from the line above. Neither
   * applies once maxLines truncates. "balance" is for a few lines: a text
   * whose greedy break has more than `balanceMaxLines` lines keeps the
   * greedy break, as "wrap" (the node's tree record reads `balanced`).
   */
  textWrap?: "wrap" | "balance" | "pretty"
  /**
   * The most lines a `textWrap="balance"` text balances at: a positive
   * integer, or Infinity for no limit (every change to the text then breaks
   * it whole once per balancing step). null or absent is the default, 6
   * (Chrome's limit). Past the limit the text keeps its greedy lines, and
   * its tree record (`/tree`, `app.find(...).record`) reads
   * `balanced: false`. Any other value throws a TypeError.
   */
  balanceMaxLines?: number | null
}

/**
 * The text properties `withTextDefaults` sets for its subtree: the
 * run props minus the decoration, plus the paint color (a gradient too).
 * Paragraph props (`textAlign`, `maxLines`, `textOverflow`, wrap) and the
 * decoration stay per element.
 */
export type TextDefaultKey =
  | "color"
  | "fontFamily"
  | "fontSize"
  | "fontWeight"
  | "fontStyle"
  | "fontStretch"
  | "letterSpacing"
  | "lineHeight"

/**
 * The defaults `withTextDefaults` takes. Per key: a value sets the default for
 * the subtree, `undefined` takes the enclosing call's, and `null` clears it,
 * so that subtree draws the engine default for that key.
 */
export type TextDefaultsOptions = { [K in TextDefaultKey]?: TextProps[K] | null }

/**
 * Texture alpha is premultiplied, so additive blend modes need no manual
 * premultiplication.
 */
export interface TextureProps extends InputProps {
  src?: TextureId
  /**
   * How the texture blends with what is beneath it (default "source-over"):
   * two GPU layers composite in the tree (a solid pass plus an additive
   * pass) without a hand-written compositing shader.
   */
  blendMode?: BlendMode
  /** Fades the texture, 0..1 (default 1), as a view's `opacity` does. Animatable. */
  opacity?: number
  /**
   * Corner radius, as on a rect: the image is drawn as a rounded rect filled
   * with the texture, in one draw and with no clip, so a frosted or image
   * pane keeps rounded corners at the cost of the plain draw (a rounded
   * `clipRadius` around it costs a tiled GPU a third of the frame per ten
   * panes while the box is in flight). A single number rounds all four
   * corners; an array is [top-left, top-right, bottom-right, bottom-left].
   * Animatable in its single-number form, like a rect's.
   */
  radius?: number | [number, number, number, number]
  /**
   * How the texture's pixels map to the element box (CSS object-fit).
   * "fill" (default) stretches; "cover" and "none" crop; "contain" and
   * "scale-down" letterbox. Everything centers - there is no object-position.
   * Paint-only: the element box itself is unaffected, so "contain" letterbox
   * bars and "cover" cropped edges still hit-test as part of the element.
   */
  fit?: "fill" | "cover" | "contain" | "none" | "scale-down"
  srcX?: number
  srcY?: number
  srcW?: number
  srcH?: number
  // Shader uniform values, when src names a render target: the same channel
  // setTargetParams drives, written through it directly - prop and
  // imperative writes validate and error identically (an unknown name
  // throws). With no src yet the element holds the values and writes them
  // with the first src, which throws for a name its target does not have. A
  // later src gets them too and skips what it does not take (a name it does
  // not have, a value of another size); when both change in one update,
  // write src before params in the JSX, since the write checks against the
  // target of that moment. undefined, null and an empty object let go of
  // the values; the target keeps its last ones. However often a signal
  // writes, the target renders once per frame at the raster flush. A number
  // drives a scalar (`float`/`int`); a flat number array (or a Float32Array
  // / Float64Array) drives the declared GLSL type: 2/3/4 for
  // `vec2`/`vec3`/`vec4`, 16 (column-major) for `mat4`. An undefined or
  // null entry is skipped.
  params?: Record<string, number | number[] | Float32Array | Float64Array>
}

/**
 * A paint shader drawn straight into the frame: the program from
 * `createPaintShader` fills the element's box as one quad, under the frame's
 * transform and clips, with no offscreen texture. The fragment contract is a
 * shader texture's: `vUV` is 0..1 over the box with a top-left origin,
 * `iResolution` is the box in device pixels, and `fragColor` is
 * premultiplied, composited source-over. The source has no `#version` line;
 * the runtime supplies the header.
 *
 * A program that only generates the pixels of one box is a `<shader>`. A
 * program whose output something else samples, or that samples its own
 * output (`uSource`, `uPrevious`, feedback), stays a shader texture shown
 * through `<texture>`.
 *
 * The element has no paint props: `color`, `blendMode`, `drawStyle`, the
 * stroke props and `opacity` do not apply. The program writes the pixels,
 * premultiplied, composited source-over. The box has no intrinsic size:
 * give it one through layout.
 */
export interface ShaderProps extends InputProps {
  /**
   * The paint shader id from `createPaintShader`; null draws nothing.
   * `params` and `textures` given before the first `src` are held and
   * checked against its program when it arrives. They stay on the element
   * after a change of `src`, where a held name the new program lacks, or a
   * value of another size, is skipped, not reported.
   */
  src?: PaintShaderId | null
  /**
   * Uniform values by name, checked against `src`'s program at the write
   * (with no `src` yet, when it arrives): an unknown name or a wrong
   * component count throws. When both change in one update, write `src`
   * before `params` in the JSX, so the check meets the new program. A
   * number drives a scalar (`float`/`int`); a flat number array (or a
   * Float32Array / Float64Array) drives the declared GLSL type: 2/3/4 for
   * `vec2`/`vec3`/`vec4`, 16 (column-major) for `mat4`. A write is a
   * repaint of this element only. An undefined or null entry is skipped.
   */
  params?: Record<string, number | number[] | Float32Array | Float64Array>
  /**
   * The `sampler2D` inputs: uniform name to texture id, or
   * `{ id, filter?, wrap? }` for a per-binding sampling override. Checked
   * against `src`'s program at the write, like `params`: every name is an
   * active `sampler2D`, and every id a 2D color texture (a cube map, a 3D
   * or array texture, or an unknown id throws).
   * When an input's
   * content changes, the element repaints. An undefined or null entry is
   * skipped.
   */
  textures?: TextureBindings
  /**
   * Corner radius, as on a rect: the draw is clipped to the rounded box. A
   * single number rounds all four corners; an array is [top-left,
   * top-right, bottom-right, bottom-left]. Animatable in its single-number
   * form, like a rect's.
   */
  radius?: number | [number, number, number, number]
}
