// The dev server's orderly stop (src/server/stop.ts) and the tree stop it
// shares with the asset stage (src/lib/stop-tree.ts) on real processes: a
// child with a handle goes with what it started (a process that left its
// group included), what is left below the
// server is killed and named, a stop past its deadline ends with 1 and says
// so, and a stop ends the process once. The end-to-end stops are
// dev-server-shutdown.test.ts; these hold the parts a real server never
// reaches on its own (every child it holds a handle for is stopped as a
// tree, so only an `output()` bundle is ever left, and its bounded steps
// fit the deadline).
import { expect, test } from "flux:test"
import { alive, descendants, execPath, kill, pid, platform } from "flux:process"
import { command, type Child } from "flux:subprocess"
import { collect } from "./dev-server-harness.ts"
import { orderlyStop, reap } from "../src/server/stop.ts"
import { exited, gone, stopTree } from "../src/lib/stop-tree.ts"
import {
  CHILD_EXIT_WAIT_MS,
  SHUTDOWN_DEADLINE_MS,
  STOP_STEPS_MS,
  TREE_STOP_MS,
} from "../src/lib/shutdown-bounds.ts"
import { orphanPid, orphanShell, sleeper, until, withScratch } from "./process-tree.ts"
import { file, realpath } from "flux:fs"
import { join } from "flux:path"

/** The deadline the stop tests give: short, so the test that waits for it
 * stays quick. */
const SHORT_DEADLINE_MS = 100

/** The parent and the grandchild of a two-level sleeper tree, once both
 * run; with `group`, the parent heads its group, as the server's children
 * do. */
