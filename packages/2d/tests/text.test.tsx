// Text runs and the distance-field decode, pinned against running layers:
// a sprite font over the engine's mask cells draws its glyphs where the
// layout puts them (ink in the glyph's box, nothing beside it), a run is a
// group of reused sprites that moves and re-lays out, a glyph the atlas
// lacks draws nothing at its advance until the cell lands, a run whose
// group died without destroy leaves its font and writes nothing into
// its recycled slots, a character the face lacks is borrowed from the
// chain a <text> uses unless the font names none, and an atlas
// declared `sdf` decodes a synthetic field: a disc's edge is sharp at 2x
// magnification and an outline paints its colour in a ring. GPU state
// throughout, so this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, Show } from "@solidrt/core"
import type { DecodedImage } from "@solidrt/core"
import { readTexture } from "@solidrt/core/gpu"
import type { TextureId } from "@solidrt/core/gpu"
import { fontAtlas, glyphCells } from "flux:font"
import { addGroup, addText, createAtlas, createSpriteFont, createSpriteLayer, destroy, fullFrame, addSprite, getSprite, maxOutline, setInstanceStyle, setSprite, unlit, setText, SpriteLayer, Text2d, worldPosition } from "../src/index.ts"
import { SPRITE_FLOATS } from "../src/layer.ts"
import type { AddTextOptions, SpriteFont, SpriteLayerHandle, SpriteLayerOptions, TextRun } from "../src/index.ts"

const SIZE = 128
// The mask font's pixel size: cells at this many texels per em, drawn 1:1.
const FONT_PX = 32
// 8-bit rounding slack on a read-back channel.
const CHANNEL_SLACK = 2
// A texel counts as inked past this alpha.
const INK = 64

// The synthetic field: a disc in a 64-square sheet, range 8 texels, drawn
// at 2x so the one-screen-pixel edge is half a texel wide.
const FIELD = 64
const RADIUS = 20
const RANGE = 8
const ZOOM = 2
// Pixels either side of the drawn edge that must be fully in and fully out.
const EDGE_MARGIN = 3
const OUTLINE_PX = 6

async function mounted<T extends { texture: TextureId }>(app: TestApp, build: () => T): Promise<T> {
  let built!: T
  await app.mount(() => {
    built = build()
    return <texture src={built.texture} width={SIZE} height={SIZE} />
  })
  return built
}

function pixel(texture: TextureId, x: number, y: number): number[] {
  let { width, data } = readTexture(texture)
  let at = (Math.round(y) * width + Math.round(x)) * 4
  return [data[at]!, data[at + 1]!, data[at + 2]!, data[at + 3]!]
}

/** Alpha summed over a rect of the texture. */
function inkIn(texture: TextureId, x0: number, y0: number, x1: number, y1: number): number {
  let { width, data } = readTexture(texture)
  let sum = 0
  for (let y = Math.floor(y0); y < Math.ceil(y1); y++) for (let x = Math.floor(x0); x < Math.ceil(x1); x++) sum += data[(y * width + x) * 4 + 3]!
  return sum
}

/** A disc's multi-channel field: the signed distance to the circle in
 * every channel (a true SDF is a valid MTSDF: its median is itself). */
function disc(): DecodedImage {
  let data = new Uint8Array(FIELD * FIELD * 4)
  for (let y = 0; y < FIELD; y++) {
    for (let x = 0; x < FIELD; x++) {
      let d = RADIUS - Math.hypot(x + 0.5 - FIELD / 2, y + 0.5 - FIELD / 2)
      let v = Math.round(Math.min(Math.max(0.5 + d / RANGE, 0), 1) * 255)
      data.set([v, v, v, v], (y * FIELD + x) * 4)
    }
  }
  return { data, width: FIELD, height: FIELD }
}

test("a text run draws its glyphs from the engine's cells where the layout puts them", async app => {
  let { view, run, layer, font } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX, fontWeight: 700 }, { cells: "mask", chars: false, label: "text-mask" })
    let layer = createSpriteLayer([font.atlas], { capacity: 32, label: "text" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text" })
    let run = addText(layer, { font, text: "HI", x: 8, y: 8, tint: [1, 0, 0, 1] })
    return { font, layer, view, run, texture: view.texture }
  })
  // The cells are made off the frame: until they land the glyphs are
  // hidden sprites at their places.
  expect(run.sprites.length).toBe(2)
  expect(run.sprites.every(s => !s._visible)).toBe(true)
  await app.settle()
  await app.frame()
  expect(run.sprites.every(s => s._visible)).toBe(true)
  // Ink inside the run's box, in the tint, none below it.
  expect(run.width).toBeGreaterThan(FONT_PX)
  expect(inkIn(view.texture, 8, 8, 8 + run.width, 8 + run.height)).toBeGreaterThan(0)
  expect(inkIn(view.texture, 8, 8 + run.height + 2, 8 + run.width, SIZE)).toBe(0)
  // The H's left stem: a column inside its first glyph is red. A glyph
  // sprite's own x/y are local to the run's group; its layer position is
  // the composed one.
  let stem = run.sprites[0]!
  let [sx, sy] = worldPosition(stem)!
  let p = pixel(view.texture, sx - stem._w / 2 + 2, sy)
  expect(p[3]!).toBeGreaterThan(INK)
  expect(p[0]!).toBeGreaterThan(INK)
  expect(p[1]!).toBeLessThanOrEqual(CHANNEL_SLACK)
  expect(p[2]!).toBeLessThanOrEqual(CHANNEL_SLACK)
  // A re-set reuses the pool: three glyphs, the first two sprites kept.
  let before = run.sprites.slice()
  setText(run, { text: "HIP" })
  expect(run.sprites.length).toBe(3)
  expect(run.sprites[0]).toBe(before[0])
  expect(run.sprites[1]).toBe(before[1])
  await app.settle()
  // Shorter again: the extra sprite goes, the layer's count follows.
  setText(run, { text: "H" })
  expect(run.sprites.length).toBe(1)
  expect(layer.count).toBe(1)
  destroy(run)
  expect(layer.count).toBe(0)
  expect(run.group.layer).toBe(null)
  expect(font._listeners.has(run)).toBe(false)
})

