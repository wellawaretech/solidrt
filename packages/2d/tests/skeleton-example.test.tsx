// examples/skeleton.tsx loaded whole: the character baked from its
// checked-in .sol2s draws in the world view in its torso's colour, walks
// by a native transition while its walk clip plays and swings its legs
// (the span of the legs across one row changes over a cycle, which the
// slide alone would not), waves on a tap over the walk and goes back to
// the walk alone, and its `state` and `crowd` debug commands report and
// add characters that draw too. The example's clips and transition keep
// the frames coming, so the test steps frames rather than settling.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { readTexture } from "@solidrt/core/gpu"

// The example's world view: its label, its size, the walk's ends and
// time, and where the torso sits above the character's origin (the hip
// 14 px up, the torso 8 more, at the character's scale of 3).
const WORLD = "skeleton-world"
const SIZE = 512
const LEFT = 80
const RIGHT = SIZE - 80
const WALK_MS = 4000
const TORSO_Y = SIZE / 2 - (14 + 8) * 3
// The torso's and the legs' colours in the painted sheet.
const TORSO: [number, number, number] = [70, 110, 200]
const LEG: [number, number, number] = [60, 60, 90]
// A row through the legs, under the hip and above the lower trees' tops
// (they stand 40 px below the walk, 64 px tall), so nothing covers it.
const LEG_ROW = SIZE / 2 - 28
// Frames of one walk cycle (0.75 s at 60 frames a second), and the least
// the legs' span across LEG_ROW changes over it, px: the swing moves it
// by about 16 px, the slide not at all.
const CYCLE_FRAMES = 45
const LEG_SWING_MIN_PX = 8
// Frames to run after the load and after each command.
const FRAMES = 4
// The characters the crowd command adds.
const CROWD = 12
// App time the wave runs to its end and its layer fades back to the walk, ms.
const WAVE_MS = 1500

type State = { walkingRight: boolean; playing: string[]; sprites: number; crowd: number }

function worldPixels(app: TestApp): { width: number; data: Uint8Array } {
  let target = (app.gpu({ label: WORLD }).textures as { id: number }[])[0]!
  return readTexture(target.id as Parameters<typeof readTexture>[0])
}

let is = (data: Uint8Array, at: number, color: [number, number, number]) =>
  data[at] === color[0] && data[at + 1] === color[1] && data[at + 2] === color[2]

/** The pixels of the world view in the torso's colour (its rim aside). */
function torsoPixels(app: TestApp): number {
  let px = worldPixels(app)
  let count = 0
  for (let i = 0; i < px.data.length; i += 4) if (is(px.data, i, TORSO)) count++
  return count
}

/** How wide the legs span across LEG_ROW, px: from the leftmost pixel in
 * their colour to the rightmost (0 without one). */
function legSpan(app: TestApp): number {
  let { width, data } = worldPixels(app)
  let first = -1
  let last = -1
  for (let x = 0; x < width; x++) {
    if (!is(data, (LEG_ROW * width + x) * 4, LEG)) continue
    if (first < 0) first = x
    last = x
  }
  return first < 0 ? 0 : last - first + 1
}

async function frames(app: TestApp, n: number): Promise<void> {
  for (let i = 0; i < n; i++) await app.frame()
}

test("skeleton.tsx draws its character, waves on a tap, and its crowd draws too", async app => {
  await app.load(() => import("../examples/skeleton.tsx"))
  await frames(app, FRAMES)
  let loaded = app.time
  let state = (await app.debug("state")) as State
  expect(state.playing).toEqual(["walk"])
  expect(state.crowd).toBe(0)
  let one = torsoPixels(app)
  expect(one).toBeGreaterThan(100)
  // The walk moves the legs: their span across one row, read every frame
  // of a cycle, opens and closes.
  let spans: number[] = []
  for (let i = 0; i < CYCLE_FRAMES; i++) {
    await app.frame()
    spans.push(legSpan(app))
  }
  expect(Math.min(...spans)).toBeGreaterThan(0)
  expect(Math.max(...spans) - Math.min(...spans)).toBeGreaterThanOrEqual(LEG_SWING_MIN_PX)
  // A tap on the torso where the walk has carried it waves.
  await frames(app, 1)
  let x = LEFT + ((RIGHT - LEFT) * (app.time - loaded)) / WALK_MS
  await app.tap({ x, y: TORSO_Y })
  await frames(app, 1)
  expect(((await app.debug("state")) as State).playing).toEqual(["walk", "wave"])
  let start = app.time
  while (app.time - start < WAVE_MS) await app.frame()
  expect(((await app.debug("state")) as State).playing).toEqual(["walk"])
  // A crowd: each a character more in the layer, each drawing a torso.
  expect(await app.debug("crowd", { count: CROWD })).toEqual({ crowd: CROWD })
  await frames(app, FRAMES)
  let crowded = (await app.debug("state")) as State
  expect(crowded.sprites).toBe(state.sprites + CROWD)
  expect(torsoPixels(app)).toBeGreaterThan(one * (CROWD / 2))
})
