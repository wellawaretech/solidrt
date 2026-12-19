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
// checkout's staged build (SOLIDRT_HOME, lib/artifacts.ts) counts too.

import { existsSync, mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { IOS_SIM_PKG, resolveIosSimPlayer, type IosPlayer } from "../lib/artifacts"
import { addPackages } from "../lib/android-targets"
import { values } from "../lib/args"
import { fail } from "../lib/fail"
import { resolveMode } from "../lib/mode"
import { confirm } from "../lib/prompt"
import { confirmed, liveRecords, sameKey } from "../lib/registry"
import { runQuiet } from "../lib/util"
import { makeSimulatorApp } from "./bundle"
import { playerBundle } from "./plist"

/** What the server needs to launch and stop the Player: the simulator's UDID and the Player's bundle id. */
export type IosLaunch = { device: string; bundleId: string }

type Simulator = { udid: string; name: string; runtime: string }

/** Pick the simulator, and install the Player there. */
export async function prepareSimulator(): Promise<IosLaunch> {
  if (process.platform !== "darwin") fail("--ios needs a Mac with Xcode: the iOS simulator runs only there")
  await refuseRunningServer()
  let simulator = pickSimulator(await bootedSimulators())
  let player = await requirePlayer()
  let bundle = playerBundle(player.version)
  let dir = mkdtempSync(join(tmpdir(), "sol-ios-"))
  try {
    let app = await makeSimulatorApp(player, bundle, dir)
    console.log(`[cli] Installing ${bundle.bundleId} on ${simulator.name} (${simulator.runtime})`)
    let install = await runQuiet(["xcrun", "simctl", "install", simulator.udid, app], dir)
    if (install.code !== 0) fail(`Could not install the Player on ${simulator.name}:\n${install.output.trim()}`)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
  return { device: simulator.udid, bundleId: bundle.bundleId }
}

// The server refuses a second run on its project (server/main.ts), but only
// once it starts, and an install replaces the Player a running server's
// session is on. So the refusal comes first here, in the server's words.
async function refuseRunningServer() {
  let key = resolveMode().key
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

// The Player the project targets. A project without the target is asked to
// add it (a script takes the default, yes); without a project there is
// nothing to add it to.
async function requirePlayer(): Promise<IosPlayer> {
  let player = resolveIosSimPlayer()
  if (player) return player
  if (!existsSync("package.json")) {
    fail(`No iOS simulator target installed; add one to a project with bun add -d ${IOS_SIM_PKG}`)
  }
  if (!(await confirm(`Add ${IOS_SIM_PKG}, the Player for the iOS simulator?`))) {
    fail(`No iOS simulator target installed; add it with bun add -d ${IOS_SIM_PKG}`)
  }
  await addPackages([IOS_SIM_PKG], process.cwd())
  player = resolveIosSimPlayer()
  if (!player) fail(`${IOS_SIM_PKG} is installed but holds no Player for the simulator`)
  return player
}
