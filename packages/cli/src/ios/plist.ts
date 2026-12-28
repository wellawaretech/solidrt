// The pure half of the iOS bundles (bundle.ts): who the Player is, what an
// executable was built for, the Player's Info.plist template filled in, and
// a packed app's Info.plist (its id and version rules, the keys its `uses`
// and its service types need, the property list it is written as). No imports, so the tests run
// it on flux.

// A published release's version; a checkout's git describe, and the 0.0.0
// placeholder of a package built from one, are not.
const RELEASE_VERSION = /^\d+\.\d+\.\d+$/
const UNRELEASED_VERSION = "0.0.0"

/** Who the Player is on the simulator: its bundle id, its name under the icon and its version. */
export type PlayerBundle = { bundleId: string; name: string; version: string }

// The Player is the published one when it carries a release's version (the
// package's), else the dev one at the placeholder (a checkout's build, a
// bundle version being a dotted number), installed beside the published one
// with the name Makefile.ios gives it. As on Android (android/main.ts), the
// identity is the Player's own, not the CLI's. A project runtime's Player is
// the project's (`own`: lib/runtime.ts playerIdentity, `<appId>.player`),
// installed beside the stock one and other projects' rather than over them,
// at the stock target's version by the same rule.
export function playerBundle(version: string | null, own?: { appId: string; label: string }): PlayerBundle {
  let bundleVersion = version !== null && RELEASE_VERSION.test(version) ? version : UNRELEASED_VERSION
  if (own) return { bundleId: own.appId, name: own.label, version: bundleVersion }
  return bundleVersion !== UNRELEASED_VERSION
    ? { bundleId: "com.solidrt.player", name: "Player", version: bundleVersion }
    : { bundleId: "com.solidrt.player.dev", name: "Player.dev", version: bundleVersion }
}

/** What `vtool -show-build` reports an executable was built for: its platform (IOSSIMULATOR, IOS, ...) and the oldest OS it runs on; null when it reports no build version. */
export function parseBuildVersion(report: string): { platform: string; minos: string } | null {
  let platform = report.match(/^\s*platform\s+(\S+)/m)?.[1]
  let minos = report.match(/^\s*minos\s+(\S+)/m)?.[1]
  return platform && minos ? { platform, minos } : null
}

/** The template with every @NAME@ field filled in from `fields`; a field the template names and `fields` lacks is an error. */
export function fillTemplate(template: string, fields: Record<string, string>): string {
  return template.replace(/@([A-Z_]+)@/g, (_, name: string) => {
    let value = fields[name]
    if (value === undefined) throw new Error(`Info.plist template field @${name}@ has no value`)
    return value
  })
}

/** A property list value, as the Info.plist of an app takes them. */
export type PlistValue = string | number | boolean | PlistValue[] | { [key: string]: PlistValue }

/** `dict` as a property list document, the XML form `plutil -lint` accepts. */
export function plistXml(dict: { [key: string]: PlistValue }): string {
  let lines = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
    '<plist version="1.0">',
  ]
  writeValue(dict, "", lines)
  lines.push("</plist>", "")
  return lines.join("\n")
}

function writeValue(value: PlistValue, indent: string, lines: string[]) {
  if (typeof value === "string") lines.push(`${indent}<string>${escapeXml(value)}</string>`)
  else if (typeof value === "boolean") lines.push(`${indent}<${value}/>`)
  else if (typeof value === "number") {
    if (!Number.isInteger(value)) throw new Error(`Info.plist takes whole numbers only, not ${value}`)
    lines.push(`${indent}<integer>${value}</integer>`)
  } else if (Array.isArray(value)) {
    lines.push(`${indent}<array>`)
    for (let item of value) writeValue(item, indent + "  ", lines)
    lines.push(`${indent}</array>`)
  } else {
    lines.push(`${indent}<dict>`)
    for (let [key, item] of Object.entries(value)) {
      lines.push(`${indent}  <key>${escapeXml(key)}</key>`)
      writeValue(item, indent + "  ", lines)
    }
    lines.push(`${indent}</dict>`)
  }
}

function escapeXml(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
}

