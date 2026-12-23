// The asset stage and the processes of its tools (src/stage/process.ts),
// end to end with the real `sol assets` on a copy of fixtures/assets-app,
// as asset-stage.test.ts: a failing tool fails the command with its
// message, and a slow one is stopped at its bound, also when a child of it
// holds its output, and the child ends with it; a tool that exits and
// leaves such a child converts, and the child is ended and logged; a
// SIGTERM to `sol assets` ends its stage, its tools and what they started;
// a stage killed hard takes its tools and what they started with it.
import { expect, test } from "flux:test"
import { join } from "flux:path"
import { alive, descendants, kill, platform } from "flux:process"
import { command } from "flux:subprocess"
import { filesBelow } from "../src/stage/cache.ts"
import { signalExitCode } from "../src/lib/signals.ts"
import { editConfig, lineOf, sol, startSol, UPPER, withProject } from "./assets-harness.ts"

// The bound of the timeout case, and how long its tool waits: far past it.
const SHORT_TIMEOUT_MS = 300
const LONG_WAIT_MS = 30000
// How long after a tool's bound its stage may take to end: the kill, the
// listing and the exit of two processes.
const KILL_GRACE_MS = 3000
// The bound of the case whose tool exits and leaves a child holding its
// output: far past the output's drain, well inside the test's time.
const CHILD_BOUND_MS = 15000
// How long a tool, or a process it started, may outlive the stage that
// ended it.
const STOP_GRACE_MS = 3000
// How often `endsSoon` looks again.
const POLL_MS = 25

/** Whether the process `pid` is gone within STOP_GRACE_MS. */
async function endsSoon(pid: number): Promise<boolean> {
  let end = Date.now() + STOP_GRACE_MS
  while (alive(pid) && Date.now() < end) await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
  return !alive(pid)
}

test("a failing tool fails the command with its message, and a slow one is stopped at its bound", async () => {
  await withProject("failing", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { fail: true } })
    })
    let failed = await sol(project, ["assets", "--json"])
    expect(failed.code).toBe(1)
    expect(failed.stdout).toBe("")
    expect(failed.stderr).toContain("assets/b.txt: ./scripts/upper.ts: upper: fails on purpose\n")
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[solidrt.assets.files.length - 1] = { match: "assets/b.txt", tool: UPPER, options: { waitMs: LONG_WAIT_MS }, timeoutMs: SHORT_TIMEOUT_MS }
    })
    let started = Date.now()
    let slow = await sol(project, ["assets"])
    expect(slow.code).toBe(1)
    expect(slow.stderr).toContain(`still running after ${SHORT_TIMEOUT_MS} ms, so it was stopped`)
    expect(Date.now() - started < LONG_WAIT_MS).toBe(true)
  })
})

test("a tool killed at its bound ends the stage then, though a child of it holds its output, and the child with it", async () => {
  await withProject("child", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { childMs: LONG_WAIT_MS, waitMs: LONG_WAIT_MS }, timeoutMs: SHORT_TIMEOUT_MS })
    })
    let run = await startSol(project, ["assets"])
    let child: number | null = null
    try {
      let line = await lineOf(run, "assets/b.txt: child pid ")
      child = Number(line.text.slice(line.text.lastIndexOf(" ") + 1))
      let ended = await run.done
      expect(ended.code).toBe(1)
      expect(ended.at - line.at < SHORT_TIMEOUT_MS + KILL_GRACE_MS).toBe(true)
      await lineOf(run, `still running after ${SHORT_TIMEOUT_MS} ms, so it was stopped`)
      expect(await endsSoon(child)).toBe(true)
    } finally {
      if (child !== null && alive(child)) kill(child)
    }
  })
})

