import type {
  Color,
  FontFamily,
  FontStyle,
  FontWeight,
  Gradient,
  LayoutProps,
  TextAlign,
  TextInputHints,
  Transition,
  TransitionEndEvent,
  TransitionPropName,
  TransitionProps as CoreTransitionProps,
} from "@solidrt/core"

// Native transitions through a component. A component is a root view plus
// the nodes it draws for `style` (a background d-rect, a stroke d-rect for
// the border), so a declaration names the STYLE properties - backgroundColor,
// borderColor, borderWidth, borderRadius - next to the view-level ones, and
// splitTransition hands each entry to the node that owns it. Core's paint
// names (color, radius, strokeWidth) are deliberately not accepted: on a
// component they would land on the root view, which has no paint, and be
// silently ignored.
//
// Controls with a moving part of their own name it as an extra entry
// (Switch `knob`, SegmentedControl `indicator`, ProgressBar `fill`), routed
// by partTransition to the node owning it - with a built-in default from
// motion.tsx when the caller names nothing. Slider is the deliberate
// exception: its thumb and fill track the drag 1:1, and a transition would
// rubber-band it.
export type TransitionViewProp =
  | "opacity"
  | "x"
  | "y"
  | "scale"
  | "scaleX"
  | "scaleY"
  | "rotate"
  | "rotateX"
  | "rotateY"
  | "originX"
  | "originY"
  | "perspective"
  | "clipRadius"
export type TransitionStyleProp = "backgroundColor" | "borderColor" | "borderWidth" | "borderRadius"
export type TransitionScrollProp = "scrollX" | "scrollY"

type TransitionEntries<P extends string> = {
  /** One spec for every property the component animates (no `from`/`exit` here, as in core). */
  all?: Transition
  /** Group stagger (ms) for descendant enter/exit animations; see core. */
  stagger?: number
  /**
   * Layout slide on the component's root view: a reflow that moves or
   * resizes the component slides it from the box it was painted at, as
   * core's `layout` entry does (`true` borrows `all`). Never covered by
   * `all` or a shorthand on its own.
   */
  layout?: Transition | boolean
} & { [K in P]?: Transition }

/** A component's transition declaration: view-level and style names, `all`, or a shorthand string. */
export type ComponentTransition<P extends string = TransitionViewProp | TransitionStyleProp> =
  | TransitionEntries<P>
  | string
  | null

export interface TransitionProps<P extends string = TransitionViewProp | TransitionStyleProp> {
  /**
   * Animate later writes of the listed properties instead of snapping, like
   * the core `transition` prop but in the component's own vocabulary:
   * `transition={{ opacity: "200ms ease-out", backgroundColor: { duration: 300 } }}`.
   * `all` or a bare string covers every property the component animates.
   */
  transition?: ComponentTransition<P>
  /** A transition settled; `property` is in the component's vocabulary (`backgroundColor`, not `color`). */
  onTransitionEnd?: (event: { property: P }) => void
}

/** The core transition declarations for a component's root view and its background/border rects. */
export type SplitTransition = {
  root: CoreTransitionProps["transition"]
  background: CoreTransitionProps["transition"]
  border: CoreTransitionProps["transition"]
}

const STYLE_TO_BACKGROUND: Record<string, TransitionPropName> = { backgroundColor: "color", borderRadius: "radius" }
const STYLE_TO_BORDER: Record<string, TransitionPropName> = {
  borderColor: "color",
  borderWidth: "strokeWidth",
  borderRadius: "radius",
}

/**
 * Map a component declaration onto the three nodes a styled component
 * draws. `all`, a shorthand string and `stagger` apply to every node; named
 * entries go to the node owning the property. An entry for a node that is
 * not mounted (no background set) simply never animates. `parts` lists the
 * component's named moving parts, routed separately via partTransition, so
 * their entries never leak onto the root view.
 */
export function splitTransition<P extends string>(
  t: ComponentTransition<P> | undefined,
  parts?: readonly string[],
): SplitTransition {
  if (t == null || typeof t === "string") return { root: t, background: t, border: t }
  let root: Record<string, unknown> = {}
  let background: Record<string, unknown> = {}
  let border: Record<string, unknown> = {}
  for (let [key, value] of Object.entries(t)) {
    if (key === "all" || key === "stagger") {
      root[key] = value
      background[key] = value
      border[key] = value
    } else if (key in STYLE_TO_BACKGROUND || key in STYLE_TO_BORDER) {
      if (key in STYLE_TO_BACKGROUND) background[STYLE_TO_BACKGROUND[key]!] = value
      if (key in STYLE_TO_BORDER) border[STYLE_TO_BORDER[key]!] = value
    } else if (!parts?.includes(key)) {
      root[key] = value
    }
  }
  let pick = (o: Record<string, unknown>) => (Object.keys(o).length ? (o as CoreTransitionProps["transition"]) : undefined)
  return { root: pick(root), background: pick(background), border: pick(border) }
}

