// @solidrt/core/convert - the contract between a tool that converts an
// asset and the caller that runs it, without the runtime: this entry
// imports nothing the runtime provides and touches no file, so a tool
// under bun, a tool under flux and the caller all use it as it is
// (tests/convert.test.ts imports it on the bare flux binary). A tool
// reads its request and writes its result with its host's own calls
// (node:fs under bun, flux:fs under flux); this entry checks the values.
//
// A tool that converts declares so in `<name>.tool.json` beside its
// script (`<name>.ts` or `<name>.flux.ts`):
//
//   { "convert": 1, "writes": "sol3m", "sources": ["**/*.glb"], "settings": ["textures"] }
//
// and is run as `<host> <tool> --convert <request file>` with the project
// root as its cwd. The request (ConvertRequest, JSON) names the source,
// the one output file, the result file, the options and a cache directory
// of the tool. Success is exit code 0 with the output and the result
// (ConvertResult, JSON) written; any other exit code is a failure, and
// stderr is its message. stdout is progress. The caller creates `cache`
// and the directories of `output` and `result`; a tool creates only what
// it adds below `cache`.
//
// Everything a tool or a request file hands over is outside input: each
// reader here checks every key, throws a TypeError that names the first
// one that is wrong, and returns a new object that holds only the known
// keys. A tool reads its options with the option readers below
// (booleanOption, positiveIntegerOption, finiteNumberOption,
// choiceOption), which throw one message shape and coerce nothing, reads
// a hand-run count flag with `countFlag`, bounds each file it reads with
// `checkSourceSize`, and quotes any outside value in a message with
// `show` or `cut`.

/** The protocol version a declaration and a request carry. */
export const CONVERT_VERSION = 1

/** The flag the caller passes: `<tool> --convert <request file>`. */
export const CONVERT_FLAG = "--convert"

/** `<name>.tool.json`, beside `<name>.ts` or `<name>.flux.ts`. */
export type ToolDeclaration = {
  /** The protocol version the tool speaks. */
  convert: typeof CONVERT_VERSION
  /** A short name of the format it writes, for listings ("sol3m"). */
  writes: string
  /** Patterns (matchesGlob's language, paths from the project root) of
   * the sources the caller binds this tool to when no project rule names
   * the file. Absent or empty: only a project rule binds the tool. */
  sources?: string[]
  /** The groups of the project's `solidrt` key the tool reads. On a
   * change to one, the caller runs the tool again on every source it
   * converts. */
  settings?: string[]
  /** "production": the caller runs the tool in production flows only, and
   * ships the source as it is in dev. Absent: every flow. */
  profile?: "production"
}

/** What the caller writes to the request file. Every path is absolute
 * except `source`. The tool's cwd is `project`. */
export type ConvertRequest = {
  version: typeof CONVERT_VERSION
  project: string
  /** The source, as its path from the project root, written with "/". */
  source: string
  /** Where the tool writes its one output file. */
  output: string
  /** Where the tool writes its ConvertResult, as JSON. */
  result: string
  /** The project's options for this source; {} without any. */
  options: Record<string, unknown>
  /** A directory of this tool, kept between runs, for partial results. */
  cache: string
  profile: "dev" | "production"
}

/** What the tool writes to the result file, as JSON. */
export type ConvertResult = {
  /** Every file the tool read besides the source and package.json, as
   * paths from the project root, written with "/". On a change to one,
   * the caller converts the source again. */
  inputs: string[]
  /** The entries of `inputs` whose content is now inside the output. The
   * caller does not ship a consumed file under assets/; an input that is
   * not listed here ships as before. */
  consumed: string[]
  /** The names of the files under `cache` this conversion read or wrote,
   * as paths from the cache directory, written with "/". The caller may
   * delete a file under `cache` that no result lists. */
  cache: string[]
}

const DECLARATION_KEYS = ["convert", "writes", "sources", "settings", "profile"]
const REQUEST_KEYS = ["version", "project", "source", "output", "result", "options", "cache", "profile"]
const RESULT_KEYS = ["inputs", "consumed", "cache"]
const REQUEST_PROFILES = ["dev", "production"]
const DECLARATION_PROFILES = ["production"]

