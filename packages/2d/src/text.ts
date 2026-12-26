// Text runs in a sprite layer: a string drawn as one group of glyph
// sprites, one per glyph, from a sprite font's atlas (an outlined glyph has
// a second record under all the run's letters, see SpriteLayer._outline). The engine shapes
// the text (kerning is its own), `layoutText` places the glyphs, and each
// becomes an ordinary sprite under the run's group - so camera, tint,
// `orderBy`, picking, transitions and bubbled pointer events already work,
// and a run moves as one handle. A glyph whose cell is not in the atlas
// yet is a hidden sprite at the right place; the font re-frames the run
// when the cell lands (or every run when the cells moved: the engine's
// `moves`, a growth or an eviction repack, not a size change).
//
// A run holds the glyphs it draws (flux:font holdGlyphs, through the
// font): at its cap the engine evicts only cells nobody holds, so a live
// run's glyphs stay. Every placing holds the new set before it releases
// the old; destroying the run or its group (directly, with an enclosing
// group, or with the layer) releases the rest at once.
//
// The node layer only: a run is a group. Three verbs like the sprites':
// addText, setText (re-laid out, the sprite pool reused), and the shared
// destroy.
// A setText that changes only the paint (tint, outline, renderOrder)
// re-writes the glyph sprites without shaping: a fade is sprite writes,
// not an engine call per frame.
import { addGroup, addSprite, destroy, setGroup, setSprite } from "./layer.ts"
import type { Sprite, SpriteGroup, SpriteLayer } from "./layer.ts"
import type { SpriteFont } from "./font.ts"
import { layoutText } from "./text-layout.ts"
import type { GlyphPlacement, TextAlign, TextAnchor, TextAnchorY, TextLayout } from "./text-layout.ts"

/** A run's outline: its colour, RGBA 0..1, and its width in layer pixels. */
export type TextOutline = { color: [number, number, number, number]; width: number }

/** The run's own fields: what `addText` takes beyond the group's pose and
 * what `setText` changes (re-laying the run out). */
export type TextStyle = {
  text: string
  /** Pixels per em, layer pixels; default the font's `fontSize`. 0 draws nothing; a negative or non-finite size (NaN, Infinity) throws. */
  fontSize?: number
  /** Baseline to baseline in layer pixels; default each line's own box. */
  lineHeight?: number
  /** Extra advance after every character, layer pixels (CSS letter-spacing); default the font's. */
  letterSpacing?: number
  /** Wrap at this width; unset, only `\n` breaks. */
  maxWidth?: number
  /** Line alignment inside the run's width (default "left"). */
  align?: TextAlign
  /** Where the run's x sits on its lines (default "start"). */
  anchorX?: TextAnchor
  /** Where the run's y sits on its box (default "top"). */
  anchorY?: TextAnchorY
  /** The fill, RGBA 0..1 (default opaque white). */
  tint?: [number, number, number, number]
  /**
   * A line around the letters (null for none), a `<text>`'s `outline`:
   * `width` is in layer pixels, the units of `fontSize`, all of it outside
   * the letter's edge, and `color` is RGBA 0..1. It never shows through its
   * letter, and `tint`'s alpha does not fade it: a tint of alpha 0 leaves
   * the outline alone. Needs an "msdf" font; throws on a "mask" one, on a
   * width past the room its cells have (`maxOutline`), and on a layer whose
   * material blends other than "alpha" or "add".
   */
  outline?: TextOutline | null
  /** The draw-order key of every glyph (see SpriteOptions.renderOrder). */
  renderOrder?: number
}

/** The run's pose: the group's. */
export type TextPose = {
  x?: number
  y?: number
  /** Radians, clockwise, about the anchor point. */
  rotation?: number
  visible?: boolean
}

export type AddTextOptions = TextStyle &
  TextPose & {
    font: SpriteFont
    /** Mount under this group (null = the layer root). */
    parent?: SpriteGroup | null
  }