test("a run's pose is its group's, and a run anchors, spaces and wraps as laid out", async app => {
  let { view, run, font } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "text-pose" })
    let layer = createSpriteLayer([font.atlas], { capacity: 32, label: "text-pose" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-pose" })
    let run = addText(layer, { font, text: "a b", x: SIZE / 2, y: SIZE / 2, anchorX: "middle", anchorY: "middle" })
    return { layer, view, run, font, texture: view.texture }
  })
  await app.settle()
  await app.frame()
  // Centered on the view: ink on both sides of the middle, none in a
  // corner.
  expect(inkIn(view.texture, 0, 0, SIZE / 2, SIZE)).toBeGreaterThan(0)
  expect(inkIn(view.texture, SIZE / 2, 0, SIZE, SIZE)).toBeGreaterThan(0)
  expect(inkIn(view.texture, 0, 0, 16, 16)).toBe(0)
  // Moving the run moves its group; the sprites keep their local places.
  let local = run.sprites.map(s => [s._x, s._y])
  setText(run, { x: 16, y: 16, anchorX: "start", anchorY: "top" })
  expect(run.group._x).toBe(16)
  expect(run.sprites.map(s => [s._x, s._y])).not.toEqual(local)
  await app.frame()
  expect(inkIn(view.texture, 16, 16, 16 + run.width, 16 + run.height)).toBeGreaterThan(0)
  // Letter spacing is shaped by the engine: the second glyph's pen moves
  // by it, and the run widens with it.
  let plain = font.prepare("ab").glyphs.x[1]!
  expect(font.prepare("ab", { letterSpacing: 2 }).glyphs.x[1]!).toBe(plain + 2)
  let unspaced = run.width
  setText(run, { letterSpacing: 2 })
  expect(run.width).toBeGreaterThan(unspaced)
  // Wrapping at the first word's width makes two lines.
  setText(run, { maxWidth: run.width / 2 + 1 })
  expect(run.lines).toBe(2)
})

// Pixels a mirrored run may differ by from the mirror of the plain one:
// a glyph edge within float rounding of a pixel center rasterizes either
// way.
const MIRROR_EDGE_PIXELS = 8

test("a run under a mirroring group reads back as the mirror of the same run", async app => {
  let { plain, mirrored } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "text-mirror" })
    let views = [1, [-1, 1] as [number, number]].map((scale, i) => {
      let layer = createSpriteLayer([font.atlas], { capacity: 32, label: `text-mirror-${i}` })
      let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: `text-mirror-${i}` })
      let parent = addGroup(layer, { x: SIZE / 2, y: SIZE / 2, scale })
      addText(layer, { font, text: "Fb", parent, x: 0, y: 0, anchorX: "middle", anchorY: "middle" })
      return view
    })
    return { plain: views[0]!, mirrored: views[1]!, texture: views[0]!.texture }
  })
  await app.settle()
  await app.frame()
  let a = readTexture(plain.texture).data
  let b = readTexture(mirrored.texture).data
  let inked = 0
  let differ = 0
  let symmetric = 0
  for (let y = 0; y < SIZE; y++) {
    for (let x = 0; x < SIZE; x++) {
      let at = (y * SIZE + x) * 4 + 3
      let mirror = (y * SIZE + (SIZE - 1 - x)) * 4 + 3
      if (a[at]! > INK) inked++
      if (Math.abs(a[at]! - b[mirror]!) > CHANNEL_SLACK) differ++
      if (Math.abs(a[at]! - a[mirror]!) > CHANNEL_SLACK) symmetric++
    }
  }
  expect(inked).toBeGreaterThan(0)
  expect(differ).toBeLessThanOrEqual(MIRROR_EDGE_PIXELS)
  // "Fb" is no mirror of itself, so the check has teeth.
  expect(symmetric).toBeGreaterThan(inked / 4)
})

test("a paint-only setText re-writes the sprites without shaping", async app => {
  let { run, font } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "msdf", chars: false, label: "text-paint" })
    let layer = createSpriteLayer([font.atlas], { capacity: 32, label: "text-paint" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-paint" })
    let run = addText(layer, { font, text: "Hi", x: SIZE / 2, y: SIZE / 2, tint: [1, 1, 1, 1] })
    return { layer, view, run, font, texture: view.texture }
  })
  await app.settle()
  // Count the engine's shaping calls through the run's font.
  let shaped = 0
  let prepare = font.prepare
  font.prepare = (text, options) => {
    shaped++
    return prepare.call(font, text, options)
  }
  let sprites = run.sprites.slice()
  let places = sprites.map(s => [s._x, s._y])
  let width = run.width
  // Tint, outline and order change: the sprites take them where they are.
  setText(run, { tint: [1, 0, 0, 0.5], outline: { color: [0, 0, 1, 1], width: 1 }, renderOrder: 3 })
  expect(shaped).toBe(0)
  expect(run.sprites).toEqual(sprites)
  expect(run.sprites.map(s => [s._x, s._y])).toEqual(places)
  expect(run.width).toBe(width)
  expect(getSprite(run.sprites[0]!)!.tint).toEqual([1, 0, 0, 0.5])
  expect(getSprite(run.sprites[0]!)!.renderOrder).toBe(3)
  // The whole style passed again with the same values, as a component
  // effect does: nothing to do.
  setText(run, { text: "Hi", tint: [1, 0, 0, 0.5], outline: { color: [0, 0, 1, 1], width: 1 }, renderOrder: 3 })
  expect(shaped).toBe(0)
  // A layout key that differs shapes once, paint keys riding along.
  setText(run, { text: "Hip", tint: [0, 1, 0, 1] })
  expect(shaped).toBe(1)
  expect(run.sprites.length).toBe(3)
  expect(getSprite(run.sprites[2]!)!.tint).toEqual([0, 1, 0, 1])
})

