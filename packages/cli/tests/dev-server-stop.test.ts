// The dev server's orderly stop (src/server/stop.ts) on real processes: a
// child with a handle goes with what it started, what is left below the
// server is killed and named, a stop past its deadline ends with 1 and says
// so, and a stop ends the process once. The end-to-end stops are
// dev-server-shutdown.test.ts; these hold the parts a real server never
// reaches on its own (every child it holds a handle for is stopped as a
// tree, so only an `output()` bundle is ever left, and its bounded steps
// fit the deadline).
import { expect, test } from "flux:test"
import { alive, descendants, kill, pid } from "flux:process"
import { gone, orderlyStop, reap, stopTree } from "../src/server/stop.ts"
import {
  CHILD_EXIT_WAIT_MS,
  SHUTDOWN_DEADLINE_MS,
  STOP_STEPS_MS,
} from "../src/lib/shutdown-bounds.ts"
import { sleeper, until } from "./process-tree.ts"

/** The deadline the stop tests give: short, so the test that waits for it
 * stays quick. */
const SHORT_DEADLINE_MS = 100

/** The parent and the grandchild of a two-level sleeper tree, once both run. */
async function twoLevels() {
  let parent = await sleeper(true)
  expect(await until(() => descendants(parent.pid!).length === 1)).toBe(true)
  let below = descendants(parent.pid!)[0]!
  return { parent, grandchild: below.pid, grandchildStart: below.startedAt }
}

/** Kill what is still below this test: read now, so all of it is ours. */
function killOurs() {
  for (let d of descendants(pid)) kill(d.pid, d.startedAt)
}

test("stopTree stops a child and what it started, and the reap after finds nothing", async () => {
  try {
    let { parent, grandchild, grandchildStart } = await twoLevels()
    let stopped = stopTree(parent)
    expect(stopped.map((proc) => proc.pid)).toEqual([parent.pid!, grandchild])
    await gone(stopped, CHILD_EXIT_WAIT_MS)
    // Gone already: nothing left for the reap to kill and name.
    let lines: string[] = []
    expect(reap(pid, (line) => lines.push(line))).toBe(0)
    expect(lines).toEqual([])
    expect(!alive(parent.pid!) && !alive(grandchild, grandchildStart)).toBe(true)
  } finally {
    killOurs()
  }
})

test("reap kills what still runs below the root and names it", async () => {
  try {
    let { parent, grandchild, grandchildStart } = await twoLevels()
    let lines: string[] = []
    expect(reap(pid, (line) => lines.push(line))).toBe(2)
    expect(lines.length).toBe(1)
    expect(lines[0]).toContain("[cli] Shutdown: killed 2 leftover process(es): ")
    expect(lines[0]).toContain(`${grandchild} `)
    expect(await until(() => !alive(parent.pid!) && !alive(grandchild, grandchildStart))).toBe(true)
  } finally {
    killOurs()
  }
})

test("a stop past its deadline reaps, says so and exits with 1", async () => {
  try {
    let { parent, grandchild, grandchildStart } = await twoLevels()
    let codes: number[] = []
    let lines: string[] = []
    let stop = orderlyStop({
      root: pid,
      deadlineMs: SHORT_DEADLINE_MS,
      log: (line) => lines.push(line),
      error: (line) => lines.push(line),
      release: async () => {},
      // A close that never ends.
      close: () => new Promise<void>(() => {}),
      exit: (code) => codes.push(code),
    })
    void stop.finish(0)
    expect(await until(() => codes.length > 0)).toBe(true)
    expect(codes).toEqual([1])
    expect(lines).toContain(
      `[cli] Shutdown did not finish within ${SHORT_DEADLINE_MS} ms; ending now`,
    )
    expect(lines.some((line) => line.startsWith("[cli] Shutdown: killed 2 leftover"))).toBe(true)
    expect(await until(() => !alive(parent.pid!) && !alive(grandchild, grandchildStart))).toBe(true)
  } finally {
    killOurs()
  }
})

test("an orderly stop releases and exits once, with its code", async () => {
  let codes: number[] = []
  let releases = 0
  let stop = orderlyStop({
    root: pid,
    deadlineMs: SHORT_DEADLINE_MS,
    log: () => {},
    error: (line) => {
      throw new Error(`unexpected: ${line}`)
    },
    release: async () => {
      releases++
    },
    close: async () => {},
    exit: (code) => codes.push(code),
  })
  await stop.release()
  void stop.finish(0)
  // A second stop (a signal during the first) changes nothing.
  void stop.finish(1)
  expect(await until(() => codes.length > 0)).toBe(true)
  // Past the deadline the first stop set: it was cleared with the exit.
  await new Promise<void>((resolve) => setTimeout(resolve, SHORT_DEADLINE_MS * 2))
  expect(codes).toEqual([0])
  expect(releases).toBe(1)
})

test("the stop's bounded steps fit its deadline", () => {
  expect(STOP_STEPS_MS).toBeLessThan(SHUTDOWN_DEADLINE_MS)
})
