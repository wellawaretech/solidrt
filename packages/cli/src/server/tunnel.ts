// The p2p tunnel: an iroh endpoint carrying the dev protocol for clients that
// pair by ticket instead of dialing the TCP port. serve() accepts connections
// on the endpoint directly (the endpoint/protocol serve options), so the
// HTTP/WS protocol is spoken straight over each connection's first bi-stream -
// no pump. Local-only: the endpoint uses no relay and publishes nothing, so
// the ticket is the sole carrier of addressing: the default-route IPv4 alone
// (ticket()'s addresses: "auto"), not every interface (VPN, container
// bridge, IPv6), which keeps the pairing QR code small and the network
// layout off the screen. --tunnel-addresses all (main.ts) writes every
// address instead. Off-LAN relay support is a future opt-in flag, not the
// default.

import { Endpoint } from "flux:p2p"
import { dir, file, type FluxFile } from "flux:fs"
import { join } from "flux:path"

// The tunnel's ALPN. A protocol change bumps the suffix so old clients fail
// the handshake instead of desyncing.
export const TUNNEL_PROTOCOL = "solidrt-dev/0"

// The persisted identity file, in the server's ~/.solidrt/servers/<port>/ folder
// (keyDir): the tunnel identity belongs to the server, not to any project it
// serves. Delete it to rotate the identity (which invalidates any old ticket).
const KEY_FILE = "tunnel.key"

// The key in the file: 32 bytes in hex.
const KEY = /^[0-9a-f]{64}$/i

// The saved key; undefined when there is none, or the file cannot be read.
async function loadKey(keyFile: FluxFile): Promise<string | undefined> {
  try {
    let saved = (await keyFile.text()).trim()
    return KEY.test(saved) ? saved : undefined
  } catch {
    return undefined
  }
}

// Write the key as a file only this user reads. Atomic: a crash in the middle
// of it does not lose the key. A write that is refused (a file system that
// keeps no permissions) is a warning, and never a file that others can read:
// the server runs on with the key it has.
async function saveKey(
  keyDir: string,
  keyFile: FluxFile,
  key: string,
  refused: string,
): Promise<void> {
  try {
    // The folder may not exist yet on a project's first run (the registry
    // record, which creates it, is written later).
    await dir(keyDir).create()
    await keyFile.write(key, { atomic: true, private: true })
  } catch (e) {
    console.warn(`[cli] ${refused}: ${e instanceof Error ? e.message : String(e)}`)
  }
}

/**
 * Bind the tunnel endpoint (its ticket is printed by identity.ts). The endpoint is
 * kept stable across restarts so a paired client can re-dial the old ticket
 * without re-scanning: the UDP port follows the dev server's remembered port
 * (ephemeral on a first run), and the secret key is persisted in
 * <keyDir>/tunnel.key (generated on first run), a file only this user reads.
 * Both are needed - a moving port or a fresh key each start would change the
 * ticket. Stable across restarts on the same network only; a new machine IP
 * (or a new default route) still stales the ticket's address (that is the discovery/off-LAN story).
 */
export async function createTunnelEndpoint(port: number | null, keyDir: string): Promise<Endpoint> {
  let keyFile = file(join(keyDir, KEY_FILE))
  let secretKey = await loadKey(keyFile)
  let endpoint = await Endpoint.create({
    protocols: [TUNNEL_PROTOCOL],
    ...(port !== null ? { port } : {}),
    secretKey,
  })

  // A saved key is written back on each start: an earlier build made the file
  // with the permissions of its folder, and no call here says who reads it.
  await saveKey(
    keyDir,
    keyFile,
    endpoint.secretKey,
    secretKey
      ? "The file of the tunnel key cannot be made private, so others may read the key"
      : "The tunnel key is not saved, so the ticket changes on the next start",
  )
  return endpoint
}
