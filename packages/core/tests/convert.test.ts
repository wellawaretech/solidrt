// @solidrt/core/convert under sol test: the entry imports no gui or sol:
// module (the first test is the proof: the bare flux binary has neither,
// and a leak would move this file onto the dev client, which has both),
// and every reader of the tool contract takes a well-formed value and
// throws a TypeError naming the first wrong key of anything else.
import { expect, test } from "flux:test"
import { CONVERT_FLAG, CONVERT_VERSION, checkConvertOptions, convertRequest, convertRequestPath, convertResult, toolDeclaration } from "@solidrt/core/convert"

let request = (change: Record<string, unknown> = {}) => ({
  version: CONVERT_VERSION,
  project: "/work/app",
  source: "assets/car.glb",
  output: "/work/app/.solidrt-data/assets/work/1-1/output",
  result: "/work/app/.solidrt-data/assets/work/1-1/result.json",
  options: { compress: true },
  cache: "/work/app/.solidrt-data/assets/cache/3d/model",
  profile: "dev",
  ...change,
})

let result = (change: Record<string, unknown> = {}) => ({
  inputs: ["assets/car.bin", "assets/car_color.png"],
  consumed: ["assets/car.bin"],
  cache: ["images/0a1b.ktx2"],
  ...change,
})

test("the convert entry loads without the runtime", () => {
  expect(Flux.capabilities.includes("gpu")).toBe(false)
})

test("convertRequestPath finds the path after the flag in either argv shape", () => {
  expect(CONVERT_FLAG).toBe("--convert")
  // flux's argv holds the arguments only, bun's process.argv the host and
  // the script before them.
  expect(convertRequestPath(["--convert", "/tmp/request.json"])).toBe("/tmp/request.json")
  expect(convertRequestPath(["/usr/bin/bun", "/x/atlas.ts", "--convert", "C:\\work\\request.json"])).toBe("C:\\work\\request.json")
  expect(convertRequestPath(["in.glb", "-o", "out.sol3m"])).toBe(undefined)
  expect(convertRequestPath([])).toBe(undefined)
  expect(() => convertRequestPath(["--convert"])).toThrow("--convert needs the path of a request file")
  expect(() => convertRequestPath(["--convert", "--other"])).toThrow("--convert needs the path of a request file")
})

test("toolDeclaration keeps the known keys and fills nothing in", () => {
  expect(toolDeclaration({ convert: 1, writes: "frames" })).toEqual({ convert: 1, writes: "frames" })
  let full = { convert: 1, writes: "sol3m", sources: ["**/*.glb", "**/*.gltf"], settings: ["textures"], profile: "production" }
  let read = toolDeclaration(full)
  expect(read).toEqual(full)
  // A new object: the caller may keep it while the parsed JSON changes.
  expect(read === (full as unknown)).toBe(false)
  expect(toolDeclaration({ convert: 1, writes: "x", sources: [] }).sources).toEqual([])
})

test("toolDeclaration throws a TypeError naming each wrong key", () => {
  let cases: [unknown, string][] = [
    [null, "Tool declaration must be an object"],
    [["convert"], "Tool declaration must be an object"],
    [{ writes: "x" }, '"convert" is undefined'],
    [{ convert: 2, writes: "x" }, '"convert" is 2, but this side speaks version 1'],
    [{ convert: "1", writes: "x" }, '"convert" is "1"'],
    [{ convert: 1 }, '"writes" must be a non-empty string'],
    [{ convert: 1, writes: "" }, '"writes" must be a non-empty string'],
    [{ convert: 1, writes: "x".repeat(33) }, '"writes" must be a format name of at most 32 characters'],
    [{ convert: 1, writes: "sol3m\nfake line" }, '"writes" must be a format name of at most 32 characters without control characters'],
    [{ convert: 1, writes: "x", sources: "**/*.glb" }, '"sources" must be a list of strings'],
    [{ convert: 1, writes: "x", sources: ["**/*.glb", 3] }, '"sources[1]" must be a non-empty string'],
    [{ convert: 1, writes: "x", settings: [""] }, '"settings[0]" must be a non-empty string'],
    [{ convert: 1, writes: "x", profile: "dev" }, '"profile" must be "production", not "dev"'],
    [{ convert: 1, writes: "x", source: ["**/*.glb"] }, 'unknown key "source" (expected convert, writes, sources, settings, profile)'],
  ]
  for (let [json, message] of cases) {
    expect(() => toolDeclaration(json)).toThrow(TypeError)
    expect(() => toolDeclaration(json)).toThrow(message)
  }
})

