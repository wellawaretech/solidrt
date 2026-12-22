import { transformAsync, type PluginItem } from "@babel/core"
import jsx from "@babel/plugin-syntax-jsx"
import ts from "@babel/preset-typescript"
import remapping from "@jridgewell/remapping"
import solid from "@solidjs/babel-plugin"
import { type BunPlugin, type BuildArtifact } from "bun"
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { dirname, join, relative, resolve as resolvePath, sep } from "node:path"
import { values } from "../lib/args"
import type { Mode } from "../lib/mode"
import { requireBinary, runQuiet } from "../lib/util"
import { fail } from "../lib/fail"
import type { BundleOutput } from "../types/bundle"
import { manifestAssetFor, type ManifestAsset } from "../lib/project"
import { stripGlslComments } from "./glsl-comments"

// Babel plugin: rewrite `import data from "../x" with { type: "binary" }` into an
// inline Uint8Array of the file's bytes, and `with { type: "text" }` into an
// inline string of its UTF-8 contents. The import attribute is invisible to
// Bun's bundler and its plugins in this Bun version, so we handle it here in the
// transform where the AST still carries it. Inlining (rather than emitting a
// separate asset) keeps a single bundle output and hands JS a Uint8Array, which
// is what createImage and friends expect. Binary is decoded at runtime via the
// global atob; for ASCII-extension files (.jpg/.png/...) we may add an
// attribute-free path later. Both attributes work on any extension, so shader
// and other text sources inline by attribute the same way bytes do; `.svg` is
// additionally text-loaded without an attribute (see Bun's `loader` below).
// Inlined files leave no trace in the module graph, so the plugin records
// each one in `inputs` (see `BundleOutput.inputs`). With `stripGlsl` (a
// production build), a shader file's text import loses its comments
// (glslComments below). With `shadersOnly` (a dependency's pass, see
// loadDependency), only shader files imported as text are rewritten; the
// dependency's other attribute imports keep Bun's own handling.
function inlineImport(inputs: Set<string>, stripGlsl = false, shadersOnly = false) {
  return ({ types: t }: { types: any }) => ({
    visitor: {
      ImportDeclaration(path: any, pluginState: any) {
        let attrs = path.node.attributes ?? path.node.assertions
        let kind = attrs?.find((a: any) => a.key.name === "type")?.value.value
        if (kind !== "binary" && kind !== "text") return
        if (shadersOnly && (kind !== "text" || !SHADER_FILE.test(path.node.source.value))) return

        let def = path.node.specifiers.find((s: any) => s.type === "ImportDefaultSpecifier")
        if (!def) {
          throw path.buildCodeFrameError(
            `A ${kind} import needs a default import: import data from "../file" with { type: "${kind}" }`,
          )
        }

        let importer = pluginState.file.opts.filename as string
        let abs = resolvePath(dirname(importer), path.node.source.value)
        inputs.add(abs)

        // text: var <local> = "<contents>"
        // binary: var <local> = Uint8Array.from(atob("<b64>"), c => c.charCodeAt(0))
        let text = () => {
          let contents = readFileSync(abs, "utf8")
          return stripGlsl && SHADER_FILE.test(abs) ? stripGlslComments([contents])[0]! : contents
        }
        let expr =
          kind === "text"
            ? t.stringLiteral(text())
            : t.callExpression(t.memberExpression(t.identifier("Uint8Array"), t.identifier("from")), [
                t.callExpression(t.identifier("atob"), [t.stringLiteral(readFileSync(abs).toString("base64"))]),
                t.arrowFunctionExpression(
                  [t.identifier("c")],
                  t.callExpression(t.memberExpression(t.identifier("c"), t.identifier("charCodeAt")), [
                    t.numericLiteral(0),
                  ]),
                ),
              ])
        path.replaceWith(t.variableDeclaration("var", [t.variableDeclarator(t.identifier(def.local.name), expr)]))
      },
    },
  })
}

