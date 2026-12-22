// The rules `sol tool` reads a source and a tool file by (src/tool/pick.ts):
// an installed tool by its `<pkg>/<name>`, a project's script by its path,
// told apart by the `.ts` suffix a name never has; the host each runs
// under is the file's suffix; the installed tools are found as Node
// resolves a package, from the project's folder upward.
import { test, expect } from "flux:test"
import { declarationOf, hostOf, installedTools, isScriptPath, isToolFile, nameOf } from "../src/tool/pick.ts"

test("a source ending in .ts is a script path, an installed tool's name is not", () => {
  expect(isScriptPath("./scripts/bake.flux.ts")).toBe(true)
  expect(isScriptPath("scripts/bake.ts")).toBe(true)
  expect(isScriptPath("/abs/scripts/bake.ts")).toBe(true)
  expect(isScriptPath("3d/model")).toBe(false)
  expect(isScriptPath("3d/model.flux")).toBe(false)
  expect(isScriptPath("components/qrcode.tsx")).toBe(false)
})

test("a tool file is a .ts that is not a declaration, named without its suffix", () => {
  expect(isToolFile("model.flux.ts")).toBe(true)
  expect(isToolFile("environment.ts")).toBe(true)
  expect(isToolFile("tool-env.d.ts")).toBe(false)
  expect(isToolFile("README.md")).toBe(false)
  expect(nameOf("model.flux.ts")).toBe("model")
  expect(nameOf("environment.ts")).toBe("environment")
})

test("the suffix picks the host, for an installed tool and a project's script alike", () => {
  expect(hostOf("model.flux.ts")).toBe("flux")
  expect(hostOf("environment.ts")).toBe("bun")
  expect(hostOf("./scripts/bake-character.flux.ts")).toBe("flux")
  expect(hostOf("scripts/fetch-assets.ts")).toBe("bun")
})

test("a tool's declaration sits beside it, named without the host suffix", () => {
  expect(declarationOf("model.flux.ts")).toBe("model.tool.json")
  expect(declarationOf("/x/tools/splat.ts")).toBe("/x/tools/splat.tool.json")
  expect(declarationOf("./scripts/rig.flux.ts")).toBe("./scripts/rig.tool.json")
})

// A directory listing as installedTools reads it: the entries of each
// folder, none for a folder that is not there.
function listing(tree: Record<string, string[]>): (dir: string) => string[] {
  return (dir) => tree[dir] ?? []
}

test("the project's own node_modules holds its tools, each with its declaration when it ships one", async () => {
  let tools = await installedTools(
    "/work/app",
    listing({
      "/work/app/node_modules/@solidrt": ["3d", "core"],
      "/work/app/node_modules/@solidrt/3d/tools": ["model.flux.ts", "model.tool.json", "splat.ts", "notes.d.ts", "README.md"],
    }),
  )
  expect(tools).toEqual([
    { name: "3d/model", script: "/work/app/node_modules/@solidrt/3d/tools/model.flux.ts", host: "flux", declaration: "/work/app/node_modules/@solidrt/3d/tools/model.tool.json" },
    { name: "3d/splat", script: "/work/app/node_modules/@solidrt/3d/tools/splat.ts", host: "bun", declaration: null },
  ])
})

test("a package two levels up is found, as a workspace member finds the hoisted packages", async () => {
  let tools = await installedTools(
    "/repo/packages/3d/demos",
    listing({
      "/repo/node_modules/@solidrt": ["3d"],
      "/repo/node_modules/@solidrt/3d/tools": ["environment.ts"],
    }),
  )
  expect(tools.map((t) => [t.name, t.script])).toEqual([["3d/environment", "/repo/node_modules/@solidrt/3d/tools/environment.ts"]])
})

test("the nearer copy of a package wins, tools or not, and other packages still come from above", async () => {
  let tools = await installedTools(
    "C:\\repo\\app",
    listing({
      "C:\\repo\\app/node_modules/@solidrt": ["3d"],
      "C:\\repo\\app/node_modules/@solidrt/3d/tools": ["model.flux.ts"],
      "C:\\repo/node_modules/@solidrt": ["3d", "cli"],
      "C:\\repo/node_modules/@solidrt/3d/tools": ["model.flux.ts", "splat.ts"],
      "C:\\repo/node_modules/@solidrt/cli/tools": ["strip-glsl.ts"],
    }),
  )
  expect(tools.map((t) => t.script)).toEqual(["C:\\repo\\app/node_modules/@solidrt/3d/tools/model.flux.ts", "C:\\repo/node_modules/@solidrt/cli/tools/strip-glsl.ts"])
})

test("no package anywhere up to the root is no tool", async () => {
  let asked: string[] = []
  let tools = await installedTools("/a/b", (dir) => {
    asked.push(dir)
    return []
  })
  expect(tools).toEqual([])
  expect(asked).toEqual(["/a/b/node_modules/@solidrt", "/a/node_modules/@solidrt", "/node_modules/@solidrt"])
})
