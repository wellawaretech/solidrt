// The folders of one `sol test` run in the projects it tests. Everything the
// run stages or empties is in a folder of its own, so two runs of one
// project side by side never touch each other's files. The folder stays to be
// looked at until the next run of the project. A failed app test's snapshots
// are moved out of it, to a path that is the same for every run.

import { existsSync, mkdirSync, readdirSync, renameSync, rmSync } from "node:fs"
import { join } from "node:path"
import { pidAlive } from "../lib/registry"

// The project's tool state, the folder the dev server keeps its own in.
const DATA_DIR = ".solidrt-data"
// A run's folder in it: named by the process, so that a later run sees which
// ones belong to a run that is over. What is in it is three folders below the
// project, where a test finds the project's files (tests/run-harness.ts
// packageDir).
const RUN_DIR = /^test-(\d+)$/
// Where the snapshots of failed tests go, a folder per test file.
const RESULTS_DIR = "test"
export const FAILURES_DIR = "failures"

// Best effort: another run that starts now removes the same ones, and on
// Windows a process that just ended can hold a file a moment longer. The next
// run tries again.
function remove(dir: string): void {
  try {
    rmSync(dir, { recursive: true, force: true })
  } catch {}
}

let runDirs = new Map<string, string>()

/**
 * This run's folder in `project`, made empty at the first call, which also
 * removes the folders of the runs that are over.
 */
export function runDir(project: string): string {
  let known = runDirs.get(project)
  if (known !== undefined) return known
  let data = join(project, DATA_DIR)
  let dir = join(data, `test-${process.pid}`)
  mkdirSync(data, { recursive: true })
  for (let name of readdirSync(data)) {
    let pid = Number(RUN_DIR.exec(name)?.[1])
    // A folder of our own pid is of a run that is over too: the OS uses a
    // pid again.
    if (pid === process.pid || (pid > 0 && !pidAlive(pid))) remove(join(data, name))
  }
  // Fails when a folder of our own pid could not be removed: a run starts
  // from nothing.
  mkdirSync(dir)
  runDirs.set(project, dir)
  return dir
}

/**
 * Put the snapshots the test file `name` left in its `stage` where the report
 * names them, in place of an earlier run's (none, when nothing failed).
 * Returns the folder they are in: still the stage's, when another run of the
 * file puts its own there at this moment.
 */
export function publishFailures(project: string, name: string, stage: string): string {
  let results = join(project, DATA_DIR, RESULTS_DIR, name)
  let failures = join(results, FAILURES_DIR)
  let left = join(stage, FAILURES_DIR)
  try {
    rmSync(results, { recursive: true, force: true })
    if (!existsSync(left)) return failures
    mkdirSync(results, { recursive: true })
    renameSync(left, failures)
    return failures
  } catch {
    return left
  }
}
