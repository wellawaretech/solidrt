// How the asset stage binds a file under assets/ to a tool
// (src/stage/rules.ts): the project's rules in `solidrt.assets.files`, the
// last matching one winning, then the tools' declared `sources`, with the
// errors that name what is wrong; and the conversion loop's bounds beside
// them.
import { test, expect } from "flux:test"
import { matchesGlob } from "flux:path"
import {
  assetConfig,
  assetRules,
  bindAssets,
  CONVERT_TIMEOUT_MS,
  MAX_FILES_PER_CONVERSION,
  MAX_SETTLE_BATCHES,
  MAX_SETTLE_CONVERSIONS,
  unmatchedRulePatterns,
} from "../src/stage/rules.ts"

const PATHS = ["assets/car.glb", "assets/sky.hdr", "assets/hero.xml", "assets/raw/scan.ply", "assets/notes.txt"]
const DEFAULTS = [
  { name: "3d/model", sources: ["**/*.glb", "**/*.gltf"] },
  { name: "3d/environment", sources: ["**/*.hdr"] },
  { name: "3d/splat", sources: ["**/*.ply"] },
]

function toolOf(bindings: ReturnType<typeof bindAssets>, path: string): string | null {
  return bindings.find((b) => b.path === path)!.tool
}

test("without a rule, the declared sources bind a file, and a file no tool claims ships as it is", () => {
  let bindings = bindAssets(PATHS, [], DEFAULTS, matchesGlob)
  expect(toolOf(bindings, "assets/car.glb")).toBe("3d/model")
  expect(toolOf(bindings, "assets/sky.hdr")).toBe("3d/environment")
  expect(toolOf(bindings, "assets/hero.xml")).toBe(null)
  expect(toolOf(bindings, "assets/notes.txt")).toBe(null)
  expect(bindings.every((b) => !b.ruled && b.timeoutMs === CONVERT_TIMEOUT_MS)).toBe(true)
})

test("a rule binds a file no default claims, with its options and its bound", () => {
  let rules = assetRules([{ match: "assets/*.xml", tool: "2d/atlas", options: { spreadPivots: true }, timeoutMs: 5000 }])
  let hero = bindAssets(PATHS, rules, DEFAULTS, matchesGlob).find((b) => b.path === "assets/hero.xml")!
  expect(hero).toEqual({ path: "assets/hero.xml", tool: "2d/atlas", options: { spreadPivots: true }, timeoutMs: 5000, ruled: true })
})

test("the later rule wins, and tool: false ships the file as it is", () => {
  let rules = assetRules([
    { match: "assets/**", tool: false },
    { match: ["assets/car.glb"], tool: "./scripts/car.flux.ts" },
  ])
  let bindings = bindAssets(PATHS, rules, DEFAULTS, matchesGlob)
  expect(toolOf(bindings, "assets/car.glb")).toBe("./scripts/car.flux.ts")
  expect(toolOf(bindings, "assets/sky.hdr")).toBe(null)
  expect(toolOf(bindings, "assets/raw/scan.ply")).toBe(null)
  expect(bindings.every((b) => b.ruled)).toBe(true)
})

test("two defaults on one file are an error that names both and asks for a rule", () => {
  let both = [...DEFAULTS, { name: "other/model", sources: ["assets/*.glb"] }]
  expect(() => bindAssets(PATHS, [], both, matchesGlob)).toThrow("assets/car.glb is claimed by 3d/model and other/model")
  let rules = assetRules([{ match: "assets/car.glb", tool: "3d/model" }])
  expect(toolOf(bindAssets(PATHS, rules, both, matchesGlob), "assets/car.glb")).toBe("3d/model")
})

test("a pattern that matches no file is reported as written", () => {
  let rules = assetRules([{ match: ["assets/*.glb", "assets/sprites/*.xml"], tool: "3d/model" }, { match: "asset/raw/**", tool: false }])
  expect(unmatchedRulePatterns(PATHS, rules, matchesGlob)).toEqual(["assets/sprites/*.xml", "asset/raw/**"])
})

test("each wrong rule is an error that names the entry and the key", () => {
  expect(assetRules(undefined)).toEqual([])
  expect(assetRules(null)).toEqual([])
  expect(() => assetRules({ match: "x", tool: false })).toThrow('"solidrt.assets.files" must be a list of rules')
  expect(() => assetRules(["x"])).toThrow('"solidrt.assets.files[0]" must be an object')
  expect(() => assetRules([{ match: "x", tool: false, use: "y" }])).toThrow('"solidrt.assets.files[0]": unknown key "use"')
  expect(() => assetRules([{ tool: false }])).toThrow('"solidrt.assets.files[0]": "match" must be a pattern')
  expect(() => assetRules([{ match: [], tool: false }])).toThrow('"match" must be a pattern')
  expect(() => assetRules([{ match: "x", tool: false }, { match: "y" }])).toThrow('"solidrt.assets.files[1]": "tool" must be')
  expect(() => assetRules([{ match: "x", tool: true }])).toThrow('"tool" must be')
  expect(() => assetRules([{ match: "x", tool: "3d/model", options: [] }])).toThrow('"options" must be an object')
  expect(() => assetRules([{ match: "x", tool: false, options: { a: 1 } }])).toThrow('"options" needs a tool')
  expect(() => assetRules([{ match: "x", tool: "3d/model", timeoutMs: 0 }])).toThrow('"timeoutMs" must be a positive number')
  expect(() => assetRules([{ match: "x", tool: false, timeoutMs: 10 }])).toThrow('"timeoutMs" needs a tool')
})

test("the loop's bounds default without a key, and a wrong one is a TypeError that names it and what it takes", () => {
  let defaults = { files: [], maxConversions: MAX_SETTLE_CONVERSIONS, maxBatches: MAX_SETTLE_BATCHES, maxFilesPerConversion: MAX_FILES_PER_CONVERSION }
  expect(assetConfig(undefined)).toEqual(defaults)
  expect(assetConfig(null)).toEqual(defaults)
  expect(assetConfig({ maxConversions: null, maxBatches: null, maxFilesPerConversion: null })).toEqual(defaults)
  let config = assetConfig({ files: [{ match: "x", tool: false }], maxConversions: 2, maxBatches: 4, maxFilesPerConversion: 16 })
  expect([config.files.length, config.maxConversions, config.maxBatches, config.maxFilesPerConversion]).toEqual([1, 2, 4, 16])
  for (let [key, value] of [
    ["maxConversions", 0],
    ["maxBatches", -1],
    ["maxBatches", 1.5],
    ["maxConversions", "8"],
    ["maxFilesPerConversion", 0],
    ["maxFilesPerConversion", "4096"],
  ] as const) {
    let error: unknown = null
    try {
      assetConfig({ [key]: value })
    } catch (e) {
      error = e
    }
    expect(error instanceof TypeError).toBe(true)
    expect((error as Error).message).toContain(`"solidrt.assets.${key}" must be a positive integer (1, 2, 3, ...`)
  }
  expect(() => assetConfig([{ match: "x", tool: false }])).toThrow('"solidrt.assets" must be an object { files, maxConversions, maxBatches, maxFilesPerConversion }: the rules go in "files"')
  expect(() => assetConfig({ rules: [] })).toThrow('"solidrt.assets": unknown key "rules"')
})
