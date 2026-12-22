// The asset stage end to end (src/stage/): the real `sol assets` on a copy
// of fixtures/assets-app, whose two script tools (a bun one and a flux one,
// bound by its rules) print "run" every time they convert, beside the
// installed cli/strip-glsl, bound by its declared sources.
// A second run converts nothing; each kind of change converts exactly the
// sources it touches; an input changed while it converts converts again,
// one written just before converts once more at most, one a tool writes
// back as it read it settles in one run, a burst of saves during a run
// converts its last bytes once it ends, and one that keeps changing fails
// the command as unsettled, naming it; a source saved while it waited
// for its lane and restored after it converted is converted again, not
// recorded fresh; a consumed file stops shipping; a failing or slow tool
// fails the command with its message, within its bound even when a child
// of it holds its output, and a tool that exits leaving such a child
// converts; the prune keeps what is young or in work and removes what
// nothing names, and a work file older than any conversion does not stop
// it; a production-only tool does not run in dev; --output writes the
// tree; a file that is there and cannot be read is not "gone".
// Sources saved one after another while others convert each convert,
// however many; tools that write each other's sources stop once one of
// them converted maxConversions times, and a tool that writes a new source
// on every run once the loop ran maxBatches batches (each the default, or
// the project's); a tool named by the path of an input it reports settles,
// and so does one under assets/ bound to itself; an input it reports that
// cannot be read fails it, naming the input; a successful tool's stderr
// shows; failing sources hash the other files once per batch, not
// once each; the prune leaves another process's atomic writes alone; the
// stage pins the built tree for the process it names, and a bun flow has it
// pin its tree while it runs; a SIGTERM to `sol assets` ends its stage and
// its tool.
import { expect, test } from "flux:test"
import { dir, file, realpath, rm } from "flux:fs"
import { join } from "flux:path"
import { alive, execPath, kill, pid, platform } from "flux:process"
import { command } from "flux:subprocess"
import { sha256Hex } from "@solidrt/core/convert"
import { stripGlslComments } from "../src/bundle/glsl-comments.ts"
import { cacheLayout, filesBelow, hashFile, prune, PRUNE_GRACE_MS } from "../src/stage/cache.ts"
import { lineSplitter, MAX_LINE_LENGTH } from "../src/stage/process.ts"
import { toolFileName } from "../src/stage/names.ts"
import { signalExitCode } from "../src/lib/signals.ts"
import { CONVERT_ATTEMPTS, CONVERT_QUIET_MS } from "../src/stage/stage.ts"
import { MAX_SETTLE_BATCHES, MAX_SETTLE_CONVERSIONS } from "../src/stage/rules.ts"
import type { AssetsOutput } from "../src/types/assets"
import { age, assets, cliDir, editConfig, lineOf, msLeft, sol, startSol, textOf, withProject } from "./assets-harness.ts"

const UPPER = "./scripts/upper.ts"
// The bound of the timeout case, and how long its tool waits: far past it.
const SHORT_TIMEOUT_MS = 300
const LONG_WAIT_MS = 30000
// How long the tool of the changed-input case waits after it read: time
// for the test to change the input.
const READ_WAIT_MS = 1500
// How long after a tool's bound its stage may take to end: the kill, the
// listing and the exit of two processes.
const KILL_GRACE_MS = 3000
// The bound of the case whose tool exits and leaves a child holding its
// output: far past the output's drain, well inside the test's time.
const CHILD_BOUND_MS = 15000
// The age a prune takes as the longest a work file of a running conversion
// can live, when a test means "older than any conversion" and when not.
const NO_WORK_AGE_MS = 0
const LONG_WORK_AGE_MS = 3_600_000
// The burst of saves of the quiet-wait case: one every BURST_GAP_MS, well
// inside CONVERT_QUIET_MS, for BURST_MS, while a tool of BURST_TOOL_MS
// runs.
const BURST_GAP_MS = CONVERT_QUIET_MS / 4
const BURST_MS = 1200
const BURST_TOOL_MS = 200
// The fixture's flux source, as it ships, and another save of it.
const REV_SOURCE = "gnirts\n"
const REV_SAVED = "olleh\n"
// The sources of the saved-one-after-another case: more than one loop
// converts any one source, each saved while the one before it converts,
// whose tool waits SAVED_TOOL_MS after it read.
const SAVED_SOURCES = MAX_SETTLE_CONVERSIONS + 4
const SAVED_TOOL_MS = 300
// The hashing case: failing sources beside large plain files, and how many
// times the stage may hash those files in one run (a plan, the failures of
// one batch, the plan after it; once per failing source is far more).
const FAILING_SOURCES = 25
const LARGE_FILES = 4
const LARGE_FILE_BYTES = 64 * 1024 * 1024
const LARGE_HASHES_ALLOWED = 10
// How long a tool may outlive the stage that a signal stopped.
const STOP_GRACE_MS = 3000
const POLL_MS = 25
// The plain files of the pin case: their entries in the JSON on stdout fill
// a pipe's buffer (64 KiB at most, on the systems the tests run on) many
// times over, so the command is held in its write while the test reads
// nothing.
const PIN_PLAIN_FILES = 1000
// The bounds the knob cases set, each below its default.
const KNOB_CONVERSIONS = 2
const KNOB_BATCHES = 4

