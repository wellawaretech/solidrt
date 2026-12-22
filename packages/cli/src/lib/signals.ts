// The signals a sol process stops on, and the exit status of a process one
// of them ended, as a shell reports it: 128 and the signal's number. Shared
// by the bun flows (lib/assets.ts) and the stage script they run
// (stage/main.ts); pure, so each host takes it.

/** The signals sol's processes stop on, with their numbers. */
export const STOP_SIGNALS = { SIGINT: 2, SIGTERM: 15 } as const

export type StopSignal = keyof typeof STOP_SIGNALS

// What a shell adds to a signal's number for the exit status.
const SIGNAL_EXIT_BASE = 128

/** The exit status of a process `signal` ended. */
export function signalExitCode(signal: StopSignal): number {
  return SIGNAL_EXIT_BASE + STOP_SIGNALS[signal]
}
