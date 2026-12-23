// flux:subprocess: a spawned child's stdin as a WritableStream, fed by a pipe
// and read back from stdout (`cat` is the pipe; Windows has none), output()
// fed and echoing more than a pipe holds, and the group option.
import { expect, test } from "flux:test"
import { dir, file, rm } from "flux:fs"
import { join } from "flux:path"
import { alive, descendants, env, execPath, kill, pid as ownPid, platform } from "flux:process"
import { command } from "flux:subprocess"

if (platform !== "win32") {
  test("a body piped into cat's stdin comes back from its stdout", async () => {
    let child = command("cat").spawn()
    expect(child.stdin instanceof WritableStream).toBe(true)
    // The pipe closes stdin at the body's end, so cat sees EOF and exits.
    await new Response("piped through cat").body!.pipeTo(child.stdin)
    expect(await new Response(child.stdout).text()).toBe("piped through cat")
    expect((await child.status()).success).toBe(true)
  })

  test("the stdin option is written first, the stream after it", async () => {
    let child = command("cat", [], { stdin: "first, " }).spawn()
    let writer = child.stdin.getWriter()
    await writer.write("then ")
    await writer.write(new TextEncoder().encode("the stream"))
    await writer.close()
    expect(await new Response(child.stdout).text()).toBe("first, then the stream")
    await expect(writer.write("late")).rejects.toThrow("closing or closed")
  })

  test("a detached child has no stdin: the first write rejects", async () => {
    let child = command("sleep", ["0"], { detached: true }).spawn()
    await expect(child.stdin.getWriter().write("x")).rejects.toThrow("stdin is closed")
    await child.status()
  })
}

// The group option: kill() ends what the child started, the exit ends what
// it left, and the status says whether it left anything. The processes are
// this flux binary running a script from stdin.

/** How long a process may take to start, and to be gone once killed. */
const BOUND_MS = 10000

/** How long a sleeper waits on its timer: past the test, which ends it. */
const SLEEP_MS = 60000

/** How often `until` and the leaving parent look again. */
const POLL_MS = 10

const LEAF = `setTimeout(() => {}, ${SLEEP_MS})`

/** A script that starts a sleeper, says its pid, and then sleeps too, or
 * (with `leaveOn`) ends the process once a file exists at that path,
 * without ending the sleeper (`exit` runs nothing, so no child is killed on
 * the way out): the test writes the file once it read the sleeper's start. */
function parentScript(leaveOn: string | null): string {
  let leave = `import { file } from "flux:fs"
    for (;;) {
      if (await file(${JSON.stringify(leaveOn)}).exists()) exit(0)
      await new Promise((resolve) => setTimeout(resolve, ${POLL_MS}))
    }`
  return `import { command } from "flux:subprocess"
    import { exit } from "flux:process"
    let child = command(${JSON.stringify(execPath)}, ["-"], { stdin: ${JSON.stringify(LEAF)} }).spawn()
    await child.stdin.close()
    console.log(child.pid)
    ${leaveOn === null ? LEAF : leave}`
}

/** Run `body` with a fresh directory named for `name`, removed after. */
async function withScratch(name: string, body: (scratch: string) => Promise<void>) {
  let scratch = join(env.TMPDIR ?? env.TEMP ?? "/tmp", `flux-subprocess-${name}-${ownPid}`)
  await dir(scratch).create()
  try {
    await body(scratch)
  } finally {
    await rm(scratch, { recursive: true, force: true })
  }
}

/** Whether `holds` came to hold within BOUND_MS. */
async function until(holds: () => boolean): Promise<boolean> {
  let deadline = Date.now() + BOUND_MS
  while (!holds() && Date.now() < deadline) {
    await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
  }
  return holds()
}

/** The first line `stream` gives. */
async function firstLine(stream: ReadableStream<Uint8Array>): Promise<string> {
  let reader = stream.getReader()
  let decoder = new TextDecoder()
  let text = ""
  while (!text.includes("\n")) {
    let step = await reader.read()
    if (step.done) break
    text += decoder.decode(step.value, { stream: true })
  }
  reader.releaseLock()
  return text.split("\n")[0]!.trim()
}

