// The cost of `layer.pick` over many floored sprites: the measurement
// probe for the pick's candidate search (how far a floored sprite reaches
// past its box). It uses only the API the layer has had since the screen
// floor came in (a uniform group scale, a wide sprite), so the same file
// gives the number before and after a change to the search: run it on
// both builds, release clients only.
//
// Debug command `pickBench` ({ count?, picks?, moving? }): builds (or
// keeps, for the same count) a layer of `count` sprites 4 x 1 under one
// group of scale 2, each floored at FLOOR view pixels, then times `picks`
// calls of `layer.pick` at points drawn before the clock starts. With
// `moving`, the group runs a long native scale transition, so a later
// call times the picks while it is in flight (call once to build, let a
// few frames pass, call again). It answers what a report needs: the
// counts, the hits, the total and per-pick milliseconds.
import { onFrame, render } from "@solidrt/core"
import { addGroup, addSprite, createAtlas, createSpriteLayer, setGroup, setTransition } from "@solidrt/2d"
import type { SpriteLayerHandle } from "@solidrt/2d"
import { registerDebug } from "sol:dev"

// The floor every bench sprite holds, view pixels.
const FLOOR = 12
// The world the sprites and the pick points spread over, layer pixels.
const EXTENT = 4000
// The group's scale at rest, and where its transition heads.
const GROUP_SCALE = 2
const MOVING_SCALE = 3
// A transition long enough to stay in flight across a measurement, ms.
const MOVING_MS = 60000

type Bench = { layer: SpriteLayerHandle; count: number; moving: boolean }

function App() {
  let atlas = createAtlas({ width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }, { label: "pick-bench-atlas" })
  let bench: Bench | null = null
  let frames = 0
  onFrame(() => frames++)

  let build = (count: number, moving: boolean): Bench => {
    bench?.layer.dispose()
    // Made and disposed by the command, outside any reactive owner.
    let layer = createSpriteLayer([atlas], { capacity: count, label: "pick-bench", autoFree: false })
    let group = addGroup(layer, { scale: GROUP_SCALE })
    for (let i = 0; i < count; i++) {
      addSprite(layer, { x: Math.random() * EXTENT, y: Math.random() * EXTENT, w: 4, h: 1, minScreenPx: FLOOR, parent: group })
    }
    if (moving) {
      setTransition(group, { scale: { duration: MOVING_MS, curve: "linear" } })
      setGroup(group, { scale: MOVING_SCALE })
    }
    return { layer, count, moving }
  }

  registerDebug("pickBench", (args?: { count?: number; picks?: number; moving?: boolean }) => {
    let count = args?.count ?? 3000
    let picks = args?.picks ?? 1000
    let moving = args?.moving ?? false
    let built = bench === null || bench.count !== count || bench.moving !== moving
    if (built) bench = build(count, moving)
    let layer = bench!.layer
    let points = new Float64Array(picks * 2)
    for (let i = 0; i < points.length; i++) points[i] = Math.random() * EXTENT * GROUP_SCALE
    // One pick first, so the timed ones find the batch flushed.
    layer.pick(0, 0)
    let hits = 0
    let start = performance.now()
    for (let i = 0; i < picks; i++) hits += layer.pick(points[i * 2]!, points[i * 2 + 1]!).length
    let totalMs = performance.now() - start
    return { count, picks, moving, built, frames, hits, totalMs, msPerPick: totalMs / picks }
  })

  return (
    <window alignItems="center" justifyContent="center">
      <text>pick-bench: drive it with the pickBench debug command</text>
    </window>
  )
}

render(() => <App />)
