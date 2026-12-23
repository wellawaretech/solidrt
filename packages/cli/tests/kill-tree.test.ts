// The launcher's last resort (src/lib/kill-tree.ts, bun code, run here
// through bun): a process and every process below it are killed, and a
// process beside it is not; a lifeline guard below it is left, so it ends
// its group, a member that left the tree included.
import { expect, test } from "flux:test"
import { alive, descendants, execPath, kill, pid, platform } from "flux:process"
import { command } from "flux:subprocess"
import { join } from "flux:path"
import { realpath } from "flux:fs"
import { orphanPid, orphanShell, sleeper, until, withScratch } from "./process-tree.ts"

test("killTree kills a process and the process below it, not one beside it", async () => {
  let parent = await sleeper(true)
  let beside = await sleeper(false)
  try {
    expect(await until(() => descendants(parent.pid!).length === 1)).toBe(true)
    let below = descendants(parent.pid!)[0]!
    let run = `import { killTree } from ${JSON.stringify(await killTreeModule())}; killTree(${parent.pid})`
    let killed = await command("bun", ["-e", run]).output()
    expect(killed.success).toBe(true)
    expect(await until(() => !alive(parent.pid!) && !alive(below.pid, below.startedAt))).toBe(true)
    expect(alive(beside.pid!)).toBe(true)
  } finally {
    // Read now: every process still below this test is one it started.
    for (let d of descendants(pid)) kill(d.pid, { startedAt: d.startedAt })
  }
})

/** The path of the bun code under test. */
async function killTreeModule(): Promise<string> {
  return join(await realpath("../../.."), "src", "lib", "kill-tree.ts")
}

if (platform !== "win32") {
  test("isGuardArgs knows a real lifeline guard's command line, and not its child's", async () => {
    let child = command("/bin/sh", ["-c", "sleep 30"], { group: true }).spawn()
    await child.stdin.close()
    try {
      let guards = descendants(pid).filter((entry) => entry.guard)
      expect(guards.length).toBe(1)
      let shown = await command("ps", ["-ww", "-o", "args=", "-p", String(guards[0]!.pid)]).output()
      let run = `import { isGuardArgs } from ${JSON.stringify(await killTreeModule())}
        console.log(JSON.stringify([isGuardArgs(process.env.GUARD_ARGS), isGuardArgs("/bin/sh -c sleep 30")]))`
      let judged = await command("bun", ["-e", run], {
        env: { GUARD_ARGS: String(shown.stdout) },
      }).output()
      expect(JSON.parse(String(judged.stdout))).toEqual([true, false])
    } finally {
      child.kill()
      await child.status()
    }
  })

  test("killTree leaves the lifeline guard, which ends the group with a member that left the tree", async () => {
    await withScratch("kill-tree", async (scratch) => {
      let pidFile = join(scratch, "orphan")
      // A host with a grouped output() in flight, its child's group holding
      // a member outside the tree.
      let script = `import { command } from "flux:subprocess"
        await command("/bin/sh", ["-c", ${JSON.stringify(orphanShell(pidFile))}], { group: true }).output()`
      let host = command(execPath!, ["-"], { stdin: script }).spawn()
      await host.stdin.close()
      let orphan: number | null = null
      try {
        orphan = await orphanPid(pidFile)
        expect(alive(orphan)).toBe(true)
        let run = `import { killTree } from ${JSON.stringify(await killTreeModule())}; killTree(${host.pid})`
        expect((await command("bun", ["-e", run]).output()).success).toBe(true)
        let member = orphan
        expect(await until(() => !alive(member))).toBe(true)
      } finally {
        if (orphan !== null && alive(orphan)) kill(orphan)
        for (let d of descendants(pid)) kill(d.pid, { startedAt: d.startedAt })
      }
    })
  })
}