// An absolute path on any desktop or mobile OS: "/x", "C:\x", "C:/x" and
// "\\server\share".
const ABSOLUTE_PATH = /^(\/|[A-Za-z]:[\\/]|\\\\)/

// A control character in a path, NUL included: never part of a name a
// tool means.
const PATH_CONTROL = /[\x00-\x1f\x7f]/

// What a path from the project root may not hold besides a control
// character: ":" names another drive on Windows ("D:x", relative to that
// drive's cwd) or an NTFS stream ("a.txt:x").
const DRIVE_OR_STREAM = ":"

// The longest `writes` of a declaration: a short format name for listings
// ("sol3m", "frames"), not a sentence.
const WRITES_MAX_LENGTH = 32

// How many characters of an outside value a message quotes: enough to
// recognise a path, a key, a frame name or a value, short enough that a
// 200000-character name does not print a 200 KB line.
const SHOWN_TEXT_MAX = 200

// The characters a message never prints raw, and a format name never
// holds: the C0 controls, DEL, the C1 controls (NEL among them) and the
// line and paragraph separators. Raw, they end the line (a forged log line
// after it) or drive the terminal (ESC, BEL).
const CONTROL = /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/g

// The same set, tested without the global flag's lastIndex.
const HOLDS_CONTROL = /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/

// The UTF-16 code units that start a surrogate pair.
const HIGH_SURROGATE_FIRST = 0xd800
const HIGH_SURROGATE_LAST = 0xdbff

// The short escapes JSON writes; every other control is \uXXXX.
const SHORT_ESCAPES = new Map([
  ["\n", "\\n"],
  ["\r", "\\r"],
  ["\t", "\\t"],
])

// What a message says for a value that neither JSON nor String can write
// (an array nested 100000 deep overflows the stack in both).
const UNQUOTABLE = "(a value that cannot be quoted)"

function escapeControls(text: string): string {
  return text.replace(CONTROL, (c) => SHORT_ESCAPES.get(c) ?? `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`)
}

/** Whether `value` is a plain object: not null, not an array. What every
 * reader of outside JSON asks before it reads keys. */
export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

/** Outside text as a message quotes it: cut at SHOWN_TEXT_MAX characters
 * (one fewer where the cut would split a surrogate pair), its control
 * characters escaped (C0, DEL, C1, U+2028 and U+2029), so that it prints
 * as one line and cannot drive the terminal. */
export function cut(text: string): string {
  if (text.length <= SHOWN_TEXT_MAX) return escapeControls(text)
  let end = SHOWN_TEXT_MAX
  let last = text.charCodeAt(end - 1)
  // A high surrogate before the cut: its low half is past it.
  if (last >= HIGH_SURROGATE_FIRST && last <= HIGH_SURROGATE_LAST) end--
  return `${escapeControls(text.slice(0, end))}...`
}

/** An outside value as a message quotes it: a number as JS writes it, else
 * its JSON where it has one, else what String makes of it (undefined, a
 * BigInt, a function), cut and escaped as `cut` does. Never throws: a value
 * that neither can write is a fixed phrase, so a message about a bad value
 * is always made. */
export function show(value: unknown): string {
  // A number as JS writes it: JSON writes Infinity and NaN as null.
  if (typeof value === "number") return String(value)
  try {
    let json = JSON.stringify(value)
    if (json !== undefined) return cut(json)
  } catch {
    // Too deep, or no JSON form: String's next.
  }
  try {
    return cut(String(value))
  } catch {
    return UNQUOTABLE
  }
}

/** What a caught value says: an Error's message, else what String makes
 * of it. What a tool prints for a failure. */
export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** A count with its noun, plural unless the count is 1: "1 frame", "3
 * frames". */
