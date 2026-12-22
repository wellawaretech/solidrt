// An explicit reload's turn in the dev server's rebuild queue takes the
// plan its loop ended with from an idle queue (server/rebuild.ts
// reloadMark), and plans again once something a plan sees may have
// changed. The rebuild path runs in this process (dev-in-process.ts), on a
// stage that counts its plans and names the end of a reload's loop: a
// reload with nothing to convert plans once; a watched change once its
// loop ended makes its turn plan again from an idle queue, with
// reload-on-save paused too; and a save, or a background batch, that comes
// while it waits behind a held rebuild makes its turn plan again and push
// the new bytes.
import { expect, test } from "flux:test"
import { file } from "flux:fs"
import { join } from "flux:path"
import { sha256Hex } from "@solidrt/core/convert"
import { state } from "../src/server/state.ts"
import { rebuildAndBroadcast } from "../src/server/rebuild.ts"
import { lineCount, save, until } from "./dev-harness.ts"
import { withInProcess, within } from "./dev-in-process.ts"

// The file whose presence holds a conversion (the fixture tool's
// `holdWhile`), outside assets/ and outside the watch.
const HOLD = "hold.flag"
// The file whose presence holds the background's conversion of the
// background-batch case, beside HOLD, which holds the rebuild ahead of the
// reload there.
const BACKGROUND_HOLD = "background.flag"
// The line a reload's conversion prints (rebuild.ts settleWithProgress).
const CONVERTING_FOR_RELOAD = "asset(s) before the reload"

test("a reload with nothing to convert plans once: its turn takes the plan its loop ended with", async () => {
  await withInProcess("dev-reload-plans", null, async (server, _project, stage) => {
    // The first push converts every source; then nothing is left to
    // convert.
    expect(await within(server, "the first push", rebuildAndBroadcast())).toBe(null)
    let states = (await stage.plan()).map((asset) => asset.state)
    expect(states.every((one) => one === "plain" || one === "consumed" || one === "fresh")).toBe(true)
    server.plans = 0
    expect(await within(server, "the reload's answer", rebuildAndBroadcast({ waitForAssets: true }))).toBe(null)
    expect(server.plans).toBe(1)
  })
})

test("a watched change after an idle reload's loop ended makes its turn plan again, with reload-on-save paused, and push the new bytes", async () => {
  await withInProcess("dev-reload-watched", null, async (server, project) => {
    expect(await within(server, "the first push", rebuildAndBroadcast())).toBe(null)
    let newest = await sha256Hex("BRAVO\n")
    // Paused, so the change queues no save's rebuild, and every read of the
    // pause counted: the watch's onChange reads it right after it cleared
    // the mark (watcher.ts), and nothing else here reads it.
    let reads = 0
    Object.defineProperty(state, "watchPaused", {
      configurable: true,
      enumerable: true,
      get: () => {
        reads++
        return true
      },
    })
    try {
      server.plans = 0
      // b.txt changes once the reload's loop ended (its last plan saw the
      // earlier bytes), and the loop's caller goes on only once the watch's
      // event came: from an idle queue only that event can clear the mark.
      let changed = server.afterNextLoop(async () => {
        let before = reads
        await file(join(project, "assets/b.txt")).write("bravo\n")
        await until(server, "the watch's event", () => reads > before)
      })
      expect(await within(server, "the reload's answer", rebuildAndBroadcast({ waitForAssets: true }))).toBe(null)
      await changed
      // The loop's one plan, then the turn's own loop: its first plan, and
      // the one after its batch, which converts b.txt.
      expect(server.plans).toBe(3)
      expect(server.pushes("assets/b.txt").at(-1)).toBe(newest)
      expect(await server.served("assets/b.txt")).toBe("BRAVO\n")
    } finally {
      Object.defineProperty(state, "watchPaused", { configurable: true, enumerable: true, writable: true, value: false })
    }
  })
})

