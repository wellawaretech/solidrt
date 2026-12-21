// The bounds of a dev server's orderly stop, shared by the server (a flux
// script, server/main.ts) and its launcher (bun, src/main.ts), and by the
// test that holds both to them (tests/dev-server-shutdown.test.ts). Pure
// numbers, so every runtime imports them.

/** How long a stopping server lets its open connections end by themselves
 * (`server.close({ timeoutMs })`) before it drops them. */
export const SHUTDOWN_DRAIN_MS = 1500

/** The one deadline over a whole stop, from the moment it starts: what is
 * not done by then is cut, the leftover processes are killed, and the
 * server exits with 1. Under the 5 s Windows gives a console process after
 * a close event. */
export const SHUTDOWN_DEADLINE_MS = 4000

/** How long the launcher waits for the server after it relayed a signal,
 * before it kills the server's process tree: the server's own deadline
 * plus room for its reap and exit. */
export const LAUNCHER_EXIT_GRACE_MS = SHUTDOWN_DEADLINE_MS + 2000