test("a first run converts each bound source, and a second converts nothing", async () => {
  await withProject("first", async (project) => {
    let first = await assets(project)
    expect(first.runs).toEqual(["assets/a.txt", "assets/b.txt", "assets/sub/c.rev"])
    expect(await textOf(first.built, "assets/a.txt")).toBe("ALPHA\nPART\n")
    expect(await textOf(first.built, "assets/b.txt")).toBe("BETA\n")
    expect(await textOf(first.built, "assets/sub/c.rev")).toBe("string\n")
    // Plain files ship as they are, from the project; a dotfile does not.
    expect(first.built.get("assets/plain.bin")!.file).toBe(join(project, "assets/plain.bin"))
    expect(first.built.has("assets/.hidden")).toBe(false)
    // The manifest's entry is the shipped file's.
    let a = first.built.get("assets/a.txt")!
    expect(a.size).toBe(new TextEncoder().encode("ALPHA\nPART\n").length)
    expect(a.file.includes(".solidrt-data")).toBe(true)
    // The pin the stage wrote for the command (its converted files, until
    // it copied them) went with it.
    expect(await filesBelow(join(project, ".solidrt-data", "assets", "pins"))).toEqual([])
    let second = await assets(project)
    expect(second.runs).toEqual([])
    expect(second.run.stderr).toContain("assets/a.txt  ./scripts/upper.ts -> upper  fresh")
    expect(second.built.get("assets/a.txt")!.sha256).toBe(a.sha256)
  })
})

test("a changed source, input, option or settings group converts exactly what it touches", async () => {
  await withProject("changes", async (project) => {
    await assets(project)
    await file(join(project, "assets/b.txt")).write("bravo\n")
    expect((await assets(project)).runs).toEqual(["assets/b.txt"])
    // part.inc is an input of a.txt alone.
    await file(join(project, "assets/part.inc")).write("piece\n")
    let input = await assets(project)
    expect(input.runs).toEqual(["assets/a.txt"])
    expect(await textOf(input.built, "assets/a.txt")).toBe("ALPHA\nPIECE\n")
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.suffix = "!"
    })
    let options = await assets(project)
    expect(options.runs).toEqual(["assets/a.txt"])
    expect(await textOf(options.built, "assets/a.txt")).toBe("ALPHA\nPIECE\n!")
    // upper declares the textures group; rev does not.
    await editConfig(project, (solidrt) => {
      solidrt.textures = { compress: true }
    })
    expect((await assets(project)).runs).toEqual(["assets/a.txt", "assets/b.txt"])
  })
})

test("an input changed while its conversion ran converts again, and the record holds what was read", async () => {
  await withProject("changed-input", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.waitMs = READ_WAIT_MS
    })
    let run = await startSol(project, ["assets", "--json"])
    await lineOf(run, "assets/a.txt: read")
    // The tool read part.inc and waits: a write now is one it did not see.
    await file(join(project, "assets/part.inc")).write("piece\n")
    expect((await run.done).code).toBe(0)
    // Not fresh with what the tool read before the write: converted again.
    let after = await assets(project)
    expect(await textOf(after.built, "assets/a.txt")).toBe("ALPHA\nPIECE\n")
    expect(after.runs).toEqual([])
    await lineOf(run, "assets/a.txt: assets/part.inc changed while it converted, so it converts again")
  })
})

test("a failed run whose input was fixed while it ran converts again, and ends converted", async () => {
  await withProject("failed-input", async (project) => {
    await file(join(project, "assets/part.inc")).write("fail\n")
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.waitMs = READ_WAIT_MS
    })
    let run = await startSol(project, ["assets", "--json"])
    // The tool read "fail" and waits; the fix lands before it fails.
    await lineOf(run, "assets/a.txt: read")
    await file(join(project, "assets/part.inc")).write("piece\n")
    expect((await run.done).code).toBe(0)
    let after = await assets(project)
    expect(after.runs).toEqual([])
    expect(await textOf(after.built, "assets/a.txt")).toBe("ALPHA\nPIECE\n")
  })
})

test("an input that keeps changing while it converts fails the command after a bounded number of runs, naming it", async () => {
  await withProject("changing-input", async (project) => {
    // Each run appends to part.inc, an input it reads.
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.grow = true
    })
    let run = await sol(project, ["assets"])
    expect(run.code).toBe(1)
    expect(run.stderr.split("\n").filter((line) => line === "assets/a.txt: run").length).toBe(CONVERT_ATTEMPTS)
    expect(run.stderr).toContain("assets/a.txt  ./scripts/upper.ts -> upper  unsettled")
    expect(run.stderr).toContain(`assets/a.txt: ./scripts/upper.ts: assets/part.inc kept changing while it converted (${CONVERT_ATTEMPTS} runs)`)
    expect(run.stderr).toContain("Converting failed for 1 of the assets: assets/a.txt")
    // No record: nothing reads it fresh, and a run asks again.
    let again = await sol(project, ["assets"])
    expect(again.code).toBe(1)
    expect(again.stderr.split("\n").filter((line) => line === "assets/a.txt: run").length).toBe(CONVERT_ATTEMPTS)
  })
})

