// The atlas converter of @solidrt/2d (`2d/atlas`, packages/2d/tools/atlas.ts)
// through the asset stage, as an app uses it: a copy of fixtures/assets-app
// gets the 2d package's fixture maps (a Starling XML and a TexturePacker
// JSON map of one sheet) under assets/, and a rule in
// `solidrt.assets.files` binds them to the tool, which declares no default
// sources. `sol assets` builds the frame table under each map's own path,
// the dev server's /assets/ route serves it, and an app test under `sol
// test` reads it and draws through namedFrames (app-tests/atlas.test.tsx).
// Without the rule the map ships as it is. The tool is found as a module
// is resolved, upward from the copy, in the workspace's node_modules.
import { expect, test } from "flux:test"
import { dir, file } from "flux:fs"
import { join } from "flux:path"
import { assets, cliDir, DATA_DIR, editConfig, sol, textOf, withProject } from "./assets-harness.ts"
import { BUNDLED, get, lineIndex, until, withServer } from "./dev-harness.ts"

// What `sol test` prints when this machine has no dev client to run an app
// test on (lib/util.ts, requireBinary), as in asset-flows.test.ts.
const NO_CLIENT = "Could not find solidrt-go binary"

const XML_MAP = "assets/hero.xml"
const JSON_MAP = "assets/hero.json"
const RULES = [
  { match: "assets/*.xml", tool: "2d/atlas" },
  { match: "assets/*.json", tool: "2d/atlas" },
]

/** A file of the 2d package's atlas fixtures, as text. */
async function fixture(name: string): Promise<string> {
  return file(join(await cliDir(), "..", "2d", "tests", "fixtures", "atlas", name)).text()
}

/** The two maps written into `project`, and the rules that bind them
 * appended to its own. */
async function addMaps(project: string): Promise<void> {
  await file(join(project, XML_MAP)).write(await fixture("hero.xml"))
  await file(join(project, JSON_MAP)).write(await fixture("hero.json"))
  await editConfig(project, (solidrt) => {
    solidrt.assets.files.push(...RULES)
  })
}

test("sol assets builds each bound map's frame table under the map's path, and an unbound map ships as it is", async () => {
  await withProject("atlas-assets", async (project) => {
    await addMaps(project)
    let table = await fixture("hero.frames.json")
    let { built, run } = await assets(project)
    expect(await textOf(built, XML_MAP)).toBe(table)
    expect(await textOf(built, JSON_MAP)).toBe(table)
    for (let map of [XML_MAP, JSON_MAP]) expect(run.stderr).toContain(`${map}  2d/atlas -> frames`)

    // The tool declares no sources: without the rule, no tool takes the map.
    await editConfig(project, (solidrt) => {
      solidrt.assets.files = solidrt.assets.files.filter((rule: { tool: unknown }) => rule.tool !== "2d/atlas")
    })
    let plain = await assets(project)
    expect(await textOf(plain.built, XML_MAP)).toBe(await fixture("hero.xml"))
  })
})

test("the dev server serves a bound map's frame table under the map's path", async () => {
  let table = await fixture("hero.frames.json")
  await withServer(
    "atlas-dev",
    (solidrt) => {
      solidrt.assets.files.push(...RULES)
    },
    async (server) => {
      await until(server, "first push", () => lineIndex(server, BUNDLED) >= 0)
      expect(await get(server, `/${XML_MAP}`)).toEqual({ status: 200, text: table })
      expect(await get(server, `/${JSON_MAP}`)).toEqual({ status: 200, text: table })
    },
    { [XML_MAP]: await fixture("hero.xml"), [JSON_MAP]: await fixture("hero.json") },
  )
})

test("an app test reads the converted map and draws through namedFrames", async () => {
  await withProject("atlas-app", async (project) => {
    await addMaps(project)
    await dir(join(project, "tests")).create()
    await file(join(project, "tests", "atlas.test.tsx")).write(await file(join(project, "app-tests", "atlas.test.tsx")).bytes())
    let run = await sol(project, ["test", "tests/atlas.test.tsx"])
    // The app's stage (named after the test file) is written before the
    // client is looked for.
    expect(await file(join(project, DATA_DIR, "test", "atlas", XML_MAP)).text()).toBe(await fixture("hero.frames.json"))
    let output = `${run.stdout}${run.stderr}`
    if (output.includes(NO_CLIENT)) return
    if (run.code !== 0 || !output.includes("1 passed")) throw new Error(`The app test failed:\n${output}`)
  })
})
