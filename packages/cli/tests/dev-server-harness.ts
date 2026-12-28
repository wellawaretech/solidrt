// The harness of the dev server's shutdown tests (dev-server-shutdown.test.ts,
// dev-server-run-shutdown.test.ts). Not a test file itself: `sol test` runs
// only `*.test.ts`. A server is the real command (`bun bin/sol ...`)
// started through flux:subprocess, with HOME pointed at a folder of its own
// in the OS's temp folder (unique per run, so neither the machine's
// registry nor another run's is ever read), on a port given to it. Its
// processes are recorded before the stop as (pid, start time), so a pid the
// OS reuses is never taken for one of them, and the test expects every one
// of them gone within the stop's bounds.

import { command, type Child } from "flux:subprocess"
import { alive, descendants, env, kill, pid as ownPid, platform } from "flux:process"
import { dir, file, glob, realpath } from "flux:fs"
import { join } from "flux:path"
import { connect, listen, type Conn } from "flux:net"
import { expect } from "flux:test"
import { LAUNCHER_EXIT_GRACE_MS, SHUTDOWN_DEADLINE_MS } from "../src/lib/shutdown-bounds.ts"

/** How long every process of a stopped server may take to be gone: the
 * server's own deadline, then the launcher's grace past a signal. */
export const STOP_BOUND_MS = SHUTDOWN_DEADLINE_MS + LAUNCHER_EXIT_GRACE_MS

/** How long a server may take to come up and bundle the fixture. */
const START_MS = 30000

/** How often a wait looks again. */
const POLL_MS = 20

/** The longest wait a `/logs` long poll takes (control.ts, MAX_WAIT_MS). */
const LONGEST_POLL_MS = 30000

/** What a server's reap logs for a process it found still running. */
const LEFTOVER = "leftover process(es)"

/** The line a server prints once its first bundle is done. */
export const BUNDLED = "[cli] Reload on save is on"

/** The CLI package: the test's working directory is its sandbox, three
 * levels below (packages/cli/.solidrt-data/test-<pid>/data). */
async function cliDir(): Promise<string> {
  return realpath("../../..")
}

/** The OS's temp folder, as the launcher's `os.tmpdir()` reads it. */
function tempDir(): string {
  return platform === "win32" ? (env.TEMP ?? env.TMP ?? ".") : (env.TMPDIR ?? "/tmp")
}

/** The fixture app of these tests. */
export async function fixture(): Promise<{ project: string; entry: string }> {
  let project = join(await cliDir(), "tests", "fixtures", "shutdown-app")
  return { project, entry: join(project, "src", "index.tsx") }
}

export type DevServer = {
  /** The `bun bin/sol` process. */
  launcher: Child
  port: number
  /** The temp HOME the server keeps its registry in. */
  home: string
  /** Everything the launcher and the server printed, line by line. */
  output: string[]
  /** Both of the launcher's pipes read to their end (or PIPE_DRAIN_MS past
   * its exit): everything it printed is in `output` then. */
  read: Promise<void>
  /** The launcher's exit, once it ended. */
  exited: Promise<{ code: number | null; signal: string | null }>
  /** Whether the launcher has ended. */
  ended: boolean
  /** Whether `stopsWhole` saw every process of it gone. */
  stopped: boolean
  /** What `stopsWhole` recorded before its stop, for `cleanUp`. */
  seen: Proc[]
}

/** A port nothing listens on now. Another process may take it before the
 * server binds it: the server is given it explicitly, so it then fails to
 * start rather than move, and `startServer` checks the port it recorded. */
async function freePort(): Promise<number> {
  let listener = await listen(0, { host: "127.0.0.1" })
  let port = listener.localPort
  listener.close()
  return port
}

/** How long the reads of a launcher's output go on after it exited: what
 * it printed last is in by then. A process that outlived it and holds its
 * pipe (a failed stop's) cannot keep the read, and the test file, open. */
const PIPE_DRAIN_MS = 500

/** Collect `stream` into `output`, line by line, until it ends or until
 * PIPE_DRAIN_MS after `exited` settles. */
