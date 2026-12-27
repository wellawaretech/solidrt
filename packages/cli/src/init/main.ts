import { existsSync } from "node:fs"
import { cp, mkdir, readFile, readdir, writeFile } from "node:fs/promises"
import { basename, dirname, join, resolve } from "node:path"
import { styleText } from "node:util"
import { source, values } from "../lib/args"
import { CLI_VERSION } from "../lib/project"
import { abort, intro, multiselect, outro, spinner, step, text } from "../lib/prompt"
import { runQuiet } from "../lib/util"
import { EXTENSIONS, parseExtensions, type Extension } from "./extensions"
import { DEFAULT_NAME, SCAFFOLD_DIR, writeProject } from "./project"
import { RUNTIME_DIR, RUNTIME_TYPES, renderRuntime, withRuntime, withRuntimeIgnore, withRuntimeTypes } from "./runtime"

// The @solidrt/cli package this runs from (runtime/ beside src/), and the
// checkout it sits in when it is the checkout's own.
const PACKAGE_DIR = join(import.meta.dir, "..", "..")
const CHECKOUT_DIR = join(PACKAGE_DIR, "..", "..")

// The app's own runtime (--runtime): a cargo project over lattice with a
// starter module, from scaffold/runtime/. The test goes into the app's
// tests/ (stored outside a tests/ folder here, like app.test.tsx). The
// manifest is stored as Cargo.toml.template: cargo parses every Cargo.toml
// in this repository when it resolves the scaffold's git dependency on
// lattice, and one with placeholders fails that parse.
const RUNTIME_FILES: Array<{ from: string; to: string }> = [
  { from: "Makefile", to: `${RUNTIME_DIR}/Makefile` },
  { from: "Cargo.toml.template", to: `${RUNTIME_DIR}/Cargo.toml` },
  { from: "lib.rs", to: `${RUNTIME_DIR}/src/lib.rs` },
  { from: "hello.rs", to: `${RUNTIME_DIR}/src/hello.rs` },
  { from: "solidrt.rs", to: `${RUNTIME_DIR}/src/bin/solidrt.rs` },
  { from: "solidrt-go.rs", to: `${RUNTIME_DIR}/src/bin/solidrt-go.rs` },
  { from: "hello.d.ts", to: `${RUNTIME_TYPES}/hello.d.ts` },
  { from: "runtime.test.tsx", to: "tests/runtime.test.tsx" },
]

// Which extensions the app takes: the ones --with names, else an interactive
// picker on a TTY, else none (core only). Extensions are ordinary
// dependencies, so `bun add` adds one afterwards.
async function resolveExtensions(): Promise<Extension[]> {
  if (values.with !== undefined) {
    let parsed = parseExtensions(values.with)
    if ("error" in parsed) abort(parsed.error)
    return parsed.extensions
  }
  if (!process.stdin.isTTY) return []
  // Core is the runtime every app has, so it is not offered: the picker only
  // adds to it.
  let picked = await multiselect(
    "What would you like to add to your app?",
    EXTENSIONS.map((e) => ({ label: e.key, hint: e.description, value: e.pkg })),
  )
  return EXTENSIONS.filter((e) => picked.includes(e.pkg))
}

