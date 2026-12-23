// The skeleton bake of @solidrt/2d (`2d/skeleton`,
// packages/2d/tools/skeleton.ts) through the asset stage, as an app uses
// it: a copy of fixtures/assets-app gets the 2d package's skeleton
// fixtures under assets/ - a `.skeleton.json` source naming a Starling XML
// map, which a rule binds to `2d/atlas` - and no rule for the source: the
// tool's declared `**/*.skeleton.json` binds it. `sol assets` bakes the
// `.sol2s` under the source's path from the map itself, the map keeps
// shipping as the frame table `2d/atlas` makes of it, and a change to the
// map bakes the skeleton again.
import { expect, test } from "flux:test"
import { file } from "flux:fs"
import { join } from "flux:path"
import { assets, cliDir, editConfig, textOf, withProject } from "./assets-harness.ts"

const SOURCE = "assets/rig.skeleton.json"
const MAP = "assets/rig.xml"

/** A file of the 2d package's skeleton fixtures, as text. */
async function fixture(name: string): Promise<string> {
  return file(join(await cliDir(), "..", "2d", "tests", "fixtures", "skeleton", name)).text()
}

test("sol assets bakes a skeleton source from the map it names, and the map ships as its table", async () => {
  await withProject("skeleton-assets", async project => {
    let source = JSON.parse(await fixture("rig.skeleton.json")) as Record<string, unknown>
    source.atlas = MAP
    await file(join(project, SOURCE)).write(JSON.stringify(source))
    await file(join(project, MAP)).write(await fixture("rig.xml"))
    await editConfig(project, solidrt => {
      solidrt.assets.files.push({ match: "assets/*.xml", tool: "2d/atlas" })
    })
    let { built, run } = await assets(project)
    expect(run.stderr).toContain(`${SOURCE}  2d/skeleton -> sol2s`)
    let baked = built.get(SOURCE)
    if (baked === undefined) throw new Error(`${SOURCE} is not built: ${[...built.keys()].join(", ")}`)
    // A .sol2s: its magic, "SOLK" (the 2d package's tests read it back).
    let bytes = await file(baked.file).bytes()
    expect(new TextDecoder().decode(bytes.subarray(0, 4))).toBe("SOLK")
    // The map is an input, not consumed: it ships as 2d/atlas's table.
    expect(JSON.parse(await textOf(built, MAP))).toEqual(JSON.parse(await fixture("rig.frames.json")))
    // A change to the map bakes the skeleton again.
    let moved = (await fixture("rig.xml")).replace('name="torso" x="0" y="0"', 'name="torso" x="1" y="0"')
    await file(join(project, MAP)).write(moved)
    let again = await assets(project)
    expect(again.run.stderr).toContain(`${SOURCE}  2d/skeleton -> sol2s  converted`)
    let rebaked = await file(again.built.get(SOURCE)!.file).bytes()
    expect(Array.from(rebaked)).not.toEqual(Array.from(bytes))
  })
})
