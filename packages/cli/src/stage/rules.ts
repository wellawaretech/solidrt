// The project's asset settings (`solidrt.assets` in package.json): the
// rules that bind each file under assets/ to a tool, and the bounds of the
// stage's conversion loop. Pure: no file access and no runtime module, so
// the rules test under flux as they are (tests/asset-rules.test.ts);
// `matchesGlob` comes in as a parameter, the matcher `solidrt.textures.files`
// is matched with too.
//
//   "solidrt": {
//     "assets": {
//       "files": [
//         { "match": "assets/sprites/*.xml", "tool": "2d/atlas" },
//         { "match": ["assets/scan.ply"], "tool": "3d/splat", "options": { "sh": 2 } },
//         { "match": "assets/rigs/*.json", "tool": "./scripts/rig.flux.ts", "timeoutMs": 60000 },
//         { "match": "assets/raw/**", "tool": false }
//       ],
//       "maxConversions": 8,
//       "maxBatches": 64,
//       "maxFilesPerConversion": 4096
//     }
//   }
//
// The shape of `solidrt.textures`: the entries of `files` name files by
// pattern, a later one winning; the keys beside it hold for the whole
// project. A file takes the last rule whose pattern matches it. Without
// one, the tools whose declaration (`<name>.tool.json`) lists a `sources`
// pattern that matches it apply: none ships the file as it is, two are an
// error that asks for a rule. `tool: false` ships the file as it is.

import { isRecord, show } from "@solidrt/core/convert"

/** How long one conversion may run before the stage kills the tool, without
 * a rule's `timeoutMs`: a 70-image model takes about a minute, so ten leave
 * room for a large one on a slow machine and still end a hung tool. */
export const CONVERT_TIMEOUT_MS = 600_000

const RULE_KEYS = ["match", "tool", "options", "timeoutMs"]
const CONFIG_KEYS = ["files", "maxConversions", "maxBatches", "maxFilesPerConversion"]

/** How many times one conversion loop (the stage's settle) converts one
 * source at most, without `maxConversions`: each batch plans again when it
 * ends and converts what went stale meanwhile. A source taken again after
 * that many conversions is "unsettled" (tools that write each other's
 * sources), and stays so until a file it depends on changes after that. A
 * source the loop has not converted yet is always taken, so sources saved
 * one after another while others convert never reach it. */
export const MAX_SETTLE_CONVERSIONS = 8

/** How many batches one conversion loop runs at most, without
 * `maxBatches`. The cap per source does not bound a loop on its own: a
 * source the loop has not converted yet is always taken, so a tool that
 * writes a new source under assets/ on every run (a generator with a
 * counter in its file name) would keep one loop going for as long as it
 * does. A batch takes every source that went stale or appeared since the
 * one before it, so a loop of a project's sources ends in a few: tools that
 * write each other's sources reach the cap per source in about twice
 * MAX_SETTLE_CONVERSIONS, an exporter that writes a dozen sources one after
 * another while each converts in a dozen, and files copied in while a loop
 * runs in one or two, however many. Past it, the sources the loop would
 * still take are "unsettled", as the cap per source leaves its own. */
export const MAX_SETTLE_BATCHES = 64

/** How many files one conversion may list in each list of its result
 * (inputs, consumed, cache), without `maxFilesPerConversion`: a model's
 * images and buffers are tens to hundreds, a sheet's frames are not files.
 * A result that lists more fails the conversion; the stage's record of it
 * holds the same lists, under the same bound. */
export const MAX_FILES_PER_CONVERSION = 4096

/** One checked entry of `solidrt.assets`. */
export type AssetRule = {
  /** Patterns (matchesGlob's language) on the path from the project root. */
  match: string[]
  /** An installed tool (`3d/model`), a script path ending in `.ts`, or
   * false: the file ships as it is. */
  tool: string | false
  /** Handed to the tool as the request's `options`. */
  options: Record<string, unknown>
  /** The conversion's bound, CONVERT_TIMEOUT_MS without one. */
  timeoutMs: number
}

/** The checked `solidrt.assets`. */
export type AssetConfig = {
  /** The rules, in the order written. */
  files: AssetRule[]
  /** How many times one conversion loop converts one source at most. */
  maxConversions: number
  /** How many batches one conversion loop runs at most. */
  maxBatches: number
  /** How many files one conversion may list in each list of its result. */
  maxFilesPerConversion: number
}

/** A tool that binds files by its declared `sources`. */
export type DefaultTool = { name: string; sources: string[] }

/** What a file under assets/ is bound to. */
export type AssetBinding = {
  /** The file, as its path from the project root ("assets/car.glb"). */
  path: string
  /** The tool that converts it, or null: it ships as it is. */
  tool: string | null
  options: Record<string, unknown>
  timeoutMs: number
  /** Whether a project rule decided (a rule keeps a file that another
   * conversion consumed; a default does not). */
  ruled: boolean
}

export type GlobMatcher = (path: string, pattern: string) => boolean

/** The checked `solidrt.assets`: no rules and the default bounds for an
 * absent or null key, and a null entry is one left out. Throws an Error
 * that names the entry and its key, and a TypeError that names a bound and
 * the values it takes. */
