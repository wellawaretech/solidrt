// The glyph engine (gui-enabled runtime only): a registered font shaped on
// the runtime's own shaper, its glyphs rasterized into an atlas texture a
// consumer samples itself - the sprite layer's world-space text, a terminal
// grid, anything that draws glyph quads. `<text>` does not draw through
// this; it is the primitive beneath that for text the tree cannot carry.
//
// A font handle is one face (family, weight, style), the fallback faces
// the app names for it, and one atlas of one cell kind holding cells of
// those faces. Prepare text over it to get units whose glyphs are named and
// placed, ask for the cells of the glyphs you draw, then draw each glyph as
// a quad at its placement sampling the atlas rect. A glyph is a pair: glyph
// k of a prepared text is (`face[k]`, `id[k]`), the face an index into
// `fontAtlas(font).faces` and the id that face's own glyph id. Cells are
// made on a worker thread and land at a later frame: draw a glyph whose
// cell has not arrived as nothing at its advance, and re-read the cells
// when the promise resolves.
//
// The atlas grows up to `maxSide`, and there evicts the cells nobody holds.
// Hold the glyphs you draw from a placement you keep (`holdGlyphs`), and
// release them when you stop (`releaseGlyphs`). Every move of the cells, a
// growth or an eviction repack, bumps `fontAtlas(font).moves`: re-read
// every placement you keep when it changed.
//
// Matching `<text>`: a mask cell equals the cell a `<text>` makes when the
// face, the size in pixels per em, the weight, the stretch, the italic and
// the hinting match, at sub-pixel phase 0 and no stem darkening. The pixels
// on screen still differ on purpose: a `<text>` applies its coverage policy
// in its glyph pass, places glyphs at three sub-pixel phases unless its
// hinting is "full", and picks its hinting and darkening by display scale.

declare module "flux:font" {
  import type { TextureId } from "flux:gpu"
  import type { PreparedText } from "flux:rendertree"

  /** A created font, valid until {@link destroyFont}. */
  type FontId = number

  /**
   * The face a font shapes and rasterizes with: the same vocabulary as a
   * `<text>`'s font props (a role alias such as "sans", "serif" or "mono",
   * or a registered family name), but resolved exactly: an unknown family
   * throws at {@link createFont} where a `<text>` would fall back to sans.
   * A family of several files (an array in `solidrt.fonts`) gives the file
   * that `fontWeight`, `fontStyle` and `fontStretch` match, as a `<text>`
   * does.
   * `fontSize` is the size a "mask" atlas is made at and the default size
   * {@link prepareText} shapes at; an "msdf" atlas is size-independent.
   * A "mask" atlas needs a positive cell size (its `size` option, else
   * this `fontSize`): {@link createFont} throws at 0.
   */
  type FontFace = {
    fontFamily?: "sans" | "serif" | "mono" | (string & {})
    fontSize?: number
    fontStyle?: "normal" | "italic"
    fontWeight?: 100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900
    /** Width as a percentage of normal (CSS font-stretch), on the font's width axis; default 100. */
    fontStretch?: number
    /** Extra advance after every character in pixels (CSS letter-spacing), what {@link prepareText} shapes with by default; default 0. */
    letterSpacing?: number
    /** Line height as a multiplier of the size, 0 for the font's own line. */
    lineHeight?: number
  }

  /** Options for {@link createFont}. */
  type FontAtlasOptions = {
    /**
     * What the atlas holds. "msdf" (default): multi-channel signed distance
     * fields at `size` texels per em, one cell for every zoom; the consumer
     * decodes the field in its shader (the sprite layer's text does).
     * "mask": coverage masks at the face's pixel size, premultiplied white,
     * drawn 1:1 as a plain texture - a terminal, a HUD at a fixed size.
     */
    cells?: "mask" | "msdf"
    /** Texels per em of the cells: the face's `fontSize` for a mask atlas, 48 for an msdf one. */
    size?: number
    /** msdf only: the distance range in texels (default 8), the room an outline has. */
    range?: number
    /** Keep a mip chain on the atlas texture: default true for msdf (sampled at every zoom), false for mask. */
    mipmap?: boolean
    /**
     * mask only: how the cells are hinted. "light" snaps baseline, x-height
     * and cap height to pixel rows (`true` means the same); "full" snaps
     * stems to whole pixels as well, which a grid of cells drawn at whole
     * pixels (a terminal) wants; false (default) keeps the outline as the
     * font draws it. An msdf atlas is never hinted.
     *
     * "full" rounds every stem on its own, so it suits outline fonts, not
     * pixel fonts: a font whose glyphs are pixel rectangles, drawn where a
     * font pixel is a fraction of a device pixel (1.6 px, say), gets each
     * row rounded to one pixel at the wider pitch and reads as dashes with
     * blank rows between. Draw a pixel font unhinted at a whole-pixel
     * scale instead.
     */
    hint?: boolean | "light" | "full"
    /** Debug label of the atlas texture. */
    label?: string
    /**
     * The largest side the atlas grows to, in texels: a positive integer,
     * clamped to the default, which is the device's texture size limit or
     * 65535, whichever is smaller. At this side the atlas evicts the cells
     * nobody holds (see {@link holdGlyphs}). Throws on a value that is not
     * a positive integer. {@link fontAtlas} reports the side in force as
     * `maxSide`.
     */
    maxSide?: number
    /**
     * The faces a character the font's own face lacks may be borrowed
     * from, tried in order: role aliases or registered family names, or
     * "registered" for the chain a `<text>` uses (the faces under an alias
     * first, then the rest, family by family in registration order, each
     * family's best match for the font's style first), fixed at creation.
     * A name gives its family's best match for the font's style. Default:
     * none, so a missing character is the face's missing glyph. Throws on a
     * name that is not registered, names the font's own face, or repeats a
     * face in the chain. {@link fontAtlas} reports the chain as `faces`.
     */
    fallback?: "registered" | string[]
  }

