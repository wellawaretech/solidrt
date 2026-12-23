// Stop a child and every process below it: the one tree stop of the flux
// side, for the dev server's children (server/main.ts) and the asset
// stage's tools (stage/process.ts). Every one of them is spawned with
// `group: true`, so the child's kill ends its group (a process group on
// Unix, a job object on Windows), also a process forked at that moment.
// On Unix the walk around it finds what left the group but is still below
// the child (`setsid`); on Windows nothing leaves the job. What has left
// both the group and the tree (a daemon) is out of reach.
//
// A lifeline guard (`descendants()` marks it `guard`, Unix) is never frozen
// or killed here: it ends its group once its host is gone, which takes
// with it a member that left the tree but not the group.

import { alive, descendants, kill, pid as ownPid, platform } from "flux:process"
import type { Child } from "flux:subprocess"

/** A process as the stop remembers it: its pid and its start. */
export type Proc = { pid: number; startedAt: number }

/** The processes below `pid` that a tree stop stops: every one but the
 * lifeline guards. */
export function below(pid: number, startedAt?: number): Proc[] {
  return descendants(pid, startedAt)
    .filter((entry) => !entry.guard)
    .map((entry) => ({ pid: entry.pid, startedAt: entry.startedAt }))
}

/** Whether `proc` is among `procs`, by pid and start. */
function among(procs: Proc[], proc: Proc): boolean {
  return procs.some((known) => known.pid === proc.pid && known.startedAt === proc.startedAt)
}

/** Unix: freeze what `list` gives with SIGSTOP, parents first as it lists
 * them, and list again until a listing finds nothing new or `boundMs` has
 * passed. A stopped process starts nothing more, so the window in which a
 * child started at the last moment leaves the tree is narrowed, not
 * closed: a fork already in the kernel when the SIGSTOP is queued completes
 * first, and its child is only found by a later listing (the group kill
 * closes that window for what stayed in the group). What it froze, for
 * the SIGKILL that ends a stopped process as it is. */
export function freeze(list: () => Proc[], boundMs: number): Proc[] {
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
export function killAll(procs: Proc[]) {
  for (let proc of procs) kill(proc.pid, { startedAt: proc.startedAt })
}

/** Stop a child this process holds a handle for, and every process below
 * it. The processes it stopped, the child first, for `gone`.
 *
 * Unix: the child's tree is frozen (`freeze`, within `boundMs`), then the
 * child is killed (with its group), then what was frozen: a process that
 * left the group is still below the child until then. Windows: the child
 * must be grouped (`group: true`, it throws otherwise); the tree is listed
 * for `gone` and the child is killed with its job, which holds every
 * process it started. */
export async function stopTree(child: Child, boundMs: number): Promise<Proc[]> {
  if (child.pid === undefined) {
    child.kill()
    return []
  }
  let found = descendants(ownPid).find((entry) => entry.pid === child.pid)
  // A child no longer below this process has ended: its pid may be another
  // process's now, so nothing is listed by it.
  if (!found) {
    child.kill()
    return []
  }
  let root = [{ pid: found.pid, startedAt: found.startedAt }]
  if (platform !== "win32") {
    let frozen = freeze(() => [...root, ...below(found.pid, found.startedAt)], boundMs)
    child.kill()
    killAll(frozen)
    return [...root, ...frozen.filter((proc) => !among(root, proc))]
  }
  if (child.group === null) {
    throw new Error("stopTree on Windows stops a child spawned with group: true only")
  }
  let listed = below(found.pid, found.startedAt)
  child.kill()
  return [...root, ...listed]
}

/** Wait until every one of `children` has its exit status, or `ms` has
 * passed. A grouped child's status comes once its group is ended and its
 * lifeline guard (Unix: a child of this process) is reaped, so a reap of
 * what is left below this process after it does not meet the guard. */
export async function exited(children: Child[], ms: number): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined
  await Promise.race([
    Promise.all(children.map((child) => child.status())),
    new Promise<void>((resolve) => (timer = setTimeout(resolve, ms))),
  ])
  clearTimeout(timer)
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
