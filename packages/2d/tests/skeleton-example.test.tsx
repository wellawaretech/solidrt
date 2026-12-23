// examples/skeleton.tsx loaded whole: the character baked from its
// checked-in .sol2s draws in the world view in its torso's colour, walks
// by a native transition while its idle clip plays, waves on a tap and
// goes back to idle, and its `state` and `crowd` debug commands report and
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
// The torso's colour in the painted sheet.
const TORSO: [number, number, number] = [70, 110, 200]
// Frames to run after the load and after each command.
const FRAMES = 4
// The characters the crowd command adds.
const CROWD = 12
// App time the wave runs to its end and back to idle, ms.
const WAVE_MS = 1500

type State = { walkingRight: boolean; playing: string[]; sprites: number; crowd: number }

/** The pixels of the world view in the torso's colour (its rim aside). */
function torsoPixels(app: TestApp): number {
  let target = (app.gpu({ label: WORLD }).textures as { id: number }[])[0]!
  let px = readTexture(target.id as Parameters<typeof readTexture>[0])
  let count = 0
  for (let i = 0; i < px.data.length; i += 4) {
    if (px.data[i] === TORSO[0] && px.data[i + 1] === TORSO[1] && px.data[i + 2] === TORSO[2]) count++
  }
  return count
}

async function frames(app: TestApp, n: number): Promise<void> {
  for (let i = 0; i < n; i++) await app.frame()
}

test("skeleton.tsx draws its character, waves on a tap, and its crowd draws too", async app => {
  await app.load(() => import("../examples/skeleton.tsx"))
  await frames(app, FRAMES)
  let loaded = app.time
  let state = (await app.debug("state")) as State
  expect(state.playing).toEqual(["idle"])
  expect(state.crowd).toBe(0)
  let one = torsoPixels(app)
  expect(one).toBeGreaterThan(100)
  // A tap on the torso where the walk has carried it waves.
  await frames(app, 1)
  let x = LEFT + ((RIGHT - LEFT) * (app.time - loaded)) / WALK_MS
  await app.tap({ x, y: TORSO_Y })
  await frames(app, 1)
  expect(((await app.debug("state")) as State).playing).toContain("wave")
  let start = app.time
  while (app.time - start < WAVE_MS) await app.frame()
  expect(((await app.debug("state")) as State).playing).toEqual(["idle"])
  // A crowd: each a character more in the layer, each drawing a torso.
  expect(await app.debug("crowd", { count: CROWD })).toEqual({ crowd: CROWD })
  await frames(app, FRAMES)
  let crowded = (await app.debug("state")) as State
  expect(crowded.sprites).toBe(state.sprites + CROWD)
  expect(torsoPixels(app)).toBeGreaterThan(one * (CROWD / 2))
})
