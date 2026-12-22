// The harness of the asset stage's tests (asset-stage.test.ts,
// asset-flows.test.ts, dev-assets.test.ts). Not a test file itself: `sol
// test` runs only `*.test.ts`. Each test copies the fixture project
// (fixtures/assets-app/) into a folder of its own in the sandbox, runs the
// real command (`bun bin/sol ...`) in it through flux:subprocess, and
// removes the folder on every outcome (`withProject`). The copy leaves out
// the build state a run in the fixture itself would leave (.solidrt-data/:
// a cache made from other sources) and is older than the stage's change
// window before a test starts.

import { command } from "flux:subprocess"
import { dir, file, realpath, rm } from "flux:fs"
import { join } from "flux:path"
import { MS_PER_SECOND } from "../src/lib/time"
import { MTIME_CLOCK_SLACK_MS } from "../src/stage/stage"
import type { AssetsOutput, BuiltAsset } from "../src/types/assets"
import { runSol, type Run } from "./run-harness.ts"

/** flux:test's cap on one test (DEFAULT_TIMEOUT in
 * flux/src/test_plugins/host.rs): a test still running then is stopped
 * with a bare "Timed out", none of its output, and its finally blocks never
 * run. */
export const RUNNER_TEST_MS = 30000

/** What a test keeps of that cap for its teardown (stopping a server,
 * removing its folder), so that its own bounds fail first, with what the
 * command printed. */
export const TEARDOWN_MS = 5000

// The end of this test's own time. Every test runs in an engine of its own,
// which evaluates this module anew, as the runner's cap starts.
let deadline = Date.now() + RUNNER_TEST_MS - TEARDOWN_MS

/** How long this test may still wait before its teardown: the bound of
 * every command and wait of the harness. */
export function msLeft(): number {
  return Math.max(0, deadline - Date.now())
}

/** The CLI package: the test's working directory is its sandbox, three
 * levels below (packages/cli/.solidrt-data/test/data). */
export async function cliDir(): Promise<string> {
  return realpath("../../..")
}

/** The folder of a project's build state (the asset cache, test stages),
 * which a copy of the fixture never takes. */
export const DATA_DIR = ".solidrt-data"

/** Copy the project at `from` to `to`, without its build state. */
export async function copyProject(from: string, to: string): Promise<void> {
  await dir(to).create()
  for (let entry of await dir(from).entries()) {
    if (entry.name === DATA_DIR) continue
    let target = join(to, entry.name)
    if (entry.type === "directory") await copyProject(entry.path, target)
    else await file(target).write(await file(entry.path).bytes())
  }
}

/** A fresh copy of the fixture project named `name` in the sandbox, given
 * to `body`; removed on every outcome. */
