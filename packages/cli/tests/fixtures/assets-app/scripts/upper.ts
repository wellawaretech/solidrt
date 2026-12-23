#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

// A bun tool of the asset stage's tests: the source in upper case, then
// the upper-cased file the `include` option names (an input, consumed with
// `consume`), then `suffix`. It reads first, prints "read", and only then
// waits `waitMs` (a slow tool), so a test can change an input after the
// tool read it; `holdWhile` then holds the run while a file at the path it
// names exists, HOLD_LIMIT_MS at most (a conversion the test lets end);
// `touch` writes the include back as it read it while it
// runs (a tool that rewrites the bytes it read); `grow` appends a line to
// it (an input that keeps changing); `ahead` sets the include's modification time to
// AHEAD_MTIME before it reads, the same on every run (a file whose time is
// ahead of the clock). `fail` fails the conversion with a message, and so
// does an include that reads "fail", after the wait (an input whose fix
// can land while the tool runs), and so does a file at the path
// `failWhile` names while it exists (a failure that is no input's).
// `childMs` starts a process that lives that long and inherits the tool's
// output (a tool that leaves a child behind; the tool does not wait for
// it), and prints its pid. `report` lists more paths among its inputs
// without reading them (an input that is a directory). It
// prints "run" on every run, which the tests count, and keeps "last.txt"
// in its cache.

import * as fs from "node:fs"
import { readFileSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import { checkConvertOptions, convertRequest, convertRequestPath } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"

// Bun's own spawn, which the tool surface leaves out: only this fixture
// starts a process.
declare let Bun: {
  spawn(cmd: string[], options: { stdin: "ignore"; stdout: "inherit"; stderr: "inherit"; detached: boolean }): { pid: number; unref(): void }
}
// Node's utimesSync and existsSync, which the tool surface leaves out too.
let { utimesSync, existsSync } = fs as unknown as { utimesSync(path: string, atime: Date, mtime: Date): void; existsSync(path: string): boolean }

// The time `ahead` gives the include: far past any test run's clock.
const AHEAD_MTIME = new Date(Date.UTC(2100, 0, 1))
/** How long `holdWhile` holds a run at most: a test's own bound. */
const HOLD_LIMIT_MS = 30000
/** How often a held run looks whether its file is gone. */
const HOLD_POLL_MS = 25

let requestPath = convertRequestPath(process.argv)
if (requestPath === undefined) {
  console.error("Usage: upper.ts --convert <request file>")
  process.exit(1)
}
let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
let options = request.options
checkConvertOptions(options, ["include", "consume", "suffix", "fail", "failWhile", "waitMs", "holdWhile", "touch", "grow", "ahead", "childMs", "report"])
console.log("run")
if (options.fail === true || (typeof options.failWhile === "string" && existsSync(options.failWhile))) {
  console.error("upper: fails on purpose")
  process.exit(1)
}
if (typeof options.childMs === "number") {
  // On Windows bun (libuv) puts a child that is not detached in a job of
  // its own, which ends the child when the tool exits; a detached child is
  // only in the tool's job (the stage's) and outlives the tool. On Unix
  // detached would take the child out of the tool's group: off there.
  let detached = process.platform === "win32"
  let child = Bun.spawn([process.argv[0]!, "-e", `setTimeout(() => {}, ${options.childMs})`], { stdin: "ignore", stdout: "inherit", stderr: "inherit", detached })
  // Not waited for: the tool ends when its own work does.
  child.unref()
  console.log(`child pid ${child.pid}`)
}
let raw = (path: string) => new TextDecoder().decode(readFileSync(path))
let text = raw(request.source).toUpperCase()
let inputs: string[] = []
let included = ""
if (typeof options.include === "string") {
  if (options.ahead === true) utimesSync(options.include, AHEAD_MTIME, AHEAD_MTIME)
  included = raw(options.include)
  text += included.toUpperCase()
  inputs.push(options.include)
  if (options.touch === true) writeFileSync(options.include, included)
  if (options.grow === true) writeFileSync(options.include, `${included}more\n`)
}
console.log("read")
if (typeof options.waitMs === "number") await new Promise<void>((resolve) => setTimeout(resolve, options.waitMs as number))
if (typeof options.holdWhile === "string") {
  let end = Date.now() + HOLD_LIMIT_MS
  while (Date.now() < end && existsSync(options.holdWhile)) await new Promise<void>((resolve) => setTimeout(resolve, HOLD_POLL_MS))
}
if (included.trim() === "fail") {
  console.error(`upper: ${options.include} fails on purpose`)
  process.exit(1)
}
if (typeof options.suffix === "string") text += options.suffix
if (Array.isArray(options.report)) inputs.push(...options.report.filter((path): path is string => typeof path === "string"))

writeFileSync(request.output, text)
writeFileSync(join(request.cache, "last.txt"), text)
let result: ConvertResult = { inputs, consumed: options.consume === true ? inputs : [], cache: ["last.txt"] }
writeFileSync(request.result, JSON.stringify(result))
