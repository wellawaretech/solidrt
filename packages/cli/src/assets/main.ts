// sol assets: the project's assets/ as the app receives them. The stage
// itself is a flux program (src/stage/); this command finds or builds its
// script (lib/assets.ts), runs it in the project root, and writes the
// built tree for --output. `--prepare` is the stage's own call back into
// bun (prepare.ts).
//
//   sol assets                  Convert what is stale; one line per file that is not plain.
//   sol assets --dev            The same, for the dev profile (default: production).
//   sol assets --output <dir>   Also write the built tree to <dir>/assets/.
//   sol assets --json           One AssetsOutput object on stdout.

import { cpSync, existsSync, mkdirSync, readdirSync, rmSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { sources, values } from "../lib/args"
import { fail } from "../lib/fail"
import { runStage } from "../lib/assets"
import type { BuiltAsset } from "../types/assets"

export async function main(): Promise<void> {
  if (values.prepare !== undefined) {
    let { main: prepare } = await import("./prepare")
    await prepare(values.prepare, sources)
    return
  }
  if (sources.length > 0) fail(`sol assets takes no file: it converts the assets/ of the project at the cwd (got ${sources[0]})`)
  if (!existsSync("package.json")) fail(`No package.json in ${process.cwd()}: sol assets runs in a project's root`)
  let output = values.output === undefined ? null : checkOutput(resolve(values.output))
  let built = await runStage(process.cwd(), values.dev ? "dev" : "production", { print: values.json })
  if (built === null) process.exit(1)
  if (output !== null) writeTree(output, built)
}

// An --output that holds nothing, or the tree of an earlier run (its
// assets/ folder and nothing else): never someone's other files.
function checkOutput(dir: string): string {
  let existing = existsSync(dir) ? readdirSync(dir) : []
  if (existing.length > 0 && !existing.includes("assets")) fail(`${dir} is not empty and holds no assets/ of an earlier run; choose another --output`)
  return dir
}

// The tree of an earlier run is replaced whole, so a removed asset cannot
// stay behind.
function writeTree(dir: string, built: BuiltAsset[]) {
  let assets = join(dir, "assets")
  rmSync(assets, { recursive: true, force: true })
  mkdirSync(assets, { recursive: true })
  for (let asset of built) {
    let dest = join(dir, asset.path)
    mkdirSync(dirname(dest), { recursive: true })
    cpSync(asset.file, dest)
  }
  console.log(`>> wrote ${built.length} assets to ${assets}`)
}