test("convertRequest takes a request with absolute paths on every desktop OS", () => {
  expect(convertRequest(request())).toEqual(request())
  let windows = request({
    project: "C:\\work\\app",
    output: "C:/work/app/out",
    result: "\\\\server\\share\\result.json",
    cache: "D:\\cache",
  })
  expect(convertRequest(windows)).toEqual(windows)
  expect(convertRequest(request({ profile: "production", options: {} })).profile).toBe("production")
  // A file the caller made below the project (a later step's source) is a
  // path from the project root like any other.
  expect(convertRequest(request({ source: ".solidrt-data/assets/work/1-1/output" })).source).toBe(".solidrt-data/assets/work/1-1/output")
})

test("convertRequest throws a TypeError naming each wrong field", () => {
  let cases: [unknown, string][] = [
    ["{}", "Convert request must be an object"],
    [request({ version: 2 }), '"version" is 2, but this side speaks version 1'],
    [request({ version: undefined }), '"version" is undefined'],
    [request({ project: undefined }), '"project" must be a non-empty string'],
    [request({ project: "work/app" }), '"project" must be an absolute path'],
    [request({ output: "out.sol3m" }), '"output" must be an absolute path'],
    [request({ result: "" }), '"result" must be a non-empty string'],
    [request({ cache: "./cache" }), '"cache" must be an absolute path'],
    [request({ source: "/work/app/assets/car.glb" }), '"source" "/work/app/assets/car.glb" must be a path from the project root'],
    [request({ source: "assets\\car.glb" }), '"source" "assets\\\\car.glb" must be a path from the project root'],
    [request({ source: "../car.glb" }), '"source" "../car.glb" must be a path from the project root'],
    [request({ source: "assets//car.glb" }), "must be a path from the project root"],
    [request({ source: "./assets/car.glb" }), "must be a path from the project root"],
    [request({ source: "C:/work/app/a.glb" }), '"source" "C:/work/app/a.glb" must be a path from the project root'],
    [request({ source: "D:a.glb" }), '"source" "D:a.glb" must be a path from the project root'],
    [request({ source: "assets/car.glb\u0000.png" }), "must be a path from the project root"],
    [request({ options: undefined }), '"options" must be an object'],
    [request({ options: [] }), '"options" must be an object'],
    [request({ profile: "release" }), '"profile" must be "dev" or "production", not "release"'],
    [request({ timeoutMs: 1 }), 'unknown key "timeoutMs"'],
  ]
  for (let [json, message] of cases) {
    expect(() => convertRequest(json)).toThrow(TypeError)
    expect(() => convertRequest(json)).toThrow(message)
  }
})

test("convertRequest copies the options", () => {
  let options = { compress: true }
  let read = convertRequest(request({ options }))
  expect(read.options).toEqual(options)
  // A new object: a tool may change it without touching the parsed JSON.
  expect(read.options === options).toBe(false)
})

test("an error quotes any value, cut short", () => {
  expect(() => toolDeclaration({ convert: 1n, writes: "x" })).toThrow('"convert" is 1, but this side speaks version 1')
  expect(() => toolDeclaration({ convert: () => 1, writes: "x" })).toThrow('"convert" is () => 1')
  let long = "a".repeat(1000)
  try {
    toolDeclaration({ convert: 1, writes: long })
    throw new Error("Expected a throw")
  } catch (error) {
    // The quoted JSON, its opening quote included, cut at 200 characters.
    expect((error as Error).message.endsWith(`not "${"a".repeat(199)}...`)).toBe(true)
  }
})