  /** The atlas of a font: its texture, its current size and what its cells are. */
  type FontAtlas = {
    texture: TextureId
    /** Current size in texels. The atlas grows as glyphs arrive, up to `maxSide`. A move of the cells is told by `moves`, not by the size: a repack keeps it. */
    width: number
    height: number
    /**
     * Grows on every move of the cells: a growth and an eviction repack
     * alike. A change means EVERY cell moved: re-read the placements you
     * keep with {@link glyphCells}. The size alone does not tell, a repack
     * keeps it.
     */
    moves: number
    /** The largest side the atlas grows to (the `maxSide` option, clamped). */
    maxSide: number
    cells: "mask" | "msdf"
    /** Texels per em the cells were made at. */
    size: number
    /** The face's size: what {@link prepareText} shapes at by default (the runtime's text default when the face named none). */
    fontSize: number
    /** msdf: the distance range in texels; 0 for a mask atlas. */
    range: number
    /** How the cells are hinted; "off" for an msdf atlas. */
    hint: "off" | "light" | "full"
    /**
     * Family names of the font's faces: `faces[0]` is the font's own face
     * as resolved, the rest its fallback chain in order. A prepared glyph's
     * `face` indexes this list. Two files of one family share a name, so
     * a name can be in the list more than once.
     */
    faces: string[]
  }

  /**
   * The cells of a list of glyphs as columns, entry `i` of each the cell of
   * glyph `i` of the list asked for (the caller holds its face and id):
   * `ready[i]` is 1 where the cell is in the atlas and 0 where it is not
   * (yet) or failed, every other column but `state` 0 then. `state[i]`
   * says where the cell stands: 0 absent (never asked for, or evicted
   * since: request it again), 1 ready (in the atlas), 2 pending (asked for,
   * not made yet: wait), 3 missing (nothing to make: no outline, such as a
   * color glyph, or an id the face does not have), 4 full (the atlas is at
   * `maxSide` and nothing in it could be evicted: every cell is held or
   * landed within the last frame; it reads absent again after the next
   * change of `moves`, and can be requested then), 5 stale (the runtime
   * replaced its registered fonts since the font was created: create it
   * again). `x`, `y`, `width` and `height` are where the cell sits in the
   * atlas, in texels; `left` and
   * `top` how it sits on the glyph, `left` texels right of the glyph origin
   * and `top` texels above the baseline. To draw a glyph placed at pen
   * (px, py) in a text prepared at `fontSize`, scale by
   * `s = fontSize / atlas.size` and put the cell's top-left at
   * `(px + left * s, py + ascent - top * s)`. Columns, not an object per
   * glyph, so a grid of thousands of cells is a handful of allocations.
   */
  type GlyphCells = {
    state: Uint8Array
    ready: Uint8Array
    x: Uint16Array
    y: Uint16Array
    width: Uint16Array
    height: Uint16Array
    left: Int32Array
    top: Int32Array
  }

  /** Options for {@link prepareText} over a font. */
  type FontPrepareOptions = {
    /** Pixels per em to shape at; default the face's `fontSize`. 0 shapes to nothing; a negative or non-finite size throws. */
    fontSize?: number
    /** Line height multiplier; default the face's. */
    lineHeight?: number
    /** Extra advance after every character in pixels, at `fontSize`; default the face's. */
    letterSpacing?: number
    /** Also report each unit's caret stops (one pass over the cluster map). */
    carets?: boolean
  }

  /**
   * A text shaped on a font: `flux:rendertree`'s `PreparedText` plus every
   * unit's glyphs in one table. Unit `i`'s glyphs are entries `first[i]`
   * to `first[i + 1]` (exclusive) of the other arrays (`first` has
   * `length + 1` entries). Glyph k is the pair (`face[k]`, `id[k]`): the
   * face an index into `fontAtlas(font).faces` (0 the font's own face, more
   * for a glyph borrowed from its fallback chain) and `id` that face's
   * glyph id (a cell of this font's atlas). Then the glyph origin `x`/`y`
   * from the unit's pen position (kerned, letter-spaced, y down) and the
   * pen `advance` it contributes, all in pixels at the shaping size. A
   * borrowed glyph's advance is its own face's; the line box (`ascent`,
   * `descent`) is the font's own face's. A character no face covers is
   * (0, 0), the font's own missing glyph.
   */
  type FontPreparedText = PreparedText & {
    glyphs: {
      first: Uint32Array
      face: Uint16Array
      id: Uint16Array
      x: Float32Array
      y: Float32Array
      advance: Float32Array
    }
  }

