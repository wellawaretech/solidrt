// The dev server's orderly stop, the order and the bounds of it; main.ts
// gives it the steps that touch the server's own handles. Two steps under
// one deadline: `release` gives up what makes the server visible (its
// registry record, its children), `finish` closes the server and exits.
// What is still running below the server at the end is killed and named
// (the reap), and what is not done by the deadline is cut: the reap, then
// exit 1. The exit is explicit: an idle loop is a promise about every
// handle, present and future, and an engine that ends by itself kills its
// direct children only.

import { alive, descendants, exit as processExit, kill, pid as ownPid } from "flux:process"
import type { Child } from "flux:subprocess"

/** A process as the stop remembers it: its pid and its start. */
export type Proc = { pid: number; startedAt: number }

/** Stop a child the server holds a handle for, and every process below it:
 * the list is read first, as the child's children outlive it otherwise. What
 * the dev client's app started goes with the client. The processes it
 * stopped, the child first, for `gone`. */
export function stopTree(child: Child): Proc[] {
  if (child.pid === undefined) {
    child.kill()
    return []
  }
  let self = descendants(ownPid).filter((entry) => entry.pid === child.pid)
  let below = descendants(child.pid)
  child.kill()
  // By pid and start time: a pid freed since the listing is not killed.
  for (let entry of below) kill(entry.pid, entry.startedAt)
  return [...self, ...below].map((entry) => ({ pid: entry.pid, startedAt: entry.startedAt }))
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
 * many there were. */
export function reap(root: number, log: (line: string) => void): number {
  let left = descendants(root)
  for (let entry of left) kill(entry.pid, entry.startedAt)
  if (left.length > 0) {
    let names = left.map((entry) => `${entry.pid} ${entry.name}`).join(", ")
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
    reap(steps.root, steps.log)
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
