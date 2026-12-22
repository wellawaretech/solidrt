// Tests for the atlas frame math (frames.ts): grid slicing against a
// directly-computed oracle across random sheet shapes, spacing, and
// margins, every frame stamped with its atlas's texture, plus namedFrames,
// fullFrame, isFrame, frameShape and the validation throws. Pure-module input only, so
// it runs headless on flux: `sol test packages/2d`. The random inputs come
// from Math.random, which `sol test` seeds: the same on every run, and
// `--seed <n>` tries others.

import { test } from "flux:test"
import type { TextureId } from "@solidrt/core/gpu"
import { FRAME_ANCHORED, FRAME_TRIMMED, frameShape, NOT_A_FRAME, PLAIN_FRAME } from "../src/frames.ts"
import { frameSize, fullFrame, grid, isFrame, namedFrames, writeBox, writeFrame, writeMesh } from "../src/frames.ts"
import { MESH_FLOATS } from "../src/sprite-mesh.ts"

function int(lo: number, hi: number): number {
  return lo + Math.floor(Math.random() * (hi - lo + 1))
}

function fail(msg: string): void {
  throw new Error(msg)
}

function close(a: number, b: number): boolean {
  return Math.abs(a - b) < 1e-9
}

function assertThrows(what: string, fn: () => void) {
  let threw = false
  try {
    fn()
  } catch {
    threw = true
    // expected
  }
  if (!threw) fail(`${what}: expected a throw`)
}

// An atlas record for the slicers: the texture id is a plain number at
// runtime, branded for the checker.
let atlas = (texture: number, width: number, height: number) => ({ texture: texture as unknown as TextureId, width, height })

// Hand-written: a 2x2 grid over a 32x32 sheet is quarters.
test("grid: a 2x2 grid over a 32x32 sheet is quarters", () => {
  let frames = grid(atlas(7, 32, 32), 2, 2)
  if (frames.length !== 4) fail(`2x2 grid has ${frames.length} frames`)
  let f = frames[3]!
  if (!(close(f.u0, 0.5) && close(f.v0, 0.5) && close(f.u1, 1) && close(f.v1, 1))) {
    fail(`2x2 grid frame 3 is (${f.u0}, ${f.v0})-(${f.u1}, ${f.v1}), expected the bottom-right quarter`)
  }
})
// Row-major order: frame[cols] starts the second row.
test("grid: row-major order", () => {
  let frames = grid(atlas(7, 48, 32), 3, 2)
  let second = frames[3]!
  if (!(close(second.u0, 0) && close(second.v0, 0.5))) fail("grid is not row-major")
})
// Every frame carries the atlas's texture: the slicers stamp it, so a
// frame knows which sheet it is cut from and a layer can tell a frame from
// an undeclared sheet apart.
test("grid, namedFrames and fullFrame stamp the atlas's texture on every frame", () => {
  let a = atlas(42, 64, 64)
  for (let f of grid(a, 4, 4)) if ((f.texture as number) !== 42) fail(`grid frame carries texture ${f.texture}`)
  let named = namedFrames(a, { hero: { x: 0, y: 0, w: 16, h: 16 }, tree: { x: 16, y: 0, w: 32, h: 32 } })
  if ((named.hero.texture as number) !== 42 || (named.tree.texture as number) !== 42) fail("namedFrames frame carries another texture")
  let full = fullFrame(a)
  if (!((full.texture as number) === 42 && full.u0 === 0 && full.v0 === 0 && full.u1 === 1 && full.v1 === 1)) {
    fail(`fullFrame is ${JSON.stringify(full)}, expected the unit rect over texture 42`)
  }
})
// A render target used as an atlas is the literal record: any extra
// fields pass through the slicers.
test("grid: an atlas literal with extra fields slices as it is", () => {
  let f = grid({ texture: 1 as unknown as TextureId, width: 64, height: 64, label: "target" } as never, 4, 4)[5]!
  if (!(close(f.u0, 0.25) && close(f.v0, 0.25))) fail("grid over an atlas literal")
})