export async function collect(
  stream: ReadableStream<Uint8Array>,
  output: string[],
  exited: Promise<unknown>,
) {
  let decoder = new TextDecoder()
  let rest = ""
  let reader = stream.getReader()
  let cut = exited.then(() => sleep(PIPE_DRAIN_MS)).then(() => null)
  for (;;) {
    let next = await Promise.race([reader.read(), cut])
    if (next === null) {
      await reader.cancel().catch(() => {})
      break
    }
    if (next.done) break
    rest += decoder.decode(next.value, { stream: true })
    let lines = rest.split("\n")
    rest = lines.pop() ?? ""
    output.push(...lines.map((line) => line.replace(/\r$/, "")))
  }
  if (rest) output.push(rest)
}

/** A process as the tests remember it: its pid and its start, as
 * `descendants` reports them. */
export type Proc = { pid: number; startedAt: number }

/** Start `sol <args...> --port <free>` with a temp HOME of its own (`name`
 * names it), in `options.cwd` (a project's folder for `--project`), with
 * SIGHUP ignored as `nohup` starts a command when `options.ignoreHangup`
 * (unix: a shell's `trap '' HUP`, then the launcher in its place), and wait
 * until its output has `ready`. */
export async function startServer(
  name: string,
  args: string[],
  ready: string,
  options: { cwd?: string; env?: Record<string, string>; ignoreHangup?: boolean } = {},
): Promise<DevServer> {
  let home = join(tempDir(), `sol-shutdown-test-${ownPid}-${Date.now()}-${name}`)
  await dir(home).create()
  let port = await freePort()
  let sol = join(await cliDir(), "bin", "sol")
  let argv = ["bun", sol, ...args, "--port", String(port)]
  if (options.ignoreHangup) argv = ["sh", "-c", `trap '' HUP; exec "$0" "$@"`, ...argv]
  let launcher = command(argv[0]!, argv.slice(1), {
    cwd: options.cwd,
    env: { HOME: home, USERPROFILE: home, ...options.env },
  }).spawn()
  await launcher.stdin.close()
  let output: string[] = []
  let exited = launcher.status()
  let read = Promise.all([collect(launcher.stdout, output, exited), collect(launcher.stderr, output, exited)]).then(
    () => {},
  )
  let server: DevServer = {
    launcher,
    port,
    home,
    output,
    read,
    exited,
    ended: false,
    stopped: false,
    seen: [],
  }
  void exited.then(() => {
    server.ended = true
  })
  try {
    await waitFor(server, ready, START_MS)
    let recorded = (await record(server)).port
    if (recorded !== port)
      throw new Error(`The server took port ${recorded}, not the ${port} it was given`)
  } catch (e) {
    await cleanUp(server)
    throw e
  }
  return server
}

/** Wait up to `ms` until the output holds a line with `text`. */
export async function waitFor(server: DevServer, text: string, ms: number) {
  let deadline = Date.now() + ms
  while (!server.output.some((line) => line.includes(text))) {
    if (server.ended || Date.now() > deadline) {
      let why = server.ended ? "before the launcher ended" : `within ${ms} ms`
      throw new Error(`No "${text}" ${why}:\n${server.output.join("\n")}`)
    }
    await sleep(POLL_MS)
  }
}

export function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

/** The launcher and every process below it, now. */
export function tree(server: DevServer): Proc[] {
  let root = server.launcher.pid!
  let launcher = descendants(ownPid).filter((d) => d.pid === root)
  return [...launcher, ...descendants(root)].map((d) => ({ pid: d.pid, startedAt: d.startedAt }))
}

/** The server's registry record (its own HOME holds this one only). */
async function record(server: DevServer): Promise<{ pid: number; port: number }> {
  let servers = join(server.home, ".solidrt", "servers")
  let [found] = await glob("*/live.json", { cwd: servers })
  if (!found) throw new Error("No registry record")
  return file(join(servers, found)).json()
}

/** The server's own pid, from its registry record. */
export async function serverPid(server: DevServer): Promise<number> {
  return (await record(server)).pid
}

/** How long after the call every one of `procs` is gone (a pid the OS gave
 * to a later process counts as gone); throws when one is still alive after
 * `ms`. */
