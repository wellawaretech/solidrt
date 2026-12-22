// The launcher's last resort (src/lib/kill-tree.ts, bun code, run here
// through bun): a process and every process below it are killed, and a
// process beside it is not.
import { expect, test } from "flux:test"
import { alive, descendants, kill, pid } from "flux:process"
import { command } from "flux:subprocess"
import { join } from "flux:path"
import { realpath } from "flux:fs"
import { sleeper, until } from "./process-tree.ts"

test("killTree kills a process and the process below it, not one beside it", async () => {
  let parent = await sleeper(true)
  let beside = await sleeper(false)
  try {
    expect(await until(() => descendants(parent.pid!).length === 1)).toBe(true)
    let below = descendants(parent.pid!)[0]!
    let killTree = join(await realpath("../../.."), "src", "lib", "kill-tree.ts")
    let run = `import { killTree } from ${JSON.stringify(killTree)}; killTree(${parent.pid})`
    let killed = await command("bun", ["-e", run]).output()
    expect(killed.success).toBe(true)
    expect(await until(() => !alive(parent.pid!) && !alive(below.pid, below.startedAt))).toBe(true)
    expect(alive(beside.pid!)).toBe(true)
  } finally {
    // Read now: every process still below this test is one it started.
    for (let d of descendants(pid)) kill(d.pid, { startedAt: d.startedAt })
  }
})
