// The harness of the dev server's asset tests (dev-assets.test.ts,
// dev-convert.test.ts, dev-rebuild.test.ts; its waits and line counts also
// serve the in-process server of dev-in-process.ts). Not a test file
// itself: `sol test` runs only `*.test.ts`. Each test runs a real `sol server` on a copy of
// fixtures/assets-app (assets-harness.ts, withProject), with HOME pointed at
// a folder of the copy's own so the machine's registry is never touched, on
// a free port.
//
// Every wait ends before flux:test's cap on the test (msLeft), so a slow
// server fails the test with its output rather than a bare "Timed out". A
// test the runner stops anyway (its cap, or the file's) never reaches its
// finally blocks, and the engine that dies with it kills the launcher it
// started but not the server process the launcher started. So each server
// gets a reaper: a detached process that ends the server and its launcher
// once the process running the tests is gone (the file ended, or was
// stopped) or the test's project is (the runner empties the sandbox before
// the next test's engine; withProject removes it after a test). stop()
// ends the reaper with the server.

import { file, glob, rm } from "flux:fs"
import { join } from "flux:path"
import { alive, kill, pid as testPid } from "flux:process"
import { command, type Child } from "flux:subprocess"
import { listen } from "flux:net"
import type { AssetsResponse } from "../src/types/assets"
import { cliDir, editConfig, msLeft, withProject } from "./assets-harness.ts"

/** How long the slow conversions of these tests take. */
export const SLOW_MS = 2500
/** How long a line the server logged may trail what the test saw after it:
 * its stdout and stderr are pipes of their own, and an HTTP answer or a push
 * comes over a connection of its own, with no order kept between them. A
 * positive check waits for the line (`until`); a check that a line is NOT
 * there waits this long first. */
export const OUTPUT_TRAIL_MS = 1000
/** How long a shutdown may take before the test kills what is left: within
 * the test's teardown time (TEARDOWN_MS). */
const STOP_MS = 4000
/** How often a wait looks again. */
const POLL_MS = 25
/** How often a reaper looks whether its server is to go, and how long it
 * gives the server to end on SIGTERM (its stage then stops its tools)
 * before it kills it. */
const REAP_POLL_MS = 200
const REAP_GRACE_MS = 3000
/** The line a server prints once its first push is out and its watch is
 * armed. */
export const BUNDLED = "[cli] Reload on save is on"
/** The line a server prints when its watch saw a change. */
export const CHANGED = "[cli] Change detected"
export const NOT_FOUND = 404

export type DevServer = { launcher: Child; reaper: Child; port: number; home: string; output: string[]; ended: boolean }
/** What the waits and line counts read of a server: its output, and
 * whether it ended (a DevServer, or the in-process one of
 * dev-in-process.ts). */
export type ServerOutput = { output: string[]; ended: boolean }

export function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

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

async function freePort(): Promise<number> {
  let listener = await listen(0, { host: "127.0.0.1" })
  let port = listener.localPort
  listener.close()
  return port
}

/** Wait until `ok()` holds, or throw with the server's output: within `ms`,
 * and before the test's time is up (msLeft). */
export async function until(server: ServerOutput, what: string, ok: () => boolean | Promise<boolean>, ms = msLeft()) {
  let bound = Math.min(ms, msLeft())
  let deadline = Date.now() + bound
  while (!(await ok())) {
    if (server.ended || Date.now() > deadline) {
      throw new Error(`No ${what} ${server.ended ? "before the server ended" : `within ${bound} ms`}:\n${server.output.join("\n")}`)
    }
    await sleep(POLL_MS)
  }
}

/** Wait until the process `pid` is gone, after the server too; throw with
 * the server's output when the test's time is up first. */
export async function untilGone(server: DevServer, what: string, pid: number) {
  let deadline = Date.now() + msLeft()
  while (alive(pid)) {
    if (Date.now() > deadline) throw new Error(`${what} still running:\n${server.output.join("\n")}`)
    await sleep(POLL_MS)
  }
}

export function lineIndex(server: ServerOutput, text: string): number {
  return server.output.findIndex((line) => line.includes(text))
}

/** How many lines hold `text`. */
export function lineCount(server: ServerOutput, text: string): number {
  return server.output.filter((line) => line.includes(text)).length
}

/** Write `text` to the project's `path` and wait until the server's watch
 * saw it. */
export async function save(server: ServerOutput, project: string, path: string, text: string) {
  let before = lineCount(server, CHANGED)
  await file(join(project, path)).write(text)
  await until(server, "a change detected", () => lineCount(server, CHANGED) > before)
}