test("a save that lands while a reload waits for its turn makes that turn plan again and push the new bytes", async () => {
  await withInProcess(
    "dev-reload-save-between",
    (solidrt) => {
      solidrt.assets.files[2].options = { holdWhile: HOLD }
    },
    async (server, project) => {
      expect(await within(server, "the first push", rebuildAndBroadcast())).toBe(null)
      let earlier = await sha256Hex("BETA\n")
      let newest = await sha256Hex("BRAVO\n")
      let pushes = () => server.pushes("assets/b.txt")
      expect(pushes()).toEqual([earlier])
      // A save's rebuild holds for n.rev's first conversion, and n.rev goes
      // once the tool read it: the reload's loop then has nothing to
      // convert, and its turn waits behind that rebuild.
      await file(join(project, HOLD)).write("")
      let reads = lineCount(server, "assets/sub/n.rev: read")
      await save(server, project, "assets/sub/n.rev", "new\n")
      await until(server, "the held conversion's read", () => lineCount(server, "assets/sub/n.rev: read") > reads)
      await file(join(project, "assets/sub/n.rev")).remove()
      let loopEnded = server.afterNextLoop()
      let reload = rebuildAndBroadcast({ waitForAssets: true })
      await within(server, "the end of the reload's loop", loopEnded)
      // The save after the reload's loop ended, before its turn.
      await file(join(project, "assets/b.txt")).write("bravo\n")
      await file(join(project, HOLD)).remove()
      expect(await within(server, "the reload's answer", reload)).toBe(null)
      // The held rebuild pushed the earlier bytes (the reload's loop had
      // ended before the save), and the reload's turn planned again, so its
      // push carries the new ones.
      expect(pushes()[1]).toBe(earlier)
      expect(pushes().at(-1)).toBe(newest)
      expect(await server.served("assets/b.txt")).toBe("BRAVO\n")
    },
  )
})

test("a background batch while a reload waits for its turn makes that turn plan again and push the new bytes", async () => {
  await withInProcess(
    "dev-reload-background-between",
    (solidrt) => {
      // n.txt's rule, on the bun lane (the flux one runs one conversion at
      // a time, the background's here): a.txt's own rule, after it, still
      // binds a.txt. k.rev keeps c.rev's pattern matched once c.rev goes.
      solidrt.assets.files.splice(1, 0, { match: "assets/[an].txt", tool: "./scripts/upper.ts", options: { holdWhile: HOLD } })
      solidrt.assets.files.push({ match: "assets/sub/[ck].rev", tool: "./scripts/rev.flux.ts", options: { holdWhile: BACKGROUND_HOLD } })
    },
    async (server, project) => {
      expect(await within(server, "the first push", rebuildAndBroadcast())).toBe(null)
      let earlier = await sha256Hex("BETA\n")
      let newest = await sha256Hex("BRAVO\n")
      let pushes = () => server.pushes("assets/b.txt")
      expect(pushes()).toEqual([earlier])
      await file(join(project, HOLD)).write("")
      await file(join(project, BACKGROUND_HOLD)).write("")
      // The background holds on c.rev, which goes once the tool read it,
      // so the reload's loop does not wait for it.
      let reads = lineCount(server, "assets/sub/c.rev: read")
      await save(server, project, "assets/sub/c.rev", "dlrow\n")
      await until(server, "the background's read", () => lineCount(server, "assets/sub/c.rev: read") > reads)
      await file(join(project, "assets/sub/c.rev")).remove()
      await until(server, "the push without c.rev", () => pushes().length === 3)
      // A save's rebuild holds for n.txt's first conversion, and n.txt
      // goes too: the reload's loop has nothing to convert, and its turn
      // waits behind that rebuild.
      reads = lineCount(server, "assets/n.txt: read")
      await save(server, project, "assets/n.txt", "new\n")
      await until(server, "the held conversion's read", () => lineCount(server, "assets/n.txt: read") > reads)
      await file(join(project, "assets/n.txt")).remove()
      // Only the background sees b.txt's change.
      state.watchPaused = true
      let loopEnded = server.afterNextLoop()
      let reload = rebuildAndBroadcast({ waitForAssets: true })
      await within(server, "the end of the reload's loop", loopEnded)
      let runs = lineCount(server, "assets/b.txt: run")
      await file(join(project, "assets/b.txt")).write("bravo\n")
      // The background's next batch converts it while the reload waits.
      await file(join(project, BACKGROUND_HOLD)).remove()
      let converted = async () => lineCount(server, "assets/b.txt: run") > runs && (await server.stateOf("assets/b.txt")) === "fresh"
      await until(server, "the background's conversion", converted)
      expect(lineCount(server, CONVERTING_FOR_RELOAD)).toBe(0)
      await file(join(project, HOLD)).remove()
      expect(await within(server, "the reload's answer", reload)).toBe(null)
      // The held rebuild pushed the background's result, and the reload's
      // turn planned again, so its push does not go back to the earlier
      // bytes.
      expect(pushes()[3]).toBe(newest)
      expect(pushes().at(-1)).toBe(newest)
      expect(pushes().slice(1, 3).every((hash) => hash === earlier)).toBe(true)
      expect(await server.served("assets/b.txt")).toBe("BRAVO\n")
    },
    { "assets/sub/k.rev": "keep\n" },
  )
})
