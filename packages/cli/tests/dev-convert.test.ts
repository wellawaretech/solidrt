// The dev server's conversion loop (server/rebuild.ts, the stage's settle):
// a real `sol server` on a copy of fixtures/assets-app (dev-harness.ts). A
// tool that writes a file it reads runs a bounded number of times and its
// source reads unsettled, with the earlier result served; an input saved
// through every run of a conversion leaves it unsettled, and a later save
// converts it; tools that write each other's sources stop once one of them
// converted MAX_SETTLE_CONVERSIONS times in the loop, unsettled, and a
// reload runs them again; a tool that writes a new source on every run
// stops after MAX_SETTLE_BATCHES batches, and the push fails naming the
// ceiling; a source saved once converts once, though a
// reload converted it while the save's own push was bundling (each loop
// makes its own first plan); a reload that
// arrives while an older save converts pushes the current bytes; a prune a
// running conversion kept from it runs after a later push; a failed first
// conversion converts again once a file it may have read changes, and not
// before; and a server whose test process is gone is ended by its reaper.
import { expect, test } from "flux:test"
import { dir, file, rm } from "flux:fs"
import { join } from "flux:path"
import { pid } from "flux:process"
import { command } from "flux:subprocess"
import { sha256Hex } from "@solidrt/core/convert"
import { CONVERT_ATTEMPTS } from "../src/stage/stage.ts"
import { MAX_SETTLE_BATCHES, MAX_SETTLE_CONVERSIONS } from "../src/stage/rules.ts"
import { DATA_DIR, editConfig, withProject } from "./assets-harness.ts"
import {
  assetOf,
  BUNDLED,
  CHANGED,
  get,
  lineCount,
  lineIndex,
  OUTPUT_TRAIL_MS,
  save,
  serverPid,
  sleep,
  SLOW_MS,
  startServer,
  stateOf,
  stop,
  until,
  untilGone,
  withServer,
} from "./dev-harness.ts"

/** How long the touching tool's source is watched after it settled: many
 * times a run of that tool, which takes milliseconds. */
const QUIET_MS = 3000
/** How long the a.txt tool of the saved-through case waits after it read,
 * and how often the test saves its input meanwhile. */
const SAVED_TOOL_MS = 400
const SAVE_EVERY_MS = 150
/** How long the stand-in for the test process lives unless killed. */
const STAND_IN_MS = 60000

test("a tool that writes a file it reads runs a bounded number of times, and its source reads unsettled", async () => {
  await withServer(
    "dev-touch",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let runs = () => lineCount(server, "assets/a.txt: run")
      let before = runs()
      // Each run appends to part.inc, which the watch sees as a change.
      await editConfig(project, (solidrt) => {
        solidrt.assets.files[1].options.grow = true
      })
      await until(server, "the source unsettled", async () => (await stateOf(server, "assets/a.txt")) === "unsettled")
      await sleep(QUIET_MS)
      expect(runs() - before).toBe(CONVERT_ATTEMPTS)
      expect((await assetOf(server, "assets/a.txt"))?.error).toContain("assets/part.inc kept changing while it converted")
      expect(await get(server, "/assets/a.txt")).toEqual({ status: 200, text: "ALPHA\nPART\n" })
    },
  )
})

test("an input saved through every run of a conversion leaves it unsettled, and a later save converts it", async () => {
  await withServer(
    "dev-saved-through",
    (solidrt) => {
      solidrt.assets.files[1].options.waitMs = SAVED_TOOL_MS
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let reads = lineCount(server, "assets/a.txt: read")
      await save(server, project, "assets/part.inc", "save 0\n")
      await until(server, "the conversion's read", () => lineCount(server, "assets/a.txt: read") > reads)
      // A save in every run, the last of them in the last run.
      for (let n = 1; (await stateOf(server, "assets/a.txt")) !== "unsettled"; n++) {
        if (n * SAVE_EVERY_MS > SAVED_TOOL_MS * CONVERT_ATTEMPTS * 4) throw new Error(`Never unsettled:\n${server.output.join("\n")}`)
        await file(join(project, "assets/part.inc")).write(`save ${n}\n`)
        await sleep(SAVE_EVERY_MS)
      }
      expect((await assetOf(server, "assets/a.txt"))?.error).toContain("assets/part.inc kept changing while it converted")
      await save(server, project, "assets/part.inc", "piece\n")
      await until(server, "the later save's result", async () => (await get(server, "/assets/a.txt")).text === "ALPHA\nPIECE\n")
      expect(await stateOf(server, "assets/a.txt")).toBe("fresh")
    },
  )
})

