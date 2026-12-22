// A sprite map the stage converted, drawn: atlas-stage.test.ts writes a
// Starling map (packages/2d/tests/fixtures/atlas/hero.xml) into a copy of
// this fixture at assets/hero.xml, binds it to 2d/atlas with a rule
// and runs this file under sol test, moved into the copy's tests/. The app
// reads the frame table under the map's own path and draws two of its
// frames through namedFrames, over a sheet built here in the map's layout:
// the trimmed walk frame's marker texel lands where its untrimmed box puts
// it, and the arm's pivot texel lands on the sprite's position. Not in the
// fixture's tests/ folder, so no `sol test` runs it in the fixture itself.

import { test, expect } from "@solidrt/test"
import type { DecodedImage } from "@solidrt/core"
import { readTexture } from "@solidrt/core/gpu"
import type { TextureId } from "@solidrt/core/gpu"
import { file } from "flux:fs"
import { addSprite, createAtlas, createSpriteLayer, frameSize, namedFrames } from "@solidrt/2d"
import type { ViewHandle } from "@solidrt/2d"

const VIEW = 64
// View pixels per sheet texel.
const SCALE = 4
// The sheet the map describes.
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

// Transparent but for one opaque texel per frame: walk_01 packs 4 x 4 at
// (0, 0), cropped at (2, 1) of its 8 x 8 box, its marker at its (1, 2);
// arm packs 4 x 8 at (10, 0), untrimmed, its pivot texel at its (2, 1).
function heroSheet(): DecodedImage {
  let data = new Uint8Array(SHEET_W * SHEET_H * 4)
  for (let [x, y] of [
    [0 + 1, 0 + 2],
    [10 + 2, 0 + 1],
  ] as const) {
    data.set([255, 255, 255, 255], (y * SHEET_W + x) * 4)
  }
  return { width: SHEET_W, height: SHEET_H, data }
}

test("a converted sprite map draws through namedFrames under the map's own path", async app => {
  let atlas = createAtlas(heroSheet(), { label: "hero-atlas", filter: "nearest" })
  let views: { layer: ReturnType<typeof createSpriteLayer>; view: ViewHandle }[] = []
  // The layers and their views are made in the mount, under its owner.
  await app.mount(() => {
    views = ["walk", "arm"].map(label => {
      let layer = createSpriteLayer([atlas], { capacity: 2, label })
      return { layer, view: layer.createView({ width: VIEW, height: VIEW, clearColor: [0, 0, 0, 0], label }) }
    })
    return (
      <view flexDirection="row">
        {views.map(v => (
          <texture src={v.view.texture} width={VIEW} height={VIEW} />
        ))}
      </view>
    )
  })
  let frames = namedFrames(atlas, await file("assets/hero.xml").json())
  expect(Object.keys(frames)).toEqual(["walk_01.png", "walk_02.png", "arm.png"])

  // Anchored at the bottom center of its 32 x 32 box on (32, 48): the box
  // spans (16, 16) to (48, 48), and the marker at box texel (3, 3).
  let walk = frames["walk_01.png"]
  expect(frameSize(walk, atlas)).toEqual([8, 8])
  addSprite(views[0]!.layer, { x: 32, y: 48, w: 8 * SCALE, h: 8 * SCALE, frame: walk })
  // The arm's anchor is its pivot texel's top-left corner.
  let arm = frames["arm.png"]
  let [w, h] = frameSize(arm, atlas)
  addSprite(views[1]!.layer, { x: 20, y: 24, w: w * SCALE, h: h * SCALE, frame: arm })
  await app.frame()
  expect(painted(views[0]!.view.texture)).toEqual({ x0: 16 + 3 * SCALE, y0: 16 + 3 * SCALE, x1: 16 + 4 * SCALE, y1: 16 + 4 * SCALE })
  expect(painted(views[1]!.view.texture)).toEqual({ x0: 20, y0: 24, x1: 20 + SCALE, y1: 24 + SCALE })
})
