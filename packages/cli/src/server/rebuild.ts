import { command } from "flux:subprocess"
import { dir, file } from "flux:fs"
import type { ServerWebSocket } from "flux:http"
import { state } from "./state"
import { armWatcher, queueRebuild } from "./watcher"
import type { BundleOutput } from "../types/bundle"
import type { BuiltAsset, PlannedAsset } from "../types/assets"
import { builtAssets, type Settled } from "../stage/stage"
import { MS_PER_SECOND } from "../lib/time"

// The single rebuild-and-push path: the initial bundle at start, every
// MCP reload and every reload-on-save go through here, one at a time, in
// the order they took their places (rebuildAndBroadcast). The bundle itself
// runs in a bun subprocess (`sol bundle --json`, the one thing only bun can
// do); this side latches the result for late-joining clients, broadcasts
// it, and re-arms the watcher from the bundle's inputs (watcher.ts).
//
// In project mode the asset stage (src/stage/) decides first what each
// file under assets/ ships as, and the manifest lists that built tree. Every
// conversion here goes through the stage's one loop (settle: plan, convert
// what is taken, plan again, until nothing taken is left), which makes its
// own first plan: a plan made here earlier (before a bundle that took a
// second) may be converted since. What each path takes:
// - the push holds for the sources with no result yet (a first
//   conversion), since the runtime cannot read the source; one that fails
//   or is unsettled is a build failure;
// - an explicit reload (the control API's /reload and /load, the repl's)
//   takes every source that is not fresh, failed and unsettled ones too,
//   and waits for a conversion of the current bytes, so what it pushes is
//   what the stage reports: while reload-on-save is paused, nothing else
//   pushes. It converts before it takes its place in the queue, so a save
//   asked for meanwhile pushes the earlier results and never waits for
//   those conversions; in its turn it converts only what went stale since,
//   and from an idle queue it takes the plan its loop ended with instead
//   of planning again (forgetReloadPlan);
// - after a push, the background takes the stale sources with an earlier
//   result, which ships meanwhile, and pushes again after each batch that
//   converted something. A failed or unsettled source keeps its earlier
//   result and logs why; the background does not take it: the stage reads
//   it stale again once a file it depends on changes after its last run.
//   Sources whose conversions keep making each other stale (tools that
//   write each other's sources) are unsettled once the loop converted one
//   of them `maxConversions` times (solidrt.assets), so a push of this
//   server's own never starts them again; a change after that does, and so
//   does an explicit reload. A loop ends after `maxBatches` batches all the
//   same (a tool that writes a new source on every run), with what it
//   would still take unsettled.
// A kept result is logged once per outcome: a rerun of a failed or
// unsettled source that ends with the same error (a reload's, after the
// background's) adds no line; a run after a change to it does.
// The cache is pruned after a push whose plan has nothing left to convert,
// never before it: the clients may still fetch the earlier results the
// last push listed. What a push lists is pinned against the prune of every
// other process on the cache (a `sol assets` or `sol pack` beside this
// server) until the next push; a pin that cannot be written is a warning,
// and the push goes out.

/** How often a held push says how long the first conversion has run. */
export const CONVERT_PROGRESS_INTERVAL_MS = 5000

/** What a rebuild answers once the server shuts down: one asked for or
 * waiting in the queue then ends at once, and one running ends before its
 * bundle (or its push), so the shutdown does not wait for a bundle per
 * queued reload. */
export const SHUT_DOWN = "The server is shutting down"

// Build the reload message for the client protocol. `manifest` is the
// bundle's version manifest JSON string; when present, clients install the
// push into their version store before applying it (absent for the
// build-failure trigger, which must never be installed). proxyHttp is a
// message flag, not a build input.
function buildReload(code: string, manifest?: string) {
  let config = state.config
  return {
    type: "reload",
    proxyHttp: config.proxyHttp,
    args: config.args,
    ...(manifest ? { manifest } : {}),
    code,
  }
}

// Reload code that fails to start the engine on purpose. The runtime treats a
// startup error like any app that never called render() and falls back to its
// baked-in BSOD screen, so a build that doesn't compile shows the BSOD instead
// of leaving the previous app frozen on screen.
const BSOD_TRIGGER = `throw new Error("SolidRT: build failed")`

/** A push is going out to `ws`: until the client reports its first frame,
 * queries to it wait instead of timing out against an engine that is still
 * starting (control.ts awaitFirstFrame). Only for a runtime that sends
 * `ready` (ClientEntry `loading` non-null); an older one is queried right
 * away as before. */
