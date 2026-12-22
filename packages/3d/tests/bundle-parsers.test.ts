// An app that loads a model ships no parser of an outside format: the
// runtime entry of @solidrt/3d reaches its model vocabulary through
// src/model-types.ts and never src/gltf.ts, its splat container through
// src/splat-file.ts and never src/splat-bake.ts (the capture parsers), and
// its environment container through src/environment-file.ts and never
// src/environment-bake.ts (the .hdr decoder). Only the build-time entries
// (@solidrt/3d/model, @solidrt/3d/splat, @solidrt/3d/environment) and the
// conversion tools import those. Checked on the real build of a model
// example (`sol bundle --json` of this checkout, the code and the modules
// it was built from, in this package as its project): the module graph
// holds no parser file, whatever the bundler's tree shaking would drop,
// and the code holds none of the parsers' error strings. The 2d package's
// guard of its build-time entry is tests/atlas-tool.test.ts in that
// package.
import { expect, test } from "flux:test"
import { packageDir, runSol } from "../../cli/tests/run-harness.ts"
import type { BundleOutput } from "../../cli/src/types/bundle"

// How long the bundle may take: seconds, within flux:test's cap on one
// test (30 s, DEFAULT_TIMEOUT in flux/src/test_plugins/host.rs).
const BUNDLE_TIMEOUT_MS = 25000

// Each parser module of the package, the runtime container beside it
// (the positive control: the bundle does load the runtime side) and the
// prefix of every error the parser throws.
const PARSERS = [
  { parser: "/3d/src/gltf.ts", runtime: "/3d/src/model-file.ts", error: "parseGltf:" },
  { parser: "/3d/src/splat-bake.ts", runtime: "/3d/src/splat-file.ts", error: "parseSplat:" },
  { parser: "/3d/src/environment-bake.ts", runtime: "/3d/src/environment-file.ts", error: "decodeHdr:" },
]

test("a bundle of a model example neither loads nor holds an outside-format parser", async () => {
  let project = await packageDir("@solidrt/3d")
  let run = await runSol(project, ["bundle", "examples/model.tsx", "--project", "--json"], BUNDLE_TIMEOUT_MS)
  if (run.code !== 0) throw new Error(`sol bundle failed:\n${run.stdout}${run.stderr}`)
  let output: BundleOutput = JSON.parse(run.stdout)
  let modules = output.inputs.map((path) => path.replaceAll("\\", "/"))
  // The bundle is the example's: it loads the model, splat and
  // environment modules of the package.
  for (let path of ["/3d/src/model.ts", "/3d/src/splat.ts", "/3d/src/environment.ts"]) {
    expect(modules.some((module) => module.endsWith(path))).toBe(true)
  }
  expect(output.code.includes("loadModel: ")).toBe(true)
  for (let { parser, runtime, error } of PARSERS) {
    expect(modules.some((module) => module.endsWith(runtime))).toBe(true)
    expect(modules.filter((module) => module.endsWith(parser))).toEqual([])
    expect(output.code.includes(error)).toBe(false)
  }
})
