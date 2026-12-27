// The render-tree bridge (gui-enabled runtime only): the low-level surface the
// renderer drives to build and mutate the native tree - create/insert/delete
// nodes, write properties, query layout, measure text. Displaying the built
// tree is the runner's concern ("sol:render" in lattice), not part of this
// module; requestFrame here only schedules a future frame.
//
// Every call that takes a node id (create, setRoot, insert, detach, destroy,
// setProperty, setEventInterest) throws `Node N not found` for an id that is
// not (or no longer) in the tree, with the tree untouched, and a create
// throws `Duplicate node id N` for an id already in it: a stale id is a
// script error, never a runtime abort.

declare module "flux:rendertree" {
  import type { TextureId } from "flux:gpu"
  /** Font options for {@link measureText} and {@link prepareText}. */
  export interface MeasureTextOptions {
    fontFamily?: "sans" | "serif" | "mono" | (string & {})
    /** Pixels per em. 0 measures as nothing (no advance, no line height); a negative or non-finite size throws. */
    fontSize?: number
    fontStyle?: "normal" | "italic"
    fontWeight?: 100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900
    /** Width as a percentage of normal (CSS font-stretch), on the font's width axis; default 100. */
    fontStretch?: number
    /** Extra advance after every character in pixels (CSS letter-spacing); default 0. */
    letterSpacing?: number
    lineHeight?: number
    /** measureText only. */
    maxLines?: number
    /** prepareText only: also report every unit's caret stops, {@link PreparedText.carets} (kerned per-glyph positions). */
    carets?: boolean
    /**
     * prepareText only: styled ranges over the text, in JS string offsets,
     * sorted and disjoint (text between them is in the base font). Each
     * overrides the font options it names. A wrap unit crossing a range
     * boundary comes back as one unit per range, the pieces after the
     * first `glue`d to it, and the result carries {@link PreparedText.run}.
     * Throws on an invalid range.
     */
    runs?: TextRunRange[]
  }

  /** One styled range for {@link MeasureTextOptions.runs}. */
  export interface TextRunRange {
    start: number
    end: number
    fontFamily?: "sans" | "serif" | "mono" | (string & {})
    /** Pixels per em. 0 measures as nothing; a negative or non-finite size throws. */
    fontSize?: number
    fontStyle?: "normal" | "italic"
    fontWeight?: 100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900
    fontStretch?: number
    letterSpacing?: number
    lineHeight?: number
  }

  /**
   * A text in one font, segmented into wrap units (a word plus its
   * trailing whitespace, or an empty unit at a blank line) and shaped once:
   * everything the engine knows about each unit, for app-side line
   * breaking. Plain data in columns: unit `i` is entry `i` of every
   * per-unit array, `length` of them, and layout is arithmetic over them
   * (`breakLines`, core's layoutNextLine, or a loop of your own).
   */
  export interface PreparedText {
    text: string
    /** The number of units. */
    length: number
    /** Offsets into `text` (JS string indexing), break characters included: the ranges tile the text. */
    start: Uint32Array
    end: Uint32Array
    /** Horizontal extent including trailing whitespace: what the next unit's pen position advances by. */
    advance: Float32Array
    /** Ink extent without trailing whitespace: what the unit needs at the end of a line. */
    width: Float32Array
    ascent: Float32Array
    descent: Float32Array
    /** 1 where the unit ends at a hard line break (newline). */
    hardBreak: Uint8Array
    /** 1 where the unit continues the one before it (it crossed a `runs` boundary): a line never breaks before it. */
    glue: Uint8Array
    /** With `runs`: the index into `runs` of the range each unit was shaped in, -1 for the base font. */
    run?: Int32Array
    /**
     * With `carets`: every unit's caret positions in one table. Unit `i`'s
     * are entries `first[i]` to `first[i + 1]` (exclusive) of `offset` and
     * `x`, one per grapheme cluster boundary from its start (x 0) to the
     * end of its shaped text (before any break characters), in order;
     * `first` has `length + 1` entries. `offset` is into `text`, `x` from
     * the unit's pen position. These are the runtime's own shaper's glyph
     * positions for the unit, kerning included, within a texel of what is
     * drawn and ending on the unit's drawn advance: for placing or
     * animating single glyphs, use them rather than measuring characters
     * one at a time with measureText, which sees no neighbors and drifts on
     * every kerning pair.
     */
    carets?: { first: Uint32Array, offset: Uint32Array, x: Float32Array }
  }

