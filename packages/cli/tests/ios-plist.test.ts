// The iOS bundles' pure half (src/ios/plist.ts): the Player's identity (a
// Player at a release version is the published one, any other the dev Player
// at the placeholder version), the build version read from vtool's report,
// the Player's template filled or refused, and a packed app's Info.plist:
// the id and version rules, the purpose strings its `uses` need, and the
// property list it is written as.
import { test, expect } from "flux:test"
import { appInfo, bundleIdError, bundleVersionError, fillTemplate, parseBuildVersion, playerBundle, plistXml } from "../src/ios/plist.ts"

test("a Player at a release version is the published one", () => {
  expect(playerBundle("1.2.3")).toEqual({ bundleId: "com.solidrt.player", name: "Player", version: "1.2.3" })
})

test("a checkout's build or a placeholder package is the dev Player", () => {
  let dev = { bundleId: "com.solidrt.player.dev", name: "Player.dev", version: "0.0.0" }
  expect(playerBundle(null)).toEqual(dev)
  expect(playerBundle("0.0.0")).toEqual(dev)
  expect(playerBundle("0.0.96-12-gabc")).toEqual(dev)
})

test("a project runtime's Player is the project's, at the stock target's version", () => {
  let own = { appId: "com.example.app.player", label: "Example Player" }
  expect(playerBundle("1.2.3", own)).toEqual({ bundleId: "com.example.app.player", name: "Example Player", version: "1.2.3" })
  expect(playerBundle(null, own)).toEqual({ bundleId: "com.example.app.player", name: "Example Player", version: "0.0.0" })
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

test("an app id iOS allows passes, one with an underscore is refused with the reason", () => {
  expect(bundleIdError("com.example.my-app")).toBe(null)
  expect(bundleIdError("com.example.my_app")).toContain("it has an underscore")
  expect(bundleIdError("app")).toContain("not a valid iOS bundle identifier")
  expect(bundleIdError("com..example")).toContain("not a valid iOS bundle identifier")
})

test("a bundle version is one to three dotted whole numbers", () => {
  expect(bundleVersionError("1")).toBe(null)
  expect(bundleVersionError("1.2.3")).toBe(null)
  expect(bundleVersionError("1.2.3.4")).toContain("one to three dotted whole numbers")
  expect(bundleVersionError("1.0.0-beta")).toContain('"1.0.0-beta"')
})

let app = {
  appId: "com.example.app",
  displayName: "Example & Co",
  version: "1.2.0",
  executable: "solidrt",
  minos: "17.0",
  platform: "iPhoneSimulator",
  uses: ["camera", "internet", "wake"],
  discovery: [],
  extra: {},
}

test("an app's Info.plist carries its identity and the purpose strings its uses need", () => {
  let info = appInfo(app)
  expect(info.CFBundleIdentifier).toBe("com.example.app")
  expect(info.CFBundleDisplayName).toBe("Example & Co")
  expect(info.CFBundleShortVersionString).toBe("1.2.0")
  expect(info.MinimumOSVersion).toBe("17.0")
  expect(info.NSCameraUsageDescription).toBe("Example & Co uses the camera.")
  expect(info.NSLocalNetworkUsageDescription).toBe("Example & Co uses the local network.")
  expect(info.NSMicrophoneUsageDescription).toBe(undefined)
  expect(appInfo({ ...app, uses: ["camera"] }).NSLocalNetworkUsageDescription).toBe(undefined)
})

test("the service types an app declares are its NSBonjourServices", () => {
  let info = appInfo({ ...app, discovery: ["_mygame._tcp", "_other._udp"] })
  expect(info.NSBonjourServices).toEqual(["_mygame._tcp", "_other._udp"])
  expect("NSBonjourServices" in appInfo(app)).toBe(false)
})

test("the asset catalog's keys join the Info.plist", () => {
  let icons = { CFBundleIcons: { CFBundlePrimaryIcon: { CFBundleIconName: "AppIcon" } } }
  expect(appInfo({ ...app, extra: icons }).CFBundleIcons).toEqual(icons.CFBundleIcons)
})

test("a property list is written as Apple's XML, escaped", () => {
  let xml = plistXml({ Name: "A & B", Count: 2, On: true, List: ["x"], Empty: {} })
  expect(xml).toContain("<key>Name</key>\n  <string>A &amp; B</string>")
  expect(xml).toContain("<key>Count</key>\n  <integer>2</integer>")
  expect(xml).toContain("<key>On</key>\n  <true/>")
  expect(xml).toContain("<key>List</key>\n  <array>\n    <string>x</string>\n  </array>")
  expect(xml).toContain("<key>Empty</key>\n  <dict>\n  </dict>")
  expect(xml.startsWith('<?xml version="1.0" encoding="UTF-8"?>')).toBe(true)
  expect(() => plistXml({ Ratio: 0.5 })).toThrow("whole numbers only")
})
