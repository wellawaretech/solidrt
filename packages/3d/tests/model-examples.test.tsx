// The model examples loaded whole: they name assets/model.glb, and the
// asset build stage of `sol test` serves its baked .sol3m under that
// path, so the rover's parts upload with no manual bake and no parser in
// the app. Then wireframe.tsx through its three modes, by its `wire`
// debug command and the space key: every part's draw entry binds the
// index buffer of the mode (read off the draw entries, since the solid
// buffers stay uploaded in every mode), the wheels (a part several nodes
// place, one population) included, whose line material is the instanced
// variant. The examples' frame callbacks keep the frames coming, so the
// test waits on the GPU inventory rather than settling.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"

// The rover's parts, by the labels their index buffers carry.
const PARTS = ["body", "dome", "ring", "spike", "lamp", "wheel.fl"]
// App time the load may take: the read and the image transcode run on
// real threads while the frames step.
const LOAD_MS = 20000

/** The labels of the GPU buffers alive now. */
function bufferLabels(app: TestApp): string[] {
  return (app.gpu().buffers as { label?: string }[]).map(buffer => buffer.label ?? "")
}

/** The labels of the index buffers the draw entries of every draw target
 * bind now: what is drawn, not only what is uploaded. */
function drawnIndices(app: TestApp): string[] {
  let inventory = app.gpu()
  let labels = new Map((inventory.buffers as { id: number; label?: string }[]).map(buffer => [buffer.id, buffer.label ?? ""]))
  let drawn: string[] = []
  let walk = (value: unknown): void => {
    if (Array.isArray(value)) return value.forEach(walk)
    if (value === null || typeof value !== "object") return
    let record = value as { draws?: { indexBuffer?: number }[] }
    for (let draw of record.draws ?? []) if (draw.indexBuffer !== undefined) drawn.push(labels.get(draw.indexBuffer) ?? "")
    Object.values(value).forEach(walk)
  }
  walk(inventory)
  return drawn
}

/** Every part's index buffer of one geometry form ("" for the solid). */
function partIndices(form: string): string[] {
  return PARTS.map(part => part + (form === "" ? "" : "-" + form) + "-indices")
}

async function loadedRover(app: TestApp, entry: () => Promise<unknown>): Promise<void> {
  await app.load(entry)
  await app.until(() => partIndices("").every(label => bufferLabels(app).includes(label)), { maxMs: LOAD_MS })
}

test("model.tsx shows the rover it names as assets/model.glb", async app => {
  await loadedRover(app, () => import("../examples/model.tsx"))
  expect(app.find({ text: "Loading rover..." }).exists).toBe(false)
})

test("model-load.tsx shows the rover it names as assets/model.glb", async app => {
  await loadedRover(app, () => import("../examples/model-load.tsx"))
  expect(app.find({ text: "Loading rover..." }).exists).toBe(false)
})

test("wireframe.tsx cycles every part, the instanced wheels included, through its modes", async app => {
  await loadedRover(app, () => import("../examples/wireframe.tsx"))
  // Every part draws the index buffer of `form`, and none of the others.
  let drawsForm = (form: string) => {
    let drawn = drawnIndices(app)
    expect(partIndices(form).filter(label => !drawn.includes(label))).toEqual([])
    for (let other of ["", "wireframe", "edges"].filter(f => f !== form)) {
      expect(partIndices(other).filter(label => drawn.includes(label))).toEqual([])
    }
  }
  drawsForm("")
  await app.debug("wire", { mode: "edges" })
  await app.frame()
  drawsForm("edges")
  // The space key steps edges -> solid, the first mode.
  await app.key(" ")
  await app.frame()
  drawsForm("")
  await app.debug("wire", { mode: "wireframe" })
  await app.frame()
  drawsForm("wireframe")
  expect(app.find({ text: "Something went wrong" }).exists).toBe(false)
})
