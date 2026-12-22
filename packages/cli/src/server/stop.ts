// The dev server's orderly stop, the order and the bounds of it; main.ts
// gives it the steps that touch the server's own handles. Two steps under
// one deadline: `release` gives up what makes the server visible (its
// registry record, its children), `finish` closes the server and exits.
// What is still running below the server at the end is killed and named
// (the reap), and what is not done by the deadline is cut: the reap, then
// exit 1. The exit is explicit: an idle loop is a promise about every
// handle, present and future, and an engine that ends by itself kills its
// direct children only.

import {
  alive,
  descendants,
  exit as processExit,
  kill,
  pid as ownPid,
  platform,
} from "flux:process"
import type { Child } from "flux:subprocess"

/** A process as the stop remembers it: its pid and its start. */
export type Proc = { pid: number; startedAt: number }

/** How often `stopTree` looks again for what started meanwhile (Windows),
 * and how many looks in a row that find nothing end it. */
const TREE_POLL_MS = 20
const TREE_QUIET_LOOKS = 2

/** Whether `proc` is among `procs`, by pid and start. */
function among(procs: Proc[], proc: Proc): boolean {
  return procs.some((known) => known.pid === proc.pid && known.startedAt === proc.startedAt)
}

/** Unix: freeze what `list` gives with SIGSTOP, parents first as it lists
 * them, and list again until a listing finds nothing new or `boundMs` has
 * passed. A stopped process starts nothing more, so the window in which a
 * child started at the last moment leaves the tree is narrowed, not
 * closed: a fork already in the kernel when the SIGSTOP is queued completes
 * first, and its child is only found by a later listing. What it froze, for
 * the SIGKILL that ends a stopped process as it is. */
function freeze(list: () => Proc[], boundMs: number): Proc[] {
  let frozen: Proc[] = []
  let deadline = Date.now() + boundMs
  for (;;) {
    let fresh = list().filter((proc) => !among(frozen, proc))
    for (let proc of fresh) {
      kill(proc.pid, { startedAt: proc.startedAt, signal: "SIGSTOP" })
      frozen.push({ pid: proc.pid, startedAt: proc.startedAt })
    }
    if (fresh.length === 0 || Date.now() > deadline) return frozen
  }
}

/** SIGKILL each of `procs`, by pid and start. */
function killAll(procs: Proc[]) {
  for (let proc of procs) kill(proc.pid, { startedAt: proc.startedAt })
}

/** Stop a child the server holds a handle for, and every process below it;
 * what the dev client's app started goes with the client. The processes it
 * stopped, the child first, for `gone`.
 *
 * Unix: the child, then its tree, frozen (`freeze`), then killed: a child
 * started at the moment of its parent's kill would go to init, out of every
 * tree. Windows has no SIGSTOP: the tree is listed before any kill and
 * killed parents first (a killed parent starts nothing more), and what a
 * process started in the moment before its kill is looked for after, for up
 * to `boundMs`: such an orphan keeps the dead parent's pid there, and
 * `descendants(pid, startedAt)` finds it. A `boundMs` of 0 still lists
 * and stops the tree once. */
export async function stopTree(child: Child, boundMs: number): Promise<Proc[]> {
  if (child.pid === undefined) {
    child.kill()
    return []
  }
  let found = descendants(ownPid).find((entry) => entry.pid === child.pid)
  // A child no longer below the server has ended: its pid may be another
  // process's now, so nothing is listed by it.
  if (!found) {
    child.kill()
    return []
  }
  let root = [{ pid: found.pid, startedAt: found.startedAt }]
  if (platform !== "win32") {
    let frozen = freeze(() => [...root, ...descendants(found.pid, found.startedAt)], boundMs)
    child.kill()
    killAll(frozen)
    return [...root, ...frozen.filter((proc) => !among(root, proc))]
  }
  let first = descendants(found.pid, found.startedAt)
  child.kill()
  let killed: Proc[] = [...root]
  let stop = (procs: Proc[]) => {
    for (let proc of procs) {
      if (among(killed, proc)) continue
      kill(proc.pid, { startedAt: proc.startedAt })
      killed.push({ pid: proc.pid, startedAt: proc.startedAt })
    }
  }
  stop(first)
  let deadline = Date.now() + boundMs
  let quiet = 0
  while (quiet < TREE_QUIET_LOOKS && Date.now() < deadline) {
    await new Promise<void>((resolve) => setTimeout(resolve, TREE_POLL_MS))
    let fresh = killed
      .flatMap((done) => descendants(done.pid, done.startedAt))
      .filter((entry) => !among(killed, entry))
    quiet = fresh.length === 0 ? quiet + 1 : 0
    stop(fresh)
  }
  return killed
}

