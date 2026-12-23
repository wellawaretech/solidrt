// The runtime loaders bound the file they read (`maxBytes`, each with a
// named default): a file over the bound is refused by its stat before it
// is read, with the loader, the path, the size and the bound in the
// message; a bound that is not a positive whole number is a TypeError;
// a file within the bound reaches the decoder. The files are written to
// the app's private folder and removed on every outcome.

import { test, expect } from "@solidrt/test"
import { file } from "flux:fs"
import { loadEnvironment, loadModel, loadSplat, MAX_ENVIRONMENT_FILE_BYTES, MAX_MODEL_FILE_BYTES, MAX_SPLAT_FILE_BYTES } from "../src/index.ts"

// The bytes of every file here: no format at all, so a read that gets
// past the bound fails in the decoder.
const JUNK_BYTES = 64

/** Run `body` with `path` holding junk; the file is removed after. */
async function withJunk(path: string, body: () => Promise<void>): Promise<void> {
  await file(path).write(new Uint8Array(JUNK_BYTES).fill(1))
  try {
    await body()
  } finally {
    await file(path).remove()
  }
}

/** The message a promise rejects with, "" when it resolves. */
async function rejection(p: Promise<unknown>): Promise<string> {
  return p.then(
    () => "",
    (e: Error) => e.message,
  )
}

// Each loader as a call that takes the bound, beside its default.
let loaders: { site: string; path: string; load: (path: string, maxBytes?: number) => Promise<unknown>; bound: number }[] = [
  { site: "loadModel", path: "bound.sol3m", load: (path, maxBytes) => loadModel(path, { autoFree: false, maxBytes }), bound: MAX_MODEL_FILE_BYTES },
  { site: "loadSplat", path: "bound.sol3s", load: (path, maxBytes) => loadSplat(path, { maxBytes }), bound: MAX_SPLAT_FILE_BYTES },
  { site: "loadEnvironment", path: "bound.sol3e", load: (path, maxBytes) => loadEnvironment(path, { maxBytes }), bound: MAX_ENVIRONMENT_FILE_BYTES },
]

for (let { site, path, load, bound } of loaders) {
  test(`${site} refuses a file over maxBytes before it is read`, async app => {
    await app.mount(() => <view width={8} height={8} />)
    await withJunk(path, async () => {
      expect(await rejection(load(path, JUNK_BYTES - 1))).toBe(`${site}: ${path} is ${JUNK_BYTES} bytes, over the limit of ${JUNK_BYTES - 1} (maxBytes)`)
      expect(await rejection(load(path, 0))).toBe(`${site}: maxBytes must be a positive whole number of bytes, got 0`)
      // Within the bound, explicit or the default, the bytes reach the
      // decoder, which refuses them for what they are.
      for (let within of [JUNK_BYTES, undefined]) {
        let message = await rejection(load(path, within))
        expect(message).not.toBe("")
        expect(message).not.toContain("over the limit")
      }
      expect(bound).toBeGreaterThan(JUNK_BYTES)
    })
  })
}
