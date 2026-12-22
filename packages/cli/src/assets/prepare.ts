// sol assets --prepare <out dir> <tool>...: the tools the asset stage will
// run, each as one plain-JS file and its hash. Only bun bundles, so the
// stage (a flux program, src/stage/) runs this once per stage and again for
// a tool whose files changed (src/stage/tools.ts). A tool is an installed one by its name
// (`3d/model`, found as `sol tool` finds it: tool/pick.ts) or a project's
// script by its path from the cwd (a name ending in `.ts`). It writes
// `<out dir>/<tool file name>.<host>.js` (src/stage/names.ts) and prints one JSON
// list on stdout: `[{ name, host, script, sha256, inputs }]`, `script` the
// written bundle, `sha256` its hash (the tool's identity in the stage's
// key: every version in the tree is 0.0.0, so a version cannot tell a
// changed tool), `inputs` the files it was built from.

import { existsSync, mkdirSync, readdirSync, renameSync } from "node:fs"
import { join, resolve } from "node:path"
import { sha256Hex } from "@solidrt/core/convert"
import { buildFluxScript, buildInputs } from "../lib/flux-script"
import { fail } from "../lib/fail"
import { hostOf, installedTools, isScriptPath } from "../tool/pick"
import type { Host } from "../tool/pick"
import { toolFileName } from "../stage/names"
import type { PreparedTool } from "../types/assets"

function names(dir: string): string[] {
  try {
    return readdirSync(dir).sort()
  } catch {
    return []
  }
}

// The tool's source file, or a failed command that says what was looked for.
async function sourceOf(name: string): Promise<{ script: string; host: Host }> {
  if (isScriptPath(name)) {
    let script = resolve(name)
    if (!existsSync(script)) fail(`No such tool script: ${script}`)
    return { script, host: hostOf(name) }
  }
  let installed = (await installedTools(process.cwd(), names)).find((tool) => tool.name === name)
  if (!installed) fail(`No such tool: ${name} (looked in node_modules/@solidrt/*/tools/ of ${process.cwd()} and each folder above)`)
  return { script: installed.script, host: installed.host }
}

// A bun tool bundles for bun, where its node: imports are builtins; a flux
// tool as every flux script of sol does.
async function bundle(source: string, host: Host, outfile: string, name: string): Promise<string[]> {
  if (host === "flux") return buildFluxScript(source, outfile, `the tool ${name}`)
  let result = await Bun.build({ entrypoints: [source], target: "bun", format: "esm", metafile: true })
  if (!result.success) {
    console.error(`[cli] Failed to bundle the tool ${name}:`)
    for (let log of result.logs) console.error(String(log))
    process.exit(1)
  }
  await Bun.write(outfile, result.outputs[0]!)
  return buildInputs(result)
}

export async function prepare(outDir: string, tools: string[]): Promise<PreparedTool[]> {
  mkdirSync(outDir, { recursive: true })
  let prepared: PreparedTool[] = []
  for (let name of tools) {
    let { script: source, host } = await sourceOf(name)
    let script = join(resolve(outDir), `${await toolFileName(name)}.${host}.js`)
    // Built beside its place and renamed over it: a stage of another
    // process may be running the bundle there.
    let temp = `${script}.${process.pid}.tmp`
    let inputs = await bundle(source, host, temp, name)
    let code = await Bun.file(temp).bytes()
    renameSync(temp, script)
    prepared.push({ name, host, script, sha256: await sha256Hex(code), inputs: inputs.filter((input) => existsSync(input)).sort() })
  }
  return prepared
}

/** The command's --prepare form: the list on stdout. */
export async function main(outDir: string, tools: string[]): Promise<void> {
  let prepared = await prepare(outDir, tools)
  await Bun.write(Bun.stdout, JSON.stringify(prepared))
}
