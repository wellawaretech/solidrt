// The asset stage's cache, one per project, shared by every flow (dev,
// test, render, pack) and by every process on it:
//
//   <project>/.solidrt-data/assets/
//     records/<sha256 of the asset path>.json   one AssetRecord per converted source
//     objects/<sha256 of the output>            the converted files
//     tools/<tool file name>                    the prepared tool bundles (src/assets/prepare.ts)
//     cache/<tool file name>/                   each tool's own partial results
//     work/<pid>-<n>.*                          request, result and output of one running conversion
//     pins/<pid>.json                           the objects a live process serves or ships
//
// A record and an object are written to a temporary name and renamed, so
// two processes never see half a file. There is no shared index and no
// lock. Two processes may convert one source at once: each object is
// whole, and the record written last wins. The prune is what could take
// another process's work: it skips while any live process has a
// conversion running (its work files, as long as they are younger than
// the longest a conversion can run: an older one is left by a process
// that crashed, whose pid another process took since), and it leaves the
// objects and the cache files younger than PRUNE_GRACE_MS, so what a
// process stored and is about to record, or a tool wrote and is about to
// list, stays. A process that serves or ships objects (a dev server, the
// bun flows between the stage and their copy) pins them: the prune keeps
// every object a pin names while the pin's process lives, whatever the
// records name now. A record that cannot be read, or holds what no stage
// wrote, reads as no record.

import { dir, file } from "flux:fs"
import { basename, join } from "flux:path"
import { alive } from "flux:process"
import { sha256Hex } from "@solidrt/core/convert"
import { CACHE_DIR, pinFileName, PINS_DIR, toolFileName } from "./names"
import { MAX_FILES_PER_CONVERSION } from "./rules"

// The largest pin the prune reads: a project's every converted file, at
// 64 hex digits each and a few bytes of JSON. A larger file is no pin of
// ours.
const MAX_PIN_BYTES = 16 * 1024 * 1024

/** How many bytes one listed file takes at most in a result, for its
 * bound in bytes: the largest result the stage reads is this many per file
 * it may list (`maxFilesPerConversion`; 4 MiB at the default), for three
 * lists of paths of a few hundred bytes. A larger file is a failed
 * result. */
export const BYTES_PER_LISTED_FILE = 1024

/** How many bytes a record adds per input to the result it is made of:
 * the input's sha256 (64 hex digits, or null) and the JSON around it
 * (`{"path":,"sha256":""}`, 22 bytes), with room. */
export const RECORD_BYTES_PER_INPUT = 128

// The longest path a record holds outside its lists, in UTF-16 units: the
// source's, and a project script's as the tool's name. Windows' longest
// path, the longest of the platforms'.
const MAX_PATH_UNITS = 32767

// The most bytes one UTF-16 unit of a path takes in a record's JSON: three
// in UTF-8 (a pair is four for two units), and a `"` escaped is two. No
// control character (six, escaped) is in a path a conversion took.
const MAX_BYTES_PER_PATH_UNIT = 3

// The rest of a record outside its lists: the key and the output's
// sha256, the size, the key names and the JSON around them.
const RECORD_SCAFFOLD_BYTES = 1024

/** What a record holds besides its result's lists and their hashes: the
 * source's path and the tool's name, each at its longest, and the rest. */
export const RECORD_FIXED_BYTES = 2 * MAX_PATH_UNITS * MAX_BYTES_PER_PATH_UNIT + RECORD_SCAFFOLD_BYTES

/** The largest result the stage reads under `maxFiles`
 * (`maxFilesPerConversion`). */
export function resultMaxBytes(maxFiles: number): number {
  return maxFiles * BYTES_PER_LISTED_FILE
}

/** The largest record the stage reads under `maxFiles`: what the largest
 * result it took can make, its lists as the result had them (JSON writes
 * a path no longer than a tool can), a hash per input and the fixed part.
 * So every record the stage writes reads back; a larger file is no record
 * of ours. */
export function recordMaxBytes(maxFiles: number): number {
  return resultMaxBytes(maxFiles) + maxFiles * RECORD_BYTES_PER_INPUT + RECORD_FIXED_BYTES
}

