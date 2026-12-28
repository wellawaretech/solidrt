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
import { platform } from "flux:process"
import { MS_PER_SECOND } from "../src/lib/time"
import { MTIME_CLOCK_SLACK_MS } from "../src/stage/stage"
import type { AssetsOutput, BuiltAsset } from "../src/types/assets"
import { clientRequired, msLeft, REQUIRE_DEV_CLIENT_ENV, runSol, type Run } from "./run-harness.ts"

export { msLeft, RUNNER_TEST_MS, TEARDOWN_MS } from "./run-harness.ts"

/** The CLI package: the test's working directory is its sandbox, three
 * levels below (packages/cli/.solidrt-data/test-<pid>/data). */
export async function cliDir(): Promise<string> {
  return realpath("../../..")
}

/** The folder of a project's build state (the asset cache, test stages),
 * which a copy of the fixture never takes. */
export const DATA_DIR = ".solidrt-data"

/** The folder of the one `sol test` run a project of its own has seen
 * (src/test/run-dir.ts). */
export async function testRunDir(project: string): Promise<string> {
  let data = join(project, DATA_DIR)
  let runs = (await dir(data).entries()).filter((entry) => /^test-\d+$/.test(entry.name))
  if (runs.length !== 1) throw new Error(`${data} holds the folders of ${runs.length} test runs, not of one`)
  return runs[0]!.path
}

/** The fixture's bun tool (fixtures/assets-app/scripts/upper.ts), as a
 * rule names it. */
export const UPPER = "./scripts/upper.ts"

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

// On Windows a just-stopped subprocess can hold file handles briefly after
// its process exits (the kernel releases them asynchronously), so a
// remove_dir_all right after stage.stop() hits "being used by another
// process". A few short retries let the handles drain.
const RM_RETRIES = platform === "win32" ? 5 : 0
const RM_RETRY_MS = 120

async function rmRetry(path: string): Promise<void> {
  for (let attempt = 0; ; attempt++) {
    try {
      await rm(path, { recursive: true, force: true })
      return
    } catch (e) {
      if (attempt >= RM_RETRIES) throw e
      await new Promise<void>((resolve) => setTimeout(resolve, RM_RETRY_MS))
    }
  }
}

/** A fresh copy of the fixture project named `name` in the sandbox, given
 * to `body`; removed on every outcome. */
export async function withProject(name: string, body: (project: string) => Promise<void>): Promise<void> {
  let project = join(await realpath("."), name)
  await rmRetry(project)
  await copyProject(join(await cliDir(), "tests", "fixtures", "assets-app"), project)
  // Past the window in which the stage takes a file new to it as written
  // during its conversion (and converts once more): a test counts runs.
  await new Promise<void>((resolve) => setTimeout(resolve, MTIME_CLOCK_SLACK_MS + 1))
  try {
    await body(project)
  } finally {
    await rmRetry(project)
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
 * the caller checks first, and passes unless the run must have the client
 * (clientRequired: CI sets SOLIDRT_REQUIRE_DEV_CLIENT=1 where it built one);
 * with one, the run exits 0 and its summary counts passed tests and no
 * failed one. Throws with the output else. */
export function appTestPassed(run: Run): void {
  let output = `${run.stdout}${run.stderr}`
  if (output.includes(NO_CLIENT)) {
    if (clientRequired()) throw new Error(`No dev client ran the app test, and ${REQUIRE_DEV_CLIENT_ENV} says one is there:\n${output}`)
    return
  }
  if (run.code !== 0 || !/^Tests: [0-9]+ passed /m.test(output)) throw new Error(`The app test failed:\n${output}`)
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
