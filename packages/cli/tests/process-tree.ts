// Small process trees for the tests of what stops them (kill-tree.test.ts,
// dev-server-stop.test.ts). Not a test file itself: `sol test` runs only
// `*.test.ts`.
import { env, execPath, pid } from "flux:process"
import { dir, file, rm } from "flux:fs"
import { join } from "flux:path"
import { command, type Child } from "flux:subprocess"

/** How long a tree may take to start, and to be gone once killed. */
export const BOUND_MS = 10000

/** How long a sleeper waits on its timer: past the test, which kills it. */
const SLEEP_MS = 60000

/** How often `until` looks again. */
const POLL_MS = 10

/** A flux process that waits on a timer past the test; with `child`, it
 * starts one more such process (its child, the test's grandchild) first;
 * with `group`, it is spawned as the head of its group. */
export async function sleeper(child: boolean, group = false): Promise<Child> {
  let leaf = `setTimeout(() => {}, ${SLEEP_MS})`
  let script = child
    ? `import { command } from "flux:subprocess"
       let child = command(${JSON.stringify(execPath)}, ["-"], { stdin: ${JSON.stringify(leaf)} }).spawn()
       await child.stdin.close()
       ${leaf}`
    : leaf
  let spawned = command(execPath!, ["-"], { stdin: script, group }).spawn()
  await spawned.stdin.close()
  return spawned
}

/** Whether `holds` came to hold within `boundMs` (default BOUND_MS). */
export async function until(holds: () => boolean, boundMs = BOUND_MS): Promise<boolean> {
  let deadline = Date.now() + boundMs
  while (!holds() && Date.now() < deadline) {
    await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
  }
  return holds()
}

/** How long the member that leaves the tree sleeps, in seconds: past the
 * test, which ends it (its group does, or the cleanup). */
const ORPHAN_SLEEP_S = 30

/** How often `orphanPid` looks for the file again. */
const FILE_POLL_MS = 10

/** A shell command for a grouped child that leaves a member of its group
 * outside its tree: a subshell starts a sleeper, writes its pid to `pidFile`
 * and exits, so the sleeper goes to init; the shell itself sleeps on. */
export function orphanShell(pidFile: string): string {
  return `(sleep ${ORPHAN_SLEEP_S} >/dev/null 2>&1 & echo $! > '${pidFile}'); sleep ${ORPHAN_SLEEP_S}`
}

/** The pid `orphanShell` wrote to `pidFile`, once it is there (BOUND_MS). */
export async function orphanPid(pidFile: string): Promise<number> {
  let deadline = Date.now() + BOUND_MS
  while (Date.now() < deadline) {
    if (await file(pidFile).exists()) {
      let text = (await file(pidFile).text()).trim()
      if (/^[0-9]+$/.test(text)) return Number(text)
    }
    await new Promise<void>((resolve) => setTimeout(resolve, FILE_POLL_MS))
  }
  throw new Error(`No pid in ${pidFile}`)
}

/** Run `body` with a fresh directory named for `name`, removed after. */
export async function withScratch(name: string, body: (scratch: string) => Promise<void>) {
  let scratch = join(env.TMPDIR ?? env.TEMP ?? "/tmp", `cli-${name}-${pid}`)
  await dir(scratch).create()
  try {
    await body(scratch)
  } finally {
    await rm(scratch, { recursive: true, force: true })
  }
}