const HEX = /^[0-9a-f]{64}$/

/** How many files the stage hashes at once. */
export const HASHES_IN_FLIGHT = 8

/** How many bytes of the files being hashed the stage holds at once: each
 * is read whole (Web Crypto has no incremental digest). A larger file is
 * hashed alone. */
export const HASH_BYTES_IN_FLIGHT = 64 * 1024 * 1024

/** How young an object or a cache file no record names may be and still
 * stay in a prune: the time between another process storing it and
 * recording it, with a wide margin. */
export const PRUNE_GRACE_MS = 60_000

/** One recorded input: its path from the project root and its sha256 when
 * the record was written, null when it did not exist then (a record is
 * written only for a conversion whose inputs held still: stage.ts). */
export type RecordedInput = { path: string; sha256: string | null }

/** What the cache keeps of one conversion. */
export type AssetRecord = {
  /** The source, as its path from the project root. */
  path: string
  /** The tool's name, as bound. */
  tool: string
  /** The conversion's key (stage.ts, conversionKey). */
  key: string
  inputs: RecordedInput[]
  consumed: string[]
  /** The tool's cache files this conversion used, from its cache folder. */
  cache: string[]
  /** The sha256 of the output, the name of its object. */
  output: string
  size: number
}

export type CacheLayout = { root: string; records: string; objects: string; tools: string; cache: string; work: string; pins: string }

export function cacheLayout(project: string): CacheLayout {
  let root = join(project, CACHE_DIR)
  return {
    root,
    records: join(root, "records"),
    objects: join(root, "objects"),
    tools: join(root, "tools"),
    cache: join(root, "cache"),
    work: join(root, "work"),
    pins: join(root, PINS_DIR),
  }
}

// The hashing lane of this process: at most HASHES_IN_FLIGHT files and
// HASH_BYTES_IN_FLIGHT bytes read at once, whoever asks (every plan of a dev
// server, the conversions' inputs).
let hashing = { files: 0, bytes: 0, waiting: [] as (() => void)[] }

async function withHashBudget<T>(size: number, run: () => Promise<T>): Promise<T> {
  while (hashing.files > 0 && (hashing.files >= HASHES_IN_FLIGHT || hashing.bytes + size > HASH_BYTES_IN_FLIGHT)) {
    await new Promise<void>((resolve) => hashing.waiting.push(resolve))
  }
  hashing.files++
  hashing.bytes += size
  try {
    return await run()
  } finally {
    hashing.files--
    hashing.bytes -= size
    // Every waiter looks again: a freed large share may admit several.
    for (let wake of hashing.waiting.splice(0)) wake()
  }
}

/** The sha256 of a file's bytes, or null when there is no such file.
 * Throws when there is one that cannot be read (a directory, a file this
 * user may not read), naming it. */
export async function hashFile(path: string): Promise<string | null> {
  let handle = file(path)
  let stat
  try {
    stat = await handle.stat()
  } catch {
    return null
  }
  if (stat.type !== "file") throw new Error(`Cannot read ${path}: it is a ${stat.type}, not a file`)
  return withHashBudget(stat.size, async () => {
    try {
      return await sha256Hex(await handle.bytes())
    } catch (e) {
      // Gone between the stat and the read, or there and unreadable.
      let there = await handle.stat().then(
        () => true,
        () => false,
      )
      if (!there) return null
      throw new Error(`Cannot read ${path}: ${e instanceof Error ? e.message : String(e)}`)
    }
  })
}

/** The object file of an output with this sha256. */
export function objectPath(layout: CacheLayout, output: string): string {
  return join(layout.objects, output)
}

async function recordPath(layout: CacheLayout, path: string): Promise<string> {
  return join(layout.records, `${await sha256Hex(path)}.json`)
}

function isStringList(value: unknown, maxFiles: number): value is string[] {
  return Array.isArray(value) && value.length <= maxFiles && value.every((entry) => typeof entry === "string")
}

