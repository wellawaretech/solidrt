// The project's own runtime (okf/plans/runtime-extension-modules.md): a
// cargo project over lattice with the project's modules, built into a
// directory in the SOLIDRT_HOME/dist layout and named by `"solidrt": {
// "runtime" }` in package.json. The app runtime resolves there first:
// solidrt, solidrt-go and the Android APKs (lib/artifacts.ts); the tooling
// binaries (flux, fluxc, fluxrt) stay sol's own. A target the project did
// not build falls back to the stock binary with a notice: an app that
// checks Flux.capabilities runs either way. One that imports a module of
// the runtime (a `runtime:*` import, `BundleOutput.projectModules`) cannot,
// so a caller that knows the bundle names the module as `needed`, and the
// missing binary is then an error naming the path, before the app fails at
// its first import as if the module were at fault.
//
// Android: the project builds its cdylib into android/<abi>/libmain.so (and
// android-runtime/<abi>/ for the runner), with any further .so its modules
// need beside it; the APK is derived from the stock one with those libs
// swapped in (pack/android/apk.ts swapLibs), written beside them and
// rebuilt when a lib or the base is newer. The project's Player is its own
// app on the device, `<appId>.player` labelled "<displayName> Player"
// (playerIdentity), installed beside the stock Player and beside other
// projects' rather than over them, and told apart from the project's packed
// app by the suffix; so deriving it needs an appId that is a valid Android
// id, and a project without one is refused then, not on the desktop.

import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { swapLibs } from "../pack/android/apk"
import { elfLoadAlignment, MIN_LOAD_ALIGN } from "../pack/android/elf"
import { missingRuntimeBinary, noRuntimeDeclared, staleRuntime, stockRuntimeNotice, unversionedRuntime } from "../server/runtime-messages"
import { fail } from "./fail"
import { projectEntry } from "./mode"
import { ANDROID_APP_ID, ANDROID_APP_ID_HINT, CLI_VERSION, loadAppIdentity, loadProject, runtimeEngine, runtimeFontAliases, type AppIdentity } from "./project"

/** The application id and launcher label of the Player of the app `identity`, a custom runtime's. */
export function playerIdentity(identity: AppIdentity): { appId: string; label: string } {
  return { appId: `${identity.appId}.player`, label: `${identity.displayName} Player` }
}

/**
 * Each resolver takes `needed`: a `runtime:*` module the app imports, or
 * null. With it, a target the project did not build is an error naming the
 * path (the stock binary has no such module); without it, a notice and null.
 */
export type ProjectRuntime = {
  /** The runtime directory, absolute. */
  dir: string
  /** `<dir>/<triple>/<name><ext>` when the project built it, else null. */
  binary(name: string, triple: string, ext: string, needed?: string | null): string | null
  /** The project's Player APK for `abi`, derived from `base` (the stock one), or null when the project built no libs for it. */
  apk(abi: string, base: string | null, needed?: string | null): string | null
  /** The project's runner APK for `abi`, likewise. */
  runnerApk(abi: string, base: string | null, needed?: string | null): string | null
  /** `<dir>/ios/<sdk>/<name>` when the project built it (`make ios-client` or `ios-runtime` with IOS_SDK=sdk), else null; `stock` says whether a stock one stands in. */
  iosBinary(name: string, sdk: string, stock: boolean, needed?: string | null): string | null
  /** Whether the project built the iOS executable `name` for `sdk`: a probe that prints nothing. */
  hasIosBinary(name: string, sdk: string): boolean
  /** Whether the project built Player or runner libs for `abi`: a probe that derives nothing and prints nothing. */
  hasLibs(abi: string): boolean
  /** The font aliases the runtime binds, from the listing its host build wrote; null when it has not been built here. */
  fonts(): string[] | null
  /** The engine fingerprint its host build listed (engine.txt), which sol's bytecode compiler must match; null when it has not been built here. */
  engine(): string | null
}

const PLAYER_APK = "solidrt-go.apk"
// A published release's version; a checkout's git describe is not one.
const RELEASE_VERSION = /^\d+\.\d+\.\d+$/
const RUNNER_APK = "solidrt.apk"

