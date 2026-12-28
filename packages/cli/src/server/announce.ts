// The server on the network, for the Player's Nearby list: with --lan it is
// a service of the type `_solidrt._tcp`, through the OS (flux:discovery).
// The OS names it after this computer; the attribute `project` says what it
// serves. The tunnel ticket is never in it: who holds the ticket can
// connect from anywhere.

import { advertise } from "flux:discovery"
import { basename } from "flux:path"

/** The service type of a dev server; the Player browses for it
 * (apps/player/src/parts/nearby.ts). */
const SERVICE_TYPE = "_solidrt._tcp"

/** The most bytes of the project's name in the attribute: one attribute has
 * 255 bytes, its key and "=" included. */
const MAX_PROJECT_BYTES = 200

/** The project's name for people: the last part of the server's key, a
 * project folder or a file, cut to `MAX_PROJECT_BYTES`. */
export function projectLabel(key: string): string {
  let label = ""
  let bytes = 0
  let encoder = new TextEncoder()
  for (let letter of basename(key)) {
    bytes += encoder.encode(letter).length
    if (bytes > MAX_PROJECT_BYTES) break
    label += letter
  }
  return label
}

/** Announce the server at `port`, and return the call that ends that. The
 * server does not wait for it and runs on without it: a computer without a
 * discovery service (a Linux host without Avahi) prints why, once. */
export function announce(key: string, port: number, log: (line: string) => void): () => void {
  let stopped = false
  let stop = () => {}
  let start = async () => {
    let service = await advertise({ type: SERVICE_TYPE, port, txt: { project: projectLabel(key) } })
    stop = () => void service.close()
    if (stopped) return stop()
    log(`[cli] Players on this network list this server as "${service.name}"`)
    service.onRename((name) =>
      log(`[cli] Players on this network now list this server as "${name}"`),
    )
    await service.closed
  }
  start().catch((e) => {
    if (!stopped)
      log(
        `[cli] This server is not in the Player's Nearby list: ${e instanceof Error ? e.message : e}`,
      )
  })
  return () => {
    stopped = true
    stop()
  }
}