// A record as written by writeRecord, or null: the files under .solidrt-data
// are ours, but a crash, a hand edit or another version of sol may leave
// anything there. `maxFiles` is the bound of each list
// (`maxFilesPerConversion`): a record of a longer list was written under a
// higher bound, and its source converts again under this one.
function checkRecord(json: unknown, path: string, maxFiles: number): AssetRecord | null {
  if (typeof json !== "object" || json === null) return null
  let r = json as Record<string, unknown>
  if (r.path !== path || typeof r.tool !== "string" || typeof r.key !== "string") return null
  if (typeof r.output !== "string" || !HEX.test(r.output) || typeof r.size !== "number") return null
  if (!isStringList(r.consumed, maxFiles) || !isStringList(r.cache, maxFiles)) return null
  if (!Array.isArray(r.inputs) || r.inputs.length > maxFiles) return null
  for (let input of r.inputs) {
    if (typeof input !== "object" || input === null) return null
    if (typeof input.path !== "string" || (input.sha256 !== null && typeof input.sha256 !== "string")) return null
  }
  return {
    path,
    tool: r.tool,
    key: r.key,
    inputs: r.inputs.map((input) => ({ path: input.path, sha256: input.sha256 })),
    consumed: r.consumed,
    cache: r.cache,
    output: r.output,
    size: r.size,
  }
}

async function readJson(path: string, maxBytes: number): Promise<unknown> {
  let handle = file(path)
  try {
    if ((await handle.stat()).size > maxBytes) return null
    return JSON.parse(await handle.text())
  } catch {
    return null
  }
}

/** The record of the asset at `path`, or null. `maxFiles` bounds each of
 * its lists (`maxFilesPerConversion`). */
export async function readRecord(layout: CacheLayout, path: string, maxFiles = MAX_FILES_PER_CONVERSION): Promise<AssetRecord | null> {
  return checkRecord(await readJson(await recordPath(layout, path), recordMaxBytes(maxFiles)), path, maxFiles)
}

export async function writeRecord(layout: CacheLayout, record: AssetRecord): Promise<void> {
  await dir(layout.records).create()
  await file(await recordPath(layout, record.path)).write(JSON.stringify(record), { atomic: true })
}

/** Move a finished output into the objects under its sha256. An object of
 * that hash exists already when another source converts to the same
 * bytes: the output is then dropped. */
export async function storeObject(layout: CacheLayout, output: string, hash: string): Promise<void> {
  await dir(layout.objects).create()
  let target = objectPath(layout, hash)
  if (await file(target).exists()) await file(output).remove()
  else await file(output).rename(target)
}

// The pin of process `pid`.
function pinPath(layout: CacheLayout, pid: number): string {
  return join(layout.pins, pinFileName(pid))
}

/** Pin the objects among `files` (the files a process serves or ships:
 * sources and objects) for process `pid`, in place of what it pinned
 * before: the prune of every process keeps them while `pid` lives. None
 * among them removes the pin. */
export async function writePin(layout: CacheLayout, pid: number, files: string[]): Promise<void> {
  let objects = [...new Set(files.map((at) => basename(at)).filter((name, i) => objectPath(layout, name) === files[i]))].sort()
  if (objects.length === 0) return removePin(layout, pid)
  await dir(layout.pins).create()
  await file(pinPath(layout, pid)).write(JSON.stringify({ objects }), { atomic: true })
}

/** Drop the pin of process `pid`, when it has one. */
export async function removePin(layout: CacheLayout, pid: number): Promise<void> {
  await file(pinPath(layout, pid))
    .remove()
    .catch(() => {})
}

// A temporary of an atomic write (flux:fs's `write(..., { atomic: true })`
// writes `.<name>.<pid>.<n>.tmp` beside the file and renames it): another
// process's write in progress, which the prune leaves alone in the folders
// written so (records/, pins/). One that a crash left stays: it is no
// larger than a record or a pin.
function isWriteTemporary(name: string): boolean {
  return name.startsWith(".")
}

