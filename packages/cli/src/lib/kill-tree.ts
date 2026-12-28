// Kill a process and every process below it, from bun, which has no group
// or job kill to use: the launcher, when the dev server did not exit within
// its grace; the test runner, when a file's process reports no more; a bun
// flow, for an asset stage that did not stop. Playwright's two forms: `taskkill /T /F`
// on Windows, which walks the parent links itself; a `ps -A -o pid=,ppid=`
// walk and SIGKILL to each elsewhere. The flux side stops its children
// through their groups (lib/stop-tree.ts); this is bun's last resort.
//
// The walk leaves a lifeline guard alone (Unix: the `sh` ore starts beside
// a grouped child): once the process it guards for is killed, the guard
// reads end of file and ends its group, a member that left the tree
// included. Killed with the rest, it could not.

import { runIfThere } from "./spawn"

/** The shells a lifeline guard runs in (ore/src/child.rs `SHELL`). */
const GUARD_SHELLS = ["/bin/sh", "/system/bin/sh"]

/** A guard's command line after its shell, up to its group id: `-c`, the
 * one-line script, the guard's name (ore/src/child.rs `GUARD_SCRIPT` and
 * `GUARD_NAME`; tests/kill-tree.test.ts holds the two equal on a real
 * guard). */
const GUARD_TAIL = ' -c read line; kill -s KILL -- "-$1" ore-child-guard '

/** The lowest group id a guard is given: 0 and 1 are never a child's. */
const FIRST_GROUP_ID = 2

/** Whether `args`, a process's command line as `ps -o args` shows it, is a
 * lifeline guard's: the exact command ore starts one with. Matched whole,
 * so no other process is taken for one; one that copies it only escapes
 * the kill. */
export function isGuardArgs(args: string): boolean {
  let line = args.trimEnd()
  return GUARD_SHELLS.some((shell) => {
    let prefix = `${shell}${GUARD_TAIL}`
    let id = line.slice(prefix.length)
    return line.startsWith(prefix) && /^[0-9]+$/.test(id) && Number(id) >= FIRST_GROUP_ID
  })
}

/** Kill `pid` and every process below it. Best effort: a process that is
 * already gone, or one the OS refuses, is skipped. */
export function killTree(pid: number): void {
  if (process.platform === "win32") {
    // Without taskkill, the process itself at least.
    if (runIfThere(["taskkill", "/pid", String(pid), "/T", "/F"])?.success) return
    try {
      process.kill(pid)
    } catch {}
    return
  }
  for (let below of treeOf(pid)) {
    try {
      process.kill(below, "SIGKILL")
    } catch {}
  }
}

/** `pid` and the processes below it, parents first, from one reading of the
 * process table, the lifeline guards left out; `pid` alone when the table
 * cannot be read (no `ps`). `-ww`: the command lines whole, at any width. */
function treeOf(pid: number): number[] {
  let children = new Map<number, number[]>()
  let table = runIfThere(["ps", "-A", "-ww", "-o", "pid=,ppid=,args="])
  if (table?.success) {
    for (let line of table.stdout.split("\n")) {
      let fields = /^\s*([0-9]+)\s+([0-9]+)\s?(.*)$/.exec(line)
      if (!fields) continue
      let child = Number(fields[1])
      let parent = Number(fields[2])
      if (child === parent || isGuardArgs(fields[3] ?? "")) continue
      children.set(parent, [...(children.get(parent) ?? []), child])
    }
  }
  let tree = [pid]
  for (let i = 0; i < tree.length; i++) {
    for (let child of children.get(tree[i]!) ?? []) if (!tree.includes(child)) tree.push(child)
  }
  return tree
}
