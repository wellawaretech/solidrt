// Whether this bun process was started with SIGHUP ignored (`nohup`), for the
// launcher (src/main.ts), which then installs no SIGHUP relay: a listener
// would override the ignore, and a hangup would stop a server that was
// started to survive one. bun leaves an inherited ignore in place until a
// listener is added, so this is read before any. Its children start with
// every signal at its default (Bun.spawn), so the launcher starts the server
// with SIGHUP ignored again; the server reads its own start through
// flux:process `ignoredAtStart`.

import { readFileSync } from "node:fs"

/** SIGHUP is signal 1: bit 0 of a signal mask. */
const SIGHUP_BIT = 1n

/** Whether SIGHUP is ignored now, which before any listener is how the
 * process was started; `null` when the platform cannot say (Windows, or a
 * mask that cannot be read). */
export function hangupIgnored(): boolean | null {
  if (process.platform === "win32") return null
  let mask = ignoredMask()
  return mask === null ? null : (mask & SIGHUP_BIT) !== 0n
}

/** The mask of the signals this process ignores: Linux's
 * /proc/self/status, else `ps` (the BSDs and macOS name the column
 * `sigignore`, as procps does as an alias). */
function ignoredMask(): bigint | null {
  if (process.platform === "linux") {
    try {
      let line = /^SigIgn:\s*([0-9a-fA-F]+)\s*$/m.exec(readFileSync("/proc/self/status", "utf8"))
      if (line) return BigInt(`0x${line[1]}`)
    } catch {}
  }
  let ps = Bun.spawnSync(["ps", "-o", "sigignore=", "-p", String(process.pid)], {
    stdout: "pipe",
    stderr: "ignore",
  })
  if (!ps.success) return null
  let text = ps.stdout.toString().trim().replace(/^0x/i, "")
  return /^[0-9a-fA-F]+$/.test(text) ? BigInt(`0x${text}`) : null
}
