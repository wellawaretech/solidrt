// The dev server serves the assets the stage built (server/rebuild.ts): a
// real `sol server` on a copy of fixtures/assets-app (dev-harness.ts). The
// /assets/ route answers with the converted bytes and a 404 for a consumed
// file; a first conversion holds the first push; a changed source serves
// its earlier result while it converts, then the new one; a source fixed
// while its conversion fails converts again; with the watch paused, a
// reload waits for the changed asset; a tool script fixed after a failed
// first conversion rebuilds; a shutdown during a conversion leaves no tool
// running; a pin that cannot be written leaves reload-on-save on, and so
// does a rebuild that throws; a change during a rebuild is logged under its
// own name, and one dropped by a pause during it is not named later. The
// conversion loop's own cases are in dev-convert.test.ts, the rebuild
// queue's in dev-rebuild.test.ts, and when a reload's turn plans again in
// dev-reload-plan.test.ts.
import { expect, test } from "flux:test"
import { dir, file, rm } from "flux:fs"
import { join } from "flux:path"
import { alive } from "flux:process"
import { DATA_DIR, withProject } from "./assets-harness.ts"
import {
  BUNDLED,
  CHANGED,
  get,
  lineCount,
  lineIndex,
  NOT_FOUND,
  OUTPUT_TRAIL_MS,
  save,
  sleep,
  SLOW_MS,
  startServer,
  stateOf,
  stop,
  until,
  untilGone,
  withServer,
} from "./dev-harness.ts"

/** How long the paused-name case gives the watch to see a change it then
 * holds: a watch event arrives in milliseconds. */
const WATCH_SEEN_MS = 500


test("the first push waits for a first conversion, then the route serves what was built", async () => {
  await withServer(
    "dev-first",
    (solidrt) => {
      solidrt.assets.files[1].options.consume = true
    },
    async (server) => {
      await until(server, "first conversion", () => lineIndex(server, "before the first run") >= 0)
      // Held: nothing is served before the first push.
      expect((await get(server, "/assets/plain.bin")).status).toBe(NOT_FOUND)
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      expect(lineIndex(server, "assets/sub/c.rev: run") < lineIndex(server, BUNDLED)).toBe(true)
      expect(await get(server, "/assets/sub/c.rev")).toEqual({ status: 200, text: "string\n" })
      expect(await get(server, "/assets/a.txt")).toEqual({ status: 200, text: "ALPHA\nPART\n" })
      expect(await get(server, "/assets/plain.bin")).toEqual({ status: 200, text: "plain bytes\n" })
      // Consumed: not served. A production-only tool does not run in dev.
      expect((await get(server, "/assets/part.inc")).status).toBe(NOT_FOUND)
      expect(await stateOf(server, "assets/part.inc")).toBe("consumed")
      expect((await get(server, "/assets/shader.glsl")).text).toContain("/* white */")
    },
  )
})

test("a changed source serves its earlier result while it converts, then the new one", async () => {
  await withServer(
    "dev-change",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      await save(server, project, "assets/sub/c.rev", "olleh\n")
      await until(server, "a background conversion", async () => (await stateOf(server, "assets/sub/c.rev")) === "converting")
      expect(await get(server, "/assets/sub/c.rev")).toEqual({ status: 200, text: "string\n" })
      await until(server, "the new result", async () => (await get(server, "/assets/sub/c.rev")).text === "hello\n")
      expect(await stateOf(server, "assets/sub/c.rev")).toBe("fresh")
    },
  )
})

test("a source fixed while its conversion fails converts again when the batch ends", async () => {
  await withServer(
    "dev-refix",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let reads = lineCount(server, "assets/sub/c.rev: read")
      await save(server, project, "assets/sub/c.rev", "fail\n")
      // The tool read "fail" and waits; the fix lands while it runs.
      await until(server, "the failing run's read", () => lineCount(server, "assets/sub/c.rev: read") > reads)
      await save(server, project, "assets/sub/c.rev", "olleh\n")
      await until(server, "the fixed result", async () => (await get(server, "/assets/sub/c.rev")).text === "hello\n")
      let again = "assets/sub/c.rev: assets/sub/c.rev changed while it converted, so it converts again"
      await until(server, "the conversion again", () => lineIndex(server, again) >= 0)
      expect(await stateOf(server, "assets/sub/c.rev")).toBe("fresh")
    },
  )
})

test("with reload-on-save paused, a reload waits for the changed asset and pushes it", async () => {
  await withServer(
    "dev-paused",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let paused = await fetch(`http://127.0.0.1:${server.port}/__control__/watch?active=false`, { method: "POST" })
      expect(paused.status).toBe(200)
      await file(join(project, "assets/sub/c.rev")).write("olleh\n")
      let reload = await fetch(`http://127.0.0.1:${server.port}/__control__/reload`, { method: "POST" })
      expect(reload.status).toBe(200)
      // Answered once the push carries the new result.
      expect(await get(server, "/assets/sub/c.rev")).toEqual({ status: 200, text: "hello\n" })
      expect(await stateOf(server, "assets/sub/c.rev")).toBe("fresh")
      await sleep(OUTPUT_TRAIL_MS)
      expect(lineIndex(server, CHANGED)).toBe(-1)
    },
  )
})

