// The iOS Player's app bundle, made from a platform package the way
// lattice/Makefile.ios makes it from a checkout's build, without an Xcode
// project: the executable, the Info.plist (Info.plist here, a template the
// two share), ANGLE's two frameworks under Frameworks/ and an ad-hoc
// signature. For the simulator only: a device build needs a signature of
// the developer's own team.

import { chmodSync, cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { basename, join } from "node:path"
import { IOS_FRAMEWORKS, type IosPlayer } from "../lib/artifacts"
import { fail } from "../lib/fail"
import { runQuiet } from "../lib/util"
import { fillTemplate, parseBuildVersion, type PlayerBundle } from "./plist"

// The bundle's platform: the simulator's SDK name, as Makefile.ios writes
// it for IOS_SDK=simulator, and the platform the executable's build version
// names for it.
const IOS_SIM_PLATFORM = "iPhoneSimulator"
const SIM_BUILD_PLATFORM = "IOSSIMULATOR"

const TEMPLATE = join(import.meta.dir, "Info.plist")

/** Make `<dir>/Player.app` from `player` for the simulator, signed ad hoc, and return its path. */
export async function makeSimulatorApp(player: IosPlayer, bundle: PlayerBundle, dir: string): Promise<string> {
  let app = join(dir, "Player.app")
  let executable = basename(player.binary)
  mkdirSync(join(app, "Frameworks"), { recursive: true })
  let build = await simulatorBuild(player.binary, dir)
  cpSync(player.binary, join(app, executable))
  // A package's file modes are not a promise the registry keeps.
  chmodSync(join(app, executable), 0o755)
  let plist = join(app, "Info.plist")
  writeFileSync(
    plist,
    fillTemplate(readFileSync(TEMPLATE, "utf8"), {
      BUNDLE_ID: bundle.bundleId,
      EXECUTABLE: executable,
      NAME: bundle.name,
      VERSION: bundle.version,
      PLATFORM: IOS_SIM_PLATFORM,
      MIN_VERSION: build.minos,
    }),
  )
  await tool(["plutil", "-lint", plist], dir)
  // Every framework is signed before the bundle that holds it.
  for (let name of IOS_FRAMEWORKS) {
    let framework = join(app, "Frameworks", name)
    cpSync(join(player.frameworks, name), framework, { recursive: true, verbatimSymlinks: true })
    await tool(["codesign", "--force", "--sign", "-", framework], dir)
  }
  await tool(["codesign", "--force", "--sign", "-", app], dir)
  return app
}

// What the executable was built for, read from the executable itself: the
// oldest iOS it runs on is the bundle's MinimumOSVersion (IOS_MIN_VERSION in
// packages/cli/runtime/platform.mk when it was built), and an executable
// for a device or a Mac is refused here rather than by the simulator.
async function simulatorBuild(binary: string, cwd: string): Promise<{ minos: string }> {
  let build = parseBuildVersion((await tool(["xcrun", "vtool", "-show-build", binary], cwd)).stdout)
  if (!build) fail(`${binary} reports no build version (xcrun vtool -show-build)`)
  if (build.platform !== SIM_BUILD_PLATFORM) fail(`${binary} is built for ${build.platform}, not the iOS simulator`)
  return build
}

async function tool(cmd: string[], cwd: string) {
  let result = await runQuiet(cmd, cwd)
  if (result.code !== 0) fail(`${cmd.join(" ")} failed:\n${result.output.trim()}`)
  return result
}
