// 3D transforms are flat (CSS transform-style: flat, the contract in
// types.d.ts): a child turned in 3D is drawn on its parent's plane, which
// the parent's own transform carries, and it takes the pointer exactly
// where it is drawn. Read off the picture: every red pixel of a leaf under
// nested 3D views takes a tap on the leaf, and no pixel it leaves bare
// does; with one 3D view on the chain the same holds, and its picture is
// what it always was.

import { test, expect } from "@solidrt/test"
import type { Locator, TestApp } from "@solidrt/test"
import * as gui from "flux:test/gui"

// One in this many pixels on each axis is sampled.
const SAMPLE_STEP = 3
// A red pixel: its red channel above this, green and blue below the other
// (an anti-aliased edge blends, so it is neither, and is skipped).
const RED_ABOVE = 200
const OTHER_BELOW = 60
// A bare pixel's alpha is below this.
const BARE_BELOW = 10

type Shade = "red" | "bare" | "edge"

// Every sampled pixel of `area`'s snapshot that is red with red all around
// must reach `leaf` (or the rect it holds); every one bare with bare all
// around must not. Returns how many of each were checked, and the first
// pixels that disagree.
function agreement(area: Locator, leaf: Locator) {
  let image = area.pixels()
  let box = area.box
  let scale = image.width / box.width
  let shade = (column: number, row: number): Shade => {
    if (column < 0 || row < 0 || column >= image.width || row >= image.height) return "bare"
    let at = (row * image.width + column) * 4
    let [r, g, b, a] = [image.data[at]!, image.data[at + 1]!, image.data[at + 2]!, image.data[at + 3]!]
    if (r > RED_ABOVE && g < OTHER_BELOW && b < OTHER_BELOW) return "red"
    return a < BARE_BELOW ? "bare" : "edge"
  }
  let all = (column: number, row: number, want: Shade) => {
    for (let dy = -1; dy <= 1; dy++)
      for (let dx = -1; dx <= 1; dx++) if (shade(column + dx, row + dy) !== want) return false
    return true
  }
  let id = leaf.record.id
  let counted = { red: 0, bare: 0 }
  let wrong: string[] = []
  for (let row = 0; row < image.height; row += SAMPLE_STEP) {
    for (let column = 0; column < image.width; column += SAMPLE_STEP) {
      let want: "red" | "bare" | undefined = all(column, row, "red") ? "red" : all(column, row, "bare") ? "bare" : undefined
      if (want === undefined) continue
      let x = box.x + (column + 0.5) / scale
      let y = box.y + (row + 0.5) / scale
      let hit = gui.hit(x, y)
      let onLeaf = hit.includes(id)
      counted[want]++
      if (onLeaf !== (want === "red")) wrong.push(`${want} pixel at ${x}, ${y}`)
    }
  }
  return { counted, wrong: wrong.slice(0, 5), misses: wrong.length }
}

async function mountTurned(app: TestApp, outer: Record<string, number>, inner: Record<string, number>) {
  let area = app.ref()
  await app.mount(() => (
    <view ref={area} width={400} height={300}>
      <view position="absolute" left={100} top={80} width={220} height={160} {...outer}>
        <view position="absolute" left={40} top={30} width={140} height={100} {...inner}>
          <view label="leaf" position="absolute" left={20} top={20} width={100} height={60}>
            <d-rect color="#ff0000" />
          </view>
        </view>
      </view>
    </view>
  ))
  return { area, leaf: app.find({ label: "leaf" }) }
}

test("a leaf under nested 3D views in perspective takes the pointer where it is drawn", async app => {
  let { area, leaf } = await mountTurned(app, { perspective: 500, rotateY: 0.8 }, { rotateX: 0.9 })
  let result = agreement(area, leaf)
  expect(result.counted.red).toBeGreaterThan(0)
  expect(result.counted.bare).toBeGreaterThan(0)
  expect(result.wrong).toEqual([])
})

test("a leaf under nested orthographic 3D turns takes the pointer where it is drawn", async app => {
  let { area, leaf } = await mountTurned(app, { rotateY: 0.8 }, { rotateX: 0.9 })
  let result = agreement(area, leaf)
  expect(result.counted.red).toBeGreaterThan(0)
  expect(result.wrong).toEqual([])
})

test("a leaf under one 3D view takes the pointer where it is drawn", async app => {
  let { area, leaf } = await mountTurned(app, { perspective: 500, rotateX: 0.6, rotateY: 0.8 }, { rotate: 0.3 })
  let result = agreement(area, leaf)
  expect(result.counted.red).toBeGreaterThan(0)
  expect(result.wrong).toEqual([])
})