test("a tool that writes back the bytes it read settles in one run", async () => {
  await withProject("rewrite-same", async (project) => {
    // The record knows part.inc; then each run writes it back unchanged.
    await assets(project)
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.touch = true
    })
    let run = await assets(project)
    expect(run.runs).toEqual(["assets/a.txt"])
    expect((await assets(project)).runs).toEqual([])
  })
})

test("a burst of saves during a run converts its last bytes once the burst ends", async () => {
  await withProject("burst", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.waitMs = BURST_TOOL_MS
    })
    let run = await startSol(project, ["assets", "--json"])
    await lineOf(run, "assets/a.txt: read")
    // Saves far closer together than CONVERT_QUIET_MS, through and past the
    // next runs a rerun without the wait would start at once.
    let end = Date.now() + BURST_MS
    for (let n = 0; Date.now() < end; n++) {
      await file(join(project, "assets/part.inc")).write(`save ${n}\n`)
      await new Promise<void>((resolve) => setTimeout(resolve, BURST_GAP_MS))
    }
    await file(join(project, "assets/part.inc")).write("piece\n")
    expect((await run.done).code).toBe(0)
    let after = await assets(project)
    expect(after.runs).toEqual([])
    expect(await textOf(after.built, "assets/a.txt")).toBe("ALPHA\nPIECE\n")
  })
})

test("a source saved while it waits for its lane and restored after it converted converts again", async () => {
  await withProject("queued", async (project) => {
    // Three flux sources, one lane: b, then c, then d, each READ_WAIT_MS.
    await file(join(project, "assets/sub/b.rev")).write("b\n")
    await file(join(project, "assets/sub/d.rev")).write("d\n")
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[2].options = { waitMs: READ_WAIT_MS }
    })
    let run = await startSol(project, ["assets"])
    // c is planned as its source and waits behind b: saved now, it
    // converts what was saved.
    await lineOf(run, "assets/sub/b.rev: read")
    await file(join(project, "assets/sub/c.rev")).write(REV_SAVED)
    // d runs once c ended: restored now, before the plan after the batch.
    await lineOf(run, "assets/sub/d.rev: read")
    await file(join(project, "assets/sub/c.rev")).write(REV_SOURCE)
    expect((await run.done).code).toBe(0)
    let after = await assets(project)
    expect(after.runs).toEqual([])
    expect(await textOf(after.built, "assets/sub/c.rev")).toBe("string\n")
  })
})

test("an input written just before its conversion converts once more at most, and ends fresh", async () => {
  await withProject("input-ahead", async (project) => {
    // A time ahead of the clock reads as written during every run; the
    // tool sets the same one each time, so the second run knows it.
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.ahead = true
    })
    let run = await sol(project, ["assets"])
    expect(run.code).toBe(0)
    expect(run.stderr.split("\n").filter((line) => line === "assets/a.txt: run").length).toBe(2)
    expect((await assets(project)).runs).toEqual([])
  })
})

test("a consumed input stops shipping, a rule brings it back, and a read input ships and keys", async () => {
  await withProject("consumed", async (project) => {
    let read = await assets(project)
    expect(read.built.has("assets/part.inc")).toBe(true)
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.consume = true
    })
    let consumed = await assets(project)
    expect(consumed.built.has("assets/part.inc")).toBe(false)
    expect(consumed.run.stderr).toContain("assets/part.inc  used by assets/a.txt, not shipped")
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/part.inc", tool: false })
    })
    let kept = await assets(project)
    expect(kept.runs).toEqual([])
    expect(kept.built.has("assets/part.inc")).toBe(true)
  })
})

test("a failing tool fails the command with its message, and a slow one is stopped at its bound", async () => {
  await withProject("failing", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { fail: true } })
    })
    let failed = await sol(project, ["assets", "--json"])
    expect(failed.code).toBe(1)
    expect(failed.stdout).toBe("")
    expect(failed.stderr).toContain("assets/b.txt: ./scripts/upper.ts: upper: fails on purpose\n")
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[solidrt.assets.files.length - 1] = { match: "assets/b.txt", tool: UPPER, options: { waitMs: LONG_WAIT_MS }, timeoutMs: SHORT_TIMEOUT_MS }
    })
    let started = Date.now()
    let slow = await sol(project, ["assets"])
    expect(slow.code).toBe(1)
    expect(slow.stderr).toContain(`still running after ${SHORT_TIMEOUT_MS} ms, so it was stopped`)
    expect(Date.now() - started < LONG_WAIT_MS).toBe(true)
  })
})

