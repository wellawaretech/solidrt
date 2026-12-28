// `sol run` ends whole, its local dev client included: after a shutdown over
// the control API, or a SIGTERM to its launcher, the launcher, the server,
// the client and what they started are gone within the stop's bounds. The
// client runs without a display (SDL's offscreen driver) where that driver
// works; on Windows it has no device to render with there (its EGL device
// enumeration is missing), so the client opens a real window, which needs a
// desktop session: a run from a service or an ssh session has none, and the
// client cannot start. It needs a staged dev client (`make client`) beside
// the flux binary. Without one, or on Windows without a desktop, the tests
// say they did not run and why, unless SOLIDRT_REQUIRE_DEV_CLIENT=1 (CI's
// app job) makes that a failure.
import { expect, test } from "flux:test"
import { descendants, execPath, platform } from "flux:process"
import { file } from "flux:fs"
import { dirname, join } from "flux:path"
import {
  BUNDLED,
  cleanUp,
  clientRequired,
  fixture,
  shutdown,
  startServer,
  stopsWhole,
  terminate,
  waitFor,
  type DevServer,
} from "./dev-server-harness.ts"

/** The line a server prints once a client connected. */
const CONNECTED = "[cli] Client connected"

/** The line a server prints when its local client ended (main.ts,
 * watchLocalClient). */
const CLIENT_ENDED = "[cli] Local client "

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

/** Wait for the client to connect: `true` once it did. On Windows a
 * client that ends first had no desktop to open its window in: the test did
 * not run, and says why (a failure when the client is required). */
async function clientConnected(server: DevServer): Promise<boolean> {
  let deadline = Date.now() + CONNECT_MS
  let ended = () => server.output.find((line) => line.includes(CLIENT_ENDED))
  while (!server.output.some((line) => line.includes(CONNECTED))) {
    let end = ended()
    if (end && platform === "win32" && !clientRequired()) {
      console.log(
        `Not run: the dev client could not start (${end}); on Windows it opens a window, which needs a desktop session`,
      )
      return false
    }
    if (end || Date.now() > deadline) await waitFor(server, CONNECTED, 0)
    await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
  }
  return true
}

/** How often the test looks for the client. */
const POLL_MS = 20

/** `sol run <fixture> --project [extra]`, the client offscreen where that
 * works, ready once the client connected, given to `body`; the client's
 * pid is in the server's tree. Cleaned up on every outcome. */
async function withRunServer(
  name: string,
  extra: string[],
  body: (server: DevServer) => Promise<void>,
) {
  let { project, entry } = await fixture()
  let env: Record<string, string> = platform === "win32" ? {} : { SDL_VIDEODRIVER: "offscreen" }
  let server = await startServer(name, ["run", entry, "--project", ...extra], BUNDLED, {
    cwd: project,
    env,
  })
  try {
    if (!(await clientConnected(server))) return
    let names = descendants(server.launcher.pid!).map((d) => d.name)
    expect(names.some((n) => n.startsWith("solidrt-go"))).toBe(true)
    await body(server)
  } finally {
    await cleanUp(server)
  }
}

test("sol run on the LAN stops whole over the control API, its client included", async () => {
  if (!(await haveClient())) return
  await withRunServer("run-lan", ["--lan", "--no-discovery"], async (server) => {
    await stopsWhole(
      server,
      async () => {
        expect(await shutdown(server)).toEqual({ ok: true })
      },
      0,
    )
  })
})

if (platform !== "win32") {
  test("sol run stops whole on SIGTERM to its launcher, its client included", async () => {
    if (!(await haveClient())) return
    await withRunServer("run-term", [], async (server) => {
      await stopsWhole(server, () => terminate(server.launcher.pid!), 0)
    })
  })
}
