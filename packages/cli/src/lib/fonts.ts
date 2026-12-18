// The `solidrt.fonts` map in package.json: what an app says about fonts on
// top of the ones its runtime carries (lattice::Fonts; the stock runtime
// binds the three roles below, a custom runtime whatever its lib.rs says).
// Each key is a registration alias:
//
//   "solidrt": {
//     "fonts": {
//       "sans": "./assets/fonts/Inter.ttf",  // the app's face under sans, replacing the runtime's
//       "serif": true,                       // the runtime's (the same as leaving the key out)
//       "mono": false,                       // drops the runtime's mono: the role resolves like sans
//       "display": "./assets/fonts/F.ttf",   // adds a face, selectable as fontFamily "display"
//       "title": [                           // adds a family of static files: fontWeight and
//         "./assets/fonts/T-Regular.ttf",    // fontStyle pick the file, as CSS font matching does
//         "./assets/fonts/T-Bold.ttf"
//       ]
//     }
//   }
//
// The dev client, `sol render` and a pack apply the same map over the same
// runtime set (collectAssets turns it into the manifest's font annotations),
// and a pack ships only the files the app binds. Pure: the shape rules, with
// no file system, so they are testable on flux (tests/project-fonts.test.ts).

/**
 * The role aliases the stock runtime binds (Noto Sans, Noto Serif, Noto
 * Sans Mono): what a boolean in the map can toggle in a project without a
 * runtime of its own. A custom runtime's set is its lib.rs's, listed by
 * its build beside its binaries (project.ts runtimeFontAliases).
 */
export const STOCK_FONT_ROLES = ["sans", "serif", "mono"]

/** A font annotation: an alias bound to an assets/ file, or to nothing (no
 * path) when the app drops the runner's default for that role. Several
 * under one alias are one family's files. */
export type ManifestFont = { alias: string; path?: string }

/** The longest alias the manifest and the trailer carry, in bytes. */
const MAX_ALIAS_BYTES = 255

/**
 * The first thing wrong with `fonts`, the map as package.json has it, or
 * null when it is well-formed: a map of alias to a file path, a non-empty
 * array of distinct file paths (one family's files), true or false, where a
 * boolean names a font of the runtime, so it must be one of
 * `runtimeAliases`, the set the runtime binds; null when that set is not
 * known (a custom runtime not built on this host), which leaves the boolean
 * to the runtime (lattice warns on a dropped alias it does not bind).
 */
export function checkFontsMap(fonts: unknown, runtimeAliases: string[] | null): string | null {
  if (typeof fonts !== "object" || fonts === null || Array.isArray(fonts)) {
    return 'The "solidrt.fonts" key in package.json must be a map of alias to font file path (or an array of paths, or true/false)'
  }
  for (let [alias, value] of Object.entries(fonts)) {
    let files = Array.isArray(value) && value.every((file) => typeof file === "string") && value.length > 0
    if (typeof value !== "boolean" && typeof value !== "string" && !files) {
      return `"solidrt.fonts": "${alias}" must be a font file path, a non-empty array of font file paths, true or false, got ${JSON.stringify(value)}`
    }
    if (files && new Set(value).size !== value.length) {
      return `"solidrt.fonts": "${alias}" lists a font file more than once`
    }
    if (new TextEncoder().encode(alias).length > MAX_ALIAS_BYTES) {
      return `"solidrt.fonts": alias "${alias}" is too long (max ${MAX_ALIAS_BYTES} bytes)`
    }
    if (typeof value === "boolean" && runtimeAliases !== null && !runtimeAliases.includes(alias)) {
      let binds = runtimeAliases.length ? `only ${runtimeAliases.join("/")}` : "none"
      return `"solidrt.fonts": "${alias}": ${value} toggles a font of the runtime, but it binds ${binds}`
    }
  }
  return null
}

/**
 * The manifest's font annotations for `fonts`, a well-formed map (see
 * checkFontsMap): one per file of each alias, an array giving one per
 * family file, an alias alone for `false`, nothing for `true` (the
 * runtime's font is no project asset). `assetPath` turns a file as
 * package.json writes it into its manifest path (or fails the command).
 * Returns the first error instead when an alias lists one file twice under
 * two spellings ("./assets/a.ttf" and "assets/a.ttf").
 */
export function fontAnnotations(
  fonts: Record<string, string | string[] | boolean>,
  assetPath: (alias: string, file: string) => string,
): ManifestFont[] | string {
  let out: ManifestFont[] = []
  for (let [alias, value] of Object.entries(fonts)) {
    if (value === true) continue
    if (value === false) {
      out.push({ alias })
      continue
    }
    let paths: string[] = []
    for (let file of typeof value === "string" ? [value] : value) {
      let path = assetPath(alias, file)
      if (paths.includes(path)) return `"solidrt.fonts": "${alias}" lists ${path} more than once`
      paths.push(path)
      out.push({ path, alias })
    }
  }
  return out
}

/**
 * What a pack does about fonts, for its report: what the app binds or
 * drops (a family's files as one entry, "title from a.ttf + b.ttf"), then
 * what the runtime it is packed for carries (`runtime` is its listed set;
 * null when the project's runtime has not been built here).
 */
export function describeFonts(fonts: ManifestFont[], runtime: string[] | null): string {
  let claimed = [...new Set(fonts.map((f) => f.alias))]
  let rest = runtime?.filter((alias) => !claimed.includes(alias))
  let runtimes = rest === undefined ? "the runtime's" : `the runtime's (${rest.length ? rest.join(", ") : "none"})`
  if (fonts.length === 0) return runtimes
  let own = claimed.map((alias) => {
    let paths = fonts.filter((f) => f.alias === alias && f.path).map((f) => f.path)
    return paths.length ? `${alias} from ${paths.join(" + ")}` : `${alias} dropped`
  })
  return `${own.join(", ")}; the rest ${runtimes}`
}

/**
 * The hint for a project runtime that compiles in fonts its app never
 * draws, or null when there are none: each alias the app claims (`claimed`,
 * dropped with `false` or replaced with its own file) whose runtime face is
 * in `runtimeAliases`, the set the project's runtime binds. Those bytes stay
 * in the binary whatever package.json says; only the runtime's lib.rs can
 * leave them out. The stock runtime has no such hint: its set is fixed.
 */
export function compiledInUnusedHint(claimed: string[], runtimeAliases: string[] | null): string | null {
  let unused = claimed.filter((alias) => runtimeAliases?.includes(alias))
  if (unused.length === 0) return null
  let list = unused.join(", ")
  return `The app drops or replaces ${list}, which the runtime still compiles in: delete ${unused.length === 1 ? "its line" : "their lines"} in fonts() of the runtime's lib.rs to leave the bytes out`
}