/** The process `pid` below this one, by pid and start, once it is there. */
async function below(pid: number): Promise<{ pid: number; startedAt: number }> {
  expect(await until(() => descendants(ownPid).some((entry) => entry.pid === pid))).toBe(true)
  let entry = descendants(ownPid).find((entry) => entry.pid === pid)!
  return { pid: entry.pid, startedAt: entry.startedAt }
}

test("a grouped child says what holds its processes; a plain one says null", async () => {
  let grouped = command(execPath!, ["-"], { stdin: "", group: true }).spawn()
  await grouped.stdin.close()
  expect(grouped.group).toBe(platform === "win32" ? "job" : "process-group")
  expect((await grouped.status()).leftover).toBe(false)
  let plain = command(execPath!, ["-"], { stdin: "" }).spawn()
  await plain.stdin.close()
  expect(plain.group).toBe(null)
  expect((await plain.status()).leftover).toBe(null)
  expect((await command(execPath!, ["-"], { stdin: "" }).output()).leftover).toBe(null)
})

test("kill() of a grouped child ends what it started", async () => {
  let held: { pid: number; startedAt: number }[] = []
  try {
    let child = command(execPath!, ["-"], { stdin: parentScript(null), group: true }).spawn()
    await child.stdin.close()
    let grandchild = await below(Number(await firstLine(child.stdout)))
    held.push(grandchild)
    child.kill()
    await child.status()
    expect(await until(() => !alive(grandchild.pid, grandchild.startedAt))).toBe(true)
  } finally {
    for (let proc of held) kill(proc.pid, { startedAt: proc.startedAt })
  }
})

test("a grouped child that exits ends what it left, and says so", async () => {
  let held: { pid: number; startedAt: number }[] = []
  await withScratch("leave", async (scratch) => {
    try {
      let go = join(scratch, "go")
      let child = command(execPath!, ["-"], { stdin: parentScript(go), group: true }).spawn()
      await child.stdin.close()
      let grandchild = await below(Number(await firstLine(child.stdout)))
      held.push(grandchild)
      await file(go).write("")
      let status = await child.status()
      expect(status.success).toBe(true)
      expect(status.leftover).toBe(true)
      expect(await until(() => !alive(grandchild.pid, grandchild.startedAt))).toBe(true)
    } finally {
      for (let proc of held) kill(proc.pid, { startedAt: proc.startedAt })
    }
  })
})

test("a group and detached together throw", () => {
  expect(() => command(execPath!, [], { group: true, detached: true })).toThrow(
    "A detached child cannot be a group; drop one of the two",
  )
})

/** How many bytes the echo case feeds and gets back: far more than a pipe
 * holds (64 KiB at most on the systems the tests run on). */
const PIPE_FILL_BYTES = 256 * 1024

/** The length of each line of the echo case, its newline included. */
const ECHO_LINE_BYTES = 16

test("output() of a child that writes more than a pipe holds before it reads its stdin gets it all back", async () => {
  // A flux child that first prints a block larger than a pipe, then prints
  // each line of its stdin as it comes: it writes before it has read any
  // of its stdin. Its script is a file, as its stdin is the payload.
  await withScratch("echo", async (scratch) => {
    let script = join(scratch, "echo.js")
    let block = "b".repeat(PIPE_FILL_BYTES)
    await file(script).write(
      `import { on } from "flux:tty"\nconsole.log(${JSON.stringify(block)})\non("line", (line) => console.log(line))\n`,
    )
    let lines = PIPE_FILL_BYTES / ECHO_LINE_BYTES
    let payload = Array.from(
      { length: lines },
      (_, i) => `${String(i).padStart(ECHO_LINE_BYTES - 1, "0")}\n`,
    ).join("")
    let result = await command(execPath!, [script], {
      stdin: payload,
      timeoutMs: BOUND_MS,
    }).output()
    expect(result.success).toBe(true)
    let echoed = String(result.stdout).replaceAll("\r\n", "\n")
    let expected = `${block}\n${payload}`
    expect(echoed.length).toBe(expected.length)
    expect(echoed === expected).toBe(true)
  })
})

