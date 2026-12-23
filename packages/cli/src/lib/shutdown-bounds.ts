// The bounds of a dev server's orderly stop, shared by the server (a flux
// script, server/main.ts) and its launcher (bun, src/main.ts), and by the
// tests that hold both to them (tests/dev-server-*.test.ts); the two tree
// bounds serve the asset stage's stop of its tools too (stage/process.ts).
// Pure numbers, so every runtime imports them.

/** How long a stopping server waits for the simulator to stop the Player: a
 * terminate takes well under a second; a wedged CoreSimulator never answers. */
export const SIMCTL_TERMINATE_TIMEOUT_MS = 1000

/** How long a stopping server, or the asset stage, takes to stop a child's
 * tree (lib/stop-tree.ts): on Unix to freeze it (SIGSTOP, listed again
 * until nothing new appears) before the group kill, for what left the
 * child's group; on Windows the job holds the whole tree and nothing waits.
 * One bound for all the trees of one stop. The reap freezes what it finds
 * within the same bound. */
export const TREE_STOP_MS = 250

/** How long a stopping server waits for the children it killed (the local
 * client, the startup typecheck, with what they started) to be gone, and
 * the asset stage for a tool it killed: a kill on Windows
 * (TerminateJobObject) returns before the processes are torn down, and the
 * reap after must not meet them. */
export const CHILD_EXIT_WAIT_MS = 250

/** How long a stopping server lets its open connections end by themselves
 * (`server.close({ timeoutMs })`) before it drops them. */
export const SHUTDOWN_DRAIN_MS = 1500

/** How long a stopping server waits for its tunnel endpoint to close. */
export const TUNNEL_CLOSE_TIMEOUT_MS = 500

/** The one deadline over a whole stop, from the moment it starts: what is
 * not done by then is cut, the leftover processes are killed, and the
 * server exits with 1. Under the 5 s Windows gives a console process after
 * a close event, and above the stop's bounded steps (STOP_STEPS_MS), so an
 * orderly stop ends by itself. */
export const SHUTDOWN_DEADLINE_MS = 4000

/** The stop's bounded steps in the worst case, one after another: the
 * children's trees and their end, the simulator, the drain, the tunnel,
 * the reap's freeze. What is left of SHUTDOWN_DEADLINE_MS is for the
 * record's removal and the exit. */
export const STOP_STEPS_MS =
  TREE_STOP_MS +
  CHILD_EXIT_WAIT_MS +
  SIMCTL_TERMINATE_TIMEOUT_MS +
  SHUTDOWN_DRAIN_MS +
  TUNNEL_CLOSE_TIMEOUT_MS +
  TREE_STOP_MS

/** How long past the server's own deadline the launcher waits, for the
 * server's reap and exit to land. */
export const LAUNCHER_EXIT_MARGIN_MS = 2000

/** How long the launcher waits for the server after it relayed a signal,
 * before it kills the server's process tree. */
export const LAUNCHER_EXIT_GRACE_MS = SHUTDOWN_DEADLINE_MS + LAUNCHER_EXIT_MARGIN_MS
