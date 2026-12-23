// A group's scale per axis: one cut-out figure drawn twice, the second
// under a group of scale [-1, 1] (its mirror, child turns running the
// other way), a third squashing and stretching between [1.3, 0.8] and
// [0.8, 1.3] (its turned limbs shear, and draw the parallelogram the
// pick uses), and a fourth turning over from [1, 1] to [-1, 1] and back
// as a native transition, through the collapsed pose at its middle. A
// tap names the limb under the pointer. No assets: one white texel,
// tinted per limb.
//
// Debug command for the measurements: `bench` ({ groups, perGroup })
// adds groups of sprites that turn every frame and squash natively, for
// the spatial flush and the GPU frame time (read `/stats`; a release
// client only gives a number worth quoting). The pick's cost is
// pick-bench.tsx.
import { onFrame, render } from "@solidrt/core"
import { addGroup, addSprite, createAtlas, createSpriteLayer, setGroup, setTransition } from "@solidrt/2d"
import type { GroupOptions, SpriteGroup, SpriteHandle as Sprite, SpriteLayerHandle } from "@solidrt/2d"
import { registerDebug } from "sol:dev"

const SIZE = 512
const QUARTER = SIZE / 4
// The squash's two poses and the time it takes between them, ms.
const SQUASH: [number, number] = [1.3, 0.8]
const STRETCH: [number, number] = [0.8, 1.3]
const SQUASH_MS = 700
// The turn-over's time between its two poses, ms.
const TURN_MS = 1200
// The bench groups' turn per frame, radians.
const BENCH_TURN = 0.01

type Limb = { name: string; x: number; y: number; w: number; h: number; rotation: number; tint: [number, number, number, number] }

// The figure in its group's frame: asymmetric, so a mirror shows.
const FIGURE: Limb[] = [
  { name: "body", x: 0, y: 0, w: 30, h: 60, rotation: 0, tint: [0.9, 0.8, 0.3, 1] },
  { name: "head", x: 4, y: -44, w: 26, h: 24, rotation: 0.2, tint: [0.95, 0.6, 0.5, 1] },
  { name: "arm", x: 30, y: -10, w: 44, h: 10, rotation: 0.6, tint: [0.3, 0.7, 0.9, 1] },
  { name: "leg", x: 8, y: 46, w: 12, h: 40, rotation: -0.3, tint: [0.4, 0.8, 0.4, 1] },
]

let names = new Map<Sprite, string>()

function figure(layer: SpriteLayerHandle, x: number, y: number, scale: GroupOptions["scale"]): SpriteGroup {
  let group = addGroup(layer, { x, y, scale })
  for (let limb of FIGURE) {
    let sprite = addSprite(layer, { ...limb, parent: group })
    names.set(sprite, limb.name)
  }
  return group
}

function App() {
  let atlas = createAtlas({ width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }, { label: "mirror-atlas" })
  let layer = createSpriteLayer([atlas], { capacity: 64, label: "mirror" })
  let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0.06, 0.06, 0.1, 1], label: "mirror" })
  figure(layer, QUARTER, QUARTER, 1)
  figure(layer, 3 * QUARTER, QUARTER, [-1, 1])
  let squash = figure(layer, QUARTER, 3 * QUARTER, SQUASH)
  let turn = figure(layer, 3 * QUARTER, 3 * QUARTER, 1)
  setTransition(squash, { scale: { duration: SQUASH_MS, curve: "ease-in-out" } })
  setTransition(turn, { scale: { duration: TURN_MS, curve: "ease-in-out" } })
  let squashed = true
  let turned = false
  squash.onTransitionEnd = () => {
    squashed = !squashed
    setGroup(squash, { scale: squashed ? SQUASH : STRETCH })
  }
  turn.onTransitionEnd = () => {
    turned = !turned
    setGroup(turn, { scale: turned ? [-1, 1] : [1, 1] })
  }
  setGroup(squash, { scale: STRETCH })
  setGroup(turn, { scale: [-1, 1] })
  turned = true
  squashed = false

  let tapped = "none"
  view.listen({
    onTap: e => {
      tapped = e.sprite ? (names.get(e.sprite) ?? "?") : "none"
      console.log("Tapped", tapped)
    },
  })
  registerDebug("tapped", () => tapped)

  // The flush and frame-time bench: groups turning every frame from JS
  // (one write per group) over sprites the core moves with them, each
  // group squashing natively, drawn in the shown view (the layer grows).
  let bench: { group: SpriteGroup; turn: number; squashed: boolean }[] = []
  registerDebug("bench", (args?: { groups?: number; perGroup?: number }) => {
    let groups = args?.groups ?? 100
    let perGroup = args?.perGroup ?? 20
    for (let g = 0; g < groups; g++) {
      let group = addGroup(layer, { x: Math.random() * SIZE, y: Math.random() * SIZE, scale: g % 2 === 0 ? [-1, 1] : SQUASH })
      let entry = { group, turn: 0, squashed: false }
      setTransition(group, { scale: { duration: SQUASH_MS, curve: "linear" } })
      group.onTransitionEnd = () => {
        entry.squashed = !entry.squashed
        setGroup(group, { scale: entry.squashed ? SQUASH : STRETCH })
      }
      setGroup(group, { scale: STRETCH })
      for (let i = 0; i < perGroup; i++) {
        addSprite(layer, { x: Math.random() * 40 - 20, y: Math.random() * 40 - 20, w: 6, h: 3, rotation: Math.random() * Math.PI, parent: group })
      }
      bench.push(entry)
    }
    return { groups: bench.length, sprites: layer.count }
  })
  onFrame(() => {
    for (let entry of bench) {
      entry.turn += BENCH_TURN
      setGroup(entry.group, { rotation: entry.turn })
    }
  })

  return (
    <window alignItems="center" justifyContent="center">
      <texture src={view.texture} width={SIZE} height={SIZE} {...view.handlers} />
    </window>
  )
}

render(() => <App />)
