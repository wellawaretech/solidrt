// A skeletal character in a sprite layer: a cut-out figure with two legs
// on bones of their own and an arm that is one strip bending at the elbow
// (a `bend` part), drawn from a sheet painted in code and a skeleton baked
// from skeleton-rig.skeleton.json by `sol tool 2d/skeleton` (the
// checked-in skeleton-rig.sol2s; bake it again with `bun run sol tool
// 2d/skeleton packages/2d/examples/skeleton-rig.skeleton.json -o
// packages/2d/examples/skeleton-rig.sol2s` after an edit). The character
// walks between trees under `orderBy: "y"` by a native transition, so it
// passes behind the trees above its feet and in front of the ones below,
// and plays its `walk` clip with no frame subscription: the legs swing in
// opposite phase with a stride matched to the transition's speed, so the
// feet barely slide, the arm swings through its bend and the body bobs
// twice a cycle. A tap on it waves on an arm layer (a crossfade from the walk's
// arm and back, the hand closing to a fist on the way up) while the legs
// walk on, and a crowd of standing characters playing `idle` is a debug
// command.
//
// Debug commands: `state` reports the character's place, its clips and
// the layer's sprite count; `crowd` ({ count }) adds that many characters
// playing their idle clip across the world, for the GPU frame time and
// the flush (read `/stats` and `/gpu?label=skeleton-world`).
import { render } from "@solidrt/core"
import type { DecodedImage } from "@solidrt/core"
import { addSkeleton, addSprite, createAtlas, createMixer, createSpriteLayer, decodeSkeleton, namedFrames, setSkeleton, setTransition } from "@solidrt/2d"
import type { FrameTable, SkeletonHandle } from "@solidrt/2d"
import { registerDebug } from "sol:dev"
import rigBytes from "./skeleton-rig.sol2s" with { type: "binary" }
import table from "./skeleton-rig.frames.json"

const SIZE = 512
// The world's walk: the two ends the character turns at, and the time of
// one crossing, ms.
const LEFT = 80
const RIGHT = SIZE - 80
const WALK_MS = 4000
// The character's scale: the sheet is drawn small.
const CHARACTER_SCALE = 3
// The rows the trees stand on, and their count per row.
const TREE_ROWS = [SIZE / 2 - 40, SIZE / 2 + 40]
const TREES_PER_ROW = 4
const TREE_SCALE = 4
// The crossfade into and out of the wave, ms.
const WAVE_FADE_MS = 150
// The sheet: its size, and one opaque colour per frame (premultiplied).
const SHEET = 32
const COLORS: Record<string, [number, number, number]> = {
  torso: [70, 110, 200],
  head: [235, 190, 150],
  limb: [235, 170, 120],
  hand: [240, 200, 160],
  leg: [60, 60, 90],
  tree: [50, 150, 70],
}

/** The sheet, painted in code: each frame of the table a block of its
 * colour with a darker rim. */
function paintSheet(): DecodedImage {
  let data = new Uint8Array(SHEET * SHEET * 4)
  for (let [name, entry] of Object.entries(table as FrameTable)) {
    let color = COLORS[name]!
    for (let y = entry.y; y < entry.y + entry.h; y++) {
      for (let x = entry.x; x < entry.x + entry.w; x++) {
        let rim = x === entry.x || y === entry.y || x === entry.x + entry.w - 1 || y === entry.y + entry.h - 1
        let at = (y * SHEET + x) * 4
        for (let c = 0; c < 3; c++) data[at + c] = rim ? color[c]! / 2 : color[c]!
        data[at + 3] = 255
      }
    }
  }
  return { width: SHEET, height: SHEET, data }
}

function App() {
  let atlas = createAtlas(paintSheet(), { filter: "nearest", label: "skeleton-sheet" })
  let frames = namedFrames(atlas, table as FrameTable)
  let data = decodeSkeleton(rigBytes)
  let layer = createSpriteLayer([atlas], { capacity: 256, orderBy: "y", label: "skeleton-world" })
  let view = layer.createView({ width: SIZE, height: SIZE, clearColor: [0.85, 0.9, 0.8, 1], label: "skeleton-world" })
  for (let y of TREE_ROWS) {
    for (let i = 0; i < TREES_PER_ROW; i++) {
      let x = LEFT + ((RIGHT - LEFT) * (i + 0.5)) / TREES_PER_ROW
      addSprite(layer, { x, y, w: 8 * TREE_SCALE, h: 16 * TREE_SCALE, frame: frames.tree })
    }
  }
  let hero: SkeletonHandle = addSkeleton(layer, data, { pages: [atlas], x: LEFT, y: SIZE / 2, scale: CHARACTER_SCALE })
  // The wave takes the arm alone (the shoulder's subtree, the hand with
  // it), over the walk.
  let mixer = createMixer(hero, { layers: { arm: { mask: { include: ["shoulder"] } } } })
  mixer.play("walk")
  // Walk by a native transition, turning at each end.
  setTransition(hero.group, { position: { duration: WALK_MS, curve: "linear" } })
  let right = true
  let walk = () => {
    setSkeleton(hero, { x: right ? RIGHT : LEFT, scale: [right ? CHARACTER_SCALE : -CHARACTER_SCALE, CHARACTER_SCALE] })
    right = !right
  }
  hero.group.onTransitionEnd = walk
  walk()
  // A tap waves once, then the arm fades back to the walk's.
  hero.group.onTap = () => mixer.play("wave", { layer: "arm", fadeMs: WAVE_FADE_MS, loop: false })
  mixer.onFinish = name => {
    if (name === "wave") mixer.stop({ layer: "arm", fadeMs: WAVE_FADE_MS })
  }
  let crowd: SkeletonHandle[] = []
  registerDebug("state", () => ({ walkingRight: !right, playing: mixer.playing(), sprites: layer.count, crowd: crowd.length }))
  registerDebug("crowd", (args: { count?: number }) => {
      for (let i = 0; i < (args?.count ?? 1); i++) {
        let other = addSkeleton(layer, data, { pages: [atlas], x: LEFT + ((i * 37) % (RIGHT - LEFT)), y: SIZE / 4 + ((i * 53) % (SIZE / 2)), scale: CHARACTER_SCALE })
        createMixer(other).play("idle", { time: (i % 10) / 10 })
        crowd.push(other)
      }
      return { crowd: crowd.length }
  })
  return <texture src={view.texture} width={SIZE} height={SIZE} {...view.handlers} />
}

render(() => (
  <window>
    <App />
  </window>
))