test("isFrame: a texture id and four numeric UVs, nothing less", () => {
  if (!isFrame({ texture: 3, u0: 0, v0: 0, u1: 1, v1: 1 })) fail("a frame is not a frame")
  if (isFrame({ u0: 0, v0: 0, u1: 1, v1: 1 })) fail("a frame without a texture passed")
  if (isFrame({ texture: -1, u0: 0, v0: 0, u1: 1, v1: 1 })) fail("a negative texture id passed")
  if (isFrame({ texture: 1.5, u0: 0, v0: 0, u1: 1, v1: 1 })) fail("a fractional texture id passed")
  if (isFrame({ texture: 3, u0: 0, v0: 0, u1: 1 })) fail("three UVs passed")
  if (isFrame(null) || isFrame(undefined) || isFrame(4)) fail("a non-object passed")
})

test("frameShape: what a frame brings to a sprite's box, in one check", () => {
  let plain = { texture: 3, u0: 0, v0: 0, u1: 1, v1: 1 }
  let trim = { x0: 0, y0: 0, x1: 0.5, y1: 0.5 }
  if (frameShape(plain) !== PLAIN_FRAME) fail("a plain frame is not plain")
  if (frameShape({ ...plain, anchorX: 0.5 }) !== FRAME_ANCHORED) fail("an anchored frame")
  if (frameShape({ ...plain, anchorY: -1 }) !== FRAME_ANCHORED) fail("a frame anchored on y only")
  if (frameShape({ ...plain, trim }) !== FRAME_TRIMMED) fail("a trimmed frame")
  if (frameShape({ ...plain, anchorX: 0, trim }) !== (FRAME_ANCHORED | FRAME_TRIMMED)) fail("an anchored, trimmed frame")
  // What isFrame refuses, frameShape names NOT_A_FRAME.
  if (frameShape({ ...plain, anchorX: Number.NaN }) !== NOT_A_FRAME) fail("a NaN anchor passed")
  if (frameShape({ ...plain, anchorY: "1" }) !== NOT_A_FRAME) fail("a string anchor passed")
  if (frameShape({ ...plain, trim: { x0: 0.5, y0: 0, x1: 0.5, y1: 1 } }) !== NOT_A_FRAME) fail("an empty trim passed")
  if (frameShape({ ...plain, trim: { x0: 0, y0: 0, x1: 1.5, y1: 1 } }) !== NOT_A_FRAME) fail("a trim past its box passed")
  if (frameShape({ ...plain, trim: null }) !== NOT_A_FRAME) fail("a null trim passed")
  if (frameShape({ u0: 0, v0: 0, u1: 1, v1: 1 }) !== NOT_A_FRAME) fail("a frame without a texture passed")
  if (isFrame({ ...plain, trim: { x0: 0, y0: 0, x1: 2, y1: 1 } })) fail("isFrame took a trim past its box")
})

test("grid, namedFrames and fullFrame: validation throws", () => {
  assertThrows("zero cols", () => grid(atlas(1, 32, 32), 0, 2))
  assertThrows("fractional rows", () => grid(atlas(1, 32, 32), 2, 1.5))
  assertThrows("non-positive sheet", () => grid(atlas(1, 0, 32), 2, 2))
  assertThrows("cells eaten by spacing", () => grid(atlas(1, 8, 8), 8, 1, { spacing: 4 }))
  assertThrows("named non-positive frame", () => namedFrames(atlas(1, 32, 32), { bad: { x: 0, y: 0, w: 0, h: 4 } }))
  assertThrows("named non-positive atlas", () => namedFrames(atlas(1, 0, 32), { a: { x: 0, y: 0, w: 4, h: 4 } }))
  assertThrows("grid without a texture", () => grid({ width: 32, height: 32 } as never, 2, 2))
  assertThrows("fullFrame without a texture", () => fullFrame({ width: 32, height: 32 } as never))
  assertThrows("fullFrame over an empty sheet", () => fullFrame(atlas(1, 32, 0)))
})

