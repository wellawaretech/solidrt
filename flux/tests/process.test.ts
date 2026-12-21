// flux:process: liveness and signal listeners.
import { expect, test } from "flux:test"
import { alive, descendants, execPath, kill, on, once, pid, platform } from "flux:process"
import { command } from "flux:subprocess"

test("alive sees its own process and not a free pid", () => {
  expect(alive(pid)).toBe(true)
  expect(alive(4294967294)).toBe(false)
})

// How long the test waits for a child's own child to show up.
const START_MS = 10000
// How long the children wait on their timer: past the test, which kills
// them first.
const SLEEP_MS = 60000
// How often the test looks for the child's child.
const POLL_MS = 10

test("descendants lists a child and its child, parents first", async () => {
  // A flux child that starts a flux child of its own, both waiting on a
  // timer past the test, which kills them. flux reads a script from stdin
  // ("-") to its end.
  let grandchild = `setTimeout(() => {}, ${SLEEP_MS})`
  let script = `
    import { command } from "flux:subprocess"
    let child = command(${JSON.stringify(execPath)}, ["-"], { stdin: ${JSON.stringify(grandchild)} }).spawn()
    await child.stdin.close()
    setTimeout(() => {}, ${SLEEP_MS})
  `
  let child = command(execPath!, ["-"], { stdin: script }).spawn()
  await child.stdin.close()
  try {
    let below: { pid: number; name: string }[] = []
    let deadline = Date.now() + START_MS
    while (Date.now() < deadline) {
      below = descendants(pid)
      if (below.length >= 2) break
      await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
    }
    let pids = below.map((d) => d.pid)
    expect(pids[0]).toBe(child.pid)
    expect(pids.length).toBe(2)
    expect(pids).not.toContain(pid)
    expect(descendants(child.pid!).map((d) => d.pid)).toEqual([pids[1]])
    expect(below[0]!.name.length).toBeGreaterThan(0)
  } finally {
    for (let d of descendants(pid)) kill(d.pid)
  }
  expect(descendants(4294967294)).toEqual([])
})

if (platform !== "win32") {
  test("a resubscribe in one tick keeps the watcher", async () => {
    // off() then on() in one tick must keep the OS watcher: the wakeup from
    // the unsubscribe finds a listener again and reads on, so the next
    // delivery still reaches JS.
    let off = on("SIGUSR1", () => {})
    off()
    let got = new Promise<string>((resolve) => once("SIGUSR1", resolve))
    await command("kill", ["-USR1", String(pid)]).output()
    expect(await got).toBe("SIGUSR1")
  })
}