test("an sdf atlas decodes its field: a sharp edge at 2x and an outline ring", async app => {
  let { view, layer, sprite } = await mounted(app, () => {
    let atlas = createAtlas(disc(), { label: "field" })
    atlas.sdf = { range: RANGE }
    let layer = createSpriteLayer([atlas], { capacity: 4, label: "sdf" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "sdf" })
    let sprite = addSprite(layer, { x: SIZE / 2, y: SIZE / 2, w: FIELD * ZOOM, h: FIELD * ZOOM, frame: fullFrame(atlas), tint: [0, 0, 1, 1] })
    return { layer, view, sprite, texture: view.texture }
  })
  await app.frame()
  let c = SIZE / 2
  let edge = RADIUS * ZOOM
  // Inside: the tint, opaque. Outside: nothing. Each a few pixels from the
  // edge, where a bitmap drawn at 2x would still be blurred.
  expect(pixel(view.texture, c, c)).toEqual([0, 0, 255, 255])
  expect(pixel(view.texture, c + edge - EDGE_MARGIN, c)[3]).toBeGreaterThanOrEqual(255 - CHANNEL_SLACK)
  expect(pixel(view.texture, c + edge + EDGE_MARGIN, c)[3]).toBeLessThanOrEqual(CHANNEL_SLACK)
  // The transition spans about one screen pixel: the two pixels straddling
  // the edge are partial, the next ones out are not.
  let across = [-1, 0, 1].map(d => pixel(view.texture, c + edge + d, c)[3]!)
  expect(across.some(a => a > CHANNEL_SLACK && a < 255 - CHANNEL_SLACK)).toBe(true)
  // An outline in red, OUTLINE_PX WORLD pixels wide (the camera is at
  // zoom 1, so as many screen pixels; the sprite's own magnification of
  // its cell does not widen it): a ring outside the disc, blue inside it
  // still.
  layer._outline([sprite], [1, 0, 0, 1], OUTLINE_PX)
  await app.frame()
  let ring = pixel(view.texture, c + edge + OUTLINE_PX / 2, c)
  expect(ring[0]).toBeGreaterThanOrEqual(255 - CHANNEL_SLACK)
  expect(ring[2]).toBeLessThanOrEqual(CHANNEL_SLACK)
  expect(ring[3]).toBeGreaterThanOrEqual(255 - CHANNEL_SLACK)
  expect(pixel(view.texture, c, c)).toEqual([0, 0, 255, 255])
  expect(pixel(view.texture, c + edge + OUTLINE_PX + EDGE_MARGIN, c)[3]).toBeLessThanOrEqual(CHANNEL_SLACK)
  // Fill and outline fade each on its own, and the outline never shows
  // through the fill.
  layer._outline([sprite], [1, 0, 0, 0.5], OUTLINE_PX)
  for (let [alpha, center] of [
    [1, [0, 0, 255, 255]],
    [0.5, [0, 0, 128, 128]],
    [0, [0, 0, 0, 0]],
  ] as [number, number[]][]) {
    setSprite(sprite, { tint: [0, 0, 1, alpha] })
    await app.frame()
    let middle = pixel(view.texture, c, c)
    let band = pixel(view.texture, c + edge + OUTLINE_PX / 2, c)
    for (let [i, want] of center.entries()) expect(Math.abs(middle[i]! - want)).toBeLessThanOrEqual(CHANNEL_SLACK)
    for (let [i, want] of [128, 0, 0, 128].entries()) expect(Math.abs(band[i]! - want)).toBeLessThanOrEqual(CHANNEL_SLACK)
  }
  // A colour atlas layer still draws as before beside it: the field as
  // plain texels would be a grey disc, which is not what an sdf layer
  // shows.
  expect(layer.atlases[0]!.sdf).toEqual({ range: RANGE })
})

test("<Text2d> is a run under props: text and pose follow signals, the run dies with the component", async app => {
  let [text, setTextValue] = createSignal("ab")
  let [x, setX] = createSignal(10)
  let [shown, setShown] = createSignal(true)
  let run!: TextRun
  await app.mount(() => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "text2d" })
    return (
      <SpriteLayer atlases={[font.atlas]} width={SIZE} height={SIZE} clearColor={[0, 0, 0, 0]}>
        <Show when={shown()}>
          <Text2d ref={r => (run = r)} font={font} text={text()} x={x()} y={10} />
        </Show>
      </SpriteLayer>
    )
  })
  expect(run.sprites.length).toBe(2)
  expect(run.group._x).toBe(10)
  setTextValue("abc")
  setX(20)
  await app.frame()
  expect(run.sprites.length).toBe(3)
  expect(run.text).toBe("abc")
  expect(run.group._x).toBe(20)
  let layer = run.layer
  setShown(false)
  await app.frame()
  expect(run.group.layer).toBe(null)
  expect(layer.count).toBe(0)
})

test("<SpriteLayer layer> adopts an imperative layer: its children populate it, and the component's end is not the layer's", async app => {
  let [shown, setShown] = createSignal(true)
  let run!: TextRun
  let font!: SpriteFont
  let layer!: SpriteLayerHandle
  await app.mount(() => {
    font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "adopt" })
    layer = createSpriteLayer([font.atlas], { capacity: 32, label: "adopt" })
    return (
      <view>
        <Show when={shown()}>
          <SpriteLayer layer={layer} output={false}>
            <Text2d ref={r => (run = r)} font={font} text="ab" x={10} y={10} />
          </SpriteLayer>
        </Show>
      </view>
    )
  })
  expect(run.layer).toBe(layer)
  expect(layer.count).toBe(2)
  setShown(false)
  await app.frame()
  expect(run.group.layer).toBe(null)
  expect(layer.count).toBe(0)
  // Its maker's layer still: usable after the component is gone.
  addText(layer, { font, text: "c", x: 0, y: 0 })
  expect(layer.count).toBe(1)
})

test("addText refuses a layer that does not declare the font's atlas", async app => {
  await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "text-refuse" })
    let other = createAtlas({ data: new Uint8Array([255, 255, 255, 255]), width: 1, height: 1 }, { label: "other" })
    let layer: SpriteLayerHandle = createSpriteLayer([other], { capacity: 4, label: "text-refuse" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-refuse" })
    expect(() => addText(layer, { font, text: "x" })).toThrow()
    return { texture: view.texture }
  })
})

test("a run at fontSize 0 draws nothing and asks for no cell; a negative size throws", async app => {
  let { view, run, layer } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "text-zero" })
    let layer = createSpriteLayer([font.atlas], { capacity: 8, label: "text-zero" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-zero" })
    let run = addText(layer, { font, text: "HI", x: 8, y: 8, fontSize: 0 })
    return { font, layer, view, run, texture: view.texture }
  })
  await app.settle()
  await app.frame()
  // Laid out as nothing: no extent, every sprite hidden, no ink.
  expect(run.width).toBe(0)
  expect(run.sprites.every(s => !s._visible)).toBe(true)
  expect(run._pending.length).toBe(0)
  expect(inkIn(view.texture, 0, 0, SIZE, SIZE)).toBe(0)
  // Back to a size: the glyphs draw.
  setText(run, { fontSize: FONT_PX })
  await app.settle()
  await app.frame()
  expect(run.sprites.every(s => s._visible)).toBe(true)
  expect(() => setText(run, { fontSize: -1 })).toThrow("text: fontSize must be a non-negative number, got -1")
  expect(() => addText(layer, { font: run.font, text: "x", fontSize: Number.NaN })).toThrow("text: fontSize must be a non-negative number")
})

