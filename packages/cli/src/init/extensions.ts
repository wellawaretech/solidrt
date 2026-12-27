// The extensions `sol init` offers, and what a selection decides: the
// starter template, the lines of AGENTS.md, and what `--with` accepts. Pure:
// text in, text out, so the tests (tests/init-extensions.test.ts) run it
// without a file system; project.ts writes the files.

const DEFAULT_TEMPLATE = "default"

// Optional packages an app can opt into on top of core. Each maps to a
// dependency in the scaffold package.json (kept when selected, removed
// otherwise), to a marker key fencing its lines in scaffold/AGENTS.md (also
// its label in the picker and its name in --with), and optionally to a
// starter under scaffold/templates/. Extensions that bring a starter
// combine: the folder for several is their templates joined with `+`, in
// the order below (`router+components`).
export interface Extension {
  pkg: string
  key: string
  template?: string
  description: string
}

export const EXTENSIONS: readonly Extension[] = [
  {
    pkg: "@solidrt/router",
    key: "router",
    template: "router",
    description: "declarative routing between screens",
  },
  {
    pkg: "@solidrt/components",
    key: "components",
    template: "components",
    description: "widgets and theming",
  },
  { pkg: "@solidrt/2d", key: "2d", description: "general purpose 2D library" },
  { pkg: "@solidrt/3d", key: "3d", description: "general purpose 3D library" },
]

/**
 * The extensions a `--with` value names (`router,components`), in the order
 * of EXTENSIONS, or what is wrong with it.
 */
export function parseExtensions(raw: string): { extensions: Extension[] } | { error: string } {
  let keys = raw.split(",").map((key) => key.trim())
  let unknown = keys.find((key) => !EXTENSIONS.some((ext) => ext.key === key))
  if (unknown !== undefined) {
    let known = EXTENSIONS.map((ext) => ext.key).join(", ")
    return {
      error: `Invalid --with value "${raw}": "${unknown}" is not one of ${known} (separate several with commas)`,
    }
  }
  return { extensions: EXTENSIONS.filter((ext) => keys.includes(ext.key)) }
}

/**
 * The folder under scaffold/templates/ the starter src/ comes from: the
 * selected extensions that bring a template, combined; with none, the core
 * `default` starter.
 */
export function templateOf(extensions: readonly Extension[]): string {
  let templates = extensions.flatMap((ext) => ext.template ?? [])
  return templates.join("+") || DEFAULT_TEMPLATE
}

/**
 * One AGENTS.md serves every template, so the lines that point an agent at
 * an extension's docs are fenced between `<!-- <key>:begin/end -->` markers:
 * with the extension selected only the markers go, without it the block goes
 * too, so an app never ships references to files that are not installed.
 */
export function resolveMarkers(text: string, extensions: readonly Extension[]): string {
  for (let ext of EXTENSIONS) {
    let selected = extensions.includes(ext)
    let block = new RegExp(`^<!-- ${ext.key}:begin -->\\n[\\s\\S]*?^<!-- ${ext.key}:end -->\\n`, "gm")
    let marker = new RegExp(`^<!-- ${ext.key}:(?:begin|end) -->\\n`, "gm")
    text = selected ? text.replace(marker, "") : text.replace(block, "")
  }
  return text
}