// namedFrames maps pixel rects to UVs.
test("namedFrames maps pixel rects to UVs", () => {
  let frames = namedFrames(atlas(1, 64, 32), { hero: { x: 16, y: 8, w: 32, h: 16 } })
  let f = frames.hero
  if (!(close(f.u0, 0.25) && close(f.v0, 0.25) && close(f.u1, 0.75) && close(f.v1, 0.75))) {
    fail(`namedFrames hero is (${f.u0}, ${f.v0})-(${f.u1}, ${f.v1})`)
  }
})

test("grid: every frame lands where the oracle places the cell, over random sheets", () => {
  // Randomized sweep: every frame's pixel rect, reconstructed from its UVs,
  // must land exactly where the oracle places the cell.
  const SWEEPS = 2000
  for (let i = 0; i < SWEEPS; i++) {
    let cols = int(1, 12)
    let rows = int(1, 12)
    let cellW = int(1, 32)
    let cellH = int(1, 32)
    let spacing = int(0, 4)
    let marginX = int(0, 6)
    let marginY = int(0, 6)
    let width = marginX * 2 + cols * cellW + (cols - 1) * spacing
    let height = marginY * 2 + rows * cellH + (rows - 1) * spacing
    let frames = grid(atlas(i, width, height), cols, rows, { cellW, cellH, spacing, marginX, marginY })
    if (frames.length !== cols * rows) fail(`grid(${cols}, ${rows}) returned ${frames.length} frames`)
    let col = int(0, cols - 1)
    let row = int(0, rows - 1)
    let f = frames[row * cols + col]!
    let x = marginX + col * (cellW + spacing)
    let y = marginY + row * (cellH + spacing)
    if ((f.texture as number) !== i) fail(`grid frame carries texture ${f.texture}, expected ${i}`)
    if (
      !(
        close(f.u0 * width, x) &&
        close(f.v0 * height, y) &&
        close(f.u1 * width, x + cellW) &&
        close(f.v1 * height, y + cellH)
      )
    ) {
      fail(
        `grid(${cols}x${rows}, cell ${cellW}x${cellH}, spacing ${spacing}, margin ${marginX}/${marginY}) ` +
          `cell (${col}, ${row}): UV rect maps to (${f.u0 * width}, ${f.v0 * height}), expected (${x}, ${y})`,
      )
    }
  }
})

// writeFrame: the UV-side mirror. flipX swaps u0/u1, flipY v0/v1, both is
// both, and toggling the changed axes on the stored floats undoes it (an
// involution), which is what a flip write without a new frame relies on.
test("writeFrame: the flips mirror the UVs and toggling undoes them", () => {
  let data = new Float32Array(8)
  let f = { u0: 0.1, v0: 0.2, u1: 0.3, v1: 0.4 }
  let expect = (what: string, u0: number, v0: number, u1: number, v1: number) => {
    let same = (i: number, v: number) => data[i] === Math.fround(v)
    if (!(same(4, u0) && same(5, v0) && same(6, u1) && same(7, v1))) {
      fail(`writeFrame ${what}: got [${data[4]}, ${data[5]}, ${data[6]}, ${data[7]}], expected [${u0}, ${v0}, ${u1}, ${v1}]`)
    }
  }
  writeFrame(data, 4, f.u0, f.v0, f.u1, f.v1, false, false)
  expect("plain", 0.1, 0.2, 0.3, 0.4)
  writeFrame(data, 4, f.u0, f.v0, f.u1, f.v1, true, false)
  expect("flipX", 0.3, 0.2, 0.1, 0.4)
  writeFrame(data, 4, f.u0, f.v0, f.u1, f.v1, false, true)
  expect("flipY", 0.1, 0.4, 0.3, 0.2)
  writeFrame(data, 4, f.u0, f.v0, f.u1, f.v1, true, true)
  expect("flipXY", 0.3, 0.4, 0.1, 0.2)
  // Toggle in place: X off again, then Y off again -> back to plain.
  writeFrame(data, 4, data[4]!, data[5]!, data[6]!, data[7]!, true, false)
  expect("toggle X back", 0.1, 0.4, 0.3, 0.2)
  writeFrame(data, 4, data[4]!, data[5]!, data[6]!, data[7]!, false, true)
  expect("toggle Y back", 0.1, 0.2, 0.3, 0.4)
  if (data[0] !== 0 || data[3] !== 0) fail("writeFrame wrote outside its four floats")
})

