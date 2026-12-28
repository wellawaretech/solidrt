// flux:process: liveness and signal listeners.
import { expect, test } from "flux:test"
import {
  alive,
  collectGarbage,
  descendants,
  execPath,
  ignoredAtStart,
  kill,
  memoryUsage,
  on,
  once,
  pid,
  platform,
} from "flux:process"
import { command } from "flux:subprocess"

test("alive sees its own process and not a free pid", () => {
  expect(alive(pid)).toBe(true)
  expect(alive(4294967294)).toBe(false)
})

// A buffer large enough to stand out in the heap's size.
const LARGE_BYTES = 4 * 1024 * 1024
// Bytes besides the buffer that may come or go meanwhile.
const HEAP_NOISE_BYTES = 512 * 1024

type Cycle = { self?: unknown; bytes?: ArrayBuffer }

// A buffer in a cycle: once dropped, only a collection frees it.
function makeCycle(): Cycle {
  let cycle: Cycle = {}
  cycle.self = cycle
  cycle.bytes = new ArrayBuffer(LARGE_BYTES)
  return cycle
}

test("collectGarbage frees a cycle, and memoryUsage follows it", () => {
  collectGarbage()
  let before = memoryUsage()
  expect(before.rss).toBeGreaterThan(before.heapUsed)
  let cycle: Cycle | undefined = makeCycle()
  // Read with the cycle alive: a script's engine collects as it allocates.
  let grown = memoryUsage()
  cycle = undefined
  expect(grown.heapUsed - before.heapUsed).toBeGreaterThanOrEqual(LARGE_BYTES)
  let collection = collectGarbage()
  expect(collection.cause).toBe("app")
  expect(collection.ms!).toBeGreaterThan(0)
  expect(collection.freedBytes!).toBeGreaterThanOrEqual(LARGE_BYTES)
  let after = memoryUsage()
  expect(after.heapUsed - before.heapUsed).toBeLessThan(HEAP_NOISE_BYTES)
  expect(after.collections.count).toBeGreaterThan(before.collections.count)
  expect(after.collections.last).toEqual(collection)
  expect(after.collections.totalMs).toBeGreaterThan(before.collections.totalMs)
  expect(after.collections.maxMs).toBeGreaterThanOrEqual(collection.ms!)
})

// More cycles than the engine lets a script pile up.
const CYCLES_MAX = 100

test("the engine's own collection is counted, with no time", () => {
  collectGarbage()
  let { count } = memoryUsage().collections
  for (let i = 0; i < CYCLES_MAX && memoryUsage().collections.count === count; i++) makeCycle()
  expect(memoryUsage().collections.count).toBe(count + 1)
  expect(memoryUsage().collections.last).toEqual({ cause: "engine", ms: null, freedBytes: null })
})

// How long the test waits for a child's own child to show up.
const START_MS = 10000
// How long the children wait on their timer: past the test, which kills
// them first.
const SLEEP_MS = 60000
// How often the test looks for the child's child.
const POLL_MS = 10
// The milliseconds a second has: a start time is whole seconds.
const MS_PER_SECOND = 1000

// A pid is never truncated: 1.5 is not pid 1, and a pid no OS gives is no
// pid at all.
test("a pid that is not a whole number an OS pid can be is a TypeError", () => {
  for (let bad of [1.5, -1, Number.NaN, Infinity, 2 ** 32, "1", null, undefined]) {
    expect(() => alive(bad as any)).toThrow(TypeError)
    expect(() => kill(bad as any)).toThrow(TypeError)
    expect(() => descendants(bad as any)).toThrow(TypeError)
  }
})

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
    let below: { pid: number; name: string; startedAt: number }[] = []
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
    // The start: whole seconds since the epoch, at or before now, and the
    // same on every reading.
    let started = below[0]!.startedAt
    expect(started % MS_PER_SECOND).toBe(0)
    expect(started).toBeLessThanOrEqual(Date.now())
    expect(Date.now() - started).toBeLessThan(START_MS + MS_PER_SECOND)
    expect(descendants(pid)[0]!.startedAt).toBe(started)
    // Another start is another process: neither alive nor killed.
    expect(alive(child.pid!, started)).toBe(true)
    expect(alive(child.pid!, started + MS_PER_SECOND)).toBe(false)
    expect(kill(child.pid!, { startedAt: started + MS_PER_SECOND })).toBe(false)
    expect(alive(child.pid!)).toBe(true)
    // An argument of undefined or null is none given, as for every flux
    // argument.
    for (let bad of [-1, 1.5, "1"]) {
      expect(() => alive(child.pid!, bad as any)).toThrow(TypeError)
      expect(() => kill(child.pid!, { startedAt: bad as any })).toThrow(TypeError)
    }
  } finally {
    // Read now, so every one of them is ours.
    for (let d of descendants(pid)) kill(d.pid, { startedAt: d.startedAt })
  }
  expect(descendants(4294967294)).toEqual([])
})