async function twoLevels(group = false) {
  let parent = await sleeper(true, group)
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
    let { parent, grandchild, grandchildStart } = await twoLevels(true)
    let stopped = await stopTree(parent, TREE_STOP_MS)
    expect(stopped.map((proc) => proc.pid)).toEqual([parent.pid!, grandchild])
    await gone(stopped, CHILD_EXIT_WAIT_MS)
    // The status: the group ended, its lifeline guard reaped.
    await exited([parent], CHILD_EXIT_WAIT_MS)
    // Gone already: nothing left for the reap to kill and name.
    let lines: string[] = []
    expect(reap(pid, (line) => lines.push(line), TREE_STOP_MS)).toBe(0)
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
    expect(reap(pid, (line) => lines.push(line), TREE_STOP_MS)).toBe(2)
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
      reapMs: TREE_STOP_MS,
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
    reapMs: TREE_STOP_MS,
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

/** How long the spawning parent of the late-child test waits between two
 * children: often enough that one falls into the moment between a listing
 * and its parent's kill. */
const SPAWN_GAP_S = 0.005

/** How many tries the reference stop gets to leave a stray. */
const STRAY_TRIES = 5

/** How long the late-child test lets the spawner run before the stop, and
 * waits after it for a stray to show. */
const SPAWNING_MS = 300
const STRAY_SETTLE_MS = 200

/** How long each sleeper of the late-child test lives: past SPAWNING_MS and
 * STRAY_SETTLE_MS, so a stray is still there to be seen, and short, so a
 * stray the reference stop leaves before it printed its pid ends by itself
 * while the test waits it out. */
const SLEEPER_MS = 1500

/** A shell that starts a sleeper every SPAWN_GAP_S and prints its pid; the
 * pids printed so far. */
async function spawner() {
  let child = command("sh", [
    "-c",
    `while :; do sleep ${SLEEPER_MS / 1000} & echo $!; sleep ${SPAWN_GAP_S}; done`,
  ]).spawn()
  await child.stdin.close()
  let pids: number[] = []
  let reader = (async () => {
    let decoder = new TextDecoder()
    let rest = ""
    for await (let chunk of child.stdout) {
      rest += decoder.decode(chunk, { stream: true })
      let lines = rest.split("\n")
      rest = lines.pop() ?? ""
      for (let line of lines) if (line.trim()) pids.push(Number(line))
    }
  })()
  return { child, pids, reader }
}

if (platform !== "win32") {
  test("a child started while its parent is being stopped stays in the tree and is stopped", async () => {
    // The stop before the freeze, as a reference: list, kill the parent,
    // kill what was listed. A sleeper started in between goes to init.
    let strays = async (
      stop: (child: Awaited<ReturnType<typeof spawner>>["child"]) => Promise<void>,
    ) => {
      let { child, pids } = await spawner()
      await new Promise<void>((resolve) => setTimeout(resolve, SPAWNING_MS))
      await stop(child)
      await new Promise<void>((resolve) => setTimeout(resolve, STRAY_SETTLE_MS))
      let left = pids.filter((pid) => alive(pid))
      for (let pid of left) kill(pid)
      return left
    }
    let listedOnce = async (child: Awaited<ReturnType<typeof spawner>>["child"]) => {
      let below = descendants(child.pid!)
      child.kill()
      for (let d of below) kill(d.pid, { startedAt: d.startedAt })
    }
    let before = 0
    let lastReference = Date.now()
    try {
      // A stray needs a child started in that moment: a few tries are plenty.
      for (let attempt = 0; attempt < STRAY_TRIES && before === 0; attempt++) {
        before = (await strays(listedOnce)).length
        lastReference = Date.now()
      }
      expect(before).toBeGreaterThan(0)
      let after = await strays(async (child) => {
        await gone(await stopTree(child, TREE_STOP_MS), CHILD_EXIT_WAIT_MS)
      })
      expect(after).toEqual([])
    } finally {
      // A stray the reference stop left before it printed its pid.
      let left = lastReference + SLEEPER_MS - Date.now()
      if (left > 0) await new Promise<void>((resolve) => setTimeout(resolve, left))
    }
  })
}

if (platform !== "win32") {
  test("stopTree lists nothing by a child no longer below the server", async () => {
    // A shell left to init (its parent exits at once) with a sleeper below
    // it: a process with a tree that is not below this test, as the process
    // that got an ended child's pid would be.
    let outer = command("sh", ["-c", 'sh -c "sleep 30; true" & echo $!']).spawn()
    await outer.stdin.close()
    let printed: string[] = []
    await collect(outer.stdout, printed, outer.status())
    let other = Number(printed[0])
    try {
      expect(await until(() => descendants(other).length === 1)).toBe(true)
      let below = descendants(other)[0]!
      let ended = { pid: other, kill: () => {} } as unknown as Child
      expect(await stopTree(ended, TREE_STOP_MS)).toEqual([])
      expect(alive(other)).toBe(true)
      expect(alive(below.pid, below.startedAt)).toBe(true)
    } finally {
      for (let d of descendants(other)) kill(d.pid, { startedAt: d.startedAt })
      kill(other)
    }
  })
}

/** How long the process that leaves the group sleeps, in seconds: past the
 * test, which ends it. */
const LEFT_SLEEP_S = 30

if (platform !== "win32") {
  test("stopTree stops a grandchild that left the child's group, which the group kill does not", async () => {
    // A grouped flux parent that starts a detached sleeper: the sleeper
    // leads a group of its own (setpgid) and is below the parent until the
    // parent ends. Unix only: a Windows job holds every process.
    let script = `import { command } from "flux:subprocess"
      command("sleep", ["${LEFT_SLEEP_S}"], { detached: true }).spawn()
      setTimeout(() => {}, ${LEFT_SLEEP_S * 1000})`
    let held: { pid: number; startedAt: number }[] = []
    let start = async () => {
      let parent = command(execPath!, ["-"], { stdin: script, group: true }).spawn()
      await parent.stdin.close()
      expect(await until(() => descendants(parent.pid!).length === 1)).toBe(true)
      let below = descendants(parent.pid!)[0]!
      held.push({ pid: below.pid, startedAt: below.startedAt })
      return { parent, left: below }
    }
    try {
      // The group kill alone: the sleeper lives on.
      let first = await start()
      first.parent.kill()
      await first.parent.status()
      expect(alive(first.left.pid, first.left.startedAt)).toBe(true)
      // stopTree: frozen as part of the tree, then killed.
      let second = await start()
      let stopped = await stopTree(second.parent, TREE_STOP_MS)
      expect(stopped.some((proc) => proc.pid === second.left.pid)).toBe(true)
      await gone(stopped, CHILD_EXIT_WAIT_MS)
      expect(await until(() => !alive(second.left.pid, second.left.startedAt))).toBe(true)
    } finally {
      for (let proc of held) kill(proc.pid, { startedAt: proc.startedAt })
    }
  })
}

if (platform !== "win32") {
  test("the reap leaves a lifeline guard, uncounted and unnamed, and the host's exit ends its group", async () => {
    // A host with a grouped output() in flight whose group holds a member
    // outside the tree, that reaps below itself and exits, as a stopping
    // server does. Bundled by bun, as flux resolves no file imports.
    await withScratch("reap", async (scratch) => {
      let pidFile = join(scratch, "orphan")
      let stop = join(await realpath("../../.."), "src", "server", "stop.ts")
      let source = `import { command } from "flux:subprocess"
        import { descendants, exit, pid } from "flux:process"
        import { file } from "flux:fs"
        import { reap } from ${JSON.stringify(stop)}
        let running = command("/bin/sh", ["-c", ${JSON.stringify(orphanShell(pidFile))}], { group: true }).output()
        while (!(await file(${JSON.stringify(pidFile)}).exists())) await new Promise((resolve) => setTimeout(resolve, 10))
        let guards = descendants(pid).filter((entry) => entry.guard).map((entry) => entry.pid)
        let others = descendants(pid).filter((entry) => !entry.guard).length
        let lines = []
        let count = reap(pid, (line) => lines.push(line), ${TREE_STOP_MS})
        console.log(JSON.stringify({ guards, others, count, lines }))
        exit(0)`
      await file(join(scratch, "host.ts")).write(source)
      let host = join(scratch, "host.js")
      let built = await command("bun", [
        "build",
        join(scratch, "host.ts"),
        "--external",
        "flux:*",
        "--outfile",
        host,
      ]).output()
      expect(built.success).toBe(true)
      let orphan: number | null = null
      try {
        let ran = await command(execPath!, [host], { timeoutMs: SHUTDOWN_DEADLINE_MS }).output()
        orphan = await orphanPid(pidFile)
        let said = JSON.parse(String(ran.stdout).trim().split("\n").pop()!) as {
          guards: number[]
          others: number
          count: number
          lines: string[]
        }
        expect(said.guards.length).toBe(1)
        // What the child's tree holds (the shell, or the sleep it became);
        // not the guard.
        expect(said.count).toBe(said.others)
        expect(said.count).toBeGreaterThan(0)
        expect(said.lines.join("\n")).not.toContain(`${said.guards[0]} `)
        let member = orphan
        expect(await until(() => !alive(member))).toBe(true)
      } finally {
        if (orphan !== null && alive(orphan)) kill(orphan)
      }
    })
  })
}
