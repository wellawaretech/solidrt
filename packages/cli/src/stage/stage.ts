// The asset stage: every file under a project's assets/ bound to the tool
// that converts it (rules.ts), converted through the process contract of
// @solidrt/core/convert, and kept in the project's one cache (cache.ts),
// which the dev server and every build flow share. A flux module: the dev
// server runs it in process, the bun flows through `sol assets` (main.ts,
// src/assets/).
// The app names the source (`assets/car.glb`) and receives the converted
// file under that path; what a conversion consumed (a glTF's .bin and
// images) does not ship.
//
// plan() hashes the tree, reads the records and says what each file ships
// as (types/assets.d.ts, PlannedAsset), and settle() is the one loop every
// caller converts through: it plans, converts what the caller takes, plans
// again, until nothing it takes is left, each source `maxConversions` times
// at most and `maxBatches` batches at most (solidrt.assets, rules.ts); it
// makes its own first plan, so it never converts on what an earlier plan
// saw. A conversion runs `<host> <prepared tool> --convert <request file>`
// with the project root as its cwd, under a bound (a rule's timeoutMs,
// else CONVERT_TIMEOUT_MS); flux tools run one at a time (the texture
// encoder is parallel inside), bun tools BUN_CONVERSIONS_IN_FLIGHT at a
// time. A result lists `maxFilesPerConversion` files per list at most
// (solidrt.assets), and so does the record made of it. The stage holds a handle
// for every process it starts, each the head of its group, and stop() ends
// them with what they started (process.ts).
//
// What a conversion depends on, and when it is stale: its source, its
// tool's bundle, package.json when the tool declares a settings group,
// and every input it reported. Before each run the stage reads each one's
// time, then its content; the record's key is made of the source's and the
// bundle's hashes, so a record names the bytes that were converted,
// whatever the plan saw (a source saved again while it waited in its
// lane). After the run a known file moved when its time differs and its
// content too (a tool that writes back the bytes it read moves nothing);
// an input new to the run, when its time is not more than
// MTIME_CLOCK_SLACK_MS before the run's start. One that moved converts
// again once the files hold still for CONVERT_QUIET_MS, CONVERT_ATTEMPTS
// runs at most, whether the run succeeded or failed. A failed run reported
// no inputs, so every file under assets/ counts as one it may have read.
//
// A conversion that wrote no record ended "failed", or "unsettled" (its
// files still moved in its last run). Either keeps the times and contents
// of the files it depends on as read after its last run, and stays so
// until one of them moves after that (a file new under assets/, after a
// failed run), or its key changes, or another process records it fresh.
// A tool that writes a file it reads stays unsettled: its own write is
// before that read. settle() makes a source "unsettled" too when it would
// take it again after converting it `maxConversions` times (tools that write
// each other's sources), or after `maxBatches` batches (a tool that writes a
// new source on every run). prune() is the caller's to call, once what it
// serves no longer names the earlier results; pin() keeps what it serves
// from every process's prune.

import { dir, file } from "flux:fs"
import { join, matchesGlob } from "flux:path"
import { env, execPath, pid } from "flux:process"
import { command } from "flux:subprocess"
import { CONVERT_FLAG, CONVERT_VERSION, convertResult, show, type ConvertRequest, type ConvertResult, sha256Hex } from "@solidrt/core/convert"
import type { AssetState, BuiltAsset, PlannedAsset, Profile } from "../types/assets"
import { NO_SOL_COMMAND, solCommandOf } from "../lib/sol-command"
import { CHILD_EXIT_WAIT_MS, TREE_STOP_MS } from "../lib/shutdown-bounds"
import { declarationOf, isScriptPath } from "../tool/pick"
import {
  cacheLayout,
  BYTES_PER_LISTED_FILE,
  hashFile,
  objectPath,
  prune,
  PRUNE_GRACE_MS,
  readRecord,
  removePin,
  resultMaxBytes,
  storeObject,
  writePin,
  writeRecord,
  type AssetRecord,
  type RecordedInput,
} from "./cache"
import { toolFileName } from "./names"
import { lineSplitter, supervise, type Supervised } from "./process"
import {
  assetConfig,
  bindAssets,
  CONVERT_TIMEOUT_MS,
  MAX_FILES_PER_CONVERSION,
  MAX_SETTLE_BATCHES,
  MAX_SETTLE_CONVERSIONS,
  unmatchedRulePatterns,
  type AssetBinding,
} from "./rules"
import { loadTools, preparedTools, type StageTool } from "./tools"
import type { PreparedTool } from "../types/assets"

/** The stage's own version in every key: a change to what a key covers or
 * to the record's meaning bumps it, and every source converts again. */
export const STAGE_VERSION = 1

/** How many bun tools convert at once; flux tools run one at a time. */
export const BUN_CONVERSIONS_IN_FLIGHT = 4
const FLUX_CONVERSIONS_IN_FLIGHT = 1

// How much of a tool's stderr the stage keeps, in UTF-16 code units: a
// failure's message, or a success's warnings, not a flood.
const MAX_ERROR_LENGTH = 64 * 1024

/** How many times one conversion runs when a file it depends on changed
 * while it ran; past that the source is "unsettled". */
export const CONVERT_ATTEMPTS = 3