export function assetConfig(json: unknown): AssetConfig {
  if (json === undefined || json === null) {
    return { files: [], maxConversions: MAX_SETTLE_CONVERSIONS, maxBatches: MAX_SETTLE_BATCHES, maxFilesPerConversion: MAX_FILES_PER_CONVERSION }
  }
  if (!isRecord(json)) throw new Error(`"solidrt.assets" must be an object { ${CONFIG_KEYS.join(", ")} }: the rules go in "files"`)
  for (let key of Object.keys(json)) {
    if (!CONFIG_KEYS.includes(key)) throw new Error(`"solidrt.assets": unknown key ${show(key)} (expected ${CONFIG_KEYS.join(", ")})`)
  }
  return {
    files: assetRules(json.files),
    maxConversions: positiveInteger(json.maxConversions, "maxConversions", MAX_SETTLE_CONVERSIONS),
    maxBatches: positiveInteger(json.maxBatches, "maxBatches", MAX_SETTLE_BATCHES),
    maxFilesPerConversion: positiveInteger(json.maxFilesPerConversion, "maxFilesPerConversion", MAX_FILES_PER_CONVERSION),
  }
}

// A bound of `solidrt.assets`: `fallback` when absent or null.
function positiveInteger(value: unknown, key: string, fallback: number): number {
  if (value === undefined || value === null) return fallback
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 1) {
    throw new TypeError(`"solidrt.assets.${key}" must be a positive integer (1, 2, 3, ...; ${fallback} without it), not ${show(value)}`)
  }
  return value
}

/** The checked rules of `solidrt.assets.files`; none for an absent or null
 * key. Throws an Error that names the entry and its key. */
export function assetRules(json: unknown): AssetRule[] {
  if (json === undefined || json === null) return []
  if (!Array.isArray(json)) throw new Error('"solidrt.assets.files" must be a list of rules')
  return json.map((entry, i) => {
    let at = `"solidrt.assets.files[${i}]"`
    if (!isRecord(entry)) throw new Error(`${at} must be an object with "match" and "tool"`)
    for (let key of Object.keys(entry)) {
      if (!RULE_KEYS.includes(key)) throw new Error(`${at}: unknown key ${show(key)} (expected ${RULE_KEYS.join(", ")})`)
    }
    let match = typeof entry.match === "string" ? [entry.match] : entry.match
    if (!Array.isArray(match) || match.length === 0 || !match.every((p) => typeof p === "string" && p !== "")) {
      throw new Error(`${at}: "match" must be a pattern or a list of patterns`)
    }
    let tool = entry.tool
    if (tool !== false && (typeof tool !== "string" || tool === "")) {
      throw new Error(`${at}: "tool" must be a tool name ("3d/model"), a script path ending in .ts, or false`)
    }
    let options = entry.options ?? {}
    if (!isRecord(options)) throw new Error(`${at}: "options" must be an object`)
    if (tool === false && Object.keys(options).length > 0) throw new Error(`${at}: "options" needs a tool`)
    let timeoutMs = entry.timeoutMs ?? CONVERT_TIMEOUT_MS
    if (typeof timeoutMs !== "number" || !Number.isFinite(timeoutMs) || timeoutMs <= 0) {
      throw new Error(`${at}: "timeoutMs" must be a positive number`)
    }
    if (tool === false && entry.timeoutMs !== undefined) throw new Error(`${at}: "timeoutMs" needs a tool`)
    return { match: match as string[], tool, options: { ...options }, timeoutMs }
  })
}

/** The patterns of `rules` that match none of `paths`, as written: a
 * misspelled pattern, which would otherwise bind nothing in silence. */
export function unmatchedRulePatterns(paths: string[], rules: AssetRule[], matches: GlobMatcher): string[] {
  let unmatched: string[] = []
  for (let rule of rules) {
    for (let pattern of rule.match) {
      if (!paths.some((path) => matches(path, pattern))) unmatched.push(pattern)
    }
  }
  return unmatched
}

/** Bind each of `paths` (files under assets/, from the project root) to a
 * tool: the last matching rule, else the one default tool whose `sources`
 * match. Throws an Error that names the file and both tools when two
 * defaults claim one file. */
export function bindAssets(paths: string[], rules: AssetRule[], defaults: DefaultTool[], matches: GlobMatcher): AssetBinding[] {
  return paths.map((path) => {
    let rule = rules.findLast((r) => r.match.some((pattern) => matches(path, pattern)))
    if (rule) {
      return {
        path,
        tool: rule.tool === false ? null : rule.tool,
        options: rule.options,
        timeoutMs: rule.timeoutMs,
        ruled: true,
      }
    }
    let claims = defaults.filter((tool) => tool.sources.some((pattern) => matches(path, pattern)))
    if (claims.length > 1) {
      let names = claims.map((tool) => tool.name).join(" and ")
      throw new Error(`${path} is claimed by ${names}: write a rule in "solidrt.assets.files" that names the tool for it`)
    }
    return { path, tool: claims[0]?.name ?? null, options: {}, timeoutMs: CONVERT_TIMEOUT_MS, ruled: false }
  })
}
