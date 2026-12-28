// The `solidrt.discovery` rules (src/lib/discovery.ts): a list of service
// types, checked as the runtime checks them, in the manifest once each and
// sorted, and never beside "internet": false.
import { test, expect } from "flux:test"
import { checkDiscovery, discoveryEntry } from "../src/lib/discovery.ts"

test("a well-formed or unset declaration passes", () => {
  expect(checkDiscovery({})).toBe(null)
  expect(checkDiscovery({ discovery: null })).toBe(null)
  expect(checkDiscovery({ discovery: [] })).toBe(null)
  let types = ["_mygame._tcp", "_a._udp", "_my-game2._tcp", "_abcdefghijklmno._tcp", "_MyGame._tcp"]
  expect(checkDiscovery({ discovery: types, uses: { internet: true } })).toBe(null)
})

test("anything else is told what is wrong", () => {
  expect(checkDiscovery({ discovery: "_mygame._tcp" })).toContain(
    "must be an array of service types",
  )
  let wrong = [
    "mygame._tcp",
    "_mygame",
    "_mygame._sctp",
    "_mygame._tcp.local",
    "_._tcp",
    "_-a._tcp",
    "_a-._tcp",
    "_a--b._tcp",
    "_12._tcp",
    "_a_b._tcp",
    "_abcdefghijklmnop._tcp",
    "",
    5,
  ]
  for (let type of wrong) {
    expect(checkDiscovery({ discovery: [type] })).toContain(
      `${JSON.stringify(type)} is not a service type`,
    )
  }
})

test("discovery without the network is a mistake", () => {
  expect(checkDiscovery({ discovery: ["_a._tcp"], uses: { internet: false } })).toContain(
    '"internet": false',
  )
  expect(checkDiscovery({ discovery: [], uses: { internet: false } })).toBe(null)
})

test("the manifest has each type once, sorted, and nothing without one", () => {
  expect(discoveryEntry({ discovery: ["_b._tcp", "_a._tcp", "_B._tcp"] })).toEqual({
    discovery: ["_a._tcp", "_b._tcp"],
  })
  expect(discoveryEntry({ discovery: [] })).toEqual({})
  expect(discoveryEntry({})).toEqual({})
  expect(discoveryEntry(null)).toEqual({})
})