// The frame table: an entry's anchor and trim become the frame's, the
// trim as fractions of the untrimmed box (left out when the rect is the
// whole box), and frameSize gives the untrimmed size back.
test("namedFrames: an entry's anchor and trim, and frameSize of the untrimmed box", () => {
  let a = atlas(3, 128, 64)
  let frames = namedFrames(a, {
    plain: { x: 0, y: 0, w: 32, h: 16 },
    feet: { x: 32, y: 0, w: 16, h: 32, anchorX: 0.5, anchorY: 1 },
    cropped: { x: 64, y: 0, w: 20, h: 30, anchorX: 0.25, anchorY: 0.75, trim: { x: 6, y: 2, w: 40, h: 40 } },
    whole: { x: 96, y: 0, w: 8, h: 8, trim: { x: 0, y: 0, w: 8, h: 8 } },
    outside: { x: 0, y: 32, w: 8, h: 8, anchorX: -0.5, anchorY: 2 },
  })
  if (frames.plain.anchorX !== undefined || frames.plain.anchorY !== undefined || frames.plain.trim !== undefined) {
    fail("a plain entry grew an anchor or a trim")
  }
  if (frames.feet.anchorX !== 0.5 || frames.feet.anchorY !== 1) fail(`feet anchor is ${frames.feet.anchorX}, ${frames.feet.anchorY}`)
  if (frames.outside.anchorX !== -0.5 || frames.outside.anchorY !== 2) fail("an anchor outside the box is refused")
  let t = frames.cropped.trim
  if (t === undefined || !(close(t.x0, 6 / 40) && close(t.y0, 2 / 40) && close(t.x1, 26 / 40) && close(t.y1, 32 / 40))) {
    fail(`cropped trim is ${JSON.stringify(t)}`)
  }
  // The UV rect stays the packed rect.
  let f = frames.cropped
  if (!(close(f.u0, 64 / 128) && close(f.u1, 84 / 128) && close(f.v0, 0) && close(f.v1, 30 / 64))) {
    fail("the trimmed frame's UVs are not its packed rect")
  }
  if (frames.whole.trim !== undefined) fail("a trim that is the whole box is kept")
  let [w, h] = frameSize(frames.cropped, a)
  if (!(close(w, 40) && close(h, 40))) fail(`frameSize of the cropped frame is ${w} x ${h}, expected its 40 x 40 box`)
  let [pw, ph] = frameSize(frames.plain, a)
  if (!(close(pw, 32) && close(ph, 16))) fail(`frameSize of a plain frame is ${pw} x ${ph}`)
  for (let frame of Object.values(frames)) if (!isFrame(frame)) fail(`namedFrames made a non-frame ${JSON.stringify(frame)}`)
})

test("namedFrames: every bad entry throws, naming it", () => {
  let a = atlas(1, 64, 64)
  let named = (what: string, entry: unknown) => {
    try {
      namedFrames(a, { bad: entry as never })
    } catch (err) {
      if (!String(err).includes("'bad'")) fail(`${what}: the throw does not name the entry: ${err}`)
      return
    }
    fail(`${what}: expected a throw`)
  }
  named("not an object", [0, 0, 4, 4])
  named("a missing field", { x: 0, y: 0, w: 4 })
  named("a non-finite field", { x: NaN, y: 0, w: 4, h: 4 })
  named("a zero size", { x: 0, y: 0, w: 0, h: 4 })
  named("left of the atlas", { x: -1, y: 0, w: 4, h: 4 })
  named("past the atlas", { x: 62, y: 0, w: 4, h: 4 })
  named("below the atlas", { x: 0, y: 61, w: 4, h: 4 })
  named("a non-finite anchor", { x: 0, y: 0, w: 4, h: 4, anchorX: Infinity })
  named("a string anchor", { x: 0, y: 0, w: 4, h: 4, anchorY: "bottom" })
  named("a trim box smaller than the rect", { x: 0, y: 0, w: 8, h: 8, trim: { x: 0, y: 0, w: 6, h: 8 } })
  named("a rect past its trim box", { x: 0, y: 0, w: 8, h: 8, trim: { x: 4, y: 0, w: 10, h: 8 } })
  named("a negative trim offset", { x: 0, y: 0, w: 8, h: 8, trim: { x: -1, y: 0, w: 10, h: 8 } })
  named("a non-finite trim", { x: 0, y: 0, w: 8, h: 8, trim: { x: 0, y: 0, w: NaN, h: 8 } })
})