// Apple's bundle identifier: letters, digits, hyphens and periods. Android's
// rule (lib/project.ts ANDROID_APP_ID) also takes underscores, so an app id
// valid there can be refused here.
const IOS_BUNDLE_ID = /^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$/

/** Why `appId` cannot be an iOS bundle identifier, or null when it can. */
export function bundleIdError(appId: string): string | null {
  if (IOS_BUNDLE_ID.test(appId)) return null
  let why = appId.includes("_") ? "it has an underscore, which iOS does not allow" : "it is not dot-separated letters, digits and hyphens"
  return `"solidrt": "appId" ("${appId}") is not a valid iOS bundle identifier: ${why} (e.g. "com.example.app")`
}

// The bundle version a store reads: one to three whole numbers, dotted.
const BUNDLE_VERSION = /^\d+(\.\d+){0,2}$/

/** Why `version` cannot be the bundle's version, or null when it can. */
export function bundleVersionError(version: string): string | null {
  if (BUNDLE_VERSION.test(version)) return null
  return `The package version "${version}" is not an iOS bundle version: use one to three dotted whole numbers (e.g. "1.2.3")`
}

/** What a packed app's Info.plist says of it. */
export type AppInfo = {
  appId: string
  displayName: string
  version: string
  executable: string
  /** The oldest iOS the executable runs on (its build version's minos). */
  minos: string
  /** The bundle's platform, iPhoneSimulator or iPhoneOS. */
  platform: string
  /** The `uses` names the app declares. */
  uses: string[]
  /** The service types the app declares (`solidrt.discovery`). */
  discovery: string[]
  /** Keys the asset catalog adds (actool's partial Info.plist: the icon). */
  extra: { [key: string]: PlistValue }
}

// The purpose string each `uses` name needs on iOS: the iOS column of the
// declaration table in pack/docs.md. iOS ends an app that opens the camera
// or the microphone without one. It shows the one for the local network at
// the first connection there, and never in an app that makes none.
const USAGE_DESCRIPTIONS: Record<string, { key: string; what: string }> = {
  camera: { key: "NSCameraUsageDescription", what: "the camera" },
  microphone: { key: "NSMicrophoneUsageDescription", what: "the microphone" },
  internet: { key: "NSLocalNetworkUsageDescription", what: "the local network" },
}

/** A packed app's Info.plist, as a dictionary for plistXml. */
export function appInfo(app: AppInfo): { [key: string]: PlistValue } {
  let info: { [key: string]: PlistValue } = {
    CFBundleIdentifier: app.appId,
    CFBundleExecutable: app.executable,
    CFBundleName: app.displayName,
    CFBundleDisplayName: app.displayName,
    CFBundlePackageType: "APPL",
    CFBundleInfoDictionaryVersion: "6.0",
    CFBundleShortVersionString: app.version,
    CFBundleVersion: app.version,
    CFBundleSupportedPlatforms: [app.platform],
    MinimumOSVersion: app.minos,
    // iPhone and iPad.
    UIDeviceFamily: [1, 2],
    LSRequiresIPhoneOS: true,
    // Without a launch screen UIKit runs the app in a small compatibility
    // size. An empty one is enough: the app draws its own first frame.
    UILaunchScreen: {},
    UISupportedInterfaceOrientations: [
      "UIInterfaceOrientationPortrait",
      "UIInterfaceOrientationPortraitUpsideDown",
      "UIInterfaceOrientationLandscapeLeft",
      "UIInterfaceOrientationLandscapeRight",
    ],
    // A mouse or trackpad on an iPad reaches SDL as a mouse, not as touch.
    UIApplicationSupportsIndirectInputEvents: true,
  }
  for (let name of app.uses) {
    let usage = USAGE_DESCRIPTIONS[name]
    if (usage) info[usage.key] = `${app.displayName} uses ${usage.what}.`
  }
  // iOS answers a browse or an announcement of a type that is not in this
  // list with an error. The purpose string it shows with it is the one of
  // `internet`, which an app with a type has (lib/discovery.ts).
  if (app.discovery.length > 0) info.NSBonjourServices = app.discovery
  return { ...info, ...app.extra }
}