export function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`
}

/** The lowercase hex SHA-256 of `data` (a string as its UTF-8 bytes): a
 * cache key. The Web Crypto digest, which bun and flux both have. */
export async function sha256Hex(data: Uint8Array | string): Promise<string> {
  // Every caller's bytes are a file's or a string's, never shared memory.
  let bytes = (typeof data === "string" ? new TextEncoder().encode(data) : data) as Uint8Array<ArrayBuffer>
  let digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))
  let hex = ""
  for (let byte of digest) hex += byte.toString(16).padStart(2, "0")
  return hex
}

// The object `json` must be, with no key outside `keys`. `what` names it in
// a message, sentence-case ("Tool declaration").
function readObject(json: unknown, what: string, keys: string[]): Record<string, unknown> {
  if (!isRecord(json)) throw new TypeError(`${what} must be an object, not ${show(json)}`)
  for (let key of Object.keys(json)) {
    if (!keys.includes(key)) throw new TypeError(`${what}: unknown key ${show(key)} (expected ${keys.join(", ")})`)
  }
  return json
}

function readString(given: unknown, what: string, key: string): string {
  if (typeof given !== "string" || given === "") throw new TypeError(`${what}: "${key}" must be a non-empty string, not ${show(given)}`)
  return given
}

function readStrings(given: unknown, what: string, key: string): string[] {
  if (!Array.isArray(given)) throw new TypeError(`${what}: "${key}" must be a list of strings, not ${show(given)}`)
  return given.map((entry, i) => readString(entry, what, `${key}[${i}]`))
}

function readAbsolute(given: unknown, what: string, key: string): string {
  let path = readString(given, what, key)
  if (!ABSOLUTE_PATH.test(path)) throw new TypeError(`${what}: "${key}" must be an absolute path, not ${show(path)}`)
  return path
}

// A path below a directory (the project root, a cache directory), written
// with "/": no "\", no ":", no control character, and no empty, "." or
// ".." part. So it cannot leave the directory: ".." is refused, a root
// ("/x") starts with an empty part, a drive ("C:/x", "D:x") or a stream
// holds ":", and a UNC path holds "\". No "." or empty part gives one file
// a second spelling.
function isBelow(path: string): boolean {
  if (path.includes("\\") || path.includes(DRIVE_OR_STREAM) || PATH_CONTROL.test(path)) return false
  return path.split("/").every((part) => part !== "" && part !== "." && part !== "..")
}

function readBelow(given: unknown, what: string, key: string, root: string): string {
  let path = readString(given, what, key)
  if (!isBelow(path)) throw new TypeError(`${what}: "${key}" ${show(path)} must be a path from the ${root}, written with "/" and without ":" or control characters, that stays inside it`)
  return path
}

function readWrites(given: unknown, what: string): string {
  let writes = readString(given, what, "writes")
  if (writes.length > WRITES_MAX_LENGTH || HOLDS_CONTROL.test(writes)) {
    throw new TypeError(`${what}: "writes" must be a format name of at most ${WRITES_MAX_LENGTH} characters without control characters, not ${show(writes)}`)
  }
  return writes
}

function readVersion(given: unknown, what: string, key: string): typeof CONVERT_VERSION {
  if (given !== CONVERT_VERSION) throw new TypeError(`${what}: "${key}" is ${show(given)}, but this side speaks version ${CONVERT_VERSION}`)
  return CONVERT_VERSION
}

function readChoice<T extends string>(given: unknown, what: string, key: string, choices: string[]): T {
  if (typeof given !== "string" || !choices.includes(given)) {
    throw new TypeError(`${what}: "${key}" must be ${choices.map((c) => `"${c}"`).join(" or ")}, not ${show(given)}`)
  }
  return given as T
}

/** The request file's path when `argv` asks for a conversion: the entry
 * after CONVERT_FLAG. Undefined without the flag. Takes bun's
 * `process.argv` and flux's `argv` alike. Throws a TypeError when the
 * flag has no path after it. */
export function convertRequestPath(argv: readonly string[]): string | undefined {
  let at = argv.indexOf(CONVERT_FLAG)
  if (at < 0) return undefined
  let path = argv[at + 1]
  if (path === undefined || path === "" || path.startsWith("-")) {
    throw new TypeError(`${CONVERT_FLAG} needs the path of a request file after it`)
  }
  return path
}

/** A checked declaration, the parsed `<name>.tool.json`. Throws a
 * TypeError that names the key. */
export function toolDeclaration(json: unknown): ToolDeclaration {
  let what = "Tool declaration"
  let given = readObject(json, what, DECLARATION_KEYS)
  let declaration: ToolDeclaration = {
    convert: readVersion(given.convert, what, "convert"),
    writes: readWrites(given.writes, what),
  }
  if (given.sources !== undefined) declaration.sources = readStrings(given.sources, what, "sources")
  if (given.settings !== undefined) declaration.settings = readStrings(given.settings, what, "settings")
  if (given.profile !== undefined) declaration.profile = readChoice(given.profile, what, "profile", DECLARATION_PROFILES)
  return declaration
}

/** A checked request, the parsed request file. Throws a TypeError on
 * another version, a missing or unknown field, or a path of the wrong
 * kind. */
export function convertRequest(json: unknown): ConvertRequest {
  let what = "Convert request"
  let given = readObject(json, what, REQUEST_KEYS)
  if (!isRecord(given.options)) throw new TypeError(`${what}: "options" must be an object, not ${show(given.options)}`)
  return {
    version: readVersion(given.version, what, "version"),
    project: readAbsolute(given.project, what, "project"),
    source: readBelow(given.source, what, "source", "project root"),
    output: readAbsolute(given.output, what, "output"),
    result: readAbsolute(given.result, what, "result"),
    options: { ...given.options },
    cache: readAbsolute(given.cache, what, "cache"),
    profile: readChoice(given.profile, what, "profile", REQUEST_PROFILES),
  }
}

/** A checked result, the parsed result file (the caller reads it; a tool
 * is outside code). Throws a TypeError on a missing or unknown list, a
 * path that leaves the project or the cache directory, an entry listed
 * twice, or a consumed path that is not an input. */
export function convertResult(json: unknown): ConvertResult {
  let what = "Convert result"
  let given = readObject(json, what, RESULT_KEYS)
  let paths = (key: string, root: string) => {
    let list = given[key]
    if (!Array.isArray(list)) throw new TypeError(`${what}: "${key}" must be a list of paths, not ${show(list)}`)
    let read = list.map((path, i) => readBelow(path, what, `${key}[${i}]`, root))
    read.forEach((path, i) => {
      let first = read.indexOf(path)
      if (first !== i) throw new TypeError(`${what}: "${key}[${i}]" ${show(path)} is listed twice (first as "${key}[${first}]")`)
    })
    return read
  }
  let inputs = paths("inputs", "project root")
  let consumed = paths("consumed", "project root")
  let cache = paths("cache", "cache directory")
  consumed.forEach((path, i) => {
    if (!inputs.includes(path)) throw new TypeError(`${what}: "consumed[${i}]" ${show(path)} is not in "inputs" (a consumed file is one the tool read)`)
  })
  return { inputs, consumed, cache }
}

/** Throws a TypeError that names the first key of `options` that is not
 * in `known`. Every tool calls it on its request's options, so the rule
 * "an unknown option fails the conversion" has one implementation. */
export function checkConvertOptions(options: Record<string, unknown>, known: readonly string[]): void {
  for (let key of Object.keys(options)) {
    if (known.includes(key)) continue
    let expected = known.length === 0 ? "this tool takes none" : `expected ${known.join(", ")}`
    throw new TypeError(`Unknown option ${show(key)} (${expected})`)
  }
}

// The value of `options[key]`, or undefined when it is absent or null: a
// null option is one left out, as a null bound of `solidrt.assets` is.
function given(options: Record<string, unknown>, key: string): unknown {
  return Object.hasOwn(options, key) ? (options[key] ?? undefined) : undefined
}

function wrongOption(key: string, expected: string, value: unknown): TypeError {
  return new TypeError(`Option "${key}" must be ${expected}, not ${show(value)}`)
}

/** The boolean option `key`, `fallback` when absent or null (undefined
 * for an option whose absence means "as the project says"). Throws a
 * TypeError (`Option "<key>" must be true or false, not <value>`) on
 * anything else: no coercion, so "true" and 1 are wrong. */
export function booleanOption<F extends boolean | undefined>(options: Record<string, unknown>, key: string, fallback: F): boolean | F {
  let value = given(options, key)
  if (value === undefined) return fallback
  if (typeof value !== "boolean") throw wrongOption(key, "true or false", value)
  return value
}

/** The option `key` as a positive integer (a safe integer of 1 or more),
 * `fallback` when absent or null. Throws a TypeError on anything else:
 * no coercion, so "2" is wrong. */
export function positiveIntegerOption(options: Record<string, unknown>, key: string, fallback: number): number {
  let value = given(options, key)
  if (value === undefined) return fallback
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 1) throw wrongOption(key, "a positive integer", value)
  return value
}

/** The option `key` as a finite number, `fallback` when absent or null.
 * Throws a TypeError on anything else: no coercion, so "2" is wrong. */
export function finiteNumberOption(options: Record<string, unknown>, key: string, fallback: number): number {
  let value = given(options, key)
  if (value === undefined) return fallback
  if (typeof value !== "number" || !Number.isFinite(value)) throw wrongOption(key, "a finite number", value)
  return value
}

/** The option `key` as one of `choices` (strings or numbers, compared
 * without coercion, so "2" is not 2), `fallback` when absent or null.
 * Throws a TypeError that lists the choices on anything else. */
export function choiceOption<T extends string | number>(options: Record<string, unknown>, key: string, choices: readonly T[], fallback: T): T {
  let value = given(options, key)
  if (value === undefined) return fallback
  if (!choices.includes(value as T)) {
    let shown = choices.map((choice) => show(choice))
    let expected = shown.length === 1 ? shown[0]! : `${shown.slice(0, -1).join(", ")} or ${shown.at(-1)}`
    throw wrongOption(key, expected, value)
  }
  return value as T
}

// A count a developer writes on a command line: decimal digits only; no
// sign, spacing, exponent, fraction or `0x`.
const DIGITS = /^[0-9]+$/

/** The value of the hand-run count flag `flag` (`--max-bytes 4096`) as a
 * positive integer: decimal digits only, a safe integer of 1 or more.
 * Throws a TypeError (`<flag> takes a positive whole number in decimal
 * digits, not <value>`) on anything else, so "1e3", "0x10", "-1" and " 8"
 * are wrong. The hand-run twin of positiveIntegerOption. */
export function countFlag(flag: string, value: string): number {
  let count = DIGITS.test(value) ? Number(value) : Number.NaN
  if (!Number.isSafeInteger(count) || count < 1) throw new TypeError(`${flag} takes a positive whole number in decimal digits, not ${show(value)}`)
  return count
}

/** Throws unless `stat` is of a regular file of at most `maxBytes`
 * bytes: the bound on every file a tool reads, checked on its stat before
 * the read and again on the bytes read (pass `{ isFile: true, size:
 * bytes.length }`: the file can grow between). `stat` is undefined for a
 * file that does not exist. `option` is the bound as the running form
 * spells it (`--max-bytes`, `maxBytes`) and `what` names the file ("The
 * source", "The map", another file by its path). The messages: `<what>
 * does not exist`, `<what> is not a regular file` (a directory, a device
 * or a pipe: its size says nothing, and a read can block), and a
 * RangeError `<what> is <size> bytes, over the limit of <maxBytes>
 * (<option>)`. */
export function checkSourceSize(
  stat: { isFile: boolean; size: number } | undefined,
  maxBytes: number,
  option: string,
  what = "The source",
): asserts stat is { isFile: boolean; size: number } {
  if (stat === undefined) throw new Error(`${what} does not exist`)
  if (!stat.isFile) throw new Error(`${what} is not a regular file`)
  if (stat.size > maxBytes) throw new RangeError(`${what} is ${stat.size} bytes, over the limit of ${maxBytes} (${option})`)
}
