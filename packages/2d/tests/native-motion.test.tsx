// Native motion steps before the frame's JS (flux's frame protocol:
// `advance` steps the sprite transitions, then `deliver` hands the frame
// to JS), pinned against a running layer: a transitioned sprite's
// worldPosition read in onFrame is this frame's pose, not the last
// frame's; a sprite added with `from` starts its enter after the frame's
// callbacks, so the late pass and the paint see from, never its added
// pose, and one added in a post-layout round after that round's; a sprite
// let go of before a frame had it plays no exit; a settle handler runs in
// the frame's turn ahead of its onFrame callbacks; and a group's per-axis
// scale transition runs native through a mirror and its collapsed pose. The
// same contract one dimension up is
// packages/3d/tests/native-motion.test.tsx. GPU state, so this is an app
// test, and frames are stepped so each read is at a known app time.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import type { TextureId } from "@solidrt/core/gpu"
import { createSignal, onBeforeRender, onFrame } from "@solidrt/core"
import * as spatial from "flux:spatial"
import type { NodeId } from "flux:spatial"
import { addGroup, addSprite, createAtlas, createSpriteLayer, destroy, setGroup, setSprite, setTransition, worldPosition } from "../src/index.ts"
import type { TransitionEndEvent } from "../src/index.ts"
import type { Sprite, SpriteLayer } from "../src/layer.ts"

const SIZE = 64
// The atlas: one opaque white texel.
const ATLAS = { width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }
// A linear tween over a second to x = 100: app time in ms maps to x / 10.
const DURATION = 1000
const TARGET_X = 100
// A pose read is exact to float rounding; a frame-stale one is a whole
// frame off (1.7 at 60 fps), so the tolerance only absorbs rounding.
const EPSILON = 1e-3

async function mounted<T extends { texture: TextureId }>(app: TestApp, build: () => T): Promise<T> {
  let built!: T
  await app.mount(() => {
    built = build()
    return <texture src={built.texture} width={SIZE} height={SIZE} />
  })
  return built
}

function world() {
  let atlas = createAtlas(ATLAS, { label: "native-motion-atlas" })
  let layer = createSpriteLayer([atlas], { capacity: 8, label: "native-motion" })
  let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0, 0, 0, 0], label: "native-motion" })
  return { atlas, layer, view, texture: view.texture }
}

/** A sprite whose position tweens linearly, sent to x = 100. */
function mover(layer: SpriteLayer, duration = DURATION): Sprite {
  let sprite = addSprite(layer, { x: 0, y: 0, w: 4, h: 4 })
  setTransition(sprite, { position: { duration, curve: "linear" } })
  setSprite(sprite, { x: TARGET_X })
  return sprite
}

let x = (sprite: Sprite) => worldPosition(sprite)![0]

/** Where a linear mover started at `since` is at app time `tick`. */
let expected = (tick: number, since: number) => ((tick - since) * TARGET_X) / DURATION

test("a transitioned sprite's worldPosition read in onFrame is this frame's, not the last frame's", async app => {
  let { layer } = await mounted(app, world)
  // The mount frame is the bootstrap, which stamps no clock: a track
  // written before the first stamp is anchored at the first frame that
  // runs (the startup anchor), so one frame first, and the write below
  // is stamped at the clock as of that frame.
  await app.frame()
  let sprite = mover(layer)
  let since = app.time
  let seen: [tick: number, x: number][] = []
  let stop = onFrame(tick => {
    seen.push([tick, x(sprite)])
  })
  await app.advance(DURATION / 4)
  stop()
  expect(seen.length).toBeGreaterThan(3)
  for (let [tick, px] of seen) expect(Math.abs(px - expected(tick, since))).toBeLessThan(EPSILON)
})

