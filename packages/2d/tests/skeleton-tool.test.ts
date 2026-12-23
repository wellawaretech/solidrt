// sol tool 2d/skeleton (tools/skeleton.ts) as a user meets it: run under
// bun through flux:subprocess, in both forms, over a project folder in the
// test host's sandbox (the fixtures copied under assets/). The hand-run
// form and the converting form write the same file; the example's
// checked-in skeleton-rig.sol2s is what the tool bakes from its source;
// the source's map as a
// frame table, a TexturePacker JSON map, a Starling XML map and a
// DragonBones texture JSON map give the same vertices; the result lists
// the map in `inputs` and nothing in `consumed`; an export of another
// tool is refused; the declaration passes
// the contract's check; a source over maxBytes, a map over maxMapBytes, a
// map path that leaves the project, a rotated region, a frame table entry
// with a malformed anchor or trim and an unknown option exit 1, name the
// file and write nothing; a frame named "meta" keeps a table a table. The project folder is
// removed on every outcome.
import { expect, test } from "flux:test"
import { dir, file, realpath, rm } from "flux:fs"
import { join } from "flux:path"
import { which } from "flux:subprocess"
import { CONVERT_VERSION, convertResult, toolDeclaration } from "@solidrt/core/convert"
import { packageDir, runCommand, type Run } from "../../cli/tests/run-harness.ts"
import { decodeSkeleton } from "../src/skeleton-file.ts"

// How long one run of the tool may take: a conversion of a fixture is
// milliseconds; this bounds a hung child.
const TOOL_TIMEOUT_MS = 30_000

let bun = which("bun")
let pkg = await packageDir("@solidrt/2d")
let sandbox = await realpath(".")
let tool = join(pkg, "tools", "skeleton.ts")
let fixture = (name: string) => join(pkg, "tests", "fixtures", "skeleton", name)

async function runTool(args: string[], cwd: string): Promise<Run> {
  if (bun === null) throw new Error("bun is not on the PATH")
  return runCommand(bun, [tool, ...args], cwd, TOOL_TIMEOUT_MS)
}

// A project folder with the fixtures under assets/ (the source's map
// renamed by `map`), removed on every outcome.
async function withProject(body: (project: string) => Promise<void>, map = "rig.frames.json"): Promise<void> {
  let project = join(sandbox, "skeleton-project")
  try {
    await dir(join(project, "assets")).create()
    let source = (await file(fixture("rig.skeleton.json")).json()) as Record<string, unknown>
    source.atlas = "assets/" + map
    await file(join(project, "assets", "rig.skeleton.json")).write(JSON.stringify(source))
    for (let name of ["rig.frames.json", "rig-packer.json", "rig.xml", "rig_tex.json", "dragonbones_ske.json"]) {
      await file(join(project, "assets", name)).write(await file(fixture(name)).bytes())
    }
    await body(project)
  } finally {
    await rm(project, { recursive: true, force: true })
  }
}

// A request as the caller writes it, for a source below `project`.
let request = (project: string, source: string, options: Record<string, unknown>) => ({
  version: CONVERT_VERSION,
  project,
  source,
  output: join(project, "out.sol2s"),
  result: join(project, "result.json"),
  options,
  cache: project,
  profile: "dev",
})

async function convert(project: string, source: string, options: Record<string, unknown>): Promise<Run> {
  let requestFile = join(project, "request.json")
  await file(requestFile).write(JSON.stringify(request(project, source, options)))
  return runTool(["--convert", requestFile], project)
}

test("the hand-run form and the converting form write the same file, with the map as an input", async () => {
  await withProject(async project => {
    let hand = await runTool(["assets/rig.skeleton.json", "-o", "hand.sol2s"], project)
    expect(hand.stderr).toBe("")
    expect(hand.code).toBe(0)
    expect(hand.stdout).toBe("hand.sol2s: 3 bones, 3 slots, 2 skins, 1 clip of 35 keys, 26 vertices\n")
    let run = await convert(project, "assets/rig.skeleton.json", {})
    expect(run.stderr).toBe("")
    expect(run.code).toBe(0)
    let byHand = await file(join(project, "hand.sol2s")).bytes()
    let converted = await file(join(project, "out.sol2s")).bytes()
    expect(Array.from(converted)).toEqual(Array.from(byHand))
    expect(decodeSkeleton(converted).bones.length).toBe(3)
    let written = await file(join(project, "result.json")).json()
    expect(written).toEqual({ inputs: ["assets/rig.frames.json"], consumed: [], cache: [] })
    expect(convertResult(written)).toEqual(written)
  })
})

