// `sol run` ends whole, its local dev client included: after a shutdown over
// the control API, or a SIGTERM to its launcher, the launcher, the server,
// the client and what they started are gone within the stop's bounds. The
// client runs without a display (SDL's offscreen driver). It needs a staged
// dev client (`make client`) beside the flux binary: without one the tests
// say they did not run, unless SOLIDRT_REQUIRE_DEV_CLIENT=1 (CI's app job)
// makes a missing client a failure.
import { expect, test } from "flux:test"
import { descendants, execPath, platform } from "flux:process"
import { file } from "flux:fs"
import { dirname, join } from "flux:path"
import {
  BUNDLED,
  cleanUp,
  clientRequired,
  fixture,
  goneWithin,
  shutdown,
  startServer,
  STOP_BOUND_MS,
  terminate,
  tree,
  waitFor,
  type DevServer,
} from "./dev-server-harness.ts"

/** The line a server prints once a client connected. */
const CONNECTED = "[cli] Client connected"

/** How long the client may take to start and connect after the bundle. */
const CONNECT_MS = 20000

/** The dev client the server starts: beside the flux binary, as the
 * server finds it. */
function devClient(): string {
  return join(dirname(execPath!), platform === "win32" ? "solidrt-go.exe" : "solidrt-go")
}

/** Whether the dev client is staged; a missing one fails when required. */
async function haveClient(): Promise<boolean> {
  if (await file(devClient()).exists()) return true
  if (clientRequired())
    throw new Error(`No dev client at ${devClient()} (SOLIDRT_REQUIRE_DEV_CLIENT=1)`)
  console.log(`Not run: no dev client at ${devClient()} (make client stages one)`)
  return false
}

/** `sol run <fixture> --project [extra]` with the client offscreen, ready
 * once the client connected, given to `body`; the client's pid is in the
 * server's tree. Cleaned up on every outcome. */
async function withRunServer(
  name: string,
  extra: string[],
  body: (server: DevServer) => Promise<void>,
) {
  let { project, entry } = await fixture()
  let server = await startServer(name, ["run", entry, "--project", ...extra], BUNDLED, {
    cwd: project,
    env: { SDL_VIDEODRIVER: "offscreen" },
  })
  try {
    await waitFor(server, CONNECTED, CONNECT_MS)
    let names = descendants(server.launcher.pid!).map((d) => d.name)
    expect(names.some((n) => n.startsWith("solidrt-go"))).toBe(true)
    await body(server)
  } finally {
    await cleanUp(server)
  }
}

/** Stop `server` with `stop`; every pid it had is gone within the bound and
 * the launcher exited with 0. */
async function stopsWhole(server: DevServer, stop: () => Promise<void>) {
  let pids = tree(server)
  await stop()
  await goneWithin(pids, STOP_BOUND_MS)
  expect((await server.exited).code).toBe(0)
}

test("sol run on the LAN stops whole over the control API, its client included", async () => {
  if (!(await haveClient())) return
  await withRunServer("run-lan", ["--lan"], async (server) => {
    await stopsWhole(server, async () => {
      expect(await shutdown(server)).toEqual({ ok: true })
    })
  })
})

if (platform !== "win32") {
  test("sol run stops whole on SIGTERM to its launcher, its client included", async () => {
    if (!(await haveClient())) return
    await withRunServer("run-term", [], async (server) => {
      await stopsWhole(server, () => terminate(server.launcher.pid!))
    })
  })
}