// The msdf run draws the face at this multiple of its size, where a mask
// would resample.
const MSDF_SCALE = 2
// The msdf font's outline width in layer pixels, within the half-range of
// room the default cells carry (4 texels at 48 per em, 5.3 layer pixels at
// the run's size).
const TEXT_OUTLINE_PX = 4
// Pixels a decoded edge may spread over: a one-pixel anti-aliasing ramp,
// straddling a pixel boundary.
const EDGE_SPREAD = 2
// flux:font's msdf defaults: texels per em and the range.
const MSDF_SIZE = 48
const MSDF_RANGE = 8

test("a text run over msdf cells is sharp at twice the face size and wears its outline", async app => {
  let { view, run, font } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX, fontWeight: 700 }, { cells: "msdf", chars: false, label: "text-msdf" })
    let layer = createSpriteLayer([font.atlas], { capacity: 32, label: "text-msdf" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-msdf" })
    let run = addText(layer, { font, text: "H", x: 8, y: 8, fontSize: FONT_PX * MSDF_SCALE, tint: [1, 0, 0, 1], outline: { color: [0, 0, 1, 1], width: TEXT_OUTLINE_PX } })
    return { font, layer, view, run, texture: view.texture }
  })
  expect(font.atlas.sdf).toEqual({ range: MSDF_RANGE })
  expect(font.size).toBe(MSDF_SIZE)
  await app.settle()
  await app.frame()
  let stem = run.sprites[0]!
  expect(stem._visible).toBe(true)
  let [sx, sy] = worldPosition(stem)!
  // A row through the upper half of the H, above the crossbar: from the
  // left, nothing, the outline, the left stem's fill, the outline, the
  // counter, then the right stem the same way. Each pixel is the fill, the
  // outline, neither, or a blend at an edge.
  let y = sy - stem._h / 4
  let classes: string[] = []
  for (let x = Math.floor(sx - stem._w / 2); x <= Math.ceil(sx + stem._w / 2); x++) {
    let p = pixel(view.texture, x, y)
    let opaque = p[3]! >= 255 - CHANNEL_SLACK
    let fill = opaque && p[0]! >= 255 - CHANNEL_SLACK && p[2]! <= CHANNEL_SLACK
    let outline = opaque && p[2]! >= 255 - CHANNEL_SLACK && p[0]! <= CHANNEL_SLACK
    classes.push(p[3]! <= CHANNEL_SLACK ? "none" : fill ? "fill" : outline ? "outline" : "edge")
  }
  let runs = classes.filter(c => c !== "edge").filter((c, i, all) => c !== all[i - 1])
  expect(runs).toEqual(["none", "outline", "fill", "outline", "none", "outline", "fill", "outline", "none"])
  // The decode is sharp: an edge is one pixel's ramp, not a resampled cell's.
  let longest = 0
  let streak = 0
  for (let c of classes) {
    streak = c === "edge" ? streak + 1 : 0
    longest = Math.max(longest, streak)
  }
  expect(longest).toBeLessThanOrEqual(EDGE_SPREAD)
})

test("a run whose group died another way leaves its font, and its cells landing write nothing", async app => {
  let { view, layer, font, frame, field } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "msdf", chars: false, label: "text-dead" })
    let field = createAtlas(disc(), { label: "text-dead-field" })
    field.sdf = { range: RANGE }
    let layer = createSpriteLayer([font.atlas, field], { capacity: 4, label: "text-dead" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-dead" })
    let frame = addGroup(layer)
    return { layer, view, font, frame, field, texture: view.texture }
  })
  // The run's cell is still in the making when its enclosing group goes:
  // the glyph sprite dies with the group and its slot recycles at once,
  // and the run leaves its font with it.
  let run = addText(layer, { font, text: "H", parent: frame })
  let slot = run.sprites[0]!._slot
  destroy(frame, { snap: true })
  expect(font._listeners.has(run)).toBe(false)
  // A live sprite takes the slot and wears an outline ring.
  let sprite = addSprite(layer, { x: SIZE / 2, y: SIZE / 2, w: FIELD * ZOOM, h: FIELD * ZOOM, frame: fullFrame(field), tint: [0, 0, 1, 1] })
  expect(sprite._slot).toBe(slot)
  layer._outline([sprite], [1, 0, 0, 1], OUTLINE_PX)
  let ringAt = SIZE / 2 + RADIUS * ZOOM + OUTLINE_PX / 2
  await app.frame()
  let first = run._layout.glyphs[0]!
  expect(font.glyph(first.face, first.id)).toBe(null)
  expect(pixel(view.texture, ringAt, SIZE / 2)[0]).toBeGreaterThanOrEqual(255 - CHANNEL_SLACK)
  // The cell lands: the slot's outline is the live sprite's still, and
  // the dead run has left its font.
  await app.settle()
  await app.frame()
  let ring = pixel(view.texture, ringAt, SIZE / 2)
  expect(ring[0]).toBeGreaterThanOrEqual(255 - CHANNEL_SLACK)
  expect(ring[3]).toBeGreaterThanOrEqual(255 - CHANNEL_SLACK)
  expect(font._listeners.has(run)).toBe(false)
})

// A character the sans face lacks and another stock face (serif or mono)
// covers: a rightwards arrow.
const LACKED = "\u2192"