test("isFrame: the anchor and the trim when present", () => {
  let base = { texture: 3, u0: 0, v0: 0, u1: 1, v1: 1 }
  if (!isFrame({ ...base, anchorX: 0.5, anchorY: -1 })) fail("a finite anchor is refused")
  if (isFrame({ ...base, anchorX: NaN })) fail("a NaN anchor passed")
  if (isFrame({ ...base, anchorY: "top" })) fail("a string anchor passed")
  if (!isFrame({ ...base, trim: { x0: 0.1, y0: 0, x1: 0.9, y1: 1 } })) fail("a trim inside its box is refused")
  if (isFrame({ ...base, trim: { x0: 0.5, y0: 0, x1: 0.5, y1: 1 } })) fail("an empty trim passed")
  if (isFrame({ ...base, trim: { x0: -0.1, y0: 0, x1: 1, y1: 1 } })) fail("a trim past its box passed")
  if (isFrame({ ...base, trim: [0, 0, 1, 1] })) fail("a tuple trim passed")
})

// The node layer's composed box: zeros for a centered, untrimmed sprite,
// the anchor and the trim moving the quad, a flip mirroring it about the
// anchor.
test("writeBox: the composed box", () => {
  let box = new Float32Array(4)
  writeBox(box, 0, 0.5, 0.5, undefined, false, false)
  if (box.some(v => v !== 0)) fail(`a centered, untrimmed box is ${Array.from(box)}`)
  writeBox(box, 0, 0.5, 0.5, undefined, true, true)
  if (box.some(v => v !== 0)) fail("a flip of a centered box moves it")
  // Bottom-center anchor: the quad is [-0.5, -1] to [0.5, 0].
  writeBox(box, 0, 0.5, 1, undefined, false, false)
  if (!(close(box[0]!, 0) && close(box[1]!, -0.5) && close(box[2]!, 0) && close(box[3]!, -0.5))) fail(`bottom anchor box is ${Array.from(box)}`)
  // Left anchor flipped: the quad [0, 1] mirrors to [-1, 0].
  writeBox(box, 0, 0, 0.5, undefined, true, false)
  if (!(close(box[0]! - 0.5, -1) && close(box[2]! + 0.5, 0))) fail(`flipped left anchor box is ${Array.from(box)}`)
  // A trim crops inside the box: the right half of a box anchored at its
  // left edge is [0.5, 1] about the anchor, [0, 0.5] offset from the
  // centered quad's edges; flipped, it mirrors to [-1, -0.5].
  let half = { x0: 0.5, y0: 0, x1: 1, y1: 1 }
  writeBox(box, 0, 0, 0.5, half, false, false)
  if (!(close(box[0]! - 0.5, 0.5) && close(box[2]! + 0.5, 1) && close(box[1]!, 0) && close(box[3]!, 0))) {
    fail(`right-half trim box is ${Array.from(box)}`)
  }
  writeBox(box, 0, 0, 0.5, half, true, false)
  if (!(close(box[0]! - 0.5, -1) && close(box[2]! + 0.5, -0.5))) fail(`flipped right-half trim box is ${Array.from(box)}`)
})

