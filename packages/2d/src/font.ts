// A sprite font: the runtime's glyph engine (`flux:font`) seen as an atlas
// a layer declares plus a frame per glyph. The engine shapes the text and
// makes the glyph cells on its worker thread; this keeps the cells as
// frames, asks for the ones a run needs, and re-frames the runs whose
// glyphs arrive - including every run when the atlas grew, which moves
// every cell (a growth is a size change of `font.atlas`). The font is a
// handle from the first call: its atlas texture exists at once, so a layer
// declares it at creation and draws from it as cells land, a label's
// unbaked glyphs drawing as nothing at the right advance until then.
//
// XNA's SpriteFont, PixiJS's BitmapFont: a font asset drawn as quads. Two
// cell kinds: "msdf" (the default, what a zooming label wants), one atlas
// sharp at every zoom with the layer's fragment stage decoding the field
// (`Atlas.sdf`), and "mask", coverage at the face's exact size for drawing
// 1:1. A glyph is a (face, id) pair: the face an index into the engine
// font's faces (its own face, then the fallback chain, `"registered"` by
// default: what a `<text>` borrows from), the id that face's glyph.
import { getOwner, onCleanup } from "@solidrt/core"
import { createFont, destroyFont, fontAtlas, glyphCells, prepareText, requestGlyphs } from "flux:font"
import type { FontAtlasOptions, FontFace, FontId, FontPreparedText, FontPrepareOptions, GlyphCells } from "flux:font"
import type { Atlas } from "./atlas.ts"
import type { Frame } from "./frames.ts"

/** The printable ASCII range, warmed up by default: what labels, counters
 * and HUD text are made of, so a run of them never waits for a cell. */
const ASCII_FIRST = 0x20
const ASCII_LAST = 0x7e

export type SpriteFontOptions = FontAtlasOptions & {
  /**
   * The characters to make cells for at creation (default printable
   * ASCII; `false` for none): a run drawn later from these never waits. A
   * run needing other glyphs makes them on demand and draws them when they
   * land (`ready` awaits that).
   */
  chars?: string | false
  /**
   * Where a character the face lacks is borrowed from (see flux:font
   * `fallback`): default "registered", the chain a `<text>` uses; `[]` for
   * none, so it draws as the face's missing glyph.
   */
  fallback?: FontAtlasOptions["fallback"]
  /** Skip the owner-scoped auto-free (the core createTexture contract). */
  autoFree?: boolean
}

/** One glyph as the atlas holds it: its frame, its cell size in texels
 * and where the cell sits on the glyph (`left` right of the origin,
 * `top` above the baseline, texels). */
export type Glyph = {
  frame: Frame
  width: number
  height: number
  left: number
  top: number
}

/** What a text run registers with its font: the call that re-reads its
 * glyphs after cells landed or moved. `arrived` holds a set of glyph ids
 * per face index. */
export type FontListener = { _reframe(grew: boolean, arrived: ReadonlyArray<ReadonlySet<number> | undefined>): void }

export type SpriteFont = {
  /** The engine's handle. */
  readonly id: FontId
  /**
   * The atlas a layer declares (`createSpriteLayer([art, font.atlas])`):
   * one record for the font's life whose `width`/`height` change in place
   * as the atlas grows, `sdf` set for msdf cells.
   */
  readonly atlas: Atlas
  /** Texels per em the cells were made at: a glyph drawn at `fontSize`
   * scales its cell by `fontSize / size`. */
  readonly size: number
  /** The face's size: what `prepare` shapes at when the call names none. */
  readonly fontSize: number
  /** Shape `text` on the engine (see flux:font prepareText): every unit
   * carries its glyphs, for `layoutText`. */
  prepare(text: string, options?: FontPrepareOptions): FontPreparedText
  /** The glyph's frame and placement (`face` an index into the font's
   * faces, `id` that face's glyph, as a prepared text names them), or null
   * while its cell is not in the atlas (request it with `request`). */
  glyph(face: number, id: number): Glyph | null
  /** Ask for the cells of the (face, id) `pairs` the atlas lacks; they
   * land at a later frame and every listening run is re-framed. */
  request(pairs: Iterable<readonly [face: number, id: number]>): void
  /** Resolves once no cells are in the making: the font is drawable as
   * asked. */
  ready(): Promise<void>
  /** Free the engine font and its atlas texture; runs over it must be
   * gone. */
  dispose(): void
  /** Internal: the runs to re-frame when cells land. */
  _listeners: Set<FontListener>
}

/**
 * Create a sprite font over a registered face (a role alias such as
 * "sans" or a registered family, the weight and style, and the size a
 * mask atlas is made at and text shapes at by default). Printable ASCII
 * is made right away; `ready()` tells when. Freed with the owning
 * reactive scope like a texture (opt out with `{ autoFree: false }`).
 */
