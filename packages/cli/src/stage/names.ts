// The names the asset stage gives things in its cache, shared by its flux
// side (stage.ts, cache.ts) and its bun side (src/assets/prepare.ts):
// globals only (the Web Crypto digest both hosts have), no module of
// either.

/** The stage's cache under a project root (cache.ts). */
export const CACHE_DIR = ".solidrt-data/assets"

/** The folder of the pins under the cache, and the pin of process `pid`
 * in it: the bun flows remove the pin the stage wrote for them. */
export const PINS_DIR = "pins"
export function pinFileName(pid: number): string {
  return `${pid}.json`
}

/** The lowercase hex sha256 of `data` (a string as its UTF-8 bytes). */
export async function sha256(data: Uint8Array | string): Promise<string> {
  // Every caller's bytes are a file's or a string's, never shared memory.
  let bytes = (typeof data === "string" ? new TextEncoder().encode(data) : data) as Uint8Array<ArrayBuffer>
  let digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))
  let hex = ""
  for (let byte of digest) hex += byte.toString(16).padStart(2, "0")
  return hex
}

// How many hex digits of the name's hash a tool's file name carries: enough
// that two names of one project never meet.
const NAME_HASH_DIGITS = 12

/** A tool's name as a file name: the characters that are safe on every
 * file system, and a hash of the whole name, so "./scripts/a.ts" and
 * "_/scripts/a.ts" stay apart. Names a prepared bundle and a cache folder. */
export async function toolFileName(name: string): Promise<string> {
  let safe = name.replace(/[^A-Za-z0-9._-]+/g, "_").replace(/^[._]+/, "")
  return `${safe}-${(await sha256(name)).slice(0, NAME_HASH_DIGITS)}`
}
