// The dev server's orderly stop, the order and the bounds of it; main.ts
// gives it the steps that touch the server's own handles (its children
// stop through lib/stop-tree.ts). Two steps under one deadline: `release`
// gives up what makes the server visible (its registry record, its
// children), `finish` closes the server and exits.
// What is still running below the server at the end is killed and named
// (the reap), and what is not done by the deadline is cut: the reap, then
// exit 1. The exit is explicit: an idle loop is a promise about every
// handle, present and future, and an engine that ends by itself kills its
// direct children only.

import { descendants, exit as processExit, platform } from "flux:process"
import { freeze, killAll } from "../lib/stop-tree"

/** Kill every process still running below `root` (what the server did not
 * start through a handle, what left a killed child's group) and say so
 * through `log`; how many there were. Unix freezes them first, as
 * `stopTree` (lib/stop-tree.ts) does, within `boundMs`. A lifeline guard is
 * neither killed nor counted: it ends its group (an in-flight grouped
 * `output()`, say, and what of it left the tree) once the server exits. */
export function reap(root: number, log: (line: string) => void, boundMs: number): number {
  let named = new Map<number, string>()
  let list = () =>
    descendants(root)
      .filter((entry) => !entry.guard)
      .map((entry) => {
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
