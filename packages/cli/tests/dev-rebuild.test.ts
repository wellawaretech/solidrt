// The dev server's rebuild queue (server/rebuild.ts): a real `sol server`
// on a copy of fixtures/assets-app (dev-harness.ts). A reload asked for
// while a save's rebuild holds pushes after it, and the last push carries
// the newest bytes; a save while a reload converts pushes the earlier
// result without waiting for those conversions, and the reload's push
// after it carries the new one; a shutdown with reloads queued answers them
// with the shutdown and runs no bundle for each; a kept result whose
// rerun fails the same way is logged once; a source the background
// failed while a reload's loop ran keeps its own error when that loop ends
// at its last batch. When a reload's turn plans again is in
// dev-reload-plan.test.ts.
import { expect, test } from "flux:test"
import { file } from "flux:fs"
import { join } from "flux:path"
import { sha256Hex } from "@solidrt/core/convert"
import { SHUTDOWN_DEADLINE_MS } from "../src/lib/shutdown-bounds.ts"
import {
  assetOf,
  BUNDLED,
  type DevServer,
  get,
  lineCount,
  lineIndex,
  OUTPUT_TRAIL_MS,
  save,
  sleep,
  SLOW_MS,
  stateOf,
  until,
  withServer,
} from "./dev-harness.ts"

const UPPER = "./scripts/upper.ts"
/** How long the held first conversion of the rebuild-order case waits after
 * it read: far past a reload's conversion and bundle, so without the queue
 * the reload pushes first. */
const HOLD_MS = 2 * SLOW_MS
/** How long the rebuild-order case watches the pushes after the reload: the
 * watcher's rebuild and the background's push after it. */
const PUSHES_SETTLE_MS = 3000
/** How long the reload's conversion of the save-during-reload case waits
 * after it read, and how long the save's push may take meanwhile: a
 * bundle's time (under a second) with room for a loaded machine, far below
 * the conversion it must not wait for. */
const RELOAD_TOOL_MS = 6000
const SAVE_PUSH_MS = 3000
/** How many reloads the shutdown case queues, and how long it gives them
 * to reach the queue. The server ends within its stop's own deadline
 * (SHUTDOWN_DEADLINE_MS, the drain of the open connections inside it);
 * that no reload ran a bundle of its own is what the answers say. */
const RELOADS = 6
const QUEUE_MS = 300
const SHUTDOWN_END_MS = SHUTDOWN_DEADLINE_MS
// The flag file whose presence fails b.txt's conversion (the fixture tool's
// `failWhile`), outside assets/ and outside the watch.
const FLAG = "fail.flag"
const KEPT_FAILED = "[cli] Converting assets/b.txt failed; the app keeps the earlier result"
// The file whose presence holds c.rev's conversion (the fixture tool's
// `holdWhile`), outside assets/ and outside the watch.
const HOLD = "hold.flag"

// A path's entry of each push's manifest, as a client receives them.
type Manifest = { assets?: { path: string; sha256: string }[] }
function pushesOf(socket: WebSocket, path: string, into: (string | null)[], at: number[] = []) {
  socket.addEventListener("message", (event) => {
    let message = JSON.parse(String(event.data))
    if (message.type !== "reload") return
    let manifest: Manifest | null = typeof message.manifest === "string" ? JSON.parse(message.manifest) : null
    into.push(manifest?.assets?.find((asset) => asset.path === path)?.sha256 ?? null)
    at.push(Date.now())
  })
}

/** The push a client that connects now gets first: the one the server has
 * latched, its manifest's entry for `path`. */
async function latchedPush(server: DevServer, path: string): Promise<string | null> {
  let latched: (string | null)[] = []
  let socket = new WebSocket(`ws://127.0.0.1:${server.port}`)
  pushesOf(socket, path, latched)
  try {
    await until(server, "the latched push", () => latched.length > 0)
    return latched[0]!
  } finally {
    socket.close()
  }
}

/** Wait until `socket` has everything the server sent it before it handled
 * a request made now. An HTTP answer and the pushes come over connections
 * of their own, which keep no order between them (on Windows the answer
 * often lands first), so a push the server sent before it answered can
 * still be on its way. An unmute, which changes nothing on an unmuted
 * server, goes out to every client on the same socket after what the
 * server sent it earlier: once it arrives, those pushes are in. `socket`
 * must be a client already (it has had a push): one still connecting gets
 * no unmute, and the wait runs to the test's time. */
async function fence(server: DevServer, socket: WebSocket) {
  let arrived = false
  let onMessage = (event: MessageEvent) => {
    if (JSON.parse(String(event.data)).type === "mute") arrived = true
  }
  socket.addEventListener("message", onMessage)
  try {
    expect((await post(server.port, "/__control__/mute?active=false")).status).toBe(200)
    await until(server, "the fence", () => arrived)
  } finally {
    socket.removeEventListener("message", onMessage)
  }
}