let resolved: ProjectRuntime | null | undefined

/**
 * A module of the project's own runtime the app at `entry` imports, or
 * null: the device's or the simulator's Player must then be the project's,
 * so a target the project did not build is an error (the resolvers above)
 * rather than the stock Player and a failed first import. Known from the
 * app's bundle, built in memory here, and only asked when the project
 * declares a runtime: the stock Player has nothing to check, and the
 * bundler is loaded on demand so that a run stays light.
 */
export async function neededModule(entry: string = projectEntry(process.cwd())): Promise<string | null> {
  if (!projectRuntime()) return null
  if (!existsSync(entry)) return null
  let { bundleWith } = await import("../bundle/bundler")
  let result = await bundleWith({ entry, dev: true, minify: false, project: process.cwd() })
  if (!result) fail("See the compile error above")
  return result.projectModules[0] ?? null
}

/** The cwd project's runtime, once per process; null without one. */
export function projectRuntime(): ProjectRuntime | null {
  if (resolved === undefined) resolved = load()
  return resolved
}

function load(): ProjectRuntime | null {
  let project = loadProject(existsSync("package.json") ? process.cwd() : null)
  let declared = project?.config.runtime
  if (!project || !declared) return null
  let dir = resolve(project.dir, declared)
  // The Player's identity, wanted only when one is derived: the appId names
  // an Android app and plays no part on the desktop.
  let player = () => {
    let appId = project.config.appId
    if (appId === undefined || !ANDROID_APP_ID.test(appId)) {
      fail(
        `The project's Android player is named after the app, so "solidrt": "appId" in package.json must be an Android application id (${appId === undefined ? "none is set" : `"${appId}" is not one`}): use ${ANDROID_APP_ID_HINT}`,
      )
    }
    return playerIdentity(loadAppIdentity(projectEntry(project.dir), project.dir))
  }
  let noticed = new Set<string>()
  // A target the project did not build: the error when a module of the
  // runtime is needed, else null, with a notice (once per path) when a
  // stock one stands in. Without a stock one for the target either (an
  // Android ABI with no platform package installed) there is nothing to
  // say: the target is simply not there.
  // `goal` is the runtime.mk goal that builds the target, none for the host's.
  let missing = (what: string, path: string, needed: string | null | undefined, stock: boolean, goal?: string): null => {
    if (needed) fail(missingRuntimeBinary(what, path, needed, declared, goal))
    if (stock && !noticed.has(path)) {
      noticed.add(path)
      console.log(stockRuntimeNotice(what, path, declared, goal))
    }
    return null
  }
  // A staged folder must be at the release of the @solidrt packages: the
  // stock APK its libs are swapped into and the bundles it embeds come with
  // them, and a library from another release fails only on the device (an
  // UnsatisfiedLinkError at the first native method it lacks). runtime.mk
  // stamps each folder it stages; a checkout stamps a git describe, which
  // is not a release and is not compared, as runtime.mk does not compare it.
  let checked = new Set<string>()
  // `goal` restamps the folder, as `missing` takes it.
  let checkVersion = (folder: string, goal?: string) => {
    if (checked.has(folder) || !RELEASE_VERSION.test(CLI_VERSION)) return
    checked.add(folder)
    let path = join(folder, "version.txt")
    if (!existsSync(path)) {
      console.log(unversionedRuntime(folder, declared, goal))
      return
    }
    let staged = readFileSync(path, "utf8").trim()
    if (RELEASE_VERSION.test(staged) && staged !== CLI_VERSION) fail(staleRuntime(folder, staged, CLI_VERSION, declared, goal))
  }
  return {
    dir,
    binary(name, triple, ext, needed) {
      let path = join(dir, triple, name + ext)
      if (!existsSync(path)) return missing(`${name} for ${triple}`, path, needed, true)
      checkVersion(join(dir, triple))
      return path
    },
    apk(abi, base, needed) {
      let libDir = join(dir, "android", abi)
      if (libNames(libDir).length === 0) return missing(`Player libs for ${abi}`, libDir, needed, base !== null, androidGoal("android-client", abi))
      checkVersion(libDir, androidGoal("android-client", abi))
      return derive("Player", libDir, PLAYER_APK, abi, base, player())
    },
    runnerApk(abi, base, needed) {
      let libDir = join(dir, "android-runtime", abi)
      if (libNames(libDir).length > 0) checkVersion(libDir, androidGoal("android-runtime", abi))
      return derive("runner", libDir, RUNNER_APK, abi, base, null) ?? missing(`runner libs for ${abi}`, libDir, needed, base !== null, androidGoal("android-runtime", abi))
    },
    iosBinary(name, sdk, stock, needed) {
      let folder = join(dir, "ios", sdk)
      let path = join(folder, name)
      if (!existsSync(path)) return missing(`${name} for the iOS ${sdk}`, path, needed, stock, iosGoal(name === "solidrt-go" ? "ios-client" : "ios-runtime", sdk))
      // One version.txt for the folder's two executables (runtime.mk), so
      // the goal that restamps it builds both.
      checkVersion(folder, iosGoal("ios", sdk))
      return path
    },
    hasIosBinary(name, sdk) {
      return existsSync(join(dir, "ios", sdk, name))
    },
    hasLibs(abi) {
      return libNames(join(dir, "android", abi)).length > 0 || libNames(join(dir, "android-runtime", abi)).length > 0
    },
    fonts() {
      return runtimeFontAliases(dir)
    },
    engine() {
      return runtimeEngine(dir)
    },
  }
}