/** How often `gone` looks again. */
const GONE_POLL_MS = 10

/** Wait until every one of `procs` is gone (by pid and start), or `ms` has
 * passed: a kill can return before the process is torn down (Windows). */
export async function gone(procs: Proc[], ms: number): Promise<void> {
  let deadline = Date.now() + ms
  while (procs.some((proc) => alive(proc.pid, proc.startedAt)) && Date.now() < deadline) {
    await new Promise<void>((resolve) => setTimeout(resolve, GONE_POLL_MS))
  }
}

/** Kill every process still running below `root` (a bundle run through
 * `output()`, what a killed child started) and say so through `log`; how
 * many there were. Unix freezes them first, as `stopTree` does, within
 * `boundMs`. */
export function reap(root: number, log: (line: string) => void, boundMs: number): number {
  let named = new Map<number, string>()
  let list = () =>
    descendants(root).map((entry) => {
      named.set(entry.pid, entry.name)
      return { pid: entry.pid, startedAt: entry.startedAt }
    })
  let left = platform !== "win32" ? freeze(list, boundMs) : list()
  killAll(left)
  if (left.length > 0) {
    let names = left.map((entry) => `${entry.pid} ${named.get(entry.pid)}`).join(", ")
    log(`[cli] Shutdown: killed ${left.length} leftover process(es): ${names}`)
  }
  return left.length
}

export type StopSteps = {
  /** What the release gives up; runs once, at the start of the stop. */
  release: () => Promise<void>
  /** The close, its own steps bounded; runs once, after the release. */
  close: () => Promise<void>
  /** The process the reap runs below: the server's own. */
  root: number
  /** The deadline over the whole stop, from the release's start. */
  deadlineMs: number
  /** How long the reap may take to freeze what it finds (unix). */
  reapMs: number
  log: (line: string) => void
  error: (line: string) => void
  /** How the process ends: flux:process `exit` unless a test gives its own. */
  exit?: (code: number) => void
}

export type OrderlyStop = {
  /** Start the stop: the deadline runs from here. Once; later calls return
   * the first one's promise. */
  release: () => Promise<void>
  /** Release (if not yet), close, reap and exit with `code`. Once: a later
   * call (a second signal, a quit during a stop) returns the first one's
   * promise, which never settles: the process ends inside it. */
  finish: (code: number) => Promise<never>
}

export function orderlyStop(steps: StopSteps): OrderlyStop {
  let exit = steps.exit ?? processExit
  let released: Promise<void> | null = null
  let finished: Promise<never> | null = null
  let deadline: ReturnType<typeof setTimeout> | null = null
  let ended = false
  let end = (code: number) => {
    if (ended) return
    ended = true
    if (deadline !== null) clearTimeout(deadline)
    reap(steps.root, steps.log, steps.reapMs)
    exit(code)
  }
  let release = () => {
    released ??= (async () => {
      deadline = setTimeout(() => {
        steps.error(`[cli] Shutdown did not finish within ${steps.deadlineMs} ms; ending now`)
        end(1)
      }, steps.deadlineMs)
      await steps.release()
    })()
    return released
  }
  let finish = (code: number) => {
    finished ??= (async () => {
      await release()
      await steps.close()
      end(code)
      return new Promise<never>(() => {})
    })()
    return finished
  }
  return { release, finish }
}