export function pushed(ws: ServerWebSocket) {
  let info = state.clients.get(ws)
  if (!info || info.loading === null) return
  info.loading = true
  let entry = state.loading.get(ws)
  if (entry) entry.since = Date.now()
  else state.loading.set(ws, { since: Date.now(), waiters: [] })
}

function latchAndSend(text: string) {
  state.currentReload = text
  for (let [ws, info] of state.clients) {
    // The runtime restarts the app's clock with the app.
    info.timeScale = 1
    pushed(ws)
    ws.send(text)
  }
}

/** Latch the build-failure trigger and push it, so every client (and any
 * that connects later) shows the BSOD instead of a stale app. */
export function showBuildFailure() {
  state.currentMaps = null
  latchAndSend(JSON.stringify(buildReload(BSOD_TRIGGER)))
}

// Whether a conversion ended since the last prune that ran: the cache then
// holds earlier results to delete, once a push no longer lists them.
let pruneDue = false

// A source with no result yet that a push waits for.
function isFirst(asset: PlannedAsset): boolean {
  return asset.file === null && (asset.state === "missing" || asset.state === "converting")
}

// A source an explicit reload converts before its push.
function isUnbuilt(asset: PlannedAsset): boolean {
  return asset.state !== "plain" && asset.state !== "consumed" && asset.state !== "fresh"
}

// A source the background converts: stale, with an earlier result that
// ships meanwhile.
function isBackground(asset: PlannedAsset): boolean {
  return asset.file !== null && asset.state === "stale"
}

// A source an explicit reload converts in its turn in the queue: what went
// stale since it converted before it took its place (its own loop ran the
// failed and unsettled ones once already).
function isStaleSince(asset: PlannedAsset): boolean {
  return isUnbuilt(asset) && asset.state !== "failed" && asset.state !== "unsettled"
}

// What an explicit reload's turn in the queue plans from. A plan hashes
// every file under assets/, so the turn takes the plan the reload's loop
// ended with (convertForReload) in place of one of its own, but only while
// the mark that loop set is still `reloadMark`: the loop sets it as it
// starts and again as each batch of its own starts (it plans again after
// that batch), and every event after which a plan could see something else
// clears it (forgetReloadPlan):
// - a watched change (watcher.ts onChange), while reload-on-save is paused
//   too, and a rebuild asked for a listed file that is gone (main.ts);
// - a batch of a rebuild's loop or the background's, as it starts and as
//   it ends, and that loop's end; another reload's loop only takes the
//   mark for its own, as it starts and as each of its batches starts, and
//   clears nothing as a batch or the loop ends;
// - a save's rebuild taking its place in the queue or joining the waiting
//   one, and any rebuild starting or ending its turn;
// - the shutdown.
// So the turn takes the plan only from an idle queue: a turn that waited
// behind another rebuild saw that one end. From an idle queue nothing but
// promise jobs ran between the loop's end and the turn's start, and
// nothing but `cap` ran in the loop after its last plan (it reads records
// and files when a source is over its bound), so that plan is as new as
// one made there. A change while that plan ran or after it clears the mark
// only when it is to a watched path and its event arrives before the turn
// starts. The reuse is right all the same: the plan started after the
// reload was asked, so it holds every change made before the request, and
// a change made while the reload runs races it whichever plan the turn
// takes (one of the turn's own can miss it too); the mark only narrows
// that race. A loop that failed hands no plan over, and a plan that still
// leaves the turn something to take is planned again. No modification time
// is trusted and no plan is kept past its one reload.
let reloadMark: object | null = null

/** Something a plan sees may have changed: an explicit reload waiting for
 * its turn in the queue plans again then (reloadMark). */
export function forgetReloadPlan() {
  reloadMark = null
}

// The error each kept result was last logged with, by source: one line per
// outcome. A batch that takes a source that changed (stale, missing) starts
// a new one; a rerun of a failed or unsettled source starts none, so the
// same error again is not logged again.
let keptLogged = new Map<string, string>()

function forgetKept(taken: PlannedAsset[]) {
  for (let asset of taken) if (asset.state === "stale" || asset.state === "missing") keptLogged.delete(asset.path)
}

