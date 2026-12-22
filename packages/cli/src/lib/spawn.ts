// A synchronous run of a command the caller can do without: git for the
// version, ps for a signal mask or the process table. Bun.spawnSync throws
// (ENOENT) when the command is not on PATH, which would skip the caller's
// fallback; this answers `null` instead, as for a run that failed.

/** Run `cmd` to its end: whether it succeeded and its output as text, or
 * `null` when the command could not start (not on PATH). */
export function runIfThere(
  cmd: string[],
  options: { cwd?: string } = {},
): { success: boolean; stdout: string } | null {
  try {
    let result = Bun.spawnSync(cmd, { cwd: options.cwd, stdout: "pipe", stderr: "ignore" })
    return { success: result.success, stdout: result.stdout.toString() }
  } catch {
    return null
  }
}