async function post(port: number, path: string): Promise<{ status: number; text: string }> {
  return fetch(`http://127.0.0.1:${port}${path}`, { method: "POST" }).then(
    async (response) => ({ status: response.status, text: await response.text() }),
    (e) => ({ status: 0, text: String(e) }),
  )
}

test("a reload asked for while a save's rebuild holds pushes after it, and the last push carries the newest bytes", async () => {
  await withServer(
    "dev-queue",
    (solidrt) => {
      // A rule's pattern must match a file: a.txt's own rule, after it,
      // still binds a.txt.
      solidrt.assets.files.splice(1, 0, { match: "assets/[ac].txt", tool: UPPER, options: { waitMs: HOLD_MS } })
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let earlier = await sha256Hex("BETA\n")
      let newest = await sha256Hex("BRAVO\n")
      let pushes: (string | null)[] = []
      let socket = new WebSocket(`ws://127.0.0.1:${server.port}`)
      pushesOf(socket, "assets/b.txt", pushes)
      try {
        await until(server, "the latched push", () => pushes.length === 1)
        expect(pushes[0]).toBe(earlier)
        // The save's push holds for c.txt's first conversion, which waits
        // after it read. b.txt changes after the save's plan, and c.txt
        // goes, so the reload converts b.txt and then waits for nothing but
        // the save's rebuild.
        let reads = lineCount(server, "assets/c.txt: read")
        await save(server, project, "assets/c.txt", "charlie\n")
        await until(server, "the held conversion's read", () => lineCount(server, "assets/c.txt: read") > reads)
        await file(join(project, "assets/b.txt")).write("bravo\n")
        await file(join(project, "assets/c.txt")).remove()
        let reload = await fetch(`http://127.0.0.1:${server.port}/__control__/reload`, { method: "POST" })
        expect(reload.status).toBe(200)
        await fence(server, socket)
        // The reload converted b.txt before it took its place in the queue,
        // so the save's push, planned once its hold ended, carries it
        // already; the reload's push comes after the save's, and before it
        // answered.
        expect(pushes.length >= 3).toBe(true)
        expect(pushes[1]).toBe(newest)
        expect(pushes[2]).toBe(newest)
        // What follows (the watcher's rebuild of the later changes, the
        // background's push) never goes back to the earlier result, and
        // the latched push serves the newest bytes.
        await sleep(PUSHES_SETTLE_MS)
        expect(pushes.slice(pushes.indexOf(newest)).every((hash) => hash === newest)).toBe(true)
        expect(await get(server, "/assets/b.txt")).toEqual({ status: 200, text: "BRAVO\n" })
        expect(await latchedPush(server, "assets/b.txt")).toBe(newest)
      } finally {
        socket.close()
      }
    },
  )
})

test("a save while a reload converts pushes the earlier result at once, and the reload's push after it carries the new one", async () => {
  await withServer(
    "dev-save-during-reload",
    (solidrt) => {
      solidrt.assets.files.splice(1, 0, { match: "assets/b.txt", tool: UPPER, options: { waitMs: RELOAD_TOOL_MS } })
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let earlier = await sha256Hex("BETA\n")
      let newest = await sha256Hex("BRAVO\n")
      let pushes: (string | null)[] = []
      let times: number[] = []
      let socket = new WebSocket(`ws://127.0.0.1:${server.port}`)
      pushesOf(socket, "assets/b.txt", pushes, times)
      try {
        await until(server, "the latched push", () => pushes.length === 1)
        // Only the reload sees b.txt's change: it converts it, RELOAD_TOOL_MS
        // after the tool read it.
        expect((await post(server.port, "/__control__/watch?active=false")).status).toBe(200)
        let reads = lineCount(server, "assets/b.txt: read")
        await file(join(project, "assets/b.txt")).write("bravo\n")
        let reload = post(server.port, "/__control__/reload")
        await until(server, "the reload's conversion's read", () => lineCount(server, "assets/b.txt: read") > reads)
        expect((await post(server.port, "/__control__/watch?active=true")).status).toBe(200)
        // A code change meanwhile: its push carries the earlier result and
        // waits for no conversion.
        let before = pushes.length
        let saved = Date.now()
        await save(server, project, "src/index.tsx", `${await file(join(project, "src/index.tsx")).text()}\n`)
        await until(server, "the save's push", () => pushes.length > before, SAVE_PUSH_MS)
        expect(times[before]! - saved < SAVE_PUSH_MS).toBe(true)
        expect(pushes[before]).toBe(earlier)
        // The reload answers once its own push, after the save's, carries
        // the converted bytes; no push goes back to the earlier ones.
        expect((await reload).status).toBe(200)
        await fence(server, socket)
        expect(pushes.at(-1)).toBe(newest)
        expect(pushes.slice(pushes.indexOf(newest)).every((hash) => hash === newest)).toBe(true)
        expect(await get(server, "/assets/b.txt")).toEqual({ status: 200, text: "BRAVO\n" })
      } finally {
        socket.close()
      }
    },
  )
})

