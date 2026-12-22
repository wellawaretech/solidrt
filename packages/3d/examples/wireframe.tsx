// The rover drawn solid, as a wireframe or as its feature edges. Both line
// forms are GEOMETRY: wireframeGeometry lists every edge of a triangle
// geometry once, edgesGeometry only the edges where two faces meet at the
// threshold angle or more (plus the open borders), each as a "lines"
// geometry over the source's OWN vertex array. The topology rides on the
// geometry, so the plain unlit material draws it as lines (its instanced
// variant for the wheels, a part several nodes place), and the vertex
// upload is shared, so a mode costs an index buffer, not a second model.
// The swap is setGeometry + setMaterial on the live mesh: the node, its
// transform and its pointer handlers are untouched. Space, a tap on the
// rover or the `wire` debug command ({ mode }) cycles the modes. The rover
// is assets/model.glb, loaded under <Loading> as in model-load.tsx: the
// asset build stage serves it as its baked .sol3m.
// Run from an app: copy node_modules/@solidrt/3d/assets/model.glb to the
// app's assets/ first; the stage converts it there too.
//
// Under the rover, the debug helpers: gridHelper on its floor and
// axesHelper at the origin (world space, so they stand still while the
// rover turns) and box3Helper around its bounds, turning with it. Lines
// geometry too; the two colored ones draw through one
// unlit({ vertexColors: true }) material.

import { createEffect, createMemo, createSignal, Loading, onFrame, pct, render } from "@solidrt/core"
import { createTexture } from "@solidrt/core/gpu"
import type { TextureId } from "@solidrt/core/gpu"
import { registerDebug } from "sol:dev"
import { add, axesHelper, box3Helper, DirectionalLight, edgesGeometry, equirectToCube, gridHelper, Group, loadModel, Mesh, PerspectiveCamera, Scene, setGeometry, setMaterial, unlit, wireframeGeometry } from "@solidrt/3d"
import type { Geometry, Material, MeshNode, Model, SceneNode } from "@solidrt/3d"

const MODES = ["solid", "wireframe", "edges"] as const
type Mode = (typeof MODES)[number]
// Feature-edge threshold in degrees: above the facet angle of the rover's
// rounded parts, so their seams stay hidden and only rims and creases draw.
const EDGE_ANGLE = 20
const LINE_COLOR: [number, number, number] = [0.85, 0.95, 1]
// The grid's subdivision lines and its two center lines, and the bounds
// box (Three's Box3Helper yellow), against the dark clear color.
const GRID_COLOR: [number, number, number] = [0.3, 0.33, 0.4]
const GRID_CENTER_COLOR: [number, number, number] = [0.6, 0.66, 0.8]
const BOUNDS_COLOR: [number, number, number] = [1, 1, 0]
// Grid cells across the rover's floor.
const GRID_DIVISIONS = 20
// Face edge of the gradient environment cube: a gradient needs no detail.
const ENV_FACE = 16
// The gradient, zenith to nadir, sRGB bytes: sky, horizon, ground, below.
const ENV_ROWS: [number, number, number][] = [
  [96, 122, 168],
  [176, 190, 210],
  [120, 105, 90],
  [60, 52, 45],
]

// A tiny equirectangular panorama turned into the cube the solid rover's
// standard materials light by (see model.tsx).
function gradientEnvironment(): TextureId {
  let px = new Uint8Array(2 * ENV_ROWS.length * 4)
  ENV_ROWS.forEach((c, y) => {
    for (let x = 0; x < 2; x++) px.set([c[0], c[1], c[2], 255], (y * 2 + x) * 4)
  })
  let panorama = createTexture(px, 2, ENV_ROWS.length, { format: "rgba8-srgb", filter: "linear" })
  return equirectToCube(panorama, ENV_FACE, { format: "rgba8-srgb", mipmap: true, label: "gradient-env" })
}

// Per part, what each mode swaps in.
type Look = {
  mesh: MeshNode
  solid: { geometry: Geometry; material: Material }
  wireframe: Geometry
  edges: Geometry
  // The line material: the instanced variant for a part several nodes
  // place (the wheels, one population), the plain one for the others.
  lines: Material
}

// The line material in both variants, made once for every part.
type LineMaterials = { plain: Material; instanced: Material }

