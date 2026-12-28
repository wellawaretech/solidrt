// How `sol test` follows the process of a file (src/test/host-process.ts, bun
// code, run here through bun): one that reports is left alone however long it
// takes in all, one that no longer reports is stopped, also while it prints,
// and one that is over is not waited for.
import { expect, test } from "flux:test"
import { kill } from "flux:process"
import { command } from "flux:subprocess"
import { join } from "flux:path"
import { realpath } from "flux:fs"

// How long the process may go without a record. It has to start and print
// its first one within this too, on a busy machine.
const STALL_MS = 6000
// How often a process that gets on reports: well inside STALL_MS.
const REPORT_EVERY_MS = 500
// Its reports, which take longer in all than STALL_MS.
const REPORTS = 14
// When a process that a test expects to be stopped or left ends by itself, so
// that a failed test leaves none: past every wait here, inside the cap of a
// test (30 s).
const GIVE_UP_MS = 20000

interface Followed {
  stalled: boolean
  records: number[]
  output: string[]
  exitCode: number
}

/** Follows a bun process that runs `script`, where `report(n)` prints a
 * record, and tells how it ended. */
async function follow(script: string): Promise<Followed> {
  let host = `let report = (n) => console.log("\\x1esol-test " + n); ${script}`
  let run = `
    import { followHost } from ${JSON.stringify(await hostProcessModule())}
    let proc = Bun.spawn([process.execPath, "-e", ${JSON.stringify(host)}], { stdout: "pipe", stderr: "pipe" })
    let records = []
    let output = []
    let { stalled } = await followHost(proc, {
      stallMs: ${STALL_MS},
      onRecord: (json) => records.push(JSON.parse(json)),
      onOutput: (line) => output.push(line),
    })
    console.log(JSON.stringify({ stalled, records, output, exitCode: await proc.exited }))`
  let { success, stdout, stderr } = await command("bun", ["-e", run]).output()
  if (!success) throw new Error(`The follower failed:\n${stderr}`)
  return JSON.parse(String(stdout))
}

/** The path of the bun code under test. */
async function hostProcessModule(): Promise<string> {
  return join(await realpath("../../.."), "src", "test", "host-process.ts")
}

test("a file that keeps reporting is not stopped, however long it takes in all", async () => {
  let began = Date.now()
  let followed = await follow(`
    for (let i = 1; i <= ${REPORTS}; i++) {
      await new Promise((done) => setTimeout(done, ${REPORT_EVERY_MS}))
      report(i)
    }`)
  expect(Date.now() - began > STALL_MS).toBe(true)
  expect(followed.stalled).toBe(false)
  expect(followed.exitCode).toBe(0)
  expect(followed.records.length).toBe(REPORTS)
})

test("a file that stops reporting is stopped, also while it prints", async () => {
  let followed = await follow(`
    report(1)
    setInterval(() => console.log("still here"), ${REPORT_EVERY_MS})
    setTimeout(() => process.exit(0), ${GIVE_UP_MS})`)
  expect(followed.stalled).toBe(true)
  expect(followed.exitCode === 0).toBe(false)
  expect(followed.records).toEqual([1])
  expect(followed.output[0]).toBe("still here")
})

test("a file that is over is not waited for when a process it left holds its output", async () => {
  let began = Date.now()
  let followed = await follow(`
    let script = "setTimeout(() => {}, ${GIVE_UP_MS})"
    let left = Bun.spawn([process.execPath, "-e", script], { stdout: "inherit", stderr: "inherit" })
    left.unref()
    report(left.pid)`)
  kill(followed.records[0]!)
  expect(Date.now() - began < GIVE_UP_MS).toBe(true)
  expect(followed.stalled).toBe(false)
  expect(followed.exitCode).toBe(0)
})

test("a process that its stop does not end is not waited for", async () => {
  // Such a process cannot be made here (one stuck in a driver's call is), so
  // the follower gets one that is stopped, and is never told that it ended.
  let run = `
    import { followHost } from ${JSON.stringify(await hostProcessModule())}
    let real = Bun.spawn([process.execPath, "-e", "setTimeout(() => {}, ${GIVE_UP_MS})"])
    let silent = () => new ReadableStream({})
    let { stalled } = await followHost(
      { pid: real.pid, stdout: silent(), stderr: silent(), exited: new Promise(() => {}) },
      { stallMs: ${REPORT_EVERY_MS}, onRecord() {}, onOutput() {} },
    )
    console.log(stalled)`
  let { stdout } = await command("bun", ["-e", run]).output()
  expect(String(stdout).trim()).toBe("true")
})

test("a record that the process did not end is output, not a record", async () => {
  let followed = await follow(`
    report(1)
    process.stdout.write('\\x1esol-test {"type":"res')`)
  expect(followed.records).toEqual([1])
  expect(followed.output.length).toBe(1)
  expect(followed.output[0]!.endsWith('{"type":"res')).toBe(true)
})