test("a sprite font borrows a character its face lacks from the registered chain, and not with no chain", async app => {
  let { view, run, font, plain } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "text-fallback" })
    let plain = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, fallback: [], label: "text-no-fallback" })
    let layer = createSpriteLayer([font.atlas], { capacity: 8, label: "text-fallback" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-fallback" })
    let run = addText(layer, { font, text: LACKED, x: 8, y: 8 })
    return { font, plain, layer, view, run, texture: view.texture }
  })
  // Borrowed: the glyph names a face of the chain, not the font's own.
  let glyph = run._layout.glyphs[0]!
  expect(glyph.face).toBeGreaterThan(0)
  expect(glyph.id).toBeGreaterThan(0)
  await app.settle()
  await app.frame()
  expect(font.glyph(glyph.face, glyph.id)).not.toBe(null)
  expect(run.sprites[0]!._visible).toBe(true)
  expect(inkIn(view.texture, 8, 8, 8 + run.width, 8 + run.height)).toBeGreaterThan(0)
  // With no chain the same character is the face's missing glyph.
  let table = plain.prepare(LACKED).glyphs
  expect([table.face[0], table.id[0]]).toEqual([0, 0])
})

test("an msdf sprite font, the default kind, draws a borrowed glyph", async app => {
  let { view, run, font } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { chars: false, label: "text-msdf-fallback" })
    let layer = createSpriteLayer([font.atlas], { capacity: 8, label: "text-msdf-fallback" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-msdf-fallback" })
    let run = addText(layer, { font, text: LACKED, x: 8, y: 8 })
    return { font, layer, view, run, texture: view.texture }
  })
  expect(font.atlas.sdf).toEqual({ range: MSDF_RANGE })
  let glyph = run._layout.glyphs[0]!
  expect(glyph.face).toBeGreaterThan(0)
  await app.settle()
  await app.frame()
  expect(font.glyph(glyph.face, glyph.id)).not.toBe(null)
  expect(run.sprites[0]!._visible).toBe(true)
  expect(inkIn(view.texture, 8, 8, 8 + run.width, 8 + run.height)).toBeGreaterThan(0)
})

// A face size at which the letters below overflow the atlas's initial
// 512 texel side, so landing them grows it.
const GROW_PX = 160
const LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"

test("a sprite font whose atlas grows re-reads every face's cells", async app => {
  let { font } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: GROW_PX }, { cells: "mask", chars: false, label: "text-grow" })
    let layer = createSpriteLayer([font.atlas], { capacity: 4, label: "text-grow" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-grow" })
    return { font, view, texture: view.texture }
  })
  // A borrowed glyph lands first, at the initial size.
  let lent = font.prepare(LACKED).glyphs
  let pair = [lent.face[0]!, lent.id[0]!] as const
  expect(pair[0]).toBeGreaterThan(0)
  font.request([pair])
  await app.settle()
  expect(font.glyph(...pair)).not.toBe(null)
  let area = font.atlas.width * font.atlas.height
  // Large glyphs of the font's own face: the atlas grows, moving every cell.
  let own = font.prepare(LETTERS).glyphs
  font.request(Array.from(own.id, (id, k) => [own.face[k]!, id] as const))
  await app.settle()
  expect(font.atlas.width * font.atlas.height).toBeGreaterThan(area)
  // The borrowed glyph's frame was re-read from the grown atlas, as was
  // one of the font's own.
  for (let [face, id] of [pair, [own.face[0]!, own.id[0]!] as const]) {
    let cells = glyphCells(font.id, [face], [id])
    let frame = font.glyph(face, id)!.frame
    expect(cells.ready[0]).toBe(1)
    expect(frame.u0).toBe(cells.x[0]! / font.atlas.width)
    expect(frame.v0).toBe(cells.y[0]! / font.atlas.height)
  }
})

// The atlas cap of the eviction check: a square that holds a handful of
// FONT_PX cells.
const EVICT_MAX_SIDE = 64
// Frames run after each landing, past the one-frame grace a fresh cell
// has against eviction.
const PAST_GRACE = 2

test("a run over a capped font keeps its glyphs drawable while other glyphs evict each other", async app => {
  let { font, run } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask", chars: false, maxSide: EVICT_MAX_SIDE, label: "text-evict" })
    let layer = createSpriteLayer([font.atlas], { capacity: 4, label: "text-evict" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-evict" })
    let run = addText(layer, { font, text: "HI", x: 8, y: 8 })
    return { font, run, view, texture: view.texture }
  })
  await app.settle()
  await app.frame(PAST_GRACE)
  let drawn = run._layout.glyphs.map(g => [g.face, g.id] as const)
  for (let pair of drawn) expect(font.glyph(...pair)).not.toBe(null)
  let moves = fontAtlas(font.id).moves
  // Other glyphs one at a time, more than the cap holds: they evict each
  // other, never the run's.
  let others = font.prepare("ABCDEFGJKLMNOPQRSTUVWXYZ").glyphs
  for (let k = 0; k < others.id.length; k++) {
    font.request([[others.face[k]!, others.id[k]!]])
    await app.settle()
    await app.frame(PAST_GRACE)
  }
  expect(fontAtlas(font.id).moves).toBeGreaterThan(moves)
  for (let pair of drawn) expect(font.glyph(...pair)).not.toBe(null)
  expect(run.sprites.every(s => s._visible)).toBe(true)
  // An early other glyph no run draws went, and left the font.
  expect(font.glyph(others.face[0]!, others.id[0]!)).toBe(null)
})

test("a run whose group is destroyed lets go of its glyphs at once, so they can be evicted", async app => {
  let { font, layer } = await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "mono", fontSize: FONT_PX }, { cells: "mask", chars: false, maxSide: EVICT_MAX_SIDE, label: "text-unhold" })
    let layer = createSpriteLayer([font.atlas], { capacity: 4, label: "text-unhold" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "text-unhold" })
    return { font, layer, view, texture: view.texture }
  })
  let frame = addGroup(layer)
  let run = addText(layer, { font, text: "HI", parent: frame })
  await app.settle()
  await app.frame(PAST_GRACE)
  let drawn = run._layout.glyphs.map(g => [g.face, g.id] as const)
  for (let pair of drawn) expect(font.glyph(...pair)).not.toBe(null)
  // The group goes, not the run: no re-frame comes in between, and still
  // the run's holds are released now.
  destroy(frame, { snap: true })
  expect(font._listeners.has(run)).toBe(false)
  let others = font.prepare("ABCDEFGJKLMNOPQRSTUVWXYZ").glyphs
  for (let k = 0; k < others.id.length; k++) {
    font.request([[others.face[k]!, others.id[k]!]])
    await app.settle()
    await app.frame(PAST_GRACE)
  }
  // Nobody held them: the first eviction took them.
  let faces = Uint16Array.from(drawn.map(([face]) => face))
  let ids = Uint16Array.from(drawn.map(([, id]) => id))
  expect(Array.from(glyphCells(font.id, faces, ids).ready)).toEqual(drawn.map(() => 0))
  for (let pair of drawn) expect(font.glyph(...pair)).toBe(null)
})

