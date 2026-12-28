// The log line of a layout that never settles, as `sol test` prints it: one a
// second at most, however many frames stop at the bound. The line comes from
// the runtime's own logger, which no app code can read, so an app test of a
// project of its own makes it and this one counts it.
import { expect, test } from "flux:test"
import { join } from "flux:path"
import { appTestPassed, NO_CLIENT, sol } from "./assets-harness.ts"
import { withToolProject } from "./run-harness.ts"

const WARNING = "post-layout rounds of a frame"
// Frames of app time, which pass in milliseconds of wall time: far less than
// the second the runtime holds the next line back for.
const FRAMES = 30

const NEVER_SETTLES = `
import { test, expect } from "@solidrt/test"
import { createSignal, onLayout } from "@solidrt/core"

test("a height that grows in every round", async (app) => {
  await app.mount(() => {
    let [height, setHeight] = createSignal(1)
    onLayout(() => setHeight((h) => h + 1))
    return <view width={10} height={height()} />
  })
  await app.frame(${FRAMES})
  let { window } = app.stats({ windowFrames: ${FRAMES} }) as { window: { postLayoutStopped: number } }
  expect(window.postLayoutStopped).toBe(${FRAMES})
})
`

test("a layout that never settles is logged once, not once a frame", async () => {
  await withToolProject(
    "post-layout-warning",
    { "tests/loop.test.tsx": NEVER_SETTLES },
    async (project) => {
      let run = await sol(project, ["test", join("tests", "loop.test.tsx")])
      appTestPassed(run)
      let output = `${run.stdout}${run.stderr}`
      if (output.includes(NO_CLIENT)) return
      expect(output.split(WARNING).length - 1).toBe(1)
    },
  )
})
