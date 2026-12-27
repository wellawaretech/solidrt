// Who may call the control API (/__control__/). It drives the app and the
// server (input, debug commands, the clipboard, another entry, a shutdown),
// so it answers the machine the server runs on, and other machines only with
// --lan-control. --lan alone lets devices in as clients: they fetch the app
// and connect, and need no control call.
//
// This machine is more than the loopback: with --lan the registry records the
// LAN address, and a caller here that dials it (the console) arrives from
// that address, one of this machine's own.

import type { SocketAddress } from "flux:http"
import type { NetInterface } from "flux:net"

/** Whether `peer` is on the machine whose interfaces are `own`. */
function isLocal(peer: SocketAddress, own: () => NetInterface[]): boolean {
  if (peer.family === "p2p") return false
  if (peer.address === "::1" || (peer.family === "IPv4" && peer.address.startsWith("127."))) return true
  return own().some((iface) => iface.addresses.some((address) => address.ip === peer.address))
}

/**
 * Why a control call from `peer` is refused, or null when it is answered.
 * `own` reads this machine's interfaces, for a peer that is not on the
 * loopback only: they change while the server runs (another network).
 */
export function controlRefusal(
  peer: SocketAddress | null,
  own: () => NetInterface[],
  lanControl: boolean,
): string | null {
  if (peer !== null && isLocal(peer, own)) return null
  // A tunnel peer holds the ticket to run the app, not to drive the server.
  if (peer !== null && peer.family !== "p2p" && lanControl) return null
  return "The control API answers this computer only; start the dev server with --lan --lan-control to open it to the network"
}