test("a tool script fixed after a failed first conversion rebuilds", async () => {
  await withProject("dev-fix-tool", async (project) => {
    let script = join(project, "scripts/rev.flux.ts")
    let good = await file(script).text()
    await file(script).write('import { exit } from "flux:process"\nconsole.error("rev is broken")\nexit(1)\n')
    let server = await startServer(project)
    try {
      await until(server, "a failed first conversion", () => lineIndex(server, "rev is broken") >= 0)
      await until(server, "reload on save", () => lineIndex(server, BUNDLED) >= 0)
      await save(server, project, "scripts/rev.flux.ts", good)
      await until(server, "the fixed tool's result", async () => (await get(server, "/assets/sub/c.rev")).text === "string\n")
    } finally {
      await stop(server)
      await rm(server.home, { recursive: true, force: true })
    }
  })
})

test("a shutdown during a conversion leaves no tool running", async () => {
  await withServer(
    "dev-stop",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let pids = () => server.output.filter((line) => line.includes("assets/sub/c.rev: pid ")).map((line) => Number(line.slice(line.lastIndexOf(" ") + 1)))
      await save(server, project, "assets/sub/c.rev", "olleh\n")
      await until(server, "a second tool run", () => pids().length === 2)
      let tool = pids()[1]!
      expect(alive(tool)).toBe(true)
      await stop(server)
      await untilGone(server, "The tool", tool)
    },
  )
})

test("a pin that cannot be written warns, and reload-on-save stays on", async () => {
  await withServer(
    "dev-pin-fails",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      // A file where the pins' folder goes: every pin write fails.
      let pins = join(project, DATA_DIR, "assets", "pins")
      await rm(pins, { recursive: true, force: true })
      await file(pins).write("")
      await save(server, project, "assets/b.txt", "bravo\n")
      await until(server, "the new result", async () => (await get(server, "/assets/b.txt")).text === "BRAVO\n")
      await until(server, "the pin's warning", () => lineIndex(server, "[cli] Pinning the served assets failed") >= 0)
      await save(server, project, "assets/b.txt", "brave\n")
      await until(server, "the next result", async () => (await get(server, "/assets/b.txt")).text === "BRAVE\n")
    },
  )
})

test("a change made while a rebuild runs is logged under its own name", async () => {
  await withServer(
    "dev-change-name",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      // Neither converts in dev: plain.bin has no tool, shader.glsl's runs
      // in production flows only.
      await save(server, project, "assets/plain.bin", "other bytes\n")
      let changes = lineCount(server, CHANGED)
      await file(join(project, "assets/shader.glsl")).write("void main() {}\n")
      await until(server, "the next change detected", () => lineCount(server, CHANGED) > changes)
      let line = server.output.filter((text) => text.includes(CHANGED))[changes]!
      expect(line).toContain("assets/shader.glsl")
      expect(line).not.toContain("assets/plain.bin")
    },
  )
})

test("a rebuild that throws is a failed one, and reload-on-save stays on", async () => {
  await withServer(
    "dev-rebuild-throws",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      // A folder where a rebuild writes the built tree's list: the write
      // throws.
      let list = join(project, DATA_DIR, "assets", "built.json")
      await file(list).remove()
      await dir(list).create()
      await save(server, project, "assets/plain.bin", "other bytes\n")
      await until(server, "the rebuild that threw", () => lineIndex(server, "[cli] Rebuild failed:") >= 0)
      await rm(list, { recursive: true, force: true })
      await save(server, project, "assets/b.txt", "bravo\n")
      await until(server, "the next result", async () => (await get(server, "/assets/b.txt")).text === "BRAVO\n")
    },
  )
})

test("a change a pause during a rebuild dropped is not named by a later change", async () => {
  await withServer(
    "dev-paused-name",
    (solidrt) => {
      // A new h.txt holds its push for SLOW_MS; b.txt matches as well (a
      // rule's pattern must match a file).
      solidrt.assets.files.splice(1, 0, { match: "assets/[bh].txt", tool: "./scripts/upper.ts", options: { waitMs: SLOW_MS } })
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let reads = lineCount(server, "assets/h.txt: read")
      await save(server, project, "assets/h.txt", "hotel\n")
      await until(server, "the held conversion's read", () => lineCount(server, "assets/h.txt: read") > reads)
      // Seen while the rebuild runs, then dropped by the pause.
      await file(join(project, "assets/plain.bin")).write("other bytes\n")
      await sleep(WATCH_SEEN_MS)
      let paused = await fetch(`http://127.0.0.1:${server.port}/__control__/watch?active=false`, { method: "POST" })
      expect(paused.status).toBe(200)
      await until(server, "the held push", async () => (await get(server, "/assets/h.txt")).text === "HOTEL\n")
      let resumed = await fetch(`http://127.0.0.1:${server.port}/__control__/watch?active=true`, { method: "POST" })
      expect(resumed.status).toBe(200)
      let changes = lineCount(server, CHANGED)
      await file(join(project, "assets/shader.glsl")).write("void main() {}\n")
      await until(server, "the next change detected", () => lineCount(server, CHANGED) > changes)
      let line = server.output.filter((text) => text.includes(CHANGED))[changes]!
      expect(line).toContain("assets/shader.glsl")
      expect(line).not.toContain("assets/plain.bin")
    },
  )
})