// The ABI runtime.mk builds when ANDROID_ABI is unset
// (packages/cli/runtime/platform.mk).
const MAKE_DEFAULT_ABI = "arm64-v8a"

// The runtime.mk goal that builds `abi`'s libs.
function androidGoal(goal: string, abi: string): string {
  return abi === MAKE_DEFAULT_ABI ? goal : `${goal} ANDROID_ABI=${abi}`
}

// The runtime.mk goal that builds for the iOS `sdk`: IOS_SDK picks it, the
// simulator when unset (packages/cli/runtime/platform.mk).
function iosGoal(goal: string, sdk: string): string {
  return sdk === "simulator" ? goal : `${goal} IOS_SDK=${sdk}`
}

// The .so files in `libDir`, sorted; none when the directory is not there.
function libNames(libDir: string): string[] {
  return existsSync(libDir) ? readdirSync(libDir).filter((name) => name.endsWith(".so")).sort() : []
}

/**
 * The error for an app that imports `needed`, a module only a project
 * runtime has, in a project that declares no runtime: no binary anywhere
 * carries it.
 */
export function failNoRuntimeFor(needed: string): never {
  fail(noRuntimeDeclared(needed))
}

// The derived APK at <libDir>/<out>: the base with every .so in libDir
// swapped in and, for the Player, the application id and label set to
// `identity`, rebuilt when any of them or the base is newer than it.
function derive(
  what: string,
  libDir: string,
  out: string,
  abi: string,
  base: string | null,
  identity: { appId: string; label: string } | null,
): string | null {
  let names = libNames(libDir)
  if (names.length === 0) return null
  if (!base) fail(`No stock ${what} APK for ${abi} to derive the project's from; add the @solidrt/android-${abi} dev dependency`)
  let outPath = join(libDir, out)
  let newest = Math.max(statSync(base).mtimeMs, ...names.map((name) => statSync(join(libDir, name)).mtimeMs))
  if (existsSync(outPath) && statSync(outPath).mtimeMs >= newest) return outPath
  let libs = names.map((name) => ({ name, bytes: readFileSync(join(libDir, name)) }))
  for (let lib of libs) {
    let align = elfLoadAlignment(lib.bytes)
    if (align !== null && align < MIN_LOAD_ALIGN) {
      fail(`${join(libDir, lib.name)} has a LOAD segment aligned to ${align} bytes; Android needs ${MIN_LOAD_ALIGN} (link with -z max-page-size=${MIN_LOAD_ALIGN})`)
    }
  }
  writeFileSync(outPath, swapLibs(readFileSync(base), abi, libs, identity))
  console.log(`[cli] Derived ${outPath}${identity ? ` (${identity.appId}, "${identity.label}")` : ""} from ${base} with ${names.join(", ")}`)
  return outPath
}
