// The size bound on a file read from outside: one check and one message
// for the build-time tools (re-exported by @solidrt/core/convert, the tool
// contract) and for the runtime's loaders (re-exported by
// @solidrt/core/internal for the extensions, e.g. @solidrt/2d's
// loadSkeleton). Pure: it imports nothing, so a tool under bun and the
// runtime load the same code.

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