test("an outline its font has no room for throws, and names what fits", async app => {
  let { layer, msdf, mask, texture } = await mounted(app, () => {
    let msdf = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { chars: false, label: "outline-msdf" })
    let mask = createSpriteFont({ fontFamily: "sans", fontSize: FONT_PX }, { cells: "mask", chars: false, label: "outline-mask" })
    let layer = createSpriteLayer([msdf.atlas, mask.atlas], { capacity: 32, label: "outline-throws" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "outline-throws" })
    return { layer, msdf, mask, texture: view.texture }
  })
  expect(texture).toBeGreaterThan(0)
  // Half the range at the cell's size, scaled to the run's.
  let widest = (MSDF_RANGE / 2 / MSDF_SIZE) * FONT_PX
  expect(maxOutline(msdf)).toBeCloseTo(widest, 5)
  expect(maxOutline(msdf, 2 * FONT_PX)).toBeCloseTo(2 * widest, 5)
  expect(maxOutline(mask)).toBe(0)
  let color: [number, number, number, number] = [0, 0, 0, 1]
  let run = addText(layer, { font: msdf, text: "a", x: 0, y: 0, outline: { color, width: widest } })
  expect(() => setText(run, { outline: { color, width: widest + 0.1 } })).toThrow(/at most 2\.67 at fontSize 32/)
  // The run keeps the style it had, and a larger size has more room.
  setText(run, { fontSize: 2 * FONT_PX, outline: { color, width: 2 * widest } })
  expect(() => setText(run, { fontSize: FONT_PX })).toThrow(/at most 2\.67/)
  expect(() => addText(layer, { font: mask, text: "a", x: 0, y: 0, outline: { color, width: 1 } })).toThrow(/"msdf" cells/)
  // No line is no line, on any font.
  addText(layer, { font: mask, text: "a", x: 0, y: 0, outline: { color, width: 0 } })
  let three = [0, 0, 0] as unknown as typeof color
  expect(() => setText(run, { outline: { color: three, width: 1 } })).toThrow(/\[r, g, b, a\]/)
})

// The size and the outline of the same letter as an element and as a run,
// and how far the two may differ: each is measured in coverage across a
// row, where a glyph's antialiasing cancels out.
const COMPARED_PX = 72
const COMPARED_OUTLINE = 5
const COMPARED_SLACK = 0.35

test("a run's outline is as wide as a <text>'s", async app => {
  let text = app.ref()
  let texture!: TextureId
  let run!: TextRun
  let color = "#0000ff"
  await app.mount(() => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: COMPARED_PX }, { chars: false, label: "outline-same" })
    let layer = createSpriteLayer([font.atlas], { capacity: 4, label: "outline-same" })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "outline-same" })
    texture = view.texture
    run = addText(layer, { font, text: "l", x: SIZE / 2, y: 8, fontSize: COMPARED_PX, tint: [1, 0, 0, 1], outline: { color: [0, 0, 1, 1], width: COMPARED_OUTLINE } })
    return (
      <view>
        <texture src={texture} width={SIZE} height={SIZE} />
        <view ref={text} width={SIZE} height={SIZE} padding={8} alignItems="center">
          <text fontSize={COMPARED_PX} color="#ff0000" outline={{ color, width: COMPARED_OUTLINE }}>
            l
          </text>
        </view>
      </view>
    )
  })
  await app.settle()
  await app.frame()
  expect(run.sprites[0]!._visible).toBe(true)
  // The blue and the red across the row through the letter's middle.
  let across = ({ width, data }: { width: number; data: Uint8Array | Uint8ClampedArray }) => {
    let row = 8 + Math.round(COMPARED_PX * 0.75)
    let sum = { red: 0, blue: 0 }
    for (let x = 0; x < width; x++) {
      sum.red += data[(row * width + x) * 4]! / 255
      sum.blue += data[(row * width + x) * 4 + 2]! / 255
    }
    return sum
  }
  let element = across(text.pixels())
  let sprite = across(readTexture(texture))
  expect(Math.abs(element.blue - 2 * COMPARED_OUTLINE)).toBeLessThanOrEqual(COMPARED_SLACK)
  expect(Math.abs(sprite.blue - element.blue)).toBeLessThanOrEqual(COMPARED_SLACK)
  expect(Math.abs(sprite.red - element.red)).toBeLessThanOrEqual(COMPARED_SLACK)
})

// Letters this close, in layer pixels less than the face sets them: the gap
// between two of them is narrower than TEXT_OUTLINE_PX.
const TIGHT = -10
const TIGHT_PX = FONT_PX * MSDF_SCALE

/** A layer over the msdf font with a view on it, mounted. */
async function lettersLayer(app: TestApp, opts: SpriteLayerOptions = {}) {
  return await mounted(app, () => {
    let font = createSpriteFont({ fontFamily: "sans", fontSize: TIGHT_PX, fontWeight: 700 }, { label: "tight" })
    let layer = createSpriteLayer([font.atlas], { capacity: 4, label: "tight", ...opts })
    let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "tight" })
    return { font, layer, view, texture: view.texture }
  })
}

/** A copy of the view's pixels after the next frame. */
async function shot(app: TestApp, texture: TextureId): Promise<Uint8ClampedArray> {
  await app.settle()
  await app.frame()
  return Uint8ClampedArray.from(readTexture(texture).data)
}

/** The x of the ink's quarters across the view: a point in each of the two
 * letters of a run. */
async function lettersMiddles(app: TestApp, texture: TextureId): Promise<[number, number]> {
  let data = await shot(app, texture)
  let inked: number[] = []
  for (let x = 0; x < SIZE; x++) for (let y = 0; y < SIZE; y++) if (data[(y * SIZE + x) * 4 + 3]! > INK && inked.at(-1) !== x) inked.push(x)
  let [from, to] = [inked[0]!, inked.at(-1)!]
  return [from + (to - from) / 4, to - (to - from) / 4]
}

