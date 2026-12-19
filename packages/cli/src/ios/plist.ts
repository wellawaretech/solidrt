// The pure half of the iOS Player's bundle (bundle.ts): who the Player is,
// what its executable was built for, and the Info.plist template filled
// in. No imports, so the tests run it on flux.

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
// identity is the Player's own, not the CLI's.
export function playerBundle(version: string | null): PlayerBundle {
  return version !== null && RELEASE_VERSION.test(version) && version !== UNRELEASED_VERSION
    ? { bundleId: "com.solidrt.player", name: "Player", version }
    : { bundleId: "com.solidrt.player.dev", name: "Player.dev", version: UNRELEASED_VERSION }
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
