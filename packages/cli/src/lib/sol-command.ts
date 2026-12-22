// The command that runs sol under bun, for the flux programs that call back
// into it: the dev server (`sol bundle --json`, `sol check`) and the asset
// stage (`sol assets --prepare`). Pure, so both take it with their own
// environment and path join (flux:process, flux:path), and a failure is the
// caller's to report: the server ends its launch, the stage fails a plan.
//
// SOLIDRT_CLI is the @solidrt/cli package root (sol sets it; a checkout's is
// SOLIDRT_HOME/packages/cli) and SOLIDRT_BUN the bun to use (sol's own; else
// PATH).

/** The variables the command is found by. */
export type SolEnv = { SOLIDRT_CLI?: string; SOLIDRT_HOME?: string; SOLIDRT_BUN?: string }

/** What a caller says when there is no command. */
export const NO_SOL_COMMAND = "Could not find sol: set SOLIDRT_CLI to the @solidrt/cli package root, or SOLIDRT_HOME to a SolidRT checkout."

/** The sol command prefix, `[bun, <cli>/bin/sol]`, or null when neither
 * variable names the CLI. */
export function solCommandOf(env: SolEnv, join: (...parts: string[]) => string): string[] | null {
  let cli = env.SOLIDRT_CLI ?? (env.SOLIDRT_HOME ? join(env.SOLIDRT_HOME, "packages", "cli") : undefined)
  if (!cli) return null
  return [env.SOLIDRT_BUN ?? "bun", join(cli, "bin", "sol")]
}
