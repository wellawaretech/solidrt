// Writes the files of a new project from the scaffold: the shared files, the
// starter of the selected extensions, its tests and the icons. No prompt and
// no install (main.ts), so the starter test (tests/starters.test.ts) writes
// every starter the way `sol init` does.
import { cp, mkdir, readFile, readdir, writeFile } from "node:fs/promises"
import { basename, dirname, join, resolve } from "node:path"
import { EXTENSIONS, resolveMarkers, templateOf, type Extension } from "./extensions"

export const SCAFFOLD_DIR = join(import.meta.dir, "scaffold")
const TEMPLATES_DIR = join(SCAFFOLD_DIR, "templates")
/** The name of a project whose folder gives none. */
export const DEFAULT_NAME = "solidrt-app"

// Project files, for every template or (`with`) for the ones of an
// extension. Sources live in cli/src/init/scaffold/. The .gitignore is stored
// there as `gitignore` because npm strips files literally named `.gitignore`
// from published packages, so it is renamed on the way out. The starter
// tests sit outside a tests/ folder there, where this repo's own `sol test`
// would pick them up and fail on their `@/` import. The per-template src/
// comes from scaffold/templates/.
const PROJECT_FILES: Array<{ from: string; to: string; with?: string }> = [
  { from: "package.json", to: "package.json" },
  { from: "tsconfig.json", to: "tsconfig.json" },
  { from: "gitignore", to: ".gitignore" },
  { from: "mcp.json", to: ".mcp.json" },
  { from: "AGENTS.md", to: "AGENTS.md" },
  { from: "README.md", to: "README.md" },
  { from: "app.test.tsx", to: "tests/app.test.tsx" },
  { from: "navigation.test.tsx", to: "tests/navigation.test.tsx", with: "router" },
]

// A valid npm package name derived from the target directory.
function packageName(dir: string): string {
  let name = basename(resolve(dir))
    .toLowerCase()
    .replace(/[^a-z0-9-_.]/g, "-")
  return name || DEFAULT_NAME
}

/** Write a new project with `extensions` into `dir`, which must not exist. */
export async function writeProject(dir: string, extensions: readonly Extension[]): Promise<void> {
  for (let { from, to, with: key } of PROJECT_FILES) {
    if (key !== undefined && !extensions.some((ext) => ext.key === key)) continue
    let dest = join(dir, to)
    await mkdir(dirname(dest), { recursive: true })
    let body = await readFile(join(SCAFFOLD_DIR, from), "utf8")
    if (to === "AGENTS.md") body = resolveMarkers(body, extensions)
    if (to === "README.md") body = body.replaceAll("{{name}}", packageName(dir))
    await writeFile(dest, body)
  }

  // The template's files become the project's src/. Entries may be nested
  // directories (e.g. an asset folder), so copy recursively.
  let templateDir = join(TEMPLATES_DIR, templateOf(extensions))
  await mkdir(join(dir, "src"), { recursive: true })
  for (let file of await readdir(templateDir)) {
    await cp(join(templateDir, file), join(dir, "src", file), { recursive: true })
  }

  // The assets/ convention folder, created up front: everything in it ships
  // with the app, and the dev watcher only picks up an assets/ folder that
  // exists when it starts. It starts with the SolidRT logo as the app icon,
  // for the author to replace: the .svg feeds the player tiles and desktop
  // window icon, the pre-rendered .png sibling the Android launcher icon
  // (`sol pack --apk`; SVG cannot be rasterized at pack time).
  await mkdir(join(dir, "assets"), { recursive: true })
  for (let icon of ["icon.svg", "icon.png"]) {
    await cp(join(SCAFFOLD_DIR, icon), join(dir, "assets", icon))
  }

  // The scaffold package.json carries a placeholder name and every extension
  // dependency; set the name from the target folder and keep only the
  // selected extensions.
  let pkgPath = join(dir, "package.json")
  let pkg = JSON.parse(await readFile(pkgPath, "utf8"))
  pkg.name = packageName(dir)
  for (let ext of EXTENSIONS) {
    if (!extensions.includes(ext)) delete pkg.dependencies[ext.pkg]
  }
  await writeFile(pkgPath, JSON.stringify(pkg, null, 2) + "\n")
}
