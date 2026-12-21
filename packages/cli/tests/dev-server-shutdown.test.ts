// The dev server ends whole: after a shutdown over the control API, or a
// SIGTERM to its launcher or to the server itself, every process it was
// (the launcher, the server, what the server started and what those
// started) is gone within the stop's bounds, with a request in flight
// that would never end by itself among them. The `sol run` cases, which
// need the dev client, are dev-server-run-shutdown.test.ts.
import { expect, test } from "flux:test"
import { descendants, platform } from "flux:process"
import { SHUTDOWN_DRAIN_MS } from "../src/lib/shutdown-bounds.ts"
import {
  BUNDLED,
  cleanUp,
  fixture,
  goneWithin,
  longPoll,
  serverPid,
  shutdown,
  stalledRequest,
  startServer,
  STOP_BOUND_MS,
  terminate,
  tree,
  type DevServer,
  sleep,
} from "./dev-server-harness.ts"

/** How long the test waits for the startup typecheck to start. */
const CHECK_START_MS = 10000

/** How long a request in flight is given to reach the server before the stop. */
const REACH_MS = 200

/** How often the test looks for the typecheck. */
const POLL_MS = 5

/** The status of an answered request. */
const OK = 200

/** The line a server logs for the connections its drain bound cut. */
const DROPPED = "[cli] Shutdown: dropped 1 connection(s)"

/** `sol server <fixture> --file [extra]`, ready once bundled, given to
 * `body`; cleaned up on every outcome. */
async function withFileServer(
  name: string,
  extra: string[],
  body: (server: DevServer) => Promise<void>,
) {
  let { entry } = await fixture()
  let server = await startServer(name, ["server", entry, "--file", ...extra], BUNDLED)
  try {
    await body(server)
  } finally {
    await cleanUp(server)
  }
}

/** Stop `server` with `stop`, then expect every pid it had gone within the
 * bound and the launcher to have exited with `code`. How long the last one
 * took after the stop. */
async function stopsWhole(
  server: DevServer,
  stop: () => Promise<void>,
  code: number,
): Promise<number> {
  let pids = tree(server)
  await stop()
  let took = await goneWithin(pids, STOP_BOUND_MS)
  expect((await server.exited).code).toBe(code)
  return took
}

/** The shutdown over the control API, acked. */
async function acked(server: DevServer) {
  expect(await shutdown(server)).toEqual({ ok: true })
}

test("an idle server stops at once over the control API", async () => {
  await withFileServer("idle", [], async (server) => {
    let took = await stopsWhole(server, () => acked(server), 0)
    expect(took).toBeLessThan(SHUTDOWN_DRAIN_MS)
  })
})

test("an idle server on the LAN stops over the control API", async () => {
  await withFileServer("lan", ["--lan"], async (server) => {
    await stopsWhole(server, () => acked(server), 0)
  })
})

test("a server with a long poll and a stalled request in flight stops within its bounds", async () => {
  await withFileServer("stalled", [], async (server) => {
    let stalled = await stalledRequest(server)
    let poll = longPoll(server)
    await sleep(REACH_MS)
    await stopsWhole(
      server,
      async () => {
        await acked(server)
        // The follower gets its answer rather than a cut connection.
        expect(await poll).toBe(OK)
      },
      0,
    )
    stalled.close()
    expect(server.output.some((line) => line.includes(DROPPED))).toBe(true)
  })
})

test("a server stopped during its startup typecheck takes the typecheck's processes along", async () => {
  await withFileServer("checking", [], async (server) => {
    // The server, and the typecheck it starts once bundled (`sol check`, a
    // bun process that runs tsc): the stop comes while it runs.
    let deadline = Date.now() + CHECK_START_MS
    let below = () => descendants(server.launcher.pid!).length
    while (below() < 2 && Date.now() < deadline) await sleep(POLL_MS)
    expect(below()).toBeGreaterThanOrEqual(2)
    await stopsWhole(server, () => acked(server), 0)
  })
})

if (platform !== "win32") {
  test("SIGTERM to the launcher stops a server with a request in flight", async () => {
    await withFileServer("term-launcher", [], async (server) => {
      let stalled = await stalledRequest(server)
      await sleep(REACH_MS)
      await stopsWhole(server, () => terminate(server.launcher.pid!), 0)
      stalled.close()
    })
  })

  test("SIGTERM to the server stops it and its launcher with a request in flight", async () => {
    await withFileServer("term-server", [], async (server) => {
      let stalled = await stalledRequest(server)
      await sleep(REACH_MS)
      let pid = await serverPid(server)
      await stopsWhole(server, () => terminate(pid), 0)
      stalled.close()
    })
  })
}