/** How long the files a conversion depends on hold still before it runs
 * again after one of them moved: a burst of saves (an editor's save in two
 * writes, a formatter's save after the developer's, a save repeated in
 * quick succession) ends first, and the next run reads its last bytes. The
 * dev server's watch debounces its changes by this time too (DEBOUNCE_MS,
 * server/watcher.ts), as webpack's aggregateTimeout does. */
export const CONVERT_QUIET_MS = 100

// How long one wait for the files to hold still lasts at most: a file that
// never holds still (a process that keeps writing it) is run against
// anyway, and the run limit ends it.
const CONVERT_QUIET_LIMIT_MS = 2000

// The content of a file that is there and cannot be read (a directory, a
// file this user may not read), as the stage compares contents: no sha256
// and no "did not exist" matches it.
const UNREADABLE = "unreadable"

// How far before a conversion's start the modification time of an input
// the stage did not know before the run still counts as a change during it:
// a file system's timestamp clock is coarse (a scheduler tick, 1 to 16 ms)
// and may lag the wall clock. A known input is compared with its time read
// before the run instead, so a file written just before (a checkout, a
// generator) converts once more at most, not CONVERT_ATTEMPTS times.
export const MTIME_CLOCK_SLACK_MS = 100

const STOPPED = "The stage was stopped"

// The errors of the sources a settle() makes unsettled as it ends (cap),
// from the bound, the source's tool, its path and the paths made unsettled
// with it.
function staleAfterCap(maxConversions: number) {
  return (tool: string, path: string, all: string[]): string => {
    let others = all.filter((other) => other !== path)
    return `${tool}: stale again after each of ${maxConversions} conversions (solidrt.assets.maxConversions)${others.length > 0 ? `, as were ${others.join(", ")}` : ""}: a file it depends on changed after each`
  }
}
// The others are not listed here: they can be every file copied in.
function loopEnded(maxBatches: number) {
  return (tool: string): string =>
    `${tool}: not converted, since the conversion loop ended after ${maxBatches} batches (solidrt.assets.maxBatches): its conversions kept making sources stale or new`
}

// The folder under the project the stage converts.
const ASSETS_DIR = "assets"

export type StageOptions = {
  /** The project root (absolute). */
  project: string
  profile: Profile
  /** Where progress goes: a tool's stdout, one line at a time, with the
   * source's path in front. */
  log: (line: string) => void
  /** Ship assets/ as it is: no tool, no conversion (`--raw-assets`). */
  raw?: boolean
}

export type ConvertOutcome = {
  converted: string[]
  failed: string[]
  /** How long each converted source took, in milliseconds. */
  durations: Record<string, number>
}

/** What settle() ended with. */
export type Settled = {
  /** The plan after the last batch (its own first plan when nothing was
   * taken). */
  plan: PlannedAsset[]
  /** Every batch's outcome: a source converted in a later batch is no
   * longer in `failed`. */
  outcome: ConvertOutcome
  /** The sources still taken after `maxConversions` conversions each, or
   * after `maxBatches` batches: "unsettled" in `plan` now. */
  capped: string[]
}

/** What a settle() tells its caller as it goes. */
export type SettleHooks = {
  /** Before each batch: what it converts, and the batch's number from 1. */
  before?: (taken: PlannedAsset[], batch: number) => void
  /** After each batch: its outcome and the plan after it. */
  after?: (outcome: ConvertOutcome, plan: PlannedAsset[]) => void
}

export type Stage = {
  /** Hash the tree, read the records, decide each file's state. Converts
   * nothing. Throws on a wrong rule or declaration. */
  plan(): Promise<PlannedAsset[]>
  /** Plan, convert what `take` takes, plan again, and again, until a plan
   * leaves nothing it takes. The first plan is its own: what the caller saw
   * earlier may be converted since. Each source converts `maxConversions`
   * times at most (solidrt.assets); one taken again after that is
   * "unsettled" (`capped`), and so is every source still taken after
   * `maxBatches` batches, except a failed or unsettled one, which keeps its
   * own error. A failed or unsettled source is taken only while this
   * settle() has not converted it: a second run would repeat the first.
   * Throws when a plan does. */
  settle(take: (asset: PlannedAsset) => boolean, hooks?: SettleHooks): Promise<Settled>
  /** Delete what the last plan's sources no longer need (cache.ts, prune).
   * Call it once nothing serves an earlier result: after a plan that is
   * all plain, consumed or fresh, and in dev after the push that lists it.
   * Whether it pruned: false while a conversion runs (here or in another
   * process), so the caller asks again later. */
  prune(): Promise<boolean>
  /** Keep the converted files among `files` (what this process serves or
   * is about to ship) from the prune of every process on this cache while
   * this one lives, in place of what it kept before (cache.ts, writePin). */
  pin(files: string[]): Promise<void>
  /** The files outside assets/ the last plan depends on (the recorded
   * inputs, the files a project's tools were built from, the scripts and
   * declarations the rules name): what a watcher adds to its own, after a
   * failed plan too. */
  watched(): string[]
  /** Kill the running conversions (their trees frozen by `treesBy`, a time
   * in ms, TREE_STOP_MS from now by default) and refuse new ones; waits for
   * their runs to end by `exitBy` (CHILD_EXIT_WAIT_MS after `treesBy`);
   * resolves once this process's pin is gone. */
  stop(treesBy?: number, exitBy?: number): Promise<void>
}

/** The built tree of a plan: every file that ships, under its path. A
 * "missing" source ships nothing until it is converted. */
