// `sol run --ios`: the Player in a booted iOS simulator in place of the
// local desktop client. This side, before the server starts, picks the
// simulator, makes the Player's app bundle from the project's
// @solidrt/ios-arm64-sim target (bundle.ts) and installs it there; the
// server launches it once the first bundle is built, at its own port, and
// stops it on shutdown (server/main.ts), since only the server knows the
// port. A simulator shares this Mac's network, so the loopback reaches the
// server and --lan is not needed.
//
// The target is a dev dependency, as the Android ones are
// (lib/android-targets.ts): a project without it is asked to add it. A
// checkout's staged build (SOLIDRT_HOME, lib/artifacts.ts) counts too. A
// project with its own runtime gets its own Player when it built one for the
// simulator, as `<appId>.player` beside the stock one (ownPlayer), and must
// have built one when the app imports a module of that runtime.

import { existsSync, mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { IOS_FRAMEWORKS, IOS_SIM_PKG, resolveIosSim, type IosBinary, type IosExecutable } from "../lib/artifacts"
import { addPackages } from "../lib/android-targets"
import { values } from "../lib/args"
import { fail } from "../lib/fail"
import { resolveMode, type Mode } from "../lib/mode"
import { loadAppIdentity } from "../lib/project"
import { neededModule, playerIdentity, projectRuntime } from "../lib/runtime"
import { confirm } from "../lib/prompt"
import { confirmed, liveRecords, sameKey } from "../lib/registry"
import { runQuiet } from "../lib/util"
import { makeSimulatorApp, playerContents } from "./bundle"
import { bundleIdError, playerBundle } from "./plist"

/** What the server needs to launch and stop the Player: the simulator's UDID, the Player's bundle id, and whether it is the project runtime's own. */
export type IosLaunch = { device: string; bundleId: string; own: boolean }

type Simulator = { udid: string; name: string; runtime: string }

/** Pick the simulator, and install the Player there. */
export async function prepareSimulator(): Promise<IosLaunch> {
  if (process.platform !== "darwin") fail("--ios needs a Mac with Xcode: the iOS simulator runs only there")
  let mode = resolveMode()
  await refuseRunningServer(mode.key)
  let simulator = pickSimulator(await bootedSimulators())
  // A file served on its own runs the stock Player, as the dev server runs
  // its desktop client (server/mode.ts): the runtime is the project's.
  let useRuntime = mode.mode === "project"
  // The app's bundle is built here only to tell whether it imports a module
  // of the project's runtime, which matters only when the project built no
  // simulator Player: otherwise a compile error is the server's to show,
  // and the server bundles anyway.
  let runtime = useRuntime ? projectRuntime() : null
  let needed = runtime && !runtime.hasIosBinary("solidrt-go", "simulator") ? await neededModule(mode.entry) : null
  let player = await requireSimulatorTarget("solidrt-go", needed, useRuntime)
  let bundle = playerBundle(player.version, player.own ? ownPlayer(mode) : undefined)
  let dir = mkdtempSync(join(tmpdir(), "sol-ios-"))
  try {
    let app = join(dir, "Player.app")
    await makeSimulatorApp(app, player, playerContents(bundle))
    console.log(`[cli] Installing ${bundle.bundleId} on ${simulator.name} (${simulator.runtime})`)
    let install = await runQuiet(["xcrun", "simctl", "install", simulator.udid, app], dir)
    if (install.code !== 0) fail(`Could not install the Player on ${simulator.name}:\n${install.output.trim()}`)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
  return { device: simulator.udid, bundleId: bundle.bundleId, own: player.own }
}

// The project runtime's Player is the project's own app on the simulator,
// named after it as on Android (lib/runtime.ts), so the project must set an
// appId, and one that makes a bundle id.
function ownPlayer(mode: Mode): { appId: string; label: string } {
  let identity = loadAppIdentity(mode.entry, mode.projectDir)
  if (identity.defaulted) {
    fail(`The project's iOS Player is named after the app, so "solidrt": "appId" in package.json must be set (none is set): use a reverse-DNS id, e.g. "com.example.app"`)
  }
  let error = bundleIdError(identity.appId)
  if (error) fail(`The project's iOS Player is named after the app, so ${error}`)
  return playerIdentity(identity)
}

// The server refuses a second run on its project (server/main.ts), but only
// once it starts, and an install replaces the Player a running server's
// session is on. So the refusal comes first here, in the server's words.
async function refuseRunningServer(key: string) {
  let running = liveRecords().find((r) => sameKey(r.key, key))
  if (running && (await confirmed(running))) {
    fail(
      `A dev server already serves ${key} on port ${running.port} (pid ${running.pid}). Stop it first, or attach a client with sol client.`,
    )
  }
}

// The booted simulators, as `simctl list` reports them per runtime (the
// runtime's identifier ends in its name: ...SimRuntime.iOS-27-0).
async function bootedSimulators(): Promise<Simulator[]> {
  let list = await runQuiet(["xcrun", "simctl", "list", "devices", "booted", "--json"], process.cwd())
  if (list.code !== 0) fail(`Could not list the iOS simulators (is Xcode installed?):\n${list.output.trim()}`)
  let parsed = JSON.parse(list.stdout) as {
    devices: Record<string, Array<{ udid: string; name: string; state: string }>>
  }
  return Object.entries(parsed.devices).flatMap(([runtime, devices]) =>
    devices
      .filter((d) => d.state === "Booted")
      .map((d) => ({
        udid: d.udid,
        name: d.name,
        runtime: runtime.slice(runtime.lastIndexOf(".") + 1),
      })),
  )
}

// The one booted simulator, or the one --device names by UDID prefix or
// name. Booting one is left to the developer: which device and which iOS
// is theirs to pick, and the Simulator app shows its window.
function pickSimulator(booted: Simulator[]): Simulator {
  let line = (s: Simulator) => `${s.name} (${s.runtime}) ${s.udid}`
  if (booted.length === 0) {
    fail('No iOS simulator is booted. Boot one in the Simulator app (open -a Simulator), or with xcrun simctl boot "<name>".')
  }
  let wanted = values.device
  if (wanted !== undefined) {
    let matches = booted.filter((s) => s.udid.startsWith(wanted) || s.name === wanted)
    if (matches.length === 1) return matches[0]!
    let why = matches.length === 0 ? "matches no booted simulator" : "is ambiguous"
    fail(`--device "${wanted}" ${why}. Booted:\n${booted.map(line).join("\n")}`)
  }
  if (booted.length > 1)
    fail(`Several iOS simulators are booted; pick one with --device <UDID or name>:\n${booted.map(line).join("\n")}`)
  return booted[0]!
}

// What each executable is, in messages.
const EXECUTABLE_ROLES: Record<IosBinary, string> = { "solidrt-go": "Player", solidrt: "runtime" }

/**
 * The executable `name` of the project's simulator target (the Player for
 * `sol run --ios`, the runtime for `sol pack --ios`): the project runtime's
 * own when it built one, with the target's frameworks. A project without the
 * target is asked to add it (a script takes the default, yes); without a
 * project there is nothing to add it to. `needed` is a module of the
 * project's runtime the app imports (lib/runtime.ts neededModule);
 * `useRuntime` false takes the stock executable (lib/artifacts.ts).
 */
export async function requireSimulatorTarget(name: IosBinary, needed: string | null = null, useRuntime = true): Promise<IosExecutable> {
  let found = resolveIosSim(name, needed, useRuntime)
  if (found) return found
  if (!existsSync("package.json")) {
    fail(`No iOS simulator target installed; add one to a project with bun add -d ${IOS_SIM_PKG}`)
  }
  if (!(await confirm(`Add ${IOS_SIM_PKG}, the iOS simulator target?`))) {
    fail(`No iOS simulator target installed; add it with bun add -d ${IOS_SIM_PKG}`)
  }
  await addPackages([IOS_SIM_PKG], process.cwd())
  found = resolveIosSim(name, needed, useRuntime)
  if (found) return found
  // The project's own executable takes only the frameworks from the target.
  if (useRuntime && projectRuntime()?.hasIosBinary(name, "simulator")) {
    fail(`${IOS_SIM_PKG} is installed but holds no frameworks for the simulator (${IOS_FRAMEWORKS.join(", ")}), which the project's ${name} needs`)
  }
  fail(`${IOS_SIM_PKG} is installed but holds no ${EXECUTABLE_ROLES[name]} for the simulator (${name})`)
}
