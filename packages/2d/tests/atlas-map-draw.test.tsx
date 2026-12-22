// The table sol tool 2d/atlas writes (fixtures/atlas/hero.frames.json, the
// conversion of the fixture maps) drawn through namedFrames in a sprite
// layer, over a sheet built here in the layout the maps describe: the two
// trimmed frames of the walk animation hold one marker texel each at the
// same point of their untrimmed box, so it stays on one view pixel from
// frame to frame, and the arm's pivot texel lands on the sprite's
// position. Pixels are read from the view's own target. GPU state, so
// this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import type { DecodedImage } from "@solidrt/core"
import { readTexture } from "@solidrt/core/gpu"
import type { TextureId } from "@solidrt/core/gpu"
import { addSprite, createAtlas, createSpriteLayer, frameSize, namedFrames, setSprite } from "../src/index.ts"
import type { ViewHandle } from "../src/index.ts"
import heroTable from "./fixtures/atlas/hero.frames.json"

const VIEW = 128
// View pixels per sheet texel.
const SCALE = 4
// The sheet the fixture maps describe (their meta.size).
const SHEET_W = 16
const SHEET_H = 8

type Box = { x0: number; y0: number; x1: number; y1: number }

/** The box of the pixels painted at all (alpha above zero), x1/y1
 * exclusive; null for an empty target. */
function painted(texture: TextureId): Box | null {
  let { width, height, data } = readTexture(texture)
  let box: Box | null = null
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (data[(y * width + x) * 4 + 3]! === 0) continue
      if (box === null) box = { x0: x, y0: y, x1: x + 1, y1: y + 1 }
      box.x0 = Math.min(box.x0, x)
      box.y0 = Math.min(box.y0, y)
      box.x1 = Math.max(box.x1, x + 1)
      box.y1 = Math.max(box.y1, y + 1)
    }
  }
  return box
}

// The sheet: transparent but for one opaque texel per frame. walk_01
// packs 4 x 4 at (0, 0) cropped at (2, 1) of its 8 x 8 box, its marker at
// its (1, 2): box (3, 3). walk_02 packs 5 x 3 at (4, 0) cropped at (0, 2),
// its marker at its (3, 1): box (3, 3). arm packs 4 x 8 at (10, 0),
// untrimmed, with its pivot texel at its (2, 1).
function heroSheet(): DecodedImage {
  let data = new Uint8Array(SHEET_W * SHEET_H * 4)
  for (let [x, y] of [
    [0 + 1, 0 + 2],
    [4 + 3, 0 + 1],
    [10 + 2, 0 + 1],
  ] as const) {
    data.set([255, 255, 255, 255], (y * SHEET_W + x) * 4)
  }
  return { width: SHEET_W, height: SHEET_H, data }
}

/** Mount the views' targets in the window so they render, then one frame. */
async function show(app: TestApp, build: () => ViewHandle[]): Promise<void> {
  await app.mount(() => {
    let views = build()
    return (
      <view flexDirection="row">
        {views.map(v => (
          <texture src={v.texture} width={VIEW} height={VIEW} />
        ))}
      </view>
    )
  })
  await app.frame()
}

test("a converted table draws its animation aligned and its part anchored", async app => {
  let atlas = createAtlas(heroSheet(), { label: "hero-atlas", filter: "nearest" })
  let layerOf = (label: string) => {
    let layer = createSpriteLayer([atlas], { capacity: 4, label })
    let view = layer.createView({ width: VIEW, height: VIEW, clearColor: [0, 0, 0, 0], label })
    return { layer, view }
  }
  let walk!: ReturnType<typeof layerOf>
  let arm!: ReturnType<typeof layerOf>
  await show(app, () => {
    walk = layerOf("walk")
    arm = layerOf("arm")
    return [walk.view, arm.view]
  })
  let frames = namedFrames(atlas, heroTable)
  let first = frames["walk_01.png"]
  let second = frames["walk_02.png"]
  // Both walk frames are 8 x 8 untrimmed: one sprite size for the run.
  expect(frameSize(first, atlas)).toEqual([8, 8])
  expect(frameSize(second, atlas)).toEqual([8, 8])

  // Anchored at the bottom center of its 32 x 32 box on (64, 96): the box
  // spans (48, 64) to (80, 96), and the marker at box texel (3, 3) paints
  // (60, 76) to (64, 80) in both frames.
  let marker = { x0: 48 + 3 * SCALE, y0: 64 + 3 * SCALE, x1: 48 + 4 * SCALE, y1: 64 + 4 * SCALE }
  let sprite = addSprite(walk.layer, { x: 64, y: 96, w: 8 * SCALE, h: 8 * SCALE, frame: first })
  await app.frame()
  expect(painted(walk.view.texture)).toEqual(marker)
  for (let k = 0; k < 3; k++) {
    setSprite(sprite, { frame: k % 2 === 0 ? second : first })
    await app.frame()
    expect(painted(walk.view.texture)).toEqual(marker)
  }

  // The arm's anchor is its pivot texel's top-left corner: that texel
  // paints from the sprite's position down and right.
  let part = frames["arm.png"]
  let [w, h] = frameSize(part, atlas)
  addSprite(arm.layer, { x: 32, y: 40, w: w * SCALE, h: h * SCALE, frame: part })
  await app.frame()
  expect(painted(arm.view.texture)).toEqual({ x0: 32, y0: 40, x1: 32 + SCALE, y1: 40 + SCALE })
})
