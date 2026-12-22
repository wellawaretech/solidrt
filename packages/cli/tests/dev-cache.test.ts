// The dev server and the stage's cache it shares with other processes
// (server/rebuild.ts, src/stage/cache.ts): a real `sol server` on a copy of
// fixtures/assets-app (dev-harness.ts) beside a `sol assets` in the same
// project. A converted file the server serves is pinned against the other
// process's prune; one that is gone from the cache all the same is
// converted again when the app asks for it; a fresh record the other
// process wrote outranks the failure the server holds; a failed source
// that is removed and saved again converts again; and a conversion failed
// on an input it reported that cannot be read converts again once another
// input changes.
import { expect, test } from "flux:test"
import { file } from "flux:fs"
import { join } from "flux:path"
import { sha256Hex } from "@solidrt/core/convert"
import { PRUNE_GRACE_MS } from "../src/stage/cache.ts"
import { age, DATA_DIR, sol } from "./assets-harness.ts"
import { BUNDLED, get, lineCount, lineIndex, NOT_FOUND, save, stateOf, until, withServer } from "./dev-harness.ts"

// The flag file whose presence fails b.txt's conversion (the fixture tool's
// `failWhile`), outside assets/ and outside the watch.
const FLAG = "fail.flag"

/** The object file a source's record names. */
async function objectOf(project: string, path: string): Promise<string> {
  let cache = join(project, DATA_DIR, "assets")
  let record = await file(join(cache, "records", `${await sha256Hex(path)}.json`)).json()
  return join(cache, "objects", record.output)
}

/** `sol assets --dev` in `project`; throws with its output when it failed. */
async function assetsDev(project: string) {
  let run = await sol(project, ["assets", "--dev"])
  if (run.code !== 0) throw new Error(`sol assets failed (${run.code}):\n${run.stdout}${run.stderr}`)
}

test("a converted file the server serves stays through another process's prune", async () => {
  await withServer(
    "dev-pin",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      let served = await objectOf(project, "assets/sub/c.rev")
      // The server pushes nothing new from here on: only `sol assets`
      // converts the changed source, and prunes what no record names.
      let paused = await fetch(`http://127.0.0.1:${server.port}/__control__/watch?active=false`, { method: "POST" })
      expect(paused.status).toBe(200)
      await file(join(project, "assets/sub/c.rev")).write("olleh\n")
      await age(served, 2 * PRUNE_GRACE_MS)
      await assetsDev(project)
      expect(await objectOf(project, "assets/sub/c.rev") === served).toBe(false)
      expect(await file(served).exists()).toBe(true)
      expect(await get(server, "/assets/sub/c.rev")).toEqual({ status: 200, text: "string\n" })
    },
  )
})

test("a converted file gone from the cache is converted again when the app asks for it", async () => {
  await withServer(
    "dev-object-gone",
    () => {},
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      await file(await objectOf(project, "assets/sub/c.rev")).remove()
      expect((await get(server, "/assets/sub/c.rev")).status).toBe(NOT_FOUND)
      await until(server, "the converted file again", async () => (await get(server, "/assets/sub/c.rev")).text === "string\n")
    },
  )
})

test("a fresh record another process wrote outranks the failure the server holds", async () => {
  await withServer(
    "dev-other-fresh",
    (solidrt) => {
      solidrt.assets.files[0].options = { failWhile: FLAG }
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      await file(join(project, FLAG)).write("")
      await save(server, project, "assets/b.txt", "bravo\n")
      await until(server, "the failed conversion", async () => (await stateOf(server, "assets/b.txt")) === "failed")
      // Nothing the server watches changes: `sol assets` converts it.
      await file(join(project, FLAG)).remove()
      await assetsDev(project)
      expect(await stateOf(server, "assets/b.txt")).toBe("fresh")
    },
  )
})

test("a failed source that is removed and saved again converts again", async () => {
  await withServer(
    "dev-failed-gone",
    (solidrt) => {
      solidrt.assets.files[0].options = { failWhile: FLAG }
    },
    async (server, project) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      await file(join(project, FLAG)).write("")
      await save(server, project, "assets/b.txt", "bravo\n")
      await until(server, "the failed conversion", async () => (await stateOf(server, "assets/b.txt")) === "failed")
      await file(join(project, "assets/b.txt")).remove()
      await until(server, "the source gone from the plan", async () => (await stateOf(server, "assets/b.txt")) === undefined)
      // The same bytes as the failed run's, under the same name.
      let runs = lineCount(server, "assets/b.txt: run")
      await save(server, project, "assets/b.txt", "bravo\n")
      await until(server, "a run of the new source", () => lineCount(server, "assets/b.txt: run") > runs)
    },
  )
})

test("a conversion failed on a reported input that cannot be read converts again once another of its inputs changes", async () => {
  await withServer(
    "dev-input-folder",
    (solidrt) => {
      solidrt.assets.files[1].options.report = ["assets/sub"]
    },
    async (server, project) => {
      await until(server, "the failed first conversion", () => lineIndex(server, "the input assets/sub it reported cannot be read") >= 0)
      await until(server, "reload on save", () => lineIndex(server, BUNDLED) >= 0)
      // The failure kept what the readable inputs were: a change to one
      // converts again.
      let runs = lineCount(server, "assets/a.txt: run")
      await save(server, project, "assets/part.inc", "piece\n")
      await until(server, "a run after the change", () => lineCount(server, "assets/a.txt: run") > runs)
    },
  )
})
