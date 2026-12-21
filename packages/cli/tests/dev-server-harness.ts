// The harness of the dev server's shutdown tests (dev-server-shutdown.test.ts,
// dev-server-run-shutdown.test.ts). Not a test file itself: `sol test` runs
// only `*.test.ts`. A server is the real command (`bun bin/sol ...`)
// started through flux:subprocess, with HOME pointed at a folder of the
// test's own, so the machine's registry is never touched, on a free port.
// Its processes are recorded before the stop, and the test expects every
// one of them gone within the stop's bounds.

import { command, type Child } from "flux:subprocess"
import { alive, descendants, env, kill, platform } from "flux:process"
import { dir, file, glob, realpath } from "flux:fs"
import { join } from "flux:path"
import { connect, listen, type Conn } from "flux:net"
import { LAUNCHER_EXIT_GRACE_MS, SHUTDOWN_DEADLINE_MS } from "../src/lib/shutdown-bounds.ts"

/** How long every process of a stopped server may take to be gone: the
 * server's own deadline, then the launcher's grace past a signal. */
export const STOP_BOUND_MS = SHUTDOWN_DEADLINE_MS + LAUNCHER_EXIT_GRACE_MS

/** How long a server may take to come up and bundle the fixture. */
const START_MS = 30000

/** How often a wait looks again. */
const POLL_MS = 20

/** The line a server prints once its first bundle is done. */
export const BUNDLED = "[cli] Reload on save is on"

/** The CLI package: the test's working directory is its sandbox, three
 * levels below (packages/cli/.solidrt-data/test/data). */
async function cliDir(): Promise<string> {
  return realpath("../../..")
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
  /** The launcher's exit, once it ended. */
  exited: Promise<{ code: number | null; signal: string | null }>
  /** Whether the launcher has ended. */
  ended: boolean
  /** Every pid seen in the launcher's tree (`tree`), for `cleanUp`. */
  seen: number[]
}

/** A port nothing listens on now. */
async function freePort(): Promise<number> {
  let listener = await listen(0, { host: "127.0.0.1" })
  let port = listener.localPort
  listener.close()
  return port
}

/** Collect `stream` into `output`, line by line. */
async function collect(stream: ReadableStream<Uint8Array>, output: string[]) {
  let decoder = new TextDecoder()
  let rest = ""
  for await (let chunk of stream) {
    rest += decoder.decode(chunk, { stream: true })
    let lines = rest.split("\n")
    rest = lines.pop() ?? ""
    output.push(...lines.map((line) => line.replace(/\r$/, "")))
  }
  if (rest) output.push(rest)
}

/** Start `sol <args...> --port <free>` with a temp HOME of its own (`name`
 * names it in the sandbox), in `options.cwd` (a project's folder for
 * `--project`), and wait until its output has `ready`. */
export async function startServer(
  name: string,
  args: string[],
  ready: string,
  options: { cwd?: string; env?: Record<string, string> } = {},
): Promise<DevServer> {
  let home = join(await realpath("."), `home-${name}`)
  await dir(home).create()
  let port = await freePort()
  let sol = join(await cliDir(), "bin", "sol")
  let launcher = command("bun", [sol, ...args, "--port", String(port)], {
    cwd: options.cwd,
    env: { HOME: home, USERPROFILE: home, ...options.env },
  }).spawn()
  await launcher.stdin.close()
  let output: string[] = []
  void collect(launcher.stdout, output)
  void collect(launcher.stderr, output)
  let exited = launcher.status()
  let server: DevServer = { launcher, port, home, output, exited, ended: false, seen: [] }
  void exited.then(() => {
    server.ended = true
  })
  try {
    await waitFor(server, ready, START_MS)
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

/** The launcher and every process below it, now; kept for `cleanUp`. */
export function tree(server: DevServer): number[] {
  let root = server.launcher.pid!
  let pids = [root, ...descendants(root).map((d) => d.pid)]
  for (let pid of pids) if (!server.seen.includes(pid)) server.seen.push(pid)
  return pids
}

/** The server's own pid, from its registry record. */
export async function serverPid(server: DevServer): Promise<number> {
  let [record] = await glob("*/live.json", { cwd: join(server.home, ".solidrt", "servers") })
  if (!record) throw new Error("No registry record")
  return (await file(join(server.home, ".solidrt", "servers", record)).json()).pid
}

/** How long after the call every pid of `pids` is gone; throws when one is
 * still alive after `ms`. */
export async function goneWithin(pids: number[], ms: number): Promise<number> {
  let started = Date.now()
  for (;;) {
    let left = pids.filter((pid) => alive(pid))
    if (left.length === 0) return Date.now() - started
    if (Date.now() - started > ms) throw new Error(`Still alive after ${ms} ms: ${left.join(", ")}`)
    await sleep(POLL_MS)
  }
}

/** POST /__control__/shutdown; the ack's body. */
export async function shutdown(server: DevServer): Promise<unknown> {
  let response = await fetch(`http://127.0.0.1:${server.port}/__control__/shutdown`, {
    method: "POST",
  })
  return response.json()
}

/** Send SIGTERM to `pid` (unix). */
export async function terminate(pid: number) {
  await command("kill", ["-TERM", String(pid)]).output()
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

/** The longest wait a `/logs` long poll takes (control.ts, MAX_WAIT_MS). */
const LONGEST_POLL_MS = 30000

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
  let temp = platform === "win32" ? (env.TEMP ?? env.TMP ?? ".") : (env.TMPDIR ?? "/tmp")
  return join(temp, `sol-dev-server-${launcher}.js`)
}

/** Kill whatever of the launcher's tree, now or as seen before, is left,
 * and remove the temp HOME and the server script of a launcher killed
 * here: run on every outcome. */
export async function cleanUp(server: DevServer) {
  let left = [...tree(server), ...server.seen]
  let launcherKilled = alive(server.launcher.pid!)
  for (let pid of left) if (alive(pid)) kill(pid)
  if (launcherKilled)
    await file(serverScriptOf(server.launcher.pid!))
      .remove()
      .catch(() => {})
  let remove =
    platform === "win32"
      ? command("cmd", ["/c", "rmdir", "/s", "/q", server.home])
      : command("rm", ["-rf", server.home])
  await remove.output()
}

/** Whether this run must have the dev client (CI's app job). */
export function clientRequired(): boolean {
  return env.SOLIDRT_REQUIRE_DEV_CLIENT === "1"
}
