// Every starter `sol init` writes works as its README and AGENTS.md say, on
// a project written the way init writes it (write-starter.ts): it
// typechecks, its own tests pass, it fits a phone in both orientations, and
// the headless check of the CLI's AGENTS.md (`sol render --settle --strict`)
// passes, so the app comes to rest and logs no error. The project sits in
// the sandbox, below the checkout, whose node_modules it resolves: a real
// install cannot find the 0.0.0 packages of the source.
import { expect, test } from "flux:test"
import { file, realpath, rm } from "flux:fs"
import { join } from "flux:path"
import { cliDir, NO_CLIENT, sol } from "./assets-harness.ts"
import { clientRequired, msLeft, REQUIRE_DEV_CLIENT_ENV, runCommand, type Run } from "./run-harness.ts"

// The layout test the starters do not ship: at each size, every text is whole
// inside the window. The sizes are a small phone's, in both orientations, in
// logical points.
const FITS_TEST = `
import { test, expect } from "@solidrt/test"

for (let [width, height] of [[320, 568], [568, 320]]) {
  test(\`every text fits \${width} x \${height}\`, async app => {
    let root = await app.load(() => import("@/index.tsx"))
    await app.settle()
    let texts = root.findAll({ text: /./, kind: "text" })
    expect(texts.length).toBeGreaterThan(1)
    for (let text of texts) {
      let { x, y, width: w, height: h } = text.box
      let whole = x >= 0 && y >= 0 && x + w <= width && y + h <= height
      expect([text.text, whole]).toEqual([text.text, true])
    }
  }, { size: [width, height] })
}
`

/** Expect that `run` passed; false when this machine has no dev client to
 * run it on, and the run need not have one (assets-harness.ts,
 * appTestPassed). */
function passed(what: string, run: Run): boolean {
  let output = `${run.stdout}${run.stderr}`
  if (output.includes(NO_CLIENT)) {
    if (clientRequired()) throw new Error(`No dev client for ${what}, and ${REQUIRE_DEV_CLIENT_ENV} says one is there:\n${output}`)
    return false
  }
  if (run.code !== 0) throw new Error(`${what} failed:\n${output}`)
  return true
}

/** A starter written into the sandbox, given to `body`, removed on every
 * outcome. */
async function withStarter(name: string, extensions: string[], body: (project: string) => Promise<void>) {
  let project = join(await realpath("."), name)
  await rm(project, { recursive: true, force: true })
  try {
    let script = join(await cliDir(), "tests", "write-starter.ts")
    let written = await runCommand("bun", [script, project, ...extensions], await realpath("."), msLeft())
    if (written.code !== 0) throw new Error(`No starter:\n${written.stderr}`)
    await body(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

const STARTERS: { name: string; extensions: string[]; tests: number }[] = [
  { name: "starter-default", extensions: [], tests: 1 },
  { name: "starter-router", extensions: ["router"], tests: 2 },
  { name: "starter-components", extensions: ["components"], tests: 1 },
  { name: "starter-router-components", extensions: ["router,components"], tests: 2 },
]
// The tests FITS_TEST adds to a starter's own.
const FITS_TESTS = 2

for (let starter of STARTERS) {
  test(`${starter.name} typechecks, passes its tests and fits a phone`, async () => {
    await withStarter(starter.name, starter.extensions, async (project) => {
      passed("sol check", await sol(project, ["check"]))
      await file(join(project, "tests", "fits.test.tsx")).write(FITS_TEST)
      let run = await sol(project, ["test"])
      if (passed("sol test", run)) expect(run.stdout).toContain(`Tests: ${starter.tests + FITS_TESTS} passed`)
    })
  })

  test(`${starter.name} comes to rest in the headless check`, async () => {
    await withStarter(starter.name, starter.extensions, async (project) => {
      // The render keeps its app data in the project, not in the home folder.
      let args = ["--settle", "--strict", "--size", "480x640", "--duration", "1", "--fps", "2", "--data-root", "clients"]
      passed("sol render", await sol(project, ["render", ...args]))
    })
  })
}

test("the basics guide shows the default starter as it is", async () => {
  let root = join(await cliDir(), "..", "..")
  let starter = await file(join(root, "packages/cli/src/init/scaffold/templates/default/index.tsx")).text()
  let guide = await file(join(root, "docs/guides/basics.md")).text()
  expect(guide.includes("```tsx\n" + starter.trimEnd() + "\n```")).toBe(true)
})
