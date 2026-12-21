// The assets an app test reads under sol test (src/test/main.ts): the
// project's assets/ as the asset stage builds them in the dev profile, so
// a path names the source and reads the converted bytes, as under the dev
// server. Not in the fixture's tests/ folder, so no `sol test` runs it in
// the fixture itself, where its conversions would leave a cache:
// asset-flows.test.ts runs it on a copy, moved into the copy's tests/.

import { test, expect } from "@solidrt/test"
import { file } from "flux:fs"

test("an app test reads a converted asset under its source's path", async () => {
  expect(await file("assets/a.txt").text()).toBe("ALPHA\nPART\n")
  expect(await file("assets/sub/c.rev").text()).toBe("string\n")
  expect(await file("assets/plain.bin").text()).toBe("plain bytes\n")
})

test("a dev profile ships a shader with its comments", async () => {
  expect(await file("assets/shader.glsl").text()).toContain("/* white */")
})
