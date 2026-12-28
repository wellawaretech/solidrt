// How a test of any package runs a command as a user runs it: a tool
// script under bun, or `sol <args>` of this checkout, through
// flux:subprocess, to its end or killed at a bound, with its exit code and
// its output as text. Not a test file itself: `sol test` runs only
// `*.test.ts`. The asset stage's harness (assets-harness.ts) and the tool
// tests of 2d and 3d run their commands through it, each command within
// the test's own time (msLeft), and a tool test's project of its own is
// made and removed by withToolProject.

import { dir, file, realpath, rm } from "flux:fs"
import { dirname, join } from "flux:path"
import { command } from "flux:subprocess"
import { env } from "flux:process"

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
 * every command and wait of a test that runs one. */
export function msLeft(): number {
  return Math.max(0, deadline - Date.now())
}

/** A project of its own named `name` in the sandbox, given to `body` and
 * removed on every outcome: a package.json that names it (with `solidrt`
 * as its key of that name, when given) and `files`, each a path from the
 * project root (written with "/") to its text or bytes. */
export async function withToolProject(
  name: string,
  files: Record<string, string | Uint8Array>,
  body: (project: string) => Promise<void>,
  solidrt?: Record<string, unknown>,
): Promise<void> {
  let project = join(await realpath("."), name)
  await rm(project, { recursive: true, force: true })
  try {
    await dir(project).create()
    await file(join(project, "package.json")).write(JSON.stringify({ name, solidrt }))
    for (let [path, content] of Object.entries(files)) {
      let at = join(project, ...path.split("/"))
      await dir(dirname(at)).create()
      await file(at).write(content)
    }
    await body(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

/** A command's end: its exit code (null when a signal ended it) and what it
 * printed. */
/** The environment variable that says this run must have the dev client:
 * CI's app job sets it to "1", so a test that cannot find the client fails
 * there instead of saying it did not run. */
export const REQUIRE_DEV_CLIENT_ENV = "SOLIDRT_REQUIRE_DEV_CLIENT"

/** Whether this run must have the dev client (CI's app job). */
export function clientRequired(): boolean {
  return env[REQUIRE_DEV_CLIENT_ENV] === "1"
}

export type Run = { code: number | null; stdout: string; stderr: string }

/** The package a test file belongs to: `sol test` runs the file in the
 * sandbox <package>/.solidrt-data/test-<pid>/data, three folders below the
 * package, whose package.json must name `name`. */
export async function packageDir(name: string): Promise<string> {
  let dir = await realpath(join("..", "..", ".."))
  let pkg = await file(join(dir, "package.json")).json()
  if (pkg.name !== name) throw new Error(`The sandbox is not three folders below ${name}: ${dir} holds ${pkg.name}`)
  return dir
}

/** `program <args...>` in `cwd`, to its end, or killed after `timeoutMs`. */
export async function runCommand(program: string, args: string[], cwd: string, timeoutMs: number): Promise<Run> {
  let result = await command(program, args, { cwd, timeoutMs }).output()
  return {
    code: result.code,
    stdout: typeof result.stdout === "string" ? result.stdout : "",
    stderr: typeof result.stderr === "string" ? result.stderr : "",
  }
}

/** The `sol` script of this checkout (packages/cli/bin/sol), found from
 * the sandbox of a test of any of its packages. */
export async function solScript(): Promise<string> {
  return join(await realpath(join("..", "..", "..")), "..", "cli", "bin", "sol")
}

/** `sol <args...>` of this checkout in `cwd`, under bun, to its end, or
 * killed after `timeoutMs`. */
export async function runSol(cwd: string, args: string[], timeoutMs: number): Promise<Run> {
  return runCommand("bun", [await solScript(), ...args], cwd, timeoutMs)
}