test("tools that write each other's sources stop once one converted its limit of times, unsettled, and a reload runs them again", async () => {
  await withServer(
    "dev-each-other",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let runsOf = (path: string) => lineCount(server, `${path}: run`)
      let runs = () => runsOf("assets/sub/c.rev") + runsOf("assets/sub/d.rev")
      // Two flux sources, so their runs never overlap: c.rev's run changes
      // d.rev, d.rev's changes c.rev. Each run holds still; each makes the
      // other stale, until one of them converted its limit of times.
      await save(server, project, "assets/sub/d.rev", "d\n")
      await until(server, "d.rev converted", async () => (await stateOf(server, "assets/sub/d.rev")) === "fresh")
      let before = { c: runsOf("assets/sub/c.rev"), d: runsOf("assets/sub/d.rev") }
      await editConfig(project, (solidrt) => {
        solidrt.assets.files[2].options = {}
        solidrt.assets.files.push({ match: "assets/sub/c.rev", tool: "./scripts/rev.flux.ts", options: { poke: "assets/sub/d.rev" } })
        solidrt.assets.files.push({ match: "assets/sub/d.rev", tool: "./scripts/rev.flux.ts", options: { poke: "assets/sub/c.rev" } })
      })
      let capped = async () => {
        for (let path of ["assets/sub/c.rev", "assets/sub/d.rev"]) if ((await stateOf(server, path)) === "unsettled") return path
        return null
      }
      await until(server, "one unsettled", async () => (await capped()) !== null)
      let stopped = runs()
      let path = (await capped())!
      expect((await assetOf(server, path))?.error).toContain(`stale again after each of ${MAX_SETTLE_CONVERSIONS} conversions (solidrt.assets.maxConversions)`)
      expect(runsOf(path) - (path === "assets/sub/c.rev" ? before.c : before.d)).toBe(MAX_SETTLE_CONVERSIONS)
      // This server's own pushes start nothing more.
      await sleep(QUIET_MS)
      expect(runs()).toBe(stopped)
      let reload = await fetch(`http://127.0.0.1:${server.port}/__control__/reload`, { method: "POST" })
      expect(reload.status).toBe(200)
      await until(server, "the reload's run", () => runs() > stopped)
      expect((await capped()) !== null).toBe(true)
    },
  )
})

test("a tool that writes a new source on every run stops after the loop's last batch, and the push fails naming the ceiling", async () => {
  await withServer(
    "dev-chain",
    (solidrt) => {
      // Each run of a numbered source writes the next one: g1 writes g2,
      // and so on. c.rev has no number and writes none.
      solidrt.assets.files.push({ match: "assets/sub/*.rev", tool: "./scripts/rev.flux.ts", options: { next: true } })
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let runs = () => server.output.filter((line) => /assets\/sub\/g[0-9]+\.rev: run$/.test(line)).length
      let last = `assets/sub/g${MAX_SETTLE_BATCHES + 1}.rev`
      let ceiling = `not converted, since the conversion loop ended after ${MAX_SETTLE_BATCHES} batches (solidrt.assets.maxBatches)`
      // The save's push holds for every source of the chain, each a first
      // conversion, until the loop's last batch.
      await save(server, project, "assets/sub/g1.rev", "1\n")
      await until(server, "the failed push", () => server.output.some((line) => line.startsWith(`${last}: `) && line.includes(ceiling)))
      // The rebuild of the chain's own writes takes nothing more.
      await sleep(QUIET_MS)
      expect(runs()).toBe(MAX_SETTLE_BATCHES)
      expect(await stateOf(server, last)).toBe("unsettled")
      expect((await assetOf(server, last))?.error).toContain(ceiling)
    },
  )
})

test("a source saved once converts once, though a reload converted it while the save's push was bundling", async () => {
  await withServer(
    "dev-own-plan",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let runs = lineCount(server, "assets/b.txt: run")
      // The save's rebuild plans (b.txt stale), then bundles; the reload
      // converts b.txt meanwhile. The save's background loop then finds it
      // fresh.
      let changes = lineCount(server, CHANGED)
      // Counted before the save: a background loop that converts b.txt after
      // the save's push prints its line before the reload answers. One
      // ordering prints it legitimately, a save's bundle and push done before
      // the reload's loop took b.txt; then the reload did not convert it
      // while the push bundled, this test's premise.
      let pushes = lineCount(server, "Converting 1 changed asset")
      await file(join(project, "assets/b.txt")).write("bravo\n")
      await until(server, "a change detected", () => lineCount(server, CHANGED) > changes)
      let reload = await fetch(`http://127.0.0.1:${server.port}/__control__/reload`, { method: "POST" })
      expect(reload.status).toBe(200)
      expect(await stateOf(server, "assets/b.txt")).toBe("fresh")
      await sleep(QUIET_MS)
      expect(lineCount(server, "assets/b.txt: run") - runs).toBe(1)
      expect(lineCount(server, "Converting 1 changed asset")).toBe(pushes)
    },
  )
})

