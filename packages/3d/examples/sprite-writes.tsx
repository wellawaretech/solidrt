// A measurement probe for the cost of scale writes and of the spatial
// core's sprite bounds: one population per phase, chosen with the
// `phase` debug command, each driven the way its phase names.
//
//   1. 10,000 plain meshes, a uniform scale pulse written per frame;
//   2. the same meshes, an aspect pulse ([k, 1, 1] times their size);
//   3. 10,000 sprites, a uniform pulse;
//   4. 10,000 sprites, an aspect pulse;
//   5. 10,000 sprites under one group whose scale runs a native
//      transition back and forth: no JS write per frame, every billboard
//      bound moves in the core's flush;
//   6. 10,000 sprites at rest under a still camera: the flush at rest;
//   7. 2,000 sprites, `scene.pick` at 100 points per frame while the
//      camera orbits (the cull pass).
//
// Debug commands: `phase` ({ n } asks for phase n: the frames after it
// tear the running population down, TEARDOWN_SLICE meshes a frame, and
// then build phase n; returns the phase running, 0 while switching, its
// population and the phase asked for) and `stats` (the phase, its
// population, and the median and the samples of the per-frame JS time of
// its write loop - the scale writes, or the picks in phase 7 - over the
// last SAMPLES frames, in ms). Wait until `stats` names the phase before
// reading. Read the frame's CPU numbers and drawCount from the control
// API beside them; quote timings from a release client only.
import { onFrame, pct, render } from "@solidrt/core"
import { add, box, createGroup, createMesh, createSprite, destroy, Scene, setTransform, setTransition, sprite, unlit } from "@solidrt/3d"
import type { MeshNode, SceneHandle, SceneNode, Vec3 } from "@solidrt/3d"
import { registerDebug } from "sol:dev"

// The populations: the big one, and the pick phase's.
const COUNT = 10_000
const PICK_COUNT = 2_000
// The scene target, pixels.
const WIDTH = 960
const HEIGHT = 540
// The grid every population is laid out on: spacing between neighbours
// and the size of one mesh or sprite, world units.
const SPACING = 0.12
const SIZE = 0.08
// The pulse: the scale swings by this fraction of the size, at this rate
// in radians per second.
const PULSE_AMPLITUDE = 0.4
const PULSE_RATE = 3
// Phase 5's group scale: it tweens between 1 and this on y over the
// duration, back and forth.
const STRETCH = 2
const STRETCH_MS = 1000
// Phase 7: picks per frame on a PICK_GRID x PICK_GRID lattice over the
// target, and the camera's orbit period.
const PICK_GRID = 10
const ORBIT_MS = 8000
// Frames the stats keep, for the median.
const SAMPLES = 80
// Meshes destroyed per frame while a phase switch tears the last
// population down: a whole population at once outlasts a debug command's
// time on a debug client.
const TEARDOWN_SLICE = 1000
// The camera's vertical fov, degrees, and its distance and height for
// the grid in view.
const FOV = 50
const EYE_DISTANCE = 16
const EYE_HEIGHT = 2

// The phases there are.
let phases = [1, 2, 3, 4, 5, 6, 7]

let scene: SceneHandle | undefined
let root: SceneNode | null = null
let items: MeshNode[] = []
let phase = 0
let samples: number[] = []
let pulse = 0
// A phase switch: the phase asked for, and the last population on its
// way out (its group, its meshes, how many are destroyed yet).
let requested: number | null = 1
let dyingRoot: SceneNode | null = null
let dying: MeshNode[] = []
let dyingAt = 0

let cubeGeometry = box({ width: 1, height: 1, depth: 1 })
let cubeMaterial = unlit({ color: [0.5, 0.75, 0.95] })
let spriteMaterial = sprite({ shape: "radial", falloff: 2, color: [1, 0.8, 0.45] })

/** Where item i of n stands: a square grid about the origin in the xy plane. */
function gridAt(i: number, n: number): Vec3 {
  let side = Math.ceil(Math.sqrt(n))
  let x = (i % side) - (side - 1) / 2
  let y = Math.floor(i / side) - (side - 1) / 2
  return [x * SPACING, y * SPACING, 0]
}

