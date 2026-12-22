// How `sol tool` and the asset stage read a source and a tool file and
// find the installed tools, with no node builtins so
// the rules test under flux (tests/tool.test.ts). A tool runs under bun
// unless its file is `<name>.flux.ts`, which runs under the flux binary;
// an installed tool is named by its file without the suffix, so a name
// never ends in `.ts` and a source that does is a path to a project's
// own script.

const SCRIPT_SUFFIX = ".ts"
const FLUX_SUFFIX = ".flux.ts"

export type Host = "bun" | "flux"

/** Whether a file is a tool at all: a `.ts` that is not a declaration. */
export function isToolFile(file: string): boolean {
  return file.endsWith(SCRIPT_SUFFIX) && !file.endsWith(".d.ts")
}

/** The host a tool file runs under, by its suffix. */
export function hostOf(file: string): Host {
  return file.endsWith(FLUX_SUFFIX) ? "flux" : "bun"
}

/** An installed tool's name within its package: the file without its
 * suffix (`model.flux.ts` and `model.ts` are both `model`). */
export function nameOf(file: string): string {
  return file.slice(0, -(file.endsWith(FLUX_SUFFIX) ? FLUX_SUFFIX : SCRIPT_SUFFIX).length)
}

/** Whether a source names a file to run rather than an installed tool. */
export function isScriptPath(source: string): boolean {
  return source.endsWith(SCRIPT_SUFFIX)
}

/** The declaration beside a tool file (`<name>.tool.json`, beside
 * `<name>.ts` or `<name>.flux.ts`), by the same suffix rule as nameOf. */
export function declarationOf(script: string): string {
  return nameOf(script) + DECLARATION_SUFFIX
}

/** An installed tool: `<package>/<name>`, its script, the host its suffix
 * picks, and its declaration's path when it ships one (a tool that
 * converts assets). */
export type InstalledTool = { name: string; script: string; host: Host; declaration: string | null }

const DECLARATION_SUFFIX = ".tool.json"
const SCOPE = "node_modules/@solidrt"

/**
 * Every tool the project at `projectDir` resolves, sorted by name: the
 * `tools/` of each `@solidrt/<package>` in `node_modules` of the project's
 * directory or the nearest directory above it that has that package. That
 * is Node's module resolution, the copy an `import` in the project gets: a
 * workspace member finds the packages hoisted to the workspace root, and a
 * package installed at two levels is taken from the nearer one, tools or
 * not. `names` lists a directory's entries (node's readdirSync for sol
 * tool, flux:fs for the asset stage), and an empty list for a missing one.
 */
export async function installedTools(projectDir: string, names: (dir: string) => string[] | Promise<string[]>): Promise<InstalledTool[]> {
  let seen = new Set<string>()
  let tools: InstalledTool[] = []
  for (let dir: string | null = projectDir; dir !== null; dir = parentOf(dir)) {
    let scope = joinPath(dir, SCOPE)
    for (let pkg of await names(scope)) {
      if (seen.has(pkg)) continue
      seen.add(pkg)
      let toolsDir = joinPath(scope, `${pkg}/tools`)
      let files = await names(toolsDir)
      for (let file of files) {
        if (!isToolFile(file)) continue
        let declaration = declarationOf(file)
        tools.push({
          name: `${pkg}/${nameOf(file)}`,
          script: joinPath(toolsDir, file),
          host: hostOf(file),
          declaration: files.includes(declaration) ? joinPath(toolsDir, declaration) : null,
        })
      }
    }
  }
  return tools.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
}

// A root ("/", "C:\") keeps its separator; any other directory loses a
// trailing one.
const ROOT = /^([A-Za-z]:)?[\\/]$/

function joinPath(dir: string, rest: string): string {
  return ROOT.test(dir) ? dir + rest : `${dir.replace(/[\\/]+$/, "")}/${rest}`
}

// The directory above `dir`, or null at a root; "/" and "\" alike.
function parentOf(dir: string): string | null {
  let trimmed = dir.replace(/[\\/]+$/, "")
  let at = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"))
  if (at < 0) return null
  let parent = trimmed.slice(0, at + 1)
  return ROOT.test(parent) ? parent : parent.slice(0, -1)
}
