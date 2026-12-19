import { createRequire } from "node:module"
import { existsSync, readFileSync } from "node:fs"
import { resolve, dirname, join } from "node:path"
import process from "node:process"
import { failNoRuntimeFor, projectRuntime } from "./runtime"

let require = createRequire(import.meta.url)

let TRIPLE_MAP: Record<string, string> = {
  "linux-x64": "linux-x64-gnu",
  "linux-arm64": "linux-arm64-gnu",
  "darwin-arm64": "darwin-arm64",
  "win32-x64": "win32-x64-msvc",
}

let PKG_MAP: Record<string, string> = {
  "linux-x64": "@solidrt/linux-x64-gnu",
  "linux-arm64": "@solidrt/linux-arm64-gnu",
  "darwin-arm64": "@solidrt/darwin-arm64",
  "win32-x64": "@solidrt/win32-x64-msvc",
}

// The app runtime binaries, the ones a project's own runtime provides; the
// tooling binaries (flux, fluxc, fluxrt) are always sol's own.
const RUNTIME_BINARIES = new Set(["solidrt", "solidrt-go"])

/**
 * The binary `name`, or null. `needed` is a `runtime:*` module the app
 * imports, when the caller has the bundle: only the project's own runtime
 * has it, so a project binary that is missing, or a project with no
 * runtime, fails here with the reason (lib/runtime.ts).
 */
export function resolveBinary(name: string, needed: string | null = null) {
  let key = `${process.platform}-${process.arch}`
  let ext = process.platform === "win32" ? ".exe" : ""
  let triple = TRIPLE_MAP[key]

  // 1. The project's own runtime (lib/runtime.ts)
  if (RUNTIME_BINARIES.has(name) && triple) {
    let runtime = projectRuntime()
    if (!runtime && needed) failNoRuntimeFor(needed)
    let own = runtime?.binary(name, triple, ext, needed)
    if (own) return own
  }

  // 2. SOLIDRT_HOME: contributors pointing at their local solidrt checkout
  let solRoot = process.env.SOLIDRT_HOME
  if (solRoot && triple) {
    let bin = resolve(solRoot, "dist", triple, name + ext)
    if (existsSync(bin)) return bin
  }

  // 3. The checkout this CLI runs from: sol run from packages/cli of a
  //    built checkout, with nothing set. Its dist/<triple> is four levels
  //    up from this module (packages/cli/src/lib); a published install has
  //    no dist there and falls through.
  if (triple) {
    let bin = resolve(import.meta.dir, "../../../..", "dist", triple, name + ext)
    if (existsSync(bin)) return bin
  }

  // 4. Platform npm package (installed via optionalDependencies)
  let pkg = PKG_MAP[key]
  if (pkg) {
    try {
      let pkgDir = dirname(require.resolve(`${pkg}/package.json`))
      let bin = resolve(pkgDir, name + ext)
      if (existsSync(bin)) return bin
    } catch {}
  }

  return null
}

// The GL libraries the runner needs next to it (or, single-file, embedded as
// kind-3 trailer sections it extracts at boot): ANGLE's libraries on Windows
// and macOS, nothing on platforms with a system GL. Order matters and the
// runner preloads in section order: libGLESv2 must load before libEGL so
// libEGL's import of it resolves against the already-loaded module instead
// of a directory search.
const GL_LIB_NAMES: Partial<Record<NodeJS.Platform, string[]>> = {
  win32: ["libGLESv2.dll", "libEGL.dll"],
  darwin: ["libGLESv2.dylib", "libEGL.dylib"],
}

// The GL libraries shipped next to the runner binary, resolved to their paths.
// Missing files are fatal: a pack without them cannot create a window.
export function runnerGlLibs(runnerPath: string): Array<{ name: string; path: string }> {
  let names = GL_LIB_NAMES[process.platform] ?? []
  let dir = dirname(runnerPath)
  return names.map((name) => {
    let path = join(dir, name)
    if (!existsSync(path)) {
      console.error(`Could not find ${name} next to the runner (${dir}); the packed app needs it to create a GL context.`)
      process.exit(1)
    }
    return { name, path }
  })
}