export function builtAssets(plan: PlannedAsset[]): BuiltAsset[] {
  let built: BuiltAsset[] = []
  for (let asset of plan) {
    if (asset.state === "consumed" || asset.file === null || asset.sha256 === null || asset.size === null) continue
    built.push({ path: asset.path, file: asset.file, sha256: asset.sha256, size: asset.size })
  }
  return built
}

// What plan() knows of a bound source, for convert().
type Bound = { binding: AssetBinding; tool: StageTool; prepared: PreparedTool; key: string; source: string }

// A file as the stage read it: its modification time, then its content's
// sha256 (null: it did not exist; UNREADABLE: it could not be read).
type Seen = { time: number | null; sha256: string | null }

// The last conversion of a source that wrote no record: a failure, or a
// run whose dependencies would not hold still ("unsettled"). `key` is the
// key of what is on disk after it (for a failure, what it ran on). `seen`
// holds the files it may have read, by path from the project root, as read
// after it (the inputs its last result reported, or after a failed run
// every file under assets/ and the inputs reported before, `everyAsset`);
// null when it ended before its tool ran.
type Unrecorded = { key: string; state: "failed" | "unsettled"; error: string; seen: Map<string, Seen> | null; everyAsset: boolean }

// Sorted keys, all the way down: one JSON text per value.
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`
  if (typeof value === "object" && value !== null) {
    let keys = Object.keys(value).sort()
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonical((value as Record<string, unknown>)[k])}`).join(",")}}`
  }
  return JSON.stringify(value) ?? "null"
}

/** A conversion's key: what decides its output besides the inputs it
 * reports. */
async function conversionKey(parts: {
  tool: string
  bundle: string
  options: Record<string, unknown>
  profile: Profile | null
  settings: Record<string, unknown>
  source: string
}): Promise<string> {
  return sha256Hex(canonical({ stage: STAGE_VERSION, ...parts }))
}

// A semaphore: at most `size` of the callers run at once.
function lane(size: number) {
  let active = 0
  let waiting: (() => void)[] = []
  return async <T>(run: () => Promise<T>): Promise<T> => {
    while (active >= size) await new Promise<void>((resolve) => waiting.push(resolve))
    active++
    try {
      return await run()
    } finally {
      active--
      waiting.shift()?.()
    }
  }
}

// Every file under assets/, as paths from the project root, sorted; a
// dotfile (.DS_Store and friends) is tooling noise and ships nothing.
async function listAssets(project: string): Promise<string[]> {
  let out: string[] = []
  let walk = async (path: string, prefix: string) => {
    let entries
    try {
      entries = await dir(path).entries()
    } catch {
      return
    }
    for (let entry of entries) {
      if (entry.name.startsWith(".")) continue
      if (entry.type === "directory") await walk(entry.path, `${prefix}${entry.name}/`)
      else if (entry.type === "file") out.push(`${prefix}${entry.name}`)
    }
  }
  await walk(join(project, ASSETS_DIR), `${ASSETS_DIR}/`)
  return out.sort()
}

export function createStage(opts: StageOptions): Stage {
  let { project, profile, log } = opts
  let layout = cacheLayout(project)
  let children = new Set<Supervised>()
  let sol = () => {
    let found = solCommandOf(env, join)
    if (found === null) throw new Error(NO_SOL_COMMAND)
    return found
  }
  let tools = preparedTools(project, layout.tools, sol, children)
  let lanes = { flux: lane(FLUX_CONVERSIONS_IN_FLIGHT), bun: lane(BUN_CONVERSIONS_IN_FLIGHT) }
  // From the last plan: the bound sources, and every path a binding keeps.
  let bound = new Map<string, Bound>()
  let kept = new Set<string>()
  let recordedOutside: string[] = []
  let ruleScripts: string[] = []
  // The loop's bounds, as the last plan read them.
  let limits = { maxConversions: MAX_SETTLE_CONVERSIONS, maxBatches: MAX_SETTLE_BATCHES, maxFilesPerConversion: MAX_FILES_PER_CONVERSION }
  // The conversions in flight, by source (each resolves with how long it
  // ran, null when it wrote no record), and the last outcome of each that
  // wrote no record.
  let inFlight = new Map<string, Promise<number | null>>()
  let unrecorded = new Map<string, Unrecorded>()
  let workCount = 0
  let stopped = false

  async function plan(): Promise<PlannedAsset[]> {
    let paths = await listAssets(project)
    if (opts.raw) return Promise.all(paths.map(async (path) => plain(path, (await hashFile(join(project, path)))!)))
    let solidrt = await readSolidrt()
    let config = assetConfig(solidrt.assets)
    let rules = config.files
    limits = { maxConversions: config.maxConversions, maxBatches: config.maxBatches, maxFilesPerConversion: config.maxFilesPerConversion }
    // A project's own tool script is watched from here on, so a plan that
    // fails on it (no declaration, a declaration that is wrong, a script
    // that does not bundle) is planned again once it is fixed.
    ruleScripts = rules.flatMap((rule) => {
      if (rule.tool === false || !isScriptPath(rule.tool)) return []
      let script = join(project, rule.tool)
      return [script, declarationOf(script)]
    })
    let unmatched = unmatchedRulePatterns(paths, rules, matchesGlob)
    if (unmatched.length > 0) throw new Error(`"solidrt.assets.files": no file under assets/ matches ${unmatched.map((p) => show(p)).join(", ")}`)
    let toolSet = await loadTools(project, rules)
    let bindings = bindAssets(paths, rules, toolSet.defaults, matchesGlob)

    // Every binding to a tool keeps its record, the dev profile's too when
    // the tool runs in production flows only; such a source ships as it is
    // here.
    kept = new Set(bindings.filter((b) => b.tool !== null).map((b) => b.path))
    let running = bindings.filter((b) => b.tool !== null && !(profile === "dev" && toolSet.byName.get(b.tool)!.declaration.profile === "production"))
    let prepared = await tools.get([...new Set(running.map((b) => b.tool!))])

    // One hash per file per plan: a source of one conversion is often an
    // input of another. A file that ships (a source, a plain file) and
    // cannot be read fails the plan, naming it; an input that cannot be
    // read is one that changed.
    let hashes = new Map<string, Promise<string | null>>()
    let hashOf = (path: string) => {
      let known = hashes.get(path)
      if (!known) hashes.set(path, (known = hashFile(join(project, path))))
      return known
    }
    let sourceHash = async (path: string) => (await hashOf(path))!
    let inputHash = (path: string) => hashOf(path).catch(() => UNREADABLE)

    let nextBound = new Map<string, Bound>()
    let records = new Map<string, AssetRecord | null>()
    let outside = new Set<string>()
    await Promise.all(
      running.map(async (binding) => {
        let tool = toolSet.byName.get(binding.tool!)!
        let tooling = prepared.get(tool.name)!
        let source = await sourceHash(binding.path)
        let settings: Record<string, unknown> = {}
        for (let group of tool.declaration.settings ?? []) settings[group] = solidrt[group] ?? null
        let key = await conversionKey({
          tool: tool.name,
          bundle: tooling.sha256,
          options: binding.options,
          profile: tool.declaration.profile ? profile : null,
          settings,
          source,
        })
        nextBound.set(binding.path, { binding, tool, prepared: tooling, key, source })
        let record = await readRecord(layout, binding.path, limits.maxFilesPerConversion)
        records.set(binding.path, record)
        for (let input of record?.inputs ?? []) if (!input.path.startsWith(`${ASSETS_DIR}/`)) outside.add(join(project, input.path))
      }),
    )
    bound = nextBound
    recordedOutside = [...outside].sort()
    // The last outcome of a source no tool converts now, or that is gone,
    // goes with it: a file of that name later is a source of its own.
    for (let path of unrecorded.keys()) if (!nextBound.has(path)) unrecorded.delete(path)

    // What a conversion consumed, as its latest record says, unless a
    // project rule keeps it.
    let consumedBy = new Map<string, string>()
    let ruled = new Set(bindings.filter((b) => b.ruled).map((b) => b.path))
    for (let [path, record] of records) {
      for (let consumed of record?.consumed ?? []) if (!ruled.has(consumed) && !consumedBy.has(consumed)) consumedBy.set(consumed, path)
    }

    return Promise.all(
      bindings.map(async (binding): Promise<PlannedAsset> => {
        let by = consumedBy.get(binding.path)
        if (by !== undefined) return { ...empty(binding.path, "consumed"), consumedBy: by }
        let info = nextBound.get(binding.path)
        if (!info) return plain(binding.path, await sourceHash(binding.path))
        return stateOf(info, records.get(binding.path) ?? null, inputHash, paths)
      }),
    )
  }

  function empty(path: string, state: AssetState): PlannedAsset {
    return { path, state, tool: null, writes: null, consumedBy: null, file: null, sha256: null, size: null, error: null }
  }

  async function plain(path: string, hash: string): Promise<PlannedAsset> {
    let file = join(project, path)
    let size = (await fileSize(file)) ?? 0
    return { ...empty(path, "plain"), file, sha256: hash, size }
  }

  async function stateOf(
    info: Bound,
    record: AssetRecord | null,
    hashOf: (path: string) => Promise<string | null>,
    listing: string[],
  ): Promise<PlannedAsset> {
    let path = info.binding.path
    let asset: PlannedAsset = { ...empty(path, "missing"), tool: info.tool.name, writes: info.tool.declaration.writes }
    let earlier = record !== null && (await file(objectPath(layout, record.output)).exists()) ? record : null
    if (earlier) {
      asset.file = objectPath(layout, earlier.output)
      asset.sha256 = earlier.output
      asset.size = earlier.size
    }
    if (inFlight.has(path)) {
      asset.state = "converting"
      return asset
    }
    // A fresh record first, whoever wrote it (another process may have
    // converted what failed here); then the last outcome here, while
    // nothing it depends on moved since.
    if (earlier && earlier.key === info.key && earlier.tool === info.tool.name) {
      let inputs = await Promise.all(earlier.inputs.map(async (input) => (await hashOf(input.path)) === input.sha256))
      if (inputs.every(Boolean)) {
        unrecorded.delete(path)
        asset.state = "fresh"
        return asset
      }
    }
    let last = unrecorded.get(path)
    if (last && last.key === info.key && !(await movedSince(last, listing, hashOf))) {
      asset.state = last.state
      asset.error = last.error
    } else if (earlier) asset.state = "stale"
    return asset
  }

  // Whether a file the last run may have read moved since it was read
  // after that run (its time and then its content differ), or a file under
  // assets/ is new when every one counts. A run that ended before its tool
  // ran (seen null) has nothing to wait for: its key decides. `hashOf` is
  // the plan's, which hashes a file once however many sources read it.
  async function movedSince(last: Unrecorded, listing: string[], hashOf: (path: string) => Promise<string | null>): Promise<boolean> {
    let seen = last.seen
    if (seen === null) return false
    if (last.everyAsset && listing.some((path) => !seen.has(path))) return true
    for (let [path, was] of seen) {
      if ((await mtimeOf(join(project, path))) !== was.time && (await hashOf(path)) !== was.sha256) return true
    }
    return false
  }

  // The files as one batch of conversions reads them: each its time, then
  // its content, hashed once while its time and size stay as they were
  // (convert() makes one per batch; a failed run's dependencies are every
  // file under assets/, the same for each source that failed). Not kept
  // past the batch: a time is trusted within it only, as the rule above
  // trusts it between a run's two reads.
  function seenCache() {
    let known = new Map<string, { time: number | null; size: number | null; seen: Promise<Seen> }>()
    let of = async (at: string): Promise<Seen> => {
      let { time, size } = await timeAndSize(at)
      let hit = known.get(at)
      if (hit && hit.time === time && hit.size === size) return hit.seen
      let seen = hashFile(at).then(
        (sha256) => ({ time, sha256 }),
        () => ({ time, sha256: UNREADABLE }),
      )
      known.set(at, { time, size, seen })
      return seen
    }
    return {
      /** A file (an absolute path) as read now. */
      of,
      /** Whether a file moved from what was read: its time differs, and its
       * content too. */
      moved: async (at: string, was: Seen) => {
        let now = await of(at)
        return now.time !== was.time && now.sha256 !== was.sha256
      },
      /** The files at these paths from the project root, each as read now. */
      all: async (paths: string[]) => {
        let seen = await Promise.all(paths.map((path) => of(join(project, path))))
        return new Map(paths.map((path, i) => [path, seen[i]!]))
      },
    }
  }
  type SeenCache = ReturnType<typeof seenCache>

  // Until the files at `files` held still for CONVERT_QUIET_MS (their times
  // read twice that far apart are the same), CONVERT_QUIET_LIMIT_MS at most.
  async function holdStill(files: string[]): Promise<void> {
    let times = async () => (await Promise.all(files.map(mtimeOf))).join(",")
    let end = Date.now() + CONVERT_QUIET_LIMIT_MS
    let last = await times()
    while (!stopped && Date.now() < end) {
      await new Promise<void>((resolve) => setTimeout(resolve, CONVERT_QUIET_MS))
      let now = await times()
      if (now === last) return
      last = now
    }
  }

  // The project's `solidrt` key, {} without one.
  async function readSolidrt(): Promise<Record<string, unknown>> {
    let pkg = await readPackage()
    return typeof pkg.solidrt === "object" && pkg.solidrt !== null ? (pkg.solidrt as Record<string, unknown>) : {}
  }

  async function readPackage(): Promise<Record<string, unknown>> {
    let path = join(project, "package.json")
    if (!(await file(path).exists())) return {}
    let json = await file(path)
      .json()
      .catch(() => {
        throw new Error(`Unreadable package.json in ${project}`)
      })
    return typeof json === "object" && json !== null ? json : {}
  }

  async function convert(assets: PlannedAsset[]): Promise<ConvertOutcome> {
    let outcome: ConvertOutcome = { converted: [], failed: [], durations: {} }
    if (stopped) return outcome
    // A source converting already is waited for, not converted twice; one
    // the plan saw converting that has ended since is left to the next plan.
    let todo = assets.filter((asset) => {
      if (!bound.has(asset.path)) return false
      if (asset.state === "converting") return inFlight.has(asset.path)
      return asset.state !== "plain" && asset.state !== "consumed" && asset.state !== "fresh"
    })
    let files = seenCache()
    await Promise.all(
      todo.map(async (asset) => {
        let running = inFlight.get(asset.path)
        if (!running) {
          running = convertOne(bound.get(asset.path)!, files).finally(() => inFlight.delete(asset.path))
          inFlight.set(asset.path, running)
        }
        let took = await running
        if (took === null) outcome.failed.push(asset.path)
        else {
          outcome.converted.push(asset.path)
          outcome.durations[asset.path] = took
        }
      }),
    )
    outcome.converted.sort()
    outcome.failed.sort()
    return outcome
  }

  async function settle(take: (asset: PlannedAsset) => boolean, hooks: SettleHooks = {}): Promise<Settled> {
    let outcome: ConvertOutcome = { converted: [], failed: [], durations: {} }
    // How often this settle() converted each source.
    let runs = new Map<string, number>()
    let current = await plan()
    let unrecordedState = (asset: PlannedAsset) => asset.state === "failed" || asset.state === "unsettled"
    for (let batch = 1; ; batch++) {
      if (stopped) return { plan: current, outcome, capped: [] }
      // The bounds of the plan just made: a change to them in package.json
      // holds from the next batch on.
      let { maxConversions, maxBatches } = limits
      let wanted = current.filter(take)
      // A failed or unsettled source once, any other until its cap.
      let taken = wanted.filter((asset) => {
        let count = runs.get(asset.path) ?? 0
        if (count === 0) return true
        return !unrecordedState(asset) && count < maxConversions
      })
      let over = wanted.filter((asset) => (runs.get(asset.path) ?? 0) >= maxConversions && !unrecordedState(asset))
      if (taken.length === 0) return { ...(await cap(current, over, staleAfterCap(maxConversions))), outcome }
      if (batch > maxBatches) {
        // A failed or unsettled source keeps its own state and error: the
        // loop's end is not why it did not convert.
        let capped = await cap(current, over, staleAfterCap(maxConversions))
        let ended = await cap(
          capped.plan,
          taken.filter((asset) => !unrecordedState(asset)),
          loopEnded(maxBatches),
        )
        return { plan: ended.plan, outcome, capped: [...capped.capped, ...ended.capped].sort() }
      }
      hooks.before?.(taken, batch)
      for (let asset of taken) runs.set(asset.path, (runs.get(asset.path) ?? 0) + 1)
      let done = await convert(taken)
      for (let path of done.converted) {
        if (!outcome.converted.includes(path)) outcome.converted.push(path)
        outcome.durations[path] = done.durations[path]!
      }
      for (let path of done.failed) if (!outcome.failed.includes(path)) outcome.failed.push(path)
      outcome.failed = outcome.failed.filter((path) => !done.converted.includes(path))
      outcome.converted.sort()
      outcome.failed.sort()
      current = await plan()
      hooks.after?.(done, current)
    }
  }

  // The sources a settle() made "unsettled" as it ended: taken again after
  // `maxConversions` conversions each (converting one changed what another
  // depends on, conversion after conversion), or still taken after
  // `maxBatches` batches. Each stays so until a file it depends on
  // changes after now (its source, its tool, its settings: the key of the
  // last plan; the inputs its record names: `seen`). `plan` with their
  // states; `because` gives each one's error, from its tool's name, its path
  // and the paths made unsettled with it.
  async function cap(current: PlannedAsset[], over: PlannedAsset[], because: (tool: string, path: string, all: string[]) => string): Promise<{ plan: PlannedAsset[]; capped: string[] }> {
    let paths = over.map((asset) => asset.path)
    let errors = new Map<string, string>()
    let files = seenCache()
    for (let asset of over) {
      let info = bound.get(asset.path)
      if (!info || inFlight.has(asset.path)) continue
      let record = await readRecord(layout, asset.path, limits.maxFilesPerConversion)
      let error = because(info.tool.name, asset.path, paths)
      unrecorded.set(asset.path, {
        key: info.key,
        state: "unsettled",
        error,
        seen: await files.all((record?.inputs ?? []).map((input) => input.path)),
        everyAsset: false,
      })
      errors.set(asset.path, error)
    }
    let plan = current.map((asset) => {
      let error = errors.get(asset.path)
      return error === undefined ? asset : { ...asset, state: "unsettled" as const, error }
    })
    return { plan, capped: [...errors.keys()].sort() }
  }

  // One conversion, start to end: the request, the tool's runs under its
  // bound until the files it depends on held still through one (the
  // module's comment), the result read and checked, the output stored and
  // the record written. The work files go on every outcome. How long it ran
  // once its lane let it start; null when it wrote no record, which
  // `unrecorded` keeps. `files` is its batch's (seenCache).
  async function convertOne(info: Bound, files: SeenCache): Promise<number | null> {
    let path = info.binding.path
    let base = join(layout.work, `${pid}-${++workCount}`)
    let work = { request: `${base}.request.json`, result: `${base}.result.json`, output: `${base}.output` }
    let message = (e: unknown) => (e instanceof Error ? e.message : String(e))
    try {
      return await lanes[info.prepared.host](async () => {
        if (stopped) throw new Error(STOPPED)
        let began = Date.now()
        let cache = join(layout.cache, await toolFileName(info.tool.name))
        await dir(cache).create()
        await dir(layout.work).create()
        let request: ConvertRequest = {
          version: CONVERT_VERSION,
          project,
          source: path,
          output: work.output,
          result: work.result,
          options: info.binding.options,
          cache,
          profile,
        }
        await file(work.request).write(JSON.stringify(request))
        // What the run depends on besides its inputs, by role, each with the
        // name a message gives it. Kept by role, never by name: a tool's name
        // may be its source's path (a script under assets/ bound to itself)
        // or the path of an input it reports (a script that reads itself).
        let groups = info.tool.declaration.settings ?? []
        let fixed = {
          source: { name: path, file: join(project, path) },
          bundle: { name: info.tool.name, file: info.prepared.script },
          settings: groups.length > 0 ? { name: "package.json", file: join(project, "package.json") } : null,
        }
        let fixedDeps = [fixed.source, fixed.bundle, ...(fixed.settings ? [fixed.settings] : [])]
        // The inputs the stage knows before a run: the earlier record's for
        // the first, the last run's for a rerun.
        let expected = ((await readRecord(layout, path, limits.maxFilesPerConversion).catch(() => null))?.inputs ?? []).map((input) => input.path)
        let everyAsset = false
        let key = info.key
        let moved: string[] = []
        let failure: string | null = null
        let result: ConvertResult | null = null
        let size: number | null = null
        let inputs: RecordedInput[] = []
        for (let attempt = 1; ; attempt++) {
          if (stopped) throw new Error(STOPPED)
          // Before the run: each dependency's time, then its content; the
          // key is made of the source's and the bundle's. The fixed ones by
          // their role (in the order of fixedDeps), the inputs by their paths.
          let fixedBefore: Seen[] = []
          for (let dep of fixedDeps) fixedBefore.push(await files.of(dep.file))
          let inputsBefore = await files.all(expected)
          key = await keyOf(info, fixedBefore[fixedDeps.indexOf(fixed.source)]!.sha256, fixedBefore[fixedDeps.indexOf(fixed.bundle)]!.sha256)
          let started = Date.now()
          result = null
          size = null
          failure = null
          try {
            await runTool(info, work.request)
            result = await readResult(work.result)
            size = await fileSize(work.output)
            if (size === null) throw new Error(`The tool wrote no output (${work.output})`)
          } catch (e) {
            if (stopped) throw e
            result = null
            failure = message(e)
          }
          // After the run: what moved while it ran. A known file moved when
          // its time differs from the one read before, and its content too;
          // a file new to the run, when its time is not before the run's
          // start.
          let isNew = (time: number | null) => time !== null && time >= started - MTIME_CLOCK_SLACK_MS
          moved = []
          let reported = new Set(result?.inputs ?? [])
          for (let [i, dep] of fixedDeps.entries()) if (await files.moved(dep.file, fixedBefore[i]!)) moved.push(dep.name)
          for (let [input, was] of inputsBefore) if (!reported.has(input) && (await files.moved(join(project, input), was))) moved.push(input)
          inputs = []
          if (result !== null) {
            // Each input hashed, then its time read: a write after the tool
            // read it shows in one of the two. One that cannot be read (a
            // directory) fails the conversion, naming it; the others are
            // read on, so the failure keeps what they were.
            for (let input of result.inputs) {
              let at = join(project, input)
              let hash: string | null
              try {
                hash = await hashFile(at)
              } catch (e) {
                failure ??= `the input ${input} it reported cannot be read: ${message(e).replace(`Cannot read ${at}: `, "")}`
                hash = UNREADABLE
              }
              let time = await mtimeOf(at)
              let known = inputsBefore.get(input)
              if (known ? time !== known.time && hash !== known.sha256 : isNew(time)) moved.push(input)
              inputs.push({ path: input, sha256: hash })
            }
            expected = result.inputs
            everyAsset = false
            if (failure !== null) result = null
          } else {
            // A failed run reported nothing: every file under assets/ is one
            // it may have read, beside the inputs reported before. Known from
            // here on, as a result's inputs are: a rerun compares them with
            // what it read before it.
            let listing = await listAssets(project)
            for (let asset of listing) if (!inputsBefore.has(asset) && isNew(await mtimeOf(join(project, asset)))) moved.push(asset)
            expected = [...new Set([...listing, ...expected])].sort()
            everyAsset = true
          }
          moved = [...new Set(moved)].sort()
          if (moved.length === 0 || attempt === CONVERT_ATTEMPTS) break
          log(`${path}: ${moved[0]} changed while it converted, so it converts again once the files hold still`)
          await holdStill([...fixedDeps.map((dep) => dep.file), ...expected.map((input) => join(project, input))])
        }
        if (moved.length > 0) {
          // Unsettled, under the key of what is on disk now: a later change
          // to a file it depends on converts it again, its last run's own
          // writes do not.
          let error = `${info.tool.name}: ${moved.join(", ")} kept changing while it converted (${CONVERT_ATTEMPTS} runs)`
          if (failure !== null) error = `${error}. The last run failed: ${failure}`
          let source = await hashFile(join(project, path)).catch(() => UNREADABLE)
          let bundle = await hashFile(info.prepared.script).catch(() => UNREADABLE)
          unrecorded.set(path, { key: await keyOf(info, source, bundle), state: "unsettled", error, seen: await files.all(expected), everyAsset })
          return null
        }
        if (failure !== null) {
          unrecorded.set(path, { key, state: "failed", error: `${info.tool.name}: ${failure}`, seen: await files.all(expected), everyAsset })
          return null
        }
        let output = await hashFile(work.output)
        if (output === null) throw new Error(`The tool wrote no output (${work.output})`)
        await storeObject(layout, work.output, output)
        await writeRecord(layout, { path, tool: info.tool.name, key, inputs, consumed: result!.consumed, cache: result!.cache, output, size: size! })
        unrecorded.delete(path)
        return Date.now() - began
      })
    } catch (e) {
      unrecorded.set(path, { key: info.key, state: "failed", error: `${info.tool.name}: ${message(e)}`, seen: null, everyAsset: false })
      return null
    } finally {
      for (let name of [work.request, work.result, work.output]) await file(name).remove().catch(() => {})
    }
  }

  // The key of a conversion of `info` on a source and a bundle of these
  // contents, with the settings package.json holds now.
  async function keyOf(info: Bound, source: string | null, bundle: string | null): Promise<string> {
    let groups = info.tool.declaration.settings ?? []
    let solidrt = groups.length > 0 ? await readSolidrt() : {}
    let settings: Record<string, unknown> = {}
    for (let group of groups) settings[group] = solidrt[group] ?? null
    return conversionKey({
      tool: info.tool.name,
      bundle: bundle ?? "",
      options: info.binding.options,
      profile: info.tool.declaration.profile ? profile : null,
      settings,
      source: source ?? "",
    })
  }

  // The tool's process: stdout as progress, stderr kept as the message
  // (console.error and console.warn print there under bun and under flux),
  // and logged as progress when the tool succeeds (its warnings), both
  // within MAX_ERROR_LENGTH; a kill at the bound.
  async function runTool(info: Bound, request: string): Promise<void> {
    let program = info.prepared.host === "flux" ? execPath : (env.SOLIDRT_BUN ?? "bun")
    if (program === null) throw new Error("The flux binary that runs the stage has no path to start a flux tool with")
    let child = command(program, [info.prepared.script, CONVERT_FLAG, request], { cwd: project, group: true }).spawn()
    let stderr = ""
    let out = lineSplitter((line) => log(`${info.binding.path}: ${line}`))
    let err = lineSplitter((line) => {
      if (stderr.length < MAX_ERROR_LENGTH) stderr = `${stderr}${line}\n`.slice(0, MAX_ERROR_LENGTH)
    })
    let run = supervise(child, info.binding.timeoutMs, { stdout: (bytes) => out.push(bytes), stderr: (bytes) => err.push(bytes) })
    children.add(run)
    try {
      let { status, killed } = await run.done
      out.end()
      err.end()
      if (killed === "timeout") throw new Error(`still running after ${info.binding.timeoutMs} ms, so it was stopped (a rule's "timeoutMs" sets the bound)`)
      if (killed !== null || stopped) throw new Error(STOPPED)
      if (!status.success) {
        let how = status.code === null ? `was ended by ${status.signal ?? "a signal"}` : `exited with ${status.code}`
        throw new Error(stderr.trim() || `the tool ${how} and printed no message`)
      }
      if (status.leftover === true) log(`${info.binding.path}: the tool left processes in its group; the group was ended`)
      for (let line of stderr.trimEnd().split("\n")) if (line !== "") log(`${info.binding.path}: ${line}`)
      if (stderr.length >= MAX_ERROR_LENGTH) log(`${info.binding.path}: (its stderr is cut at ${MAX_ERROR_LENGTH} characters)`)
    } finally {
      children.delete(run)
    }
  }

  async function readResult(path: string): Promise<ConvertResult> {
    let size = await fileSize(path)
    if (size === null) throw new Error(`The tool wrote no result (${path})`)
    let { maxFilesPerConversion } = limits
    let maxBytes = resultMaxBytes(maxFilesPerConversion)
    if (size > maxBytes) throw new Error(`The result is ${size} bytes, over the limit of ${maxBytes} (${BYTES_PER_LISTED_FILE} per file of solidrt.assets.maxFilesPerConversion)`)
    let json: unknown
    try {
      json = JSON.parse(await file(path).text())
    } catch {
      throw new Error("The result is not JSON")
    }
    // Before the checks, which compare every entry with every other.
    for (let list of ["inputs", "consumed", "cache"]) {
      let entries = (json as Record<string, unknown> | null)?.[list]
      if (Array.isArray(entries) && entries.length > maxFilesPerConversion) {
        throw new Error(`The result's "${list}" lists ${entries.length} files, over the limit of ${maxFilesPerConversion} (solidrt.assets.maxFilesPerConversion)`)
      }
    }
    return convertResult(json)
  }

  return {
    plan,
    settle,
    async prune() {
      if (stopped) return false
      // The longest a work file of a running conversion can live: its
      // request is written once, and the tool runs CONVERT_ATTEMPTS times
      // under the longest bound of this project's rules.
      let longest = Math.max(CONVERT_TIMEOUT_MS, ...[...bound.values()].map((info) => info.binding.timeoutMs))
      return prune(layout, kept, CONVERT_ATTEMPTS * longest + PRUNE_GRACE_MS, PRUNE_GRACE_MS, limits.maxFilesPerConversion)
    },
    async pin(files) {
      // After stop() the pin is gone for good.
      if (!stopped) await writePin(layout, pid, files)
    },
    watched: () => [...new Set([...recordedOutside, ...tools.inputs(), ...ruleScripts])].sort(),
    async stop(treesBy = Date.now() + TREE_STOP_MS, exitBy = treesBy + CHILD_EXIT_WAIT_MS) {
      stopped = true
      // One deadline for every tool's tree: a Unix freeze runs before its
      // first await, so the next tree gets what the one before left.
      let runs = [...children]
      await Promise.all(runs.map((child) => child.kill("stop", Math.max(0, treesBy - Date.now()))))
      // Each run done (its status in: the group ended, its lifeline guard
      // reaped) by `exitBy`, so a host's reap after the stop meets neither.
      let timer: ReturnType<typeof setTimeout> | undefined
      await Promise.race([
        Promise.all(runs.map((run) => run.done.catch(() => {}))),
        new Promise<void>((resolve) => (timer = setTimeout(resolve, Math.max(0, exitBy - Date.now())))),
      ])
      clearTimeout(timer)
      await removePin(layout, pid)
    },
  }
}

async function fileSize(path: string): Promise<number | null> {
  try {
    return (await file(path).stat()).size
  } catch {
    return null
  }
}

// A file's modification time in ms and its size, each null when it cannot
// be read.
async function timeAndSize(path: string): Promise<{ time: number | null; size: number | null }> {
  try {
    let stat = await file(path).stat()
    return { time: stat.mtime ?? null, size: stat.size }
  } catch {
    return { time: null, size: null }
  }
}

// A file's modification time in ms, null when it cannot be read.
async function mtimeOf(path: string): Promise<number | null> {
  try {
    return (await file(path).stat()).mtime ?? null
  } catch {
    return null
  }
}