export type TextRun = {
  readonly layer: SpriteLayer
  readonly font: SpriteFont
  /** The run's group: its pose, and where glyph pointer events bubble. */
  readonly group: SpriteGroup
  /** The glyph sprites, in text order (one per glyph; a whitespace glyph
   * has none). */
  readonly sprites: readonly Sprite[]
  /** The run's box in layer pixels at the current style. */
  readonly width: number
  readonly height: number
  /** The first baseline below the box's top. */
  readonly ascent: number
  /** Line count. */
  readonly lines: number
  readonly text: string
  _style: TextStyle
  _layout: TextLayout
  /** Glyphs with no cell yet, ids per face index: what a landing
   * re-frames. */
  _pending: Set<number>[]
  /** The (face, id) pairs the run holds on its font, deduplicated. */
  _held: { faces: Uint16Array; ids: Uint16Array }
  _reframe(moved: boolean, arrived: ReadonlyArray<ReadonlySet<number> | undefined>): void
  /** Leave the font, release the glyphs held and drop the glyph handles:
   * destroy's text half, the group going separately. */
  _release(): void
}

/** The internal mutable view (the readonly fields are the public face). */
type RunState = { -readonly [K in keyof TextRun]: TextRun[K] } & { sprites: Sprite[] }

/** Add a run to a node layer, drawn from `font`'s atlas, which the layer
 * must declare. Returns the run; its group carries the pose. */
export function addText(layer: SpriteLayer, opts: AddTextOptions): TextRun {
  let { font, parent, x, y, rotation, visible, ...style } = opts
  if (!layer.atlases.includes(font.atlas)) {
    throw new Error("addText: the layer does not declare the font's atlas; create it with the atlas in its list")
  }
  let group = addGroup(layer, { x, y, rotation, visible, parent })
  let run: RunState = {
    layer,
    font,
    group,
    sprites: [],
    width: 0,
    height: 0,
    ascent: 0,
    lines: 0,
    text: style.text,
    _style: style,
    _layout: { glyphs: [], lines: [], width: 0, height: 0, ascent: 0 },
    _pending: [],
    _held: { faces: new Uint16Array(0), ids: new Uint16Array(0) },
    _reframe(moved, arrived) {
      // The group is gone: its teardown released the run already
      // (`_onDestroy`); a guard, so a dead run never re-places.
      if (group.layer === null) {
        run._release()
        return
      }
      let hit = run._pending.some((ids, face) => {
        let landed = arrived[face]
        return landed !== undefined && [...ids].some(id => landed.has(id))
      })
      if (!moved && !hit) return
      place(run)
    },
    _release() {
      group._onDestroy = null
      font._listeners.delete(run)
      font._release(run._held.faces, run._held.ids)
      run._held = { faces: new Uint16Array(0), ids: new Uint16Array(0) }
      run.sprites = []
    },
  }
  // The group's death, however it comes, releases the run at once.
  group._onDestroy = () => run._release()
  relayout(run, style)
  font._listeners.add(run)
  return run
}

/** Change a run: the style fields re-lay it out (the sprite pool is
 * reused), the pose fields move its group. Absent keys keep values, and so
 * does a key passed with its current value; a change to only tint,
 * outline or renderOrder re-writes the glyph sprites without shaping. */
export function setText(run: TextRun, opts: Partial<TextStyle> & TextPose): void {
  let state = run as RunState
  if (state.group.layer === null) return
  let { x, y, rotation, visible, ...style } = opts
  if (x !== undefined || y !== undefined || rotation !== undefined || visible !== undefined) {
    setGroup(state.group, { x, y, rotation, visible })
  }
  // Compare by value, not by presence: a component effect passes every
  // style key on any change, and only a key that differs costs anything.
  let current = state._style
  let next: TextStyle = { ...current }
  let reshape = false
  let repaint = false
  for (let k of Object.keys(style) as (keyof TextStyle)[]) {
    let value = style[k]
    if (value === undefined || sameStyleValue(k, value, current[k])) continue
    ;(next as Record<string, unknown>)[k] = value
    if (PAINT_KEYS.has(k)) repaint = true
    else reshape = true
  }
  if (reshape) relayout(state, next)
  else if (repaint) {
    checkStyle(state, next)
    state._style = next
    paint(state)
  }
}