test("ignoredAtStart throws for an unknown signal", () => {
  expect(() => ignoredAtStart("SIGNOPE")).toThrow(TypeError)
  if (platform === "win32") expect(ignoredAtStart("SIGINT")).toBe(null)
})

if (platform !== "win32") {
  test("ignoredAtStart reads what the process was started with, nohup's ignored SIGHUP", async () => {
    // A flux child started by a shell that ignores SIGHUP first (as nohup
    // does), and one that does not; each prints its reading.
    let script = `import { ignoredAtStart, on } from "flux:process"
      // A listener changes the disposition; the reading is the start's.
      on("SIGHUP", () => {})()
      console.log(ignoredAtStart("SIGHUP"))`
    let reading = async (trap: string) => {
      let run = command("sh", ["-c", `${trap}exec "$0" -`, execPath!], { stdin: script })
      return (await run.output()).stdout.toString().trim()
    }
    expect(await reading("trap '' HUP; ")).toBe("true")
    expect(await reading("")).toBe("false")
  })
}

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

test("a reader typed `T | null` answers null, not undefined", async () => {
  // A child with no home directory in its environment.
  // The child compares itself: JSON would print undefined as null.
  let script = `import { homedir, ignoredAtStart } from "flux:process"
    import { which } from "flux:subprocess"
    let ignored = ignoredAtStart("SIGINT")
    console.log(homedir() === null, ignored === null || typeof ignored === "boolean", which("no-such-tool-of-the-test") === null)`
  let run = command(execPath!, ["-"], { stdin: script, env: { HOME: "", USERPROFILE: "" } })
  // homedir() is null; ignoredAtStart a boolean, or null on Windows; which
  // of a tool that is not there null.
  expect((await run.output()).stdout.toString().trim()).toBe("true true true")
})

test("kill sends the signal named, only to the process that started then", async () => {
  let child = command(execPath!, ["-"], { stdin: `setTimeout(() => {}, ${SLEEP_MS})` }).spawn()
  await child.stdin.close()
  try {
    let entry = descendants(pid).find((d) => d.pid === child.pid)!
    let startedAt = entry.startedAt
    // Options that are no object, an unknown or mistyped signal, a bad start.
    for (let bad of [5, "SIGTERM"]) expect(() => kill(child.pid!, bad as any)).toThrow(TypeError)
    for (let bad of [
      { signal: "SIGNOPE" },
      { signal: 15 },
      { startedAt: -1 },
      { startedAt: null },
    ]) {
      expect(() => kill(child.pid!, bad as any)).toThrow(TypeError)
    }
    // Another start is another process: no signal.
    expect(kill(child.pid!, { startedAt: startedAt + MS_PER_SECOND, signal: "SIGTERM" })).toBe(
      false,
    )
    expect(alive(child.pid!)).toBe(true)
    if (platform === "win32") {
      // Windows has no SIGSTOP or SIGCONT.
      expect(() => kill(child.pid!, { signal: "SIGSTOP" })).toThrow(TypeError)
    } else {
      let state = async () =>
        (await command("ps", ["-o", "stat=", "-p", String(child.pid)]).output()).stdout
          .toString()
          .trim()
      expect(kill(child.pid!, { startedAt, signal: "SIGSTOP" })).toBe(true)
      expect((await state()).startsWith("T")).toBe(true)
      expect(kill(child.pid!, { startedAt, signal: "SIGCONT" })).toBe(true)
      expect((await state()).startsWith("T")).toBe(false)
    }
    expect(kill(child.pid!, { startedAt, signal: "SIGTERM" })).toBe(true)
    let status = await child.status()
    // Windows ends the process for SIGTERM, with exit code 1.
    if (platform === "win32") expect(status.code).toBe(1)
    else expect(status.signal).toBe("SIGTERM")
  } finally {
    for (let d of descendants(pid)) kill(d.pid, { startedAt: d.startedAt })
  }
})