test("convertResult takes the three lists", () => {
  expect(convertResult(result())).toEqual(result())
  expect(convertResult({ inputs: [], consumed: [], cache: [] })).toEqual({ inputs: [], consumed: [], cache: [] })
  // An input that was only read stays out of `consumed`.
  expect(convertResult(result({ consumed: [] })).inputs).toEqual(["assets/car.bin", "assets/car_color.png"])
})

test("convertResult throws on a missing list, a path that leaves its root, or a consumed path that is not an input", () => {
  let cases: [unknown, string][] = [
    [undefined, "Convert result must be an object"],
    [{ inputs: [], consumed: [] }, '"cache" must be a list of paths, not undefined'],
    [{ inputs: [], cache: [] }, '"consumed" must be a list of paths, not undefined'],
    [{ consumed: [], cache: [] }, '"inputs" must be a list of paths, not undefined'],
    [result({ inputs: "assets/car.bin" }), '"inputs" must be a list of paths'],
    [result({ inputs: ["assets/car.bin", 7] }), '"inputs[1]" must be a non-empty string'],
    [result({ inputs: ["../secrets.txt"], consumed: [] }), '"inputs[0]" "../secrets.txt" must be a path from the project root'],
    [result({ inputs: ["/etc/passwd"], consumed: [] }), '"inputs[0]" "/etc/passwd" must be a path from the project root'],
    [result({ inputs: ["C:\\x.png"], consumed: [] }), '"inputs[0]" "C:\\\\x.png" must be a path from the project root'],
    [result({ inputs: ["C:/x.png"], consumed: [] }), '"inputs[0]" "C:/x.png" must be a path from the project root'],
    [result({ inputs: ["D:secrets.txt"], consumed: [] }), '"inputs[0]" "D:secrets.txt" must be a path from the project root'],
    [result({ inputs: ["assets/a.png\u0000"], consumed: [] }), '"inputs[0]" "assets/a.png\\u0000" must be a path from the project root'],
    [result({ cache: ["a.txt:stream"] }), '"cache[0]" "a.txt:stream" must be a path from the cache directory'],
    [result({ inputs: ["assets/a.png", "assets/b.png", "assets/a.png"], consumed: [] }), '"inputs[2]" "assets/a.png" is listed twice (first as "inputs[0]")'],
    [result({ consumed: ["assets/car.bin", "assets/car.bin"] }), '"consumed[1]" "assets/car.bin" is listed twice (first as "consumed[0]")'],
    [result({ cache: ["x.ktx2", "x.ktx2"] }), '"cache[1]" "x.ktx2" is listed twice (first as "cache[0]")'],
    [result({ cache: ["images/../../escape"] }), '"cache[0]" "images/../../escape" must be a path from the cache directory'],
    [result({ consumed: ["assets/car.bin", "assets/other.bin"] }), '"consumed[1]" "assets/other.bin" is not in "inputs"'],
    [result({ outputs: [] }), 'unknown key "outputs" (expected inputs, consumed, cache)'],
  ]
  for (let [json, message] of cases) {
    expect(() => convertResult(json)).toThrow(TypeError)
    expect(() => convertResult(json)).toThrow(message)
  }
})

test("checkConvertOptions names the first unknown option", () => {
  checkConvertOptions({}, [])
  checkConvertOptions({ spreadPivots: true }, ["spreadPivots", "maxBytes"])
  checkConvertOptions({}, ["sh"])
  expect(() => checkConvertOptions({ maxBytes: 1, spreadPivot: true }, ["spreadPivots", "maxBytes"])).toThrow(TypeError)
  expect(() => checkConvertOptions({ maxBytes: 1, spreadPivot: true }, ["spreadPivots", "maxBytes"])).toThrow(
    'Unknown option "spreadPivot" (expected spreadPivots, maxBytes)',
  )
  expect(() => checkConvertOptions({ size: 128 }, [])).toThrow('Unknown option "size" (this tool takes none)')
})