// The Android APKs are host-independent (they bundle native .so for the
// device, not the host), so they live under dist/android*/<abi>/ rather than
// the host triple map. Each ABI ships a published npm package carrying its
// Player (solidrt-go.apk) and its runner (solidrt.apk), both built for that
// ABI alone; other ABIs (e.g. x86) only resolve via the SOLIDRT_HOME contributor
// path.
export let DEFAULT_ANDROID_ABI = "arm64-v8a"
export let ANDROID_PKG_MAP: Record<string, string> = {
  "arm64-v8a": "@solidrt/android-arm64-v8a",
  "armeabi-v7a": "@solidrt/android-armeabi-v7a",
  x86_64: "@solidrt/android-x86_64",
}

// The installed folder of an ABI's package (packageDir).
function androidPackageDir(abi: string): string | null {
  let pkg = ANDROID_PKG_MAP[abi]
  return pkg ? packageDir(pkg) : null
}

// The installed folder of a platform package: the first node_modules/<pkg>
// walking up from the project (the cwd), then from the CLI itself. A plain
// filesystem walk, not require.resolve: Bun caches a failed resolution for
// the life of the process, so a package added mid-run (android-targets.ts,
// ios/simulator.ts) would stay unresolvable.
function packageDir(pkg: string): string | null {
  for (let start of [process.cwd(), import.meta.dir]) {
    for (let dir = start; ; dir = dirname(dir)) {
      let candidate = join(dir, "node_modules", pkg)
      if (existsSync(join(candidate, "package.json"))) return candidate
      if (dirname(dir) === dir) break
    }
  }
  return null
}

// The production runner APK `sol pack --apk` patches: the project's own
// (lib/runtime.ts), else the stock one staged per ABI by `make
// android-runtime` in a checkout, or shipped inside the
// @solidrt/android-<abi> platform package next to solidrt-go.apk. Runners
// are per-ABI by decision - a shipped app carries one ABI, never a fat APK
// (okf/backlog/standalone-android-apk.md).
export function resolveRunnerApk(abi: string = DEFAULT_ANDROID_ABI, needed: string | null = null): string | null {
  let stock = stockRunnerApk(abi)
  let runtime = projectRuntime()
  if (!runtime && needed) failNoRuntimeFor(needed)
  return runtime?.runnerApk(abi, stock, needed) ?? stock
}

// Whether `abi` has anything to resolve to: a stock runner or Player (a
// platform package, or a checkout's staged build) or the project runtime's
// libs for it. The probe behind the target list, so it neither derives an
// APK nor prints a notice; resolving, with its errors, is the caller's step.
export function hasAndroidTarget(abi: string): boolean {
  if (stockRunnerApk(abi) !== null || stockApk(abi) !== null) return true
  return projectRuntime()?.hasLibs(abi) ?? false
}

function stockRunnerApk(abi: string): string | null {
  let solRoot = process.env.SOLIDRT_HOME
  if (solRoot) {
    let apk = resolve(solRoot, "dist/android-runtime", abi, "solidrt.apk")
    if (existsSync(apk)) return apk
  }
  let pkgDir = androidPackageDir(abi)
  if (pkgDir) {
    let apk = resolve(pkgDir, "solidrt.apk")
    if (existsSync(apk)) return apk
  }
  return null
}

// The Player APK `sol android` installs: the project's own (lib/runtime.ts),
// else the stock one.
export function resolveApk(abi: string = DEFAULT_ANDROID_ABI, needed: string | null = null) {
  let stock = stockApk(abi)
  let runtime = projectRuntime()
  if (!runtime && needed) failNoRuntimeFor(needed)
  return runtime?.apk(abi, stock, needed) ?? stock
}

function stockApk(abi: string): string | null {
  // 1. SOLIDRT_HOME: contributor checkout, where `make android-dist` stages the APK
  //    under dist/android/<abi>/.
  let solRoot = process.env.SOLIDRT_HOME
  if (solRoot) {
    let apk = resolve(solRoot, "dist/android", abi, "solidrt-go.apk")
    if (existsSync(apk)) return apk
  }

  // 2. Platform npm package
  let pkgDir = androidPackageDir(abi)
  if (pkgDir) {
    let apk = resolve(pkgDir, "solidrt-go.apk")
    if (existsSync(apk)) return apk
  }

  return null
}