// The objects the live processes pin. The pin of a process that is gone
// is removed; one that cannot be read pins nothing.
async function pinnedObjects(layout: CacheLayout): Promise<Set<string>> {
  let pinned = new Set<string>()
  for (let name of await filesBelow(layout.pins)) {
    if (isWriteTemporary(name)) continue
    let path = join(layout.pins, name)
    let pid = Number(name.slice(0, -".json".length))
    if (!name.endsWith(".json") || !Number.isInteger(pid) || pid <= 0 || !alive(pid)) {
      await file(path).remove().catch(() => {})
      continue
    }
    let json = await readJson(path, MAX_PIN_BYTES)
    let objects = typeof json === "object" && json !== null ? (json as { objects?: unknown }).objects : undefined
    if (!Array.isArray(objects)) continue
    for (let object of objects) if (typeof object === "string" && HEX.test(object)) pinned.add(object)
  }
  return pinned
}

/** Every file below `root`, as paths from it written with "/"; none for a
 * folder that is not there. */
export async function filesBelow(root: string): Promise<string[]> {
  let out: string[] = []
  let walk = async (path: string, prefix: string) => {
    let entries
    try {
      entries = await dir(path).entries()
    } catch {
      return
    }
    for (let entry of entries) {
      if (entry.type === "directory") await walk(entry.path, `${prefix}${entry.name}/`)
      else if (entry.type === "file") out.push(`${prefix}${entry.name}`)
    }
  }
  await walk(root, "")
  return out.sort()
}

// Whether a file is younger than `graceMs` (or gone, or without a time).
async function young(path: string, now: number, graceMs: number): Promise<boolean> {
  try {
    let mtime = (await file(path).stat()).mtime
    return mtime === undefined || now - mtime < graceMs
  } catch {
    return true
  }
}

/**
 * Delete what no source needs any more: the records of the paths not in
 * `keep` (a file gone from assets/, or one no tool converts now), the
 * objects no record names, the files under a tool's cache folder that no
 * record of that tool lists (cache folders are named by `toolFileName`),
 * and the work files of a process that is gone or that are older than
 * `workMaxAgeMs` (the longest a conversion can run: stage.ts). An object a
 * live process pins stays (writePin), and the pins of the processes that
 * are gone go. Nothing
 * while a live process (this one too) has a younger work file, a
 * conversion running, and no object or cache file younger than `graceMs`
 * (PRUNE_GRACE_MS; a test passes 0). `maxFiles` bounds a record's lists
 * as readRecord does. Whether it pruned: false when a running conversion
 * kept it from it, so the caller asks again later.
 */
export async function prune(
  layout: CacheLayout,
  keep: Set<string>,
  workMaxAgeMs: number,
  graceMs = PRUNE_GRACE_MS,
  maxFiles = MAX_FILES_PER_CONVERSION,
): Promise<boolean> {
  let now = Date.now()
  let running = false
  for (let name of await filesBelow(layout.work)) {
    let path = join(layout.work, name)
    let pid = Number(name.slice(0, name.indexOf("-")))
    if (Number.isInteger(pid) && pid > 0 && alive(pid) && (await young(path, now, workMaxAgeMs))) running = true
    else await file(path).remove().catch(() => {})
  }
  if (running) return false
  let named = await pinnedObjects(layout)
  let cacheFiles = new Map<string, Set<string>>()
  for (let name of await filesBelow(layout.records)) {
    if (isWriteTemporary(name)) continue
    let path = join(layout.records, name)

    let json = await readJson(path, recordMaxBytes(maxFiles))
    let assetPath = typeof json === "object" && json !== null ? (json as { path?: unknown }).path : undefined
    let record = typeof assetPath === "string" ? checkRecord(json, assetPath, maxFiles) : null
    if (record === null || !keep.has(record.path)) {
      await file(path).remove()
      continue
    }
    named.add(record.output)
    let folder = await toolFileName(record.tool)
    let listed = cacheFiles.get(folder) ?? new Set<string>()
    for (let entry of record.cache) listed.add(entry)
    cacheFiles.set(folder, listed)
  }
  for (let name of await filesBelow(layout.objects)) {
    let path = join(layout.objects, name)
    if (!named.has(name) && !(await young(path, now, graceMs))) await file(path).remove()
  }
  for (let name of await filesBelow(layout.cache)) {
    let at = name.indexOf("/")
    let path = join(layout.cache, name)
    if (at >= 0 && cacheFiles.get(name.slice(0, at))?.has(name.slice(at + 1))) continue
    if (!(await young(path, now, graceMs))) await file(path).remove()
  }
  return true
}