// What the loaded rover hands the scene: the model, its framing, the
// helpers, and the per-part looks the mode swaps between.
function buildRover(model: Model, lines: LineMaterials, onTap: () => void) {
  let b = model.bounds
  let center: [number, number, number] = [(b[0]! + b[3]!) / 2, (b[1]! + b[4]!) / 2, (b[2]! + b[5]!) / 2]
  let radius = Math.hypot(b[3]! - b[0]!, b[4]! - b[1]!, b[5]! - b[2]!) / 2
  // The line geometries share the solid's vertices, so building both up
  // front costs their index buffers only.
  let looks: Look[] = model.parts.map(part => ({
    mesh: part.mesh,
    solid: { geometry: part.mesh.geometry, material: part.mesh.material },
    wireframe: wireframeGeometry(part.mesh.geometry),
    edges: edgesGeometry(part.mesh.geometry, EDGE_ANGLE),
    lines: part.instances === undefined ? lines.plain : lines.instanced,
  }))
  for (let part of model.parts) part.mesh.onTap = onTap
  return {
    model,
    center,
    radius,
    looks,
    floor: b[1]!,
    grid: gridHelper({ size: radius * 4, divisions: GRID_DIVISIONS, color: GRID_COLOR, centerColor: GRID_CENTER_COLOR }),
    axes: axesHelper({ size: radius }),
    bounds: box3Helper(b),
  }
}

// Every part's look for the mode: its solid pair, or its line material
// over the mode's line geometry.
function applyMode(looks: Look[], next: Mode): void {
  for (let look of looks) {
    // Each call rebuilds the draw entry, so the intermediate state is
    // always the line material over the solid's triangles - a pipeline
    // unlit has anyway - never the solid material over lines.
    if (next === "solid") {
      setGeometry(look.mesh, look.solid.geometry)
      setMaterial(look.mesh, look.solid.material)
    } else {
      setMaterial(look.mesh, look.lines)
      setGeometry(look.mesh, look[next])
    }
  }
}

function Rover(props: { turn: number; mode: Mode; onCycle: () => void }) {
  let loaded = createMemo(() => loadModel("assets/model.glb", { label: "rover" }))
  // One line material for every part and both line modes, in the two
  // variants a part may need.
  let lines: LineMaterials = { plain: unlit({ color: LINE_COLOR }), instanced: unlit({ color: LINE_COLOR, instanced: true }) }
  let rover = createMemo(() => buildRover(loaded(), lines, () => props.onCycle()))
  let helperLines = unlit({ vertexColors: true })

  // The model loads in solid mode; a mode change swaps every part's look.
  createEffect(
    () => ({ looks: rover().looks, mode: props.mode }),
    ({ looks, mode }, prev) => {
      if (prev === undefined && mode === "solid") return
      applyMode(looks, mode)
    },
  )

  let scene = createMemo(() => {
    let r = rover()
    let cube = gradientEnvironment()
    return (
      <Scene clearColor={[0.1, 0.11, 0.14, 1]} environment={{ cube }} label="wireframe">
        <PerspectiveCamera fov={40} position={[r.center[0] + r.radius * 1.4, r.center[1] + r.radius * 1.1, r.center[2] + r.radius * 2.2]} lookAt={r.center} />
        <DirectionalLight direction={[0.5, -0.8, 0.3]} color={[1, 0.95, 0.85]} intensity={0.9} />
        <Mesh geometry={r.grid} material={helperLines} position={[0, r.floor, 0]} />
        <Mesh geometry={r.axes} material={helperLines} />
        <Group rotation={[0, props.turn, 0]} ref={(g: SceneNode) => add(g, r.model)}>
          <Mesh geometry={r.bounds} material={unlit({ color: BOUNDS_COLOR })} />
        </Group>
      </Scene>
    )
  })

  return <>{scene()}</>
}

function App() {
  let [t, setT] = createSignal(0)
  onFrame(tick => setT(tick / 1000))
  let [mode, setMode] = createSignal<Mode>("solid")
  let cycle = (): void => {
    setMode(MODES[(MODES.indexOf(mode()) + 1) % MODES.length]!)
  }
  registerDebug("wire", (args?: Record<string, unknown>) => {
    if (typeof args?.mode === "string" && (MODES as readonly string[]).includes(args.mode)) setMode(args.mode as Mode)
    else cycle()
  })

  return (
    <window
      onKeyDown={e => {
        if (e.key === " ") cycle()
      }}
    >
      <view width={pct(100)} height={pct(100)}>
        <Loading fallback={<text fontSize={24} color="#8899aa">Loading rover...</text>}>
          <Rover turn={t() / 3} mode={mode()} onCycle={cycle} />
        </Loading>
      </view>
    </window>
  )
}

render(() => <App />)