/**
 * Fill a node's split declaration with the component's built-in transitions
 * (motion.tsx) for the properties the caller left uncovered. A caller
 * shorthand or `all` covers everything, so their intent wins wholesale;
 * `transition={null}` suppresses the built-ins too; a named entry overrides
 * the default for that property only. A caller who declares nothing for the
 * node gets `defaults` itself, not a copy: the same object is not written to
 * the node again.
 */
export function withTransitionDefaults(
  t: CoreTransitionProps["transition"],
  defaults: { [property: string]: Transition } | undefined,
): CoreTransitionProps["transition"] {
  if (t === null || typeof t === "string") return t
  if (t === undefined) return defaults as CoreTransitionProps["transition"]
  if (t.all !== undefined) return t
  let filled: Record<string, unknown> | undefined
  for (let key in defaults) {
    if (key in t) continue
    ;(filled ??= {})[key] = defaults[key]
  }
  if (!filled) return t
  return { ...filled, ...t } as CoreTransitionProps["transition"]
}

/**
 * The core declaration for a control's named moving part - a node owning
 * one animatable property (Switch `knob` -> the knob's `x`). The caller's
 * entry for the part (or `all`, or a shorthand string) retimes it, an
 * absent one falls back to the control's built-in spec, and
 * `transition={null}` suppresses that too.
 */
export function partTransition<P extends string>(
  t: ComponentTransition<P> | undefined,
  part: string,
  coreProp: TransitionPropName,
  fallback: Transition | undefined,
): CoreTransitionProps["transition"] {
  let spec: Transition | undefined
  if (t === null) spec = undefined
  else if (typeof t === "string") spec = t
  else if (t) spec = (t as Record<string, Transition | undefined>)[part] ?? t.all ?? fallback
  else spec = fallback
  return spec == null ? undefined : ({ [coreProp]: spec } as CoreTransitionProps["transition"])
}

/**
 * Report a part's settled core property under the part's name. Filtered to
 * the part's own property: the node may also run built-in fades (color),
 * which have no name in the component vocabulary.
 */
export function partTransitionEnd<P extends string>(
  part: P,
  coreProp: TransitionPropName,
  handler: ((event: { property: P }) => void) | undefined,
): ((event: TransitionEndEvent) => void) | undefined {
  if (!handler) return undefined
  return (e) => {
    if (e.property === coreProp) handler({ property: part })
  }
}

/** Report a settled core property in the component vocabulary for the node it settled on. */
export function transitionEndFor<P extends string>(
  node: "root" | "background" | "border",
  handler: ((event: { property: P }) => void) | undefined,
): ((event: TransitionEndEvent) => void) | undefined {
  if (!handler) return undefined
  return (e) => {
    let name: string = e.property
    if (node === "background") name = e.property === "color" ? "backgroundColor" : "borderRadius"
    if (node === "border")
      name = e.property === "color" ? "borderColor" : e.property === "strokeWidth" ? "borderWidth" : "borderRadius"
    handler({ property: name as P })
  }
}

// The split between layout and style follows one rule: layout properties feed
// into Taffy and changing them triggers a relayout; style properties are
// paint-only and can change without affecting layout.

/**
 * Emitted light around a filled part: a zero-offset halo, `radius` logical
 * px of blur. Without `color` the part glows in its own fill color (a danger
 * button red, a primary one in the accent); a part whose fill has no color
 * to take (a ghost button, a gradient) then casts nothing, so a theme-wide
 * glow never grows a black halo. A layer of a Material; Theme["material"]
 * says where the roles land.
 */
export type Glow = { radius: number; color?: Color }

/**
 * The four kinds of face a component's chrome can be. A component picks a
 * role, never a material: the theme assigns each role its Material and the
 * Surface primitive draws it. `surface` is what things sit on (Card, Item,
 * the NavShell strips, the panes), `control` the body of a control (a
 * secondary Button, a field, a Select trigger, the tracks and grooves),
 * `accent` the accent-colored fills (a primary Button, Switch on, the
 * Slider fill, a Badge) and `overlay` what floats over the screen (a
 * Tooltip, a dropdown, a menu).
 */
export type MaterialRole = "surface" | "control" | "accent" | "overlay"

/**
 * How far a face stands off the ground, as a named level the theme maps to
 * a height (Theme["elevation"]): its shadows' offset and blur grow with it.
 * `flat` casts nothing; Card and the raised parts of controls sit at
 * `raised` by default, popups at `floating` or `overlay`.
 */
export type ElevationLevel = "flat" | "raised" | "floating" | "overlay"

/**
 * A frosted backdrop: the face blurs and saturates what is painted beneath
 * it (a core `backdropFilter`) and paints `tint` over that, its own fill at
 * a translucency when unset. A deliberate overlay, never a surface material:
 * every glass face captures the pixels under it each frame it paints, which
 * a tiled GPU pays for per panel (okf/notes/backdrop-filter-cost.md).
 */
export type Glass = { blur: number; tint?: Color }