test("a failing flux tool's message is its stderr, where flux prints console.error", async () => {
  await withProject("failing-flux", async (project) => {
    await file(join(project, "assets/sub/c.rev")).write("fail\n")
    let failed = await sol(project, ["assets", "--json"])
    expect(failed.code).toBe(1)
    expect(failed.stdout).toBe("")
    expect(failed.stderr).toContain("assets/sub/c.rev: ./scripts/rev.flux.ts: rev: fails on purpose\n")
    expect(failed.stderr).not.toContain("printed no message")
  })
})

test("a tool killed at its bound ends the stage then, though a child of it holds its output", async () => {
  await withProject("child", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { childMs: LONG_WAIT_MS, waitMs: LONG_WAIT_MS }, timeoutMs: SHORT_TIMEOUT_MS })
    })
    let run = await startSol(project, ["assets"])
    let child: number | null = null
    try {
      let line = await lineOf(run, "assets/b.txt: child pid ")
      child = Number(line.text.slice(line.text.lastIndexOf(" ") + 1))
      let ended = await run.done
      expect(ended.code).toBe(1)
      expect(ended.at - line.at < SHORT_TIMEOUT_MS + KILL_GRACE_MS).toBe(true)
      await lineOf(run, `still running after ${SHORT_TIMEOUT_MS} ms, so it was stopped`)
    } finally {
      // The stage kills the tool it started, not a process the tool
      // started (an open question of the plan): the test ends it.
      if (child !== null && alive(child)) kill(child)
    }
  })
})

test("a tool that exits and leaves a child holding its output converts, without waiting for the child", async () => {
  await withProject("child-exit", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/b.txt", tool: UPPER, options: { childMs: LONG_WAIT_MS }, timeoutMs: CHILD_BOUND_MS })
    })
    let run = await startSol(project, ["assets"])
    let child: number | null = null
    try {
      let line = await lineOf(run, "assets/b.txt: child pid ")
      child = Number(line.text.slice(line.text.lastIndexOf(" ") + 1))
      let ended = await run.done
      expect(ended.code).toBe(0)
      expect(ended.at - line.at < CHILD_BOUND_MS).toBe(true)
      expect(alive(child)).toBe(true)
    } finally {
      if (child !== null && alive(child)) kill(child)
    }
  })
})

test("a wrong rule fails before any tool runs, naming what is wrong", async () => {
  await withProject("wrong", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/missing/*.txt", tool: UPPER })
    })
    let unmatched = await sol(project, ["assets"])
    expect(unmatched.code).toBe(1)
    expect(unmatched.stderr).toContain('no file under assets/ matches "assets/missing/*.txt"')
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[solidrt.assets.files.length - 1] = { match: "assets/b.txt", tool: "3d/no-such-tool" }
    })
    let unknown = await sol(project, ["assets"])
    expect(unknown.code).toBe(1)
    expect(unknown.stderr).toContain("no such tool: 3d/no-such-tool")
    // The rules as a bare list: both readers of the key say where they go.
    await editConfig(project, (solidrt) => {
      solidrt.assets = solidrt.assets.files.slice(0, -1)
    })
    let list = await sol(project, ["assets"])
    expect(list.code).toBe(1)
    expect(list.stderr).toContain('"solidrt.assets" must be an object { files, maxConversions, maxBatches, maxFilesPerConversion }: the rules go in "files"')
    let pack = await sol(project, ["pack", "--folder", "-o", join(project, "out")])
    expect(pack.code).toBe(1)
    expect(pack.stderr).toContain('"solidrt": "assets" must be an object { files, maxConversions, maxBatches, maxFilesPerConversion }: the rules go in "files"')
  })
})

test("after a conversion the prune keeps the listed cache files and what is younger than its grace", async () => {
  await withProject("prune", async (project) => {
    await assets(project)
    let root = join(project, ".solidrt-data", "assets")
    let orphan = join(root, "objects", "0".repeat(64))
    let unlisted = join(root, "cache", await toolFileName(UPPER), "stale.txt")
    let listed = join(root, "cache", await toolFileName(UPPER), "last.txt")
    await file(orphan).write("orphan")
    await file(unlisted).write("stale")
    await file(join(project, "assets/b.txt")).write("bravo\n")
    await assets(project)
    // Young: another process may have stored them and not yet recorded.
    expect(await file(orphan).exists()).toBe(true)
    expect(await file(unlisted).exists()).toBe(true)
    expect(await file(listed).exists()).toBe(true)
    // The four shipped objects, the replaced b.txt and the orphan.
    expect((await dir(join(root, "objects")).entries()).length).toBe(6)
  })
})

test("the prune skips while a live process converts, and removes what nothing names once past its grace", async () => {
  let root = join(await realpath("."), "prune-unit")
  await rm(root, { recursive: true, force: true })
  try {
    let layout = cacheLayout(root)
    let orphan = join(layout.objects, "0".repeat(64))
    let unlisted = join(layout.cache, await toolFileName(UPPER), "stale.txt")
    for (let folder of [layout.objects, join(layout.cache, await toolFileName(UPPER)), layout.work]) await dir(folder).create()
    await file(orphan).write("orphan")
    await file(unlisted).write("stale")
    // This process converts: nothing goes, whatever the age.
    let mine = join(layout.work, `${pid}-1.request.json`)
    await file(mine).write("{}")
    expect(await prune(layout, new Set(), LONG_WORK_AGE_MS, 0)).toBe(false)
    expect(await file(orphan).exists()).toBe(true)
    expect(await file(mine).exists()).toBe(true)
    // A process that is gone left a work file: it goes, and the prune runs.
    let gone = command("bun", ["-e", ""]).spawn()
    await gone.stdin.close()
    await gone.status()
    let left = join(layout.work, `${gone.pid}-1.request.json`)
    await file(left).write("{}")
    await file(mine).remove()
    // Young: kept.
    expect(await prune(layout, new Set(), LONG_WORK_AGE_MS)).toBe(true)
    expect(await file(left).exists()).toBe(false)
    expect(await file(orphan).exists()).toBe(true)
    expect(await file(unlisted).exists()).toBe(true)
    // A work file of a live pid older than any conversion: a process that
    // crashed left it and another took its pid since. It goes, and the
    // prune runs: past the grace (none here), the orphans go.
    await file(mine).write("{}")
    expect(await prune(layout, new Set(), NO_WORK_AGE_MS, 0)).toBe(true)
    expect(await file(mine).exists()).toBe(false)
    expect(await file(orphan).exists()).toBe(false)
    expect(await file(unlisted).exists()).toBe(false)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test("a production-only tool converts in production flows and leaves the source in dev", async () => {
  await withProject("profile", async (project) => {
    let source = await file(join(project, "assets/shader.glsl")).text()
    let dev = await assets(project, ["--dev"])
    expect(await textOf(dev.built, "assets/shader.glsl")).toBe(source)
    let production = await assets(project)
    expect(await textOf(production.built, "assets/shader.glsl")).toBe(stripGlslComments([source])[0]!)
    expect(source.includes("/* white */")).toBe(true)
    expect(production.run.stderr).toContain("assets/shader.glsl  cli/strip-glsl -> glsl  converted")
  })
})

