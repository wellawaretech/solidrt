// Small process trees for the tests of what stops them (kill-tree.test.ts,
// dev-server-stop.test.ts). Not a test file itself: `sol test` runs only
// `*.test.ts`.
import { execPath } from "flux:process"
import { command, type Child } from "flux:subprocess"

/** How long a tree may take to start, and to be gone once killed. */
export const BOUND_MS = 10000

/** How long a sleeper waits on its timer: past the test, which kills it. */
const SLEEP_MS = 60000

/** How often `until` looks again. */
const POLL_MS = 10

/** A flux process that waits on a timer past the test; with `child`, it
 * starts one more such process (its child, the test's grandchild) first. */
export async function sleeper(child: boolean): Promise<Child> {
  let leaf = `setTimeout(() => {}, ${SLEEP_MS})`
  let script = child
    ? `import { command } from "flux:subprocess"
       let child = command(${JSON.stringify(execPath)}, ["-"], { stdin: ${JSON.stringify(leaf)} }).spawn()
       await child.stdin.close()
       ${leaf}`
    : leaf
  let spawned = command(execPath!, ["-"], { stdin: script }).spawn()
  await spawned.stdin.close()
  return spawned
}

/** Whether `holds` came to hold within BOUND_MS. */
export async function until(holds: () => boolean): Promise<boolean> {
  let deadline = Date.now() + BOUND_MS
  while (!holds() && Date.now() < deadline) {
    await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
  }
  return holds()
}