test("a shutdown with reloads queued answers them with the shutdown and runs no bundle for each", async () => {
  await withServer(
    "dev-shutdown-queue",
    () => {},
    async (server) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      // Nothing to convert: each reload takes its place in the queue at
      // once, and each would run a bundle of its own.
      let reloads = Array.from({ length: RELOADS }, () => post(server.port, "/__control__/reload"))
      await sleep(QUEUE_MS)
      let asked = Date.now()
      expect((await post(server.port, "/__control__/shutdown")).status).toBe(200)
      let answers = await Promise.all(reloads)
      await until(server, "the server's end", () => server.ended, SHUTDOWN_END_MS)
      expect(Date.now() - asked < SHUTDOWN_END_MS).toBe(true)
      // The one bundling at the shutdown may still have pushed.
      let shutDown = answers.filter((answer) => answer.status === 503 && answer.text.includes("The server is shutting down"))
      expect(shutDown.length >= RELOADS - 1).toBe(true)
      expect(answers.every((answer) => answer.status === 503 || answer.status === 200)).toBe(true)
    },
  )
})

test("a kept result whose rerun fails the same way is logged once, and again after a change", async () => {
  await withServer(
    "dev-kept-once",
    (solidrt) => {
      solidrt.assets.files[0].options = { failWhile: FLAG }
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      await file(join(project, FLAG)).write("")
      await save(server, project, "assets/b.txt", "bravo\n")
      await until(server, "the failure logged", () => lineCount(server, KEPT_FAILED) === 1)
      expect(await stateOf(server, "assets/b.txt")).toBe("failed")
      // The reload runs it again, and it fails the same way.
      let runs = lineCount(server, "assets/b.txt: run")
      expect((await post(server.port, "/__control__/reload")).status).toBe(200)
      let rerun = () => lineCount(server, "assets/b.txt: run") === runs + 1
      await until(server, "the rerun", rerun)
      // The failure goes to stderr, a pipe of its own: a second message
      // logged before the answer is in once that pipe had its time.
      await sleep(OUTPUT_TRAIL_MS)
      expect(lineCount(server, "assets/b.txt: run")).toBe(runs + 1)
      expect(lineCount(server, KEPT_FAILED)).toBe(1)
      // A change to it is a new outcome.
      await save(server, project, "assets/b.txt", "brave\n")
      await until(server, "the next failure logged", () => lineCount(server, KEPT_FAILED) === 2)
    },
  )
})

test("a source the background failed while a reload's loop ran keeps its own error when that loop ends at its last batch", async () => {
  await withServer(
    "dev-ceiling-kept",
    (solidrt) => {
      solidrt.assets.files[0].options = { failWhile: FLAG }
      solidrt.assets.files[2].options = { holdWhile: HOLD }
      solidrt.assets.maxBatches = 1
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      await file(join(project, HOLD)).write("")
      await file(join(project, FLAG)).write("")
      // Only the reload sees c.rev's change: its loop's first batch converts
      // it, held until the test lets it end.
      expect((await post(server.port, "/__control__/watch?active=false")).status).toBe(200)
      let reads = lineCount(server, "assets/sub/c.rev: read")
      await file(join(project, "assets/sub/c.rev")).write("dlrow\n")
      let reload = post(server.port, "/__control__/reload")
      await until(server, "the reload's conversion's read", () => lineCount(server, "assets/sub/c.rev: read") > reads)
      expect((await post(server.port, "/__control__/watch?active=true")).status).toBe(200)
      // Meanwhile a save's push starts the background loop, which fails
      // b.txt: fresh when the reload's loop planned, failed when it plans
      // again.
      await save(server, project, "assets/b.txt", "bravo\n")
      await until(server, "the background's failure", () => lineCount(server, KEPT_FAILED) === 1)
      // The reload's second batch would take b.txt (failed, not run in its
      // loop yet), past maxBatches 1: the loop ends, and b.txt keeps the
      // tool's error, not the loop's.
      await file(join(project, HOLD)).remove()
      expect((await reload).status).toBe(200)
      let kept = await assetOf(server, "assets/b.txt")
      expect(kept?.state).toBe("failed")
      expect(kept?.error).toContain("upper: fails on purpose")
      expect(kept?.error?.includes("the conversion loop ended")).toBe(false)
      expect(await get(server, "/assets/sub/c.rev")).toEqual({ status: 200, text: "world\n" })
    },
  )
})