  /**
   * The lines of a {@link PreparedText} at one width, from
   * {@link breakLines}: line `i` is entry `i` of every array, `length` of
   * them, holding units `from[i]` to `to[i]` (exclusive). Its text is
   * `prepared.text.slice(prepared.start[from[i]], prepared.end[to[i] - 1])`
   * (break characters included).
   */
  export interface TextLines {
    length: number
    from: Uint32Array
    to: Uint32Array
    /** Each line's top: the heights of the lines before it, summed. */
    y: Float64Array
    /** Ink width: the units' advances plus the last unit's width, without its trailing whitespace. */
    width: Float32Array
    /** The baseline below the line's top: the line's highest ascent. */
    ascent: Float32Array
    /** The highest ascent plus the deepest descent on the line. */
    height: Float32Array
    /** 1 where the line ended at a hard break rather than by running out of width. */
    hardBreak: Uint8Array
    /** The lines' heights summed: where a block of them ends. */
    totalHeight: number
  }

  /** Options for {@link breakLines}. */
  export interface BreakLinesOptions {
    /** How lines are chosen beyond greedy fitting, as a `<text>`'s `textWrap`; default "wrap". */
    textWrap?: "wrap" | "balance" | "pretty"
    /**
     * The most lines "balance" balances at, as a `<text>`'s
     * `balanceMaxLines`: a positive integer, Infinity for no limit, null or
     * absent for the default 6. Past it the lines are the greedy ones, so
     * a result with more lines than the limit was not balanced. Any other
     * value throws a TypeError.
     */
    balanceMaxLines?: number | null
  }

