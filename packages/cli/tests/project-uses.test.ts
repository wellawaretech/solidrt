// The `solidrt.uses` rules (src/lib/uses.ts): every name is on unless
// switched off, except the default-off ones ("exact-alarm"), which are on
// only when set; the manifest carries the declared set sorted, and the old
// spellings (the "capabilities" key, the "vibration" name) are told their
// new names.
import { test, expect } from "flux:test"
import { checkUses, DEFAULT_OFF, resolveUses, usesEntry, USES } from "../src/lib/uses.ts"

// Every name that is on by default, in USES order.
const ON_BY_DEFAULT = USES.filter((name) => !DEFAULT_OFF.includes(name))
// Every name switched off.
const ALL_OFF = { camera: false, microphone: false, haptics: false, internet: false, alarm: false, "exact-alarm": false }

test("every name is on unless switched off, but a default-off name", () => {
  expect(resolveUses({})).toEqual(["camera", "microphone", "haptics", "internet", "alarm"])
  expect(resolveUses({ uses: { camera: true } })).toEqual(ON_BY_DEFAULT)
  expect(resolveUses({ uses: { camera: false } })).toEqual(["microphone", "haptics", "internet", "alarm"])
  expect(resolveUses({ uses: ALL_OFF })).toEqual([])
})

test("exact-alarm is off unless set, and alarm is on", () => {
  expect(DEFAULT_OFF).toEqual(["exact-alarm"])
  expect(resolveUses({}).includes("exact-alarm")).toBe(false)
  expect(resolveUses({}).includes("alarm")).toBe(true)
  expect(resolveUses({ uses: { "exact-alarm": true } })).toEqual([...USES])
  expect(resolveUses({ uses: { alarm: false } }).includes("alarm")).toBe(false)
})

test("the manifest carries the declared set sorted, and nothing without a project", () => {
  expect(usesEntry({})).toEqual({ uses: ["alarm", "camera", "haptics", "internet", "microphone"] })
  expect(usesEntry({ uses: { haptics: false } })).toEqual({ uses: ["alarm", "camera", "internet", "microphone"] })
  expect(usesEntry({ uses: { "exact-alarm": true } })).toEqual({
    uses: ["alarm", "camera", "exact-alarm", "haptics", "internet", "microphone"],
  })
  expect(usesEntry({ uses: ALL_OFF })).toEqual({ uses: [] })
  expect(usesEntry(null)).toEqual({})
  expect(JSON.stringify(usesEntry({ uses: { microphone: false } }))).toBe('{"uses":["alarm","camera","haptics","internet"]}')
})

test("a well-formed or unset declaration passes", () => {
  expect(checkUses({})).toBe(null)
  expect(checkUses({ uses: null })).toBe(null)
  expect(checkUses({ uses: { camera: true, microphone: false, haptics: true, internet: true } })).toBe(null)
  expect(checkUses({ uses: { alarm: true, "exact-alarm": true } })).toBe(null)
})

test("the old key and the old name are told their new names", () => {
  expect(checkUses({ capabilities: { camera: false } })).toBe('"solidrt": "capabilities" is now named "uses"; rename the key')
  expect(checkUses({ uses: { vibration: true } })).toBe('"solidrt.uses": "vibration" is now named "haptics"; rename the key')
})

test("the shape: a map of a known name to true or false", () => {
  expect(checkUses({ uses: ["camera"] })).toBe('"solidrt": "uses" must be a map of name to true/false')
  expect(checkUses({ uses: true })).toBe('"solidrt": "uses" must be a map of name to true/false')
  expect(checkUses({ uses: { bluetooth: true } })).toBe('"solidrt.uses": "bluetooth" is not one of camera, microphone, haptics, internet, alarm, exact-alarm')
  expect(checkUses({ uses: { camera: "yes" } })).toBe('"solidrt.uses": "camera" must be true or false')
})