function request(n: number): void {
  if (!phases.includes(n)) return
  requested = n
  if (root === null) return
  dyingRoot = root
  dying = items
  dyingAt = 0
  root = null
  items = []
  phase = 0
}

function build(n: number): void {
  if (scene === undefined) return
  phase = n
  samples = []
  root = createGroup()
  items = []
  let count = n === 7 ? PICK_COUNT : COUNT
  let sprites = n >= 3
  for (let i = 0; i < count; i++) {
    let mesh = sprites ? createSprite(spriteMaterial) : createMesh(cubeGeometry, cubeMaterial)
    setTransform(mesh, { position: gridAt(i, count), scale: [SIZE, SIZE, SIZE] })
    add(root, mesh)
    items.push(mesh)
  }
  add(scene.root, root)
  if (n === 5) {
    // Declared and written once the group is in the scene, so the write
    // tweens instead of placing the group as it enters.
    let group = root
    let stretched = false
    setTransition(group, { scale: { duration: STRETCH_MS, curve: "linear" } })
    let flip = () => {
      stretched = !stretched
      setTransform(group, { scale: [1, stretched ? STRETCH : 1, 1] })
    }
    group.onTransitionEnd = flip
    flip()
  }
  scene.setCamera({ fov: FOV, position: [0, EYE_HEIGHT, EYE_DISTANCE], target: [0, 0, 0] })
}

function sample(ms: number): void {
  samples.push(ms)
  if (samples.length > SAMPLES) samples.shift()
}

function median(): number | null {
  if (samples.length === 0) return null
  let sorted = [...samples].sort((a, b) => a - b)
  return sorted[sorted.length >> 1]!
}

// Scratch scale, rewritten per write.
let scale: Vec3 = [SIZE, SIZE, SIZE]

function App() {
  // The frame loop and the debug commands live with the app: owned by
  // its root, they go when it does.
  onFrame(tick => {
    if (scene === undefined) return
    if (dyingRoot !== null) {
      let end = Math.min(dyingAt + TEARDOWN_SLICE, dying.length)
      for (; dyingAt < end; dyingAt++) destroy(dying[dyingAt]!)
      if (dyingAt === dying.length) {
        destroy(dyingRoot)
        dyingRoot = null
        dying = []
      }
      return
    }
    if (requested !== null) {
      build(requested)
      requested = null
      return
    }
    if (phase === 1 || phase === 2 || phase === 3 || phase === 4) {
      let k = 1 + PULSE_AMPLITUDE * Math.sin((tick / 1000) * PULSE_RATE)
      let aspect = phase === 2 || phase === 4
      let start = performance.now()
      scale[0] = SIZE * k
      scale[1] = aspect ? SIZE : SIZE * k
      scale[2] = aspect ? SIZE : SIZE * k
      for (let mesh of items) setTransform(mesh, { scale })
      sample(performance.now() - start)
      pulse++
    } else if (phase === 7) {
      let a = ((tick % ORBIT_MS) / ORBIT_MS) * Math.PI * 2
      scene.setCamera({ position: [Math.sin(a) * EYE_DISTANCE, EYE_HEIGHT, Math.cos(a) * EYE_DISTANCE], target: [0, 0, 0] })
      let start = performance.now()
      for (let gy = 0; gy < PICK_GRID; gy++) {
        for (let gx = 0; gx < PICK_GRID; gx++) scene.pick(((gx + 0.5) / PICK_GRID) * WIDTH, ((gy + 0.5) / PICK_GRID) * HEIGHT)
      }
      sample(performance.now() - start)
    }
  })

  registerDebug("phase", (args?: Record<string, unknown>) => {
    if (typeof args?.n === "number") request(args.n)
    return { phase, count: items.length, requested }
  })
  registerDebug("stats", () => ({ phase, count: items.length, medianMs: median(), samples, pulses: pulse }))

  return (
    <window>
      <view width={pct(100)} height={pct(100)}>
        <Scene
          width={WIDTH}
          height={HEIGHT}
          clearColor={[0.06, 0.06, 0.08, 1]}
          label="sprite-writes"
          ref={s => (scene = s)}
        />
      </view>
    </window>
  )
}

render(() => <App />)
