// Flux.availability: whether a platform facility is there now, in this
// engine. The test host records links, shares, haptics, scheduled wakes and
// notifications and keeps discovery in the engine, so it reports those
// available whatever the machine has; the device facilities stay unknown
// until their enumeration lands. The platform names are not in the build's
// list.
import { expect, test } from "flux:test"

test("the test host reports its recorded facilities available", () => {
  expect(Flux.availability("link")).toBe("available")
  expect(Flux.availability("share")).toBe("available")
  expect(Flux.availability("haptics")).toBe("available")
})

test("a device facility is unknown", () => {
  expect(Flux.availability("camera")).toBe("unknown")
})

test("the test host keeps wakes in its engine, so it reports them available", () => {
  expect(Flux.availability("wake")).toBe("available")
})

test("the test host keeps notifications in its engine, so it reports them available", () => {
  expect(Flux.availability("notify")).toBe("available")
})

test("the test host keeps discovery in its engine, so it reports it available", () => {
  expect(Flux.availability("discovery")).toBe("available")
})

test("video-encode is a facility name", () => {
  expect(["available", "unavailable", "unknown"]).toContain(Flux.availability("video-encode"))
})

test("an unknown facility name throws a TypeError", () => {
  expect(() => Flux.availability("teleport")).toThrow(TypeError)
  expect(() => Flux.availability("teleport")).toThrow("Flux.availability: unknown facility teleport")
})

test("Flux.capabilities holds no platform facility", () => {
  for (let name of ["link", "share", "haptics", "dialog", "clipboard-image", "wake", "notify", "discovery"]) {
    expect(Flux.capabilities.includes(name)).toBe(false)
  }
})

test("Flux stays frozen with availability on it", () => {
  expect(Object.isFrozen(Flux)).toBe(true)
  expect(typeof Flux.availability).toBe("function")
})