// The style keys that change only how a glyph sprite is drawn, never which
// glyphs or where: every other key re-shapes.
const PAINT_KEYS: ReadonlySet<keyof TextStyle> = new Set<keyof TextStyle>(["tint", "outline", "renderOrder"])

// Equal as a style value: tint by channel, outline by colour and width,
// the rest by identity.
function sameStyleValue(key: keyof TextStyle, a: unknown, b: unknown): boolean {
  if (a === b) return true
  if (key === "tint" && Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((c, i) => c === b[i])
  if (key === "outline" && a != null && b != null) {
    let { color: ca, width: wa } = a as NonNullable<TextStyle["outline"]>
    let { color: cb, width: wb } = b as NonNullable<TextStyle["outline"]>
    return wa === wb && ca.length === cb.length && ca.every((c, i) => c === cb[i])
  }
  return false
}


// Shape, break and place: the layout from the style, then the sprites.
function relayout(run: RunState, style: TextStyle): void {
  checkStyle(run, style)
  run._style = style
  run.text = style.text
  let fontSize = style.fontSize ?? run.font.fontSize
  let prepared = run.font.prepare(style.text, { fontSize, lineHeight: 0, letterSpacing: style.letterSpacing })
  run._layout = layoutText(prepared, {
    maxWidth: style.maxWidth,
    align: style.align,
    anchorX: style.anchorX,
    anchorY: style.anchorY,
    lineHeight: style.lineHeight,
  })
  run.width = run._layout.width
  run.height = run._layout.height
  run.ascent = run._layout.ascent
  run.lines = run._layout.lines.length
  place(run)
}

// The paint fields of the run's style, as every glyph sprite takes them.
function paintOf(style: TextStyle) {
  return { tint: style.tint ?? [1, 1, 1, 1], renderOrder: style.renderOrder ?? 0 }
}

// What a sprite without an outline holds: a width of 0 draws none.
const NO_OUTLINE: TextOutline = { color: [0, 0, 0, 0], width: 0 }

// Write the glyphs' outline from the style (none clears it).
function writeOutline(run: RunState): void {
  let { color, width } = run._style.outline ?? NO_OUTLINE
  run.layer._outline(run.sprites, color, width)
}

// Re-paint the glyph sprites in place: the layout, the pool and the
// pending cells all stand, only tint, outline and order are written.
function paint(run: RunState): void {
  let { tint, renderOrder } = paintOf(run._style)
  for (let sprite of run.sprites) setSprite(sprite, { tint, renderOrder })
  writeOutline(run)
}

// Write every glyph sprite from the layout and the font's cells: a cell
// the atlas lacks leaves its sprite hidden and asks the font for it.
function place(run: RunState): void {
  let { font, layer, group } = run
  let style = run._style
  let fontSize = style.fontSize ?? font.fontSize
  // Cells are made at `font.size` texels per em; the run draws at fontSize.
  let scale = fontSize / font.size
  let { tint, renderOrder } = paintOf(style)
  let placements = run._layout.glyphs
  run._pending = []
  let missing: [number, number][] = []
  // The pool: reuse sprites in order, add what is short, drop the rest.
  let sprites = run.sprites
  let used = 0
  for (let p of placements) {
    let glyph = font.glyph(p.face, p.id)
    // A run at fontSize 0 draws nothing, so it asks for no cell.
    if (glyph === null && scale > 0) {
      ;(run._pending[p.face] ??= new Set()).add(p.id)
      missing.push([p.face, p.id])
    }
    // A glyph with no cell yet, or an empty one (a space), or any glyph at
    // fontSize 0, draws nothing: its sprite stays hidden at a point, so a
    // landing cell re-frames in place.
    let drawn = scale > 0 && glyph !== null && glyph.width > 0 && glyph.height > 0
    let w = drawn ? glyph!.width * scale : 0
    let h = drawn ? glyph!.height * scale : 0
    let left = p.x + (drawn ? glyph!.left * scale : 0)
    let top = p.y - (drawn ? glyph!.top * scale : 0)
    let fields = {
      // By world y a run sorts as one, at its group's place: every glyph
      // stands there, and its anchor puts the box where the letter goes.
      ...(layer._byY
        ? { x: 0, y: 0, anchorX: drawn ? -left / w : null, anchorY: drawn ? -top / h : null }
        : { x: left + w / 2, y: top + h / 2 }),
      w,
      h,
      frame: drawn ? glyph!.frame : undefined,
      tint,
      renderOrder,
      visible: drawn,
    }
    let sprite = sprites[used]
    if (sprite === undefined) {
      sprite = addSprite(layer, { ...fields, parent: group })
      sprites.push(sprite)
    } else {
      setSprite(sprite, fields)
    }
    used++
  }
  for (let i = used; i < sprites.length; i++) destroy(sprites[i]!)
  sprites.length = used
  writeOutline(run)
  hold(run)
  if (missing.length > 0) font.request(missing)
}

// The id range a pair key leaves per face: every glyph id is below it.
const PAIR_STRIDE = 0x10000

// Hold the run's glyphs on its font: the new set first, then release the
// old, so a glyph in both never drops to no hold in between.
function hold(run: RunState): void {
  let seen = new Set<number>()
  let faces: number[] = []
  let ids: number[] = []
  for (let p of run._layout.glyphs) {
    // A face index and a glyph id are both under 65536: one number a pair.
    let pair = p.face * PAIR_STRIDE + p.id
    if (seen.has(pair)) continue
    seen.add(pair)
    faces.push(p.face)
    ids.push(p.id)
  }
  let held = { faces: Uint16Array.from(faces), ids: Uint16Array.from(ids) }
  run.font._hold(held.faces, held.ids)
  run.font._release(run._held.faces, run._held.ids)
  run._held = held
}

/** The widest outline a run of `font` at `fontSize` can wear, in layer
 * pixels: a distance field knows the distance to the edge up to half its
 * range, so past that there is no edge to draw (and the last half screen
 * pixel holds the outer edge's own ramp). 0 for a mask font, whose
 * cells hold no distances. */
export function maxOutline(font: SpriteFont, fontSize: number = font.fontSize): number {
  return font.atlas.sdf === undefined ? 0 : ((font.atlas.sdf.range / 2) * fontSize) / font.size
}

function checkStyle({ font, layer }: TextRun, style: TextStyle): void {
  if (typeof style.text !== "string") throw new Error(`text: text must be a string, got ${typeof style.text}`)
  if (style.fontSize !== undefined && !(style.fontSize >= 0 && Number.isFinite(style.fontSize))) {
    throw new Error(`text: fontSize must be a non-negative number, got ${style.fontSize}`)
  }
  if (style.outline != null) {
    let { color, width } = style.outline
    if (!(Array.isArray(color) && color.length === 4 && color.every(c => c >= 0 && c <= 1))) {
      throw new Error(`text: outline.color must be [r, g, b, a] in 0..1, got ${JSON.stringify(color)}`)
    }
    if (!(width >= 0 && Number.isFinite(width))) throw new Error(`text: outline.width must be >= 0, got ${width}`)
    if (width > 0) {
      if (font.atlas.sdf === undefined) throw new Error(`text: an outline needs a font with "msdf" cells; this one has "mask" cells`)
      let { blend } = layer.material
      if (blend !== "alpha" && blend !== "add") {
        throw new Error(`text: an outline needs a layer whose material blends "alpha" or "add"; this one blends "${blend}"`)
      }
      let fontSize = style.fontSize ?? font.fontSize
      let max = maxOutline(font, fontSize)
      // A run at fontSize 0 draws nothing, its outline neither.
      if (fontSize > 0 && width > max) {
        throw new Error(
          `text: outline.width ${width} is past the font's distance range: at most ${max.toFixed(2)} at fontSize ${fontSize}; ` +
            `create the font with a larger \`range\` for a wider outline`,
        )
      }
    }
  }
  if (style.tint !== undefined && !(style.tint.length === 4 && style.tint.every(c => c >= 0 && c <= 1))) {
    throw new Error(`text: tint must be [r, g, b, a] in 0..1, got ${JSON.stringify(style.tint)}`)
  }
}

export type { GlyphPlacement }