test("a sprite added with from starts after the frame's callbacks: the late pass and the paint see from, never its added pose", async app => {
  let { layer } = await mounted(app, world)
  let inCallbacks: number | null = null
  let inLatePass: number | null = null
  let sprite!: Sprite
  let stopFrame = onFrame(() => {
    if (inCallbacks === null) inCallbacks = x(sprite)
  })
  let stopLate = onBeforeRender(() => {
    if (inLatePass === null) inLatePass = x(sprite)
  })
  // The declaration lands in the tick that added the sprite, so `from`
  // is its enter value.
  sprite = addSprite(layer, { x: TARGET_X, y: 0, w: 4, h: 4 })
  setTransition(sprite, { position: { duration: DURATION, curve: "linear", from: [-TARGET_X, 0] } })
  await app.frame()
  stopFrame()
  stopLate()
  // The frame's callbacks read what the adding code wrote (Unity's Update
  // after Instantiate); the start pass then snaps to from, so the late
  // pass reads the pose the frame draws, at progress 0.
  expect(inCallbacks).toBe(TARGET_X)
  expect(inLatePass).toBe(-TARGET_X)
  expect(x(sprite)).toBe(-TARGET_X)
  await app.frame()
  // The next frame's step moved it exactly one frame along, from from:
  // the enter travels twice TARGET_X, so one frame is twice a mover's.
  let frameMs = 1000 / 60
  expect(Math.abs(x(sprite) - (-TARGET_X + 2 * expected(frameMs, 0)))).toBeLessThan(EPSILON)
})

test("a sprite added in a post-layout round is at its from in that frame, and moves from the next", async app => {
  let sprite: Sprite | undefined
  let layer!: SpriteLayer
  let [height, setHeight] = createSignal(1)
  await app.mount(() => {
    let built = world()
    layer = built.layer
    let added = (height: number) => {
      if (height !== 2) return
      sprite = addSprite(layer, { x: TARGET_X, y: 0, w: 4, h: 4 })
      setTransition(sprite, { position: { duration: DURATION, curve: "linear", from: [-TARGET_X, 0] } })
    }
    return (
      <view>
        <view height={height()} onResize={e => added(e.height)} />
        <texture src={built.texture} width={SIZE} height={SIZE} />
      </view>
    )
  })
  await app.frame()
  setHeight(2)
  await app.frame()
  expect(x(sprite!)).toBe(-TARGET_X)
  await app.frame()
  let frameMs = 1000 / 60
  expect(Math.abs(x(sprite!) - (-TARGET_X + 2 * expected(frameMs, 0)))).toBeLessThan(EPSILON)
})

/** Whether the arena still holds `node`, and whether it is on its way out. */
function held(node: NodeId): "gone" | "leaving" | "live" {
  try {
    return spatial.describeNode(node).leaving ? "leaving" : "live"
  } catch {
    return "gone"
  }
}

test("a sprite let go of before a frame had it plays no exit, and one that was in a frame does", async app => {
  let { layer } = await mounted(app, world)
  await app.frame()
  let leaver = () => {
    let sprite = addSprite(layer, { x: 0, y: 0, w: 4, h: 4 })
    setTransition(sprite, { position: { duration: DURATION, curve: "linear", exit: [TARGET_X, 0] } })
    return sprite
  }
  let brief = leaver()
  let node = brief.node!
  destroy(brief)
  expect(held(node)).toBe("gone")
  let seen = leaver()
  node = seen.node!
  await app.frame()
  destroy(seen)
  expect(held(node)).toBe("leaving")
  await app.settle()
  expect(held(node)).toBe("gone")
})