export async function withProject(name: string, body: (project: string) => Promise<void>): Promise<void> {
  let project = join(await realpath("."), name)
  await rm(project, { recursive: true, force: true })
  await copyProject(join(await cliDir(), "tests", "fixtures", "assets-app"), project)
  // Past the window in which the stage takes a file new to it as written
  // during its conversion (and converts once more): a test counts runs.
  await new Promise<void>((resolve) => setTimeout(resolve, MTIME_CLOCK_SLACK_MS + 1))
  try {
    await body(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

export type { Run }

/** What `sol test` prints when this machine has no dev client to run an
 * app test on (lib/util.ts, requireBinary): the CI job of the flux tests
 * builds none, and checks the stage without it. */
export const NO_CLIENT = "Could not find solidrt-go binary"

/** The pass rule of a fixture app test run through `sol test` (a run of
 * the files that hold one, asset-flows.test.ts and atlas-stage.test.ts):
 * without a dev client the run ends at NO_CLIENT, after the stage, which
 * the caller checks first; with one, the run exits 0 and its summary
 * counts passed tests and no failed one. Throws with the output else.
 * Whether it ran on a client. The CI job of the app tests runs both files
 * again with a client. */
export function appTestPassed(run: Run): boolean {
  let output = `${run.stdout}${run.stderr}`
  if (output.includes(NO_CLIENT)) return false
  if (run.code !== 0 || !/^Tests: [0-9]+ passed /m.test(output)) throw new Error(`The app test failed:\n${output}`)
  return true
}

/** `sol <args...>` in `cwd`, to its end, or killed when the test's time
 * is up. */
export async function sol(cwd: string, args: string[]): Promise<Run> {
  return runSol(cwd, args, msLeft())
}

/** A sol command running (`pid`, the bun process that runs it), its output
 * lines (stdout and stderr together) as they come, each with the time it
 * arrived. */
export type Running = { pid: number; lines: { at: number; text: string }[]; done: Promise<{ code: number | null; at: number }> }

/** `sol <args...>` in `cwd`, started; killed when the test's time is up
 * (msLeft). */
export async function startSol(cwd: string, args: string[]): Promise<Running> {
  let child = command("bun", [join(await cliDir(), "bin", "sol"), ...args], { cwd, timeoutMs: msLeft() }).spawn()
  await child.stdin.close()
  let lines: Running["lines"] = []
  let collect = async (stream: ReadableStream<Uint8Array>) => {
    let decoder = new TextDecoder()
    let rest = ""
    for await (let chunk of stream) {
      rest += decoder.decode(chunk, { stream: true })
      let parts = rest.split("\n")
      rest = parts.pop() ?? ""
      for (let line of parts) lines.push({ at: Date.now(), text: line.replace(/\r$/, "") })
    }
    if (rest) lines.push({ at: Date.now(), text: rest })
  }
  let streams = Promise.all([collect(child.stdout), collect(child.stderr)])
  let done = (async () => {
    let status = await child.status()
    let at = Date.now()
    await streams
    return { code: status.code, at }
  })()
  return { pid: child.pid!, lines, done }

}

/** How often a wait for a line looks again. */
const LINE_POLL_MS = 25

/** Wait until a line of `run` holds `text`; that line. Throws with the
 * output when the command ended first or the test's time is up. */
export async function lineOf(run: Running, text: string): Promise<{ at: number; text: string }> {
  let ended = false
  void run.done.then(() => (ended = true))
  let end = Date.now() + msLeft()
  for (;;) {
    let found = run.lines.find((line) => line.text.includes(text))
    if (found) return found
    if (ended || Date.now() > end) throw new Error(`No line with "${text}":\n${run.lines.map((line) => line.text).join("\n")}`)
    await new Promise<void>((resolve) => setTimeout(resolve, LINE_POLL_MS))
  }
}

/** `sol assets --json [extra]` in `project`: the built tree by path, and
 * the sources each tool run converted ("<path>: run" lines). Throws with
 * the command's output when it failed. */
export async function assets(project: string, extra: string[] = []): Promise<{ built: Map<string, BuiltAsset>; runs: string[]; run: Run }> {
  let run = await sol(project, ["assets", "--json", ...extra])
  if (run.code !== 0) throw new Error(`sol assets failed (${run.code}):\n${run.stderr}`)
  let output = JSON.parse(run.stdout) as AssetsOutput
  let runs = run.stderr
    .split("\n")
    .filter((line) => line.endsWith(": run"))
    .map((line) => line.slice(0, -": run".length))
    .sort()
  return { built: new Map(output.assets.map((asset) => [asset.path, asset])), runs, run }
}

/** The text of a built asset's file. */
export async function textOf(built: Map<string, BuiltAsset>, path: string): Promise<string> {
  let asset = built.get(path)
  if (!asset) throw new Error(`${path} is not built: ${[...built.keys()].join(", ")}`)
  return file(asset.file).text()
}

/** Set a file's modification time `ms` into the past: flux:fs sets no
 * times, so bun's utimesSync does. */
export async function age(path: string, ms: number) {
  let seconds = (Date.now() - ms) / MS_PER_SECOND
  let run = await command("bun", ["-e", `require("node:fs").utimesSync(process.env.AGE_PATH, ${seconds}, ${seconds})`], {
    env: { AGE_PATH: path },
  }).output()
  if (!run.success) throw new Error(`Could not age ${path}: ${String(run.stderr)}`)
}

/** Change the project's `solidrt` key with `edit`. */
export async function editConfig(project: string, edit: (solidrt: Record<string, any>) => void): Promise<void> {
  let path = join(project, "package.json")
  let pkg = await file(path).json()
  edit(pkg.solidrt)
  await file(path).write(JSON.stringify(pkg, null, 2))
}