// The reaper, a bun script: it remembers the server's pid from its registry
// record, and ends the server and the launcher once the watched process or
// the project is gone.
const REAPER = `
let fs = require("node:fs")
let path = require("node:path")
let env = process.env
let watched = Number(env.REAP_WATCHED)
let launcher = Number(env.REAP_LAUNCHER)
let servers = path.join(env.REAP_HOME, ".solidrt", "servers")
let server = 0
let alive = (pid) => { try { process.kill(pid, 0); return true } catch { return false } }
let end = (signal) => { for (let pid of [server, launcher]) if (pid > 0 && alive(pid)) try { process.kill(pid, signal) } catch {} }
let timer = setInterval(() => {
  try {
    for (let name of fs.readdirSync(servers)) {
      let record = JSON.parse(fs.readFileSync(path.join(servers, name, "live.json"), "utf8"))
      if (Number.isInteger(record.pid)) server = record.pid
    }
  } catch {}
  if (alive(watched) && fs.existsSync(env.REAP_PROJECT)) return
  clearInterval(timer)
  end("SIGTERM")
  setTimeout(() => { end("SIGKILL"); process.exit(0) }, ${REAP_GRACE_MS})
}, ${REAP_POLL_MS})
`

/** `sol server` in `project` on a free port, with a HOME of its own, and
 * its reaper, which watches `watched` (the process running the tests). */
export async function startServer(project: string, watched = testPid): Promise<DevServer> {
  let home = join(project, "home")
  let port = await freePort()
  let launcher = command("bun", [join(await cliDir(), "bin", "sol"), "server", "--port", String(port)], {
    cwd: project,
    env: { HOME: home, USERPROFILE: home },
  }).spawn()
  await launcher.stdin.close()
  let reaper = command("bun", ["-e", REAPER], {
    detached: true,
    env: { REAP_WATCHED: String(watched), REAP_LAUNCHER: String(launcher.pid), REAP_HOME: home, REAP_PROJECT: project },
  }).spawn()
  let server: DevServer = { launcher, reaper, port, home, output: [], ended: false }
  void collect(launcher.stdout, server.output)
  void collect(launcher.stderr, server.output)
  void launcher.status().then(() => {
    server.ended = true
  })
  return server
}

/** The server process's pid, from its registry record in the test's HOME. */
export async function serverPid(server: DevServer): Promise<number | null> {
  let servers = join(server.home, ".solidrt", "servers")
  let [record] = await glob("*/live.json", { cwd: servers }).catch(() => [])
  return record ? (await file(join(servers, record)).json()).pid : null
}

/** Shut the server down and wait for its launcher; on every outcome kill
 * what is left, and the reaper. */
export async function stop(server: DevServer) {
  let pid = await serverPid(server)
  try {
    if (!server.ended) {
      await fetch(`http://127.0.0.1:${server.port}/__control__/shutdown`, { method: "POST" }).catch(() => null)
      let deadline = Date.now() + STOP_MS
      while (!server.ended && Date.now() < deadline) await sleep(POLL_MS)
    }
  } finally {
    if (!server.ended) server.launcher.kill()
    if (pid !== null && alive(pid)) kill(pid)
    if (server.reaper.pid !== undefined && alive(server.reaper.pid)) kill(server.reaper.pid)
  }
}

export async function get(server: DevServer, path: string): Promise<{ status: number; text: string }> {
  let response = await fetch(`http://127.0.0.1:${server.port}${path}`)
  return { status: response.status, text: await response.text() }
}

/** The planned asset at `path`, as `/__control__/assets` reports it. */
export async function assetOf(server: DevServer, path: string): Promise<AssetsResponse["assets"][number] | undefined> {
  let body = (await (await fetch(`http://127.0.0.1:${server.port}/__control__/assets`)).json()) as AssetsResponse
  return body.assets.find((asset) => asset.path === path)
}

export async function stateOf(server: DevServer, path: string): Promise<string | undefined> {
  return (await assetOf(server, path))?.state
}

/** A fixture copy whose flux tool takes SLOW_MS, with `files` (text by
 * path from the project root) written into it before the server starts,
 * and `body` given a server on it; everything stopped and removed on every
 * outcome. */
export async function withServer(
  name: string,
  edit: (solidrt: Record<string, any>) => void,
  body: (server: DevServer, project: string) => Promise<void>,
  files: Record<string, string> = {},
) {
  await withProject(name, async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[2].options = { waitMs: SLOW_MS }
      edit(solidrt)
    })
    for (let [path, text] of Object.entries(files)) await file(join(project, path)).write(text)
    let server = await startServer(project)
    try {
      await body(server, project)
    } finally {
      await stop(server)
      await rm(server.home, { recursive: true, force: true })
    }
  })
}