test("--output writes the built tree, and refuses a folder of other files", async () => {
  await withProject("output", async (project) => {
    let out = join(project, "out")
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.consume = true
    })
    let run = await sol(project, ["assets", "--output", out])
    expect(run.code).toBe(0)
    expect(await file(join(out, "assets/a.txt")).text()).toBe("ALPHA\nPART\n")
    expect(await file(join(out, "assets/plain.bin")).text()).toBe("plain bytes\n")
    expect(await file(join(out, "assets/part.inc")).exists()).toBe(false)
    let other = join(project, "other")
    await dir(other).create()
    await file(join(other, "keep.txt")).write("mine")
    let refused = await sol(project, ["assets", "--output", other])
    expect(refused.code).toBe(1)
    expect(refused.stderr).toContain("holds no assets/ of an earlier run")
  })
})

test("a tool's output splits into lines, and a line past the bound is cut, not held", () => {
  let lines: string[] = []
  let split = lineSplitter((line) => lines.push(line))
  let encode = (text: string) => new TextEncoder().encode(text)
  split.push(encode("one\r\ntw"))
  split.push(encode("o\n"))
  expect(lines).toEqual(["one", "two"])
  // No newline at all: what is pending never grows past the bound.
  split.push(encode("x".repeat(MAX_LINE_LENGTH * 2 + 1)))
  expect(lines.slice(2)).toEqual(["x".repeat(MAX_LINE_LENGTH), "x".repeat(MAX_LINE_LENGTH)])
  split.end()
  expect(lines.slice(4)).toEqual(["x"])
})

test("a file that is there and cannot be read is not one that is gone", async () => {
  let root = join(await realpath("."), "unreadable")
  await rm(root, { recursive: true, force: true })
  try {
    await dir(join(root, "folder")).create()
    expect(await hashFile(join(root, "none"))).toBe(null)
    let error = await hashFile(join(root, "folder")).then(
      () => null,
      (e: Error) => e.message,
    )
    expect(error).toContain("folder: it is a directory, not a file")
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test("sources saved one after another while others convert each convert, however many", async () => {
  await withProject("saved-in-turn", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[2].options = { waitMs: SAVED_TOOL_MS }
    })
    let run = await startSol(project, ["assets", "--json"])
    // Each saved while the one before it converts: every batch of the loop
    // finds one more, past the number of times it converts any one source.
    let previous = "assets/sub/c.rev"
    for (let n = 1; n <= SAVED_SOURCES; n++) {
      await lineOf(run, `${previous}: read`)
      previous = `assets/sub/s${n}.rev`
      await file(join(project, previous)).write(`${n}a\n`)
    }
    expect((await run.done).code).toBe(0)
    let after = await assets(project)
    expect(after.runs).toEqual([])
    for (let n = 1; n <= SAVED_SOURCES; n++) expect(await textOf(after.built, `assets/sub/s${n}.rev`)).toBe(`${[...`${n}a`].reverse().join("")}\n`)
    expect(after.run.stderr).not.toContain("unsettled")
  })
})

