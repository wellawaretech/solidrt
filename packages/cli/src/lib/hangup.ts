// Whether this bun process was started with SIGHUP ignored (`nohup`), for the
// launcher (src/main.ts), which then installs no SIGHUP relay: a listener
// would override the ignore, and a hangup would stop a server that was
// started to survive one. bun leaves an inherited ignore in place until a
// listener is added, so this is read before any. Its children start with
// every signal at its default (Bun.spawn), so the launcher starts the server
// with SIGHUP ignored again; the server reads its own start through
// flux:process `ignoredAtStart`.

import { readFileSync } from "node:fs"
import { runIfThere } from "./spawn"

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

/** The mask of the signals this process ignores: Linux reads
 * /proc/self/status; macOS and the BSDs compile a one-shot C probe
 * (ps has no sigignore column on macOS). */
function ignoredMask(): bigint | null {
  if (process.platform === "linux") {
    try {
      let line = /^SigIgn:\s*([0-9a-fA-F]+)\s*$/m.exec(readFileSync("/proc/self/status", "utf8"))
      if (line) return BigInt(`0x${line[1]}`)
    } catch {}
    return null
  }
  // macOS: ps has no sigignore column. A one-shot C probe reads this
  // process's kinfo_proc.kp_proc.p_sigignore through sysctl, which
  // reports the kernel's disposition for any pid -- unaffected by Bun
  // resetting signals in child processes. cc (Xcode CLT) is stock.
  if (process.platform === "darwin") {
    let bin = `/tmp/.srt_sighup_${process.pid}`
    let probe = runIfThere(["sh", "-c",
      `echo '#include <sys/types.h>
#include <sys/sysctl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
int main(int c,char**v){int m[]={CTL_KERN,KERN_PROC,KERN_PROC_PID,atoi(v[1])};struct kinfo_proc p;size_t l=sizeof(p);if(sysctl(m,4,&p,&l,0,0))return 1;puts(p.kp_proc.p_sigignore&(1<<(SIGHUP-1))?"1":"0");return 0;}' | cc -x c - -o ${bin} 2>/dev/null && ${bin} ${process.pid}; r=$?; rm -f ${bin}; exit $r`,
    ])
    if (!probe?.success) return null
    let text = probe.stdout.trim()
    return text === "1" ? SIGHUP_BIT : text === "0" ? 0n : null
  }
  return null
}