/**
 * The stack of optional layers a face is drawn with; `{}` is the flat look,
 * a plain fill. `sheen` (0..1) is a fill gradient along the theme light,
 * lit edge to shaded edge; `bevel` (0..1) a one-pixel stroke from the light
 * color on the lit edge to black on the shaded one; `glass` the frosted
 * backdrop; `glow` the emitted-light halo. Layers compose: glass with a
 * glowing edge is two layers, not a fifth kind. Shadows are not a layer,
 * they follow the elevation.
 */
export type Material = { sheen?: number; bevel?: number; glass?: Glass; glow?: Glow }

// Paint-only props. None of these change the box Taffy computes. Borders are
// drawn as a stroke overlay (not part of the box model), and the transform is
// applied at paint time, so both live here.
export interface StyleProps {
  color?: Color | Gradient
  backgroundColor?: Color | Gradient
  borderColor?: Color | Gradient
  borderWidth?: number
  borderRadius?: number | [number, number, number, number]
  x?: number
  y?: number
  rotate?: number
  scale?: number
  // Per-axis scale; multiplies `scale` on that axis (e.g. scaleX={-1} for a flip).
  scaleX?: number
  scaleY?: number
  // 3D rotation in radians about the horizontal (rotateX) / vertical (rotateY)
  // axis; reads as real depth only with `perspective` set.
  rotateX?: number
  rotateY?: number
  // Perspective viewing distance in pixels for rotateX/Y: this element's own
  // perspective(), not CSS's parent property.
  perspective?: number
  // Transform origin (the pivot for scale/rotate), in pixels from the box's
  // top-left. Defaults to the box center on each axis.
  originX?: number
  originY?: number
  // Corner radii for the clip applied when overflow is non-visible (hidden,
  // clip, scroll); a single number or [tl, tr, br, bl].
  clipRadius?: number | [number, number, number, number]
  opacity?: number
  // A halo on the component's accent part: the fill of Button, Badge,
  // Checkbox and Switch, the Slider and ProgressBar fills, the Radio dot,
  // the SegmentedControl indicator. Unset, the role's material glow applies
  // (theme.material); null clears it here.
  glow?: Glow | null
  // Layers merged over the role's material for this component's faces (a
  // matte card in a lit theme: `material: { sheen: 0, bevel: 0 }`).
  material?: Partial<Material>
  // The elevation of the component's raised face (a Card, a Button, an
  // Item), replacing its default level: `elevation: "flat"` grounds a card,
  // `"raised"` lifts a list row (priced in okf/notes/lit-list-cost.md).
  elevation?: ElevationLevel
}

// One choice in an options list, shared by the single-choice controls
// (Select, SegmentedControl). Lives here so those components stay independent
// of each other: shared shapes go through this module, never a sibling import.
// Generic in the value, so a control's `onChange` hands back the type its
// options were declared with.
export interface Option<T = unknown> {
  value: T
  label: string
}

// Text shaping affects measurement, so font props belong with layout rather
// than style. The font fields shape the glyphs (and so measure them); a
// component draws its text with them and gives the box fields to its
// wrapping <view>. Text adds the paragraph-level fields; an editable field
// takes the font fields alone, since it lays its own lines out.
export interface FontProps {
  fontFamily?: FontFamily
  fontSize?: number
  lineHeight?: number
  fontStyle?: FontStyle
  fontWeight?: FontWeight
}

export interface TextLayoutProps extends LayoutProps, FontProps {
  textAlign?: TextAlign
  maxLines?: number
}

/** The layout of an editable text field: the box, plus the font its text is shaped in. */
export interface EditorLayoutProps extends LayoutProps, FontProps {}

/** What an editable text field asks of the platform's keyboard, read when the user starts to edit. */
export interface EditorKeyboardProps {
  /** What the keyboard capitalizes on its own. Default: the platform's, sentences for plain text. */
  capitalize?: TextInputHints["capitalize"]
  /** Whether the keyboard corrects, completes and suggests words. Off is a request: some keyboards still suggest. Default: the platform's, on for plain text. */
  autocorrect?: boolean
}

// The keys of FontProps, and with them the paragraph-level fields of
// TextLayoutProps, for splitting a layout object into what the text node
// takes and what the box takes.
const FONT_KEYS: readonly string[] = ["fontFamily", "fontSize", "lineHeight", "fontStyle", "fontWeight"]
const TEXT_KEYS: readonly string[] = [...FONT_KEYS, "textAlign", "maxLines"]

/**
 * Splits a layout object into the fields the text node takes (the font, plus
 * `textAlign`/`maxLines` when `paragraph`) and the fields that stay on the
 * box <view>. Reactive like any props read when called in a tracked scope.
 */
export function splitTextLayout(
  layout: LayoutProps | undefined,
  paragraph = false,
): { text: Record<string, unknown>; box: LayoutProps } {
  let text: Record<string, unknown> = {}
  let box: Record<string, unknown> = {}
  if (!layout) return { text, box }
  let keys = paragraph ? TEXT_KEYS : FONT_KEYS
  for (let key in layout) {
    let value = (layout as Record<string, unknown>)[key]
    if (keys.includes(key)) text[key] = value
    else box[key] = value
  }
  return { text, box: box as LayoutProps }
}
