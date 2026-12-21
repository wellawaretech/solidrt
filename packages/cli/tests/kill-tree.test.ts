// The launcher's last resort (src/lib/kill-tree.ts, bun code, run here
// through bun): a process and every process below it are killed, and a
// process beside it is not.
import { expect, test } from "flux:test"
import { alive, descendants, execPath, kill, pid } from "flux:process"
import { command } from "flux:subprocess"
import { join } from "flux:path"
import { realpath } from "flux:fs"

/** How long the tree may take to start, and to be gone once killed. */
const BOUND_MS = 10000

/** How long a sleeper waits on its timer: past the test, which kills it. */
const SLEEP_MS = 60000

/** How often the test looks again. */
const POLL_MS = 10

/** A flux process that waits on a timer past the test; with `child`, it
 * starts one more such process first. */
async function sleeper(child: boolean) {
  let leaf = `setTimeout(() => {}, ${SLEEP_MS})`
  let script = child
    ? `import { command } from "flux:subprocess"
       let child = command(${JSON.stringify(execPath)}, ["-"], { stdin: ${JSON.stringify(leaf)} }).spawn()
       await child.stdin.close()
       ${leaf}`
    : leaf
  let spawned = command(execPath!, ["-"], { stdin: script }).spawn()
  await spawned.stdin.close()
  return spawned
}

async function until(holds: () => boolean) {
  let deadline = Date.now() + BOUND_MS
  while (!holds() && Date.now() < deadline)
    await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
  return holds()
}

test("killTree kills a process and the process below it, not one beside it", async () => {
  let parent = await sleeper(true)
  let beside = await sleeper(false)
  try {
    expect(await until(() => descendants(parent.pid!).length === 1)).toBe(true)
    let below = descendants(parent.pid!)[0]!.pid
    let killTree = join(await realpath("../../.."), "src", "lib", "kill-tree.ts")
    let run = `import { killTree } from ${JSON.stringify(killTree)}; killTree(${parent.pid})`
    let killed = await command("bun", ["-e", run]).output()
    expect(killed.success).toBe(true)
    expect(await until(() => !alive(parent.pid!) && !alive(below))).toBe(true)
    expect(alive(beside.pid!)).toBe(true)
  } finally {
    for (let d of descendants(pid)) kill(d.pid)
  }
})
