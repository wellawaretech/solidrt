import { dir } from "flux:fs"
import { state } from "./state"
import { dirname } from "./mode"
import { forgetReloadPlan, rebuildAndBroadcast, showBuildFailure } from "./rebuild"
import { CONVERT_QUIET_MS } from "../stage/stage"

// Reload-on-save. Not a directory watch: the watch set is the bundle's own
// input list (BundleOutput.inputs: the app's modules, the dependency modules
// bundled in, inlined files, package.json, tsconfig.json), so a source file
// the running app does not import, or a dependency it does not use, never
// triggers anything, while an edit to a workspace package it does import
// does. Each input's parent directory is watched (never the file itself: an
// editor's atomic save replaces the inode, which a file watch would lose)
// and events are matched by name within that directory. The list also holds
// what the asset stage depends on outside assets/ (rebuild.ts: the inputs
// a conversion reported, the files a project's tools are built from). On
// top of that, in project mode, the whole assets/ tree: the manifest lists
// the tree, so any change to it is a new version. While the last build
// failed the input list is gone, so the source directory is watched as a
// whole until a build succeeds again (the missing-import case: the file the
// build waits for is not in any list yet), and with it what the asset stage
// depends on and the project's package.json (a fixed tool script or rule
// rebuilds). Every hit debounces into the one rebuildAndBroadcast() path,
// which re-arms the watch from the new inputs. The watch is armed in whole
// before the rebuild that arms it resolves, so a change made once the
// server says reload-on-save is on is seen.
// Paused by the MCP pause_watch tool while an agent edits (state.watchPaused):
// changes made meanwhile are not pushed, nor is the push of a background
// conversion that ends meanwhile, nor the rebuild the /assets/ route asks
// for when a listed file is gone (main.ts: the file answers 404 until the
// next push); the agent's reload is, and it waits for the stale assets
// (rebuild.ts).

// How long a burst of changes is gathered before one rebuild: the stage's
// quiet time (CONVERT_QUIET_MS), one time for both, so a burst of saves
// is one rebuild and one conversion of its last bytes.
const DEBOUNCE_MS = CONVERT_QUIET_MS
const SOURCE_EXT = /\.(tsx?|jsx?)$/

let offs: (() => void)[] = []
let timer: ReturnType<typeof setTimeout> | null = null
let changed = new Set<string>()
let building = false
let dirty = false
// Set by the server's shutdown: a bundle in flight at that moment still
// finishes and would re-arm the watch from its inputs, and a change it
// queued would start another, either of which keeps the process alive
// after the server is gone. Once stopped, arming and changes are no-ops.
let stopped = false

function basename(path: string): string {
  return path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1)
}

// A path with a dot component (below `root` when given) is never a source:
// .solidrt-data in particular is this server's own output, and rebuilding on it
// would rebuild forever. node_modules is the same in file mode, where the
// source directory may be a project root.
function isToolingPath(path: string, root: string): boolean {
  let norm = (s: string) => s.replace(/\\/g, "/")
  let rel = norm(path).startsWith(norm(root)) ? path.slice(root.length) : path
  return rel.split(/[\\/]/).some((part) => part.startsWith(".") || part === "node_modules")
}

/** Arm the watch from a build's inputs; null (a failed build) watches the
 * source tree as a whole. `files` are watched by name in either case. */
export async function armWatcher(inputs: string[] | null, files: string[] = []) {
  if (stopped) return
  let config = state.config
  let assets = config.projectDir ? `${config.projectDir}/assets` : null
  let hasAssets = assets !== null && (await dir(assets).exists())
  // Checked again after the wait; from here on nothing waits, so two arms
  // never interleave.
  if (stopped) return
  dropWatches()
  let hit = (path: string) => onChange(path)
  try {
    let byDir = new Map<string, Set<string>>()
    for (let input of [...(inputs ?? []), ...files]) {
      let parent = dirname(input)
      let names = byDir.get(parent)
      if (!names) byDir.set(parent, (names = new Set()))
      names.add(basename(input))
    }
    for (let [parent, names] of byDir) {
      offs.push(dir(parent).watch((e) => names.has(basename(e.path)) && hit(e.path)))
    }
    if (!inputs) {
      let root = config.sourceDir
      offs.push(
        dir(root).watch((e) => SOURCE_EXT.test(e.path) && !isToolingPath(e.path, root) && hit(e.path), { recursive: true }),
      )
    }
    if (assets !== null && hasAssets) {
      offs.push(dir(assets).watch((e) => !isToolingPath(e.path, assets) && hit(e.path), { recursive: true }))
    }
  } catch (e) {
    console.error(`[cli] Watch failed: ${e instanceof Error ? e.message : e}`)
    dropWatches()
  }
}

/** A rebuild through the one path a change takes, for a change the watch
 * cannot see: a background conversion that finished (rebuild.ts). `path`
 * names it in the log. */
export function queueRebuild(path: string) {
  onChange(path)
}

/** End reload-on-save for good: drop every watch and refuse to re-arm, so
 * the engine loop can go idle (the server's shutdown). */
export function stopWatcher() {
  stopped = true
  dropWatches()
  changed.clear()
}

// The changes seen and not yet rebuilt stay: a rebuild re-arms the watch
// while a change it has not seen waits in `changed`, for the next.
function dropWatches() {
  for (let off of offs) off()
  offs = []
  if (timer !== null) clearTimeout(timer)
  timer = null
}

function onChange(path: string) {
  // Seen or not: an explicit reload waiting for its turn plans again
  // (rebuild.ts reloadMark), since its loop's plan may be older.
  forgetReloadPlan()
  if (state.watchPaused || stopped) return
  changed.add(path)
  if (building) {
    dirty = true
    return
  }
  if (timer !== null) clearTimeout(timer)
  timer = setTimeout(() => void rebuild(), DEBOUNCE_MS)
}

// One rebuild per burst; a change that lands while the bundle runs queues
// exactly one more, since the running build cannot have seen it, under the
// names of the changes it saw. A rebuild that throws ends as a failed one:
// reload-on-save stays on.
async function rebuild() {
  timer = null
  building = true
  let root = state.config.projectDir ?? state.config.sourceDir
  let norm = (s: string) => s.replace(/\\/g, "/")
  let normRoot = norm(root)
  let names = [...changed].map((p) => { let n = norm(p); return n.startsWith(normRoot) ? n.slice(normRoot.length + 1) : n })
  changed.clear()
  console.log(`[cli] Change detected: ${names.slice(0, 3).join(", ")}${names.length > 3 ? ` (+${names.length - 3})` : ""}`)
  try {
    let error = await rebuildAndBroadcast()
    // Shut down meanwhile (SHUT_DOWN): no build failure to show.
    if (error && !stopped) {
      console.error(error)
      showBuildFailure()
    }
  } catch (e) {
    console.error(`[cli] Rebuild failed: ${e instanceof Error ? e.message : String(e)}`)
    showBuildFailure()
  } finally {
    building = false
    // Paused meanwhile: dropped, as a change made now would be, names and
    // all (the next "Change detected" line names only what follows).
    if (dirty && !stopped && !state.watchPaused) timer = setTimeout(() => void rebuild(), DEBOUNCE_MS)
    else changed.clear()
    dirty = false
  }
}