test("a reload while an older save converts pushes the current bytes", async () => {

  await withServer(
    "dev-reload-during",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let reads = lineCount(server, "assets/sub/c.rev: read")
      await save(server, project, "assets/sub/c.rev", "olleh\n")
      // The background conversion read "olleh" and waits; only the reload
      // pushes from here on.
      await until(server, "the conversion's read", () => lineCount(server, "assets/sub/c.rev: read") > reads)
      let paused = await fetch(`http://127.0.0.1:${server.port}/__control__/watch?active=false`, { method: "POST" })
      expect(paused.status).toBe(200)
      await file(join(project, "assets/sub/c.rev")).write("dlrow\n")
      let reload = await fetch(`http://127.0.0.1:${server.port}/__control__/reload`, { method: "POST" })
      expect(reload.status).toBe(200)
      expect(await get(server, "/assets/sub/c.rev")).toEqual({ status: 200, text: "world\n" })
      expect(await stateOf(server, "assets/sub/c.rev")).toBe("fresh")
    },
  )
})

test("a prune a running conversion kept from it runs after a later push", async () => {
  await withServer(
    "dev-prune",
    (solidrt) => {
      solidrt.assets.files[1].options.waitMs = SLOW_MS
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let cache = join(project, DATA_DIR, "assets")
      let record = join(cache, "records", `${await sha256Hex("assets/b.txt")}.json`)
      expect(await file(record).exists()).toBe(true)
      // b.txt goes, so a prune deletes its record; a.txt converts, so the
      // push after it prunes.
      let reads = lineCount(server, "assets/a.txt: read")
      await file(join(project, "assets/b.txt")).remove()
      await save(server, project, "assets/a.txt", "alpha two\n")
      await until(server, "the conversion's read", () => lineCount(server, "assets/a.txt: read") > reads)
      // While it waits: a work file of a live process (this test's) keeps
      // the prune from running, and one of a process that is gone shows
      // when a prune looked (it removes that one either way).
      let work = join(cache, "work")
      await dir(work).create()
      let live = join(work, `${pid}-1.request.json`)
      await file(live).write("{}")
      let gone = command("bun", ["-e", ""]).spawn()
      await gone.stdin.close()
      await gone.status()
      let dead = join(work, `${gone.pid}-1.request.json`)
      await file(dead).write("{}")
      await until(server, "the converted a.txt", async () => (await get(server, "/assets/a.txt")).text === "ALPHA TWO\nPART\n")
      await until(server, "a prune that looked", async () => !(await file(dead).exists()))
      expect(await file(record).exists()).toBe(true)
      // Nothing converts now: the next push prunes.
      await file(live).remove()
      await save(server, project, "assets/plain.bin", "other bytes\n")
      await until(server, "the prune after the next push", async () => !(await file(record).exists()))
    },
  )
})

test("a failed first conversion converts again once a file it may have read changes", async () => {
  await withProject("dev-failed-input", async (project) => {
    // A failed run reports no inputs: the stage cannot know part.inc is one.
    await file(join(project, "assets/part.inc")).write("fail\n")
    let server = await startServer(project)
    try {
      await until(server, "the failed first conversion", () => lineIndex(server, "upper: assets/part.inc fails on purpose") >= 0)
      await until(server, "reload on save", () => lineIndex(server, BUNDLED) >= 0)
      let runs = lineCount(server, "assets/a.txt: run")
      // A change to the app's code is none of the files under assets/ it
      // may have read: the push fails again, and the tool does not run.
      await save(server, project, "src/index.tsx", `${await file(join(project, "src/index.tsx")).text()}\n`)
      await until(server, "the push after the change", () => lineCount(server, "Converting failed:") >= 2)
      await sleep(OUTPUT_TRAIL_MS)
      expect(lineCount(server, "assets/a.txt: run")).toBe(runs)
      await save(server, project, "assets/part.inc", "piece\n")
      await until(server, "the fixed result", async () => (await get(server, "/assets/a.txt")).text === "ALPHA\nPIECE\n")
    } finally {
      await stop(server)
      await rm(server.home, { recursive: true, force: true })
    }
  })
})

test("a server whose test process is gone is ended by its reaper", async () => {
  await withProject("dev-reaper", async (project) => {
    // A stand-in for the process running the tests, which the runner would
    // stop with the file.
    let standIn = command("bun", ["-e", `setTimeout(() => {}, ${STAND_IN_MS})`]).spawn()
    await standIn.stdin.close()
    let server = await startServer(project, standIn.pid!)
    try {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let running = await serverPid(server)
      expect(running === null).toBe(false)
      standIn.kill()
      await untilGone(server, "The server", running!)
      await until(server, "the launcher's end", () => server.ended)
    } finally {
      standIn.kill()
      await stop(server)
      await rm(server.home, { recursive: true, force: true })
    }
  })
})