// The sources of `plan` that keep their earlier result after a failed or
// unsettled conversion, logged once per outcome (those `only` names, all
// without it).
function logKept(plan: PlannedAsset[], only?: (path: string) => boolean) {
  for (let asset of plan) {
    if ((asset.state !== "failed" && asset.state !== "unsettled") || asset.file === null) {
      keptLogged.delete(asset.path)
      continue
    }
    let error = asset.error ?? asset.state
    if ((only && !only(asset.path)) || keptLogged.get(asset.path) === error) continue
    keptLogged.set(asset.path, error)
    let how = asset.state === "failed" ? "failed" : "did not settle"
    console.error(`[cli] Converting ${asset.path} ${how}; the app keeps the earlier result:\n${error}`)
  }
}

// The stage's loop on what `take` takes, with the lines a wait for it
// prints: what the first batch converts, and every
// CONVERT_PROGRESS_INTERVAL_MS how long it has run. `own` is the mark of
// the explicit reload whose loop this is (reloadMark): each batch of its
// own sets it again, as any other loop's batches and end clear it.
async function settleWithProgress(take: (asset: PlannedAsset) => boolean, own: object | null = null): Promise<Settled> {
  let progress: ReturnType<typeof setInterval> | null = null
  try {
    return await state.stage!.settle(take, {
      before(held, batch) {
        if (own !== null && !stopped) reloadMark = own
        else forgetReloadPlan()
        forgetKept(held)
        if (batch !== 1) return
        let paths = held.map((asset) => asset.path)
        console.log(
          held.every(isFirst)
            ? `[cli] Converting ${paths.length} asset(s) before the first run: ${paths.join(", ")}`
            : `[cli] Converting ${paths.length} asset(s) before the reload: ${paths.join(", ")}`,
        )
        let started = Date.now()
        progress = setInterval(() => {
          console.log(`[cli] Still converting, ${Math.round((Date.now() - started) / MS_PER_SECOND)} s so far`)
        }, CONVERT_PROGRESS_INTERVAL_MS)
      },
      after() {
        if (own === null) forgetReloadPlan()
      },
    })
  } finally {
    if (progress !== null) clearInterval(progress)
    if (own === null) forgetReloadPlan()
  }
}

// The stage's plan with every source converted that has no result yet:
// the push waits for those, and with `all` (an explicit reload, in its turn
// in the queue) for every source that went stale since its own loop ran.
// `ended` is the plan that loop ended with, when the turn may take it
// (reloadMark): it stands in for the loop's first plan, and when it leaves
// nothing to take, the loop would end with it at once. Its error message
// when a conversion or a rule failed.
async function planAssets(all: boolean, ended: PlannedAsset[] | null): Promise<{ plan: PlannedAsset[] } | { error: string }> {
  let message = (e: unknown) => (e instanceof Error ? e.message : String(e))
  let plan: PlannedAsset[]
  try {
    if (all && ended !== null && !ended.some(isStaleSince)) plan = ended
    else {
      let settled = await settleWithProgress(all ? isStaleSince : isFirst)
      if (settled.outcome.converted.length > 0) pruneDue = true
      if (!all) logKept(settled.plan, (path) => settled.capped.includes(path))
      plan = settled.plan
    }
  } catch (e) {
    return { error: `Assets: ${message(e)}` }
  }
  let failed = plan.filter((asset) => asset.file === null && asset.state !== "consumed" && asset.state !== "plain")
  if (failed.length > 0) {
    return { error: `Converting failed:\n${failed.map((asset) => `${asset.path}: ${asset.error ?? asset.state}`).join("\n")}` }
  }
  if (all) logKept(plan)
  return { plan }
}

// An explicit reload's conversions, before it takes its place in the
// queue: every source that is not fresh, failed and unsettled ones too.
// The plan its loop ended with, under the mark its turn checks
// (reloadMark); null when the loop failed, a failure that is its turn's to
// report (its plan finds it again).
async function convertForReload(): Promise<{ mark: object; plan: PlannedAsset[] } | null> {
  if (!state.stage) return null
  let mark = {}
  reloadMark = mark
  try {
    let settled = await settleWithProgress(isUnbuilt, mark)
    if (settled.outcome.converted.length > 0) pruneDue = true
    return { mark, plan: settled.plan }
  } catch {
    if (reloadMark === mark) forgetReloadPlan()
    return null
  }
}

