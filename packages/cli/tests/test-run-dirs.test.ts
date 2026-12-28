// The folders `sol test` keeps a run's files in (src/test/run-dir.ts): two
// runs of one project at once, what a run leaves, and what the next removes.

import { test, expect } from "flux:test"
import { dir, file, rm } from "flux:fs"
import { join } from "flux:path"
import { pid as ownPid } from "flux:process"
import { DATA_DIR, testRunDir } from "./assets-harness.ts"
import { msLeft, runSol, withToolProject } from "./run-harness.ts"

// Above every pid of an OS sol runs on (Linux stops at 2^22), so nothing
// runs under it.
const DEAD_PID = 999_999_999

// A test that writes a file, waits until the other run wrote the same one,
// and reads its own back; then one more test, whose engine starts on an
// emptied folder while the other run may still be in its first.
const MEETING = `
import { test, expect } from "flux:test"
import { dir, file } from "flux:fs"
import { argv } from "flux:process"

let [own, other] = argv.slice(-2)
let mark = (name) => "../../../marks/" + name

test("its file is its own", async () => {
  await file("mine.txt").write(own)
  await file(mark(own)).write("")
  while (!(await file(mark(other)).exists())) await new Promise(done => setTimeout(done, 5))
  expect(await file("mine.txt").text()).toBe(own)
  await file(mark(own + "-read")).write("")
  while (!(await file(mark(other + "-read")).exists())) await new Promise(done => setTimeout(done, 5))
})

test("it starts from nothing", async () => {
  expect((await dir(".").entries()).length).toBe(0)
})
`

const PASSING = `
import { test } from "flux:test"
import { file } from "flux:fs"
test("writes", () => file("left.txt").write("left"))
`

test("two runs of one project at once keep their files apart", async () => {
  await withToolProject(
    "two-runs",
    { "tests/meeting.test.ts": MEETING, "marks/readme": "" },
    async (project) => {
      let run = (own: string, other: string) =>
        runSol(project, ["test", "--", own, other], msLeft())
      let runs = await Promise.all([run("a", "b"), run("b", "a")])
      for (let { code, stdout, stderr } of runs) {
        if (code !== 0) throw new Error(`A run failed:\n${stdout}${stderr}`)
        expect(stdout.includes("Tests: 2 passed")).toBe(true)
      }
    },
  )
})

test("a run leaves its folder, and removes those of runs that are over", async () => {
  await withToolProject("run-folders", { "tests/passing.test.ts": PASSING }, async (project) => {
    let folder = (name: string) => join(project, DATA_DIR, name)
    let running = folder(`test-${ownPid}`)
    let over = folder(`test-${DEAD_PID}`)
    let other = folder("test-notes")
    for (let path of [running, over, other]) {
      await dir(path).create()
      await file(join(path, "kept.txt")).write("")
    }
    let { code, stdout, stderr } = await runSol(project, ["test"], msLeft())
    if (code !== 0) throw new Error(`The run failed:\n${stdout}${stderr}`)
    expect(await dir(over).exists()).toBe(false)
    expect(await file(join(running, "kept.txt")).exists()).toBe(true)
    expect(await file(join(other, "kept.txt")).exists()).toBe(true)
    await rm(running, { recursive: true })
    expect(await file(join(await testRunDir(project), "data", "left.txt")).text()).toBe("left")
  })
})
