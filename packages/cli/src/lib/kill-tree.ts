// Kill a process and every process below it, from bun (the launcher, when
// the dev server did not exit within its grace). Playwright's two forms:
// `taskkill /T /F` on Windows, which walks the parent links itself; a
// `ps -A -o pid=,ppid=` walk and SIGKILL to each elsewhere. The flux dev
// server kills its own leftovers through flux:process `descendants`; this
// is the launcher's last resort for a server that could not.

import { runIfThere } from "./spawn"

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
 * process table; `pid` alone when the table cannot be read (no `ps`). */
function treeOf(pid: number): number[] {
  let children = new Map<number, number[]>()
  let table = runIfThere(["ps", "-A", "-o", "pid=,ppid="])
  if (table?.success) {
    for (let line of table.stdout.split("\n")) {
      let [child, parent] = line.trim().split(/\s+/).map(Number)
      if (
        child === undefined ||
        parent === undefined ||
        !Number.isInteger(child) ||
        !Number.isInteger(parent)
      )
        continue
      if (child === parent) continue
      children.set(parent, [...(children.get(parent) ?? []), child])
    }
  }
  let tree = [pid]
  for (let i = 0; i < tree.length; i++) {
    for (let child of children.get(tree[i]!) ?? []) if (!tree.includes(child)) tree.push(child)
  }
  return tree
}