const RED: [number, number, number, number] = [1, 0, 0, 1]
const BLUE: [number, number, number, number] = [0, 0, 1, 1]
const TIGHT_OUTLINE = { color: BLUE, width: TEXT_OUTLINE_PX }

/** That every letter of `outlined` stands as in `plain`: the red is the same
 * in every pixel, the letters' edges among them. And that the outline drew. */
function expectLettersOnTop(plain: Uint8ClampedArray, outlined: Uint8ClampedArray, what: string): void {
  let blue = 0
  for (let at = 0; at < plain.length; at += 4) {
    if (Math.abs(plain[at]! - outlined[at]!) > CHANNEL_SLACK) {
      let pixel = at / 4
      throw new Error(`${what}: red ${outlined[at]} for ${plain[at]} at ${pixel % SIZE}, ${Math.floor(pixel / SIZE)}`)
    }
    if (outlined[at + 2]! > INK) blue++
  }
  expect(blue).toBeGreaterThan(0)
}

for (let orderBy of [undefined, "renderOrder", "y"] as const) {
  test(`the outlines of a run lie under all its letters in every pose, ordered by ${orderBy ?? "slot"}`, async app => {
    let { font, layer, texture } = await lettersLayer(app, { orderBy })
    // "Hp" also has letters whose own centers differ in y. The last spacing
    // sets each letter over the one before it, as a connected script does.
    for (let [rotation, letterSpacing] of [[0, TIGHT], [0.4, TIGHT], [Math.PI, TIGHT], [0, 2 * TIGHT]] as const) {
      let style: AddTextOptions = { font, text: "HpH", x: SIZE / 2, y: SIZE / 2, anchorX: "middle", anchorY: "middle", rotation, letterSpacing, tint: RED }
      let what = `turned ${rotation}, spaced ${letterSpacing}`
      let run = addText(layer, style)
      let plain = await shot(app, texture)
      // An outline that comes later, one there from the start, a longer
      // text in recycled slots, and none again.
      setText(run, { outline: TIGHT_OUTLINE })
      expectLettersOnTop(plain, await shot(app, texture), what)
      setText(run, { text: "H", x: 0 })
      setText(run, { text: "HpH", x: SIZE / 2 })
      expectLettersOnTop(plain, await shot(app, texture), `${what}, grown`)
      setText(run, { outline: null })
      expect(await shot(app, texture)).toEqual(plain)
      destroy(run)
      run = addText(layer, { ...style, outline: TIGHT_OUTLINE })
      expectLettersOnTop(plain, await shot(app, texture), `${what}, outlined from the start`)
      destroy(run)
      expect((await shot(app, texture)).every(v => v === 0)).toBe(true)
      expect(layer.count).toBe(0)
    }
    // The outlines' slots recycle too: six records at most lived at once.
    expect(layer._records.length / SPRITE_FLOATS).toBe(8)
  })
}

test("ordered by y a run sorts as one, at its group's y, and its letters pick where they draw", async app => {
  let { font, layer, texture } = await lettersLayer(app, { orderBy: "y" })
  let run = addText(layer, { font, text: "Hp", x: 8, y: 40, tint: RED })
  let same = await lettersMiddles(app, texture)
  for (let y of [40, 60]) {
    setText(run, { y })
    await shot(app, texture)
    expect(run.sprites.map(s => worldPosition(s))).toEqual([[8, y], [8, y]])
    expect(same.map(x => layer.pick(x, y + TIGHT_PX * 0.7)[0])).toEqual([...run.sprites])
  }
})

test("the two records of an outlined glyph meet without a seam and move, pick and go as one sprite", async app => {
  let { font, layer, texture } = await lettersLayer(app)
  let run = addText(layer, { font, text: "HH", x: 4, y: 8, letterSpacing: TIGHT, tint: RED, outline: TIGHT_OUTLINE })
  let row = async () => {
    let data = await shot(app, texture)
    let [, y] = worldPosition(run.sprites[0]!)!
    return Array.from({ length: SIZE }, (_, x) => data[(Math.round(y - run.sprites[0]!._h / 4) * SIZE + x) * 4 + 3]!)
  }
  // From the first pixel all outline to the inside of the first stem, clear
  // of the second letter's outline: outline, edge, letter, at four places in
  // a pixel.
  let inward = async () => {
    let covered = await row()
    let from = covered.findIndex(a => a >= 255 - CHANNEL_SLACK)
    return covered.slice(from, from + 2 * TEXT_OUTLINE_PX)
  }
  for (let x of [4, 4.25, 4.5, 4.75]) {
    setText(run, { x, tint: RED })
    expect(Math.min(...(await inward()))).toBeGreaterThanOrEqual(255 - CHANNEL_SLACK)
    // Around a see-through letter, no pixel is fainter than the letter.
    setText(run, { tint: [1, 0, 0, 0.5] })
    let faint = await inward()
    expect(Math.min(...faint)).toBeGreaterThanOrEqual(127 - CHANNEL_SLACK)
    expect(faint.at(-1)).toBeLessThanOrEqual(128)
  }
  setText(run, { x: 4, tint: RED })
  let covered = await row()
  let right = Math.round(worldPosition(run.sprites[1]!)![0])
  // One sprite per glyph, whichever way it is found.
  expect(layer.count).toBe(2)
  expect(run.sprites.length).toBe(2)
  let [px, py] = worldPosition(run.sprites[1]!)!
  expect(layer.pick(px, py)).toEqual([run.sprites[1]!])
  // The app hides one letter: its outline goes with it.
  setSprite(run.sprites[1]!, { visible: false })
  expect((await row())[right + Math.round(run.sprites[1]!._w / 4)]).toBe(0)
  setSprite(run.sprites[1]!, { visible: true })
  expect(await row()).toEqual(covered)
  // A tint of one letter leaves its outline as it was.
  setSprite(run.sprites[1]!, { tint: [0, 1, 0, 1] })
  expect(await row()).toEqual(covered)
})

/** That in every pixel the red letters touch, the blue outline covers what
 * they leave: `letter` and `outline` are what a pixel full of each reads. */