// The iOS simulator's executables: the Player (`sol run --ios`) and the
// runtime (the runner `sol pack --ios` lays the app beside), each with the
// folder that holds ANGLE's two frameworks for the simulator, from which
// ios/bundle.ts makes the app bundle. The project's own runtime comes first
// (lib/runtime.ts: `<runtime>/ios/simulator/`, staged by its `make
// ios-client` and `ios-runtime`); it builds no ANGLE, so its frameworks are
// the stock target's. A checkout stages the stock ones with `make -C
// lattice ios-client ios-runtime angle-ios` (IOS_SDK=simulator, the
// default) under SOLIDRT_HOME/dist/ios/; a project gets them from its
// @solidrt/ios-arm64-sim dev dependency, whose version is the Player's
// (ios/plist.ts playerBundle). Only the simulator: a device build needs a
// signature of the developer's own team.
export let IOS_SIM_PKG = "@solidrt/ios-arm64-sim"
export let IOS_FRAMEWORKS = ["libEGL.framework", "libGLESv2.framework"]

/** The two iOS executables: the Player and the runtime. */
export type IosBinary = "solidrt-go" | "solidrt"

/**
 * An executable, its frameworks' folder, the stock target's version (the
 * package's, or null for a checkout's build), and whether the executable is
 * the project runtime's own.
 */
export type IosExecutable = { binary: string; frameworks: string; version: string | null; own: boolean }

/**
 * The simulator's executable `name`, or null without a stock target to take
 * the frameworks from. `needed` as in resolveBinary: with it, a project
 * executable that is missing, or a project with no runtime, fails here.
 * `useRuntime` false takes the stock one even in a project with a runtime
 * (a file served on its own, as the dev server runs it: server/mode.ts).
 */
export function resolveIosSim(name: IosBinary, needed: string | null = null, useRuntime = true): IosExecutable | null {
  let stock = stockIosSim(name)
  let runtime = useRuntime ? projectRuntime() : null
  if (!runtime && needed) failNoRuntimeFor(needed)
  let target = stock ?? iosFrameworks()
  let own = runtime?.iosBinary(name, "simulator", stock !== null, needed) ?? null
  if (own) return target ? { binary: own, frameworks: target.frameworks, version: target.version, own: true } : null
  return stock
}

// The stock executable `name` with its frameworks: a checkout's staged
// build, else the package's.
function stockIosSim(name: IosBinary): IosExecutable | null {
  let solRoot = process.env.SOLIDRT_HOME
  if (solRoot) {
    let binary = resolve(solRoot, "dist/ios/simulator", name)
    let frameworks = resolve(solRoot, "dist/ios/angle/simulator")
    if (existsSync(binary) && hasFrameworks(frameworks)) return { binary, frameworks, version: null, own: false }
  }
  let pkg = iosPackage()
  if (!pkg) return null
  let binary = join(pkg.frameworks, name)
  return existsSync(binary) ? { binary, frameworks: pkg.frameworks, version: pkg.version, own: false } : null
}

// The stock frameworks alone, for a project executable: a checkout's
// staged ones, else the package's.
function iosFrameworks(): { frameworks: string; version: string | null } | null {
  let solRoot = process.env.SOLIDRT_HOME
  let staged = solRoot ? resolve(solRoot, "dist/ios/angle/simulator") : null
  if (staged && hasFrameworks(staged)) return { frameworks: staged, version: null }
  return iosPackage()
}

// The installed simulator package, when it carries the frameworks: its
// folder and version.
function iosPackage(): { frameworks: string; version: string | null } | null {
  let pkgDir = packageDir(IOS_SIM_PKG)
  if (!pkgDir || !hasFrameworks(pkgDir)) return null
  let version = JSON.parse(readFileSync(join(pkgDir, "package.json"), "utf8")).version
  return { frameworks: pkgDir, version: typeof version === "string" ? version : null }
}

function hasFrameworks(dir: string): boolean {
  return IOS_FRAMEWORKS.every((framework) => existsSync(join(dir, framework)))
}