// The slicers' frames are frozen and stamped: a layer's write check
// answers from the stamp. A frame derived by a spread, or an object over
// a frame as its prototype, is a frame of its own and checked field by
// field.
test("grid, namedFrames and fullFrame return frozen frames, checked once", () => {
  let a = atlas(5, 64, 64)
  let named = namedFrames(a, {
    plain: { x: 0, y: 0, w: 16, h: 16 },
    placed: { x: 16, y: 0, w: 8, h: 8, anchorX: 0.5, anchorY: 1, trim: { x: 2, y: 4, w: 16, h: 16 } },
  })
  let sliced = [grid(a, 2, 2)[0]!, fullFrame(a), named.plain, named.placed]
  for (let frame of sliced) {
    if (!Object.isFrozen(frame)) fail(`a sliced frame is not frozen: ${JSON.stringify(frame)}`)
    assertThrows("an edit of a sliced frame", () => {
      ;(frame as { u0: number }).u0 = 0.25
    })
  }
  if (!Object.isFrozen(named.placed.trim)) fail("a sliced frame's trim is not frozen")
  assertThrows("an edit of a sliced frame's trim", () => {
    named.placed.trim!.x0 = 0
  })
  // The stamp answers what the fields say.
  if (frameShape(named.plain) !== PLAIN_FRAME) fail("a sliced plain frame is not plain")
  if (frameShape(named.placed) !== (FRAME_ANCHORED | FRAME_TRIMMED)) fail("a sliced anchored, trimmed frame")
  if (frameShape({ ...named.placed }) !== (FRAME_ANCHORED | FRAME_TRIMMED)) fail("its unstamped copy")
  // The stamp is no field: JSON and a spread leave it behind.
  if (JSON.stringify(named.plain) !== JSON.stringify({ ...named.plain })) fail("the stamp shows in JSON")
  // A spread copy is checked: an anchor it adds counts, a bad one fails.
  if (frameShape({ ...named.plain, anchorX: 1 }) !== FRAME_ANCHORED) fail("a spread copy kept the plain stamp")
  if (isFrame({ ...named.plain, anchorX: Number.NaN })) fail("a spread copy with a NaN anchor passed")
  // An object over the frame as its prototype inherits the stamp, but its
  // own fields are not what the stamp vouches for.
  let over = Object.create(named.plain) as { anchorX: number }
  over.anchorX = Number.NaN
  if (isFrame(over)) fail("an object over a stamped frame answered from the stamp")
})

// A frame name is any string: `__proto__` names a frame like any other,
// it does not set the record's prototype.
test("namedFrames: a frame named __proto__ is a frame of the record", () => {
  let table = JSON.parse('{ "__proto__": { "x": 0, "y": 0, "w": 4, "h": 4 }, "next": { "x": 4, "y": 0, "w": 4, "h": 4 } }') as Record<string, { x: number; y: number; w: number; h: number }>
  let frames = namedFrames(atlas(1, 8, 8), table)
  if (Object.getPrototypeOf(frames) !== Object.prototype) fail("the record's prototype moved")
  if (JSON.stringify(Object.keys(frames)) !== JSON.stringify(["__proto__", "next"])) fail(`the record names ${JSON.stringify(Object.keys(frames))}`)
  let own = Object.getOwnPropertyDescriptor(frames, "__proto__")?.value as unknown
  if (!isFrame(own)) fail("__proto__ is not a frame of the record")
})

test("writeMesh: a mesh of the wrong length throws and leaves the next record alone", () => {
  let data = new Float32Array(MESH_FLOATS * 2).fill(7)
  let frame = { texture: 0 as unknown as TextureId, u0: 0, v0: 0, u1: 1, v1: 1, mesh: { points: new Float32Array(0), packed: new Float32Array(MESH_FLOATS * 2) } }
  assertThrows("a long mesh", () => writeMesh(data, 0, frame))
  for (let i = MESH_FLOATS; i < data.length; i++) if (data[i] !== 7) fail(`next record overwritten at ${i}`)
  frame.mesh.packed = new Float32Array(MESH_FLOATS - 1)
  assertThrows("a short mesh", () => writeMesh(data, 0, frame))
})