// The background conversions after a push: the stage's loop on the stale
// sources, a push after each batch that converted something. One loop at a
// time; a push while it runs needs none of its own, since the loop plans
// again after each batch and takes what went stale meanwhile. The push's
// plan only says whether to start one: the loop plans anew (the bundle in
// between took a while, and another loop or process may have converted
// what that plan saw stale).
let background: Promise<void> | null = null
function convertInBackground(plan: PlannedAsset[]) {
  let stage = state.stage
  if (!stage || background || !plan.some(isBackground)) return
  background = stage
    .settle(isBackground, {
      before(changed, batch) {
        forgetReloadPlan()
        forgetKept(changed)
        if (batch !== 1) return
        let paths = changed.map((asset) => asset.path)
        console.log(`[cli] Converting ${paths.length} changed asset(s); the app keeps the earlier result until then: ${paths.join(", ")}`)
      },
      after(outcome, now) {
        forgetReloadPlan()
        logKept(now, (path) => outcome.failed.includes(path))
        if (outcome.converted.length > 0) {
          pruneDue = true
          queueRebuild(outcome.converted[0]!)
        }
      },
    })
    .then((settled) => logKept(settled.plan, (path) => settled.capped.includes(path)))
    .catch((e) => console.error(`[cli] Converting failed: ${e instanceof Error ? e.message : String(e)}`))
    .finally(() => {
      forgetReloadPlan()
      background = null
    })
}

// The files the watch keeps after a failed build besides the source tree:
// what the stage depends on, and the package.json its rules are in.
function assetWatches(): string[] {
  let { stage, config } = state
  return stage && config.projectDir ? [...stage.watched(), `${config.projectDir}/package.json`] : []
}

// A rebuild that waits for the one running: `waitForAssets` as asked.
type QueuedRebuild = { waitForAssets: boolean; result: Promise<string | null> }

// The last rebuild asked for, running or waiting, which the next one waits
// for; and the one waiting to start, if any.
let lastRebuild: Promise<unknown> = Promise.resolve()
let waitingRebuild: QueuedRebuild | null = null

// Set by the server's shutdown (stopRebuilds), and what every rebuild in
// the queue races against.
let stopped = false
let shutDown!: () => void
let onShutDown = new Promise<typeof SHUT_DOWN>((resolve) => (shutDown = () => resolve(SHUT_DOWN)))

/** End rebuilding for good (the server's shutdown): every rebuild asked for
 * or in the queue answers SHUT_DOWN at once, and the one running skips what
 * is left of it. */
export function stopRebuilds() {
  stopped = true
  forgetReloadPlan()
  shutDown()
}

// Rebuild from config.entry via `sol bundle --json` (a bun subprocess run
// in config.cwd with config.entryArgs, so it resolves the mode this server
// did), then latch (for late-joining clients) and broadcast the reload to
// every connected client. Resolves with an error message on failure (a build
// error; SHUT_DOWN once the server shuts down), or null on success.
// `waitForAssets` (an explicit reload) converts the stale sources before the
// push instead of after it.
// One rebuild runs at a time, in the order they took their places: two at
// once latched in the order their bundles ended, so a save's rebuild that
// planned before a reload converted a source could push its earlier result
// after the reload's push, and both wrote the one built.json their bundles
// read. A rebuild asked for while one runs waits for it. A save (no
// `waitForAssets`) takes its place at once, or joins the rebuild waiting to
// start, which plans after the save's change and does what the save asks or
// more. An explicit reload converts first and takes its place after that
// (a save asked for meanwhile goes ahead with the earlier results, and its
// push is never held by those conversions); it never joins a waiting one,
// so it plans for itself when it runs (a /load sets the entry first), or
// takes the plan its loop ended with when the queue was idle
// (reloadMark). The background conversions after a push run beside the
// queue: their push is a save's (watcher.ts).
export async function rebuildAndBroadcast(opts: { waitForAssets?: boolean } = {}): Promise<string | null> {
  let waitForAssets = opts.waitForAssets === true
  if (stopped) return SHUT_DOWN
  let ended = waitForAssets ? await convertForReload() : null
  return enqueueRebuild(waitForAssets, ended)
}

function enqueueRebuild(waitForAssets: boolean, ended: { mark: object; plan: PlannedAsset[] } | null): Promise<string | null> {
  if (stopped) return onShutDown
  // A save's rebuild, queued or joining the waiting one.
  if (!waitForAssets) forgetReloadPlan()
  if (waitingRebuild !== null && !waitForAssets) return waitingRebuild.result
  let before = lastRebuild
  let queued: QueuedRebuild = { waitForAssets, result: Promise.resolve(null) }
  let run = (async () => {
    await before
    if (waitingRebuild === queued) waitingRebuild = null
    // The reload's own plan only while nothing cleared its mark; this turn
    // starting clears it for any other, as its end does.
    let reuse = ended !== null && reloadMark === ended.mark ? ended.plan : null
    forgetReloadPlan()
    try {
      return await rebuildOnce(waitForAssets, reuse)
    } finally {
      forgetReloadPlan()
    }
  })()
  // The queue goes on in its order (each rebuild left returns SHUT_DOWN at
  // its start); its callers have their answer at the shutdown.
  queued.result = Promise.race([run, onShutDown])
  waitingRebuild = queued
  // A rebuild that throws is its caller's to report; the next one runs.
  lastRebuild = run.catch(() => {})
  return queued.result
}