test("a tool that exits and leaves a child holding its output converts, and the child is ended and logged", async () => {
  await withProject("child-exit", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { childMs: LONG_WAIT_MS }, timeoutMs: CHILD_BOUND_MS })
    })
    let run = await startSol(project, ["assets"])
    let child: number | null = null
    try {
      let line = await lineOf(run, "assets/b.txt: child pid ")
      child = Number(line.text.slice(line.text.lastIndexOf(" ") + 1))
      let ended = await run.done
      expect(ended.code).toBe(0)
      expect(ended.at - line.at < CHILD_BOUND_MS).toBe(true)
      await lineOf(run, "assets/b.txt: the tool left processes in its group; the group was ended")
      expect(await endsSoon(child)).toBe(true)
    } finally {
      if (child !== null && alive(child)) kill(child)
    }
  })
})

test("a SIGTERM to sol assets ends its stage, its tools and what they started, and leaves no pin", async () => {
  // A SIGTERM is Unix only (the test sends it with kill(1)); a stage
  // killed hard is the case below, on every system.
  if (platform === "win32") return
  await withProject("sigterm", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[2].options = { waitMs: LONG_WAIT_MS }
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { childMs: LONG_WAIT_MS, waitMs: LONG_WAIT_MS } })
    })
    let run = await startSol(project, ["assets"])
    let tool: number | null = null
    let child: number | null = null
    try {
      let line = await lineOf(run, "assets/sub/c.rev: pid ")
      tool = Number(line.text.slice(line.text.lastIndexOf(" ") + 1))
      await lineOf(run, "assets/sub/c.rev: read")
      let started = await lineOf(run, "assets/b.txt: child pid ")
      child = Number(started.text.slice(started.text.lastIndexOf(" ") + 1))
      await lineOf(run, "assets/b.txt: read")
      let signalled = await command("kill", ["-TERM", String(run.pid)]).output()
      expect(signalled.success).toBe(true)
      expect((await run.done).code).toBe(signalExitCode("SIGTERM"))
      expect(await endsSoon(tool)).toBe(true)
      expect(await endsSoon(child)).toBe(true)
      expect(await filesBelow(join(project, ".solidrt-data", "assets", "pins"))).toEqual([])
    } finally {
      if (tool !== null && alive(tool)) kill(tool)
      if (child !== null && alive(child)) kill(child)
    }
  })
})

/** The process below `root` that `pid` is the direct child of: of the
 * processes whose tree holds `pid`, the last listed (parents come first). */
function parentOf(root: number, pid: number) {
  let holders = descendants(root).filter(
    (entry) => entry.pid !== pid && descendants(entry.pid, entry.startedAt).some((below) => below.pid === pid),
  )
  return holders[holders.length - 1]
}

test("a stage killed hard takes its tools and what they started with it", async () => {
  // Unix: each tool's lifeline guard, a child of the stage, reads end of
  // file and ends the tool's group; Windows: the tool's job closes with the
  // stage.
  await withProject("killed", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[2].options = { waitMs: LONG_WAIT_MS }
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { childMs: LONG_WAIT_MS, waitMs: LONG_WAIT_MS } })
    })
    let run = await startSol(project, ["assets"])
    let tool: number | null = null
    let child: number | null = null
    try {
      let line = await lineOf(run, "assets/sub/c.rev: pid ")
      tool = Number(line.text.slice(line.text.lastIndexOf(" ") + 1))
      await lineOf(run, "assets/sub/c.rev: read")
      let started = await lineOf(run, "assets/b.txt: child pid ")
      child = Number(started.text.slice(started.text.lastIndexOf(" ") + 1))
      await lineOf(run, "assets/b.txt: read")
      let stage = parentOf(run.pid, tool)
      expect(stage).toBeDefined()
      expect(kill(stage!.pid, { startedAt: stage!.startedAt })).toBe(true)
      expect(await endsSoon(tool)).toBe(true)
      expect(await endsSoon(child)).toBe(true)
      await run.done
    } finally {
      if (tool !== null && alive(tool)) kill(tool)
      if (child !== null && alive(child)) kill(child)
    }
  })
})
