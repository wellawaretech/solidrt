// loadModel tells the format by content, never by the path: the asset
// build stage serves a source model's baked .sol3m under the source's
// path (assets/model.glb), so a .sol3m under a .glb name loads, and bytes
// that are not a .sol3m reject with the path and what to do, whatever the
// name says. The files are written to the app's private folder and
// removed on every outcome.

import { test, expect } from "@solidrt/test"
import { file } from "flux:fs"
import { box, encodeModel, loadModel } from "../src/index.ts"
import type { ModelData } from "../src/index.ts"

// A .glb header: the "glTF" magic, container version 2, the total length.
const GLB_MAGIC = 0x46546c67
const GLB_VERSION = 2
const GLB_HEADER_BYTES = 12

/** One box under one node: the smallest model the container holds. */
function crateModel(): ModelData {
  return {
    nodes: [{ name: "crate", parent: null, position: [0, 0, 0], rotation: [0, 0, 0, 1], scale: [1, 1, 1] }],
    parts: [{ name: "crate", node: 0, skin: null, material: 0, geometry: box({ width: 1, height: 1, depth: 1 }) }],
    skins: [],
    clips: [],
    materials: [
      {
        name: "paint",
        color: [1, 1, 1, 1],
        map: null,
        doubleSided: false,
        transparent: false,
        alphaMode: "OPAQUE",
        alphaCutoff: 0.5,
        normalMap: null,
        normalScale: 1,
        emissive: [0, 0, 0],
        emissiveIntensity: 1,
        emissiveMap: null,
        metalness: 0,
        roughness: 1,
        metalnessRoughnessMap: null,
      },
    ],
    images: [],
    bounds: new Float32Array([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5]),
  }
}

/** Run `body` with `path` holding `bytes`; the file is removed after. */
async function withFile(path: string, bytes: Uint8Array, body: () => Promise<void>): Promise<void> {
  await file(path).write(bytes)
  try {
    await body()
  } finally {
    await file(path).remove()
  }
}

test("a .sol3m under a .glb name loads", async app => {
  await app.mount(() => <view width={8} height={8} />)
  await withFile("rover.glb", encodeModel(crateModel()), async () => {
    let model = await loadModel("rover.glb", { autoFree: false })
    try {
      expect(model.parts.map(part => part.name)).toEqual(["crate"])
    } finally {
      model.dispose()
    }
  })
})

test("source model bytes under a .sol3m name reject with the path and what to do", async app => {
  await app.mount(() => <view width={8} height={8} />)
  let glb = new Uint8Array(GLB_HEADER_BYTES)
  let view = new DataView(glb.buffer)
  view.setUint32(0, GLB_MAGIC, true)
  view.setUint32(4, GLB_VERSION, true)
  view.setUint32(8, GLB_HEADER_BYTES, true)
  await withFile("x.sol3m", glb, async () => {
    let error = await loadModel("x.sol3m", { autoFree: false }).then(
      () => null,
      (err: unknown) => err,
    )
    expect(error instanceof Error).toBe(true)
    let message = (error as Error).message
    expect(message).toContain("loadModel: x.sol3m: ")
    expect(message).toContain("converted before it reaches the runtime")
  })
})
