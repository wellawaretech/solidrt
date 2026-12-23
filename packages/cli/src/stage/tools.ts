// The tools the asset stage binds and runs: the installed ones with their
// declarations (`<name>.tool.json`, @solidrt/core/convert), the project's
// own scripts a rule names, and each prepared as one plain-JS file whose
// hash is the tool's identity (src/assets/prepare.ts, run through `sol
// assets --prepare`, since only bun bundles).

import { dir, file } from "flux:fs"
import { join } from "flux:path"
import { command } from "flux:subprocess"
import { lineSplitter, supervise, type Supervised } from "./process"
import { toolDeclaration, type ToolDeclaration } from "@solidrt/core/convert"
import { declarationOf, hostOf, installedTools, isScriptPath, type Host } from "../tool/pick"
import type { PreparedTool } from "../types/assets"
import type { AssetRule, DefaultTool } from "./rules"

/** How long preparing the tools may take: a bundle each, milliseconds per
 * tool; the bound ends a wedged bun. */
export const PREPARE_TIMEOUT_MS = 120_000

// The largest declaration the stage reads: a few patterns and names.
const MAX_DECLARATION_BYTES = 64 * 1024

// The largest list `sol assets --prepare` prints: a few hundred bytes per
// input file of each tool. More ends the preparation as it is read.
const MAX_PREPARE_OUTPUT_BYTES = 16 * 1024 * 1024

// How much of the preparation's stderr a failure keeps, in UTF-16 code
// units.
const MAX_PREPARE_ERROR_LENGTH = 64 * 1024

/** A tool the stage may bind: its name, its source and its declaration. */
export type StageTool = { name: string; script: string; host: Host; declaration: ToolDeclaration }

export type ToolSet = {
  /** Every tool a rule names or a declaration's `sources` may bind, by name. */
  byName: Map<string, StageTool>
  /** The tools that bind files by their declared `sources`. */
  defaults: DefaultTool[]
}

async function names(path: string): Promise<string[]> {
  try {
    return (await dir(path).entries()).map((entry) => entry.name).sort()
  } catch {
    return []
  }
}

async function readDeclaration(path: string, tool: string): Promise<ToolDeclaration> {
  let handle = file(path)
  if (!(await handle.exists())) throw new Error(`The tool ${tool} converts nothing: it has no ${path}`)
  if ((await handle.stat()).size > MAX_DECLARATION_BYTES) throw new Error(`${path} is larger than ${MAX_DECLARATION_BYTES} bytes`)
  try {
    return toolDeclaration(JSON.parse(await handle.text()))
  } catch (e) {
    throw new Error(`${path}: ${e instanceof Error ? e.message : String(e)}`)
  }
}

/** The installed tools that declare a conversion, and the tools the rules
 * name. Throws an Error that names a rule's tool that does not exist or
 * declares nothing, and a declaration that is wrong. */
export async function loadTools(project: string, rules: AssetRule[]): Promise<ToolSet> {
  let byName = new Map<string, StageTool>()
  let defaults: DefaultTool[] = []
  let installed = await installedTools(project, names)
  for (let tool of installed) {
    if (tool.declaration === null) continue
    let declaration = await readDeclaration(tool.declaration, tool.name)
    byName.set(tool.name, { name: tool.name, script: tool.script, host: tool.host, declaration })
    if (declaration.sources?.length) defaults.push({ name: tool.name, sources: declaration.sources })
  }
  for (let rule of rules) {
    let name = rule.tool
    if (name === false || byName.has(name)) continue
    if (isScriptPath(name)) {
      let script = join(project, name)
      if (!(await file(script).exists())) throw new Error(`"solidrt.assets.files": no such tool script: ${script}`)
      byName.set(name, { name, script, host: hostOf(name), declaration: await readDeclaration(declarationOf(script), name) })
      continue
    }
    let found = installed.find((tool) => tool.name === name)
    if (!found) {
      let known = installed.filter((tool) => tool.declaration !== null).map((tool) => tool.name)
      throw new Error(`"solidrt.assets.files": no such tool: ${name} (${known.length ? `the tools that convert: ${known.join(", ")}` : "no installed tool converts"})`)
    }
    // Installed, but without a declaration (installed with one, it is in
    // byName already).
    throw new Error(`"solidrt.assets.files": the tool ${name} converts nothing: it has no ${declarationOf(found.script)}`)
  }
  return { byName, defaults }
}

/** One input file of a prepared tool as it was when the tool was prepared. */
type Seen = { path: string; size: number; mtime: number | undefined }

type Prepared = PreparedTool & { seen: Seen[] }

async function statOf(path: string): Promise<Seen> {
  try {
    let stat = await file(path).stat()
    return { path, size: stat.size, mtime: stat.mtime }
  } catch {
    return { path, size: -1, mtime: undefined }
  }
}