// Write the runtime into the project at `dir` (its package.json read for
// the app's name) and wire it in: the runtime key, the types in tsconfig,
// the target dir ignored. What cannot be edited is said, not skipped.
async function writeRuntime(dir: string): Promise<void> {
  let pkgPath = join(dir, "package.json")
  let pkg = JSON.parse(await readFile(pkgPath, "utf8"))
  let templates: Record<string, string> = {}
  for (let { from, to } of RUNTIME_FILES) {
    templates[to] = await readFile(join(SCAFFOLD_DIR, "runtime", from), "utf8")
  }
  for (let [to, body] of Object.entries(renderRuntime(templates, pkg.name ?? basename(resolve(dir)), CLI_VERSION))) {
    let dest = join(dir, to)
    await mkdir(dirname(dest), { recursive: true })
    await writeFile(dest, body)
  }
  // Cargo.lock is seeded from the release's, shipped beside runtime.mk in
  // the package (release.yml); the checkout seeds from its own. The first
  // build settles it to this manifest (lattice as a git dependency, the
  // graph the runtime's features keep) and committed it is what CI builds
  // against (runtime.mk, LOCKED): the same crates as the release, the
  // JavaScript engine among them, which sol's bytecode compiler must match.
  let lock = [join(PACKAGE_DIR, "runtime", "Cargo.lock"), ...(existsSync(join(CHECKOUT_DIR, "lattice", "Cargo.toml")) ? [join(CHECKOUT_DIR, "Cargo.lock")] : [])].find((path) => existsSync(path))
  if (lock) await cp(lock, join(dir, RUNTIME_DIR, "Cargo.lock"))
  else console.log(`No Cargo.lock to seed ${RUNTIME_DIR}/ from; the first build writes one`)
  await writeFile(pkgPath, withRuntime(await readFile(pkgPath, "utf8")))
  let tsconfigPath = join(dir, "tsconfig.json")
  let tsconfig = existsSync(tsconfigPath) ? withRuntimeTypes(await readFile(tsconfigPath, "utf8")) : null
  if (tsconfig) await writeFile(tsconfigPath, tsconfig)
  else console.log(`Add "${RUNTIME_TYPES}" to the "include" of tsconfig.json for the module types`)
  let ignorePath = join(dir, ".gitignore")
  await writeFile(ignorePath, withRuntimeIgnore(existsSync(ignorePath) ? await readFile(ignorePath, "utf8") : null))
  if (!pkg.devDependencies?.["@solidrt/test"] && !pkg.dependencies?.["@solidrt/test"]) {
    console.log("tests/runtime.test.tsx imports @solidrt/test: add it with `bun add -d @solidrt/test`")
  }
  step(`Wrote ${RUNTIME_DIR}/ (runtime:hello, built with make -C ${RUNTIME_DIR}; commit its Cargo.lock after the first build)`)
}

// `sol init --runtime` with no folder: add a runtime to the project here.
async function addRuntime(): Promise<void> {
  intro(`Add a runtime to this SolidRT app ${styleText("dim", CLI_VERSION)}`)
  if (!existsSync("package.json")) abort("No package.json here; run it in an app, or `sol init <dir> --runtime` for a new one")
  if (existsSync(RUNTIME_DIR)) abort(`${resolve(RUNTIME_DIR)} already exists`)
  await writeRuntime(".")
  outro(`Done. Next: make -C ${RUNTIME_DIR}, then bun run dev`)
  process.exit()
}

export async function main() {
  if (values.runtime && !source) {
    if (values.with !== undefined) abort("--with is for a new project: sol init <dir> --runtime --with <extensions>")
    return addRuntime()
  }

  intro(`Create a SolidRT app ${styleText("dim", CLI_VERSION)}`)

  // The target folder comes from the positional arg, or an interactive prompt
  // (defaulting to a suggested name) when omitted.
  let dir = source
  if (!dir) {
    dir = await text("Project name (target directory)", DEFAULT_NAME)
    if (!dir) abort("A project name is required")
  }

  // The folder must not exist yet, so init can never touch an existing project.
  let existing = await readdir(dir).catch(() => null)
  if (existing) abort(`${resolve(dir)} already exists; choose a new folder name`)

  let extensions = await resolveExtensions()
  let summary = ["@solidrt/core", ...extensions.map((e) => e.pkg)].join(", ")

  await writeProject(dir, extensions)
  step(`Scaffolded ${resolve(dir)} (${summary})`)

  if (values.runtime) await writeRuntime(dir)

  // Deps are declared in scaffold/package.json (Solid peers resolve via
  // @solidrt/core's peerDependencies), so a plain install is enough. Its
  // output only matters when it fails, so it is held until then.
  let progress = spinner()
  progress.start("Installing dependencies")
  let install = await runQuiet(["bun", "install"], dir)
  if (install.code !== 0) {
    progress.error("Dependency install failed")
    process.stderr.write(install.output)
    abort("Retry with `bun install` in the project")
  }
  progress.stop("Installed dependencies")

  let build = values.runtime ? `make -C ${RUNTIME_DIR} && ` : ""
  outro(`Done. Next: cd ${dir} && ${build}bun run dev`)
  process.exit()
}
