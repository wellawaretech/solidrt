// @solidrt/core/convert under sol test: the entry imports no gui or sol:
// module (the first test is the proof: the bare flux binary has neither,
// and a leak would move this file onto the dev client, which has both),
// and every reader of the tool contract takes a well-formed value and
// throws a TypeError naming the first wrong key of anything else.
import { expect, test } from "flux:test"
import {
  booleanOption,
  choiceOption,
  CONVERT_FLAG,
  CONVERT_VERSION,
  checkConvertOptions,
  checkSourceSize,
  convertRequest,
  convertRequestPath,
  convertResult,
  countFlag,
  cut,
  errorMessage,
  finiteNumberOption,
  isRecord,
  plural,
  positiveIntegerOption,
  sha256Hex,
  show,
  toolDeclaration,
} from "@solidrt/core/convert"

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
    [{ convert: 1, writes: "sol3m\u0085next" }, '"writes" must be a format name of at most 32 characters without control characters'],
    [{ convert: 1, writes: "sol3m\u2028next" }, '"writes" must be a format name of at most 32 characters without control characters'],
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

test("checkConvertOptions and readObject quote an unknown key, its controls escaped", () => {
  expect(() => checkConvertOptions({ "a\nforged": 1 }, ["b"])).toThrow('Unknown option "a\\nforged" (expected b)')
  expect(() => toolDeclaration({ convert: 1, writes: "x", "k\u2028": 1 })).toThrow('unknown key "k\\u2028"')
})

test("show and cut quote any value on one line, cut short, and never throw", () => {
  expect(show(Number.NaN)).toBe("NaN")
  expect(show(Number.POSITIVE_INFINITY)).toBe("Infinity")
  expect(show("a")).toBe('"a"')
  expect(show(undefined)).toBe("undefined")
  expect(show(1n)).toBe("1")
  // C0, DEL, C1 (NEL) and the line separators, each escaped.
  expect(cut("a\u001b[31m\u007f\u0085\u2028\u2029\n")).toBe("a\\u001b[31m\\u007f\\u0085\\u2028\\u2029\\n")
  expect(cut("x".repeat(1000))).toBe(`${"x".repeat(200)}...`)
  // A pair across the cut is left out whole, never cut in half: a lone
  // surrogate is no character, and prints as U+FFFD or fails to encode.
  expect(cut(`${"x".repeat(199)}\u{1f600}tail`)).toBe(`${"x".repeat(199)}...`)
  expect(cut(`${"x".repeat(198)}\u{1f600}tail`)).toBe(`${"x".repeat(198)}\u{1f600}...`)
  // Too deep for JSON and for String: a fixed phrase, not a throw.
  let deep: unknown[] = []
  let at = deep
  for (let i = 0; i < 100000; i++) {
    let next: unknown[] = []
    at.push(next)
    at = next
  }
  expect(typeof show(deep)).toBe("string")
  let hostile = { toJSON() { throw new Error("no") }, toString() { throw new Error("no") } }
  expect(show(hostile)).toBe("(a value that cannot be quoted)")
})

test("plural, isRecord and sha256Hex", async () => {
  expect([plural(1, "frame"), plural(0, "frame"), plural(3, "frame")]).toEqual(["1 frame", "0 frames", "3 frames"])
  expect([isRecord({}), isRecord([]), isRecord(null), isRecord("x")]).toEqual([true, false, false, false])
  // The SHA-256 of "abc" (FIPS 180-2's first example), from a string and from bytes.
  let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
  expect(await sha256Hex("abc")).toBe(abc)
  expect(await sha256Hex(new TextEncoder().encode("abc"))).toBe(abc)
})