async function rebuildOnce(waitForAssets: boolean, ended: PlannedAsset[] | null): Promise<string | null> {
  if (stopped) return SHUT_DOWN
  let config = state.config
  let args = [...config.sol.slice(1), "bundle", "--json", "--dev", ...config.entryArgs]
  if (config.minify) args.push("--minify")

  // The built assets, handed to the bundle for the manifest.
  let plan: PlannedAsset[] = []
  let built: BuiltAsset[] = []
  if (state.stage) {
    let planned = await planAssets(waitForAssets, ended)
    if ("error" in planned) {
      await armWatcher(null, assetWatches())
      return planned.error
    }
    plan = planned.plan
    if (stopped) return SHUT_DOWN
    built = builtAssets(plan)
    // This rebuild's own until its bundle ended: one rebuild runs at a time.
    let list = `${config.cacheDir}/assets/built.json`
    await dir(`${config.cacheDir}/assets`).create()
    await file(list).write(JSON.stringify(built))
    args.push("--assets-json", list)
  }

  let result = await command(config.sol[0]!, args, { cwd: config.cwd, group: true }).output()
  if (stopped) return SHUT_DOWN
  if (!result.success) {
    let stderr = typeof result.stderr === "string" ? result.stderr : ""
    await armWatcher(null, assetWatches())
    return `Rebuild failed:\n${stderr.trim()}`
  }

  // The bundle is one JSON object on stdout (types/bundle.d.ts).
  let bundle: BundleOutput
  try {
    bundle = JSON.parse(typeof result.stdout === "string" ? result.stdout : "")
  } catch {
    await armWatcher(null, assetWatches())
    return "Rebuild failed: unreadable bundler output"
  }
  await armWatcher(bundle.inputs ? [...bundle.inputs, ...(state.stage?.watched() ?? [])] : null, assetWatches())
  // Isolate bundles are manifest assets clients fetch from our /isolates/
  // route (served from cacheDir), so they must be on disk before the push.
  let maps: Record<string, string> = {}
  if (bundle.map) maps.main = bundle.map
  for (let isolate of bundle.isolates ?? []) {
    let path = `${config.cacheDir}/isolates/${isolate.id}.js`
    await dir(path.slice(0, path.lastIndexOf("/"))).create()
    await file(path).write(isolate.code)
    if (isolate.map) maps[isolate.id] = isolate.map
  }
  state.currentMaps = Object.keys(maps).length ? maps : null
  state.projectModules = bundle.projectModules ?? []
  // The local client was resolved against an earlier bundle (main.ts): a
  // bundle that now imports a module of the project's runtime cannot run
  // on the stock one, which is what the first import will report.
  if (state.stockClient && state.projectModules.length > 0) {
    console.error(`[cli] The app imports ${state.projectModules[0]}, which only the project's runtime has, and ${state.stockClient}`)
  }
  // Best effort: a pin that cannot be written leaves these files to the
  // grace of another process's prune, and the push goes out all the same.
  await state.stage
    ?.pin(built.map((asset) => asset.file))
    .catch((e) => console.warn(`[cli] Pinning the served assets failed, so another process's prune may delete them: ${e instanceof Error ? e.message : String(e)}`))
  state.assetFiles = new Map(built.map((asset) => [asset.path, asset.file]))
  latchAndSend(JSON.stringify(buildReload(bundle.code ?? "", bundle.manifest)))
  // The push lists no earlier result now, unless one is still to convert.
  let stage = state.stage
  if (stage && pruneDue && !plan.some(isUnbuilt)) {
    // Due until a prune ran: one that a running conversion kept from it
    // (here or in another process) is asked for again after the next push.
    pruneDue = false
    stage
      .prune()
      .then((pruned) => {
        if (!pruned) pruneDue = true
      })
      .catch((e) => console.error(`[cli] Pruning the asset cache failed: ${e instanceof Error ? e.message : String(e)}`))
  }
  convertInBackground(plan)
  return null
}
