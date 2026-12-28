// The dev server's announcement (src/server/announce.ts). Under `sol test`
// discovery stays in the engine, so nothing here reaches the network.

import { browse } from "flux:discovery"
import { expect, test } from "flux:test"
import { announce, projectLabel } from "../src/server/announce.ts"

test("the project's name is the last part of the key, cut between characters", () => {
  expect(projectLabel("/work/my-game")).toBe("my-game")
  expect(projectLabel("/work/app.tsx")).toBe("app.tsx")
  let long = projectLabel("/work/" + "\u{e9}".repeat(150))
  expect(long).toBe("\u{e9}".repeat(100))
})

test("a server is announced with its project and port, and nothing after the stop", async () => {
  let browser = await browse("_solidrt._tcp")
  let lines: string[] = []
  let stop = announce("/work/my-game", 34884, (line) => lines.push(line))
  let events = browser[Symbol.asyncIterator]()
  let found = await events.next()
  expect(found.value).toMatchObject({
    kind: "found",
    service: { port: 34884, txt: { project: "my-game" } },
  })
  expect(Object.keys(found.value!.service.txt)).toEqual(["project"])
  stop()
  expect((await events.next()).value).toMatchObject({ kind: "lost" })
  expect(lines).toHaveLength(1)
  expect(lines[0]).toContain(`list this server as "${found.value!.service.name}"`)
  browser.close()
})

test("a server stopped before the answer is not announced", async () => {
  let lines: string[] = []
  let browser = await browse("_solidrt._tcp")
  announce("/work/my-game", 34884, (line) => lines.push(line))()
  await new Promise<void>((resolve) => setTimeout(() => resolve(), 20))
  expect(browser.services).toEqual([])
  expect(lines).toEqual([])
  browser.close()
})