// Tools that write each other's sources: c's run changes d, d's changes c,
// two flux sources in one lane. `maxConversions` as given, the default
// without.
async function eachOther(project: string, maxConversions: number | null) {
  await file(join(project, "assets/sub/d.rev")).write("d\n")
  await editConfig(project, (solidrt) => {
    solidrt.assets.files.push({ match: "assets/sub/c.rev", tool: "./scripts/rev.flux.ts", options: { poke: "assets/sub/d.rev" } })
    solidrt.assets.files.push({ match: "assets/sub/d.rev", tool: "./scripts/rev.flux.ts", options: { poke: "assets/sub/c.rev" } })
    if (maxConversions !== null) solidrt.assets.maxConversions = maxConversions
  })
  let run = await sol(project, ["assets"])
  let cap = maxConversions ?? MAX_SETTLE_CONVERSIONS
  expect(run.code).toBe(1)
  let runs = (path: string) => run.stderr.split("\n").filter((line) => line === `${path}: run`).length
  expect(runs("assets/sub/c.rev")).toBe(cap)
  expect(run.stderr).toContain("assets/sub/c.rev  ./scripts/rev.flux.ts -> rev  unsettled")
  expect(run.stderr).toContain(`assets/sub/c.rev: ./scripts/rev.flux.ts: stale again after each of ${cap} conversions (solidrt.assets.maxConversions)`)
  expect(run.stderr).toContain("Converting failed for 1 of the assets: assets/sub/c.rev")
}

test("tools that write each other's sources stop once one converted its limit of times, and the listing says unsettled", async () => {
  await withProject("each-other", (project) => eachOther(project, null))
})

test("solidrt.assets.maxConversions sets how many times the loop converts one source", async () => {
  await withProject("each-other-knob", (project) => eachOther(project, KNOB_CONVERSIONS))
})

// A tool that writes a new source on every run: g1 writes g2, and so on.
// `maxBatches` as given, the default without.
async function chain(project: string, maxBatches: number | null) {
  await dir(join(project, "assets/gen")).create()
  await file(join(project, "assets/gen/g1.rev")).write("1\n")
  await editConfig(project, (solidrt) => {
    solidrt.assets.files.push({ match: "assets/gen/*.rev", tool: "./scripts/rev.flux.ts", options: { next: true } })
    if (maxBatches !== null) solidrt.assets.maxBatches = maxBatches
  })
  let run = await sol(project, ["assets"])
  let ceiling = maxBatches ?? MAX_SETTLE_BATCHES
  let output = `${run.stdout}\n${run.stderr}`
  expect(run.code).toBe(1)
  // One chain source in each batch: the last batch's run writes the source
  // the loop no longer takes.
  let runs = output.split("\n").filter((line) => /^assets\/gen\/g[0-9]+\.rev: run$/.test(line)).length
  expect(runs).toBe(ceiling)
  let last = `assets/gen/g${ceiling + 1}.rev`
  expect(output).toContain(`${last}  ./scripts/rev.flux.ts -> rev  unsettled`)
  expect(output).toContain(`${last}: ./scripts/rev.flux.ts: not converted, since the conversion loop ended after ${ceiling} batches (solidrt.assets.maxBatches)`)
  expect(output).toContain(`Converting failed for 1 of the assets: ${last}`)
}

test("a tool that writes a new source on every run ends the command after the loop's last batch, naming the ceiling", async () => {
  await withProject("chain", (project) => chain(project, null))
})

test("solidrt.assets.maxBatches sets how many batches the loop runs", async () => {
  await withProject("chain-knob", (project) => chain(project, KNOB_BATCHES))
})

test("a tool named by the path of an input it reports settles in one run", async () => {
  await withProject("tool-input", async (project) => {
    // The same script under a second name, which it reads and reports.
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/b.txt", tool: "scripts/upper.ts", options: { include: "scripts/upper.ts" } })
    })
    let run = await assets(project)
    expect(run.runs).toEqual(["assets/a.txt", "assets/b.txt", "assets/sub/c.rev"])
    expect(await textOf(run.built, "assets/b.txt")).toContain("BETA\n#!/USR/BIN/ENV BUN")
    expect((await assets(project)).runs).toEqual([])
  })
})

test("a tool script under assets/ bound to itself by its path settles in one run", async () => {
  await withProject("tool-self", async (project) => {
    // Its name is its source's path: the bundle and the source are two
    // dependencies under one name.
    await dir(join(project, "assets/tools")).create()
    await file(join(project, "assets/tools/up.ts")).write(await file(join(project, "scripts/upper.ts")).text())
    await file(join(project, "assets/tools/up.tool.json")).write(await file(join(project, "scripts/upper.tool.json")).text())
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/tools/up.ts", tool: "assets/tools/up.ts" })
    })
    let run = await assets(project)
    expect(run.runs).toEqual(["assets/a.txt", "assets/b.txt", "assets/sub/c.rev", "assets/tools/up.ts"])
    expect(await textOf(run.built, "assets/tools/up.ts")).toContain("#!/USR/BIN/ENV BUN")
    expect(run.run.stderr).not.toContain("changed while it converted")
    expect((await assets(project)).runs).toEqual([])
  })
})

