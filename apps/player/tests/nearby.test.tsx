// The Connect screen's Nearby card. Under `sol test` discovery stays in the
// engine: what the test advertises is what the card finds.

import { expect, test } from "@solidrt/test"
import { advertise, type Service } from "flux:discovery"
import { NearbyCard } from "../src/parts/nearby-card.tsx"
import {
  cleanText,
  followServers,
  serverOf,
  SERVICE_TYPE,
  type NearbyServer,
} from "../src/parts/nearby.ts"

const EMPTY = /--lan/

function service(addresses: string[], txt: Record<string, string> = {}): Service {
  return { name: "desk", type: SERVICE_TYPE, host: "desk.local", port: 34884, addresses, txt }
}

test("the card lists the servers there are, and dials the address of the pressed one", async (app) => {
  let dialed: string[] = []
  await app.mount(() => <NearbyCard onConnect={(address) => dialed.push(address)} />)
  await app.settle()
  expect(app.find({ text: EMPTY }).visible).toBe(true)

  let first = await advertise({
    type: SERVICE_TYPE,
    port: 34885,
    name: "desk",
    txt: { project: "zebra" },
  })
  await advertise({ type: SERVICE_TYPE, port: 34884, name: "laptop", txt: { project: "apple" } })
  await app.settle()
  expect(app.find({ text: EMPTY }).exists).toBe(false)
  expect(app.find({ text: "apple" }).box.y).toBeLessThan(app.find({ text: "zebra" }).box.y)
  expect(app.find({ text: "desk - 127.0.0.1:34885" }).visible).toBe(true)
  expect(dialed).toEqual([])
  await app.tap(app.find({ text: "apple" }))
  expect(dialed).toEqual(["127.0.0.1:34884"])

  await first.close()
  await app.settle()
  expect(app.find({ text: "zebra" }).exists).toBe(false)
})

test("the card is not there where the OS has no discovery", async (app) => {
  app.setAvailability("discovery", "unavailable")
  await app.mount(() => <NearbyCard onConnect={() => {}} />)
  await app.settle()
  expect(app.find({ text: "Nearby" }).exists).toBe(false)
  app.setAvailability("discovery", "available")
  await app.settle()
  expect(app.find({ text: "Nearby" }).visible).toBe(true)
})

test("the list shows the first 32 servers by project", async (app) => {
  let lists: NearbyServer[][] = []
  let stop = followServers((servers) => lists.push(servers))
  for (let i = 10; i < 50; i++) {
    let txt = { project: `p${i}` }
    await advertise({ type: SERVICE_TYPE, port: 34884, name: `desk ${i}`, txt })
  }
  await app.settle()
  let last = lists.at(-1)!
  expect(last.length).toBe(32)
  expect(last[0]!.project).toBe("p10")
  expect(last[31]!.project).toBe("p41")
  stop()
})

test("texts from the network are one short line", () => {
  expect(cleanText("  my\n\tgame\u{202e}x\u{0} ")).toBe("my game x")
  expect(cleanText("a".repeat(60))).toBe("a".repeat(45) + "...")
  expect(cleanText("e" + "\u{301}".repeat(20) + "x")).toBe("e\u{301}\u{301}x")
  expect(cleanText("\u{1f3ae}".repeat(48))).toBe("\u{1f3ae}".repeat(48))
  expect(serverOf(service(["192.0.2.1"], { project: "\u{200b}\n" }))?.project).toBe("Dev server")
})

test("the address is one that can be dialed", () => {
  expect(serverOf(service(["192.0.2.1", "2001:db8::1"]))?.address).toBe("192.0.2.1:34884")
  expect(serverOf(service(["fe80::1%3", "2001:db8::1"]))?.address).toBe("[2001:db8::1]:34884")
  expect(serverOf(service(["fe80::1%3"]))).toBe(null)
})