export async function goneWithin(procs: Proc[], ms: number): Promise<number> {
  let started = Date.now()
  for (;;) {
    let left = stillAlive(procs)
    if (left.length === 0) return Date.now() - started
    if (Date.now() - started > ms) {
      throw new Error(`Still alive after ${ms} ms: ${left.map((proc) => proc.pid).join(", ")}`)
    }
    await sleep(POLL_MS)
  }
}

/** Every one of `procs` still alive (by pid and start). */
export function stillAlive(procs: Proc[]): Proc[] {
  return procs.filter((proc) => alive(proc.pid, proc.startedAt))
}

/** Stop `server` with `stop`, then expect every process it had gone within
 * the bound and the launcher to have exited with `code`. How long the last
 * one took after the stop. A failure carries the time and what the server
 * printed. */
export async function stopsWhole(
  server: DevServer,
  stop: () => Promise<void>,
  code: number,
): Promise<number> {
  let procs = tree(server)
  server.seen = procs
  let started = Date.now()
  try {
    await stop()
    let took = await goneWithin(procs, STOP_BOUND_MS)
    expect((await server.exited).code).toBe(code)
    // What the server stopped by its handles is gone before its reap: no
    // process is left over to kill and name.
    expect(server.output.filter((line) => line.includes(LEFTOVER))).toEqual([])
    server.stopped = true
    return took
  } catch (e) {
    let what = e instanceof Error ? e.message : String(e)
    throw new Error(
      `${what}\nAfter ${Date.now() - started} ms; the server printed:\n${server.output.join("\n")}`,
    )
  }
}

/** POST /__control__/shutdown; the ack's body. */
export async function shutdown(server: DevServer): Promise<unknown> {
  let response = await fetch(`http://127.0.0.1:${server.port}/__control__/shutdown`, {
    method: "POST",
  })
  return response.json()
}

/** Send `signal` (default TERM) to `pid` (unix). */
export async function signal(pid: number, name = "TERM") {
  await command("kill", [`-${name}`, String(pid)]).output()
}

/** Send SIGTERM to `pid` (unix). */
export async function terminate(pid: number) {
  await signal(pid)
}

/** A request in flight that never ends by itself: a fresh connection that
 * sends half a header block. */
export async function stalledRequest(server: DevServer): Promise<Conn> {
  let conn = await connect("127.0.0.1", server.port)
  let writer = conn.writable.getWriter()
  await writer.write("GET /__control__/clients HTTP/1.1\r\nHost: x\r\n")
  writer.releaseLock()
  return conn
}

/** A `/logs` long-poll of the longest wait: its status, once answered. */
export function longPoll(server: DevServer): Promise<number> {
  return fetch(
    `http://127.0.0.1:${server.port}/__control__/logs?wait=${LONGEST_POLL_MS}&contains=never-logged`,
  ).then(
    (response) => response.status,
    () => 0,
  )
}

/** The server script a launcher in a checkout builds into the temp folder
 * (src/main.ts, serverScript) and removes when it ends by itself. */
function serverScriptOf(launcher: number): string {
  return join(tempDir(), `sol-dev-server-${launcher}.js`)
}

/** Run on every outcome: remove the temp HOME. After a stop that ended
 * whole nothing is killed. Otherwise what is still below this test process
 * and what `stopsWhole` recorded are killed, each by pid and start (a pid
 * the OS gave to a later process is left alone), and the server script of
 * a launcher killed here is removed. */
export async function cleanUp(server: DevServer) {
  if (!server.stopped) {
    let launcherAlive = !server.ended
    for (let proc of [...descendants(ownPid), ...server.seen])
      kill(proc.pid, { startedAt: proc.startedAt })
    if (launcherAlive) {
      await file(serverScriptOf(server.launcher.pid!))
        .remove()
        .catch(() => {})
    }
  }
  let remove =
    platform === "win32"
      ? command("cmd", ["/c", "rmdir", "/s", "/q", server.home])
      : command("rm", ["-rf", server.home])
  await remove.output()
}

export { clientRequired } from "./run-harness.ts"
