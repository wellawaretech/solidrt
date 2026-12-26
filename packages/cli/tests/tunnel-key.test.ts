// The dev server's tunnel key (src/server/tunnel.ts): a file only this user
// reads, one an earlier build made with the folder's permissions included,
// and never a plain file where that is refused.
import { expect, test } from "flux:test"
import { dir, file } from "flux:fs"
import { join } from "flux:path"
import { ownerOnly, readableByAll } from "../../../flux/tests/common/owner-only.ts"
import { createTunnelEndpoint } from "../src/server/tunnel.ts"

/** The key of an endpoint made over `keyDir`, and what the server warned. */
async function start(keyDir: string): Promise<{ key: string; warnings: string[] }> {
  let warnings: string[] = []
  let original = console.warn
  console.warn = (...args) => void warnings.push(args.join(" "))
  try {
    let endpoint = await createTunnelEndpoint(null, keyDir)
    let key = endpoint.secretKey
    await endpoint.close()
    return { key, warnings }
  } finally {
    console.warn = original
  }
}

test("a first run saves its key for this user only, and the next one takes it", async () => {
  let keyDir = "servers/first"
  let first = await start(keyDir)
  let path = join(keyDir, "tunnel.key")
  expect(await file(path).text()).toBe(first.key)
  expect(await ownerOnly(path)).toBe(true)
  expect(await start(keyDir)).toEqual(first)
  expect(first.warnings).toEqual([])
})

test("a key file that others can read is made private, with its key", async () => {
  let keyDir = "servers/earlier"
  let { key } = await start(keyDir)
  let path = join(keyDir, "tunnel.key")
  await file(path).remove()
  await file(path).write(key)
  await readableByAll(path)
  expect(await ownerOnly(path)).toBe(false)
  expect(await start(keyDir)).toEqual({ key, warnings: [] })
  expect(await file(path).text()).toBe(key)
  expect(await ownerOnly(path)).toBe(true)
})

// A folder in the file's place stands for every file that cannot be private.
test("a refused key is not saved: the server runs with it and warns once", async () => {
  let keyDir = "servers/refused"
  await dir(join(keyDir, "tunnel.key")).create()
  let { key, warnings } = await start(keyDir)
  expect(key.length).toBe(64)
  expect(warnings.length).toBe(1)
  expect(warnings[0]).toContain("The tunnel key is not saved")
  expect((await dir(keyDir).entries()).map((entry) => entry.name)).toEqual(["tunnel.key"])
  expect(await dir(join(keyDir, "tunnel.key")).entries()).toEqual([])
})
