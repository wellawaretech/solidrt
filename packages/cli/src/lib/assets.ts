import { existsSync, mkdtempSync, rmSync, statSync } from "node:fs"
import { join } from "node:path"
import { tmpdir } from "node:os"
import { fileURLToPath } from "node:url"
import { buildFluxScript, fluxScriptEnv } from "./flux-script"
import { fail } from "./fail"
import { requireBinary } from "./util"
import { killTree } from "./kill-tree"
import { signalExitCode, STOP_SIGNALS, type StopSignal } from "./signals"
import { CACHE_DIR, pinFileName, PINS_DIR } from "../stage/names"
import type { AssetsOutput, BuiltAsset, Profile } from "../types/assets"

// The asset stage for the bun commands: the project's assets/ as the app
// receives them, converted where a tool is bound (src/stage/, a flux
// program, run here as a script: `sol assets` prints its listing, the build
// flows read its JSON). A published CLI ships the script prebuilt as
// dist/stage.js (the Makefile target, run at release time); a checkout
// builds it per run, as it does the dev server.

// How long the stage gets to stop its tools after a signal (stage/main.ts
// kills them and exits) before it is killed itself.
const STAGE_STOP_MS = 5000

// What a SIGINT or SIGTERM to this process ends first: the running stage,
// and then what its runs leave (each run's folder and pin). Without it the
// stage and its tools run on after this process, its pin names a pid that is
// gone, and its folder stays. Armed once, for the rest of the process: the
// pin lasts until this process has copied the files and ends.
let running = new Set<Bun.Subprocess>()
let leftovers = new Set<() => void>()
let signalsArmed = false
let ending = false
function armSignals() {
  if (signalsArmed) return
  signalsArmed = true
  for (let signal of Object.keys(STOP_SIGNALS) as StopSignal[]) {
    process.on(signal, async () => {
      if (ending) return
      ending = true
      await Promise.all(
        [...running].map(async (proc) => {
          proc.kill(signal)
          let timer: ReturnType<typeof setTimeout> | undefined
          let killed = new Promise<void>((resolve) => (timer = setTimeout(resolve, STAGE_STOP_MS)))
          // A stage that did not stop: it ends with its tools, by force.
          if ((await Promise.race([proc.exited.then(() => true), killed.then(() => false)])) === false) killTree(proc.pid)
          clearTimeout(timer)
        }),
      )
      for (let clean of leftovers) clean()
      process.exit(signalExitCode(signal))
    })
  }
}

// The stage script the flux binary runs: the prebuilt one, or one built
// now into `temp`, the run's private folder.
async function stageScript(temp: string): Promise<string> {
  let prebuilt = fileURLToPath(new URL("../../dist/stage.js", import.meta.url))
  if (existsSync(prebuilt)) return prebuilt
  let outfile = join(temp, "stage.js")
  await buildFluxScript(fileURLToPath(new URL("../stage/main.ts", import.meta.url)), outfile, "the asset stage")
  return outfile
}

// The pin the stage writes for this process (src/stage/cache.ts): the
// converted files of the built tree stay out of every prune until this
// process has copied them and ends.
function pinOf(projectDir: string): string {
  return join(projectDir, CACHE_DIR, PINS_DIR, pinFileName(process.pid))
}

/**
 * Run the stage in `projectDir`: it converts what is stale and prints one
 * line per file that is not plain on this process's stderr, or only when
 * it fails with `quiet` (a command whose output is its own report); with
 * `print` the built tree goes to stdout as JSON. The built tree, whose
 * converted files stay out of every prune while this process lives; null
 * when the stage failed (it printed why).
 */
export async function runStage(projectDir: string, profile: Profile, opts: { print: boolean; quiet?: boolean }): Promise<BuiltAsset[] | null> {
  let flux = requireBinary("flux")
  armSignals()
  // A folder of this run's own (an unpredictable name, made by this
  // process alone), removed with everything in it at the end.
  let temp = mkdtempSync(join(tmpdir(), "sol-assets-"))
  let removeTemp = () => rmSync(temp, { recursive: true, force: true })
  leftovers.add(removeTemp)
  let proc: Bun.Subprocess<"ignore", "pipe", "pipe" | "inherit"> | null = null
  try {
    let script = await stageScript(temp)
    let pin = pinOf(projectDir)
    let removePin = () => rmSync(pin, { force: true })
    process.once("exit", removePin)
    leftovers.add(removePin)
    let args = [flux, script, "--json", "--pin", String(process.pid), ...(profile === "dev" ? ["--dev"] : [])]
    proc = Bun.spawn(args, {
      cwd: projectDir,
      stdin: "ignore",
      stdout: "pipe",
      stderr: opts.quiet ? "pipe" : "inherit",
      env: fluxScriptEnv(flux),
    })
    running.add(proc)
    let [json, held] = await Promise.all([
      new Response(proc.stdout as ReadableStream).text(),
      opts.quiet ? new Response(proc.stderr as ReadableStream).text() : Promise.resolve(""),
    ])
    if ((await proc.exited) !== 0) {
      // Stopped by a signal to this process: its handler ends the process,
      // not the caller with a failure of its own.
      if (ending) await new Promise<never>(() => {})
      if (held) process.stderr.write(held)
      return null
    }
    if (opts.print) await Bun.write(Bun.stdout, json)
    return (JSON.parse(json) as AssetsOutput).assets
  } finally {
    if (proc !== null) running.delete(proc)
    removeTemp()
    leftovers.delete(removeTemp)
  }
}

/** The project's assets as built: converted where a tool is bound. Empty
 * without a project or without an assets/ folder (nothing runs); a failed
 * conversion fails the command. The stage's listing shows unless `quiet`;
 * a failure shows always. */
export async function buildAssets(projectDir: string | null, profile: Profile, quiet = false): Promise<BuiltAsset[]> {
  if (projectDir === null) return []
  let assets = join(projectDir, "assets")
  if (!existsSync(assets) || !statSync(assets).isDirectory()) return []
  let built = await runStage(projectDir, profile, { print: false, quiet })
  if (built === null) fail("Converting the assets failed (see above)")
  return built
}
