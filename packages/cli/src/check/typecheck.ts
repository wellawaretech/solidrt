import { existsSync, mkdirSync, rmSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { findIsolateModules } from "../bundle/bundler"
import { ambientIncludes } from "./includes"

// Typechecking an app entry with the project's own tsc, reporting only
// diagnostics in app code. Used by `sol check` (the hard gate) and by the dev
// server's startup check (it spawns `sol check <entry>`). @solidrt packages ship
// raw .ts sources, so a strict consumer config surfaces their internal errors
// too; those are counted and hidden, not the caller's problem to wade through.

// Walk up from the entry to the enclosing project (tsconfig.json or, failing
// that, package.json).
export function findProjectRoot(entry: string): string | null {
  let dir = dirname(resolve(entry))
  let byConfig: string | null = null
  let byPackage: string | null = null
  while (true) {
    if (!byConfig && existsSync(join(dir, "tsconfig.json"))) byConfig = dir
    if (!byPackage && existsSync(join(dir, "package.json"))) byPackage = dir
    let parent = dirname(dir)
    if (parent === dir) return byConfig ?? byPackage
    dir = parent
  }
}

// One tsc --pretty false diagnostic: the "path(line,col): error TS...: ..."
// head line plus any indented continuation lines.
export type Diagnostic = { head: string; lines: string[]; inDependencies: boolean }

function parseDiagnostics(output: string): Diagnostic[] {
  let diagnostics: Diagnostic[] = []
  let current: Diagnostic | null = null
  for (let line of output.split("\n")) {
    let head =
      /^(.*?)\(\d+,\d+\): (error|warning) TS\d+: /.exec(line) ??
      /^(error|warning) TS\d+: /.exec(line)
    if (head) {
      let file = line.includes("): ") ? head[1]! : ""
      current = { head: line, lines: [line], inDependencies: file.includes("node_modules") }
      diagnostics.push(current)
    } else if (current && line.trim() !== "") {
      current.lines.push(line)
    }
  }
  return diagnostics
}

// The project's tsc, found by walking up from the project root: an example
// app can carry a tsconfig without its own node_modules (monorepo case).
function findTsc(fromDir: string): string | null {
  let dir = fromDir
  while (true) {
    let tsc = join(dir, "node_modules", ".bin", process.platform === "win32" ? "tsc.exe" : "tsc")
    if (existsSync(tsc)) return tsc
    let parent = dirname(dir)
    if (parent === dir) return null
    dir = parent
  }
}

export type TypecheckResult = { app: Diagnostic[]; hidden: number }

// Typecheck the entry's program, not the enclosing project: a transient
// config extends the project's tsconfig and roots the program at the entry
// alone, plus the ambient declarations inside the tsconfig's own include
// roots, so tsc checks the entry's import closure and the .d.ts files the
// project claims. A folder outside those roots (a checked-out repository, a
// vendored tool) is never part of the program. The config lives in the project-local .solidrt-data (the dev-artifact dir; absolute
// paths inside, so its location only matters for type-package resolution,
// which walks up to the project's node_modules from there).
export async function typecheck(root: string, entry: string): Promise<TypecheckResult | null> {
  let tsconfig = join(root, "tsconfig.json")
  if (!existsSync(tsconfig)) {
    console.warn("Typecheck skipped: no tsconfig.json above the entry")
    return null
  }
  let tsc = findTsc(root)
  if (!tsc) {
    console.warn("Typecheck skipped: no tsc in the project (add the typescript devDependency)")
    return null
  }
  let dataDir = join(root, ".solidrt-data")
  mkdirSync(dataDir, { recursive: true })
  let config = join(dataDir, `typecheck-${process.pid}.tsconfig.json`)
  // The include narrows the inherited one (files and include are unioned, so
  // without it a base config's include would drag the whole project back into
  // the program) down to declaration files only. Those are the one thing the
  // entry's import closure cannot reach: an ambient `declare module "*.glsl"`
  // applies precisely because nothing imports it, so entry-only rooting would
  // silently drop it and every asset import would fail with TS2307. They are
  // taken from the tsconfig's include roots, not the whole root, and the
  // inherited exclude still applies. The patterns are absolute.
  // Isolate modules are program roots of their own: main reaches them by
  // `import type` at most, and one nothing imports would otherwise go
  // unchecked.
  let files = [resolve(entry), ...findIsolateModules(dirname(resolve(entry))).map((m) => m.path)]
  let include = ambientIncludes(await projectIncludes(tsc, root)).map((p) => resolve(root, p))
  await Bun.write(config, JSON.stringify({ extends: tsconfig, include, files }))
  try {
    let proc = Bun.spawn([tsc, "-p", config, "--noEmit", "--pretty", "false"], {
      cwd: root,
      stdout: "pipe",
      stderr: "pipe",
    })
    let [out, err] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
    ])
    await proc.exited
    let diagnostics = parseDiagnostics(out + err)
    let app = diagnostics.filter((d) => !d.inDependencies)
    return { app, hidden: diagnostics.length - app.length }
  } finally {
    rmSync(config, { force: true })
  }
}

// tsc's include when a tsconfig (and every config it extends) names none:
// everything under the root.
const DEFAULT_INCLUDE = ["**/*"]

// The include patterns of the project's tsconfig, with its extends chain
// resolved, relative to the root. `--showConfig` omits the key when no config
// sets it, which means tsc's default. A config tsc cannot read falls back to
// the default too; the typecheck run itself then reports the config error.
async function projectIncludes(tsc: string, root: string): Promise<string[]> {
  let proc = Bun.spawn([tsc, "-p", join(root, "tsconfig.json"), "--showConfig"], {
    cwd: root,
    stdout: "pipe",
    stderr: "ignore",
  })
  let out = await new Response(proc.stdout).text()
  if ((await proc.exited) !== 0) return DEFAULT_INCLUDE
  try {
    let include = JSON.parse(out).include
    return Array.isArray(include) ? include : DEFAULT_INCLUDE
  } catch {
    return DEFAULT_INCLUDE
  }
}

// Print a typecheck result (diagnostics, then the one-line verdict) and return
// whether app-code errors were found. Callers pass repl-aware printers when
// the output lands over a live prompt (the dev-server startup check).
export function reportTypes(
  types: TypecheckResult,
  log: (...args: any[]) => void = console.log,
  error: (...args: any[]) => void = console.error,
): boolean {
  for (let d of types.app) error(d.lines.join("\n"))
  if (types.app.length > 0) {
    let hidden = types.hidden > 0 ? ` (${types.hidden} in dependencies hidden)` : ""
    error(`${types.app.length} type error${types.app.length === 1 ? "" : "s"} in app code${hidden}`)
    return true
  }
  if (types.hidden > 0) log(`Types OK (${types.hidden} dependency-internal errors hidden)`)
  else log("Types OK")
  return false
}