export function createSpriteFont(face: FontFace, opts?: SpriteFontOptions): SpriteFont {
  let { chars, autoFree, ...atlasOptions } = opts ?? {}
  let id = createFont(face, { cells: "msdf", ...atlasOptions, fallback: atlasOptions.fallback ?? "registered" })
  let info = fontAtlas(id)
  let atlas: Atlas = { texture: info.texture, width: info.width, height: info.height }
  if (info.cells === "msdf") atlas.sdf = { range: info.range }
  // Per face index: the glyphs in the atlas, and the ids asked for.
  let glyphs: Map<number, Glyph>[] = info.faces.map(() => new Map())
  let known: Set<number>[] = info.faces.map(() => new Set())
  // Requests in flight, and who waits for all of them to land.
  let inFlight = 0
  let waiting: (() => void)[] = []
  let disposed = false

  // Entry `i` of the engine's cell columns as a glyph.
  let toGlyph = (cells: GlyphCells, i: number): Glyph => {
    let x = cells.x[i]!
    let y = cells.y[i]!
    let width = cells.width[i]!
    let height = cells.height[i]!
    return {
      frame: {
        texture: atlas.texture,
        u0: x / atlas.width,
        v0: y / atlas.height,
        u1: (x + width) / atlas.width,
        v1: (y + height) / atlas.height,
      },
      width,
      height,
      left: cells.left[i]!,
      top: cells.top[i]!,
    }
  }

  // Record the ready entries of `cells`, parallel to the pairs.
  let record = (faces: Uint16Array, ids: Uint16Array, cells: GlyphCells) => {
    for (let i = 0; i < ids.length; i++) {
      // A failed glyph stays absent: drawn as nothing at its advance.
      if (cells.ready[i]) glyphs[faces[i]!]!.set(ids[i]!, toGlyph(cells, i))
    }
  }

  // Cells landed: take the atlas's size (a change means every cell moved
  // and every frame is re-cut), record the arrivals, tell the runs.
  let landed = (faces: Uint16Array, ids: Uint16Array, cells: GlyphCells) => {
    if (disposed) return
    let now = fontAtlas(id)
    let grew = now.width !== atlas.width || now.height !== atlas.height
    atlas.width = now.width
    atlas.height = now.height
    let arrived: Set<number>[] = []
    if (grew) {
      let allFaces: number[] = []
      let allIds: number[] = []
      known.forEach((set, f) => {
        for (let g of set) {
          allFaces.push(f)
          allIds.push(g)
        }
      })
      for (let map of glyphs) map.clear()
      // Uint16Array columns: the engine reads them in place.
      let faceColumn = Uint16Array.from(allFaces)
      let idColumn = Uint16Array.from(allIds)
      record(faceColumn, idColumn, glyphCells(id, faceColumn, idColumn))
    }
    record(faces, ids, cells)
    faces.forEach((f, i) => (arrived[f] ??= new Set()).add(ids[i]!))
    for (let listener of font._listeners) listener._reframe(grew, arrived)
  }

  let font: SpriteFont = {
    id,
    atlas,
    size: info.size,
    fontSize: info.fontSize,
    _listeners: new Set(),
    prepare(text, options) {
      if (disposed) throw new Error("prepare: the sprite font is disposed")
      return prepareText(id, text, options)
    },
    glyph(face, glyph) {
      return glyphs[face]?.get(glyph) ?? null
    },
    request(pairs) {
      if (disposed) return
      let faces: number[] = []
      let missing: number[] = []
      for (let [face, glyph] of pairs) {
        let set = known[face]
        if (set === undefined) throw new Error(`request: face ${face} is not one of the font's ${known.length} faces`)
        if (!set.has(glyph)) {
          set.add(glyph)
          faces.push(face)
          missing.push(glyph)
        }
      }
      if (missing.length === 0) return
      inFlight++
      // Uint16Array columns: the engine reads them in place.
      let faceColumn = Uint16Array.from(faces)
      let idColumn = Uint16Array.from(missing)
      requestGlyphs(id, faceColumn, idColumn)
        .then(cells => landed(faceColumn, idColumn, cells))
        .catch(error => console.warn(`[2d] glyph request failed: ${error}`))
        .finally(() => {
          inFlight--
          if (inFlight === 0) {
            let resolve = waiting
            waiting = []
            for (let r of resolve) r()
          }
        })
    },
    ready() {
      if (inFlight === 0) return Promise.resolve()
      return new Promise(resolve => waiting.push(resolve))
    },
    dispose() {
      if (disposed) return
      disposed = true
      font._listeners.clear()
      destroyFont(id)
    },
  }
  if (chars !== false) {
    let warm = chars ?? ascii()
    let table = font.prepare(warm).glyphs
    let pairs: [number, number][] = []
    for (let k = 0; k < table.id.length; k++) pairs.push([table.face[k]!, table.id[k]!])
    font.request(pairs)
  }
  if (autoFree !== false && getOwner()) onCleanup(() => font.dispose())
  return font
}

function ascii(): string {
  let out = ""
  for (let c = ASCII_FIRST; c <= ASCII_LAST; c++) out += String.fromCharCode(c)
  return out
}