function expectShared(data: Uint8ClampedArray, letter: number, outline: number): void {
  let touched = 0
  for (let at = 0; at < data.length; at += 4) {
    if (data[at]! <= CHANNEL_SLACK) continue
    touched++
    let sum = data[at]! / letter + data[at + 2]! / outline
    // Two rounded channels, each scaled up from its share.
    if (Math.abs(sum - 255) > CHANNEL_SLACK * (1 / letter + 1 / outline)) throw new Error(`red ${data[at]} and blue ${data[at + 2]} cover ${sum} at ${at / 4}`)
  }
  expect(touched).toBeGreaterThan(0)
}

test("the widest outline ends inside its cell", async app => {
  let { font, layer, view, texture } = await lettersLayer(app)
  let run = addText(layer, { font, text: "o", x: 8, y: 0, tint: RED, outline: { color: BLUE, width: maxOutline(font, TIGHT_PX) } })
  for (let zoom of [2, 1, 0.5]) {
    view.setCamera({ zoom })
    let data = await shot(app, texture)
    let sprite = run.sprites[0]!
    let [x, y] = worldPosition(sprite)!
    // The pixel in the corner of the glyph's quad, far from the round letter.
    let [left, top] = [(x - sprite._w / 2) * zoom, (y - sprite._h / 2) * zoom].map(Math.ceil) as [number, number]
    expect(data[(top * SIZE + left) * 4 + 3]!).toBeLessThanOrEqual(CHANNEL_SLACK)
    expect(data.some((v, i) => i % 4 === 2 && v > INK)).toBe(true)
  }
})

test("a layer tint fades letters and outlines without the outline showing through", async app => {
  let { font, layer, texture } = await lettersLayer(app)
  let run = addText(layer, { font, text: "HH", x: 4, y: 8, tint: RED })
  layer.setTint([0.5, 0.5, 0.5, 0.5])
  let plain = await shot(app, texture)
  setText(run, { outline: TIGHT_OUTLINE })
  expectLettersOnTop(plain, await shot(app, texture), "a faded layer")
  // Letter and outline share out each pixel: what the letter leaves is the
  // outline's, on its edge and inside it.
  expectShared(await shot(app, texture), 0.5, 0.5)
  layer.setTint([1, 1, 1, 1])
  setText(run, { tint: [1, 0, 0, 0.5] })
  expectShared(await shot(app, texture), 0.5, 1)
})

// What a letter keeps of itself must not depend on what draws it: the stock
// look, one that a surface could fade, and one with a record of its own.
const LOOKS = {
  stock: () => unlit(),
  surface: () => unlit({ surface: "void surface(inout Sprite s) { }", label: "look" }),
  "style record": () => unlit({ instanceBuffers: [{ attributes: [{ name: "iLook", format: "float32" }] }], label: "look-style" }),
}
for (let [name, look] of Object.entries(LOOKS)) {
  test(`letters set over each other keep every pixel under an outline: ${name}`, async app => {
    let { font, layer, texture } = await lettersLayer(app, { material: look() })
    let run = addText(layer, { font, text: "HpH", x: 4, y: 20, letterSpacing: 2 * TIGHT, tint: RED })
    let plain = await shot(app, texture)
    setText(run, { outline: TIGHT_OUTLINE })
    expectLettersOnTop(plain, await shot(app, texture), name)
  })
}

test("an outline throws on a layer whose blend cannot draw one", async app => {
  let { font, layer } = await lettersLayer(app, { material: unlit({ blend: "multiply" }) })
  let run = addText(layer, { font, text: "l", tint: RED })
  expect(() => setText(run, { outline: TIGHT_OUTLINE })).toThrow(/blends "alpha" or "add"; this one blends "multiply"/)
})

test("on a layer that adds, a letter and its outline each add their own share", async app => {
  let { font, layer, texture } = await lettersLayer(app, { material: unlit({ blend: "add" }) })
  let run = addText(layer, { font, text: "l", x: 40, y: 20, tint: RED })
  let plain = await shot(app, texture)
  setText(run, { outline: TIGHT_OUTLINE })
  let outlined = await shot(app, texture)
  expectLettersOnTop(plain, outlined, "add")
  // At every pixel the two shares add up to one at most.
  for (let at = 0; at < plain.length; at += 4) expect(outlined[at]! + outlined[at + 2]!).toBeLessThanOrEqual(255 + CHANNEL_SLACK)
})

test("a glyph's style record reaches its outline and follows it to another slot", async app => {
  let material = unlit({
    instanceBuffers: [{ attributes: [{ name: "iFade", format: "float32" }] }],
    instanceStyle: [1],
    surface: "void surface(inout Sprite s) { s.color *= vFade; }",
    label: "fade",
  })
  let { font, layer, texture } = await lettersLayer(app, { material })
  let run = addText(layer, { font, text: "HH", x: 4, y: 8, tint: RED })
  setInstanceStyle(run.sprites[0]!, [0])
  // Ink in each letter's half of the view, the first letter's faded out.
  let halves = async () => {
    await shot(app, texture)
    let middle = (worldPosition(run.sprites[0]!)![0] + worldPosition(run.sprites[1]!)![0]) / 2
    return [inkIn(texture, 0, 0, middle, SIZE), inkIn(texture, middle, 0, SIZE, SIZE)]
  }
  let [gone, there] = await halves()
  expect(gone).toBe(0)
  setText(run, { outline: TIGHT_OUTLINE })
  let [outlinedGone, outlinedThere] = await halves()
  expect(outlinedGone).toBe(0)
  expect(outlinedThere).toBeGreaterThan(there!)
  // Faded by half, the letter shows no outline through it.
  setInstanceStyle(run.sprites[0]!, [0.5])
  let half = await shot(app, texture)
  let inside = 0
  for (let at = 0; at < half.length; at += 4) {
    if (half[at]! < 127 || half[at]! > 128) continue
    inside++
    expect(half[at + 2]!).toBeLessThanOrEqual(CHANNEL_SLACK)
  }
  expect(inside).toBeGreaterThan(0)
  setInstanceStyle(run.sprites[0]!, [0])
  // A longer text moves the slots, and a write while outlined.
  setText(run, { text: "HHl" })
  setText(run, { text: "HH" })
  expect((await halves())[0]).toBe(0)
  setInstanceStyle(run.sprites[0]!, [1])
  setInstanceStyle(run.sprites[1]!, [0])
  let [back, faded] = await halves()
  // The same letter at another part of a pixel: its ink within a hundredth.
  expect(Math.abs(back! / outlinedThere! - 1)).toBeLessThan(0.01)
  expect(faded).toBe(0)
})