test("an input a tool reports that cannot be read fails the conversion, naming it", async () => {
  await withProject("input-folder", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.report = ["assets/sub"]
    })
    let run = await sol(project, ["assets"])
    expect(run.code).toBe(1)
    expect(run.stderr).toContain("assets/a.txt: ./scripts/upper.ts: the input assets/sub it reported cannot be read: it is a directory, not a file")
    expect(run.stderr.split("\n").filter((line) => line === "assets/a.txt: run").length).toBe(1)
  })
})

test("solidrt.assets.maxFilesPerConversion bounds each list of a result, and a raised bound converts", async () => {
  await withProject("files-bound", async (project) => {
    // assets/a.txt reads assets/part.inc and reports one more input: two
    // inputs, one over a bound of 1.
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.report = ["assets/plain.bin"]
      solidrt.assets.maxFilesPerConversion = 1
    })
    let over = await sol(project, ["assets"])
    expect(over.code).toBe(1)
    expect(over.stderr).toContain(`assets/a.txt: ./scripts/upper.ts: The result's "inputs" lists 2 files, over the limit of 1 (solidrt.assets.maxFilesPerConversion)`)
    await editConfig(project, (solidrt) => {
      solidrt.assets.maxFilesPerConversion = 2
    })
    let raised = await assets(project)
    expect(raised.runs).toContain("assets/a.txt")
    expect(await textOf(raised.built, "assets/a.txt")).toBe("ALPHA\nPART\n")
  })
})

test("a record holds more than the result it is made of, and reads back under the bound that took the result", async () => {
  await withProject("record-bound", async (project) => {
    // One input of a long path (not there: an input that is gone hashes as
    // null), under a bound of one file: the result is within its 1024
    // bytes, and the record made of it, with the source's path, the tool,
    // the key, the output's hash and the input's, is over them.
    let long = `assets/${Array.from({ length: 8 }, (_, i) => `${i}`.repeat(96)).join("/")}/x.inc`
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.splice(1, 1)
      solidrt.assets.files[0].options = { report: [long] }
      solidrt.assets.maxFilesPerConversion = 1
    })
    let first = await assets(project)
    expect(first.runs).toEqual(["assets/a.txt", "assets/b.txt", "assets/sub/c.rev"])
    let second = await assets(project)
    expect(second.runs).toEqual([])
    expect(second.run.stderr).toContain("assets/a.txt  ./scripts/upper.ts -> upper  fresh")
  })
})

test("a successful tool's stderr shows in the listing, each line after its source", async () => {
  await withProject("warn", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[2].options = { warn: "rev: mind the gap" }
    })
    let run = await assets(project)
    expect(run.runs).toEqual(["assets/a.txt", "assets/b.txt", "assets/sub/c.rev"])
    expect(run.run.stderr).toContain("assets/sub/c.rev: rev: mind the gap\n")
  })
})

test("sources that fail hash the other files once per batch, not once each", async () => {
  await withProject("failing-many", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files.push({ match: "assets/failing/*.txt", tool: UPPER, options: { fail: true } })
    })
    await dir(join(project, "assets/failing")).create()
    for (let n = 0; n < FAILING_SOURCES; n++) await file(join(project, `assets/failing/f${n}.txt`)).write(`f${n}\n`)
    let timed = async () => {
      let started = Date.now()
      let run = await sol(project, ["assets", "--dev"])
      expect(run.code).toBe(1)
      expect(run.stderr).toContain(`Converting failed for ${FAILING_SOURCES} of the assets`)
      return Date.now() - started
    }
    // The first run prepares the tools.
    await timed()
    let without = await timed()
    await dir(join(project, "assets/large")).create()
    let large = Array.from({ length: LARGE_FILES }, (_, n) => join(project, `assets/large/l${n}.bin`))
    for (let at of large) await file(at).write(new Uint8Array(LARGE_FILE_BYTES).fill(large.indexOf(at)))
    // One hash of every large file, as the stage hashes them (one at a
    // time: each fills the hashing lane's bytes).
    let started = Date.now()
    for (let at of large) await hashFile(at)
    let hashOnce = Date.now() - started
    let withLarge = await timed()
    let extra = withLarge - without
    if (extra >= LARGE_HASHES_ALLOWED * hashOnce) throw new Error(`The large files cost ${extra} ms, ${(extra / hashOnce).toFixed(1)} times a hash of them (${hashOnce} ms)`)
  })
})