// The start pass of the frame is behind the callbacks and ahead of the late
// ones, and an element's settle is reported while the frame is drawn: the
// draw starts what those added, so they are in that frame too.
const WAIT_FRAMES = 60
for (let where of ["a late onBeforeRender", "an element's onTransitionEnd"] as const) {
  test(`a sprite added in ${where} is in that frame, and plays its exit from the next one's callbacks`, async app => {
    let layer!: SpriteLayer
    let sprite: Sprite | undefined
    let armed = false
    let add = () => {
      if (!armed) return
      armed = false
      sprite = addSprite(layer, { x: 0, y: 0, w: 4, h: 4 })
      setTransition(sprite, { position: { duration: DURATION, curve: "linear", exit: [TARGET_X, 0] } })
    }
    let [at, setAt] = createSignal(0)
    await app.mount(() => {
      let built = world()
      layer = built.layer
      if (where === "a late onBeforeRender") onBeforeRender(add)
      return (
        <view>
          <view
            height={1}
            transition={{ x: { duration: DURATION / 10, curve: "linear" } }}
            onTransitionEnd={where === "an element's onTransitionEnd" ? add : undefined}
            x={at()}
          />
          <texture src={built.texture} width={SIZE} height={SIZE} />
        </view>
      )
    })
    await app.frame()
    armed = true
    if (where === "an element's onTransitionEnd") setAt(TARGET_X)
    for (let i = 0; i < WAIT_FRAMES && sprite === undefined; i++) await app.frame()
    let node = sprite!.node!
    let after: string | undefined
    let stop = onFrame(() => {
      if (after !== undefined) return
      destroy(sprite!)
      after = held(node)
    })
    await app.frame()
    stop()
    expect(after).toBe("leaving")
    await app.settle()
    expect(held(node)).toBe("gone")
  })
}

test("a settle handler runs in the frame's turn, ahead of its onFrame callbacks", async app => {
  let { layer } = await mounted(app, world)
  let long = mover(layer)
  let short = mover(layer, DURATION / 10)
  let atSettle: number | null = null
  let atFrame: number | null = null
  short.onTransitionEnd = () => {
    atSettle = x(long)
  }
  let stop = onFrame(() => {
    if (atSettle !== null && atFrame === null) atFrame = x(long)
  })
  await app.advance(DURATION / 4)
  stop()
  expect(atSettle).not.toBeNull()
  // The handler fired after the step that moved the long one to this
  // frame's pose, so it read exactly what the frame's callbacks read; a
  // handler run after the previous frame's callbacks would be a frame of
  // progress behind them.
  expect(atFrame).toBe(atSettle)
})

test("a group's scale transition from [-1, 1] to [1, 1] runs native, through the collapsed pose, and settles on scale", async app => {
  let { layer } = await mounted(app, world)
  await app.frame()
  const WIDTH = 20
  let group = addGroup(layer, { x: 32, y: 32, scale: [-1, 1] })
  let sprite = addSprite(layer, { x: 10, y: 0, w: WIDTH, h: 10, parent: group })
  let ends: TransitionEndEvent["component"][] = []
  group.onTransitionEnd = e => ends.push(e.component)
  setTransition(group, { scale: { duration: DURATION, curve: "linear" } })
  await app.frame()
  setGroup(group, { scale: [1, 1] })
  let since = app.time
  let m = new Float64Array(16)
  let seen: [tick: number, x: number][] = []
  let stop = onFrame(tick => {
    spatial.worldMatrix(sprite.node!, m)
    seen.push([tick, m[0]!])
  })
  await app.advance(DURATION / 2 + DURATION / 4)
  stop()
  // No JS wrote between frames: the handle holds the target, the core the
  // flight, on the line from -WIDTH to WIDTH.
  expect([group._scaleX, group._scaleY]).toEqual([1, 1])
  for (let [tick, sx] of seen) expect(Math.abs(sx - WIDTH * (-1 + (2 * (tick - since)) / DURATION))).toBeLessThan(EPSILON * WIDTH)
  expect(seen.some(([, sx]) => sx < 0)).toBe(true)
  expect(seen.some(([, sx]) => sx > 0)).toBe(true)
  expect(ends).toEqual([])
  await app.advance(DURATION / 2)
  expect(ends).toEqual(["scale"])
})