// The shader file extensions assets.d.ts types as text, and a module that
// may import one (a quoted specifier ending in one).
let SHADER_FILE = /\.(glsl|vert|frag)$/
let SHADER_IMPORT = /\.(glsl|vert|frag)["']/

// Babel plugin for production builds: remove the comments from every shader
// template tagged with SolidRT's `glsl` (glsl-comments.ts), so the shipped
// bytecode carries no GLSL comments while dev keeps the source as written.
// The tag must be imported from a @solidrt/ module, by name or through a
// namespace (`gpu.glsl`): a tag of the same name from anywhere else is not
// ours to rewrite. Only `raw` is rewritten: Babel prints it, `glsl` is
// String.raw, and nothing reads `cooked` after this pass.
function glslComments({ types: t }: { types: any }) {
  let fromSolidrt = (binding: any) => binding?.kind === "module" && binding.path.parent.source.value.startsWith("@solidrt/")
  let isGlsl = (tag: any, scope: any) => {
    if (t.isIdentifier(tag)) {
      let binding = scope.getBinding(tag.name)
      return fromSolidrt(binding) && t.isImportSpecifier(binding.path.node) && t.isIdentifier(binding.path.node.imported, { name: "glsl" })
    }
    if (t.isMemberExpression(tag) && !tag.computed && t.isIdentifier(tag.property, { name: "glsl" }) && t.isIdentifier(tag.object)) {
      let binding = scope.getBinding(tag.object.name)
      return fromSolidrt(binding) && t.isImportNamespaceSpecifier(binding.path.node)
    }
    return false
  }
  return {
    visitor: {
      TaggedTemplateExpression(path: any) {
        if (!isGlsl(path.node.tag, path.scope)) return
        let quasis = path.node.quasi.quasis
        let raw = stripGlslComments(quasis.map((q: any) => q.value.raw))
        quasis.forEach((q: any, i: number) => (q.value.raw = raw[i]))
      },
    },
  }
}

// Concatenate only the JS outputs (entry point plus any code-split chunks) of a
// build, skipping emitted asset outputs. Bun's file loader emits binary assets
// as extra outputs; the callers that flatten outputs into a single code string
// must not glue those raw bytes onto the program.
async function codeFromOutputs(outputs: BuildArtifact[]): Promise<string> {
  let code = ""
  for (let o of outputs) {
    if (o.kind === "entry-point" || o.kind === "chunk") code += await o.text()
  }
  return code
}

// Run one project module through Babel for a Bun onLoad: the TS preset plus
// `plugins`, the file recorded in `inputs` and, with `babelMaps`, its
// transform map (original -> babel output) kept there by absolute path for
// sourcemap composition later (composeMap).
async function babelLoad(path: string, code: string, plugins: PluginItem[], inputs: Set<string>, babelMaps?: Map<string, object>) {
  inputs.add(path)
  let transforms = await transformAsync(code, {
    filename: path,
    sourceMaps: !!babelMaps,
    presets: [[ts]],
    plugins,
  })
  if (babelMaps && transforms?.map) babelMaps.set(path, transforms.map)
  return { contents: transforms?.code ?? "", loader: "js" as const }
}

// A dependency module (node_modules) in a production build. It keeps Bun's
// native loaders unless it may carry a shader: a template tagged with
// SolidRT's `glsl` (the 2d and 3d shaders, in an app on the published
// packages) or a shader file imported as text. Such a module takes a Babel
// pass that strips those comments and does nothing else.
async function loadDependency(path: string, inputs: Set<string>, babelMaps?: Map<string, object>) {
  let code = await Bun.file(path).text()
  let tagged = code.includes("@solidrt/") && code.includes("glsl")
  if (!tagged && !SHADER_IMPORT.test(code)) return undefined
  return babelLoad(path, code, [glslComments, inlineImport(inputs, true, true)], inputs, babelMaps)
}

// Bun build plugin that runs JSX/TSX through @solidjs/babel-plugin (universal
// generate, targeting @solidrt/core) plus the TS preset. `moduleName` only ends
// up as an import specifier in the emitted code, resolved from the app's tree at
// bundle time; the CLI itself never loads core, so core is deliberately neither
// a dependency nor a peer of this package (a second copy under the CLI could be
// hoisted over the app's and bundle two runtime instances). Plain .js/.ts app
// modules take the same path (solid is a no-op without JSX) so inlineImport
// can rewrite their `with { type: "binary" }` imports too; dependency code
// (node_modules) skips the babel detour and keeps Bun's native loaders.
// `stripGlsl` (a production build) adds the GLSL comment removal, and the
// dependency pass of loadDependency.
// `isolateEntry` is the one "use isolate" module this build may load (its own
// entry); loading any other one means a by-value import of an isolate module,
// which is a build error (see isolate modules below). Every file the plugin
// loads or inlines is recorded in `inputs`; `babelMaps` as in babelLoad.
function solidPlugin(inputs: Set<string>, stripGlsl: boolean, babelMaps?: Map<string, object>, isolateEntry?: string): BunPlugin {
  let glslPlugins = stripGlsl ? [glslComments] : []
  return {
    name: "bun-plugin-solid",
    setup: (build) => {
      build.onLoad({ filter: /\.(js|ts)x?$/ }, async (args) => {
        if (!/\.(js|ts)x$/.test(args.path) && args.path.includes("node_modules")) {
          return stripGlsl ? loadDependency(args.path, inputs, babelMaps) : undefined
        }
        let code = await Bun.file(args.path).text()
        if (args.path !== isolateEntry && hasIsolateDirective(code)) {
          throw new Error(
            `${args.path} is a "use isolate" module: import its types only (import type * as W from "../...") and call it through isolate() from flux:isolate`,
          )
        }
        let plugins = [jsx, [solid, { moduleName: "@solidrt/core", generate: "universal" }], inlineImport(inputs, stripGlsl), ...glslPlugins]
        return babelLoad(args.path, code, plugins, inputs, babelMaps)
      })
    },
  }
}

/**
 * The import-attribute rewrite on its own, for a bundle that runs no JSX (a
 * flux program, a flux test): the project's .js/.ts modules go through
 * Babel's TS preset plus inlineImport, so `with { type: "binary" }` and
 * `"text"` imports inline as in an app bundle; dependency code (node_modules)
 * keeps Bun's native loaders. `inputs`, `stripGlsl` and `babelMaps` as in
 * solidPlugin.
 */
export function inlinePlugin(inputs: Set<string>, stripGlsl: boolean, babelMaps?: Map<string, object>): BunPlugin {
  let plugins = [inlineImport(inputs, stripGlsl), ...(stripGlsl ? [glslComments] : [])]
  return {
    name: "bun-plugin-inline",
    setup: (build) => {
      build.onLoad({ filter: /\.(js|ts)$/ }, async (args) => {
        if (args.path.includes("node_modules")) return stripGlsl ? loadDependency(args.path, inputs, babelMaps) : undefined
        return babelLoad(args.path, await Bun.file(args.path).text(), plugins, inputs, babelMaps)
      })
    },
  }
}

// Isolate modules (okf/done/isolates-and-ports.md): a source file whose first
// statement is the "use isolate" directive is the entry of its own bundle,
// run by flux:isolate in a second runtime. Its id is its path relative to
// the source root (the entry's directory) without extension; the bundle
// travels as the manifest asset isolates/<id>.js (dev) or .fluxbc (pack). The
// main build never loads such a module (only `import type` reaches it), so
// the set is found by scanning the tree rather than by following imports.

// The directive is the first statement: leading whitespace, comments and a
// shebang may precede it, nothing else.
let ISOLATE_DIRECTIVE = /^(?:#![^\n]*\n)?(?:\s|\/\/[^\n]*|\/\*[\s\S]*?\*\/)*(?:"use isolate"|'use isolate')\s*(?:;|\n|$)/

export function hasIsolateDirective(code: string): boolean {
  return ISOLATE_DIRECTIVE.test(code)
}

// Never sources: dependencies, build output, and the folders kept output
// lands in (tool state is a dotfile, skipped anyway).
let SKIP_DIRS = new Set(["node_modules", "dist", "renders", "snapshots"])

/**
 * Depth-first files under `root`, visited as (absolute path, forward-slash
 * path relative to root). Dotfiles and `skipDirs` are skipped; a missing
 * root visits nothing.
 */
export function walkFiles(root: string, visit: (abs: string, rel: string) => void, skipDirs?: Set<string>) {
  if (!existsSync(root)) return
  let walk = (dir: string) => {
    for (let entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.name.startsWith(".") || skipDirs?.has(entry.name)) continue
      let abs = join(dir, entry.name)
      if (entry.isDirectory()) walk(abs)
      else if (entry.isFile()) visit(abs, relative(root, abs).split(sep).join("/"))
    }
  }
  walk(root)
}

export type IsolateModule = { id: string; path: string }

/** Every "use isolate" module under `root`, in id order. */
export function findIsolateModules(root: string): IsolateModule[] {
  let out: IsolateModule[] = []
  walkFiles(
    root,
    (abs, rel) => {
      if (!/\.(js|ts)x?$/.test(rel) || rel.endsWith(".d.ts")) return
      if (hasIsolateDirective(readFileSync(abs, "utf8"))) {
        out.push({ id: rel.replace(/\.(js|ts)x?$/, ""), path: abs })
      }
    },
    SKIP_DIRS,
  )
  out.sort((a, b) => (a.id < b.id ? -1 : 1))
  return out
}

/** The manifest asset path of an isolate bundle. */
export function isolateAssetPath(id: string, ext: "js" | "fluxbc"): string {
  return `isolates/${id}.${ext}`
}

// `project` is the project root (mode.ts decides it, never a search), or
// null for a file on its own: no assets in the manifest and no isolate
// modules (isolates are a project feature).
// `isolateRoot` is the directory the project's "use isolate" modules are
// found under and their ids count from: the entry's own directory when
// unset, which is the source root for an app entry. A build whose entry is
// not the app's (an app test, bundled from its test file) passes the app's.
// `target` is the platform the bundle resolves builtins for: "browser" (the
// default) for app code and flux scripts, whose builtins are the runtime
// module externals; "bun" for a bun program (the CLI's own commands, which
// `sol check` covers), whose node: imports are bun's.
export type BundleOptions = {
  entry: string
  dev: boolean
  minify: boolean
  project: string | null
  isolateRoot?: string
  target?: "browser" | "bun"
}

// The modules an app bundle leaves to the runtime it runs on: the platform's
// flux: and sol: modules and a custom runtime's runtime: ones (lattice's
// Modules::add). One fixed rule, the same in the test bundle and in the
// bytecode compiler's resolver (flux); never a per-app list.
export const RUNTIME_MODULES = ["flux:*", "sol:*", "runtime:*"]
// The same list as the resolver sees an import.
const RUNTIME_MODULE = /^(flux|sol|runtime):/
// The scheme of the modules only a project's own runtime has (lib/runtime.ts).
export const PROJECT_MODULE_SCHEME = "runtime:"

/**
 * Bun build plugin that records in `seen` every runtime module the build
 * imports, static or dynamic, as the resolver meets it. This is where a
 * build learns which ones it needs (the layer a test runs on,
 * `BundleOutput.projectModules`): Bun's metafile lists no externals. The
 * `external` option stays beside it, in every build that uses the plugin:
 * externals marked by a plugin alone make Bun (1.3) emit a `__require` shim
 * at the top of the bundle, the option alone gives clean output.
 */
export function runtimeModulesPlugin(seen: Set<string>): BunPlugin {
  return {
    name: "runtime modules",
    setup(build) {
      build.onResolve({ filter: RUNTIME_MODULE }, (args) => {
        seen.add(args.path)
        return { path: args.path, external: true }
      })
    },
  }
}

/** The `runtime:*` names among `seen`, sorted: `BundleOutput.projectModules`. */
export function projectModulesOf(seen: Set<string>): string[] {
  return [...seen].filter((name) => name.startsWith(PROJECT_MODULE_SCHEME)).sort()
}

/**
 * The project modules a prebuilt bundle (a `.sol.js`) imports, found the way
 * a build finds them: Bun resolves the file's imports with the plugin above
 * and the output is dropped. Null when the file does not parse, with the
 * errors printed.
 */
export async function prebuiltProjectModules(file: string): Promise<string[] | null> {
  let seen = new Set<string>()
  let result = await Bun.build({
    entrypoints: [file],
    target: "browser",
    format: "esm",
    external: RUNTIME_MODULES,
    plugins: [runtimeModulesPlugin(seen)],
    throw: false,
  })
  if (!result.success) {
    for (let msg of result.logs) console.error(msg)
    return null
  }
  return projectModulesOf(seen)
}

// The `sol bundle --json` stdout contract doubles as the in-process result,
// less the manifest: that lists the built assets, which only the callers
// that ship the bundle build (lib/assets.ts), so a check or a module probe
// converts nothing.
export type BundleResult = Omit<BundleOutput, "manifest">

/**
 * The bundle's sourcemaps keyed by the module name stack frames cite ("main"
 * for the app, the isolate id for each isolate), for the server's log remap.
 * Null when the build carries no maps (production builds).
 */
export function bundleMaps(result: BundleResult): Record<string, string> | null {
  let maps: Record<string, string> = {}
  if (result.map) maps.main = result.map
  for (let i of result.isolates) if (i.map) maps[i.id] = i.map
  return Object.keys(maps).length ? maps : null
}

// The pure bundle: every input is explicit, so it runs identically in the sol
// (Bun) process and in the `sol bundle --json` subprocess the dev server
// spawns. It never touches the ambient args/state singletons and never prints
// progress (callers own that), so its stdout stays clean for subprocess use.
export async function bundleWith(opts: BundleOptions): Promise<BundleResult | null> {
  // Define values are parsed as expressions, so string values need embedded
  // quotes - a bare word substitutes as an identifier and crashes at runtime.
  // import.meta.env.DEV is the solidrt build-mode constant (used by core's
  // leak sentinel; typed in core's types.d.ts). NODE_ENV stays defined as
  // ecosystem compat only: third-party libraries bundled into apps commonly
  // read it, and an unresolved `process` crashes at import time.
  let define: Record<string, string> = {
    "import.meta.env.DEV": opts.dev ? "true" : "false",
    "process.env.NODE_ENV": opts.dev ? '"development"' : '"production"',
  }

  // One Bun.build per entry: the app, then each isolate module as its own
  // self-contained bundle (splitting is off, so a helper both import gets
  // duplicated rather than shared). In dev every build gets a composed
  // sourcemap, keyed downstream by its module name.
  // Every file the bundle depends on (BundleOutput.inputs): what the plugin
  // loaded or inlined, plus every module in the build's sourcemap, which is
  // where dependency code (node_modules, workspace packages) shows up.
  let inputs = new Set<string>()
  let runtimeModules = new Set<string>()
  let build = async (entry: string, babelMaps?: Map<string, object>, isolateEntry?: string) => {
    let result = null
    try {
      result = await Bun.build({
        entrypoints: [entry],
        target: opts.target ?? "browser",
        format: "esm",
        minify: opts.minify,
        external: RUNTIME_MODULES,
        define,
        loader: { ".svg": "text" },
        sourcemap: babelMaps ? "external" : "none",
        plugins: [solidPlugin(inputs, !opts.dev, babelMaps, isolateEntry), runtimeModulesPlugin(runtimeModules)],
      })
    } catch (e) {
      console.error("[cli] compile error:\n", e)
      return null
    }
    if (!result.success) {
      for (let msg of result.logs) console.error(msg)
      return null
    }
    for (let source of await mapSources(result.outputs)) inputs.add(source)
    return result
  }

  let babelMaps = opts.dev ? new Map<string, object>() : undefined
  let main = await build(opts.entry, babelMaps)
  if (!main) return null
  let code = await codeFromOutputs(main.outputs)

  let isolates: { id: string; code: string; map: string | null }[] = []
  let modules = opts.project === null ? [] : findIsolateModules(opts.isolateRoot ?? dirname(resolvePath(opts.entry)))
  for (let module of modules) {
    let moduleMaps = opts.dev ? new Map<string, object>() : undefined
    let result = await build(module.path, moduleMaps, module.path)
    if (!result) return null
    isolates.push({
      id: module.id,
      code: await codeFromOutputs(result.outputs),
      map: await composeMap(result.outputs, moduleMaps),
    })
  }

  // The project files the manifest and the build read: package.json (app
  // identity, icon, fonts, the asset rules) and tsconfig.json (resolution,
  // JSX).
  if (opts.project !== null) {
    for (let name of ["package.json", "tsconfig.json"]) {
      let abs = join(opts.project, name)
      if (existsSync(abs)) inputs.add(abs)
    }
  }

  return {
    code,
    map: await composeMap(main.outputs, babelMaps),
    isolates,
    inputs: [...inputs].sort(),
    projectModules: projectModulesOf(runtimeModules),
  }
}

// The source files a build's sourcemap cites, as absolute paths (Bun writes
// them cwd-relative). Empty for a build without a map.
async function mapSources(outputs: BuildArtifact[]): Promise<string[]> {
  let out: string[] = []
  for (let o of outputs) {
    if ((o.kind !== "entry-point" && o.kind !== "chunk") || !o.sourcemap) continue
    let map = JSON.parse(await o.sourcemap.text())
    for (let source of map.sources ?? []) out.push(resolvePath(source))
  }
  return out
}

/** The manifest assets for a set of isolate bundles (dev form: isolates/<id>.js). */
export function isolateManifestAssets(isolates: { id: string; code: string }[]): ManifestAsset[] {
  return isolates.map((i) => manifestAssetFor(isolateAssetPath(i.id, "js"), Buffer.from(i.code, "utf8")))
}

// Write isolate bundles as `<dir>/<id>.js`, the shape the manifest lists and
// a prebuilt bundle's sibling isolates/ dir carries.
export function writeIsolates(dir: string, isolates: { id: string; code: string }[]) {
  for (let i of isolates) {
    let file = join(dir, `${i.id}.js`)
    mkdirSync(dirname(file), { recursive: true })
    writeFileSync(file, i.code)
  }
}

// Compose Bun's bundle map (babel output -> bundle) with the per-file Babel
// maps (original source -> babel output) so positions point at the .tsx
// sources. Bun ignores sourcemaps in plugin onLoad contents, so this second
// hop has to happen here. Only a single-artifact build gets a map: code
// splitting is off, and concatenated artifacts would invalidate offsets.
export async function composeMap(outputs: BuildArtifact[], babelMaps?: Map<string, object>): Promise<string | null> {
  if (!babelMaps) return null
  let js = outputs.filter((o) => o.kind === "entry-point" || o.kind === "chunk")
  if (js.length !== 1 || !js[0]!.sourcemap) return null
  let bunMap = JSON.parse(await js[0]!.sourcemap.text())
  let composed = remapping(bunMap, (file: string) => {
    // Bun writes cwd-relative source paths; the babel maps are keyed by the
    // absolute path. Serve each map exactly once: remapping asks again for a
    // served map's own original source, and that lookup must return null.
    let abs = resolvePath(file)
    let map = babelMaps.get(abs)
    babelMaps.delete(abs)
    return (map as any) ?? null
  })
  return composed.toString()
}

// The one-shot commands' bundle (bundle, pack, render): production unless
// --dev, on what the cwd and the argument decide (mode.ts).
export async function bundle(mode: Mode) {
  let dev = values.dev
  // Keep stdout clean when the bundle itself is written to stdout.
  if (!values.stdout) console.log(`[cli] Bundling (${dev ? "development" : "production"})`)
  return bundleWith({ entry: mode.entry, dev, minify: values.minify, project: mode.projectDir })
}

// A flux entry's isolate modules: everything under its isolates/ dir, id =
// the path relative to that dir without extension. Standalone flux resolves
// isolates by location, not directive - module <id> is
// <entry dir>/isolates/<id>.fluxbc or .js - so this is the discovery for
// bundling and packing flux scripts (which also lets a worker be .ts, unlike
// running from source).
export function findFluxIsolates(entryDir: string): IsolateModule[] {
  let out: IsolateModule[] = []
  walkFiles(join(entryDir, "isolates"), (abs, rel) => {
    if (/\.[jt]s$/.test(rel) && !rel.endsWith(".d.ts")) {
      out.push({ id: rel.replace(/\.[jt]s$/, ""), path: abs })
    }
  })
  out.sort((a, b) => (a.id < b.id ? -1 : 1))
  return out
}

// A bundle cannot carry its isolate bundles inside itself, so they travel in
// the isolates/ dir next to it: `<dir>/isolates/<id>.js` (or `.fluxbc`,
// compiled) beside the bundle file - the shape the flux runtime and an
// installed version dir resolve. Writes are confined to bundle-owned output
// dirs (the ensureOutDir rule in the bundle command); loads read the dir
// from wherever the bundle sits.
export function bundleIsolatesDir(bundlePath: string): string {
  return join(dirname(bundlePath), "isolates")
}

/** A prebuilt bundle's isolate bundles, read back from its sibling dir; no dir means none. */
export function readPrebuiltIsolates(bundlePath: string): { id: string; code: string }[] {
  let out: { id: string; code: string }[] = []
  walkFiles(bundleIsolatesDir(resolvePath(bundlePath)), (abs, rel) => {
    if (rel.endsWith(".js")) {
      out.push({ id: rel.replace(/\.js$/, ""), code: readFileSync(abs, "utf8") })
    }
  })
  out.sort((a, b) => (a.id < b.id ? -1 : 1))
  return out
}

// Bundle for the bare Flux runtime: no Solid plugin, the runtime modules
// stay external, binary and text imports inline as in an app bundle. The
// sol: and runtime: modules stay external beside flux: for an app's
// background entry (solidrt.background), which runs on the app runtime and
// imports sol:events; on the bare flux binary such an import fails at load.
// Production unless --dev, like bundle(): shader comments are stripped then.
export async function bundleFlux(entry: string): Promise<string> {
  let result = await Bun.build({
    entrypoints: [entry],
    target: "browser",
    format: "esm",
    minify: values.minify,
    external: RUNTIME_MODULES,
    plugins: [inlinePlugin(new Set(), !values.dev)],
  })
  if (!result.success) {
    for (let msg of result.logs) console.error(msg)
    console.error("Build failed")
    process.exit(1)
  }
  return codeFromOutputs(result.outputs)
}

// Bundle for the SolidRT runtime via the standard Solid-aware bundler, or
// exit the command on a failed build.
export async function bundleSolid(mode: Mode): Promise<BundleResult> {
  let result = await bundle(mode)
  if (!result) {
    console.error("Build failed")
    process.exit(1)
  }
  return result
}

// Compile JS source to QuickJS bytecode via the fluxc binary. `moduleName` is
// what stack frames cite at runtime: "main" for the entry, the isolate id for
// an isolate bundle.
export async function compileToBytecode(jsCode: string, moduleName = "main"): Promise<Buffer> {
  let compiler = requireBinary("fluxc")
  let proc = Bun.spawn([compiler, moduleName], {
    stdin: new Blob([jsCode]),
    stdout: "pipe",
    stderr: "inherit",
  })
  let [bytecode, code] = await Promise.all([new Response(proc.stdout).arrayBuffer(), proc.exited])
  if (code !== 0) process.exit(code)
  return Buffer.from(bytecode)
}

// The compiler's engine fingerprint (`fluxc --engine`, flux::engine_fingerprint):
// what a runtime must list as its own (engine.txt) to load the bytecode
// compiled here.
export async function engineFingerprint(): Promise<string> {
  let { code, output } = await runQuiet([requireBinary("fluxc"), "--engine"], process.cwd())
  if (code !== 0) fail(`fluxc --engine failed: ${output.trim()}`)
  return output.trim()
}