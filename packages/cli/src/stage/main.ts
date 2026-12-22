// The asset stage as a flux script, what `sol assets` and the bun flows
// (pack, render, test: lib/assets.ts) run in the project root:
//
//   flux stage.js [--dev] [--json] [--pin <pid>]
//
// It converts every source that is not fresh, failed and unsettled ones
// too, through the stage's one loop (settle: plan, convert, plan again),
// and prints one line per file that is not plain: on stdout, or with
// --json on stderr, and then the built tree on stdout as one AssetsOutput
// object (types/assets.d.ts). A failed conversion, a wrong rule or a wrong
// declaration prints its message on stderr and exits 1, and so does an
// unsettled source (a file it depends on kept changing while it converted,
// or after each conversion of the loop; the message names it): a build
// must not ship without it. After a run that converted and left
// everything plain, consumed or fresh, the cache is pruned. --dev plans
// for the dev profile (a production-only tool ships its sources as they
// are); the default is production. --pin keeps the converted files of the
// built tree from every prune while the process <pid> lives (the bun
// command that copies them next); that process removes the pin. SIGINT or
// SIGTERM stops the stage (its tools are killed) and ends the script with
// 128 and the signal's number, as a shell reports it.

import { realpath } from "flux:fs"
import { argv, exit, once } from "flux:process"
import type { AssetsOutput, PlannedAsset } from "../types/assets"
import { cacheLayout, writePin } from "./cache"
import { builtAssets, createStage, type ConvertOutcome } from "./stage"
import { signalExitCode, STOP_SIGNALS, type StopSignal } from "../lib/signals"
import { MS_PER_SECOND } from "../lib/time"

let json = false
let dev = false
let pinFor: number | null = null
for (let i = 0; i < argv.length; i++) {
  let arg = argv[i]!
  if (arg === "--dev") dev = true
  else if (arg === "--json") json = true
  else if (arg === "--pin" && /^[1-9][0-9]*$/.test(argv[i + 1] ?? "")) pinFor = Number(argv[++i])
  else {
    console.error(`Unknown argument: ${arg} (expected --dev, --json or --pin <pid>)`)
    exit(1)
  }
}

// The listing: on stderr when stdout carries the JSON.
let say = (line: string) => (json ? console.error(line) : console.log(line))

function describe(asset: PlannedAsset, outcome: ConvertOutcome): string | null {
  if (asset.state === "plain") return null
  if (asset.state === "consumed") return `${asset.path}  used by ${asset.consumedBy}, not shipped`
  // Converted, and fresh still: a source converted and then capped by the
  // loop, or failed in a later batch, says what it is now.
  let took = asset.state === "fresh" ? outcome.durations[asset.path] : undefined
  // A duration as the listing gives it: seconds with one decimal.
  let state = took === undefined ? asset.state : `converted in ${(took / MS_PER_SECOND).toFixed(1)} s`
  return `${asset.path}  ${asset.tool} -> ${asset.writes}  ${state}`
}

let project = await realpath(".")
let stage = createStage({ project, profile: dev ? "dev" : "production", log: say })
let signalOffs = (Object.keys(STOP_SIGNALS) as StopSignal[]).map((signal) =>
  once(signal, async () => {
    await stage.stop()
    exit(signalExitCode(signal))
  }),
)
let isBuilt = (asset: PlannedAsset) => asset.state === "plain" || asset.state === "consumed" || asset.state === "fresh"
let outcome: ConvertOutcome
let plan: PlannedAsset[]
try {
  let settled = await stage.settle((asset) => !isBuilt(asset))
  plan = settled.plan
  outcome = settled.outcome
} catch (e) {
  console.error(e instanceof Error ? e.message : String(e))
  exit(1)
}

for (let asset of plan) {
  let line = describe(asset, outcome)
  if (line !== null) say(line)
}
let failed = plan.filter((asset) => !isBuilt(asset))
for (let asset of failed) console.error(`${asset.path}: ${asset.error ?? `still ${asset.state}`}`)
if (failed.length > 0) {
  console.error(`Converting failed for ${failed.length} of the assets: ${failed.map((asset) => asset.path).join(", ")}`)
  exit(1)
}
if (outcome.converted.length > 0) {
  try {
    await stage.prune()
  } catch (e) {
    // The built tree is whole either way; the next run prunes again.
    console.error(`Pruning the asset cache failed: ${e instanceof Error ? e.message : String(e)}`)
  }
}
let built = builtAssets(plan)
if (pinFor !== null) await writePin(cacheLayout(project), pinFor, built.map((asset) => asset.file))
if (json) {
  let output: AssetsOutput = { assets: built }
  console.log(JSON.stringify(output))
}
// A signal listener holds the process; the work is done.
for (let off of signalOffs) off()
