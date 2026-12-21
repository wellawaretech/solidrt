// The build flows ship the assets the stage built (lib/assets.ts): `sol
// pack` (here its --app form, which goes through buildPackFolder like the
// folder, the single file, the APK and the iOS bundle) and the staged run
// dir of `sol render`, on a copy of fixtures/assets-app. Every manifest
// entry's sha256 is the hash of the file shipped under its path, a
// converted file holds the converted bytes, and a consumed file is absent.
// The fixture's own app test runs under `sol test` on a copy too, and the
// copy never takes the build state a run in the fixture left.
import { expect, test } from "flux:test"
import { dir, file, realpath } from "flux:fs"
import { join } from "flux:path"
import { sha256 } from "../src/stage/names.ts"
import { stripGlslComments } from "../src/bundle/glsl-comments.ts"
import { copyProject, DATA_DIR, editConfig, removeTree, sol, withProject } from "./assets-harness.ts"

// What `sol test` prints when this machine has no dev client to run an app
// test on (lib/util.ts, requireBinary): the CI job of the flux tests builds
// none, and the stage is checked without it.
const NO_CLIENT = "Could not find solidrt-go binary"

// The .solapp trailer (src/pack/trailer.ts): the table offset (u64), the
// section count (u32) and the magic, at the end of the file.
const MAGIC = [0x53, 0x4f, 0x4c, 0x49, 0x44, 0x52, 0x54, 0x88, 0x44]
const TAIL_BYTES = 12
const SECTION_MANIFEST = 1
// A table entry: kind (u32), offset (u64), length (u64), name length (u16).
const ENTRY_HEAD_BYTES = 22

type Manifest = { assets?: { path: string; sha256: string; size: number }[] }

/** The manifest and the files of a .solapp, by section name. */
function sections(bytes: Uint8Array): { manifest: Manifest; files: Map<string, Uint8Array> } {
  let view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let tail = bytes.length - MAGIC.length - TAIL_BYTES
  expect([...bytes.subarray(bytes.length - MAGIC.length)]).toEqual(MAGIC)
  let at = Number(view.getBigUint64(tail, true))
  let count = view.getUint32(tail + 8, true)
  let manifest: Manifest = {}
  let files = new Map<string, Uint8Array>()
  for (let i = 0; i < count; i++) {
    let kind = view.getUint32(at, true)
    let offset = Number(view.getBigUint64(at + 4, true))
    let length = Number(view.getBigUint64(at + 12, true))
    let nameLength = view.getUint16(at + 20, true)
    let name = new TextDecoder().decode(bytes.subarray(at + ENTRY_HEAD_BYTES, at + ENTRY_HEAD_BYTES + nameLength))
    let body = bytes.subarray(offset, offset + length)
    if (kind === SECTION_MANIFEST) manifest = JSON.parse(new TextDecoder().decode(body))
    else files.set(name, body)
    at += ENTRY_HEAD_BYTES + nameLength
  }
  return { manifest, files }
}

/** Every manifest entry under assets/ is the file shipped under its path. */
async function expectManifestMatches(manifest: Manifest, read: (path: string) => Promise<Uint8Array>) {
  let assets = (manifest.assets ?? []).filter((asset) => asset.path.startsWith("assets/"))
  expect(assets.length > 0).toBe(true)
  for (let asset of assets) {
    let bytes = await read(asset.path)
    expect([asset.path, await sha256(bytes), bytes.length]).toEqual([asset.path, asset.sha256, asset.size])
  }
}

const SHADER = "void main() { // the entry\n  gl_FragColor = vec4(1.0); /* white */\n}\n"

test("a pack ships the converted files under their sources' paths and leaves out what was consumed", async () => {
  await withProject("pack", async (project) => {
    await editConfig(project, (solidrt) => {
      solidrt.assets.files[1].options.consume = true
    })
    let out = join(project, "app.solapp")
    let run = await sol(project, ["pack", "--app", "-o", out])
    if (run.code !== 0) throw new Error(`sol pack failed:\n${run.stdout}${run.stderr}`)
    let { manifest, files } = sections(await file(out).bytes())
    await expectManifestMatches(manifest, async (path) => files.get(path)!)
    let text = (path: string) => new TextDecoder().decode(files.get(path))
    expect(text("assets/a.txt")).toBe("ALPHA\nPART\n")
    expect(text("assets/sub/c.rev")).toBe("string\n")
    expect(text("assets/shader.glsl")).toBe(stripGlslComments([SHADER])[0]!)
    expect(text("assets/plain.bin")).toBe("plain bytes\n")
    expect(files.has("assets/part.inc")).toBe(false)
    expect((manifest.assets ?? []).some((asset) => asset.path === "assets/part.inc")).toBe(false)
  })
})

test("a render stages the converted files with a manifest that names them", async () => {
  await withProject("render", async (project) => {
    // The stage dir is written before the runner is looked for, so it is
    // there whether or not this machine has the dev client to render with.
    await sol(project, ["render", "--duration", "1", "--fps", "1", "--output", join(project, "frames")])
    let stage = join(project, ".solidrt-data", "render")
    let manifest = (await file(join(stage, "manifest.json")).json()) as Manifest
    await expectManifestMatches(manifest, (path) => file(join(stage, path)).bytes())
    expect(await file(join(stage, "assets/b.txt")).text()).toBe("BETA\n")
    expect(await file(join(stage, "assets/shader.glsl")).text()).toBe(stripGlslComments([SHADER])[0]!)
  })
})

test("the fixture's app test reads the converted assets under sol test, on a copy", async () => {
  await withProject("app-test", async (project) => {
    // Moved into the copy's tests/, where `sol test` runs it as an app test
    // of the copy's project.
    await dir(join(project, "tests")).create()
    await file(join(project, "tests", "assets.test.tsx")).write(await file(join(project, "app-tests", "assets.test.tsx")).bytes())
    let run = await sol(project, ["test", "tests/assets.test.tsx"])
    // The app's stage is written before the client is looked for.
    let stage = join(project, DATA_DIR, "test", "assets")
    let manifest = (await file(join(stage, "manifest.json")).json()) as Manifest
    await expectManifestMatches(manifest, (path) => file(join(stage, path)).bytes())
    expect(await file(join(stage, "assets/a.txt")).text()).toBe("ALPHA\nPART\n")
    let output = `${run.stdout}${run.stderr}`
    if (!output.includes(NO_CLIENT) && run.code !== 0) throw new Error(`The app test failed:\n${output}`)
  })
})

test("a copy of a project leaves out its build state", async () => {
  let root = join(await realpath("."), "copy-unit")
  await removeTree(root)
  try {
    let from = join(root, "from")
    let to = join(root, "to")
    await dir(join(from, DATA_DIR, "assets", "records")).create()
    await dir(join(from, "assets", "sub")).create()
    await file(join(from, DATA_DIR, "assets", "records", "stale.json")).write("{}")
    await file(join(from, "assets", "sub", "a.txt")).write("a")
    await file(join(from, "package.json")).write("{}")
    await copyProject(from, to)
    expect(await file(join(to, "assets", "sub", "a.txt")).text()).toBe("a")
    expect(await file(join(to, "package.json")).text()).toBe("{}")
    expect(await dir(join(to, DATA_DIR)).exists()).toBe(false)
  } finally {
    await removeTree(root)
  }
})
