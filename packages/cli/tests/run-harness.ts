// How a test of any package runs a command as a user runs it: a tool
// script under bun, or `sol <args>` of this checkout, through
// flux:subprocess, to its end or killed at a bound, with its exit code and
// its output as text. Not a test file itself: `sol test` runs only
// `*.test.ts`. The asset stage's harness (assets-harness.ts) and the tool
// tests of 2d and 3d run their commands through it.

import { file, realpath } from "flux:fs"
import { join } from "flux:path"
import { command } from "flux:subprocess"

/** A command's end: its exit code (null when a signal ended it) and what it
 * printed. */
export type Run = { code: number | null; stdout: string; stderr: string }

/** The package a test file belongs to: `sol test` runs the file in the
 * sandbox <package>/.solidrt-data/test/data, three folders below the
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
