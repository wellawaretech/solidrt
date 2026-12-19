// The iOS Player's identity, its build version and its Info.plist template
// (src/ios/plist.ts): a Player at a release version is the published one,
// any other the dev Player at the placeholder version; the build version is
// read from vtool's report; every template field is filled or refused.
import { test, expect } from "flux:test"
import { fillTemplate, parseBuildVersion, playerBundle } from "../src/ios/plist.ts"

test("a Player at a release version is the published one", () => {
  expect(playerBundle("1.2.3")).toEqual({ bundleId: "com.solidrt.player", name: "Player", version: "1.2.3" })
})

test("a checkout's build or a placeholder package is the dev Player", () => {
  let dev = { bundleId: "com.solidrt.player.dev", name: "Player.dev", version: "0.0.0" }
  expect(playerBundle(null)).toEqual(dev)
  expect(playerBundle("0.0.0")).toEqual(dev)
  expect(playerBundle("0.0.96-12-gabc")).toEqual(dev)
})

test("the build version is read from vtool's report", () => {
  let report = [
    "/path/to/solidrt-go:",
    "Load command 11",
    "      cmd LC_BUILD_VERSION",
    "  cmdsize 32",
    " platform IOSSIMULATOR",
    "    minos 17.0",
    "      sdk 27.0",
    "   ntools 1",
    "     tool LD",
    "  version 27037.1",
  ].join("\n")
  expect(parseBuildVersion(report)).toEqual({ platform: "IOSSIMULATOR", minos: "17.0" })
  expect(parseBuildVersion("/path/to/solidrt-go:\n")).toBe(null)
})

test("every field is filled in", () => {
  let template = "<string>@BUNDLE_ID@</string><string>@VERSION@</string><string>@VERSION@</string>"
  expect(fillTemplate(template, { BUNDLE_ID: "com.example.player", VERSION: "1.0.0" })).toBe(
    "<string>com.example.player</string><string>1.0.0</string><string>1.0.0</string>",
  )
})

test("a field without a value is refused", () => {
  expect(() => fillTemplate("<string>@NAME@</string>", {})).toThrow("@NAME@ has no value")
})