  /**
   * Create a font: one face and its fallback chain with an empty atlas.
   * Throws on an unknown family (no silent substitution), a bad
   * `fallback`, an unknown cells kind or a non-positive size. The atlas
   * texture exists from here, so a layer can declare it at creation and
   * draw from it as cells arrive.
   */
  function createFont(face?: FontFace, options?: FontAtlasOptions): FontId
  /**
   * Free the font and its atlas texture. Its queued cell work is
   * cancelled: only a chunk already being made finishes, and it lands as
   * nothing. Requests still pending on it reject.
   */
  function destroyFont(font: FontId): void
  /** The font's atlas as it is now. */
  function fontAtlas(font: FontId): FontAtlas
  /**
   * Shape `text` on the font (the runtime's own shaper): the units of
   * `flux:rendertree`'s prepareText, with their glyphs, for
   * app-side line breaking with `layoutNextLine` and glyph placement.
   * A character the font's face lacks is borrowed from the first face of
   * its fallback chain that covers it (`glyphs.face` says which), and is
   * the face's missing glyph (0, 0) when none does or the font has no
   * chain; whitespace and control characters the face lacks take the
   * space's advance. Throws when the runtime replaced its registered fonts
   * since the font was created (the app's fonts change with the app):
   * create the font again.
   */
  function prepareText(font: FontId, text: string, options?: FontPrepareOptions): FontPreparedText
  /**
   * Make the cells the atlas does not hold yet of the glyphs (`faces[i]`,
   * `glyphs[i]`) (the `face` and `id` columns of prepared units, or any
   * part of them), on the worker thread, in chunks of a few glyphs, so a
   * large request does not hold the thread whole and a
   * {@link destroyFont} cancels what is not made yet. Resolves once every
   * glyph is placed or has failed, with {@link GlyphCells} parallel to the pairs,
   * `ready` 0 for a failed one and `state` saying why: a glyph with no
   * outline (a color glyph, such as an emoji, from a face of the chain that
   * maps it; a character no face maps is (0, 0), the missing glyph, already
   * in {@link prepareText}) or an id the face does not have (missing), or
   * a full atlas (full). When the atlas is full at its `maxSide`, it evicts
   * the cells nobody holds and repacks (`moves` grows); a glyph fails as
   * full only when nothing can be evicted (every cell is held or landed
   * within the last frame). A full glyph is retried after the cells move:
   * wait for `moves` to change, then it reads absent and a new request
   * makes it again; a glyph refused before a later move reads absent in
   * the result, so request it again. Cells land per request: every glyph of a request
   * lands in the same frame, which settles it, so every move of the cells
   * (`moves`) is reported by a request settling in the same frame; re-read
   * placements then. A request holds its own glyphs
   * until it settles, so none of them is evicted before the promise
   * resolves. The request's hold ends when it settles: hold the ones you
   * keep drawing with {@link holdGlyphs}, at the latest in the `then`.
   * Work in flight: `settle` waits for it.
   * Rejects if the font is destroyed first. Throws on arrays of different
   * length, an entry that is not an integer in 0..65535, or a face index
   * outside `faces`. A Uint16Array (what {@link prepareText}'s columns are)
   * is read in place.
   */
  function requestGlyphs(font: FontId, faces: ArrayLike<number>, glyphs: ArrayLike<number>): Promise<GlyphCells>
  /**
   * The cells of the glyphs (`faces[i]`, `glyphs[i]`) as the atlas holds
   * them now, `ready` 0 for a glyph not (yet) in it. Throws as
   * {@link requestGlyphs}.
   */
  function glyphCells(font: FontId, faces: ArrayLike<number>, glyphs: ArrayLike<number>): GlyphCells
  /**
   * Hold the cells of the glyphs (`faces[i]`, `glyphs[i]`): a held cell is
   * never evicted. Holds are counted per glyph, so two holders release
   * twice. Hold what you draw from a placement you keep, and release it
   * when you stop drawing it; a glyph may be held before its cell lands.
   * A request holds its own glyphs until it settles. Throws as
   * {@link requestGlyphs}.
   */
  function holdGlyphs(font: FontId, faces: ArrayLike<number>, glyphs: ArrayLike<number>): void
  /**
   * Release one hold of each of the glyphs (`faces[i]`, `glyphs[i]`); a
   * cell with no hold left may be evicted when the atlas is full. A glyph
   * not held is ignored. Throws as {@link requestGlyphs}.
   */
  function releaseGlyphs(font: FontId, faces: ArrayLike<number>, glyphs: ArrayLike<number>): void
}