  /** Create the window root node with the given id. */
  export function createRoot(id: number): void
  /**
   * Make `id`, an existing window node, the root again. Creating a window
   * takes the root over, so this is the way back to an earlier window without
   * recreating it (render()'s error boundary swapping the app's window back
   * in on reset). No-op for the current root.
   */
  export function setRoot(id: number): void
  /** Create a node of `kind` (the primitive element name) with the given id. Throws an `Error` for a name that is not an element. */
  export function createNode(id: number, kind: string): void
  /**
   * Insert `nodeId` under `parentId`, before `anchorId` if given (else appended).
   * Throws an `Error` when a laid-out node would land under a detached (d-*)
   * parent: a detached subtree is entirely detached. Throws `Node N not found`
   * for an id that is not (or no longer) in the tree. The tree is left
   * untouched either way.
   */
  export function insertNode(parentId: number, nodeId: number, anchorId?: number): void
  /**
   * Unlink `nodeId` from `parentId` but keep its subtree alive, so it can be
   * re-inserted elsewhere (a move). Mirrors DOM removeChild. Pair with
   * {@link destroyNode} once the node is confirmed dead. Divergence: a node
   * whose `transition` declares `exit` values stays linked and animates them
   * first; the unlink happens when the exit settles, and a re-insert before
   * then abandons it (moves never play removal animations). A node detached
   * while it rides an exit belongs to that exit no more: when the exit ends
   * it is unlinked, and freed only if it was destroyed meanwhile. When a
   * node is detached and when it is destroyed is @solidrt/core's node
   * lifetime contract (renderer.ts: mounted, or held by the reactive scope
   * that built it).
   */
  export function detachNode(parentId: number, nodeId: number): void
  /**
   * Free `nodeId` and its whole subtree. Call after {@link detachNode}. A
   * node mid-exit is freed when its exit animation settles instead. A
   * descendant detached from the subtree that still lingers in it for an
   * exit is not freed with it: it is unlinked, for its own destroy or a
   * re-insert. @solidrt/core destroys a node once it is detached and no
   * reactive scope holds it, and detaches a held descendant first.
   */
  export function destroyNode(nodeId: number): void
  /**
   * Write a single property on a node; `value` is marshalled per property.
   * `null`/`undefined` resets the property to its default (its value before
   * anything was set, per element kind; on a span, back to inheriting from
   * the paragraph). Content props (`text`, `d`) still require a value.
   * Throws an `Error` for an unknown
   * property name (message starts with "Unknown property") or a value that
   * does not decode; it never aborts the runtime. Core's renderer
   * warns-and-continues on the name-level rejections and rethrows value
   * errors.
   */
  export function setProperty(nodeId: number, name: string, value: unknown): void
  /**
   * Declare which deliveries the node's handlers want, as a bitmask
   * (move 1, down 2, up 4, enter 8, leave 16, wheel 32, cancel 64, resize
   * 128, scroll 256): the runtime skips building pointer events that would
   * reach no listener, and reports the size of the layout box and the
   * painted scroll offset ("nodeResize", "nodeScroll") for the nodes that
   * ask. Maintained by core's handler registry; apps do not call this
   * directly.
   */
  export function setEventInterest(nodeId: number, bits: number): void
  /**
   * IME behavior for a text session, mirroring SDL's text-input properties.
   * An unset knob keeps the OS default - notably capitalization defaults to
   * "sentences" for plain text, which identifier fields and terminals want
   * off. Read when the session starts.
   */
  export interface TextInputHints {
    /** Semantic input type, steering the keyboard layout and masking. */
    type?: "text" | "name" | "email" | "username" | "password" | "number" | "pin"
    capitalize?: "none" | "sentences" | "words" | "letters"
    autocorrect?: boolean
    multiline?: boolean
  }
  /** Enable or disable text-input capture / the on-screen keyboard. */
  export function setTextInputActive(active: boolean, hints?: TextInputHints): void
  /**
   * Enter or leave relative mouse mode (pointer lock): the cursor hides and
   * confines to the window, absolute pointer positions freeze, and mouse
   * motion keeps reporting through movementX/movementY. The applied state
   * comes back on the sticky "pointerLock" bus event.
   */
  export function setPointerLock(locked: boolean): void
  /** One image of a cursor frame: straight-alpha RGBA8, `width * height * 4` bytes. */
  export interface CursorImage {
    data: Uint8Array
    width: number
    height: number
  }
  /**
   * One frame of a cursor. `images[0]` is the 1x representation; the rest
   * are HiDPI alternates the platform picks by their size ratio to it (a
   * 64x64 alternate of a 32x32 base serves 2x displays). `duration` is the
   * frame's show time in milliseconds for an animated cursor (0 holds the
   * frame, ending a one-shot animation on it); a static cursor is one frame.
   */
  export interface CursorFrame {
    images: CursorImage[]
    duration: number
  }
  /**
   * Register an image cursor and return the handle an element's `cursor`
   * property takes. `hotX`/`hotY` is the click point in the 1x image's
   * pixels. Every frame must have the first frame's 1x size. Throws on an
   * empty, mismatched or out-of-bounds payload; a platform that cannot
   * create the cursor logs and shows the default shape for the handle.
   * Handles die with the engine; drop one earlier with `dropCursor`.
   */
  export function createCursor(frames: CursorFrame[], hotX: number, hotY: number): number
  /** Destroy a registered cursor; if it is showing, the default cursor returns. */
  export function dropCursor(id: number): void
  /** Request that a frame be rendered soon (coalesced by the demand-driven loop). */
  export function requestFrame(): void
  /**
   * Put the current tree on screen now (one frame). The direct draw path for
   * a flux + alloy app; requestFrame only schedules a future frame and leaves
   * the actual draw to the runner. When nothing changed since the last call
   * the retained frame is re-presented instead of laid out and painted again;
   * changed texture contents (uploads, camera frames) still show either way.
   */
  export function render(): void
  /**
   * Measure the rendered size of `text` under the given font options, without
   * adding it to the tree.
   */
  export function measureText(text: string, options?: MeasureTextOptions): { width: number, height: number }
  /**
   * Segment `text` into wrap units and shape each in the given font (through
   * the shared word cache, so a text already drawn or prepared costs no
   * shaping), for app-side line breaking - text into a shape, around an
   * obstacle, across columns, fitted by size, per glyph; see layoutNextLine
   * in @solidrt/core. `runs` restyle ranges, `carets` adds caret stops;
   * `maxLines` is ignored. A word costs its shaping once while the cache
   * holds it (a long document's whole vocabulary fits); a long text's
   * first prepare is that shaping for every distinct word, on the order of
   * 10 microseconds a word on a desktop and 30 on a phone.
   */
  export function prepareText(text: string, options?: MeasureTextOptions): PreparedText
  /**
   * The lines `prepared` breaks into at `width`: the `<text>` breaker
   * itself, run natively over the prepared columns in one call, so every
   * break lands where a `<text>` of the same words would (greedy: units go
   * on while their ink fits; a hard break ends a line; a unit wider than
   * `width` goes on a line of its own and overflows), and `textWrap`
   * balances (up to `balanceMaxLines` lines) or rescues a lone last word
   * as a `<text>` does. `width` is in the prepared text's pixels, Infinity
   * for hard breaks only; throws on a
   * negative or NaN width or on columns that disagree with `length`.
   * Any PreparedText-shaped columns break, not only prepareText's own.
   */
  export function breakLines(prepared: PreparedText, width: number, options?: BreakLinesOptions): TextLines
  /**
   * One font to warm for {@link warmText}: a font (family, size, weight,
   * style) as a `<text>` names it, and optionally a string the app will
   * draw in it.
   */
  export type WarmTextEntry = MeasureTextOptions & { text?: string }
  /**
   * Make glyph cells ahead of their first use, on the engine's worker
   * thread: the type scale an app draws its screens in, called at startup
   * under the splash, so a first paint in any of them does not stop to
   * make them. A cell a text needs that is not in the atlas is made in
   * that frame, so text never draws with glyphs missing; warming only
   * moves that work ahead of time. Each entry names a font as a `<text>`
   * would (`lineHeight`, `maxLines`, `carets` and `runs` are ignored) and
   * warms its printable ASCII; an entry with a `text` also warms the
   * glyphs that string shapes to in the font, a ligature, a curly quote or
   * a letter beyond ASCII included, on whichever face covers it. Anything
   * else is made at first use.
   */
  export function warmText(entries: WarmTextEntry[]): void
  /** How every text is rendered, for {@link setTextRendering}. */
  export interface TextRenderingOptions {
    /**
     * How a glyph's coverage becomes color: "naive" takes it as is;
     * "linearLight", "polarityRemap" and "polarityLinear" remap it by
     * `gamma` for light text on a dark ground; "directWrite" applies
     * DirectWrite's contrast boost (`contrast`) and gamma alpha correction
     * (`gamma`, 1.0 to 2.2).
     */
    coverage?: "naive" | "linearLight" | "polarityRemap" | "polarityLinear" | "directWrite"
    /** The exponent of the remaps, or the DirectWrite gamma; positive. */
    gamma?: number
    /** The DirectWrite mode's enhanced contrast; positive, 1 is its default. */
    contrast?: number
    /**
     * Stem darkening of every glyph in em per side, at any display scale;
     * null restores the default (a low-DPI strength below 2x, none above).
     */
    darken?: number | null
    /**
     * How glyph cells are hinted, at any display scale: "light" (the
     * autohinter's light mode: baseline, x-height and cap height snap to
     * pixel rows, stems and advances untouched; `true` means the same),
     * "full" (stems snap to whole pixels as well, letterforms rounded per
     * size: a 1x screen read from a distance) or `false` (the outline as
     * the font draws it). null restores the default: light below 2x,
     * off above.
     *
     * "full" rounds every stem on its own, so it suits outline fonts, not
     * pixel fonts: a font whose glyphs are pixel rectangles, drawn where a
     * font pixel is a fraction of a device pixel, gets each row rounded to
     * one pixel at the wider pitch and reads as dashes with blank rows
     * between. Draw a pixel font unhinted at a whole-pixel scale instead.
     */
    hint?: boolean | "light" | "full" | null
  }
  /**
   * Change how every text is rendered. Each option given replaces its part
   * of the current policy and the rest stays; every text redraws at the
   * next frame. The defaults are what an app that says nothing gets; this
   * is the knob for judging a policy by eye on a running app. Throws a
   * TypeError on an unknown mode or an invalid number. Prefer the
   * @solidrt/core `setTextRendering`, which also takes null (every app
   * option dropped) and reports the `source`.
   */
  export function setTextRendering(options: TextRenderingOptions): void
  /** The text rendering policy as it stands, resolved for this display: what {@link textRendering} returns. */
  export interface TextRenderingPolicy {
    coverage: "naive" | "linearLight" | "polarityRemap" | "polarityLinear" | "directWrite"
    gamma: number
    contrast: number
    /** The stem darkening in effect on this display, em per side. */
    darken: number
    /** The hinting in effect on this display. */
    hint: false | "light" | "full"
  }
  /**
   * The current text rendering policy, resolved for this display: a
   * `darken` or `hint` left at its default reads as the value the display
   * scale gives it, so a settings screen shows what is in effect, and
   * setting the result back changes nothing on this display.
   */
  export function textRendering(): TextRenderingPolicy
  /**
   * The node's bounding box from the most recent layout, relative to its
   * nearest positioning context (an ancestor with an explicit
   * `position="relative"`, falling back to the window), or `null` if it has no
   * layout or has not been laid out yet. Transforms anywhere in the chain
   * compose fully; the box is the axis-aligned bounds of the transformed quad.
   */
  export function getBoundingBox(id: number): { x: number, y: number, width: number, height: number } | null
  /**
   * Like getBoundingBox, but always window-relative (getBoundingClientRect
   * semantics), for comparing against pointer event coordinates.
   */
  export function getBoundingBoxViewport(id: number): { x: number, y: number, width: number, height: number } | null
  /**
   * The node's laid-out box in its parent's frame: layout output before any
   * transform composes (DOM offsetLeft/offsetTop/offsetWidth/offsetHeight
   * semantics). The untransformed companion to getBoundingBox: pointer events
   * report local coordinates in this box's units, whatever designSize fits or
   * transforms sit on the ancestor chain. Null for detached nodes and before
   * the first layout.
   */
  export function getLayoutBox(id: number): { x: number, y: number, width: number, height: number } | null
  /**
   * The scroll offset a view is painted at now: the animated value while a
   * scrollX/scrollY transition runs. The tracks step inside the frame,
   * after its callbacks: before that step the value is the last frame's,
   * from the postLayout hook on it is this frame's. Null for an id that is
   * not in the tree and for a node that is not a view.
   */
  export function getScrollOffset(id: number): { x: number, y: number } | null
  /**
   * Moves a view's scroll offset by a delta together with the motion it is
   * in: a running scrollX/scrollY track keeps its elapsed time and velocity,
   * its destination and the value of a write held by `delay` move along. For
   * a correction when content ahead of the viewport changed size. Only the
   * destination stops at 0: an offset in motion that is shifted past the start
   * is painted there until it arrives. A shift by 0 changes nothing and
   * answers all the same. Returns the new destination: writing it to
   * scrollX/scrollY changes nothing, because a write of the value a property
   * is already on its way to leaves its motion alone. Null for an id that is
   * not in the tree and for a node that is not a view. A delta that is not
   * finite throws a TypeError.
   */
  export function shiftScroll(id: number, dx: number, dy: number): { x: number, y: number } | null
  /**
   * Has the next layout pass solve the node again though nothing about it
   * changed. Called in the postLayout hook it gives the frame one more round
   * of the hook, up to the runtime's bound, for a handler that has to see
   * the layout once more. Does nothing for an id that is not in the tree.
   */
  export function requestLayout(id: number): void
  /**
   * The rate the node's native motion runs at: its `timeScale` property,
   * else the nearest declaring ancestor's, else 1 (in a removed subtree on
   * its way out, the rate of the live parent it leaves from). What JS
   * motion in the subtree multiplies its own frame step by. Null for an id
   * that is not (or no longer) in the tree. `timeScale` itself is written
   * with setProperty: a number >= 0 or null; anything else throws a
   * TypeError (`<view>: timeScale must be a finite number >= 0, or null;
   * got <v>`).
   */
  export function timeRate(id: number): number | null
  /**
   * The texture id of a snapshot repaint boundary's retained rasterization
   * (its subtree's pixels at display scale, premultiplied, top-left origin,
   * cropped to the layout box). Allocated on the first call and stable for
   * the node's lifetime; it is re-pointed at the current pixels after every
   * rasterization, so consumers never rebind. Before the first paint the id
   * has no pixels yet (a `<texture>` measures 0x0, a shader pass skips the
   * binding). Owned by the boundary: `destroyTexture` on it throws, and an
   * unmounted boundary releases it through the deferred-destroy path. Throws
   * if the node is not a snapshot boundary.
   */
  export function snapshotTexture(id: number): TextureId
  /**
   * Parses a CSS color string (hex, rgb()/rgba(), hsl()/hsla(), hwb(),
   * named colors) into packed 0xRRGGBBAA form (which the color property
   * also accepts alongside plain CSS strings). Throws on an invalid string.
   */
  export function parseColor(color: string): number
  /**
   * Mixes two CSS colors in oklab; `t` is the fraction of `b` (0 = pure
   * `a`, 1 = pure `b`). Returns a hex string, with an alpha byte only when
   * the mix is translucent.
   */
  export function mixColors(a: string, b: string, t: number): string
  /** Perceived brightness of a CSS color, 0 (black) to 1 (white), YIQ-weighted. */
  export function brightness(color: string): number
}