test("the prune leaves another process's atomic writes alone", async () => {
  let root = join(await realpath("."), "prune-temporaries")
  await rm(root, { recursive: true, force: true })
  try {
    let layout = cacheLayout(root)
    for (let folder of [layout.records, layout.pins]) await dir(folder).create()
    // What flux:fs writes before its rename: `.<name>.<pid>.<n>.tmp`.
    let record = join(layout.records, `.${await sha256Hex("assets/x.txt")}.json.${pid}.1.tmp`)
    let pin = join(layout.pins, `.${pid}.json.${pid}.2.tmp`)
    await file(record).write("{")
    await file(pin).write("{")
    expect(await prune(layout, new Set(), 0, 0)).toBe(true)
    expect(await file(record).exists()).toBe(true)
    expect(await file(pin).exists()).toBe(true)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test("the stage pins the built tree for the process it names, against another process's prune", async () => {
  await withProject("pin-for", async (project) => {
    let cli = await cliDir()
    // The stage script as a bun flow runs it (lib/assets.ts).
    let script = join(project, "stage.js")
    let build = await command("bun", ["build", join(cli, "src/stage/main.ts"), "--target=browser", "--format=esm", "--external", "flux:*", "--outfile", script]).output()
    if (!build.success) throw new Error(`Could not build the stage: ${String(build.stderr)}`)
    // The process the pin is for: it lives through the test.
    let owner = command("bun", ["-e", "setTimeout(() => {}, 60000)"]).spawn()
    await owner.stdin.close()
    try {
      let staged = await command(execPath!, [script, "--json", "--pin", String(owner.pid)], {
        cwd: project,
        env: { SOLIDRT_CLI: cli, SOLIDRT_BUN: "bun" },
      }).output()
      if (!staged.success) throw new Error(`The stage failed:\n${String(staged.stderr)}`)
      let tree = JSON.parse(String(staged.stdout)) as AssetsOutput
      let shipped = tree.assets.find((asset) => asset.path === "assets/a.txt")!.file
      // Another process converts a.txt again and prunes: the earlier
      // object is old and no record names it, but the pin does.
      await file(join(project, "assets/a.txt")).write("alpha two\n")
      await age(shipped, 2 * PRUNE_GRACE_MS)
      expect((await assets(project)).runs).toEqual(["assets/a.txt"])
      expect(await file(shipped).exists()).toBe(true)
    } finally {
      owner.kill()
    }
  })
})

test("a bun flow has the stage pin its built tree for it while it runs", async () => {
  await withProject("pin-flow", async (project) => {
    await dir(join(project, "assets/many")).create()
    for (let n = 0; n < PIN_PLAIN_FILES; n++) await file(join(project, `assets/many/f${n}.bin`)).write(`${n}\n`)
    let pins = join(project, ".solidrt-data", "assets", "pins")
    // stdout is not read until the pin was seen: the command waits in its
    // write of the tree, after the stage ended, before it removes its pin.
    let child = command("bun", [join(await cliDir(), "bin", "sol"), "assets", "--json"], { cwd: project, timeoutMs: msLeft() }).spawn()
    await child.stdin.close()
    let stderr = new Response(child.stderr).text()
    let stdout: Promise<string> | null = null
    try {
      let end = Date.now() + msLeft()
      let names: string[] = []
      while ((names = await filesBelow(pins)).length === 0) {
        if (Date.now() > end) throw new Error("No pin while sol assets ran")
        await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
      }
      expect(names).toEqual([`${child.pid}.json`])
      let pinned = (await file(join(pins, names[0]!)).json()) as { objects: string[] }
      stdout = new Response(child.stdout).text()
      let tree = JSON.parse(await stdout) as AssetsOutput
      expect((await child.status()).code).toBe(0)
      let converted = tree.assets.find((asset) => asset.path === "assets/a.txt")!
      expect(pinned.objects).toContain(converted.sha256)
      expect(await filesBelow(pins)).toEqual([])
    } finally {
      // Read on a failure too: an exit flushes what the command wrote.
      stdout ??= new Response(child.stdout).text()
      child.kill()
      await Promise.all([stdout, stderr])
    }
  })
})

test("a SIGTERM to sol assets ends its stage and its tool, and leaves no pin", async () => {
  // flux:process signals are Unix only, and bun's kill() on Windows ends
  // the stage without its tools (open question 3 of the plan).
  if (platform === "win32") return
  await withProject("sigterm", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[2].options = { waitMs: LONG_WAIT_MS }
    })
    let run = await startSol(project, ["assets"])
    let tool: number | null = null
    try {
      let line = await lineOf(run, "assets/sub/c.rev: pid ")
      tool = Number(line.text.slice(line.text.lastIndexOf(" ") + 1))
      await lineOf(run, "assets/sub/c.rev: read")
      let signalled = await command("kill", ["-TERM", String(run.pid)]).output()
      expect(signalled.success).toBe(true)
      expect((await run.done).code).toBe(signalExitCode("SIGTERM"))
      let end = Date.now() + STOP_GRACE_MS
      while (alive(tool) && Date.now() < end) await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS))
      expect(alive(tool)).toBe(false)
      expect(await filesBelow(join(project, ".solidrt-data", "assets", "pins"))).toEqual([])
    } finally {
      if (tool !== null && alive(tool)) kill(tool)
    }
  })
})