function isPreparedList(json: unknown): json is PreparedTool[] {
  return (
    Array.isArray(json) &&
    json.every(
      (t) =>
        typeof t === "object" &&
        t !== null &&
        typeof t.name === "string" &&
        (t.host === "bun" || t.host === "flux") &&
        typeof t.script === "string" &&
        typeof t.sha256 === "string" &&
        Array.isArray(t.inputs) &&
        t.inputs.every((input: unknown) => typeof input === "string"),
    )
  )
}

/**
 * The prepared tools of a stage: each tool bundled once, and again when a
 * file it was built from changed (a project's own tool script being
 * edited, a package's source in a workspace). `sol` gives the command
 * prefix that runs sol under bun (lib/sol-command.ts), asked for when a
 * tool is first prepared; it throws when there is none. The preparing
 * process is in `children` while it runs, for the stage's stop().
 */
export function preparedTools(project: string, toolsDir: string, sol: () => string[], children: Set<Supervised>) {
  let prepared = new Map<string, Prepared>()
  let running: Promise<void> | null = null

  async function changed(tool: Prepared): Promise<boolean> {
    for (let seen of tool.seen) {
      let now = await statOf(seen.path)
      if (now.size !== seen.size || now.mtime !== seen.mtime) return true
    }
    return false
  }

  async function prepareNow(tools: string[]): Promise<void> {
    let [program, ...prefix] = sol()
    let child = command(program!, [...prefix, "assets", "--prepare", toolsDir, ...tools], { cwd: project, group: true }).spawn()
    let chunks: Uint8Array[] = []
    let bytes = 0
    let stderr = ""
    let err = lineSplitter((line) => {
      if (stderr.length < MAX_PREPARE_ERROR_LENGTH) stderr = `${stderr}${line}\n`.slice(0, MAX_PREPARE_ERROR_LENGTH)
    })
    let run = supervise(child, PREPARE_TIMEOUT_MS, {
      stdout: (chunk) => {
        bytes += chunk.length
        if (bytes > MAX_PREPARE_OUTPUT_BYTES) void run.kill("over")
        else chunks.push(chunk)
      },
      stderr: (chunk) => err.push(chunk),
    })
    children.add(run)
    let ended
    try {
      ended = await run.done
    } finally {
      children.delete(run)
    }
    err.end()
    let { status, killed } = ended
    if (killed === "over") throw new Error(`Preparing the tools printed more than ${MAX_PREPARE_OUTPUT_BYTES} bytes`)
    if (killed === "timeout") throw new Error(`Preparing the tools ${tools.join(", ")} was still running after ${PREPARE_TIMEOUT_MS} ms, so it was stopped`)
    if (killed === "stop") throw new Error("The stage was stopped")
    if (!status.success) {
      let why = status.code === null ? `ended by ${status.signal ?? "a signal"}` : "failed"
      throw new Error(`Preparing the tools ${tools.join(", ")} ${why}${stderr.trim() ? `:\n${stderr.trim()}` : ""}`)
    }
    let joined = new Uint8Array(bytes)
    let at = 0
    for (let chunk of chunks) {
      joined.set(chunk, at)
      at += chunk.length
    }
    let stdout = new TextDecoder().decode(joined)
    let list: unknown
    try {
      list = JSON.parse(stdout)
    } catch {
      list = null
    }
    if (!isPreparedList(list)) throw new Error(`Preparing the tools ${tools.join(", ")} printed no list of tools`)
    for (let tool of list) prepared.set(tool.name, { ...tool, seen: await Promise.all(tool.inputs.map(statOf)) })
  }

  return {
    /** The prepared form of each of `tools`, bundled now where it was not
     * or where one of its files changed since. One preparation at a time. */
    async get(tools: string[]): Promise<Map<string, PreparedTool>> {
      while (running) await running
      let stale: string[] = []
      for (let name of tools) {
        let tool = prepared.get(name)
        if (!tool || (await changed(tool))) stale.push(name)
      }
      if (stale.length > 0) {
        running = prepareNow(stale)
        try {
          await running
        } finally {
          running = null
        }
      }
      let out = new Map<string, PreparedTool>()
      for (let name of tools) out.set(name, prepared.get(name)!)
      return out
    },
    /** The files the prepared tools were built from, outside node_modules:
     * what the dev server watches besides the app's own inputs. */
    inputs(): string[] {
      let all = new Set<string>()
      for (let tool of prepared.values()) {
        for (let seen of tool.seen) if (!/[\\/]node_modules[\\/]/.test(seen.path)) all.add(seen.path)
      }
      return [...all].sort()
    },
  }
}

export type PreparedToolSet = ReturnType<typeof preparedTools>
