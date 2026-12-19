// An iOS app bundle, made from a platform package the way
// lattice/Makefile.ios makes the Player from a checkout's build, without an
// Xcode project: the executable, its Info.plist, ANGLE's two frameworks
// under Frameworks/, the files the caller lays beside the executable, the
// icon compiled into an asset catalog, and an ad-hoc signature. Two bundles
// are made here: the Player (`sol run --ios`, from Info.plist here, a
// template Makefile.ios shares) and a packed app (`sol pack --ios`, whose
// pack folder sits beside the runner, where the stock entry finds it:
// lattice::payload::load_adjacent_folder). For the simulator only: a device
// build needs a signature of the developer's own team.

import { chmodSync, cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { basename, join } from "node:path"
import { IOS_FRAMEWORKS, type IosExecutable } from "../lib/artifacts"
import { fail } from "../lib/fail"
import { runQuiet } from "../lib/util"
import { fillTemplate, parseBuildVersion, type PlayerBundle, type PlistValue } from "./plist"

// The bundle's platform: the simulator's SDK name, as Makefile.ios writes
// it for IOS_SDK=simulator, the platform the executable's build version
// names for it, and actool's name for it.
export const IOS_SIM_PLATFORM = "iPhoneSimulator"
const SIM_BUILD_PLATFORM = "IOSSIMULATOR"
const SIM_ACTOOL_PLATFORM = "iphonesimulator"

// The one size an app icon set takes since Xcode 14; actool derives the
// others. The source is scaled to it, so any square PNG serves.
const APP_ICON_SIZE = 1024

const TEMPLATE = join(import.meta.dir, "Info.plist")

/** What goes into a bundle beside its executable and frameworks. */
export type AppContents = {
  /** The Info.plist, given the oldest iOS the executable runs on and the keys the icon's asset catalog adds. */
  info(minos: string, iconKeys: { [key: string]: PlistValue }): string
  /** Lay further files into the bundle at `app` (a packed app's pack folder). */
  files?(app: string): void
  /** The app icon, a square PNG; none leaves the system's blank one. */
  icon?: Buffer
}

/** Make the bundle `app` (a path ending in .app, which must not exist) from `executable` for the simulator, signed ad hoc. */
export async function makeSimulatorApp(app: string, executable: IosExecutable, contents: AppContents) {
  let build = await simulatorBuild(executable.binary)
  let name = basename(executable.binary)
  mkdirSync(join(app, "Frameworks"), { recursive: true })
  cpSync(executable.binary, join(app, name))
  // A package's file modes are not a promise the registry keeps.
  chmodSync(join(app, name), 0o755)
  contents.files?.(app)
  let iconKeys = contents.icon ? await compileIcon(contents.icon, app, build.minos) : {}
  let plist = join(app, "Info.plist")
  writeFileSync(plist, contents.info(build.minos, iconKeys))
  await tool(["plutil", "-lint", plist])
  // Every framework is signed before the bundle that holds it.
  for (let framework of IOS_FRAMEWORKS) {
    let target = join(app, "Frameworks", framework)
    cpSync(join(executable.frameworks, framework), target, { recursive: true, verbatimSymlinks: true })
    await tool(["codesign", "--force", "--sign", "-", target])
  }
  await tool(["codesign", "--force", "--sign", "-", app])
}

/** The Player's contents: its Info.plist from the template. */
export function playerContents(bundle: PlayerBundle): AppContents {
  return {
    info: (minos) =>
      fillTemplate(readFileSync(TEMPLATE, "utf8"), {
        BUNDLE_ID: bundle.bundleId,
        EXECUTABLE: "solidrt-go",
        NAME: bundle.name,
        VERSION: bundle.version,
        PLATFORM: IOS_SIM_PLATFORM,
        MIN_VERSION: minos,
      }),
  }
}

// What the executable was built for, read from the executable itself: the
// oldest iOS it runs on is the bundle's MinimumOSVersion (IOS_MIN_VERSION in
// packages/cli/runtime/platform.mk when it was built), and an executable
// for a device or a Mac is refused here rather than by the simulator.
async function simulatorBuild(binary: string): Promise<{ minos: string }> {
  let build = parseBuildVersion((await tool(["xcrun", "vtool", "-show-build", binary])).stdout)
  if (!build) fail(`${binary} reports no build version (xcrun vtool -show-build)`)
  if (build.platform !== SIM_BUILD_PLATFORM) fail(`${binary} is built for ${build.platform}, not the iOS simulator`)
  return build
}

// The icon as an asset catalog compiled into the bundle (Assets.car and the
// icon files actool writes), returning the Info.plist keys actool names for
// it. The catalog is the one-size AppIcon set, made in a folder of its own
// beside the bundle and removed after.
async function compileIcon(png: Buffer, app: string, minos: string): Promise<{ [key: string]: PlistValue }> {
  let work = `${app}.icon`
  let catalog = join(work, "Assets.xcassets")
  let set = join(catalog, "AppIcon.appiconset")
  let size = String(APP_ICON_SIZE)
  let info = { author: "sol", version: 1 }
  mkdirSync(set, { recursive: true })
  try {
    writeFileSync(join(work, "source.png"), png)
    await tool(["sips", "-z", size, size, join(work, "source.png"), "--out", join(set, "icon.png")])
    writeFileSync(join(catalog, "Contents.json"), JSON.stringify({ info }))
    let image = { filename: "icon.png", idiom: "universal", platform: "ios", size: `${size}x${size}` }
    writeFileSync(join(set, "Contents.json"), JSON.stringify({ images: [image], info }))
    let partial = join(work, "partial.plist")
    let platform = ["--platform", SIM_ACTOOL_PLATFORM, "--minimum-deployment-target", minos]
    let devices = ["--target-device", "iphone", "--target-device", "ipad"]
    await tool(["xcrun", "actool", catalog, "--compile", app, ...platform, ...devices, "--app-icon", "AppIcon", "--output-partial-info-plist", partial])
    return JSON.parse((await tool(["plutil", "-convert", "json", "-o", "-", partial])).stdout)
  } finally {
    rmSync(work, { recursive: true, force: true })
  }
}

async function tool(cmd: string[]) {
  let result = await runQuiet(cmd, process.cwd())
  if (result.code !== 0) fail(`${cmd.join(" ")} failed:\n${result.output.trim()}`)
  return result
}
