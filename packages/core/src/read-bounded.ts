// The whole-file read of the runtime's loaders (@solidrt/2d's
// loadSkeleton, @solidrt/3d's loadModel, loadSplat and loadEnvironment):
// a file is outside input, so its size is bounded through the one check
// the tools apply (file-size.ts), on its stat before the read and again
// on the bytes read. Re-exported by @solidrt/core/internal.

import { file } from "flux:fs"
import { checkSourceSize } from "./file-size"

/** Read the file at `path` whole, refusing one larger than `maxBytes`
 * before it is read (by its stat) and again on the bytes read (the file
 * can grow between). `site` is the loader's name, which every message
 * starts with (`<site>: <path> is <size> bytes, over the limit of
 * <maxBytes> (maxBytes)`); a `maxBytes` that is not a positive whole
 * number is a TypeError. */
export async function readBoundedFile(site: string, path: string, maxBytes: number): Promise<Uint8Array> {
  if (!(Number.isSafeInteger(maxBytes) && maxBytes > 0)) throw new TypeError(`${site}: maxBytes must be a positive whole number of bytes, got ${String(maxBytes)}`)
  let handle = file(path)
  let what = site + ": " + path
  let stat = await handle.stat()
  checkSourceSize({ isFile: stat.type === "file", size: stat.size }, maxBytes, "maxBytes", what)
  let bytes = await handle.bytes()
  checkSourceSize({ isFile: true, size: bytes.byteLength }, maxBytes, "maxBytes", what)
  return bytes
}
