// The dev server's orderly stop (src/server/stop.ts) on real processes: a
// child with a handle goes with what it started, what is left below the
// server is killed and named, a stop past its deadline ends with 1 and says
// so, and a stop ends the process once. The end-to-end stops are
// dev-server-shutdown.test.ts; these hold the parts a real server never
// reaches on its own (every child it holds a handle for is stopped as a
// tree, so only an `output()` bundle is ever left, and its bounded steps
// fit the deadline).
import { expect, test } from "flux:test"
import { alive, descendants, kill, pid, platform } from "flux:process"
import { command } from "flux:subprocess"
import { collect } from "./dev-server-harness.ts"
import { gone, orderlyStop, reap, stopTree } from "../src/server/stop.ts"
import {
  CHILD_EXIT_WAIT_MS,
  SHUTDOWN_DEADLINE_MS,
  STOP_STEPS_MS,
  TREE_STOP_MS,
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
  for (let d of descendants(pid)) kill(d.pid, { startedAt: d.startedAt })
}

test("stopTree stops a child and what it started, and the reap after finds nothing", async () => {
  try {
    let { parent, grandchild, grandchildStart } = await twoLevels()
    let stopped = await stopTree(parent, TREE_STOP_MS)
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

/** How long past its launcher's exit a held output may stay open in the
 * harness: its drain bound and room for the loop. */
const HELD_PIPE_BUDGET_MS = 3000

/** How long the process that holds the pipe sleeps, in seconds: past the
 * budget, and short, as a failed run cannot kill it. */
const HELD_PIPE_SLEEP_S = 10

if (platform !== "win32") {
  test("a launcher's output read ends after its exit, though a process it left holds the pipe", async () => {
    // A shell that leaves a sleeper with its stdout behind, and exits.
    let launcher = command("sh", ["-c", `sleep ${HELD_PIPE_SLEEP_S} & echo $!`]).spawn()
    await launcher.stdin.close()
    let output: string[] = []
    let started = Date.now()
    await collect(launcher.stdout, output, launcher.status())
    expect(Date.now() - started).toBeLessThan(HELD_PIPE_BUDGET_MS)
    let sleeper = Number(output[0])
    expect(Number.isInteger(sleeper)).toBe(true)
    kill(sleeper)
  })
}
