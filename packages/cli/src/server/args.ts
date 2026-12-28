// The server's command line: the interface `sol run` / `sol server` (a bun
// player that spawns this process) and the console (a flux app that spawns
// it or imports it) share, so it takes flags and never a config blob
// (okf/done/sol-command-folders.md):
//
//   flux server.js [file] [--project|--file] [--port N] [--lan [--lan-control] [--no-discovery]]
//                  [--proxy-http] [--capture f] [--tunnel [--tunnel-addresses auto|all]]
//                  [--stats] [--minify] [--raw-assets]
//                  [--client N [--data-root d] [--size WxH]]
//                  [--ios-device udid --ios-bundle id [--ios-own]] [-- args]
//
// --client N spawns the local solidrt-go client with data slot N (`sol run`);
// --ios-device and --ios-bundle launch the Player sol installed in that
// booted iOS simulator instead (`sol run --ios`, ios/simulator.ts), the
// project runtime's own with --ios-own, else the stock one; without either
// the server runs alone (`sol server`). --raw-assets serves assets/ as it
// is: the asset stage converts nothing (a shipped demos project holds
// built assets). Everything after a bare
// "--" is the app's argument vector (flux:process argv on every client).
// flux:process argv is the tail after the script, so a small parser covers
// it: boolean flags, valued flags, one positional, the "--" tail.

import { argv } from "flux:process"

export type ServerArgs = {
  /** The entry file argument, or none (the project at the cwd). */
  entry: string | undefined
  project: boolean
  file: boolean
  lan: boolean
  /** Answer the control API to other machines too (control-access.ts). */
  lanControl: boolean
  /** Keep a --lan server out of the Player's Nearby list (announce.ts). */
  noDiscovery: boolean
  proxyHttp: boolean
  tunnel: boolean
  /** Which direct addresses the tunnel ticket carries (flux:p2p ticket's
   * `addresses`): "auto" (the default-route IPv4) or "all". */
  tunnelAddresses: TunnelAddresses
  stats: boolean
  minify: boolean
  /** Serve assets/ as it is, with no tool run (`--raw-assets`). */
  rawAssets: boolean
  port: number | undefined
  capture: string | undefined
  /** The local client's data slot, or null for no local client. */
  client: number | null
  dataRoot: string | undefined
  size: string | undefined
  /** The booted simulator's UDID, the Player's bundle id there and whether it is the project runtime's own, or null for no simulator client. */
  ios: { device: string; bundleId: string; own: boolean } | null
  appArgs: string[]
}

// The values of --tunnel-addresses, as flux:p2p ticket() takes them.
const TUNNEL_ADDRESSES = ["auto", "all"] as const
export type TunnelAddresses = (typeof TUNNEL_ADDRESSES)[number]

// A fatal usage or configuration error. flux has no exit call: an uncaught
// error at startup ends the process with a nonzero status and the message
// on stderr, which is what a failed launch needs.
export function fail(message: string): never {
  throw new Error(message)
}

function integer(name: string, raw: string, min: number, max: number): number {
  let value = Number(raw)
  if (!/^\d+$/.test(raw) || value < min || value > max) {
    fail(`Invalid --${name} value "${raw}": expected an integer between ${min} and ${max}`)
  }
  return value
}

export function parseArgs(raw: string[] = argv): ServerArgs {
  let sep = raw.indexOf("--")
  let own = sep === -1 ? raw : raw.slice(0, sep)
  let args: ServerArgs = {
    entry: undefined,
    project: false,
    file: false,
    lan: false,
    lanControl: false,
    noDiscovery: false,
    proxyHttp: false,
    tunnel: false,
    tunnelAddresses: "auto",
    stats: false,
    minify: false,
    rawAssets: false,
    port: undefined,
    capture: undefined,
    client: null,
    dataRoot: undefined,
    size: undefined,
    ios: null,
    appArgs: sep === -1 ? [] : raw.slice(sep + 1),
  }
  let iosDevice: string | undefined
  let iosBundle: string | undefined
  let iosOwn = false
  let tunnelAddressesGiven = false
  let value = (name: string, i: number): string => {
    let v = own[i]
    if (v === undefined || v.startsWith("--")) fail(`--${name} needs a value`)
    return v
  }
  for (let i = 0; i < own.length; i++) {
    let arg = own[i]!
    if (!arg.startsWith("--")) {
      if (args.entry !== undefined) fail(`Unexpected argument: ${arg}`)
      args.entry = arg
      continue
    }
    let name = arg.slice(2)
    switch (name) {
      case "project":
        args.project = true
        break
      case "file":
        args.file = true
        break
      case "lan":
        args.lan = true
        break
      case "lan-control":
        args.lanControl = true
        break
      case "no-discovery":
        args.noDiscovery = true
        break
      case "proxy-http":
        args.proxyHttp = true
        break
      case "tunnel":
        args.tunnel = true
        break
      case "tunnel-addresses": {
        let v = value(name, ++i)
        let known = TUNNEL_ADDRESSES.find((choice) => choice === v)
        if (known === undefined) fail(`Invalid --${name} value "${v}": expected ${TUNNEL_ADDRESSES.join(" or ")}`)
        args.tunnelAddresses = known
        tunnelAddressesGiven = true
        break
      }
      case "stats":
        args.stats = true
        break
      case "minify":
        args.minify = true
        break
      case "raw-assets":
        args.rawAssets = true
        break
      case "port":
        args.port = integer(name, value(name, ++i), 1, 65535)
        break
      case "capture":
        args.capture = value(name, ++i)
        break
      case "client":
        args.client = integer(name, value(name, ++i), 0, Number.MAX_SAFE_INTEGER)
        break
      case "data-root":
        args.dataRoot = value(name, ++i)
        break
      case "size":
        args.size = value(name, ++i)
        break
      case "ios-device":
        iosDevice = value(name, ++i)
        break
      case "ios-bundle":
        iosBundle = value(name, ++i)
        break
      case "ios-own":
        iosOwn = true
        break
      default:
        fail(`Unknown flag: ${arg}`)
    }
  }
  if (args.lanControl && !args.lan) fail("--lan-control needs --lan")
  if (args.noDiscovery && !args.lan) fail("--no-discovery needs --lan")
  if (tunnelAddressesGiven && !args.tunnel) fail("--tunnel-addresses needs --tunnel")
  if ((iosDevice === undefined) !== (iosBundle === undefined)) fail("--ios-device and --ios-bundle go together")
  if (iosDevice !== undefined && iosBundle !== undefined) {
    if (args.client !== null) fail("--ios-device and --client exclude each other: one local client")
    args.ios = { device: iosDevice, bundleId: iosBundle, own: iosOwn }
  } else if (iosOwn) {
    fail("--ios-own needs --ios-device and --ios-bundle")
  }
  return args
}
