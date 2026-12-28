// The `solidrt.discovery` key in package.json: the service types the app
// advertises and browses on the local network (`flux:discovery`):
//
//   "solidrt": { "discovery": ["_mygame._tcp"] }
//
// iOS and macOS show an app only the types its bundle names
// (NSBonjourServices, which the Apple packers write from this list). The
// manifest carries the list, and the runtime holds the app to it on every
// platform, so an app that works on one works on all. Without the key
// `Flux.availability("discovery")` is "unavailable". Pure, as uses.ts:
// testable on flux (tests/project-discovery.test.ts).

import type { UsesMap } from "./uses"

// A type as RFC 6335 5.1 and RFC 6763 7 write it: 1 to 15 letters, digits
// and single inner hyphens, one of them a letter, then the protocol. The
// runtime checks the same (ore/src/discovery.rs, validate_type).
const SERVICE_TYPE = /^_(?=[a-z0-9-]*[a-z])(?!-)(?!.*--)[a-z0-9-]{1,15}(?<!-)\._(tcp|udp)$/i

/**
 * The first thing wrong with the declaration in `config`, the raw `solidrt`
 * object as package.json has it, or null when it is well-formed. A null key
 * is unset and passes.
 */
export function checkDiscovery(config: Record<string, unknown>): string | null {
  let types = config.discovery
  if (types === undefined || types === null) return null
  if (!Array.isArray(types))
    return '"solidrt": "discovery" must be an array of service types, like ["_mygame._tcp"]'
  for (let type of types) {
    if (typeof type !== "string" || !SERVICE_TYPE.test(type)) {
      return `"solidrt.discovery": ${JSON.stringify(type)} is not a service type, like "_mygame._tcp": 1 to 15 letters, digits and hyphens, then "._tcp" or "._udp"`
    }
  }
  let uses = config.uses as UsesMap | null | undefined
  if (types.length > 0 && uses?.internet === false) {
    return '"solidrt": "discovery" needs the network, and "uses" has "internet": false'
  }
  return null
}

/** The declared types, each once, sorted: the order in package.json does not change the manifest. */
export function discoveryTypes(config: { discovery?: string[] }): string[] {
  return [...new Set((config.discovery ?? []).map((type) => type.toLowerCase()))].sort()
}

/** The manifest's `discovery` entry; nothing when the project declares no type. */
export function discoveryEntry(config: { discovery?: string[] } | null): { discovery?: string[] } {
  let types = config ? discoveryTypes(config) : []
  return types.length > 0 ? { discovery: types } : {}
}