test("the example's checked-in skeleton is what the tool bakes from its source", async () => {
  // The source names its map from the repository root, so the tool runs
  // there; the bake goes to the sandbox.
  let root = join(pkg, "..", "..")
  let out = join(sandbox, "example-rig.sol2s")
  try {
    let run = await runTool(["packages/2d/examples/skeleton-rig.skeleton.json", "-o", out], root)
    expect(run.stderr).toBe("")
    expect(run.code).toBe(0)
    let baked = await file(out).bytes()
    let checkedIn = await file(join(pkg, "examples", "skeleton-rig.sol2s")).bytes()
    expect(Array.from(baked)).toEqual(Array.from(checkedIn))
    expect(decodeSkeleton(baked).clips.map(c => c.name).sort()).toEqual(["idle", "walk", "wave"])
  } finally {
    await rm(out, { force: true })
  }
})

test("the four forms of the map give the same vertices", async () => {
  let baked: number[][] = []
  for (let map of ["rig.frames.json", "rig-packer.json", "rig.xml", "rig_tex.json"]) {
    await withProject(async project => {
      let run = await convert(project, "assets/rig.skeleton.json", {})
      expect(run.stderr).toBe("")
      expect(run.code).toBe(0)
      baked.push(Array.from(decodeSkeleton(await file(join(project, "out.sol2s")).bytes()).vertices))
    }, map)
  }
  for (let other of baked.slice(1)) expect(other).toEqual(baked[0]!)
})

test("an export of another tool is refused with the file named and nothing written", async () => {
  await withProject(async project => {
    let run = await convert(project, "assets/dragonbones_ske.json", { rate: 10 })
    expect(run.code).toBe(1)
    expect(run.stderr).toContain("an export of another tool (DragonBones, Spine) is not read")
    expect(await file(join(project, "out.sol2s")).exists()).toBe(false)
  })
})

test("skeleton.tool.json declares the converting form over *.skeleton.json", async () => {
  let declaration = toolDeclaration(await file(join(pkg, "tools", "skeleton.tool.json")).json())
  expect(declaration).toEqual({ convert: CONVERT_VERSION, writes: "sol2s", sources: ["**/*.skeleton.json"] })
})

test("a bound, a map outside the project, a rotated region and a wrong option fail with the file named and nothing written", async () => {
  await withProject(async project => {
    let out = join(project, "out.sol2s")
    let failed = async (run: Run, needle: string) => {
      expect(run.code).toBe(1)
      expect(run.stderr).toContain(needle)
      expect(await file(out).exists()).toBe(false)
    }
    await failed(await convert(project, "assets/rig.skeleton.json", { maxBytes: 10 }), "over the limit of 10 (maxBytes)")
    await failed(await convert(project, "assets/rig.skeleton.json", { maxMapBytes: 10 }), "assets/rig.frames.json is")
    await failed(await convert(project, "assets/rig.skeleton.json", { rotate: true }), "rotate")
    let source = (await file(join(project, "assets", "rig.skeleton.json")).json()) as Record<string, unknown>
    await file(join(project, "assets", "out.skeleton.json")).write(JSON.stringify({ ...source, atlas: "../rig.xml" }))
    await failed(await convert(project, "assets/out.skeleton.json", {}), "not a path inside the project")
    let packer = (await file(join(project, "assets", "rig-packer.json")).json()) as { frames: Record<string, { rotated: boolean }> }
    packer.frames.torso!.rotated = true
    await file(join(project, "assets", "rotated.json")).write(JSON.stringify(packer))
    await file(join(project, "assets", "out.skeleton.json")).write(JSON.stringify({ ...source, atlas: "assets/rotated.json" }))
    await failed(await convert(project, "assets/out.skeleton.json", {}), "assets/rotated.json: Frame 'torso' is rotated")
    let hand = await runTool(["assets/rig.skeleton.json", "--max-map-bytes", "10"], project)
    expect(hand.code).toBe(1)
    expect(hand.stderr.startsWith("assets/rig.skeleton.json: ")).toBe(true)
    // A frame table: an entry's anchor and trim are checked, and a frame
    // named "meta" keeps it a table.
    let table = (await file(join(project, "assets", "rig.frames.json")).json()) as Record<string, Record<string, unknown>>
    await file(join(project, "assets", "out.frames.json")).write(JSON.stringify({ ...table, torso: { ...table.torso, anchorX: "left" } }))
    await file(join(project, "assets", "out.skeleton.json")).write(JSON.stringify({ ...source, atlas: "assets/out.frames.json" }))
    await failed(await convert(project, "assets/out.skeleton.json", {}), "entry \"torso\" has an anchorX that is not a finite number")
    await file(join(project, "assets", "out.frames.json")).write(JSON.stringify({ ...table, torso: { ...table.torso, trim: { x: 0 } } }))
    await failed(await convert(project, "assets/out.skeleton.json", {}), "entry \"torso\" has a trim that is not { x, y, w, h }")
    await file(join(project, "assets", "out.frames.json")).write(JSON.stringify({ ...table, meta: { x: 0, y: 0, w: 1, h: 1 } }))
    let meta = await convert(project, "assets/out.skeleton.json", {})
    expect(meta.stderr).toBe("")
    expect(meta.code).toBe(0)
  })
})