/** How long the process that holds the stdin pipe sleeps, in seconds: past
 * the test, which ends it. */
const HOLDER_SLEEP_S = 30

if (platform !== "win32") {
  test("output() of a grouped child that exits while a process it started holds its stdin returns at the exit", async () => {
    // The shell gives its stdin to a sleeper (descriptor 3) and exits: the
    // write of a stdin larger than a pipe is still pending then.
    let started = Date.now()
    let result = await command(
      "/bin/sh",
      ["-c", `exec 3<&0; sleep ${HOLDER_SLEEP_S} >/dev/null 2>&1 & exit 0`],
      { stdin: "s".repeat(PIPE_FILL_BYTES * 4), group: true, timeoutMs: BOUND_MS },
    ).output()
    expect(result.success).toBe(true)
    expect(result.leftover).toBe(true)
    expect(Date.now() - started).toBeLessThan(BOUND_MS)
  })
}

/** The first timeout of the inner run below; doubled on each run until the
 * holder had started by then, at most HOLDER_TRIES runs. */
const INNER_TIMEOUT_MS = 500
const HOLDER_TRIES = 5

test("a script whose plain output() timed out, leaving a process that holds its pipes, still ends at once", async () => {
  // On Windows a process inherits every inheritable handle of its parent,
  // so the sleeper the timed-out parent left holds the parent's output
  // pipes, and tokio reads those on its blocking pool: the flux process
  // would wait for that read at its end until the sleeper exits, were the
  // end of its runtime not bounded (flux::end_runtime). Elsewhere the case
  // passes as it is.
  await withScratch("end", async (scratch) => {
    let held: { pid: number; startedAt: number } | null = null
    try {
      let timeoutMs = INNER_TIMEOUT_MS
      for (let attempt = 0; attempt < HOLDER_TRIES && held === null; attempt++, timeoutMs *= 2) {
        let pidFile = join(scratch, `holder-${attempt}`)
        let holder = `import { command } from "flux:subprocess"
          import { descendants, pid } from "flux:process"
          import { file } from "flux:fs"
          let child = command(${JSON.stringify(execPath)}, ["-"], { stdin: ${JSON.stringify(LEAF)} }).spawn()
          await child.stdin.close()
          let entry = descendants(pid).find((d) => d.pid === child.pid)
          await file(${JSON.stringify(pidFile)}).write(JSON.stringify({ pid: entry.pid, startedAt: entry.startedAt }))
          ${LEAF}`
        let inner = `import { command } from "flux:subprocess"
          await command(${JSON.stringify(execPath)}, ["-"], { stdin: ${JSON.stringify(holder)}, timeoutMs: ${timeoutMs} })
            .output()
            .catch(() => {})`
        let started = Date.now()
        // Not output(): on Windows the leaf inherits the outer's pipes too,
        // and a read of them would wait for the leaf; the status does not.
        let outer = command(execPath!, ["-"], { stdin: inner }).spawn()
        await outer.stdin.close()
        let status = await outer.status()
        expect(status.success).toBe(true)
        if (!(await file(pidFile).exists())) continue
        held = JSON.parse(await file(pidFile).text())
        expect(Date.now() - started).toBeLessThan(timeoutMs + BOUND_MS)
        expect(alive(held!.pid, held!.startedAt)).toBe(true)
      }
      expect(held).not.toBe(null)
    } finally {
      if (held !== null) kill(held.pid, { startedAt: held.startedAt })
    }
  })
})

test("descendants() marks a grouped child's lifeline guard, and not the child", async () => {
  let child = command(execPath!, ["-"], { stdin: LEAF, group: true }).spawn()
  await child.stdin.close()
  try {
    let mine = descendants(ownPid)
    expect(mine.find((entry) => entry.pid === child.pid)?.guard).toBe(false)
    expect(mine.some((entry) => entry.guard)).toBe(platform !== "win32")
  } finally {
    child.kill()
    await child.status()
  }
})
