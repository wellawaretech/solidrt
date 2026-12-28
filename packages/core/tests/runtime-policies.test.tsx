// runtimePolicies: every member reads back with its `source`, each setter
// round-trips and `null` hands the choice back, and bad input throws a
// TypeError naming the accepted values. The native members (frame pacing,
// the cadence hold, the snapshot raster budget, the power preference) come back over the bus
// after the runtime applied them, so each read after a setter waits for
// the app to settle. Each test leaves the policies as it found them.

import { test, expect } from "@solidrt/test"
import {
  framePacing,
  powerPreference,
  runtimePolicies,
  setCadenceHold,
  setFramePacing,
  setPowerPreference,
  setSnapshotRasterBudget,
  setTextRendering,
  setTouch,
  snapshotRasterBudget,
  textRendering,
  cadenceHold,
} from "@solidrt/core"

const SOURCES = ["runtime", "platform", "app", "env"]
// The runtime's snapshot raster budget in milliseconds (lattice's
// SNAPSHOT_RASTER_BUDGET).
const RUNTIME_BUDGET_MS = 4

test("every member has a source", async app => {
  await app.mount(() => <text>policies</text>)
  expect(Object.keys(runtimePolicies)).toEqual([
    "framePacing",
    "cadenceHold",
    "snapshotRasterBudget",
    "powerPreference",
    "touch",
    "textRendering",
  ])
  for (let key of Object.keys(runtimePolicies)) {
    let value = runtimePolicies[key as keyof typeof runtimePolicies]
    expect(SOURCES).toContain(value.source)
  }
})

test("frame pacing round trip and hand-back", async app => {
  await app.mount(() => <text>pacing</text>)
  setFramePacing("swapPaced")
  await app.settle()
  expect(framePacing()).toEqual({ mode: "swapPaced", source: "app" })
  setFramePacing("vsyncLocked")
  await app.settle()
  expect(framePacing()).toEqual({ mode: "vsyncLocked", source: "app" })
  setFramePacing(null)
  await app.settle()
  // The default follows the test host's touch fact; not pinned here.
  expect(framePacing().source).toBe("runtime")
  expect(["vsyncLocked", "swapPaced"]).toContain(framePacing().mode)
  expect(runtimePolicies.framePacing).toEqual(framePacing())
})

test("snapshot raster budget round trip and hand-back", async app => {
  await app.mount(() => <text>budget</text>)
  expect(snapshotRasterBudget()).toEqual({ ms: RUNTIME_BUDGET_MS, source: "runtime" })
  setSnapshotRasterBudget(0)
  await app.settle()
  expect(snapshotRasterBudget()).toEqual({ ms: 0, source: "app" })
  setSnapshotRasterBudget(Infinity)
  await app.settle()
  expect(snapshotRasterBudget()).toEqual({ ms: Infinity, source: "app" })
  setSnapshotRasterBudget(null)
  await app.settle()
  expect(snapshotRasterBudget()).toEqual({ ms: RUNTIME_BUDGET_MS, source: "runtime" })
})

test("power preference round trip and hand-back", async app => {
  await app.mount(() => <text>power</text>)
  expect(powerPreference().mode).toBe("high-performance")
  expect(powerPreference().source).toBe("runtime")
  setPowerPreference("low-power")
  await app.settle()
  expect(powerPreference()).toEqual({ mode: "low-power", placement: "os", source: "app" })
  setPowerPreference("high-performance")
  await app.settle()
  expect(powerPreference().mode).toBe("high-performance")
  expect(powerPreference().source).toBe("app")
  // Where the threads run follows the machine's cores; not pinned here.
  expect(["fastCores", "os"]).toContain(powerPreference().placement)
  setPowerPreference(null)
  await app.settle()
  expect(powerPreference().source).toBe("runtime")
  expect(runtimePolicies.powerPreference).toEqual(powerPreference())
})

test("cadence hold carries its source and null hands back", async app => {
  await app.mount(() => <text>cadence</text>)
  setCadenceHold("off")
  await app.settle()
  expect(cadenceHold().policy).toBe("off")
  expect(cadenceHold().source).toBe("app")
  setCadenceHold(null)
  await app.settle()
  expect(cadenceHold().source).toBe("runtime")
  expect(() => setCadenceHold("default" as never)).toThrow(TypeError)
  expect(() => setCadenceHold("default" as never)).toThrow("null")
  expect(() => setCadenceHold(0)).toThrow(TypeError)
  expect(() => setCadenceHold(1.5)).toThrow(TypeError)
})

test("validation throws TypeErrors naming the values", async app => {
  await app.mount(() => <text>validation</text>)
  expect(() => setFramePacing("fast" as never)).toThrow(TypeError)
  expect(() => setFramePacing("fast" as never)).toThrow('"vsyncLocked"')
  expect(() => setPowerPreference("default" as never)).toThrow(TypeError)
  expect(() => setPowerPreference("default" as never)).toThrow('"low-power"')
  expect(() => setSnapshotRasterBudget(-1)).toThrow(TypeError)
  expect(() => setSnapshotRasterBudget(Number.NaN)).toThrow(TypeError)
  expect(() => setSnapshotRasterBudget(-Infinity)).toThrow(TypeError)
  expect(() => setSnapshotRasterBudget("4" as never)).toThrow(TypeError)
  expect(() => setTextRendering(4 as never)).toThrow(TypeError)
  expect(() => setTouch(3 as never)).toThrow(TypeError)
  expect(framePacing().source).toBe("runtime")
  expect(snapshotRasterBudget().source).toBe("runtime")
})

test("text rendering source and hand-back", async app => {
  await app.mount(() => <text>text</text>)
  let start = textRendering()
  expect(start.source).toBe("runtime")
  setTextRendering({ hint: "full" })
  await app.settle()
  expect(textRendering().source).toBe("app")
  expect(textRendering().hint).toBe("full")
  setTextRendering(null)
  await app.settle()
  expect(textRendering()).toEqual(start)
  expect(textRendering().coverage).toBe("directWrite")
})