test("the option readers take their kind, give the fallback for absent or null, and coerce nothing", () => {
  let options = { on: true, n: 4, x: 1.5, mode: "pq", sh: 2, nothing: null }
  expect(booleanOption(options, "on", false)).toBe(true)
  expect(booleanOption(options, "gone", false)).toBe(false)
  expect(booleanOption(options, "nothing", undefined)).toBe(undefined)
  expect(positiveIntegerOption(options, "n", 1)).toBe(4)
  expect(positiveIntegerOption(options, "nothing", 7)).toBe(7)
  expect(finiteNumberOption(options, "x", 0)).toBe(1.5)
  expect(choiceOption(options, "mode", ["pq", "u8"], "u8")).toBe("pq")
  expect(choiceOption(options, "sh", [0, 1, 2, 3], 0)).toBe(2)
  expect(choiceOption(options, "gone", [0, 1, 2, 3], 0)).toBe(0)
  let cases: [() => unknown, string][] = [
    [() => booleanOption({ on: "true" }, "on", false), 'Option "on" must be true or false, not "true"'],
    [() => booleanOption({ on: 1 }, "on", false), 'Option "on" must be true or false, not 1'],
    [() => positiveIntegerOption({ n: "2" }, "n", 1), 'Option "n" must be a positive integer, not "2"'],
    [() => positiveIntegerOption({ n: 0 }, "n", 1), 'Option "n" must be a positive integer, not 0'],
    [() => positiveIntegerOption({ n: 2.5 }, "n", 1), 'Option "n" must be a positive integer, not 2.5'],
    [() => positiveIntegerOption({ n: 2 ** 60 }, "n", 1), `Option "n" must be a positive integer, not ${2 ** 60}`],
    [() => finiteNumberOption({ x: Number.NaN }, "x", 0), 'Option "x" must be a finite number, not NaN'],
    [() => finiteNumberOption({ x: "1" }, "x", 0), 'Option "x" must be a finite number, not "1"'],
    [() => choiceOption({ sh: "2" }, "sh", [0, 1, 2, 3], 0), 'Option "sh" must be 0, 1, 2 or 3, not "2"'],
    [() => choiceOption({ mode: "u16" }, "mode", ["pq", "u8"], "pq"), 'Option "mode" must be "pq" or "u8", not "u16"'],
    [() => choiceOption({ mode: "x" }, "mode", ["only"], "only"), 'Option "mode" must be "only", not "x"'],
  ]
  for (let [read, message] of cases) {
    expect(read).toThrow(TypeError)
    expect(read).toThrow(message)
  }
})

test("countFlag reads a hand-run count in decimal digits and nothing else", () => {
  expect(countFlag("--max-bytes", "4096")).toBe(4096)
  expect(countFlag("--max-bytes", "007")).toBe(7)
  for (let value of ["0", "-1", "+1", "1e3", "0x10", "1.5", " 8", "8 ", "", "99999999999999999999"]) {
    let read = () => countFlag("--max-bytes", value)
    expect(read).toThrow(TypeError)
    expect(read).toThrow(`--max-bytes takes a positive whole number in decimal digits, not ${show(value)}`)
  }
  // The value is outside text: quoted, its controls escaped.
  expect(() => countFlag("--max-pixels", "1\n2")).toThrow('--max-pixels takes a positive whole number in decimal digits, not "1\\n2"')
})

test("checkSourceSize takes a regular file within its bound, and names the file and the option else", () => {
  checkSourceSize({ isFile: true, size: 64 }, 64, "maxBytes")
  let cases: [Parameters<typeof checkSourceSize>, string][] = [
    [[undefined, 64, "maxBytes"], "The source does not exist"],
    [[{ isFile: false, size: 0 }, 64, "maxBytes"], "The source is not a regular file"],
    [[{ isFile: true, size: 65 }, 64, "maxBytes"], "The source is 65 bytes, over the limit of 64 (maxBytes)"],
    [[{ isFile: true, size: 65 }, 64, "--max-bytes", "The map"], "The map is 65 bytes, over the limit of 64 (--max-bytes)"],
  ]
  for (let [args, message] of cases) expect(() => checkSourceSize(...args)).toThrow(message)
  expect(() => checkSourceSize({ isFile: true, size: 65 }, 64, "maxBytes")).toThrow(RangeError)
})

test("errorMessage is an Error's message, and String of anything else", () => {
  expect(errorMessage(new TypeError("bad"))).toBe("bad")
  expect(errorMessage("thrown text")).toBe("thrown text")
  expect(errorMessage(42)).toBe("42")
})
